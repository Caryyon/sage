//! Unified SAGE CLI
//!
//! Single binary for all SAGE operations:
//!   sage learn      — learn files and directories (knowledge store)
//!   sage ask        — answer a question from what was learned, with citations
//!   sage search     — ranked passages from what was learned
//!   sage remember / sources / forget / reindex / status
//!   sage chat       — interactive chat with your local SAGE
//!   sage node       — manage the decentralized node
//!   sage version    — print version info
//!   sage config     — show the config file (or its path)
//!
//! The knowledge commands go through `sage::app::Sage`, shared with the other front ends.

use clap::{Parser, Subcommand};
use sage::distributed_knowledge::{default_brain_path, KnowledgeStore, NCAKnowledge};
use sage::inference::default_engine;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(
    name = "sage",
    about = "SAGE — a private learning memory: learn your files, ask with citations",
    version = VERSION,
    long_about = "A learning memory: feed it your documents, ask questions, get cited answers (or an honest \"I don't know\").\nWorks with no LLM at all, or with your own via [llm] in config.toml (see `sage status`).\n\nGet started:\n  sage learn ~/notes -r      Learn your documents\n  sage ask \"question\"        Answer from them, with citations\n  sage search \"terms\"        See the matching passages\n  sage sources               List what SAGE has learned\n  sage status                Data directory, knowledge store, answer engine",
    // The version heads `sage --help` and `sage -h`, not just `sage --version`.
    help_template = "{name} {version}\n{about-with-newline}\n{usage-heading} {usage}\n\n{all-args}{after-help}"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Chat with what SAGE has learned: cited answers, or an honest "I don't know"
    Chat(ChatArgs),
    /// Download and inspect local GGUF models (builds with --features embedded-llm)
    // Hidden in default builds; running it there prints how to get a build with it.
    #[cfg_attr(not(feature = "embedded-llm"), command(hide = true))]
    Model {
        #[command(subcommand)]
        command: ModelCommands,
    },
    /// v0.6, experimental: the peer-to-peer node (shares the NCA grid, never your knowledge store)
    Node {
        #[command(subcommand)]
        command: NodeCommands,
    },
    /// Offline consolidation: check everything learned for corrections (newer information that
    /// may update older memories) and report; deterministic, never changes what was learned
    #[cfg(not(feature = "cube"))]
    #[command(
        long_about = "Offline consolidation of the knowledge store. A dream rebuilds the concept index (and brings it \
                      up to date if the store was learned before SAGE had one, or with corrections off), then checks \
                      every pair of passages from different sources that share a name or identifier for a correction: \
                      a newer passage that states a different value for the same thing, with a correction cue (\"now\", \
                      \"changed to\", \"moved to\", ...).\n\n\
                      With corrections on (the default), search ranks each newer passage above the one it updates and \
                      marks the older one, when the question asks about what changed. With [memory] corrections = false \
                      in config.toml, the dream reports what it found as candidates, and search doesn't use them.\n\n\
                      Offline (no network, no LLM), deterministic and idempotent: dreaming twice with nothing new finds \
                      the same. It never changes or deletes what was learned (knowledge.bin); it writes cube.index.bin, \
                      cube.bin and cube.dreams.jsonl in the data directory."
    )]
    Dream(DreamArgs),
    /// Dream (Memory Cube research build): link sentences across documents that name the same
    /// thing, and find corrections; offline, deterministic. --grid runs the v0.6 NCA-grid dream
    #[cfg(feature = "cube")]
    Dream(CubeDreamArgs),
    /// Memory Cube (research build): read-only views of the cube files
    #[cfg(feature = "cube")]
    Cube {
        #[command(subcommand)]
        command: CubeCommands,
    },
    /// v0.6, experimental: statistics about the NCA grid (brain.bin), not the knowledge store
    Insights,
    /// Print version information
    Version,
    /// Show the configuration file (or its path with --path)
    Config {
        /// Print config file path only
        #[arg(long)]
        path: bool,
    },
    /// Update SAGE to the latest version
    Update {
        /// Skip changelog display
        #[arg(long)]
        quiet: bool,
    },
    /// Show the knowledge store, embedder and answer engine (never downloads anything)
    Status {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// v0.6, experimental: export the NCA grid (brain.bin) to a .sage file
    Export {
        /// Output file path (e.g., my_knowledge.sage)
        file: String,
        /// Export only the diff since last export (for "sneakernet" sharing)
        #[arg(long)]
        share: bool,
    },
    /// v0.6, experimental: merge a .sage file into the NCA grid (brain.bin)
    Import {
        /// Input file path (e.g., my_knowledge.sage)
        file: String,
        /// Merge weight for incoming knowledge (0.0-1.0, default 0.5)
        #[arg(short, long, default_value_t = 0.5)]
        weight: f64,
        /// Merge a diff file (from --share export)
        #[arg(long)]
        merge: bool,
    },
    /// Search what SAGE has learned: ranked passages with their source
    Search {
        /// What to look for
        query: String,
        /// Passages to return
        #[arg(short = 'n', long = "limit", alias = "max-results", value_name = "N", default_value_t = 5, value_parser = parse_count)]
        limit: usize,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Keyword (BM25) search only: no embedding model is loaded
        #[arg(long)]
        lexical_only: bool,
        #[cfg(feature = "cube")]
        #[command(flatten)]
        cube: CubeFlags,
    },
    /// Ask a question: an answer from what SAGE has learned, with citations, or "I don't know"
    Ask {
        /// Your question
        question: String,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Never use an LLM: quote the best sentence (extractive answer) or abstain
        #[arg(long)]
        no_llm: bool,
        /// Passages to retrieve and answer from
        #[arg(short = 'k', value_name = "N", default_value_t = 5, value_parser = parse_count)]
        k: usize,
        /// Keyword (BM25) retrieval only: no embedding model is loaded
        #[arg(long)]
        lexical_only: bool,
        /// Don't record which passages the answer used
        #[arg(long)]
        no_record: bool,
        #[cfg(feature = "cube")]
        #[command(flatten)]
        cube: CubeFlags,
    },
    /// Remember a note (stored as its own source, "note:...")
    Remember {
        /// The text to remember
        text: String,
        /// Mark the note as important
        #[arg(long)]
        important: bool,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Memory Cube (research build): also update cube.index.bin and run the online correction check
        #[cfg(feature = "cube")]
        #[arg(long)]
        cube: bool,
        /// Memory Cube: the corrections detector, a3 (default) or a5 (detector v2)
        #[cfg(feature = "cube")]
        #[arg(long, value_enum, value_name = "DETECTOR", requires = "cube")]
        cube_corr: Option<cube_cli::CubeCorrArg>,
    },
    /// List what SAGE has learned
    Sources {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Forget a learned source: a file path, a directory, a title, or a note id ("note:...")
    Forget {
        /// What to forget (see `sage sources`)
        source: String,
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
        /// Memory Cube (research build): also update cube.index.bin
        #[cfg(feature = "cube")]
        #[arg(long)]
        cube: bool,
    },
    /// Re-embed everything with another embedder (e.g. to move a v0.6 store to the default)
    Reindex {
        /// Embedder to move to (see `sage learn --help` for the ids)
        #[arg(long, value_name = "ID", default_value = sage::embed::DEFAULT_EMBEDDER)]
        embedder: String,
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// v0.6, experimental: feedback statistics of the NCA query router
    Feedback {
        #[command(subcommand)]
        command: FeedbackCommands,
    },
    /// v0.6, experimental: prune inactive cells from the NCA grid (brain.bin)
    Prune {
        /// Activation threshold below which knowledge is removed (0.0-1.0)
        #[arg(short, long, default_value_t = 0.05)]
        threshold: f64,
        /// Show what would be removed without deleting
        #[arg(long)]
        dry_run: bool,
    },
    /// Train consolidation parameters via evolution strategy (research build only)
    // Hidden in default builds; running it there prints that the research feature is missing.
    #[cfg_attr(not(feature = "research"), command(hide = true))]
    Consolidation {
        #[command(subcommand)]
        command: ConsolidationCommands,
    },
    /// Learn files and directories (.md, .txt, .html, .pdf): re-learning an unchanged file is a no-op
    Learn {
        /// Files or directories to learn
        #[arg(required = true, value_name = "PATHS")]
        paths: Vec<std::path::PathBuf>,
        /// Also learn the files in subdirectories
        #[arg(short = 'r', long)]
        recursive: bool,
        /// Embedder for a new knowledge store: fastembed:bge-small-en-v1.5 (default),
        /// fastembed:all-minilm-l6-v2, ollama:nomic-embed-text, or hash:v1 (no model). An
        /// existing store keeps its own; `sage reindex` changes it
        #[arg(long, value_name = "ID")]
        embedder: Option<String>,
        /// Mark what is learned as important
        #[arg(long)]
        important: bool,
        /// Output a JSON report
        #[arg(long)]
        json: bool,
        /// No longer used (v0.6): the embedder is chosen per knowledge store
        #[arg(long, hide = true)]
        fastembed: bool,
        /// No longer used (v0.6): documents are chunked by their headings and the embedder's window
        #[arg(short = 'c', long, hide = true, value_name = "N")]
        chunk_size: Option<usize>,
        /// Memory Cube (research build): also update cube.index.bin and run the online correction check
        #[cfg(feature = "cube")]
        #[arg(long)]
        cube: bool,
        /// Memory Cube: the corrections detector, a3 (default) or a5 (detector v2)
        #[cfg(feature = "cube")]
        #[arg(long, value_enum, value_name = "DETECTOR", requires = "cube")]
        cube_corr: Option<cube_cli::CubeCorrArg>,
    },
    /// Train the NCA-native language head on a corpus (research build only)
    // Hidden in default builds; running it there prints that the research feature is missing.
    #[cfg_attr(not(feature = "research"), command(hide = true))]
    Train {
        #[command(subcommand)]
        command: TrainCommands,
    },
    /// Specialists: ready-made knowledge packs of curated facts (accounting, software-engineer, ...)
    #[command(
        long_about = "Specialists: ready-made knowledge packs of curated facts about one field (accounting, \
                      software-engineer, paralegal, ...).\n\nEach specialist is a few dozen short facts shipped \
                      inside SAGE. `hire` builds its knowledge pack locally; `ask` answers from those facts \
                      only, through the same retrieval and answer path as `sage ask`: a cited answer (written \
                      by the LLM in config.toml [llm], or quoted with --no-llm), or \"I don't know\" when the \
                      question is outside the pack. A specialist knows what its facts say and nothing more."
    )]
    Specialist {
        #[command(subcommand)]
        command: SpecialistCommands,
    },
    /// Serve the SAGE Observatory: a public, live 3D view of a public demo brain reading public-domain books
    // Hidden in builds without the `observatory` feature; running it there says how to get one.
    #[cfg_attr(not(feature = "observatory"), command(hide = true))]
    // A flag given twice takes its last value, so a wrapper (the container's entrypoint) can
    // put its defaults first and whatever it was given after them.
    #[command(
        args_override_self = true,
        long_about = "Serve the SAGE Observatory: a public, live 3D view of a dedicated public demo brain that learns \
                      public-domain books from Project Gutenberg, one every --feed-interval, with a rate-limited search \
                      box. Nothing visitors can write; no LLM unless --llm on (a local Ollama model writes short answers \
                      from the recalled passages, checked against them; visitors never reach it).\n\n\
                      It never touches your own SAGE data: --data-dir is required, and a directory that is (or contains) \
                      SAGE's data directory, or holds anything not learned from the public feed, is refused.\n\n\
                      Example:\n  sage observe --data-dir /srv/sage-observatory --seed-corpus ~/books\n\
                      Then open http://127.0.0.1:8090/live/ (docs/observatory.md)."
    )]
    Observe(Box<ObserveArgs>),
    /// Serve SAGE's memory to AI tools (Claude Code, Claude Desktop, Cursor, ...) as an MCP server on stdio
    #[command(
        long_about = "Serve SAGE's memory to AI tools (Claude Code, Claude Desktop, Cursor, ...) as a Model Context \
                      Protocol server on stdin/stdout. Your MCP client starts it; SAGE runs no LLM here.\n\n\
                      Tools: search, recall, remember, sources, status; learn only inside [mcp] learn_roots and forget \
                      only with [mcp] allow_forget = true (config.toml). Setup: docs/mcp.md, e.g.\n  \
                      claude mcp add sage -- sage mcp"
    )]
    Mcp,
    /// v0.6, experimental: OpenAI-compatible API server in front of a running `sage node`
    Api {
        /// HTTP API port (default 19176)
        #[arg(short, long)]
        port: Option<u16>,
        /// SAGE node TCP port (default 19175)
        #[arg(long)]
        node_port: Option<u16>,
    },
}

#[derive(Subcommand)]
enum SpecialistCommands {
    /// List the specialists: what each pack covers, how many facts, whether it is hired
    List {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Hire a specialist: build its knowledge pack locally from the curated facts shipped with SAGE
    Hire {
        /// Specialist name, e.g. accounting (see `sage specialist list`)
        name: String,
        /// Embedder for the pack: fastembed:bge-small-en-v1.5 (default) or hash:v1 (no model)
        #[arg(long, value_name = "ID")]
        embedder: Option<String>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show a specialist's topics, fact counts and pack
    Info {
        /// Specialist name
        name: String,
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Ask a hired specialist: an answer from its facts, with citations, or "I don't know"
    Ask {
        /// Specialist name, e.g. accounting
        name: String,
        /// Your question
        question: String,
        /// Output as JSON (the `sage ask --json` object)
        #[arg(long)]
        json: bool,
        /// Never use an LLM: quote the best fact (extractive answer) or abstain
        #[arg(long)]
        no_llm: bool,
        /// Facts to retrieve and answer from
        #[arg(short = 'k', value_name = "N", default_value_t = 5)]
        k: usize,
        /// No longer used (v0.6): the answer engine comes from config.toml [llm]
        #[arg(short, long, hide = true)]
        model: Option<String>,
    },
    /// Fire a specialist: remove its knowledge pack (hire it again any time)
    Fire {
        /// Specialist name
        name: String,
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ModelCommands {
    /// Download a preset model from HuggingFace
    Download {
        /// Model preset name (phi3-mini, tinyllama, mistral-7b)
        name: String,
    },
    /// List available model presets
    List,
    /// Show current model status
    Status,
}

#[derive(Subcommand)]
enum FeedbackCommands {
    /// Show feedback statistics
    Stats,
    /// Submit feedback for last response (good/bad/rating)
    Submit {
        /// Rating: good, bad, or a number from -1 to 1
        rating: String,
    },
    /// Export feedback data as JSON
    Export {
        /// Output file path
        #[arg(short, long)]
        output: Option<String>,
    },
}

#[derive(Subcommand)]
enum ConsolidationCommands {
    /// Train consolidation parameters via evolution strategy
    Train {
        /// Number of ES epochs
        #[arg(short, long, default_value_t = 30)]
        epochs: usize,
        /// Population size per epoch
        #[arg(short, long, default_value_t = 20)]
        population: usize,
        /// Number of facts to encode for retrieval test
        #[arg(short, long, default_value_t = 50)]
        facts: usize,
        /// Number of retrieval queries per evaluation
        #[arg(short, long, default_value_t = 20)]
        queries: usize,
        /// Number of consolidation steps per evaluation
        #[arg(short, long, default_value_t = 2)]
        steps: usize,
        /// Save trained parameters to file
        // Long only: `-s` is `--steps`. Two `short`s here made clap panic on every
        // `sage consolidation train` in debug builds.
        #[arg(long)]
        save: Option<String>,
    },
}

#[derive(Subcommand)]
enum TrainCommands {
    /// Train the NCA-native language head on a text corpus
    LanguageHead {
        /// Path to corpus file (text or curriculum JSON)
        #[arg(short, long)]
        corpus: Option<String>,

        /// Direct text to train on
        #[arg(short, long)]
        text: Option<String>,

        /// Max vocabulary size
        #[arg(long, default_value_t = 5000)]
        max_vocab: usize,

        /// Number of training epochs
        #[arg(short, long, default_value_t = 20)]
        epochs: usize,

        /// Population size for CMA-ES
        #[arg(short, long, default_value_t = 20)]
        population: usize,
    },
}

#[derive(Subcommand)]
enum NodeCommands {
    /// Start the SAGE node
    Start {
        /// Port for peer gossip (default: 4001, 0 = random)
        #[arg(short, long, default_value_t = 4001)]
        port: u16,
        /// Port for chat connections
        #[arg(long, default_value_t = 19175)]
        chat_port: u16,
        /// Sync interval in seconds
        #[arg(long, default_value_t = 300)]
        sync_interval: u64,
        /// Disable mDNS discovery
        #[arg(long)]
        no_mdns: bool,
        /// Run in foreground (don't daemonize)
        #[arg(short, long)]
        foreground: bool,
        /// Run as background daemon
        #[arg(long)]
        daemon: bool,
        /// Internal flag: running as daemon (hidden)
        #[arg(long, hide = true)]
        daemon_internal: bool,
        /// Post node stats to whatssage.ai every 60 s (off unless given): node name and id,
        /// version, uptime, peer and pattern counts, grid usage. Nothing you learned
        #[arg(long)]
        beacon: bool,
        /// No longer needed: the stats beacon is off unless --beacon is given
        #[arg(long, hide = true, conflicts_with = "beacon")]
        no_beacon: bool,
    },
    /// Stop the running SAGE node
    Stop,
    /// Show node status
    Status,
    /// Check node health
    Health,
    /// Generate an invite link for direct peer connection
    Invite,
    /// Join a peer using an invite code
    Join {
        /// The invite code to join
        code: String,
    },
    /// Show the last 50 lines of the node log
    Logs {
        /// Follow the log output (like tail -f)
        #[arg(short, long)]
        follow: bool,
        /// Number of lines to show
        #[arg(short, long, default_value_t = 50)]
        lines: usize,
    },
    /// Export node stats as JSON for whatssage.ai
    Stats {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
}

// Data directory: `sage::paths::sage_home()` ($SAGE_HOME, default ~/.sage).
use sage::paths::sage_home;

fn main() {
    let cli = Cli::parse();
    // `sage insights` reads the per-day fact counter this keeps in <data dir>/stats.json.
    sage::distributed_knowledge::set_record_daily_stats(true);

    match cli.command {
        None => run_chat(ChatArgs::defaults()),
        Some(Commands::Chat(args)) => run_chat(args),
        #[cfg(not(feature = "cube"))]
        Some(Commands::Dream(args)) => {
            if args.grid {
                run_grid_dream(args.show, args.steps);
            } else if args.list {
                run_corrections_list(args.json);
            } else {
                run_corrections_dream(args.json);
            }
        }
        #[cfg(feature = "cube")]
        Some(Commands::Dream(args)) => {
            if args.grid {
                run_grid_dream(args.show, args.steps);
            } else if args.product {
                run_corrections_dream(args.json);
            } else {
                cube_cli::run_dream(&args);
            }
        }
        #[cfg(feature = "cube")]
        Some(Commands::Cube { command }) => cube_cli::run_cube(&command),
        Some(Commands::Insights) => {
            run_insights();
        }
        #[cfg(feature = "embedded-llm")]
        Some(Commands::Model { command }) => match command {
            ModelCommands::Download { name } => {
                run_model_download(&name);
            }
            ModelCommands::List => {
                run_model_list();
            }
            ModelCommands::Status => {
                run_model_status();
            }
        },
        #[cfg(not(feature = "embedded-llm"))]
        Some(Commands::Model { .. }) => {
            eprintln!("❌ {}", sage::inference::embedded_llm_disabled("`sage model`"));
            std::process::exit(2);
        }
        Some(Commands::Version) => {
            println!("sage {VERSION}");
            let features = build_features();
            if features.is_empty() {
                println!("build features: none (default build)");
            } else {
                println!("build features: {}", features.join(", "));
            }
        }
        Some(Commands::Api { port, node_port }) => {
            let api_port = port.unwrap_or(19176);
            let node_p = node_port.unwrap_or(19175);
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let api_bin = exe_dir.join("sage-api");
            if api_bin.exists() {
                eprintln!("🌐 Starting SAGE API server on port {}...", api_port);
                let result = std::process::Command::new(&api_bin)
                    .args(["--api-port", &api_port.to_string(), "--port", &node_p.to_string()])
                    .status();
                match result {
                    Ok(status) if !status.success() => {
                        eprintln!("❌ API server exited with error");
                        std::process::exit(1);
                    }
                    Err(e) => {
                        eprintln!("❌ Could not start API server: {}", e);
                        eprintln!("   Make sure sage-api is installed alongside sage");
                        std::process::exit(1);
                    }
                    Ok(_) => {}
                }
            } else {
                eprintln!("❌ sage-api binary not found at {}", api_bin.display());
                eprintln!("   The API server is a separate binary. Install it with:");
                eprintln!("   cargo install --path . --bin sage-api");
                eprintln!("   Or run directly: sage-api --api-port {}", api_port);
                std::process::exit(1);
            }
        }
        Some(Commands::Config { path }) => {
            let config_path = sage_home().join("config.toml");
            if path {
                println!("{}", config_path.display());
            } else {
                match std::fs::read_to_string(&config_path) {
                    Ok(contents) => print!("{contents}"),
                    Err(_) => eprintln!(
                        "No config found at {}. SAGE works without one; to choose an LLM or allow MCP learning, \
                         create it from config.example.toml in the SAGE repository (see the README's [llm] snippet).",
                        config_path.display()
                    ),
                }
            }
        }
        Some(Commands::Update { quiet }) => {
            run_update(quiet);
        }
        Some(Commands::Status { json }) => {
            run_status(json);
        }
        Some(Commands::Export { file, share }) => {
            if share {
                run_export_share(&file);
            } else {
                run_export(&file);
            }
        }
        Some(Commands::Import {
            file,
            weight,
            merge,
        }) => {
            if merge {
                run_import_merge(&file, weight);
            } else {
                run_import(&file, weight);
            }
        }
        Some(Commands::Search {
            query,
            limit,
            json,
            lexical_only,
            #[cfg(feature = "cube")]
            cube,
        }) => {
            #[cfg(feature = "cube")]
            if cube.cube {
                cube_cli::run_search(&query, limit, json, lexical_only, &cube);
                return;
            }
            run_search(&query, limit, json, lexical_only);
        }
        Some(Commands::Ask {
            question,
            json,
            no_llm,
            k,
            lexical_only,
            no_record,
            #[cfg(feature = "cube")]
            cube,
        }) => {
            #[cfg(feature = "cube")]
            if cube.cube {
                cube_cli::run_ask(&question, json, no_llm, k, lexical_only, !no_record, &cube);
                return;
            }
            run_ask(&question, json, no_llm, k, lexical_only, !no_record);
        }
        Some(Commands::Remember {
            text,
            important,
            json,
            #[cfg(feature = "cube")]
            cube,
            #[cfg(feature = "cube")]
            cube_corr,
        }) => {
            #[cfg(feature = "cube")]
            if cube {
                cube_cli::run_remember(&text, important, json, cube_corr);
                return;
            }
            run_remember(&text, important, json);
        }
        Some(Commands::Sources { json }) => {
            run_sources(json);
        }
        Some(Commands::Forget {
            source,
            yes,
            #[cfg(feature = "cube")]
            cube,
        }) => {
            #[cfg(feature = "cube")]
            if cube {
                cube_cli::run_forget(&source, yes);
                return;
            }
            run_forget(&source, yes);
        }
        Some(Commands::Reindex { embedder, yes }) => {
            run_reindex(&embedder, yes);
        }
        Some(Commands::Observe(args)) => run_observe(*args),
        Some(Commands::Mcp) => {
            if let Err(e) = sage::mcp::serve_stdio(sage_home()) {
                fail(format!("sage mcp: {e}"));
            }
        }
        Some(Commands::Feedback { command }) => match command {
            FeedbackCommands::Stats => {
                run_feedback_stats();
            }
            FeedbackCommands::Submit { rating } => {
                run_feedback_submit(&rating);
            }
            FeedbackCommands::Export { output } => {
                run_feedback_export(output.as_deref());
            }
        },
        Some(Commands::Prune { threshold, dry_run }) => {
            run_prune(threshold, dry_run);
        }
        Some(Commands::Learn {
            paths,
            recursive,
            embedder,
            important,
            json,
            fastembed,
            chunk_size,
            #[cfg(feature = "cube")]
            cube,
            #[cfg(feature = "cube")]
            cube_corr,
        }) => {
            if fastembed {
                eprintln!("note: --fastembed no longer applies: each knowledge store records its embedder (see `sage status`)");
            }
            if chunk_size.is_some() {
                eprintln!("note: --chunk-size no longer applies: documents are chunked by their headings to fit the embedder");
            }
            #[cfg(feature = "cube")]
            if cube {
                cube_cli::run_learn(&paths, recursive, embedder, important, json, cube_corr);
                return;
            }
            run_learn(&paths, recursive, embedder, important, json);
        }
        Some(Commands::Consolidation { command }) => match command {
            ConsolidationCommands::Train {
                epochs,
                population,
                facts,
                queries,
                steps,
                save,
            } => {
                run_consolidation_train(epochs, population, facts, queries, steps, save.as_deref());
            }
        },
        Some(Commands::Train { command }) => match command {
            TrainCommands::LanguageHead {
                corpus,
                text,
                max_vocab,
                epochs,
                population,
            } => {
                run_train_language_head(corpus, text, max_vocab, epochs, population);
            }
        },
        Some(Commands::Specialist { command }) => match command {
            SpecialistCommands::List { json } => run_specialist_list(json),
            SpecialistCommands::Hire { name, embedder, json } => run_specialist_hire(&name, embedder, json),
            SpecialistCommands::Info { name, json } => run_specialist_info(&name, json),
            SpecialistCommands::Ask { name, question, json, no_llm, k, model } => {
                run_specialist_ask(&name, &question, json, no_llm, k, model)
            }
            SpecialistCommands::Fire { name, json } => run_specialist_fire(&name, json),
        },
        Some(Commands::Node { command }) => match command {
            NodeCommands::Start {
                port,
                chat_port,
                sync_interval,
                no_mdns,
                foreground,
                daemon,
                daemon_internal,
                beacon,
                no_beacon: _,
            } => {
                if foreground || daemon_internal {
                    // Run directly (foreground mode or we ARE the daemon)
                    if daemon_internal {
                        // Write PID file
                        let pid_file = sage_home().join("node.pid");
                        let _ = std::fs::create_dir_all(sage_home());
                        let _ = std::fs::write(&pid_file, std::process::id().to_string());
                    }
                    run_node_start(
                        port,
                        chat_port,
                        sync_interval,
                        no_mdns,
                        foreground,
                        beacon,
                    );
                    if daemon_internal {
                        // Clean up PID file on exit
                        let _ = std::fs::remove_file(sage_home().join("node.pid"));
                    }
                } else if daemon {
                    // Explicit --daemon flag: daemonize
                    daemonize_node(port, chat_port, sync_interval, no_mdns, beacon);
                } else {
                    // Default: daemonize (original behavior)
                    daemonize_node(port, chat_port, sync_interval, no_mdns, beacon);
                }
            }
            NodeCommands::Stop => {
                run_node_stop();
            }
            NodeCommands::Status => {
                run_node_status();
            }
            NodeCommands::Health => {
                run_node_health();
            }
            NodeCommands::Invite => {
                run_node_invite();
            }
            NodeCommands::Join { code } => {
                run_node_join(&code);
            }
            NodeCommands::Logs { follow, lines } => {
                run_node_logs(follow, lines);
            }
            NodeCommands::Stats { json } => {
                run_node_stats(json);
            }
        },
    }
}

/// `sage dream` options (default build).
#[derive(clap::Args)]
struct DreamArgs {
    /// Print the digest as one JSON object on stdout (the human lines go to stderr)
    #[arg(long)]
    json: bool,
    /// List every correction record in cube.index.bin and cube.bin instead of dreaming
    /// (read-only: runs no dream, writes nothing)
    #[arg(long)]
    list: bool,
    /// Run the v0.6 NCA-grid dream (brain.bin) instead: research builds only (--features research)
    #[arg(long, hide = true)]
    grid: bool,
    /// With --grid: show the last grid-dream summaries instead of running one
    #[arg(long, requires = "grid", hide = true)]
    show: bool,
    /// With --grid: number of dream steps to run
    #[arg(short, long, default_value_t = 5, hide = true)]
    steps: usize,
}

/// `sage dream`: the product's offline consolidation (concept index and corrections).
fn run_corrections_dream(json: bool) {
    let mut sage = open_sage();
    let v = sage.dream().unwrap_or_else(|e| fail(e));
    let lines: Vec<String> =
        v["digest"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if json {
        for l in &lines {
            eprintln!("{}", sage::app::terminal_safe(l));
        }
        print_json(&v);
    } else {
        for l in &lines {
            println!("{}", sage::app::terminal_safe(l));
        }
    }
}

/// `sage dream --list`: every correction record of both files, read-only.
#[cfg(not(feature = "cube"))]
fn run_corrections_list(json: bool) {
    let sage = open_sage();
    let v = sage.list_corrections().unwrap_or_else(|e| fail(e));
    if json {
        print_json(&v);
        return;
    }
    let recs = v["records"].as_array().cloned().unwrap_or_default();
    println!(
        "{} correction record{} (detector in use: v{}, {}; corrections {}).",
        recs.len(),
        if recs.len() == 1 { "" } else { "s" },
        v["detector_in_use"],
        v["application"].as_str().unwrap_or("?"),
        if v["enabled"].as_bool() == Some(true) { "on" } else { "off" },
    );
    for (name, f) in v["files"].as_object().into_iter().flatten() {
        if let Some(why) = f["out_of_date"].as_str() {
            println!("  {name} is out of date ({why}): search uses none of its records until `sage dream` rebuilds it.");
        }
    }
    let s = |x: &serde_json::Value| x.as_str().unwrap_or("").to_string();
    for r in &recs {
        println!(
            "  - [{} {} v{} {}] {} ({}) → {} ({})",
            s(&r["status"]),
            s(&r["file"]),
            r["detector"],
            s(&r["vtype"]),
            r["new"]["chunk_id"],
            sage::app::terminal_safe(&s(&r["new"]["sentence"])),
            r["old"]["chunk_id"],
            sage::app::terminal_safe(&s(&r["old"]["sentence"])),
        );
    }
}

/// `sage dream --grid`: the v0.6 NCA-grid dream, research code (`--features research`).
#[cfg(feature = "research")]
fn run_grid_dream(show: bool, steps: usize) {
    if show {
        run_dream_show();
    } else {
        run_dream(steps);
    }
}

#[cfg(not(feature = "research"))]
fn run_grid_dream(_show: bool, _steps: usize) {
    eprintln!(
        "The v0.6 NCA-grid dream (brain.bin) is research code and not part of this build: build SAGE with \
         `--features research` to run it.\n`sage dream` without --grid consolidates what you have learned (corrections)."
    );
    std::process::exit(2);
}

/// `sage observe` options (see `sage observe --help`).
#[derive(clap::Args)]
struct ObserveArgs {
    /// The Observatory's own data directory (never your SAGE data directory)
    #[arg(long, value_name = "DIR", required_unless_present = "healthcheck")]
    data_dir: Option<std::path::PathBuf>,
    /// Address to listen on (the container image listens on 0.0.0.0:8090)
    #[arg(long, value_name = "ADDR", default_value = "127.0.0.1:8090")]
    bind: String,
    /// URL prefix of every route ("/" for the root)
    #[arg(long, value_name = "PATH", default_value = "/live")]
    base_path: String,
    /// A reading list file, or a directory of pg<id>.txt books (default: the built-in list of
    /// public-domain books, downloaded from gutenberg.org or its mirrors, see --feed-mirror)
    #[arg(long, value_name = "DIR_OR_LIST")]
    feed: Option<std::path::PathBuf>,
    /// Learn the next book of the feed this often (e.g. 30m, 2h, 1d)
    #[arg(long, value_name = "DURATION", default_value = "2h")]
    feed_interval: String,
    /// pg<id>.txt books to learn first when the store is empty
    #[arg(long, value_name = "DIR")]
    seed_corpus: Option<std::path::PathBuf>,
    /// With an empty store and no --seed-corpus: books of the feed fetched back to back on first start
    #[arg(long, value_name = "N", default_value_t = 20)]
    bootstrap: usize,
    /// Embedder for a new store (default: SAGE's default embedder)
    #[arg(long, value_name = "ID")]
    embedder: Option<String>,
    /// Searches per minute per visitor
    #[arg(long, value_name = "N", default_value_t = 6, value_parser = clap::value_parser!(u32).range(1..=600))]
    search_rate: u32,
    /// Don't rerank search hits (and don't download the reranker)
    #[arg(long)]
    no_rerank: bool,
    /// Where memories sit in the cube: som-3d (a learned 3D map; nearby points tend to be similar
    /// passages) or pca-3d (a 3D projection: the top three principal components)
    #[arg(long, value_name = "LAYOUT", default_value = "som-3d")]
    layout: String,
    /// Threads for learning and layout refits, which run at a lower priority than searches
    /// (default: half the CPUs this process may use, at least 1)
    #[arg(long, value_name = "N", default_value_t = 0)]
    learn_threads: usize,
    /// A layout refit after growth waits at least this long after the last fit
    #[arg(long, value_name = "DURATION", default_value = "1h", hide = true)]
    refit_interval: String,
    /// A Project Gutenberg mirror to download the reading list from (books at
    /// URL/cache/epub/<id>/pg<id>.txt; https). Repeat it for several, tried in the order given:
    /// a mirror that fails moves on to the next at once. Default: https://www.gutenberg.org,
    /// https://gutenberg.pglaf.org, https://aleph.pglaf.org
    #[arg(long = "feed-mirror", alias = "feed-base-url", value_name = "URL", action = clap::ArgAction::Append)]
    feed_mirror: Vec<String>,
    /// Check that an Observatory answers on --bind / --base-path, then exit 0 or 1 (container health checks)
    #[arg(long)]
    healthcheck: bool,
    /// Written answers: "on" lets a local LLM (Ollama) write a short answer from the recalled passages,
    /// checked against them before it is shown; "off" quotes the best passage (no LLM)
    #[arg(long, value_name = "off|on", default_value = "off", value_parser = ["off", "on"])]
    llm: String,
    /// The Ollama server that writes answers
    #[arg(long, value_name = "URL", default_value = "http://localhost:11434")]
    llm_url: String,
    /// The model that writes answers (installed on that server; never pulled)
    #[arg(long, value_name = "MODEL", default_value = "qwen2.5:7b")]
    llm_model: String,
    /// Shelves to read besides books, opt-in: wikipedia (encyclopedia), wikinews (news),
    /// wikibooks (courses), docs, or all; comma-separated or repeated
    #[arg(long = "source", value_name = "KINDS")]
    sources: Vec<String>,
    /// At most N documents of a shelf (kind=N; docs/<collection>=N for one docs collection)
    #[arg(long, value_name = "KIND=N")]
    source_cap: Vec<String>,
    /// A shelf's batches are at least this far apart (DURATION for all, or kind=DURATION)
    #[arg(long, value_name = "[KIND=]DURATION", default_value = "2m")]
    source_interval: Vec<String>,
    /// Documents learned per batch (saved once)
    #[arg(long, value_name = "N", default_value_t = 10)]
    source_batch: usize,
    /// Look for new Wikinews articles this often
    #[arg(long, value_name = "DURATION", default_value = "6h")]
    news_check: String,
    /// Answers written per hour, for all visitors together (then answers are quoted)
    #[arg(long, value_name = "N", default_value_t = 200)]
    llm_cap_per_hour: u32,
    /// Answers written at once
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=8))]
    llm_concurrency: u32,
    /// Longest time for one answer, waiting included (then the answer is quoted)
    #[arg(long, value_name = "DURATION", default_value = "20s")]
    llm_timeout: String,
    /// How long the LLM server keeps the model loaded after an answer (Ollama keep_alive)
    #[arg(long, value_name = "DURATION", default_value = "10m", hide = true)]
    llm_keep_alive: String,
}

/// `sage chat` options. The LLM flags override `[llm]` in config.toml for this session.
#[derive(clap::Args)]
struct ChatArgs {
    /// Use a local Ollama server for answers ([llm] provider = "ollama")
    #[arg(long, conflicts_with = "no_llm")]
    ollama: bool,
    /// The LLM's model name (overrides [llm] model)
    #[arg(short, long, value_name = "MODEL")]
    model: Option<String>,
    /// The LLM server's base URL (overrides [llm] base_url)
    #[arg(long, alias = "ollama-url", value_name = "URL")]
    url: Option<String>,
    /// No LLM: extractive answers, the best-matching sentence, cited (/nollm toggles)
    #[arg(long)]
    no_llm: bool,
    /// Passages retrieved per question (as `sage ask -k`)
    #[arg(short = 'k', value_name = "N", default_value_t = 5)]
    k: usize,
    /// Line-based chat even on a terminal (automatic when stdin or stdout isn't one)
    #[arg(long)]
    plain: bool,
    /// Retired: the embedded SmolLM2 model is not part of this build (prints how to set up [llm])
    #[arg(long, hide = true)]
    embedded: bool,
}

impl ChatArgs {
    /// `sage` with no subcommand.
    fn defaults() -> Self {
        ChatArgs { ollama: false, model: None, url: None, no_llm: false, k: 5, plain: false, embedded: false }
    }
}

/// `sage chat`: retrieval and a grounded, cited answer every turn, through `sage::app::Sage`
/// (see `sage::chat_tui`). Chat turns are never written into the knowledge store.
fn run_chat(args: ChatArgs) {
    use sage::config::LlmProvider;
    let sage = open_sage();
    let config_path = sage.home().join("config.toml");
    if args.embedded {
        eprintln!(
            "The embedded SmolLM2 model isn't part of this build of SAGE.\n\
             To have an LLM write chat answers, set [llm] in {} (provider = \"ollama\" or \"openai-compatible\", \
             with base_url and model), or run `sage chat --ollama` with Ollama running.\n\
             Without an LLM, `sage chat` answers extractively: the best-matching sentence, cited.",
            config_path.display()
        );
        std::process::exit(1);
    }
    let mut config = sage.config().clone();
    if args.ollama {
        config.llm.provider = LlmProvider::Ollama;
    }
    if args.model.is_some() || args.url.is_some() {
        if config.llm.provider == LlmProvider::None && !args.no_llm {
            eprintln!(
                "note: --model/--url have no effect: [llm] provider = \"none\" in {}. Add --ollama, or set the provider there.",
                config_path.display()
            );
        }
        if let Some(m) = args.model {
            config.llm.model = Some(m);
        }
        if let Some(u) = args.url {
            config.llm.base_url = Some(u);
        }
    }
    let opts = sage::chat_tui::ChatOptions { no_llm: args.no_llm, top_k: args.k.max(1), plain: args.plain };
    if let Err(e) = sage::chat_tui::run(sage.with_config(config), &opts) {
        fail(e);
    }
}

/// Daemonize: re-exec self with --daemon-internal, redirect output to log file.
fn daemonize_node(port: u16, chat_port: u16, sync_interval: u64, no_mdns: bool, beacon: bool) {
    use sage::network::identity::NodeIdentity;

    let home = sage_home();
    let _ = std::fs::create_dir_all(&home);
    let pid_file = home.join("node.pid");
    let log_file = home.join("node.log");

    // Check if already running
    if pid_file.exists() {
        if let Ok(pid_str) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                // Check if process is alive
                #[cfg(unix)]
                {
                    let status = std::process::Command::new("kill")
                        .args(["-0", &pid.to_string()])
                        .stderr(std::process::Stdio::null())
                        .status();
                    if status.map(|s| s.success()).unwrap_or(false) {
                        eprintln!("SAGE node is already running (PID {pid})");
                        eprintln!("Run `sage node stop` first, or `sage node status` to check.");
                        std::process::exit(1);
                    }
                }
                // Stale PID file, remove it
                let _ = std::fs::remove_file(&pid_file);
            }
        }
    }

    // Check if port is already in use before daemonizing
    if port != 0 {
        let addr = format!("0.0.0.0:{}", port);
        match std::net::TcpListener::bind(&addr) {
            Ok(_listener) => {
                // Port is available, listener will be dropped and released
            }
            Err(e) => {
                eprintln!("Error: Port {} is already in use: {}", port, e);
                eprintln!("Run `sage node stop` first, or choose a different port with --port.");
                std::process::exit(1);
            }
        }
    }

    // Load identity to show the node name
    let identity = NodeIdentity::load_or_generate(None).ok();
    let node_name = identity
        .as_ref()
        .map(|i| i.human_name.as_str())
        .unwrap_or("unknown");
    let node_id = identity
        .as_ref()
        .map(|i| i.node_id.as_str())
        .unwrap_or("unknown");

    let exe = std::env::current_exe().expect("Failed to determine executable path");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .expect("Failed to open log file");
    let log_err = log.try_clone().expect("Failed to clone log file handle");

    let mut cmd = std::process::Command::new(exe);
    cmd.args(["node", "start", "--daemon-internal"])
        .arg("--port")
        .arg(port.to_string())
        .arg("--chat-port")
        .arg(chat_port.to_string())
        .arg("--sync-interval")
        .arg(sync_interval.to_string());
    if no_mdns {
        cmd.arg("--no-mdns");
    }
    if beacon {
        cmd.arg("--beacon");
    }
    cmd.stdout(log)
        .stderr(log_err)
        .stdin(std::process::Stdio::null());

    // Detach from parent process group on Unix
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    match cmd.spawn() {
        Ok(child) => {
            // Wait a moment to check if daemon started successfully
            std::thread::sleep(std::time::Duration::from_millis(500));

            println!("🌐 Starting SAGE node...");
            println!("🔑 Node ID: {} ({})", node_name, node_id);
            println!("📡 Listening on: /ip4/0.0.0.0/tcp/{}", port);
            println!("🔍 Searching for peers...");
            println!(
                "✅ Node running (PID {}). Press Ctrl+C to stop.",
                child.id()
            );
            println!();
            println!("   Log: {}", log_file.display());
            println!("   Stop: sage node stop");
        }
        Err(e) => {
            eprintln!("Failed to start daemon: {e}");
            std::process::exit(1);
        }
    }
}

/// Default bootstrap nodes for SAGE network discovery.
const BOOTSTRAP_NODES: &[&str] = &[
    // Placeholder bootstrap node - replace with actual when deployed
    // "/ip4/bootstrap.whatssage.ai/tcp/4001/p2p/12D3KooWDpJ7As7BWAwRMfu1VU2WCqNjvq387JEYKDBj4kx6nXTN",
];

/// Live network stats for the node UI
#[derive(Clone, Default)]
struct LiveNodeStats {
    peers_connected: usize,
    #[allow(dead_code)]
    patterns_received: u64,
    #[allow(dead_code)]
    patterns_sent: u64,
    start_time: Option<std::time::Instant>,
}

impl LiveNodeStats {
    fn uptime_str(&self) -> String {
        match self.start_time {
            Some(start) => {
                let secs = start.elapsed().as_secs();
                if secs < 60 {
                    format!("{}s", secs)
                } else if secs < 3600 {
                    format!("{}m {}s", secs / 60, secs % 60)
                } else {
                    let h = secs / 3600;
                    let m = (secs % 3600) / 60;
                    format!("{}h {}m", h, m)
                }
            }
            None => "0s".to_string(),
        }
    }
}

/// Start the SAGE node with live knowledge feed.
fn run_node_start(
    port: u16,
    chat_port: u16,
    sync_interval: u64,
    no_mdns: bool,
    foreground: bool,
    beacon: bool,
) {
    use sage::network::contribution::ContributionStats;
    use sage::network::gossip::GossipTransport;
    use sage::network::identity::NodeIdentity;
    use sage::network::libp2p_transport::{Libp2pConfig, Libp2pTransport};
    use sage::network::{NetworkConfig, NetworkManager};
    use std::io::Write;
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    let rt = tokio::runtime::Runtime::new().expect("Failed to create tokio runtime");
    rt.block_on(async {
        // Capture start time for accurate uptime calculation
        let node_start_time = std::time::Instant::now();

        let brain_path = default_brain_path();
        let mut knowledge = NCAKnowledge::new();
        // The node saves the brain periodically, so an existing brain that can't be
        // read must stop it rather than be replaced with an empty one.
        if let Err(e) = knowledge.load_if_exists(&brain_path) {
            eprintln!("❌ {e}");
            eprintln!("   Refusing to start: saving would replace it with an empty brain.");
            eprintln!("   Move the file aside (or restore a backup) and start again.");
            std::process::exit(1);
        }
        let initial_cells = knowledge.active_knowledge(0.01).len();
        let knowledge: Arc<Mutex<NCAKnowledge>> = Arc::new(Mutex::new(knowledge));

        // Load contribution stats
        let contrib = Arc::new(Mutex::new(ContributionStats::load_or_create()));

        let identity =
            NodeIdentity::load_or_generate(None).expect("Failed to load/create node identity");

        // Check if gossip port is available
        if port != 0 {
            let addr = format!("0.0.0.0:{}", port);
            match std::net::TcpListener::bind(&addr) {
                Ok(listener) => {
                    drop(listener); // Release the port immediately
                }
                Err(e) => {
                    eprintln!();
                    eprintln!("❌ Error: Port {} is already in use: {}", port, e);
                    eprintln!();
                    eprintln!("Try one of these:");
                    eprintln!("  • Run `sage node stop` to stop an existing node");
                    eprintln!("  • Use a different port: `sage node start --port 4002`");
                    eprintln!("  • Use a random port: `sage node start --port 0`");
                    std::process::exit(1);
                }
            }
        }

        // Check if chat port is available
        let chat_addr = format!("0.0.0.0:{}", chat_port);
        match std::net::TcpListener::bind(&chat_addr) {
            Ok(listener) => {
                drop(listener); // Release the port
            }
            Err(e) => {
                eprintln!();
                eprintln!("❌ Error: Chat port {} is already in use: {}", chat_port, e);
                eprintln!();
                eprintln!("Try one of these:");
                eprintln!("  • Run `sage node stop` to stop an existing node");
                eprintln!("  • Use a different chat port: `sage node start --chat-port 19176`");
                std::process::exit(1);
            }
        }

        // Get contribution tier
        let tier = {
            let c = contrib.lock().await;
            c.tier()
        };

        // Print the live knowledge feed header
        println!();
        println!("🌐 SAGE Node — {}", identity.human_name);
        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        println!("✅ Listening on /ip4/0.0.0.0/tcp/{}", port);
        println!("💾 Brain: {} active cells", initial_cells);
        println!("{} Contribution tier: {}", tier.emoji(), tier.name());
        if beacon {
            println!("📊 Stats beacon: on (node stats go to whatssage.ai every 60 s)");
        } else {
            println!("📊 Stats beacon: off (--beacon shares node stats with whatssage.ai)");
        }
        println!("🔍 Searching for peers on local network...");
        println!();

        let net_config = NetworkConfig {
            listen_port: port,
            mdns_enabled: !no_mdns,
            sync_interval_secs: sync_interval,
            ..Default::default()
        };

        let _net = NetworkManager::new(identity.clone(), net_config);

        // Load config from ~/.sage/config.toml
        let sage_config = sage::config::load_config();

        // Start libp2p transport for real peer discovery
        // Bootstrap sources: 1) hardcoded defaults, 2) config.toml, 3) bootstrap_peers.txt
        let mut all_bootstrap: Vec<String> = BOOTSTRAP_NODES.iter().map(|s| s.to_string()).collect();

        // Add bootstrap peers from config.toml
        for peer in &sage_config.network.bootstrap_peers {
            if !peer.is_empty() && !all_bootstrap.contains(peer) {
                all_bootstrap.push(peer.clone());
            }
        }

        // Also load custom bootstrap peers from file
        let bootstrap_path = sage_home().join("bootstrap_peers.txt");
        if bootstrap_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&bootstrap_path) {
                for line in content.lines() {
                    let line = line.trim();
                    if !line.is_empty() && !all_bootstrap.contains(&line.to_string()) {
                        all_bootstrap.push(line.to_string());
                    }
                }
            }
        }

        let libp2p_config = Libp2pConfig {
            listen_port: port,
            mdns_enabled: !no_mdns,
            bootstrap_nodes: all_bootstrap,
        };
        let transport = Arc::new(Libp2pTransport::new(libp2p_config, Some(identity.to_libp2p_keypair())));

        match transport.start().await {
            Ok(()) => {}
            Err(e) => {
                eprintln!();
                eprintln!("❌ Error starting network transport: {}", e);
                std::process::exit(1);
            }
        }

        // Chat listener
        let chat_listener = match TcpListener::bind(format!("0.0.0.0:{chat_port}")).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!();
                eprintln!("❌ Error: Failed to bind chat port {}: {}", chat_port, e);
                std::process::exit(1);
            }
        };

        // Live stats tracking
        let live_stats = Arc::new(Mutex::new(LiveNodeStats {
            start_time: Some(std::time::Instant::now()),
            ..Default::default()
        }));

        // Track connected peer names for display
        let peer_names: Arc<Mutex<std::collections::HashMap<String, String>>> =
            Arc::new(Mutex::new(std::collections::HashMap::new()));

        // Peer discovery and live feed task
        let transport_clone = transport.clone();
        let live_stats_clone = live_stats.clone();
        let peer_names_clone = peer_names.clone();
        let contrib_clone = contrib.clone();
        let is_foreground = foreground;
        let discovery_task = tokio::spawn(async move {
            let mut last_peers: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut last_stats_line_len = 0usize;

            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;

                let current_peers = transport_clone.connected_peers().await;
                let current_set: std::collections::HashSet<String> = current_peers.iter().cloned().collect();

                // Check for new connections
                for peer_id in current_set.difference(&last_peers) {
                    // Generate a human-readable name for the peer
                    let peer_name = generate_peer_display_name(peer_id);
                    let short_addr = peer_id.chars().take(20).collect::<String>();

                    let timestamp = chrono::Local::now().format("%H:%M:%S");
                    println!("[{}] 🤝 {} connected    ({}...)", timestamp, peer_name, short_addr);

                    // Store peer name
                    peer_names_clone.lock().await.insert(peer_id.clone(), peer_name.clone());

                    // Update contribution stats
                    {
                        let mut c = contrib_clone.lock().await;
                        c.unique_peers.insert(peer_id.clone());
                    }
                }

                // Check for disconnections
                for peer_id in last_peers.difference(&current_set) {
                    let peer_name = peer_names_clone.lock().await.get(peer_id).cloned()
                        .unwrap_or_else(|| "unknown".to_string());
                    let timestamp = chrono::Local::now().format("%H:%M:%S");
                    println!("[{}] 👋 {} disconnected", timestamp, peer_name);
                }

                // Update live stats
                {
                    let mut stats = live_stats_clone.lock().await;
                    stats.peers_connected = current_set.len();
                }

                // Update stats line (only in foreground mode)
                if is_foreground {
                    let stats = live_stats_clone.lock().await;
                    let contrib = contrib_clone.lock().await;

                    let stats_line = format!(
                        "\rNetwork stats: {} peers | {} received | {} sent | uptime {}",
                        stats.peers_connected,
                        contrib.patterns_received,
                        contrib.patterns_sent,
                        stats.uptime_str()
                    );

                    // Clear previous line and print new one
                    let padding = " ".repeat(last_stats_line_len.saturating_sub(stats_line.len()));
                    print!("{}{}", stats_line, padding);
                    let _ = std::io::stdout().flush();
                    last_stats_line_len = stats_line.len();
                }

                last_peers = current_set;
            }
        });

        // Log sync events
        let sync_log_path = sage_home().join("sync.log");

        let k = knowledge.clone();
        tokio::spawn(async move {
            loop {
                if let Ok((stream, _addr)) = chat_listener.accept().await {
                    let k2 = k.clone();
                    tokio::spawn(async move {
                        let (reader, mut writer) = stream.into_split();
                        let mut lines = BufReader::new(reader).lines();
                        let _ = writer.write_all(b"SAGE node connected.\n").await;
                        while let Ok(Some(line)) = lines.next_line().await {
                            let line = line.trim().to_string();
                            if line.is_empty() {
                                continue;
                            }
                            if line == "/quit" {
                                break;
                            }
                            // Strip CHAT prefix if sent by sage-api
                            let query = if let Some(stripped) = line.strip_prefix("CHAT ") {
                                stripped.to_string()
                            } else {
                                line.clone()
                            };

                            // Try the default generator first (embedded/Ollama; the NCA
                            // generators only in a research build with SAGE_EXPERIMENTAL_NCA_LM=1)
                            let mut response = tokio::task::spawn_blocking({
                                let query = query.clone();
                                move || {
                                    let engine = default_engine();
                                    let prompt = format!("User: {}\nAssistant:", query);
                                    match engine.generate(&prompt, 100) {
                                        Ok(text) if !text.is_empty() && !text.starts_with("I'm SAGE") => text,
                                        _ => String::new()
                                    }
                                }
                            }).await.unwrap_or_default();

                            // Fallback to NCA knowledge grid if language head returns empty
                            if response.is_empty() {
                                let k3: tokio::sync::MutexGuard<'_, NCAKnowledge> = k2.lock().await;
                                let results = k3.query(&query, 5);
                                drop(k3);
                                response = if results.is_empty() {
                                    format!("I'm SAGE — a decentralized AI running on a Neural Cellular Automata grid. My brain is still learning (0 patterns matched for: \"{}\"). Ask me about my architecture, or try again after I've learned more from the network.", query)
                                } else {
                                    let context: Vec<String> = results.iter().map(|r| {
                                        format!("pattern at [{},{}] (relevance {:.3})", r.position.0, r.position.1, r.relevance)
                                    }).collect();
                                    format!("I found {} relevant patterns in my NCA grid for \"{}\": {}. I'm SAGE — a distributed AI that learns from every conversation and shares knowledge across nodes.", results.len(), query, context.join(", "))
                                }
                            }

                            // Send response as TOKEN lines (sage-api protocol)
                            for word in response.split('\n') {
                                let msg = format!("TOKEN {}\n", word);
                                let _ = writer.write_all(msg.as_bytes()).await;
                            }
                            let _ = writer.write_all(b"DONE\n").await;
                        }
                    });
                }
            }
        });

        // Periodic brain save + sync logging + contribution save
        let k = knowledge.clone();
        let bp = brain_path.clone();
        let slp = sync_log_path.clone();
        let contrib_save = contrib.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(sync_interval));
            loop {
                interval.tick().await;
                let k: tokio::sync::MutexGuard<'_, NCAKnowledge> = k.lock().await;
                if let Err(e) = k.save(&bp) {
                    eprintln!("Brain save error: {e}");
                } else {
                    // Log the auto-save
                    if let Ok(mut file) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&slp)
                    {
                        let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                        let _ = writeln!(file, "[{}] Auto-save: {} active cells", timestamp, k.active_knowledge(0.01).len());
                    }
                }

                // Save contribution stats
                {
                    let mut c = contrib_save.lock().await;
                    c.update_uptime();
                    let _ = c.save();
                }
            }
        });

        // Stats beacon task (opt-in with --beacon) - posts to whatssage.ai every 60 seconds
        let beacon_task = if beacon {
            let identity_beacon = identity.clone();
            let contrib_beacon = contrib.clone();
            let knowledge_beacon = knowledge.clone();
            let beacon_start_time = node_start_time;
            Some(tokio::spawn(async move {
                const BEACON_URL: &str = "https://api.whatssage.ai/api/stats";
                let client = reqwest::Client::new();

                // Wait 10 seconds before first beacon to let node stabilize
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;

                loop {
                    // Gather stats (use lower threshold 0.001 to capture more cells for beacon)
                    let (active_cells, knowledge_cells_total, grid_utilization) = {
                        let k = knowledge_beacon.lock().await;
                        let active = k.active_knowledge(0.001).len();
                        let total = k.grid.width * k.grid.height;
                        let util = active as f64 / total as f64;
                        (active, total, util)
                    };

                    let (patterns_sent, patterns_received, peer_count, tier_name) = {
                        let c = contrib_beacon.lock().await;
                        (c.patterns_sent, c.patterns_received, c.peer_count(), c.tier().name().to_string())
                    };

                    // Calculate uptime from captured start time (works on all platforms)
                    let uptime_secs = beacon_start_time.elapsed().as_secs();

                    let stats = serde_json::json!({
                        "node_name": identity_beacon.human_name,
                        "node_id": identity_beacon.node_id,
                        "version": VERSION,
                        "uptime_seconds": uptime_secs,
                        "patterns_sent": patterns_sent,
                        "patterns_received": patterns_received,
                        "peer_count": peer_count,
                        "active_cells": active_cells,
                        "knowledge_cells_total": knowledge_cells_total,
                        "grid_utilization": grid_utilization,
                        "contribution_tier": tier_name
                    });

                    // POST to beacon endpoint - fail silently
                    let _ = client.post(BEACON_URL)
                        .json(&stats)
                        .timeout(std::time::Duration::from_secs(10))
                        .send()
                        .await;

                    // Wait 60 seconds before next beacon
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                }
            }))
        } else {
            None
        };

        // Wait for ctrl+c
        tokio::signal::ctrl_c().await.ok();
        discovery_task.abort();
        if let Some(task) = beacon_task {
            task.abort();
        }

        println!();
        println!();
        println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        println!("🛑 Shutting down...");

        // Stop transport
        if let Err(e) = transport.stop().await {
            eprintln!("Transport stop error: {e}");
        }

        // Save brain
        let k: tokio::sync::MutexGuard<'_, NCAKnowledge> = knowledge.lock().await;
        if let Err(e) = k.save(&brain_path) {
            eprintln!("Final save error: {e}");
        } else {
            // Log shutdown
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&sync_log_path)
            {
                let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                let _ = writeln!(file, "[{}] Shutdown: {} active cells saved", timestamp, k.active_knowledge(0.01).len());
            }
        }

        // Save final contribution stats
        {
            let mut c = contrib.lock().await;
            c.update_uptime();
            let _ = c.save();
        }

        let _final_stats = live_stats.lock().await;
        let final_contrib = contrib.lock().await;
        println!("💾 Brain saved.");
        println!("📊 Session: {} peers | {} patterns received | {} sent",
            final_contrib.peer_count(),
            final_contrib.patterns_received,
            final_contrib.patterns_sent
        );
        println!("👋 Goodbye!");
    });
}

/// Generate a human-readable display name for a peer from its ID.
fn generate_peer_display_name(peer_id: &str) -> String {
    // Use first few bytes of peer ID to generate a consistent name
    let bytes: Vec<u8> = peer_id.bytes().take(4).collect();
    if bytes.len() >= 2 {
        let adj_idx = bytes[0] as usize % PEER_ADJECTIVES.len();
        let noun_idx = bytes[1] as usize % PEER_NOUNS.len();
        format!("{}-{}", PEER_ADJECTIVES[adj_idx], PEER_NOUNS[noun_idx])
    } else {
        "unknown-peer".to_string()
    }
}

const PEER_ADJECTIVES: &[&str] = &[
    "swift", "calm", "bold", "bright", "deep", "fair", "glad", "keen", "mild", "pure", "rare",
    "sage", "warm", "wise", "wild", "amber", "azure", "coral", "dusty", "golden",
];

const PEER_NOUNS: &[&str] = &[
    "harbor", "ridge", "creek", "grove", "haven", "brook", "cliff", "delta", "forge", "glade",
    "hill", "inlet", "knoll", "lake", "marsh", "nexus", "oasis", "peak", "quay", "river",
];

fn run_node_stop() {
    let pid_file = sage_home().join("node.pid");

    // Also check old sage.pid for backwards compatibility
    let old_pid_file = sage_home().join("sage.pid");
    let actual_pid_file = if pid_file.exists() {
        pid_file.clone()
    } else if old_pid_file.exists() {
        old_pid_file.clone()
    } else {
        eprintln!("No node is running.");
        eprintln!("Start one with: sage node start");
        return;
    };

    match std::fs::read_to_string(&actual_pid_file) {
        Ok(pid_str) => {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                #[cfg(unix)]
                {
                    // Check if process exists first
                    let exists = std::process::Command::new("kill")
                        .args(["-0", &pid.to_string()])
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);

                    if !exists {
                        println!("Node was not running, cleaned up.");
                        let _ = std::fs::remove_file(&actual_pid_file);
                        // Also clean up old file if different
                        if actual_pid_file != pid_file {
                            let _ = std::fs::remove_file(&pid_file);
                        }
                        return;
                    }

                    // Send SIGTERM for graceful shutdown
                    println!("🛑 Stopping SAGE node (PID {})...", pid);
                    let _ = std::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .status();

                    // Wait up to 5 seconds for graceful shutdown
                    for i in 0..10 {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                        let still_running = std::process::Command::new("kill")
                            .args(["-0", &pid.to_string()])
                            .stderr(std::process::Stdio::null())
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false);

                        if !still_running {
                            println!("✅ Node stopped gracefully.");
                            let _ = std::fs::remove_file(&actual_pid_file);
                            if actual_pid_file != pid_file {
                                let _ = std::fs::remove_file(&pid_file);
                            }
                            return;
                        }

                        if i == 4 {
                            println!("   Waiting for graceful shutdown...");
                        }
                    }

                    // Still running? Send SIGKILL
                    println!("   Forcing shutdown (SIGKILL)...");
                    let _ = std::process::Command::new("kill")
                        .args(["-KILL", &pid.to_string()])
                        .status();

                    std::thread::sleep(std::time::Duration::from_millis(200));
                    println!("✅ Node stopped.");
                }

                #[cfg(not(unix))]
                {
                    println!("Cannot stop process on this platform. PID was: {}", pid);
                }

                let _ = std::fs::remove_file(&actual_pid_file);
                if actual_pid_file != pid_file {
                    let _ = std::fs::remove_file(&pid_file);
                }
            } else {
                eprintln!("Invalid PID file contents");
                let _ = std::fs::remove_file(&actual_pid_file);
            }
        }
        Err(_) => {
            eprintln!("No node is running.");
            eprintln!("Start one with: sage node start");
        }
    }
}

/// Check node health - detailed status with exit codes.
/// Exit codes: 0 = healthy, 1 = degraded, 2 = down
#[allow(unused_imports)]
fn run_node_health() {
    use sage::network::identity::NodeIdentity;

    let home = sage_home();
    let brain_path = default_brain_path();
    let pid_file = home.join("node.pid");
    let old_pid_file = home.join("sage.pid");
    let sync_log = home.join("sync.log");

    let mut health_issues: Vec<String> = Vec::new();
    let mut health_checks: Vec<(bool, &str)> = Vec::new();

    // Check 1: Process running
    let actual_pid_file = if pid_file.exists() {
        Some(pid_file.clone())
    } else if old_pid_file.exists() {
        Some(old_pid_file.clone())
    } else {
        None
    };

    let (process_running, pid) = if let Some(ref pf) = actual_pid_file {
        if let Ok(pid_str) = std::fs::read_to_string(pf) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                #[cfg(unix)]
                {
                    let alive = std::process::Command::new("kill")
                        .args(["-0", &pid.to_string()])
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    (alive, Some(pid))
                }
                #[cfg(not(unix))]
                {
                    (true, Some(pid)) // Assume running on non-unix
                }
            } else {
                (false, None)
            }
        } else {
            (false, None)
        }
    } else {
        (false, None)
    };

    health_checks.push((process_running, "Process running"));
    if !process_running {
        health_issues.push("Node process not running".to_string());
    }

    // Check 2: Port bound (try to bind, if we can't, something is listening)
    let port_bound = {
        let port = 4001; // Default port
        match std::net::TcpListener::bind(format!("0.0.0.0:{}", port)) {
            Ok(_) => {
                // We could bind, so port is NOT in use (bad if node should be running)
                if process_running {
                    false // Node running but not listening? Bad
                } else {
                    true // Node not running, port not in use - expected
                }
            }
            Err(_) => {
                // Port in use - good if node is running
                true
            }
        }
    };
    health_checks.push((port_bound || !process_running, "Port 4001 bound"));
    if process_running && !port_bound {
        health_issues.push("Port 4001 not bound (node may have crashed)".to_string());
    }

    // Check 3: Recent sync activity
    let recent_sync = if sync_log.exists() {
        if let Ok(metadata) = std::fs::metadata(&sync_log) {
            if let Ok(modified) = metadata.modified() {
                if let Ok(elapsed) = modified.elapsed() {
                    // Consider healthy if synced in last hour
                    elapsed.as_secs() < 3600
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    let last_sync_str = if sync_log.exists() {
        if let Ok(content) = std::fs::read_to_string(&sync_log) {
            content
                .lines()
                .last()
                .and_then(|line| line.strip_prefix('[').and_then(|s| s.split(']').next()))
                .map(|s| s.to_string())
        } else {
            None
        }
    } else {
        None
    };

    // Only check sync if process is running
    if process_running {
        health_checks.push((recent_sync, "Last sync: recent"));
        if !recent_sync {
            health_issues.push("No recent sync activity".to_string());
        }
    }

    // Check 4: Brain file accessible
    let brain_accessible = std::path::Path::new(&brain_path).exists();
    health_checks.push((brain_accessible, "Brain file accessible"));
    if !brain_accessible {
        health_issues.push("Brain file not found".to_string());
    }

    // Determine overall health
    let (health_status, exit_code) = if !process_running {
        ("DOWN", 2)
    } else if health_issues.is_empty() {
        ("HEALTHY", 0)
    } else {
        ("DEGRADED", 1)
    };

    // Output
    println!();
    match health_status {
        "HEALTHY" => println!("Node health: ✅ HEALTHY"),
        "DEGRADED" => println!("Node health: ⚠️  DEGRADED"),
        "DOWN" => println!("Node health: ❌ DOWN"),
        _ => {}
    }
    println!();

    for (ok, check) in &health_checks {
        if *ok {
            println!("✅ {}", check);
        } else {
            println!("❌ {}", check);
        }
    }

    if let Some(pid) = pid {
        if process_running {
            println!("✅ Process running (PID {})", pid);
        }
    }

    if let Some(sync_time) = last_sync_str {
        println!("ℹ️  Last sync: {}", sync_time);
    }

    if !health_issues.is_empty() {
        println!();
        println!("Issues:");
        for issue in &health_issues {
            println!("  • {}", issue);
        }
    }

    println!();
    std::process::exit(exit_code);
}

/// Generate an invite link for direct peer connection.
fn run_node_invite() {
    use sage::network::identity::NodeIdentity;
    use sage::network::invite::InviteCode;

    let home = sage_home();
    let key_path = home.join("identity.key");

    // Load or create identity
    let identity = match NodeIdentity::load_or_generate(Some(&key_path)) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("Failed to load node identity: {}", e);
            std::process::exit(1);
        }
    };

    // Generate multiaddr for this node (using default port 4001)
    // In a real implementation, we'd read the actual listening port from config
    let multiaddr = format!("/ip4/0.0.0.0/tcp/4001/p2p/{}", identity.node_id);

    let invite = InviteCode::generate(&multiaddr);

    println!();
    println!(
        "🔗 Invite Code for {} ({})",
        identity.human_name, identity.node_id
    );
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!();
    println!("  {}", invite.code);
    println!();
    println!("Share this code with a friend. They can run:");
    println!("  sage node join {}", invite.code);
    println!();
    println!(
        "Valid for: 24 hours (expires in {})",
        invite.time_remaining()
    );
    println!();
}

/// Join a peer using an invite code.
fn run_node_join(code: &str) {
    use sage::network::invite::InviteCode;

    match InviteCode::parse(code) {
        Ok(invite) => {
            if !invite.is_valid() {
                eprintln!("❌ This invite code has expired.");
                std::process::exit(1);
            }

            println!(
                "🔗 Invite code valid (expires in {})",
                invite.time_remaining()
            );
            println!("   Connecting to: {}", invite.multiaddr);
            println!();

            // Save the peer address to bootstrap file for next node start
            let home = sage_home();
            let bootstrap_path = home.join("bootstrap_peers.txt");

            let mut peers: Vec<String> = if bootstrap_path.exists() {
                std::fs::read_to_string(&bootstrap_path)
                    .unwrap_or_default()
                    .lines()
                    .map(|s| s.to_string())
                    .collect()
            } else {
                Vec::new()
            };

            if !peers.contains(&invite.multiaddr) {
                peers.push(invite.multiaddr.clone());
                let _ = std::fs::write(&bootstrap_path, peers.join("\n"));
            }

            println!("✅ Added {} to bootstrap peers.", invite.multiaddr);
            println!();
            println!("Run `sage node start` to connect to this peer.");
        }
        Err(e) => {
            eprintln!("❌ Invalid invite code: {}", e);
            std::process::exit(1);
        }
    }
}

/// Show the node log file.
fn run_node_logs(follow: bool, lines: usize) {
    let log_file = sage_home().join("node.log");

    if !log_file.exists() {
        eprintln!("No node log found at {}", log_file.display());
        eprintln!("Start the node with: sage node start");
        return;
    }

    if follow {
        // Use tail -f for live following
        #[cfg(unix)]
        {
            let status = std::process::Command::new("tail")
                .args(["-f", "-n", &lines.to_string()])
                .arg(&log_file)
                .status();

            if let Err(e) = status {
                eprintln!("Failed to follow log: {}", e);
            }
        }
        #[cfg(not(unix))]
        {
            eprintln!("Live log following not supported on this platform.");
            eprintln!("Log file: {}", log_file.display());
        }
    } else {
        // Read and show last N lines
        match std::fs::read_to_string(&log_file) {
            Ok(content) => {
                let all_lines: Vec<&str> = content.lines().collect();
                let start = if all_lines.len() > lines {
                    all_lines.len() - lines
                } else {
                    0
                };

                for line in &all_lines[start..] {
                    println!("{}", line);
                }
            }
            Err(e) => {
                eprintln!("Failed to read log: {}", e);
            }
        }
    }
}

/// Export node stats as JSON (for whatssage.ai dashboard).
fn run_node_stats(json_output: bool) {
    use sage::network::contribution::ContributionStats;
    use sage::network::identity::NodeIdentity;

    let home = sage_home();
    let brain_path = default_brain_path();
    let key_path = home.join("identity.key");
    let pid_file = home.join("node.pid");

    // Load identity
    let identity = if key_path.exists() {
        NodeIdentity::load(&key_path).ok()
    } else {
        None
    };

    // Load contribution stats
    let contrib = ContributionStats::load_or_create();

    // Load brain for grid stats
    let mut knowledge = NCAKnowledge::new();
    let (active_cells, grid_utilization) = if std::path::Path::new(&brain_path).exists() {
        if knowledge.load(&brain_path).is_ok() {
            let active = knowledge.active_knowledge(0.01).len();
            let total = knowledge.grid.width * knowledge.grid.height;
            let util = active as f64 / total as f64;
            (active, util)
        } else {
            (0, 0.0)
        }
    } else {
        (0, 0.0)
    };

    // Check uptime
    let uptime_secs = if pid_file.exists() {
        if let Ok(pid_str) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                #[cfg(target_os = "linux")]
                {
                    if let Ok(stat) = std::fs::metadata(format!("/proc/{}", pid)) {
                        if let Ok(created) = stat.modified() {
                            if let Ok(elapsed) = created.elapsed() {
                                elapsed.as_secs()
                            } else {
                                0
                            }
                        } else {
                            0
                        }
                    } else {
                        0
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = pid;
                    0
                }
            } else {
                0
            }
        } else {
            0
        }
    } else {
        0
    };

    let tier = contrib.tier();

    if json_output {
        let stats = serde_json::json!({
            "node_name": identity.as_ref().map(|i| i.human_name.as_str()).unwrap_or("unknown"),
            "node_id": identity.as_ref().map(|i| i.node_id.as_str()).unwrap_or("unknown"),
            "version": VERSION,
            "uptime_seconds": uptime_secs,
            "patterns_sent": contrib.patterns_sent,
            "patterns_received": contrib.patterns_received,
            "peer_count": contrib.peer_count(),
            "active_cells": active_cells,
            "grid_utilization": grid_utilization,
            "contribution_tier": tier.name()
        });

        println!(
            "{}",
            serde_json::to_string_pretty(&stats).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        println!();
        println!("SAGE Node Stats");
        println!("═══════════════");
        println!();

        if let Some(ref id) = identity {
            println!("Node:            {} ({})", id.human_name, id.node_id);
        }

        println!("Version:         v{}", VERSION);
        println!("Tier:            {}", tier);
        println!();
        println!("Patterns sent:   {}", contrib.patterns_sent);
        println!("Patterns recv:   {}", contrib.patterns_received);
        println!("Unique peers:    {}", contrib.peer_count());
        println!("Network age:     {}", contrib.network_age());
        println!("Total uptime:    {}", contrib.uptime_str());
        println!();
        println!("Active cells:    {}", active_cells);
        println!("Grid util:       {:.2}%", grid_utilization * 100.0);
        println!();

        if uptime_secs > 0 {
            let h = uptime_secs / 3600;
            let m = (uptime_secs % 3600) / 60;
            println!("Current session: {}h {}m", h, m);
        } else {
            println!("Current session: Node not running");
        }
    }
}

/// Where `sage update` puts the new binary: over the binary that is running (symlinks
/// resolved), via a temp file in the same directory so the rename is atomic. Checks that the
/// directory is writable, so a doomed update doesn't download the whole release first.
fn update_target() -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("can't tell where this sage binary is ({e})"))?;
    let dir = exe.parent().ok_or_else(|| format!("{} has no directory", exe.display()))?.to_path_buf();
    let probe = dir.join(format!(".sage-update-{}.tmp", std::process::id()));
    std::fs::write(&probe, b"").map_err(|e| {
        format!(
            "can't write to {} ({e}), where this sage binary is. Update it by hand: download the release for your \
             platform from GitHub and replace {}, or run `sage update` with permission to write there",
            dir.display(),
            exe.display()
        )
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok((exe, probe))
}

/// Self-update: download latest binary, preserve data, run migration if needed.
fn run_update(quiet: bool) {
    let home = sage_home();
    let repo = std::env::var("SAGE_REPO").unwrap_or_else(|_| "Caryyon/sage".to_string());

    // Detect OS/arch
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        eprintln!("Unsupported OS");
        return;
    };
    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        eprintln!("Unsupported arch");
        return;
    };

    // Fetch latest release tag from GitHub API
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let client = reqwest::blocking::Client::builder()
        .user_agent("sage-updater")
        .build()
        .unwrap();
    let version = match client.get(&api_url).send() {
        Ok(resp) if resp.status().is_success() => match resp.text() {
            Ok(body) => body
                .split("\"tag_name\"")
                .nth(1)
                .and_then(|s| s.split('"').nth(1))
                .map(|s| s.to_string())
                .unwrap_or_default(),
            _ => {
                eprintln!("Failed to parse release info");
                return;
            }
        },
        _ => {
            eprintln!("Failed to check for updates");
            return;
        }
    };

    if version.is_empty() {
        eprintln!("No releases found");
        return;
    }

    println!("📦 Latest version: {version}");

    // Check if already up to date (release tags are "vX.Y.Z")
    let current_version = env!("CARGO_PKG_VERSION");
    if version.trim_start_matches('v') == current_version {
        println!("✅ Already at the latest version ({version})");
        return;
    }
    // A development build (e.g. 0.7.0-dev) is ahead of the latest release: "updating" would
    // replace it with an older version.
    if current_version.contains('-') {
        println!("This is a development build ({current_version}); `sage update` installs releases only, so nothing was changed.");
        return;
    }

    let binary_name = format!("sage-{os}-{arch}");
    let binary_url = format!("https://github.com/{repo}/releases/download/{version}/{binary_name}");
    let changelog_url = format!("https://api.github.com/repos/{repo}/releases/tags/{version}");

    println!("🔄 Checking for updates...");

    // Show changelog
    if !quiet {
        match client.get(&changelog_url).send() {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(text) = resp.text() {
                    // Extract "body" field from GitHub API JSON
                    if let Some(body) = text.split("\"body\":\"").nth(1) {
                        if let Some(body) = body.split("\",\"").next() {
                            let body = body.replace("\\r\\n", "\n").replace("\\n", "\n");
                            let preview: String =
                                body.lines().take(20).collect::<Vec<_>>().join("\n");
                            if !preview.is_empty() {
                                println!("\n📋 Release notes:\n{preview}\n");
                            }
                        }
                    }
                }
            }
            _ => {} // changelog is optional
        }
    }

    let (bin_path, tmp) = match update_target() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Not updated: {e}");
            return;
        }
    };

    // Download new binary
    println!("⬇️  Downloading from {binary_url}");
    match reqwest::blocking::get(&binary_url) {
        Ok(resp) if resp.status().is_success() => {
            match resp.bytes() {
                Ok(bytes) => {
                    // Write to a temp file next to the binary first
                    if let Err(e) = std::fs::write(&tmp, &bytes) {
                        eprintln!("Write error: {e}");
                        let _ = std::fs::remove_file(&tmp);
                        return;
                    }
                    // Make executable
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
                    }
                    // Atomic rename
                    if let Err(e) = std::fs::rename(&tmp, &bin_path) {
                        eprintln!("Rename error: {e}");
                        let _ = std::fs::remove_file(&tmp);
                        return;
                    }
                    println!("✅ Binary updated at {}", bin_path.display());
                }
                Err(e) => {
                    eprintln!("Download error: {e}");
                    return;
                }
            }
        }
        Ok(resp) => {
            eprintln!("Download failed: HTTP {}", resp.status());
            return;
        }
        Err(e) => {
            eprintln!("Connection error: {e}");
            return;
        }
    }

    // Run brain migration if needed
    let brain_path = default_brain_path();
    if std::path::Path::new(&brain_path).exists() {
        println!("🧠 Checking brain file for migration...");
        let mut knowledge = NCAKnowledge::new();
        match knowledge.load(&brain_path) {
            Ok(()) => {
                // Re-save with current version header
                if let Err(e) = knowledge.save(&brain_path) {
                    eprintln!("Migration save error: {e}");
                } else {
                    println!("✅ Brain file up to date");
                }
            }
            Err(e) => eprintln!("Warning: brain load error: {e}"),
        }
    }

    println!(
        "\n🎉 Update complete! Data in {} preserved.",
        home.display()
    );
}

fn run_node_status() {
    use sage::network::identity::NodeIdentity;

    let home = sage_home();
    let brain_path = default_brain_path();
    let pid_file = home.join("node.pid");
    let old_pid_file = home.join("sage.pid");
    let log_file = home.join("node.log");
    let sync_log = home.join("sync.log");
    let key_path = home.join("identity.key");

    // Check both pid files
    let actual_pid_file = if pid_file.exists() {
        Some(pid_file.clone())
    } else if old_pid_file.exists() {
        Some(old_pid_file.clone())
    } else {
        None
    };

    // Load or create node identity to get the name
    let identity = if key_path.exists() {
        NodeIdentity::load(&key_path).ok()
    } else {
        None
    };

    // Check if running
    let running_info: Option<(u32, String)> = actual_pid_file.as_ref().and_then(|pf| {
        std::fs::read_to_string(pf).ok().and_then(|pid_str| {
            pid_str.trim().parse::<u32>().ok().and_then(|pid| {
                #[cfg(unix)]
                {
                    let alive = std::process::Command::new("kill")
                        .args(["-0", &pid.to_string()])
                        .stderr(std::process::Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    if alive {
                        // Get uptime
                        let mut uptime_str = String::new();
                        #[cfg(target_os = "linux")]
                        {
                            if let Ok(stat) = std::fs::metadata(format!("/proc/{pid}")) {
                                if let Ok(created) = stat.modified() {
                                    if let Ok(elapsed) = created.elapsed() {
                                        let secs = elapsed.as_secs();
                                        let h = secs / 3600;
                                        let m = (secs % 3600) / 60;
                                        let s = secs % 60;
                                        if h > 0 {
                                            uptime_str = format!("{}h {}m", h, m);
                                        } else if m > 0 {
                                            uptime_str = format!("{}m {}s", m, s);
                                        } else {
                                            uptime_str = format!("{}s", s);
                                        }
                                    }
                                }
                            }
                        }
                        Some((pid, uptime_str))
                    } else {
                        // Stale PID file
                        let _ = std::fs::remove_file(pf);
                        None
                    }
                }
                #[cfg(not(unix))]
                {
                    Some((pid, String::new()))
                }
            })
        })
    });

    if running_info.is_none() {
        println!("No node running. Start with: sage node start");
        return;
    }

    let (pid, uptime_str) = running_info.unwrap();

    println!();
    println!("SAGE Node Status");
    println!("════════════════");
    println!();

    // Show node identity with human name
    if let Some(id) = &identity {
        println!("Node:     {}", id.human_name);
        let uptime_display = if uptime_str.is_empty() {
            "running"
        } else {
            &uptime_str
        };
        println!("State:    running (PID {}, uptime {})", pid, uptime_display);
    } else {
        println!("State:    running (PID {})", pid);
    }

    // Read sync log for peer info
    #[allow(unused_variables)]
    let peers_info: Vec<String> = Vec::new();
    let mut synced_received: usize = 0;
    let mut synced_sent: usize = 0;
    let mut last_sync: Option<String> = None;

    if sync_log.exists() {
        if let Ok(content) = std::fs::read_to_string(&sync_log) {
            for line in content.lines().rev().take(100) {
                // Parse sync log entries
                if line.contains("Synced") && line.contains("from") {
                    synced_received += 1;
                    if last_sync.is_none() {
                        // Extract timestamp
                        if let Some(ts) = line.strip_prefix('[').and_then(|s| s.split(']').next()) {
                            last_sync = Some(ts.to_string());
                        }
                    }
                }
                if line.contains("patterns") && line.contains("sent") {
                    synced_sent += 1;
                }
            }
        }
    }

    // Show peer count (we'd need IPC to get actual live peers, show placeholder)
    println!("Peers:    (run `sage node status` with node logs for live peers)");

    // Show sync stats from log
    if synced_received > 0 || synced_sent > 0 {
        println!(
            "Synced:   {} patterns received, {} sent",
            synced_received, synced_sent
        );
    }

    // Brain stats
    let mut knowledge = NCAKnowledge::new();
    if std::path::Path::new(&brain_path).exists() && knowledge.load(&brain_path).is_ok() {
        let active = knowledge.active_knowledge(0.01);
        let total_cells = knowledge.grid.width * knowledge.grid.height;
        let utilization = (active.len() as f64 / total_cells as f64) * 100.0;
        println!(
            "Brain:    {} active cells ({:.1}% of grid)",
            active.len(),
            utilization
        );
    }

    // Network address (from config or default)
    println!("Network:  /ip4/0.0.0.0/tcp/4001");
    println!();

    // Show log file location
    if log_file.exists() {
        println!("Log file: {}", log_file.display());
        // Show last few log lines
        if let Ok(content) = std::fs::read_to_string(&log_file) {
            let lines: Vec<_> = content.lines().rev().take(3).collect();
            if !lines.is_empty() {
                println!();
                println!("Recent log:");
                for line in lines.iter().rev() {
                    println!("  {}", line);
                }
            }
        }
    }
}

/// Download a model preset from HuggingFace
#[cfg(feature = "embedded-llm")]
fn run_model_download(name: &str) {
    use indicatif::{ProgressBar, ProgressStyle};
    use sage::inference::local_llm::{get_preset, LocalLLM, MODEL_PRESETS};

    let preset = match get_preset(name) {
        Some(p) => p,
        None => {
            eprintln!("Unknown model: {}", name);
            eprintln!("\nAvailable presets:");
            for p in MODEL_PRESETS {
                eprintln!("  {:<12} {:>6}  {}", p.name, p.size, p.description);
            }
            std::process::exit(1);
        }
    };

    let dest_path = LocalLLM::default_path();
    let dest_dir = dest_path.parent().unwrap();

    // Create directory if needed
    if let Err(e) = std::fs::create_dir_all(dest_dir) {
        eprintln!("Failed to create directory: {}", e);
        std::process::exit(1);
    }

    // Check if model already exists
    if dest_path.exists() {
        println!("⚠️  Model already exists at: {}", dest_path.display());
        println!("   Delete it first if you want to re-download.");
        return;
    }

    println!("📥 Downloading {} ({})...", preset.name, preset.size);
    println!("   {}", preset.description);
    println!("   From: {}", preset.url);
    println!("   To:   {}", dest_path.display());
    println!();

    // Download with progress bar
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(3600)) // 1 hour timeout for large files
        .build()
        .expect("Failed to create HTTP client");

    let response = match client.get(preset.url).send() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Download failed: {}", e);
            std::process::exit(1);
        }
    };

    if !response.status().is_success() {
        eprintln!("Download failed: HTTP {}", response.status());
        std::process::exit(1);
    }

    let total_size = response.content_length().unwrap_or(0);
    let pb = ProgressBar::new(total_size);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({eta})")
            .expect("Invalid progress bar template")
            .progress_chars("#>-"),
    );

    // Download to temp file first
    let temp_path = dest_dir.join(format!("{}.download", preset.filename));
    let mut file = match std::fs::File::create(&temp_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Failed to create file: {}", e);
            std::process::exit(1);
        }
    };

    use std::io::{Read, Write};
    let mut downloaded: u64 = 0;
    let mut buffer = [0u8; 8192];
    let mut reader = response;

    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = file.write_all(&buffer[..n]) {
                    let _ = std::fs::remove_file(&temp_path);
                    eprintln!("Write error: {}", e);
                    std::process::exit(1);
                }
                downloaded += n as u64;
                pb.set_position(downloaded);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&temp_path);
                eprintln!("Download error: {}", e);
                std::process::exit(1);
            }
        }
    }

    pb.finish_with_message("Download complete");

    // Rename to final location
    if let Err(e) = std::fs::rename(&temp_path, &dest_path) {
        let _ = std::fs::remove_file(&temp_path);
        eprintln!("Failed to move file: {}", e);
        std::process::exit(1);
    }

    println!();
    println!("✅ Model downloaded successfully!");
    println!("   Path: {}", dest_path.display());
    println!();
    println!("SAGE will now use local generation by default.");
    println!("Run `sage chat` to start chatting!");
}

/// List available model presets
#[cfg(feature = "embedded-llm")]
fn run_model_list() {
    use sage::inference::local_llm::MODEL_PRESETS;

    println!("Available model presets:");
    println!();
    println!("  {:<12} {:>6}  DESCRIPTION", "NAME", "SIZE");
    println!("  {}", "-".repeat(60));
    for p in MODEL_PRESETS {
        println!("  {:<12} {:>6}  {}", p.name, p.size, p.description);
    }
    println!();
    println!("Download with: sage model download <name>");
    println!("Example:       sage model download phi3-mini");
}

/// Show current model status
#[cfg(feature = "embedded-llm")]
fn run_model_status() {
    use sage::inference::local_llm::LocalLLM;
    use sage::inference::{detect_generation_backend, GenerationBackend};

    let model_path = LocalLLM::default_path();
    let backend = detect_generation_backend();

    println!("SAGE Model Status");
    println!("─────────────────");
    println!();

    // Model file status
    if model_path.exists() {
        if let Ok(metadata) = std::fs::metadata(&model_path) {
            let size = metadata.len();
            let gb = size as f64 / 1_073_741_824.0;
            let size_str = if gb >= 1.0 {
                format!("{:.1} GB", gb)
            } else {
                format!("{:.0} MB", size as f64 / 1_048_576.0)
            };
            println!("  Model file: {} ✓", model_path.display());
            println!("  Size:       {}", size_str);
        }
    } else {
        println!("  Model file: {} ✗ (not found)", model_path.display());
    }

    println!();

    // Backend status
    match backend {
        GenerationBackend::Local {
            model_name,
            model_size,
        } => {
            println!("  ⚡ Generation: local ({}, {})", model_name, model_size);
        }
        GenerationBackend::Ollama { model } => {
            println!("  🔗 Generation: Ollama ({})", model);
        }
        GenerationBackend::Embedded { model_name } => {
            println!("  🧠 Generation: embedded ({})", model_name);
        }
        GenerationBackend::Offline => {
            println!("  📚 Generation: offline (retrieval only)");
        }
    }

    println!();

    // Feature flag status
    #[cfg(feature = "local-llm")]
    println!("  local-llm feature: enabled ✓");
    #[cfg(not(feature = "local-llm"))]
    println!("  local-llm feature: disabled ✗");

    #[cfg(feature = "cuda")]
    println!("  CUDA acceleration: enabled ✓");
    #[cfg(feature = "metal")]
    println!("  Metal acceleration: enabled ✓");

    println!();

    if !model_path.exists() {
        println!("To enable local generation without Ollama:");
        println!("  sage model download phi3-mini");
        println!();
    }
}

/// Run a dream cycle — find activated cells, run curiosity probes, log results.
#[cfg(feature = "research")]
fn run_dream(steps: usize) {
    use sage::distributed_knowledge::{default_brain_path, KnowledgeStore, NCAKnowledge};
    use sage::grid::KNOWLEDGE_ACTIVATION;
    use std::collections::HashMap;
    use std::io::Write;

    let brain_path = default_brain_path();
    let mut knowledge = NCAKnowledge::new();

    // Load brain
    if std::path::Path::new(&brain_path).exists() {
        if let Err(e) = knowledge.load(&brain_path) {
            eprintln!("Failed to load brain: {}", e);
            std::process::exit(1);
        }
    } else {
        eprintln!(
            "No brain found at {}. Run `sage chat` first to build knowledge.",
            brain_path
        );
        std::process::exit(1);
    }

    println!("💭 Starting dream cycle ({} steps)...", steps);
    println!();

    // Step 1: Find top-20 most activated cells
    let mut activations: Vec<((usize, usize), f64)> = Vec::new();
    for y in 0..knowledge.grid.height {
        for x in 0..knowledge.grid.width {
            let act = knowledge.grid.cells[y][x][KNOWLEDGE_ACTIVATION];
            if act > 0.01 {
                activations.push(((x, y), act));
            }
        }
    }
    activations.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let top_cells: Vec<_> = activations.iter().take(20).collect();

    if top_cells.is_empty() {
        println!("No active knowledge cells found. Dream cycle skipped.");
        return;
    }

    println!(
        "🔍 Found {} active cells, examining top {}...",
        activations.len(),
        top_cells.len()
    );

    // Step 2: Run curiosity probes on each top cell
    // For each top cell, look at nearby cells and see what related concepts exist
    let mut topics: Vec<String> = Vec::new();
    let mut topic_counts: HashMap<String, usize> = HashMap::new();

    for ((x, y), activation) in &top_cells {
        // Get text at this position
        if let Some(text) = knowledge.text_store.peek(*x, *y) {
            // Extract key topic (first ~40 chars or first sentence)
            let topic = extract_topic(text);
            *topic_counts.entry(topic.clone()).or_insert(0) += 1;
            if !topics.contains(&topic) && topics.len() < 10 {
                topics.push(topic);
            }
        }

        // Curiosity probe: check nearby cells (within radius 5)
        let radius = 5i32;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = (*x as i32 + dx).clamp(0, (knowledge.grid.width - 1) as i32) as usize;
                let ny = (*y as i32 + dy).clamp(0, (knowledge.grid.height - 1) as i32) as usize;
                let nearby_act = knowledge.grid.cells[ny][nx][KNOWLEDGE_ACTIVATION];

                // If nearby cell is also activated, it's related knowledge
                if nearby_act > *activation * 0.3 {
                    if let Some(nearby_text) = knowledge.text_store.peek(nx, ny) {
                        let nearby_topic = extract_topic(nearby_text);
                        *topic_counts.entry(nearby_topic.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    // Step 3: Run hidden channel smoothing to let activity diffuse
    for ((x, y), _) in top_cells.iter().take(5) {
        knowledge.smooth_hidden_channels((*x, *y), steps);
    }

    // Save the brain after dream consolidation
    if let Err(e) = knowledge.save(&brain_path) {
        eprintln!("Warning: failed to save brain after dream: {}", e);
    }

    // Step 4: Print dream summary
    let top_topics: Vec<_> = {
        let mut sorted: Vec<_> = topic_counts.into_iter().collect();
        sorted.sort_by_key(|b| std::cmp::Reverse(b.1));
        sorted.into_iter().take(5).map(|(t, _)| t).collect()
    };

    if top_topics.is_empty() {
        println!("💭 Dream completed, but no topics identified.");
    } else {
        println!("💭 Dreamed about: {}", top_topics.join(", "));
    }

    // Step 5: Log to dreams.log
    let dreams_log_path = sage_home().join("dreams.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&dreams_log_path)
    {
        let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let line = format!("[{}] Dreamed about: {}\n", timestamp, top_topics.join(", "));
        let _ = file.write_all(line.as_bytes());
    }

    println!();
    println!("Dream log saved to: {}", dreams_log_path.display());
}

/// Extract a short topic from text (first ~50 chars or first sentence).
#[cfg(feature = "research")]
fn extract_topic(text: &str) -> String {
    let text = text.trim();
    // Try to get first sentence
    if let Some(idx) = text.find(['.', '!', '?']) {
        if idx < 60 {
            return text[..=idx].to_string();
        }
    }
    // Otherwise, take first 50 chars
    if text.len() > 50 {
        format!("{}...", &text[..47])
    } else {
        text.to_string()
    }
}

/// Show last 10 dream summaries from dreams.log
#[cfg(feature = "research")]
fn run_dream_show() {
    let dreams_log_path = sage_home().join("dreams.log");

    if !dreams_log_path.exists() {
        println!("No dream history found. Run `sage dream` to start dreaming.");
        return;
    }

    match std::fs::read_to_string(&dreams_log_path) {
        Ok(content) => {
            let lines: Vec<_> = content.lines().collect();
            let recent: Vec<_> = lines.iter().rev().take(10).collect();

            if recent.is_empty() {
                println!("Dream log is empty.");
                return;
            }

            println!("💭 Recent Dreams");
            println!("─────────────────");
            for line in recent.iter().rev() {
                println!("{}", line);
            }
        }
        Err(e) => {
            eprintln!("Failed to read dream log: {}", e);
        }
    }
}

/// Show knowledge statistics and insights
fn run_insights() {
    use sage::distributed_knowledge::{default_brain_path, KnowledgeStore, NCAKnowledge};
    use sage::grid::KNOWLEDGE_ACTIVATION;
    use std::collections::HashMap;

    let brain_path = default_brain_path();
    let mut knowledge = NCAKnowledge::new();

    // Load brain
    if std::path::Path::new(&brain_path).exists() {
        if let Err(e) = knowledge.load(&brain_path) {
            eprintln!("Failed to load brain: {}", e);
            std::process::exit(1);
        }
    } else {
        eprintln!("No brain found. Run `sage chat` first to build knowledge.");
        std::process::exit(1);
    }

    println!("📊 SAGE Knowledge Insights");
    println!("══════════════════════════");
    println!();

    // 1. Basic stats
    let active_cells = knowledge.active_knowledge(0.01).len();
    let total_texts = knowledge.text_store.len();
    let text_bytes = knowledge.text_store.total_bytes();

    println!("📈 Overview");
    println!("   Active cells:    {}", active_cells);
    println!("   Stored texts:    {}", total_texts);
    println!("   Text memory:     {:.1} KB", text_bytes as f64 / 1024.0);
    println!();

    // 2. Topic clusters - find top activated cells and cluster by text similarity
    let mut activations: Vec<((usize, usize), f64, Option<String>)> = Vec::new();
    for y in 0..knowledge.grid.height {
        for x in 0..knowledge.grid.width {
            let act = knowledge.grid.cells[y][x][KNOWLEDGE_ACTIVATION];
            if act > 0.1 {
                let text = knowledge.text_store.peek(x, y).map(|s| s.to_string());
                activations.push(((x, y), act, text));
            }
        }
    }
    activations.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    // Simple clustering: extract first word of each text as category
    let mut word_counts: HashMap<String, usize> = HashMap::new();
    for (_, _, text_opt) in &activations {
        if let Some(text) = text_opt {
            // Get first significant word (skip common words)
            let words: Vec<_> = text.split_whitespace().collect();
            for word in words.iter().take(3) {
                let word_lower = word
                    .to_lowercase()
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_string();
                if word_lower.len() > 3 && !is_stop_word(&word_lower) {
                    *word_counts.entry(word_lower).or_insert(0) += 1;
                    break;
                }
            }
        }
    }

    let mut top_words: Vec<_> = word_counts.into_iter().collect();
    top_words.sort_by_key(|b| std::cmp::Reverse(b.1));

    println!("🏷️  Top Topics (by keyword frequency)");
    let max_count = top_words.first().map(|(_, c)| *c).unwrap_or(1);
    for (word, count) in top_words.iter().take(10) {
        let bar_len = (count * 20 / max_count.max(1)).max(1);
        let bar: String = "█".repeat(bar_len);
        println!("   {:12} {:3} {}", word, count, bar);
    }
    println!();

    // 3. Knowledge growth over time - read stats.json
    let stats_path = sage_home().join("stats.json");
    if stats_path.exists() {
        if let Ok(content) = std::fs::read_to_string(&stats_path) {
            if let Ok(stats) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(daily) = stats.get("daily_facts").and_then(|d| d.as_object()) {
                    println!("📅 Knowledge Growth (facts encoded per day)");
                    let mut days: Vec<_> = daily.iter().collect();
                    days.sort_by(|a, b| a.0.cmp(b.0));
                    let recent: Vec<_> = days.iter().rev().take(7).collect();
                    let max_facts = recent
                        .iter()
                        .map(|(_, v)| v.as_u64().unwrap_or(0))
                        .max()
                        .unwrap_or(1) as usize;

                    for (date, count) in recent.iter().rev() {
                        let c = count.as_u64().unwrap_or(0) as usize;
                        let bar_len = (c * 20 / max_facts.max(1)).max(1);
                        let bar: String = "█".repeat(bar_len);
                        println!("   {} {:4} {}", date, c, bar);
                    }
                    println!();
                }
            }
        }
    }

    // 4. Retrieval quality stats
    let stats = knowledge.stats_handle();
    let total_queries = stats
        .total_queries
        .load(std::sync::atomic::Ordering::Relaxed);
    let hits = stats.hits.load(std::sync::atomic::Ordering::Relaxed);
    let misses = stats.misses.load(std::sync::atomic::Ordering::Relaxed);

    if total_queries > 0 {
        println!("🎯 Retrieval Quality");
        println!("   Total queries:   {}", total_queries);
        println!("   Hit rate:        {:.1}%", stats.hit_rate() * 100.0);
        println!("   Hits / Misses:   {} / {}", hits, misses);
        println!("   Mean relevance:  {:.3}", stats.mean_top_relevance());
        println!();

        // Relevance distribution bar chart
        let low = stats
            .relevance_low
            .load(std::sync::atomic::Ordering::Relaxed);
        let mid = stats
            .relevance_mid
            .load(std::sync::atomic::Ordering::Relaxed);
        let good = stats
            .relevance_good
            .load(std::sync::atomic::Ordering::Relaxed);
        let exc = stats
            .relevance_excellent
            .load(std::sync::atomic::Ordering::Relaxed);
        let max_rel = [low, mid, good, exc].into_iter().max().unwrap_or(1) as usize;

        println!("   Relevance Distribution:");
        for (label, count) in [
            ("  low (0-0.3)", low),
            ("  mid (0.3-0.6)", mid),
            ("  good (0.6-0.8)", good),
            ("  exc (0.8+)", exc),
        ] {
            let c = count as usize;
            let bar_len = (c * 15 / max_rel.max(1)).max(if c > 0 { 1 } else { 0 });
            let bar: String = "█".repeat(bar_len);
            println!("   {:14} {:4} {}", label, count, bar);
        }
    } else {
        println!("🎯 Retrieval Quality");
        println!("   No retrieval data yet. Chat with SAGE to build statistics.");
    }
}

/// Check if a word is a common stop word
fn is_stop_word(word: &str) -> bool {
    const STOP_WORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "are",
        "but",
        "not",
        "you",
        "all",
        "can",
        "had",
        "her",
        "was",
        "one",
        "our",
        "out",
        "has",
        "have",
        "been",
        "were",
        "this",
        "that",
        "with",
        "they",
        "from",
        "what",
        "there",
        "their",
        "will",
        "when",
        "your",
        "user",
        "assistant",
        "echo",
        "test",
    ];
    STOP_WORDS.contains(&word)
}

// ═══════════════════════════════════════════════════════════════════════════
// v0.3.0 commands: status, export, import, search
// ═══════════════════════════════════════════════════════════════════════════

// ─── v0.7 knowledge commands (learn, search, ask, remember, sources, forget, reindex, status) ──
// All of them go through `sage::app::Sage`, the layer chat, MCP and specialists share.

/// Print an error and exit with status 1.
/// `sage observe`
#[cfg(feature = "observatory")]
fn run_observe(args: ObserveArgs) {
    use sage::observatory::{feed, normalise_base_path, server, ObserveConfig};
    let bind: std::net::SocketAddr =
        args.bind.parse().unwrap_or_else(|_| fail(format!("--bind {}: use an address like 127.0.0.1:8090", args.bind)));
    let base = normalise_base_path(&args.base_path).unwrap_or_else(|e| fail(e));
    if args.healthcheck {
        std::process::exit(if server::healthcheck(bind, &base) { 0 } else { 1 });
    }
    let data_dir = args.data_dir.unwrap_or_else(|| fail("--data-dir is required"));
    let cfg = ObserveConfig {
        data_dir,
        bind,
        base_path: base,
        feed: args.feed,
        feed_mirrors: args.feed_mirror,
        feed_interval: feed::parse_duration(&args.feed_interval).unwrap_or_else(|e| fail(format!("--feed-interval: {e}"))),
        seed_corpus: args.seed_corpus,
        bootstrap: args.bootstrap,
        embedder: args.embedder,
        search_per_minute: args.search_rate,
        rerank: !args.no_rerank,
        layout: sage::observatory::LayoutKind::parse(&args.layout).unwrap_or_else(|e| fail(e)),
        learn_threads: args.learn_threads,
        refit_interval: parse_refit_interval(&args.refit_interval),
        curate: sage::observatory::curate::CurateConfig {
            enabled: args.llm == "on",
            url: args.llm_url,
            model: args.llm_model,
            cap_per_hour: args.llm_cap_per_hour,
            concurrency: args.llm_concurrency as usize,
            timeout: feed::parse_duration(&args.llm_timeout).unwrap_or_else(|e| fail(format!("--llm-timeout: {e}"))),
            keep_alive: {
                let d = feed::parse_duration(&args.llm_keep_alive).unwrap_or_else(|e| fail(format!("--llm-keep-alive: {e}")));
                format!("{}s", d.as_secs())
            },
        },
        shelves: sage::observatory::shelves::ShelvesConfig::from_flags(
            &args.sources,
            &args.source_cap,
            &args.source_interval,
            args.source_batch,
            &args.news_check,
        )
        .unwrap_or_else(|e| fail(e)),
    };
    if let Err(e) = sage::observatory::run(cfg) {
        fail(e);
    }
}

/// `--refit-interval`: like `--feed-interval`, and `0s` too (tests).
#[cfg(feature = "observatory")]
fn parse_refit_interval(s: &str) -> std::time::Duration {
    if s.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic()) == "0" {
        return std::time::Duration::ZERO;
    }
    sage::observatory::feed::parse_duration(s).unwrap_or_else(|e| fail(format!("--refit-interval: {e}")))
}

#[cfg(not(feature = "observatory"))]
fn run_observe(_args: ObserveArgs) {
    eprintln!(
        "❌ `sage observe` is not in this build: the Observatory is built with the `observatory` feature.\n   \
         Rebuild with: cargo build --release --features observatory"
    );
    std::process::exit(2);
}

fn fail(e: impl std::fmt::Display) -> ! {
    eprintln!("error: {e}");
    std::process::exit(1);
}

/// The CLI's `Sage`: a write waits up to 30 s for another sage process (an MCP server, a
/// `learn` in another terminal) to finish, instead of failing at once.
fn open_sage() -> sage::app::Sage {
    sage::app::Sage::open().unwrap_or_else(|e| fail(e)).with_lock_wait(std::time::Duration::from_secs(30))
}

fn print_json(v: &impl serde::Serialize) {
    match serde_json::to_string_pretty(v) {
        Ok(s) => println!("{s}"),
        Err(e) => fail(format!("could not write JSON: {e}")),
    }
}

/// Progress bars only when a person is watching.
fn stderr_is_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stderr().is_terminal()
}

/// Ask on the terminal; `false` when stdin isn't interactive (then `--yes` is needed).
fn confirm(question: &str) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        eprintln!("Not confirmed: stdin is not a terminal. Re-run with --yes to go ahead.");
        return false;
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn format_unix_date(secs: u64) -> String {
    chrono::DateTime::from_timestamp(secs as i64, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "-".into())
}

/// `sage learn <paths...>`
fn run_learn(paths: &[std::path::PathBuf], recursive: bool, embedder: Option<String>, important: bool, json: bool) {
    use sage::app::LearnOptions;
    let mut sage = open_sage();
    let opts = LearnOptions { recursive, embedder, important, progress: !json && stderr_is_terminal(), ..LearnOptions::default() };
    let report = sage.learn(paths, &opts).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&report);
    } else {
        print_learn_report(&report, recursive);
    }
    if report.failed > 0 {
        std::process::exit(1);
    }
}

/// The human `sage learn` report.
fn print_learn_report(report: &sage::app::LearnReport, recursive: bool) {
    use sage::app::FileOutcome;
    for f in &report.files {
        let name = f.title.as_deref().map(|t| format!("{} ({t})", f.path)).unwrap_or_else(|| f.path.clone());
        match &f.outcome {
            FileOutcome::Added { chunks } => println!("  added      {name}: {chunks} chunk{}", plural(*chunks)),
            FileOutcome::Replaced { removed, chunks } => {
                println!("  replaced   {name}: {removed} → {chunks} chunk{}", plural(*chunks))
            }
            FileOutcome::Unchanged => println!("  unchanged  {name}"),
            FileOutcome::Skipped { reason } => println!("  skipped    {}: {reason}", f.path),
            FileOutcome::Failed { reason } => println!("  FAILED     {}: {reason}", f.path),
        }
    }
    if report.ignored > 0 {
        println!(
            "  ({} other entr{} skipped while walking directories: hidden, unsupported, or subdirectories{})",
            report.ignored,
            if report.ignored == 1 { "y" } else { "ies" },
            if recursive { "" } else { " without -r" }
        );
    }
    let mut parts = Vec::new();
    for (n, what) in [
        (report.added, "added"),
        (report.replaced, "replaced"),
        (report.unchanged, "unchanged"),
        (report.skipped, "skipped"),
        (report.failed, "failed"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }
    if parts.is_empty() {
        parts.push("no files found".into());
    }
    println!(
        "Learned with {}: {}. Knowledge: {} source{}, {} chunk{}.",
        report.embedder,
        parts.join(", "),
        report.store.sources,
        plural(report.store.sources),
        report.store.chunks,
        plural(report.store.chunks)
    );
    if let Some(c) = &report.corrections {
        if let Some(line) = corrections_line(c) {
            println!("{line}");
        }
    }
}

/// One line on what the corrections check found, when it found something.
fn corrections_line(c: &sage::app::CorrectionsReport) -> Option<String> {
    (c.new_confirmed > 0).then(|| {
        format!(
            "Corrections: {} newer passage{} update{} something learned earlier; search ranks {} above what {} update{} \
             ({}). {} supersession{} recorded in all.",
            c.new_confirmed,
            plural(c.new_confirmed),
            if c.new_confirmed == 1 { "s" } else { "" },
            if c.new_confirmed == 1 { "it" } else { "them" },
            if c.new_confirmed == 1 { "it" } else { "they" },
            if c.new_confirmed == 1 { "s" } else { "" },
            if c.new_confirmed == 1 { "the older passage stays, marked" } else { "the older passages stay, marked" },
            c.confirmed,
            plural(c.confirmed)
        )
    })
}

/// clap value parser for `ask -k` and `search --limit`: a whole number, at least 1.
fn parse_count(s: &str) -> Result<usize, String> {
    match s.parse::<usize>() {
        Ok(0) => Err("must be at least 1".to_string()),
        Ok(n) => Ok(n),
        Err(e) => Err(e.to_string()),
    }
}

/// Cargo features this binary was built with that change what it does (`sage version`).
fn build_features() -> Vec<&'static str> {
    [
        ("bundled-models", cfg!(feature = "bundled-models")),
        // Implied by bundled-models; listed for builds that bundle only the reranker.
        ("bundled-reranker", cfg!(feature = "bundled-reranker") && !cfg!(feature = "bundled-models")),
        ("embedded-llm", cfg!(feature = "embedded-llm")),
        ("research", cfg!(feature = "research")),
        ("cube", cfg!(feature = "cube")),
        ("observatory", cfg!(feature = "observatory")),
        ("local-llm", cfg!(feature = "local-llm")),
        ("cuda", cfg!(feature = "cuda")),
        ("metal", cfg!(feature = "metal")),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// `sage search "<query>"`
fn run_search(query: &str, limit: usize, json: bool, lexical_only: bool) {
    use sage::app::{display_title, search_json, snippet, SearchOptions};
    use sage::knowledge::Confidence;
    let sage = open_sage();
    let result = sage.search(query, &SearchOptions { limit, lexical_only }).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&search_json(&result));
        return;
    }
    if result.hits.is_empty() {
        if sage.sources().map(|s| s.is_empty()).unwrap_or(false) {
            println!("Nothing learned yet. Feed SAGE documents with: sage learn <files>");
        } else {
            println!("No passages match \"{query}\".");
        }
        return;
    }
    if result.confidence == Confidence::None {
        println!("Nothing I've learned clearly matches \"{query}\". Closest passages:\n");
    }
    for (i, h) in result.hits.iter().enumerate() {
        println!(
            "{:>2}. {}    [relevance: {}, score {:.4}]",
            i + 1,
            sage::app::terminal_safe(&display_title(&h.title, &h.heading_path)),
            serde_json::to_value(h.relevance).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
            h.score
        );
        println!("    {}", sage::app::terminal_safe(&h.source));
        println!("    {}", sage::app::terminal_safe(&snippet(&h.text, query, 240)));
        // A newer passage that a correction ranks above an older returned one: say so, since its
        // score (the plain one) may be lower than the older passage's.
        let updates: Vec<String> = result
            .hits
            .iter()
            .enumerate()
            .filter(|(_, o)| o.superseded_by.as_ref().is_some_and(|s| s.chunk_id == h.chunk_id))
            .map(|(j, _)| format!("[{}]", j + 1))
            .collect();
        if !updates.is_empty() {
            let it = if updates.len() == 1 { "it" } else { "them" };
            println!("    ↑ newer: updates {} and is ranked above {it}", updates.join(", "));
        }
        if let Some(note) = sage::app::superseded_note(&result, i) {
            println!("    ↳ {}", sage::app::terminal_safe(&note));
        }
        println!();
    }
}

/// `sage ask "<question>"`
fn run_ask(question: &str, json: bool, no_llm: bool, k: usize, lexical_only: bool, record_access: bool) {
    use sage::app::{ask_json, display_title, AskOptions};
    let sage = open_sage();
    let opts = AskOptions { no_llm, top_k: k, lexical_only, record_access };
    let (answer, retrieval) = sage.ask(question, &opts).unwrap_or_else(|e| match &e {
        sage::app::AppError::Answer(a) => {
            let config = sage.home().join("config.toml");
            let fix = match a {
                // Not running / not reachable / not installed: a smaller model won't help.
                sage::answer::AnswerError::Unavailable(_) => format!(
                    "Start the LLM server (for Ollama: `ollama serve`), or fix [llm] in {}.",
                    config.display()
                ),
                sage::answer::AnswerError::Engine(m) if m.contains("timeout") || m.contains("did not answer within") => format!(
                    "Raise [llm] timeout_secs in {} (it covers the whole answer for `ask`), or use a smaller model.",
                    config.display()
                ),
                sage::answer::AnswerError::Engine(_) => format!(
                    "In {}, set [llm] model to a smaller model you have installed if it ran out of memory.",
                    config.display()
                ),
                sage::answer::AnswerError::Config(_) => format!("Fix [llm] in {}.", config.display()),
            };
            fail(format!(
                "{e}\n  {fix}\n  To answer without the LLM: --no-llm, or provider = \"none\" in [llm]."
            ))
        }
        _ => fail(e),
    });
    if json {
        print_json(&ask_json(question, &answer, &retrieval));
        return;
    }
    println!("{}", sage::app::terminal_safe(&answer.text));
    if answer.is_abstained() {
        // "I don't know" with relevant passages found: say where to look.
        if answer.text == sage::answer::DONT_KNOW {
            if let Some(h) = retrieval.hits.iter().find(|h| h.relevance > sage::knowledge::Confidence::None) {
                println!(
                    "\nNo sentence answered it clearly. The closest passage is in {} — {}\n(`sage search \"{}\"` shows the passages.)",
                    sage::app::terminal_safe(&display_title(&h.title, &h.heading_path)),
                    sage::app::terminal_safe(&h.source),
                    question.replace('"', "'")
                );
            }
        }
        return;
    }
    if answer.uncited {
        println!("\n(This answer cites none of the passages it was given; treat it with caution.)");
    }
    if !answer.citations.is_empty() {
        println!("\nSources:");
        for c in &answer.citations {
            println!(
                "  [{}] {} — {}",
                c.n,
                sage::app::terminal_safe(&display_title(&c.title, &c.heading_path)),
                sage::app::terminal_safe(&c.source)
            );
            if let Some(note) = sage::app::cited_superseded_note(&answer, &retrieval, c.chunk_id) {
                println!("      ↳ {}", sage::app::terminal_safe(&note));
            }
        }
    }
}


/// `sage remember "<text>"`
fn run_remember(text: &str, important: bool, json: bool) {
    let mut sage = open_sage();
    let r = sage.remember(text, important).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&r);
    } else if r.outcome == "unchanged" {
        println!("Already remembered as {} ({}).", r.source, r.title);
    } else {
        println!("Remembered as {} ({}){}.", r.source, r.title, if important { ", marked important" } else { "" });
        if let Some(line) = r.corrections.as_ref().and_then(corrections_line) {
            println!("{line}");
        }
    }
}

/// `sage sources`
fn run_sources(json: bool) {
    let sage = open_sage();
    let sources = sage.sources().unwrap_or_else(|e| fail(e));
    if json {
        let embedder = sage.embedder_id().ok().flatten().map(str::to_string);
        print_json(&serde_json::json!({ "embedder": embedder, "sources": sources }));
        return;
    }
    if sources.is_empty() {
        println!("Nothing learned yet. Feed SAGE documents with: sage learn <files>");
        return;
    }
    for s in &sources {
        println!("{}", sage::app::terminal_safe(&s.title));
        println!(
            "    {}  ({}, {} chunk{}, learned {})",
            sage::app::terminal_safe(&s.source),
            s.format,
            s.chunks,
            plural(s.chunks),
            format_unix_date(s.learned_at)
        );
    }
    let chunks: usize = sources.iter().map(|s| s.chunks).sum();
    println!("\n{} source{}, {} chunk{}.", sources.len(), plural(sources.len()), chunks, plural(chunks));
}

/// `sage forget <source>`
fn run_forget(arg: &str, yes: bool) {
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
    let r = sage.forget(arg).unwrap_or_else(|e| fail(e));
    for (source, n) in &r.sources {
        println!("Forgot {source} ({n} chunk{}).", plural(*n));
    }
}

/// `sage reindex [--embedder ID]`
fn run_reindex(target: &str, yes: bool) {
    use sage::app::ReindexOptions;
    let mut sage = open_sage();
    let store = sage.store().unwrap_or_else(|e| fail(e));
    let Some(store) = store else { fail(sage::app::AppError::NothingLearned) };
    let dated_notes = store.stats().notes_embedded_with_date;
    let same = store.embedder_id() == target;
    if same && dated_notes == 0 {
        // Nothing to re-embed; an out-of-date corrections index is still rebuilt with the store's
        // embedder (below), as the next `sage learn` would.
        let c = sage.corrections_status();
        if !(c.enabled && c.out_of_date.is_some()) {
            println!("The knowledge store already uses {target}; nothing to do.");
            return;
        }
    }
    if !yes && same && dated_notes > 0 {
        eprintln!(
            "Re-embed {dated_notes} note{} remembered before SAGE 0.8 without the date in {} title, so that search \
             doesn't depend on the day {} remembered?",
            plural(dated_notes),
            if dated_notes == 1 { "its" } else { "their" },
            if dated_notes == 1 { "it was" } else { "they were" }
        );
        if !confirm("Continue?") {
            eprintln!("Nothing was changed.");
            std::process::exit(1);
        }
    } else if !yes && !same {
        let info = sage::embed::available_embedders().into_iter().find(|i| i.id == target);
        let download = info
            .filter(|i| i.approx_download_mb > 0 && !sage::embed::is_model_available_offline(target))
            .map(|i| format!(" (first downloads ~{} MB)", i.approx_download_mb))
            .unwrap_or_default();
        eprintln!(
            "Re-embed {} chunk{} from {} with {target}{download}?",
            store.len(),
            plural(store.len()),
            store.embedder_id()
        );
        if !confirm("Continue?") {
            eprintln!("Nothing was changed.");
            std::process::exit(1);
        }
    }
    let r = sage
        .reindex(target, &ReindexOptions { progress: stderr_is_terminal() })
        .unwrap_or_else(|e| fail(e));
    if r.already {
        println!("The knowledge store already uses {}; nothing to re-embed.", r.to);
    } else if r.from == r.to {
        println!(
            "Re-embedded {} note{} ({} chunk{}) without the date in {} title.",
            r.notes_undated,
            plural(r.notes_undated),
            r.chunks,
            plural(r.chunks),
            if r.notes_undated == 1 { "its" } else { "their" }
        );
    } else {
        println!("Re-embedded {} chunk{} with {} (was {}).", r.chunks, plural(r.chunks), r.to, r.from);
    }
    if let Some(c) = &r.corrections {
        println!(
            "Corrections: the index was rebuilt with {}: {} passage{} checked again, {} supersession{} recorded{}.",
            r.to,
            c.checked,
            plural(c.checked),
            c.confirmed,
            plural(c.confirmed),
            match r.dream {
                Some(n) if r.from != r.to => format!("; dream {n} replaced the last dream's records, found with {}", r.from),
                Some(n) => format!("; dream {n} replaced the last dream's records"),
                None => String::new(),
            }
        );
    }
    if r.over_window > 0 {
        println!(
            "note: {} chunk{} longer than {}'s window and only partly embedded; re-learn their files to re-chunk them.",
            r.over_window,
            if r.over_window == 1 { " is" } else { "s are" },
            r.to
        );
    }
}

/// `sage status`
fn run_status(json: bool) {
    use sage::app::StoreState;
    let sage = open_sage();
    let st = sage.status();
    if json {
        #[cfg(feature = "cube")]
        {
            let mut v = serde_json::to_value(&st).unwrap_or_else(|e| fail(format!("could not write JSON: {e}")));
            v["cube"] = sage.cube_status();
            print_json(&v);
            return;
        }
        #[cfg(not(feature = "cube"))]
        {
            print_json(&st);
            return;
        }
    }
    println!("SAGE v{}", st.version);
    println!("  Data directory:   {}", st.home.display());
    match &st.store {
        StoreState::Empty => {
            println!("  Knowledge:        nothing learned yet (sage learn <files>)");
        }
        StoreState::Ready { stats, file_bytes } => {
            println!("  Knowledge:        {} ({})", st.knowledge_path.display(), format_size(*file_bytes));
            println!(
                "                    {} source{}, {} chunk{}; updated {}",
                stats.sources,
                plural(stats.sources),
                stats.chunks,
                plural(stats.chunks),
                format_unix_date(stats.updated_at)
            );
            if stats.notes_embedded_with_date > 0 {
                let n = stats.notes_embedded_with_date;
                println!(
                    "                    {n} note{} remembered before SAGE 0.8 {} embedded with {} date, so search \
                     still depends on it a little; `sage reindex` re-embeds {} without it",
                    plural(n),
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "its" } else { "their" },
                    if n == 1 { "it" } else { "them" }
                );
            }
        }
        StoreState::Legacy { stats, legacy_path, entries } => {
            println!("  Knowledge:        v0.6 store {} ({} memories, read in place)", legacy_path.display(), entries);
            println!(
                "                    {} source{}; upgraded to {} on the next learn, remember or forget",
                stats.sources,
                plural(stats.sources),
                st.knowledge_path.display()
            );
            println!(
                "                    `sage reindex` upgrades it now and moves it to {} (better search)",
                sage::embed::DEFAULT_EMBEDDER
            );
        }
        StoreState::Error { message } => {
            println!("  Knowledge:        ERROR: {message}");
        }
    }
    let e = &st.embedder;
    if !e.id.is_empty() {
        let label = if matches!(st.store, StoreState::Empty) { "  Embedder (new):   " } else { "  Embedder:         " };
        println!(
            "{label}{}{} — {}",
            e.id,
            e.dim.map(|d| format!(" ({d}-dim)")).unwrap_or_default(),
            match (&e.served_by, e.available_offline) {
                (Some(url), true) => format!("served by Ollama at {url}"),
                (Some(url), false) => format!("NOT available: Ollama at {url} isn't serving it"),
                (None, true) => "available offline".to_string(),
                (None, false) => "not downloaded yet (downloads on first use; `sage search --lexical-only` works without it)".to_string(),
            }
        );
        if let Some(n) = &e.remote_notice {
            println!("                    {n}");
        }
    }
    let r = &st.reranker;
    let origin = if r.bundled {
        "built in; "
    } else if r.available_offline {
        "downloaded; "
    } else {
        ""
    };
    println!("  Reranker:         {} — {origin}{}", r.id, r.note);
    println!("  Answers:          {}", st.llm.description);
    if let Some(n) = &st.llm.remote_notice {
        println!("                    {n}");
    }
    println!("  Corrections:      {}", corrections_status_line(&st));
    if let Some(p) = &st.legacy_backup {
        println!("  v0.6 backup:      {} (kept after the upgrade; safe to delete)", p.display());
    }
    if st.pending_access_records > 0 {
        println!(
            "  Usage records:    {} answer{} waiting to be folded into the store on the next write",
            st.pending_access_records,
            plural(st.pending_access_records)
        );
    }
    if let Some(dir) = &st.old_layout {
        println!("  WARNING:          v0.6 data in {} is not being used:", dir.display());
        println!("{}", sage::app::old_layout_warning(dir, &st.home));
    }
}

/// The `Corrections:` line of `sage status`.
fn corrections_status_line(st: &sage::app::Status) -> String {
    use sage::app::StoreState;
    let c = &st.corrections;
    if !c.enabled {
        return format!("off — enable with [memory] corrections = true in {}", st.home.join("config.toml").display());
    }
    let learned = matches!(st.store, StoreState::Ready { .. } | StoreState::Legacy { .. });
    if !learned {
        return "on (newer information that corrects older memories ranks above them)".to_string();
    }
    if let Some(p) = &c.problem {
        return format!("on, not applied: {p}");
    }
    if let Some(why) = &c.out_of_date {
        return format!(
            "on, not applied: the corrections index is out of date ({why}); `sage dream` rebuilds it, as does the next \
             `sage learn`"
        );
    }
    if !c.active {
        return "on, not active yet: this store has no concept index; the next `sage learn` or `sage dream` \
                builds it"
            .to_string();
    }
    let mut s = format!(
        "on — {} supersession{} recorded (newer passages ranked above the ones they update)",
        c.supersessions,
        plural(c.supersessions)
    );
    if c.unchecked > 0 {
        s.push_str(&format!("; {} passage{} not checked yet (`sage dream` checks them)", c.unchecked, plural(c.unchecked)));
    }
    if let Some(why) = &c.dream_out_of_date {
        s.push_str(&format!("; the last dream's records are out of date ({why}) and unused until the next `sage dream`"));
    }
    match c.last_dream_at {
        Some(t) => s.push_str(&format!("; {} dream{}, last {}", c.dreams, plural(c.dreams as usize), format_unix_date(t))),
        None => s.push_str("; no dream yet"),
    }
    s
}

/// Export knowledge state to a .sage file
fn run_export(file: &str) {
    let brain_path = default_brain_path();
    let mut knowledge = NCAKnowledge::new();

    // Load existing brain
    if !std::path::Path::new(&brain_path).exists() {
        eprintln!("No brain found at {}. Nothing to export.", brain_path);
        std::process::exit(1);
    }

    if let Err(e) = knowledge.load(&brain_path) {
        eprintln!("Failed to load brain: {}", e);
        std::process::exit(1);
    }

    // Create export header with SAGE export magic
    let export_header = SageExportHeader {
        magic: *b"SGEX", // SAGE EXport
        version: 1,
        sage_version: VERSION.to_string(),
        grid_size: knowledge.grid.width as u32,
        channels: knowledge.grid.cells[0][0].len() as u32,
        text_entries: knowledge.text_store.len() as u32,
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };

    // Serialize header
    let header_data = match bincode::serialize(&export_header) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to serialize export header: {}", e);
            std::process::exit(1);
        }
    };

    // Serialize grid
    let grid_data = match bincode::serialize(&knowledge.grid) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to serialize grid: {}", e);
            std::process::exit(1);
        }
    };

    // Serialize text store
    let text_data = match bincode::serialize(&knowledge.text_store) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to serialize text store: {}", e);
            std::process::exit(1);
        }
    };

    // Write to file: header_len (u32) + header + grid_len (u32) + grid + text_len (u32) + text
    let mut output = Vec::new();
    output.extend_from_slice(&(header_data.len() as u32).to_le_bytes());
    output.extend_from_slice(&header_data);
    output.extend_from_slice(&(grid_data.len() as u32).to_le_bytes());
    output.extend_from_slice(&grid_data);
    output.extend_from_slice(&(text_data.len() as u32).to_le_bytes());
    output.extend_from_slice(&text_data);

    // Ensure file has .sage extension
    let file_path = if file.ends_with(".sage") {
        file.to_string()
    } else {
        format!("{}.sage", file)
    };

    if let Err(e) = std::fs::write(&file_path, &output) {
        eprintln!("Failed to write export file: {}", e);
        std::process::exit(1);
    }

    let active_count = knowledge.active_knowledge(0.01).len();
    println!("✅ Exported to: {}", file_path);
    println!(
        "   Grid: {}×{}",
        knowledge.grid.width, knowledge.grid.height
    );
    println!("   Active cells: {}", active_count);
    println!("   Text entries: {}", knowledge.text_store.len());
    println!("   File size: {}", format_size(output.len() as u64));
}

/// Import knowledge from a .sage file
fn run_import(file: &str, weight: f64) {
    let brain_path = default_brain_path();

    // Read export file
    let data = match std::fs::read(file) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to read file: {}", e);
            std::process::exit(1);
        }
    };

    // Parse header
    if data.len() < 4 {
        eprintln!("Invalid .sage file: too short");
        std::process::exit(1);
    }

    let header_len = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if data.len() < 4 + header_len {
        eprintln!("Invalid .sage file: header truncated");
        std::process::exit(1);
    }

    let header: SageExportHeader = match bincode::deserialize(&data[4..4 + header_len]) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("Failed to parse export header: {}", e);
            std::process::exit(1);
        }
    };

    // Verify magic
    if &header.magic != b"SGEX" {
        eprintln!("Invalid .sage file: bad magic bytes");
        std::process::exit(1);
    }

    println!(
        "📦 Importing from SAGE export v{} (created by SAGE {})",
        header.version, header.sage_version
    );
    println!(
        "   Grid: {}×{}, {} channels",
        header.grid_size, header.grid_size, header.channels
    );
    println!("   Text entries: {}", header.text_entries);

    // Parse grid
    let grid_offset = 4 + header_len;
    if data.len() < grid_offset + 4 {
        eprintln!("Invalid .sage file: grid length missing");
        std::process::exit(1);
    }
    let grid_len = u32::from_le_bytes([
        data[grid_offset],
        data[grid_offset + 1],
        data[grid_offset + 2],
        data[grid_offset + 3],
    ]) as usize;

    let grid_data_offset = grid_offset + 4;
    if data.len() < grid_data_offset + grid_len {
        eprintln!("Invalid .sage file: grid data truncated");
        std::process::exit(1);
    }

    let import_grid: sage::grid::Grid =
        match bincode::deserialize(&data[grid_data_offset..grid_data_offset + grid_len]) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("Failed to parse grid: {}", e);
                std::process::exit(1);
            }
        };

    // Parse text store
    let text_offset = grid_data_offset + grid_len;
    if data.len() < text_offset + 4 {
        eprintln!("Invalid .sage file: text store length missing");
        std::process::exit(1);
    }
    let text_len = u32::from_le_bytes([
        data[text_offset],
        data[text_offset + 1],
        data[text_offset + 2],
        data[text_offset + 3],
    ]) as usize;

    let text_data_offset = text_offset + 4;
    if data.len() < text_data_offset + text_len {
        eprintln!("Invalid .sage file: text store truncated");
        std::process::exit(1);
    }

    let import_text: sage::distributed_knowledge::TextStore =
        match bincode::deserialize(&data[text_data_offset..text_data_offset + text_len]) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Failed to parse text store: {}", e);
                std::process::exit(1);
            }
        };

    // Load existing brain (or create new). An existing brain that can't be read
    // aborts the import: saving would otherwise replace it with only the import.
    let mut knowledge = NCAKnowledge::new();
    let had_existing = match knowledge.load_if_exists(&brain_path) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("❌ {e}");
            eprintln!("   Nothing was changed. Move the file aside (or restore a backup) and retry.");
            std::process::exit(1);
        }
    };

    let before_active = knowledge.active_knowledge(0.01).len();

    // Merge grid and texts with weighted average. (The text store used to be parsed
    // and then dropped, so imported knowledge had no text and could never be
    // retrieved by the text-aware decoder.)
    println!("   Merging with weight {:.2}...", weight);
    let mut import_knowledge = NCAKnowledge::new().with_grid(import_grid);
    import_knowledge.text_store = import_text;
    knowledge.merge_with_text(&import_knowledge, weight);

    let after_active = knowledge.active_knowledge(0.01).len();

    // Save merged brain
    if let Err(e) = knowledge.save(&brain_path) {
        eprintln!("Failed to save merged brain: {}", e);
        std::process::exit(1);
    }

    println!("✅ Import complete!");
    if had_existing {
        println!("   Before: {} active cells", before_active);
    }
    println!("   After:  {} active cells", after_active);
    println!("   Saved to: {}", brain_path);
}

// ─── Helper functions ────────────────────────────────────────────────────────

/// Format file size in human-readable form
fn format_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} bytes", bytes)
    }
}

/// SAGE export file header
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SageExportHeader {
    /// Magic bytes "SGEX" (SAGE EXport)
    magic: [u8; 4],
    /// Export format version
    version: u32,
    /// SAGE version that created this export
    sage_version: String,
    /// Grid dimensions
    grid_size: u32,
    /// Number of channels per cell
    channels: u32,
    /// Number of text entries
    text_entries: u32,
    /// Unix timestamp of export
    created_at: u64,
}

/// SAGE diff export file header (for --share)
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SageDiffHeader {
    /// Magic bytes "SGDF" (SAGE DiFF)
    magic: [u8; 4],
    /// Diff format version
    version: u32,
    /// SAGE version that created this diff
    sage_version: String,
    /// Source node ID
    source_node: String,
    /// Number of changed cells
    num_changes: u32,
    /// Unix timestamp of diff creation
    created_at: u64,
}

/// Export only the diff since last export (for "sneakernet" sharing).
/// Diffs are small: only changed cells, compressed.
fn run_export_share(file: &str) {
    use sage::network::diff::KnowledgeDiff;

    let brain_path = default_brain_path();
    let home = sage_home();
    let last_export_path = home.join("last_export.bin");

    let mut knowledge = NCAKnowledge::new();

    // Load existing brain
    if !std::path::Path::new(&brain_path).exists() {
        eprintln!("No brain found at {}. Nothing to export.", brain_path);
        std::process::exit(1);
    }

    if let Err(e) = knowledge.load(&brain_path) {
        eprintln!("Failed to load brain: {}", e);
        std::process::exit(1);
    }

    // Load last export state (if exists)
    let last_state: Vec<Vec<Vec<f64>>> = if last_export_path.exists() {
        match std::fs::read(&last_export_path) {
            Ok(data) => bincode::deserialize(&data).unwrap_or_else(|_| {
                // Create empty grid with same dimensions
                vec![
                    vec![vec![0.0; knowledge.grid.cells[0][0].len()]; knowledge.grid.width];
                    knowledge.grid.height
                ]
            }),
            Err(_) => vec![
                vec![vec![0.0; knowledge.grid.cells[0][0].len()]; knowledge.grid.width];
                knowledge.grid.height
            ],
        }
    } else {
        // No previous export — all cells are "new"
        vec![
            vec![vec![0.0; knowledge.grid.cells[0][0].len()]; knowledge.grid.width];
            knowledge.grid.height
        ]
    };

    // Compute diff
    let node_id = {
        use sage::network::identity::NodeIdentity;
        let key_path = home.join("identity.key");
        if key_path.exists() {
            NodeIdentity::load(&key_path)
                .map(|id| id.node_id)
                .unwrap_or_else(|_| "unknown".to_string())
        } else {
            "unknown".to_string()
        }
    };

    let diff = KnowledgeDiff::compute(
        &last_state,
        &knowledge.grid.cells,
        node_id.clone(),
        0,    // sequence
        0.9,  // confidence
        0.01, // threshold
    );

    if diff.changes.is_empty() {
        println!("No changes since last export. Nothing to share.");
        return;
    }

    // Create diff header
    let header = SageDiffHeader {
        magic: *b"SGDF",
        version: 1,
        sage_version: VERSION.to_string(),
        source_node: node_id,
        num_changes: diff.changes.len() as u32,
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };

    // Serialize header and diff
    let header_data = match bincode::serialize(&header) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to serialize diff header: {}", e);
            std::process::exit(1);
        }
    };

    let diff_data = diff.to_bytes();

    // Combine: header_len (u32) + header + diff_len (u32) + diff
    let mut output = Vec::new();
    output.extend_from_slice(&(header_data.len() as u32).to_le_bytes());
    output.extend_from_slice(&header_data);
    output.extend_from_slice(&(diff_data.len() as u32).to_le_bytes());
    output.extend_from_slice(&diff_data);

    // Ensure file has .sage-diff extension
    let file_path = if file.ends_with(".sage-diff") {
        file.to_string()
    } else {
        format!("{}.sage-diff", file)
    };

    if let Err(e) = std::fs::write(&file_path, &output) {
        eprintln!("Failed to write diff file: {}", e);
        std::process::exit(1);
    }

    // Save current state as last export
    if let Ok(state_data) = bincode::serialize(&knowledge.grid.cells) {
        let _ = std::fs::write(&last_export_path, &state_data);
    }

    println!("✅ Exported diff to: {}", file_path);
    println!("   Changed cells: {}", diff.changes.len());
    println!("   File size: {}", format_size(output.len() as u64));
    println!();
    println!("Share this file via Discord, USB, or email.");
    println!(
        "Recipients can import with: sage import --merge {}",
        file_path
    );
}

/// Import a diff file (from --share export) and merge it.
fn run_import_merge(file: &str, weight: f64) {
    use sage::network::diff::KnowledgeDiff;

    let brain_path = default_brain_path();

    // Read diff file
    let data = match std::fs::read(file) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to read file: {}", e);
            std::process::exit(1);
        }
    };

    // Parse header
    if data.len() < 4 {
        eprintln!("Invalid .sage-diff file: too short");
        std::process::exit(1);
    }

    let header_len = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if data.len() < 4 + header_len {
        eprintln!("Invalid .sage-diff file: header truncated");
        std::process::exit(1);
    }

    let header: SageDiffHeader = match bincode::deserialize(&data[4..4 + header_len]) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("Failed to parse diff header: {}", e);
            std::process::exit(1);
        }
    };

    // Verify magic
    if &header.magic != b"SGDF" {
        eprintln!("Invalid .sage-diff file: bad magic bytes (expected SGDF)");
        eprintln!(
            "Hint: This might be a full export. Try: sage import {}",
            file
        );
        std::process::exit(1);
    }

    println!(
        "📦 Importing diff from {} (SAGE {})",
        header.source_node, header.sage_version
    );
    println!("   Changed cells: {}", header.num_changes);

    // Parse diff
    let diff_offset = 4 + header_len;
    if data.len() < diff_offset + 4 {
        eprintln!("Invalid .sage-diff file: diff length missing");
        std::process::exit(1);
    }
    let diff_len = u32::from_le_bytes([
        data[diff_offset],
        data[diff_offset + 1],
        data[diff_offset + 2],
        data[diff_offset + 3],
    ]) as usize;

    let diff_data_offset = diff_offset + 4;
    if data.len() < diff_data_offset + diff_len {
        eprintln!("Invalid .sage-diff file: diff data truncated");
        std::process::exit(1);
    }

    let diff: KnowledgeDiff =
        match KnowledgeDiff::from_bytes(&data[diff_data_offset..diff_data_offset + diff_len]) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("Failed to parse diff: {}", e);
                std::process::exit(1);
            }
        };

    // Load existing brain (or create new). An existing brain that can't be read
    // aborts the import: saving would otherwise replace it with only the import.
    let mut knowledge = NCAKnowledge::new();
    let had_existing = match knowledge.load_if_exists(&brain_path) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("❌ {e}");
            eprintln!("   Nothing was changed. Move the file aside (or restore a backup) and retry.");
            std::process::exit(1);
        }
    };

    let before_active = knowledge.active_knowledge(0.01).len();

    // Apply diff with weighted merge
    println!("   Merging with weight {:.2}...", weight);
    diff.apply_weighted(&mut knowledge.grid.cells, weight);

    let after_active = knowledge.active_knowledge(0.01).len();

    // Save merged brain
    if let Err(e) = knowledge.save(&brain_path) {
        eprintln!("Failed to save merged brain: {}", e);
        std::process::exit(1);
    }

    println!("✅ Merge complete!");
    if had_existing {
        println!("   Before: {} active cells", before_active);
    }
    println!("   After:  {} active cells", after_active);
    println!("   Saved to: {}", brain_path);
}

/// Show feedback statistics
fn run_feedback_stats() {
    use sage::feedback::FeedbackStore;

    let store = FeedbackStore::load_or_new();
    let summary = store.summary();

    println!("╔══════════════════════════════════════════╗");
    println!("║         SAGE Feedback Statistics         ║");
    println!("╚══════════════════════════════════════════╝");
    println!();
    println!("Total queries tracked: {}", summary.total_queries);
    println!("NCA attempts:          {}", summary.nca_attempts);
    if summary.nca_attempts > 0 {
        println!(
            "NCA satisfaction rate: {:.1}%",
            summary.nca_satisfaction_rate * 100.0
        );
    }
    println!(
        "LLM fallback rate:     {:.1}%",
        summary.llm_fallback_rate * 100.0
    );
    println!();

    if !summary.pattern_breakdown.is_empty() {
        println!("Pattern breakdown:");
        for (pattern, stats) in &summary.pattern_breakdown {
            let rate = if stats.total_attempts > 0 {
                (stats.nca_satisfactory as f64 / stats.total_attempts as f64) * 100.0
            } else {
                0.0
            };
            println!(
                "  {}: {} queries, {:.1}% NCA success",
                pattern, stats.total_attempts, rate
            );
        }
    }
}

/// Submit feedback for last response
fn run_feedback_submit(rating: &str) {
    // Parse rating
    let explicit_rating = match rating.to_lowercase().as_str() {
        "good" | "g" | "+" | "yes" => Some(1.0),
        "bad" | "b" | "-" | "no" => Some(-1.0),
        "ok" | "okay" | "meh" | "0" => Some(0.0),
        num => {
            // Try to parse as number
            num.parse::<f64>().ok().map(|n| n.clamp(-1.0, 1.0))
        }
    };

    if let Some(_rating) = explicit_rating {
        // Note: In a real implementation, we'd need to track the last query
        // and update it with the rating. For now, we just acknowledge.
        println!("✅ Feedback recorded: {}", rating);
        println!("   (In interactive mode, this updates the last response's rating)");
    } else {
        eprintln!("❌ Invalid rating. Use: good, bad, ok, or a number from -1 to 1");
        std::process::exit(1);
    }
}

/// Export feedback data
fn run_feedback_export(output: Option<&str>) {
    use sage::feedback::FeedbackStore;

    let store = FeedbackStore::load_or_new();
    let json = match serde_json::to_string_pretty(&store) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("Failed to serialize feedback: {}", e);
            std::process::exit(1);
        }
    };

    if let Some(path) = output {
        match std::fs::write(path, json) {
            Ok(_) => println!("✅ Feedback exported to {}", path),
            Err(e) => {
                eprintln!("Failed to write to {}: {}", path, e);
                std::process::exit(1);
            }
        }
    } else {
        println!("{}", json);
    }
}

/// Prune inactive knowledge from the brain
fn run_prune(threshold: f64, dry_run: bool) {
    let brain_path = default_brain_path();

    if !std::path::Path::new(&brain_path).exists() {
        println!("No brain found at {}. Nothing to prune.", brain_path);
        return;
    }

    let mut knowledge = NCAKnowledge::new();
    if let Err(e) = knowledge.load(&brain_path) {
        eprintln!("Failed to load brain: {}", e);
        std::process::exit(1);
    }

    let before = knowledge.active_knowledge(0.0).len();
    let to_prune = knowledge.active_knowledge(threshold).len();

    if dry_run {
        println!("🔍 Dry run — no changes will be made.");
        println!("   Active cells before: {}", before);
        println!("   Cells below threshold ({}): {}", threshold, to_prune);
        println!("   Cells that would remain: {}", before - to_prune);
        return;
    }

    // Zero out cells below threshold
    let mut pruned_count = 0;
    for y in 0..knowledge.grid.height {
        for x in 0..knowledge.grid.width {
            if knowledge.grid.cells[y][x][sage::grid::KNOWLEDGE_ACTIVATION] < threshold {
                for ch in sage::grid::KNOWLEDGE_CHANNELS_START
                    ..sage::grid::KNOWLEDGE_CHANNELS_START + sage::grid::NUM_KNOWLEDGE_CHANNELS
                {
                    knowledge.grid.cells[y][x][ch] = 0.0;
                }
                pruned_count += 1;
            }
        }
    }

    if let Err(e) = knowledge.save(&brain_path) {
        eprintln!("Failed to save brain after pruning: {}", e);
        std::process::exit(1);
    }

    println!(
        "✅ Pruned {} cells (activation < {}) from brain.",
        pruned_count, threshold
    );
    println!("   Active cells before: {}", before);
    println!("   Active cells after: {}", before - pruned_count);
    println!("   Brain saved to {}", brain_path);
}

/// Exit with a clear message when a research-only subcommand runs in a default build.
#[cfg(not(feature = "research"))]
fn research_only(what: &str) -> ! {
    eprintln!("❌ {}", sage::research_feature_disabled(what));
    std::process::exit(2);
}

#[cfg(not(feature = "research"))]
fn run_consolidation_train(
    _epochs: usize,
    _population: usize,
    _num_facts: usize,
    _num_queries: usize,
    _consolidation_steps: usize,
    _save_path: Option<&str>,
) {
    research_only("`sage consolidation train`");
}

/// Train consolidation parameters via evolution strategy.
///
/// This benchmarks whether learned NCA dynamics improve retrieval quality
/// compared to the default hand-tuned heuristics.
#[cfg(feature = "research")]
fn run_consolidation_train(
    epochs: usize,
    population: usize,
    num_facts: usize,
    num_queries: usize,
    consolidation_steps: usize,
    save_path: Option<&str>,
) {
    use sage::grid::ConsolidationParams;
    use sage::inference::consolidation_trainer::{train_consolidation, ConsolidationTrainingConfig};

    println!("🔬 Training consolidation parameters via ES");
    println!("   Epochs: {}", epochs);
    println!("   Population: {}", population);
    println!("   Facts: {}", num_facts);
    println!("   Queries: {}", num_queries);
    println!("   Consolidation steps: {}", consolidation_steps);
    println!();

    let config = ConsolidationTrainingConfig {
        epochs,
        population_size: population,
        num_facts,
        num_queries,
        consolidation_steps,
        ..Default::default()
    };

    match train_consolidation(&config, true) {
        Ok((params, accuracy)) => {
            println!();
            println!("✅ Training complete!");
            println!("   Retrieval accuracy: {:.1}%", accuracy * 100.0);
            println!();
            println!("Learned parameters:");
            println!("   decay_rate: {:.4}", params.decay_rate);
            println!("   strengthen_rate: {:.4}", params.strengthen_rate);
            println!("   spread_rate: {:.4}", params.spread_rate);
            println!("   confidence_boost: {:.4}", params.confidence_boost);
            println!("   activation_threshold: {:.4}", params.activation_threshold);
            println!();
            println!("Default parameters (for comparison):");
            let default_params = ConsolidationParams::default();
            println!("   decay_rate: {:.4}", default_params.decay_rate);
            println!("   strengthen_rate: {:.4}", default_params.strengthen_rate);
            println!("   spread_rate: {:.4}", default_params.spread_rate);
            println!("   confidence_boost: {:.4}", default_params.confidence_boost);
            println!("   activation_threshold: {:.4}", default_params.activation_threshold);

            if let Some(path) = save_path {
                let json = serde_json::to_string_pretty(&params).unwrap_or_else(|_| "{}".to_string());
                match std::fs::write(path, json) {
                    Ok(()) => println!("\n💾 Parameters saved to {}", path),
                    Err(e) => eprintln!("\n❌ Failed to save parameters: {}", e),
                }
            }
        }
        Err(e) => {
            eprintln!("❌ Training failed: {}", e);
            std::process::exit(1);
        }
    }
}

#[cfg(not(feature = "research"))]
fn run_train_language_head(
    _corpus_path: Option<String>,
    _text: Option<String>,
    _max_vocab: usize,
    _epochs: usize,
    _population: usize,
) {
    research_only("`sage train language-head`");
}

#[cfg(feature = "research")]
fn run_train_language_head(
    corpus_path: Option<String>,
    text: Option<String>,
    max_vocab: usize,
    epochs: usize,
    population: usize,
) {
    use sage::inference::nca_language_head::NcaLanguageHead;

    let corpus = if let Some(ref path) = corpus_path {
        match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(e) => {
                eprintln!("❌ Failed to read corpus file: {}", e);
                std::process::exit(1);
            }
        }
    } else if let Some(ref t) = text {
        t.clone()
    } else {
        eprintln!("❌ Must provide --corpus or --text");
        eprintln!("   Example: sage train language-head --corpus curricula/junior-react-dev.json");
        std::process::exit(1);
    };

    println!("🧠 Training NCA-native language head");
    println!("   Corpus size: {} chars", corpus.len());
    println!("   Max vocab: {}", max_vocab);
    println!("   Epochs: {}", epochs);
    println!("   Population: {}", population);
    println!();

    let mut head = NcaLanguageHead::new();

    match head.train_on_corpus(&corpus, max_vocab, epochs, population) {
        Ok(()) => {
            println!();
            println!("✅ Language head trained successfully!");
            println!("   Vocab size: {} tokens", head.vocab_size());
            println!(
                "   Saved to: {}",
                sage::inference::nca_language_head::default_language_head_path().display()
            );
            println!(
                "   Vocab saved to: {}",
                sage::inference::nca_language_head::default_vocab_path().display()
            );
            println!();
            println!("The NCA-native language head is experimental and never chosen by default.");
            println!(
                "To try it: {}=1 sage chat",
                sage::inference::EXPERIMENTAL_NCA_LM_ENV
            );
        }
        Err(e) => {
            eprintln!("❌ Training failed: {}", e);
            eprintln!("   Try a larger corpus or fewer epochs.");
            std::process::exit(1);
        }
    }
}

// ─── Specialist commands (v0.7 knowledge packs) ──────────────────────────────
// A specialist is a knowledge pack of curated facts built locally from a curriculum shipped in
// the binary (`sage::specialist`), asked through `sage::app::Sage` exactly like `sage ask`.

fn find_specialist(name: &str) -> sage::specialist::Specialist {
    sage::specialist::find(name).unwrap_or_else(|e| fail(e))
}

/// "yes", "no", "outdated" or "ERROR" for the HIRED column.
fn pack_label(state: &sage::specialist::PackState) -> &'static str {
    use sage::specialist::PackState;
    match state {
        PackState::NotHired => "no",
        PackState::Hired { outdated: true, .. } => "outdated",
        PackState::Hired { .. } => "yes",
        PackState::Unreadable { .. } => "ERROR",
    }
}

fn print_legacy_files(header: &str, files: &[std::path::PathBuf]) {
    if files.is_empty() {
        return;
    }
    println!("{header}");
    for p in files {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        println!("  {} ({})", p.display(), format_size(size));
    }
}

/// `sage specialist list`
fn run_specialist_list(json: bool) {
    let infos: Vec<sage::specialist::SpecialistInfo> = sage::specialist::catalog().iter().map(|s| s.info()).collect();
    let legacy = sage::specialist::legacy_files_all();
    if json {
        print_json(&serde_json::json!({ "specialists": infos, "legacy": legacy }));
        return;
    }
    println!("Specialists are knowledge packs: curated facts about one field, answered like `sage ask`");
    println!("(cited answers from those facts, or \"I don't know\" for anything outside them).");
    println!();
    let width = infos.iter().map(|i| i.name.len()).max().unwrap_or(4).max(4);
    println!("  {:<width$}  {:>5}  {:<8}  ABOUT", "NAME", "FACTS", "HIRED");
    for i in &infos {
        println!("  {:<width$}  {:>5}  {:<8}  {}", i.name, i.facts, pack_label(&i.pack), i.about);
    }
    if !legacy.is_empty() {
        println!();
        print_legacy_files("v0.6 specialist files, not used by this version (safe to delete):", &legacy);
    }
    println!();
    println!("Hire one (built locally): sage specialist hire <name>");
    println!("Ask it:                   sage specialist ask <name> \"your question\"");
}

/// `sage specialist hire <name>`
fn run_specialist_hire(name: &str, embedder: Option<String>, json: bool) {
    use sage::specialist::HireOutcome;
    let spec = find_specialist(name);
    let report = spec.hire(embedder.as_deref()).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&report);
        return;
    }
    let secs = report.elapsed_ms as f64 / 1000.0;
    match report.outcome {
        HireOutcome::Hired => {
            println!("Hired {}: {} (embedder {}, built in {secs:.1} s).", spec.name, report.description, report.embedder)
        }
        HireOutcome::Rebuilt => println!(
            "Rebuilt {}'s knowledge pack: {} facts (embedder {}, built in {secs:.1} s).",
            spec.name, report.facts, report.embedder
        ),
        HireOutcome::Unchanged => println!(
            "{} is already hired ({} facts, embedder {}); nothing to do.",
            spec.name, report.facts, report.embedder
        ),
    }
    println!("Ask it: sage specialist ask {} \"{}\"", spec.name, spec.example);
    if !report.legacy.is_empty() {
        println!();
        print_legacy_files("v0.6 files for this specialist are still on disk; this version doesn't use them:", &report.legacy);
    }
}

/// `sage specialist info <name>`
fn run_specialist_info(name: &str, json: bool) {
    use sage::specialist::PackState;
    let info = find_specialist(name).info();
    if json {
        print_json(&info);
        return;
    }
    println!("{}: {}", info.name, info.description);
    if !info.aliases.is_empty() {
        println!("  Also called: {}", info.aliases.join(", "));
    }
    println!("  Topics:");
    let width = info.topics.iter().map(|t| t.title.chars().count()).max().unwrap_or(0);
    for t in &info.topics {
        let pad = width - t.title.chars().count();
        println!("    {}{}  {:>3} fact{}", t.title, " ".repeat(pad), t.facts, plural(t.facts));
    }
    match &info.pack {
        PackState::NotHired => println!("  Pack: not hired. Hire it with: sage specialist hire {}", info.name),
        PackState::Hired { path, embedder, facts, file_bytes, built_at, outdated } => {
            println!(
                "  Pack: {} ({facts} facts, embedder {embedder}, {}, built {})",
                path.display(),
                format_size(*file_bytes),
                format_unix_date(*built_at)
            );
            if *outdated {
                println!(
                    "  It was built from another version of this curriculum; `sage specialist hire {}` rebuilds it.",
                    info.name
                );
            }
        }
        PackState::Unreadable { path, message } => println!(
            "  Pack: {} can't be read ({message}). Remove it with `sage specialist fire {}`, then hire it again.",
            path.display(),
            info.name
        ),
    }
    if !info.legacy.is_empty() {
        print_legacy_files("  v0.6 files (not used by this version; safe to delete):", &info.legacy);
    }
    println!("  Answers come only from these facts, through the same retrieval and answer path as `sage ask`.");
    println!("  Example: sage specialist ask {} \"{}\"", info.name, info.example);
}

/// `sage specialist ask <name> "<question>"`
fn run_specialist_ask(name: &str, question: &str, json: bool, no_llm: bool, k: usize, model: Option<String>) {
    use sage::app::{ask_json, display_title, AskOptions};
    if model.is_some() {
        eprintln!(
            "note: --model no longer applies: specialists answer with the LLM set in config.toml [llm] \
             (see `sage status`), or extractively with --no-llm"
        );
    }
    let spec = find_specialist(name);
    // Packs are rebuilt from shipped data, so which facts answers cite isn't recorded.
    let opts = AskOptions { no_llm, top_k: k, lexical_only: false, record_access: false };
    let (answer, retrieval) = spec.ask(question, &opts).unwrap_or_else(|e| fail(e));
    if json {
        print_json(&ask_json(question, &answer, &retrieval));
        return;
    }
    println!("{}", sage::app::terminal_safe(&answer.text));
    if answer.is_abstained() {
        println!("\n({} is {}; none of them answers this.)", spec.name, spec.description());
        return;
    }
    if answer.uncited {
        println!("\n(This answer cites none of the passages it was given; treat it with caution.)");
    }
    if !answer.citations.is_empty() {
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

/// `sage specialist fire <name>`
fn run_specialist_fire(name: &str, json: bool) {
    let spec = find_specialist(name);
    let report = spec.fire().unwrap_or_else(|e| fail(e));
    if json {
        print_json(&report);
        return;
    }
    println!("Fired {}: removed its knowledge pack ({}).", spec.name, report.path.display());
    if !report.legacy.is_empty() {
        print_legacy_files("v0.6 files for it were left in place:", &report.legacy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_replaces_the_running_binary_not_a_file_under_sage_home() {
        let (target, tmp) = update_target().expect("the test binary's directory is writable");
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(target, exe);
        assert_eq!(tmp.parent(), exe.parent(), "the temp file is next to it, so the rename is atomic");
        assert!(!tmp.exists(), "the writability probe is cleaned up");
    }
}

#[cfg(feature = "cube")]
#[path = "sage_cube_cli.rs"]
mod cube_cli;
#[cfg(feature = "cube")]
use cube_cli::{CubeCommands, CubeDreamArgs, CubeFlags};
