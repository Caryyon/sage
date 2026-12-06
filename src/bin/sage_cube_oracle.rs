//! `sage-cube-oracle`: stage S0 of the Memory Cube research track
//! (`docs/research/memory-cube-design.md` §12.5). A research binary (`--features cube`); it
//! changes no product code and only reads the public library API. It holds the prototype
//! concept extractor (§5.1) and the bridged cross-encoder judge (§6.5), which move to
//! `src/cube/` at S1.
//!
//! Every subcommand refuses to run unless `HOME` = `SAGE_HOME` = a `/tmp/sage-r2-*` sandbox
//! with a `.sage -> .` symlink, so it can't reach a real `~/.sage`.
//!
//! ```text
//! build-research --split-dir D [--distractors DIR]   learn a research split like run_research_eval.py
//! build-v07 --split-dir D                            learn a v0.7 split like eval/run_eval.py
//! dump-chunks --out F                                every chunk as JSON lines (gold matching in Python)
//! run --questions Q --gold G --out F                 the oracle trace (S0 items 1-5)
//! latency --trace F --reps N --out F                 S0 item 6: the judge's 2 short pairs
//! map --out F [--gold G --questions Q]               S0 item 7: map gate G0
//! ```
//!
//! Build: `CARGO_TARGET_DIR=/tmp/sage-build-r2 cargo build --release --locked
//! --features cube,bundled-models --bin sage-cube-oracle` (the bundled embedder and reranker,
//! as the v0.7 baseline binary).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Parser, Subcommand};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;
use regex::Regex;
use serde_json::{json, Value};

use sage::app::{LearnOptions, Sage};
use sage::embed::{self, Reranker};
use sage::knowledge::chunk::{context_header, embed_text_for, estimate_tokens, split_sentences};
use sage::knowledge::lexical::for_each_term;
use sage::knowledge::{Confidence, KnowledgeStore, RetrieveOptions, Retriever};

// ── constants fixed a priori (§12.3) ─────────────────────────────────────────────────────────

/// Seeds: top 3 hits with logit ≥ L_SEED (the calibrated `low` boundary).
const N_SEEDS: usize = 3;
const L_SEED: f32 = -1.6;
/// Bridge concepts per seed, by IDF.
const CONCEPTS_PER_SEED: usize = 12;
/// HUB: df > 64. GENERIC (acronyms): df > 32. Numbers bridge only if df ≤ 8.
const HUB_DF: u32 = 64;
const GENERIC_DF: u32 = 32;
const NUMBER_MAX_DF: u32 = 8;
/// Case ratio for sentence-initial Names and name-like components.
const CASE_RATIO: f32 = 0.8;
/// Judge input budgets (estimated tokens, `chunk::estimate_tokens`).
const BRIDGE_TOKENS: usize = 48;
const PASSAGE_TOKENS: usize = 160;
/// Near-duplicate rule of the retriever (`RetrieveOptions` defaults).
const DUP_JACCARD: f32 = 0.85;
const DUP_COS_JACCARD: f32 = 0.6;
const DUP_COS: f32 = 0.97;
/// Touch budget for candidate expansion.
const MAX_TOUCHES: usize = 2400;
const SEED: u64 = 20261130;

// ── CLI ──────────────────────────────────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(name = "sage-cube-oracle", about = "Memory Cube stage S0 oracle (research build)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Learn a research split (docs, optional books, timeline) into the sandbox.
    BuildResearch {
        #[arg(long)]
        split_dir: PathBuf,
        #[arg(long)]
        distractors: Option<PathBuf>,
    },
    /// Learn a v0.7 split (docs, no-op re-learn, v2 versions) into the sandbox.
    BuildV07 {
        #[arg(long)]
        split_dir: PathBuf,
    },
    /// Every chunk as JSON lines.
    DumpChunks {
        #[arg(long)]
        out: PathBuf,
    },
    /// The oracle trace: retrieval, seeds, concepts, candidates, prefilters, judge, slot.
    Run {
        #[arg(long)]
        questions: PathBuf,
        #[arg(long)]
        gold: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Categories whose candidates are judged (comma-separated; "none" = no judge calls).
        #[arg(long, default_value = "association")]
        judge: String,
    },
    /// Latency of the judge (≤ 2 short pairs in parallel) and of plain in-process search.
    Latency {
        #[arg(long)]
        trace: PathBuf,
        #[arg(long, default_value_t = 20)]
        reps: usize,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "")]
        label: String,
        /// Candidate rank field that picks the 2 judged pairs (the frozen prefilter's).
        #[arg(long, default_value = "rank_idf_res")]
        rank_key: String,
    },
    /// Map gate G0: placement quality and entity-bridge proximity.
    Map {
        #[arg(long)]
        out: PathBuf,
        /// Gold file (from cube_s0.py gold) for the association anchor/target pairs.
        #[arg(long)]
        gold: Option<PathBuf>,
        #[arg(long, default_value = "0,0.5")]
        gammas: String,
        #[arg(long, default_value_t = 12)]
        epochs: usize,
    },
}

fn main() {
    let cli = Cli::parse();
    let r = match cli.cmd {
        Cmd::BuildResearch { split_dir, distractors } => build_research(&split_dir, distractors.as_deref()),
        Cmd::BuildV07 { split_dir } => build_v07(&split_dir),
        Cmd::DumpChunks { out } => dump_chunks(&out),
        Cmd::Run { questions, gold, out, judge } => run_oracle(&questions, &gold, &out, &judge),
        Cmd::Latency { trace, reps, out, label, rank_key } => latency(&trace, reps, &out, &label, &rank_key),
        Cmd::Map { out, gold, gammas, epochs } => map_g0(&out, gold.as_deref(), &gammas, epochs),
    };
    if let Err(e) = r {
        eprintln!("sage-cube-oracle: {e}");
        std::process::exit(1);
    }
}

type R<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ── sandbox ──────────────────────────────────────────────────────────────────────────────────

/// `SAGE_HOME`, checked: a `/tmp/sage-r2-*` directory, equal to `HOME`, with `.sage -> .`.
fn sandbox_home() -> R<PathBuf> {
    let sh = std::env::var("SAGE_HOME").map_err(|_| "SAGE_HOME is not set (use a /tmp/sage-r2-* sandbox)".to_string())?;
    let h = std::env::var("HOME").unwrap_or_default();
    let real = fs::canonicalize(&sh).map_err(|e| format!("SAGE_HOME {sh}: {e}"))?;
    let real_h = fs::canonicalize(&h).map_err(|e| format!("HOME {h}: {e}"))?;
    if !real.to_string_lossy().starts_with("/tmp/sage-r2-") {
        return Err(format!("refusing: SAGE_HOME resolves to {}, not a /tmp/sage-r2-* sandbox", real.display()));
    }
    if real_h != real {
        return Err("refusing: HOME must equal SAGE_HOME".into());
    }
    match fs::canonicalize(real.join(".sage")) {
        Ok(p) if p == real => Ok(real),
        _ => Err("refusing: the sandbox needs a `.sage -> .` symlink".into()),
    }
}

fn loadavg() -> String {
    fs::read_to_string("/proc/loadavg").map(|s| s.trim().to_string()).unwrap_or_default()
}

fn copy_dir(src: &Path, dst: &Path) -> R<()> {
    fs::create_dir_all(dst).map_err(err)?;
    let mut names: Vec<_> = fs::read_dir(src).map_err(err)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    for p in names {
        let to = dst.join(p.file_name().unwrap());
        if p.is_dir() {
            copy_dir(&p, &to)?;
        } else {
            fs::copy(&p, &to).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(())
}

fn sorted_files(dir: &Path) -> R<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> =
        fs::read_dir(dir).map_err(err)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file()).collect();
    v.sort();
    Ok(v)
}

fn learn(home: &Path, paths: &[PathBuf], important: bool) -> R<Value> {
    let t = Instant::now();
    let mut s = Sage::open_at(home).map_err(err)?.with_lock_wait(std::time::Duration::from_secs(30));
    let opts = LearnOptions { important, ..LearnOptions::default() };
    let rep = s.learn(paths, &opts).map_err(err)?;
    if rep.failed > 0 {
        return Err(format!("learn: {} file(s) failed", rep.failed));
    }
    Ok(json!({"files": paths.len(), "added": rep.added, "replaced": rep.replaced, "unchanged": rep.unchanged,
              "chunks_added": rep.chunks_added, "seconds": t.elapsed().as_secs_f64(), "loadavg": loadavg()}))
}

fn read_jsonl(p: &Path) -> R<Vec<Value>> {
    let text = fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).map_err(err)).collect()
}

fn ensure_empty_store(home: &Path) -> R<()> {
    if home.join("knowledge.bin").exists() {
        return Err("the sandbox already has a knowledge.bin; use a fresh sandbox".into());
    }
    Ok(())
}

fn build_research(split: &Path, distractors: Option<&Path>) -> R<()> {
    let home = sandbox_home()?;
    ensure_empty_store(&home)?;
    let split = fs::canonicalize(split).map_err(err)?;
    let corpus = home.join("corpus");
    copy_dir(&split.join("docs"), &corpus.join("docs"))?;
    let timeline = read_jsonl(&split.join("timeline.jsonl"))?;
    let tops: std::collections::BTreeSet<String> = timeline
        .iter()
        .filter(|s| s["action"] == "learn")
        .filter_map(|s| s["path"].as_str().and_then(|p| p.split('/').next()).map(String::from))
        .collect();
    for top in tops.iter().filter(|t| *t != "docs") {
        copy_dir(&split.join(top), &corpus.join(top))?;
    }
    let mut log = vec![];
    let docs = sorted_files(&corpus.join("docs"))?;
    log.push(json!({"step": "corpus", "r": learn(&home, &docs, false)?}));
    eprintln!("learned {} docs", docs.len());
    if let Some(d) = distractors {
        let dst = corpus.join("distractors");
        fs::create_dir_all(&dst).map_err(err)?;
        let mut books = vec![];
        for p in sorted_files(d)? {
            if p.extension().and_then(|e| e.to_str()) == Some("txt") {
                let to = dst.join(p.file_name().unwrap());
                fs::copy(&p, &to).map_err(err)?;
                books.push(to);
            }
        }
        log.push(json!({"step": "distractors", "r": learn(&home, &books, false)?}));
        eprintln!("learned {} books", books.len());
    }
    for st in &timeline {
        let imp = st["important"].as_bool().unwrap_or(false);
        let id = st["id"].as_str().unwrap_or("?");
        if st["action"] == "remember" {
            let t = Instant::now();
            let mut s = Sage::open_at(&home).map_err(err)?.with_lock_wait(std::time::Duration::from_secs(30));
            let r = s.remember(st["text"].as_str().unwrap_or(""), imp).map_err(err)?;
            log.push(json!({"step": id, "remember": r.source, "important": imp, "seconds": t.elapsed().as_secs_f64()}));
        } else {
            let p = corpus.join(st["path"].as_str().unwrap_or(""));
            log.push(json!({"step": id, "learn": p, "important": imp, "r": learn(&home, &[p.clone()], imp)?}));
        }
    }
    let s = Sage::open_at(&home).map_err(err)?;
    let store = s.store().map_err(err)?.ok_or("empty store")?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"chunks": store.len(), "sources": store.sources().len(), "steps": log})).unwrap()
    );
    Ok(())
}

fn build_v07(split: &Path) -> R<()> {
    let home = sandbox_home()?;
    ensure_empty_store(&home)?;
    let split = fs::canonicalize(split).map_err(err)?;
    let docs_dst = home.join("corpus").join("docs");
    copy_dir(&split.join("docs"), &docs_dst)?;
    let ok_ext = ["md", "markdown", "txt", "html", "htm", "pdf"];
    let docs: Vec<PathBuf> = sorted_files(&docs_dst)?
        .into_iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()).map(|e| ok_ext.contains(&e.to_lowercase().as_str())).unwrap_or(false))
        .collect();
    let mut log = vec![json!({"step": "docs", "r": learn(&home, &docs, false)?})];
    log.push(json!({"step": "noop-relearn", "r": learn(&home, &docs, false)?}));
    // versions/<stem>.v<N><ext> -> docs/<stem><ext>, by (N, name)
    let re = Regex::new(r"^(.*)\.v(\d+)(\.[^.]+)$").unwrap();
    let mut pairs: Vec<(u32, PathBuf, PathBuf)> = vec![];
    let vdir = split.join("versions");
    if vdir.is_dir() {
        for p in sorted_files(&vdir)? {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if let Some(c) = re.captures(&name) {
                let tgt = docs_dst.join(format!("{}{}", &c[1], &c[3]));
                if tgt.exists() {
                    pairs.push((c[2].parse().unwrap_or(0), p.clone(), tgt));
                }
            }
        }
    }
    pairs.sort();
    for (_, src, tgt) in pairs {
        fs::copy(&src, &tgt).map_err(err)?;
        log.push(json!({"step": "v2", "file": tgt, "r": learn(&home, &[tgt.clone()], false)?}));
    }
    let s = Sage::open_at(&home).map_err(err)?;
    let store = s.store().map_err(err)?.ok_or("empty store")?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"chunks": store.len(), "sources": store.sources().len(), "steps": log})).unwrap()
    );
    Ok(())
}

fn open_store(home: &Path) -> R<Sage> {
    let s = Sage::open_at(home).map_err(err)?;
    if s.store().map_err(err)?.is_none() {
        return Err("the sandbox has no store".into());
    }
    Ok(s)
}

fn dump_chunks(out: &Path) -> R<()> {
    let home = sandbox_home()?;
    let s = open_store(&home)?;
    let store = s.store().map_err(err)?.unwrap();
    let mut f = std::io::BufWriter::new(fs::File::create(out).map_err(err)?);
    for (row, c) in store.chunks().iter().enumerate() {
        let v = json!({"id": c.id, "row": row, "source": c.source, "title": stored_title(store, &c.source),
                       "heading_path": c.heading_path, "ordinal": c.ordinal, "text": c.text,
                       "learned_at": c.meta.learned_at, "importance": c.meta.importance});
        writeln!(f, "{v}").map_err(err)?;
    }
    eprintln!("{} chunks -> {}", store.len(), out.display());
    Ok(())
}

// ── vectors ──────────────────────────────────────────────────────────────────────────────────

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    let n = a.len().min(b.len());
    let chunks = n / 8;
    for i in 0..chunks {
        for k in 0..8 {
            s[k] += a[i * 8 + k] * b[i * 8 + k];
        }
    }
    let mut t: f32 = s.iter().sum();
    for i in chunks * 8..n {
        t += a[i] * b[i];
    }
    t
}

fn normalise(v: &mut [f32]) -> f32 {
    let n = dot(v, v).sqrt();
    if n > 1e-12 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
    n
}

// ── text helpers ─────────────────────────────────────────────────────────────────────────────

/// Byte spans of tokens: maximal alphanumeric runs joined by inner `-` `_` `.` `:` `/`; a
/// trailing `'s` / `’s` is not part of the token (§5.1).
fn token_spans(text: &str) -> Vec<(usize, usize)> {
    let cs: Vec<(usize, char)> = text.char_indices().collect();
    let n = cs.len();
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if !cs[i].1.is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = cs[i].0;
        let mut j = i;
        loop {
            let mut k = j + 1;
            while k < n && cs[k].1.is_alphanumeric() {
                k += 1;
            }
            if k + 1 < n && matches!(cs[k].1, '-' | '_' | '.' | ':' | '/') && cs[k + 1].1.is_alphanumeric() {
                j = k + 1;
                continue;
            }
            j = k - 1;
            break;
        }
        let end = cs[j].0 + cs[j].1.len_utf8();
        out.push((start, end));
        let mut k = j + 1;
        if k + 1 < n
            && matches!(cs[k].1, '\'' | '\u{2019}')
            && matches!(cs[k + 1].1, 's' | 'S')
            && (k + 2 >= n || !cs[k + 2].1.is_alphanumeric())
        {
            k += 2;
        }
        i = k;
    }
    out
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Word-bounded, case-sensitive substring test (callers lower-case both sides).
fn contains_word(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(p) = hay[from..].find(needle) {
        let s = from + p;
        let e = s + needle.len();
        let before = hay[..s].chars().next_back().map(|c| c.is_alphanumeric()).unwrap_or(false);
        let after = hay[e..].chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
        if !before && !after {
            return true;
        }
        from = s + hay[s..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    false
}

/// The longest prefix of `text`, cut at a word end, whose `estimate_tokens` is ≤ `budget`.
fn cut_tokens(text: &str, budget: usize) -> String {
    let t = text.trim();
    if estimate_tokens(t) <= budget {
        return t.to_string();
    }
    let mut ends = vec![];
    let mut in_word = false;
    for (i, c) in t.char_indices() {
        if c.is_whitespace() {
            if in_word {
                ends.push(i);
            }
            in_word = false;
        } else {
            in_word = true;
        }
    }
    ends.push(t.len());
    let (mut lo, mut hi) = (0usize, ends.len()); // largest k with estimate(prefix k+1 words) ≤ budget
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if mid == 0 || estimate_tokens(&t[..ends[mid - 1]]) <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let k = lo.max(1);
    t[..ends[k - 1]].to_string()
}

fn token_set(text: &str) -> HashSet<String> {
    let mut s = HashSet::new();
    for_each_term(text, |t| {
        if !s.contains(t) {
            s.insert(t.to_string());
        }
    });
    s
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.iter().filter(|t| b.contains(*t)).count();
    inter as f32 / (a.len() + b.len() - inter) as f32
}

// ── the concept extractor (§5.1; S0 prototype) ───────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Kind {
    Phrase,
    Name,
    Identifier,
    Acronym,
    Number,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Phrase => "phrase",
            Kind::Name => "name",
            Kind::Identifier => "identifier",
            Kind::Acronym => "acronym",
            Kind::Number => "number",
        }
    }
    fn idx(self) -> usize {
        self as usize
    }
    fn from_idx(i: usize) -> Kind {
        [Kind::Phrase, Kind::Name, Kind::Identifier, Kind::Acronym, Kind::Number][i]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tc {
    Cap,
    Lower,
    Acronym,
    Identifier,
    Number,
    Other,
}

fn classify(s: &str) -> Tc {
    let has_alpha = s.chars().any(|c| c.is_alphabetic());
    let has_digit = s.chars().any(|c| c.is_numeric());
    if has_alpha && has_digit {
        return Tc::Identifier;
    }
    if !has_alpha {
        if !has_digit {
            return Tc::Other;
        }
        if s.chars().all(|c| c.is_ascii_digit()) {
            if s.len() >= 3 {
                if s.len() == 4 {
                    if let Ok(y) = s.parse::<u32>() {
                        if (1900..=2100).contains(&y) {
                            return Tc::Other;
                        }
                    }
                }
                return Tc::Number;
            }
            return Tc::Other;
        }
        if s.chars().all(|c| c.is_ascii_digit() || c == '.') && s.matches('.').count() >= 2 {
            return Tc::Identifier; // dotted quad or x.y.z version
        }
        return Tc::Other;
    }
    if s.chars().any(|c| matches!(c, '.' | ':' | '/' | '_')) {
        return Tc::Other;
    }
    let letters: Vec<char> = s.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return Tc::Acronym;
    }
    let first = s.chars().next().unwrap();
    if first.is_uppercase() {
        Tc::Cap
    } else if first.is_lowercase() {
        Tc::Lower
    } else {
        Tc::Other
    }
}

const STOPLIST: &[&str] = &[
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "mon", "tue", "tues", "wed", "thu",
    "thur", "thurs", "fri", "sat", "sun", "january", "february", "march", "april", "may", "june", "july", "august",
    "september", "october", "november", "december", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept",
    "oct", "nov", "dec", "mr", "mrs", "ms", "dr", "i", "chapter", "part", "book", "section", "step", "table", "figure",
    "note", "gutenberg", "gutenberg-tm", "ebook", "ebooks",
];
const CONNECTORS: &[&str] = &["of", "the", "de", "van", "von", "da", "del"];

fn roman_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^M{0,4}(CM|CD|D?C{0,3})(XC|XL|L?X{0,3})(IX|IV|V?I{0,3})$").unwrap())
}

/// STOP by list: weekdays, months, titles, "I", heading words, Gutenberg boilerplate, single
/// letters, Roman numerals.
fn stoplisted(s: &str) -> bool {
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    if letters <= 1 {
        return true;
    }
    let low = s.to_lowercase();
    if STOPLIST.contains(&low.as_str()) {
        return true;
    }
    let up = s.to_uppercase();
    up == s && roman_re().is_match(s)
}

/// Store-wide case statistics per lower-cased word: (capitalised mid-sentence, lower-case,
/// capitalised sentence-initial).
#[derive(Default)]
struct CaseStats {
    m: HashMap<String, (u32, u32, u32)>,
}

impl CaseStats {
    fn ratio(&self, w: &str) -> Option<f32> {
        let (cm, lo, _) = self.m.get(w).copied().unwrap_or((0, 0, 0));
        (cm + lo > 0).then(|| cm as f32 / (cm + lo) as f32)
    }
    /// A sentence-initial (or header) capitalised word counts as a Name: case ratio ≥ 0.8, or
    /// it never occurs except sentence-initially and its lower-case form occurs nowhere.
    fn initial_is_name(&self, w: &str) -> bool {
        match self.ratio(w) {
            Some(r) => r >= CASE_RATIO,
            None => true,
        }
    }
}

/// Body sentences of a chunk and its header strings (title, each heading). A header is
/// Title Case text, so every word in it is treated like a sentence-initial word.
fn chunk_sentences<'a>(store: &'a KnowledgeStore, row: usize) -> Vec<(&'a str, bool)> {
    let c = &store.chunks()[row];
    let mut v: Vec<(&str, bool)> = split_sentences(&c.text).into_iter().map(|s| (s, false)).collect();
    if let Some(t) = store.source(&c.source).map(|s| s.title.as_str()) {
        if !t.trim().is_empty() {
            v.push((t, true));
        }
    }
    for h in &c.heading_path {
        v.push((h.as_str(), true));
    }
    v
}

fn count_case(sent: &str, header: bool, stats: &mut HashMap<String, (u32, u32, u32)>) {
    let spans = token_spans(sent);
    let first_letter = spans.iter().position(|&(a, b)| sent[a..b].chars().any(|c| c.is_alphabetic()));
    for (i, &(a, b)) in spans.iter().enumerate() {
        let s = &sent[a..b];
        match classify(s) {
            Tc::Cap if !header => {
                let e = stats.entry(s.to_lowercase()).or_default();
                if Some(i) == first_letter {
                    e.2 += 1;
                } else {
                    e.0 += 1;
                }
            }
            Tc::Lower => stats.entry(s.to_string()).or_default().1 += 1,
            _ => {}
        }
    }
}

#[derive(Clone, Debug)]
struct RawOcc {
    norm: String,
    kind: Kind,
    surface: String,
    standalone: bool,
    header: bool,
    comps: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum El {
    Name(usize),
    Conn(usize),
    Amp,
}

fn extract_sentence(sent: &str, header: bool, case: &CaseStats, out: &mut Vec<RawOcc>) {
    let spans = token_spans(sent);
    let toks: Vec<(&str, Tc)> = spans.iter().map(|&(a, b)| (&sent[a..b], classify(&sent[a..b]))).collect();
    let first_letter = toks.iter().position(|(s, _)| s.chars().any(|c| c.is_alphabetic()));
    let is_name = |i: usize| -> bool {
        let (s, tc) = toks[i];
        if tc != Tc::Cap || stoplisted(s) {
            return false;
        }
        let initial = header || Some(i) == first_letter;
        !initial || case.initial_is_name(&s.to_lowercase())
    };
    let flush = |run: &mut Vec<El>, out: &mut Vec<RawOcc>| {
        while matches!(run.last(), Some(El::Conn(_)) | Some(El::Amp)) {
            run.pop();
        }
        if let Some(El::Name(i)) = run.first() {
            if toks[*i].0 == "The" {
                run.remove(0);
                while matches!(run.first(), Some(El::Conn(_)) | Some(El::Amp)) {
                    run.remove(0);
                }
            }
        }
        let names: Vec<usize> = run.iter().filter_map(|e| if let El::Name(i) = e { Some(*i) } else { None }).collect();
        if names.is_empty() {
            run.clear();
            return;
        }
        let name_occ = |i: usize, standalone: bool| RawOcc {
            norm: toks[i].0.to_lowercase(),
            kind: Kind::Name,
            surface: toks[i].0.to_string(),
            standalone,
            header,
            comps: vec![],
        };
        if names.len() == 1 || names.len() > 5 {
            for &i in &names {
                out.push(name_occ(i, true));
            }
        } else {
            let words: Vec<String> = run
                .iter()
                .map(|e| match e {
                    El::Name(i) | El::Conn(i) => toks[*i].0.to_lowercase(),
                    El::Amp => "&".to_string(),
                })
                .collect();
            let first = match run.first() {
                Some(El::Name(i)) => spans[*i].0,
                _ => unreachable!(),
            };
            let last = match run.last() {
                Some(El::Name(i)) => spans[*i].1,
                _ => unreachable!(),
            };
            out.push(RawOcc {
                norm: words.join(" "),
                kind: Kind::Phrase,
                surface: collapse_ws(&sent[first..last]),
                standalone: true,
                header,
                comps: names.iter().map(|&i| toks[i].0.to_lowercase()).collect(),
            });
            for &i in &names {
                out.push(name_occ(i, false));
            }
        }
        run.clear();
    };
    let mut run: Vec<El> = vec![];
    for i in 0..toks.len() {
        let gap = if i > 0 { sent[spans[i - 1].1..spans[i].0].trim() } else { "" };
        let (s, tc) = toks[i];
        if is_name(i) {
            if !run.is_empty() && (gap.is_empty() || gap == "&") {
                if gap == "&" {
                    run.push(El::Amp);
                }
                run.push(El::Name(i));
            } else {
                flush(&mut run, out);
                run.push(El::Name(i));
            }
            continue;
        }
        if tc == Tc::Lower && CONNECTORS.contains(&s) && !run.is_empty() && gap.is_empty() {
            run.push(El::Conn(i));
            continue;
        }
        flush(&mut run, out);
        let kind = match tc {
            Tc::Identifier => Some(Kind::Identifier),
            Tc::Acronym if !stoplisted(s) => Some(Kind::Acronym),
            Tc::Number => Some(Kind::Number),
            _ => None,
        };
        if let Some(k) = kind {
            out.push(RawOcc { norm: s.to_lowercase(), kind: k, surface: s.to_string(), standalone: true, header, comps: vec![] });
        }
    }
    flush(&mut run, out);
}

struct Concept {
    norm: String,
    kind: Kind,
    display: String,
    df: u32,
    sdf: u32,
    stop: bool,
    hub: bool,
    generic: bool,
    ambiguous: bool,
    comps: Vec<u32>,
    phrases: Vec<u32>,
    /// Rows with a standalone occurrence (a phrase; a Name outside any phrase; any other kind).
    postings: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Via {
    Same,
    Component,
    Phrase,
}

impl Via {
    fn as_str(self) -> &'static str {
        match self {
            Via::Same => "concept",
            Via::Component => "component",
            Via::Phrase => "phrase",
        }
    }
}

struct ConceptIndex {
    concepts: Vec<Concept>,
    case: CaseStats,
    /// Per row: concepts with a standalone occurrence, and whether one is in the body text.
    row_concepts: Vec<Vec<(u32, bool)>>,
    n_rows: usize,
    build_ms: u128,
}

impl ConceptIndex {
    fn build(store: &KnowledgeStore) -> Self {
        let t = Instant::now();
        let n = store.len();
        let mut src_ids: HashMap<&str, u32> = HashMap::new();
        let row_source: Vec<u32> = store
            .chunks()
            .iter()
            .map(|c| {
                let k = src_ids.len() as u32;
                *src_ids.entry(c.source.as_str()).or_insert(k)
            })
            .collect();
        let n_sources = src_ids.len();
        // Pass 1: case statistics.
        let partial: Vec<HashMap<String, (u32, u32, u32)>> = (0..n)
            .into_par_iter()
            .fold(HashMap::new, |mut m, row| {
                for (s, h) in chunk_sentences(store, row) {
                    count_case(s, h, &mut m);
                }
                m
            })
            .collect();
        let mut case = CaseStats::default();
        for p in partial {
            for (k, v) in p {
                let e = case.m.entry(k).or_default();
                e.0 += v.0;
                e.1 += v.1;
                e.2 += v.2;
            }
        }
        // Pass 2: occurrences.
        let occs: Vec<Vec<RawOcc>> = (0..n)
            .into_par_iter()
            .map(|row| {
                let mut out = vec![];
                for (s, h) in chunk_sentences(store, row) {
                    extract_sentence(s, h, &case, &mut out);
                }
                out
            })
            .collect();
        // Pass 3: the concept table.
        let mut by_norm: HashMap<String, u32> = HashMap::new();
        let mut kinds: Vec<[u32; 5]> = vec![];
        let mut surfaces: Vec<BTreeMap<String, u32>> = vec![];
        let mut occ_rows: Vec<Vec<u32>> = vec![];
        let mut postings: Vec<Vec<u32>> = vec![];
        let mut comps: Vec<Vec<u32>> = vec![];
        let mut phrases: Vec<Vec<u32>> = vec![];
        let mut row_concepts: Vec<Vec<(u32, bool)>> = vec![vec![]; n];
        let get = |norm: &str,
                       by_norm: &mut HashMap<String, u32>,
                       kinds: &mut Vec<[u32; 5]>,
                       surfaces: &mut Vec<BTreeMap<String, u32>>,
                       occ_rows: &mut Vec<Vec<u32>>,
                       postings: &mut Vec<Vec<u32>>,
                       comps: &mut Vec<Vec<u32>>,
                       phrases: &mut Vec<Vec<u32>>|
         -> u32 {
            if let Some(&id) = by_norm.get(norm) {
                return id;
            }
            let id = kinds.len() as u32;
            by_norm.insert(norm.to_string(), id);
            kinds.push([0; 5]);
            surfaces.push(BTreeMap::new());
            occ_rows.push(vec![]);
            postings.push(vec![]);
            comps.push(vec![]);
            phrases.push(vec![]);
            id
        };
        for (row, list) in occs.iter().enumerate() {
            for o in list {
                let id = get(&o.norm, &mut by_norm, &mut kinds, &mut surfaces, &mut occ_rows, &mut postings, &mut comps, &mut phrases);
                kinds[id as usize][o.kind.idx()] += 1;
                *surfaces[id as usize].entry(o.surface.clone()).or_default() += 1;
                occ_rows[id as usize].push(row as u32);
                if o.standalone {
                    postings[id as usize].push(row as u32);
                    row_concepts[row].push((id, !o.header));
                }
                for c in &o.comps {
                    let cid = get(c, &mut by_norm, &mut kinds, &mut surfaces, &mut occ_rows, &mut postings, &mut comps, &mut phrases);
                    comps[id as usize].push(cid);
                    phrases[cid as usize].push(id);
                }
            }
        }
        let stop_sdf = 50usize.max((n_sources as f64 * 0.02).ceil() as usize);
        let mut concepts: Vec<Concept> = Vec::with_capacity(kinds.len());
        for id in 0..kinds.len() {
            let mut rows = std::mem::take(&mut occ_rows[id]);
            rows.sort_unstable();
            rows.dedup();
            let mut post = std::mem::take(&mut postings[id]);
            post.sort_unstable();
            post.dedup();
            let mut cs = std::mem::take(&mut comps[id]);
            cs.sort_unstable();
            cs.dedup();
            let mut ps = std::mem::take(&mut phrases[id]);
            ps.sort_unstable();
            ps.dedup();
            let k = &kinds[id];
            // kind: the most frequent one (ties by enum order); a Name only ever seen inside
            // phrases has no counts and stays a Name.
            let mut best = 1usize;
            let mut bc = 0;
            for (i, &c) in k.iter().enumerate() {
                if c > bc {
                    bc = c;
                    best = i;
                }
            }
            let kind = Kind::from_idx(best);
            let display = surfaces[id]
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            let srcs: HashSet<u32> = rows.iter().map(|&r| row_source[r as usize]).collect();
            let df = rows.len() as u32;
            concepts.push(Concept {
                norm: String::new(),
                kind,
                display,
                df,
                sdf: srcs.len() as u32,
                stop: srcs.len() > stop_sdf,
                hub: df > HUB_DF,
                generic: kind == Kind::Acronym && df > GENERIC_DF,
                ambiguous: kind == Kind::Name && ps.len() >= 2,
                comps: cs,
                phrases: ps,
                postings: post,
            });
        }
        for (norm, id) in by_norm {
            concepts[id as usize].norm = norm;
        }
        for rc in row_concepts.iter_mut() {
            let mut m: BTreeMap<u32, bool> = BTreeMap::new();
            for &(id, body) in rc.iter() {
                *m.entry(id).or_insert(false) |= body;
            }
            *rc = m.into_iter().collect();
        }
        ConceptIndex { concepts, case, row_concepts, n_rows: n, build_ms: t.elapsed().as_millis() }
    }

    fn idf(&self, c: u32) -> f32 {
        let n = self.n_rows as f32;
        let df = self.concepts[c as usize].df as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }

    fn name_like(&self, c: u32) -> bool {
        let k = &self.concepts[c as usize];
        k.kind == Kind::Name
            && k.norm.chars().filter(|c| c.is_alphabetic()).count() >= 3
            && self.case.ratio(&k.norm).map(|r| r >= CASE_RATIO).unwrap_or(true)
    }

    fn eligible(&self, c: u32) -> bool {
        let k = &self.concepts[c as usize];
        !k.stop && !k.hub && !k.generic && !k.ambiguous && !(k.kind == Kind::Number && k.df > NUMBER_MAX_DF)
    }

    fn why_not(&self, c: u32) -> Option<&'static str> {
        let k = &self.concepts[c as usize];
        if k.stop {
            Some("STOP")
        } else if k.hub {
            Some("HUB")
        } else if k.generic {
            Some("GENERIC")
        } else if k.ambiguous {
            Some("AMBIGUOUS")
        } else if k.kind == Kind::Number && k.df > NUMBER_MAX_DF {
            Some("NUMBER_DF")
        } else {
            None
        }
    }

    /// Matching rules 1–3 of §5.1 (rule 4, verified aliases, needs a dream).
    fn matches(&self, c: u32) -> Vec<(u32, Via, u32)> {
        let k = &self.concepts[c as usize];
        let mut out: Vec<(u32, Via, u32)> = k.postings.iter().map(|&r| (r, Via::Same, c)).collect();
        if k.kind == Kind::Phrase {
            for &comp in &k.comps {
                if self.name_like(comp) && self.eligible(comp) {
                    out.extend(self.concepts[comp as usize].postings.iter().map(|&r| (r, Via::Component, comp)));
                }
            }
        }
        if k.kind == Kind::Name && self.name_like(c) && k.phrases.len() == 1 {
            let p = k.phrases[0];
            if self.eligible(p) {
                out.extend(self.concepts[p as usize].postings.iter().map(|&r| (r, Via::Phrase, p)));
            }
        }
        out
    }

    fn concept_json(&self, c: u32) -> Value {
        let k = &self.concepts[c as usize];
        json!({"norm": k.norm, "display": k.display, "kind": k.kind.as_str(), "df": k.df, "sdf": k.sdf,
               "idf": self.idf(c), "flag": self.why_not(c), "name_like": self.name_like(c),
               "n_phrases": k.phrases.len()})
    }
}

// ── retrieval stack ──────────────────────────────────────────────────────────────────────────

struct Stack {
    emb: Box<dyn embed::Embedder>,
    rr: embed::FastReranker,
}

fn load_stack(store: &KnowledgeStore) -> R<Stack> {
    let emb = embed::embedder_for_id(store.embedder_id()).map_err(err)?;
    let rr = embed::rerank::load_offline(embed::DEFAULT_RERANKER)
        .ok_or("the reranker is not available offline; build with --features bundled-models")?
        .map_err(err)?;
    Ok(Stack { emb, rr })
}

/// The title as stored (the oracle predates display and index titles and keeps reading it).
fn stored_title<'a>(store: &'a KnowledgeStore, source: &str) -> &'a str {
    store.source(source).map_or("", |s| s.title.as_str())
}

fn passage_of(store: &KnowledgeStore, row: usize) -> String {
    let c = &store.chunks()[row];
    embed_text_for(stored_title(store, &c.source), &c.heading_path, &c.text)
}

/// One reranker run per (query, passage) pair; pairs with the same query share a call, and
/// calls run in parallel. Returns logits in input order.
fn judge(rr: &dyn Reranker, pairs: &[(String, String)]) -> R<Vec<f32>> {
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (i, (q, _)) in pairs.iter().enumerate() {
        match groups.iter_mut().find(|(g, _)| g == q) {
            Some(g) => g.1.push(i),
            None => groups.push((q.clone(), vec![i])),
        }
    }
    let res: Vec<Result<Vec<f32>, String>> = groups
        .par_iter()
        .map(|(q, idx)| {
            let ps: Vec<&str> = idx.iter().map(|&i| pairs[i].1.as_str()).collect();
            rr.score(q, &ps).map_err(err)
        })
        .collect();
    let mut out = vec![f32::NAN; pairs.len()];
    for ((_, idx), r) in groups.iter().zip(res) {
        let r = r?;
        for (&i, s) in idx.iter().zip(r) {
            out[i] = s;
        }
    }
    Ok(out)
}

fn topic_intent(q: &str) -> bool {
    static RE: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    let res = RE.get_or_init(|| {
        [
            r"(?i)^(what|everything) do (you|i) know about (.+?)\??$",
            r"(?i)^tell me (everything )?about (.+)$",
            r"(?i)^(summari[sz]e|overview of|give me an overview of|recap) (.+)$",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    let q = q.trim();
    res.iter().any(|r| r.is_match(q))
}

/// `bridge_sentence(s, c)` (§6.2): the first sentence of s containing one of `forms`, cut to
/// 48 tokens; if the form occurs only in the title or headings, the context header plus the
/// first sentence.
fn bridge_sentence(store: &KnowledgeStore, row: usize, forms: &[&str]) -> String {
    let c = &store.chunks()[row];
    let sents = split_sentences(&c.text);
    for s in &sents {
        let low = collapse_ws(s).to_lowercase();
        if forms.iter().any(|f| contains_word(&low, f)) {
            return cut_tokens(&collapse_ws(s), BRIDGE_TOKENS);
        }
    }
    let first = sents.first().copied().unwrap_or("");
    let head = context_header(stored_title(store, &c.source), &c.heading_path);
    cut_tokens(&collapse_ws(&format!("{head} {first}")), BRIDGE_TOKENS)
}

struct Cand {
    row: u32,
    seed: u32,
    concept: u32,
    matched: u32,
    via: Via,
    n_records: usize,
}

/// The bridge concepts of a seed: eligible concepts of the chunk, none of whose index terms is
/// a query term, best 12 by IDF (ties: normalised form).
fn bridge_concepts(idx: &ConceptIndex, row: usize, qterms: &HashSet<String>) -> (Vec<u32>, Vec<Value>) {
    let mut all: Vec<(u32, bool)> = idx.row_concepts[row].clone();
    all.sort_by(|a, b| {
        idx.concepts[a.0 as usize]
            .df
            .cmp(&idx.concepts[b.0 as usize].df)
            .then_with(|| idx.concepts[a.0 as usize].norm.cmp(&idx.concepts[b.0 as usize].norm))
    });
    let mut keep = vec![];
    let mut info = vec![];
    for (c, body) in all {
        let mut v = idx.concept_json(c);
        let mut reason: Option<&str> = idx.why_not(c);
        if reason.is_none() {
            let mut hit = false;
            for_each_term(&idx.concepts[c as usize].norm, |t| hit |= qterms.contains(t));
            if hit {
                reason = Some("QUERY_TERM");
            }
        }
        if reason.is_none() && keep.len() >= CONCEPTS_PER_SEED {
            reason = Some("BEYOND_12");
        }
        if reason.is_none() {
            keep.push(c);
        }
        v["excluded"] = json!(reason);
        v["in_body"] = json!(body);
        info.push(v);
    }
    (keep, info)
}

struct QueryCtx {
    qterms: HashSet<String>,
}

fn run_oracle(questions: &Path, gold: &Path, out: &Path, judge_cats: &str) -> R<()> {
    let home = sandbox_home()?;
    let sage = open_store(&home)?;
    let store = sage.store().map_err(err)?.unwrap();
    let stack = load_stack(store)?;
    let retriever = Retriever::new(store, Some(stack.emb.as_ref())).map_err(err)?.with_reranker(&stack.rr);
    let lex = retriever.lexical_index();
    let idx = ConceptIndex::build(store);
    eprintln!("concept index: {} concepts over {} chunks in {} ms", idx.concepts.len(), store.len(), idx.build_ms);
    let qs = read_jsonl(questions)?;
    let gold: Value = serde_json::from_str(&fs::read_to_string(gold).map_err(err)?).map_err(err)?;
    let judge_cats: HashSet<&str> = judge_cats.split(',').map(str::trim).collect();
    let chunks = store.chunks();
    let emb_of = |row: usize| store.embedding_row(row);
    let mut records = vec![];
    let t_all = Instant::now();
    for q in &qs {
        let qid = q["id"].as_str().unwrap_or("?").to_string();
        let qtext = q["question"].as_str().unwrap_or("").to_string();
        let cat = q["category"].as_str().unwrap_or("").to_string();
        let t0 = Instant::now();
        let mut qemb = stack.emb.embed_query(&qtext).map_err(err)?;
        normalise(&mut qemb);
        let ro = RetrieveOptions { top_k: 5, ..RetrieveOptions::default() };
        let trace = retriever.retrieve_embedded(&qtext, Some(&qemb), &ro).map_err(err)?;
        let search_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let hits = &trace.result.hits;
        let conf = trace.result.confidence;
        let hit_rows: Vec<usize> = hits.iter().map(|h| store.row_of(h.chunk_id).unwrap()).collect();
        let head10: Vec<Value> = trace
            .candidates
            .iter()
            .filter(|c| c.rerank_score.is_some())
            .take(10)
            .enumerate()
            .map(|(i, c)| json!({"rank": i + 1, "chunk_id": c.chunk_id, "source": c.source, "logit": c.rerank_score,
                                 "relevance": c.relevance}))
            .collect();
        let hits_json: Vec<Value> = hits
            .iter()
            .enumerate()
            .map(|(i, h)| json!({"rank": i + 1, "chunk_id": h.chunk_id, "source": h.source, "logit": h.rerank_score,
                                 "score": h.score, "relevance": h.relevance, "dense": h.dense_score}))
            .collect();
        let qt = lex.query_terms(&qtext);
        let ctx = QueryCtx { qterms: qt.terms.iter().map(|t| t.term.clone()).collect() };
        // Seeds: top 3 with logit ≥ L_seed.
        let seeds: Vec<usize> = (0..hits.len().min(N_SEEDS))
            .filter(|&i| hits[i].rerank_score.map(|l| l >= L_SEED).unwrap_or(false))
            .map(|i| hit_rows[i])
            .collect();
        // G2: unexplained query mass.
        let mut covered: HashSet<String> = HashSet::new();
        for &s in &seeds {
            for (sent, _) in chunk_sentences(store, s) {
                for_each_term(sent, |t| {
                    covered.insert(t.to_string());
                });
            }
        }
        let u_mass = if qt.total_idf > 0.0 {
            qt.terms.iter().filter(|t| !covered.contains(&t.term)).map(|t| t.idf).sum::<f32>() / qt.total_idf
        } else {
            0.0
        };
        // Bridge concepts per seed.
        let mut seed_concepts: Vec<(usize, Vec<u32>)> = vec![];
        let mut seed_info = vec![];
        for &s in &seeds {
            let (keep, info) = bridge_concepts(&idx, s, &ctx.qterms);
            seed_info.push(json!({"chunk_id": chunks[s].id, "source": chunks[s].source, "concepts": info,
                                  "bridge": keep.iter().map(|&c| idx.concepts[c as usize].norm.clone()).collect::<Vec<_>>()}));
            seed_concepts.push((s, keep));
        }
        // Candidates.
        let hit_sets: Vec<HashSet<String>> = hit_rows.iter().map(|&r| token_set(&chunks[r].text)).collect();
        let hit_set: HashSet<usize> = hit_rows.iter().copied().collect();
        let mut by_row: BTreeMap<u32, Cand> = BTreeMap::new();
        let mut touches = 0usize;
        let mut dup_skips = 0usize;
        for (s, cs) in seed_concepts.iter() {
            for &c in cs {
                for (b, via, m) in idx.matches(c) {
                    if touches >= MAX_TOUCHES {
                        break;
                    }
                    touches += 1;
                    let bu = b as usize;
                    if hit_set.contains(&bu) || chunks[bu].source == chunks[*s].source {
                        continue;
                    }
                    let bt = token_set(&chunks[bu].text);
                    let dup = hit_rows.iter().zip(&hit_sets).any(|(&h, hs)| {
                        let j = jaccard(&bt, hs);
                        j > DUP_JACCARD || (j > DUP_COS_JACCARD && dot(emb_of(bu), emb_of(h)) > DUP_COS)
                    });
                    if dup {
                        dup_skips += 1;
                        continue;
                    }
                    let better = |old: &Cand| {
                        let (io, inew) = (idx.idf(old.concept), idx.idf(c));
                        inew > io
                    };
                    match by_row.get_mut(&b) {
                        Some(old) => {
                            old.n_records += 1;
                            if better(old) {
                                let n = old.n_records;
                                *old = Cand { row: b, seed: *s as u32, concept: c, matched: m, via, n_records: n };
                            }
                        }
                        None => {
                            by_row.insert(b, Cand { row: b, seed: *s as u32, concept: c, matched: m, via, n_records: 1 });
                        }
                    }
                }
            }
        }
        // Prefilter scores.
        let mut qres = qemb.clone();
        for &s in &seeds {
            let es = emb_of(s);
            let p = dot(&qemb, es);
            for (x, e) in qres.iter_mut().zip(es) {
                *x -= p * e;
            }
        }
        normalise(&mut qres);
        let cands: Vec<&Cand> = by_row.values().collect();
        let f_dense: Vec<f32> = cands.iter().map(|c| dot(&qemb, emb_of(c.row as usize))).collect();
        let f_res: Vec<f32> = cands.iter().map(|c| dot(&qres, emb_of(c.row as usize))).collect();
        let idfs: Vec<f32> = cands.iter().map(|c| idx.idf(c.concept)).collect();
        let order = |key: &dyn Fn(usize, usize) -> std::cmp::Ordering| -> Vec<usize> {
            let mut o: Vec<usize> = (0..cands.len()).collect();
            o.sort_by(|&a, &b| key(a, b).then(cands[a].row.cmp(&cands[b].row)));
            o
        };
        let o_dense = order(&|a, b| f_dense[b].total_cmp(&f_dense[a]));
        let o_res = order(&|a, b| f_res[b].total_cmp(&f_res[a]));
        let o_idf = order(&|a, b| idfs[b].total_cmp(&idfs[a]).then(f_res[b].total_cmp(&f_res[a])));
        // Judge every candidate (trace mode): r_b with q ⊕ bridge sentence, and ℓ(q, b).
        let do_judge = judge_cats.contains(cat.as_str()) && !cands.is_empty();
        let queries: Vec<String> = cands
            .iter()
            .map(|c| {
                let k = &idx.concepts[c.concept as usize];
                let bs = bridge_sentence(store, c.seed as usize, &[k.norm.as_str()]);
                format!("{qtext}\n{bs}")
            })
            .collect();
        let (mut r_b, mut l_plain) = (vec![None; cands.len()], vec![None; cands.len()]);
        let mut judge_ms = 0.0;
        if do_judge {
            let tj = Instant::now();
            let pairs: Vec<(String, String)> = cands
                .iter()
                .zip(&queries)
                .map(|(c, qq)| (qq.clone(), cut_tokens(&passage_of(store, c.row as usize), PASSAGE_TOKENS)))
                .collect();
            let rb = judge(&stack.rr, &pairs)?;
            judge_ms = tj.elapsed().as_secs_f64() * 1000.0;
            let plain_pairs: Vec<(String, String)> =
                cands.iter().map(|c| (qtext.clone(), passage_of(store, c.row as usize))).collect();
            let lp = judge(&stack.rr, &plain_pairs)?;
            for i in 0..cands.len() {
                r_b[i] = Some(rb[i]);
                l_plain[i] = Some(lp[i]);
            }
        }
        let cand_json: Vec<Value> = cands
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let pos = |o: &Vec<usize>| o.iter().position(|&x| x == i).map(|p| p + 1);
                json!({"chunk_id": chunks[c.row as usize].id, "source": chunks[c.row as usize].source,
                       "seed": chunks[c.seed as usize].id, "concept": idx.concepts[c.concept as usize].norm,
                       "concept_kind": idx.concepts[c.concept as usize].kind.as_str(),
                       "matched": idx.concepts[c.matched as usize].norm, "via": c.via.as_str(),
                       "idf": idfs[i], "f_dense": f_dense[i], "f_res": f_res[i],
                       "rank_dense": pos(&o_dense), "rank_res": pos(&o_res), "rank_idf_res": pos(&o_idf),
                       "r_b": r_b[i], "l_plain": l_plain[i], "n_records": c.n_records, "judge_query": queries[i]})
            })
            .collect();
        // slot(): the lowest-ranked unprotected redundant-source hit.
        let shares = |s: usize, h: usize| -> bool {
            seed_concepts
                .iter()
                .find(|(r, _)| *r == s)
                .map(|(_, cs)| cs.iter().any(|&c| idx.matches(c).iter().any(|&(b, _, _)| b as usize == h)))
                .unwrap_or(false)
        };
        let slot_of = |seeds: &[usize]| -> Option<usize> {
            for i in (1..hits.len()).rev() {
                let h = &hits[i];
                if !hits[..i].iter().any(|x| x.source == h.source) {
                    continue;
                }
                if h.relevance >= Confidence::Medium {
                    continue;
                }
                let hr = hit_rows[i];
                if seeds.iter().any(|&s| chunks[s].source != h.source && shares(s, hr)) {
                    continue;
                }
                return Some(i);
            }
            None
        };
        let slot = slot_of(&seeds);
        let slot_json = slot.map(|i| {
            json!({"rank": i + 1, "chunk_id": hits[i].chunk_id, "logit": hits[i].rerank_score, "source": hits[i].source})
        });
        // O1 and the target's judge score (association questions with gold).
        let g = &gold[&qid];
        let gold_rows = |role: &str| -> Vec<usize> {
            g["facts"]
                .as_array()
                .map(|fs| {
                    fs.iter()
                        .filter(|f| f["role"] == role)
                        .flat_map(|f| f["ids"].as_array().cloned().unwrap_or_default())
                        .filter_map(|v| v.as_u64().and_then(|id| store.row_of(id)))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut o1 = Value::Null;
        let mut target_judge = vec![];
        if cat == "association" {
            let anchors = gold_rows("anchor");
            let targets = gold_rows("target");
            let tset: HashSet<usize> = targets.iter().copied().collect();
            let mut shared = vec![];
            for &a in &anchors {
                let (bridge, _) = bridge_concepts(&idx, a, &ctx.qterms);
                for &(c, _) in &idx.row_concepts[a] {
                    if !idx.eligible(c) {
                        continue;
                    }
                    for (b, via, m) in idx.matches(c) {
                        if tset.contains(&(b as usize)) && chunks[b as usize].source != chunks[a].source {
                            shared.push(json!({"anchor": chunks[a].id, "target": chunks[b as usize].id,
                                               "concept": idx.concepts[c as usize].norm, "matched": idx.concepts[m as usize].norm,
                                               "via": via.as_str(), "bridge_concept": bridge.contains(&c)}));
                        }
                    }
                }
            }
            let any = !shared.is_empty();
            let strict = shared.iter().any(|s| s["bridge_concept"] == true);
            o1 = json!({"shared": any, "strict": strict, "pairs": shared,
                        "anchor_ids": anchors.iter().map(|&r| chunks[r].id).collect::<Vec<_>>(),
                        "target_ids": targets.iter().map(|&r| chunks[r].id).collect::<Vec<_>>()});
            // r_b for targets that are not candidates: judged against the best anchor seed
            // (or the first anchor chunk) through the shared concept, if any.
            if judge_cats.contains("association") {
                for &t in &targets {
                    if by_row.contains_key(&(t as u32)) || hit_set.contains(&t) {
                        continue;
                    }
                    let a = anchors.iter().copied().find(|a| seeds.contains(a)).or(anchors.first().copied());
                    let Some(a) = a else { continue };
                    let form = o1["pairs"]
                        .as_array()
                        .and_then(|ps| ps.iter().find(|p| p["anchor"] == chunks[a].id && p["target"] == chunks[t].id))
                        .and_then(|p| p["concept"].as_str().map(String::from));
                    let bs = bridge_sentence(store, a, &[form.as_deref().unwrap_or("\u{0}")]);
                    let qq = format!("{qtext}\n{bs}");
                    let r = judge(&stack.rr, &[(qq.clone(), cut_tokens(&passage_of(store, t), PASSAGE_TOKENS))])?[0];
                    let l = judge(&stack.rr, &[(qtext.clone(), passage_of(store, t))])?[0];
                    target_judge.push(json!({"chunk_id": chunks[t].id, "via_anchor": chunks[a].id, "concept": form,
                                             "r_b": r, "l_plain": l, "judge_query": qq}));
                }
            }
        }
        records.push(json!({
            "id": qid, "category": cat, "question": qtext, "confidence": conf, "search_ms": search_ms,
            "topic_intent": topic_intent(&qtext), "hits": hits_json, "head10": head10,
            "seeds": seeds.iter().map(|&s| chunks[s].id).collect::<Vec<_>>(), "u_mass": u_mass,
            "query_terms": qt.terms.iter().map(|t| json!({"term": t.term, "idf": t.idf, "df": t.df})).collect::<Vec<_>>(),
            "seed_info": seed_info, "touches": touches, "dup_skips": dup_skips,
            "candidates": cand_json, "judged": do_judge, "judge_ms_all": judge_ms,
            "p2": {"dense": o_dense.iter().take(2).map(|&i| chunks[cands[i].row as usize].id).collect::<Vec<_>>(),
                   "residual": o_res.iter().take(2).map(|&i| chunks[cands[i].row as usize].id).collect::<Vec<_>>(),
                   "idf_residual": o_idf.iter().take(2).map(|&i| chunks[cands[i].row as usize].id).collect::<Vec<_>>()},
            "slot": slot_json, "o1": o1, "target_judge": target_judge,
        }));
        eprintln!("{qid}: conf={conf:?} seeds={} cands={} judged={do_judge}", seeds.len(), cands.len());
    }
    let meta = json!({"store_chunks": store.len(), "sources": store.sources().len(), "concepts": idx.concepts.len(),
                      "concept_index_ms": idx.build_ms, "seconds": t_all.elapsed().as_secs_f64(), "loadavg_end": loadavg(),
                      "reranker": stack.rr.id(), "embedder": store.embedder_id(),
                      "constants": {"n_seeds": N_SEEDS, "l_seed": L_SEED, "concepts_per_seed": CONCEPTS_PER_SEED,
                                    "hub_df": HUB_DF, "generic_df": GENERIC_DF, "number_max_df": NUMBER_MAX_DF,
                                    "case_ratio": CASE_RATIO, "bridge_tokens": BRIDGE_TOKENS, "passage_tokens": PASSAGE_TOKENS,
                                    "max_touches": MAX_TOUCHES}});
    let v = json!({"meta": meta, "questions": records});
    fs::write(out, serde_json::to_string_pretty(&v).unwrap()).map_err(err)?;
    eprintln!("wrote {}", out.display());
    Ok(())
}

// ── latency (item 6) ─────────────────────────────────────────────────────────────────────────

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let k = ((v.len() - 1) as f64 * p).round() as usize;
    v[k]
}

fn latency(trace: &Path, reps: usize, out: &Path, label: &str, rank_key: &str) -> R<()> {
    let home = sandbox_home()?;
    let sage = open_store(&home)?;
    let store = sage.store().map_err(err)?.unwrap();
    let stack = load_stack(store)?;
    let retriever = Retriever::new(store, Some(stack.emb.as_ref())).map_err(err)?.with_reranker(&stack.rr);
    let tr: Value = serde_json::from_str(&fs::read_to_string(trace).map_err(err)?).map_err(err)?;
    // The pairs the judge would see: per question with plain confidence ≠ none and no topic
    // intent, the top 2 candidates by `rank_key` (the frozen prefilter).
    let mut work: Vec<(String, String, Vec<(String, String)>)> = vec![];
    for q in tr["questions"].as_array().unwrap() {
        if q["confidence"] == "none" || q["topic_intent"] == true {
            continue;
        }
        let mut cs: Vec<&Value> = q["candidates"].as_array().unwrap().iter().collect();
        if cs.is_empty() {
            continue;
        }
        cs.sort_by_key(|c| c[rank_key].as_u64().unwrap_or(u64::MAX));
        let pairs: Vec<(String, String)> = cs
            .iter()
            .take(2)
            .map(|c| {
                let row = store.row_of(c["chunk_id"].as_u64().unwrap()).unwrap();
                (c["judge_query"].as_str().unwrap().to_string(), cut_tokens(&passage_of(store, row), PASSAGE_TOKENS))
            })
            .collect();
        work.push((q["id"].as_str().unwrap().to_string(), q["question"].as_str().unwrap().to_string(), pairs));
    }
    // Warm-up: load models, first ONNX runs.
    for (_, qt, pairs) in work.iter().take(2) {
        let _ = judge(&stack.rr, pairs)?;
        let _ = retriever.retrieve(qt, &RetrieveOptions { top_k: 5, ..RetrieveOptions::default() }).map_err(err)?;
    }
    let mut judge_ms = vec![];
    let mut search_ms = vec![];
    let mut loads = vec![loadavg()];
    let t = Instant::now();
    for rep in 0..reps {
        // Alternate the order of the two measurements across repeats.
        for (_, qt, pairs) in &work {
            let mut run_judge = || -> R<()> {
                let t0 = Instant::now();
                let s = judge(&stack.rr, pairs)?;
                judge_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                std::hint::black_box(s);
                Ok(())
            };
            let mut run_search = || -> R<()> {
                let t0 = Instant::now();
                let r = retriever.retrieve(qt, &RetrieveOptions { top_k: 5, ..RetrieveOptions::default() }).map_err(err)?;
                search_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                std::hint::black_box(r);
                Ok(())
            };
            if rep % 2 == 0 {
                run_judge()?;
                run_search()?;
            } else {
                run_search()?;
                run_judge()?;
            }
        }
        loads.push(loadavg());
    }
    let n_pairs: Vec<usize> = work.iter().map(|w| w.2.len()).collect();
    let (j50, j95) = (pct(&mut judge_ms.clone(), 0.5), pct(&mut judge_ms.clone(), 0.95));
    let (s50, s95) = (pct(&mut search_ms.clone(), 0.5), pct(&mut search_ms.clone(), 0.95));
    let v = json!({"label": label, "rank_key": rank_key, "questions": work.iter().map(|w| w.0.clone()).collect::<Vec<_>>(), "pairs_per_call": n_pairs,
                   "reps": reps, "n_calls": judge_ms.len(), "judge_ms": {"p50": j50, "p95": j95},
                   "search_ms": {"p50": s50, "p95": s95}, "loadavg": loads, "seconds": t.elapsed().as_secs_f64(),
                   "rayon_threads": rayon::current_num_threads()});
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    fs::write(out, serde_json::to_string_pretty(&v).unwrap()).map_err(err)?;
    Ok(())
}

// ── map gate G0 (item 7) ─────────────────────────────────────────────────────────────────────

/// Indices of the `k` largest `score(j)`, j ≠ i, best first (ties by index).
fn top_k_by(n: usize, i: usize, k: usize, score: impl Fn(usize) -> f32) -> Vec<u32> {
    let mut v: Vec<(f32, u32)> = (0..n).filter(|&j| j != i).map(|j| (score(j), j as u32)).collect();
    let k = k.min(v.len());
    let cmp = |a: &(f32, u32), b: &(f32, u32)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
    if k < v.len() {
        v.select_nth_unstable_by(k, cmp);
        v.truncate(k);
    }
    v.sort_by(cmp);
    v.into_iter().map(|x| x.1).collect()
}

struct Lattice {
    dims: Vec<usize>,
    units: usize,
    coords: Vec<[f32; 3]>,
    nbrs: Vec<Vec<u32>>, // Chebyshev distance ≤ 1, self included
}

impl Lattice {
    fn new(dims: &[usize]) -> Self {
        let units: usize = dims.iter().product();
        let k = dims.len();
        let mut coords = vec![[0f32; 3]; units];
        for (u, c) in coords.iter_mut().enumerate() {
            let mut r = u;
            for a in (0..k).rev() {
                c[a] = (r % dims[a]) as f32;
                r /= dims[a];
            }
        }
        let idx = |c: &[i64]| -> Option<usize> {
            let mut u = 0usize;
            for a in 0..k {
                if c[a] < 0 || c[a] >= dims[a] as i64 {
                    return None;
                }
                u = u * dims[a] + c[a] as usize;
            }
            Some(u)
        };
        let mut nbrs = vec![vec![]; units];
        for u in 0..units {
            let base: Vec<i64> = (0..k).map(|a| coords[u][a] as i64).collect();
            let offs: Vec<Vec<i64>> = if k == 3 {
                let mut v = vec![];
                for x in -1..=1 {
                    for y in -1..=1 {
                        for z in -1..=1 {
                            v.push(vec![x, y, z]);
                        }
                    }
                }
                v
            } else {
                let mut v = vec![];
                for x in -1..=1 {
                    for y in -1..=1 {
                        v.push(vec![x, y]);
                    }
                }
                v
            };
            for o in offs {
                let c: Vec<i64> = base.iter().zip(&o).map(|(b, d)| b + d).collect();
                if let Some(v) = idx(&c) {
                    nbrs[u].push(v as u32);
                }
            }
        }
        Lattice { dims: dims.to_vec(), units, coords, nbrs }
    }
}

/// Separable Gaussian smoothing of per-unit vectors over the lattice (non-periodic).
fn gauss_conv(lat: &Lattice, d: usize, data: &[f32], sigma: f32) -> Vec<f32> {
    let mut cur = data.to_vec();
    let k = lat.dims.len();
    for axis in 0..k {
        let len = lat.dims[axis];
        let stride: usize = lat.dims[axis + 1..].iter().product();
        let g: Vec<f32> = (0..len).map(|t| (-(t as f32).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
        let mut next = vec![0f32; cur.len()];
        // line starts: units whose coordinate on `axis` is 0
        let starts: Vec<usize> = (0..lat.units).filter(|&u| lat.coords[u][axis] == 0.0).collect();
        let outs: Vec<(usize, Vec<f32>)> = starts
            .par_iter()
            .map(|&s| {
                let mut line = vec![0f32; len * d];
                for i in 0..len {
                    let o = &mut line[i * d..(i + 1) * d];
                    for j in 0..len {
                        let w = g[i.abs_diff(j)];
                        let src = &cur[(s + j * stride) * d..(s + j * stride + 1) * d];
                        for (x, y) in o.iter_mut().zip(src) {
                            *x += w * y;
                        }
                    }
                }
                (s, line)
            })
            .collect();
        for (s, line) in outs {
            for i in 0..len {
                next[(s + i * stride) * d..(s + i * stride + 1) * d].copy_from_slice(&line[i * d..(i + 1) * d]);
            }
        }
        cur = next;
    }
    cur
}

/// Top-`k` principal components (unit vectors, by eigenvalue) of the rows of `x` (n × d),
/// by subspace iteration on the covariance, then Rayleigh–Ritz. Deterministic.
fn pca(x: &[f32], n: usize, d: usize, k: usize) -> (Vec<f32>, Vec<Vec<f32>>, Vec<f32>) {
    let mut mean = vec![0f64; d];
    for i in 0..n {
        for j in 0..d {
            mean[j] += x[i * d + j] as f64;
        }
    }
    for m in mean.iter_mut() {
        *m /= n as f64;
    }
    let cov: Vec<f64> = (0..n)
        .into_par_iter()
        .fold(
            || vec![0f64; d * d],
            |mut c, i| {
                let r: Vec<f64> = (0..d).map(|j| x[i * d + j] as f64 - mean[j]).collect();
                for a in 0..d {
                    let ra = r[a];
                    for b in a..d {
                        c[a * d + b] += ra * r[b];
                    }
                }
                c
            },
        )
        .reduce(
            || vec![0f64; d * d],
            |mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += y;
                }
                a
            },
        );
    let mut c = cov;
    for a in 0..d {
        for b in a..d {
            let v = c[a * d + b] / n as f64;
            c[a * d + b] = v;
            c[b * d + a] = v;
        }
    }
    let mut rng = StdRng::seed_from_u64(SEED);
    let mut q: Vec<Vec<f64>> = (0..k).map(|_| (0..d).map(|_| rng.gen::<f64>() - 0.5).collect()).collect();
    let mul = |v: &Vec<f64>| -> Vec<f64> { (0..d).map(|a| (0..d).map(|b| c[a * d + b] * v[b]).sum()).collect() };
    let orth = |q: &mut Vec<Vec<f64>>| {
        for i in 0..q.len() {
            for j in 0..i {
                let p: f64 = q[i].iter().zip(&q[j]).map(|(a, b)| a * b).sum();
                let qj = q[j].clone();
                for (a, b) in q[i].iter_mut().zip(qj) {
                    *a -= p * b;
                }
            }
            let nn: f64 = q[i].iter().map(|a| a * a).sum::<f64>().sqrt();
            for a in q[i].iter_mut() {
                *a /= nn;
            }
        }
    };
    orth(&mut q);
    for _ in 0..300 {
        q = q.iter().map(&mul).collect();
        orth(&mut q);
    }
    // Rayleigh–Ritz on the k-dim subspace (Jacobi on k × k).
    let cq: Vec<Vec<f64>> = q.iter().map(&mul).collect();
    let mut t: Vec<Vec<f64>> = (0..k).map(|i| (0..k).map(|j| q[i].iter().zip(&cq[j]).map(|(a, b)| a * b).sum()).collect()).collect();
    let mut v: Vec<Vec<f64>> = (0..k).map(|i| (0..k).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    for _ in 0..100 {
        for p in 0..k {
            for r in p + 1..k {
                if t[p][r].abs() < 1e-15 {
                    continue;
                }
                let theta = (t[r][r] - t[p][p]) / (2.0 * t[p][r]);
                let tt = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let tt = if theta == 0.0 { 1.0 } else { tt };
                let cs = 1.0 / (tt * tt + 1.0).sqrt();
                let sn = tt * cs;
                for m in 0..k {
                    let (a, b) = (t[m][p], t[m][r]);
                    t[m][p] = cs * a - sn * b;
                    t[m][r] = sn * a + cs * b;
                }
                for m in 0..k {
                    let (a, b) = (t[p][m], t[r][m]);
                    t[p][m] = cs * a - sn * b;
                    t[r][m] = sn * a + cs * b;
                }
                for m in 0..k {
                    let (a, b) = (v[m][p], v[m][r]);
                    v[m][p] = cs * a - sn * b;
                    v[m][r] = sn * a + cs * b;
                }
            }
        }
    }
    let mut comps: Vec<(f64, Vec<f64>)> = (0..k)
        .map(|j| {
            let mut vec = vec![0f64; d];
            for i in 0..k {
                for a in 0..d {
                    vec[a] += v[i][j] * q[i][a];
                }
            }
            // sign: the largest-magnitude coordinate positive
            let m = vec.iter().cloned().fold(0f64, |acc, x| if x.abs() > acc.abs() { x } else { acc });
            if m < 0.0 {
                for a in vec.iter_mut() {
                    *a = -*a;
                }
            }
            (t[j][j], vec)
        })
        .collect();
    comps.sort_by(|a, b| b.0.total_cmp(&a.0));
    (
        mean.iter().map(|&m| m as f32).collect(),
        comps.iter().map(|c| c.1.iter().map(|&x| x as f32).collect()).collect(),
        comps.iter().map(|c| c.0 as f32).collect(),
    )
}

struct SomOut {
    bmu: Vec<u32>,
    pos: Vec<f32>, // n × 3 (2D: third coordinate 0)
    te: f32,
    occupied: usize,
    max_per_unit: usize,
    median_occupied: f32,
    seconds: f64,
}

fn bmu2(x: &[f32], w: &[f32], units: usize, d: usize) -> (u32, u32, Vec<f32>) {
    let mut best = (f32::NEG_INFINITY, 0u32);
    let mut second = (f32::NEG_INFINITY, 0u32);
    let mut sims = vec![0f32; units];
    for u in 0..units {
        let s = dot(x, &w[u * d..(u + 1) * d]);
        sims[u] = s;
        if s > best.0 {
            second = best;
            best = (s, u as u32);
        } else if s > second.0 {
            second = (s, u as u32);
        }
    }
    (best.1, second.1, sims)
}

/// Batch spherical SOM (§8.2): PCA init, `epochs` epochs, Gaussian σ from L/2 down to 0.7
/// (geometric), unit-norm prototypes; positions by soft-argmax (β = 30) over the BMU and its
/// lattice neighbours, clipped to ±0.5 unit.
fn train_som(x: &[f32], n: usize, d: usize, dims: &[usize], pcs: &[Vec<f32>], eig: &[f32], mean: &[f32], epochs: usize) -> SomOut {
    let t = Instant::now();
    let lat = Lattice::new(dims);
    let k = dims.len();
    let mut w = vec![0f32; lat.units * d];
    for u in 0..lat.units {
        let row = &mut w[u * d..(u + 1) * d];
        row.copy_from_slice(mean);
        for a in 0..k {
            let half = (dims[a] as f32 - 1.0) / 2.0;
            let tt = if half > 0.0 { (lat.coords[u][a] - half) / half } else { 0.0 };
            let s = tt * 2.0 * eig[a].max(0.0).sqrt();
            for (r, p) in row.iter_mut().zip(&pcs[a]) {
                *r += s * p;
            }
        }
        normalise(row);
    }
    let s0 = *dims.iter().max().unwrap() as f32 / 2.0;
    let s1 = 0.7f32;
    for e in 0..epochs {
        let sigma = if epochs > 1 { s0 * (s1 / s0).powf(e as f32 / (epochs - 1) as f32) } else { s1 };
        let bmus: Vec<u32> = (0..n).into_par_iter().map(|i| bmu2(&x[i * d..(i + 1) * d], &w, lat.units, d).0).collect();
        let mut sums = vec![0f32; lat.units * d];
        for i in 0..n {
            let u = bmus[i] as usize;
            for (s, v) in sums[u * d..(u + 1) * d].iter_mut().zip(&x[i * d..(i + 1) * d]) {
                *s += v;
            }
        }
        let sm = gauss_conv(&lat, d, &sums, sigma);
        for u in 0..lat.units {
            let mut row = sm[u * d..(u + 1) * d].to_vec();
            if normalise(&mut row) > 1e-9 {
                w[u * d..(u + 1) * d].copy_from_slice(&row);
            }
        }
    }
    let res: Vec<(u32, u32, [f32; 3])> = (0..n)
        .into_par_iter()
        .map(|i| {
            let (b, b2, sims) = bmu2(&x[i * d..(i + 1) * d], &w, lat.units, d);
            let bu = b as usize;
            let mut num = [0f64; 3];
            let mut den = 0f64;
            for &v in &lat.nbrs[bu] {
                let wt = (30.0 * (sims[v as usize] - sims[bu]) as f64).exp();
                den += wt;
                for a in 0..3 {
                    num[a] += wt * lat.coords[v as usize][a] as f64;
                }
            }
            let mut p = [0f32; 3];
            for a in 0..3 {
                let c = lat.coords[bu][a];
                p[a] = ((num[a] / den) as f32).clamp(c - 0.5, c + 0.5);
            }
            (b, b2, p)
        })
        .collect();
    let bmu: Vec<u32> = res.iter().map(|r| r.0).collect();
    let te = res.iter().filter(|r| !lat.nbrs[r.0 as usize].contains(&r.1)).count() as f32 / n as f32;
    let mut occ = vec![0usize; lat.units];
    for &b in &bmu {
        occ[b as usize] += 1;
    }
    let mut occupied: Vec<usize> = occ.iter().copied().filter(|&c| c > 0).collect();
    occupied.sort_unstable();
    let median = if occupied.is_empty() { 0.0 } else { occupied[occupied.len() / 2] as f32 };
    SomOut {
        bmu,
        pos: res.iter().flat_map(|r| r.2).collect(),
        te,
        occupied: occupied.len(),
        max_per_unit: occupied.last().copied().unwrap_or(0),
        median_occupied: median,
        seconds: t.elapsed().as_secs_f64(),
    }
}

fn map_knn(pos: &[f32], n: usize, k: usize) -> Vec<Vec<u32>> {
    (0..n)
        .into_par_iter()
        .map(|i| {
            let pi = &pos[i * 3..i * 3 + 3];
            top_k_by(n, i, k, |j| {
                let pj = &pos[j * 3..j * 3 + 3];
                -((pi[0] - pj[0]).powi(2) + (pi[1] - pj[1]).powi(2) + (pi[2] - pj[2]).powi(2))
            })
        })
        .collect()
}

fn sorted_sets(v: &[Vec<u32>], k: usize) -> Vec<Vec<u32>> {
    v.iter()
        .map(|l| {
            let mut s: Vec<u32> = l.iter().take(k).copied().collect();
            s.sort_unstable();
            s
        })
        .collect()
}

fn within(sets: &[Vec<u32>], a: u32, b: u32) -> f64 {
    let x = sets[a as usize].binary_search(&b).is_ok() as u8 as f64;
    let y = sets[b as usize].binary_search(&a).is_ok() as u8 as f64;
    (x + y) / 2.0
}

fn map_g0(out: &Path, gold: Option<&Path>, gammas: &str, epochs: usize) -> R<()> {
    let home = sandbox_home()?;
    let sage = open_store(&home)?;
    let store = sage.store().map_err(err)?.unwrap();
    let n = store.len();
    let d = store.dim();
    let chunks = store.chunks();
    let t_all = Instant::now();
    let mut e: Vec<f32> = store.embedding_matrix().to_vec();
    for i in 0..n {
        normalise(&mut e[i * d..(i + 1) * d]);
    }
    let mut src_ids: HashMap<&str, u32> = HashMap::new();
    let src: Vec<u32> = chunks
        .iter()
        .map(|c| {
            let k = src_ids.len() as u32;
            *src_ids.entry(c.source.as_str()).or_insert(k)
        })
        .collect();
    let n_src = src_ids.len();
    let is_dev: Vec<bool> = chunks.iter().map(|c| !c.source.contains("/corpus/distractors/")).collect();
    let mut rows_of_src: Vec<Vec<u32>> = vec![vec![]; n_src];
    for (i, &s) in src.iter().enumerate() {
        rows_of_src[s as usize].push(i as u32);
    }
    eprintln!("map: {n} chunks ({} dev), {n_src} sources; load {}", is_dev.iter().filter(|&&x| x).count(), loadavg());
    // Exact neighbours (cosine on the original embeddings).
    let t = Instant::now();
    let exact50: Vec<Vec<u32>> =
        (0..n).into_par_iter().map(|i| top_k_by(n, i, 50, |j| dot(&e[i * d..(i + 1) * d], &e[j * d..(j + 1) * d]))).collect();
    let exact_secs = t.elapsed().as_secs_f64();
    eprintln!("exact kNN in {exact_secs:.1}s");
    let ex10 = sorted_sets(&exact50, 10);
    let ex50 = sorted_sets(&exact50, 50);
    // Entity-bridge pairs from the concept extractor (rules 1-3, eligible concepts, different sources).
    let t = Instant::now();
    let idx = ConceptIndex::build(store);
    let mut pairs_dev: HashSet<(u32, u32)> = HashSet::new();
    let mut pairs_all: HashSet<(u32, u32)> = HashSet::new();
    for a in 0..n {
        for &(c, _) in &idx.row_concepts[a] {
            if !idx.eligible(c) {
                continue;
            }
            for (b, _, _) in idx.matches(c) {
                let bu = b as usize;
                if src[bu] == src[a] {
                    continue;
                }
                let p = ((a as u32).min(b), (a as u32).max(b));
                if is_dev[a] && is_dev[bu] {
                    pairs_dev.insert(p);
                }
                pairs_all.insert(p);
            }
        }
    }
    let mut rng = StdRng::seed_from_u64(SEED);
    let mut pd: Vec<(u32, u32)> = pairs_dev.into_iter().collect();
    pd.sort_unstable();
    let mut pa: Vec<(u32, u32)> = pairs_all.into_iter().collect();
    pa.sort_unstable();
    let n_pairs_all = pa.len();
    if pa.len() > 200_000 {
        pa.shuffle(&mut rng);
        pa.truncate(200_000);
        pa.sort_unstable();
    }
    let control = |pairs: &[(u32, u32)], rng: &mut StdRng| -> Vec<(u32, u32)> {
        pairs
            .iter()
            .map(|&(a, b)| {
                let ra = &rows_of_src[src[a as usize] as usize];
                let rb = &rows_of_src[src[b as usize] as usize];
                (ra[rng.gen_range(0..ra.len())], rb[rng.gen_range(0..rb.len())])
            })
            .collect()
    };
    let cd = control(&pd, &mut rng);
    let ca = control(&pa, &mut rng);
    // Gold association pairs (anchor × target chunks).
    let mut gold_pairs: Vec<(u32, u32)> = vec![];
    if let Some(g) = gold {
        let gv: Value = serde_json::from_str(&fs::read_to_string(g).map_err(err)?).map_err(err)?;
        for (_, q) in gv.as_object().unwrap() {
            if q["category"] != "association" {
                continue;
            }
            let ids = |role: &str| -> Vec<u32> {
                q["facts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|f| f["role"] == role)
                    .flat_map(|f| f["ids"].as_array().cloned().unwrap_or_default())
                    .filter_map(|v| v.as_u64().and_then(|id| store.row_of(id)).map(|r| r as u32))
                    .collect()
            };
            let (an, ta) = (ids("anchor"), ids("target"));
            if let (Some(&a), Some(&b)) = (an.first(), ta.first()) {
                gold_pairs.push((a, b));
            }
        }
    }
    eprintln!("pairs: dev {} all {} (sampled {}) gold {}; {:.1}s", pd.len(), n_pairs_all, pa.len(), gold_pairs.len(), t.elapsed().as_secs_f64());
    let prox = |sets50: &[Vec<u32>], sets10: &[Vec<u32>]| -> Value {
        let f = |ps: &[(u32, u32)], s: &[Vec<u32>]| -> f64 {
            if ps.is_empty() {
                return f64::NAN;
            }
            ps.iter().map(|&(a, b)| within(s, a, b)).sum::<f64>() / ps.len() as f64
        };
        let (bd, cdv, ba, cav) = (f(&pd, sets50), f(&cd, sets50), f(&pa, sets50), f(&ca, sets50));
        json!({"dev": {"bridge_within50": bd, "control_within50": cdv, "ratio50": bd / cdv,
                       "bridge_within10": f(&pd, sets10), "control_within10": f(&cd, sets10)},
               "all": {"bridge_within50": ba, "control_within50": cav, "ratio50": ba / cav,
                       "bridge_within10": f(&pa, sets10), "control_within10": f(&ca, sets10)},
               "gold_assoc_within50": f(&gold_pairs, sets50), "gold_assoc_within10": f(&gold_pairs, sets10)})
    };
    let quality = |m50: &[Vec<u32>]| -> Value {
        let m10 = sorted_sets(m50, 10);
        let m50s = sorted_sets(m50, 50);
        let kept = |rows: &mut dyn Iterator<Item = usize>| -> (f64, f64, usize) {
            let (mut a, mut b, mut c) = (0f64, 0f64, 0usize);
            for i in rows {
                let e10 = &ex10[i];
                a += e10.iter().filter(|x| m10[i].binary_search(x).is_ok()).count() as f64 / 10.0;
                b += e10.iter().filter(|x| m50s[i].binary_search(x).is_ok()).count() as f64 / 10.0;
                c += 1;
            }
            (a / c as f64, b / c as f64, c)
        };
        let (k10, k50, _) = kept(&mut (0..n));
        let (k10d, k50d, _) = kept(&mut (0..n).filter(|&i| is_dev[i]));
        let same_src = (0..n).map(|i| m10[i].iter().filter(|&&j| src[j as usize] == src[i]).count() as f64 / 10.0).sum::<f64>() / n as f64;
        let mut v = json!({"knn10_kept": k10, "knn10_kept_dev": k10d, "exact10_in_map50": k50, "exact10_in_map50_dev": k50d,
                           "same_source_map10": same_src});
        v["bridge"] = prox(&m50s, &m10);
        v
    };
    let mut results = serde_json::Map::new();
    // Reference: the exact embedding space itself.
    {
        let same = (0..n).map(|i| ex10[i].iter().filter(|&&j| src[j as usize] == src[i]).count() as f64 / 10.0).sum::<f64>() / n as f64;
        results.insert("exact".into(), json!({"same_source_map10": same, "bridge": prox(&ex50, &ex10)}));
    }
    // Random and hash placement (γ-independent).
    {
        let mut r2 = StdRng::seed_from_u64(SEED + 1);
        let pos: Vec<f32> = (0..n * 3).map(|_| r2.gen::<f32>()).collect();
        let m = map_knn(&pos, n, 50);
        results.insert("random".into(), quality(&m));
        let pos: Vec<f32> = (0..n)
            .flat_map(|i| {
                // v0.6-style: hash the quantised (sign) vector into a 256³ grid.
                let mut h: u64 = 0xcbf29ce484222325;
                let row = &e[i * d..(i + 1) * d];
                for ch in row.chunks(8) {
                    let mut byte = 0u8;
                    for (bit, &x) in ch.iter().enumerate() {
                        if x > 0.0 {
                            byte |= 1 << bit;
                        }
                    }
                    h ^= byte as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                [(h & 255) as f32, ((h >> 8) & 255) as f32, ((h >> 16) & 255) as f32]
            })
            .collect();
        let m = map_knn(&pos, n, 50);
        results.insert("hash".into(), quality(&m));
        eprintln!("random/hash done; load {}", loadavg());
    }
    let l3 = ((n as f64 / 6.0).cbrt().round() as usize).clamp(4, 16);
    let l2 = ((l3 * l3 * l3) as f64).sqrt().round() as usize;
    for gs in gammas.split(',') {
        let gamma: f32 = gs.trim().parse().map_err(err)?;
        // x_i = normalise(e_i − γ μ_src(i))
        let mut mu = vec![0f32; n_src * d];
        for i in 0..n {
            for j in 0..d {
                mu[src[i] as usize * d + j] += e[i * d + j];
            }
        }
        for s in 0..n_src {
            let c = rows_of_src[s].len() as f32;
            for j in 0..d {
                mu[s * d + j] /= c;
            }
        }
        let mut x = e.clone();
        for i in 0..n {
            for j in 0..d {
                x[i * d + j] -= gamma * mu[src[i] as usize * d + j];
            }
            normalise(&mut x[i * d..(i + 1) * d]);
        }
        let (mean, pcs, eig) = pca(&x, n, d, 3);
        // PCA-3 placement.
        let pos: Vec<f32> = (0..n)
            .flat_map(|i| {
                let r: Vec<f32> = (0..d).map(|j| x[i * d + j] - mean[j]).collect();
                [dot(&r, &pcs[0]), dot(&r, &pcs[1]), dot(&r, &pcs[2])]
            })
            .collect();
        let m = map_knn(&pos, n, 50);
        results.insert(format!("pca3_g{gs}"), quality(&m));
        for (name, dims) in [(format!("som3d_{l3}_g{gs}"), vec![l3, l3, l3]), (format!("som2d_{l2}_g{gs}"), vec![l2, l2])] {
            let som = train_som(&x, n, d, &dims, &pcs, &eig, &mean, epochs);
            let m = map_knn(&som.pos, n, 50);
            let mut q = quality(&m);
            // the cell variant: exact neighbours whose BMU is the BMU or a lattice neighbour
            let lat = Lattice::new(&dims);
            let cell = (0..n)
                .map(|i| {
                    let nb = &lat.nbrs[som.bmu[i] as usize];
                    ex10[i].iter().filter(|&&j| nb.contains(&som.bmu[j as usize])).count() as f64 / 10.0
                })
                .sum::<f64>()
                / n as f64;
            q["exact10_in_cell_nbhd"] = json!(cell);
            q["topographic_error"] = json!(som.te);
            q["units"] = json!(lat.units);
            q["occupied_units"] = json!(som.occupied);
            q["max_per_unit"] = json!(som.max_per_unit);
            q["median_per_occupied_unit"] = json!(som.median_occupied);
            q["train_seconds"] = json!(som.seconds);
            eprintln!("{name}: kept {:.3} in {:.1}s; load {}", q["knn10_kept"].as_f64().unwrap_or(0.0), som.seconds, loadavg());
            results.insert(name, q);
        }
    }
    let v = json!({"meta": {"chunks": n, "dev_chunks": is_dev.iter().filter(|&&x| x).count(), "sources": n_src,
                            "lattice_3d": l3, "lattice_2d": l2, "epochs": epochs, "gammas": gammas,
                            "pairs_dev": pd.len(), "pairs_all": n_pairs_all, "pairs_all_sampled": pa.len(),
                            "gold_pairs": gold_pairs.len(), "exact_knn_seconds": exact_secs,
                            "seconds": t_all.elapsed().as_secs_f64(), "loadavg_end": loadavg(),
                            "concepts": idx.concepts.len()},
                   "placements": results});
    fs::write(out, serde_json::to_string_pretty(&v).unwrap()).map_err(err)?;
    eprintln!("wrote {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_strip_possessives_and_join_connectors() {
        let t = "Oona's spare radar heads; v2.3 at 10.0.0.5 on 8443/tcp. Mei-Lin's crew.";
        let toks: Vec<&str> = token_spans(t).iter().map(|&(a, b)| &t[a..b]).collect();
        assert_eq!(toks, vec!["Oona", "spare", "radar", "heads", "v2.3", "at", "10.0.0.5", "on", "8443/tcp", "Mei-Lin", "crew"]);
    }

    #[test]
    fn classes() {
        assert_eq!(classify("KES-1418"), Tc::Identifier);
        assert_eq!(classify("2026"), Tc::Other);
        assert_eq!(classify("4417"), Tc::Number);
        assert_eq!(classify("10.0.0.5"), Tc::Identifier);
        assert_eq!(classify("QA"), Tc::Acronym);
        assert_eq!(classify("Teo"), Tc::Cap);
        assert_eq!(classify("e.g"), Tc::Other);
        assert!(stoplisted("XII") && stoplisted("I") && stoplisted("December") && !stoplisted("Oona"));
    }

    #[test]
    fn phrases_components_and_the() {
        let case = CaseStats::default();
        let mut out = vec![];
        extract_sentence("The pilot runs at Hallgarth Farms Cooperative near Linthorpe, with The Old Mill and Rohde & Schwarz kit.", false, &case, &mut out);
        let phrases: Vec<&str> = out.iter().filter(|o| o.kind == Kind::Phrase).map(|o| o.norm.as_str()).collect();
        assert_eq!(phrases, vec!["hallgarth farms cooperative", "old mill", "rohde & schwarz"]);
        let standalone: Vec<&str> = out.iter().filter(|o| o.kind == Kind::Name && o.standalone).map(|o| o.norm.as_str()).collect();
        assert_eq!(standalone, vec!["linthorpe"]);
        out.clear();
        extract_sentence("Feldspar's launch customer is the Vale of Tarrow Water Board.", false, &case, &mut out);
        assert!(out.iter().any(|o| o.norm == "vale of tarrow water board" && o.comps.len() == 4));
    }

    #[test]
    fn cut_tokens_cuts_at_word_ends() {
        let t = "one two three four five six seven eight nine ten";
        let c = cut_tokens(t, 6);
        assert!(estimate_tokens(&c) <= 6 && c.starts_with("one two"));
        assert_eq!(cut_tokens("short", 48), "short");
    }
}
