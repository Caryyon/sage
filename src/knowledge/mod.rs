//! SAGE's knowledge system: chunking, the persistent knowledge store, and retrieval.
//! See docs/v0.7-learning-design.md.

pub mod types;

pub use types::{Chunk, Confidence, Document, Hit, RetrievalResult, Section};
