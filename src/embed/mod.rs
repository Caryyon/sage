//! Text embedders behind one trait.
//!
//! Every knowledge store records the id of the embedder that wrote it, and is only ever
//! queried with that same embedder. There are no silent fallbacks between embedding spaces:
//! if the recorded embedder can't be loaded, that's an error the user sees.
//!
//! Ids (stable, persisted in store headers):
//! - `fastembed:bge-small-en-v1.5` — default for new stores: BGE-small-en-v1.5, fp32 ONNX
//!   (fastembed `BGESmallENV15`; 384-dim, 512-token window). Bundled into release binaries.
//! - `fastembed:all-minilm-l6-v2`  — legacy v0.6 stores (384-dim, 256-token window)
//! - `ollama:nomic-embed-text`     — legacy v0.6 768-dim stores; needs a running Ollama
//! - `hash:v1`                     — deterministic, lexical-only; tests and explicit opt-in only
//!
//! Prefixes: BGE queries get `"Represent this sentence for searching relevant passages: "`;
//! nothing else is prefixed (the legacy ids reproduce v0.6, which used none).
//!
//! fastembed models are downloaded on first use into [`crate::paths::fastembed_cache_dir`]
//! (progress on stderr) unless they are bundled, and are loaded once per process.
//!
//! Not offered: fastembed's `BGESmallENV15Q` (Qdrant/bge-small-en-v1.5-onnx-Q). Despite the
//! name it is an fp16 model, and it fails at inference under the ONNX Runtime 1.20.0 that
//! fastembed 4.9.1 links ("Missing Input" in `SkipLayerNormalization`; fixed in ORT 1.20.1).
//! Xenova's int8 `model_quantized.onnx` (34 MB) uses dynamic quantization, so a text's vector
//! depends on the other texts in its batch (cosine down to 0.9935 vs. embedding it alone),
//! which a persisted store can't tolerate.

use serde::Serialize;
use std::fmt;

mod fast;
mod hash;
mod ollama;
pub mod rerank;

#[cfg(feature = "bundled-models")]
mod bundled;
#[cfg(test)]
mod testdata;

pub use fast::{FastEmbedder, BGE_QUERY_PREFIX};
pub use hash::{hash_embed, HashEmbedder, HASH_DIM};
#[cfg(test)]
pub use hash::PermutedHashEmbedder;
pub use ollama::{OllamaEmbedder, DEFAULT_OLLAMA_URL};
pub use rerank::{FastReranker, Reranker, DEFAULT_RERANKER};

/// BGE-small-en-v1.5, fp32 ONNX (fastembed `BGESmallENV15`).
pub const BGE_SMALL: &str = "fastembed:bge-small-en-v1.5";
/// v0.6's fastembed model (fastembed `AllMiniLML6V2`, default options, no prefixes).
pub const LEGACY_MINILM: &str = "fastembed:all-minilm-l6-v2";
/// v0.6's Ollama model (768-dim, no prefixes).
pub const OLLAMA_NOMIC: &str = "ollama:nomic-embed-text";
/// Lexical-only feature hashing; see [`HashEmbedder`].
pub const HASH_V1: &str = "hash:v1";
/// Tests only: `hash:v1`'s dimension, other vectors ([`PermutedHashEmbedder`]). Not a known id
/// ([`available_embedders`]); [`embedder_for_id`] loads it in test builds.
#[cfg(test)]
pub const HASH_PERMUTED: &str = "test:hash-permuted";

/// Default embedder id for newly created stores.
pub const DEFAULT_EMBEDDER: &str = BGE_SMALL;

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
            EmbedError::UnknownEmbedder(id) => write!(
                f,
                "unknown embedder '{}' (known: {})",
                id,
                KNOWN_IDS.join(", ")
            ),
            EmbedError::Unavailable { id, reason } => {
                write!(f, "embedder '{}' unavailable: {}", id, reason)
            }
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
    /// The host texts are sent to for embedding, when it isn't this machine (an Ollama
    /// embedder at a remote `OLLAMA_URL`). `None` for in-process embedders.
    fn remote_host(&self) -> Option<String> {
        None
    }
}

/// The thread pool that runs several embedding (ONNX) runs at once: about a third of the
/// cores, at most 8 (each run is itself multi-threaded). One run at a time leaves most of a
/// many-core CPU idle: on a 24-thread i7-13700KF, 240 book passages embedded 3–5× faster four to
/// eight at a time than one after another, with bit-identical vectors. A vector depends only on
/// its text (see `fast::plan_batches`), never on what else runs.
pub fn run_pool() -> rayon::ThreadPool {
    let n = std::thread::available_parallelism().map(|n| (n.get() / 3).clamp(1, 8)).unwrap_or(1);
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(|i| format!("sage-embed-{i}"))
        .build()
        .unwrap_or_else(|_| rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("a one-thread pool"))
}

/// Where `ollama:nomic-embed-text` would embed (the `OLLAMA_URL` / `[chat] ollama_url`
/// SAGE uses), and its host when that isn't this machine.
pub fn ollama_embedder_target() -> (String, Option<String>) {
    let url = ollama::default_base_url();
    let remote = remote_host_of(&url);
    (url, remote)
}

/// The host of `url` unless it is this machine.
pub(crate) fn remote_host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .filter(|h| !crate::config::is_local_host(h))
}

/// Every id [`embedder_for_id`] accepts, default first.
const KNOWN_IDS: [&str; 4] = [DEFAULT_EMBEDDER, LEGACY_MINILM, OLLAMA_NOMIC, HASH_V1];

/// Load the embedder with this id.
///
/// fastembed models load from the binary when bundled, else from
/// [`crate::paths::fastembed_cache_dir`], downloading there first if needed (progress on
/// stderr). Loaded models are shared process-wide, so calling this again is cheap.
/// `ollama:nomic-embed-text` checks that Ollama answers and has the model.
/// Blocking: in async code, call it from `spawn_blocking`.
pub fn embedder_for_id(id: &str) -> Result<Box<dyn Embedder>, EmbedError> {
    match id {
        HASH_V1 => Ok(Box::new(HashEmbedder::new())),
        #[cfg(test)]
        HASH_PERMUTED => Ok(Box::new(PermutedHashEmbedder)),
        OLLAMA_NOMIC => Ok(Box::new(OllamaEmbedder::connect_default()?)),
        _ if fast::spec(id).is_some() => Ok(Box::new(FastEmbedder::new(id)?)),
        _ => Err(EmbedError::UnknownEmbedder(id.to_string())),
    }
}

/// Like [`embedder_for_id`], but a fastembed model gets a copy of its own (its own ONNX
/// Runtime session and threads) instead of the one this process shares, e.g. for background
/// work that mustn't hold up queries ([`fast::FastEmbedder::new_private`]).
pub fn private_embedder_for_id(id: &str) -> Result<Box<dyn Embedder>, EmbedError> {
    if fast::spec(id).is_some() {
        return Ok(Box::new(FastEmbedder::new_private(id)?));
    }
    embedder_for_id(id)
}

/// What SAGE knows about an embedder without loading it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EmbedderInfo {
    pub id: &'static str,
    pub dim: usize,
    pub max_tokens: usize,
    /// Approximate MB SAGE downloads the first time this embedder is used in this build:
    /// 0 when bundled, for `hash:v1`, and for Ollama (whose model Ollama pulls itself).
    pub approx_download_mb: u32,
    /// Compiled into this binary (`--features bundled-models`).
    pub bundled: bool,
    /// Needs a running Ollama with the model pulled.
    pub needs_ollama: bool,
    pub description: &'static str,
}

/// All embedders SAGE can use, default first.
pub fn available_embedders() -> Vec<EmbedderInfo> {
    KNOWN_IDS
        .iter()
        .map(|&id| match id {
            HASH_V1 => EmbedderInfo {
                id,
                dim: HASH_DIM,
                max_tokens: hash::HASH_MAX_TOKENS,
                approx_download_mb: 0,
                bundled: false,
                needs_ollama: false,
                description: "Deterministic feature hashing of words and word pairs (FNV-1a, \
                              1024 signed buckets). Lexical only, no model: for tests and \
                              explicit opt-in.",
            },
            OLLAMA_NOMIC => EmbedderInfo {
                id,
                dim: ollama::NOMIC_DIM,
                max_tokens: ollama::NOMIC_MAX_TOKENS,
                approx_download_mb: 0,
                bundled: false,
                needs_ollama: true,
                description: "nomic-embed-text via a running Ollama (`ollama pull \
                              nomic-embed-text`, ~274 MB), no prefixes, as used by SAGE v0.6. \
                              For v0.6 stores with 768-dim vectors.",
            },
            _ => {
                let s = fast::spec(id).expect("every fastembed id has a spec");
                let bundled = is_bundled(id);
                EmbedderInfo {
                    id,
                    dim: s.dim,
                    max_tokens: s.max_tokens,
                    approx_download_mb: if bundled { 0 } else { s.approx_download_mb },
                    bundled,
                    needs_ollama: false,
                    description: s.description,
                }
            }
        })
        .collect()
}

/// The embedder that wrote a pre-v0.7 store, from its vector dimension:
/// 384 → `fastembed:all-minilm-l6-v2`, 768 → `ollama:nomic-embed-text`.
pub fn infer_legacy_embedder(dim: usize) -> Option<&'static str> {
    match dim {
        384 => Some(LEGACY_MINILM),
        768 => Some(OLLAMA_NOMIC),
        _ => None,
    }
}

/// Whether `id` can be used right now without downloading anything: bundled, or already in
/// [`crate::paths::fastembed_cache_dir`] (a filesystem check), always for `hash:v1`. For
/// `ollama:nomic-embed-text`, whether the configured Ollama answers and has the model (a
/// quick HTTP probe; nothing is pulled). `false` for unknown ids. Never downloads.
pub fn is_model_available_offline(id: &str) -> bool {
    match id {
        HASH_V1 => true,
        OLLAMA_NOMIC => OllamaEmbedder::connect_default().is_ok(),
        _ => match fast::spec(id) {
            Some(s) => is_bundled(id) || fast::is_cached(s),
            None => false,
        },
    }
}

fn is_bundled(id: &str) -> bool {
    #[cfg(feature = "bundled-models")]
    {
        id == bundled::BUNDLED_ID
    }
    #[cfg(not(feature = "bundled-models"))]
    {
        let _ = id;
        false
    }
}

/// `v` scaled to unit length; `None` for a zero or non-finite vector.
pub(crate) fn l2_normalized(mut v: Vec<f32>) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !(norm > 0.0 && norm.is_finite()) {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= norm);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_id_is_an_error_that_lists_known_ids() {
        for id in [
            "",
            "bge",
            "fastembed:BGE-small-en-v1.5",
            "fastembed:bge-small-en-v1.5-q",
            "ollama:llama3",
            "hash:v2",
        ] {
            match embedder_for_id(id) {
                Err(EmbedError::UnknownEmbedder(got)) => {
                    assert_eq!(got, id);
                    let msg = EmbedError::UnknownEmbedder(got).to_string();
                    assert!(
                        msg.contains(DEFAULT_EMBEDDER) && msg.contains("hash:v1"),
                        "{msg}"
                    );
                }
                Err(e) => panic!("{id:?}: expected UnknownEmbedder, got {e}"),
                Ok(e) => panic!("{id:?}: expected UnknownEmbedder, got {}", e.id()),
            }
            assert!(!is_model_available_offline(id));
        }
    }

    #[test]
    fn hash_embedder_by_id() {
        let e = embedder_for_id("hash:v1").unwrap();
        assert_eq!((e.id(), e.dim()), ("hash:v1", 1024));
        assert!(e.max_tokens() >= 4096);
        let v = e.embed_query("hello").unwrap();
        assert_eq!(v.len(), 1024);
        assert!(is_model_available_offline("hash:v1"));
    }

    #[test]
    fn infer_legacy_embedder_by_dim() {
        assert_eq!(
            infer_legacy_embedder(384),
            Some("fastembed:all-minilm-l6-v2")
        );
        assert_eq!(infer_legacy_embedder(768), Some("ollama:nomic-embed-text"));
        for dim in [0, 256, 512, 1024, 1536] {
            assert_eq!(infer_legacy_embedder(dim), None, "{dim}");
        }
        // Inferred ids are real ids.
        for dim in [384, 768] {
            let id = infer_legacy_embedder(dim).unwrap();
            let info = available_embedders()
                .into_iter()
                .find(|i| i.id == id)
                .unwrap();
            assert_eq!(info.dim, dim);
        }
    }

    #[test]
    fn available_embedders_are_consistent() {
        let all = available_embedders();
        assert_eq!(all[0].id, DEFAULT_EMBEDDER, "default first");
        let mut ids: Vec<&str> = all.iter().map(|i| i.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "ids are unique");
        assert_eq!(all.len(), KNOWN_IDS.len());
        let by_id = |id: &str| all.iter().find(|i| i.id == id).unwrap().clone();

        let def = by_id(DEFAULT_EMBEDDER);
        assert_eq!(def.id, "fastembed:bge-small-en-v1.5");
        assert_eq!((def.dim, def.max_tokens), (384, 512));
        assert_eq!(def.bundled, cfg!(feature = "bundled-models"));
        assert_eq!(def.approx_download_mb == 0, def.bundled);
        let minilm = by_id(LEGACY_MINILM);
        assert_eq!(
            (minilm.dim, minilm.max_tokens, minilm.bundled),
            (384, 256, false)
        );
        let nomic = by_id(OLLAMA_NOMIC);
        assert!(nomic.needs_ollama && nomic.dim == 768 && nomic.approx_download_mb == 0);
        let hash = by_id(HASH_V1);
        assert!(!hash.needs_ollama && hash.dim == 1024 && hash.approx_download_mb == 0);
        for i in &all {
            assert_eq!(i.needs_ollama, i.id.starts_with("ollama:"), "{}", i.id);
            if i.id.starts_with("fastembed:") && !i.bundled {
                assert!(i.approx_download_mb > 10, "{}", i.id);
            }
            assert!(!i.description.is_empty());
        }
        // Serializable for `--json` output.
        let json = serde_json::to_value(&def).unwrap();
        assert_eq!(json["id"], DEFAULT_EMBEDDER);
    }

    #[test]
    fn fastembed_models_are_not_offline_in_an_empty_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        for id in [BGE_SMALL, LEGACY_MINILM] {
            assert_eq!(is_model_available_offline(id), is_bundled(id), "{id}");
        }
        // The check itself writes nothing.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn l2_normalized_rejects_degenerate_vectors() {
        assert_eq!(l2_normalized(vec![3.0, 4.0]), Some(vec![0.6, 0.8]));
        assert_eq!(l2_normalized(vec![0.0, 0.0]), None);
        assert_eq!(l2_normalized(vec![f32::NAN, 1.0]), None);
        assert_eq!(l2_normalized(vec![f32::INFINITY, 1.0]), None);
    }
}
