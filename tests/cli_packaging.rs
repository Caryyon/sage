//! v0.7 packaging and honesty checks on the real binaries: the version in `sage version` and
//! `--help`, usage errors for `-k 0` / `--limit 0`, files with no text reported as skipped,
//! the hint after an LLM failure, the `status` line for a v0.6 store, `sage model` in a
//! build without `embedded-llm`, the opt-in node stats beacon, and a default `sage-node`
//! that never touches `hdc_store.bin`.
//!
//! Each test gets a throwaway data dir (`HOME` = `SAGE_HOME` = a temp dir, with `.sage -> .`),
//! the `hash:v1` embedder, `[llm] provider = "none"` unless a test says otherwise, and Ollama
//! pointed at a closed local port.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v07-pkg-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        std::fs::write(dir.path().join("config.toml"), "[llm]\nprovider = \"none\"\n").unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        Sandbox { dir }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn write_doc(&self, name: &str, text: &str) -> String {
        let p = self.home().join("docs").join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn fixture(&self, name: &str) -> String {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingest").join(name);
        let dst = self.home().join("docs").join(name);
        std::fs::copy(src, &dst).unwrap();
        dst.to_string_lossy().into_owned()
    }

    fn cmd(&self, exe: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(exe);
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

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(env!("CARGO_BIN_EXE_sage-cli"), args).output().expect("run sage")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "sage {args:?} failed ({:?})\nstdout:\n{}\nstderr:\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            stderr(&out)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.ok(args);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("sage {args:?}: not JSON ({e}):\n{out}"))
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn version_and_help_show_the_version() {
    let sb = Sandbox::new();
    let out = sb.ok(&["version"]);
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(format!("sage {VERSION}").as_str()), "{out}");
    let features = lines.next().unwrap_or_default();
    assert!(features.starts_with("build features: "), "{out}");
    assert_eq!(features.contains("embedded-llm"), cfg!(feature = "embedded-llm"), "{out}");
    assert_eq!(features.contains("bundled-models"), cfg!(feature = "bundled-models"), "{out}");
    assert!(VERSION.starts_with("0.7."), "Cargo.toml says {VERSION}");

    assert_eq!(sb.ok(&["--version"]).trim(), format!("sage {VERSION}"));
    for flag in ["--help", "-h"] {
        let help = sb.ok(&[flag]);
        assert_eq!(help.lines().next(), Some(format!("sage {VERSION}").as_str()), "{flag}:\n{help}");
        assert!(help.contains("learn") && help.contains("ask"), "{flag}:\n{help}");
    }
}

#[test]
fn zero_passages_is_a_usage_error() {
    let sb = Sandbox::new();
    let doc = sb.fixture("heron-deploy-guide.md");
    sb.ok(&["learn", "--embedder", "hash:v1", &doc]);
    for args in [
        vec!["ask", "Which port does staging use?", "-k", "0"],
        vec!["search", "staging port", "-n", "0"],
        vec!["search", "staging port", "--limit", "0"],
        vec!["search", "staging port", "--max-results", "0"],
    ] {
        let out = sb.run(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?} is a usage error:\n{}", stderr(&out));
        assert!(stderr(&out).contains("must be at least 1"), "{args:?}: {}", stderr(&out));
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    let out = sb.run(&["ask", "Which port does staging use?", "-k", "-3"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    // 1 is fine.
    let v = sb.json(&["search", "staging port", "-n", "1", "--json"]);
    assert_eq!(v["hits"].as_array().unwrap().len(), 1, "{v:#}");
    let v = sb.json(&["ask", "Which port does staging listen on?", "-k", "1", "--json"]);
    assert_ne!(v["mode"], "abstained", "{v:#}");
}

#[test]
fn files_without_text_are_skipped_and_learn_still_succeeds() {
    let sb = Sandbox::new();
    sb.fixture("heron-deploy-guide.md");
    sb.write_doc("empty.txt", "");
    sb.write_doc("only-script.html", "<html><head><script>track();</script></head><body><script>x()</script></body></html>");
    let docs = sb.home().join("docs").to_string_lossy().into_owned();

    let out = sb.run(&["learn", "--embedder", "hash:v1", &docs]);
    assert_eq!(out.status.code(), Some(0), "an empty file doesn't fail the run:\n{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    for name in ["empty.txt", "only-script.html"] {
        let line = text.lines().find(|l| l.contains(name)).unwrap_or_else(|| panic!("{name} not reported:\n{text}"));
        assert!(line.trim_start().starts_with("skipped") && line.contains("no text"), "{line}");
    }
    assert!(text.contains("1 added") && text.contains("2 skipped") && !text.contains("failed"), "{text}");

    // Again, as JSON: nothing failed, and the next run of the same directory is clean too.
    let r = sb.json(&["learn", &docs, "--json"]);
    assert_eq!((r["unchanged"].as_u64(), r["skipped"].as_u64(), r["failed"].as_u64()), (Some(1), Some(2), Some(0)), "{r:#}");

    // A broken file is still a failure.
    let broken = sb.write_doc("broken.pdf", "not a pdf at all");
    let out = sb.run(&["learn", &broken]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    assert!(stdout(&out).contains("FAILED"), "{}", stdout(&out));
}

#[test]
fn an_llm_failure_says_how_to_answer_without_it() {
    let sb = Sandbox::new();
    let doc = sb.fixture("heron-deploy-guide.md");
    sb.ok(&["learn", "--embedder", "hash:v1", &doc]);
    std::fs::write(
        sb.home().join("config.toml"),
        "[llm]\nprovider = \"openai-compatible\"\nbase_url = \"http://127.0.0.1:9\"\nmodel = \"test-model\"\n",
    )
    .unwrap();
    let out = sb.run(&["ask", "What port does Heron production listen on?"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("LLM failed"), "{err}");
    assert!(err.contains("--no-llm"), "{err}");
    assert!(err.contains("[llm] model") && err.contains("provider = \"none\""), "{err}");
    assert!(err.contains(&sb.home().join("config.toml").display().to_string()), "names the config file: {err}");
    // Following the hint works.
    let v = sb.json(&["ask", "What port does Heron production listen on?", "--no-llm", "--json"]);
    assert_eq!(v["mode"], "extractive", "{v:#}");
}

#[test]
fn status_points_a_v06_store_at_reindex() {
    let sb = Sandbox::new();
    let mut h = sage::hdc::HdcStore::new(384);
    let mut v = vec![0.0f32; 384];
    v[3] = 1.0;
    h.insert(&v, "The night ferry to Corran leaves at 21:40 from pier six.", 0.8);
    h.save(&sb.home().join("hdc_store.bin")).unwrap();
    let out = sb.ok(&["status"]);
    let i = out.find("v0.6 store").unwrap_or_else(|| panic!("{out}"));
    assert!(out[i..].contains("sage reindex"), "{out}");
    assert!(out[i..].contains("fastembed:bge-small-en-v1.5"), "{out}");
    assert!(!sb.home().join("knowledge.bin").exists(), "status never writes");
}

#[test]
#[cfg(not(feature = "embedded-llm"))]
fn sage_model_says_how_to_get_it_in_a_default_build() {
    let sb = Sandbox::new();
    for args in [vec!["model", "list"], vec!["model", "status"], vec!["model", "download", "tinyllama"]] {
        let out = sb.run(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = stderr(&out);
        assert!(err.contains("embedded-llm") && err.contains("cargo build --release --features embedded-llm"), "{err}");
        assert!(err.contains("[llm]"), "points at bring-your-own LLM: {err}");
    }
    assert!(!sb.home().join("model.gguf").exists() && !sb.home().join("models").exists(), "nothing downloaded");
    let help = sb.ok(&["--help"]);
    assert!(!help.lines().any(|l| l.trim_start().starts_with("model ")), "hidden from help:\n{help}");
}

#[test]
fn the_node_stats_beacon_is_opt_in() {
    let sb = Sandbox::new();
    let help = sb.ok(&["node", "start", "--help"]);
    assert!(help.contains("--beacon") && help.contains("off unless given"), "{help}");
    assert!(!help.contains("--no-beacon"), "the old opt-out flag is hidden: {help}");
    let out = sb.run(&["node", "start", "--beacon", "--no-beacon"]);
    assert_eq!(out.status.code(), Some(2), "conflicting flags: {}", stderr(&out));
}

/// A default `sage-node` has no HDC sync: `--help` says so and why, and the binary holds the
/// path that ignores peers' HDC messages but none of the code that sends HDC entries or
/// writes `hdc_store.bin` (identified by the log lines only those paths print).
///
/// (A run-time check isn't possible yet: `sage-node` exits at start-up with "Failed to
/// start networking: transport not started", a separate, older bug.)
#[test]
#[cfg(not(feature = "research"))]
fn the_default_node_has_no_hdc_sync() {
    let sb = Sandbox::new();
    let node = env!("CARGO_BIN_EXE_sage-node");
    let help = stdout(&sb.cmd(node, &["--help"]).output().unwrap());
    assert!(help.contains("HDC knowledge sync is off in this build"), "{help}");
    assert!(help.contains("raw text") && help.contains("privacy redesign"), "{help}");

    let bin = std::fs::read(node).unwrap();
    let bin = String::from_utf8_lossy(&bin);
    assert!(bin.contains("HDC sync is off in this build"), "the ignore path is compiled in");
    for research_only in [" entries merged (dim=", "HDC store saved (", " HDC entries to ", "HDC store: not found"] {
        assert!(!bin.contains(research_only), "{research_only:?} is in the default sage-node");
    }
}

