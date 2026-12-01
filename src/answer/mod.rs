//! Turning a [`crate::knowledge::RetrievalResult`] into a grounded answer with citations,
//! or an honest "I don't know". See docs/v0.7-learning-design.md ("LLM-agnostic by design",
//! "answer").
//!
//! Three outcomes, all first-class:
//! - **Generated**: an LLM (whatever the user configured in `[llm]`, see [`select_engine`])
//!   reads numbered sources and answers with `[n]` citations.
//! - **Extractive**: no LLM. The best-matching sentence from the passages, cited.
//! - **Abstained**: retrieval found nothing relevant, the LLM said the sources don't
//!   contain the answer, or no sentence matched well enough.
//!
//! The LLM is never called when retrieval already says there's nothing to answer from.
//! Engine failures (HTTP status, timeouts, empty replies) are errors, never blank answers
//! and never a silent switch to another mode.

mod citations;
mod engine;
mod extractive;
mod prompt;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::inference::{ChatMessage, InferenceEngine};
use crate::knowledge::{Confidence, Hit, RetrievalResult};

pub use crate::config::{LlmConfig, LlmProvider};
pub use citations::{is_dont_know, parse_citation_numbers};
pub use engine::{
    ignored_ollama_host, remote_notice, remote_notice_for, select_engine, OLLAMA_PREFERRED_FAMILIES,
    OLLAMA_PREFERRED_MODELS,
};
#[cfg(feature = "cube")]
pub(crate) use engine::ollama_engine_concrete;
pub use extractive::ExtractiveParams;
pub use prompt::{grounded_messages, grounded_messages_with, system_rules, MAX_HISTORY_MESSAGES};

/// What SAGE says when retrieval found nothing relevant.
pub const NOTHING_LEARNED: &str = "I haven't learned anything about that yet.";

/// What the LLM is told to say, and what SAGE says, when the retrieved passages don't
/// contain the answer.
pub const DONT_KNOW: &str = "I don't know based on what I've learned.";

/// How an [`Answer`] was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerMode {
    /// Written by an LLM from numbered sources.
    Generated,
    /// A sentence copied from a retrieved passage (no LLM).
    Extractive,
    /// No answer: nothing relevant was learned, or the passages don't contain it.
    Abstained,
}

/// A source an answer cites. `n` is the number used in the answer text (`[n]`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Citation {
    pub n: usize,
    pub source: String,
    pub title: String,
    pub heading_path: Vec<String>,
    pub chunk_id: u64,
}

impl Citation {
    fn from_hit(n: usize, hit: &Hit) -> Self {
        Self {
            n,
            source: hit.source.clone(),
            title: hit.title.clone(),
            heading_path: hit.heading_path.clone(),
            chunk_id: hit.chunk_id,
        }
    }
}

/// The answer to one question.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    pub text: String,
    pub mode: AnswerMode,
    /// Sources cited in `text`, ascending by `n`. Empty for abstentions.
    pub citations: Vec<Citation>,
    /// Display name of the LLM that was asked (`None` if no LLM was called).
    pub engine: Option<String>,
    /// A generated answer that cites none of the sources. Treat it with suspicion.
    pub uncited: bool,
}

impl Answer {
    fn abstained(text: &str, engine: Option<String>) -> Self {
        Self {
            text: text.to_string(),
            mode: AnswerMode::Abstained,
            citations: Vec::new(),
            engine,
            uncited: false,
        }
    }

    pub fn is_abstained(&self) -> bool {
        self.mode == AnswerMode::Abstained
    }
}

/// Knobs for [`answer`] and [`answer_streaming`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnswerOptions {
    /// Character budget for the numbered sources in the LLM prompt (headers included).
    pub max_context_chars: usize,
    /// At most this many hits become sources (LLM) or candidates (extractive).
    pub max_sources: usize,
    /// Tokens the LLM may generate.
    pub max_tokens: usize,
    /// Hits whose `relevance` is below this are not used. Default `Confidence::None`
    /// (use every hit; the retriever's overall confidence decides abstention).
    pub min_hit_relevance: Confidence,
    /// Scoring for extractive answers.
    pub extractive: ExtractiveParams,
}

impl Default for AnswerOptions {
    fn default() -> Self {
        Self {
            max_context_chars: 6000,
            max_sources: 5,
            max_tokens: 400,
            min_hit_relevance: Confidence::None,
            extractive: ExtractiveParams::default(),
        }
    }
}

impl AnswerOptions {
    /// Defaults, with the generation limits from `[llm]`.
    pub fn from_llm_config(cfg: &LlmConfig) -> Self {
        Self {
            max_tokens: cfg.max_tokens,
            ..Self::default()
        }
    }

    /// The hits answering may use: best first, at most `max_sources`, at least
    /// `min_hit_relevance`, non-empty text.
    fn usable_hits<'a>(&self, retrieval: &'a RetrievalResult) -> Vec<&'a Hit> {
        retrieval
            .hits
            .iter()
            .filter(|h| h.relevance >= self.min_hit_relevance && !h.text.trim().is_empty())
            .take(self.max_sources)
            .collect()
    }
}

/// Errors from choosing an engine or answering.
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerError {
    /// `[llm]` is incomplete or inconsistent (missing base_url/model, unset key variable, ...).
    Config(String),
    /// The configured provider can't be used (server unreachable, model not installed, ...).
    Unavailable(String),
    /// The LLM failed while answering (HTTP error, timeout, empty reply).
    Engine(String),
}

impl std::fmt::Display for AnswerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnswerError::Config(m) => write!(f, "LLM configuration error: {m}"),
            AnswerError::Unavailable(m) => write!(f, "LLM unavailable: {m}"),
            AnswerError::Engine(m) => write!(f, "LLM failed: {m}"),
        }
    }
}

impl std::error::Error for AnswerError {}

/// Retrieval says there's nothing to answer from.
fn nothing_to_answer_from(retrieval: &RetrievalResult) -> bool {
    retrieval.confidence == Confidence::None || retrieval.hits.is_empty()
}

/// Answer `question` from `retrieval`.
///
/// - `retrieval.confidence == None` or no hits: [`AnswerMode::Abstained`] with
///   [`NOTHING_LEARNED`]. The engine is not called.
/// - With an engine: a grounded prompt with numbered sources; the reply's `[n]` citations
///   are mapped back to hits. A "don't know" reply becomes an abstention; a reply without
///   valid citations is returned with `uncited = true`.
/// - Without an engine: the best sentence from the hits, cited ([`AnswerMode::Extractive`]),
///   or an abstention with [`DONT_KNOW`] if no sentence scores above the floor.
pub fn answer(
    question: &str,
    retrieval: &RetrievalResult,
    engine: Option<&dyn InferenceEngine>,
    opts: &AnswerOptions,
) -> Result<Answer, AnswerError> {
    if nothing_to_answer_from(retrieval) {
        return Ok(Answer::abstained(NOTHING_LEARNED, None));
    }
    let Some(engine) = engine else {
        return Ok(extractive_answer(question, retrieval, opts));
    };
    let sources = prompt::select_sources(retrieval, opts);
    if sources.is_empty() {
        return Ok(Answer::abstained(NOTHING_LEARNED, None));
    }
    let messages = prompt::build_messages(question, &sources, &[]);
    let raw = engine
        .chat(&messages, opts.max_tokens)
        .map_err(|e| AnswerError::Engine(format!("{}: {e}", engine.name())))?;
    finish_generated(&raw, &sources, engine.name())
}

/// SAGE's own inference from two passages (research build, amendment A7 §A7.4): shown to the
/// LLM as a note when both passages are numbered sources, never as a source.
#[cfg(feature = "cube")]
#[derive(Clone, Debug, PartialEq)]
pub struct InferenceNote {
    pub a: u64,
    pub b: u64,
    pub statement: String,
}

/// The two lines of the inference note for sources `[a]` and `[b]` (a < b), verbatim from A7.
#[cfg(feature = "cube")]
pub fn inference_note_lines(a: usize, b: usize, statement: &str) -> [String; 2] {
    [
        format!("SAGE inferred while dreaming (from [{a}] and [{b}]): {statement}"),
        format!("This is SAGE's own inference from sources [{a}] and [{b}], not a source; if you use it, cite [{a}] and [{b}]."),
    ]
}

/// The numbered sources of `retrieval` as the grounded prompt renders them, and their chunk ids
/// (research build: A7's follow-up query prompt).
#[cfg(feature = "cube")]
pub fn rendered_sources(retrieval: &RetrievalResult, opts: &AnswerOptions) -> (String, Vec<u64>) {
    prompt::render_numbered(retrieval, opts)
}

/// [`answer`] with an inference note (research build, A7 §A7.4). The note goes into the LLM's
/// user message, after the sources and before the question, only when an LLM answers and both of
/// its passages are numbered sources; otherwise the prompt is exactly [`answer`]'s. Returns the
/// answer and what happened to the note: `added`, `no_memory`, `nothing_to_answer`, `no_llm`
/// (extractive answers never use statements) or `not_numbered_sources`.
#[cfg(feature = "cube")]
pub fn answer_with_inference(
    question: &str,
    retrieval: &RetrievalResult,
    engine: Option<&dyn InferenceEngine>,
    opts: &AnswerOptions,
    note: Option<&InferenceNote>,
) -> Result<(Answer, &'static str), AnswerError> {
    if nothing_to_answer_from(retrieval) {
        let why = if note.is_some() { "nothing_to_answer" } else { "no_memory" };
        return Ok((Answer::abstained(NOTHING_LEARNED, None), why));
    }
    let Some(engine) = engine else {
        let why = if note.is_some() { "no_llm" } else { "no_memory" };
        return Ok((extractive_answer(question, retrieval, opts), why));
    };
    let sources = prompt::select_sources(retrieval, opts);
    if sources.is_empty() {
        let why = if note.is_some() { "nothing_to_answer" } else { "no_memory" };
        return Ok((Answer::abstained(NOTHING_LEARNED, None), why));
    }
    let number = |id: u64| sources.iter().position(|s| s.hit.chunk_id == id).map(|p| p + 1);
    let (extra, outcome): (Vec<String>, &'static str) = match note {
        None => (vec![], "no_memory"),
        Some(n) => match (number(n.a), number(n.b)) {
            (Some(x), Some(y)) => (inference_note_lines(x.min(y), x.max(y), &n.statement).to_vec(), "added"),
            _ => (vec![], "not_numbered_sources"),
        },
    };
    let messages = prompt::build_messages_with(question, &sources, &[], &extra);
    let raw = engine
        .chat(&messages, opts.max_tokens)
        .map_err(|e| AnswerError::Engine(format!("{}: {e}", engine.name())))?;
    Ok((finish_generated(&raw, &sources, engine.name())?, outcome))
}

/// [`answer`] for chat: the LLM's reply is streamed to `on_token` as it arrives, and the
/// last [`MAX_HISTORY_MESSAGES`] messages of `history` go into the prompt. Abstentions and
/// extractive answers are passed to `on_token` once, whole. Returns the final [`Answer`]
/// (citations parsed, don't-know detected) once the reply is complete.
pub fn answer_streaming<F>(
    question: &str,
    retrieval: &RetrievalResult,
    engine: Option<&dyn InferenceEngine>,
    opts: &AnswerOptions,
    history: &[ChatMessage],
    mut on_token: F,
) -> Result<Answer, AnswerError>
where
    F: FnMut(&str) + Send + 'static,
{
    if nothing_to_answer_from(retrieval) {
        let a = Answer::abstained(NOTHING_LEARNED, None);
        on_token(&a.text);
        return Ok(a);
    }
    let Some(engine) = engine else {
        let a = extractive_answer(question, retrieval, opts);
        on_token(&a.text);
        return Ok(a);
    };
    let sources = prompt::select_sources(retrieval, opts);
    if sources.is_empty() {
        let a = Answer::abstained(NOTHING_LEARNED, None);
        on_token(&a.text);
        return Ok(a);
    }
    let messages = prompt::build_messages(question, &sources, history);
    let full = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&full);
    engine
        .chat_streaming(
            &messages,
            opts.max_tokens,
            Box::new(move |token: &str| {
                sink.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push_str(token);
                on_token(token);
            }),
        )
        .map_err(|e| AnswerError::Engine(format!("{}: {e}", engine.name())))?;
    let raw = full.lock().unwrap_or_else(|p| p.into_inner()).clone();
    finish_generated(&raw, &sources, engine.name())
}

/// Parse an LLM reply into an [`Answer`].
fn finish_generated(
    raw: &str,
    sources: &[prompt::Source<'_>],
    engine_name: &str,
) -> Result<Answer, AnswerError> {
    let text = citations::clean_model_text(raw);
    if text.is_empty() {
        return Err(AnswerError::Engine(format!(
            "{engine_name} returned an empty answer"
        )));
    }
    let numbers = parse_citation_numbers(&text, sources.len());
    if is_dont_know(&text, !numbers.is_empty()) {
        return Ok(Answer::abstained(DONT_KNOW, Some(engine_name.to_string())));
    }
    let cites: Vec<Citation> = numbers
        .into_iter()
        .map(|n| Citation::from_hit(n, sources[n - 1].hit))
        .collect();
    Ok(Answer {
        uncited: cites.is_empty(),
        text,
        mode: AnswerMode::Generated,
        citations: cites,
        engine: Some(engine_name.to_string()),
    })
}

fn extractive_answer(question: &str, retrieval: &RetrievalResult, opts: &AnswerOptions) -> Answer {
    let hits = opts.usable_hits(retrieval);
    match extractive::best_answer(question, &hits, &opts.extractive) {
        Some(pick) => Answer {
            text: format!("{} [1]", pick.text),
            mode: AnswerMode::Extractive,
            citations: vec![Citation::from_hit(1, hits[pick.hit_index])],
            engine: None,
            uncited: false,
        },
        None => Answer::abstained(DONT_KNOW, None),
    }
}
