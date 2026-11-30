//! `ollama:nomic-embed-text`: embeddings from a running Ollama, for v0.6 stores with
//! 768-dim vectors.
//!
//! v0.6 embedded with `POST /api/embeddings {"model","prompt"}`, one text per request and no
//! `search_document:`/`search_query:` prefixes. Ollama's batch endpoint
//! `POST /api/embed {"model","input":[...]}` returns the same vectors, L2-normalized (checked
//! against Ollama 0.21: cosine 1.0, max element difference < 1e-8 after normalizing the old
//! response), so this embedder batches through `/api/embed` and applies no prefixes. Adding
//! the prefixes nomic recommends would move every vector away from what v0.6 stored.
//!
//! The HTTP client is blocking (`reqwest::blocking`): call it from a blocking context
//! (`tokio::task::spawn_blocking` inside async code).

use super::{EmbedError, Embedder, OLLAMA_NOMIC};
use serde::Deserialize;
use std::time::Duration;

/// Ollama model name behind `ollama:nomic-embed-text`.
pub const NOMIC_MODEL: &str = "nomic-embed-text";
/// nomic-embed-text output dimensionality.
pub const NOMIC_DIM: usize = 768;
/// Tokens nomic-embed-text sees per input in Ollama: its context length is 2048 and
/// `/api/embed` truncates longer input (measured: a 5000-token input reports
/// `prompt_eval_count: 2048`). v0.6's `/api/embeddings` rejected such input instead.
pub const NOMIC_MAX_TOKENS: usize = 2048;

/// Used when neither `OLLAMA_URL` nor the config names an Ollama.
pub const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";

/// Texts per `/api/embed` request.
const BATCH_SIZE: usize = 16;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Ollama base URL: `OLLAMA_URL`, else `chat.ollama_url` from the SAGE config, else
/// [`DEFAULT_OLLAMA_URL`].
pub fn default_base_url() -> String {
    resolve_base_url(
        std::env::var("OLLAMA_URL").ok(),
        Some(crate::config::load_config().chat.ollama_url),
    )
}

fn resolve_base_url(env: Option<String>, config: Option<String>) -> String {
    let pick = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    pick(env)
        .or_else(|| pick(config))
        .unwrap_or_else(|| DEFAULT_OLLAMA_URL.to_string())
        .trim_end_matches('/')
        .to_string()
}

/// Embeddings from Ollama's `nomic-embed-text` (legacy 768-dim stores).
pub struct OllamaEmbedder {
    base_url: String,
    client: reqwest::blocking::Client,
}

#[derive(Deserialize)]
struct EmbedResponse {
    embeddings: Vec<Vec<f32>>,
}

impl OllamaEmbedder {
    /// Connect to the Ollama at [`default_base_url`].
    pub fn connect_default() -> Result<Self, EmbedError> {
        Self::connect(&default_base_url())
    }

    /// Connect to the Ollama at `base_url` and check that it has `nomic-embed-text`.
    /// Fails with [`EmbedError::Unavailable`] (and a hint on how to fix it) when Ollama
    /// can't be reached or the model isn't pulled.
    pub fn connect(base_url: &str) -> Result<Self, EmbedError> {
        let base_url = base_url.trim().trim_end_matches('/').to_string();
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| unavailable(format!("could not create an HTTP client: {e}")))?;
        let me = Self { base_url, client };
        me.probe()?;
        Ok(me)
    }

    /// The Ollama base URL this embedder talks to.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn probe(&self) -> Result<(), EmbedError> {
        let url = format!("{}/api/show", self.base_url);
        let resp = self
            .client
            .post(&url)
            .timeout(PROBE_TIMEOUT)
            .json(&serde_json::json!({ "model": NOMIC_MODEL }))
            .send()
            .map_err(|e| self.request_error(&e))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let body = resp.text().unwrap_or_default();
        Err(self.status_error(status, &body))
    }

    fn unreachable_hint(&self) -> String {
        format!(
            "start Ollama (`ollama serve`) or set OLLAMA_URL to where it runs, then make sure \
             the model is installed (`ollama pull {NOMIC_MODEL}`)"
        )
    }

    fn request_error(&self, e: &reqwest::Error) -> EmbedError {
        if e.is_connect() {
            unavailable(format!(
                "can't reach Ollama at {} ({e}); {}",
                self.base_url,
                self.unreachable_hint()
            ))
        } else if e.is_timeout() {
            unavailable(format!(
                "Ollama at {} did not answer in time ({e}); check that it is running and not overloaded",
                self.base_url
            ))
        } else {
            unavailable(format!(
                "request to Ollama at {} failed: {e}",
                self.base_url
            ))
        }
    }

    fn status_error(&self, status: reqwest::StatusCode, body: &str) -> EmbedError {
        let detail = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .unwrap_or_else(|| body.chars().take(300).collect());
        if status == reqwest::StatusCode::NOT_FOUND {
            unavailable(format!(
                "Ollama at {} doesn't have the model '{NOMIC_MODEL}' ({detail}); \
                 run `ollama pull {NOMIC_MODEL}`",
                self.base_url
            ))
        } else {
            EmbedError::Failed(format!(
                "Ollama at {} returned HTTP {status}: {detail}",
                self.base_url
            ))
        }
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let url = format!("{}/api/embed", self.base_url);
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({ "model": NOMIC_MODEL, "input": texts, "truncate": true }))
            .send()
            .map_err(|e| {
                if e.is_timeout() {
                    EmbedError::Failed(format!(
                        "Ollama at {} timed out embedding {} texts ({e})",
                        self.base_url,
                        texts.len()
                    ))
                } else {
                    self.request_error(&e)
                }
            })?;
        let status = resp.status();
        let body = resp
            .text()
            .map_err(|e| EmbedError::Failed(format!("reading Ollama's response: {e}")))?;
        if !status.is_success() {
            return Err(self.status_error(status, &body));
        }
        let parsed: EmbedResponse = serde_json::from_str(&body).map_err(|e| {
            EmbedError::Failed(format!("unexpected response from Ollama /api/embed: {e}"))
        })?;
        if parsed.embeddings.len() != texts.len() {
            return Err(EmbedError::Failed(format!(
                "Ollama returned {} embeddings for {} inputs",
                parsed.embeddings.len(),
                texts.len()
            )));
        }
        parsed
            .embeddings
            .into_iter()
            .map(|v| {
                if v.len() != NOMIC_DIM {
                    return Err(EmbedError::Failed(format!(
                        "Ollama's {NOMIC_MODEL} returned a {}-dim vector, expected {NOMIC_DIM}",
                        v.len()
                    )));
                }
                super::l2_normalized(v).ok_or_else(|| {
                    EmbedError::Failed("Ollama returned a zero or non-finite vector".into())
                })
            })
            .collect()
    }
}

fn unavailable(reason: String) -> EmbedError {
    EmbedError::Unavailable {
        id: OLLAMA_NOMIC.to_string(),
        reason,
    }
}

impl Embedder for OllamaEmbedder {
    fn id(&self) -> &str {
        OLLAMA_NOMIC
    }

    fn remote_host(&self) -> Option<String> {
        super::remote_host_of(&self.base_url)
    }

    fn dim(&self) -> usize {
        NOMIC_DIM
    }

    fn max_tokens(&self) -> usize {
        NOMIC_MAX_TOKENS
    }

    /// No `search_document:` prefix: v0.6 stored un-prefixed vectors.
    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(BATCH_SIZE) {
            out.extend(self.embed_batch(batch)?);
        }
        Ok(out)
    }

    /// No `search_query:` prefix, matching how v0.6 embedded queries.
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(self.embed_batch(&[text])?.remove(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    /// One recorded request to the fake Ollama.
    #[derive(Clone, Debug)]
    struct Seen {
        path: String,
        body: serde_json::Value,
    }

    /// A tiny loopback HTTP server standing in for Ollama. `handler(path, body)` returns
    /// (status, json body). One request per connection (`Connection: close`).
    fn fake_ollama(
        handler: impl Fn(&str, &serde_json::Value) -> (u16, String) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<Seen>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let (path, body) = read_request(&stream);
                seen2.lock().unwrap().push(Seen {
                    path: path.clone(),
                    body: body.clone(),
                });
                let (status, resp) = handler(&path, &body);
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                    resp.len()
                );
            }
        });
        (url, seen)
    }

    fn read_request(stream: &TcpStream) -> (String, serde_json::Value) {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            reader.read_line(&mut h).unwrap();
            if h == "\r\n" || h.is_empty() {
                break;
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body).unwrap();
        (
            path,
            serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
        )
    }

    /// A deterministic, deliberately un-normalized fake embedding.
    fn fake_vector(text: &str, dim: usize) -> Vec<f32> {
        let seed = super::super::hash::fnv1a64(text.as_bytes());
        (0..dim)
            .map(|i| (((seed >> (i % 64)) & 0xff) as f32 - 127.5) * 0.3)
            .collect()
    }

    fn ok_handler(
        dim: usize,
    ) -> impl Fn(&str, &serde_json::Value) -> (u16, String) + Send + 'static {
        move |path, body| match path {
            "/api/show" => (200, "{}".to_string()),
            "/api/embed" => {
                let inputs: Vec<String> = body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                let embs: Vec<Vec<f32>> = inputs.iter().map(|t| fake_vector(t, dim)).collect();
                (
                    200,
                    serde_json::json!({ "model": "nomic-embed-text", "embeddings": embs })
                        .to_string(),
                )
            }
            _ => (404, r#"{"error":"no such endpoint"}"#.to_string()),
        }
    }

    #[test]
    fn a_remote_ollama_embedder_says_where_texts_go() {
        let (url, _seen) = fake_ollama(ok_handler(768));
        let e = OllamaEmbedder::connect(&url).unwrap();
        assert_eq!(e.remote_host(), None, "127.0.0.1 is this machine");
        assert_eq!(super::super::remote_host_of("http://homelab:11434"), Some("homelab".into()));
        assert_eq!(super::super::remote_host_of("http://192.168.1.5:11434"), Some("192.168.1.5".into()));
        assert_eq!(super::super::remote_host_of("http://localhost:11434"), None);
    }

    #[test]
    fn closed_port_is_unavailable_with_actionable_hint() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        }; // listener dropped: nothing listens on `port` now
        let err = OllamaEmbedder::connect(&format!("http://127.0.0.1:{port}"))
            .err()
            .expect("connecting to a closed port must fail");
        match &err {
            EmbedError::Unavailable { id, reason } => {
                assert_eq!(id, "ollama:nomic-embed-text");
                assert!(reason.contains("ollama serve"), "{reason}");
                assert!(reason.contains("OLLAMA_URL"), "{reason}");
                assert!(reason.contains(&port.to_string()), "{reason}");
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn missing_model_is_unavailable_with_pull_hint() {
        let (url, _seen) = fake_ollama(|_, _| {
            (
                404,
                r#"{"error":"model \"nomic-embed-text\" not found, try pulling it first"}"#.into(),
            )
        });
        match OllamaEmbedder::connect(&url).err().expect("must fail") {
            EmbedError::Unavailable { reason, .. } => {
                assert!(reason.contains("ollama pull nomic-embed-text"), "{reason}");
                assert!(reason.contains("not found"), "{reason}");
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn batches_preserve_order_normalize_and_send_no_prefixes() {
        let (url, seen) = fake_ollama(ok_handler(NOMIC_DIM));
        let e = OllamaEmbedder::connect(&format!("{url}/")).unwrap();
        assert_eq!(e.base_url(), url, "trailing slash is trimmed");
        assert_eq!(
            (e.id(), e.dim(), e.max_tokens()),
            ("ollama:nomic-embed-text", 768, 2048)
        );

        let texts: Vec<String> = (0..40).map(|i| format!("passage number {i}")).collect();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        let out = e.embed_documents(&refs).unwrap();
        assert_eq!(out.len(), 40);
        for (t, v) in texts.iter().zip(&out) {
            let expected = super::super::l2_normalized(fake_vector(t, NOMIC_DIM)).unwrap();
            assert_eq!(
                v, &expected,
                "vector for {t:?} out of order or not normalized"
            );
            let n: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((n - 1.0).abs() < 1e-5);
        }
        let q = e.embed_query("where is the staging server").unwrap();
        assert_eq!(
            q,
            super::super::l2_normalized(fake_vector("where is the staging server", NOMIC_DIM))
                .unwrap()
        );

        let seen = seen.lock().unwrap();
        let embeds: Vec<&Seen> = seen.iter().filter(|s| s.path == "/api/embed").collect();
        let sizes: Vec<usize> = embeds
            .iter()
            .map(|s| s.body["input"].as_array().unwrap().len())
            .collect();
        assert_eq!(
            sizes,
            vec![16, 16, 8, 1],
            "40 documents in batches of 16, then the query"
        );
        for s in &embeds {
            assert_eq!(s.body["model"], "nomic-embed-text");
            for input in s.body["input"].as_array().unwrap() {
                let input = input.as_str().unwrap();
                assert!(
                    !input.starts_with("search_document:") && !input.starts_with("search_query:"),
                    "v0.6 used no prefixes, got {input:?}"
                );
            }
        }
        assert_eq!(embeds[3].body["input"][0], "where is the staging server");
    }

    #[test]
    fn wrong_dimension_is_an_error() {
        let (url, _seen) = fake_ollama(ok_handler(512));
        let e = OllamaEmbedder::connect(&url).unwrap();
        match e
            .embed_query("x")
            .expect_err("512-dim response must be rejected")
        {
            EmbedError::Failed(m) => assert!(m.contains("512"), "{m}"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn server_error_is_failed_not_unavailable() {
        let (url, _seen) = fake_ollama(|path, _| match path {
            "/api/show" => (200, "{}".into()),
            _ => (500, r#"{"error":"boom"}"#.into()),
        });
        let e = OllamaEmbedder::connect(&url).unwrap();
        match e.embed_documents(&["x"]).expect_err("HTTP 500 must fail") {
            EmbedError::Failed(m) => assert!(m.contains("500") && m.contains("boom"), "{m}"),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn empty_input_makes_no_request() {
        let (url, seen) = fake_ollama(ok_handler(NOMIC_DIM));
        let e = OllamaEmbedder::connect(&url).unwrap();
        assert!(e.embed_documents(&[]).unwrap().is_empty());
        assert!(seen.lock().unwrap().iter().all(|s| s.path != "/api/embed"));
    }

    #[test]
    fn base_url_precedence_env_then_config_then_default() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            resolve_base_url(s("http://env:1/"), s("http://cfg:2")),
            "http://env:1"
        );
        assert_eq!(resolve_base_url(s("  "), s("http://cfg:2")), "http://cfg:2");
        assert_eq!(resolve_base_url(None, s("http://cfg:2/")), "http://cfg:2");
        assert_eq!(resolve_base_url(None, s("")), DEFAULT_OLLAMA_URL);
        assert_eq!(resolve_base_url(None, None), DEFAULT_OLLAMA_URL);
    }

    #[test]
    fn default_base_url_reads_config_in_data_dir() {
        if std::env::var_os("OLLAMA_URL").is_some() {
            return; // the env var wins by design; nothing to check about the config here
        }
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        assert_eq!(default_base_url(), DEFAULT_OLLAMA_URL);
        std::fs::write(
            crate::paths::config_path(),
            "[chat]\nollama_url = \"http://gpu-box:11434/\"\n",
        )
        .unwrap();
        assert_eq!(default_base_url(), "http://gpu-box:11434");
    }

    /// Manual check against a real Ollama: the v0.6 request (`/api/embeddings`, one prompt,
    /// no prefix) and this embedder produce the same direction.
    #[test]
    #[ignore = "needs network: a running Ollama with nomic-embed-text"]
    fn matches_v06_api_embeddings_vectors() {
        let e = OllamaEmbedder::connect_default().expect("Ollama with nomic-embed-text");
        let texts = [
            "Project Kestrel moved its staging server to Oslo in March.",
            "hello",
            "Port 9443 is used by the admin console; the old port 8443 is deprecated.",
        ];
        let ours = e.embed_documents(&texts).unwrap();
        let client = reqwest::blocking::Client::new();
        let mut worst = 0.0f32;
        for (t, v) in texts.iter().zip(&ours) {
            let old: serde_json::Value = client
                .post(format!("{}/api/embeddings", e.base_url()))
                .json(&serde_json::json!({ "model": "nomic-embed-text", "prompt": t }))
                .send()
                .unwrap()
                .json()
                .unwrap();
            let old: Vec<f32> = old["embedding"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap() as f32)
                .collect();
            let raw_norm = old.iter().map(|x| x * x).sum::<f32>().sqrt();
            let old = super::super::l2_normalized(old).unwrap();
            let diff = old
                .iter()
                .zip(v)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            eprintln!("{t:?}: |v0.6 raw|={raw_norm:.3} max|diff|={diff:.2e}");
            worst = worst.max(diff);
        }
        assert!(worst < 1e-5, "max element difference {worst}");
        let q = e.embed_query(texts[0]).unwrap();
        assert_eq!(
            q, ours[0],
            "query and document paths embed identically (no prefixes)"
        );
    }
}
