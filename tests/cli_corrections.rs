//! Corrections through the real `sage` binary (v0.8): learning a correction, the notes in
//! `search` and `ask`, `status`, `[memory] corrections = false`, and `sage dream` (exactly one
//! JSON object, offline, deterministic, idempotent, `knowledge.bin` untouched). Same sandbox
//! discipline as `cli_learn_ask.rs`: `HOME` = `SAGE_HOME` = a temp dir with `.sage -> .`, the
//! hash:v1 embedder, `[llm] provider = "none"`, Ollama at a closed port.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Sandbox {
    dir: tempfile::TempDir,
}

/// `sage dream [--json]`: in a research build (`--features cube`) the product's dream is
/// `--product` (plain `sage dream` is the research dream there).
fn dream(json: bool) -> Vec<&'static str> {
    let mut v = vec!["dream"];
    if cfg!(feature = "cube") {
        v.push("--product");
    }
    if json {
        v.push("--json");
    }
    v
}

const GATEWAY: &str = "# Kestrel gateway\n\n## Access\n\nThe Kestrel gateway listens on port 8443 behind the north proxy for the admin console.\n";
const UPDATE: &str = "# Kestrel gateway\n\n## Access\n\nThe Kestrel gateway now listens on port 9443 behind the north proxy for the admin console.\n";
const QUERY: &str = "Which port does the Kestrel gateway admin console listen on?";

impl Sandbox {
    fn new(config: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v08-cli-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        std::fs::write(dir.path().join("config.toml"), format!("[llm]\nprovider = \"none\"\n{config}")).unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        for i in 0..8 {
            std::fs::write(docs.join(format!("garden-{i}.txt")), format!("Tomatoes and compost in bed {i} need water before the frost.\n")).unwrap();
        }
        std::fs::write(docs.join("gateway.md"), GATEWAY).unwrap();
        Sandbox { dir }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home().join(name)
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
        // Offline: any network access would go to an unroutable proxy.
        for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            cmd.env(v, "http://10.255.255.1:9");
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().expect("run sage")
    }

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
        let mut it = serde_json::Deserializer::from_str(&out).into_iter::<Value>();
        let v = it.next().expect("one JSON value").unwrap_or_else(|e| panic!("sage {args:?}: not JSON ({e}):\n{out}"));
        assert!(it.next().is_none(), "exactly one JSON value on stdout:\n{out}");
        v
    }

    /// Learn the documents, then (in a later second: `learned_at` has a resolution of one
    /// second) the correction.
    fn learn_with_correction(&self) -> Value {
        let docs = self.path("docs");
        self.json(&["learn", "--embedder", "hash:v1", "--json", docs.to_str().unwrap()]);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(self.path("update.md"), UPDATE).unwrap();
        self.json(&["learn", "--json", self.path("update.md").to_str().unwrap()])
    }
}

#[test]
fn a_learned_correction_is_marked_in_search_ask_and_status() {
    let sb = Sandbox::new("");
    let report = sb.learn_with_correction();
    assert_eq!(report["corrections"]["new_confirmed"], 1, "{report:#}");
    assert!(sb.path("cube.index.bin").exists());

    let v = sb.json(&["search", QUERY, "--json"]);
    let hits = v["hits"].as_array().unwrap();
    let new = hits.iter().position(|h| h["text"].as_str().unwrap().contains("9443")).unwrap();
    let old = hits.iter().position(|h| h["text"].as_str().unwrap().contains("8443")).unwrap();
    assert!(new < old, "{v:#}");
    let sb_json = &hits[old]["superseded_by"];
    assert_eq!(sb_json["chunk_id"], hits[new]["chunk_id"]);
    assert_eq!(sb_json["rank"], new + 1);
    assert!(sb_json["source"].as_str().unwrap().ends_with("update.md"));
    assert!(sb_json["statement"].as_str().unwrap().contains("now listens on port 9443"));

    let text = sb.ok(&["search", QUERY]);
    assert!(
        text.contains(&format!("↳ newer information in [{}] Kestrel gateway, learned ", new + 1)),
        "the older passage is shown, with a note naming the newer one:\n{text}"
    );
    assert!(text.contains("updates this: “The Kestrel gateway now listens on port 9443"), "{text}");
    assert!(text.contains("port 8443"), "the older passage is never hidden:\n{text}");

    // `ask` (extractive): a cited older passage carries the same note.
    let a = sb.json(&["ask", QUERY, "--json", "--no-llm", "--no-record"]);
    assert!(a["retrieval"]["hits"].as_array().unwrap().iter().any(|h| h.get("superseded_by").is_some()), "{a:#}");
    let at = sb.ok(&["ask", QUERY, "--no-llm", "--no-record"]);
    if a["citations"].as_array().unwrap().iter().any(|c| c["source"].as_str().unwrap().ends_with("gateway.md")) {
        assert!(at.contains("↳ newer information in "), "{at}");
    }

    let st = sb.ok(&["status"]);
    assert!(st.contains("Corrections:      on — 1 supersession recorded"), "{st}");
    let sj = sb.json(&["status", "--json"]);
    assert_eq!(sj["corrections"]["supersessions"], 1);
    assert_eq!(sj["corrections"]["params_hash"], "f19d411e95325ef6");
}

#[test]
fn dream_prints_one_json_object_offline_and_is_deterministic_and_idempotent() {
    let sb = Sandbox::new("");
    sb.learn_with_correction();
    let kb = std::fs::read(sb.path("knowledge.bin")).unwrap();
    let index = std::fs::read(sb.path("cube.index.bin")).unwrap();
    let out = sb.run(&dream(true));
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(stderr.contains("Dream 1:"), "the human digest goes to stderr: {stderr}");
    let d1: Value = serde_json::from_slice(&out.stdout).expect("exactly one JSON object on stdout");
    assert_eq!(d1["dream"], 1);
    assert_eq!(d1["offline"], true);
    assert_eq!(d1["params_hash"], "f19d411e95325ef6");
    assert_eq!(d1["index"]["check"]["equal"], true);
    assert_eq!(d1["corrections"]["confirmed"], 1);
    let d2 = sb.json(&dream(true));
    assert_eq!(d2["dream"], 2);
    assert_eq!(d2["corrections"]["found_by_dream"], d1["corrections"]["found_by_dream"]);
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    assert_eq!(d2["corrections"]["records"], d1["corrections"]["records"]);
    assert_eq!(std::fs::read(sb.path("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    assert_eq!(std::fs::read(sb.path("cube.index.bin")).unwrap(), index, "a current index is not rewritten");
    // The human digest.
    let human = sb.ok(&dream(false));
    assert!(human.starts_with("Dream 3:"), "{human}");
    assert!(human.contains("updates Kestrel gateway: “The Kestrel gateway now listens on port 9443"), "{human}");
}

#[test]
fn with_corrections_off_learn_writes_no_index_and_search_has_no_notes() {
    let sb = Sandbox::new("\n[memory]\ncorrections = false\n");
    let report = sb.learn_with_correction();
    assert!(report.get("corrections").is_none(), "{report:#}");
    assert!(!sb.path("cube.index.bin").exists());
    let v = sb.json(&["search", QUERY, "--json"]);
    assert!(v["hits"].as_array().unwrap().iter().all(|h| h.get("superseded_by").is_none()));
    assert!(!sb.ok(&["search", QUERY]).contains("↳"));
    assert!(sb.ok(&["status"]).contains("Corrections:      off ([memory] corrections = false"));
    let d = sb.json(&dream(true));
    assert!(d["dream"].is_null(), "{d}");
    assert!(!sb.path("cube.bin").exists());
}

#[test]
fn the_grid_dream_is_research_only() {
    let sb = Sandbox::new("");
    let out = sb.run(&["dream", "--grid"]);
    if cfg!(feature = "research") {
        return;
    }
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--features research"));
    // An empty store: nothing to dream about, exit 0.
    let d = sb.json(&dream(true));
    assert!(d["dream"].is_null());
}
