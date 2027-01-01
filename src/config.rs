//! SAGE configuration loading from ~/.sage/config.toml

use serde::{Deserialize, Serialize};

/// Top-level SAGE configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SageConfig {
    pub chat: ChatConfig,
    pub grid: GridConfig,
    /// `[llm]`: which LLM, if any, `ask`/`chat` use to phrase answers. Missing section = auto.
    pub llm: LlmConfig,
    /// `[mcp]`: what `sage mcp` lets AI clients do beyond reading memory.
    pub mcp: McpConfig,
    /// `[memory]`: how SAGE keeps what it learned (corrections: on by default, detector v4).
    pub memory: MemoryConfig,
    /// `[watch]`: `sage watch` (docs/WATCH_SPEC.md).
    pub watch: WatchConfig,
    /// `[search]`: how hybrid search uses the cross-encoder reranker.
    pub search: SearchConfig,
}

/// `[search]`: reranker settings for hybrid search (eval/perf/rerank-PREREG.md).
/// `rerank_candidates`: how many of the best fused candidates the reranker reorders (0 turns
/// reranking off; at least the search's limit is reranked; default 5, config C2 of
/// eval/perf/rerank-RESULTS.md). `rerank_max_tokens`: tokens the
/// reranker reads per (query, passage) pair (16-512; longer pairs are truncated).
/// `rerank_batch`: score all candidates in one ONNX call instead of one call per pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SearchConfig {
    pub rerank_candidates: usize,
    pub rerank_max_tokens: usize,
    pub rerank_batch: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig { rerank_candidates: 5, rerank_max_tokens: 512, rerank_batch: false }
    }
}

impl SearchConfig {
    /// Clamp out-of-range values (with a warning each).
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut w = Vec::new();
        if self.rerank_candidates > 100 {
            w.push(format!("[search] rerank_candidates = {} is above 100, using 100", self.rerank_candidates));
            self.rerank_candidates = 100;
        }
        let t = self.rerank_max_tokens.clamp(16, 512);
        if t != self.rerank_max_tokens {
            w.push(format!("[search] rerank_max_tokens = {} is outside 16-512, using {t}", self.rerank_max_tokens));
            self.rerank_max_tokens = t;
        }
        w
    }
}

/// `[watch]`: how long a file must be quiet before `sage watch` learns or forgets it
/// (`settle`, a duration such as "2s"; 0.5s to 60s, default 2s). Parsed by `sage watch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WatchConfig {
    pub settle: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ChatConfig {
    pub ollama_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GridConfig {
    /// Grid size (width and height). Must be a power of 2, 64–1024.
    pub size: usize,
}

#[allow(clippy::derivable_impls)]
impl Default for SageConfig {
    fn default() -> Self {
        Self {
            chat: ChatConfig::default(),
            grid: GridConfig::default(),
            llm: LlmConfig::default(),
            mcp: McpConfig::default(),
            memory: MemoryConfig::default(),
            watch: WatchConfig::default(),
            search: SearchConfig::default(),
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for ChatConfig {
    fn default() -> Self {
        Self {
            ollama_url: "http://localhost:11434".into(),
            model: "qwen2.5:14b".into(),
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for GridConfig {
    fn default() -> Self {
        Self { size: 256 }
    }
}

impl GridConfig {
    /// Validate grid size: must be power of 2, 64–1024.
    pub fn validate(&self) -> Result<(), String> {
        if self.size < 64 || self.size > 1024 {
            return Err(format!("grid.size must be 64–1024, got {}", self.size));
        }
        if !self.size.is_power_of_two() {
            return Err(format!("grid.size must be a power of 2, got {}", self.size));
        }
        Ok(())
    }
}

/// Which LLM `ask`/`chat` use to phrase answers (`[llm] provider = ...`).
///
/// SAGE is the memory; the LLM only turns retrieved passages into a cited sentence.
/// See docs/v0.7-learning-design.md, "LLM-agnostic by design".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum LlmProvider {
    /// No `[llm]` section or `provider = "auto"`: a local Ollama if it is reachable and has a
    /// chat model installed, otherwise no LLM (extractive answers). Never downloads anything.
    #[default]
    Auto,
    /// `provider = "none"`: never use an LLM. Answers are extractive or abstentions.
    None,
    /// `provider = "ollama"`: an Ollama server (`base_url`, default `http://localhost:11434`).
    Ollama,
    /// `provider = "openai-compatible"`: any server speaking `POST /v1/chat/completions`
    /// (LM Studio, llama.cpp server, vLLM, Jan, hosted APIs).
    OpenAiCompatible,
}

impl LlmProvider {
    /// The spelling used in `config.toml`.
    pub fn as_str(&self) -> &'static str {
        match self {
            LlmProvider::Auto => "auto",
            LlmProvider::None => "none",
            LlmProvider::Ollama => "ollama",
            LlmProvider::OpenAiCompatible => "openai-compatible",
        }
    }
}

impl std::fmt::Display for LlmProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for LlmProvider {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace('_', "-");
        match norm.as_str() {
            "" | "auto" => Ok(LlmProvider::Auto),
            "none" | "off" => Ok(LlmProvider::None),
            "ollama" => Ok(LlmProvider::Ollama),
            "openai-compatible" | "openai-compat" | "openai" => Ok(LlmProvider::OpenAiCompatible),
            _ => Err(format!(
                "unknown [llm] provider '{s}' (expected \"auto\", \"none\", \"ollama\" or \"openai-compatible\")"
            )),
        }
    }
}

impl TryFrom<String> for LlmProvider {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<LlmProvider> for String {
    fn from(p: LlmProvider) -> String {
        p.as_str().to_string()
    }
}

/// `[llm]` section of `config.toml`.
///
/// ```toml
/// [llm]
/// provider = "openai-compatible"      # "auto" (default) | "none" | "ollama" | "openai-compatible"
/// base_url = "http://localhost:1234"  # with or without a trailing /v1
/// model = "qwen2.5-7b-instruct"
/// api_key_env = "MY_LLM_KEY"          # the NAME of an env var; never the key itself
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub provider: LlmProvider,
    /// Server URL. Ollama default: `http://localhost:11434` (`$OLLAMA_HOST` is followed
    /// only with `provider = "ollama"`; `auto` stays on this machine). Required for
    /// `openai-compatible`. A URL without a scheme gets `http://` for Ollama and for local or
    /// private-network hosts, and `https://` for an `openai-compatible` server elsewhere.
    pub base_url: Option<String>,
    /// Model name. Optional for Ollama (SAGE picks an installed chat model); required for
    /// `openai-compatible`.
    pub model: Option<String>,
    /// Name of the environment variable that holds the API key (`openai-compatible` only).
    /// Keys are never stored in the config file.
    pub api_key_env: Option<String>,
    /// Sampling temperature. Low by default: answers should stick to the sources.
    pub temperature: f32,
    /// Maximum tokens to generate per answer.
    pub max_tokens: usize,
    /// Seconds the LLM may take: for `sage ask` and specialists the whole answer (they don't
    /// stream); for `sage chat`, the first token and each gap between streamed chunks.
    pub timeout_secs: u64,
    /// Allow sending the API key over plain `http://` to a host that is neither this machine
    /// nor on a private network. Off by default: the key and the passages would cross the
    /// network unencrypted.
    pub allow_insecure_http: bool,
    /// Set when the file contains an `api_key` entry. Its value is never read or kept;
    /// [`load_config_from`] warns instead (keys belong in the env var named by `api_key_env`).
    #[serde(rename = "api_key", deserialize_with = "present", skip_serializing)]
    pub api_key_in_file: bool,
}

/// Deserializes any value and records only that it was there.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    serde::de::IgnoredAny::deserialize(d)?;
    Ok(true)
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: LlmProvider::Auto,
            base_url: None,
            model: None,
            api_key_env: None,
            temperature: 0.2,
            max_tokens: 400,
            timeout_secs: 120,
            allow_insecure_http: false,
            api_key_in_file: false,
        }
    }
}

impl LlmConfig {
    /// A config that never uses an LLM.
    pub fn none() -> Self {
        Self {
            provider: LlmProvider::None,
            ..Self::default()
        }
    }

    /// `base_url`, trimmed, with a scheme added when none is given and trailing `/` removed:
    /// `https://` for an `openai-compatible` server that isn't local or on a private network
    /// (`api.together.xyz/v1` is a hosted API, and its key must not go out in cleartext),
    /// `http://` otherwise (local and LAN servers, Ollama). `None` when unset or blank.
    pub fn base_url(&self) -> Option<String> {
        let raw = self.base_url.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let with_scheme = if raw.contains("://") {
            raw.to_string()
        } else {
            let host = reqwest::Url::parse(&format!("http://{raw}"))
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_default();
            let tls = self.provider == LlmProvider::OpenAiCompatible && !is_private_host(&host);
            format!("{}://{raw}", if tls { "https" } else { "http" })
        };
        Some(with_scheme.trim_end_matches('/').to_string())
    }

    /// `model`, trimmed. `None` when unset or blank.
    pub fn model(&self) -> Option<&str> {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
    }

    /// `api_key_env`, trimmed. `None` when unset or blank.
    pub fn api_key_env(&self) -> Option<&str> {
        self.api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
    }

    /// Problems with the numeric settings, fixed in place (each returned as a warning).
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        let d = Self::default();
        if !self.temperature.is_finite() || !(0.0..=2.0).contains(&self.temperature) {
            warnings.push(format!(
                "llm.temperature must be between 0 and 2, got {}; using {}",
                self.temperature, d.temperature
            ));
            self.temperature = d.temperature;
        }
        if self.max_tokens == 0 {
            warnings.push(format!(
                "llm.max_tokens must be at least 1; using {}",
                d.max_tokens
            ));
            self.max_tokens = d.max_tokens;
        }
        if self.timeout_secs == 0 {
            warnings.push(format!(
                "llm.timeout_secs must be at least 1; using {}",
                d.timeout_secs
            ));
            self.timeout_secs = d.timeout_secs;
        }
        if self.api_key_in_file {
            warnings.push(
                "llm.api_key in config.toml is ignored: keys are never read from the config file. \
                 Put the key in an environment variable and set llm.api_key_env to its name."
                    .to_string(),
            );
        }
        warnings
    }
}

/// `[mcp]` section of `config.toml`: the safety switches of `sage mcp` (docs/mcp.md).
///
/// Reading memory (`search`, `recall`, `sources`, `status`) and `remember` are always
/// available to MCP clients. Reading files from disk and deleting memories are not, because a
/// client's model can be steered by text it reads (prompt injection): it must not be able to
/// pull `~/.ssh` into memory and read it back, or wipe what the user taught SAGE.
///
/// ```toml
/// [mcp]
/// learn_roots = ["~/notes", "/srv/team-docs"]  # directories the `learn` tool may read
/// allow_forget = false                         # let the `forget` tool delete sources
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    /// Directories (absolute or `~/...`) whose files the `learn` tool may read, subdirectories
    /// included. Paths are compared after resolving symlinks; hidden entries below a root are
    /// refused. Empty (the default): the `learn` tool is disabled.
    pub learn_roots: Vec<String>,
    /// Whether the `forget` tool may delete learned sources. Default `false`.
    pub allow_forget: bool,
}

/// `[memory]` section of `config.toml`.
///
/// ```toml
/// [memory]
/// corrections = false   # the default is true: newer information that corrects older memories ranks above them
/// ```
///
/// `corrections` (default `true` since amendment A8 passed its sealed test,
/// `eval/research2/results/corrections-v4-sealed.md`): when something learned corrects an older
/// memory ("the console moved to port 7643"), search ranks the newer passage directly above the
/// older one and marks the older one as updated, without hiding or deleting it, when the question
/// asks about the statement that changed. `learn`, `remember` and `forget` keep the concept index
/// and the supersession records up to date (`cube.index.bin`). With `false`, `learn`, `remember`
/// and `forget` do none of that work, search is v0.7's plain retrieval, and the files are left as
/// they are; `sage dream` still runs the store-wide check and reports what it finds as candidates,
/// which search uses only once this is `true`. See the README, "Corrections".
///
/// Two research selectors (amendments A6 and A8, `docs/research/memory-cube-design.md` §21–§22;
/// not in `config.example.toml`: the default, detector v4 with the query-aware application, is
/// what passed; the others are kept for the evaluation's reference arms):
///
/// ```toml
/// [memory]
/// corrections = true
/// corrections_detector = "v2"            # "v4" (the default: CORR8), "v3" (CORR6) or "v2" (CORR5, v0.8's opt-in detector)
/// corrections_application = "static"     # detectors v3 and v4 only: "query-aware" (the default) or "static"
/// ```
///
/// `corrections_detector = "v3"` runs detector v3 when learning and dreaming (records with
/// slots, ordered by the write sequence; format-3 cube files) and, by default, applies a record
/// to a search only when the query asks about the statement it corrects. `"v4"` is the same with
/// detector v4's pair tests (§22). `corrections_application = "static"` applies every record
/// instead (the diagnostic arm CORR6s). With detector v2 the application is v0.8's (every
/// record), and `corrections_application = "query-aware"` is reported as a warning and ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    pub corrections: bool,
    pub corrections_detector: CorrectionsDetector,
    pub corrections_application: Option<CorrectionsApplication>,
}

impl Default for MemoryConfig {
    /// Corrections on, with detector v4 and the query-aware application (amendment A8, §22.7
    /// rule 5).
    fn default() -> Self {
        MemoryConfig { corrections: true, corrections_detector: CorrectionsDetector::default(), corrections_application: None }
    }
}

/// `[memory] corrections_detector`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CorrectionsDetector {
    /// CORR5 (amendment A5's detector v2), v0.8's opt-in detector.
    V2,
    /// CORR6 (amendment A6's detector v3).
    V3,
    /// CORR8 (amendment A8's detector v4), the default.
    #[default]
    V4,
}

/// `[memory] corrections_application` (detectors v3 and v4 only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CorrectionsApplication {
    /// A record acts only on a query that asks about the statement it corrects (§21.5).
    QueryAware,
    /// Every `Confirmed` record acts (CORR6s, diagnostic).
    Static,
}

impl MemoryConfig {
    /// A warning for a setting that has no effect: `corrections_application = "query-aware"`
    /// with detector v2.
    pub fn warnings(&self) -> Vec<String> {
        if self.corrections_detector == CorrectionsDetector::V2 && self.corrections_application == Some(CorrectionsApplication::QueryAware) {
            vec!["[memory] corrections_application = \"query-aware\" needs corrections_detector = \"v3\" or \"v4\"; detector v2 applies every record (ignored)".into()]
        } else {
            vec![]
        }
    }
}

#[cfg(test)]
mod memory_config_tests {
    use super::*;

    #[test]
    fn corrections_default_on_and_can_be_turned_off() {
        assert!(SageConfig::default().memory.corrections, "on by default (A8)");
        let cfg: SageConfig = toml::from_str("[llm]\nprovider = \"none\"\n").unwrap();
        assert!(cfg.memory.corrections, "a file without [memory] keeps corrections on");
        assert_eq!(cfg.memory.corrections_detector, CorrectionsDetector::V4);
        let cfg: SageConfig = toml::from_str("[memory]\n").unwrap();
        assert!(cfg.memory.corrections, "an empty [memory] keeps corrections on");
        let cfg: SageConfig = toml::from_str("[memory]\ncorrections = true\n").unwrap();
        assert!(cfg.memory.corrections);
        let cfg: SageConfig = toml::from_str("[memory]\ncorrections = false\n").unwrap();
        assert!(!cfg.memory.corrections);
        assert!(toml::from_str::<SageConfig>("[memory]\ncorrections = \"yes\"\n").is_err());
        // The research selectors: detector v4 (CORR8) unless another is named.
        assert_eq!(SageConfig::default().memory.corrections_detector, CorrectionsDetector::V4);
        let (cfg, warnings) = parse_config_text("config.toml", Some(include_str!("../eval/research/corrections-on.toml")));
        assert!(warnings.is_empty() && cfg.memory.corrections && cfg.memory.corrections_detector == CorrectionsDetector::V2, "CORR5's file");
        let (cfg, _) = parse_config_text("config.toml", Some(include_str!("../eval/research/corrections-off.toml")));
        assert!(!cfg.memory.corrections, "A0's file");
        let cfg: SageConfig = toml::from_str("[memory]\ncorrections = true\ncorrections_detector = \"v3\"\n").unwrap();
        assert_eq!((cfg.memory.corrections_detector, cfg.memory.corrections_application), (CorrectionsDetector::V3, None));
        let cfg: SageConfig =
            toml::from_str("[memory]\ncorrections = true\ncorrections_detector = \"v3\"\ncorrections_application = \"static\"\n").unwrap();
        assert_eq!(cfg.memory.corrections_application, Some(CorrectionsApplication::Static));
        let cfg: SageConfig = toml::from_str("[memory]\ncorrections = true\ncorrections_detector = \"v4\"\n").unwrap();
        assert_eq!((cfg.memory.corrections_detector, cfg.memory.corrections_application), (CorrectionsDetector::V4, None));
        assert!(toml::from_str::<SageConfig>("[memory]\ncorrections_detector = \"v5\"\n").is_err());
        let (_, warnings) =
            parse_config_text("config.toml", Some("[memory]\ncorrections_detector = \"v2\"\ncorrections_application = \"query-aware\"\n"));
        assert!(warnings.iter().any(|w| w.contains("needs corrections_detector")), "{warnings:?}");
        let (_, warnings) = parse_config_text("config.toml", Some("[memory]\ncorrections_application = \"query-aware\"\n"));
        assert!(warnings.is_empty(), "query-aware is detector v4's default: {warnings:?}");
        let (_, warnings) = parse_config_text("config.toml", Some(include_str!("../eval/research2/corrections-v3.toml")));
        assert!(warnings.is_empty(), "{warnings:?}");
        let (cfg, warnings) = parse_config_text("config.toml", Some(include_str!("../eval/research2/corrections-v4.toml")));
        assert!(warnings.is_empty() && cfg.memory.corrections_detector == CorrectionsDetector::V4, "{warnings:?}");
        let (cfg, warnings) = parse_config_text("config.toml", Some(include_str!("../eval/research2/corrections-v3-static.toml")));
        assert!(warnings.is_empty() && cfg.memory.corrections_application == Some(CorrectionsApplication::Static), "{warnings:?}");
        let (_, warnings) = parse_config_text("config.toml", Some("[memory]\ncorections = true\n"));
        assert!(warnings.iter().any(|w| w.contains("corections") && w.contains("[memory]")), "{warnings:?}");
    }
}

#[cfg(test)]
mod search_config_tests {
    use super::*;

    #[test]
    fn search_section_defaults_and_parses() {
        assert_eq!(SageConfig::default().search, SearchConfig { rerank_candidates: 5, rerank_max_tokens: 512, rerank_batch: false });
        let (cfg, w) = parse_config_text("c", Some("[search]\nrerank_candidates = 5\nrerank_max_tokens = 256\nrerank_batch = true\n"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(cfg.search, SearchConfig { rerank_candidates: 5, rerank_max_tokens: 256, rerank_batch: true });
        let (cfg, w) = parse_config_text("c", Some("[search]\nrerank_max_tokens = 4096\nrerank_batc = true\n"));
        assert_eq!(cfg.search.rerank_max_tokens, 512);
        assert!(w.iter().any(|w| w.contains("outside 16-512")) && w.iter().any(|w| w.contains("rerank_batc")), "{w:?}");
    }
}

#[cfg(test)]
mod mcp_config_tests {
    use super::*;

    #[test]
    fn mcp_section_defaults_to_locked_down() {
        let cfg: SageConfig = toml::from_str("[llm]\nprovider = \"none\"\n").unwrap();
        assert_eq!(
            cfg.mcp,
            McpConfig {
                learn_roots: Vec::new(),
                allow_forget: false
            }
        );
        let cfg: SageConfig = toml::from_str("[mcp]\n").unwrap();
        assert!(cfg.mcp.learn_roots.is_empty() && !cfg.mcp.allow_forget);
    }

    #[test]
    fn parses_mcp_section() {
        let cfg: SageConfig = toml::from_str(
            "[mcp]\nlearn_roots = [\"~/notes\", \"/srv/docs\"]\nallow_forget = true\n",
        )
        .unwrap();
        assert_eq!(cfg.mcp.learn_roots, ["~/notes", "/srv/docs"]);
        assert!(cfg.mcp.allow_forget);
        // A wrong type is a parse error, which load_config_from reports.
        assert!(toml::from_str::<SageConfig>("[mcp]\nlearn_roots = \"~/notes\"\n").is_err());
    }
}

/// Load config from ~/.sage/config.toml, falling back to defaults.
pub fn load_config() -> SageConfig {
    load_config_from(&crate::paths::config_path().to_string_lossy())
}

/// Load config from a specific path. Problems are warnings on stderr: a file that doesn't
/// parse is ignored as a whole (said plainly, without echoing the offending line, which may
/// hold a key), and keys SAGE doesn't know in `[llm]` and `[mcp]` are named.
pub fn load_config_from(path: &str) -> SageConfig {
    let (cfg, warnings) = parse_config_text(path, std::fs::read_to_string(path).ok().as_deref());
    for w in warnings {
        eprintln!("Warning: {w}");
    }
    cfg
}

/// [`load_config_from`] without the printing: the config and its warnings.
pub fn parse_config_text(path: &str, contents: Option<&str>) -> (SageConfig, Vec<String>) {
    let Some(contents) = contents else { return (SageConfig::default(), Vec::new()) };
    let mut warnings = Vec::new();
    match toml::from_str::<SageConfig>(contents) {
        Ok(mut cfg) => {
            if let Err(e) = cfg.grid.validate() {
                warnings.push(format!("{e}, using default grid size 256"));
                cfg.grid.size = 256;
            }
            warnings.extend(cfg.llm.sanitize());
            warnings.extend(cfg.memory.warnings());
            warnings.extend(cfg.search.sanitize());
            warnings.extend(unknown_keys(contents));
            (cfg, warnings)
        }
        Err(e) => {
            let at = e
                .span()
                .map(|sp| {
                    let before = &contents[..sp.start.min(contents.len())];
                    let line = before.matches('\n').count() + 1;
                    let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
                    format!(" at line {line}, column {col}")
                })
                .unwrap_or_default();
            warnings.push(format!(
                "{path} has an error{at}: {}. SAGE is ignoring the whole file and using defaults until it is fixed.",
                e.message().trim_end_matches('.')
            ));
            (SageConfig::default(), warnings)
        }
    }
}

/// Keys of `[llm]`, `[mcp]` and `[memory]` that SAGE doesn't know (typos like `modle`), as
/// warnings.
fn unknown_keys(contents: &str) -> Vec<String> {
    const LLM: &[&str] = &[
        "provider", "base_url", "model", "api_key_env", "temperature", "max_tokens", "timeout_secs",
        "allow_insecure_http", "api_key",
    ];
    const MCP: &[&str] = &["learn_roots", "allow_forget"];
    const MEMORY: &[&str] = &["corrections", "corrections_detector", "corrections_application"];
    const WATCH: &[&str] = &["settle"];
    const SEARCH: &[&str] = &["rerank_candidates", "rerank_max_tokens", "rerank_batch"];
    let Ok(table) = contents.parse::<toml::Table>() else { return Vec::new() };
    let mut out = Vec::new();
    for (section, known) in [("llm", LLM), ("mcp", MCP), ("memory", MEMORY), ("watch", WATCH), ("search", SEARCH)] {
        if let Some(t) = table.get(section).and_then(|v| v.as_table()) {
            for k in t.keys().filter(|k| !known.contains(&k.as_str())) {
                out.push(format!("unknown key '{k}' in [{section}] is ignored (known: {})", known.join(", ")));
            }
        }
    }
    out
}

/// True for `localhost` (and `*.localhost`), 127.0.0.0/8, `::1`, and the unspecified
/// addresses (`0.0.0.0`, `::`), which connect to this machine.
pub fn is_local_host(host: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    let bare = h.trim_start_matches('[').trim_end_matches(']');
    if let Ok(v4) = bare.parse::<Ipv4Addr>() {
        return v4.is_loopback() || v4.is_unspecified();
    }
    if let Ok(v6) = bare.parse::<Ipv6Addr>() {
        return v6.is_loopback() || v6.is_unspecified() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback());
    }
    false
}

/// [`is_local_host`], or a private-network address or name: RFC 1918, link-local, CGNAT
/// (100.64.0.0/10), IPv6 unique-local and link-local, `*.local`/`*.lan`/`*.internal`, and
/// single-label names (`gpu-box`), which only resolve on a LAN.
pub fn is_private_host(host: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    if is_local_host(host) {
        return true;
    }
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = h.trim_start_matches('[').trim_end_matches(']');
    if let Ok(v4) = bare.parse::<Ipv4Addr>() {
        let o = v4.octets();
        return v4.is_private() || v4.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]));
    }
    if let Ok(v6) = bare.parse::<Ipv6Addr>() {
        let seg = v6.segments()[0];
        return (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80;
    }
    !h.is_empty() && (!h.contains('.') || [".local", ".lan", ".internal", ".home.arpa"].iter().any(|s| h.ends_with(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let cfg = SageConfig::default();
        assert_eq!(cfg.grid.size, 256);
        assert!(cfg.grid.validate().is_ok());
    }

    #[test]
    fn test_grid_validation() {
        let mut g = GridConfig { size: 64 };
        assert!(g.validate().is_ok());
        g.size = 1024;
        assert!(g.validate().is_ok());
        g.size = 100; // not power of 2
        assert!(g.validate().is_err());
        g.size = 32; // too small
        assert!(g.validate().is_err());
        g.size = 2048; // too large
        assert!(g.validate().is_err());
    }

    #[test]
    fn test_parse_config_with_grid() {
        let toml_str = r#"
[grid]
size = 512
"#;
        let cfg: SageConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.grid.size, 512);
        assert!(cfg.grid.validate().is_ok());
    }

    #[test]
    fn missing_llm_section_means_auto_with_defaults() {
        let cfg: SageConfig = toml::from_str("[grid]\nsize = 128\n").unwrap();
        assert_eq!(cfg.llm.provider, LlmProvider::Auto);
        assert_eq!(cfg.llm.base_url(), None);
        assert_eq!(cfg.llm.model(), None);
        assert_eq!(cfg.llm.api_key_env(), None);
        assert_eq!(cfg.llm.temperature, 0.2);
        assert_eq!(cfg.llm.max_tokens, 400);
        assert_eq!(cfg.llm.timeout_secs, 120);
        assert_eq!(cfg.grid.size, 128, "existing sections still parse");
        assert_eq!(cfg.chat.model, "qwen2.5:14b", "existing defaults unchanged");
    }

    #[test]
    fn parses_openai_compatible_llm_section() {
        let toml_str = r#"
[chat]
ollama_url = "http://box:11434"

[llm]
provider = "openai-compatible"
base_url = "localhost:1234/v1/"
model = " qwen2.5-7b-instruct "
api_key_env = "MY_LLM_KEY"
temperature = 0.0
max_tokens = 256
timeout_secs = 30
"#;
        let cfg: SageConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.llm.provider, LlmProvider::OpenAiCompatible);
        assert_eq!(
            cfg.llm.base_url().as_deref(),
            Some("http://localhost:1234/v1")
        );
        assert_eq!(cfg.llm.model(), Some("qwen2.5-7b-instruct"));
        assert_eq!(cfg.llm.api_key_env(), Some("MY_LLM_KEY"));
        assert_eq!(cfg.llm.temperature, 0.0);
        assert_eq!(cfg.llm.max_tokens, 256);
        assert_eq!(cfg.llm.timeout_secs, 30);
        assert_eq!(cfg.chat.ollama_url, "http://box:11434");
    }

    #[test]
    fn provider_spellings() {
        for (s, p) in [
            ("auto", LlmProvider::Auto),
            ("None", LlmProvider::None),
            ("OLLAMA", LlmProvider::Ollama),
            ("openai_compatible", LlmProvider::OpenAiCompatible),
            ("openai", LlmProvider::OpenAiCompatible),
        ] {
            assert_eq!(s.parse::<LlmProvider>().unwrap(), p, "{s}");
        }
        let err = "gpt".parse::<LlmProvider>().unwrap_err();
        assert!(err.contains("openai-compatible"), "{err}");
        // A bad provider is a parse error, which load_config_from reports.
        assert!(toml::from_str::<SageConfig>("[llm]\nprovider = \"gpt\"\n").is_err());
    }

    #[test]
    fn api_key_in_file_is_flagged_not_kept() {
        let mut cfg: SageConfig =
            toml::from_str("[llm]\nprovider = \"ollama\"\napi_key = \"sk-secret\"\n").unwrap();
        assert!(cfg.llm.api_key_in_file);
        assert!(!format!("{:?}", cfg.llm).contains("sk-secret"));
        let warnings = cfg.llm.sanitize();
        assert!(
            warnings.iter().any(|w| w.contains("api_key_env")),
            "{warnings:?}"
        );
    }

    #[test]
    fn sanitize_fixes_out_of_range_numbers() {
        let mut llm = LlmConfig {
            temperature: 7.0,
            max_tokens: 0,
            timeout_secs: 0,
            ..LlmConfig::default()
        };
        assert_eq!(llm.sanitize().len(), 3);
        assert_eq!(llm, LlmConfig::default());
    }

    #[test]
    fn a_base_url_without_scheme_gets_https_for_hosted_apis_and_http_for_local_ones() {
        let url = |provider: LlmProvider, base: &str| LlmConfig { provider, base_url: Some(base.into()), ..LlmConfig::default() }.base_url().unwrap();
        assert_eq!(url(LlmProvider::OpenAiCompatible, "api.together.xyz/v1"), "https://api.together.xyz/v1");
        assert_eq!(url(LlmProvider::OpenAiCompatible, "localhost:1234/v1"), "http://localhost:1234/v1");
        assert_eq!(url(LlmProvider::OpenAiCompatible, "192.168.1.50:18933/v1"), "http://192.168.1.50:18933/v1");
        assert_eq!(url(LlmProvider::OpenAiCompatible, "gpu-box:8000"), "http://gpu-box:8000");
        assert_eq!(url(LlmProvider::OpenAiCompatible, "http://api.example.com/v1"), "http://api.example.com/v1", "an explicit scheme is kept");
        assert_eq!(url(LlmProvider::Ollama, "ollama.example.com:11434"), "http://ollama.example.com:11434", "Ollama speaks http");
        for h in ["10.1.2.3", "172.16.0.9", "100.64.1.1", "169.254.3.4", "[fd00::1]", "nas.local", "homelab"] {
            assert!(is_private_host(h), "{h}");
        }
        for h in ["8.8.8.8", "api.openai.com", "[2001:db8::1]", "100.128.0.1"] {
            assert!(!is_private_host(h), "{h}");
        }
    }

    #[test]
    fn a_broken_config_is_reported_without_echoing_its_lines_and_unknown_keys_are_named() {
        let (cfg, w) = parse_config_text("config.toml", Some("[llm]\nprovider = \"none\"\napi_key = sk-proj-REALKEY123456\n"));
        assert_eq!(cfg.llm.provider, LlmProvider::Auto, "ignored as a whole");
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("line 3") && w[0].contains("ignoring the whole file"), "{w:?}");
        assert!(!w[0].contains("REALKEY"), "{w:?}");
        let (cfg, w) = parse_config_text("config.toml", Some("[llm]\nprovider = \"ollama\"\nmodle = \"qwen3.5:4b\"\n"));
        assert_eq!(cfg.llm.provider, LlmProvider::Ollama);
        assert!(w.iter().any(|x| x.contains("unknown key 'modle' in [llm]")), "{w:?}");
        let (_, w) = parse_config_text("config.toml", Some("[llm]\nprovider = \"olama\"\n"));
        assert!(w[0].contains("olama") && w[0].contains("ignoring the whole file"), "{w:?}");
    }

    #[test]
    fn the_example_config_parses_without_warnings() {
        let (_, w) = parse_config_text("config.example.toml", Some(include_str!("../config.example.toml")));
        assert!(w.is_empty(), "{w:?}");
        // Every key the commented-out [llm], [mcp] and [memory] examples mention is one SAGE reads.
        let text = include_str!("../config.example.toml");
        let mut section = "";
        let mut memory_keys = 0;
        for line in text.lines() {
            let l = line.trim_start_matches(['#', ' ']);
            if ["[llm]", "[mcp]", "[memory]", "[chat]"].iter().any(|s| l.starts_with(s)) {
                section = &l[1..l.find(']').unwrap()];
                continue;
            }
            let Some((key, _)) = l.split_once(" = ") else { continue };
            if !key.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                continue;
            }
            let known: &[&str] = match section {
                "llm" => &["provider", "base_url", "model", "api_key_env", "temperature", "max_tokens", "timeout_secs", "allow_insecure_http"],
                "mcp" => &["learn_roots", "allow_forget"],
                "memory" => &["corrections"],
                _ => continue,
            };
            assert!(known.contains(&key), "[{section}] {key} in config.example.toml isn't a setting");
            memory_keys += usize::from(section == "memory");
        }
        assert_eq!(memory_keys, 1, "config.example.toml documents [memory] corrections");
    }

    #[test]
    fn load_config_from_reads_llm_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[llm]\nprovider = \"none\"\n").unwrap();
        let cfg = load_config_from(&path.to_string_lossy());
        assert_eq!(cfg.llm.provider, LlmProvider::None);
        let missing = load_config_from(&dir.path().join("absent.toml").to_string_lossy());
        assert_eq!(missing.llm.provider, LlmProvider::Auto);
    }
}
