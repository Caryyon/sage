//! `sage` CLI front end of the Memory Cube research build (`--features cube`; design §10.2 and
//! amendment A3 §18.7). Included by `sage.rs` as a module; not a binary of its own.

use super::{confirm, fail, open_sage, plural, print_json, print_learn_report, stderr_is_terminal};
use sage::app::{cube_ask_json, cube_search_json, display_title, snippet, Arm, CubeOptions, DreamOptions, Gate, SearchOptions};

/// The `--cube*` flags of `search` and `ask`.
#[derive(clap::Args, Clone, Debug)]
pub struct CubeFlags {
    /// Memory Cube (research build): run a cube arm on top of plain retrieval
    #[arg(long)]
    pub cube: bool,
    /// Cube arm: corr (corrections win), bridge (bridge memories), bridge-corr (both; the default)
    #[arg(long, value_enum, value_name = "ARM", requires = "cube")]
    pub cube_arm: Option<CubeArmArg>,
    /// Bridge gate: registered (δ_B 0.5, floor −1.6) or tight (A3's K13 step: δ_B 1.5, floor 0.0)
    #[arg(long, value_enum, value_name = "GATE", requires = "cube")]
    pub cube_gate: Option<CubeGateArg>,
    /// Add every fused bridge key (rank, cosine, BM25) to the cube object
    #[arg(long, requires = "cube")]
    pub cube_trace: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum CubeArmArg {
    Corr,
    Bridge,
    BridgeCorr,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum CubeGateArg {
    Registered,
    Tight,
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
    /// Allow the LLM configured in [llm] (only the exploratory --bridge-verify llm uses it)
    #[arg(long)]
    pub llm: bool,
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
    /// Run the v0.6 NCA-grid dream (brain.bin) instead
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
        },
        gate: match f.cube_gate.unwrap_or(CubeGateArg::Registered) {
            CubeGateArg::Registered => Gate::Registered,
            CubeGateArg::Tight => Gate::Tight,
        },
        trace: f.cube_trace,
    }
}

/// `sage search --cube`.
pub fn run_search(query: &str, limit: usize, json: bool, lexical_only: bool, f: &CubeFlags) {
    use sage::knowledge::Confidence;
    let sage = open_sage();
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
        if let Some(c) = r.hit_info.get(i) {
            if let Some(via) = &c.via {
                let partner = via["partner"].as_u64().and_then(rank_of).map(|n| format!("[{n}]")).unwrap_or_else(|| "another passage".into());
                note = format!("  (related to {partner} through {})", via["concept"].as_str().unwrap_or("a shared name"));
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
        println!();
    }
}

/// `sage ask --cube`.
pub fn run_ask(question: &str, json: bool, no_llm: bool, k: usize, lexical_only: bool, record_access: bool, f: &CubeFlags) {
    use sage::app::AskOptions;
    let sage = open_sage();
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
        "Cube index: {} chunk{}, {} concepts; checked {} new chunk{}; {} supersession record{} ({} confirmed).",
        i.chunks,
        plural(i.chunks),
        i.concepts,
        i.checked,
        plural(i.checked),
        i.records,
        plural(i.records),
        i.confirmed
    )
}

/// `sage learn --cube`.
pub fn run_learn(paths: &[std::path::PathBuf], recursive: bool, embedder: Option<String>, important: bool, json: bool) {
    use sage::app::LearnOptions;
    let mut sage = open_sage();
    let opts = LearnOptions { recursive, embedder, important, progress: !json && stderr_is_terminal(), ..LearnOptions::default() };
    let (report, index) = sage.learn_cube(paths, &opts).unwrap_or_else(|e| fail(e));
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

/// `sage remember --cube`.
pub fn run_remember(text: &str, important: bool, json: bool) {
    let mut sage = open_sage();
    let (r, index) = sage.remember_cube(text, important).unwrap_or_else(|e| fail(e));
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
    };
    let sage = open_sage();
    let v = sage.dream(&opts).unwrap_or_else(|e| fail(e));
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
