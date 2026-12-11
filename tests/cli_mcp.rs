//! End-to-end tests of `sage mcp`: the real `sage` binary speaking MCP (JSON-RPC 2.0, one message
//! per line) on stdin/stdout, driven the way an MCP client drives it. Each test uses a throwaway
//! data dir (`HOME` = `SAGE_HOME` = a temp dir, with `.sage -> .`), a `hash:v1` store (no model
//! downloads), `[llm] provider = "none"` and Ollama pointed at a closed local port.
//!
//! Every session ends by checking that stdout held nothing but JSON-RPC responses.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How long to wait for one message before failing the test (generous: debug builds, busy CI).
const TIMEOUT: Duration = Duration::from_secs(60);

const HERON: &str = "heron-deploy-guide.md";
const MEMO: &str = "lab-move-memo.txt";
const CHOIR: &str = "quarry-hill-choir.html";
const OVEN: &str = "oven-care-guide.pdf";

struct Sandbox {
    _dir: tempfile::TempDir,
    /// The temp dir, canonical (sources are canonical paths; on macOS /var is a symlink).
    home: PathBuf,
}

impl Sandbox {
    /// Fixture documents in `docs/`, an empty `notes/`, and a config with `mcp` as its `[mcp]`
    /// section body.
    fn new(mcp: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v07-mcp-").tempdir().unwrap();
        let home = std::fs::canonicalize(dir.path()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&home, home.join(".sage")).unwrap();
        let sb = Sandbox { _dir: dir, home };
        sb.set_mcp_config(mcp);
        let docs = sb.home().join("docs");
        std::fs::create_dir(&docs).unwrap();
        std::fs::create_dir(sb.home().join("notes")).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingest");
        for f in [HERON, MEMO, CHOIR, OVEN] {
            std::fs::copy(fixtures.join(f), docs.join(f)).unwrap();
        }
        sb
    }

    /// A sandbox whose store holds the Heron guide, the lab memo and the oven PDF (`hash:v1`).
    fn learned(mcp: &str) -> Self {
        let sb = Sandbox::new(mcp);
        let docs: Vec<String> = [HERON, MEMO, OVEN].iter().map(|f| sb.doc(f)).collect();
        let mut args = vec!["learn", "--embedder", "hash:v1", "--json"];
        args.extend(docs.iter().map(String::as_str));
        let r = sb.cli_json(&args);
        assert_eq!(r["added"], 3, "{r:#}");
        sb
    }

    fn set_mcp_config(&self, mcp: &str) {
        std::fs::write(self.home().join("config.toml"), format!("[llm]\nprovider = \"none\"\n\n[mcp]\n{mcp}\n"))
            .unwrap();
    }

    fn home(&self) -> &Path {
        &self.home
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.home().join(rel)
    }

    fn doc(&self, name: &str) -> String {
        self.path("docs").join(name).to_string_lossy().into_owned()
    }

    fn write(&self, rel: &str, text: &str) -> String {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sage-cli"));
        for (k, _) in std::env::vars() {
            if k.starts_with("SAGE_") {
                cmd.env_remove(k);
            }
        }
        let h = self.home();
        cmd.args(args)
            .current_dir(h)
            .env("HOME", h)
            .env("SAGE_HOME", h)
            .env("XDG_CONFIG_HOME", h.join(".config"))
            .env("XDG_DATA_HOME", h.join(".local/share"))
            .env("XDG_CACHE_HOME", h.join(".cache"))
            .env("HF_HOME", h.join(".cache/huggingface"))
            .env("OLLAMA_HOST", "http://127.0.0.1:9")
            .env("OLLAMA_URL", "http://127.0.0.1:9")
            .env("NO_COLOR", "1");
        cmd
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.cmd(args).output().expect("run sage")
    }

    fn cli_json(&self, args: &[&str]) -> Value {
        let out = self.cli(args);
        assert!(
            out.status.success(),
            "sage {args:?} failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("sage {args:?}: not JSON ({e})"))
    }

    fn mcp(&self) -> Mcp {
        Mcp::start(self)
    }
}

/// One `sage mcp` process and the client side of its session.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    /// Every line the server wrote to stdout, for the final check.
    stdout: Vec<String>,
    stderr: Arc<Mutex<String>>,
    /// Responses read while waiting for another id.
    pending: HashMap<String, Value>,
    next_id: i64,
}

impl Mcp {
    fn start(sb: &Sandbox) -> Self {
        let mut child = sb
            .cmd(&["mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start sage mcp");
        let (tx, lines) = mpsc::channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let mut err = child.stderr.take().unwrap();
        let sink = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        let stdin = child.stdin.take();
        Mcp { child, stdin, lines, stdout: Vec::new(), stderr, pending: HashMap::new(), next_id: 1 }
    }

    fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    fn send(&mut self, msg: Value) {
        self.send_raw(&msg.to_string());
    }

    /// The next message on stdout.
    fn recv(&mut self) -> Value {
        match self.recv_within(TIMEOUT) {
            Some(v) => v,
            None => {
                std::thread::sleep(Duration::from_millis(200)); // let the stderr reader catch up
                let status = self.child.try_wait();
                panic!("no message from sage mcp within {TIMEOUT:?} (process: {status:?})\nstderr:\n{}", self.stderr())
            }
        }
    }

    fn recv_within(&mut self, d: Duration) -> Option<Value> {
        let line = self.lines.recv_timeout(d).ok()?;
        self.stdout.push(line.clone());
        Some(serde_json::from_str(&line).unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}")))
    }

    /// The response to request `id` (other responses are kept for later).
    fn response(&mut self, id: &Value) -> Value {
        if let Some(v) = self.pending.remove(&id.to_string()) {
            return v;
        }
        loop {
            let m = self.recv();
            if m["id"] == *id {
                return m;
            }
            self.pending.insert(m["id"].to_string(), m);
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = json!(self.next_id);
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        self.response(&id)
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn initialize(&mut self) -> Value {
        let r = self.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "cli_mcp-test", "version": "1" } }),
        );
        assert!(r.get("result").is_some(), "{r:#}");
        self.notify("notifications/initialized", json!({}));
        r["result"].clone()
    }

    /// `tools/call` → the result object (`content`, `isError`).
    fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({ "name": tool, "arguments": args }));
        assert!(r.get("error").is_none(), "{tool}: protocol error {r:#}");
        let result = r["result"].clone();
        assert_eq!(result["content"][0]["type"], "text", "{result:#}");
        assert!(result["isError"].is_boolean(), "{result:#}");
        result
    }

    /// A successful call's JSON payload.
    fn ok(&mut self, tool: &str, args: Value) -> Value {
        let r = self.call(tool, args.clone());
        assert_eq!(r["isError"], false, "{tool} {args}: {r:#}\nstderr:\n{}", self.stderr());
        let text = r["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap_or_else(|e| panic!("{tool}: result text is not JSON ({e}): {text}"))
    }

    /// A failed call's message (a tool execution error, `isError: true`).
    fn fails(&mut self, tool: &str, args: Value) -> String {
        let r = self.call(tool, args.clone());
        assert_eq!(r["isError"], true, "{tool} {args} should fail: {r:#}");
        r["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// Close stdin, wait for a clean exit, and check that stdout held only JSON-RPC responses.
    fn finish(mut self) -> String {
        drop(self.stdin.take());
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < deadline, "sage mcp didn't exit after stdin closed\nstderr:\n{}", self.stderr());
            std::thread::sleep(Duration::from_millis(20));
        };
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            self.stdout.push(line);
        }
        assert!(status.success(), "sage mcp exited with {status}\nstderr:\n{}", self.stderr());
        assert!(!self.stdout.is_empty());
        for line in &self.stdout {
            assert_jsonrpc_response_line(line);
        }
        self.stderr()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A stdout line is one JSON-RPC 2.0 response (or a batch of them): `jsonrpc`, an `id`, and
/// exactly one of `result` / `error` (with an integer `code` and a `message`).
fn assert_jsonrpc_response_line(line: &str) {
    // Unicode line breaks are escaped, so clients that split lines on them stay in sync.
    assert!(!line.contains(['\u{85}', '\u{2028}', '\u{2029}']), "raw Unicode line break on stdout: {line}");
    let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
    let msgs = match &v {
        Value::Array(a) => {
            assert!(!a.is_empty(), "empty batch response: {line}");
            a.clone()
        }
        _ => vec![v.clone()],
    };
    for m in msgs {
        let o = m.as_object().unwrap_or_else(|| panic!("not an object: {line}"));
        assert_eq!(o.get("jsonrpc"), Some(&json!("2.0")), "{line}");
        assert!(o.contains_key("id"), "{line}");
        assert_eq!(o.contains_key("result") as u8 + o.contains_key("error") as u8, 1, "{line}");
        if let Some(e) = o.get("error") {
            assert!(e["code"].is_i64() && e["message"].is_string(), "{line}");
        }
        let keys: Vec<&str> = o.keys().map(String::as_str).collect();
        assert!(keys.iter().all(|k| ["jsonrpc", "id", "result", "error"].contains(k)), "{line}");
    }
}

fn error_code(r: &Value) -> i64 {
    r["error"]["code"].as_i64().unwrap_or_else(|| panic!("expected an error response: {r:#}"))
}

fn hits(v: &Value) -> &Vec<Value> {
    v["hits"].as_array().unwrap()
}

fn sources(v: &Value) -> Vec<String> {
    v["sources"].as_array().unwrap().iter().map(|s| s["source"].as_str().unwrap().to_string()).collect()
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

// ── Tests ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn lifecycle_tools_list_and_protocol_errors() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();

    // Before initialize: only ping (and initialize) are served.
    assert_eq!(error_code(&s.request("tools/list", json!({}))), -32002);
    assert_eq!(s.request("ping", json!({}))["result"], json!({}));

    let init = s.initialize();
    assert_eq!(init["protocolVersion"], "2025-06-18", "the client's version is kept when supported");
    assert_eq!(init["capabilities"]["tools"], json!({ "listChanged": false }));
    assert_eq!(init["serverInfo"]["name"], "sage");
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(init["instructions"].as_str().unwrap().contains("cite"), "{init:#}");
    let again =
        s.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {} }));
    assert_eq!(error_code(&again), -32600);

    // The initialized notification got no response: the next message answers this ping.
    s.send(json!({ "jsonrpc": "2.0", "id": "p1", "method": "ping" }));
    let m = s.recv();
    assert_eq!((m["id"].clone(), m["result"].clone()), (json!("p1"), json!({})), "{m:#}");

    let tools = s.request("tools/list", json!({}))["result"]["tools"].clone();
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["search", "recall", "remember", "learn", "sources", "status", "forget"]);
    for t in tools.as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object", "{t:#}");
        assert!(t["description"].as_str().unwrap().len() > 80, "{t:#}");
    }
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
    assert!(tools[0]["description"].as_str().unwrap().contains("\"none\""), "search explains confidence none");
    assert_eq!(tools[1]["inputSchema"]["required"], json!(["question"]));
    assert_eq!(tools[2]["inputSchema"]["required"], json!(["text"]));
    assert_eq!(tools[3]["inputSchema"]["properties"]["paths"]["type"], "array");
    assert!(tools[3]["description"].as_str().unwrap().contains("DISABLED"), "no learn_roots configured");
    assert!(tools[6]["description"].as_str().unwrap().contains("DISABLED"), "forget is off by default");
    assert_eq!(tools[6]["annotations"]["destructiveHint"], true);
    assert_eq!(error_code(&s.request("tools/list", json!({ "cursor": "2" }))), -32602);

    // JSON-RPC errors.
    assert_eq!(error_code(&s.request("resources/list", json!({}))), -32601);
    s.send_raw("this is not json");
    let m = s.recv();
    assert_eq!((error_code(&m), m["id"].clone()), (-32700, Value::Null), "{m:#}");
    s.send(json!({ "id": 77, "method": "ping" }));
    let m = s.recv();
    assert_eq!((error_code(&m), m["id"].clone()), (-32600, json!(77)), "missing jsonrpc: {m:#}");
    s.send(json!({ "jsonrpc": "2.0", "id": null, "method": "ping" }));
    assert_eq!(error_code(&s.recv()), -32600, "null ids are not allowed in MCP");
    s.send_raw("[]");
    assert_eq!(error_code(&s.recv()), -32600, "empty batch");

    // A batch gets one array with a response per request (none for the notification).
    s.send(json!([
        { "jsonrpc": "2.0", "id": "b1", "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/progress", "params": {} },
        { "jsonrpc": "2.0", "id": "b2", "method": "tools/call", "params": { "name": "status", "arguments": {} } }
    ]));
    let batch = s.recv();
    let ids: Vec<Value> = batch.as_array().expect("a batch response").iter().map(|m| m["id"].clone()).collect();
    assert_eq!(ids.len(), 2, "{batch:#}");
    assert!(ids.contains(&json!("b1")) && ids.contains(&json!("b2")), "{batch:#}");

    let log = s.finish();
    assert!(log.contains("sage mcp: serving"), "logs go to stderr: {log}");

    // A version this server doesn't know: it offers its newest.
    let mut s = sb.mcp();
    let r = s.request("initialize", json!({ "protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": {} }));
    assert_eq!(r["result"]["protocolVersion"], sage::mcp::LATEST_PROTOCOL_VERSION);
    assert!(sage::mcp::PROTOCOL_VERSIONS.contains(&"2024-11-05"));
    let r = s.request("initialize", json!({ "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {} }));
    assert_eq!(error_code(&r), -32600, "already initialized");
    s.finish();

    let mut s = sb.mcp();
    let r = s.request("initialize", json!({ "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {} }));
    assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
    let r = s.request("initialize", json!({ "capabilities": {} }));
    assert_eq!(error_code(&r), -32600, "already initialized wins over the missing version");
    s.finish();

    let mut s = sb.mcp();
    let r = s.request("initialize", json!({ "capabilities": {} }));
    assert_eq!(error_code(&r), -32602, "protocolVersion is required: {r:#}");
    s.finish();
}

#[test]
fn search_recall_remember_sources_and_status() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.initialize();

    let v = s.ok("search", json!({ "query": "7411", "limit": 3 }));
    assert_eq!(keys(&v), ["confidence", "guidance", "hits", "query"]);
    assert_ne!(v["confidence"], "none", "{v:#}");
    assert!(hits(&v).len() <= 3 && !hits(&v).is_empty());
    let top = &hits(&v)[0];
    assert_eq!(keys(top), ["chunk_id", "heading_path", "rank", "relevance", "source", "text", "title"]);
    assert_eq!(top["rank"], 1);
    assert!(top["source"].as_str().unwrap().ends_with(HERON), "{v:#}");
    assert_eq!(top["title"], "Heron Deployment Guide");
    assert!(top["text"].as_str().unwrap().contains("7411"));
    assert!(v["guidance"].as_str().unwrap().contains("Cite the source"), "{v:#}");

    // Same retrieval as `sage search --json`: same passages, order and relevance, except that
    // MCP leaves out the passages judged unrelated (relevance "none").
    for query in ["Production port", "facilities desk extension", "BL-7741 service contract"] {
        let mcp = s.ok("search", json!({ "query": query }));
        let cli = sb.cli_json(&["search", query, "--json"]);
        let pick = |v: &Value| -> Vec<(String, String, String)> {
            hits(v)
                .iter()
                .filter(|h| h["relevance"] != "none")
                .map(|h| (h["source"].to_string(), h["text"].to_string(), h["relevance"].to_string()))
                .collect()
        };
        assert_eq!(pick(&mcp), pick(&cli), "{query}");
        assert_eq!(pick(&mcp).len(), hits(&mcp).len(), "no unrelated passages over MCP: {query}");
        assert_eq!(mcp["confidence"], cli["confidence"], "{query}");
    }

    // Nothing relevant: confidence none, the guidance says so, and no private passages are
    // handed to the client's model for nothing.
    let v = s.ok("search", json!({ "query": "Mongolian yak cheese recipes" }));
    assert_eq!(v["confidence"], "none", "{v:#}");
    assert!(v["guidance"].as_str().unwrap().contains("SAGE has nothing on this"), "{v:#}");
    assert!(hits(&v).is_empty(), "{v:#}");

    // recall: extractive and cited, or an abstention. Never an LLM.
    let a = s.ok("recall", json!({ "question": "What port does Heron production listen on?" }));
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert!(a["answer"].as_str().unwrap().contains("7411"), "{a:#}");
    let c = &a["citations"][0];
    assert_eq!(c["n"], 1);
    assert!(c["source"].as_str().unwrap().ends_with(HERON));
    assert_eq!(c["cite_as"], "Heron Deployment Guide › Environments › Production");
    assert!(!hits(&a).is_empty());
    let a = s.ok("recall", json!({ "question": "Mongolian yak cheese recipes", "limit": 2 }));
    assert_eq!(a["mode"], "abstained", "{a:#}");
    assert_eq!(a["answer"], "I haven't learned anything about that yet.");
    assert_eq!(a["citations"], json!([]));
    assert_eq!(a["confidence"], "none");

    // remember → searchable at once, through the same store the CLI uses.
    let r =
        s.ok("remember", json!({ "text": "The spare boathouse key is under the blue flowerpot.", "important": true }));
    let note = r["source"].as_str().unwrap().to_string();
    assert!(note.starts_with("note:"), "{r:#}");
    assert_eq!((r["outcome"].as_str(), r["important"].as_bool()), (Some("added"), Some(true)));
    // A note a model wrote says so, unlike one the user typed.
    let title = r["title"].as_str().unwrap();
    assert!(title.starts_with("Note from ") && title.contains("via MCP"), "{r:#}");
    let v = s.ok("search", json!({ "query": "boathouse key" }));
    assert_eq!(hits(&v)[0]["source"], note.as_str(), "{v:#}");
    assert!(hits(&v)[0]["title"].as_str().unwrap().contains("via MCP"), "{v:#}");
    assert_eq!(
        s.ok("remember", json!({ "text": "The spare boathouse key is under the blue flowerpot." }))["outcome"],
        "unchanged"
    );

    let l = s.ok("sources", json!({}));
    assert_eq!((l["total_sources"].as_u64(), l["listed"].as_u64()), (Some(4), Some(4)), "{l:#}");
    assert_eq!(l["embedder"], "hash:v1");
    assert_eq!(sources(&l)[0], note, "newest first");
    let first = &l["sources"][0];
    assert_eq!(keys(first), ["chunks", "format", "learned_at", "source", "title"]);
    assert!(first["learned_at"].as_str().unwrap().ends_with('Z'), "{first}");
    let l = s.ok("sources", json!({ "contains": "HERON", "limit": 5 }));
    assert_eq!(l["matching"], 1);
    assert!(sources(&l)[0].ends_with(HERON));
    let l = s.ok("sources", json!({ "limit": 1 }));
    assert_eq!((l["listed"].as_u64(), l["total_sources"].as_u64()), (Some(1), Some(4)));

    let st = s.ok("status", json!({}));
    assert_eq!(st["store"]["state"], "ready", "{st:#}");
    assert_eq!(st["store"]["stats"]["sources"], 4);
    assert_eq!(st["embedder"]["id"], "hash:v1");
    assert_eq!(st["home"], sb.home().to_str().unwrap());
    assert!(st.get("llm").is_none(), "no LLM over MCP: {st:#}");
    assert_eq!(st["mcp"]["allow_forget"], false);
    assert_eq!(st["mcp"]["learn_enabled"], false);
    s.finish();

    // The note is on disk, visible to the CLI.
    let cli = sb.cli_json(&["sources", "--json"]);
    assert!(sources(&cli).contains(&note), "{cli:#}");
}

#[test]
fn learn_only_reads_inside_learn_roots() {
    // `~` is the sandbox: HOME points there.
    let sb = Sandbox::learned("learn_roots = [\"~/notes\"]");
    let falcon = sb.write("notes/falcon.md", "# Falcon\n\nThe falcon project ships on the zephyrine release train.\n");
    let deep = sb.write("notes/sub/deep.md", "# Deep\n\nThe quillwort archive lives in cabinet nine.\n");
    let hidden = sb.write("notes/.private/secret.md", "# Secret\n\nThe vault phrase is marmalade-octopus.\n");
    let dotfile = sb.write("notes/.env.md", "TOKEN=larkspur-token-123\n");
    sb.write("outside/secret.md", "# Outside\n\nThe outside code word is periwinkle-gondola.\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(sb.path("outside/secret.md"), sb.path("notes/escape.md")).unwrap();
    let notes = sb.path("notes").to_string_lossy().into_owned();

    let mut s = sb.mcp();
    s.initialize();
    let tools = s.request("tools/list", json!({}))["result"]["tools"].clone();
    // `~/notes` is offered as the absolute path the model can build paths from.
    let learn = tools[3]["description"].as_str().unwrap();
    assert!(learn.contains(&format!("Allowed directories: {notes}.")), "{learn}");

    let r = s.ok("learn", json!({ "paths": [falcon] }));
    assert_eq!((r["added"].as_u64(), r["refused"].as_u64()), (Some(1), Some(0)), "{r:#}");
    assert_eq!(r["embedder"], "hash:v1", "the store keeps its embedder");
    assert!(hits(&s.ok("search", json!({ "query": "zephyrine release train" })))[0]["source"]
        .as_str()
        .unwrap()
        .ends_with("falcon.md"));
    let r = s.ok("learn", json!({ "paths": ["~/notes/falcon.md"] }));
    assert_eq!(r["unchanged"], 1, "~ expands to the user's home: {r:#}");

    // Outside the roots, by any route: refused, nothing stored.
    let before = sources(&s.ok("sources", json!({})));
    let e = s.fails("learn", json!({ "paths": [sb.doc(CHOIR)] }));
    assert!(e.contains("outside") && e.contains("learn_roots") && e.contains(&notes), "{e}");
    // ...and whether such a path exists is not revealed.
    let missing = s.fails("learn", json!({ "paths": [sb.home().join("docs/no-such-file.md").to_string_lossy()] }));
    assert_eq!(missing.replace("no-such-file.md", CHOIR), e, "same answer for a missing file");
    let e = s.fails("learn", json!({ "paths": [format!("{notes}/../docs/{CHOIR}")] }));
    assert!(e.contains("outside"), "`..` is resolved first: {e}");
    let e = s.fails("learn", json!({ "paths": [sb.home().to_string_lossy()], "recursive": true }));
    assert!(e.contains("outside"), "a parent of the root: {e}");
    #[cfg(unix)]
    {
        let e = s.fails("learn", json!({ "paths": [format!("{notes}/escape.md")] }));
        assert!(e.contains("outside"), "symlinks are judged by their target: {e}");
    }
    let e = s.fails("learn", json!({ "paths": [hidden] }));
    assert!(e.contains("hidden"), "{e}");
    let e = s.fails("learn", json!({ "paths": [dotfile] }));
    assert!(e.contains("hidden"), "{e}");
    let e = s.fails("learn", json!({ "paths": ["notes/falcon.md"] }));
    assert!(e.contains("absolute"), "{e}");
    assert_eq!(sources(&s.ok("sources", json!({}))), before);

    // A whole root: subdirectories with `recursive`, hidden entries ignored, the escaping
    // symlink refused; the rest learned.
    let r = s.ok("learn", json!({ "paths": [notes.clone()], "recursive": true }));
    assert_eq!((r["added"].as_u64(), r["unchanged"].as_u64()), (Some(1), Some(1)), "{r:#}");
    assert!(r["ignored"].as_u64().unwrap() >= 2, "hidden entries: {r:#}");
    let files = r["files"].as_array().unwrap();
    assert!(files.iter().any(|f| f["path"].as_str().unwrap().ends_with("deep.md") && f["outcome"] == "added"), "{r:#}");
    #[cfg(unix)]
    {
        assert_eq!(r["refused"], 1, "{r:#}");
        let refused: Vec<&Value> = files.iter().filter(|f| f["outcome"] == "refused").collect();
        // Refused without telling the client where the symlink points.
        assert!(!refused[0]["path"].as_str().unwrap().contains("outside"), "{r:#}");
        assert!(!refused[0]["path"].as_str().unwrap().contains("secret"), "{r:#}");
        assert!(refused[0]["reason"].as_str().unwrap().contains("resolve outside"), "{r:#}");
    }
    let v = s.ok("search", json!({ "query": "quillwort archive cabinet" }));
    assert_eq!(hits(&v)[0]["source"], deep.as_str(), "{v:#}");
    for secret in ["marmalade-octopus", "periwinkle-gondola", "larkspur-token-123"] {
        let v = s.ok("search", json!({ "query": secret }));
        assert!(hits(&v).iter().all(|h| !h["text"].as_str().unwrap().contains(secret)), "{secret} leaked: {v:#}");
    }

    // A mixed request learns what is allowed and reports the rest.
    let memo2 = sb.write("notes/memo2.txt", "Memo two\n\nThe badger shuttle leaves at dawn.\n");
    let r = s.ok("learn", json!({ "paths": [memo2, sb.doc(MEMO)] }));
    assert_eq!((r["added"].as_u64(), r["refused"].as_u64()), (Some(1), Some(1)), "{r:#}");

    // Bad arguments are tool errors the model can act on.
    assert!(s.fails("learn", json!({ "paths": [] })).contains("`paths`"));
    assert!(s.fails("learn", json!({ "paths": [falcon_path(&sb)], "recursive": "yes" })).contains("`recursive`"));
    s.finish();

    // No learn_roots: the tool explains how to enable it.
    sb.set_mcp_config("");
    let mut s = sb.mcp();
    s.initialize();
    let e = s.fails("learn", json!({ "paths": [falcon_path(&sb)] }));
    assert!(e.contains("disabled") && e.contains("learn_roots") && e.contains("config.toml"), "{e}");
    s.finish();
}

fn falcon_path(sb: &Sandbox) -> String {
    sb.path("notes/falcon.md").to_string_lossy().into_owned()
}

#[test]
fn forget_is_disabled_unless_allowed() {
    let sb = Sandbox::learned("");
    let heron = sb.doc(HERON);
    let mut s = sb.mcp();
    s.initialize();
    let e = s.fails("forget", json!({ "source": heron }));
    assert!(e.contains("disabled") && e.contains("allow_forget = true"), "{e}");
    assert_eq!(s.ok("sources", json!({}))["total_sources"], 3, "nothing was forgotten");
    s.finish();

    sb.set_mcp_config("allow_forget = true");
    let mut s = sb.mcp();
    s.initialize();
    let tools = s.request("tools/list", json!({}))["result"]["tools"].clone();
    assert!(!tools[6]["description"].as_str().unwrap().contains("DISABLED"));
    // One source per call: a directory matching several is refused.
    let e = s.fails("forget", json!({ "source": sb.path("docs").to_string_lossy() }));
    assert!(e.contains("matches 3 sources") && e.contains("Nothing was forgotten"), "{e}");
    let e = s.fails("forget", json!({ "source": "no-such-thing.md" }));
    assert!(e.contains("nothing learned matches"), "{e}");
    let r = s.ok("forget", json!({ "source": heron }));
    assert_eq!(r["forgotten"][0]["source"], heron.as_str(), "{r:#}");
    assert!(r["chunks_removed"].as_u64().unwrap() >= 1);
    let l = s.ok("sources", json!({}));
    assert_eq!(l["total_sources"], 2);
    assert!(!sources(&l).contains(&heron));
    let v = s.ok("search", json!({ "query": "7411" }));
    assert!(hits(&v).iter().all(|h| !h["text"].as_str().unwrap().contains("7411")), "{v:#}");
    s.finish();
}

#[test]
fn unknown_tools_and_bad_arguments_are_reported() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.initialize();

    // Protocol errors: no such tool, or a malformed call.
    let r = s.request("tools/call", json!({ "name": "delete_everything", "arguments": {} }));
    assert_eq!(error_code(&r), -32602);
    assert!(r["error"]["message"].as_str().unwrap().contains("Unknown tool: delete_everything"), "{r:#}");
    assert_eq!(error_code(&s.request("tools/call", json!({ "arguments": {} }))), -32602);
    assert_eq!(error_code(&s.request("tools/call", json!({ "name": "search", "arguments": "7411" }))), -32602);
    assert_eq!(error_code(&s.request("tools/call", json!(["search"]))), -32602);

    // Bad arguments: tool errors naming the argument, so the model can fix the call.
    let cases = [
        ("search", json!({}), "`query` is required"),
        ("search", json!({ "query": "   " }), "`query` must be a non-empty string"),
        ("search", json!({ "query": ["7411"] }), "`query` must be a non-empty string"),
        ("search", json!({ "query": true }), "`query` must be a non-empty string"),
        ("search", json!({ "query": "x", "limit": 0 }), "integer from 1 to 20"),
        ("search", json!({ "query": "x", "limit": 21 }), "integer from 1 to 20"),
        ("search", json!({ "query": "x", "limit": "5" }), "integer from 1 to 20"),
        ("search", json!({ "query": "x", "top_k": 3 }), "unknown argument `top_k`"),
        ("recall", json!({ "query": "x" }), "unknown argument `query`"),
        ("remember", json!({ "text": "" }), "`text` must be a non-empty string"),
        ("remember", json!({ "text": "x", "important": "yes" }), "`important` must be true or false"),
        ("sources", json!({ "limit": -1 }), "integer from 1 to 1000"),
        ("status", json!({ "verbose": true }), "unknown argument `verbose`"),
        ("forget", json!({}), "`source` is required"),
    ];
    for (tool, args, needle) in cases {
        let e = s.fails(tool, args.clone());
        assert!(e.contains(needle) && e.contains(tool), "{tool} {args}: {e}");
    }
    // A number where text is expected is taken as its digits (some clients send `7411` so).
    let v = s.ok("search", json!({ "query": 7411 }));
    assert_eq!(v["query"], "7411");
    assert!(hits(&v)[0]["text"].as_str().unwrap().contains("7411"), "{v:#}");
    // Missing `arguments` is an empty object.
    assert!(s.fails("search", Value::Null).contains("`query` is required"));
    assert_eq!(s.ok("status", Value::Null)["store"]["state"], "ready");
    assert_eq!(s.ok("sources", json!({}))["total_sources"], 3, "nothing changed");
    assert_eq!(s.request("ping", json!({}))["result"], json!({}));
    s.finish();
}

#[test]
fn a_learn_by_another_process_becomes_searchable_in_the_session() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.initialize();
    let v = s.ok("search", json!({ "query": "Hollis Penrose" }));
    assert!(hits(&v).iter().all(|h| !h["text"].as_str().unwrap().contains("Hollis Penrose")), "{v:#}");

    // `sage learn` in a terminal, while the session stays open.
    let r = sb.cli_json(&["learn", &sb.doc(CHOIR), "--json"]);
    assert_eq!(r["added"], 1, "{r:#}");
    let v = s.ok("search", json!({ "query": "Hollis Penrose" }));
    assert!(hits(&v)[0]["text"].as_str().unwrap().contains("Hollis Penrose"), "{v:#}");
    assert!(hits(&v)[0]["source"].as_str().unwrap().ends_with(CHOIR));
    assert_eq!(s.ok("sources", json!({}))["total_sources"], 4);
    assert_eq!(s.ok("status", json!({}))["mcp"]["reloads"], 1);

    // And a forget from the terminal is seen too.
    let out = sb.cli(&["forget", &sb.doc(CHOIR), "--yes"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v = s.ok("search", json!({ "query": "Hollis Penrose" }));
    assert!(hits(&v).iter().all(|h| !h["text"].as_str().unwrap().contains("Hollis Penrose")), "{v:#}");
    // Its own writes don't count as outside changes.
    s.ok("remember", json!({ "text": "Choir rehearsal moved to Thursdays." }));
    assert_eq!(s.ok("status", json!({}))["mcp"]["reloads"], 2);
    let log = s.finish();
    assert!(log.contains("changed on disk"), "{log}");
}

#[test]
fn a_waiting_write_does_not_stall_the_protocol_and_cancelled_calls_get_no_reply() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.initialize();
    s.ok("status", json!({})); // the worker is up

    // Another writer holds the store's lock: remember waits for it (up to 5 s).
    let lock = sage::knowledge::WriteLock::try_acquire(&sb.path("knowledge.bin")).unwrap();
    s.send(json!({ "jsonrpc": "2.0", "id": 100, "method": "tools/call",
                   "params": { "name": "remember", "arguments": { "text": "The kiln key hangs by the north door." } } }));
    s.send(json!({ "jsonrpc": "2.0", "id": 101, "method": "tools/call",
                   "params": { "name": "search", "arguments": { "query": "7411" } } }));
    s.notify("notifications/cancelled", json!({ "requestId": 101, "reason": "test" }));
    let t = Instant::now();
    s.send(json!({ "jsonrpc": "2.0", "id": 102, "method": "ping" }));
    let m = s.recv();
    assert_eq!(m["id"], 102, "ping is answered while the write waits: {m:#}");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());

    drop(lock);
    let m = s.recv();
    assert_eq!(m["id"], 100, "{m:#}");
    assert_eq!(m["result"]["isError"], false, "the write went through once the lock was free: {m:#}");
    // The cancelled search never answers: the next message is this ping's.
    s.send(json!({ "jsonrpc": "2.0", "id": 103, "method": "ping" }));
    assert_eq!(s.recv()["id"], 103);

    // A lock held past the wait: a clear "busy" error, nothing written.
    let lock = sage::knowledge::WriteLock::try_acquire(&sb.path("knowledge.bin")).unwrap();
    let e = s.fails("remember", json!({ "text": "This note can't be written while the lock is held." }));
    assert!(e.contains("busy") && e.contains("another SAGE process"), "{e}");
    drop(lock);
    assert_eq!(s.ok("sources", json!({}))["total_sources"], 4, "3 documents and the kiln note");
    s.finish();
}

#[test]
fn stdin_closed_with_requests_queued_still_answers_them() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {} } }));
    for i in 2..6 {
        s.send(json!({ "jsonrpc": "2.0", "id": i, "method": "tools/call",
                       "params": { "name": "search", "arguments": { "query": "port" } } }));
    }
    drop(s.stdin.take());
    let mut ids: Vec<i64> = (0..5).map(|_| s.recv()["id"].as_i64().unwrap()).collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3, 4, 5]);
    s.finish();
}

#[test]
fn search_and_recall_carry_superseded_by_for_a_corrected_passage() {
    let sb = Sandbox::learned("");
    // Corrections are on by default (detector v4); the [memory] section below names it explicitly.
    let config = sb.path("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[memory]\ncorrections = true\n");
    std::fs::write(&config, text).unwrap();
    // learned_at has a resolution of one second: the correction must come in a later one.
    std::thread::sleep(Duration::from_millis(1100));
    let update = sb.write(
        "docs/heron-update.md",
        "# Heron Deployment Guide\n\n## Production\n\nProduction now listens on port 7511. Deploys need an approved change ticket.\n",
    );
    sb.cli_json(&["learn", "--json", &update]);
    let mut s = sb.mcp();
    s.initialize();
    let mut checked = 0;
    for (tool, args) in [
        ("search", json!({ "query": "Which port does Heron production listen on?" })),
        ("recall", json!({ "question": "Which port does Heron production listen on?" })),
    ] {
        let v = s.ok(tool, args);
        let hs = hits(&v);
        let new = hs.iter().position(|h| h["text"].as_str().unwrap().contains("7511")).expect("the correction is returned");
        let Some(old) = hs.iter().position(|h| h["text"].as_str().unwrap().contains("7411")) else { continue };
        checked += 1;
        assert!(new < old, "{tool}: newer first: {v:#}");
        let by = &hs[old]["superseded_by"];
        assert_eq!(by["chunk_id"], hs[new]["chunk_id"], "{tool}: {v:#}");
        assert_eq!(by["rank"], new + 1);
        assert!(by["learned_at"].as_str().unwrap().ends_with('Z'), "ISO time: {by}");
        assert!(by["statement"].as_str().unwrap().contains("7511"));
        assert!(by["updates"].as_str().unwrap().contains("7411"));
        assert!(v["guidance"].as_str().unwrap().contains("superseded_by"), "{tool}: {v:#}");
    }
    assert!(checked > 0, "the older passage is returned at least once");
    s.finish();
}

/// What a client of MCP 2026-07-28 (per-request versions, no handshake) sends first.
fn per_request_meta() -> Value {
    json!({ "_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "probe", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {}
    } })
}

#[test]
fn clients_of_the_per_request_era_fall_back_to_initialize() {
    // Claude Code's v2 runtime and the 2.x SDKs probe with server/discover and fall back to
    // initialize on any error but -32022. The answer must be quick, not -32022, and say what
    // SAGE speaks; the session then goes on as usual.
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    let t = Instant::now();
    let r = s.request("server/discover", per_request_meta());
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(error_code(&r), -32601, "method not found, not -32022 or not-initialized: {r:#}");
    let msg = r["error"]["message"].as_str().unwrap();
    assert!(msg.contains("initialize") && msg.contains("2025-11-25") && msg.contains("2026-07-28"), "{msg}");
    // A client that speaks only 2026-07-28 gets a message naming the versions SAGE speaks.
    let r = s.request("tools/list", per_request_meta());
    assert_eq!(error_code(&r), -32002, "{r:#}");
    assert!(r["error"]["message"].as_str().unwrap().contains("2026-07-28"), "{r:#}");
    // Unknown methods are -32601 before initialize too; known ones -32002.
    assert_eq!(error_code(&s.request("resources/list", json!({}))), -32601);
    assert_eq!(error_code(&s.request("tools/call", json!({ "name": "status" }))), -32002);
    s.initialize();
    assert_eq!(s.ok("search", json!({ "query": "Heron production port" }))["confidence"], "high");
    assert_eq!(error_code(&s.request("server/discover", per_request_meta())), -32601, "after initialize too");
    s.finish();
}

#[test]
fn unicode_line_separators_are_escaped_on_the_wire() {
    let sb = Sandbox::learned("");
    let mut s = sb.mcp();
    s.initialize();
    let note = "The Quillane depot\u{2028}opens at six\u{2029}and closes at nine.";
    s.ok("remember", json!({ "text": note }));
    let v = s.ok("search", json!({ "query": "Quillane depot opens closes \u{2028}" }));
    assert_eq!(hits(&v)[0]["text"], note, "the text is unchanged once parsed: {v:#}");
    assert!(v["query"].as_str().unwrap().contains('\u{2028}'));
    // finish() checks that no stdout line carries a raw U+2028 or U+2029.
    s.finish();
}

#[test]
fn big_results_stay_under_the_result_budget() {
    // 400 sources: listing them all would take ~70,000 characters, more than clients take
    // inline (Claude Code moves text results over 50,000 to a file).
    let sb = Sandbox::learned("");
    let dir = sb.path("many");
    std::fs::create_dir(&dir).unwrap();
    for i in 0..400 {
        std::fs::write(
            dir.join(format!("field-note-{i:03}-about-the-corvane-survey.md")),
            format!("# Corvane field note number {i}\n\nThe Corvane survey marker {i} stands by the old mill.\n"),
        )
        .unwrap();
    }
    let r = sb.cli_json(&["learn", "--json", &dir.to_string_lossy()]);
    assert_eq!(r["added"], 400, "{r:#}");
    let mut s = sb.mcp();
    s.initialize();
    let res = s.call("sources", json!({ "limit": 1000 }));
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(text.chars().count() <= 40_000, "{} characters", text.chars().count());
    let v: Value = serde_json::from_str(text).unwrap();
    let listed = v["listed"].as_u64().unwrap();
    assert!((100..403).contains(&listed), "as many as fit: {listed}");
    assert_eq!(v["sources"].as_array().unwrap().len() as u64, listed);
    assert_eq!(v["total_sources"], 403);
    assert!(v["note"].as_str().unwrap().contains("contains"), "says how to narrow it: {v:#}");
    // A list that fits is complete and has no note.
    let v = s.ok("sources", json!({ "limit": 50 }));
    assert!(v["listed"] == 50 && v.get("note").is_none(), "{v:#}");
    s.finish();
}
