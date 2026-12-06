//! Inference engine abstraction
//!
//! Provides a unified trait for LLM inference, with multiple backends:
//! - `OllamaEngine` and `openai_compat::OpenAiCompatEngine`: the LLM the user configures in
//!   `config.toml` `[llm]` (`crate::answer::select_engine` picks one for `sage ask`).
//! - `OfflineEngine`: no LLM; answers come from retrieval alone.
//! - `EmbeddedLLM` (`--features embedded-llm`, off by default): SmolLM2-1.7B run in-process
//!   via candle, downloaded (~1 GB) from HuggingFace on first use. Not in the default build:
//!   SAGE never requires its own model (docs/v0.7-learning-design.md, "LLM-agnostic by
//!   design"). [`default_engine`] tries it only in a build that has it.
//! - `LocalLLM`: GGUF models via llama.cpp (`--features local-llm`).
//!
//! The NCA / reservoir / KAN generators and their trainers are research code and
//! only build with `--features research`. They are never selected by default; see
//! [`default_engine`].

// ── Product backends (always built) ─────────────────────────────────────────
pub mod distributed;
pub mod embeddings;
pub mod local_llm;
pub mod local_synthesis;
pub mod offline;
pub mod ollama;
pub mod openai_compat;
pub mod relevance_feedback;

// ── Embedded answer model (`--features embedded-llm`; `research` implies it) ────
#[cfg(feature = "embedded-llm")]
pub mod embedded;

// ── Research (`--features research`) ────────────────────────────────────────
#[cfg(feature = "research")]
pub mod attractor_network;
#[cfg(feature = "research")]
pub mod backprop_trainer;
#[cfg(feature = "research")]
pub mod binary_nca;
#[cfg(feature = "research")]
pub mod bpe_tokenizer;
#[cfg(feature = "research")]
pub mod consolidation_trainer;
#[cfg(feature = "research")]
pub mod criticality;
#[cfg(feature = "research")]
pub mod kan;
#[cfg(feature = "research")]
pub mod nca_language_head;
#[cfg(feature = "research")]
pub mod nca_lm;
#[cfg(feature = "research")]
pub mod nca_lm_gpu;
#[cfg(feature = "research")]
pub mod nca_lm_trainer;
#[cfg(feature = "research")]
pub mod nca_predictor;
#[cfg(feature = "research")]
pub mod reservoir;

// Re-export key types for public API
#[cfg(feature = "research")]
pub use nca_language_head::NcaLanguageHead;
pub use offline::OfflineEngine;
pub use ollama::OllamaEngine;
pub use local_synthesis::LocalSynthesizer;

use std::error::Error;

/// Whether this build includes the embedded SmolLM2 answer model (`--features embedded-llm`).
pub const EMBEDDED_LLM_ENABLED: bool = cfg!(feature = "embedded-llm");

/// How to get a build with the embedded answer model in it.
pub const EMBEDDED_LLM_REBUILD_HINT: &str = "Rebuild with: cargo build --release --features embedded-llm";

/// Message for something that needs the embedded answer model in a build without it, e.g.
/// `embedded_llm_disabled("`sage model`")`. It also says that no LLM is needed for answers.
pub fn embedded_llm_disabled(what: &str) -> String {
    format!(
        "{what} is not available: this SAGE was built without the `embedded-llm` feature (v0.6's \
         in-process SmolLM2 model, used only by the v0.6 `sage node` chat).\n   {EMBEDDED_LLM_REBUILD_HINT}\n   \
         You don't need it for answers: `sage ask` answers from your documents without any LLM \
         (cited sentences, or \"I don't know\"), and `[llm]` in config.toml connects your own \
         LLM (Ollama or any OpenAI-compatible server). `sage status` shows what `ask` uses."
    )
}

/// Unified inference engine trait
pub trait InferenceEngine: Send + Sync {
    /// Generate a complete response for the given prompt
    fn generate(&self, prompt: &str, max_tokens: usize) -> Result<String, Box<dyn Error>>;

    /// Generate with chat messages (system + history)
    fn chat(&self, messages: &[ChatMessage], max_tokens: usize) -> Result<String, Box<dyn Error>>;

    /// Generate streaming tokens via callback
    fn generate_streaming(
        &self,
        prompt: &str,
        max_tokens: usize,
        callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>>;

    /// Chat with streaming
    fn chat_streaming(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>>;

    /// Engine name for display
    fn name(&self) -> &str;

    /// Test if the engine is available
    fn is_available(&self) -> bool;

    /// The host prompts go to when it isn't the server SAGE talks to (an Ollama cloud model:
    /// Ollama forwards to ollama.com). `None` by default.
    fn remote_host(&self) -> Option<String> {
        None
    }
}

/// Chat message for conversation APIs
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

/// Generation backend status for display
#[derive(Clone, Debug)]
pub enum GenerationBackend {
    /// Local llama.cpp model
    Local {
        model_name: String,
        model_size: String,
    },
    /// Ollama with model name
    Ollama { model: String },
    /// Embedded SmolLM2 via candle. Only an `embedded-llm` build detects it.
    Embedded { model_name: String },
    /// Offline mode (retrieval only)
    Offline,
}

impl std::fmt::Display for GenerationBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GenerationBackend::Local {
                model_name,
                model_size,
            } => {
                write!(f, "local ({}, {})", model_name, model_size)
            }
            GenerationBackend::Ollama { model } => {
                write!(f, "Ollama ({})", model)
            }
            GenerationBackend::Embedded { model_name } => {
                write!(f, "embedded ({})", model_name)
            }
            GenerationBackend::Offline => {
                write!(f, "offline (retrieval only)")
            }
        }
    }
}

/// Detect current generation backend status
///
/// Never downloads. An `embedded-llm` build reports the embedded model only if it is
/// already on disk; other builds never look for it.
pub fn detect_generation_backend() -> GenerationBackend {
    detect_generation_backend_with(&ollama::OllamaEngine::new(None, None))
}

/// [`detect_generation_backend`] with an explicit Ollama endpoint to probe (tests
/// point this at a closed local port so detection is deterministic).
pub fn detect_generation_backend_with(ollama: &ollama::OllamaEngine) -> GenerationBackend {
    // Check local llama.cpp model first
    if local_llm::LocalLLM::model_exists() {
        #[cfg(feature = "local-llm")]
        {
            if let Ok(llm) = local_llm::LocalLLM::new(None) {
                return GenerationBackend::Local {
                    model_name: llm.model_name().to_string(),
                    model_size: llm.model_size_formatted(),
                };
            }
        }
        #[cfg(not(feature = "local-llm"))]
        {
            // Model exists but feature not enabled
            if let Ok(metadata) = std::fs::metadata(local_llm::LocalLLM::default_path()) {
                let size = metadata.len();
                let gb = size as f64 / 1_073_741_824.0;
                let size_str = if gb >= 1.0 {
                    format!("{:.1}GB", gb)
                } else {
                    format!("{:.0}MB", size as f64 / 1_048_576.0)
                };
                return GenerationBackend::Local {
                    model_name: "model".to_string(),
                    model_size: size_str,
                };
            }
        }
    }

    // The embedded model (embedded-llm builds), only if already downloaded
    #[cfg(feature = "embedded-llm")]
    if embedded::EmbeddedLLM::is_downloaded() {
        if let Ok(engine) = embedded::EmbeddedLLM::new(None) {
            return GenerationBackend::Embedded {
                model_name: engine.name().to_string(),
            };
        }
    }

    // Check Ollama
    if ollama.is_available() {
        return GenerationBackend::Ollama {
            model: "qwen2.5:14b".to_string(),
        };
    }

    GenerationBackend::Offline
}

/// Environment variable that opts a `--features research` build into the
/// experimental NCA generators (the NCA-LM and the NCA-native language head).
/// Must be exactly `1`. A default build ignores it and says so.
pub const EXPERIMENTAL_NCA_LM_ENV: &str = "SAGE_EXPERIMENTAL_NCA_LM";

fn experimental_nca_lm_requested() -> bool {
    std::env::var(EXPERIMENTAL_NCA_LM_ENV).as_deref() == Ok("1")
}

/// Research build + `SAGE_EXPERIMENTAL_NCA_LM=1` only: the trained NCA-LM, if present.
#[cfg(feature = "research")]
fn experimental_nca_lm_engine() -> Option<Box<dyn InferenceEngine>> {
    let lm_weights = nca_lm::default_lm_weights_path();
    let lm_vocab = nca_lm::default_lm_vocab_path();
    let lm_config = nca_lm::default_lm_config_path();
    if !(lm_weights.exists() && lm_vocab.exists() && lm_config.exists()) {
        eprintln!(
            "⚠️  {}=1 but no trained NCA-LM found at {}",
            EXPERIMENTAL_NCA_LM_ENV,
            lm_weights.display()
        );
        return None;
    }
    match nca_lm::NcaLanguageModel::load(Some(&lm_weights), Some(&lm_vocab), Some(&lm_config)) {
        Ok(model) => {
            if model.is_trained() && model.vocab_size() >= 100 {
                eprintln!(
                    "🧬 Using experimental NCA Language Model — {}×{} grid, {} tokens, {}K params",
                    model.config().grid_size,
                    model.config().grid_size,
                    model.vocab_size(),
                    model.weights().param_count() / 1000
                );
                return Some(Box::new(nca_lm::NcaLmEngine::new(model)));
            }
            eprintln!(
                "⚠️  NCA LM is untrained or has only {} tokens — skipping (need ≥100)",
                model.vocab_size()
            );
        }
        Err(e) => {
            eprintln!("⚠️  NCA LM found but failed to load: {}", e);
        }
    }
    None
}

/// Research build + `SAGE_EXPERIMENTAL_NCA_LM=1` only: the NCA-native language
/// head, if trained with a real vocabulary (≥100 tokens).
#[cfg(feature = "research")]
fn experimental_nca_head_engine() -> Option<Box<dyn InferenceEngine>> {
    let head_path = nca_language_head::default_language_head_path();
    let vocab_path = nca_language_head::default_vocab_path();
    if !(head_path.exists() && vocab_path.exists()) {
        return None;
    }
    match nca_language_head::NcaLanguageHead::load_trained(Some(&head_path), Some(&vocab_path)) {
        Ok(head) => {
            if head.vocab_size() >= 100 {
                eprintln!(
                    "🧠 Using experimental NCA-native language head ({} tokens)",
                    head.vocab_size()
                );
                return Some(Box::new(head));
            }
            eprintln!(
                "⚠️  NCA language head has only {} tokens — skipping (need ≥100)",
                head.vocab_size()
            );
        }
        Err(e) => {
            eprintln!("⚠️  Trained NCA head found but failed to load: {}", e);
        }
    }
    None
}

/// Create the default inference engine (the v0.6 front ends: TUI chat, `sage node`).
///
/// Priority: Embedded SmolLM2 (`embedded-llm` builds only) > Ollama > Offline. A default
/// build never tries, downloads or mentions the embedded model. (`sage ask` doesn't use
/// this: it follows `[llm]`, see `crate::answer::select_engine`.)
///
/// The experimental NCA generators are never chosen by default. They exist only
/// in a `--features research` build, and even there only when
/// `SAGE_EXPERIMENTAL_NCA_LM=1`: then the NCA-LM is tried first and the NCA-native
/// language head after Ollama (the order they had before the quarantine).
/// A default build that sees the variable prints that it was built without the
/// `research` feature and carries on with the product engines.
pub fn default_engine() -> Box<dyn InferenceEngine> {
    let nca_requested = experimental_nca_lm_requested();

    #[cfg(not(feature = "research"))]
    if nca_requested {
        eprintln!(
            "⚠️  {}\n   Ignoring {}=1 and using the default engines.",
            crate::research_feature_disabled(&format!(
                "The experimental NCA language model ({}=1)",
                EXPERIMENTAL_NCA_LM_ENV
            )),
            EXPERIMENTAL_NCA_LM_ENV
        );
    }

    // 1. Experimental NCA Language Model — research build + explicit opt-in only.
    #[cfg(feature = "research")]
    if nca_requested {
        if let Some(engine) = experimental_nca_lm_engine() {
            return engine;
        }
    } else if nca_lm::default_lm_weights_path().exists()
        || nca_language_head::default_language_head_path().exists()
    {
        eprintln!(
            "ℹ️  Trained NCA generator found but not used (set {}=1 to try it).",
            EXPERIMENTAL_NCA_LM_ENV
        );
    }

    // 2. Embedded SmolLM2 (embedded-llm builds only; downloads ~1 GB on first use)
    #[cfg(feature = "embedded-llm")]
    match embedded::EmbeddedLLM::new(None) {
        Ok(engine) => {
            eprintln!("🧠 Using embedded {} (candle) — fully self-contained", engine.name());
            return Box::new(engine);
        }
        Err(e) => {
            eprintln!("⚠️  Embedded LLM unavailable: {}", e);
        }
    }

    // 3. Try Ollama — local but external process
    let ollama = ollama::OllamaEngine::new(None, None);
    if ollama.is_available() {
        eprintln!("🔗 Using {} — local Ollama backend", ollama.name());
        return Box::new(ollama);
    }
    eprintln!("⚠️  Ollama not available at http://localhost:11434");

    // 4. Experimental NCA-native language head — research build + explicit opt-in only.
    #[cfg(feature = "research")]
    if nca_requested {
        if let Some(engine) = experimental_nca_head_engine() {
            return engine;
        }
    }

    // Final fallback: offline mode
    eprintln!("💭 No LLM available — using offline mode (knowledge retrieval only)");
    Box::new(offline::OfflineEngine::new())
}

/// Check if Ollama is available at the given URL (500ms timeout)
pub fn is_ollama_available(url: &str) -> bool {
    offline::is_ollama_available(url)
}

/// Create an engine with a specific preference: Ollama first when `prefer_ollama`, then
/// the embedded model (`embedded-llm` builds only), then offline.
pub fn engine_with_preference(
    prefer_ollama: bool,
    model: Option<&str>,
    ollama_url: Option<&str>,
) -> Box<dyn InferenceEngine> {
    if prefer_ollama {
        let ollama = ollama::OllamaEngine::new(
            model.map(|s| s.to_string()),
            ollama_url.map(|s| s.to_string()),
        );
        if ollama.is_available() {
            eprintln!("🔗 Using {}", ollama.name());
            return Box::new(ollama);
        }
        if EMBEDDED_LLM_ENABLED {
            eprintln!("⚠️  Ollama not available, trying embedded...");
        } else {
            eprintln!("⚠️  Ollama not available");
        }
    }

    #[cfg(feature = "embedded-llm")]
    match embedded::EmbeddedLLM::new(None) {
        Ok(engine) => {
            eprintln!("🧠 Using embedded {} (candle)", engine.name());
            return Box::new(engine);
        }
        Err(e) => {
            eprintln!("⚠️  Embedded LLM unavailable: {}", e);
        }
    }

    // Final fallback: offline mode
    eprintln!("⚠️  No LLM available — using offline mode (knowledge retrieval only)");
    Box::new(offline::OfflineEngine::new())
}
