//! Choosing the LLM (if any) from `[llm]`, and telling the user when passages leave the
//! machine.
//!
//! Rules (docs/v0.7-learning-design.md, "LLM-agnostic by design"):
//! - Never downloads or pulls a model. Ollama is only asked what it already has.
//! - Never selects the embedded SmolLM2 or any NCA generator.
//! - `auto` uses a local Ollama only if it is reachable and has a chat model; otherwise no
//!   LLM (extractive answers).

use std::time::Duration;

use crate::config::{is_local_host, is_private_host, LlmConfig, LlmProvider};
use crate::inference::ollama::{
    default_ollama_url, is_cloud_model_name, normalize_ollama_url, OllamaEngine, OllamaModel,
};
use crate::inference::openai_compat::{display_url, OpenAiCompatEngine};
use crate::inference::InferenceEngine;

use super::AnswerError;

/// Ollama models SAGE picks when `[llm] model` is unset, in order: instruction-following
/// chat models that run on a laptop and follow the cite-or-say-you-don't-know rules.
pub const OLLAMA_PREFERRED_MODELS: &[&str] = &[
    "qwen2.5:7b",
    "qwen3.5:4b",
    "qwen3:4b",
    "llama3.2:3b",
    "qwen3:8b",
    "llama3.1:8b",
    "gemma3:4b",
    "gemma4:e4b",
    "gemma3n:e4b",
    "mistral:7b",
    "phi4-mini",
    "qwen2.5:14b",
    "qwen3:14b",
    "gemma3:12b",
    "qwen2.5:3b",
];

/// Model families tried (in order, any tag) when none of [`OLLAMA_PREFERRED_MODELS`] is
/// installed. Within a family the tag closest to a 7–8B Q4 model (~5 GB) wins.
pub const OLLAMA_PREFERRED_FAMILIES: &[&str] = &[
    "qwen2.5",
    "qwen3.5",
    "qwen3",
    "llama3.2",
    "llama3.1",
    "llama3.3",
    "llama3",
    "gemma4",
    "gemma3",
    "gemma3n",
    "gemma2",
    "mistral",
    "mistral-nemo",
    "mistral-small",
    "phi4-mini",
    "phi4",
    "phi3.5",
    "phi3",
    "granite3.3",
    "olmo2",
];

/// Size SAGE aims for when several tags of one family are installed.
const TARGET_MODEL_BYTES: i64 = 5_000_000_000;

/// Longest wait for Ollama's model list during selection.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

fn same_model(wanted: &str, installed: &str) -> bool {
    wanted.eq_ignore_ascii_case(installed)
        || (!wanted.contains(':') && installed.eq_ignore_ascii_case(&format!("{wanted}:latest")))
}

fn family(name: &str) -> &str {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.split(':').next().unwrap_or(base)
}

/// Whether a model is one SAGE may pick on its own: local and not embedding-only.
fn auto_selectable(m: &OllamaModel) -> bool {
    !m.remote && !m.is_embedding()
}

/// The `think` flag for a model with these capabilities: thinking models are asked to
/// answer directly (their hidden reasoning would eat the answer's token budget).
fn think_flag(caps: Option<&[String]>) -> Option<bool> {
    caps.and_then(|c| c.iter().any(|x| x == "thinking").then_some(false))
}

fn can_complete(caps: Option<&[String]>) -> bool {
    caps.is_none_or(|c| c.iter().any(|x| x == "completion"))
}

/// Pick an installed chat model: [`OLLAMA_PREFERRED_MODELS`] first, then
/// [`OLLAMA_PREFERRED_FAMILIES`]. Embedding models, cloud models and models whose
/// capabilities (when reported) exclude text completion are skipped. Returns the name and
/// its `think` flag.
pub(crate) fn choose_ollama_model(
    models: &[OllamaModel],
    capabilities: impl Fn(&str) -> Option<Vec<String>>,
) -> Option<(String, Option<bool>)> {
    let usable: Vec<&OllamaModel> = models.iter().filter(|m| auto_selectable(m)).collect();
    let mut order: Vec<&OllamaModel> = Vec::new();
    for want in OLLAMA_PREFERRED_MODELS {
        order.extend(usable.iter().filter(|m| same_model(want, &m.name)));
    }
    for fam in OLLAMA_PREFERRED_FAMILIES {
        let mut in_family: Vec<&OllamaModel> = usable
            .iter()
            .copied()
            .filter(|m| family(&m.name).eq_ignore_ascii_case(fam))
            .collect();
        in_family.sort_by_key(|m| ((m.size as i64) - TARGET_MODEL_BYTES).abs());
        order.extend(in_family);
    }
    let mut tried = std::collections::HashSet::new();
    for m in order {
        if !tried.insert(m.name.as_str()) {
            continue;
        }
        let caps = capabilities(&m.name);
        if can_complete(caps.as_deref()) {
            return Some((m.name.clone(), think_flag(caps.as_deref())));
        }
    }
    None
}

fn model_list(models: &[OllamaModel]) -> String {
    if models.is_empty() {
        "none".to_string()
    } else {
        models
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The Ollama URL for `cfg`: `base_url`, else `$OLLAMA_HOST` (provider `ollama`) or, for
/// `auto`, `$OLLAMA_HOST` only when it is this machine (auto never sends passages elsewhere
/// unless configured to), else localhost.
fn ollama_url(cfg: &LlmConfig) -> String {
    ollama_url_given(cfg, default_ollama_url())
}

/// [`ollama_url`] with `env` as what `$OLLAMA_HOST` (or the default) gives.
fn ollama_url_given(cfg: &LlmConfig, env: String) -> String {
    if let Some(u) = cfg.base_url() {
        return normalize_ollama_url(&u);
    }
    if cfg.provider == LlmProvider::Auto && !url_host(&env).is_some_and(|h| is_local_host(&h)) {
        return crate::inference::ollama::DEFAULT_OLLAMA_URL.to_string();
    }
    env
}

/// `$OLLAMA_HOST` when it points at another machine (which `auto` doesn't follow).
pub fn ignored_ollama_host(cfg: &LlmConfig) -> Option<String> {
    if cfg.provider != LlmProvider::Auto || cfg.base_url().is_some() {
        return None;
    }
    let env = default_ollama_url();
    let host = url_host(&env)?;
    (!is_local_host(&host)).then(|| display_url(&env))
}

fn url_host(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string))
}

fn ollama_engine(cfg: &LlmConfig) -> Result<Box<dyn InferenceEngine>, AnswerError> {
    ollama_engine_concrete(cfg).map(|e| Box::new(e) as Box<dyn InferenceEngine>)
}

/// The Ollama engine `[llm]` names (provider `ollama` or `auto`), as [`select_engine`] makes it:
/// the model must be installed (or one is picked), with `[llm]`'s temperature, seed and timeout
/// and the model's `think` flag.
pub(crate) fn ollama_engine_concrete(cfg: &LlmConfig) -> Result<OllamaEngine, AnswerError> {
    let url = ollama_url(cfg);
    let shown = display_url(&url);
    let probe = OllamaEngine::new(None, Some(url.clone())).with_timeout(PROBE_TIMEOUT);
    let models = probe
        .list_models()
        // The error already names the URL.
        .map_err(|e| AnswerError::Unavailable(format!("Ollama is not reachable: {e}")))?;
    let caps = |name: &str| probe.capabilities(name).ok().flatten();

    let mut remote_host = None;
    let (model, think) = match cfg.model() {
        Some(wanted) => {
            let found = models.iter().find(|m| same_model(wanted, &m.name)).ok_or_else(|| {
                AnswerError::Unavailable(format!(
                    "Ollama model '{wanted}' is not installed at {shown} (installed: {}). \
                     Install it with `ollama pull {wanted}`, or change [llm] model.",
                    model_list(&models)
                ))
            })?;
            // A cloud model under any name (an `ollama cp` alias, a Modelfile FROM x:cloud):
            // Ollama says so in /api/tags.
            if found.remote {
                remote_host = Some(found.remote_host.clone().unwrap_or_else(|| "ollama.com".into()));
            }
            let c = caps(&found.name);
            if !can_complete(c.as_deref()) {
                return Err(AnswerError::Unavailable(format!(
                    "Ollama model '{}' can't generate text (capabilities: {})",
                    found.name,
                    c.unwrap_or_default().join(", ")
                )));
            }
            (found.name.clone(), think_flag(c.as_deref()))
        }
        None => choose_ollama_model(&models, caps).ok_or_else(|| {
            AnswerError::Unavailable(format!(
                "no local chat model found in Ollama at {shown} (installed: {}). \
                 Set [llm] model = \"<name>\" in config.toml, or install one, e.g. `ollama pull qwen2.5:7b`.",
                model_list(&models)
            ))
        })?,
    };

    Ok(OllamaEngine::new(Some(model), Some(url))
        .with_temperature(cfg.temperature)
        .with_seed(cfg.seed)
        .with_timeout(Duration::from_secs(cfg.timeout_secs))
        .with_think(think)
        .with_remote_host(remote_host))
}

fn openai_engine(cfg: &LlmConfig) -> Result<Box<dyn InferenceEngine>, AnswerError> {
    let base = cfg.base_url().ok_or_else(|| {
        AnswerError::Config(
            "[llm] provider = \"openai-compatible\" needs base_url (e.g. \"http://localhost:1234/v1\")".into(),
        )
    })?;
    let Ok(parsed) = reqwest::Url::parse(&base) else {
        return Err(AnswerError::Config(format!(
            "[llm] base_url '{}' is not a valid URL",
            display_url(&base)
        )));
    };
    let model = cfg.model().ok_or_else(|| {
        AnswerError::Config(
            "[llm] provider = \"openai-compatible\" needs model (the server's model name)".into(),
        )
    })?;
    let key = match cfg.api_key_env() {
        None => None,
        Some(var) if !is_env_var_name(var) => {
            // Don't repeat it: it is probably the key itself.
            return Err(AnswerError::Config(
                "[llm] api_key_env must be the NAME of an environment variable (letters, digits and _), \
                 and this one isn't (it looks like a key itself). Put the key in an environment \
                 variable and write that variable's name here."
                    .into(),
            ));
        }
        Some(var) => match std::env::var(var) {
            Ok(k) if !k.trim().is_empty() => Some(k),
            _ => {
                return Err(AnswerError::Config(format!(
                    "[llm] api_key_env = \"{var}\", but the environment variable {var} is not set"
                )))
            }
        },
    };
    let host = parsed.host_str().unwrap_or_default().to_string();
    if parsed.scheme() == "http" && key.is_some() && !is_private_host(&host) && !cfg.allow_insecure_http {
        return Err(AnswerError::Config(format!(
            "[llm] base_url uses plain http to {host}: the API key and your passages would cross the network \
             unencrypted. Use https://, or set allow_insecure_http = true in [llm] if you really mean it."
        )));
    }
    Ok(Box::new(
        OpenAiCompatEngine::new(&base, model)
            .with_api_key(key)
            .with_temperature(cfg.temperature)
            .with_timeout(Duration::from_secs(cfg.timeout_secs)),
    ))
}

/// The LLM `ask`/`chat` should use, following `[llm]`:
/// - `none`: `Ok(None)`.
/// - `ollama`: the configured model (it must be installed), or the first installed chat
///   model from [`OLLAMA_PREFERRED_MODELS`] / [`OLLAMA_PREFERRED_FAMILIES`]. Embedding
///   models and `:cloud` models are only used when named explicitly. Unreachable server or
///   no usable model: `Err`.
/// - `openai-compatible`: `base_url` and `model` are required; the key comes from the
///   environment variable named by `api_key_env`, if set. Not contacted until first use.
/// - `auto`: like `ollama`, but any failure means `Ok(None)` (extractive answers).
///
/// Never downloads anything and never selects the embedded SmolLM2 or an NCA generator.
pub fn select_engine(cfg: &LlmConfig) -> Result<Option<Box<dyn InferenceEngine>>, AnswerError> {
    match cfg.provider {
        LlmProvider::None => Ok(None),
        LlmProvider::Ollama => ollama_engine(cfg).map(Some),
        LlmProvider::OpenAiCompatible => openai_engine(cfg).map(Some),
        LlmProvider::Auto => Ok(ollama_engine(cfg).ok()),
    }
}

fn is_env_var_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn notice(host: &str) -> String {
    format!("Note: passages from your knowledge are sent to {host} to generate answers.")
}

/// [`remote_notice`] for the engine [`select_engine`] actually chose: also when Ollama serves
/// the named model from elsewhere (a cloud model whose name has no `cloud` tag).
pub fn remote_notice_for(cfg: &LlmConfig, engine: &dyn InferenceEngine) -> Option<String> {
    engine.remote_host().map(|h| notice(&h)).or_else(|| remote_notice(cfg))
}

/// The one-line notice `ask`/`chat` print when retrieved passages leave this machine:
/// the LLM's base URL isn't localhost / 127.0.0.0/8 / ::1, or (Ollama) the configured
/// model is an Ollama cloud model. `None` when everything stays local or no LLM is
/// configured. Print it only when [`select_engine`] actually returned an engine.
pub fn remote_notice(cfg: &LlmConfig) -> Option<String> {
    let url = match cfg.provider {
        LlmProvider::None => return None,
        LlmProvider::OpenAiCompatible => cfg.base_url()?,
        LlmProvider::Ollama | LlmProvider::Auto => ollama_url(cfg),
    };
    let parsed = reqwest::Url::parse(&url).ok();
    let Some(host) = parsed.as_ref().and_then(|u| u.host_str().map(str::to_string)) else {
        // Unparseable URL: can't prove it's local.
        return Some(notice(&display_url(&url)));
    };
    if !is_local_host(&host) {
        if parsed.is_some_and(|u| u.scheme() == "http") && !is_private_host(&host) {
            return Some(format!(
                "Note: passages from your knowledge are sent to {host} to generate answers, unencrypted (plain http)."
            ));
        }
        return Some(notice(&host));
    }
    let ollama = matches!(cfg.provider, LlmProvider::Ollama | LlmProvider::Auto);
    if ollama && cfg.model().is_some_and(is_cloud_model_name) {
        return Some(notice("ollama.com"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, size: u64) -> OllamaModel {
        OllamaModel {
            name: name.into(),
            size,
            remote: is_cloud_model_name(name),
            remote_host: None,
        }
    }

    #[test]
    fn preference_order_beats_install_order() {
        let models = vec![
            m("llama3.2:3b", 2_000_000_000),
            m("qwen2.5:7b", 4_700_000_000),
        ];
        let (name, think) = choose_ollama_model(&models, |_| None).unwrap();
        assert_eq!(name, "qwen2.5:7b");
        assert_eq!(think, None);
    }

    #[test]
    fn embedding_cloud_and_unknown_models_are_not_auto_selected() {
        let models = vec![
            m("nomic-embed-text:latest", 274_000_000),
            m("glm-5.3:cloud", 293),
            m("sage:latest", 8_900_000_000),
            m("fluffy/l3-8b-stheno-v3.2:latest", 4_900_000_000),
        ];
        assert_eq!(choose_ollama_model(&models, |_| None), None);
    }

    #[test]
    fn family_fallback_prefers_mid_sized_tag() {
        let models = vec![
            m("qwen2.5:0.5b", 400_000_000),
            m("qwen2.5:32b", 20_000_000_000),
            m("qwen2.5:7b-instruct-q5_K_M", 5_400_000_000),
        ];
        let (name, _) = choose_ollama_model(&models, |_| None).unwrap();
        assert_eq!(name, "qwen2.5:7b-instruct-q5_K_M");
    }

    #[test]
    fn thinking_models_get_think_false_and_non_chat_models_are_skipped() {
        let models = vec![
            m("qwen2.5:7b", 4_700_000_000),
            m("gemma4:e4b", 9_600_000_000),
        ];
        let caps = |name: &str| -> Option<Vec<String>> {
            Some(match name {
                "qwen2.5:7b" => vec!["embedding".into()], // pretend it can't chat
                _ => vec!["completion".into(), "thinking".into()],
            })
        };
        assert_eq!(
            choose_ollama_model(&models, caps),
            Some(("gemma4:e4b".to_string(), Some(false)))
        );
    }

    #[test]
    fn untagged_names_match_latest() {
        assert!(same_model("phi4-mini", "phi4-mini:latest"));
        assert!(same_model("qwen2.5:7b", "qwen2.5:7b"));
        assert!(!same_model("qwen2.5", "qwen2.5:7b"));
        assert_eq!(family("library/qwen2.5:7b"), "qwen2.5");
    }

    #[test]
    fn auto_never_follows_ollama_host_to_another_machine() {
        let auto = LlmConfig::default();
        let ollama = LlmConfig { provider: LlmProvider::Ollama, ..LlmConfig::default() };
        let remote = normalize_ollama_url("gpu-box:11434");
        let local = normalize_ollama_url("127.0.0.1:11500");
        let default = crate::inference::ollama::DEFAULT_OLLAMA_URL.to_string();
        assert_eq!(ollama_url_given(&auto, remote.clone()), default, "auto stays on this machine");
        assert_eq!(ollama_url_given(&ollama, remote.clone()), remote, "provider = ollama follows it");
        assert_eq!(ollama_url_given(&auto, local.clone()), local, "a local $OLLAMA_HOST is fine for auto");
        let explicit = LlmConfig { base_url: Some("http://gpu-box:11434".into()), ..LlmConfig::default() };
        assert_eq!(ollama_url_given(&explicit, local), "http://gpu-box:11434", "a configured base_url wins");
    }

    #[test]
    fn local_hosts() {
        for h in [
            "localhost",
            "LOCALHOST.",
            "api.localhost",
            "127.0.0.1",
            "127.8.9.10",
            "[::1]",
            "0.0.0.0",
            "[::ffff:127.0.0.1]",
        ] {
            assert!(is_local_host(h), "{h}");
        }
        for h in [
            "example.com",
            "192.168.1.20",
            "10.0.0.5",
            "[2001:db8::1]",
            "localhost.example.com",
        ] {
            assert!(!is_local_host(h), "{h}");
        }
    }
}
