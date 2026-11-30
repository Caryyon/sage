//! End-to-end tests of `sage chat` in line mode (stdin and stdout are pipes, so the chat runs
//! as a line-based REPL): the real `sage` binary, a throwaway data dir (`HOME` = `SAGE_HOME` =
//! a temp dir, with `.sage -> .`), the `hash:v1` embedder (no model downloads), `[llm]
//! provider = "none"` unless a test says otherwise, Ollama pointed at a closed local port, and
//! for LLM answers a tiny OpenAI-compatible server on 127.0.0.1 written below.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const DOCS: [&str; 4] = ["heron-deploy-guide.md", "lab-move-memo.txt", "quarry-hill-choir.html", "oven-care-guide.pdf"];
const PORT_QUESTION: &str = "What port does Heron production listen on?";
const UNRELATED: &str = "Mongolian yak cheese recipes";
const NOTHING: &str = "I haven't learned anything about that yet.";
/// Longest a chat run may take before the test gives up on it.
const RUN_TIMEOUT: Duration = Duration::from_secs(90);

// ── Sandbox ──────────────────────────────────────────────────────────────────────────────────

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    /// The four fixture documents learned with `hash:v1`, `[llm] provider = "none"`.
    fn new() -> Self {
        let sb = Self::empty();
        let mut args = vec!["learn".to_string(), "--embedder".into(), "hash:v1".into()];
        args.extend(DOCS.iter().map(|f| sb.doc(f).to_string_lossy().into_owned()));
        let out = sb.cmd(&args.iter().map(String::as_str).collect::<Vec<_>>()).output().unwrap();
        assert!(out.status.success(), "learn failed: {}", String::from_utf8_lossy(&out.stderr));
        sb
    }

    /// Nothing learned yet (the documents are in `docs/`).
    fn empty() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v07-chat-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        let sb = Sandbox { dir };
        sb.set_config("[llm]\nprovider = \"none\"\n");
        let docs = sb.home().join("docs");
        std::fs::create_dir(&docs).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingest");
        for f in DOCS {
            std::fs::copy(fixtures.join(f), docs.join(f)).unwrap();
        }
        sb
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn doc(&self, name: &str) -> PathBuf {
        self.home().join("docs").join(name)
    }

    fn store(&self) -> PathBuf {
        self.home().join("knowledge.bin")
    }

    fn access_log(&self) -> PathBuf {
        self.home().join("knowledge.access.jsonl")
    }

    fn set_config(&self, toml: &str) {
        std::fs::write(self.home().join("config.toml"), toml).unwrap();
    }

    /// Use an OpenAI-compatible server at `url`.
    fn use_llm(&self, url: &str) {
        self.set_config(&format!(
            "[llm]\nprovider = \"openai-compatible\"\nbase_url = \"{url}/v1\"\nmodel = \"mock-model\"\ntimeout_secs = 20\n"
        ));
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
            .env("NO_COLOR", "1")
            .env_remove("TERM");
        cmd
    }

    fn spawn_chat(&self, args: &[&str]) -> Child {
        let mut all = vec!["chat"];
        all.extend_from_slice(args);
        self.cmd(&all)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start sage chat")
    }

    /// `sage chat <args>` with `input` on stdin (then EOF).
    fn chat(&self, args: &[&str], input: &str) -> Output {
        let mut child = self.spawn_chat(args);
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        wait_with_timeout(child)
    }

    /// Like [`Sandbox::chat`], requiring exit status 0; returns stdout.
    fn chat_ok(&self, args: &[&str], input: &str) -> String {
        let out = self.chat(args, input);
        assert!(
            out.status.success(),
            "sage chat failed ({:?})\nstdout:\n{}\nstderr:\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.cmd(args).output().unwrap();
        assert!(out.status.success(), "sage {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// Every file and directory under the data dir (relative paths), except `docs/`.
    fn files(&self) -> BTreeSet<String> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned();
                if rel == "docs" || rel == ".sage" {
                    continue;
                }
                if e.file_type().unwrap().is_dir() {
                    walk(root, &e.path(), out);
                }
                out.insert(rel);
            }
        }
        let mut out = BTreeSet::new();
        walk(self.home(), self.home(), &mut out);
        out
    }
}

fn wait_with_timeout(mut child: Child) -> Output {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > RUN_TIMEOUT {
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            panic!(
                "sage chat did not finish in {RUN_TIMEOUT:?}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

/// The text between the line that starts with `start` and the next blank line.
fn block_after<'a>(out: &'a str, start: &str) -> &'a str {
    let i = out.find(start).unwrap_or_else(|| panic!("no line starting with {start:?} in:\n{out}"));
    let rest = &out[i..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

fn sha256(path: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

// ── A tiny OpenAI-compatible server ──────────────────────────────────────────────────────────

/// Answers `POST /v1/chat/completions` on 127.0.0.1, one connection at a time. `reply` gets
/// the request number (0-based) and the stream to write the whole HTTP response to. Request
/// bodies are recorded.
struct MockLlm {
    url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
}

impl MockLlm {
    fn start(reply: impl Fn(usize, &mut TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&bodies);
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { continue };
                let Some(body) = read_request(&stream) else { continue };
                recorded.lock().unwrap().push(serde_json::from_str(&body).unwrap_or(Value::String(body)));
                reply(n, &mut stream);
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });
        MockLlm { url, bodies }
    }

    fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().unwrap().clone()
    }
}

/// The request body (headers are read and dropped).
fn read_request(stream: &TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut reader = BufReader::new(stream);
    let mut len = 0usize;
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    if !line.starts_with("POST /v1/chat/completions") {
        return None;
    }
    loop {
        line.clear();
        reader.read_line(&mut line).ok()?;
        let h = line.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().ok()?;
            }
        }
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// Start a chunked server-sent-events response.
fn sse_head(s: &mut TcpStream) {
    write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

/// One `data:` event carrying `content` as the delta, as its own HTTP chunk.
fn sse_token(s: &mut TcpStream, content: &str) {
    let event = format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": content } }] }));
    write!(s, "{:X}\r\n{event}\r\n", event.len()).unwrap();
    s.flush().unwrap();
}

fn sse_done(s: &mut TcpStream) {
    let event = "data: [DONE]\n\n";
    write!(s, "{:X}\r\n{event}\r\n0\r\n\r\n", event.len()).unwrap();
}

fn stream_reply(s: &mut TcpStream, tokens: &[&str]) {
    sse_head(s);
    for t in tokens {
        sse_token(s, t);
    }
    sse_done(s);
}

/// Output of a running chat, collected by a reader thread.
struct Transcript(Arc<Mutex<String>>);

impl Transcript {
    fn follow(child: &mut Child) -> Self {
        let mut stdout = child.stdout.take().unwrap();
        let text = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&text);
        std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        Transcript(text)
    }

    fn text(&self) -> String {
        self.0.lock().unwrap().clone()
    }

    /// Wait until the output contains `needle`; returns the output at that moment.
    fn wait_for(&self, needle: &str) -> String {
        let start = Instant::now();
        loop {
            let t = self.text();
            if t.contains(needle) {
                return t;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "no {needle:?} in the chat output:\n{t}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn line_mode_answers_with_cited_sources_and_abstains_on_the_unknown() {
    let sb = Sandbox::new();
    let out = sb.chat_ok(&[], &format!("{PORT_QUESTION}\n{UNRELATED}\n/quit\nWhere is the oven manual?\n"));

    // The banner: what SAGE knows, and that answers are extractive until [llm] is set.
    assert!(out.contains("Knowledge: 4 sources"), "{out}");
    let note = out.lines().find(|l| l.starts_with("No LLM configured")).unwrap_or_else(|| panic!("{out}"));
    assert!(note.contains("[llm]") && note.contains(&sb.home().join("config.toml").display().to_string()), "{note}");

    // A cited extractive answer, then its source as "[n] Title › Heading — path".
    let answer = block_after(&out, "Production listens on port 7411.");
    let heron = sb.doc("heron-deploy-guide.md").canonicalize().unwrap();
    assert_eq!(
        answer.lines().collect::<Vec<_>>(),
        [
            "Production listens on port 7411. [1]",
            "Sources:",
            &format!("  [1] Heron Deployment Guide › Environments › Production — {}", heron.display()),
        ],
        "{out}"
    );
    // An unrelated question abstains plainly, with no sources.
    assert_eq!(block_after(&out, NOTHING), NOTHING, "{out}");
    // /quit ends the chat: the line after it is never answered.
    assert!(!out.contains("oven"), "{out}");
}

#[test]
fn the_same_answers_as_ask() {
    let sb = Sandbox::new();
    let mut modes = Vec::new();
    for q in [
        PORT_QUESTION,
        "Who should I call about the oven service contract?",
        "Who is the musical director of the Quarry Hill choir?",
        UNRELATED,
    ] {
        let a = sb.json(&["ask", q, "--json", "--no-llm", "--no-record"]);
        let out = sb.chat_ok(&[], &format!("{q}\n"));
        let text = a["answer"].as_str().unwrap();
        assert!(out.contains(&format!("{text}\n")), "chat and ask differ for {q:?}:\nask: {text}\nchat:\n{out}");
        for c in a["citations"].as_array().unwrap() {
            let line = format!("[{}] {}", c["n"], c["title"].as_str().unwrap());
            assert!(out.contains(&line) && out.contains(c["source"].as_str().unwrap()), "{q}: {line}\n{out}");
        }
        assert_eq!(out.contains("Sources:"), !a["citations"].as_array().unwrap().is_empty(), "{q}:\n{out}");
        modes.push(a["mode"].as_str().unwrap().to_string());
    }
    assert_eq!(modes.iter().filter(|m| *m == "extractive").count(), 3, "{modes:?}");
    assert_eq!(modes.last().map(String::as_str), Some("abstained"));
}

#[test]
fn remember_learn_and_forget_from_chat() {
    let sb = Sandbox::new();
    std::fs::write(
        sb.home().join("docs/orchard.txt"),
        "Walnut trees in the north orchard are pruned in late February.",
    )
    .unwrap();
    let orchard = sb.home().join("docs/orchard.txt").canonicalize().unwrap();
    let input = format!(
        "/remember The spare boathouse key is under the blue flowerpot.\n\
         Where is the spare boathouse key?\n\
         /learn {}\n\
         When are the walnut trees pruned?\n\
         /forget Lab relocation memo\n\
         no\n\
         /sources\n",
        orchard.display()
    );
    let out = sb.chat_ok(&[], &input);
    let remembered = out.lines().find(|l| l.starts_with("Remembered as note:")).unwrap_or_else(|| panic!("{out}"));
    let note = remembered["Remembered as ".len()..].split_whitespace().next().unwrap();
    let answer = block_after(&out, "The spare boathouse key is under the blue flowerpot. [1]");
    assert!(answer.contains("[1] Note from ") && answer.ends_with(&format!("— {note}")), "{out}");

    let added = format!("  added      {}", orchard.display());
    assert!(out.lines().any(|l| l.starts_with(&added) && l.ends_with(": 1 chunk")), "{out}");
    assert!(out.contains("Knowledge: 6 sources"), "the learn summary counts the note and the new file:\n{out}");
    let answer = block_after(&out, "Walnut trees in the north orchard are pruned in late February. [1]");
    assert!(answer.contains(&orchard.display().to_string()), "{out}");

    // /forget asks first; anything but "y" keeps the source.
    assert!(out.contains("This forgets 2 chunks from:") && out.contains("Nothing was forgotten."), "{out}");
    assert!(out.lines().any(|l| l.starts_with("6 sources, ")), "/sources after the cancelled forget:\n{out}");
    let sources = sb.json(&["sources", "--json"]);
    assert_eq!(sources["sources"].as_array().unwrap().len(), 6, "{sources:#}");

    // Confirmed: the note is gone, from this chat and for later ones.
    let out = sb.chat_ok(&[], &format!("/forget {note}\ny\nWhere is the spare boathouse key?\n"));
    assert!(out.contains(&format!("Forgot {note} (1 chunk).")), "{out}");
    assert!(!out.contains("blue flowerpot. [1]"), "a forgotten note still answers:\n{out}");
    let names: Vec<String> = sb.json(&["sources", "--json"])["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["source"].to_string())
        .collect();
    assert_eq!(names.len(), 5);
    assert!(names.iter().all(|n| !n.contains(note)), "{names:?}");
}

#[test]
fn chat_turns_are_not_written_into_the_store() {
    let sb = Sandbox::new();
    let before_sum = sha256(&sb.store());
    let before_files = sb.files();
    let out = sb.chat_ok(
        &[],
        &format!(
            "{PORT_QUESTION}\nAnd staging?\n{UNRELATED}\nThe choir rehearses on Thursdays, remember that\n/sources\n/nollm\n/clear\n/help\n{PORT_QUESTION}\n"
        ),
    );
    assert_eq!(out.matches("Production listens on port 7411. [1]").count(), 2, "{out}");
    assert_eq!(
        sha256(&sb.store()),
        before_sum,
        "knowledge.bin changed during a chat without /learn, /remember or /forget"
    );

    // Nothing new in the data dir but the access log (and its lock): no brain, no grid, no
    // chat history.
    let mut expected = before_files.clone();
    expected.insert("knowledge.access.jsonl".into());
    expected.insert("knowledge.access.lock".into());
    assert_eq!(sb.files(), expected);
    // Cited chunks are recorded like `ask` records them: one line per cited answer.
    let log = std::fs::read_to_string(sb.access_log()).unwrap();
    let records: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let cited = out.matches("Sources:").count();
    assert!(cited >= 2, "{out}");
    assert_eq!(records.len(), cited, "{log}");
    assert!(records.iter().all(|r| r["ids"].as_array().is_some_and(|ids| !ids.is_empty())), "{log}");
    // The question asked twice cites the same chunk twice.
    assert_eq!(records[0]["ids"], records[records.len() - 1]["ids"], "{log}");
}

#[test]
fn llm_replies_stream_with_history_and_cited_sources() {
    let (gate_tx, gate_rx) = mpsc::channel::<()>();
    let gate = Mutex::new(gate_rx);
    let llm = MockLlm::start(move |n, s| match n {
        0 => {
            sse_head(s);
            sse_token(s, "Heron production ");
            sse_token(s, "listens on ");
            // The rest only once the test has seen the first tokens on SAGE's stdout.
            let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(20));
            sse_token(s, "port 7411 [1].");
            sse_done(s);
        }
        _ => stream_reply(s, &["Staging ", "uses port 7311 [1]."]),
    });
    let sb = Sandbox::new();
    sb.use_llm(&llm.url);
    let mut child = sb.spawn_chat(&[]);
    let mut stdin = child.stdin.take().unwrap();
    let transcript = Transcript::follow(&mut child);

    let banner = transcript.wait_for("Answers are written by mock-model via 127.0.0.1");
    assert!(!banner.contains("Note: passages"), "a local LLM needs no notice:\n{banner}");
    writeln!(stdin, "{PORT_QUESTION}").unwrap();
    let partial = transcript.wait_for("Heron production listens on ");
    assert!(!partial.contains("7411"), "the first tokens are shown before the reply is complete:\n{partial}");
    gate_tx.send(()).unwrap();
    let out = transcript.wait_for("Sources:\n  [1]");
    let heron = sb.doc("heron-deploy-guide.md").canonicalize().unwrap();
    assert_eq!(
        block_after(&out, "Heron production listens on port 7411 [1]."),
        format!(
            "Heron production listens on port 7411 [1].\nSources:\n  [1] Heron Deployment Guide › Environments › Production — {}",
            heron.display()
        )
    );

    writeln!(stdin, "And which port does staging use?").unwrap();
    transcript.wait_for("Staging uses port 7311 [1].\nSources:\n  [1] Heron Deployment Guide");
    writeln!(stdin, "{UNRELATED}").unwrap();
    transcript.wait_for(NOTHING);
    writeln!(stdin, "/quit").unwrap();
    drop(stdin);
    let status = wait_with_timeout(child).status;
    assert!(status.success(), "{status:?}");

    // Two LLM calls (the unrelated question abstained without one), both streaming.
    let bodies = llm.bodies();
    assert_eq!(bodies.len(), 2, "{bodies:#?}");
    for b in &bodies {
        assert_eq!((b["model"].as_str(), b["stream"].as_bool()), (Some("mock-model"), Some(true)), "{b}");
        assert_eq!(b["messages"][0]["role"], "system");
    }
    let first = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(first.len(), 2, "no history yet: {first:#?}");
    let prompt = first[1]["content"].as_str().unwrap();
    assert!(
        prompt.contains("[1] Heron Deployment Guide › Environments › Production") && prompt.contains("7411"),
        "{prompt}"
    );
    assert!(prompt.contains(PORT_QUESTION), "{prompt}");
    // The second question goes with the first question and answer.
    let second: Vec<(String, String)> = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap().to_string(), m["content"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(second.len(), 4, "{second:#?}");
    assert_eq!(second[1], ("user".to_string(), PORT_QUESTION.to_string()));
    // Without its [1]: this turn's sources are numbered afresh.
    assert_eq!(second[2], ("assistant".to_string(), "Heron production listens on port 7411.".to_string()));
    assert!(second[3].1.contains("Question: And which port does staging use?"), "{second:#?}");
    // Generated answers are recorded like any other cited answer.
    assert_eq!(std::fs::read_to_string(sb.access_log()).unwrap().lines().count(), 2);
}

#[test]
fn line_mode_shows_the_final_answer_when_it_differs_from_the_stream() {
    let llm = MockLlm::start(|n, s| match n {
        0 => stream_reply(s, &["<think>Let me check the sources.</think>", "Answer: Heron production ", "listens on port 7411 [1]."]),
        _ => stream_reply(s, &["I don't know [1]."]),
    });
    let sb = Sandbox::new();
    sb.use_llm(&llm.url);
    let out = sb.chat_ok(&[], &format!("{PORT_QUESTION}\nAnd which port does staging use?\n"));
    // The streamed reply, then the answer SAGE kept (think block and label stripped), then its
    // sources.
    assert!(out.contains("Heron production listens on port 7411 [1].\nSources:\n  [1] Heron Deployment Guide"), "{out}");
    // A cited "I don't know" is recorded as SAGE's "I don't know", and shown as such.
    assert!(out.contains("I don't know [1].\n\nI don't know based on what I've learned."), "{out}");
    let bodies = llm.bodies();
    let second = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(second[2]["content"], "Heron production listens on port 7411.", "{second:#?}");
}

#[test]
fn an_llm_error_is_shown_as_an_error_never_a_blank_or_extractive_reply() {
    let llm = MockLlm::start(|_, s| {
        let body = r#"{"error":{"message":"model crashed while loading"}}"#;
        write!(
            s,
            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let sb = Sandbox::new();
    sb.use_llm(&llm.url);
    let before = sha256(&sb.store());
    let out = sb.chat_ok(&[], &format!("{PORT_QUESTION}\n{UNRELATED}\n/nollm\n{PORT_QUESTION}\n"));

    let error = block_after(&out, "error: LLM failed");
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].contains("HTTP 500") && lines[0].contains("model crashed while loading"), "{out}");
    assert!(lines[1].contains("[llm]") && lines[1].contains("/nollm"), "a hint follows the error:\n{out}");
    // Not answered extractively behind the user's back: the extractive answer only comes
    // after /nollm, and only once.
    let extractive = "Production listens on port 7411. [1]";
    assert_eq!(out.matches(extractive).count(), 1, "{out}");
    assert!(out.find(extractive).unwrap() > out.find("LLM off").unwrap(), "{out}");
    // An unanswerable question abstains without asking the LLM.
    assert!(out.contains(&format!("{NOTHING}\n")), "{out}");
    assert_eq!(llm.bodies().len(), 1, "only the answerable question went to the LLM");
    assert_eq!(sha256(&sb.store()), before);
}

#[test]
fn llm_flags_override_config_and_remote_llms_are_announced_once() {
    // A remote LLM that is never contacted: the question abstains before any LLM call.
    let sb = Sandbox::new();
    sb.set_config("[llm]\nprovider = \"openai-compatible\"\nbase_url = \"https://llm.example.invalid/v1\"\nmodel = \"remote-model\"\n");
    let out = sb.chat_ok(&[], &format!("{UNRELATED}\n/nollm\n/nollm\n{UNRELATED}\n"));
    assert_eq!(
        out.matches("Note: passages from your knowledge are sent to llm.example.invalid to generate answers.").count(),
        1,
        "{out}"
    );
    assert!(out.contains("Answers are written by remote-model via llm.example.invalid"), "{out}");

    // --no-llm: no engine is chosen, so nothing is announced.
    let out = sb.chat_ok(&["--no-llm"], &format!("{PORT_QUESTION}\n"));
    assert!(out.contains("LLM off") && !out.contains("Note: passages"), "{out}");
    assert!(out.contains("Production listens on port 7411. [1]"), "{out}");

    // --url and --model override [llm] for the session.
    let llm = MockLlm::start(|_, s| stream_reply(s, &["Production uses 7411 [1]."]));
    let out = sb.chat_ok(&["--url", &llm.url, "--model", "flag-model"], &format!("{PORT_QUESTION}\n"));
    assert!(out.contains("Answers are written by flag-model via 127.0.0.1"), "{out}");
    assert!(out.contains("Production uses 7411 [1].\nSources:"), "{out}");
    assert_eq!(llm.bodies()[0]["model"], "flag-model");

    // --ollama: provider ollama, here unreachable: an error with the hint, not extractive.
    let out = sb.chat_ok(&["--ollama", "--url", "http://127.0.0.1:9"], &format!("{PORT_QUESTION}\n"));
    assert!(out.contains("error: LLM unavailable: Ollama is not reachable: could not connect to Ollama at http://127.0.0.1:9"), "{out}");
    // The URL once per message, not three times.
    let line = out.lines().find(|l| l.contains("LLM unavailable")).unwrap();
    assert_eq!(line.matches("127.0.0.1:9").count(), 1, "{line}");
    assert!(out.contains("/nollm"), "the hint follows:\n{out}");
    assert!(!out.contains("Production listens on port 7411"), "{out}");

    // --embedded is retired: it explains how to configure [llm] instead.
    let out = sb.chat(&["--embedded"], "");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("isn't part of this build") && err.contains("[llm]"), "{err}");
}

#[test]
fn an_empty_store_a_damaged_store_and_a_held_lock() {
    // Nothing learned: chat starts, says so, and abstains.
    let sb = Sandbox::empty();
    let out = sb.chat_ok(&[], &format!("{PORT_QUESTION}\n"));
    assert!(out.contains("Nothing learned yet: teach SAGE with /learn <path> or /remember <text>."), "{out}");
    assert!(out.contains(&format!("{NOTHING}\n")), "{out}");
    assert!(!sb.store().exists(), "asking writes nothing");

    // Another writer holds the lock: /remember fails fast with a clear error, chat goes on.
    let sb = Sandbox::new();
    let lock = sage::knowledge::WriteLock::try_acquire(&sb.store()).unwrap();
    let out = sb.chat_ok(&[], &format!("/remember a note while locked\n{PORT_QUESTION}\n"));
    assert!(out.contains("error: ") && out.contains("another sage process"), "{out}");
    assert!(out.contains("Production listens on port 7411. [1]"), "{out}");
    drop(lock);

    // A damaged store is an error before the chat starts, never an empty knowledge base.
    let mut bytes = std::fs::read(sb.store()).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xFF;
    std::fs::write(sb.store(), &bytes).unwrap();
    let out = sb.chat(&[], &format!("{PORT_QUESTION}\n"));
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("damaged"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(std::fs::read(sb.store()).unwrap(), bytes);
}
