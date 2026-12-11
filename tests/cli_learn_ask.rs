//! End-to-end tests of the v0.7 knowledge commands: the real `sage` binary, a throwaway data
//! dir (`HOME` = `SAGE_HOME` = a temp dir, with `.sage -> .` like the eval sandbox), the
//! `hash:v1` embedder (no model downloads), `[llm] provider = "none"` unless a test says
//! otherwise, and Ollama pointed at a closed local port.
//!
//! Documents come from `tests/fixtures/ingest` (Markdown, text, HTML, PDF), copied into the
//! temp dir so tests can change them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("sage-v07-cli-").tempdir().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), dir.path().join(".sage")).unwrap();
        std::fs::write(dir.path().join("config.toml"), "[llm]\nprovider = \"none\"\n").unwrap();
        let docs = dir.path().join("docs");
        std::fs::create_dir(&docs).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingest");
        for f in ["heron-deploy-guide.md", "lab-move-memo.txt", "quarry-hill-choir.html", "oven-care-guide.pdf"] {
            std::fs::copy(fixtures.join(f), docs.join(f)).unwrap();
        }
        Sandbox { dir }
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

    fn learn_all(&self) -> Value {
        let docs: Vec<String> = ["heron-deploy-guide.md", "lab-move-memo.txt", "quarry-hill-choir.html", "oven-care-guide.pdf"]
            .iter()
            .map(|f| self.doc(f).to_string_lossy().into_owned())
            .collect();
        let mut args = vec!["learn", "--embedder", "hash:v1", "--json"];
        args.extend(docs.iter().map(String::as_str));
        self.json(&args)
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
    k.sort();
    k
}

fn top_hit_text(v: &Value) -> String {
    v["hits"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// Every hit of a search result whose text contains `needle`.
fn hits_containing<'a>(v: &'a Value, needle: &str) -> Vec<&'a Value> {
    v["hits"].as_array().unwrap().iter().filter(|h| h["text"].as_str().unwrap().contains(needle)).collect()
}

fn assert_search_contract(v: &Value) {
    assert_eq!(keys(v), ["confidence", "elapsed_ms", "hits", "query"], "{v}");
    assert!(["high", "medium", "low", "none"].contains(&v["confidence"].as_str().unwrap()), "{v}");
    assert!(v["elapsed_ms"].is_u64());
    for (i, h) in v["hits"].as_array().unwrap().iter().enumerate() {
        let mut k = keys(h);
        k.retain(|x| x != "superseded_by");
        assert_eq!(k, ["chunk_id", "heading_path", "rank", "relevance", "score", "source", "text", "title"], "{h}");
        assert_eq!(h["rank"].as_u64(), Some(i as u64 + 1), "ranks are 1..n in order");
        assert!(h["heading_path"].is_array() && h["score"].is_number());
        assert!(["high", "medium", "low", "none"].contains(&h["relevance"].as_str().unwrap()));
    }
}

#[test]
fn learn_four_formats_then_search_and_ask() {
    let sb = Sandbox::new();
    let report = sb.learn_all();
    assert_eq!(report["added"], 4, "{report:#}");
    assert_eq!(report["failed"], 0);
    assert_eq!(report["embedder"], "hash:v1");
    assert_eq!(report["store"]["sources"], 4);
    let formats: Vec<&str> = report["files"].as_array().unwrap().iter().map(|f| f["outcome"].as_str().unwrap()).collect();
    assert_eq!(formats, ["added"; 4]);

    // An exact term from each format.
    for (query, needle, file) in [
        ("BL-7741", "BL-7741", "oven-care-guide.pdf"),
        ("7411", "7411", "heron-deploy-guide.md"),
        ("extension 4471", "4471", "lab-move-memo.txt"),
        ("Hollis Penrose", "Hollis Penrose", "quarry-hill-choir.html"),
    ] {
        let v = sb.json(&["search", query, "--json", "--limit", "3"]);
        assert_search_contract(&v);
        assert_eq!(v["query"], query);
        assert!(v["hits"].as_array().unwrap().len() <= 3);
        assert!(top_hit_text(&v).contains(needle), "{query}: {v:#}");
        assert!(v["hits"][0]["source"].as_str().unwrap().ends_with(file), "{query}: {v:#}");
        assert_ne!(v["confidence"], "none", "{query}");
    }
    // `text` is the whole chunk, not a snippet.
    let v = sb.json(&["search", "Production port", "--json"]);
    let h = hits_containing(&v, "7411")[0];
    assert!(h["text"].as_str().unwrap().contains("Deploys need an approved change ticket"), "{h}");
    assert_eq!(h["heading_path"], serde_json::json!(["Environments", "Production"]));

    // Human output: title › heading, path, and a snippet around the term.
    let out = sb.ok(&["search", "service contract BL-7741"]);
    assert!(out.contains("Harbour Light Bakery Oven Care Guide › Faults and Contacts"), "{out}");
    assert!(out.contains(&sb.doc("oven-care-guide.pdf").to_string_lossy().to_string()), "{out}");
    assert!(out.contains("BL-7741"), "{out}");

    // ask --no-llm: extractive and cited.
    let a = sb.json(&["ask", "What port does Heron production listen on?", "--json", "--no-llm"]);
    assert_eq!(keys(&a), ["answer", "citations", "engine", "mode", "question", "retrieval"], "{a:#}");
    assert_eq!(a["mode"], "extractive");
    assert_eq!(a["engine"], Value::Null);
    assert!(a["answer"].as_str().unwrap().contains("7411"), "{a:#}");
    let c = &a["citations"][0];
    assert_eq!(keys(c), ["n", "source", "title"]);
    assert_eq!(c["n"], 1);
    assert!(c["source"].as_str().unwrap().ends_with("heron-deploy-guide.md"));
    assert_eq!(c["title"], "Heron Deployment Guide");
    assert_search_contract(&a["retrieval"]);

    let out = sb.ok(&["ask", "What port does Heron production listen on?", "--no-llm"]);
    assert!(out.contains("7411") && out.contains("[1]"), "{out}");
    assert!(out.contains("Sources:") && out.contains("Heron Deployment Guide › Environments › Production"), "{out}");
    assert!(out.contains("heron-deploy-guide.md"), "{out}");

    // Unrelated: abstains, exit 0, no citations.
    let a = sb.json(&["ask", "Mongolian yak cheese recipes", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "abstained", "{a:#}");
    assert_eq!(a["citations"], serde_json::json!([]));
    assert_eq!(a["retrieval"]["confidence"], "none");
    let out = sb.ok(&["ask", "Mongolian yak cheese recipes", "--no-llm"]);
    assert_eq!(out.trim(), "I haven't learned anything about that yet.");
    let v = sb.json(&["search", "Mongolian yak cheese recipes", "--json"]);
    assert_eq!(v["confidence"], "none");
}

#[test]
fn relearn_replaces_changed_files_and_skips_unchanged_ones() {
    let sb = Sandbox::new();
    sb.learn_all();
    let memo = sb.doc("lab-move-memo.txt");
    let memo_s = memo.to_string_lossy().into_owned();
    let store_before = std::fs::read(sb.store()).unwrap();

    // Unchanged: a no-op that doesn't even rewrite the store.
    let r = sb.json(&["learn", &memo_s, "--json"]);
    assert_eq!((r["unchanged"].as_u64(), r["saved"].as_bool()), (Some(1), Some(false)), "{r:#}");
    assert_eq!(std::fs::read(sb.store()).unwrap(), store_before);

    // Changed: the old fact is gone, the new one is found.
    let text = std::fs::read_to_string(&memo).unwrap();
    std::fs::write(&memo, text.replace("extension 4471", "extension 5582")).unwrap();
    let r = sb.json(&["learn", &memo_s, "--json"]);
    assert_eq!(r["replaced"], 1, "{r:#}");
    assert_eq!(r["files"][0]["outcome"], "replaced");
    assert!(r["files"][0]["removed"].as_u64().unwrap() >= 1);
    let v = sb.json(&["search", "facilities desk extension", "--json"]);
    assert!(!hits_containing(&v, "5582").is_empty(), "{v:#}");
    assert!(hits_containing(&v, "4471").is_empty(), "{v:#}");
    let v = sb.json(&["search", "4471", "--json"]);
    assert!(hits_containing(&v, "4471").is_empty(), "stale fact still stored: {v:#}");
    assert_eq!(sb.json(&["sources", "--json"])["sources"].as_array().unwrap().len(), 4);
}

#[test]
fn forget_removes_a_source() {
    let sb = Sandbox::new();
    sb.learn_all();
    let pdf = sb.doc("oven-care-guide.pdf").to_string_lossy().into_owned();

    // Without --yes and without a terminal: refused, nothing removed.
    let out = sb.run(&["forget", &pdf]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--yes"), "{}", stderr(&out));
    assert_eq!(sb.json(&["sources", "--json"])["sources"].as_array().unwrap().len(), 4);

    let out = sb.ok(&["forget", &pdf, "--yes"]);
    assert!(out.contains("Forgot") && out.contains("oven-care-guide.pdf"), "{out}");
    let sources = sb.json(&["sources", "--json"]);
    assert_eq!(sources["embedder"], "hash:v1");
    let names: Vec<&str> = sources["sources"].as_array().unwrap().iter().map(|s| s["source"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|n| !n.ends_with(".pdf")), "{names:?}");
    let v = sb.json(&["search", "BL-7741", "--json"]);
    assert!(hits_containing(&v, "BL-7741").is_empty(), "{v:#}");

    let out = sb.run(&["forget", "no-such-file.md", "--yes"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("nothing learned matches"), "{}", stderr(&out));
}

#[test]
fn remember_then_ask_finds_the_note() {
    let sb = Sandbox::new();
    sb.learn_all();
    let r = sb.json(&["remember", "The spare boathouse key is under the blue flowerpot.", "--json"]);
    let source = r["source"].as_str().unwrap().to_string();
    assert!(source.starts_with("note:"), "{r:#}");
    assert_eq!(r["outcome"], "added");
    assert!(r["title"].as_str().unwrap().starts_with("Note from "));

    let a = sb.json(&["ask", "Where is the spare boathouse key?", "--json", "--no-llm"]);
    assert_eq!(a["mode"], "extractive", "{a:#}");
    assert!(a["answer"].as_str().unwrap().contains("blue flowerpot"), "{a:#}");
    assert_eq!(a["citations"][0]["source"], source.as_str());

    // The CLI records which passages answers used; the next write folds the log in.
    let log = sb.home().join("knowledge.access.jsonl");
    assert!(std::fs::read_to_string(&log).unwrap().contains("\"ids\""));
    let out = sb.ok(&["ask", "Where is the spare boathouse key?", "--no-record", "--no-llm"]);
    assert!(out.contains("blue flowerpot"));
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1, "--no-record writes nothing");
    let r = sb.json(&["remember", "The spare boathouse key is under the blue flowerpot.", "--important", "--json"]);
    assert_eq!((r["outcome"].as_str(), r["importance"].as_f64()), (Some("unchanged"), Some(1.0)));
    assert!(!log.exists(), "folded into the store on the write");
}

#[test]
fn a_damaged_store_is_never_replaced() {
    let sb = Sandbox::new();
    sb.ok(&["learn", "--embedder", "hash:v1", &sb.doc("heron-deploy-guide.md").to_string_lossy()]);
    let mut bytes = std::fs::read(sb.store()).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xFF;
    std::fs::write(sb.store(), &bytes).unwrap();

    let out = sb.run(&["learn", &sb.doc("lab-move-memo.txt").to_string_lossy()]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("damaged"), "{}", stderr(&out));
    assert_eq!(std::fs::read(sb.store()).unwrap(), bytes, "byte-identical after a refused learn");
    for args in [&["search", "7411", "--json"][..], &["ask", "port?", "--no-llm"], &["remember", "x y"], &["sources"]] {
        let out = sb.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?} must fail, not pretend the store is empty");
    }
    let out = sb.ok(&["status"]);
    assert!(out.contains("ERROR") && out.contains("damaged"), "{out}");
    assert_eq!(std::fs::read(sb.store()).unwrap(), bytes);
}

#[test]
fn a_held_lock_blocks_writers_with_a_clear_message() {
    let sb = Sandbox::new();
    sb.ok(&["learn", "--embedder", "hash:v1", &sb.doc("heron-deploy-guide.md").to_string_lossy()]);
    let before = std::fs::read(sb.store()).unwrap();
    let lock = sage::knowledge::WriteLock::try_acquire(&sb.store()).unwrap();
    for args in [
        vec!["learn".to_string(), sb.doc("lab-move-memo.txt").to_string_lossy().into_owned()],
        vec!["remember".into(), "a note".into()],
        vec!["forget".into(), sb.doc("heron-deploy-guide.md").to_string_lossy().into_owned(), "--yes".into()],
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = sb.run(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(stderr(&out).contains("another sage process"), "{args:?}: {}", stderr(&out));
    }
    // Readers don't wait for writers.
    assert!(top_hit_text(&sb.json(&["search", "7411", "--json"])).contains("7411"));
    drop(lock);
    assert_eq!(std::fs::read(sb.store()).unwrap(), before);
    sb.ok(&["learn", &sb.doc("lab-move-memo.txt").to_string_lossy()]);
}

#[test]
fn a_v06_store_is_migrated_read_only_and_stays_searchable() {
    let sb = Sandbox::new();
    let legacy = sb.home().join("hdc_store.bin");
    let mut h = sage::hdc::HdcStore::new(384);
    let mut v = vec![0.0f32; 384];
    v[1] = 1.0;
    h.insert(&v, "Title: The Lantern Ledger Author: Mira Holt\n\nThe night ferry to Corran leaves at 21:40 from pier six.", 0.8);
    v[1] = 0.0;
    v[2] = 1.0;
    h.insert(&v, "Title: The Lantern Ledger Author: Mira Holt\n\nTickets for the ferry are sold at the harbour kiosk.", 0.8);
    v[2] = 0.0;
    v[5] = 1.0;
    h.insert(&v, "Remember to water the fig tree on Thursdays.", 0.8);
    h.save(&legacy).unwrap();
    let legacy_bytes = std::fs::read(&legacy).unwrap();

    // Reading: no knowledge.bin is written, the memories are searchable (lexically: the
    // legacy MiniLM model isn't available in a test).
    let v = sb.json(&["search", "ferry to Corran", "--json", "--lexical-only"]);
    assert!(top_hit_text(&v).contains("21:40"), "{v:#}");
    assert_eq!(v["hits"][0]["source"], "legacy:The Lantern Ledger");
    assert_eq!(v["hits"][0]["title"], "The Lantern Ledger by Mira Holt");
    let st = sb.json(&["status", "--json"]);
    assert_eq!(st["store"]["state"], "legacy", "{st:#}");
    assert_eq!(st["store"]["entries"], 3);
    assert_eq!(st["embedder"]["id"], "fastembed:all-minilm-l6-v2");
    assert_eq!(st["embedder"]["available_offline"], false);
    assert!(!sb.store().exists());

    // New documents can't silently mix embedders.
    let out = sb.run(&["learn", "--embedder", "hash:v1", &sb.doc("lab-move-memo.txt").to_string_lossy()]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("sage reindex --embedder hash:v1"), "{}", stderr(&out));

    // The first write upgrades, once.
    let out = sb.run(&["forget", "legacy:unsorted", "--yes"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("Upgraded 3 memories from the v0.6 store; hdc_store.bin kept as a backup"),
        "{}",
        stderr(&out)
    );
    assert!(sb.store().exists());
    assert_eq!(std::fs::read(&legacy).unwrap(), legacy_bytes, "hdc_store.bin is byte-identical");
    let out = sb.run(&["search", "harbour kiosk tickets", "--json", "--lexical-only"]);
    assert!(!stderr(&out).contains("Upgraded"), "the notice is printed once");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(top_hit_text(&v).contains("harbour kiosk"), "{v:#}");
    assert_eq!(sb.json(&["status", "--json"])["legacy_backup"], legacy.to_string_lossy().as_ref());

    // reindex moves it to an embedder that is available (hash:v1 needs no model).
    let out = sb.ok(&["reindex", "--embedder", "hash:v1", "--yes"]);
    assert!(out.contains("Re-embedded 2 chunks with hash:v1 (was fastembed:all-minilm-l6-v2)"), "{out}");
    let v = sb.json(&["search", "night ferry Corran", "--json"]);
    assert!(top_hit_text(&v).contains("21:40"), "{v:#}");
    sb.ok(&["learn", &sb.doc("lab-move-memo.txt").to_string_lossy()]);
    assert_eq!(std::fs::read(&legacy).unwrap(), legacy_bytes);
}

#[test]
fn old_sage_home_layout_is_reported_with_the_move_command() {
    let sb = Sandbox::new();
    // Replace the sandbox's `.sage -> .` link with a real v0.6-style directory.
    let old = sb.home().join(".sage");
    std::fs::remove_file(&old).unwrap();
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("brain.bin"), b"old grid").unwrap();
    let out = sb.run(&["sources"]);
    assert!(out.status.success());
    let err = stderr(&out);
    assert!(err.contains(&old.display().to_string()) && err.contains("mv -n"), "{err}");
    assert!(old.join("brain.bin").exists(), "never moved automatically");
    assert!(!sb.home().join("brain.bin").exists());
}

#[test]
fn an_llm_failure_is_an_error_not_a_silent_fallback() {
    let sb = Sandbox::new();
    sb.learn_all();
    std::fs::write(
        sb.home().join("config.toml"),
        "[llm]\nprovider = \"openai-compatible\"\nbase_url = \"http://127.0.0.1:9\"\nmodel = \"test-model\"\n",
    )
    .unwrap();
    let out = sb.run(&["ask", "What port does Heron production listen on?", "--json"]);
    assert_eq!(out.status.code(), Some(1), "stdout: {}", String::from_utf8_lossy(&out.stdout));
    assert!(stderr(&out).contains("LLM failed"), "{}", stderr(&out));
    assert!(out.stdout.is_empty(), "no answer is printed");
    // --no-llm still answers; an unanswerable question abstains without calling the LLM.
    assert_eq!(sb.json(&["ask", "What port does Heron production listen on?", "--json", "--no-llm"])["mode"], "extractive");
    assert_eq!(sb.json(&["ask", "Mongolian yak cheese recipes", "--json"])["mode"], "abstained");
}

#[test]
fn learn_reports_each_file_and_keeps_the_good_ones() {
    let sb = Sandbox::new();
    let good = sb.doc("heron-deploy-guide.md").to_string_lossy().into_owned();
    let missing = sb.home().join("docs/missing.md").to_string_lossy().into_owned();
    let out = sb.run(&["learn", "--embedder", "hash:v1", &good, &missing, "--fastembed", "--chunk-size", "300"]);
    assert_eq!(out.status.code(), Some(1), "a failed file makes the exit status non-zero");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("added") && stdout.contains("heron-deploy-guide.md"), "{stdout}");
    assert!(stdout.contains("FAILED") && stdout.contains("missing.md: not found"), "{stdout}");
    let err = stderr(&out);
    assert!(err.contains("--fastembed no longer applies") && err.contains("--chunk-size no longer applies"), "{err}");
    assert!(top_hit_text(&sb.json(&["search", "7311", "--json"])).contains("7311"));

    // Directories: without -r only direct files; boring skips are counted, not listed.
    std::fs::create_dir(sb.home().join("docs/sub")).unwrap();
    std::fs::write(sb.home().join("docs/sub/orchard.txt"), "Walnut trees are pruned in late winter.").unwrap();
    std::fs::write(sb.home().join("docs/script.rs"), "fn main() {}").unwrap();
    let docs = sb.home().join("docs").to_string_lossy().into_owned();
    let r = sb.json(&["learn", &docs, "--json"]);
    assert_eq!((r["added"].as_u64(), r["unchanged"].as_u64()), (Some(3), Some(1)), "{r:#}");
    assert!(r["ignored"].as_u64().unwrap() >= 2, "{r:#}");
    let r = sb.json(&["learn", &docs, "-r", "--json"]);
    assert_eq!((r["added"].as_u64(), r["unchanged"].as_u64()), (Some(1), Some(4)), "{r:#}");
}

#[test]
fn a_note_embedded_with_its_date_is_reported_by_status_and_reindexed_without_it() {
    use sage::embed::Embedder;
    let sb = Sandbox::new();
    sb.learn_all();
    // A note as SAGE before 0.8.0 stored it on 2026-11-29: the date in its title and embedding.
    let mut store = sage::knowledge::KnowledgeStore::open(&sb.store()).unwrap();
    let text = "The spare boathouse key is under the blue flowerpot.";
    let hash = sage::ingest::content_hash(text.as_bytes());
    let doc = sage::knowledge::Document {
        source: format!("note:{}", &hash[..12]),
        title: "Note from 2026-11-29".into(),
        format: "note".into(),
        sections: vec![sage::knowledge::Section { heading_path: vec![], text: text.into() }],
        content_hash: hash,
    };
    let chunks = sage::knowledge::chunk_document(&doc, 512);
    let texts: Vec<&str> = chunks.iter().map(|c| c.embed_text.as_str()).collect();
    assert!(texts[0].starts_with("Note from 2026-11-29"), "fixture: {texts:?}");
    let vectors = sage::embed::HashEmbedder::new().embed_documents(&texts).unwrap();
    let at = jiff::civil::date(2026, 11, 29).at(12, 0, 0, 0).to_zoned(jiff::tz::TimeZone::system()).unwrap().timestamp().as_second() as u64;
    store.upsert_document_at(&doc, chunks, vectors, at).unwrap();
    store.save(&sb.store()).unwrap();

    let out = sb.ok(&["status"]);
    assert!(out.contains("1 note remembered before SAGE 0.8 is embedded with its date") && out.contains("`sage reindex`"), "{out}");
    assert_eq!(sb.json(&["status", "--json"])["store"]["stats"]["notes_embedded_with_date"], 1);
    let out = sb.ok(&["reindex", "--embedder", "hash:v1", "--yes"]);
    assert!(out.contains("Re-embedded 1 note (1 chunk) without the date in its title."), "{out}");
    let out = sb.ok(&["status"]);
    assert!(!out.contains("embedded with its date"), "{out}");
    assert_eq!(sb.json(&["status", "--json"])["store"]["stats"]["notes_embedded_with_date"], 0);
    let out = sb.ok(&["reindex", "--embedder", "hash:v1", "--yes"]);
    assert!(out.contains("already uses hash:v1; nothing to do"), "{out}");
    // The shown title keeps the day it was remembered.
    let v = sb.json(&["search", "Where is the spare boathouse key?", "--json"]);
    assert_eq!(v["hits"][0]["title"], "Note from 2026-11-29", "{v:#}");
    assert!(sb.ok(&["sources"]).contains("Note from 2026-11-29"));
}

#[test]
fn status_and_empty_store_need_no_model_and_no_store() {
    let sb = Sandbox::new();
    let v = sb.json(&["search", "anything", "--json"]);
    assert_search_contract(&v);
    assert_eq!((v["confidence"].as_str(), v["hits"].as_array().unwrap().len()), (Some("none"), 0));
    assert_eq!(sb.json(&["ask", "anything?", "--json"])["mode"], "abstained");
    let st = sb.json(&["status", "--json"]);
    assert_eq!(st["store"]["state"], "empty");
    assert_eq!(st["embedder"]["id"], "fastembed:bge-small-en-v1.5");
    assert_eq!(st["llm"]["provider"], "none");
    sb.learn_all();
    let st = sb.json(&["status", "--json"]);
    assert_eq!(st["store"]["state"], "ready");
    assert_eq!(st["store"]["stats"]["sources"], 4);
    assert_eq!((st["embedder"]["id"].as_str(), st["embedder"]["available_offline"].as_bool()), (Some("hash:v1"), Some(true)));
    let out = sb.ok(&["status"]);
    assert!(out.contains("hash:v1") && out.contains("available offline") && out.contains("extractive"), "{out}");
    // Nothing was downloaded: the models dir doesn't exist.
    assert!(!sb.home().join("models").exists());
}

/// Format 2: the first learn writes knowledge.bin, later ones append to knowledge.log, and
/// `sage compact` folds the log back in; search is the same throughout.
#[test]
fn later_learns_append_to_the_log_and_compact_folds_it_in() {
    let sb = Sandbox::new();
    let first = sb.doc("heron-deploy-guide.md").to_string_lossy().into_owned();
    sb.json(&["learn", "--embedder", "hash:v1", "--json", &first]);
    let log = sb.store().with_extension("log");
    assert!(sb.store().exists() && !log.exists(), "a new store is one base file");
    let base = std::fs::read(sb.store()).unwrap();
    assert_eq!(base[6..10], 2u32.to_le_bytes(), "format 2");
    let second = sb.doc("lab-move-memo.txt").to_string_lossy().into_owned();
    sb.json(&["learn", "--json", &second]);
    assert!(log.exists(), "the second learn appended to the log");
    assert_eq!(std::fs::read(sb.store()).unwrap(), base, "and left the base alone");
    let before = top_hit_text(&sb.json(&["search", "Production port", "--json"]));
    let out = sb.ok(&["compact"]);
    assert!(out.contains("Compacted"), "{out}");
    assert!(!log.exists());
    assert_eq!(top_hit_text(&sb.json(&["search", "Production port", "--json"])), before);
    assert!(sb.ok(&["compact"]).contains("nothing to do"));
}
