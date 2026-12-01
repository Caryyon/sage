//! Ollama HTTP client as an inference backend (`/api/chat`, `/api/generate`).
//!
//! Errors are never silent: a non-2xx status, an `{"error": ...}` body or stream line, a
//! timeout, or an empty reply all come back as `Err` with the HTTP status and a short
//! snippet of what the server said.

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::BufRead;
use std::time::Duration;

use super::openai_compat::{
    body_snippet, ensure_success, http_client, request_error, stream_error,
};
use super::{ChatMessage, ChatRole, InferenceEngine};

/// Where Ollama listens unless told otherwise.
pub const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";

/// Context window requested from Ollama. Ollama's own default (2048 or 4096 tokens,
/// depending on the version) silently truncates grounded prompts with several sources.
pub const DEFAULT_NUM_CTX: u32 = 8192;

/// Default wait for the server to start answering (and between streamed chunks).
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

const SERVICE: &str = "Ollama";

/// Normalise an Ollama address the way the Ollama CLI reads `OLLAMA_HOST`:
/// `0.0.0.0:11434`, `localhost` and `http://box:11434/` all become usable base URLs.
/// A bare host (no scheme, no port) gets Ollama's port 11434.
pub fn normalize_ollama_url(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches('/');
    if raw.contains("://") {
        return raw.to_string();
    }
    let host_part = raw.split('/').next().unwrap_or(raw);
    let has_port = if host_part.starts_with('[') {
        host_part.contains("]:")
    } else {
        host_part.contains(':')
    };
    if has_port {
        format!("http://{raw}")
    } else {
        format!("http://{host_part}:11434{}", &raw[host_part.len()..])
    }
}

/// The Ollama address to use when none is configured: `$OLLAMA_HOST`, else
/// [`DEFAULT_OLLAMA_URL`].
pub fn default_ollama_url() -> String {
    match std::env::var("OLLAMA_HOST") {
        Ok(h) if !h.trim().is_empty() => normalize_ollama_url(&h),
        _ => DEFAULT_OLLAMA_URL.to_string(),
    }
}

#[derive(Serialize, Default)]
struct OllamaOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_predict: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_gpu: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<u64>,
}

#[derive(Serialize)]
struct OllamaChatRequest<'a> {
    model: &'a str,
    messages: Vec<OllamaChatMessage<'a>>,
    stream: bool,
    options: OllamaOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    /// Ollama's structured outputs: a JSON schema the reply must follow (amendment A9's prompt
    /// sets). Left out when `None`, so every other request is byte for byte as before.
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'a serde_json::value::RawValue>,
}

#[derive(Serialize)]
struct OllamaChatMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct OllamaGenerateRequest<'a> {
    model: &'a str,
    prompt: &'a str,
    stream: bool,
    options: OllamaOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
}

/// One `/api/chat` or `/api/generate` reply object (the whole reply when not streaming,
/// one line of NDJSON when streaming).
#[derive(Deserialize, Default)]
struct OllamaReply {
    /// `/api/chat`
    message: Option<OllamaMessageContent>,
    /// `/api/generate`
    response: Option<String>,
    /// `/api/generate` on thinking models
    thinking: Option<String>,
    done: Option<bool>,
    done_reason: Option<String>,
    error: Option<String>,
    /// Tokens of the prompt and of the reply (`/api/chat` and `/api/generate`, when done).
    prompt_eval_count: Option<u64>,
    eval_count: Option<u64>,
}

#[derive(Deserialize, Default)]
struct OllamaMessageContent {
    content: Option<String>,
    thinking: Option<String>,
}

impl OllamaReply {
    fn content(&self) -> &str {
        self.message
            .as_ref()
            .and_then(|m| m.content.as_deref())
            .or(self.response.as_deref())
            .unwrap_or("")
    }

    fn thinking_len(&self) -> usize {
        self.message
            .as_ref()
            .and_then(|m| m.thinking.as_deref())
            .or(self.thinking.as_deref())
            .map_or(0, |t| t.trim().len())
    }
}

/// A reply of [`OllamaEngine::chat_body`]: the trimmed text and Ollama's token counts.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatReply {
    pub text: String,
    pub prompt_tokens: Option<u64>,
    pub generated_tokens: Option<u64>,
    /// Characters of thinking content in the reply (`message.thinking`, trimmed); 0 for a model
    /// without a thinking mode or with `think: false` honoured.
    pub thinking_chars: usize,
}

/// An installed model, from `GET /api/tags`.
#[derive(Clone, Debug, PartialEq)]
pub struct OllamaModel {
    pub name: String,
    /// Size on disk in bytes (0 if not reported).
    pub size: u64,
    /// A cloud model: Ollama forwards its prompts to a remote host (e.g. ollama.com).
    pub remote: bool,
    /// That host, when Ollama reports it (`remote_host` in /api/tags).
    pub remote_host: Option<String>,
}

impl OllamaModel {
    /// Embedding-only models (`nomic-embed-text`, `mxbai-embed-large`, ...) can't chat.
    pub fn is_embedding(&self) -> bool {
        self.name.to_ascii_lowercase().contains("embed")
    }
}

/// True for Ollama cloud model names (`glm-5.3:cloud`, `gpt-oss:120b-cloud`).
pub fn is_cloud_model_name(name: &str) -> bool {
    let tag = name
        .rsplit_once(':')
        .map_or("", |(_, t)| t)
        .to_ascii_lowercase();
    tag == "cloud" || tag.ends_with("-cloud")
}

#[derive(Deserialize)]
struct TagsResponse {
    #[serde(default)]
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
    #[serde(default)]
    size: u64,
    remote_host: Option<String>,
    remote_model: Option<String>,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Deserialize)]
struct ShowResponse {
    capabilities: Option<Vec<String>>,
}

/// Ollama HTTP inference engine
pub struct OllamaEngine {
    url: String,
    model: String,
    display_name: String,
    temperature: Option<f32>,
    num_ctx: Option<u32>,
    num_gpu: Option<u32>,
    seed: Option<u64>,
    think: Option<bool>,
    timeout: Duration,
    /// Where Ollama forwards this model's prompts (a cloud model), if anywhere.
    remote_host: Option<String>,
}

impl Default for OllamaEngine {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl OllamaEngine {
    /// `model` defaults to `qwen2.5:14b`; `url` to `$OLLAMA_HOST` or `http://localhost:11434`.
    /// Temperature is left to Ollama unless [`with_temperature`](Self::with_temperature) is
    /// called; the context window is [`DEFAULT_NUM_CTX`].
    pub fn new(model: Option<String>, url: Option<String>) -> Self {
        let url = url
            .map(|u| normalize_ollama_url(&u))
            .unwrap_or_else(default_ollama_url);
        let model = model.unwrap_or_else(|| "qwen2.5:14b".to_string());
        let display_name = format!("Ollama ({})", model);
        Self {
            url,
            model,
            display_name,
            temperature: None,
            num_ctx: Some(DEFAULT_NUM_CTX),
            num_gpu: None,
            seed: None,
            think: None,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            remote_host: None,
        }
    }

    /// Record that Ollama forwards this model's prompts to `host` (a cloud model), so the
    /// front ends can say so ([`InferenceEngine::remote_host`]).
    pub fn with_remote_host(mut self, host: Option<String>) -> Self {
        self.remote_host = host;
        self
    }

    /// Sampling temperature sent as `options.temperature`.
    pub fn with_temperature(mut self, temperature: f32) -> Self {
        self.temperature = Some(temperature);
        self
    }

    /// Context window sent as `options.num_ctx` (`None`: Ollama's default).
    pub fn with_num_ctx(mut self, num_ctx: Option<u32>) -> Self {
        self.num_ctx = num_ctx;
        self
    }

    /// Layers to offload to the GPU, sent as `options.num_gpu` (`Some(0)`: CPU only, e.g.
    /// when the GPU is busy). `None` (default): Ollama decides.
    pub fn with_num_gpu(mut self, num_gpu: Option<u32>) -> Self {
        self.num_gpu = num_gpu;
        self
    }

    /// Sampling seed sent as `options.seed` (`None`, the default: not sent).
    pub fn with_seed(mut self, seed: Option<u64>) -> Self {
        self.seed = seed;
        self
    }

    /// `think` request flag for thinking-capable models. `Some(false)` makes them answer
    /// directly instead of spending the token budget on hidden reasoning. `None` (default)
    /// leaves the flag out, which every model accepts.
    pub fn with_think(mut self, think: Option<bool>) -> Self {
        self.think = think;
        self
    }

    /// Longest wait for the server to start replying, and between streamed chunks.
    /// For a non-streaming call that is the whole generation.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    fn options(&self, max_tokens: usize) -> OllamaOptions {
        OllamaOptions {
            temperature: self.temperature,
            num_predict: (max_tokens > 0).then_some(max_tokens),
            num_ctx: self.num_ctx,
            num_gpu: self.num_gpu,
            seed: self.seed,
        }
    }

    /// The options every request of this engine sends, besides `num_predict`, as JSON.
    pub fn options_json(&self) -> serde_json::Value {
        serde_json::to_value(self.options(0)).unwrap_or_default()
    }

    /// The `think` flag this engine sends (`None`: left out).
    pub fn think(&self) -> Option<bool> {
        self.think
    }

    /// The exact bytes of a non-streaming `/api/chat` request for `messages` (what
    /// [`InferenceEngine::chat`] sends, serialised the same way).
    pub fn chat_request_body(&self, messages: &[ChatMessage], max_tokens: usize) -> Vec<u8> {
        self.chat_request_body_with(messages, max_tokens, None)
    }

    /// [`Self::chat_request_body`] with Ollama's `format` (a JSON schema, sent as it is given, so
    /// its key order is kept). `None` gives exactly [`Self::chat_request_body`]'s bytes.
    pub fn chat_request_body_with(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        format: Option<&serde_json::value::RawValue>,
    ) -> Vec<u8> {
        let req = OllamaChatRequest {
            model: &self.model,
            messages: Self::chat_messages_to_ollama(messages),
            stream: false,
            options: self.options(max_tokens),
            think: self.think,
            format,
        };
        serde_json::to_vec(&req).expect("an Ollama request serialises")
    }

    /// POST `body` (from [`Self::chat_request_body`]) to `/api/chat` as it is, and return the
    /// trimmed reply with Ollama's token counts. Errors as [`InferenceEngine::chat`].
    pub fn chat_body(&self, body: &[u8], max_tokens: usize) -> Result<ChatReply, Box<dyn Error>> {
        let url = format!("{}/api/chat", self.url);
        let resp = http_client(self.timeout)?
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_vec())
            .send()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        let resp = ensure_success(SERVICE, &url, resp)?;
        let raw = resp
            .text()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        let reply: OllamaReply = serde_json::from_str(&raw).map_err(|e| {
            format!(
                "unexpected {SERVICE} response from {url} ({e}): {}",
                body_snippet(&raw)
            )
        })?;
        if let Some(err) = reply.error.as_deref() {
            return Err(format!("{SERVICE} error from {url}: {err}").into());
        }
        let text = reply.content().trim();
        if text.is_empty() {
            return Err(self.empty_reply_error(&reply, reply.thinking_len(), max_tokens));
        }
        Ok(ChatReply {
            text: text.to_string(),
            prompt_tokens: reply.prompt_eval_count,
            generated_tokens: reply.eval_count,
            thinking_chars: reply.thinking_len(),
        })
    }

    /// The installed model's digest (`GET /api/tags`), `None` when Ollama doesn't list it.
    pub fn model_digest(&self) -> Result<Option<String>, Box<dyn Error>> {
        let raw = self.get_raw("/api/tags")?;
        let tags: TagsResponse = serde_json::from_str(&raw).map_err(|e| format!("unexpected {SERVICE} /api/tags response ({e}): {}", body_snippet(&raw)))?;
        Ok(tags
            .models
            .into_iter()
            .find(|m| m.name == self.model || (!self.model.contains(':') && m.name == format!("{}:latest", self.model)))
            .and_then(|m| m.digest))
    }

    /// What Ollama has loaded of this model (`GET /api/ps`): `(size, size_vram)` in bytes, `None`
    /// when it isn't loaded. `size_vram == size` means GPU, 0 means CPU, between means split.
    pub fn loaded(&self) -> Result<Option<(u64, u64)>, Box<dyn Error>> {
        #[derive(Deserialize)]
        struct Ps {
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
        let raw = self.get_raw("/api/ps")?;
        let ps: Ps = serde_json::from_str(&raw).map_err(|e| format!("unexpected {SERVICE} /api/ps response ({e}): {}", body_snippet(&raw)))?;
        Ok(ps.models.into_iter().find(|m| m.name == self.model || m.model == self.model).map(|m| (m.size, m.size_vram)))
    }

    fn get_raw(&self, path: &str) -> Result<String, Box<dyn Error>> {
        let timeout = self.timeout.min(Duration::from_secs(5));
        let url = format!("{}{path}", self.url);
        let resp = http_client(timeout)?
            .get(&url)
            .send()
            .map_err(|e| request_error(SERVICE, &url, timeout, &e))?;
        let resp = ensure_success(SERVICE, &url, resp)?;
        resp.text().map_err(|e| request_error(SERVICE, &url, timeout, &e))
    }

    fn chat_messages_to_ollama(messages: &[ChatMessage]) -> Vec<OllamaChatMessage<'_>> {
        messages
            .iter()
            .map(|m| OllamaChatMessage {
                role: match m.role {
                    ChatRole::System => "system",
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                },
                content: &m.content,
            })
            .collect()
    }

    fn post<T: Serialize>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<reqwest::blocking::Response, Box<dyn Error>> {
        let url = format!("{}{}", self.url, path);
        let resp = http_client(self.timeout)?
            .post(&url)
            .json(body)
            .send()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        ensure_success(SERVICE, &url, resp)
    }

    fn empty_reply_error(
        &self,
        last: &OllamaReply,
        thinking_chars: usize,
        max_tokens: usize,
    ) -> Box<dyn Error> {
        let mut msg = format!(
            "{} model '{}' returned an empty response",
            SERVICE, self.model
        );
        if last.done_reason.as_deref() == Some("length") {
            msg.push_str(&format!(" (it stopped at the {max_tokens}-token limit"));
            if thinking_chars > 0 {
                msg.push_str(" while thinking");
            }
            msg.push(')');
        } else if thinking_chars > 0 {
            msg.push_str(" (it produced only hidden thinking)");
        }
        msg.into()
    }

    /// Non-streaming request; returns the trimmed reply text.
    fn complete<T: Serialize>(
        &self,
        path: &str,
        body: &T,
        max_tokens: usize,
    ) -> Result<String, Box<dyn Error>> {
        let url = format!("{}{}", self.url, path);
        let resp = self.post(path, body)?;
        let raw = resp
            .text()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        let reply: OllamaReply = serde_json::from_str(&raw).map_err(|e| {
            format!(
                "unexpected {SERVICE} response from {url} ({e}): {}",
                body_snippet(&raw)
            )
        })?;
        if let Some(err) = reply.error.as_deref() {
            return Err(format!("{SERVICE} error from {url}: {err}").into());
        }
        let text = reply.content().trim();
        if text.is_empty() {
            return Err(self.empty_reply_error(&reply, reply.thinking_len(), max_tokens));
        }
        Ok(text.to_string())
    }

    /// Streaming request: NDJSON lines, each with a piece of content, until `done`.
    fn stream<T: Serialize>(
        &self,
        path: &str,
        body: &T,
        max_tokens: usize,
        callback: &mut (dyn FnMut(&str) + Send),
    ) -> Result<(), Box<dyn Error>> {
        let url = format!("{}{}", self.url, path);
        let resp = self.post(path, body)?;
        let reader = std::io::BufReader::new(resp);
        let mut produced = false;
        let mut thinking_chars = 0usize;
        let mut last = OllamaReply::default();
        for line in reader.lines() {
            let line = line.map_err(|e| stream_error(SERVICE, &url, self.timeout, &e))?;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let val: OllamaReply = serde_json::from_str(line).map_err(|e| {
                format!(
                    "unexpected {SERVICE} stream line from {url} ({e}): {}",
                    body_snippet(line)
                )
            })?;
            if let Some(err) = val.error.as_deref() {
                return Err(format!("{SERVICE} error while streaming from {url}: {err}").into());
            }
            thinking_chars += val.thinking_len();
            let text = val.content();
            if !text.is_empty() {
                produced |= !text.trim().is_empty();
                callback(text);
            }
            let done = val.done == Some(true);
            last = val;
            if done {
                break;
            }
        }
        if !produced {
            return Err(self.empty_reply_error(&last, thinking_chars, max_tokens));
        }
        Ok(())
    }

    /// Installed models (`GET /api/tags`). Never pulls anything.
    pub fn list_models(&self) -> Result<Vec<OllamaModel>, Box<dyn Error>> {
        let timeout = self.timeout.min(Duration::from_secs(5));
        let url = format!("{}/api/tags", self.url);
        let resp = http_client(timeout)?
            .get(&url)
            .send()
            .map_err(|e| request_error(SERVICE, &url, timeout, &e))?;
        let resp = ensure_success(SERVICE, &url, resp)?;
        let raw = resp
            .text()
            .map_err(|e| request_error(SERVICE, &url, timeout, &e))?;
        let tags: TagsResponse = serde_json::from_str(&raw).map_err(|e| {
            format!(
                "unexpected {SERVICE} response from {url} ({e}): {}",
                body_snippet(&raw)
            )
        })?;
        Ok(tags
            .models
            .into_iter()
            .map(|m| OllamaModel {
                remote: m.remote_host.is_some()
                    || m.remote_model.is_some()
                    || is_cloud_model_name(&m.name),
                remote_host: m.remote_host.as_deref().and_then(|h| {
                    reqwest::Url::parse(h).ok().and_then(|u| u.host_str().map(str::to_string)).or_else(|| Some(h.to_string()))
                }),
                name: m.name,
                size: m.size,
            })
            .collect())
    }

    /// A model's capabilities (`POST /api/show`), e.g. `["completion", "thinking"]`.
    /// `Ok(None)` if this Ollama doesn't report them.
    pub fn capabilities(&self, model: &str) -> Result<Option<Vec<String>>, Box<dyn Error>> {
        let timeout = self.timeout.min(Duration::from_secs(5));
        let url = format!("{}/api/show", self.url);
        let resp = http_client(timeout)?
            .post(&url)
            .json(&serde_json::json!({ "model": model }))
            .send()
            .map_err(|e| request_error(SERVICE, &url, timeout, &e))?;
        let resp = ensure_success(SERVICE, &url, resp)?;
        let raw = resp
            .text()
            .map_err(|e| request_error(SERVICE, &url, timeout, &e))?;
        let show: ShowResponse = serde_json::from_str(&raw).map_err(|e| {
            format!(
                "unexpected {SERVICE} response from {url} ({e}): {}",
                body_snippet(&raw)
            )
        })?;
        Ok(show.capabilities)
    }
}

impl InferenceEngine for OllamaEngine {
    fn generate(&self, prompt: &str, max_tokens: usize) -> Result<String, Box<dyn Error>> {
        let req = OllamaGenerateRequest {
            model: &self.model,
            prompt,
            stream: false,
            options: self.options(max_tokens),
            think: self.think,
        };
        self.complete("/api/generate", &req, max_tokens)
    }

    fn chat(&self, messages: &[ChatMessage], max_tokens: usize) -> Result<String, Box<dyn Error>> {
        let req = OllamaChatRequest {
            model: &self.model,
            messages: Self::chat_messages_to_ollama(messages),
            stream: false,
            options: self.options(max_tokens),
            think: self.think,
            format: None,
        };
        self.complete("/api/chat", &req, max_tokens)
    }

    fn generate_streaming(
        &self,
        prompt: &str,
        max_tokens: usize,
        mut callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let req = OllamaGenerateRequest {
            model: &self.model,
            prompt,
            stream: true,
            options: self.options(max_tokens),
            think: self.think,
        };
        self.stream("/api/generate", &req, max_tokens, &mut *callback)
    }

    fn chat_streaming(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        mut callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let req = OllamaChatRequest {
            model: &self.model,
            messages: Self::chat_messages_to_ollama(messages),
            stream: true,
            options: self.options(max_tokens),
            think: self.think,
            format: None,
        };
        self.stream("/api/chat", &req, max_tokens, &mut *callback)
    }

    fn name(&self) -> &str {
        &self.display_name
    }

    fn is_available(&self) -> bool {
        http_client(Duration::from_secs(2))
            .ok()
            .and_then(|c| c.get(format!("{}/api/tags", self.url)).send().ok())
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }

    fn remote_host(&self) -> Option<String> {
        self.remote_host.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference::openai_compat::mock_server::{closed_port_url, MockServer, Reply};
    use std::sync::{Arc, Mutex};

    fn msgs() -> Vec<ChatMessage> {
        vec![
            ChatMessage {
                role: ChatRole::System,
                content: "rules".into(),
            },
            ChatMessage {
                role: ChatRole::User,
                content: "question?".into(),
            },
        ]
    }

    type Tokens = Arc<Mutex<Vec<String>>>;

    fn collector() -> (Tokens, Box<dyn FnMut(&str) + Send>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = Arc::clone(&got);
        (
            got,
            Box::new(move |t: &str| g.lock().unwrap().push(t.to_string())),
        )
    }

    #[test]
    fn normalizes_ollama_host_like_the_cli() {
        assert_eq!(
            normalize_ollama_url("0.0.0.0:11434"),
            "http://0.0.0.0:11434"
        );
        assert_eq!(normalize_ollama_url("localhost"), "http://localhost:11434");
        assert_eq!(normalize_ollama_url("http://box:8080/"), "http://box:8080");
        assert_eq!(normalize_ollama_url("[::1]"), "http://[::1]:11434");
        assert_eq!(normalize_ollama_url("[::1]:9000"), "http://[::1]:9000");
    }

    #[test]
    fn chat_sends_options_and_returns_content() {
        let server = MockServer::start(|_| {
            Reply::json(
                200,
                r#"{"message":{"role":"assistant","content":"  Port 8443 [1]. "},"done":true}"#,
            )
        });
        let engine = OllamaEngine::new(Some("qwen2.5:7b".into()), Some(server.url.clone()))
            .with_temperature(0.2)
            .with_think(Some(false));
        let out = engine.chat(&msgs(), 400).unwrap();
        assert_eq!(out, "Port 8443 [1].");

        let reqs = server.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].path, "/api/chat");
        let body = reqs[0].json();
        assert_eq!(body["model"], "qwen2.5:7b");
        assert_eq!(body["stream"], false);
        assert_eq!(body["think"], false);
        assert_eq!(body["options"]["num_predict"], 400);
        assert_eq!(body["options"]["num_ctx"], DEFAULT_NUM_CTX);
        assert!((body["options"]["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "question?");
    }

    #[test]
    fn a_seed_is_sent_only_when_set_and_chat_body_posts_the_exact_bytes() {
        let server = MockServer::start(|req| match req.path.as_str() {
            "/api/tags" => Reply::json(200, r#"{"models":[{"name":"m:1b","size":1,"digest":"d1"},{"name":"other","size":1}]}"#),
            "/api/ps" => Reply::json(200, r#"{"models":[{"name":"m:1b","model":"m:1b","size":8,"size_vram":0}]}"#),
            _ => Reply::json(200, r#"{"message":{"role":"assistant","content":" YES "},"done":true,"prompt_eval_count":12,"eval_count":1}"#),
        });
        let plain = OllamaEngine::new(Some("m:1b".into()), Some(server.url.clone()));
        plain.chat(&msgs(), 8).unwrap();
        assert!(server.requests()[0].json()["options"].get("seed").is_none(), "no seed unless one is set");
        let seeded = plain.with_seed(Some(7)).with_temperature(0.0);
        seeded.chat(&msgs(), 8).unwrap();
        let sent = server.requests()[1].body.clone();
        assert_eq!(server.requests()[1].json()["options"]["seed"], 7);
        // chat_request_body is what chat sends; chat_body posts it unchanged and returns the counts.
        assert_eq!(seeded.chat_request_body(&msgs(), 8), sent.as_bytes());
        let r = seeded.chat_body(sent.as_bytes(), 8).unwrap();
        assert_eq!(r, ChatReply { text: "YES".into(), prompt_tokens: Some(12), generated_tokens: Some(1), thinking_chars: 0 });
        assert_eq!(server.requests()[2].body, sent);
        assert_eq!(server.requests()[2].header("content-type"), Some("application/json"));
        assert_eq!(seeded.model_digest().unwrap().as_deref(), Some("d1"));
        assert_eq!(seeded.loaded().unwrap(), Some((8, 0)));
        assert_eq!(seeded.options_json()["seed"], 7);
    }

    #[test]
    fn think_flag_is_omitted_by_default() {
        let server = MockServer::start(|_| Reply::json(200, r#"{"response":"ok","done":true}"#));
        let engine = OllamaEngine::new(Some("m".into()), Some(server.url.clone()));
        assert_eq!(engine.generate("hi", 16).unwrap(), "ok");
        let body = server.requests()[0].json();
        assert!(body.get("think").is_none(), "{body}");
        assert!(body["options"].get("temperature").is_none(), "{body}");
        assert!(body["options"].get("num_gpu").is_none(), "{body}");
        assert_eq!(body["options"]["num_predict"], 16);

        let cpu =
            OllamaEngine::new(Some("m".into()), Some(server.url.clone())).with_num_gpu(Some(0));
        cpu.generate("hi", 0).unwrap();
        let body = server.requests()[1].json();
        assert_eq!(body["options"]["num_gpu"], 0);
        assert!(
            body["options"].get("num_predict").is_none(),
            "max_tokens 0 = no limit: {body}"
        );
    }

    #[test]
    fn non_2xx_is_an_error_with_status_and_body() {
        let server = MockServer::start(|_| {
            Reply::json(
                404,
                r#"{"error":"model \"nope:1b\" not found, try pulling it first"}"#,
            )
        });
        let engine = OllamaEngine::new(Some("nope:1b".into()), Some(server.url.clone()));
        let err = engine.chat(&msgs(), 50).unwrap_err().to_string();
        assert!(err.contains("404"), "{err}");
        assert!(err.contains("not found, try pulling it first"), "{err}");

        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 50, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("404"), "{err}");
    }

    #[test]
    fn empty_response_is_an_error_not_blank() {
        let server = MockServer::start(|_| {
            Reply::json(
                200,
                r#"{"message":{"role":"assistant","content":"","thinking":"hmm..."},"done":true,"done_reason":"length"}"#,
            )
        });
        let engine = OllamaEngine::new(Some("qwen3.5:4b".into()), Some(server.url.clone()));
        let err = engine.chat(&msgs(), 400).unwrap_err().to_string();
        assert!(err.contains("empty response"), "{err}");
        assert!(err.contains("400-token limit while thinking"), "{err}");
    }

    #[test]
    fn streaming_emits_tokens_in_order() {
        let server = MockServer::start(|_| {
            Reply::ndjson(&[
                r#"{"message":{"role":"assistant","content":"Port "},"done":false}"#,
                r#"{"message":{"role":"assistant","content":"8443"},"done":false}"#,
                r#"{"message":{"role":"assistant","content":" [1]."},"done":false}"#,
                r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#,
            ])
        });
        let engine = OllamaEngine::new(Some("m".into()), Some(server.url.clone()));
        let (got, cb) = collector();
        engine.chat_streaming(&msgs(), 100, cb).unwrap();
        assert_eq!(*got.lock().unwrap(), vec!["Port ", "8443", " [1]."]);
        assert_eq!(server.requests()[0].json()["stream"], true);
    }

    #[test]
    fn streaming_error_line_is_surfaced() {
        let server = MockServer::start(|_| {
            Reply::ndjson(&[
                r#"{"message":{"role":"assistant","content":"Par"},"done":false}"#,
                r#"{"error":"model runner has unexpectedly stopped"}"#,
            ])
        });
        let engine = OllamaEngine::new(Some("m".into()), Some(server.url.clone()));
        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 100, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("unexpectedly stopped"), "{err}");
    }

    #[test]
    fn streaming_empty_is_an_error() {
        let server = MockServer::start(|_| {
            Reply::ndjson(&[
                r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#,
            ])
        });
        let engine = OllamaEngine::new(Some("m".into()), Some(server.url.clone()));
        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 100, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("empty response"), "{err}");
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let server = MockServer::start(|_| {
            Reply::ndjson(&[r#"{"message":{"role":"assistant","content":"Par"},"done":false}"#])
                .truncated()
        });
        let engine = OllamaEngine::new(Some("m".into()), Some(server.url.clone()));
        let (_, cb) = collector();
        assert!(engine.chat_streaming(&msgs(), 100, cb).is_err());
    }

    #[test]
    fn unreachable_server_is_an_error_naming_the_url() {
        let url = closed_port_url();
        let engine = OllamaEngine::new(Some("m".into()), Some(url.clone()))
            .with_timeout(Duration::from_secs(5));
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains(&url), "{err}");
        assert!(!engine.is_available());
    }

    #[test]
    fn lists_models_and_capabilities() {
        let server = MockServer::start(|req| match req.path.as_str() {
            "/api/tags" => Reply::json(
                200,
                r#"{"models":[
                    {"name":"nomic-embed-text:latest","size":274302450},
                    {"name":"glm-5.3:cloud","size":293,"remote_host":"https://ollama.com"},
                    {"name":"qwen2.5:7b","size":4683087332}]}"#,
            ),
            "/api/show" => Reply::json(200, r#"{"capabilities":["completion","thinking"]}"#),
            _ => Reply::json(404, "{}"),
        });
        let engine = OllamaEngine::new(None, Some(server.url.clone()));
        let models = engine.list_models().unwrap();
        assert_eq!(models.len(), 3);
        assert!(models[0].is_embedding());
        assert!(models[1].remote);
        assert!(!models[2].remote && !models[2].is_embedding());
        assert_eq!(models[2].size, 4683087332);
        assert_eq!(
            engine.capabilities("qwen3.5:4b").unwrap(),
            Some(vec!["completion".to_string(), "thinking".to_string()])
        );
        let show = server
            .requests()
            .into_iter()
            .find(|r| r.path == "/api/show")
            .unwrap();
        assert_eq!(show.json()["model"], "qwen3.5:4b");
    }

    #[test]
    fn cloud_model_names() {
        assert!(is_cloud_model_name("glm-5.3:cloud"));
        assert!(is_cloud_model_name("gpt-oss:120b-cloud"));
        assert!(!is_cloud_model_name("qwen2.5:7b"));
        assert!(!is_cloud_model_name("cloudy"));
    }
}
