//! Shared types for SAGE's learning pipeline:
//! ingest (files → [`Document`]) → chunk ([`Chunk`]) → store → retrieve ([`RetrievalResult`]) → answer.
//!
//! These are the contracts between modules. Change them only deliberately.

use serde::{Deserialize, Serialize};

/// A document read from disk, split into sections by its own structure (headings).
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    /// Canonical identifier: absolute path for files, or a URI/name for other sources.
    /// Re-learning the same `source` replaces its previous chunks.
    pub source: String,
    /// Human-readable title (first H1, Gutenberg "Title:", HTML <title>, PDF metadata, or file stem).
    pub title: String,
    /// Detected format: "markdown", "text", "html", "pdf", ...
    pub format: String,
    /// Ordered sections. A document with no headings has one section with an empty `heading_path`.
    pub sections: Vec<Section>,
    /// Lowercase hex SHA-256 of the raw source bytes. Used to skip unchanged files.
    pub content_hash: String,
}

/// A run of text under one heading path.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Heading ancestry, outermost first, e.g. `["Project Kestrel", "Deployment"]`. Empty if none.
    pub heading_path: Vec<String>,
    /// Plain-text body (markup stripped). Paragraphs separated by a blank line ("\n\n").
    pub text: String,
}

/// A retrievable piece of a document, produced by the chunker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    /// Heading ancestry of the section this chunk came from.
    pub heading_path: Vec<String>,
    /// Original text: what users see and what the LLM reads.
    pub text: String,
    /// What gets embedded: a short context header (document title + heading path) followed by `text`.
    /// Must fit the embedder's token window. Not persisted.
    #[serde(skip)]
    pub embed_text: String,
    /// 0-based position of this chunk within its document.
    pub ordinal: u32,
}

/// How confident the retriever is that a hit (or a whole result) is actually relevant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    None,
    Low,
    Medium,
    High,
}

/// One retrieved chunk.
#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    /// Stable id of the chunk within its store.
    pub chunk_id: u64,
    /// `Document::source` of the chunk's document.
    pub source: String,
    /// `Document::title` of the chunk's document.
    pub title: String,
    pub heading_path: Vec<String>,
    /// The chunk's original text.
    pub text: String,
    /// Optional wider context (e.g. neighbouring chunks) for LLM prompts. `None` if not expanded.
    pub context: Option<String>,
    /// Cosine similarity from the dense embedder, if dense retrieval ran.
    pub dense_score: Option<f32>,
    /// Lexical (BM25-style) score, if lexical retrieval ran.
    pub lexical_score: Option<f32>,
    /// Cross-encoder rerank score, if a reranker ran.
    pub rerank_score: Option<f32>,
    /// Final ordering score (higher is better). Comparable only within one result.
    pub score: f32,
    /// Calibrated relevance judgement for this hit.
    pub relevance: Confidence,
    /// A newer passage that updates this one (corrections, `crate::corrections`). Set only by
    /// `Sage::search` with `[memory] corrections` on; the retriever never sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<SupersededBy>,
}

/// The newer passage that updates a hit: a correction learned later states a different value
/// for the same thing ("the console moved to port 7643"). The hit is still returned; this says
/// which statement changed and where the newer one is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SupersededBy {
    /// The newer passage's chunk id. It may or may not be among the returned hits.
    pub chunk_id: u64,
    /// `Document::source` and title of the newer passage's document.
    pub source: String,
    pub title: String,
    /// When the newer passage's document was learned (Unix seconds).
    pub learned_at: u64,
    /// The newer passage's sentence that states the change.
    pub statement: String,
    /// This hit's sentence that the newer statement updates. Other facts in the hit may still
    /// hold: a correction updates one statement, and the whole passage is marked.
    pub updates: String,
}

/// The result of one retrieval.
#[derive(Clone, Debug, Serialize)]
pub struct RetrievalResult {
    pub query: String,
    /// Best first.
    pub hits: Vec<Hit>,
    /// Overall judgement: does the store hold knowledge that answers this query?
    /// `Confidence::None` means the caller should abstain ("I haven't learned anything about that").
    pub confidence: Confidence,
    pub elapsed_ms: u64,
}
