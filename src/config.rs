//! SAGE configuration loading from ~/.sage/config.toml

use serde::{Deserialize, Serialize};

/// Top-level SAGE configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SageConfig {
    pub node: NodeConfig,
    pub chat: ChatConfig,
    pub network: NetworkSettings,
    pub grid: GridConfig,
    /// `[llm]`: which LLM, if any, `ask`/`chat` use to phrase answers. Missing section = auto.
    pub llm: LlmConfig,
    /// `[mcp]`: what `sage mcp` lets AI clients do beyond reading memory.
    pub mcp: McpConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NodeConfig {
    pub name: String,
    pub port: u16,
    pub sync_interval: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ChatConfig {
    pub ollama_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub enable_mdns: bool,
    pub bootstrap_peers: Vec<String>,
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
            node: NodeConfig::default(),
            chat: ChatConfig::default(),
            network: NetworkSettings::default(),
            grid: GridConfig::default(),
            llm: LlmConfig::default(),
            mcp: McpConfig::default(),
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            port: 7433,
            sync_interval: 300,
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
impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            enable_mdns: true,
            bootstrap_peers: Vec::new(),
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
    /// Server URL. Ollama default: `http://localhost:11434` (or `$OLLAMA_HOST`).
    /// Required for `openai-compatible`. A URL without a scheme gets `http://`.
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
    /// Seconds to wait for the server to start answering, and between streamed chunks.
    pub timeout_secs: u64,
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

    /// `base_url`, trimmed, with `http://` added when no scheme is given and trailing `/`
    /// removed. `None` when unset or blank.
    pub fn base_url(&self) -> Option<String> {
        let raw = self.base_url.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let with_scheme = if raw.contains("://") {
            raw.to_string()
        } else {
            format!("http://{raw}")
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

/// Load config from a specific path.
pub fn load_config_from(path: &str) -> SageConfig {
    match std::fs::read_to_string(path) {
        Ok(contents) => match toml::from_str::<SageConfig>(&contents) {
            Ok(mut cfg) => {
                if let Err(e) = cfg.grid.validate() {
                    eprintln!("Warning: {e}, using default grid size 256");
                    cfg.grid.size = 256;
                }
                for w in cfg.llm.sanitize() {
                    eprintln!("Warning: {w}");
                }
                cfg
            }
            Err(e) => {
                eprintln!("Warning: failed to parse config: {e}");
                SageConfig::default()
            }
        },
        Err(_) => SageConfig::default(),
    }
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
