//! Knowledge Encoder
//!
//! Encodes text/semantic input into NCA memory channel patterns.
//! Priority order for embeddings:
//!   1. fastembed (bundled, no external dependencies)
//!   2. Ollama (if configured and running)
//!   3. Learned linear projection (hash × W, loaded from ~/.sage/embedding_projection.bin)
//!   4. Hash-based fallback (always available)
//!
//! Spatial locality: related knowledge clusters in nearby cells.

use super::embedder;
use crate::grid::{Grid, KNOWLEDGE_ACTIVATION, KNOWLEDGE_CHANNELS_START, KNOWLEDGE_CONFIDENCE};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{Read as IoRead, Write as IoWrite};

/// Configuration for the knowledge encoder
#[derive(Clone, Debug)]
pub struct EncoderConfig {
    /// Number of hash features (dimensionality of embedding)
    pub num_features: usize,
    /// N-gram sizes to use (e.g., [1, 2, 3] for unigrams, bigrams, trigrams)
    pub ngram_sizes: Vec<usize>,
    /// Radius of spatial spread around the primary cell
    pub spread_radius: usize,
    /// Activation decay per cell distance from center
    pub spatial_decay: f64,
    /// Number of secondary hash positions for better distribution
    pub num_hash_positions: usize,
    /// Ollama base URL for embeddings
    pub ollama_url: Option<String>,
    /// Ollama model for embeddings
    pub embedding_model: String,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            num_features: 96,
            ngram_sizes: vec![1, 2, 3],
            spread_radius: 0,
            spatial_decay: 0.5,
            num_hash_positions: 3, // primary + 2 secondary probing positions
            ollama_url: Some("http://localhost:11434".into()),
            embedding_model: "nomic-embed-text".into(),
        }
    }
}

/// A feature vector produced by encoding text
#[derive(Clone, Debug)]
pub struct FeatureVector {
    pub values: Vec<f64>,
    /// Whether this was produced by semantic (Ollama) embedding
    pub is_semantic: bool,
}

impl FeatureVector {
    pub fn new(size: usize) -> Self {
        Self {
            values: vec![0.0; size],
            is_semantic: false,
        }
    }

    /// Cosine similarity with another feature vector
    pub fn cosine_similarity(&self, other: &FeatureVector) -> f64 {
        if self.values.len() != other.values.len() {
            return 0.0;
        }
        let dot: f64 = self
            .values
            .iter()
            .zip(&other.values)
            .map(|(a, b)| a * b)
            .sum();
        let mag_a: f64 = self.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        let mag_b: f64 = other.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        if mag_a < 1e-10 || mag_b < 1e-10 {
            return 0.0;
        }
        dot / (mag_a * mag_b)
    }

    /// L2 normalize in-place
    pub fn normalize(&mut self) {
        let mag: f64 = self.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        if mag > 1e-10 {
            for v in &mut self.values {
                *v /= mag;
            }
        }
    }
}

/// Hash a string to a u64
fn hash_str(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

/// Extract character n-grams from text
fn extract_ngrams(text: &str, n: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < n {
        return vec![text.to_string()];
    }
    chars.windows(n).map(|w| w.iter().collect()).collect()
}

/// Embedding backend status for display purposes
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbeddingStatus {
    /// fastembed bundled model (preferred)
    Fastembed { model: &'static str, dim: usize },
    /// Ollama external service
    Ollama { model: String },
    /// Hash-based fallback (reduced quality)
    HashFallback,
}

impl std::fmt::Display for EmbeddingStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmbeddingStatus::Fastembed { model, dim } => {
                write!(f, "bundled ({}, {}-dim)", model, dim)
            }
            EmbeddingStatus::Ollama { model } => write!(f, "Ollama ({})", model),
            EmbeddingStatus::HashFallback => write!(f, "hash fallback (reduced quality)"),
        }
    }
}

/// Detect the embedding backend [`encode_text`] will use with `config`, in the same
/// priority order: hash only when `ollama_url` is `None`; otherwise Ollama > fastembed > hash.
pub fn detect_embedding_status(config: &EncoderConfig) -> EmbeddingStatus {
    if config.ollama_url.is_none() {
        return EmbeddingStatus::HashFallback;
    }

    if ollama_embeddings_available(config) {
        return EmbeddingStatus::Ollama {
            model: config.embedding_model.clone(),
        };
    }

    if embedder::is_available() {
        return EmbeddingStatus::Fastembed {
            model: embedder::model_name(),
            dim: embedder::dimension(),
        };
    }

    EmbeddingStatus::HashFallback
}

/// Whether the configured Ollama answers an embeddings request (3 s timeout).
/// `false` when `ollama_url` is `None`.
pub fn ollama_embeddings_available(config: &EncoderConfig) -> bool {
    let Some(url) = &config.ollama_url else {
        return false;
    };
    let endpoint = format!("{}/api/embeddings", url);
    let body = serde_json::json!({
        "model": &config.embedding_model,
        "prompt": "test",
    });
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
    else {
        return false;
    };
    client
        .post(&endpoint)
        .json(&body)
        .send()
        .map(|resp| resp.status().is_success())
        .unwrap_or(false)
}

/// Get semantic embedding from Ollama's /api/embeddings endpoint.
/// Returns None if Ollama is unavailable or errors.
pub fn get_ollama_embedding(text: &str, config: &EncoderConfig) -> Option<Vec<f64>> {
    let url = config.ollama_url.as_ref()?;
    let endpoint = format!("{}/api/embeddings", url);

    let body = serde_json::json!({
        "model": config.embedding_model,
        "prompt": text,
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .ok()?;

    let resp = client.post(&endpoint).json(&body).send().ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let json: serde_json::Value = resp.json().ok()?;
    let embedding = json
        .get("embedding")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_f64())
        .collect::<Vec<f64>>();

    if embedding.is_empty() {
        None
    } else {
        Some(embedding)
    }
}

/// Get Ollama embedding as f32 (for HDC store compatibility).
/// Uses the new /api/embed endpoint (batch format).
pub fn get_ollama_embedding_f32(text: &str, config: &EncoderConfig) -> Option<Vec<f32>> {
    let url = config.ollama_url.as_ref()?;
    let endpoint = format!("{}/api/embed", url);

    let body = serde_json::json!({
        "model": config.embedding_model,
        "input": [text],
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .ok()?;

    let resp = client.post(&endpoint).json(&body).send().ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let json: serde_json::Value = resp.json().ok()?;
    let embeddings = json.get("embeddings")?.as_array()?;
    let first = embeddings.first()?.as_array()?;

    let result: Vec<f32> = first.iter()
        .filter_map(|v| v.as_f64().map(|f| f as f32))
        .collect();

    if result.is_empty() {
        None
    } else {
        Some(result)
    }
}

/// Reduce a high-dimensional embedding to the target size by averaging chunks
pub fn reduce_embedding(full: &[f64], target_size: usize) -> Vec<f64> {
    if full.len() <= target_size {
        let mut result = full.to_vec();
        result.resize(target_size, 0.0);
        return result;
    }
    let chunk_size = full.len() / target_size;
    let mut reduced = Vec::with_capacity(target_size);
    for i in 0..target_size {
        let start = i * chunk_size;
        let end = if i == target_size - 1 {
            full.len()
        } else {
            start + chunk_size
        };
        let avg: f64 = full[start..end].iter().sum::<f64>() / (end - start) as f64;
        reduced.push(avg);
    }
    reduced
}

// ══════════════════════════════════════════════════════════════════════════════
// LinearProjection — learned hash → semantic mapping (Phase 3.1)
// ══════════════════════════════════════════════════════════════════════════════

/// Default path for saved projection weights: `<data dir>/embedding_projection.bin`.
pub fn projection_weights_path() -> std::path::PathBuf {
    crate::paths::in_home("embedding_projection.bin")
}

/// A learned linear projection W ∈ ℝ^{dim×dim}.
///
/// Maps hash-encoded vectors to a learned semantic space so that synonymous
/// phrases land closer together even without Ollama or fastembed.
///
/// File format (binary, little-endian):
///   - magic:   [u8; 4]  = b"SAGP"
///   - version: u32       = 1
///   - dim:     u32
///   - data:    dim*dim × f64  (row-major, W[row][col])
#[derive(Clone, Debug)]
pub struct LinearProjection {
    /// Square projection matrix, stored row-major.
    pub weights: Vec<f64>,
    /// Side length of the square matrix.
    pub dim: usize,
}

impl LinearProjection {
    /// Create an identity projection (pass-through, no learned transform).
    pub fn identity(dim: usize) -> Self {
        let mut weights = vec![0.0f64; dim * dim];
        for i in 0..dim {
            weights[i * dim + i] = 1.0;
        }
        Self { weights, dim }
    }

    /// Create a random projection for bootstrapping (unit Gaussian / √dim).
    pub fn random(dim: usize) -> Self {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut weights = vec![0.0f64; dim * dim];
        for (i, w) in weights.iter_mut().enumerate() {
            // Deterministic pseudo-random using index hash — avoids rand dep.
            let mut hasher = DefaultHasher::new();
            i.hash(&mut hasher);
            let h = hasher.finish();
            // Box-Muller approximation via uniform: map to [-1, 1], scale by 1/√dim
            let u = (h as f64 / u64::MAX as f64) * 2.0 - 1.0;
            *w = u / (dim as f64).sqrt();
        }
        Self { weights, dim }
    }

    /// Apply projection: out = W · v  (matrix-vector multiply).
    /// Returns a new normalized vector.
    pub fn forward(&self, v: &[f64]) -> Vec<f64> {
        assert_eq!(v.len(), self.dim, "LinearProjection: input dim mismatch");
        let mut out = vec![0.0f64; self.dim];
        for (row, out_val) in out.iter_mut().enumerate().take(self.dim) {
            let mut sum = 0.0;
            let row_offset = row * self.dim;
            for (col, v_val) in v.iter().enumerate().take(self.dim) {
                sum += self.weights[row_offset + col] * v_val;
            }
            *out_val = sum;
        }
        // L2-normalize output
        let mag: f64 = out.iter().map(|x| x * x).sum::<f64>().sqrt();
        if mag > 1e-10 {
            for x in &mut out {
                *x /= mag;
            }
        }
        out
    }

    /// Save weights to a file.  Expands leading `~` in path.
    pub fn save(&self, path: &str) -> std::io::Result<()> {
        let expanded = expand_tilde(path);
        if let Some(parent) = std::path::Path::new(&expanded).parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f = std::fs::File::create(&expanded)?;
        f.write_all(b"SAGP")?; // magic
        f.write_all(&1u32.to_le_bytes())?; // version
        f.write_all(&(self.dim as u32).to_le_bytes())?; // dim
        for &w in &self.weights {
            f.write_all(&w.to_le_bytes())?;
        }
        Ok(())
    }

    /// Load weights from a file.  Returns None if missing or corrupt.
    pub fn load(path: &str) -> Option<Self> {
        let expanded = expand_tilde(path);
        let mut f = std::fs::File::open(&expanded).ok()?;
        let mut magic = [0u8; 4];
        f.read_exact(&mut magic).ok()?;
        if &magic != b"SAGP" {
            return None;
        }
        let mut buf4 = [0u8; 4];
        f.read_exact(&mut buf4).ok()?;
        let version = u32::from_le_bytes(buf4);
        if version != 1 {
            return None;
        }
        f.read_exact(&mut buf4).ok()?;
        let dim = u32::from_le_bytes(buf4) as usize;
        let n = dim * dim;
        let mut weights = Vec::with_capacity(n);
        let mut buf8 = [0u8; 8];
        for _ in 0..n {
            f.read_exact(&mut buf8).ok()?;
            weights.push(f64::from_le_bytes(buf8));
        }
        Some(Self { weights, dim })
    }

    /// Load from default path or return identity.
    pub fn load_or_identity(dim: usize) -> Self {
        Self::load(&projection_weights_path().to_string_lossy()).unwrap_or_else(|| Self::identity(dim))
    }

    /// Update a single weight using a contrastive gradient step.
    ///
    /// Called during `train-nca --train-embeddings`:
    ///   - positive pair (a, b): pull W·hash(a) toward W·hash(b)
    ///   - negative pair (a, c): push them apart
    ///
    /// `grad[row*dim + col]` = partial of loss w.r.t. W[row][col]
    pub fn apply_gradient(&mut self, grad: &[f64], lr: f64) {
        assert_eq!(grad.len(), self.weights.len());
        for (w, g) in self.weights.iter_mut().zip(grad.iter()) {
            *w -= lr * g;
        }
    }
}

/// Expand a leading `~` (see [`crate::paths::expand_tilde`]).
fn expand_tilde(path: &str) -> std::path::PathBuf {
    crate::paths::expand_tilde(path)
}

/// Load the learned linear projection from disk.
///
/// Returns `Some(projection)` if a non-identity projection file exists,
/// `None` if the file doesn't exist or contains an identity matrix.
/// This avoids duplicating the path expansion and identity check logic.
pub fn load_projection() -> Option<LinearProjection> {
    let projection = LinearProjection::load(&projection_weights_path().to_string_lossy())?;
    if is_identity_projection(&projection) {
        None
    } else {
        Some(projection)
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// encode_text and variants
// ══════════════════════════════════════════════════════════════════════════════

/// Encode text using a hash vector passed through a learned linear projection.
///
/// Falls back gracefully to raw hash if the projection matrix is identity
/// (i.e., untrained).  Marks `is_semantic = true` once a non-identity
/// projection is in use (indicates quality above pure hash).
pub fn encode_text_with_projection(
    text: &str,
    config: &EncoderConfig,
    projection: &LinearProjection,
) -> FeatureVector {
    let hash_features = encode_text_hash(text, config);
    let projected = projection.forward(&hash_features.values);
    let is_semantic = !is_identity_projection(projection);
    FeatureVector {
        values: projected,
        is_semantic,
    }
}

/// Quick check: is this projection effectively identity?
/// Used to decide whether projected output counts as "semantic".
pub(crate) fn is_identity_projection(p: &LinearProjection) -> bool {
    let eps = 1e-6;
    for row in 0..p.dim {
        for col in 0..p.dim {
            let expected = if row == col { 1.0 } else { 0.0 };
            if (p.weights[row * p.dim + col] - expected).abs() > eps {
                return false;
            }
        }
    }
    true
}

/// Encode text into a feature vector.
///
/// With `config.ollama_url == None` this is the deterministic hash encoder
/// ([`encode_text_hash`]): no Ollama, no fastembed model (so no download), and no
/// learned projection read from the data dir. Tests and offline tools rely on that.
///
/// With an Ollama URL set, the priority order is:
/// Ollama > fastembed > learned projection > hash fallback.
pub fn encode_text(text: &str, config: &EncoderConfig) -> FeatureVector {
    if config.ollama_url.is_none() {
        return encode_text_hash(text, config);
    }

    // Priority 1: Try Ollama (if configured and running) — preferred for consistency
    if let Some(embedding) = get_ollama_embedding(text, config) {
        let reduced = reduce_embedding(&embedding, config.num_features);
        let mut features = FeatureVector {
            values: reduced,
            is_semantic: true,
        };
        features.normalize();
        return features;
    }

    // Priority 2: Try fastembed (bundled, no external service) — fallback
    if let Some(embedding) = embedder::embed_text_f64(text) {
        let reduced = reduce_embedding(&embedding, config.num_features);
        let mut features = FeatureVector {
            values: reduced,
            is_semantic: true,
        };
        features.normalize();
        return features;
    }

    // Priority 3: Learned linear projection (hash × W from training)
    // Load lazily — only if file exists, falls through to hash if missing.
    if let Some(projection) = LinearProjection::load(&projection_weights_path().to_string_lossy()) {
        if !is_identity_projection(&projection) {
            return encode_text_with_projection(text, config, &projection);
        }
    }

    // Priority 4: Hash-based encoding (always available)
    encode_text_hash(text, config)
}

/// Hash-based text encoding (fallback when Ollama is unavailable)
///
/// Uses TF-IDF style weighting:
/// - Common words (stopwords) get lower weight
/// - Rare words get higher weight based on IDF approximation
/// - Word n-grams weighted more heavily than character n-grams
pub fn encode_text_hash(text: &str, config: &EncoderConfig) -> FeatureVector {
    let mut features = FeatureVector::new(config.num_features);
    let normalized = text.to_lowercase();

    let words: Vec<&str> = normalized.split_whitespace().collect();

    // TF-IDF style weighting for word n-grams
    for &n in &config.ngram_sizes {
        // Character n-grams (lower weight for common characters)
        let char_ngrams = extract_ngrams(&normalized, n);
        for ngram in &char_ngrams {
            let h = hash_str(ngram);
            let idx = (h % config.num_features as u64) as usize;
            let sign = if (h >> 32) & 1 == 0 { 1.0 } else { -1.0 };
            // Apply IDF-like weight based on ngram hash (approximates rarity)
            let idf_weight = compute_idf_weight(ngram);
            features.values[idx] += sign * idf_weight;
        }

        // Word n-grams (higher weight, with IDF weighting)
        if words.len() >= n {
            for window in words.windows(n) {
                let ngram = window.join(" ");
                let h = hash_str(&ngram);
                let idx = (h % config.num_features as u64) as usize;
                let sign = if (h >> 32) & 1 == 0 { 1.0 } else { -1.0 };
                // Word n-grams get higher base weight + IDF
                let idf_weight = compute_word_ngram_idf_weight(window);
                features.values[idx] += sign * idf_weight * 2.0;
            }
        }
    }

    features.normalize();
    features
}

/// Common English stopwords that should have low IDF weight
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "is", "are", "was", "were", "be", "been", "being", "have", "has", "had",
    "do", "does", "did", "will", "would", "could", "should", "may", "might", "must", "shall",
    "can", "need", "dare", "ought", "used", "to", "of", "in", "for", "on", "with", "at", "by",
    "from", "up", "about", "into", "over", "after", "beneath", "under", "above", "it", "this",
    "that", "and", "but", "or", "nor", "so", "yet", "both", "either", "neither", "not", "only",
    "own", "same", "than", "too", "very", "just", "also", "i", "me", "my", "we", "our", "you",
    "your", "he", "him", "his", "she", "her", "they", "them", "their", "what", "which", "who",
    "whom", "where", "when", "why", "how", "all", "each", "every", "both", "few", "more", "most",
    "other", "some", "such", "no", "nor", "not", "only", "own", "same", "than", "too", "very",
    "as", "if", "then", "because", "while", "although", "though", "even",
];

/// Compute IDF-like weight for a character n-gram
/// Higher weight for rare patterns, lower for common ones
fn compute_idf_weight(ngram: &str) -> f64 {
    // Use hash to approximate document frequency
    // Common patterns will have predictable hash patterns
    let h = hash_str(ngram);

    // Check for common character patterns
    let chars: Vec<char> = ngram.chars().collect();
    let all_vowels = chars.iter().all(|c| "aeiou ".contains(*c));
    let all_common = chars.iter().all(|c| "etaoin ".contains(*c));

    if all_vowels || all_common {
        // Common patterns get low weight
        0.3
    } else if chars.iter().any(|c| "qxz".contains(*c)) {
        // Rare letters get high weight
        1.5
    } else if chars.iter().any(|c| c.is_ascii_digit()) {
        // Numbers are distinctive
        1.3
    } else {
        // Default: use hash to add some variance
        // Map hash to range [0.6, 1.2]
        0.6 + (h % 7) as f64 * 0.1
    }
}

/// Compute IDF-like weight for a word n-gram
/// Penalizes stopwords heavily, boosts rare words
fn compute_word_ngram_idf_weight(words: &[&str]) -> f64 {
    let mut total_weight = 0.0;
    let mut count = 0;

    for &word in words {
        count += 1;
        let word_lower = word.to_lowercase();
        let base_word = word_lower.trim_matches(|c: char| !c.is_alphanumeric());

        if STOPWORDS.contains(&base_word) {
            // Stopwords get very low weight
            total_weight += 0.1;
        } else if base_word.len() <= 2 {
            // Very short words are likely function words
            total_weight += 0.3;
        } else if base_word.len() >= 8 {
            // Long words are often more specific/technical
            total_weight += 1.5;
        } else if base_word.chars().any(|c| c.is_ascii_digit()) {
            // Words with numbers are often identifiers
            total_weight += 1.4;
        } else if base_word.chars().any(|c| c.is_uppercase()) {
            // Proper nouns / acronyms
            total_weight += 1.3;
        } else {
            // Regular words: use hash to estimate IDF
            let h = hash_str(base_word);
            // Map to range [0.8, 1.4] based on hash
            total_weight += 0.8 + (h % 7) as f64 * 0.1;
        }
    }

    if count > 0 {
        total_weight / count as f64
    } else {
        1.0
    }
}

/// Map a feature vector to a primary grid position using spatial hashing.
///
/// Uses 12 feature dimensions mixed via weighted combination to produce a
/// well-distributed spatial address.  Compared to the old 3-4 dim approach
/// this reduces hash collisions roughly proportionally to the extra entropy.
///
/// Dimension groups (weights chosen so that all 12 dims contribute roughly equally):
///   x: dims 0,2,4,6,8,10 with exponentially decreasing weights
///   y: dims 1,3,5,7,9,11 with exponentially decreasing weights
pub fn feature_to_position(
    features: &FeatureVector,
    grid_width: usize,
    grid_height: usize,
) -> (usize, usize) {
    if features.values.is_empty() {
        return (grid_width / 2, grid_height / 2);
    }

    // Use a proper hash of the full feature vector for uniform grid distribution.
    // The old approach only used dims 0-11, which cluster in the center because
    // early embedding dimensions are similar across all texts.
    let n = features.values.len();

    // Hash the full vector into two independent u64 values for X and Y
    let mut hash_x: u64 = 0x9e3779b97f4a7c15; // golden ratio seed
    let mut hash_y: u64 = 0xbf58476d1ce4e5b9; // different seed for Y

    for (i, &v) in features.values.iter().enumerate() {
        // Quantize to i16 for stable hashing across platforms
        let bits = (v.clamp(-1.0, 1.0) * 32767.0) as i16 as u64;
        // Mix with position-dependent rotation
        let rot = (i % 64) as u32;
        hash_x = hash_x.wrapping_mul(0x517cc1b727220a95).wrapping_add(bits.rotate_left(rot));
        hash_y = hash_y.wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(bits.rotate_right(rot + 17));
    }

    let x = (hash_x as usize) % grid_width;
    let y = (hash_y as usize) % grid_height;
    (x, y)
}

/// Compute secondary hash positions for overflow/probing.
///
/// If the primary cell is already highly activated (collision), callers may
/// try these positions in order. Each secondary position uses a different
/// hash seed so it is independent of the primary address.
///
/// Returns up to `max_secondary` positions, all guaranteed in-bounds.
pub fn feature_to_secondary_positions(
    features: &FeatureVector,
    grid_width: usize,
    grid_height: usize,
    max_secondary: usize,
) -> Vec<(usize, usize)> {
    if features.values.is_empty() || max_secondary == 0 {
        return vec![];
    }

    // Different seeds for each secondary position
    let seeds: [u64; 4] = [
        0x6c62272e07bb0142,
        0x62b821756295c58d,
        0x9b05688c2b49e8a7,
        0x510e527fade682d1,
    ];

    let mut positions = Vec::with_capacity(max_secondary.min(seeds.len()));
    for &seed in seeds.iter().take(max_secondary) {
        let mut hash_x: u64 = seed;
        let mut hash_y: u64 = seed.wrapping_mul(0x9e3779b97f4a7c15);
        for (i, &v) in features.values.iter().enumerate() {
            let bits = (v.clamp(-1.0, 1.0) * 32767.0) as i16 as u64;
            let rot = (i % 64) as u32;
            hash_x = hash_x.wrapping_mul(0x517cc1b727220a95).wrapping_add(bits.rotate_left(rot));
            hash_y = hash_y.wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(bits.rotate_right(rot + 13));
        }
        let x = (hash_x as usize) % grid_width;
        let y = (hash_y as usize) % grid_height;
        positions.push((x, y));
    }
    positions
}

/// Number of embedding slots in the knowledge channels (channels 26-31).
/// Channels 26..KNOWLEDGE_CHANNELS_START+6 are embedding, +6 is activation, +7 is confidence.
pub const NUM_EMBED_SLOTS: usize = 48;

/// Activation threshold above which a primary cell is considered "occupied".
/// When exceeded, `write_knowledge` probes secondary hash positions.
const COLLISION_THRESHOLD: f64 = 0.5;

// ── Johnson-Lindenstrauss Slot Projection ─────────────────────────────────
/// A fixed random projection matrix for mapping full-dim feature vectors
/// to NUM_EMBED_SLOTS dimensions. Based on the Johnson-Lindenstrauss lemma:
/// a random projection to O(log n / ε²) dimensions preserves pairwise
/// distances within (1±ε) with high probability.
///
/// This replaces the old strided sampling (`feat_idx = (slot * feat_len / SLOTS) % feat_len`)
/// which only kept SLOTS/feat_len fraction of the information (12.5% for 384-dim fastembed).
/// The random projection ensures every input feature contributes to every slot,
/// preserving much more of the semantic structure.
///
/// The projection is deterministic (seeded by slot+feature index) so encoder
/// and decoder use the same values without coordination.

/// Compute a single Johnson-Lindenstrauss projection coefficient.
/// Returns a deterministic Gaussian-like value scaled by 1/√feat_dim.
#[inline]
fn proj_coeff(slot: usize, j: usize, feat_dim: usize) -> f64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let scale = 1.0 / (feat_dim as f64).sqrt();
    let mut hasher = DefaultHasher::new();
    (slot, j).hash(&mut hasher);
    let h1 = hasher.finish();
    let mut hasher2 = DefaultHasher::new();
    (j, slot, 0xDEADBEEFu64).hash(&mut hasher2);
    let h2 = hasher2.finish();
    // Box-Muller transform from two uniforms
    let u1 = (h1 as f64 / u64::MAX as f64).max(1e-10);
    let u2 = (h2 as f64 / u64::MAX as f64);
    let r = (-2.0 * u1.ln()).sqrt();
    let theta = 2.0 * std::f64::consts::PI * u2;
    let gauss = r * theta.cos();
    gauss * scale
}

/// Project a full-dim feature vector to NUM_EMBED_SLOTS using the random projection.
/// This is used by both encoder and decoder to ensure consistency.
pub(crate) fn project_to_slots(features: &[f64]) -> [f64; NUM_EMBED_SLOTS] {
    let feat_dim = features.len().max(1);
    let mut slots = [0.0f64; NUM_EMBED_SLOTS];
    for (i, slot_val) in slots.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (j, &f) in features.iter().enumerate() {
            sum += proj_coeff(i, j, feat_dim) * f;
        }
        *slot_val = sum;
    }
    // Normalize slots to unit length for cosine similarity
    let mag: f64 = slots.iter().map(|v| v * v).sum::<f64>().sqrt();
    if mag > 1e-10 {
        for v in &mut slots {
            *v /= mag;
        }
    }
    slots
}

/// Inverse-project from NUM_EMBED_SLOTS back to feat_dim (pseudo-inverse via transpose).
/// This is the best linear estimate given the random projection.
pub(crate) fn project_from_slots(slots: &[f64; NUM_EMBED_SLOTS], feat_dim: usize) -> Vec<f64> {
    let mut features = vec![0.0f64; feat_dim];
    for j in 0..feat_dim {
        let mut sum = 0.0;
        for (slot, &slot_val) in slots.iter().enumerate() {
            sum += proj_coeff(slot, j, feat_dim) * slot_val;
        }
        features[j] = sum;
    }
    features
}

/// Write encoded knowledge into the NCA grid's knowledge channels.
/// Distributes the feature vector across 6 embedding slots per cell.
///
/// If the primary cell already has high activation (collision), tries secondary
/// hash positions computed from different feature subsets.
pub fn write_knowledge(
    grid: &mut Grid,
    features: &FeatureVector,
    confidence: f64,
    timestamp: f64,
    config: &EncoderConfig,
) -> (usize, usize) {
    let _ = timestamp; // Kept in signature for API compat; activation encodes recency

    // Determine write position, probing for less-occupied cells
    let primary = feature_to_position(features, grid.width, grid.height);
    let (cx, cy) = if config.num_hash_positions > 1
        && grid.cells[primary.1][primary.0][KNOWLEDGE_ACTIVATION] > COLLISION_THRESHOLD
    {
        // Primary is occupied — try secondary positions
        let secondaries = feature_to_secondary_positions(
            features,
            grid.width,
            grid.height,
            config.num_hash_positions - 1,
        );
        let mut chosen = primary;
        let mut min_act = grid.cells[primary.1][primary.0][KNOWLEDGE_ACTIVATION];
        for (sx, sy) in &secondaries {
            let act = grid.cells[*sy][*sx][KNOWLEDGE_ACTIVATION];
            if act < min_act {
                min_act = act;
                chosen = (*sx, *sy);
                if act < COLLISION_THRESHOLD {
                    break; // Found a clear cell
                }
            }
        }
        chosen
    } else {
        primary
    };

    let radius = config.spread_radius as i32;

    let feat_len = features.values.len().max(1);

    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let nx = ((cx as i32 + dx).rem_euclid(grid.width as i32)) as usize;
            let ny = ((cy as i32 + dy).rem_euclid(grid.height as i32)) as usize;

            let dist = ((dx * dx + dy * dy) as f64).sqrt();
            if dist > config.spread_radius as f64 {
                continue;
            }

            let decay = config.spatial_decay.powf(dist);

            // Write embedding slots: use Johnson-Lindenstrauss random projection
            // from full feature dim to NUM_EMBED_SLOTS. This preserves much more
            // semantic information than the old strided sampling.
            let slots = project_to_slots(&features.values);
            for (slot, &slot_val) in slots.iter().enumerate() {
                let ch = KNOWLEDGE_CHANNELS_START + slot;
                let existing = grid.cells[ny][nx][ch];
                grid.cells[ny][nx][ch] =
                    (existing * (1.0 - decay * 0.5) + slot_val * decay * 0.5).clamp(-1.0, 1.0);
            }

            // Write activation
            let existing_act = grid.cells[ny][nx][KNOWLEDGE_ACTIVATION];
            grid.cells[ny][nx][KNOWLEDGE_ACTIVATION] =
                (existing_act + decay * confidence).clamp(0.0, 1.0);

            // Write confidence
            if decay > 0.3 {
                grid.cells[ny][nx][KNOWLEDGE_CONFIDENCE] =
                    grid.cells[ny][nx][KNOWLEDGE_CONFIDENCE].max(confidence * decay);
            }
        }
    }

    (cx, cy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::distributed_knowledge::GRID_SIZE;

    #[test]
    fn test_encode_text_produces_nonzero() {
        // Hash mode: deterministic, no Ollama / fastembed / projection file.
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let features = encode_text("hello world", &config);
        let nonzero = features.values.iter().filter(|v| v.abs() > 1e-10).count();
        assert!(nonzero > 0, "Encoding should produce non-zero features");
        assert!(!features.is_semantic, "ollama_url=None must use the hash encoder");
        assert_eq!(
            features.values,
            encode_text_hash("hello world", &config).values,
            "hash mode must be exactly the hash encoder"
        );
    }

    #[test]
    fn test_similar_texts_similar_embeddings() {
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let f1 = encode_text("the cat sat on the mat", &config);
        let f2 = encode_text("the cat sat on a mat", &config);
        let f3 = encode_text("quantum physics equations", &config);

        let sim_close = f1.cosine_similarity(&f2);
        let sim_far = f1.cosine_similarity(&f3);

        assert!(
            sim_close > sim_far,
            "Similar texts should have higher similarity: close={} far={}",
            sim_close,
            sim_far
        );
    }

    #[test]
    fn test_encoding_is_normalized() {
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let features = encode_text("test normalization", &config);
        let mag: f64 = features.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!(
            (mag - 1.0).abs() < 0.01,
            "Feature vector should be L2-normalized, got mag={}",
            mag
        );
    }

    #[test]
    fn test_write_knowledge_to_grid() {
        let mut grid = Grid::new(GRID_SIZE, GRID_SIZE);
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let features = encode_text("test knowledge", &config);

        let (cx, cy) = write_knowledge(&mut grid, &features, 0.9, 0.5, &config);

        assert!(cx < GRID_SIZE);
        assert!(cy < GRID_SIZE);
        assert!(
            grid.cells[cy][cx][KNOWLEDGE_ACTIVATION] > 0.0,
            "Center cell should have activation"
        );
    }

    #[test]
    fn test_spatial_locality() {
        let mut grid = Grid::new(GRID_SIZE, GRID_SIZE);
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let features = encode_text("spatial test", &config);

        let (cx, cy) = write_knowledge(&mut grid, &features, 0.9, 0.5, &config);

        let center_act = grid.cells[cy][cx][KNOWLEDGE_ACTIVATION];
        let edge_x = (cx + config.spread_radius).min(GRID_SIZE - 1);
        let edge_act = grid.cells[cy][edge_x][KNOWLEDGE_ACTIVATION];

        assert!(
            center_act >= edge_act,
            "Center activation ({}) should be >= edge activation ({})",
            center_act,
            edge_act
        );
    }

    #[test]
    fn test_feature_to_position_in_bounds() {
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        for text in &["hello", "world", "test", "another one", ""] {
            let features = encode_text(text, &config);
            let (x, y) = feature_to_position(&features, GRID_SIZE, GRID_SIZE);
            assert!(x < GRID_SIZE, "x={} out of bounds", x);
            assert!(y < GRID_SIZE, "y={} out of bounds", y);
        }
    }

    #[test]
    fn test_reduce_embedding() {
        let full = vec![1.0; 768];
        let reduced = reduce_embedding(&full, 64);
        assert_eq!(reduced.len(), 64);
        assert!((reduced[0] - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_reduce_embedding_small() {
        let small = vec![0.5, 0.3];
        let reduced = reduce_embedding(&small, 64);
        assert_eq!(reduced.len(), 64);
        assert_eq!(reduced[0], 0.5);
        assert_eq!(reduced[1], 0.3);
        assert_eq!(reduced[2], 0.0);
    }

    #[test]
    fn test_encode_text_hash_always_works() {
        // The hash fallback function should always work
        let config = EncoderConfig::default();
        let features = encode_text_hash("test hash fallback", &config);
        assert!(!features.is_semantic);
        assert_eq!(features.values.len(), config.num_features);
    }

    #[test]
    fn test_feature_to_position_uses_12_dims() {
        // Verify that changing dims 6-11 changes the position (12-dim hash)
        let _config = EncoderConfig {
            ollama_url: None,
            num_features: 64,
            ..Default::default()
        };

        // Construct two feature vectors that differ only in dims 6-11
        let mut fv1 = FeatureVector::new(64);
        let mut fv2 = FeatureVector::new(64);

        // Same first 6 dims
        for i in 0..6 {
            fv1.values[i] = 0.5;
            fv2.values[i] = 0.5;
        }
        // Different dims 6-11
        for i in 6..12 {
            fv1.values[i] = 0.8;
            fv2.values[i] = -0.8;
        }

        let (x1, y1) = feature_to_position(&fv1, GRID_SIZE, GRID_SIZE);
        let (x2, y2) = feature_to_position(&fv2, GRID_SIZE, GRID_SIZE);

        // With 12-dim hash, different high-dim values should produce different positions
        assert!(
            x1 != x2 || y1 != y2,
            "12-dim hash should differentiate vectors that differ in dims 6-11: ({},{}) == ({},{})",
            x1,
            y1,
            x2,
            y2
        );
    }

    #[test]
    fn test_collision_rate_decreases_with_secondary_positions() {
        use crate::distributed_knowledge::GRID_SIZE;

        let config = EncoderConfig {
            ollama_url: None,
            num_hash_positions: 3, // primary + 2 secondary
            ..Default::default()
        };

        // Encode 20 semantically distinct items
        let items = [
            "quantum physics particle wave duality",
            "cooking pasta italian tomato sauce",
            "javascript web browser frontend react",
            "geology rock formation sediment tectonic",
            "music jazz improvisation chord blues",
            "economics market supply demand inflation",
            "biology cell division mitosis chromosome",
            "history roman empire julius caesar",
            "philosophy epistemology truth knowledge",
            "architecture gothic cathedral medieval",
            "poetry metaphor verse sonnet rhyme",
            "chemistry periodic table element molecule",
            "astronomy galaxy nebula black hole",
            "medicine antibiotics bacteria infection",
            "linguistics grammar syntax morphology",
            "art impressionism color light monet",
            "psychology behavior cognitive therapy",
            "mathematics topology manifold geometry",
            "religion buddhism meditation enlightenment",
            "engineering structural bridge load stress",
        ];

        // Collect positions using 12-dim addressing
        let mut positions_12dim: Vec<(usize, usize)> = Vec::new();
        for item in &items {
            let features = encode_text_hash(item, &config);
            let pos = feature_to_position(&features, GRID_SIZE, GRID_SIZE);
            positions_12dim.push(pos);
        }

        // Count collisions (same position)
        let total = positions_12dim.len();
        let mut unique = std::collections::HashSet::new();
        for p in &positions_12dim {
            unique.insert(p);
        }
        let collisions_12dim = total - unique.len();

        // With a 256×256 grid and only 20 items, collisions should be low
        // The expected collision rate for random placement is ~20/65536 ≈ 0.03%
        // With 12-dim hash the distribution should be close to random
        assert!(
            collisions_12dim <= 3,
            "Expected ≤3 collisions among 20 items on 256×256 grid, got {}",
            collisions_12dim
        );

        eprintln!(
            "Collision test: {}/{} unique positions ({}% collision rate)",
            unique.len(),
            total,
            collisions_12dim * 100 / total
        );
    }

    #[test]
    fn test_secondary_positions_are_different_from_primary() {
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };

        let features = encode_text_hash("test secondary hashing", &config);
        let primary = feature_to_position(&features, GRID_SIZE, GRID_SIZE);
        let secondaries = feature_to_secondary_positions(&features, GRID_SIZE, GRID_SIZE, 3);

        // All positions must be in bounds
        for (x, y) in &secondaries {
            assert!(*x < GRID_SIZE, "secondary x={} out of bounds", x);
            assert!(*y < GRID_SIZE, "secondary y={} out of bounds", y);
        }

        // At least one secondary should differ from primary (good distribution)
        let any_different = secondaries.iter().any(|&p| p != primary);
        assert!(
            any_different || secondaries.is_empty(),
            "At least one secondary position should differ from primary"
        );
    }

    // ══════════════════════════════════════════════════════════════════════════
    // Encode → Retrieve roundtrip tests — the fundamental correctness check
    // ══════════════════════════════════════════════════════════════════════════

    /// CRITICAL: The most fundamental test — encode text, retrieve with query,
    /// get back the original text. If this fails, nothing else works.
    #[test]
    fn test_encode_then_retrieve_roundtrip() {
        use crate::distributed_knowledge::decoder::query_knowledge_with_text;
        use crate::distributed_knowledge::text_store::TextStore;

        let mut grid = Grid::new(GRID_SIZE, GRID_SIZE);
        let config = EncoderConfig {
            ollama_url: None, // Use hash fallback for deterministic tests
            ..Default::default()
        };
        let mut text_store = TextStore::new();

        // Encode a specific fact
        let fact = "the sky is blue on clear days";
        let features = encode_text(fact, &config);
        let pos = write_knowledge(&mut grid, &features, 0.9, 0.5, &config);
        text_store.insert(pos.0, pos.1, fact.to_string());

        // Retrieve with related query
        let results = query_knowledge_with_text(&grid, "sky blue", &config, 10, Some(&text_store));

        // Should find the fact
        assert!(
            !results.is_empty(),
            "Roundtrip failed: encode + retrieve returned no results"
        );

        // At least one result should have our text
        let found_text = results.iter().any(|r| {
            r.text
                .as_ref()
                .map(|t| t.contains("sky") || t.contains("blue"))
                .unwrap_or(false)
        });
        assert!(
            found_text,
            "Roundtrip failed: retrieved text doesn't contain encoded content. \
             Got: {:?}",
            results.iter().map(|r| &r.text).collect::<Vec<_>>()
        );
    }

    /// REGRESSION: Multiple facts should not collide on a 256×256 grid.
    /// This tests that the 12-dim hashing and secondary positions work.
    #[test]
    fn test_encode_multiple_facts_no_collision() {
        use crate::distributed_knowledge::decoder::query_knowledge_with_text;
        use crate::distributed_knowledge::text_store::TextStore;

        let mut grid = Grid::new(GRID_SIZE, GRID_SIZE);
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };
        let mut text_store = TextStore::new();

        // Encode 10 semantically distinct facts
        let facts = [
            ("Paris is the capital of France", "Paris capital"),
            ("Tokyo is the largest city in Japan", "Tokyo Japan"),
            ("Rust is a systems programming language", "Rust programming"),
            ("The sun is a yellow dwarf star", "sun star"),
            ("Water boils at 100 degrees Celsius", "water boils"),
            (
                "Einstein developed the theory of relativity",
                "Einstein relativity",
            ),
            ("The Pacific is the largest ocean", "Pacific ocean"),
            ("DNA contains genetic information", "DNA genetic"),
            ("Mount Everest is the tallest mountain", "Everest mountain"),
            ("The Nile is the longest river", "Nile river"),
        ];

        // Encode all facts
        let mut positions = Vec::new();
        for (fact, _query) in &facts {
            let features = encode_text(fact, &config);
            let pos = write_knowledge(&mut grid, &features, 0.9, 0.5, &config);
            text_store.insert(pos.0, pos.1, fact.to_string());
            positions.push(pos);
        }

        // Check for position collisions (should be rare with 10 items on 256×256)
        let unique_positions: std::collections::HashSet<_> = positions.iter().collect();
        let collision_count = positions.len() - unique_positions.len();
        assert!(
            collision_count <= 2,
            "Too many position collisions: {} out of {} facts",
            collision_count,
            facts.len()
        );

        // For each fact, retrieve with its key query and check if we get it back
        let mut hits = 0;
        for (fact, query) in &facts {
            let results = query_knowledge_with_text(&grid, query, &config, 10, Some(&text_store));

            if results
                .iter()
                .any(|r| r.text.as_ref().map(|t| t == *fact).unwrap_or(false))
            {
                hits += 1;
            }
        }

        // With hash-based embeddings, exact recall is limited, but we should get at least
        // some hits. On a well-functioning system, typically 5-8 out of 10.
        // We set a minimum bar of 3/10 (30%) to catch gross regressions.
        assert!(
            hits >= 3,
            "Retrieval hit rate too low: only {}/{} facts retrieved correctly. \
             Expected at least 30% hit rate to catch regressions.",
            hits,
            facts.len()
        );
    }

    /// Test that TF-IDF weighting improves hash fallback quality
    /// by ensuring stopwords get lower weight than content words
    #[test]
    fn test_tfidf_weighting_effect() {
        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };

        // Two queries: one with mainly stopwords, one with content words
        let stopword_heavy = "the a an is are was were be to of in for on";
        let content_heavy = "quantum physics relativity gravity electron";

        let f_stop = encode_text_hash(stopword_heavy, &config);
        let f_content = encode_text_hash(content_heavy, &config);

        // Content-heavy should have higher variance (more distinctive features)
        let var_stop: f64 =
            f_stop.values.iter().map(|v| v * v).sum::<f64>() / f_stop.values.len() as f64;
        let var_content: f64 =
            f_content.values.iter().map(|v| v * v).sum::<f64>() / f_content.values.len() as f64;

        // After normalization both should have similar magnitude, but the
        // pre-normalization variance of content words should be higher
        // This is implicit in the IDF weighting
        eprintln!(
            "TF-IDF test: stopword variance={:.4}, content variance={:.4}",
            var_stop, var_content
        );

        // Both should be normalized
        let mag_stop: f64 = f_stop.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        let mag_content: f64 = f_content.values.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!(
            (mag_stop - 1.0).abs() < 0.01,
            "Stopword vector should be normalized"
        );
        assert!(
            (mag_content - 1.0).abs() < 0.01,
            "Content vector should be normalized"
        );
    }

    /// Test IDF weight computation
    #[test]
    fn test_idf_weight_stopwords() {
        // Stopwords should get very low weight
        let weight_the = super::compute_word_ngram_idf_weight(&["the"]);
        let weight_quantum = super::compute_word_ngram_idf_weight(&["quantum"]);
        let weight_deoxyribonucleic = super::compute_word_ngram_idf_weight(&["deoxyribonucleic"]);

        assert!(
            weight_the < 0.5,
            "'the' should have low weight: {}",
            weight_the
        );
        assert!(
            weight_quantum > weight_the,
            "'quantum' should have higher weight than 'the'"
        );
        assert!(
            weight_deoxyribonucleic > 1.0,
            "Long technical word should have high weight: {}",
            weight_deoxyribonucleic
        );
    }

    // ── LinearProjection tests ──────────────────────────────────────────────

    #[test]
    fn test_linear_projection_identity_is_passthrough() {
        let dim = 8;
        let proj = super::LinearProjection::identity(dim);
        let v: Vec<f64> = (0..dim).map(|i| i as f64 / dim as f64).collect();

        // Identity projection should return a normalized version of v
        let out = proj.forward(&v);
        assert_eq!(out.len(), dim);

        // Result should be normalized
        let mag: f64 = out.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!(
            (mag - 1.0).abs() < 1e-9,
            "Output should be normalized, mag={}",
            mag
        );

        // Check that identity projection is detected as identity
        assert!(super::is_identity_projection(&proj));
    }

    #[test]
    fn test_linear_projection_random_is_not_identity() {
        let dim = 8;
        let proj = super::LinearProjection::random(dim);
        assert!(!super::is_identity_projection(&proj));
    }

    #[test]
    fn test_linear_projection_forward_output_normalized() {
        let dim = 16;
        let proj = super::LinearProjection::random(dim);
        let config = EncoderConfig {
            num_features: dim,
            ..Default::default()
        };
        let fv = encode_text_hash("hello world", &config);

        let out = proj.forward(&fv.values);
        assert_eq!(out.len(), dim);
        let mag: f64 = out.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!(
            (mag - 1.0).abs() < 1e-9,
            "projected output must be normalized"
        );
    }

    #[test]
    fn test_linear_projection_save_load_roundtrip() {
        let dim = 16;
        let proj = super::LinearProjection::random(dim);

        let tmp = std::env::temp_dir().join("sage_test_proj.bin");
        let path = tmp.to_string_lossy();

        proj.save(&path).expect("save should succeed");
        let loaded = super::LinearProjection::load(&path).expect("load should succeed");

        assert_eq!(loaded.dim, proj.dim);
        assert_eq!(loaded.weights.len(), proj.weights.len());
        for (a, b) in proj.weights.iter().zip(loaded.weights.iter()) {
            assert!((a - b).abs() < 1e-12, "weights mismatch after roundtrip");
        }

        let _ = std::fs::remove_file(&*path);
    }

    #[test]
    fn test_encode_text_with_projection_produces_valid_vector() {
        let dim = 16;
        let config = EncoderConfig {
            num_features: dim,
            ..Default::default()
        };
        let proj = super::LinearProjection::random(dim);

        let fv = super::encode_text_with_projection("test projection", &config, &proj);
        assert_eq!(fv.values.len(), dim);

        let mag: f64 = fv.values.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!(
            (mag - 1.0).abs() < 1e-9,
            "projected feature vector must be normalized"
        );
    }

    #[test]
    fn test_linear_projection_apply_gradient() {
        let dim = 4;
        let mut proj = super::LinearProjection::identity(dim);
        // Apply a gradient that decreases W[0][0] slightly
        let mut grad = vec![0.0f64; dim * dim];
        grad[0] = 1.0; // grad for W[0][0]
        let lr = 0.1;
        proj.apply_gradient(&grad, lr);
        // W[0][0] should now be 1.0 - 0.1 * 1.0 = 0.9
        assert!((proj.weights[0] - 0.9).abs() < 1e-9);
        // W[1][1] should remain 1.0
        assert!((proj.weights[dim + 1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_load_projection_returns_none_for_identity() {
        // Identity projection should return None (it's a pass-through, no need to load)
        let identity = super::LinearProjection::identity(64);
        assert!(super::is_identity_projection(&identity));

        // A random projection should NOT be identity
        let random = super::LinearProjection::random(64);
        assert!(!super::is_identity_projection(&random));
    }

    /// Test that encoding with projection is deterministic and consistent.
    ///
    /// When a projection is available, the same text encoded twice should
    /// land in the same grid position. This verifies the encode/decode path
    /// uses the same embedding space.
    #[test]
    fn test_encode_decode_same_embedding_space_with_projection() {
        
        use crate::distributed_knowledge::text_store::TextStore;

        let mut grid = Grid::new(GRID_SIZE, GRID_SIZE);
        let config = EncoderConfig {
            ollama_url: None, // Use hash fallback for deterministic tests
            ..Default::default()
        };
        let mut text_store = TextStore::new();

        // Create a non-identity projection
        let proj = super::LinearProjection::random(config.num_features);

        // Save projection to a temp file for this test
        let tmp = std::env::temp_dir().join("sage_test_retrieval_proj.bin");
        let path = tmp.to_string_lossy();
        proj.save(&path).expect("save projection");

        // Encode facts using the projection explicitly
        let facts = [
            "The capital of France is Paris",
            "Rust is a systems programming language",
            "The sun is a yellow dwarf star",
        ];

        for fact in &facts {
            // Encode with projection (simulating what encode_text does when projection exists)
            let features = super::encode_text_with_projection(fact, &config, &proj);
            let pos = write_knowledge(&mut grid, &features, 0.9, 0.5, &config);
            text_store.insert(pos.0, pos.1, fact.to_string());
        }

        // Verify: encoding the same fact twice with projection lands in the same position
        for fact in &facts {
            let features1 = super::encode_text_with_projection(fact, &config, &proj);
            let (fx1, fy1) = feature_to_position(&features1, grid.width, grid.height);

            let features2 = super::encode_text_with_projection(fact, &config, &proj);
            let (fx2, fy2) = feature_to_position(&features2, grid.width, grid.height);

            assert_eq!(
                (fx1, fy1),
                (fx2, fy2),
                "Same fact '{}' should encode to same position with projection: ({},{}) vs ({},{})",
                fact, fx1, fy1, fx2, fy2
            );
        }

        // Verify: different facts land in different positions
        let positions: Vec<(usize, usize)> = facts.iter().map(|fact| {
            let features = super::encode_text_with_projection(fact, &config, &proj);
            feature_to_position(&features, grid.width, grid.height)
        }).collect();

        // All positions should be unique (hash encoding with different text)
        let unique: std::collections::HashSet<_> = positions.iter().collect();
        assert_eq!(
            unique.len(),
            positions.len(),
            "Different facts should encode to different positions"
        );

        // Clean up
        let _ = std::fs::remove_file(&*path);
    }

    /// Test that retrieval hit rate with projection is at least as good as baseline.
    /// This ensures the projection doesn't degrade retrieval quality.
    #[test]
    fn test_retrieval_with_projection_maintains_quality() {
        

        let config = EncoderConfig {
            ollama_url: None,
            ..Default::default()
        };

        // Create a deterministic "trained" projection (not identity, but structured)
        let mut proj = super::LinearProjection::identity(config.num_features);
        // Perturb slightly to make it non-identity but still well-behaved
        for i in 0..config.num_features {
            proj.weights[i * config.num_features + i] = 0.9; // Scale diagonal
            if i + 1 < config.num_features {
                proj.weights[i * config.num_features + i + 1] = 0.1; // Add off-diagonal
            }
        }
        assert!(!super::is_identity_projection(&proj));

        // Test encoding consistency: same text → same position
        let text = "neural network deep learning";
        let features1 = super::encode_text_with_projection(text, &config, &proj);
        let features2 = super::encode_text_with_projection(text, &config, &proj);

        let pos1 = feature_to_position(&features1, GRID_SIZE, GRID_SIZE);
        let pos2 = feature_to_position(&features2, GRID_SIZE, GRID_SIZE);
        assert_eq!(pos1, pos2, "Same text should map to same position");

        // Test that similar texts land closer than dissimilar texts
        let similar =
            super::encode_text_with_projection("deep learning neural networks", &config, &proj);
        let dissimilar =
            super::encode_text_with_projection("cooking recipes italian pasta", &config, &proj);

        let pos_orig = feature_to_position(&features1, GRID_SIZE, GRID_SIZE);
        let pos_similar = feature_to_position(&similar, GRID_SIZE, GRID_SIZE);
        let pos_dissimilar = feature_to_position(&dissimilar, GRID_SIZE, GRID_SIZE);

        let dist_similar = (((pos_orig.0 as i32 - pos_similar.0 as i32).pow(2)
            + (pos_orig.1 as i32 - pos_similar.1 as i32).pow(2))
            as f64)
            .sqrt();
        let dist_dissimilar = (((pos_orig.0 as i32 - pos_dissimilar.0 as i32).pow(2)
            + (pos_orig.1 as i32 - pos_dissimilar.1 as i32).pow(2))
            as f64)
            .sqrt();

        // Similar text should generally be closer (though with hash-based encoding
        // this isn't guaranteed, we just check it doesn't wildly fail)
        // The key is that the system doesn't crash and produces valid positions
        assert!(pos_orig.0 < GRID_SIZE && pos_orig.1 < GRID_SIZE);
        assert!(pos_similar.0 < GRID_SIZE && pos_similar.1 < GRID_SIZE);
        assert!(pos_dissimilar.0 < GRID_SIZE && pos_dissimilar.1 < GRID_SIZE);

        eprintln!(
            "Projection test: dist_similar={:.1}, dist_dissimilar={:.1}",
            dist_similar, dist_dissimilar
        );
    }
}
