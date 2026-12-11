//! The LLM that writes Observatory answers, behind [`CurateLlm`] (the server) or a fake (tests).
//!
//! [`OllamaWriter`] talks to an Ollama server: `GET /api/ps` (is the model loaded, and is all of
//! it in VRAM?), a load without generating (`POST /api/generate` with no prompt), an unload
//! (`keep_alive: 0`), and `POST /api/chat` streamed. Dropping a chat future closes the
//! connection, which stops Ollama generating. Errors carry the HTTP status and Ollama's
//! short error message, never the prompt.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::inference::{ChatMessage, ChatRole};

/// Models of other projects that hold at least this much VRAM mean the GPU is in use.
pub const OTHER_MODEL_VRAM: u64 = 1_000_000_000;

/// One loaded model, from `GET /api/ps`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub name: String,
    pub size: u64,
    pub size_vram: u64,
}

/// Where the writing model is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Loaded, all of it in VRAM.
    OnGpu,
    /// Loaded, but some of it in system memory: something else holds the GPU.
    PartlyOnCpu { size: u64, size_vram: u64 },
    /// Not loaded; `others` are the other models loaded now.
    NotLoaded { others: Vec<Loaded> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmError {
    /// No connection (refused, DNS, connect timeout).
    Unreachable(String),
    /// An HTTP error status, with Ollama's error message (at most 100 characters).
    Status(u16, String),
    /// A reply that isn't what Ollama sends.
    Protocol(String),
    /// The model produced nothing.
    Empty,
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::Unreachable(m) => write!(f, "unreachable: {m}"),
            LlmError::Status(s, m) => write!(f, "HTTP {s}: {m}"),
            LlmError::Protocol(m) => write!(f, "unexpected reply: {m}"),
            LlmError::Empty => write!(f, "empty reply"),
        }
    }
}

/// Generation settings for one call.
#[derive(Clone, Debug, PartialEq)]
pub struct GenOptions {
    pub max_tokens: usize,
    pub temperature: f32,
}

/// How a streamed reply ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The model stopped by itself.
    Stop,
    /// It hit `max_tokens`.
    Length,
    /// The caller stopped it (`on_piece` returned false).
    Aborted,
}

/// The writing model. Implemented by [`OllamaWriter`] and by the tests' fake.
// (`async_trait`'s generated signatures trip `double_must_use`.)
#[allow(clippy::double_must_use)]
#[async_trait::async_trait]
pub trait CurateLlm: Send + Sync {
    /// The model's name, e.g. `qwen2.5:7b`.
    fn model(&self) -> &str;
    /// Where the model is now.
    async fn placement(&self) -> Result<Placement, LlmError>;
    /// Load the model without generating anything.
    async fn load(&self) -> Result<(), LlmError>;
    /// Unload it.
    async fn unload(&self) -> Result<(), LlmError>;
    /// Stream a chat reply: `on_piece` gets each piece of text and returns false to stop.
    async fn chat(
        &self,
        messages: &[ChatMessage],
        opts: &GenOptions,
        on_piece: &mut (dyn for<'s> FnMut(&'s str) -> bool + Send),
    ) -> Result<Finish, LlmError>;
}

/// An Ollama server's writing model.
pub struct OllamaWriter {
    client: reqwest::Client,
    url: String,
    model: String,
    keep_alive: String,
    num_ctx: u32,
    think: tokio::sync::OnceCell<Option<bool>>,
}

/// Context window asked for: Ollama's own default since 0.6, so a request doesn't reload a
/// model another client loaded with the default (a grounded prompt here is under 2,000 tokens).
pub const NUM_CTX: u32 = 4096;

/// How long Ollama keeps the writing model loaded after its last use, by default: long enough
/// that a visitor a few minutes after the last finds it ready, bounded so the shared GPU is
/// given back when nobody asks ([`bounded_keep_alive`]).
pub const KEEP_ALIVE: &str = "30m";

/// The longest keep-alive SAGE asks for (never "forever" on a shared GPU).
pub const MAX_KEEP_ALIVE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// `keep_alive` within bounds: whole seconds up to [`MAX_KEEP_ALIVE`] ("90s", "30m", "1h", or
/// plain seconds); anything else (negative, "forever", longer) is [`KEEP_ALIVE`].
pub fn bounded_keep_alive(keep_alive: &str) -> String {
    let t = keep_alive.trim();
    let (num, unit) = t.split_at(t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len()));
    let secs = match (num.parse::<u64>(), unit) {
        (Ok(n), "" | "s") => Some(n),
        (Ok(n), "m") => n.checked_mul(60),
        (Ok(n), "h") => n.checked_mul(3600),
        _ => None,
    };
    match secs {
        Some(s) if s <= MAX_KEEP_ALIVE.as_secs() => format!("{s}s"),
        _ => KEEP_ALIVE.to_string(),
    }
}

/// Longest wait for `GET /api/ps` and other quick calls.
const QUICK: Duration = Duration::from_secs(4);
/// Longest wait for a model to load (a cold start from disk took 46 s on the Ollama host).
const LOAD: Duration = Duration::from_secs(180);

impl OllamaWriter {
    /// `url` like `http://localhost:11434`; `keep_alive` like `10m` (how long Ollama keeps
    /// the model loaded after the last answer).
    pub fn new(url: &str, model: &str, keep_alive: &str) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(OllamaWriter {
            client,
            url: crate::inference::ollama::normalize_ollama_url(url),
            model: model.to_string(),
            keep_alive: bounded_keep_alive(keep_alive),
            num_ctx: NUM_CTX,
            think: tokio::sync::OnceCell::new(),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    fn same_model(&self, name: &str) -> bool {
        name == self.model || (!self.model.contains(':') && name == format!("{}:latest", self.model))
    }

    async fn post(&self, path: &str, body: &Value, timeout: Option<Duration>) -> Result<reqwest::Response, LlmError> {
        let mut req = self.client.post(format!("{}{path}", self.url)).json(body);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req.send().await.map_err(request_error)?;
        check_status(resp).await
    }

    /// Installed models (`GET /api/tags`), by name.
    pub async fn installed(&self) -> Result<Vec<String>, LlmError> {
        let resp = self.client.get(format!("{}/api/tags", self.url)).timeout(QUICK).send().await.map_err(request_error)?;
        let v: Value = check_status(resp).await?.json().await.map_err(|e| LlmError::Protocol(e.to_string()))?;
        Ok(v["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(str::to_string)).collect())
    }

    /// Whether the model is installed (never pulls it).
    pub async fn is_installed(&self) -> Result<bool, LlmError> {
        Ok(self.installed().await?.iter().any(|n| self.same_model(n)))
    }

    /// `think: false` for thinking models (their hidden reasoning would eat the budget).
    async fn think_flag(&self) -> Option<bool> {
        *self
            .think
            .get_or_init(|| async {
                let caps = self.post("/api/show", &json!({ "model": self.model }), Some(QUICK)).await.ok()?;
                let v: Value = caps.json().await.ok()?;
                let thinking = v["capabilities"].as_array()?.iter().any(|c| c == "thinking");
                thinking.then_some(false)
            })
            .await
    }
}

fn request_error(e: reqwest::Error) -> LlmError {
    if e.is_connect() || e.is_timeout() {
        LlmError::Unreachable(if e.is_timeout() { "timed out".into() } else { "connection failed".into() })
    } else {
        LlmError::Unreachable("request failed".into())
    }
}

async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response, LlmError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_default();
    Err(LlmError::Status(status.as_u16(), msg.chars().take(100).collect()))
}

#[derive(Deserialize)]
struct PsReply {
    #[serde(default)]
    models: Vec<PsModel>,
}

#[derive(Deserialize)]
struct PsModel {
    #[serde(default)]
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    size_vram: u64,
}

#[derive(Deserialize, Default)]
struct ChatLine {
    message: Option<ChatLineMessage>,
    done: Option<bool>,
    done_reason: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
struct ChatLineMessage {
    content: Option<String>,
}

#[async_trait::async_trait]
impl CurateLlm for OllamaWriter {
    fn model(&self) -> &str {
        &self.model
    }

    async fn placement(&self) -> Result<Placement, LlmError> {
        let resp = self.client.get(format!("{}/api/ps", self.url)).timeout(QUICK).send().await.map_err(request_error)?;
        let ps: PsReply = check_status(resp).await?.json().await.map_err(|e| LlmError::Protocol(e.to_string()))?;
        let mut others = Vec::new();
        for m in ps.models {
            let name = if m.name.is_empty() { m.model.clone() } else { m.name.clone() };
            if self.same_model(&name) || self.same_model(&m.model) {
                return Ok(if m.size_vram >= m.size && m.size_vram > 0 {
                    Placement::OnGpu
                } else {
                    Placement::PartlyOnCpu { size: m.size, size_vram: m.size_vram }
                });
            }
            others.push(Loaded { name, size: m.size, size_vram: m.size_vram });
        }
        Ok(Placement::NotLoaded { others })
    }

    async fn load(&self) -> Result<(), LlmError> {
        let body = json!({ "model": self.model, "keep_alive": self.keep_alive, "options": { "num_ctx": self.num_ctx } });
        self.post("/api/generate", &body, Some(LOAD)).await.map(|_| ())
    }

    async fn unload(&self) -> Result<(), LlmError> {
        self.post("/api/generate", &json!({ "model": self.model, "keep_alive": 0 }), Some(QUICK * 4)).await.map(|_| ())
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        opts: &GenOptions,
        on_piece: &mut (dyn for<'s> FnMut(&'s str) -> bool + Send),
    ) -> Result<Finish, LlmError> {
        let msgs: Vec<Value> = messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    ChatRole::System => "system",
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                };
                json!({ "role": role, "content": m.content })
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "messages": msgs,
            "stream": true,
            "keep_alive": self.keep_alive,
            "options": { "temperature": opts.temperature, "num_predict": opts.max_tokens, "num_ctx": self.num_ctx },
        });
        if let Some(t) = self.think_flag().await {
            body["think"] = json!(t);
        }
        // No overall timeout here: the caller's deadline drops this future (and the connection).
        let mut resp = self.post("/api/chat", &body, None).await?;
        let mut buf: Vec<u8> = Vec::new();
        let mut produced = false;
        loop {
            let chunk = resp.chunk().await.map_err(|_| LlmError::Unreachable("the stream broke".into()))?;
            let Some(chunk) = chunk else { break };
            buf.extend_from_slice(&chunk);
            while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=nl).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let v: ChatLine = serde_json::from_str(line).map_err(|e| LlmError::Protocol(e.to_string()))?;
                if let Some(err) = v.error {
                    return Err(LlmError::Status(200, err.chars().take(100).collect()));
                }
                if let Some(text) = v.message.and_then(|m| m.content).filter(|t| !t.is_empty()) {
                    produced |= !text.trim().is_empty();
                    if !on_piece(&text) {
                        return Ok(Finish::Aborted);
                    }
                }
                if v.done == Some(true) {
                    if !produced {
                        return Err(LlmError::Empty);
                    }
                    return Ok(if v.done_reason.as_deref() == Some("length") { Finish::Length } else { Finish::Stop });
                }
            }
        }
        if produced {
            Ok(Finish::Stop)
        } else {
            Err(LlmError::Empty)
        }
    }
}

#[cfg(test)]
mod keep_alive_tests {
    use super::*;

    #[test]
    fn keep_alive_is_bounded() {
        assert_eq!(bounded_keep_alive("1800s"), "1800s");
        assert_eq!(bounded_keep_alive("30m"), "1800s");
        assert_eq!(bounded_keep_alive("1h"), "3600s");
        assert_eq!(bounded_keep_alive("0"), "0s");
        // Forever, negative, too long or unreadable: the default.
        for bad in ["-1", "-1s", "2h", "999999", "forever", ""] {
            assert_eq!(bounded_keep_alive(bad), KEEP_ALIVE, "{bad}");
        }
    }
}
