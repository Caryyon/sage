//! Distributed Knowledge Module
//!
//! NCA-based knowledge storage for decentralized AI. The NCA grid IS the knowledge store.
//! Each node runs locally, learns from interactions, and shares knowledge across a network.
//!
//! ## Channel Layout (38 total)
//! - Channels 0-15: Self-organization (existing NCA behavior)
//! - Channels 16-19: Pattern conditioning (one-hot)
//! - Channels 20-21: Environment (food, toxin)
//! - Channels 22-25: Memory (attention/gate/value/recency)
//! - Channels 26-33: Knowledge (6 embedding slots + activation + confidence)
//! - Channels 34-35: Communication (sync state + node ID)
//! - Channels 36-37: Metadata (legacy timestamp + confidence)

pub mod attention_decoder;
/// Research only (sage-brain-train / sage-learn / sage-predict).
#[cfg(feature = "research")]
pub mod brain_processor;
pub mod decoder;
pub mod embedder;
pub mod encoder;
pub mod text_store;

#[cfg(test)]
mod property_tests;

use crate::grid::{
    Grid, COMM_NODE_ID, COMM_SYNC_STATE, GRID_SIZE, KNOWLEDGE_ACTIVATION, KNOWLEDGE_CHANNELS_START,
    KNOWLEDGE_CONFIDENCE, NUM_CHANNELS, NUM_KNOWLEDGE_CHANNELS,
};
use decoder::{scan_active_knowledge, KnowledgeActivation};
use encoder::{encode_text, write_knowledge, EncoderConfig};
pub use encoder::{encode_text_with_projection, projection_weights_path, LinearProjection};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
pub use text_store::{default_text_store_path, TextStore};

// ── Retrieval Quality Metrics ──────────────────────────────────────────────

/// Atomic counters tracking retrieval quality over the lifetime of a knowledge store.
///
/// # Definitions
/// - **query**: every call to `NCAKnowledge::query()`
/// - **hit**: a query that returned ≥1 result with relevance > 0.3 and text present
/// - **miss**: a query that returned nothing useful (empty or all below threshold)
/// - Relevance buckets: \[0,0.3), \[0.3,0.6), \[0.6,0.8), \[0.8,1.0\]
#[derive(Debug, Default)]
pub struct RetrievalStats {
    /// Total calls to `query()`
    pub total_queries: AtomicU64,
    /// Queries returning ≥1 useful result (relevance > 0.3, text present)
    pub hits: AtomicU64,
    /// Queries returning nothing useful
    pub misses: AtomicU64,
    /// Relevance bucket \[0, 0.3) — low relevance results observed
    pub relevance_low: AtomicU64,
    /// Relevance bucket \[0.3, 0.6) — medium relevance
    pub relevance_mid: AtomicU64,
    /// Relevance bucket \[0.6, 0.8) — good relevance
    pub relevance_good: AtomicU64,
    /// Relevance bucket \[0.8, 1.0\] — excellent relevance
    pub relevance_excellent: AtomicU64,
    /// Sum of top-result relevance scores × 1_000_000 (for mean computation)
    pub relevance_sum_scaled: AtomicU64,
}

impl RetrievalStats {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Record one query result set. `results` is the full ranked result list.
    pub fn record(&self, results: &[KnowledgeActivation]) {
        self.total_queries.fetch_add(1, Ordering::Relaxed);

        let useful: Vec<_> = results
            .iter()
            .filter(|r| r.text.is_some() && r.relevance > 0.3)
            .collect();

        if useful.is_empty() {
            self.misses.fetch_add(1, Ordering::Relaxed);
        } else {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }

        // Bucket all returned results by relevance
        for r in results {
            let bucket = if r.relevance < 0.3 {
                &self.relevance_low
            } else if r.relevance < 0.6 {
                &self.relevance_mid
            } else if r.relevance < 0.8 {
                &self.relevance_good
            } else {
                &self.relevance_excellent
            };
            bucket.fetch_add(1, Ordering::Relaxed);
        }

        // Track mean top-result relevance
        if let Some(top) = results.first() {
            let scaled = (top.relevance.clamp(0.0, 1.0) * 1_000_000.0) as u64;
            self.relevance_sum_scaled
                .fetch_add(scaled, Ordering::Relaxed);
        }
    }

    /// Hit rate in [0, 1].  Returns 0.0 if no queries yet.
    pub fn hit_rate(&self) -> f64 {
        let total = self.total_queries.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        self.hits.load(Ordering::Relaxed) as f64 / total as f64
    }

    /// Mean relevance of the top result across all queries (0.0 if none).
    pub fn mean_top_relevance(&self) -> f64 {
        let total = self.total_queries.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        self.relevance_sum_scaled.load(Ordering::Relaxed) as f64 / (total as f64 * 1_000_000.0)
    }

    /// Human-readable one-liner for logs / TUI.
    pub fn summary(&self) -> String {
        format!(
            "queries={} hit_rate={:.1}% mean_top_rel={:.3} [low={} mid={} good={} exc={}]",
            self.total_queries.load(Ordering::Relaxed),
            self.hit_rate() * 100.0,
            self.mean_top_relevance(),
            self.relevance_low.load(Ordering::Relaxed),
            self.relevance_mid.load(Ordering::Relaxed),
            self.relevance_good.load(Ordering::Relaxed),
            self.relevance_excellent.load(Ordering::Relaxed),
        )
    }
}

// ── Brain file versioning ──────────────────────────────────────────────────

/// Current brain file schema version.
/// v1: raw grid, no header
/// v2: BrainHeader + grid (basic versioning)
/// v3: channel partitioning (24 shared + 8 private)
pub const BRAIN_VERSION: u32 = 4;
/// Magic bytes identifying a SAGE brain file.
pub const BRAIN_MAGIC: [u8; 4] = *b"SAGE";

/// Header written at the start of every brain.bin file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrainHeader {
    /// Magic bytes – must be `b"SAGE"`.
    pub magic: [u8; 4],
    /// Schema version (currently 2).
    pub version: u32,
    /// Grid width/height when this file was written.
    pub grid_size: u32,
    /// Number of channels per cell.
    pub channels: u32,
    /// Unix timestamp (seconds) when the brain was first created.
    pub created_at: u64,
    /// 32-byte node identity (SHA-256 or random).
    pub node_id: [u8; 32],
}

impl BrainHeader {
    /// Build a new header for the current runtime parameters.
    pub fn new(grid_size: usize, channels: usize, node_id: [u8; 32]) -> Self {
        let created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            magic: BRAIN_MAGIC,
            version: BRAIN_VERSION,
            grid_size: grid_size as u32,
            channels: channels as u32,
            created_at,
            node_id,
        }
    }

    /// Byte-size of the serialized header (bincode, fixed).
    pub fn serialized_size() -> usize {
        // 4 + 4 + 4 + 4 + 8 + 32 = 56, but bincode adds length prefixes
        // We use bincode::serialized_size for accuracy.
        bincode::serialized_size(&BrainHeader {
            magic: BRAIN_MAGIC,
            version: 0,
            grid_size: 0,
            channels: 0,
            created_at: 0,
            node_id: [0u8; 32],
        })
        .unwrap_or(64) as usize
    }
}

/// Migrate a v1 grid (assumed 32×32) to a v2 grid of `target_size`.
/// Uses bilinear interpolation to expand cell values.
pub fn migrate_v1_to_v2(old_grid: &Grid, target_size: usize) -> Grid {
    let old_w = old_grid.width;
    let old_h = old_grid.height;
    let mut new_grid = Grid::new(target_size, target_size);

    for ny in 0..target_size {
        for nx in 0..target_size {
            // Map new coords back to old grid (normalized)
            let src_x = (nx as f64 / target_size as f64) * old_w as f64;
            let src_y = (ny as f64 / target_size as f64) * old_h as f64;

            let x0 = (src_x.floor() as usize).min(old_w.saturating_sub(1));
            let y0 = (src_y.floor() as usize).min(old_h.saturating_sub(1));
            let x1 = (x0 + 1).min(old_w.saturating_sub(1));
            let y1 = (y0 + 1).min(old_h.saturating_sub(1));

            let fx = src_x - x0 as f64;
            let fy = src_y - y0 as f64;

            let num_ch = old_grid.cells[0][0].len().min(new_grid.cells[0][0].len());
            for ch in 0..num_ch {
                let v00 = old_grid.cells[y0][x0][ch];
                let v10 = old_grid.cells[y0][x1][ch];
                let v01 = old_grid.cells[y1][x0][ch];
                let v11 = old_grid.cells[y1][x1][ch];
                let val = v00 * (1.0 - fx) * (1.0 - fy)
                    + v10 * fx * (1.0 - fy)
                    + v01 * (1.0 - fx) * fy
                    + v11 * fx * fy;
                new_grid.cells[ny][nx][ch] = val;
            }
        }
    }
    new_grid
}

/// Trait for knowledge storage operations on an NCA grid
pub trait KnowledgeStore {
    /// Encode text into the grid's knowledge channels
    fn encode(&mut self, text: &str, confidence: f64) -> (usize, usize);

    /// Query the grid for knowledge matching the given text
    fn query(&self, query: &str, max_results: usize) -> Vec<KnowledgeActivation>;

    /// Merge another grid's knowledge into this one
    fn merge(&mut self, other: &Grid, merge_strength: f64);

    /// Compute a delta between this grid and another (for sync)
    fn diff(&self, other: &Grid) -> GridDelta;

    /// Apply a delta to this grid
    fn apply_delta(&mut self, delta: &GridDelta);

    /// Save grid state to disk
    fn save(&self, path: &str) -> Result<(), String>;

    /// Load grid state from disk
    fn load(&mut self, path: &str) -> Result<(), String>;
}

/// Delta between two grid states, for efficient network sync
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GridDelta {
    /// Changed cells: (x, y, channel_values for knowledge/comm/meta channels only)
    pub changes: Vec<CellDelta>,
    /// Source node identifier
    pub source_node: f64,
    /// Timestamp of this delta
    pub timestamp: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CellDelta {
    pub x: usize,
    pub y: usize,
    pub values: Vec<f64>,
}

/// NCA-based knowledge store implementation
pub struct NCAKnowledge {
    pub grid: Grid,
    pub config: EncoderConfig,
    pub node_id: f64,
    pub text_store: TextStore,
    timestamp_counter: f64,
    /// Shared retrieval quality counters.  Clone the `Arc` to read metrics from another thread.
    pub retrieval_stats: Arc<RetrievalStats>,
}

impl Default for NCAKnowledge {
    fn default() -> Self {
        Self::new()
    }
}

impl NCAKnowledge {
    pub fn new() -> Self {
        Self {
            grid: Grid::new(GRID_SIZE, GRID_SIZE),
            config: EncoderConfig::default(),
            node_id: 0.0,
            text_store: TextStore::new(),
            timestamp_counter: 0.0,
            retrieval_stats: RetrievalStats::new(),
        }
    }

    /// Return a clone of the `Arc<RetrievalStats>` so callers (e.g. TUI) can
    /// read live metrics without holding a lock on the whole knowledge store.
    pub fn stats_handle(&self) -> Arc<RetrievalStats> {
        Arc::clone(&self.retrieval_stats)
    }

    pub fn with_node_id(mut self, node_id: f64) -> Self {
        self.node_id = node_id;
        self
    }

    pub fn with_grid(mut self, grid: Grid) -> Self {
        self.grid = grid;
        self
    }

    /// Use the deterministic hash encoder (`ollama_url = None`): no Ollama calls, no
    /// fastembed model download, no learned projection read from the data dir.
    /// Same input → same grid, on any machine. Tests and offline tools use this.
    pub fn offline(mut self) -> Self {
        self.config.ollama_url = None;
        self
    }

    fn next_timestamp(&mut self) -> f64 {
        self.timestamp_counter += 0.001;
        // Normalize to [0, 1] using sigmoid-like wrapping
        self.timestamp_counter % 1.0
    }

    /// Get all active knowledge cells above a threshold
    pub fn active_knowledge(&self, min_activation: f64) -> Vec<KnowledgeActivation> {
        scan_active_knowledge(&self.grid, min_activation)
    }

    /// Decay all knowledge activations (call periodically)
    pub fn decay_knowledge(&mut self, decay_rate: f64) {
        let factor = 1.0 - decay_rate.clamp(0.0, 1.0);
        for y in 0..self.grid.height {
            for x in 0..self.grid.width {
                self.grid.cells[y][x][KNOWLEDGE_ACTIVATION] *= factor;
                // Don't decay embedding or metadata — those persist
            }
        }
    }

    /// Run freerun repair steps on a region of the grid.
    ///
    /// Based on rNCA (Silbernagel et al., 2025): NCA self-repair dynamics
    /// consolidate knowledge and prevent semantic drift after encoding.
    ///
    /// This lets the grid "settle" its activation patterns via local
    /// Smooth hidden channels in a region of the grid.
    ///
    /// Applies diffusion to hidden channels (4..16) in a region; knowledge
    /// channels are preserved. This is trivial smoothing, not learned NCA.
    ///
    /// # Arguments
    /// * `center` - (x, y) coordinates of the smoothing region center
    /// * `steps` - Number of smoothing iterations to run
    pub fn smooth_hidden_channels(&mut self, center: (usize, usize), steps: usize) {
        const DEFAULT_RADIUS: usize = 8;
        self.grid
            .smooth_hidden_channels(center.0, center.1, DEFAULT_RADIUS, steps);
    }

    /// Merge another knowledge store's grid AND text store into this one.
    ///
    /// This is the full merge — unlike `merge()` (which only merges grid
    /// channels), this also transfers text store entries from the other store.
    /// Without text store transfer, merged knowledge is unretrievable because
    /// the grid has embeddings but no text to return.
    ///
    /// Uses collision-aware placement: when both cells are occupied, the
    /// incoming knowledge is placed at a nearby empty cell instead of
    /// blending (which destroys both entries).
 pub fn merge_with_text(&mut self, other: &NCAKnowledge, merge_strength: f64) {
        // Snapshot self's active cells before merge, so we can detect relocated knowledge.
        let mut self_active_before: std::collections::HashSet<(usize, usize)> =
            std::collections::HashSet::new();
        for y in 0..self.grid.height {
            for x in 0..self.grid.width {
                if self.grid.cells[y][x][KNOWLEDGE_ACTIVATION] >= 0.05 {
                    self_active_before.insert((x, y));
                }
            }
        }

        // First, merge the grid (handles embedding placement + collision avoidance)
        self.merge(&other.grid, merge_strength);

        // Then, merge the text store. Two cases:
        // 1. Cells that were active in other and are now active in self at the same
        //    position — copy text directly.
        // 2. Cells that are newly active in self but NOT in the original self —
        //    these are deferred/relocated items from collision-aware merge.
        //    Find their source by matching against other's nearest active cell.
        for y in 0..other.grid.height {
            for x in 0..other.grid.width {
                let other_act = other.grid.cells[y][x][KNOWLEDGE_ACTIVATION];
                if other_act >= 0.05 {
                    // Case 1: text at same position
                    if self.text_store.peek(x, y).is_none() {
                        if let Some(text) = other.text_store.peek(x, y) {
                            self.text_store.insert(x, y, text.to_string());
                        }
                    }
                }
            }
        }

        // Case 2: For newly active cells in self that weren't active before merge,
        // try to find their text from other's nearest active cell.
        // This handles deferred/relocated items from collision-aware merge.
        for y in 0..self.grid.height {
            for x in 0..self.grid.width {
                let self_act_now = self.grid.cells[y][x][KNOWLEDGE_ACTIVATION];
                if self_act_now >= 0.05 && !self_active_before.contains(&(x, y)) {
                    // This cell was activated by the merge — try to find text.
                    if self.text_store.peek(x, y).is_none() {
                        // Search for the nearest active cell in other that has text
                        let search_radius = 25;
                        let mut best: Option<(usize, usize, f64)> = None;
                        for dy in -search_radius..=search_radius {
                            for dx in -search_radius..=search_radius {
                                let ox = ((x as i32 + dx).rem_euclid(other.grid.width as i32)) as usize;
                                let oy = ((y as i32 + dy).rem_euclid(other.grid.height as i32)) as usize;
                                let other_act = other.grid.cells[oy][ox][KNOWLEDGE_ACTIVATION];
                                if other_act >= 0.05 {
                                    if let Some(text) = other.text_store.peek(ox, oy) {
                                        if !text.is_empty() {
                                            let dist = ((dx * dx + dy * dy) as f64).sqrt();
                                            if best.is_none() || dist < best.unwrap().2 {
                                                best = Some((ox, oy, dist));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some((ox, oy, _)) = best {
                            if let Some(text) = other.text_store.peek(ox, oy) {
                                self.text_store.insert(x, y, text.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
}

impl KnowledgeStore for NCAKnowledge {
    fn encode(&mut self, text: &str, confidence: f64) -> (usize, usize) {
        let features = encode_text(text, &self.config);
        let ts = self.next_timestamp();
        let pos = write_knowledge(&mut self.grid, &features, confidence, ts, &self.config);
        // Store original text for later retrieval
        self.text_store.insert(pos.0, pos.1, text.to_string());
        // Update recency channel: decay all existing + set new position to 1.0
        for y in 0..self.grid.height {
            for x in 0..self.grid.width {
                self.grid.cells[y][x][crate::grid::MEMORY_RECENCY] *= 0.95;
            }
        }
        self.grid.cells[pos.1][pos.0][crate::grid::MEMORY_RECENCY] = 1.0;
        // Update daily stats counter
        update_daily_stats();
        pos
    }

    fn query(&self, query: &str, max_results: usize) -> Vec<KnowledgeActivation> {
        let results = decoder::query_knowledge_with_text(
            &self.grid,
            query,
            &self.config,
            max_results,
            Some(&self.text_store),
        );
        self.retrieval_stats.record(&results);
        results
    }

    fn merge(&mut self, other: &Grid, merge_strength: f64) {
        let s = merge_strength.clamp(0.0, 1.0);
        let collision_threshold = 0.3;
        let mut deferred: Vec<(usize, usize, [f64; NUM_KNOWLEDGE_CHANNELS])> = Vec::new();

        for y in 0..self.grid.height.min(other.height) {
            for x in 0..self.grid.width.min(other.width) {
                let other_act = other.cells[y][x][KNOWLEDGE_ACTIVATION];
                let self_act = self.grid.cells[y][x][KNOWLEDGE_ACTIVATION];

                // Skip if other cell is empty
                if other_act < 0.05 {
                    continue;
                }

                if self_act < 0.05 {
                    // Self cell is empty — copy directly from other
                    for slot in 0..NUM_KNOWLEDGE_CHANNELS {
                        let ch = KNOWLEDGE_CHANNELS_START + slot;
                        self.grid.cells[y][x][ch] = other.cells[y][x][ch];
                    }
                } else if other_act > self_act + collision_threshold {
                    // Both cells occupied and other has significantly higher activation.
                    // This is a collision — blending would destroy both pieces of knowledge.
                    // Defer: place at a secondary position later.
                    let mut embed = [0.0f64; NUM_KNOWLEDGE_CHANNELS];
                    for slot in 0..NUM_KNOWLEDGE_CHANNELS {
                        let ch = KNOWLEDGE_CHANNELS_START + slot;
                        embed[slot] = other.cells[y][x][ch];
                    }
                    deferred.push((x, y, embed));
                } else {
                    // Both occupied, similar activation — blend cautiously.
                    // Only blend embedding slots, preserving self's text store mapping.
                    for slot in 0..NUM_KNOWLEDGE_CHANNELS {
                        let ch = KNOWLEDGE_CHANNELS_START + slot;
                        self.grid.cells[y][x][ch] =
                            self.grid.cells[y][x][ch] * (1.0 - s * 0.5) + other.cells[y][x][ch] * s * 0.5;
                    }
                    // Take max activation and confidence
                    self.grid.cells[y][x][KNOWLEDGE_ACTIVATION] =
                        self_act.max(other_act * s);
                    self.grid.cells[y][x][KNOWLEDGE_CONFIDENCE] = self.grid.cells[y][x]
                        [KNOWLEDGE_CONFIDENCE]
                        .max(other.cells[y][x][KNOWLEDGE_CONFIDENCE] * s);
                }
            }
        }

        // Place deferred collision items at secondary positions
        for (ox, oy, embed) in &deferred {
            let ox = *ox;
            let oy = *oy;
            // Try nearby cells in a spiral pattern
            let mut placed = false;
            for radius in 1..=20 {
                for dy in -(radius as i32)..=(radius as i32) {
                    for dx in -(radius as i32)..=(radius as i32) {
                        if dx.abs() + dy.abs() != radius {
                            continue; // only check ring at this radius
                        }
                        let nx = ((ox as i32 + dx).rem_euclid(self.grid.width as i32)) as usize;
                        let ny = ((oy as i32 + dy).rem_euclid(self.grid.height as i32)) as usize;
                        let target_act = self.grid.cells[ny][nx][KNOWLEDGE_ACTIVATION];
                        if target_act < 0.05 {
                            // Found an empty cell — place the deferred knowledge here
                            for (slot, val) in embed.iter().enumerate() {
                                let ch = KNOWLEDGE_CHANNELS_START + slot;
                                self.grid.cells[ny][nx][ch] = *val;
                            }
                            // Copy text store entry from other if available
                            if let Some(text) = self.text_store.peek(ox, oy) {
                                self.text_store.insert(nx, ny, text.to_string());
                            }
                            placed = true;
                            break;
                        }
                    }
                    if placed { break; }
                }
                if placed { break; }
            }
            // If no empty cell found, fall back to blending at original position
            if !placed {
                for (slot, val) in embed.iter().enumerate() {
                    let ch = KNOWLEDGE_CHANNELS_START + slot;
                    self.grid.cells[oy][ox][ch] =
                        self.grid.cells[oy][ox][ch] * 0.5 + val * 0.5;
                }
            }
        }
    }

    fn diff(&self, other: &Grid) -> GridDelta {
        let mut changes = Vec::new();
        let threshold = 0.01;

        // channels: all NUM_KNOWLEDGE_CHANNELS knowledge + 2 comm
        let total_ch = NUM_KNOWLEDGE_CHANNELS + 2;
        let mut channels = vec![0usize; total_ch];
        for (i, ch) in channels.iter_mut().enumerate().take(NUM_KNOWLEDGE_CHANNELS) {
            *ch = KNOWLEDGE_CHANNELS_START + i;
        }
        channels[NUM_KNOWLEDGE_CHANNELS] = COMM_SYNC_STATE;
        channels[NUM_KNOWLEDGE_CHANNELS + 1] = COMM_NODE_ID;

        for y in 0..self.grid.height.min(other.height) {
            for x in 0..self.grid.width.min(other.width) {
                let mut has_diff = false;
                let mut values = vec![0.0f64; total_ch];
                for (i, &ch) in channels.iter().enumerate() {
                    let diff = self.grid.cells[y][x][ch] - other.cells[y][x][ch];
                    if diff.abs() > threshold {
                        has_diff = true;
                    }
                    values[i] = self.grid.cells[y][x][ch];
                }

                if has_diff {
                    changes.push(CellDelta { x, y, values });
                }
            }
        }

        GridDelta {
            changes,
            source_node: self.node_id,
            timestamp: self.timestamp_counter,
        }
    }

    fn apply_delta(&mut self, delta: &GridDelta) {
        let total_ch = NUM_KNOWLEDGE_CHANNELS + 2;
        let mut channels = vec![0usize; total_ch];
        for (i, ch) in channels.iter_mut().enumerate().take(NUM_KNOWLEDGE_CHANNELS) {
            *ch = KNOWLEDGE_CHANNELS_START + i;
        }
        channels[NUM_KNOWLEDGE_CHANNELS] = COMM_SYNC_STATE;
        channels[NUM_KNOWLEDGE_CHANNELS + 1] = COMM_NODE_ID;

        // Index of KNOWLEDGE_ACTIVATION within our channels array
        let act_idx = KNOWLEDGE_ACTIVATION - KNOWLEDGE_CHANNELS_START;

        for change in &delta.changes {
            if change.x < self.grid.width && change.y < self.grid.height {
                for (i, &ch) in channels.iter().enumerate() {
                    let incoming = change.values[i];
                    let current = self.grid.cells[change.y][change.x][ch];

                    // For activation: take max; for others: take incoming if activation is higher
                    if ch == KNOWLEDGE_ACTIVATION {
                        self.grid.cells[change.y][change.x][ch] = current.max(incoming);
                    } else if change.values[act_idx]
                        > self.grid.cells[change.y][change.x][KNOWLEDGE_ACTIVATION]
                    {
                        self.grid.cells[change.y][change.x][ch] = incoming;
                    }
                }
                // Mark the source node
                self.grid.cells[change.y][change.x][COMM_NODE_ID] = delta.source_node;
            }
        }
    }

    fn save(&self, path: &str) -> Result<(), String> {
        // Build header
        let node_id_bytes = {
            let mut buf = [0u8; 32];
            let bytes = self.node_id.to_le_bytes();
            buf[..bytes.len()].copy_from_slice(&bytes);
            buf
        };
        let header = BrainHeader::new(self.grid.width, NUM_CHANNELS, node_id_bytes);
        let header_data = bincode::serialize(&header)
            .map_err(|e| format!("Header serialization error: {}", e))?;
        let grid_data =
            bincode::serialize(&self.grid).map_err(|e| format!("Serialization error: {}", e))?;

        // Create parent directories
        if let Some(parent) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Dir creation error: {}", e))?;
        }

        let mut data = Vec::with_capacity(header_data.len() + grid_data.len());
        data.extend_from_slice(&header_data);
        data.extend_from_slice(&grid_data);

        // ── ATOMIC SAVE WITH VERIFICATION ──────────────────────────────
        // Write to temp file, verify it loads correctly, then rename.
        // This prevents the "load fails → creates empty brain → overwrites
        // good file with garbage" cycle that has been corrupting the brain.
        let tmp_path = format!("{}.tmp", path);
        write_synced(&tmp_path, &data).map_err(|e| format!("Write error: {}", e))?;

        // Verify: can we read back the grid we just wrote?
        match read_grid_file(&tmp_path, self.grid.width) {
            Ok(grid) => {
                let alive = grid.alive_count();
                let self_alive = self.grid.alive_count();
                if alive == 0 && self_alive > 0 {
                    // Temp file loaded but grid is empty — serialization is broken!
                    // Do NOT overwrite the existing file.
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(format!(
                        "SAVE REFUSED: temp file loaded with 0 alive cells but in-memory grid has {} alive. Serialization is corrupting data.",
                        self_alive
                    ));
                }
                if alive != self_alive {
                    // Grid didn't round-trip correctly
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(format!(
                        "SAVE REFUSED: temp file has {} alive cells but in-memory grid has {}. Round-trip mismatch.",
                        alive, self_alive
                    ));
                }
            }
            Err(e) => {
                // Temp file can't be loaded — don't overwrite existing
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("SAVE REFUSED: temp file failed verification: {}", e));
            }
        }

        // Write the text store's temp file before replacing anything, so a failure
        // here leaves both existing files untouched.
        let text_store_path = text_store_path_for(path);
        let ts_tmp = format!("{}.tmp", text_store_path);
        if let Err(e) = self.text_store.save(&ts_tmp) {
            let _ = std::fs::remove_file(&tmp_path);
            let _ = std::fs::remove_file(&ts_tmp);
            return Err(format!("Text store save error: {}", e));
        }

        std::fs::rename(&tmp_path, path).map_err(|e| format!("Atomic rename error: {}", e))?;
        std::fs::rename(&ts_tmp, &text_store_path)
            .map_err(|e| format!("Text store rename error: {}", e))?;

        Ok(())
    }

    /// Load a brain (and its text store, if one exists next to it).
    ///
    /// Any problem with an existing file is an error: an unreadable grid, a grid
    /// with a different channel layout, or a `text_store.bin` that exists but can't
    /// be read. On error `self` is left unchanged, so a caller that goes on to save
    /// can never replace a real brain with an empty one.
    fn load(&mut self, path: &str) -> Result<(), String> {
        let grid = read_grid_file(path, self.grid.width)?;

        let text_store_path = text_store_path_for(path);
        let text_store = match std::fs::metadata(&text_store_path) {
            Ok(_) => Some(TextStore::load(&text_store_path).map_err(|e| {
                format!("text store {} exists but could not be read: {}", text_store_path, e)
            })?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("text store {}: {}", text_store_path, e)),
        };

        self.grid = grid;
        if let Some(ts) = text_store {
            self.text_store = ts;
        }
        Ok(())
    }
}

/// Write `data` to `path` and fsync it.
fn write_synced(path: &str, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Read a brain grid file, migrating older sizes/versions to `target_width`.
///
/// Errors (never an empty grid) when the file can't be read or parsed, or when its
/// channel count differs from this build's `NUM_CHANNELS` — the old behaviour of
/// returning a fresh grid there let `load → save` silently wipe a brain.
fn read_grid_file(path: &str, target_width: usize) -> Result<Grid, String> {
    let data = std::fs::read(path).map_err(|e| format!("Read error: {}", e))?;

    let channels_of = |grid: &Grid| -> usize {
        if !grid.cells.is_empty() && !grid.cells[0].is_empty() {
            grid.cells[0][0].len()
        } else {
            0
        }
    };
    let channel_error = |found: usize| {
        format!(
            "brain {} has {} channels per cell but this SAGE uses {}; it needs re-encoding \
             (refusing to load it as an empty brain)",
            path, found, NUM_CHANNELS
        )
    };

    // Try to read header
    let header_size = BrainHeader::serialized_size();
    if data.len() > header_size {
        if let Ok(header) = bincode::deserialize::<BrainHeader>(&data[..header_size]) {
            if header.magic == BRAIN_MAGIC {
                // Versioned file — deserialize grid from after header
                let grid: Grid = bincode::deserialize(&data[header_size..])
                    .map_err(|e| format!("Grid deserialization error: {}", e))?;

                let grid_channels = channels_of(&grid);
                if grid_channels != NUM_CHANNELS {
                    return Err(channel_error(grid_channels));
                }

                if header.version < BRAIN_VERSION || (header.grid_size as usize) < target_width {
                    // Need migration
                    eprintln!(
                        "Migrating brain v{} ({}×{}) → v{} ({}×{})",
                        header.version,
                        header.grid_size,
                        header.grid_size,
                        BRAIN_VERSION,
                        target_width,
                        target_width
                    );
                    return Ok(migrate_v1_to_v2(&grid, target_width));
                }
                return Ok(grid);
            }
        }
    }

    // Fallback: legacy v1 file (no header)
    let grid: Grid =
        bincode::deserialize(&data).map_err(|e| format!("Deserialization error: {}", e))?;

    let grid_channels = channels_of(&grid);
    if grid_channels != NUM_CHANNELS {
        return Err(channel_error(grid_channels));
    }

    if grid.width != target_width || grid.height != target_width {
        eprintln!(
            "Migrating legacy brain ({}×{}) → ({}×{})",
            grid.width, grid.height, target_width, target_width
        );
        return Ok(migrate_v1_to_v2(&grid, target_width));
    }
    Ok(grid)
}

impl NCAKnowledge {
    /// Load the brain at `path` if the file exists, for a read-modify-write.
    ///
    /// Returns `Ok(false)` (leaving `self` untouched) when there is no file, `Ok(true)`
    /// when it loaded, and `Err` when a file exists but can't be loaded. Callers that
    /// save afterwards must stop on `Err`: never replace an unreadable brain.
    pub fn load_if_exists(&mut self, path: &str) -> Result<bool, String> {
        match std::path::Path::new(path).try_exists() {
            Ok(false) => Ok(false),
            Ok(true) => self
                .load(path)
                .map(|()| true)
                .map_err(|e| format!("could not load existing brain {}: {}", path, e)),
            Err(e) => Err(format!("could not check brain {}: {}", path, e)),
        }
    }
}

/// Derive the text store path from a brain path.
/// Replaces the filename with `text_store.bin`, or appends `.text_store` if no known suffix.
fn text_store_path_for(brain_path: &str) -> String {
    if brain_path.contains("brain.bin") {
        brain_path.replace("brain.bin", "text_store.bin")
    } else {
        let p = std::path::Path::new(brain_path);
        let parent = p.parent().unwrap_or(std::path::Path::new("."));
        parent.join("text_store.bin").to_string_lossy().to_string()
    }
}

/// Inspect a brain file and return its header info without loading the full grid.
pub fn brain_info(path: &str) -> Result<BrainHeader, String> {
    let data = std::fs::read(path).map_err(|e| format!("Read error: {}", e))?;
    let header_size = BrainHeader::serialized_size();
    if data.len() < header_size {
        return Err("File too small for brain header (possibly legacy v1)".into());
    }
    let header: BrainHeader = bincode::deserialize(&data[..header_size])
        .map_err(|e| format!("Header parse error: {}", e))?;
    if header.magic != BRAIN_MAGIC {
        return Err("Not a SAGE brain file (bad magic bytes, possibly legacy v1)".into());
    }
    Ok(header)
}

/// Get the default brain persistence path
pub fn default_brain_path() -> String {
    crate::paths::in_home("brain.bin").to_string_lossy().into_owned()
}

/// Whether `encode` records a per-day fact count in `<data dir>/stats.json`.
static RECORD_DAILY_STATS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn on the per-day "facts encoded" counter in `<data dir>/stats.json`
/// (read by `sage insights`). Off by default so that library users and tests can
/// encode without writing to the data directory on every call; the `sage` CLI and
/// `sage-node` turn it on at startup.
pub fn set_record_daily_stats(on: bool) {
    RECORD_DAILY_STATS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Update daily stats counter in `<data dir>/stats.json` (only when enabled with
/// [`set_record_daily_stats`]). Called every time a fact is encoded.
fn update_daily_stats() {
    if !RECORD_DAILY_STATS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let stats_path = crate::paths::in_home("stats.json");

    // Get today's date as key
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Load existing stats or create new. An existing file we can't parse is left
    // alone rather than replaced with a fresh counter.
    let mut stats: serde_json::Value = match std::fs::read_to_string(&stats_path) {
        Ok(content) => match serde_json::from_str(&content) {
            Ok(v) => v,
            Err(_) => return,
        },
        Err(_) => serde_json::json!({"daily_facts": {}}),
    };

    // Increment today's counter
    let daily_facts = stats.get_mut("daily_facts").and_then(|d| d.as_object_mut());

    if let Some(daily) = daily_facts {
        let count = daily.get(&today).and_then(|v| v.as_u64()).unwrap_or(0);
        daily.insert(today, serde_json::json!(count + 1));
    }

    // Save stats (best effort — don't fail encoding if stats can't be saved)
    if let Some(parent) = stats_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        &stats_path,
        serde_json::to_string_pretty(&stats).unwrap_or_default(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nca_knowledge_encode_and_query() {
        let mut store = NCAKnowledge::new().offline();

        store.encode("rust programming systems", 0.9);
        store.encode("machine learning neural networks", 0.8);

        let results = store.query("rust programming", 5);
        assert!(!results.is_empty(), "Should find encoded knowledge");
    }

    #[test]
    fn test_nca_knowledge_merge() {
        let mut store_a = NCAKnowledge::new().offline().with_node_id(1.0);
        let mut store_b = NCAKnowledge::new().offline().with_node_id(2.0);

        store_a.encode("knowledge from node A", 0.9);
        store_b.encode("knowledge from node B", 0.8);

        let before_active = store_a.active_knowledge(0.01).len();
        store_a.merge(&store_b.grid, 0.8);
        let after_active = store_a.active_knowledge(0.01).len();

        assert!(
            after_active >= before_active,
            "Merge should not decrease active knowledge: before={} after={}",
            before_active,
            after_active
        );
    }

    #[test]
    fn test_nca_knowledge_diff_and_apply() {
        let mut store_a = NCAKnowledge::new().offline().with_node_id(1.0);
        let store_b = NCAKnowledge::new().offline().with_node_id(2.0);

        store_a.encode("some new knowledge", 0.9);

        let delta = store_a.diff(&store_b.grid);
        assert!(
            !delta.changes.is_empty(),
            "Should have changes after encoding"
        );

        let mut store_c = NCAKnowledge::new().offline().with_node_id(3.0);
        store_c.apply_delta(&delta);

        let active = store_c.active_knowledge(0.01);
        assert!(
            !active.is_empty(),
            "Applied delta should create active knowledge"
        );
    }

    #[test]
    fn test_knowledge_decay() {
        let mut store = NCAKnowledge::new().offline();
        store.encode("decaying knowledge", 0.9);

        let before: f64 = store
            .active_knowledge(0.01)
            .iter()
            .map(|k| k.activation)
            .sum();

        store.decay_knowledge(0.5);

        let after: f64 = store
            .active_knowledge(0.01)
            .iter()
            .map(|k| k.activation)
            .sum();

        assert!(after < before, "Decay should reduce activation");
    }

    #[test]
    fn test_save_and_load() {
        let mut store = NCAKnowledge::new().offline();
        store.encode("persistent knowledge", 0.9);

        let dir = tempfile::tempdir().unwrap();
        let path_buf = dir.path().join("brain.bin");
        let path = path_buf.to_str().unwrap();
        store.save(path).expect("Save should succeed");

        let mut loaded = NCAKnowledge::new().offline();
        loaded.load(path).expect("Load should succeed");

        assert_eq!(
            loaded.active_knowledge(0.01).len(),
            store.active_knowledge(0.01).len(),
            "Loaded grid should have exactly the saved active cells"
        );
        assert_eq!(loaded.text_store.len(), 1);
    }

    #[test]
    fn test_default_brain_path() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        assert_eq!(
            std::path::PathBuf::from(default_brain_path()),
            dir.path().join("brain.bin")
        );
    }

    #[test]
    fn test_encode_does_not_write_stats_by_default() {
        // Daily stats are opt-in (set_record_daily_stats); library encodes don't write.
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        let mut store = NCAKnowledge::new().offline();
        store.encode("a fact that should not touch the data dir", 0.9);
        assert!(!dir.path().join("stats.json").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn test_load_if_exists_missing_file_is_ok_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("brain.bin");
        let mut store = NCAKnowledge::new().offline();
        assert_eq!(store.load_if_exists(path.to_str().unwrap()), Ok(false));
        assert!(store.active_knowledge(0.01).is_empty());
    }

    #[test]
    fn test_unreadable_brain_is_an_error_and_leaves_store_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("brain.bin");
        std::fs::write(&path, b"definitely not a brain").unwrap();

        let mut store = NCAKnowledge::new().offline();
        store.encode("in-memory fact", 0.9);
        let before = store.active_knowledge(0.01).len();

        assert!(store.load_if_exists(path.to_str().unwrap()).is_err());
        assert!(store.load(path.to_str().unwrap()).is_err());
        assert_eq!(store.active_knowledge(0.01).len(), before);
        assert_eq!(std::fs::read(&path).unwrap(), b"definitely not a brain");
    }

    #[test]
    fn test_channel_mismatch_is_an_error_not_an_empty_brain() {
        // A grid written with a different channel layout used to load as Ok(()) with
        // an empty grid, so load → save wiped the brain.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("brain.bin");
        let mut grid = Grid::new(32, 32);
        for row in grid.cells.iter_mut() {
            for cell in row.iter_mut() {
                cell.truncate(NUM_CHANNELS - 1);
            }
        }
        std::fs::write(&path, bincode::serialize(&grid).unwrap()).unwrap();

        let mut store = NCAKnowledge::new().offline();
        let err = store.load(path.to_str().unwrap()).unwrap_err();
        assert!(err.contains("channels"), "unexpected error: {err}");
    }

    #[test]
    fn test_unreadable_text_store_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("brain.bin");
        let p = path.to_str().unwrap();
        let mut store = NCAKnowledge::new().offline();
        store.encode("fact with text", 0.9);
        store.save(p).unwrap();
        std::fs::write(dir.path().join("text_store.bin"), b"garbage").unwrap();

        let mut loaded = NCAKnowledge::new().offline();
        let err = loaded.load(p).unwrap_err();
        assert!(err.contains("text store"), "unexpected error: {err}");
        assert!(loaded.active_knowledge(0.01).is_empty(), "nothing half-loaded");
    }

    #[test]
    fn test_brain_header_size() {
        let header = BrainHeader::new(256, 32, [0u8; 32]);
        let data = bincode::serialize(&header).unwrap();
        let expected = BrainHeader::serialized_size();
        assert_eq!(
            data.len(),
            expected,
            "serialized_size() must match actual bincode output: actual={}, expected={}",
            data.len(),
            expected
        );
    }

    #[test]
    fn test_brain_header_roundtrip() {
        let header = BrainHeader::new(256, 38, [42u8; 32]);
        assert_eq!(header.magic, BRAIN_MAGIC);
        assert_eq!(header.version, BRAIN_VERSION);
        assert_eq!(header.grid_size, 256);
        assert_eq!(header.channels, 38);

        let data = bincode::serialize(&header).unwrap();
        let restored: BrainHeader = bincode::deserialize(&data).unwrap();
        assert_eq!(restored.magic, BRAIN_MAGIC);
        assert_eq!(restored.version, BRAIN_VERSION);
        assert_eq!(restored.node_id, [42u8; 32]);
    }

    #[test]
    fn test_migrate_v1_to_v2() {
        // Create a small "v1" grid (32×32)
        let mut old_grid = Grid::new(32, 32);
        // Put some knowledge in the center
        old_grid.cells[16][16][KNOWLEDGE_CHANNELS_START] = 0.9; // embedding slot 0
        old_grid.cells[16][16][KNOWLEDGE_ACTIVATION] = 0.8;

        let new_grid = migrate_v1_to_v2(&old_grid, 256);
        assert_eq!(new_grid.width, 256);
        assert_eq!(new_grid.height, 256);

        // The center of the new grid should have interpolated values
        // Check that knowledge was spread via interpolation (center ≈ 128)
        let has_knowledge = (120..136)
            .any(|y| (120..136).any(|x| new_grid.cells[y][x][KNOWLEDGE_ACTIVATION] > 0.01));
        assert!(
            has_knowledge,
            "Migrated grid should have knowledge near center"
        );
    }

    #[test]
    fn test_save_load_with_header() {
        let mut store = NCAKnowledge::new().offline();
        store.encode("versioned knowledge", 0.9);

        let dir = tempfile::tempdir().unwrap();
        let path_buf = dir.path().join("brain.bin");
        let path = path_buf.to_str().unwrap();
        store.save(path).expect("Save with header should succeed");

        // Verify file starts with header
        let data = std::fs::read(path).unwrap();
        let header_size = BrainHeader::serialized_size();
        let header: BrainHeader = bincode::deserialize(&data[..header_size]).unwrap();
        assert_eq!(header.magic, BRAIN_MAGIC);
        assert_eq!(header.version, BRAIN_VERSION);

        // Load it back
        let mut loaded = NCAKnowledge::new().offline();
        loaded.load(path).expect("Load with header should succeed");
        let results = loaded.active_knowledge(0.01);
        assert!(!results.is_empty());
    }

    #[test]
    fn test_load_legacy_v1_brain() {
        // Simulate a legacy v1 brain (no header, just raw grid)
        let mut old_grid = Grid::new(32, 32);
        old_grid.cells[16][16][KNOWLEDGE_ACTIVATION] = 0.7;

        let dir = tempfile::tempdir().unwrap();
        let path_buf = dir.path().join("legacy_v1.bin");
        let path = path_buf.to_str().unwrap();
        let data = bincode::serialize(&old_grid).unwrap();
        std::fs::write(path, &data).unwrap();

        // Load into a 256×256 store — should auto-migrate
        let mut store = NCAKnowledge::new().offline(); // default 256×256
        store.load(path).expect("Legacy load should succeed");
        assert_eq!(store.grid.width, 256);
        assert_eq!(store.grid.height, 256);
    }

    // ── RetrievalStats tests ───────────────────────────────────────────────

    #[test]
    fn test_retrieval_stats_zero_on_fresh_store() {
        let store = NCAKnowledge::new().offline();
        let stats = store.stats_handle();
        assert_eq!(stats.total_queries.load(Ordering::Relaxed), 0);
        assert_eq!(stats.hit_rate(), 0.0);
        assert_eq!(stats.mean_top_relevance(), 0.0);
        assert!(stats.summary().contains("queries=0"));
    }

    #[test]
    fn test_retrieval_stats_recorded_on_query() {
        let mut store = NCAKnowledge::new().offline();
        store.encode("the quick brown fox", 0.9);
        store.encode("jumped over the lazy dog", 0.8);

        let stats = store.stats_handle();
        assert_eq!(stats.total_queries.load(Ordering::Relaxed), 0);

        // First query
        let _ = store.query("quick fox", 5);
        assert_eq!(stats.total_queries.load(Ordering::Relaxed), 1);

        // Second query
        let _ = store.query("lazy dog", 5);
        assert_eq!(stats.total_queries.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn test_retrieval_stats_hit_vs_miss() {
        let mut store = NCAKnowledge::new().offline();
        // Encode something so there IS something to retrieve
        store.encode("mars is the fourth planet", 0.9);

        let stats = store.stats_handle();

        // Query for something plausible — might hit or miss depending on hash
        let _ = store.query("mars fourth planet", 5);

        // Either a hit or miss was recorded — total must be 1
        let total = stats.total_queries.load(Ordering::Relaxed);
        let hits = stats.hits.load(Ordering::Relaxed);
        let misses = stats.misses.load(Ordering::Relaxed);
        assert_eq!(total, 1);
        assert_eq!(hits + misses, 1, "hits + misses must equal total queries");
    }

    #[test]
    fn test_retrieval_stats_arc_shared_across_handles() {
        let mut store = NCAKnowledge::new().offline();
        store.encode("shared arc test", 0.7);

        // Grab a handle before any queries
        let stats_handle = store.stats_handle();
        assert_eq!(stats_handle.total_queries.load(Ordering::Relaxed), 0);

        // Run a query — should be visible through the cloned handle
        let _ = store.query("shared arc", 3);
        assert_eq!(stats_handle.total_queries.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_retrieval_stats_relevance_buckets_populated() {
        use crate::distributed_knowledge::decoder::KnowledgeActivation;

        let stats = RetrievalStats::new();
        let fake_results = vec![
            KnowledgeActivation {
                position: (0, 0),
                activation: 0.1,
                confidence: 0.1,
                timestamp: 0.0,
                embedding: 0.0,
                relevance: 0.1, // low bucket
                text: None,
            },
            KnowledgeActivation {
                position: (1, 0),
                activation: 0.5,
                confidence: 0.5,
                timestamp: 0.0,
                embedding: 0.0,
                relevance: 0.45, // mid bucket
                text: Some("midrange".to_string()),
            },
            KnowledgeActivation {
                position: (2, 0),
                activation: 0.9,
                confidence: 0.9,
                timestamp: 0.0,
                embedding: 0.0,
                relevance: 0.9, // excellent bucket
                text: Some("excellent hit".to_string()),
            },
        ];
        stats.record(&fake_results);

        assert_eq!(stats.total_queries.load(Ordering::Relaxed), 1);
        assert_eq!(stats.hits.load(Ordering::Relaxed), 1); // has text + relevance > 0.3
        assert_eq!(stats.misses.load(Ordering::Relaxed), 0);
        assert_eq!(stats.relevance_low.load(Ordering::Relaxed), 1);
        assert_eq!(stats.relevance_mid.load(Ordering::Relaxed), 1);
        assert_eq!(stats.relevance_excellent.load(Ordering::Relaxed), 1);
        // mean_top_relevance is the first result's relevance = 0.1
        let mean = stats.mean_top_relevance();
        assert!(
            (mean - 0.1).abs() < 0.001,
            "mean_top_relevance should be ~0.1, got {}",
            mean
        );
    }

    // ══════════════════════════════════════════════════════════════════════════
    // End-to-end integration: quality gate test
    // ══════════════════════════════════════════════════════════════════════════

    /// QUALITY GATE: End-to-end retrieval hit rate test.
    /// Encodes 10 facts, queries each with a key term, expects at least 50% hit rate.
    /// This is a regression test — if hit rate drops below 50%, something is broken.
    #[test]
    fn test_end_to_end_retrieval_hit_rate() {
        let mut store = NCAKnowledge::new().offline();

        // Disable Ollama for deterministic hash-based testing
        store.config.ollama_url = None;

        // 10 simple, semantically distinct facts
        let facts = [
            ("Paris is the capital of France", "Paris France capital"),
            (
                "Water freezes at zero degrees Celsius",
                "water freezes zero",
            ),
            ("The Eiffel Tower is in Paris", "Eiffel Tower Paris"),
            (
                "Rust is a systems programming language",
                "Rust programming language",
            ),
            (
                "Elephants are the largest land mammals",
                "elephants largest mammals",
            ),
            (
                "Mount Everest is the tallest mountain",
                "Everest tallest mountain",
            ),
            (
                "The Pacific Ocean is the largest ocean",
                "Pacific largest ocean",
            ),
            (
                "DNA contains genetic information",
                "DNA genetic information",
            ),
            (
                "Einstein developed relativity theory",
                "Einstein relativity theory",
            ),
            (
                "The Nile is the longest river in Africa",
                "Nile longest river",
            ),
        ];

        // Encode all facts
        for (fact, _query) in &facts {
            store.encode(fact, 0.9);
        }

        // Query each fact and count hits
        let mut hits = 0;
        for (fact, query) in &facts {
            let results = store.query(query, 10);

            // A "hit" is when the queried fact appears in results
            let is_hit = results
                .iter()
                .any(|r| r.text.as_ref().map(|t| t == *fact).unwrap_or(false));

            if is_hit {
                hits += 1;
            }
        }

        // Minimum 50% hit rate (5/10) — this is a quality gate
        assert!(
            hits >= 5,
            "QUALITY GATE FAILED: End-to-end retrieval hit rate too low. \
             Got {}/10 hits ({}%), expected at least 50%. \
             This indicates a regression in encode/retrieve pipeline.",
            hits,
            hits * 10
        );

        eprintln!("End-to-end hit rate: {}/10 ({}%)", hits, hits * 10);
    }

    /// Test that NCAKnowledge works correctly with text store persistence.
    #[test]
    fn test_text_store_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path_buf = dir.path().join("brain.bin");
        let path = path_buf.to_str().unwrap();

        let fact = "Rust memory safety without garbage collection";

        // Create, encode, and save
        let encoded_pos = {
            let mut store = NCAKnowledge::new().offline();
            let pos = store.encode(fact, 0.9);

            // Verify text is in store at the encoded position
            let text_at_pos = store.text_store.get(pos.0, pos.1);
            assert!(
                text_at_pos.is_some(),
                "Should find text at encoded position before saving"
            );
            assert!(
                text_at_pos.unwrap().contains("Rust"),
                "Text should contain 'Rust'"
            );

            store.save(path).expect("Save should succeed");
            pos
        };

        // Load and verify text survived at the same position
        {
            let mut store = NCAKnowledge::new().offline();
            store.load(path).expect("Load should succeed");

            // Check text store directly at the encoded position
            let text_at_pos = store.text_store.get(encoded_pos.0, encoded_pos.1);
            assert!(
                text_at_pos.is_some(),
                "Text store should persist across save/load. \
                 This is a regression — text was lost during serialization."
            );
            assert!(
                text_at_pos.unwrap().contains("Rust"),
                "Persisted text should contain 'Rust'"
            );
        }
    }
}
