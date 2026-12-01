//! `sage` CLI front end of the Memory Cube research build (`--features cube`; design §10.2,
//! amendment A3 §18.7 and amendment A5 §20.4). Included by `sage.rs` as a module; not a binary of
//! its own.

use super::{confirm, fail, open_sage, plural, print_json, print_learn_report, stderr_is_terminal};
use sage::app::{
    cube_ask_json, cube_search_json, display_title, snippet, Arm, CubeOptions, Detector, DreamOptions, Gate, SearchOptions,
};

/// The `--cube*` flags of `search` and `ask`.
#[derive(clap::Args, Clone, Debug)]
pub struct CubeFlags {
    /// Memory Cube (research build): run a cube arm on top of plain retrieval
    #[arg(long)]
    pub cube: bool,
    /// Cube arm: corr (corrections win), bridge (bridge memories), bridge-corr (both; the default);
    /// A7: infer (inference memories from `sage dream --llm --infer`), llmq (one LLM follow-up
    /// query), infer-llmq (both)
    #[arg(long, value_enum, value_name = "ARM", requires = "cube")]
    pub cube_arm: Option<CubeArmArg>,
    /// Bridge gate: registered (A3: δ_B 0.5 over the best returned hit, floor −1.6), tight (A3's
    /// K13 step: δ_B 1.5, floor 0.0), a5 (A5's GB5′: δ_B 0.5 over the best hit the bridge would
    /// remove, keys tried in decreasing r) or a5-tight (GB5′ with δ_B 1.5, floor 0.0)
    #[arg(long, value_enum, value_name = "GATE", requires = "cube")]
    pub cube_gate: Option<CubeGateArg>,
    /// Add every fused bridge key (rank, cosine, BM25) to the cube object
    #[arg(long, requires = "cube")]
    pub cube_trace: bool,
    /// Amendment A9: the LLM prompt set (a JSON file) for the llmq arms; its sha256 enters the
    /// search's params_hash. Without it, A7's prompts
    #[arg(long, value_name = "FILE", requires = "cube")]
    pub cube_prompts: Option<std::path::PathBuf>,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum CubeArmArg {
    Corr,
    Bridge,
    BridgeCorr,
    Infer,
    Llmq,
    InferLlmq,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum CubeGateArg {
    Registered,
    Tight,
    A5,
    A5Tight,
}

/// `--cube-corr`: the corrections detector of `learn`, `remember` and `dream` (A5 §20.3).
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum CubeCorrArg {
    /// A3's detector (v1; the default)
    A3,
    /// A5's detector v2 (CORR5)
    A5,
}

impl CubeCorrArg {
    pub fn detector(c: Option<CubeCorrArg>) -> Detector {
        match c {
            Some(CubeCorrArg::A5) => Detector::V2,
            Some(CubeCorrArg::A3) | None => Detector::V1,
        }
    }
}

/// `sage cube …` (research build; read-only views of the cube files).
#[derive(clap::Subcommand, Clone, Debug)]
pub enum CubeCommands {
    /// List every supersession record (cube.index.bin and cube.bin): both chunks' sources and
    /// sentence spans, the type, detector, cue and its position, and the cosine
    Review {
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Include the two sentences of each record
        #[arg(long)]
        text: bool,
    },
    /// List every inference memory of `sage dream --llm --infer` (amendment A7): the statement,
    /// both chunks and their sources, the route and the group
    Inferences {
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Include both passages as the LLM read them
        #[arg(long)]
        text: bool,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum BridgeVerifyArg {
    None,
    Llm,
}

/// `sage dream` in a cube build.
#[derive(clap::Args, Clone, Debug)]
pub struct CubeDreamArgs {
    /// Print the digest as one JSON object on stdout (the human lines go to stderr)
    #[arg(long)]
    pub json: bool,
    /// Build no bridge memories (the A3 NULL arm)
    #[arg(long)]
    pub no_bridges: bool,
    /// Allow the LLM configured in [llm] (used by --infer and the exploratory --bridge-verify llm)
    #[arg(long)]
    pub llm: bool,
    /// Amendment A7: infer statements from pairs of passages of different sources with the LLM,
    /// verify them, and store the supported ones as inference memories (needs --llm)
    #[arg(long, requires = "llm")]
    pub infer: bool,
    /// With --infer: make every call but store nothing (A7's NULL arm)
    #[arg(long, requires = "infer")]
    pub infer_no_store: bool,
    /// Amendment A9: with --infer, the LLM prompt set (a JSON file) for the generation and
    /// verification calls; its sha256 enters the dream's params_hash. Without it, A7's prompts
    #[arg(long, value_name = "FILE", requires = "infer")]
    pub infer_prompts: Option<std::path::PathBuf>,
    /// Verify candidate bridge keys with the LLM before keeping them (exploratory; needs --llm)
    #[arg(long, value_enum, default_value = "none")]
    pub bridge_verify: BridgeVerifyArg,
    /// LLM calls at most (with --bridge-verify llm)
    #[arg(long, value_name = "K", default_value_t = 20)]
    pub llm_calls: usize,
    /// Recorded in the digest; A3's dream uses no randomness (default: the store's created_at)
    #[arg(long)]
    pub seed: Option<u64>,
    /// Stop embedding bridge keys after this many seconds ("stopped_early": an eval run where it binds is invalid)
    #[arg(long, value_name = "S")]
    pub budget_secs: Option<f64>,
    /// Corrections detector of the dream's supersession pass (D9): a3 (default) or a5 (detector v2)
    #[arg(long, value_enum, value_name = "DETECTOR")]
    pub cube_corr: Option<CubeCorrArg>,
    /// Run the product's dream instead (what `sage dream` runs in a default build: the concept
    /// index and corrections with detector v2, no bridges)
    #[arg(long, conflicts_with_all = ["no_bridges", "llm", "infer", "cube_corr", "grid"])]
    pub product: bool,
    /// Run the v0.6 NCA-grid dream (brain.bin) instead (needs --features research)
    #[arg(long)]
    pub grid: bool,
    /// With --grid: show the last dream summaries instead of running a new dream
    #[arg(long, requires = "grid")]
    pub show: bool,
    /// With --grid: number of dream steps to run
    #[arg(short, long, default_value_t = 5)]
    pub steps: usize,
}

fn options(f: &CubeFlags) -> CubeOptions {
    CubeOptions {
        arm: match f.cube_arm.unwrap_or(CubeArmArg::BridgeCorr) {
            CubeArmArg::Corr => Arm::Corr,
            CubeArmArg::Bridge => Arm::Bridge,
            CubeArmArg::BridgeCorr => Arm::BridgeCorr,
            CubeArmArg::Infer => Arm::Infer,
            CubeArmArg::Llmq => Arm::Llmq,
            CubeArmArg::InferLlmq => Arm::InferLlmq,
        },
        gate: match f.cube_gate.unwrap_or(CubeGateArg::Registered) {
            CubeGateArg::Registered => Gate::Registered,
            CubeGateArg::Tight => Gate::Tight,
            CubeGateArg::A5 => Gate::A5,
            CubeGateArg::A5Tight => Gate::A5Tight,
        },
        trace: f.cube_trace,
    }
}

/// The sage of a cube command, with the A9 prompt set `path` names (if any).
fn open_with_prompts(path: Option<&std::path::Path>) -> sage::app::Sage {
    let set = path.map(|p| {
        std::sync::Arc::new(sage::cube::prompts::PromptSet::load(p).unwrap_or_else(|e| fail(e)))
    });
    open_sage().with_llm_prompts(set)
}

/// `sage search --cube`.
pub fn run_search(query: &str, limit: usize, json: bool, lexical_only: bool, f: &CubeFlags) {
    use sage::knowledge::Confidence;
    let sage = open_with_prompts(f.cube_prompts.as_deref());
    let r = sage.search_cube(query, &SearchOptions { limit, lexical_only }, &options(f)).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&cube_search_json(&r));
        return;
    }
    let result = &r.result;
    if result.hits.is_empty() {
        println!("No passages match \"{query}\".");
        return;
    }
    if result.confidence == Confidence::None {
        println!("Nothing I've learned clearly matches \"{query}\". Closest passages:\n");
    }
    let rank_of = |id: u64| result.hits.iter().position(|h| h.chunk_id == id).map(|p| p + 1);
    for (i, h) in result.hits.iter().enumerate() {
        let mut note = String::new();
        let mut added = String::new();
        if let Some(c) = r.hit_info.get(i) {
            if let Some(via) = &c.via {
                match via["kind"].as_str() {
                    Some("inference") => {
                        let mut ranks: Vec<usize> = [Some(h.chunk_id), via["partner"].as_u64()].into_iter().flatten().filter_map(rank_of).collect();
                        ranks.sort_unstable();
                        let from = match ranks.as_slice() {
                            [a, b] => format!("[{a}] and [{b}]"),
                            _ => format!("[{}] and another passage", i + 1),
                        };
                        added = format!(
                            "    ↳ added because SAGE inferred while dreaming (from {from}): “{}”",
                            sage::app::terminal_safe(via["statement"].as_str().unwrap_or(""))
                        );
                    }
                    Some("llmq") => {
                        added = format!(
                            "    ↳ added by a follow-up search the LLM proposed: “{}”",
                            sage::app::terminal_safe(via["query"].as_str().unwrap_or(""))
                        );
                    }
                    _ => {
                        let partner =
                            via["partner"].as_u64().and_then(rank_of).map(|n| format!("[{n}]")).unwrap_or_else(|| "another passage".into());
                        note = format!("  (related to {partner} through {})", via["concept"].as_str().unwrap_or("a shared name"));
                    }
                }
            }
            if let Some(by) = c.superseded_by {
                note = match rank_of(by) {
                    Some(n) => format!("  (superseded by [{n}])"),
                    None => "  (superseded by a newer memory)".to_string(),
                };
            }
        }
        println!(
            "{:>2}. {}    [relevance: {}, score {:.4}]{note}",
            i + 1,
            sage::app::terminal_safe(&display_title(&h.title, &h.heading_path)),
            serde_json::to_value(h.relevance).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
            h.score
        );
        println!("    {}", sage::app::terminal_safe(&h.source));
        println!("    {}", sage::app::terminal_safe(&snippet(&h.text, query, 240)));
        if !added.is_empty() {
            println!("{added}");
        }
        println!();
    }
}

/// `sage ask --cube`.
pub fn run_ask(question: &str, json: bool, no_llm: bool, k: usize, lexical_only: bool, record_access: bool, f: &CubeFlags) {
    use sage::app::AskOptions;
    let sage = open_with_prompts(f.cube_prompts.as_deref());
    let opts = AskOptions { no_llm, top_k: k, lexical_only, record_access };
    let (answer, r) = sage.ask_cube(question, &opts, &options(f)).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&cube_ask_json(question, &answer, &r));
        return;
    }
    println!("{}", sage::app::terminal_safe(&answer.text));
    if !answer.is_abstained() && !answer.citations.is_empty() {
        println!("\nSources:");
        for c in &answer.citations {
            println!(
                "  [{}] {} — {}",
                c.n,
                sage::app::terminal_safe(&display_title(&c.title, &c.heading_path)),
                sage::app::terminal_safe(&c.source)
            );
        }
    }
}

fn index_line(i: &sage::app::IndexReport) -> String {
    format!(
        "Cube index: {} chunk{}, {} concepts; checked {} new chunk{}{}; {} supersession record{} ({} confirmed).",
        i.chunks,
        plural(i.chunks),
        i.concepts,
        i.checked,
        plural(i.checked),
        if i.detector == 2 { " (corrections detector v2)" } else { "" },
        i.records,
        plural(i.records),
        i.confirmed
    )
}

/// `sage learn --cube [--cube-corr a3|a5]`.
pub fn run_learn(
    paths: &[std::path::PathBuf],
    recursive: bool,
    embedder: Option<String>,
    important: bool,
    json: bool,
    corr: Option<CubeCorrArg>,
) {
    use sage::app::LearnOptions;
    let mut sage = open_sage();
    let opts = LearnOptions { recursive, embedder, important, progress: !json && stderr_is_terminal(), ..LearnOptions::default() };
    let (report, index) = sage.learn_cube(paths, &opts, CubeCorrArg::detector(corr)).unwrap_or_else(|e| fail(e));
    if json {
        let mut v = serde_json::to_value(&report).unwrap_or_else(|e| fail(e));
        v["cube"] = serde_json::to_value(&index).unwrap_or_default();
        print_json(&v);
    } else {
        print_learn_report(&report, recursive);
        println!("{}", index_line(&index));
    }
    if report.failed > 0 {
        std::process::exit(1);
    }
}

/// `sage remember --cube [--cube-corr a3|a5]`.
pub fn run_remember(text: &str, important: bool, json: bool, corr: Option<CubeCorrArg>) {
    let mut sage = open_sage();
    let (r, index) = sage.remember_cube(text, important, CubeCorrArg::detector(corr)).unwrap_or_else(|e| fail(e));
    if json {
        let mut v = serde_json::to_value(&r).unwrap_or_else(|e| fail(e));
        v["cube"] = serde_json::to_value(&index).unwrap_or_default();
        print_json(&v);
    } else {
        if r.outcome == "unchanged" {
            println!("Already remembered as {} ({}).", r.source, r.title);
        } else {
            println!("Remembered as {} ({}){}.", r.source, r.title, if important { ", marked important" } else { "" });
        }
        println!("{}", index_line(&index));
    }
}

/// `sage forget --cube`.
pub fn run_forget(arg: &str, yes: bool) {
    let mut sage = open_sage();
    let targets = sage.resolve_sources(arg).unwrap_or_else(|e| fail(e));
    if !yes {
        let chunks: usize = targets.iter().map(|t| t.chunks).sum();
        eprintln!("This forgets {} chunk{} from:", chunks, plural(chunks));
        for t in &targets {
            eprintln!("  {} ({})", t.source, t.title);
        }
        if !confirm("Forget?") {
            eprintln!("Nothing was forgotten.");
            std::process::exit(1);
        }
    }
    let (r, index) = sage.forget_cube(arg).unwrap_or_else(|e| fail(e));
    for (source, n) in &r.sources {
        println!("Forgot {source} ({n} chunk{}).", plural(*n));
    }
    println!("{}", index_line(&index));
}

/// `sage dream` (A3): exactly one JSON object on stdout with `--json`.
pub fn run_dream(a: &CubeDreamArgs) {
    if a.bridge_verify == BridgeVerifyArg::Llm && !a.llm {
        fail("--bridge-verify llm needs --llm");
    }
    let opts = DreamOptions {
        bridges: !a.no_bridges,
        llm_verify: a.bridge_verify == BridgeVerifyArg::Llm,
        llm: a.llm,
        llm_calls: a.llm_calls,
        seed: a.seed,
        budget_secs: a.budget_secs,
        detector: CubeCorrArg::detector(a.cube_corr),
        infer: a.infer,
        infer_store: !a.infer_no_store,
        ..DreamOptions::default()
    };
    let sage = open_with_prompts(a.infer_prompts.as_deref());
    let v = sage.dream_cube(&opts).unwrap_or_else(|e| fail(e));
    let lines: Vec<String> =
        v["digest"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if a.json {
        for l in &lines {
            eprintln!("{l}");
        }
        print_json(&v);
    } else {
        for l in &lines {
            println!("{l}");
        }
    }
}

/// `sage cube …`.
pub fn run_cube(cmd: &CubeCommands) {
    match cmd {
        CubeCommands::Review { json, text } => {
            let sage = open_sage();
            let v = sage.cube_review(*text).unwrap_or_else(|e| fail(e));
            if *json {
                print_json(&v);
                return;
            }
            let recs = v["records"].as_array().cloned().unwrap_or_default();
            println!(
                "{} supersession record{} ({} confirmed, {} to review among live ones).",
                recs.len(),
                plural(recs.len()),
                v["confirmed"],
                v["suspect"]
            );
            for r in &recs {
                println!(
                    "  [{}] {} {} → {} ({}; detector {}; cue {}{}{})",
                    r["section"].as_str().unwrap_or(""),
                    r["status"].as_str().unwrap_or(""),
                    sage::app::terminal_safe(r["old_source"].as_str().unwrap_or("?")),
                    sage::app::terminal_safe(r["new_source"].as_str().unwrap_or("?")),
                    r["vtype"].as_str().unwrap_or(""),
                    r["detector"],
                    r["cue"].as_str().unwrap_or("none"),
                    r["cue_pos"].as_str().map(|p| format!(" in the {p}")).unwrap_or_default(),
                    r["cosine"].as_f64().map(|c| format!("; cos {c:.3}")).unwrap_or_default(),
                );
                if *text {
                    println!("      old: {}", sage::app::terminal_safe(r["old_sentence"].as_str().unwrap_or("")));
                    println!("      new: {}", sage::app::terminal_safe(r["new_sentence"].as_str().unwrap_or("")));
                }
            }
        }
        CubeCommands::Inferences { json, text } => {
            let sage = open_sage();
            let v = sage.cube_inferences(*text).unwrap_or_else(|e| fail(e));
            if *json {
                print_json(&v);
                return;
            }
            let list = v["inferences"].as_array().cloned().unwrap_or_default();
            println!("{} inference memor{} (SAGE's own statements, not sources).", list.len(), if list.len() == 1 { "y" } else { "ies" });
            for m in &list {
                println!(
                    "  #{} [{}{}] {} + {}",
                    m["id"],
                    m["route"].as_str().unwrap_or("?"),
                    m["group"].as_str().map(|g| format!(": {}", sage::app::terminal_safe(g))).unwrap_or_default(),
                    sage::app::terminal_safe(m["a_source"].as_str().unwrap_or("?")),
                    sage::app::terminal_safe(m["b_source"].as_str().unwrap_or("?")),
                );
                println!("      “{}”", sage::app::terminal_safe(m["statement"].as_str().unwrap_or("")));
                if *text {
                    println!("      A: {}", sage::app::terminal_safe(m["a_passage"].as_str().unwrap_or("")));
                    println!("      B: {}", sage::app::terminal_safe(m["b_passage"].as_str().unwrap_or("")));
                }
            }
        }
    }
}
