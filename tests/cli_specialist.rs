//! End-to-end tests of `sage specialist` (v0.7 knowledge packs): the real `sage` binary, a
//! throwaway data dir (`HOME` = `SAGE_HOME` = a temp dir, with `.sage -> .`), the `hash:v1`
//! embedder (no model), `[llm] provider = "none"` unless a test runs its own local mock LLM,
//! and every network route (Ollama, HTTP(S) proxies) pointed at a closed local port.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use serde_json::Value;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v07-specialist-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        std::fs::write(dir.path().join("config.toml"), "[llm]\nprovider = \"none\"\n").unwrap();
        Sandbox { dir }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn pack(&self, name: &str) -> PathBuf {
        self.home().join("specialists").join(name).join("knowledge.bin")
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sage-cli"));
        for (k, _) in std::env::vars() {
            if k.starts_with("SAGE_") || k.to_ascii_lowercase().ends_with("_proxy") {
                cmd.env_remove(k);
            }
        }
        let h = self.home();
        let closed = "http://127.0.0.1:9";
        cmd.args(args)
            .current_dir(h)
            .env("HOME", h)
            .env("SAGE_HOME", h)
            .env("XDG_CONFIG_HOME", h.join(".config"))
            .env("XDG_DATA_HOME", h.join(".local/share"))
            .env("XDG_CACHE_HOME", h.join(".cache"))
            .env("HF_HOME", h.join(".cache/huggingface"))
            .env("OLLAMA_HOST", closed)
            .env("OLLAMA_URL", closed)
            // Anything that tried to reach the internet would fail here.
            .env("HTTP_PROXY", closed)
            .env("HTTPS_PROXY", closed)
            .env("ALL_PROXY", closed)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("NO_COLOR", "1");
        cmd.output().expect("run sage")
    }

    /// Run, require success, return stdout.
    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "sage {args:?} failed ({:?})\nstdout:\n{}\nstderr:\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.ok(args);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("sage {args:?}: not JSON ({e}):\n{out}"))
    }

    /// Run, require exit status 1, return stderr.
    fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert_eq!(out.status.code(), Some(1), "sage {args:?}\nstdout:\n{}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stderr).unwrap()
    }

    fn hire(&self, name: &str) -> Value {
        self.json(&["specialist", "hire", name, "--embedder", "hash:v1", "--json"])
    }

    /// Every file under the sandbox, relative, sorted (the `.sage` link is not followed).
    fn files(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                let ft = e.file_type().unwrap();
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    walk(root, &p, out);
                } else {
                    out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut out = Vec::new();
        walk(self.home(), self.home(), &mut out);
        out.sort();
        out
    }
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
    k.sort();
    k
}

/// Facts in a curriculum file, counted from the JSON on disk.
fn facts_on_disk(file: &str) -> u64 {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("curricula").join(file);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["topics"].as_array().unwrap().iter().map(|t| t["facts"].as_array().unwrap().len() as u64).sum()
}

fn entry<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["specialists"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap_or_else(|| panic!("{name} in {list:#}"))
}

#[test]
fn list_describes_every_pack_honestly() {
    let sb = Sandbox::new();
    let list = sb.json(&["specialist", "list", "--json"]);
    let names: Vec<&str> = list["specialists"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "accounting",
            "content-writer",
            "customer-support",
            "data-analyst",
            "devops-engineer",
            "high-school-graduate",
            "junior-react-dev",
            "marketing",
            "paralegal",
            "software-engineer"
        ]
    );
    for (name, file) in [
        ("accounting", "accounting.json"),
        ("software-engineer", "software-engineer.json"),
        ("high-school-graduate", "high-school-graduate.json"),
        ("marketing", "marketing-specialist.json"),
    ] {
        let e = entry(&list, name);
        let n = facts_on_disk(file);
        assert_eq!(e["facts"], n, "{name}");
        let d = e["description"].as_str().unwrap();
        assert!(d.starts_with(&format!("a knowledge pack of {n} curated facts about ")), "{d}");
        assert_eq!(e["hired"], false);
        assert_eq!(e["pack"]["state"], "not-hired");
    }
    assert_eq!(list["legacy"], serde_json::json!([]));

    let out = sb.ok(&["specialist", "list"]);
    assert!(out.contains("knowledge packs"), "{out}");
    let row = out.lines().find(|l| l.trim_start().starts_with("accounting ")).unwrap();
    assert!(row.contains(" 46 ") && row.contains(" no ") && row.contains("bookkeeping"), "{row}");
    // Described as what it is: no "trained AI", brains or downloads.
    for text in [out, sb.ok(&["specialist", "--help"]), sb.ok(&["specialist", "hire", "--help"])] {
        let lower = text.to_lowercase();
        for word in ["trained", "brain", "download", "ai employee"] {
            assert!(!lower.contains(word), "'{word}' in:\n{text}");
        }
    }
    assert!(sb.ok(&["--help"]).contains("knowledge packs of curated facts"));
    // Listing writes nothing.
    assert_eq!(sb.files(), ["config.toml"]);
}

#[test]
fn hire_builds_the_pack_locally_and_is_idempotent() {
    let sb = Sandbox::new();
    let r = sb.hire("accounting");
    assert_eq!(keys(&r), ["description", "elapsed_ms", "embedder", "facts", "legacy", "name", "outcome", "path"]);
    assert_eq!(r["outcome"], "hired");
    assert_eq!(r["name"], "accounting");
    assert_eq!(r["facts"], 46);
    assert_eq!(r["embedder"], "hash:v1");
    assert_eq!(r["path"], sb.pack("accounting").to_string_lossy().as_ref());
    // Only the pack (and its lock file) was written: no download, no template, no main store.
    assert_eq!(
        sb.files(),
        ["config.toml", "specialists/accounting/knowledge.bin", "specialists/accounting/knowledge.bin.lock"]
    );

    let before = std::fs::read(sb.pack("accounting")).unwrap();
    assert_eq!(sb.hire("accounting")["outcome"], "unchanged");
    assert_eq!(std::fs::read(sb.pack("accounting")).unwrap(), before, "an idempotent hire rewrites nothing");
    let out = sb.ok(&["specialist", "hire", "accounting", "--embedder", "hash:v1"]);
    assert!(out.contains("accounting is already hired (46 facts, embedder hash:v1)"), "{out}");

    let list = sb.json(&["specialist", "list", "--json"]);
    let e = entry(&list, "accounting");
    assert_eq!(e["hired"], true);
    assert_eq!(e["pack"]["state"], "hired");
    assert_eq!(e["pack"]["facts"], 46);
    assert_eq!(e["pack"]["embedder"], "hash:v1");
    assert_eq!(e["pack"]["outdated"], false);
    assert_eq!(entry(&list, "paralegal")["hired"], false);

    let info = sb.ok(&["specialist", "info", "accounting"]);
    assert!(info.starts_with("accounting: a knowledge pack of 46 curated facts about bookkeeping"), "{info}");
    assert!(info.contains("Bookkeeping fundamentals") && info.contains("10 facts"), "{info}");
    assert!(info.contains(&sb.pack("accounting").display().to_string()), "{info}");

    // The user's own knowledge store is a different store: still empty.
    assert!(!sb.home().join("knowledge.bin").exists());
    let s = sb.json(&["search", "trial balance", "--json"]);
    assert_eq!(s["hits"], serde_json::json!([]));
}

#[test]
fn ask_answers_in_domain_with_a_citation_and_abstains_off_domain() {
    let sb = Sandbox::new();
    sb.hire("accounting");

    let a = sb.json(&["specialist", "ask", "accounting", "What is a trial balance?", "--json", "--no-llm"]);
    // The `sage ask --json` contract.
    assert_eq!(keys(&a), ["answer", "citations", "engine", "mode", "question", "retrieval"], "{a:#}");
    assert_eq!(a["mode"], "extractive");
    assert_eq!(a["engine"], Value::Null);
    let text = a["answer"].as_str().unwrap();
    assert!(
        text.contains("A trial balance lists all accounts and their balances to verify that total debits equal total credits"),
        "{a:#}"
    );
    assert!(text.contains("[1]"), "{text}");
    assert_eq!(a["citations"][0], serde_json::json!({"n": 1, "source": "specialist:accounting", "title": "Accounting"}));
    let top = &a["retrieval"]["hits"][0];
    assert_eq!(top["source"], "specialist:accounting");
    assert_eq!(top["heading_path"], serde_json::json!(["Bookkeeping fundamentals"]));
    assert!(top["text"].as_str().unwrap().starts_with("A trial balance"), "{top}");
    assert_ne!(a["retrieval"]["confidence"], "none");

    let out = sb.ok(&["specialist", "ask", "accounting", "What is a trial balance?", "--no-llm"]);
    assert!(out.contains("A trial balance lists all accounts") && out.contains("[1]"), "{out}");
    assert!(out.contains("Sources:\n  [1] Accounting › Bookkeeping fundamentals — specialist:accounting"), "{out}");

    // Another definition, from another topic.
    let a = sb.json(&["specialist", "ask", "accounting", "What does FICA tax include?", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert!(a["answer"].as_str().unwrap().contains("Social Security tax at 6.2%"), "{a:#}");
    assert_eq!(a["retrieval"]["hits"][0]["heading_path"], serde_json::json!(["Payroll basics"]));

    // Off-domain: the accounting pack holds no high-school trivia any more, so it abstains.
    for q in ["What is photosynthesis?", "Who painted the Mona Lisa?", "Mongolian yak cheese recipes"] {
        let a = sb.json(&["specialist", "ask", "accounting", q, "--json", "--no-llm"]);
        assert_eq!(a["mode"], "abstained", "{q}: {a:#}");
        assert_eq!(a["citations"], serde_json::json!([]), "{q}");
    }
    let out = sb.ok(&["specialist", "ask", "accounting", "What is photosynthesis?", "--no-llm"]);
    assert!(out.starts_with("I haven't learned anything about that yet.") || out.starts_with("I don't know"), "{out}");
    assert!(out.contains("(accounting is a knowledge pack of 46 curated facts about"), "{out}");
    assert!(!out.contains("Sources:"), "{out}");

    // The high-school pack is its own specialist and does know it.
    sb.hire("high-school-graduate");
    let a = sb.json(&["specialist", "ask", "high-school-graduate", "What is photosynthesis?", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert!(a["answer"].as_str().unwrap().contains("Photosynthesis is the process"), "{a:#}");
    assert_eq!(a["citations"][0]["source"], "specialist:high-school-graduate");

    // Without --no-llm, [llm] provider = "none" decides: still extractive, no LLM.
    let a = sb.json(&["specialist", "ask", "accounting", "What is a trial balance?", "--json"]);
    assert_eq!((a["mode"].as_str(), &a["engine"]), (Some("extractive"), &Value::Null));
}

#[test]
fn short_names_and_old_hub_names_work() {
    let sb = Sandbox::new();
    let r = sb.hire("marketing-specialist");
    assert_eq!(r["name"], "marketing");
    assert!(sb.pack("marketing").is_file());
    assert_eq!(sb.hire("marketing")["outcome"], "unchanged");
    assert_eq!(sb.hire("Marketing")["outcome"], "unchanged");

    let a = sb.json(&["specialist", "ask", "marketing-specialist", "What is customer acquisition cost?", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert!(a["answer"].as_str().unwrap().contains("Customer acquisition cost (CAC) is the total cost"), "{a:#}");
    assert_eq!(a["citations"][0]["source"], "specialist:marketing");

    assert_eq!(sb.json(&["specialist", "info", "accounting-specialist", "--json"])["name"], "accounting");
    assert_eq!(sb.json(&["specialist", "info", "devops", "--json"])["name"], "devops-engineer");

    let err = sb.fails(&["specialist", "hire", "astrology", "--embedder", "hash:v1"]);
    assert!(err.contains("no specialist called 'astrology'") && err.contains("accounting, content-writer"), "{err}");
    let packs: Vec<String> = std::fs::read_dir(sb.home().join("specialists"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(packs, ["marketing"], "nothing written for an unknown name");
    let err = sb.fails(&["specialist", "ask", "paralegal", "What is a tort?", "--no-llm"]);
    assert!(err.contains("paralegal is not hired") && err.contains("sage specialist hire paralegal"), "{err}");
}

#[test]
fn fire_removes_the_pack_and_leaves_v06_files_alone() {
    let sb = Sandbox::new();
    // v0.6 leftovers: a downloaded template and a profile.
    let templates = sb.home().join("templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::write(templates.join("accounting-specialist.template"), vec![0u8; 2048]).unwrap();
    std::fs::write(templates.join("cs-fundamentals.template"), b"old").unwrap();
    std::fs::create_dir_all(sb.home().join("specialists")).unwrap();
    std::fs::write(sb.home().join("specialists/accounting-specialist.specialist"), b"{}").unwrap();
    let legacy = [
        sb.home().join("specialists/accounting-specialist.specialist"),
        templates.join("accounting-specialist.template"),
    ];

    let r = sb.hire("accounting");
    assert_eq!(r["outcome"], "hired");
    assert_eq!(r["legacy"], serde_json::json!(legacy.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>()));
    let info = sb.ok(&["specialist", "info", "accounting"]);
    assert!(info.contains("v0.6 files") && info.contains("accounting-specialist.template"), "{info}");
    let list = sb.json(&["specialist", "list", "--json"]);
    assert_eq!(list["legacy"].as_array().unwrap().len(), 3, "{list:#}");
    assert!(sb.ok(&["specialist", "list"]).contains("cs-fundamentals.template"));

    let f = sb.json(&["specialist", "fire", "accounting", "--json"]);
    assert_eq!(f["name"], "accounting");
    assert_eq!(f["path"], sb.home().join("specialists/accounting").to_string_lossy().as_ref());
    assert!(!sb.home().join("specialists/accounting").exists());
    for p in &legacy {
        assert!(p.exists(), "{} must survive fire", p.display());
    }
    assert!(templates.join("cs-fundamentals.template").exists());
    assert_eq!(entry(&sb.json(&["specialist", "list", "--json"]), "accounting")["hired"], false);

    let err = sb.fails(&["specialist", "ask", "accounting", "What is a trial balance?", "--no-llm"]);
    assert!(err.contains("accounting is not hired"), "{err}");
    let err = sb.fails(&["specialist", "fire", "accounting"]);
    assert!(err.contains("accounting is not hired"), "{err}");

    // Hire again after firing: a fresh pack.
    assert_eq!(sb.hire("accounting")["outcome"], "hired");
    let out = sb.ok(&["specialist", "fire", "accounting"]);
    assert!(out.starts_with("Fired accounting: removed its knowledge pack"), "{out}");
}

/// A one-shot OpenAI-compatible server on 127.0.0.1: answers every chat request with `reply`
/// and keeps the request bodies.
fn mock_llm(reply: &str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let body = serde_json::json!({
        "choices": [{"message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}]
    })
    .to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut req = vec![0u8; len];
            let _ = reader.read_exact(&mut req);
            seen.lock().unwrap().push(String::from_utf8_lossy(&req).into_owned());
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, bodies)
}

#[test]
fn ask_uses_the_llm_configured_in_llm_like_sage_ask() {
    let sb = Sandbox::new();
    sb.hire("software-engineer");
    let (url, bodies) = mock_llm("A hash table stores key-value pairs with average O(1) lookup [1].");
    std::fs::write(
        sb.home().join("config.toml"),
        format!("[llm]\nprovider = \"openai-compatible\"\nbase_url = \"{url}/v1\"\nmodel = \"mock-model\"\n"),
    )
    .unwrap();

    let a = sb.json(&["specialist", "ask", "software-engineer", "What is a hash table?", "--json"]);
    assert_eq!(a["mode"], "generated", "{a:#}");
    assert_eq!(a["answer"], "A hash table stores key-value pairs with average O(1) lookup [1].");
    assert_eq!(a["citations"][0]["source"], "specialist:software-engineer");
    assert!(a["engine"].as_str().unwrap().contains("mock-model"), "{a:#}");
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one LLM call");
    let req: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(req["model"], "mock-model");
    let prompt = req["messages"].to_string();
    assert!(prompt.contains("A hash table (hash map) stores key-value pairs"), "the pack's fact is the source: {prompt}");
    assert!(prompt.contains("What is a hash table?"), "{prompt}");

    // An off-domain question abstains without calling the LLM; --no-llm never calls it.
    let a = sb.json(&["specialist", "ask", "software-engineer", "Mongolian yak cheese recipes", "--json"]);
    assert_eq!(a["mode"], "abstained", "{a:#}");
    let a = sb.json(&["specialist", "ask", "software-engineer", "What is a hash table?", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert_eq!(bodies.lock().unwrap().len(), 1, "no further LLM calls");
}
