//! `sage mcp`: SAGE's memory as a [Model Context Protocol](https://modelcontextprotocol.io)
//! server over stdio, so AI tools (Claude Code, Claude Desktop, Cursor, ...) can use it as the
//! user's private long-term memory. SAGE runs no LLM here: the client's model does the
//! reasoning (docs/v0.7-learning-design.md, "LLM-agnostic by design"; user guide: docs/mcp.md).
//!
//! # Tools
//! `search`, `recall` (extractive answer or abstention), `remember`, `learn` (only inside
//! `[mcp] learn_roots`), `sources`, `status`, `forget` (only with `[mcp] allow_forget = true`).
//! All of them go through [`crate::app::Sage`]; see [`tools`].
//!
//! # Protocol
//! JSON-RPC 2.0, one message per line on stdin/stdout. Implemented here rather than with the
//! `rmcp` SDK: SAGE needs only the lifecycle (`initialize` with version negotiation,
//! `notifications/initialized`, `ping`), `tools/list`, `tools/call` and
//! `notifications/cancelled`, which is a few hundred lines on `serde_json`; `rmcp` would add an
//! async runtime layer, schemars and proc-macros to a blocking app facade, and its 0.x API
//! still changes between releases. Versions [`PROTOCOL_VERSIONS`] are spoken; JSON-RPC batches
//! (2025-03-26) are accepted. MCP 2026-07-28 (no handshake, a version in every request's
//! `_meta`) is not: clients that speak both eras probe with `server/discover`, get
//! method-not-found and fall back to `initialize` (eval/mcp/CLIENTS.md).
//!
//! The harness in eval/mcp drives this server with the official SDK clients and checks what
//! Claude Code, Claude Desktop and Cursor document about MCP servers.
//!
//! # Threads
//! The calling thread reads stdin and answers `initialize`, `ping`, `tools/list` and protocol
//! errors itself, so the protocol never waits on SAGE. One worker thread owns the [`Sage`]
//! (store and embedder loaded once, at startup) and runs `tools/call`s in arrival order;
//! before each call it re-reads the store if another process changed `knowledge.bin`. Writes
//! use the app's locked write path. A request cancelled before or while it runs gets no
//! response.
//!
//! # Stdout
//! Only protocol messages go to stdout, one per line, with U+2028/U+2029/U+0085 escaped
//! (`protocol::encode`). On Unix, [`serve_stdio`] keeps a private duplicate of
//! stdout for them and points file descriptor 1 at stderr, so a stray `println!` anywhere in
//! the process can't corrupt the stream. Logs and notices go to stderr.

mod protocol;
mod roots;
mod tools;

pub use protocol::{LATEST_PROTOCOL_VERSION, PROTOCOL_VERSIONS};

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Instant;

use serde_json::{json, Map, Value};

use crate::app::Sage;
use crate::config::{LlmConfig, McpConfig, SageConfig};
use protocol::{
    classify, encode, error, method_not_found, negotiate, not_initialized, params_object, response, Incoming,
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHODS, METHOD_NOT_FOUND, PARSE_ERROR, SERVER_NOT_INITIALIZED,
};

/// A line on stderr (the server's log; MCP clients usually keep it in a log file).
pub(super) fn log(msg: &str) {
    eprintln!("sage mcp: {msg}");
}

/// Serve the data directory `home` on this process's stdin and stdout until stdin closes.
pub fn serve_stdio(home: PathBuf) -> io::Result<()> {
    let out = protocol_output()?;
    serve(home, io::stdin().lock(), out)
}

/// Stdout for protocol messages only: a duplicate of file descriptor 1, which itself is
/// pointed at stderr so nothing else in the process can write to the protocol stream.
#[cfg(unix)]
fn protocol_output() -> io::Result<Box<dyn Write + Send>> {
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::raw::c_int;
    unsafe extern "C" {
        fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    }
    io::stdout().flush()?;
    let proto = io::stdout().as_fd().try_clone_to_owned()?;
    // SAFETY: dup2 only operates on two file descriptors this process has open (2 and 1); no
    // memory is involved. Rust's `Stdout` keeps writing to fd 1, which is now stderr.
    if unsafe { dup2(io::stderr().as_raw_fd(), io::stdout().as_raw_fd()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Box::new(std::fs::File::from(proto)))
}

#[cfg(not(unix))]
fn protocol_output() -> io::Result<Box<dyn Write + Send>> {
    Ok(Box::new(io::stdout()))
}

/// Serve the data directory `home`: read newline-delimited JSON-RPC from `input`, write
/// responses to `output`, until `input` ends. Returns once in-flight work has finished.
pub fn serve<R: BufRead, W: Write + Send + 'static>(home: PathBuf, mut input: R, output: W) -> io::Result<()> {
    let sage = Sage::open_at(&home).map_err(io::Error::other)?;
    let cfg = sage.config().mcp.clone();
    // No LLM over MCP: `recall` is extractive and `status` never probes an LLM server.
    let config = SageConfig { llm: LlmConfig::none(), ..sage.config().clone() };
    let sage = sage.with_config(config).with_notice_sink(log);
    log_startup(&home, &cfg);

    let shared = Arc::new(Shared {
        out: Mutex::new(Box::new(output)),
        inflight: Mutex::new(HashMap::new()),
        closing: AtomicBool::new(false),
        client: Mutex::new(None),
    });
    let (tx, rx) = mpsc::channel::<Job>();
    let worker = {
        let shared = Arc::clone(&shared);
        let cfg = cfg.clone();
        // The same stack as the CLI's main thread (8 MiB), not the 2 MiB default: ingest and
        // PDF parsing do the same work here.
        thread::Builder::new()
            .name("sage-mcp-worker".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || run_worker(sage, cfg, rx, shared))?
    };
    let mut server = Server { shared: Arc::clone(&shared), jobs: Some(tx), cfg, initialized: false };
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match input.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => server.line(&buf),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                log(&format!("can't read stdin: {e}"));
                break;
            }
        }
        if shared.closing.load(Ordering::SeqCst) {
            log("stdout is closed");
            break;
        }
    }
    // Answer what was already asked (a client may close stdin and still read the replies);
    // once stdout is gone, queued calls are skipped. Then exit.
    drop(server);
    if worker.join().is_err() {
        log("the worker thread panicked");
    }
    log("client disconnected; exiting");
    Ok(())
}

fn log_startup(home: &std::path::Path, cfg: &McpConfig) {
    log(&format!(
        "serving {} over stdio (MCP {}); SAGE runs no LLM here",
        home.display(),
        PROTOCOL_VERSIONS.join(", ")
    ));
    let resolved = roots::resolve(&cfg.learn_roots);
    for r in &resolved {
        if let Err(e) = &r.resolved {
            log(&format!("warning: [mcp] learn_roots entry '{}' is ignored: {e}", r.configured));
        }
    }
    let usable = roots::usable(&resolved);
    log(&format!(
        "learn tool: {}; forget tool: {}",
        if usable.is_empty() {
            "disabled (no usable [mcp] learn_roots)".to_string()
        } else {
            format!("allowed in {}", usable.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))
        },
        if cfg.allow_forget { "enabled" } else { "disabled ([mcp] allow_forget = false)" }
    ));
}

// ── Output ───────────────────────────────────────────────────────────────────────────────────

struct Shared {
    out: Mutex<Box<dyn Write + Send>>,
    /// `tools/call` requests queued or running (key: the id's JSON text) → cancelled?
    inflight: Mutex<HashMap<String, bool>>,
    /// Stdout is broken (the client is gone): skip queued work.
    closing: AtomicBool,
    /// `clientInfo.name` from initialize: notes the client stores are labelled with it.
    client: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    /// Write one message as one line ([`protocol::encode`]).
    fn send(&self, msg: &Value) {
        let mut line = encode(msg);
        line.push('\n');
        let mut out = lock(&self.out);
        if out.write_all(line.as_bytes()).and_then(|_| out.flush()).is_err() {
            self.closing.store(true, Ordering::SeqCst);
        }
    }

    fn is_cancelled(&self, key: &str) -> bool {
        lock(&self.inflight).get(key).copied().unwrap_or(false)
    }
}

/// Where a message's response goes: straight out, or into the array answering its batch.
#[derive(Clone)]
enum Reply {
    Direct,
    Batch(Arc<Mutex<Batch>>),
}

struct Batch {
    /// Members that haven't reported yet (each reports once, with or without a response).
    pending: usize,
    responses: Vec<Value>,
}

impl Reply {
    /// Report this message's outcome: `None` for messages that get no response.
    fn send(&self, shared: &Shared, msg: Option<Value>) {
        match self {
            Reply::Direct => {
                if let Some(m) = msg {
                    shared.send(&m);
                }
            }
            Reply::Batch(b) => {
                let done = {
                    let mut b = lock(b);
                    b.responses.extend(msg);
                    b.pending -= 1;
                    (b.pending == 0).then(|| std::mem::take(&mut b.responses))
                };
                // A batch of only notifications gets no response at all.
                if let Some(all) = done.filter(|a| !a.is_empty()) {
                    shared.send(&Value::Array(all));
                }
            }
        }
    }
}

// ── Reader: lifecycle, tools/list, dispatch ──────────────────────────────────────────────────

struct Job {
    id: Value,
    key: String,
    tool: String,
    args: Map<String, Value>,
    reply: Reply,
}

struct Server {
    shared: Arc<Shared>,
    jobs: Option<mpsc::Sender<Job>>,
    cfg: McpConfig,
    initialized: bool,
}

impl Server {
    fn line(&mut self, raw: &[u8]) {
        let Ok(text) = std::str::from_utf8(raw) else {
            self.shared.send(&error(&Value::Null, PARSE_ERROR, "Parse error: the line is not valid UTF-8"));
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(text) {
            Err(e) => self.shared.send(&error(&Value::Null, PARSE_ERROR, format!("Parse error: {e}"))),
            Ok(Value::Array(items)) if items.is_empty() => {
                self.shared.send(&error(&Value::Null, INVALID_REQUEST, "Invalid request: empty batch"))
            }
            Ok(Value::Array(items)) => {
                let batch = Reply::Batch(Arc::new(Mutex::new(Batch { pending: items.len(), responses: Vec::new() })));
                for m in items {
                    self.handle(m, batch.clone());
                }
            }
            Ok(msg) => self.handle(msg, Reply::Direct),
        }
    }

    fn handle(&mut self, msg: Value, reply: Reply) {
        let out = match classify(msg) {
            Incoming::Invalid { id, message } => {
                Some(error(&id, INVALID_REQUEST, format!("Invalid request: {message}")))
            }
            Incoming::Response => None,
            Incoming::Notification { method, params } => {
                self.notification(&method, params);
                None
            }
            Incoming::Request { id, method, params } => match self.request(id, &method, params, &reply) {
                Some(r) => Some(r),
                None => return, // queued: the worker replies
            },
        };
        reply.send(&self.shared, out);
    }

    /// Only cancellation needs action: `notifications/initialized` doesn't, and unknown
    /// notifications are ignored.
    fn notification(&mut self, method: &str, params: Option<Value>) {
        if method != "notifications/cancelled" {
            return;
        }
        let Some(key) = params.as_ref().and_then(|p| p.get("requestId")).map(Value::to_string) else { return };
        if let Some(cancelled) = lock(&self.shared.inflight).get_mut(&key) {
            *cancelled = true;
        }
    }

    /// The response, or `None` when the request was queued for the worker.
    ///
    /// An unknown method is [`METHOD_NOT_FOUND`] whether or not the session is initialized: a
    /// client of MCP 2026-07-28 and later probes with `server/discover` before anything else,
    /// and any error but -32022 tells it to fall back to `initialize`.
    fn request(&mut self, id: Value, method: &str, params: Option<Value>, reply: &Reply) -> Option<Value> {
        Some(match method {
            "initialize" => self.initialize(&id, params),
            "ping" => response(&id, json!({})),
            _ if !METHODS.contains(&method) => error(&id, METHOD_NOT_FOUND, method_not_found(method)),
            _ if !self.initialized => error(&id, SERVER_NOT_INITIALIZED, not_initialized(method, params.as_ref())),
            "tools/list" => match params_object(params) {
                Err(e) => error(&id, INVALID_PARAMS, format!("Invalid params: {e}")),
                Ok(p) if p.get("cursor").is_some_and(|c| !c.is_null()) => {
                    error(&id, INVALID_PARAMS, "Invalid params: unknown cursor (tools/list has a single page)")
                }
                Ok(_) => response(&id, json!({ "tools": tools::definitions(&self.cfg) })),
            },
            "tools/call" => return self.call(id, params, reply),
            _ => error(&id, METHOD_NOT_FOUND, method_not_found(method)),
        })
    }

    fn initialize(&mut self, id: &Value, params: Option<Value>) -> Value {
        if self.initialized {
            return error(id, INVALID_REQUEST, "Invalid request: the session is already initialized");
        }
        let p = match params_object(params) {
            Ok(p) => p,
            Err(e) => return error(id, INVALID_PARAMS, format!("Invalid params: {e}")),
        };
        let Some(requested) = p.get("protocolVersion").and_then(Value::as_str) else {
            return error(id, INVALID_PARAMS, "Invalid params: initialize needs params.protocolVersion (a string)");
        };
        let version = negotiate(requested);
        self.initialized = true;
        let client = &p["clientInfo"];
        *lock(&self.shared.client) = client["name"].as_str().map(str::to_string);
        log(&format!(
            "client {} {} asked for protocol {requested}; using {version}",
            client["name"].as_str().unwrap_or("(unnamed)"),
            client["version"].as_str().unwrap_or("")
        ));
        response(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "sage", "title": "SAGE", "version": env!("CARGO_PKG_VERSION") },
                "instructions": tools::SERVER_INSTRUCTIONS,
            }),
        )
    }

    fn call(&mut self, id: Value, params: Option<Value>, reply: &Reply) -> Option<Value> {
        let p = match params_object(params) {
            Ok(p) => p,
            Err(e) => return Some(error(&id, INVALID_PARAMS, format!("Invalid params: {e}"))),
        };
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            return Some(error(&id, INVALID_PARAMS, "Invalid params: tools/call needs params.name (the tool's name)"));
        };
        if !tools::is_tool(name) {
            return Some(error(
                &id,
                INVALID_PARAMS,
                format!("Unknown tool: {name} (available: {})", tools::TOOL_NAMES.join(", ")),
            ));
        }
        let args = match p.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Some(error(&id, INVALID_PARAMS, "Invalid params: params.arguments must be an object")),
        };
        let key = id.to_string();
        lock(&self.shared.inflight).insert(key.clone(), false);
        let job = Job { id: id.clone(), key: key.clone(), tool: name.to_string(), args, reply: reply.clone() };
        match self.jobs.as_ref().map(|tx| tx.send(job)) {
            Some(Ok(())) => None,
            _ => {
                lock(&self.shared.inflight).remove(&key);
                Some(error(&id, INTERNAL_ERROR, "Internal error: SAGE's worker has stopped; restart the server"))
            }
        }
    }
}

// ── Worker: tools/call ───────────────────────────────────────────────────────────────────────

fn run_worker(sage: Sage, cfg: McpConfig, jobs: mpsc::Receiver<Job>, shared: Arc<Shared>) {
    let mut tools = tools::Tools::new(sage, cfg);
    let start = Instant::now();
    match panic::catch_unwind(AssertUnwindSafe(|| tools.preload())) {
        Ok(Ok(())) => log(&format!("knowledge store and embedder ready in {} ms", start.elapsed().as_millis())),
        Ok(Err(e)) => log(&format!("warning: {e}")),
        Err(_) => tools.recover(),
    }
    for job in jobs {
        let cancelled = || shared.is_cancelled(&job.key);
        let result = if shared.closing.load(Ordering::SeqCst) || cancelled() {
            None
        } else {
            let t = Instant::now();
            tools.set_client(lock(&shared.client).clone());
            let r = panic::catch_unwind(AssertUnwindSafe(|| tools.call(&job.tool, &job.args, &cancelled)));
            let r = r.unwrap_or_else(|_| {
                tools.recover();
                tools::tool_error(
                    "Internal error: SAGE failed while running this tool (details in its log). Try again.",
                )
            });
            log(&format!(
                "{} {} in {} ms",
                job.tool,
                if r["isError"] == true { "failed" } else { "ok" },
                t.elapsed().as_millis()
            ));
            Some(r)
        };
        let was_cancelled = lock(&shared.inflight).remove(&job.key).unwrap_or(false);
        let msg = result.filter(|_| !was_cancelled).map(|r| response(&job.id, r));
        job.reply.send(&shared, msg);
    }
}
