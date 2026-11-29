//! Text embedders behind one trait.
//!
//! Every knowledge store records the id of the embedder that wrote it, and is only ever
//! queried with that same embedder. There are no silent fallbacks between embedding spaces:
//! if the recorded embedder can't be loaded, that's an error the user sees.
//!
//! Ids (stable, persisted in store headers):
//! - `fastembed:bge-small-en-v1.5`  — default for new stores (384-dim, 512-token window)
//! - `fastembed:all-minilm-l6-v2`   — legacy v0.6 stores (384-dim)
//! - `ollama:nomic-embed-text`      — legacy v0.6 768-dim stores; needs a running Ollama
//! - `hash:v1`                      — deterministic, lexical-only; tests and explicit opt-in only

use std::fmt;

/// Default embedder id for newly created stores.
pub const DEFAULT_EMBEDDER: &str = "fastembed:bge-small-en-v1.5";

/// Errors from loading or running an embedder.
#[derive(Debug)]
pub enum EmbedError {
    /// The id isn't one SAGE knows.
    UnknownEmbedder(String),
    /// The model couldn't be loaded (download failed, files missing, Ollama down, ...).
    Unavailable { id: String, reason: String },
    /// The model loaded but embedding failed.
    Failed(String),
}

impl fmt::Display for EmbedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmbedError::UnknownEmbedder(id) => write!(f, "unknown embedder '{}'", id),
            EmbedError::Unavailable { id, reason } => write!(f, "embedder '{}' unavailable: {}", id, reason),
            EmbedError::Failed(m) => write!(f, "embedding failed: {}", m),
        }
    }
}

impl std::error::Error for EmbedError {}

/// A text embedder. Implementations must return L2-normalized vectors of length `dim()`.
pub trait Embedder: Send + Sync {
    /// Stable id persisted in store headers (see module docs).
    fn id(&self) -> &str;
    /// Output dimensionality.
    fn dim(&self) -> usize;
    /// Maximum input tokens the model actually sees. Text beyond this is truncated by the model,
    /// so the chunker must budget `Chunk::embed_text` to fit.
    fn max_tokens(&self) -> usize;
    /// Embed passages for storage (applies any document-side prefix the model expects).
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
    /// Embed a search query (applies any query-side prefix the model expects).
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError>;
}
