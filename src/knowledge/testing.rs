//! Test helpers: small deterministic embedders and store builders. No models, no network.

use std::collections::HashMap;

use crate::embed::{EmbedError, Embedder};

use super::calibration::{Calibration, Thresholds};
use super::chunk::chunk_document;
use super::lexical::{for_each_term, term_hash};
use super::store::KnowledgeStore;
use super::types::{Document, Section};
use super::vecmath::l2_normalize;

/// Feature-hashed bag of index terms (signed), L2-normalised. Cosine ≈ shared-term overlap.
pub(crate) struct BowEmbedder {
    id: String,
    dim: usize,
}

impl BowEmbedder {
    /// Id `test:bow`.
    pub(crate) fn new(dim: usize) -> Self {
        Self::with_id("test:bow", dim)
    }

    pub(crate) fn with_id(id: &str, dim: usize) -> Self {
        BowEmbedder { id: id.to_string(), dim }
    }

    pub(crate) fn vector(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0.0f32; self.dim];
        for_each_term(text, |t| {
            let h = term_hash(t);
            let i = (h % self.dim as u64) as usize;
            v[i] += if h >> 63 == 0 { 1.0 } else { -1.0 };
        });
        l2_normalize(&mut v);
        v
    }
}

impl Embedder for BowEmbedder {
    fn id(&self) -> &str {
        &self.id
    }
    fn dim(&self) -> usize {
        self.dim
    }
    fn max_tokens(&self) -> usize {
        256
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| self.vector(t)).collect())
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(self.vector(text))
    }
}

/// Returns scripted vectors for known queries; bag-of-words otherwise.
pub(crate) struct ScriptedEmbedder {
    bow: BowEmbedder,
    queries: HashMap<String, Vec<f32>>,
}

impl ScriptedEmbedder {
    pub(crate) fn new(id: &str, dim: usize) -> Self {
        ScriptedEmbedder { bow: BowEmbedder::with_id(id, dim), queries: HashMap::new() }
    }

    pub(crate) fn with_query(mut self, query: &str, v: Vec<f32>) -> Self {
        assert_eq!(v.len(), self.bow.dim);
        self.queries.insert(query.to_string(), v);
        self
    }
}

impl Embedder for ScriptedEmbedder {
    fn id(&self) -> &str {
        self.bow.id()
    }
    fn dim(&self) -> usize {
        self.bow.dim()
    }
    fn max_tokens(&self) -> usize {
        self.bow.max_tokens()
    }
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.bow.embed_documents(texts)
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        match self.queries.get(text) {
            Some(v) => Ok(v.clone()),
            None => self.bow.embed_query(text),
        }
    }
}

/// A document with the given `(heading_path, text)` sections.
pub(crate) fn doc(source: &str, title: &str, sections: &[(&[&str], &str)]) -> Document {
    Document {
        source: source.to_string(),
        title: title.to_string(),
        format: "markdown".to_string(),
        sections: sections
            .iter()
            .map(|(h, t)| Section { heading_path: h.iter().map(|s| s.to_string()).collect(), text: t.to_string() })
            .collect(),
        content_hash: format!("hash-of-{source}"),
    }
}

/// Chunk, embed and upsert `docs` with `emb`.
pub(crate) fn build_store(emb: &dyn Embedder, docs: &[Document]) -> KnowledgeStore {
    let mut store = KnowledgeStore::new(emb.id(), emb.dim());
    for d in docs {
        let chunks = chunk_document(d, emb.max_tokens());
        let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
        let embs = emb.embed_documents(&texts).unwrap();
        store.upsert_document(d, chunks, embs).unwrap();
    }
    store
}

/// Default calibration plus dense thresholds for the `test:` embedders.
pub(crate) fn test_calibration() -> Calibration {
    let mut c = Calibration::default();
    c.dense.insert("test:".to_string(), Thresholds { high: 0.5, medium: 0.35, low: 0.2 });
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bow_embedder_is_deterministic_and_normalised() {
        let e = BowEmbedder::new(128);
        let a = e.vector("Kestrel gateway port 8443");
        assert_eq!(a, e.vector("kestrel GATEWAY port 8443"));
        let norm: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
        assert!(e.vector("the of and").iter().all(|&x| x == 0.0));
    }
}
