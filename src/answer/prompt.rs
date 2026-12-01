//! The grounded prompt: rules, numbered sources within a character budget, the question.

use crate::inference::{ChatMessage, ChatRole};
use crate::knowledge::{Hit, RetrievalResult};

use super::{AnswerOptions, DONT_KNOW};

/// Chat history kept in a grounded prompt (user and assistant messages, most recent last).
pub const MAX_HISTORY_MESSAGES: usize = 6;

/// The first source always goes in, even if it alone overflows the budget: it is cut down
/// to the budget, but never below this many characters.
const MIN_FIRST_SOURCE_CHARS: usize = 200;

/// Separator between heading levels in a source header.
const HEADING_SEP: &str = " › ";

/// The system message: how to answer from sources.
pub fn system_rules() -> String {
    format!(
        "You answer questions using only the numbered sources the user gives you.\n\
         Rules:\n\
         - Use only facts stated in the sources. Do not use outside knowledge, even if you know the answer.\n\
         - Cite the source of every fact with its number in square brackets, like [1] or [1][2].\n\
         - If the sources do not contain the answer, reply exactly: {DONT_KNOW}\n\
         - Be brief: answer in one to three sentences."
    )
}

/// One numbered source in the prompt.
pub(crate) struct Source<'a> {
    pub hit: &'a Hit,
    /// `"[n] title › heading › heading\nbody"`
    pub block: String,
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// `s` cut to at most `max` characters, at a word boundary when one is near, with "…".
fn truncate_chars(s: &str, max: usize) -> String {
    if char_len(s) <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1);
    let cut: String = s.chars().take(keep).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i >= cut.len() / 2 => cut[..i].trim_end().to_string(),
        _ => cut,
    };
    format!("{cut}…")
}

fn header(n: usize, hit: &Hit) -> String {
    let title = if hit.title.trim().is_empty() {
        hit.source.as_str()
    } else {
        hit.title.trim()
    };
    let mut h = format!("[{n}] {title}");
    for part in hit
        .heading_path
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
    {
        h.push_str(HEADING_SEP);
        h.push_str(part);
    }
    h
}

/// Number the usable hits (best first) as sources, keeping the rendered sources section
/// within `opts.max_context_chars`. A hit's wider `context` is used when it fits, else its
/// own `text`; a hit that doesn't fit either way is skipped (a later, shorter one may fit).
pub(crate) fn select_sources<'a>(
    retrieval: &'a RetrievalResult,
    opts: &AnswerOptions,
) -> Vec<Source<'a>> {
    let budget = opts.max_context_chars;
    let mut used = 0usize;
    let mut out: Vec<Source<'a>> = Vec::new();
    for hit in opts.usable_hits(retrieval) {
        let n = out.len() + 1;
        let head = header(n, hit);
        let sep = if out.is_empty() { 0 } else { 2 }; // "\n\n" between blocks
        let fixed = sep + char_len(&head) + 1; // header + "\n"
        let text = hit.text.trim();
        let context = hit
            .context
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty() && *c != text);
        let mut body = [context, Some(text)]
            .into_iter()
            .flatten()
            .find(|b| used + fixed + char_len(b) <= budget)
            .map(str::to_string);
        if body.is_none() && out.is_empty() {
            let room = budget.saturating_sub(fixed).max(MIN_FIRST_SOURCE_CHARS);
            body = Some(truncate_chars(text, room));
        }
        if let Some(body) = body {
            used += fixed + char_len(&body);
            out.push(Source {
                hit,
                block: format!("{head}\n{body}"),
            });
        }
    }
    out
}

fn render_sources(sources: &[Source<'_>]) -> String {
    sources
        .iter()
        .map(|s| s.block.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One line per pair of numbered sources where the later-learned one corrects the other
/// (corrections, [`Hit::superseded_by`]): "Source [1] (learned 2026-11-30) is newer than source
/// [2] and updates it; where they disagree, use [1]." Empty when no such pair is among the
/// sources, so the prompt is then exactly the plain one.
pub(crate) fn supersession_notes(sources: &[Source<'_>]) -> Vec<String> {
    let number = |id: u64| sources.iter().position(|s| s.hit.chunk_id == id).map(|p| p + 1);
    let mut out = Vec::new();
    for (i, s) in sources.iter().enumerate() {
        let Some(by) = &s.hit.superseded_by else { continue };
        let Some(n_new) = number(by.chunk_id) else { continue };
        let date = chrono::DateTime::from_timestamp(by.learned_at as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        out.push(format!(
            "Source [{n_new}] (learned {date}) is newer than source [{}] and updates it; where they disagree, use [{n_new}].",
            i + 1
        ));
    }
    out
}

/// The numbered sources of `retrieval` exactly as the grounded prompt renders them
/// (`"[n] title › heading\nbody"`, blocks separated by a blank line), and the chunk id of each
/// numbered source in order. Research build (amendment A7's follow-up query prompt).
#[cfg(feature = "cube")]
pub(crate) fn render_numbered(retrieval: &RetrievalResult, opts: &AnswerOptions) -> (String, Vec<u64>) {
    let sources = select_sources(retrieval, opts);
    (render_sources(&sources), sources.iter().map(|s| s.hit.chunk_id).collect())
}

fn user_message(question: &str, sources: &[Source<'_>], extra_notes: &[String]) -> String {
    let rendered = if sources.is_empty() {
        "(none)".to_string()
    } else {
        render_sources(sources)
    };
    let mut notes = supersession_notes(sources);
    notes.extend(extra_notes.iter().cloned());
    let notes = if notes.is_empty() { String::new() } else { format!("\n\n{}", notes.join("\n")) };
    format!(
        "Sources:\n\n{rendered}{notes}\n\nQuestion: {}\n\n\
         Answer using only the sources above and cite them like [1]. \
         If they don't contain the answer, reply exactly: {DONT_KNOW}",
        question.trim()
    )
}

/// Rules, then up to [`MAX_HISTORY_MESSAGES`] recent history messages (system messages in
/// the history are dropped), then the sources and the question.
pub(crate) fn build_messages(
    question: &str,
    sources: &[Source<'_>],
    history: &[ChatMessage],
) -> Vec<ChatMessage> {
    build_messages_with(question, sources, history, &[])
}

/// [`build_messages`] with extra note lines after the sources (and after any supersession
/// notes), before the question. With none, exactly [`build_messages`].
pub(crate) fn build_messages_with(
    question: &str,
    sources: &[Source<'_>],
    history: &[ChatMessage],
    extra_notes: &[String],
) -> Vec<ChatMessage> {
    let convo: Vec<&ChatMessage> = history
        .iter()
        .filter(|m| m.role != ChatRole::System)
        .collect();
    let recent = &convo[convo.len().saturating_sub(MAX_HISTORY_MESSAGES)..];
    let mut messages = Vec::with_capacity(recent.len() + 2);
    messages.push(ChatMessage {
        role: ChatRole::System,
        content: system_rules(),
    });
    messages.extend(recent.iter().map(|m| (*m).clone()));
    messages.push(ChatMessage {
        role: ChatRole::User,
        content: user_message(question, sources, extra_notes),
    });
    messages
}

/// The messages [`super::answer_streaming`] sends for one chat turn: system rules, the last
/// [`MAX_HISTORY_MESSAGES`] history messages, then the numbered sources (default
/// [`AnswerOptions`] budget) and the question.
pub fn grounded_messages(
    question: &str,
    retrieval: &RetrievalResult,
    history: &[ChatMessage],
) -> Vec<ChatMessage> {
    grounded_messages_with(question, retrieval, history, &AnswerOptions::default())
}

/// [`grounded_messages`] with explicit options (source budget and count).
pub fn grounded_messages_with(
    question: &str,
    retrieval: &RetrievalResult,
    history: &[ChatMessage],
    opts: &AnswerOptions,
) -> Vec<ChatMessage> {
    build_messages(question, &select_sources(retrieval, opts), history)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_respects_max_and_word_boundaries() {
        let s = "alpha beta gamma delta epsilon";
        let t = truncate_chars(s, 15);
        assert!(char_len(&t) <= 15, "{t}");
        assert_eq!(t, "alpha beta…");
        assert_eq!(truncate_chars("short", 15), "short");
        let unicode = "ééééééééééééééééééééé";
        assert!(char_len(&truncate_chars(unicode, 10)) <= 10);
    }
}
