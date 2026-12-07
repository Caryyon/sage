//! Corrections through the real `sage` binary: on by default with detector v4 (CORR8, amendment
//! A8), and turned off with `[memory] corrections = false` (no index written by `learn`, search
//! output byte for byte the plain run's, `sage dream` reporting candidates, the status line).
//! v0.8's detector v2 (CORR5, `corrections_detector = "v2"`): learning a correction, the notes in
//! `search` and `ask`, `status`, and `sage dream` (exactly one JSON object, offline,
//! deterministic, idempotent, `knowledge.bin` untouched). Same sandbox discipline as
//! `cli_learn_ask.rs`: `HOME` = `SAGE_HOME` = a temp dir with `.sage -> .`, the hash:v1 embedder,
//! `[llm] provider = "none"`, Ollama at a closed port.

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
/// The config section that turns v0.8's corrections on (CORR5, detector v2).
const ON: &str = "\n[memory]\ncorrections = true\ncorrections_detector = \"v2\"\n";
/// The config section that turns corrections off (they are on by default).
const OFF: &str = "\n[memory]\ncorrections = false\n";
/// Corrections off, with v0.8's detector named, which `sage dream` then runs.
const OFF_V2: &str = "\n[memory]\ncorrections = false\ncorrections_detector = \"v2\"\n";

impl Sandbox {
    fn new(config: &str) -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v08-cli-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        let sb = Sandbox { dir };
        sb.set_config(config);
        let dir = &sb.dir;
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        for i in 0..8 {
            std::fs::write(docs.join(format!("garden-{i}.txt")), format!("Tomatoes and compost in bed {i} need water before the frost.\n")).unwrap();
        }
        std::fs::write(docs.join("gateway.md"), GATEWAY).unwrap();
        sb
    }

    /// `config.toml`: no LLM, plus `config` (e.g. [`ON`]).
    fn set_config(&self, config: &str) {
        std::fs::write(self.path("config.toml"), format!("[llm]\nprovider = \"none\"\n{config}")).unwrap();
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
    let sb = Sandbox::new(ON);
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
    let sb = Sandbox::new(ON);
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
    assert_eq!(d1["corrections"]["enabled"], true);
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
    assert!(human.contains("Corrections: 1 newer passage updates an older one; search ranks it above"), "{human}");
    assert!(human.contains("updates Kestrel gateway: “The Kestrel gateway now listens on port 9443"), "{human}");
    assert!(!human.contains("SAGE noticed") && !human.contains("Corrections are off"), "{human}");
}

/// `sage search` as people and scripts see it: the human output, and the JSON without its
/// timing (`elapsed_ms`).
fn search_outputs(sb: &Sandbox) -> (String, Value) {
    let human = sb.ok(&["search", QUERY]);
    let mut json = sb.json(&["search", QUERY, "--json"]);
    json.as_object_mut().unwrap().remove("elapsed_ms");
    (human, json)
}

#[test]
fn with_corrections_off_learn_writes_no_index_and_search_is_the_plain_runs() {
    // corrections = false (v0.8's detector named, for the dream).
    let sb = Sandbox::new(OFF_V2);
    let report = sb.learn_with_correction();
    assert!(report.get("corrections").is_none(), "no corrections work when learning: {report:#}");
    assert!(!sb.path("cube.index.bin").exists() && !sb.path("cube.bin").exists(), "learn builds no index");
    sb.json(&["remember", "--json", "The north proxy in front of the Kestrel gateway is looked after by the network team."]);
    assert!(!sb.path("cube.index.bin").exists(), "remember builds no index either");

    // The v0.7-style plain run: no corrections file exists, nothing can be applied.
    let (plain_human, plain_json) = search_outputs(&sb);
    let hits = plain_json["hits"].as_array().unwrap();
    assert!(hits.iter().any(|h| h["text"].as_str().unwrap().contains("8443")), "{plain_json:#}");
    assert!(hits.iter().any(|h| h["text"].as_str().unwrap().contains("9443")), "{plain_json:#}");
    assert!(hits.iter().all(|h| h.get("superseded_by").is_none()), "{plain_json:#}");
    assert!(!plain_human.contains('↳') && !plain_human.contains('↑'), "{plain_human}");

    let config = sb.path("config.toml");
    let st = sb.ok(&["status"]);
    let off_line = format!(
        "Corrections:      off — enable with [memory] corrections = true in {}\n",
        config.display()
    );
    assert!(st.contains(&off_line), "{st}");
    let sj = sb.json(&["status", "--json"]);
    assert_eq!((sj["corrections"]["enabled"].as_bool(), sj["corrections"]["active"].as_bool()), (Some(false), Some(false)));

    // `sage dream` works with corrections off: it builds the index, runs the store-wide pass and
    // reports what it found as candidates that don't affect search.
    let kb = std::fs::read(sb.path("knowledge.bin")).unwrap();
    let human = sb.ok(&dream(false));
    assert!(human.starts_with("Dream 1:"), "{human}");
    assert!(human.contains("\nSAGE noticed 1 place where newer information may update older information:\n"), "{human}");
    assert!(
        human.contains(") may update Kestrel gateway: “The Kestrel gateway now listens on port 9443")
            && human.contains("(earlier: “The Kestrel gateway listens on port 8443"),
        "the pair, both sentences: {human}"
    );
    assert!(
        human.ends_with(&format!(
            "Corrections are off: this candidate doesn't affect search until you set [memory] corrections = true in {}.\n",
            config.display()
        )),
        "{human}"
    );
    assert!(!human.contains("search ranks"), "{human}");
    assert!(sb.path("cube.index.bin").exists() && sb.path("cube.bin").exists());
    assert_eq!(std::fs::read(sb.path("knowledge.bin")).unwrap(), kb, "the dream never writes knowledge.bin");
    let d = sb.json(&dream(true));
    assert_eq!(d["dream"], 2);
    assert_eq!(d["corrections"]["enabled"], false);
    assert_eq!(d["corrections"]["confirmed"], 1, "{d:#}");
    assert_eq!(d["params_hash"], "f19d411e95325ef6");

    // Nothing in search changed: byte for byte the plain run, although a supersession is recorded.
    assert_eq!(search_outputs(&sb), (plain_human.clone(), plain_json.clone()), "search ignores the candidates");
    let a = sb.json(&["ask", QUERY, "--json", "--no-llm", "--no-record"]);
    assert!(a["retrieval"]["hits"].as_array().unwrap().iter().all(|h| h.get("superseded_by").is_none()), "{a:#}");
    assert!(sb.ok(&["status"]).contains(&off_line));

    // Turned on, search uses what the dream found (the fixture does exercise corrections).
    sb.set_config(ON);
    let (on_human, on_json) = search_outputs(&sb);
    assert_ne!(on_json, plain_json);
    assert!(on_json["hits"].as_array().unwrap().iter().any(|h| h.get("superseded_by").is_some()), "{on_json:#}");
    assert!(on_human.contains("↳ newer information in ["), "{on_human}");
    assert!(sb.ok(&["status"]).contains("Corrections:      on — 1 supersession recorded"));
    // And off again: the plain run once more.
    sb.set_config(OFF_V2);
    assert_eq!(search_outputs(&sb), (plain_human, plain_json));
}

#[test]
fn by_default_corrections_are_on_with_detector_v4() {
    // No [memory] section: corrections on, detector v4, the query-aware application.
    let sb = Sandbox::new("");
    let report = sb.learn_with_correction();
    assert_eq!((report["corrections"]["detector"].as_u64(), report["corrections"]["new_confirmed"].as_u64()), (Some(4), Some(1)), "{report:#}");
    assert!(sb.path("cube.index.bin").exists());
    let v = sb.json(&["search", QUERY, "--json"]);
    let hits = v["hits"].as_array().unwrap();
    let new = hits.iter().position(|h| h["text"].as_str().unwrap().contains("9443")).unwrap();
    let old = hits.iter().position(|h| h["text"].as_str().unwrap().contains("8443")).unwrap();
    assert!(new < old, "{v:#}");
    assert!(hits[old]["superseded_by"]["statement"].as_str().unwrap().contains("now listens on port 9443"), "{v:#}");
    let st = sb.ok(&["status"]);
    assert!(st.contains("Corrections:      on — 1 supersession recorded"), "{st}");
    let sj = sb.json(&["status", "--json"]);
    assert_eq!((sj["corrections"]["detector"].as_u64(), sj["corrections"]["application"].as_str()), (Some(4), Some("query-aware")));
    assert_eq!(sj["corrections"]["params_hash"], "c66b924fc88f790d");
}

/// Rewrite `cube.index.bin` as SAGE wrote it before it recorded the embedder its records and
/// statement vectors were computed with (format 3, no `CEMB`).
fn index_as_format_3(sb: &Sandbox) {
    use sage::corrections::format;
    let p = sb.path("cube.index.bin");
    let f = format::read_file::<sage::corrections::index::IndexHeader>(&p, format::INDEX_MAGIC).unwrap().unwrap();
    assert_eq!((f.version, f.section(&format::CEMB).is_some()), (4, true));
    let sections: Vec<(format::Tag, Vec<u8>)> =
        f.sections.iter().filter(|(t, _)| **t != format::CEMB).map(|(t, b)| (*t, b.clone())).collect();
    std::fs::write(&p, format::encode_file(format::INDEX_MAGIC, format::FORMAT_V3, &f.header, &sections)).unwrap();
}

#[test]
fn an_index_that_names_no_embedder_is_out_of_date_in_status_and_rebuilt_by_learn() {
    // The default (detector v4), with `cube.index.bin` as SAGE wrote it before it recorded the
    // embedder its records and statement vectors were computed with (format 3, no `CEMB`).
    let sb = Sandbox::new("");
    sb.learn_with_correction();
    let marked = |sb: &Sandbox| {
        sb.json(&["search", QUERY, "--json"])["hits"].as_array().unwrap().iter().any(|h| h.get("superseded_by").is_some())
    };
    assert!(marked(&sb));
    index_as_format_3(&sb);
    let st = sb.ok(&["status"]);
    assert!(
        st.contains(
            "Corrections:      on, not applied: the corrections index is out of date (written before SAGE recorded which \
             embedder found its records; the store uses hash:v1); `sage dream` rebuilds it, as does the next `sage learn`\n"
        ),
        "{st}"
    );
    let sj = sb.json(&["status", "--json"]);
    assert_eq!((sj["corrections"]["active"].as_bool(), sj["corrections"]["supersessions"].as_u64()), (Some(false), Some(0)));
    assert!(sj["corrections"]["out_of_date"].as_str().unwrap().starts_with("written before SAGE recorded"), "{sj:#}");
    assert!(!marked(&sb), "its records act on no search");
    assert!(!sb.ok(&["search", QUERY]).contains("newer information"));

    // The next learn, even with nothing new to learn, checks every passage again.
    let r = sb.json(&["learn", "--json", sb.path("update.md").to_str().unwrap()]);
    assert_eq!((r["unchanged"].as_u64(), r["corrections"]["confirmed"].as_u64()), (Some(1), Some(1)), "{r:#}");
    assert!(r["corrections"]["out_of_date"].as_str().is_some(), "{r:#}");
    assert!(sb.ok(&["status"]).contains("Corrections:      on — 1 supersession recorded"));
    assert!(sb.json(&["status", "--json"])["corrections"].get("out_of_date").is_none());
    assert!(marked(&sb));
}

#[test]
fn reindex_to_the_stores_own_embedder_rebuilds_an_out_of_date_index() {
    let sb = Sandbox::new("");
    sb.learn_with_correction();
    let marked = |sb: &Sandbox| {
        sb.json(&["search", QUERY, "--json"])["hits"].as_array().unwrap().iter().any(|h| h.get("superseded_by").is_some())
    };
    // A current index: nothing to do.
    assert_eq!(sb.ok(&["reindex", "--embedder", "hash:v1"]), "The knowledge store already uses hash:v1; nothing to do.\n");
    index_as_format_3(&sb);
    assert!(!marked(&sb));
    // Out of date: nothing to re-embed (and nothing to confirm), but the index is rebuilt.
    let out = sb.ok(&["reindex", "--embedder", "hash:v1"]);
    assert_eq!(
        out,
        "The knowledge store already uses hash:v1; nothing to re-embed.\n\
         Corrections: the index was rebuilt with hash:v1: 10 passages checked again, 1 supersession recorded.\n",
        "{out}"
    );
    assert!(sb.ok(&["status"]).contains("Corrections:      on — 1 supersession recorded"));
    assert!(marked(&sb));
    // With corrections off it stays out of date.
    index_as_format_3(&sb);
    sb.set_config(OFF);
    assert_eq!(sb.ok(&["reindex", "--embedder", "hash:v1"]), "The knowledge store already uses hash:v1; nothing to do.\n");
}

#[test]
fn the_grid_dream_is_research_only() {
    let sb = Sandbox::new(OFF);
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
