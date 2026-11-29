//! Choosing the LLM (if any) from `[llm]`, and telling the user when passages leave the
//! machine.
//!
//! Rules (docs/v0.7-learning-design.md, "LLM-agnostic by design"):
//! - Never downloads or pulls a model. Ollama is only asked what it already has.
//! - Never selects the embedded SmolLM2 or any NCA generator.
//! - `auto` uses a local Ollama only if it is reachable and has a chat model; otherwise no
//!   LLM (extractive answers).

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use crate::config::{LlmConfig, LlmProvider};
use crate::inference::ollama::{
    default_ollama_url, is_cloud_model_name, normalize_ollama_url, OllamaEngine, OllamaModel,
};
use crate::inference::openai_compat::OpenAiCompatEngine;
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

fn ollama_engine(cfg: &LlmConfig) -> Result<Box<dyn InferenceEngine>, AnswerError> {
    let url = cfg
        .base_url()
        .map(|u| normalize_ollama_url(&u))
        .unwrap_or_else(default_ollama_url);
    let probe = OllamaEngine::new(None, Some(url.clone())).with_timeout(PROBE_TIMEOUT);
    let models = probe
        .list_models()
        .map_err(|e| AnswerError::Unavailable(format!("Ollama is not reachable at {url}: {e}")))?;
    let caps = |name: &str| probe.capabilities(name).ok().flatten();

    let (model, think) = match cfg.model() {
        Some(wanted) => {
            let found = models.iter().find(|m| same_model(wanted, &m.name)).ok_or_else(|| {
                AnswerError::Unavailable(format!(
                    "Ollama model '{wanted}' is not installed at {url} (installed: {}). \
                     Install it with `ollama pull {wanted}`, or change [llm] model.",
                    model_list(&models)
                ))
            })?;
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
                "no local chat model found in Ollama at {url} (installed: {}). \
                 Set [llm] model = \"<name>\" in config.toml, or install one, e.g. `ollama pull qwen2.5:7b`.",
                model_list(&models)
            ))
        })?,
    };

    Ok(Box::new(
        OllamaEngine::new(Some(model), Some(url))
            .with_temperature(cfg.temperature)
            .with_timeout(Duration::from_secs(cfg.timeout_secs))
            .with_think(think),
    ))
}

fn openai_engine(cfg: &LlmConfig) -> Result<Box<dyn InferenceEngine>, AnswerError> {
    let base = cfg.base_url().ok_or_else(|| {
        AnswerError::Config(
            "[llm] provider = \"openai-compatible\" needs base_url (e.g. \"http://localhost:1234/v1\")".into(),
        )
    })?;
    if reqwest::Url::parse(&base).is_err() {
        return Err(AnswerError::Config(format!(
            "[llm] base_url '{base}' is not a valid URL"
        )));
    }
    let model = cfg.model().ok_or_else(|| {
        AnswerError::Config(
            "[llm] provider = \"openai-compatible\" needs model (the server's model name)".into(),
        )
    })?;
    let key = match cfg.api_key_env() {
        None => None,
        Some(var) => match std::env::var(var) {
            Ok(k) if !k.trim().is_empty() => Some(k),
            _ => {
                return Err(AnswerError::Config(format!(
                    "[llm] api_key_env = \"{var}\", but the environment variable {var} is not set"
                )))
            }
        },
    };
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

/// True for `localhost` (and `*.localhost`), 127.0.0.0/8, `::1`, and the unspecified
/// addresses (`0.0.0.0`, `::`), which connect to this machine.
fn is_local_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    let bare = h.trim_start_matches('[').trim_end_matches(']');
    if let Ok(v4) = bare.parse::<Ipv4Addr>() {
        return v4.is_loopback() || v4.is_unspecified();
    }
    if let Ok(v6) = bare.parse::<Ipv6Addr>() {
        return v6.is_loopback()
            || v6.is_unspecified()
            || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback());
    }
    false
}

fn notice(host: &str) -> String {
    format!("Note: passages from your knowledge are sent to {host} to generate answers.")
}

/// The one-line notice `ask`/`chat` print when retrieved passages leave this machine:
/// the LLM's base URL isn't localhost / 127.0.0.0/8 / ::1, or (Ollama) the configured
/// model is an Ollama cloud model. `None` when everything stays local or no LLM is
/// configured. Print it only when [`select_engine`] actually returned an engine.
pub fn remote_notice(cfg: &LlmConfig) -> Option<String> {
    let url = match cfg.provider {
        LlmProvider::None => return None,
        LlmProvider::OpenAiCompatible => cfg.base_url()?,
        LlmProvider::Ollama | LlmProvider::Auto => cfg
            .base_url()
            .map(|u| normalize_ollama_url(&u))
            .unwrap_or_else(default_ollama_url),
    };
    let host = match reqwest::Url::parse(&url) {
        Ok(u) => u.host_str().map(str::to_string),
        Err(_) => None,
    };
    let Some(host) = host else {
        // Unparseable URL: can't prove it's local.
        return Some(notice(&url));
    };
    if !is_local_host(&host) {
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
