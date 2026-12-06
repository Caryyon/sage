//! Client for any server that speaks OpenAI's `POST /v1/chat/completions`: LM Studio,
//! llama.cpp server, vLLM, Jan, Ollama's `/v1` endpoint, and hosted APIs.
//!
//! Non-streaming and SSE streaming (`data: {...}` lines ending with `data: [DONE]`).
//! The API key, if any, is sent as `Authorization: Bearer <key>` and never printed.
//! Errors carry the HTTP status and a short snippet of the server's reply; an empty
//! completion is an error, never a blank answer.

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::BufRead;
use std::time::Duration;

use super::{ChatMessage, ChatRole, InferenceEngine};

const SERVICE: &str = "OpenAI-compatible server";

/// Default wait for the server to start answering (and between streamed chunks).
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

// ── HTTP helpers shared with the Ollama engine ──────────────────────────────

/// Longest server reply quoted in an error message.
const SNIPPET_CHARS: usize = 200;

/// A short single-line excerpt of a server reply for error messages. Uses the
/// `error.message` / `error` field of a JSON error body when there is one.
pub(crate) fn body_snippet(body: &str) -> String {
    let from_json = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            let e = v.get("error")?;
            e.get("message")
                .and_then(|m| m.as_str())
                .or_else(|| e.as_str())
                .map(str::to_string)
        });
    let text = from_json.unwrap_or_else(|| body.to_string());
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "(empty body)".to_string();
    }
    if collapsed.chars().count() <= SNIPPET_CHARS {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(SNIPPET_CHARS).collect();
        format!("{cut}…")
    }
}

/// The URL for error messages: without its query string and without any user name or
/// password in it (`http://admin:pw@host` is how basic-auth proxies are configured).
pub(crate) fn display_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut u) => {
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.set_query(None);
            u.set_fragment(None);
            u.to_string().trim_end_matches('/').to_string()
        }
        // Unparseable: drop anything up to an '@' and the query.
        Err(_) => {
            let no_query = url.split('?').next().unwrap_or(url);
            match (no_query.find("://"), no_query.rfind('@')) {
                (Some(s), Some(a)) if a > s => format!("{}{}", &no_query[..s + 3], &no_query[a + 1..]),
                (None, Some(a)) => no_query[a + 1..].to_string(),
                _ => no_query.to_string(),
            }
        }
    }
}

/// A blocking client whose `timeout` bounds the wait for the response to start and each
/// read of its body (so a long stream is fine as long as chunks keep arriving). Connecting
/// gives up sooner, so an unreachable server fails fast.
pub(crate) fn http_client(timeout: Duration) -> Result<reqwest::blocking::Client, Box<dyn Error>> {
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(10)))
        .timeout(timeout)
        .build()?)
}

/// Describe a failed request (connect error, timeout, ...).
pub(crate) fn request_error(
    service: &str,
    url: &str,
    timeout: Duration,
    e: &reqwest::Error,
) -> Box<dyn Error> {
    let url = display_url(url);
    if e.is_timeout() {
        format!(
            "{service} at {url} did not answer within {}s (timeout)",
            timeout.as_secs()
        )
        .into()
    } else if e.is_connect() {
        format!("could not connect to {service} at {url}: {}", root_cause(e)).into()
    } else {
        format!("request to {service} at {url} failed: {}", root_cause(e)).into()
    }
}

/// The innermost cause of `e` ("Connection refused (os error 111)"), without reqwest's own
/// wrapping, which repeats the URL ("error sending request for url (...)").
fn root_cause(e: &(dyn Error + 'static)) -> String {
    let mut cur: &(dyn Error + 'static) = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    let text = cur.to_string();
    if text.is_empty() {
        e.to_string()
    } else {
        text
    }
}

/// Describe a failure while reading a streamed body.
pub(crate) fn stream_error(
    service: &str,
    url: &str,
    timeout: Duration,
    e: &std::io::Error,
) -> Box<dyn Error> {
    let url = display_url(url);
    let text = e.to_string();
    if e.kind() == std::io::ErrorKind::TimedOut || text.contains("timed out") {
        format!(
            "{service} at {url} stopped streaming (no data for {}s): {text}",
            timeout.as_secs()
        )
        .into()
    } else {
        format!("{service} stream from {url} failed: {text}").into()
    }
}

/// Turn a non-2xx response into an error with the status and a body snippet.
pub(crate) fn ensure_success(
    service: &str,
    url: &str,
    resp: reqwest::blocking::Response,
) -> Result<reqwest::blocking::Response, Box<dyn Error>> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().unwrap_or_default();
    Err(format!(
        "{service} at {} returned HTTP {status}: {}",
        display_url(url),
        body_snippet(&body)
    )
    .into())
}

// ── Wire format ─────────────────────────────────────────────────────────────

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<usize>,
    stream: bool,
}

#[derive(Deserialize, Default)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize, Default)]
struct Choice {
    message: Option<WireContent>,
    delta: Option<WireContent>,
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct WireContent {
    content: Option<String>,
}

impl ChatResponse {
    fn error_text(&self) -> Option<String> {
        let e = self.error.as_ref()?;
        if e.is_null() {
            return None;
        }
        Some(body_snippet(&serde_json::json!({ "error": e }).to_string()))
    }

    fn message_content(&self) -> &str {
        self.choices
            .first()
            .and_then(|c| c.message.as_ref())
            .and_then(|m| m.content.as_deref())
            .unwrap_or("")
    }

    fn delta_content(&self) -> &str {
        self.choices
            .first()
            .and_then(|c| c.delta.as_ref())
            .and_then(|m| m.content.as_deref())
            .unwrap_or("")
    }

    fn finish_reason(&self) -> Option<&str> {
        self.choices
            .first()
            .and_then(|c| c.finish_reason.as_deref())
    }
}

// ── Engine ──────────────────────────────────────────────────────────────────

/// An OpenAI-compatible chat completions backend.
pub struct OpenAiCompatEngine {
    /// Normalised base URL: no trailing `/` and no trailing `/v1`.
    base_url: String,
    model: String,
    api_key: Option<String>,
    temperature: Option<f32>,
    timeout: Duration,
    display_name: String,
}

impl std::fmt::Debug for OpenAiCompatEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatEngine")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("temperature", &self.temperature)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl OpenAiCompatEngine {
    /// `base_url` may be given with or without a trailing `/v1` (`http://localhost:1234`
    /// and `http://localhost:1234/v1/` are the same server). A URL without a scheme gets
    /// `http://`.
    pub fn new(base_url: &str, model: &str) -> Self {
        let base_url = normalize_base_url(base_url);
        let host = reqwest::Url::parse(&base_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| base_url.clone());
        Self {
            display_name: format!("{model} via {host}"),
            base_url,
            model: model.to_string(),
            api_key: None,
            temperature: None,
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        }
    }

    /// Bearer token for `Authorization`. Empty keys are ignored.
    pub fn with_api_key(mut self, key: Option<String>) -> Self {
        self.api_key = key.filter(|k| !k.trim().is_empty());
        self
    }

    pub fn with_temperature(mut self, temperature: f32) -> Self {
        self.temperature = Some(temperature);
        self
    }

    /// Longest wait for the server to start replying, and between streamed chunks.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// `{base}/v1/chat/completions`
    pub fn endpoint(&self) -> String {
        format!("{}/v1/chat/completions", self.base_url)
    }

    /// The normalised base URL (no trailing `/v1`).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    fn request<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        max_tokens: usize,
        stream: bool,
    ) -> ChatRequest<'a> {
        ChatRequest {
            model: &self.model,
            messages: messages
                .iter()
                .map(|m| WireMessage {
                    role: match m.role {
                        ChatRole::System => "system",
                        ChatRole::User => "user",
                        ChatRole::Assistant => "assistant",
                    },
                    content: &m.content,
                })
                .collect(),
            temperature: self.temperature,
            max_tokens: (max_tokens > 0).then_some(max_tokens),
            stream,
        }
    }

    fn send(&self, body: &ChatRequest<'_>) -> Result<reqwest::blocking::Response, Box<dyn Error>> {
        let url = self.endpoint();
        let mut req = http_client(self.timeout)?.post(&url).json(body);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key.trim());
        }
        let resp = req
            .send()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        ensure_success(SERVICE, &url, resp)
    }

    fn empty_error(&self, finish_reason: Option<&str>) -> Box<dyn Error> {
        let mut msg = format!(
            "{SERVICE} model '{}' returned an empty completion",
            self.model
        );
        if let Some(r) = finish_reason {
            msg.push_str(&format!(" (finish_reason: {r})"));
        }
        msg.into()
    }

    fn parse_full(&self, raw: &str) -> Result<String, Box<dyn Error>> {
        let url = self.endpoint();
        let parsed: ChatResponse = serde_json::from_str(raw).map_err(|e| {
            format!(
                "unexpected {SERVICE} response from {url} ({e}): {}",
                body_snippet(raw)
            )
        })?;
        if let Some(err) = parsed.error_text() {
            return Err(format!("{SERVICE} error from {url}: {err}").into());
        }
        let text = parsed.message_content().trim();
        if text.is_empty() {
            return Err(self.empty_error(parsed.finish_reason()));
        }
        Ok(text.to_string())
    }
}

/// Trim, add `http://` if there's no scheme, drop trailing `/` and a trailing `/v1`.
fn normalize_base_url(raw: &str) -> String {
    let raw = raw.trim();
    let mut url = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    loop {
        let before = url.len();
        while url.ends_with('/') {
            url.pop();
        }
        if url.ends_with("/v1") {
            url.truncate(url.len() - 3);
        }
        if url.len() == before {
            break;
        }
    }
    url
}

impl InferenceEngine for OpenAiCompatEngine {
    fn generate(&self, prompt: &str, max_tokens: usize) -> Result<String, Box<dyn Error>> {
        let messages = [ChatMessage {
            role: ChatRole::User,
            content: prompt.to_string(),
        }];
        self.chat(&messages, max_tokens)
    }

    fn chat(&self, messages: &[ChatMessage], max_tokens: usize) -> Result<String, Box<dyn Error>> {
        let url = self.endpoint();
        let resp = self.send(&self.request(messages, max_tokens, false))?;
        let raw = resp
            .text()
            .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
        self.parse_full(&raw)
    }

    fn generate_streaming(
        &self,
        prompt: &str,
        max_tokens: usize,
        callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let messages = [ChatMessage {
            role: ChatRole::User,
            content: prompt.to_string(),
        }];
        self.chat_streaming(&messages, max_tokens, callback)
    }

    fn chat_streaming(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        mut callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let url = self.endpoint();
        let resp = self.send(&self.request(messages, max_tokens, true))?;

        // A server that ignores `stream: true` answers with one JSON object.
        let is_json = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.starts_with("application/json"));
        if is_json {
            let raw = resp
                .text()
                .map_err(|e| request_error(SERVICE, &url, self.timeout, &e))?;
            let text = self.parse_full(&raw)?;
            callback(&text);
            return Ok(());
        }

        let reader = std::io::BufReader::new(resp);
        let mut produced = false;
        let mut finish_reason: Option<String> = None;
        for line in reader.lines() {
            let line = line.map_err(|e| stream_error(SERVICE, &url, self.timeout, &e))?;
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.starts_with(':') {
                continue; // event separator or SSE comment (keep-alive)
            }
            let data = match line.strip_prefix("data:") {
                Some(d) => d.trim(),
                None => {
                    // `event:`, `id:`, `retry:` fields carry nothing we need. A bare JSON line
                    // is a server that doesn't frame its errors as SSE.
                    if line.trim_start().starts_with('{') {
                        let parsed: ChatResponse = serde_json::from_str(line).unwrap_or_default();
                        if let Some(err) = parsed.error_text() {
                            return Err(format!(
                                "{SERVICE} error while streaming from {url}: {err}"
                            )
                            .into());
                        }
                    }
                    continue;
                }
            };
            if data == "[DONE]" {
                break;
            }
            let chunk: ChatResponse = serde_json::from_str(data).map_err(|e| {
                format!(
                    "unexpected {SERVICE} stream data from {url} ({e}): {}",
                    body_snippet(data)
                )
            })?;
            if let Some(err) = chunk.error_text() {
                return Err(format!("{SERVICE} error while streaming from {url}: {err}").into());
            }
            let text = chunk.delta_content();
            if !text.is_empty() {
                produced |= !text.trim().is_empty();
                callback(text);
            }
            if let Some(r) = chunk.finish_reason() {
                finish_reason = Some(r.to_string());
            }
        }
        if !produced {
            return Err(self.empty_error(finish_reason.as_deref()));
        }
        Ok(())
    }

    fn name(&self) -> &str {
        &self.display_name
    }

    /// `GET {base}/v1/models` answers with 2xx (with the key, if any).
    fn is_available(&self) -> bool {
        let Ok(client) = http_client(Duration::from_secs(3)) else {
            return false;
        };
        let mut req = client.get(format!("{}/v1/models", self.base_url));
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key.trim());
        }
        req.send().map(|r| r.status().is_success()).unwrap_or(false)
    }
}

// ── Test support: a tiny HTTP/1.1 server on 127.0.0.1 ───────────────────────

/// A loopback HTTP server for hermetic engine tests. Each connection gets one canned
/// reply (`Connection: close`). Requests are recorded for assertions.
#[cfg(test)]
pub(crate) mod mock_server {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Clone, Debug)]
    pub struct Recorded {
        pub method: String,
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: String,
    }

    impl Recorded {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }

        pub fn json(&self) -> serde_json::Value {
            serde_json::from_str(&self.body)
                .unwrap_or_else(|e| panic!("request body is not JSON ({e}): {}", self.body))
        }
    }

    pub struct Reply {
        status: u16,
        content_type: String,
        /// Written as separate HTTP chunks (chunked transfer encoding), with a short pause
        /// between them so the client really reads a stream.
        chunks: Vec<String>,
        /// Close the connection without the final zero-length chunk.
        truncated: bool,
    }

    impl Reply {
        pub fn json(status: u16, body: &str) -> Self {
            Self {
                status,
                content_type: "application/json".into(),
                chunks: vec![body.to_string()],
                truncated: false,
            }
        }

        /// Server-sent events: each item is sent as `data: <item>\n\n`.
        pub fn sse(events: &[&str]) -> Self {
            Self {
                status: 200,
                content_type: "text/event-stream".into(),
                chunks: events.iter().map(|e| format!("data: {e}\n\n")).collect(),
                truncated: false,
            }
        }

        /// Raw SSE text, sent as one chunk.
        pub fn sse_raw(body: &str) -> Self {
            Self {
                status: 200,
                content_type: "text/event-stream".into(),
                chunks: vec![body.to_string()],
                truncated: false,
            }
        }

        /// Newline-delimited JSON (Ollama streaming).
        pub fn ndjson(lines: &[&str]) -> Self {
            Self {
                status: 200,
                content_type: "application/x-ndjson".into(),
                chunks: lines.iter().map(|l| format!("{l}\n")).collect(),
                truncated: false,
            }
        }

        pub fn truncated(mut self) -> Self {
            self.truncated = true;
            self
        }
    }

    pub struct MockServer {
        pub url: String,
        requests: Arc<Mutex<Vec<Recorded>>>,
    }

    impl MockServer {
        pub fn start(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = Arc::clone(&requests);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let Some(req) = read_request(&stream) else {
                        continue;
                    };
                    recorded.lock().unwrap().push(req.clone());
                    let reply = handler(&req);
                    let _ = write_reply(stream, &reply);
                }
            });
            Self { url, requests }
        }

        pub fn requests(&self) -> Vec<Recorded> {
            self.requests.lock().unwrap().clone()
        }
    }

    /// A loopback URL nothing listens on (bound, then released).
    /// A URL nothing listens on. Port 1 (privileged, unused): a port taken from the OS and
    /// closed again could be handed to another test's fake server running in parallel, and
    /// then the "unreachable" server answered.
    pub fn closed_port_url() -> String {
        "http://127.0.0.1:1".to_string()
    }

    fn read_request(stream: &TcpStream) -> Option<Recorded> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let mut parts = line.split_whitespace();
        let method = parts.next()?.to_string();
        let path = parts.next()?.to_string();
        let mut headers = Vec::new();
        loop {
            let mut h = String::new();
            reader.read_line(&mut h).ok()?;
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let len = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).ok()?;
        Some(Recorded {
            method,
            path,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    }

    fn write_reply(mut stream: TcpStream, reply: &Reply) -> std::io::Result<()> {
        let reason = match reply.status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            404 => "Not Found",
            500 => "Internal Server Error",
            503 => "Service Unavailable",
            _ => "Status",
        };
        write!(
            stream,
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            reply.status, reason, reply.content_type
        )?;
        for chunk in &reply.chunks {
            write!(stream, "{:X}\r\n{}\r\n", chunk.len(), chunk)?;
            stream.flush()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        if !reply.truncated {
            write!(stream, "0\r\n\r\n")?;
        }
        stream.flush()?;
        let _ = stream.shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::mock_server::{closed_port_url, MockServer, Reply};
    use super::*;
    use std::sync::{Arc, Mutex};

    fn msgs() -> Vec<ChatMessage> {
        vec![
            ChatMessage {
                role: ChatRole::System,
                content: "rules".into(),
            },
            ChatMessage {
                role: ChatRole::User,
                content: "When is the meeting?".into(),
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
    fn base_url_with_or_without_v1() {
        for raw in [
            "http://localhost:1234",
            "http://localhost:1234/",
            "http://localhost:1234/v1",
            "http://localhost:1234/v1/",
            "localhost:1234/v1",
        ] {
            let e = OpenAiCompatEngine::new(raw, "m");
            assert_eq!(
                e.endpoint(),
                "http://localhost:1234/v1/chat/completions",
                "{raw}"
            );
        }
        let hosted = OpenAiCompatEngine::new("https://api.example.com/openai/v1", "m");
        assert_eq!(
            hosted.endpoint(),
            "https://api.example.com/openai/v1/chat/completions"
        );
        assert_eq!(hosted.name(), "m via api.example.com");
    }

    #[test]
    fn chat_success_sends_model_params_and_bearer_key() {
        let server = MockServer::start(|_| {
            Reply::json(
                200,
                r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":" Tuesday at 10am [1]. "},"finish_reason":"stop"}]}"#,
            )
        });
        let engine = OpenAiCompatEngine::new(&format!("{}/v1", server.url), "qwen2.5-7b-instruct")
            .with_api_key(Some("sk-test-123".into()))
            .with_temperature(0.2);
        let out = engine.chat(&msgs(), 400).unwrap();
        assert_eq!(out, "Tuesday at 10am [1].");

        let reqs = server.requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].path, "/v1/chat/completions");
        assert_eq!(reqs[0].header("authorization"), Some("Bearer sk-test-123"));
        let body = reqs[0].json();
        assert_eq!(body["model"], "qwen2.5-7b-instruct");
        assert_eq!(body["max_tokens"], 400);
        assert_eq!(body["stream"], false);
        assert!((body["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "When is the meeting?");
        assert!(!format!("{engine:?}").contains("sk-test-123"));
    }

    #[test]
    fn no_key_means_no_authorization_header() {
        let server = MockServer::start(|_| {
            Reply::json(200, r#"{"choices":[{"message":{"content":"ok"}}]}"#)
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        assert_eq!(engine.generate("hi", 0).unwrap(), "ok");
        let req = &server.requests()[0];
        assert_eq!(req.header("authorization"), None);
        assert!(req.json().get("max_tokens").is_none());
        assert_eq!(req.json()["messages"][0]["role"], "user");
    }

    #[test]
    fn sse_streaming_emits_deltas_until_done() {
        let server = MockServer::start(|_| {
            Reply::sse(&[
                r#"{"choices":[{"index":0,"delta":{"role":"assistant"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"content":"Tuesday"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"content":" at 10am"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"content":" [1]."},"finish_reason":"stop"}]}"#,
                "[DONE]",
                r#"{"choices":[{"index":0,"delta":{"content":"AFTER DONE"}}]}"#,
            ])
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let (got, cb) = collector();
        engine.chat_streaming(&msgs(), 100, cb).unwrap();
        assert_eq!(*got.lock().unwrap(), vec!["Tuesday", " at 10am", " [1]."]);
        assert_eq!(server.requests()[0].json()["stream"], true);
    }

    #[test]
    fn sse_comments_event_fields_and_crlf_are_tolerated() {
        let server = MockServer::start(|_| {
            Reply::sse_raw(
                ": keep-alive\r\n\r\nevent: message\r\ndata:{\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\r\n\r\ndata: [DONE]\r\n\r\n",
            )
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let (got, cb) = collector();
        engine.chat_streaming(&msgs(), 100, cb).unwrap();
        assert_eq!(*got.lock().unwrap(), vec!["Hi"]);
    }

    #[test]
    fn stream_request_answered_with_plain_json_still_works() {
        let server = MockServer::start(|_| {
            Reply::json(
                200,
                r#"{"choices":[{"message":{"content":"whole answer"}}]}"#,
            )
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let (got, cb) = collector();
        engine.chat_streaming(&msgs(), 100, cb).unwrap();
        assert_eq!(*got.lock().unwrap(), vec!["whole answer"]);
    }

    #[test]
    fn non_2xx_error_has_status_and_snippet() {
        let server = MockServer::start(|_| {
            Reply::json(
                401,
                r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error"}}"#,
            )
        });
        let engine =
            OpenAiCompatEngine::new(&server.url, "m").with_api_key(Some("sk-wrong-key-77".into()));
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains("401"), "{err}");
        assert!(err.contains("Incorrect API key provided"), "{err}");
        assert!(
            !err.contains("sk-wrong-key-77"),
            "the key must not leak into errors: {err}"
        );

        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 10, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("401"), "{err}");
    }

    #[test]
    fn long_error_bodies_are_cut_to_a_snippet() {
        let long = "x".repeat(5000);
        let server = MockServer::start(move |_| Reply::json(500, &long));
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains("500"), "{err}");
        assert!(
            err.len() < 400,
            "error should quote a short snippet, got {} chars",
            err.len()
        );
    }

    #[test]
    fn empty_completion_is_an_error() {
        let server = MockServer::start(|_| {
            Reply::json(
                200,
                r#"{"choices":[{"message":{"content":"   "},"finish_reason":"length"}]}"#,
            )
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains("empty completion"), "{err}");
        assert!(err.contains("length"), "{err}");

        let null_content = MockServer::start(|_| {
            Reply::json(200, r#"{"choices":[{"message":{"content":null}}]}"#)
        });
        let engine = OpenAiCompatEngine::new(&null_content.url, "m");
        assert!(engine.chat(&msgs(), 10).is_err());
    }

    #[test]
    fn empty_stream_is_an_error() {
        let server = MockServer::start(|_| {
            Reply::sse(&[
                r#"{"choices":[{"delta":{"role":"assistant"}}]}"#,
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
                "[DONE]",
            ])
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 10, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("empty completion"), "{err}");
    }

    #[test]
    fn error_event_mid_stream_is_surfaced() {
        let server = MockServer::start(|_| {
            Reply::sse(&[
                r#"{"choices":[{"delta":{"content":"Tue"}}]}"#,
                r#"{"error":{"message":"context length exceeded"}}"#,
            ])
        });
        let engine = OpenAiCompatEngine::new(&server.url, "m");
        let (_, cb) = collector();
        let err = engine
            .chat_streaming(&msgs(), 10, cb)
            .unwrap_err()
            .to_string();
        assert!(err.contains("context length exceeded"), "{err}");
    }

    #[test]
    fn unreachable_server_is_an_error() {
        let url = closed_port_url();
        let engine = OpenAiCompatEngine::new(&url, "m").with_timeout(Duration::from_secs(5));
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains("could not connect"), "{err}");
        assert!(!engine.is_available());
    }

    #[test]
    fn slow_server_times_out() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        // Accept and never answer.
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().take(1).collect();
            std::thread::sleep(Duration::from_secs(5));
            drop(held);
        });
        let engine = OpenAiCompatEngine::new(&url, "m").with_timeout(Duration::from_secs(1));
        let started = std::time::Instant::now();
        let err = engine.chat(&msgs(), 10).unwrap_err().to_string();
        assert!(err.contains("timeout"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn snippet_prefers_json_error_message() {
        assert_eq!(
            body_snippet(r#"{"error":"model not found"}"#),
            "model not found"
        );
        assert_eq!(
            body_snippet(r#"{"error":{"message":"bad key"}}"#),
            "bad key"
        );
        assert_eq!(body_snippet("  plain\n text "), "plain text");
        assert_eq!(body_snippet(""), "(empty body)");
    }
}
