//! The Memory Cube's CLI in a `cube` build (A3): `sage dream --json` prints exactly one JSON
//! object and runs offline, plain output is byte-identical with cube files present and after a
//! dream, `knowledge.bin` is untouched, dreams are idempotent, and the `--cube*` flags are wired.
//! Same sandbox discipline as `cli_learn_ask.rs`: `HOME` = `SAGE_HOME` = a temp dir with
//! `.sage -> .`, the hash:v1 embedder, `[llm] provider = "none"`, Ollama at a closed port.
#![cfg(feature = "cube")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-cube-cli-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        // Research arms run with the product's corrections off, so plain output is v0.7's (A0).
        std::fs::write(dir.path().join("config.toml"), "[llm]\nprovider = \"none\"\n\n[memory]\ncorrections = false\n").unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        for i in 0..30 {
            std::fs::write(docs.join(format!("filler-{i:02}.txt")), format!("Tomatoes and compost in bed {i} need water before the frost.\n")).unwrap();
        }
        std::fs::write(
            docs.join("board.md"),
            "# Board minutes\n\n## Budget\n\nHugo Brannigan, the finance director of Larkspur, signed the annual budget on Tuesday.\n\n\
             ## Travel\n\nTravel for the board is booked through Larkspur.\n",
        )
        .unwrap();
        std::fs::write(docs.join("news.txt"), "Hugo is training hard for the Kestrel marathon this October with the running club.\n").unwrap();
        std::fs::write(docs.join("ops.txt"), "The Kestrel gateway for the running club listens on port 8443 behind the north firewall proxy.\n").unwrap();
        Sandbox { dir }
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn docs(&self) -> Vec<String> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.home().join("docs")).unwrap().map(|e| e.unwrap().path()).collect();
        v.sort();
        v.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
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
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("sage {args:?}: not one JSON value ({e}):\n{out}"))
    }

    fn learn(&self, extra: &[&str]) {
        let docs = self.docs();
        let mut args = vec!["learn", "--embedder", "hash:v1", "--json"];
        args.extend(extra);
        args.extend(docs.iter().map(String::as_str));
        self.ok(&args);
    }

    /// `sage dream --json` with every proxy variable pointing at an unroutable address.
    fn dream(&self, extra: &[&str]) -> (Value, String) {
        let mut args = vec!["dream", "--json"];
        args.extend(extra);
        let mut cmd = self.cmd(&args);
        for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            cmd.env(v, "http://10.255.255.1:9");
        }
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "dream failed: {stderr}\n{stdout}");
        let mut it = serde_json::Deserializer::from_str(&stdout).into_iter::<Value>();
        let v = it.next().expect("one JSON value").expect("valid JSON");
        assert!(it.next().is_none(), "exactly one JSON object on stdout:\n{stdout}");
        assert!(v.is_object());
        (v, stderr)
    }
}

const QUERIES: [&str; 3] = ["Which race does the finance director of Larkspur do?", "compost frost", "Kestrel gateway port"];

fn plain_outputs(sb: &Sandbox) -> Vec<(String, Value)> {
    QUERIES
        .iter()
        .map(|q| {
            let text = sb.ok(&["search", q]);
            let mut j = sb.json(&["search", q, "--json"]);
            j["elapsed_ms"] = Value::from(0);
            (text, j)
        })
        .collect()
}

#[test]
fn dream_json_is_one_object_offline_deterministic_and_leaves_plain_output_alone() {
    let sb = Sandbox::new();
    sb.learn(&[]);
    let before = plain_outputs(&sb);
    let kb = std::fs::read(sb.home().join("knowledge.bin")).unwrap();
    let (d1, stderr) = sb.dream(&[]);
    assert_eq!(d1["dream"], 1);
    assert_eq!(d1["offline"], true);
    assert!(stderr.contains("Dream 1:"), "the human digest goes to stderr: {stderr}");
    assert!(d1["bridges"]["made"].as_u64().unwrap() >= 1, "{d1}");
    assert_eq!(std::fs::read(sb.home().join("knowledge.bin")).unwrap(), kb, "I1");
    assert_eq!(plain_outputs(&sb), before, "I2: plain output after a dream");
    // Idempotent.
    let (d2, _) = sb.dream(&[]);
    assert_eq!(d2["dream"], 2);
    assert_eq!(d2["bridges"]["set_hash"], d1["bridges"]["set_hash"]);
    assert_eq!(d2["bridges"]["new"], 0);
    assert_eq!(d2["bridges"]["removed"], 0);
    // learn --cube writes cube.index.bin; plain output is still the same, and the dream's I11
    // check agrees with the persisted index.
    sb.learn(&["--cube"]);
    assert!(sb.home().join("cube.index.bin").exists());
    assert_eq!(plain_outputs(&sb), before, "I2: plain output with cube files present");
    let (d3, _) = sb.dream(&[]);
    assert_eq!(d3["extractor"]["index_check"]["equal"], true);
    assert_eq!(d3["bridges"]["set_hash"], d1["bridges"]["set_hash"]);
    // --no-bridges (the NULL arm).
    let (d4, _) = sb.dream(&["--no-bridges"]);
    assert_eq!(d4["bridges"]["enabled"], false);
    assert_eq!(d4["bridges"]["made"], 0);
    // status --json reports the cube.
    let st = sb.json(&["status", "--json"]);
    assert_eq!(st["cube"]["dreams"], 4);
}

#[test]
fn cube_flags_are_wired() {
    let sb = Sandbox::new();
    sb.learn(&["--cube"]);
    let r = sb.json(&["remember", "--cube", "--json", "The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy."]);
    assert!(r["cube"]["concepts"].as_u64().unwrap() > 0, "{r}");
    for arm in ["corr", "bridge", "bridge-corr"] {
        let v = sb.json(&["search", "Kestrel gateway port", "--json", "--cube", "--cube-arm", arm, "--cube-trace"]);
        assert_eq!(v["cube"]["arm"], arm);
        let h = &v["hits"][0];
        assert!(h["chunk_id"].is_u64() && h.get("rerank_score").is_some(), "{v}");
        for k in ["query", "confidence", "hits", "elapsed_ms"] {
            assert!(v.get(k).is_some(), "a superset of the plain contract: {k}");
        }
    }
    let v = sb.json(&["search", "Kestrel gateway port", "--json", "--cube", "--cube-gate", "tight"]);
    assert_eq!(v["cube"]["gate"], "tight");
    let a = sb.json(&["ask", "Kestrel gateway port", "--json", "--no-record", "--no-llm", "--cube", "--cube-arm", "corr"]);
    assert_eq!(a["retrieval"]["cube"]["arm"], "corr");
    // --cube-* needs --cube; an unknown arm is rejected.
    assert!(!sb.run(&["search", "x", "--cube-arm", "corr"]).status.success());
    assert!(!sb.run(&["search", "x", "--cube", "--cube-arm", "full"]).status.success());
    assert!(!sb.run(&["dream", "--bridge-verify", "llm"]).status.success(), "--bridge-verify llm needs --llm");
    // The v0.6 grid dream moved behind --grid, and is research code (`--features research`).
    let g = sb.run(&["dream", "--grid", "--show"]);
    if cfg!(feature = "research") {
        assert!(g.status.success(), "{}", String::from_utf8_lossy(&g.stderr));
    } else {
        assert_eq!(g.status.code(), Some(2), "{}", String::from_utf8_lossy(&g.stderr));
        assert!(String::from_utf8_lossy(&g.stderr).contains("--features research"));
    }
}

/// Every arm of `eval/research/cube-variants-a5.json` (A5, §20.4) runs through the real CLI:
/// learn, remember, dream (for the dream arms), search and ask with exactly its flags, and the
/// search reports the arm and gate the flags name.
#[test]
fn every_a5_variant_runs_with_its_flags() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("eval/research/cube-variants-a5.json");
    let map: serde_json::Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let expected = [
        "a5-corr",
        "a5-bridge",
        "a5-bridge-corr",
        "a5-null",
        "a5-bridge-tight",
        "a5-bridge-corr-tight",
    ];
    assert_eq!(map.keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>(), expected.into_iter().collect());
    let flags = |v: &Value, k: &str| -> Vec<String> {
        v.get(k).and_then(Value::as_array).map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect()).unwrap_or_default()
    };
    for (name, v) in &map {
        let sb = Sandbox::new();
        let learn = flags(v, "learn");
        sb.learn(&learn.iter().map(String::as_str).collect::<Vec<_>>());
        let mut remember = vec!["remember".to_string(), "--json".into()];
        remember.extend(flags(v, "remember"));
        remember.push("The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy.".into());
        let r = sb.json(&remember.iter().map(String::as_str).collect::<Vec<_>>());
        let a5_corr = learn.windows(2).any(|w| w == ["--cube-corr", "a5"]);
        if a5_corr {
            assert_eq!(r["cube"]["detector"], 2, "{name}: {r}");
        }
        if name != "a5-corr" {
            let dream = flags(v, "dream");
            let (d, _) = sb.dream(&dream.iter().map(String::as_str).collect::<Vec<_>>());
            assert_eq!(d["corrections"]["detector"], if dream.contains(&"a5".to_string()) { 2 } else { 1 }, "{name}: {d}");
        }
        let search = flags(v, "search");
        let mut args = vec!["search", "Kestrel gateway port", "--json"];
        args.extend(search.iter().map(String::as_str));
        let s = sb.json(&args);
        let arm = &search[search.iter().position(|x| x == "--cube-arm").unwrap() + 1];
        assert_eq!(s["cube"]["arm"], arm.as_str(), "{name}");
        let gate = search.iter().position(|x| x == "--cube-gate").map(|i| search[i + 1].clone()).unwrap_or_else(|| "registered".into());
        assert_eq!(s["cube"]["gate"], gate.as_str(), "{name}");
        assert_eq!(s["cube"]["detector"], if a5_corr { 2 } else { 1 }, "{name}");
        let ask = flags(v, "ask");
        let mut args = vec!["ask", "Kestrel gateway port", "--json", "--no-record", "--no-llm"];
        args.extend(ask.iter().map(String::as_str));
        let a = sb.json(&args);
        assert_eq!(a["retrieval"]["cube"]["arm"], arm.as_str(), "{name}");
    }
}

#[test]
fn cube_corr_and_the_a5_gates_are_wired_and_cube_review_lists_records() {
    let sb = Sandbox::new();
    sb.learn(&["--cube", "--cube-corr", "a5"]);
    std::thread::sleep(std::time::Duration::from_millis(1100)); // learned_at has 1 s resolution
    sb.json(&["remember", "--cube", "--cube-corr", "a5", "--json", "The Kestrel gateway for the running club now listens on port 9443 behind the north firewall proxy."]);
    let r = sb.json(&["cube", "review", "--json", "--text"]);
    assert_eq!(r["index"]["detector"], 2, "{r}");
    let recs = r["records"].as_array().unwrap();
    assert!(recs.iter().any(|x| x["detector"] == 2 && x["vtype"] == "port" && x["status"] == "confirmed"), "{r}");
    assert!(sb.ok(&["cube", "review"]).contains("supersession record"));
    // Two dreams with --cube-corr a5 report the same records and bridge set, and leave plain
    // output and knowledge.bin alone (I1, I2).
    let before = plain_outputs(&sb);
    let kb = std::fs::read(sb.home().join("knowledge.bin")).unwrap();
    let (d1, _) = sb.dream(&["--cube-corr", "a5"]);
    let (d2, _) = sb.dream(&["--cube-corr", "a5"]);
    assert_eq!(d1["offline"], true);
    assert_eq!(d1["corrections"]["detector"], 2);
    assert_eq!(d1["bridges"]["set_hash"], d2["bridges"]["set_hash"]);
    assert_eq!(d1["corrections"]["found_by_dream"], d2["corrections"]["found_by_dream"]);
    assert_eq!(d2["corrections"]["new_since_last"], 0);
    assert_eq!(std::fs::read(sb.home().join("knowledge.bin")).unwrap(), kb, "I1");
    assert_eq!(plain_outputs(&sb), before, "I2: plain output after --cube-corr a5 dreams");
    for g in ["a5", "a5-tight"] {
        let v = sb.json(&["search", "Kestrel gateway port", "--json", "--cube", "--cube-arm", "bridge", "--cube-gate", g]);
        assert_eq!(v["cube"]["gate"], g);
    }
    // --cube-corr needs --cube on learn and remember; an unknown detector is rejected.
    assert!(!sb.run(&["remember", "--cube-corr", "a5", "x"]).status.success());
    assert!(!sb.run(&["dream", "--cube-corr", "a4"]).status.success());
    assert!(!sb.run(&["search", "x", "--cube", "--cube-gate", "a6"]).status.success());
}
