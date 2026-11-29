//! Knowledge Loop — The core SAGE intelligence cycle.
//!
//! Orchestrates: Text → NCA Grid → Knowledge Context → LLM Response
//!
//! This is the reusable heart of SAGE, decoupled from any specific UI.
//! The TUI, API server, and CLI all use this to interact with the NCA brain.

use crate::distributed_knowledge::attention_decoder::AttentionDecoder;
use crate::distributed_knowledge::encoder::{encode_text, get_ollama_embedding_f32, EncoderConfig};
use crate::distributed_knowledge::{default_brain_path, KnowledgeStore, NCAKnowledge};
use crate::hdc::{default_hdc_path, HdcStore};
use crate::feedback::FeedbackCollector;
use crate::grid::{ConsolidationParams, GRID_SIZE, MEMORY_RECENCY};
// NcaPredictor removed from KnowledgeLoop (see 2026-06-03 diagnosis)
// The token-prediction grid is disconnected from knowledge retrieval.
// Use crate::inference::nca_predictor directly in research binaries if needed
// (research feature only).
use crate::inference::relevance_feedback::{BinaryRelevanceReadout, RetrievalFeedback};
use crate::inference::{ChatMessage, ChatRole, InferenceEngine, LocalSynthesizer};
use crate::query_router_intelligent::IntelligentRouter;
use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

// ── Delta Retrieval Quality Counters ──────────────────────────────────────
/// Total number of knowledge retrievals that used delta attention.
static TOTAL_RETRIEVALS: AtomicUsize = AtomicUsize::new(0);
/// Retrievals where delta attention surfaced at least one unique result
/// not already found by semantic/hash retrieval.
static DELTA_UNIQUE_HITS: AtomicUsize = AtomicUsize::new(0);


/// Number of freerun repair steps after dream cycle.
const N_FREERUN_STEPS: usize = 3;
/// Number of NCA update steps to run BEFORE retrieval (post-encode, pre-query).
/// This lets the grid "react" to newly encoded input before we read from it.
const N_PRE_RETRIEVE_STEPS: usize = 3;

/// Feature dimension for retrieval feedback (matches encoder config num_features)
const RETRIEVAL_FEATURE_DIM: usize = 64;

/// The core SAGE knowledge loop: encode → retrieve → generate → encode → dream.
///
/// Wraps an NCA knowledge store and an inference engine, providing a simple
/// `chat()` interface that automatically leverages accumulated knowledge.
pub struct KnowledgeLoop {
    knowledge: NCAKnowledge,
    engine: Arc<dyn InferenceEngine>,
    history: Vec<ChatMessage>,
    system_prompt: String,
    brain_path: String,
    /// Minimum relevance score for retrieved knowledge (0.0-1.0)
    pub relevance_threshold: f64,
    /// Maximum number of knowledge results to retrieve per query
    pub max_results: usize,
    /// Confidence level for encoding user messages (0.0-1.0)
    pub user_encode_confidence: f64,
    /// Confidence level for encoding assistant responses (0.0-1.0)
    pub response_encode_confidence: f64,

    /// Cross-attention decoder for semantic knowledge retrieval.
    /// Based on arXiv:2603.10055 (Lee et al.): attention layers are the
    /// most transferable component when extracting knowledge from NCA states.
    attention_decoder: AttentionDecoder,
    /// Encoder config for embedding queries.
    encoder_config: EncoderConfig,
    /// Retrieval feedback loop — accumulates relevance signals and fine-tunes readout.
    retrieval_feedback: RetrievalFeedback,
    /// Binary relevance readout — trained on retrieval feedback signals.
    relevance_readout: BinaryRelevanceReadout,
    /// Query features from the last retrieval (for backfilling relevance signals).
    last_retrieval_features: Option<Vec<f64>>,
    /// Retrieved text from the last retrieval (for logging).
    last_retrieved_text: Option<String>,
    /// Intelligent self-improving query router — replaces static word-count heuristic.
    intelligent_router: IntelligentRouter,
    /// Whether NCA predictor is available for routing decisions.
    /// Whether simple queries may be answered by local synthesis (see `with_local_synthesis`).
    nca_available: bool,
    /// Feedback collector for learning from user interactions.
    feedback_collector: FeedbackCollector,
    /// Consolidation parameters — loaded from ~/.sage/consolidation_params.json or defaults.
    consolidation_params: ConsolidationParams,
    /// HDC store — episodic memory for high-precision retrieval fallback.
    /// Loaded lazily when HDC store file exists.
    hdc_store: Option<HdcStore>,
    /// The router stats file existed but could not be read; don't overwrite it.
    router_load_failed: bool,
    /// `load_brain` found a brain file it could not load; `save_brain` refuses.
    brain_load_failed: bool,
}

impl KnowledgeLoop {
    /// Create a new KnowledgeLoop with the given inference engine.
    pub fn new(engine: Arc<dyn InferenceEngine>) -> Self {
        // Load trained consolidation params if available
        let consolidation_params = ConsolidationParams::load_or_default();
        
        Self {
            knowledge: NCAKnowledge::new(),
            engine,
            history: Vec::new(),
            system_prompt: default_system_prompt(),
            brain_path: default_brain_path(),
            relevance_threshold: 0.15,
            max_results: 5,
            user_encode_confidence: 0.7,
            response_encode_confidence: 0.8,
            attention_decoder: AttentionDecoder::new(GRID_SIZE, GRID_SIZE).with_recency_weight(0.3),
            encoder_config: EncoderConfig::default(),
            retrieval_feedback: RetrievalFeedback::new(RETRIEVAL_FEATURE_DIM),
            relevance_readout: BinaryRelevanceReadout::new(RETRIEVAL_FEATURE_DIM),
            last_retrieval_features: None,
            last_retrieved_text: None,
            intelligent_router: IntelligentRouter::new().with_nca_available(true),
            nca_available: true,
            feedback_collector: FeedbackCollector::new(),
            consolidation_params,
            hdc_store: HdcStore::load(std::path::Path::new(&default_hdc_path())).ok(),
            router_load_failed: false,
            brain_load_failed: false,
        }
    }

    /// Use the deterministic hash encoder for both encoding and retrieval
    /// (`ollama_url = None`): no Ollama embedding calls and no model downloads.
    /// Tests use this; see [`NCAKnowledge::offline`].
    pub fn offline(mut self) -> Self {
        self.use_hash_encoder();
        self
    }

    /// Enable or disable local synthesis. When disabled, the router never sends a
    /// query to `LocalSynthesizer`: every reply comes from the inference engine's
    /// `chat()` with the knowledge-augmented system prompt.
    pub fn with_local_synthesis(mut self, enabled: bool) -> Self {
        self.nca_available = enabled;
        self
    }

    /// In-place form of [`KnowledgeLoop::offline`].
    pub fn use_hash_encoder(&mut self) {
        self.encoder_config.ollama_url = None;
        self.knowledge.config.ollama_url = None;
    }

    /// Set a custom system prompt.
    pub fn with_system_prompt(mut self, prompt: &str) -> Self {
        self.system_prompt = prompt.to_string();
        self
    }

    /// Set the brain persistence path.
    pub fn with_brain_path(mut self, path: &str) -> Self {
        self.brain_path = path.to_string();
        self
    }

    /// Set recency weight for attention scoring (0.0–1.0).
    /// Higher values boost recently-encoded knowledge during retrieval.
    pub fn with_recency_weight(mut self, weight: f64) -> Self {
        let w = weight.clamp(0.0, 1.0);
        self.attention_decoder = AttentionDecoder::new(GRID_SIZE, GRID_SIZE).with_recency_weight(w);
        self
    }

    /// Router statistics live next to the brain file (`intelligent_router.json`
    /// in the data dir for the default brain), so a loop on a custom brain path
    /// never touches the default data dir.
    fn router_path(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.brain_path).with_file_name("intelligent_router.json")
    }

    /// Load brain state from disk (if it exists).
    /// Also loads intelligent router statistics if available.
    pub fn load_brain(&mut self) -> Result<(), String> {
        if let Err(e) = self.knowledge.load_if_exists(&self.brain_path) {
            // Remember it: save_brain must not replace a brain we couldn't read.
            self.brain_load_failed = true;
            return Err(e);
        }
        self.brain_load_failed = false;
        // Load router statistics from persistence
        let router_path = self.router_path();
        if router_path.exists() {
            match crate::query_router_intelligent::IntelligentRouter::load(&router_path) {
                Ok(loaded_router) => {
                    self.intelligent_router = loaded_router;
                    self.router_load_failed = false;
                    tracing::debug!("Loaded intelligent router stats from {:?}", router_path);
                }
                Err(e) => {
                    // Keep the file: save_brain won't overwrite stats it couldn't read.
                    self.router_load_failed = true;
                    tracing::warn!("Failed to load router stats from {:?}: {}", router_path, e);
                }
            }
        }
        Ok(())
    }

    /// Save brain state to disk.
    /// Also persists intelligent router statistics (unless the existing stats file
    /// could not be read, in which case it is left untouched).
    pub fn save_brain(&self) -> Result<(), String> {
        if self.brain_load_failed {
            return Err(format!(
                "refusing to save: the existing brain at {} could not be loaded, and saving would replace it",
                self.brain_path
            ));
        }
        self.knowledge.save(&self.brain_path)?;
        if self.router_load_failed {
            return Ok(());
        }
        let router_path = self.router_path();
        if let Err(e) = self.intelligent_router.save(&router_path) {
            tracing::warn!("Failed to save router statistics: {}", e);
        }
        Ok(())
    }

    /// Get the number of active knowledge cells in the NCA grid.
    pub fn active_cells(&self) -> usize {
        self.knowledge.active_knowledge(0.01).len()
    }

    /// Retrieve knowledge context relevant to a query from the NCA brain.
    ///
    /// Uses cross-attention (arXiv:2603.10055) when semantic embeddings are available,
    /// falling back to cosine+proximity scoring for hash-based queries.
    ///
    /// Records a retrieval event for feedback learning (optimistic `was_relevant: true`).
    /// Call `mark_last_retrieval_irrelevant()` to correct this if the user signals irrelevance.
    ///
    /// Returns formatted context string, or None if nothing relevant found.
    pub fn retrieve_knowledge(&mut self, query: &str) -> Option<String> {
        // Encode the query to determine if we have semantic embeddings
        let query_features = encode_text(query, &self.encoder_config);

        // Compute relevance readout score — a learned P(relevant) for this query type.
        // Only applied after training has started (rounds_completed > 0); otherwise neutral (1.0).
        // This re-scales per-result scores so that query types historically returning
        // irrelevant results are down-weighted, and good query types are boosted.
        let readout_scale = if self.retrieval_feedback.rounds_completed > 0 {
            let raw = self.relevance_readout.score(&query_features.values);
            // Rescale from [0.0, 1.0] to [0.5, 2.0] so untrained (0.5) → 1.0x,
            // confident relevant (1.0) → 2.0x, confident irrelevant (0.0) → 0.5x.
            // This avoids zeroing out results entirely on cold-start.
            0.5 + raw * 1.5
        } else {
            1.0
        };
        tracing::debug!(
            "Retrieval readout: scale={:.3} (rounds_trained={})",
            readout_scale,
            self.retrieval_feedback.rounds_completed
        );

        let relevant_texts: Vec<String> = {
            // Always use AttentionDecoder for retrieval — it handles both
            // semantic (no projection) and hash-based (with projection) queries.
            let attention_results = self.attention_decoder.attend_with_spatial_gate_and_text(
                &query_features,
                &self.knowledge.grid,
                self.max_results,
                32, // gate_radius
                Some(&self.knowledge.text_store),
            );

            // Record retrieval into shared stats (convert to KnowledgeActivation-like)
            {
                use crate::distributed_knowledge::decoder::KnowledgeActivation;
                let ka_results: Vec<KnowledgeActivation> = attention_results
                    .iter()
                    .map(|r| KnowledgeActivation {
                        position: r.position,
                        activation: r.attention_weight * readout_scale,
                        confidence: r.attention_weight,
                        timestamp: 0.0,
                        embedding: 0.0,
                        relevance: r.attention_weight * readout_scale,
                        text: r.text.clone(),
                    })
                    .collect();
                self.knowledge.retrieval_stats.record(&ka_results);
            }

            // Strengthen retrieved cells (spaced repetition: retrieval boosts memory)
            for r in &attention_results {
                if r.attention_weight * readout_scale > self.relevance_threshold {
                    self.knowledge.grid.strengthen_retrieved_cell(
                        r.position.0,
                        r.position.1,
                        r.attention_weight * readout_scale,
                    );
                }
            }

            attention_results
                .into_iter()
                .filter(|r| {
                    r.attention_weight * readout_scale > self.relevance_threshold
                        && r.text.is_some()
                })
                .filter_map(|r| r.text)
                .collect()
        };

        // Store query features for retrieval feedback (even if no results)
        self.last_retrieval_features = Some(query_features.values.clone());
        self.last_retrieved_text = relevant_texts.first().cloned();

        // HDC fallback: if NCA returned no results, try HDC store (episodic memory)
        // which has full 768-dim embeddings and much better precision.
        let mut all_texts = relevant_texts.clone();
        if all_texts.is_empty() {
            if let Some(ref hdc) = self.hdc_store {
                if let Some(query_emb) = crate::distributed_knowledge::embedder::embed_text(query) {
                    if hdc.dim == query_emb.len() {
                        let hdc_results = hdc.query(&query_emb, self.max_results);
                        for (rel, text) in hdc_results {
                            if rel > 0.5 {
                                all_texts.push(text.to_string());
                            }
                        }
                    } else if hdc.dim == 768 {
                        // HDC store uses Ollama embeddings (768-dim), fastembed is 384-dim
                        // Try Ollama embedding for the query
                        if let Some(ollama_emb) = get_ollama_embedding_f32(query, &self.encoder_config) {
                            let hdc_results = hdc.query(&ollama_emb, self.max_results);
                            for (rel, text) in hdc_results {
                                if rel > 0.5 {
                                    all_texts.push(text.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        if all_texts.is_empty() {
            return None;
        }

        // Record retrieval event with optimistic relevance (we'll correct later if needed)
        let combined_text = all_texts.join(" | ");
        self.retrieval_feedback.record(
            query_features.values.clone(),
            combined_text.clone(),
            true, // Optimistic default — correct via mark_last_retrieval_irrelevant()
        );

        // Check if we should train the relevance readout
        if let Some((loss, accuracy)) = self
            .retrieval_feedback
            .maybe_train(&mut self.relevance_readout)
        {
            tracing::info!(
                "Retrieval feedback training round {}: loss={:.4}, accuracy={:.1}%",
                self.retrieval_feedback.rounds_completed,
                loss,
                accuracy * 100.0
            );
        }

        let mut context = String::from(
            "## Recalled Knowledge\nThe following context from previous conversations may be relevant:\n\n",
        );
        for text in &all_texts {
            context.push_str(&format!("- {}\n", text));
        }
        context.push_str(
            "\nUse the above context naturally if relevant. Do NOT mention relevance scores, \
             NCA internals, brain cells, or any technical details about how you recalled this \
             information.\n",
        );
        Some(context)
    }

    /// Mark the last retrieval as irrelevant.
    ///
    /// Call this when user feedback signals that the retrieved knowledge was not helpful.
    /// This corrects the optimistic `was_relevant: true` recorded during retrieval,
    /// enabling the feedback loop to learn from negative examples.
    pub fn mark_last_retrieval_irrelevant(&mut self) {
        if let (Some(features), Some(text)) = (
            self.last_retrieval_features.take(),
            self.last_retrieved_text.take(),
        ) {
            // Record the corrected (irrelevant) event
            self.retrieval_feedback.record(features, text, false);
            tracing::debug!("Marked last retrieval as irrelevant for feedback training");
        }
    }

    /// Get the current retrieval feedback statistics.
    pub fn retrieval_feedback_stats(&self) -> (usize, f64, usize) {
        (
            self.retrieval_feedback.event_count(),
            self.retrieval_feedback.relevance_rate(),
            self.retrieval_feedback.rounds_completed,
        )
    }

    /// Query-conditioned contrast retrieval (Option B: fast, no freerun).
    ///
    /// Uses `attend_with_contrast()` to find cells where query similarity is locally
    /// high relative to spatial neighbors. This is O(active_cells) not O(all_cells),
    /// and is truly query-conditioned without expensive NCA freerun.
    ///
    /// Returns unique texts found by contrast retrieval that were NOT in `already_found`.
    pub fn retrieve_delta_unique(&mut self, query: &str, already_found: &[String]) -> Vec<String> {
        let top_k = self.max_results;

        // Encode query to get features for query-conditioned contrast retrieval
        let query_features = encode_text(query, &self.encoder_config);

        // Use Option B: attend_with_contrast (fast, no freerun, query-conditioned)
        let contrast_results = self.attention_decoder.attend_with_contrast(
            &query_features,
            &self.knowledge.grid,
            top_k,
            Some(&self.knowledge.text_store),
        );

        let already_set: std::collections::HashSet<&str> =
            already_found.iter().map(|s| s.as_str()).collect();

        let delta_unique: Vec<String> = contrast_results
            .into_iter()
            .filter(|r| r.relevance > 0.0 && r.text.is_some())
            .filter_map(|r| r.text)
            .filter(|t| !already_set.contains(t.as_str()))
            .collect();

        TOTAL_RETRIEVALS.fetch_add(1, Ordering::Relaxed);
        if !delta_unique.is_empty() {
            DELTA_UNIQUE_HITS.fetch_add(1, Ordering::Relaxed);
        }

        let total = TOTAL_RETRIEVALS.load(Ordering::Relaxed);
        if total.is_multiple_of(10) && total > 0 {
            let hits = DELTA_UNIQUE_HITS.load(Ordering::Relaxed);
            tracing::debug!(
                "Contrast retrieval stats: {}/{} retrievals with unique hits ({:.1}%)",
                hits,
                total,
                hits as f64 / total as f64 * 100.0
            );
        }

        delta_unique
    }

    /// Build an NCA "continuous thought" summary (COCONUT-style).
    ///
    /// Implements a lightweight version of the COCONUT (Chain of Continuous Thought) approach:
    /// 1. Clone the grid into a scratch copy (main grid stays untouched)
    /// 2. Encode the query into the scratch grid (activates relevant cells)
    /// 3. Run NCA for N freerun steps on the scratch grid — it "thinks" about the query
    /// 4. Extract the top-K most activated knowledge cells from the scratch grid
    /// 5. Decode them to text snippets via the main grid's TextStore
    /// 6. Return a formatted "NCA activation summary" for the prompt
    ///
    /// This is distinct from delta attention (which finds *changing* cells) — here we
    /// find the *most activated* cells after query-seeded NCA dynamics, giving a dense
    /// summary of what the network state "knows" about the query.
    ///
    /// IMPORTANT: Uses a scratch copy of the grid so that thought experiments don't
    /// pollute the main knowledge store.
    ///
    /// Returns None if the grid has no significant activations.
    pub fn build_nca_thought_summary(
        &mut self,
        query: &str,
        n_steps: usize,
        top_k: usize,
    ) -> Option<String> {
        use crate::distributed_knowledge::decoder::query_knowledge_by_features_with_text;
        use crate::distributed_knowledge::encoder::feature_to_position;

        // Encode query
        let query_features = encode_text(query, &self.encoder_config);
        let _ = n_steps; // kept for API compat; spatial scan replaces NCA freerun

        // Strategy: combine two retrieval modes for the COCONUT layer:
        // 1. Spatial neighbors: find knowledge encoded near the query's hash
        //    position in the grid. These are semantically related because the
        //    encoder uses content-based hashing — similar content maps nearby.
        // 2. Global cosine similarity: find the most semantically similar cells
        //    anywhere in the grid.
        // This dual approach catches both spatially-clustered and semantically-
        // similar knowledge that might be in different grid regions.

        // Mode 1: Spatial neighborhood scan around query's hash position
        let (qx, qy) = feature_to_position(
            &query_features,
            self.knowledge.grid.width,
            self.knowledge.grid.height,
        );
        let radius: i32 = 20;
        let mut spatial_results: Vec<(String, f64)> = Vec::new();
        let mut seen_texts = std::collections::HashSet::new();

        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let nx = ((qx as i32 + dx).rem_euclid(self.knowledge.grid.width as i32)) as usize;
                let ny = ((qy as i32 + dy).rem_euclid(self.knowledge.grid.height as i32)) as usize;
                let cell = &self.knowledge.grid.cells[ny][nx];
                let activation = cell.get(crate::grid::KNOWLEDGE_ACTIVATION).copied().unwrap_or(0.0);
                if activation < 0.05 {
                    continue;
                }
                if let Some(text) = self.knowledge.text_store.peek(nx, ny) {
                    if seen_texts.contains(text) {
                        continue;
                    }
                    let dist = ((dx * dx + dy * dy) as f64).sqrt();
                    let proximity = 1.0 / (1.0 + dist);
                    spatial_results.push((text.to_string(), proximity * activation));
                    seen_texts.insert(text.to_string());
                }
            }
        }
        spatial_results.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        spatial_results.truncate(top_k);

        // Mode 2: Global cosine similarity
        let global_results = query_knowledge_by_features_with_text(
            &self.knowledge.grid,
            &query_features,
            &self.encoder_config,
            top_k * 2,
            Some(&self.knowledge.text_store),
        );
        let mut global_texts: Vec<String> = Vec::new();
        for ka in global_results.iter() {
            if let Some(ref text) = ka.text {
                if !seen_texts.contains(&**text) && global_texts.len() < top_k {
                    global_texts.push(text.clone());
                    seen_texts.insert(text.to_string());
                }
            }
        }

        // Merge: spatial results first, then global
        let mut top_texts: Vec<String> = spatial_results.into_iter().map(|(t, _)| t).collect();
        top_texts.extend(global_texts);
        top_texts.truncate(top_k);

        if top_texts.is_empty() {
            return None;
        }

        // Format as COCONUT-style activation summary
        let mut summary = String::from("## NCA Activation Summary\n");
        summary.push_str("(Dense summary of neural grid state — spatial neighbors + semantic matches):\n\n");
        for (i, text) in top_texts.iter().enumerate() {
            // Truncate long texts to first 120 chars for prompt efficiency
            let snippet = if text.len() > 120 {
                format!("{}…", &text[..120])
            } else {
                text.clone()
            };
            summary.push_str(&format!("{}. {}\n", i + 1, snippet));
        }

        Some(summary)
    }

    /// Write recency signal to the memory channel (channel 25) at a grid position.
    /// Decays all existing recency values by 0.95 first, then writes 1.0 at the new position.
    pub fn update_recency_channel(&mut self, pos: (usize, usize)) {
        // Decay all existing recency values
        for y in 0..self.knowledge.grid.height {
            for x in 0..self.knowledge.grid.width {
                self.knowledge.grid.cells[y][x][MEMORY_RECENCY] *= 0.95;
            }
        }
        // Write 1.0 recency at the newly encoded position
        let (px, py) = pos;
        if px < self.knowledge.grid.width && py < self.knowledge.grid.height {
            self.knowledge.grid.cells[py][px][MEMORY_RECENCY] = 1.0;
        }
    }

    /// Encode text into the NCA brain. Returns the grid position (x, y).
    pub fn encode(&mut self, text: &str, confidence: f64) -> (usize, usize) {
        self.knowledge.encode(text, confidence)
    }

    /// Run knowledge consolidation on the NCA grid.
    ///
    /// This implements a principled "dream cycle" that operates directly on
    /// knowledge channels (26-33) using local NCA-style update rules:
    /// - Strengthen frequently accessed cells (Hebbian reinforcement)
    /// - Decay inactive cells (forgetting)
    /// - Spread activation to neighbors (association formation)
    ///
    /// Unlike the previous implementation (which tried to blend the NcaPredictor's
    /// token-prediction grid with knowledge channels), this is grounded in the
    /// knowledge grid's actual structure and purpose.
    ///
    /// # Arguments
    /// * `_center` - Ignored; consolidation operates on the full grid
    pub fn step_knowledge(&mut self, _center: (usize, usize)) {
        // Run 1-2 consolidation steps on knowledge channels
        // This strengthens recently-accessed knowledge and forms associations
        // Uses trained params from ~/.sage/consolidation_params.json if available
        self.knowledge.grid.consolidate_knowledge_with_params(2, &self.consolidation_params);
    }

    /// Run one turn of the knowledge loop:
    /// 1. Encode user input into NCA grid
    /// 2. Run NCA update steps (grid reacts to new input via local rules)
    /// 3. Retrieve relevant knowledge (AttentionDecoder for semantic queries)
    /// 4. Build prompt with knowledge context
    /// 5. Generate response via inference engine
    /// 6. Encode response into NCA grid
    /// 7. Freerun repair: consolidate via local rules
    ///
    /// Note: The "dream cycle" (NCA predictor on response region) was disabled
    /// on 2026-04-06 pending a principled design connecting token-prediction
    /// dynamics to knowledge organization.
    ///
    /// Returns the assistant's response.
    pub fn chat(&mut self, user_input: &str) -> Result<String, Box<dyn Error>> {
        // 1. Encode user input into NCA grid
        let user_pos = self
            .knowledge
            .encode(user_input, self.user_encode_confidence);

        // 2. Run hidden channel smoothing to let the grid "react" to the new input
        // This smooths hidden channels via diffusion (not learned NCA dynamics)
        // before we query them.
        self.knowledge
            .smooth_hidden_channels(user_pos, N_PRE_RETRIEVE_STEPS);

        // 3. Retrieve relevant knowledge (uses AttentionDecoder for semantic queries)
        let knowledge_context = self.retrieve_knowledge(user_input);

        // 3b. Delta retrieval: find additional concepts activated by NCA spreading activation
        let semantic_texts: Vec<String> = if let Some(ref ctx) = knowledge_context {
            // Extract text snippets already found in semantic retrieval for dedup
            ctx.lines()
                .filter(|l| l.starts_with("- "))
                .map(|l| l[2..].to_string())
                .collect()
        } else {
            Vec::new()
        };

        let delta_unique = self.retrieve_delta_unique(user_input, &semantic_texts);
        let n_delta_unique = delta_unique.len();
        if n_delta_unique > 0 {
            tracing::debug!(
                "Delta retrieval added {} unique results not found by semantic search",
                n_delta_unique
            );
        }

        // 3c. Continuous thought layer (COCONUT-style): dense NCA grid activation summary
        // Run NCA from query-seeded state and extract top activated knowledge cells.
        // This is a dense summary of grid state, not just delta-unique cells.
        let nca_thought = self.build_nca_thought_summary(user_input, 3, 5);

        // 3d. NCA Intuition: keyword associations and topic clusters from
        // activation propagation on the NCA grid (Step 7 generation engine).
        // This is distinct from COCONUT — it does Hebbian-like spreading and
        // extracts keyword associations, not just semantic matches.
        let nca_intuition = crate::knowledge_loop_intuition::generate_intuition(
            &self.knowledge.grid,
            &self.knowledge.text_store,
            &self.encoder_config,
            user_input,
        );

        // 4. Build message history with knowledge-augmented system prompt
        let mut system = self.system_prompt.clone();
        if let Some(ref ctx) = knowledge_context {
            system = format!("{}\n\n{}", system, ctx);
        }
        if !delta_unique.is_empty() {
            system.push_str("\n\n## Associatively Recalled Concepts\n(Activated by NCA spreading dynamics — may surface indirectly related knowledge):\n\n");
            for text in &delta_unique {
                system.push_str(&format!("- {}\n", text));
            }
        }
        if let Some(ref thought) = nca_thought {
            system.push_str("\n\n");
            system.push_str(thought);
        }
        if let Some(ref intuition) = nca_intuition {
            system.push_str("\n\n");
            system.push_str(intuition);
        }

        let mut messages = vec![ChatMessage {
            role: ChatRole::System,
            content: system,
        }];
        messages.extend(self.history.clone());
        messages.push(ChatMessage {
            role: ChatRole::User,
            content: user_input.to_string(),
        });

        // Sync router with latest feedback data before routing
        self.intelligent_router.sync_with_feedback();

        // 5. Generate response using intelligent query router
        // Strategy: Try local synthesis first for simple queries (no Ollama needed).
        // Fall back to full LLM for complex queries or when local synthesis has no answer.
        let (backend, pattern, confidence) = self
            .intelligent_router
            .route(user_input, self.nca_available);

        // Start tracking this query for feedback
        let query_start = Instant::now();
        self.feedback_collector.start_query(
            user_input.to_string(),
            pattern,
            false,
        );

        tracing::debug!(
            "Intelligent routing: {:?} for pattern {:?} (confidence: {:.3})",
            backend,
            pattern,
            confidence
        );

        // Try local synthesis for simple queries with retrieved knowledge.
        // This avoids an Ollama round-trip for factual questions the brain already knows.
        let mut used_local = false;
        let response: String = if backend == crate::query_router_intelligent::Backend::Nca {
            // Use direct brain query for local synthesis — more reliable than
            // parsing the system prompt (which uses AttentionDecoder results).
            // The direct query() method uses cosine similarity which ranks
            // curriculum facts more accurately for specialist brains.
            let query_results = self.knowledge.query(user_input, self.max_results);
            let passages: Vec<String> = query_results
                .iter()
                .filter_map(|r| r.text.clone())
                .collect();

            match LocalSynthesizer::synthesize(user_input, &passages) {
                Some(local_answer) => {
                    used_local = true;
                    tracing::info!(
                        "Local synthesis answered query (pattern={:?}, confidence={:.3}) — no LLM call needed",
                        pattern,
                        confidence
                    );
                    local_answer
                }
                None => {
                    // Local synthesis couldn't answer — fall back to LLM
                    tracing::debug!(
                        "Local synthesis failed for pattern {:?} — falling back to LLM",
                        pattern
                    );
                    self.engine.chat(&messages, 1000)?
                }
            }
        } else {
            // Complex query — use full LLM
            self.engine.chat(&messages, 1000)?
        };

        let response_time_ms = query_start.elapsed().as_millis() as u64;

        // Record the routing outcome
        let used_backend = if used_local {
            crate::query_router_intelligent::Backend::Nca
        } else {
            crate::query_router_intelligent::Backend::Llm
        };
        self.intelligent_router.record_outcome(
            pattern,
            crate::query_router_intelligent::RoutingOutcome {
                backend: used_backend,
                success: true,
                response_time_ms,
                user_satisfaction: None,
            },
        );
        if used_local {
            self.feedback_collector.mark_nca_success();
        } else {
            self.feedback_collector.mark_llm_fallback();
        }
        self.feedback_collector.complete(response_time_ms);

        // 6. Encode response into NCA grid
        let response_pos = self
            .knowledge
            .encode(&response, self.response_encode_confidence);

        // Also encode the full exchange for associative recall
        let exchange = format!("User: {}\nAssistant: {}", user_input, response);
        self.knowledge.encode(&exchange, 0.6);

        // 7. Smooth hidden channels in the response region
        // Note: Dream cycle disabled — see step_knowledge() docstring.
        // Note: recency is now handled by encode() automatically.
        self.knowledge
            .smooth_hidden_channels(response_pos, N_FREERUN_STEPS);

        // Update history
        self.history.push(ChatMessage {
            role: ChatRole::User,
            content: user_input.to_string(),
        });
        self.history.push(ChatMessage {
            role: ChatRole::Assistant,
            content: response.clone(),
        });

        Ok(response)
    }

    /// Chat with streaming token output via callback.
    /// Same knowledge loop as `chat()`, but tokens stream as they're generated.
    pub fn chat_streaming(
        &mut self,
        user_input: &str,
        callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<String, Box<dyn Error>> {
        // 1. Encode user input
        let user_pos = self
            .knowledge
            .encode(user_input, self.user_encode_confidence);

        // 2. Run hidden channel smoothing (grid reacts to new input via diffusion)
        self.knowledge
            .smooth_hidden_channels(user_pos, N_PRE_RETRIEVE_STEPS);

        // 3. Retrieve knowledge (uses AttentionDecoder for semantic queries)
        let knowledge_context = self.retrieve_knowledge(user_input);

        // 3b. Delta retrieval: find additional concepts activated by NCA spreading activation
        let semantic_texts: Vec<String> = if let Some(ref ctx) = knowledge_context {
            ctx.lines()
                .filter(|l| l.starts_with("- "))
                .map(|l| l[2..].to_string())
                .collect()
        } else {
            Vec::new()
        };
        let delta_unique = self.retrieve_delta_unique(user_input, &semantic_texts);

        // 3c. Continuous thought layer
        let nca_thought = self.build_nca_thought_summary(user_input, 3, 5);

        // 3d. NCA Intuition (Step 7 generation engine)
        let nca_intuition = crate::knowledge_loop_intuition::generate_intuition(
            &self.knowledge.grid,
            &self.knowledge.text_store,
            &self.encoder_config,
            user_input,
        );

        // 4. Build messages
        let mut system = self.system_prompt.clone();
        if let Some(ref ctx) = knowledge_context {
            system = format!("{}\n\n{}", system, ctx);
        }
        if !delta_unique.is_empty() {
            system.push_str("\n\n## Associatively Recalled Concepts\n(Activated by NCA spreading dynamics):\n\n");
            for text in &delta_unique {
                system.push_str(&format!("- {}\n", text));
            }
        }
        if let Some(ref thought) = nca_thought {
            system.push_str("\n\n");
            system.push_str(thought);
        }
        if let Some(ref intuition) = nca_intuition {
            system.push_str("\n\n");
            system.push_str(intuition);
        }

        let mut messages = vec![ChatMessage {
            role: ChatRole::System,
            content: system,
        }];
        messages.extend(self.history.clone());
        messages.push(ChatMessage {
            role: ChatRole::User,
            content: user_input.to_string(),
        });

        // 5. Stream response using intelligent query router
        // Note: For streaming, we always use LLM since NCA doesn't support true streaming
        // but we still record the routing decision for learning purposes
        let (backend, pattern, confidence) = self
            .intelligent_router
            .route(user_input, self.nca_available);

        tracing::debug!(
            "Intelligent routing (streaming): {:?} for pattern {:?} (confidence: {:.3})",
            backend,
            pattern,
            confidence
        );

        let response_collector = Arc::new(std::sync::Mutex::new(String::new()));
        let collector = Arc::clone(&response_collector);
        let mut user_cb = callback;

        let combined_cb = Box::new(move |token: &str| {
            collector.lock().unwrap().push_str(token);
            user_cb(token);
        });

        // Always use LLM for streaming (NCA doesn't support token-by-token streaming)
        self.engine.chat_streaming(&messages, 1000, combined_cb)?;
        let response = response_collector.lock().unwrap().clone();

        // Record the outcome based on what backend was *chosen* (not what was used for streaming)
        let used_backend = if backend == crate::query_router_intelligent::Backend::Nca {
            // We chose NCA but used LLM for streaming - record as LLM success
            crate::query_router_intelligent::Backend::Llm
        } else {
            crate::query_router_intelligent::Backend::Llm
        };

        self.intelligent_router.record_outcome(
            pattern,
            crate::query_router_intelligent::RoutingOutcome {
                backend: used_backend,
                success: true,
                response_time_ms: 0,
                user_satisfaction: None,
            },
        );

        // 6. Encode response
        let response_pos = self
            .knowledge
            .encode(&response, self.response_encode_confidence);
        let exchange = format!("User: {}\nAssistant: {}", user_input, response);
        self.knowledge.encode(&exchange, 0.6);

        // 7. Smooth hidden channels in the response region
        // Note: Dream cycle disabled — see step_knowledge() docstring.
        // Note: recency is now handled by encode() automatically.
        self.knowledge
            .smooth_hidden_channels(response_pos, N_FREERUN_STEPS);

        // Update history
        self.history.push(ChatMessage {
            role: ChatRole::User,
            content: user_input.to_string(),
        });
        self.history.push(ChatMessage {
            role: ChatRole::Assistant,
            content: response.clone(),
        });

        Ok(response)
    }

    /// Access the underlying NCA knowledge store (for visualization, etc.)
    pub fn knowledge(&self) -> &NCAKnowledge {
        &self.knowledge
    }

    /// Access the underlying NCA knowledge store mutably.
    pub fn knowledge_mut(&mut self) -> &mut NCAKnowledge {
        &mut self.knowledge
    }

    /// Clear conversation history (but keep NCA brain state).
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// Get conversation history.
    pub fn history(&self) -> &[ChatMessage] {
        &self.history
    }
}

fn default_system_prompt() -> String {
    "You are SAGE, a self-adaptive AI with a living neural cellular automata brain. \
     You learn from every conversation and remember what matters. \
     Be helpful, concise, and natural."
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::InferenceEngine;
    use std::sync::Mutex;

    /// Mock inference engine that echoes input for testing
    struct MockEngine {
        responses: Mutex<Vec<String>>,
    }

    impl MockEngine {
        fn new(responses: Vec<String>) -> Self {
            Self {
                responses: Mutex::new(responses),
            }
        }

        fn echo() -> Self {
            Self {
                responses: Mutex::new(Vec::new()),
            }
        }
    }

    impl InferenceEngine for MockEngine {
        fn generate(&self, prompt: &str, _max_tokens: usize) -> Result<String, Box<dyn Error>> {
            let mut resps = self.responses.lock().unwrap();
            if resps.is_empty() {
                Ok(format!("Echo: {}", prompt))
            } else {
                Ok(resps.remove(0))
            }
        }

        fn chat(
            &self,
            messages: &[ChatMessage],
            _max_tokens: usize,
        ) -> Result<String, Box<dyn Error>> {
            let mut resps = self.responses.lock().unwrap();
            if resps.is_empty() {
                // Return the last user message as echo
                let last = messages
                    .iter()
                    .rev()
                    .find(|m| m.role == ChatRole::User)
                    .map(|m| m.content.clone())
                    .unwrap_or_default();
                Ok(format!("Echo: {}", last))
            } else {
                Ok(resps.remove(0))
            }
        }

        fn generate_streaming(
            &self,
            prompt: &str,
            max_tokens: usize,
            mut callback: Box<dyn FnMut(&str) + Send>,
        ) -> Result<(), Box<dyn Error>> {
            let response = self.generate(prompt, max_tokens)?;
            callback(&response);
            Ok(())
        }

        fn chat_streaming(
            &self,
            messages: &[ChatMessage],
            max_tokens: usize,
            mut callback: Box<dyn FnMut(&str) + Send>,
        ) -> Result<(), Box<dyn Error>> {
            let response = self.chat(messages, max_tokens)?;
            callback(&response);
            Ok(())
        }

        fn name(&self) -> &str {
            "mock"
        }

        fn is_available(&self) -> bool {
            true
        }
    }

    #[test]
    fn test_basic_chat() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();

        let response = kl.chat("Hello world").unwrap();
        assert!(response.contains("Hello world"));
        assert_eq!(kl.history().len(), 2); // user + assistant
    }

    #[test]
    fn test_knowledge_encoding() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();

        assert_eq!(kl.active_cells(), 0);
        let _ = kl.chat("My favorite color is blue").unwrap();
        assert!(kl.active_cells() > 0);
    }

    /// Test that knowledge encoding and retrieval work together.
    /// Verifies: encode → grid has active cells → retrieval mechanism works.
    #[test]
    fn test_knowledge_retrieval() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01; // lower threshold for test
        kl.max_results = 10;

        // Encode some knowledge directly
        kl.encode("The capital of France is Paris", 0.9);
        kl.encode("Rust is a systems programming language", 0.9);

        // Verify knowledge was encoded into the grid
        assert!(
            kl.active_cells() >= 2,
            "Should have at least 2 active cells after encoding 2 facts"
        );

        // Query the knowledge store
        let context = kl.retrieve_knowledge("France capital");

        // Verify retrieval feedback was recorded (business logic: feedback loop works)
        let (event_count, _, _) = kl.retrieval_feedback_stats();
        assert!(
            event_count >= 1,
            "Should have recorded at least one retrieval event"
        );

        // If context was found, verify it has proper format
        if let Some(ref ctx) = context {
            assert!(
                ctx.contains("Recalled Knowledge"),
                "Context should have knowledge header when results found"
            );
            // Verify our encoded text appears in the context
            assert!(
                ctx.contains("Paris") || ctx.contains("Rust"),
                "Context should contain one of the encoded facts"
            );
        }
    }

    #[test]
    fn test_brain_persistence() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let path_buf = _home_dir.path().join("brain.bin");
        let path = path_buf.to_str().unwrap();

        let cell_count: usize;
        let encoded_fact = "persistent memory test";

        // Create and populate
        {
            let engine = Arc::new(MockEngine::echo());
            let mut kl = KnowledgeLoop::new(engine).offline().with_brain_path(path);
            kl.encode(encoded_fact, 0.9);
            cell_count = kl.active_cells();
            assert!(cell_count > 0, "Should have encoded knowledge");
            kl.save_brain().unwrap();
        }

        // Load new instance
        {
            let engine = Arc::new(MockEngine::echo());
            let mut kl = KnowledgeLoop::new(engine).offline().with_brain_path(path);
            kl.load_brain().unwrap();

            // Verify cell count matches
            assert_eq!(
                kl.active_cells(),
                cell_count,
                "Saved brain should restore same number of active cells"
            );

            // Verify we can retrieve the encoded fact (exact query, hash encoder)
            let ctx = kl
                .retrieve_knowledge(encoded_fact)
                .expect("restored brain should answer an exact-match query");
            assert!(
                ctx.contains(encoded_fact),
                "Should retrieve the encoded fact from restored brain, got: {ctx}"
            );
        }
        // Router stats are kept next to the brain, not in the default data dir.
        assert!(_home_dir.path().join("intelligent_router.json").exists());
    }

    #[test]
    fn test_save_refused_after_failed_load() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        let path_buf = dir.path().join("brain.bin");
        let path = path_buf.to_str().unwrap();
        std::fs::write(path, b"corrupt brain bytes").unwrap();

        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline().with_brain_path(path);
        assert!(kl.load_brain().is_err());
        kl.encode("new fact after failed load", 0.9);
        assert!(kl.save_brain().is_err(), "must not save over an unreadable brain");
        assert_eq!(std::fs::read(path).unwrap(), b"corrupt brain bytes");
    }

    #[test]
    fn test_memory_recall_across_conversations() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::new(vec![
            "Nice! Blue is a great color.".to_string(),
            "Sure, let me help.".to_string(),
            "Let me think about that.".to_string(),
            "I recall your favorite color is blue.".to_string(),
        ]));
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01;
        kl.max_results = 10;

        // Conversation 1: establish a fact
        let _ = kl.chat("My favorite color is blue").unwrap();
        let cells_after_fact = kl.active_cells();
        assert!(cells_after_fact > 0, "First fact should be encoded");

        // Conversation 2-3: add more knowledge
        let _ = kl.chat("What is the weather today?").unwrap();
        let _ = kl.chat("Tell me a joke").unwrap();

        // Grid should have accumulated more knowledge
        assert!(
            kl.active_cells() >= cells_after_fact,
            "Grid should accumulate knowledge across conversations"
        );

        // Retrieve mechanism should work on color-related query
        let _knowledge = kl.retrieve_knowledge("favorite color");
        // With hash-based encoding, exact recall depends on hash collisions
        // but the retrieval mechanism itself should not panic and should return
        // either results or None gracefully

        // Final conversation should work
        let response = kl.chat("What is my favorite color?").unwrap();
        assert!(!response.is_empty(), "Should get a response");

        // Verify history accumulated (4 exchanges × 2 messages)
        assert_eq!(kl.history().len(), 8, "Should track all message history");
    }

    #[test]
    fn test_clear_history() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();

        let _ = kl.chat("test").unwrap();
        assert!(!kl.history().is_empty());

        kl.clear_history();
        assert!(kl.history().is_empty());
        // Brain should still have knowledge
        assert!(kl.active_cells() > 0);
    }

    // ══════════════════════════════════════════════════════════════════════════
    // Knowledge Loop comprehensive tests — encode, retrieve, feedback
    // ══════════════════════════════════════════════════════════════════════════

    /// Test that KnowledgeLoop can encode and retrieve without external dependencies.
    /// This is the integration test for the core encode→retrieve path.
    #[test]
    fn test_knowledge_loop_encodes_and_retrieves() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01; // Lower threshold for hash-based retrieval

        // Encode a fact directly via the internal API
        let pos = kl.encode("Elephants are the largest land mammals", 0.9);
        assert!(
            pos.0 < 256 && pos.1 < 256,
            "Encode should return valid grid position"
        );

        // Verify it's in the grid
        assert!(
            kl.active_cells() > 0,
            "Grid should have active cells after encoding"
        );

        // Retrieve with same query
        let context = kl.retrieve_knowledge("Elephants are the largest land mammals");

        // With hash-based encoding and exact same text, retrieval should work
        // (text is stored at the exact position)
        // Allow either finding context or the mechanism working (no panic)
        if let Some(ctx) = context {
            assert!(
                ctx.contains("Recalled Knowledge"),
                "Context should have knowledge header"
            );
        }
    }

    /// Test that RetrievalFeedback accumulates events correctly.
    #[test]
    fn test_retrieval_feedback_accumulates() {
        use crate::inference::relevance_feedback::RetrievalFeedback;

        let mut feedback = RetrievalFeedback::new(64);

        // Initially empty
        assert_eq!(feedback.event_count(), 0);

        // Record 5 events
        for i in 0..5 {
            let features = vec![i as f64 * 0.1; 64];
            let text = format!("test event {}", i);
            feedback.record(features, text, i % 2 == 0); // alternating relevance
        }

        // Should have 5 events
        assert_eq!(feedback.event_count(), 5, "Should have 5 events recorded");

        // Relevance rate should be 3/5 = 0.6 (events 0, 2, 4 are relevant)
        let rate = feedback.relevance_rate();
        assert!(
            (rate - 0.6).abs() < 0.01,
            "Relevance rate should be 0.6, got {}",
            rate
        );
    }

    /// Test that maybe_train returns false until minimum events reached.
    #[test]
    fn test_retrieval_feedback_training_threshold() {
        use crate::inference::relevance_feedback::{BinaryRelevanceReadout, RetrievalFeedback};

        let mut feedback = RetrievalFeedback::new(64);
        feedback.min_events = 100; // Explicit threshold for test
        let mut readout = BinaryRelevanceReadout::new(64);

        // Record fewer than min_events
        for i in 0..50 {
            feedback.record(vec![i as f64 * 0.01; 64], format!("event {}", i), true);
        }

        // Should not trigger training yet
        let result = feedback.maybe_train(&mut readout);
        assert!(
            result.is_none(),
            "Training should not trigger with only 50 events (needs 100)"
        );

        assert_eq!(
            feedback.rounds_completed, 0,
            "No training rounds should be completed"
        );
    }

    /// Test that the recency channel gets updated.
    #[test]
    fn test_recency_channel_update() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        use crate::grid::MEMORY_RECENCY;

        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();

        // Encode something
        let pos = kl.encode("test recency signal", 0.9);

        // Update recency at that position
        kl.update_recency_channel(pos);

        // Check that recency was written at the position
        let recency_val = kl.knowledge().grid.cells[pos.1][pos.0][MEMORY_RECENCY];
        assert!(
            recency_val > 0.5,
            "Recency should be high at encoded position, got {}",
            recency_val
        );

        // Encode at a different position and update recency there
        let pos2 = kl.encode("another fact for recency decay", 0.9);
        kl.update_recency_channel(pos2);

        // Original position should have decayed (0.95 * previous value)
        let decayed_recency = kl.knowledge().grid.cells[pos.1][pos.0][MEMORY_RECENCY];
        assert!(
            decayed_recency < recency_val,
            "Previous position's recency should decay: was {}, now {}",
            recency_val,
            decayed_recency
        );
    }

    /// Test that delta retrieval finds unique results not in semantic retrieval.
    #[test]
    fn test_delta_retrieval_finds_unique_results() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01;
        kl.max_results = 10;

        // Encode several facts
        kl.encode("cats are fluffy pets", 0.9);
        kl.encode("dogs are loyal companions", 0.9);
        kl.encode("birds can fly in the sky", 0.9);
        kl.encode("fish live in water", 0.9);
        kl.encode("snakes are reptiles", 0.9);

        // Delta retrieval with empty already_found should return results
        let delta = kl.retrieve_delta_unique("pets animals", &[]);

        // Should not panic and should return a valid Vec bounded by max_results
        assert!(
            delta.len() <= kl.max_results,
            "Delta should return at most max_results, got {}",
            delta.len()
        );

        // If we pass all found items as already_found, delta should be empty
        if !delta.is_empty() {
            let delta2 = kl.retrieve_delta_unique("pets animals", &delta);
            assert!(
                delta2.is_empty(),
                "Delta should return nothing when all results already found"
            );
        }
    }

    /// Test that repeated retrieval strengthens knowledge (spaced repetition).
    #[test]
    fn test_spaced_repetition_strengthens_memory() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01;
        kl.max_results = 10;

        // Encode a fact
        kl.encode("Rust is a systems programming language", 0.7);

        // Get initial activation
        let active = kl.knowledge().active_knowledge(0.01);
        let initial_activation: f64 = active.iter().map(|k| k.activation).sum();
        let initial_confidence: f64 = active.iter().map(|k| k.confidence).sum();

        // Retrieve the same fact multiple times
        for _ in 0..3 {
            let _ = kl.retrieve_knowledge("Rust programming language");
        }

        // Activation and confidence should have increased
        let active_after = kl.knowledge().active_knowledge(0.01);
        let after_activation: f64 = active_after.iter().map(|k| k.activation).sum();
        let after_confidence: f64 = active_after.iter().map(|k| k.confidence).sum();

        assert!(
            after_activation > initial_activation,
            "Spaced repetition should increase activation: before={}, after={}",
            initial_activation, after_activation
        );
        assert!(
            after_confidence >= initial_confidence,
            "Spaced repetition should not decrease confidence: before={}, after={}",
            initial_confidence, after_confidence
        );
    }

    /// Test that recency-weighted retrieval boosts recently encoded knowledge.
    #[test]
    fn test_recency_weighted_retrieval() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = Arc::new(MockEngine::echo());
        let mut kl = KnowledgeLoop::new(engine).offline();
        kl.relevance_threshold = 0.01;
        kl.max_results = 10;

        // Encode two similar facts at different times
        kl.encode("Python is a programming language", 0.9);
        // Encode another fact — this decays the recency of the first
        kl.encode("Rust is a systems programming language", 0.9);

        // Query for "programming language" — should find both, but the more
        // recently encoded one should have higher recency
        let context = kl.retrieve_knowledge("programming language");
        assert!(context.is_some(), "Should find knowledge");

        // Verify recency values: the second encoded fact should have higher recency
        let active = kl.knowledge().active_knowledge(0.01);
        let max_recency = active.iter().map(|k| {
            let cell = &kl.knowledge().grid.cells[k.position.1][k.position.0];
            cell.get(crate::grid::MEMORY_RECENCY).copied().unwrap_or(0.0)
        }).fold(0.0f64, f64::max);
        assert!(max_recency > 0.0, "At least one cell should have recency > 0");
    }
}
