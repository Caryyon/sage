//! The LLM of amendment A7 (`docs/research/amendment-A7-llm-dream.md` §A7.2): the dream's
//! generation and verification calls (DI) and LLMQ's follow-up query. Research build only.
//!
//! One call at a time, through Ollama's `/api/chat`, with the options `[llm]` gives (temperature,
//! `seed`, `num_ctx`) and a per-call `num_predict`. Every call returns the sha256 of the exact
//! request bytes it sent (rule 1 compares them across dreams), Ollama's token counts and its
//! wall time. The device (`/api/ps`) and the model digest (`/api/tags`) are read on demand.
//!
//! Amendment A9 (`docs/research/amendment-A9-llm-dream-v2.md` §A9.5) adds [`A7Llm::call_with`]:
//! example turns before the user message, and Ollama's `format` (a JSON schema). A call without
//! either sends exactly A7's bytes. A reply that carries thinking content is an error (§A9.3: a
//! bug under A9's rule 1), for every call.

use std::time::Instant;

use serde_json::value::RawValue;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::answer::AnswerError;
use crate::config::{LlmConfig, LlmProvider};
use crate::inference::ollama::OllamaEngine;
use crate::inference::{ChatMessage, ChatRole, InferenceEngine};

/// One reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LlmReply {
    pub text: String,
    pub prompt_tokens: Option<u64>,
    pub generated_tokens: Option<u64>,
    pub ms: u64,
    /// Lower-case hex sha256 of the request bytes sent.
    pub request_sha256: String,
}

/// What A7 needs from an LLM. [`OllamaLlm`] is the real one; tests use a scripted fake.
pub trait A7Llm {
    /// The model name.
    fn model(&self) -> String;
    /// The installed model's digest, when the server reports it.
    fn model_digest(&self) -> Option<String>;
    /// The options every request sends besides `num_predict` (temperature, seed, num_ctx, think).
    fn options(&self) -> Value;
    /// Where the model runs now: `{device: gpu|cpu|split|not_loaded|unknown, size, size_vram}`.
    fn device(&self) -> Value;
    /// One chat call: a system message, a user message, at most `num_predict` tokens.
    fn call(&self, system: &str, user: &str, num_predict: usize) -> Result<LlmReply, String>;
    /// A9: one chat call with earlier example turns (`(user, assistant)` pairs, sent between the
    /// system message and the user message) and Ollama's `format`. Without turns and format it
    /// is [`A7Llm::call`]; an LLM that can't send either refuses (the default).
    fn call_with(
        &self,
        system: &str,
        turns: &[(String, String)],
        user: &str,
        num_predict: usize,
        format: Option<&RawValue>,
    ) -> Result<LlmReply, String> {
        if turns.is_empty() && format.is_none() {
            self.call(system, user, num_predict)
        } else {
            Err("this LLM can't send example turns or a format".into())
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `size_vram` against `size` (Ollama's `/api/ps`): all of it in VRAM is the GPU, none the CPU.
pub fn device_of(size: u64, size_vram: u64) -> &'static str {
    if size > 0 && size_vram >= size {
        "gpu"
    } else if size_vram == 0 {
        "cpu"
    } else {
        "split"
    }
}

/// The real LLM: the Ollama engine `[llm]` selects (as `sage ask` selects it).
pub struct OllamaLlm {
    engine: OllamaEngine,
}

impl OllamaLlm {
    pub fn new(engine: OllamaEngine) -> Self {
        OllamaLlm { engine }
    }

    fn messages(system: &str, turns: &[(String, String)], user: &str) -> Vec<ChatMessage> {
        let mut m = vec![ChatMessage { role: ChatRole::System, content: system.to_string() }];
        for (u, a) in turns {
            m.push(ChatMessage { role: ChatRole::User, content: u.clone() });
            m.push(ChatMessage { role: ChatRole::Assistant, content: a.clone() });
        }
        m.push(ChatMessage { role: ChatRole::User, content: user.to_string() });
        m
    }

    /// The exact request bytes of a call (for tests and the record).
    pub fn request_body(&self, system: &str, user: &str, num_predict: usize) -> Vec<u8> {
        self.engine.chat_request_body(&Self::messages(system, &[], user), num_predict)
    }

    /// The exact request bytes of an A9 call (example turns, `format`).
    pub fn request_body_with(
        &self,
        system: &str,
        turns: &[(String, String)],
        user: &str,
        num_predict: usize,
        format: Option<&RawValue>,
    ) -> Vec<u8> {
        self.engine.chat_request_body_with(&Self::messages(system, turns, user), num_predict, format)
    }

    fn post(&self, body: Vec<u8>, num_predict: usize) -> Result<LlmReply, String> {
        let request_sha256 = sha256_hex(&body);
        let t = Instant::now();
        let r = self.engine.chat_body(&body, num_predict).map_err(|e| format!("{}: {e}", self.engine.name()))?;
        if r.thinking_chars > 0 {
            return Err(format!(
                "{}: the reply carries {} characters of thinking content (think = {:?}); a bug under A9's rule 1",
                self.engine.name(),
                r.thinking_chars,
                self.engine.think()
            ));
        }
        Ok(LlmReply {
            text: r.text,
            prompt_tokens: r.prompt_tokens,
            generated_tokens: r.generated_tokens,
            ms: t.elapsed().as_millis() as u64,
            request_sha256,
        })
    }
}

impl A7Llm for OllamaLlm {
    fn model(&self) -> String {
        self.engine.model().to_string()
    }

    fn model_digest(&self) -> Option<String> {
        self.engine.model_digest().ok().flatten()
    }

    fn options(&self) -> Value {
        let mut o = self.engine.options_json();
        o["think"] = json!(self.engine.think());
        o
    }

    fn device(&self) -> Value {
        match self.engine.loaded() {
            Ok(Some((size, vram))) => json!({"device": device_of(size, vram), "size": size, "size_vram": vram}),
            Ok(None) => json!({"device": "not_loaded"}),
            Err(e) => json!({"device": "unknown", "error": e.to_string()}),
        }
    }

    fn call(&self, system: &str, user: &str, num_predict: usize) -> Result<LlmReply, String> {
        self.post(self.request_body(system, user, num_predict), num_predict)
    }

    fn call_with(
        &self,
        system: &str,
        turns: &[(String, String)],
        user: &str,
        num_predict: usize,
        format: Option<&RawValue>,
    ) -> Result<LlmReply, String> {
        self.post(self.request_body_with(system, turns, user, num_predict, format), num_predict)
    }
}

/// The A7 LLM `[llm]` configures: `Ok(None)` for provider `none` (and for `auto` when no local
/// Ollama model is usable), an error for `openai-compatible` (A7 runs through Ollama) and for an
/// `ollama` provider that can't be used.
pub fn from_config(cfg: &LlmConfig) -> Result<Option<Box<dyn A7Llm>>, AnswerError> {
    match cfg.provider {
        LlmProvider::None => Ok(None),
        LlmProvider::OpenAiCompatible => Err(AnswerError::Config(
            "amendment A7's LLM arms run through Ollama: set [llm] provider = \"ollama\"".into(),
        )),
        LlmProvider::Ollama => crate::answer::ollama_engine_concrete(cfg).map(|e| Some(Box::new(OllamaLlm::new(e)) as Box<dyn A7Llm>)),
        LlmProvider::Auto => Ok(crate::answer::ollama_engine_concrete(cfg).ok().map(|e| Box::new(OllamaLlm::new(e)) as Box<dyn A7Llm>)),
    }
}
