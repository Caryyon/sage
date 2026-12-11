//! SAGE's knowledge system: chunking, the persistent knowledge store, and retrieval.
//! See docs/v0.7-learning-design.md.
//!
//! - [`chunk`]: [`Document`] → [`Chunk`]s sized for the embedder's window.
//! - [`store`]: [`KnowledgeStore`] (`knowledge.bin`), atomic saves, the write lock.
//! - [`migrate`]: read-only import of a pre-v0.7 `hdc_store.bin`.
//! - [`lexical`]: the BM25 index and tokenizer.
//! - [`retrieve`]: [`Retriever`] (dense + lexical → fusion → dedup → calibrated confidence).
//! - [`calibration`]: [`Calibration`], features → [`Confidence`].

pub mod calibration;
pub mod chunk;
pub mod dense;
pub mod key_terms;
pub mod lexical;
pub mod migrate;
pub mod retrieve;
pub mod store;
pub(crate) mod storelog;
pub mod timing;
pub mod types;
pub(crate) mod vecmath;

#[cfg(test)]
mod perf;
#[cfg(test)]
pub(crate) mod testing;

pub use calibration::Calibration;
pub use chunk::chunk_document;
pub use retrieve::{RetrievalTrace, RetrieveError, RetrieveOptions, Retriever, RowFilter};
pub use store::{KnowledgeStore, MemoryMeta, Origin, StoreError, UpsertOutcome, WriteLock};
pub use types::{Chunk, Confidence, Document, Hit, RetrievalResult, Section, SupersededBy};
