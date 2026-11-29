//! Plain `Vec<f64>` text embeddings for the v0.6 front ends (`sage-api`'s `/v1/embeddings`).
//! The knowledge store doesn't use this module: `learn`, `search` and `ask` go through
//! [`crate::embed`].
//!
//! Supports two modes:
//! - **Semantic**: all-MiniLM-L6-v2 (384-dim). The default build runs it through fastembed
//!   ([`crate::embed`] id `fastembed:all-minilm-l6-v2`: ONNX, cached under
//!   `paths::fastembed_cache_dir()`, loaded once per process). An `embedded-llm` build runs
//!   the same model as a candle BERT (safetensors from HuggingFace), as v0.6 did.
//! - **HashBased**: deterministic hash-based fallback (always available)
//!
//! With `embedded-llm`, this module also has the HuggingFace download helpers the embedded
//! LLM uses.

#[cfg(feature = "embedded-llm")]
use candle_core::{DType, Device, Tensor};
#[cfg(feature = "embedded-llm")]
use candle_nn::VarBuilder;
#[cfg(feature = "embedded-llm")]
use candle_transformers::models::bert::{BertModel, Config as BertConfig};
use std::error::Error;
#[cfg(feature = "embedded-llm")]
use tokenizers::Tokenizer;

/// Embedding dimension (both modes produce 384-dim vectors)
const EMBED_DIM: usize = 384;

/// HuggingFace repo for the embedding model (candle path)
#[cfg(feature = "embedded-llm")]
const EMBED_REPO: &str = "sentence-transformers/all-MiniLM-L6-v2";

/// Text embedding engine — works without any external service
pub struct EmbeddingEngine {
    mode: EmbeddingMode,
}

#[allow(clippy::large_enum_variant)]
enum EmbeddingMode {
    /// Semantic embeddings via all-MiniLM-L6-v2 (candle BERT)
    #[cfg(feature = "embedded-llm")]
    Semantic {
        model: BertModel,
        tokenizer: Tokenizer,
        device: Device,
    },
    /// Semantic embeddings via all-MiniLM-L6-v2 (fastembed ONNX)
    #[cfg(not(feature = "embedded-llm"))]
    Semantic { embedder: Box<dyn crate::embed::Embedder> },
    /// Hash-based embeddings (always available, decent for simple similarity)
    HashBased,
}

/// A file from a HuggingFace model repo, if it is already on disk (SAGE's cache in the
/// data dir, then the pre-v0.7 standard HF cache). Never downloads.
#[cfg(feature = "embedded-llm")]
pub(crate) fn hf_cached_file(repo: &str, file: &str) -> Option<std::path::PathBuf> {
    hf_hub::Cache::new(crate::paths::hf_cache_dir())
        .model(repo.to_string())
        .get(file)
        .or_else(|| {
            crate::paths::legacy_hf_hub_cache()
                .and_then(|dir| hf_hub::Cache::new(dir).model(repo.to_string()).get(file))
        })
}

/// Resolve a file from a HuggingFace model repo, downloading it if needed.
///
/// Downloads go to [`crate::paths::hf_cache_dir`] (inside the SAGE data dir). A file
/// already present in the user's standard HuggingFace cache (`$HF_HOME` or
/// `~/.cache/huggingface`, from SAGE versions before v0.7) is used in place, read-only,
/// so upgrading does not trigger a second large download.
#[cfg(feature = "embedded-llm")]
pub(crate) fn hf_model_file(repo: &str, file: &str) -> Result<std::path::PathBuf, Box<dyn Error>> {
    if let Some(p) = hf_cached_file(repo, file) {
        return Ok(p);
    }
    let api = hf_hub::api::sync::ApiBuilder::new()
        .with_cache_dir(crate::paths::hf_cache_dir())
        .build()?;
    Ok(api.model(repo.to_string()).get(file)?)
}

impl EmbeddingEngine {
    /// Create a new embedding engine.
    /// Tries to load the semantic model; falls back to hash-based on failure.
    pub fn new() -> Self {
        match Self::try_load_semantic() {
            Ok(mode) => {
                eprintln!("🧠 Embedding mode: Semantic (all-MiniLM-L6-v2)");
                Self { mode }
            }
            Err(e) => {
                eprintln!(
                    "⚠️  Semantic embeddings unavailable ({}), using hash-based fallback",
                    e
                );
                Self {
                    mode: EmbeddingMode::HashBased,
                }
            }
        }
    }

    /// all-MiniLM-L6-v2 through fastembed (downloads ~90 MB on first use, then cached).
    #[cfg(not(feature = "embedded-llm"))]
    fn try_load_semantic() -> Result<EmbeddingMode, Box<dyn Error>> {
        let embedder = crate::embed::embedder_for_id(crate::embed::LEGACY_MINILM)?;
        if embedder.dim() != EMBED_DIM {
            return Err(format!("{} has {} dimensions, expected {EMBED_DIM}", embedder.id(), embedder.dim()).into());
        }
        Ok(EmbeddingMode::Semantic { embedder })
    }

    /// all-MiniLM-L6-v2 as a candle BERT (safetensors from HuggingFace).
    #[cfg(feature = "embedded-llm")]
    fn try_load_semantic() -> Result<EmbeddingMode, Box<dyn Error>> {
        let config_path = hf_model_file(EMBED_REPO, "config.json")?;
        let tokenizer_path = hf_model_file(EMBED_REPO, "tokenizer.json")?;
        let weights_path = hf_model_file(EMBED_REPO, "model.safetensors")?;

        let config: BertConfig = serde_json::from_str(&std::fs::read_to_string(&config_path)?)?;
        let tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| format!("tokenizer load error: {}", e))?;

        let device = Device::new_cuda(0).unwrap_or_else(|e| {
            eprintln!("⚠️  CUDA unavailable ({}), falling back to CPU for embeddings", e);
            Device::Cpu
        });
        let vb =
            unsafe { VarBuilder::from_mmaped_safetensors(&[weights_path], DType::F32, &device)? };
        let model = BertModel::load(vb, &config)?;

        Ok(EmbeddingMode::Semantic {
            model,
            tokenizer,
            device,
        })
    }

    /// Generate embedding for a text string
    pub fn embed(&self, text: &str) -> Result<Vec<f64>, Box<dyn Error>> {
        match &self.mode {
            #[cfg(feature = "embedded-llm")]
            EmbeddingMode::Semantic {
                model,
                tokenizer,
                device,
            } => semantic_embed(model, tokenizer, device, text),
            #[cfg(not(feature = "embedded-llm"))]
            EmbeddingMode::Semantic { embedder } => {
                let v = embedder.embed_documents(&[text])?.pop().ok_or("the embedder returned no vector")?;
                Ok(v.into_iter().map(f64::from).collect())
            }
            EmbeddingMode::HashBased => Ok(hash_embed(text)),
        }
    }

    /// Embed multiple texts
    pub fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f64>>, Box<dyn Error>> {
        texts.iter().map(|t| self.embed(t)).collect()
    }

    /// Cosine similarity between two embeddings
    pub fn cosine_similarity(a: &[f64], b: &[f64]) -> f64 {
        assert_eq!(a.len(), b.len());
        let dot: f64 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
        let mag_a: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
        let mag_b: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
        if mag_a == 0.0 || mag_b == 0.0 {
            0.0
        } else {
            dot / (mag_a * mag_b)
        }
    }

    /// Embedding dimension
    pub fn dimension(&self) -> usize {
        EMBED_DIM
    }
}

impl Default for EmbeddingEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Semantic embedding via BERT forward pass + mean pooling + L2 normalize
#[cfg(feature = "embedded-llm")]
fn semantic_embed(
    model: &BertModel,
    tokenizer: &Tokenizer,
    device: &Device,
    text: &str,
) -> Result<Vec<f64>, Box<dyn Error>> {
    let encoding = tokenizer
        .encode(text, true)
        .map_err(|e| format!("tokenize error: {}", e))?;

    let input_ids = encoding.get_ids();
    let token_type_ids = encoding.get_type_ids();
    let attention_mask = encoding.get_attention_mask();

    let _len = input_ids.len();
    let input_ids = Tensor::new(input_ids, device)?.unsqueeze(0)?;
    let token_type_ids = Tensor::new(token_type_ids, device)?.unsqueeze(0)?;
    let attention_mask_tensor = Tensor::new(attention_mask, device)?
        .unsqueeze(0)?
        .to_dtype(DType::F32)?;

    // Forward pass: [1, seq_len, hidden_size]
    let output = model.forward(&input_ids, &token_type_ids, Some(&attention_mask_tensor))?;

    // Mean pooling over non-padding tokens
    let mask = attention_mask_tensor.unsqueeze(2)?; // [1, seq_len, 1]
    let masked = output.broadcast_mul(&mask)?;
    let summed = masked.sum(1)?; // [1, hidden_size]
    let count = mask.sum(1)?; // [1, 1]
    let pooled = summed.broadcast_div(&count)?; // [1, hidden_size]

    // Extract as f32, convert to f64
    let pooled = pooled.squeeze(0)?; // [hidden_size]
    let values: Vec<f32> = pooled.to_vec1()?;

    // L2 normalize
    let mag: f64 = values
        .iter()
        .map(|x| (*x as f64) * (*x as f64))
        .sum::<f64>()
        .sqrt();
    let embedding: Vec<f64> = if mag > 0.0 {
        values.iter().map(|x| (*x as f64) / mag).collect()
    } else {
        values.iter().map(|x| *x as f64).collect()
    };

    debug_assert_eq!(embedding.len(), EMBED_DIM);
    Ok(embedding)
}

/// Hash-based text embedding
/// Uses multiple hash functions to create a pseudo-embedding that preserves
/// some semantic structure through n-gram overlap.
fn hash_embed(text: &str) -> Vec<f64> {
    let text = text.to_lowercase();
    let mut embedding = vec![0.0f64; EMBED_DIM];

    // Character trigrams for local structure
    let chars: Vec<char> = text.chars().collect();
    for window in chars.windows(3) {
        let hash = simple_hash(&window.iter().collect::<String>());
        let idx = (hash as usize) % EMBED_DIM;
        embedding[idx] += 1.0;
    }

    // Word unigrams for global structure
    for word in text.split_whitespace() {
        let hash = simple_hash(word);
        let idx = (hash as usize) % EMBED_DIM;
        embedding[idx] += 2.0;

        // Word bigram hash (shifted)
        let hash2 = simple_hash(word).wrapping_mul(2654435761);
        let idx2 = (hash2 as usize) % EMBED_DIM;
        embedding[idx2] += 0.5;
    }

    // Normalize to unit vector
    let magnitude: f64 = embedding.iter().map(|x| x * x).sum::<f64>().sqrt();
    if magnitude > 0.0 {
        for x in &mut embedding {
            *x /= magnitude;
        }
    }

    embedding
}

/// Simple deterministic hash function
fn simple_hash(s: &str) -> u64 {
    let mut hash: u64 = 5381;
    for byte in s.bytes() {
        hash = hash.wrapping_mul(33).wrapping_add(byte as u64);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hash_embed_deterministic() {
        let e1 = hash_embed("hello world");
        let e2 = hash_embed("hello world");
        assert_eq!(e1, e2);
    }

    #[test]
    fn test_similar_texts_have_high_similarity() {
        let e1 = hash_embed("the cat sat on the mat");
        let e2 = hash_embed("the cat sat on a mat");
        let sim = EmbeddingEngine::cosine_similarity(&e1, &e2);
        assert!(
            sim > 0.8,
            "Similar texts should have high similarity, got {}",
            sim
        );
    }

    #[test]
    fn test_different_texts_have_lower_similarity() {
        let e1 = hash_embed("the cat sat on the mat");
        let e2 = hash_embed("quantum physics explains gravity");
        let sim = EmbeddingEngine::cosine_similarity(&e1, &e2);
        assert!(
            sim < 0.5,
            "Different texts should have lower similarity, got {}",
            sim
        );
    }

    /// The default build's semantic mode is the fastembed model of v0.6 stores; vectors are
    /// 384-dim, L2-normalised and deterministic.
    #[test]
    #[cfg(not(feature = "embedded-llm"))]
    #[ignore = "needs network: downloads all-MiniLM-L6-v2 (fastembed); run with --include-ignored when online"]
    fn test_fastembed_semantic_mode() {
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = EmbeddingEngine::new();
        assert!(matches!(engine.mode, EmbeddingMode::Semantic { .. }), "fell back to hash embeddings");
        let v = engine.embed("the staging server listens on port 7311").unwrap();
        assert_eq!(v.len(), EMBED_DIM);
        let norm: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        assert!((norm - 1.0).abs() < 1e-3, "norm {norm}");
        assert_eq!(v, engine.embed("the staging server listens on port 7311").unwrap());
    }

    #[test]
    #[ignore = "needs network: downloads all-MiniLM-L6-v2 from HuggingFace; run with --include-ignored when online"]
    fn test_embedding_dimension() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = EmbeddingEngine::new();
        let emb = engine.embed("test").unwrap();
        assert_eq!(emb.len(), EMBED_DIM);
    }

    #[test]
    #[ignore = "needs network: downloads all-MiniLM-L6-v2 from HuggingFace; run with --include-ignored when online"]
    fn test_semantic_beats_hash_for_synonyms() {
        // Hermetic: default paths resolve inside a temp data dir.
        let _home_dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(_home_dir.path());
        let engine = EmbeddingEngine::new();

        let e_dog = engine.embed("dog").unwrap();
        let e_canine = engine.embed("canine").unwrap();
        let semantic_sim = EmbeddingEngine::cosine_similarity(&e_dog, &e_canine);

        let h_dog = hash_embed("dog");
        let h_canine = hash_embed("canine");
        let hash_sim = EmbeddingEngine::cosine_similarity(&h_dog, &h_canine);

        eprintln!(
            "dog/canine — semantic: {:.4}, hash: {:.4}",
            semantic_sim, hash_sim
        );

        // Semantic model should recognize synonyms better than hash
        // If semantic model isn't available, both use hash and this is a no-op check
        match engine.mode {
            EmbeddingMode::Semantic { .. } => {
                assert!(
                    semantic_sim > hash_sim,
                    "Semantic similarity ({:.4}) should beat hash ({:.4}) for dog/canine",
                    semantic_sim,
                    hash_sim
                );
            }
            EmbeddingMode::HashBased => {
                eprintln!("⚠️  Semantic model not available, skipping comparison");
            }
        }
    }
}
