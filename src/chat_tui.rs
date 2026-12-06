//! `sage chat`: a conversation with what SAGE has learned, built on the app layer
//! ([`crate::app::Sage`]) so it retrieves, answers, abstains and cites exactly like `sage ask`.
//! See docs/chat.md and docs/v0.7-learning-design.md ("CLI", "LLM-agnostic by design").
//!
//! Every question:
//! 1. retrieval through [`Sage::search`] (the retriever and calibration `ask` uses);
//! 2. an answer from [`answer::answer_streaming`], with the LLM `[llm]` selects
//!    ([`answer::select_engine`], chosen once per session) and the last few turns as context,
//!    or extractively without one. Abstentions are shown as they are; an LLM failure is an
//!    error (with a hint), never a blank reply and never a silent switch to extractive answers;
//! 3. the cited sources, as `[n] Title › Heading — path`. Cited chunks are recorded in the
//!    access log like `ask` records them.
//!
//! Chat turns are never written into the knowledge store: no grid, no brain file, no
//! encoding of the conversation. Only `/learn`, `/remember` and `/forget` write, through the
//! app's write path (lock, atomic save).
//!
//! Two front ends drive one [`ChatSession`] through [`ChatEvent`]s:
//! - a full-screen terminal UI when stdin and stdout are terminals;
//! - a line-based REPL otherwise (pipes, scripts, tests), or with `--plain`: one line in, the
//!   answer and its sources out.

use std::error::Error;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::{Frame, Terminal};

use crate::answer::{self, Answer, AnswerError, AnswerMode, AnswerOptions};
use crate::app::{cited_superseded_note, display_title, AppError, FileOutcome, FileReport, LearnOptions, Sage, SearchOptions};
use crate::config::LlmProvider;
use crate::inference::{ChatMessage, ChatRole, InferenceEngine};
use crate::knowledge::{Confidence, Origin, RetrievalResult};
use crate::paths;

// ── Options, events ──────────────────────────────────────────────────────────────────────────

/// How `sage chat` runs.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatOptions {
    /// Start with the LLM off: extractive answers (`/nollm` toggles).
    pub no_llm: bool,
    /// Passages retrieved per question (and at most this many become sources).
    pub top_k: usize,
    /// The line-based REPL even on a terminal.
    pub plain: bool,
}

impl Default for ChatOptions {
    fn default() -> Self {
        ChatOptions { no_llm: false, top_k: 5, plain: false }
    }
}

/// What a [`ChatSession`] tells its front end.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatEvent {
    /// SAGE starts replying to a question.
    ReplyStart,
    /// Part of the reply as it streams from the LLM (an extractive answer or an abstention
    /// arrives as one piece).
    Token(String),
    /// The reply is complete: its final text (citations parsed) and sources.
    ReplyEnd(Reply),
    /// Command output and notices.
    Info(String),
    /// Something failed. A reply in progress is abandoned.
    Error { message: String, hint: Option<String> },
}

/// A finished reply.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub text: String,
    pub mode: AnswerMode,
    /// `[n] Title › Heading — path`, one per cited source.
    pub sources: Vec<String>,
    /// Set for a generated answer that cites none of its sources.
    pub caution: Option<String>,
}

/// Where a session sends its events. Called from whichever thread runs the session.
pub type Emit = Arc<dyn Fn(ChatEvent) + Send + Sync>;

/// Whether the conversation goes on after a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
}

/// A one-line summary for a status bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatus {
    /// Who writes the answers: the LLM's name, or "extractive (...)".
    pub answers: String,
    /// "4 sources, 37 chunks" or "nothing learned yet".
    pub knowledge: String,
    /// Question/answer pairs that go with the next question as context.
    pub turns: usize,
}

/// Conversation messages kept (the prompt only uses the last
/// [`answer::MAX_HISTORY_MESSAGES`]).
const MAX_KEPT_HISTORY: usize = 40;

const CAUTION_UNCITED: &str = "This answer cites none of the passages it was given; treat it with caution.";

const HELP: &str = "Ask a question in plain words: SAGE answers from what it has learned and lists the sources.\n\
Commands:\n  \
  /sources              what SAGE has learned\n  \
  /learn <path> [-r]    learn a file or folder (-r: with subfolders)\n  \
  /remember <text>      remember a note\n  \
  /forget <source>      forget a source: path, title or note:id (asks first)\n  \
  /nollm                turn the LLM off or on (off: extractive answers)\n  \
  /clear                start the conversation over (keeps what SAGE learned)\n  \
  /help                 this help\n  \
  /quit                 leave (also Ctrl-C)";

// ── Session ──────────────────────────────────────────────────────────────────────────────────

/// The answer engine for the session.
enum Engine {
    /// Not chosen yet (the session started with the LLM off).
    Unchecked,
    /// No LLM: `[llm] provider = "none"`, or `auto` found no local chat model.
    NoLlm,
    Ready(Box<dyn InferenceEngine>),
    /// `[llm]` names an LLM that can't be used right now. Tried again on the next question
    /// that needs it.
    Unavailable,
}

/// One chat: the knowledge store (through [`Sage`]), the answer engine and the conversation.
pub struct ChatSession {
    sage: Sage,
    engine: Engine,
    llm_off: bool,
    top_k: usize,
    history: Vec<ChatMessage>,
    /// `/forget` argument waiting for a "y".
    pending_forget: Option<String>,
    remote_noticed: bool,
}

impl ChatSession {
    /// Open the conversation: check the store can be read, then say what SAGE knows and who
    /// writes the answers (choosing the LLM unless it starts off).
    pub fn start(sage: Sage, opts: &ChatOptions, emit: &Emit) -> Result<Self, AppError> {
        sage.store()?;
        let mut s = ChatSession {
            sage,
            engine: Engine::Unchecked,
            llm_off: opts.no_llm,
            top_k: opts.top_k.max(1),
            history: Vec::new(),
            pending_forget: None,
            remote_noticed: false,
        };
        emit(ChatEvent::Info(
            "SAGE chat: answers come from what you've taught SAGE, with their sources. /help lists the commands."
                .into(),
        ));
        emit(ChatEvent::Info(s.knowledge_line()));
        if s.llm_off {
            emit(ChatEvent::Info(
                "LLM off: answers are the best-matching sentence from your sources, cited. /nollm turns the LLM on."
                    .into(),
            ));
        } else {
            s.choose_engine(emit);
        }
        Ok(s)
    }

    /// Handle one line of input: a question, a `/command`, or the answer to a confirmation.
    pub fn handle_line(&mut self, line: &str, emit: &Emit) -> Flow {
        let line = line.trim();
        if let Some(arg) = self.pending_forget.take() {
            match line.to_ascii_lowercase().as_str() {
                "y" | "yes" => {
                    self.forget(&arg, emit);
                    return Flow::Continue;
                }
                "" | "n" | "no" => {
                    emit(ChatEvent::Info("Nothing was forgotten.".into()));
                    return Flow::Continue;
                }
                _ => emit(ChatEvent::Info("Nothing was forgotten.".into())),
            }
        }
        if line.is_empty() {
            return Flow::Continue;
        }
        if line.starts_with('/') {
            return self.command(line, emit);
        }
        self.turn(line, emit);
        Flow::Continue
    }

    /// For a status bar.
    pub fn status(&self) -> SessionStatus {
        SessionStatus {
            answers: self.answers_label(),
            knowledge: self.knowledge_summary(),
            turns: self.context_turns(),
        }
    }

    /// Question/answer pairs the next question takes along: only an LLM reads history, and
    /// only the last [`answer::MAX_HISTORY_MESSAGES`] messages of it.
    fn context_turns(&self) -> usize {
        if self.llm_off || !matches!(self.engine, Engine::Ready(_)) {
            return 0;
        }
        self.history.len().min(answer::MAX_HISTORY_MESSAGES) / 2
    }

    /// The conversation so far (questions and answers, oldest first).
    pub fn history(&self) -> &[ChatMessage] {
        &self.history
    }

    pub fn sage(&self) -> &Sage {
        &self.sage
    }

    // ── A question ───────────────────────────────────────────────────────────────────────

    fn turn(&mut self, question: &str, emit: &Emit) {
        let retrieval = match self.sage.search(question, &SearchOptions { limit: self.top_k, lexical_only: false }) {
            Ok(r) => r,
            Err(e) => {
                emit(ChatEvent::Error { message: e.to_string(), hint: None });
                return;
            }
        };
        // As `ask`: no LLM when retrieval found nothing to answer from.
        let answerable = retrieval.confidence != Confidence::None && !retrieval.hits.is_empty();
        if answerable && !self.llm_off {
            if let Err(e) = self.ensure_engine(emit) {
                emit(ChatEvent::Error { message: e.to_string(), hint: Some(self.llm_hint()) });
                return;
            }
        }
        let engine: Option<&dyn InferenceEngine> = match (&self.engine, self.llm_off || !answerable) {
            (Engine::Ready(e), false) => Some(e.as_ref()),
            _ => None,
        };
        let mut opts = AnswerOptions::from_llm_config(&self.sage.config().llm);
        opts.max_sources = self.top_k;
        emit(ChatEvent::ReplyStart);
        let sink = Arc::clone(emit);
        let result = answer::answer_streaming(question, &retrieval, engine, &opts, &self.history, move |t: &str| {
            sink(ChatEvent::Token(t.to_string()))
        });
        let generated = engine.is_some();
        match result {
            Ok(a) => {
                self.sage.record_answer_access(&a);
                self.remember_turn(question, &a);
                emit(ChatEvent::ReplyEnd(reply_of(&a, &retrieval)));
            }
            Err(e) => {
                let hint = generated.then(|| self.llm_hint());
                emit(ChatEvent::Error { message: AppError::from(e).to_string(), hint });
            }
        }
    }

    fn remember_turn(&mut self, question: &str, a: &Answer) {
        self.history.push(ChatMessage { role: ChatRole::User, content: question.to_string() });
        // Without its [n] markers: the next question's sources are numbered afresh, and an old
        // "[1]" would point at whatever is source 1 then.
        let content = strip_citation_markers(&a.text);
        self.history.push(ChatMessage { role: ChatRole::Assistant, content });
        let excess = self.history.len().saturating_sub(MAX_KEPT_HISTORY);
        self.history.drain(..excess);
    }

    // ── The answer engine ────────────────────────────────────────────────────────────────

    fn config_path(&self) -> PathBuf {
        self.sage.home().join("config.toml")
    }

    fn llm_hint(&self) -> String {
        format!(
            "Check [llm] in {} (`sage status` shows what SAGE would use), or type /nollm for extractive answers.",
            self.config_path().display()
        )
    }

    fn no_llm_note(&self) -> String {
        let why = if self.sage.config().llm.provider == LlmProvider::None {
            "No LLM configured ([llm] provider = \"none\")"
        } else {
            "No LLM found (no local Ollama chat model)"
        };
        format!(
            "{why}: answers are the best-matching sentence from your sources, cited. To have an LLM write them, set [llm] in {}.",
            self.config_path().display()
        )
    }

    fn engine_ready(&mut self, e: Box<dyn InferenceEngine>, emit: &Emit) {
        emit(ChatEvent::Info(format!(
            "Answers are written by {} from your sources, citing them as [n]. /nollm switches to extractive answers.",
            e.name()
        )));
        if !self.remote_noticed {
            if let Some(n) = answer::remote_notice_for(&self.sage.config().llm, e.as_ref()) {
                emit(ChatEvent::Info(n));
                self.remote_noticed = true;
            }
        }
        self.engine = Engine::Ready(e);
    }

    /// Choose the engine `[llm]` describes and say what was chosen (or why none can be used).
    fn choose_engine(&mut self, emit: &Emit) {
        if let Err(e) = self.select(emit) {
            emit(ChatEvent::Error { message: AppError::from(e).to_string(), hint: Some(self.llm_hint()) });
        }
    }

    fn select(&mut self, emit: &Emit) -> Result<(), AnswerError> {
        match answer::select_engine(&self.sage.config().llm) {
            Ok(Some(e)) => self.engine_ready(e, emit),
            Ok(None) => {
                emit(ChatEvent::Info(self.no_llm_note()));
                self.engine = Engine::NoLlm;
            }
            Err(e) => {
                self.engine = Engine::Unavailable;
                return Err(e);
            }
        }
        Ok(())
    }

    /// Before a question that needs the LLM: choose it if that hasn't happened yet, or try
    /// again if it was unavailable. `Err` while it still can't be used.
    fn ensure_engine(&mut self, emit: &Emit) -> Result<(), AppError> {
        match self.engine {
            Engine::Ready(_) | Engine::NoLlm => Ok(()),
            Engine::Unchecked | Engine::Unavailable => self.select(emit).map_err(AppError::from),
        }
    }

    fn answers_label(&self) -> String {
        if self.llm_off {
            return "extractive (LLM off)".into();
        }
        match &self.engine {
            Engine::Ready(e) => e.name().to_string(),
            Engine::NoLlm | Engine::Unchecked => "extractive (no LLM)".into(),
            Engine::Unavailable => "LLM unavailable".into(),
        }
    }

    fn knowledge_summary(&self) -> String {
        match self.sage.store() {
            Ok(Some(s)) if !s.is_empty() => {
                let st = s.stats();
                format!("{} source{}, {} chunk{}", st.sources, plural(st.sources), st.chunks, plural(st.chunks))
            }
            Ok(_) => "nothing learned yet".into(),
            Err(_) => "knowledge store unreadable".into(),
        }
    }

    fn knowledge_line(&self) -> String {
        match self.sage.store() {
            Ok(Some(s)) if !s.is_empty() => {
                let legacy = matches!(self.sage.origin(), Ok(Some(Origin::Migrated { .. })));
                format!(
                    "Knowledge: {} (embedder {}){}.",
                    self.knowledge_summary(),
                    s.embedder_id(),
                    if legacy { "; a v0.6 store, upgraded on the next /learn, /remember or /forget" } else { "" }
                )
            }
            _ => "Nothing learned yet: teach SAGE with /learn <path> or /remember <text>.".into(),
        }
    }

    // ── Commands ─────────────────────────────────────────────────────────────────────────

    fn command(&mut self, line: &str, emit: &Emit) -> Flow {
        let (cmd, arg) = match line.split_once(char::is_whitespace) {
            Some((c, a)) => (c, a.trim()),
            None => (line, ""),
        };
        match cmd.to_ascii_lowercase().as_str() {
            "/quit" | "/exit" | "/q" => return Flow::Quit,
            "/help" | "/h" | "/?" => emit(ChatEvent::Info(HELP.into())),
            "/sources" => self.list_sources(emit),
            "/learn" => self.learn(arg, emit),
            "/remember" => self.remember(arg, emit),
            "/forget" => self.ask_forget(arg, emit),
            "/nollm" => self.toggle_llm(emit),
            "/clear" => {
                self.history.clear();
                emit(ChatEvent::Info(
                    "Conversation cleared: earlier questions no longer go with new ones. What SAGE learned is unchanged."
                        .into(),
                ));
            }
            _ => emit(ChatEvent::Error {
                message: format!("unknown command {cmd}"),
                hint: Some("/help lists the commands.".into()),
            }),
        }
        Flow::Continue
    }

    fn list_sources(&self, emit: &Emit) {
        let sources = match self.sage.sources() {
            Ok(s) => s,
            Err(e) => return emit(ChatEvent::Error { message: e.to_string(), hint: None }),
        };
        if sources.is_empty() {
            return emit(ChatEvent::Info("Nothing learned yet: /learn <path> or /remember <text>.".into()));
        }
        let mut out = String::new();
        for s in &sources {
            out.push_str(&format!(
                "{}\n    {}  ({}, {} chunk{})\n",
                s.title,
                s.source,
                s.format,
                s.chunks,
                plural(s.chunks)
            ));
        }
        let chunks: usize = sources.iter().map(|s| s.chunks).sum();
        out.push_str(&format!(
            "{} source{}, {} chunk{}.",
            sources.len(),
            plural(sources.len()),
            chunks,
            plural(chunks)
        ));
        emit(ChatEvent::Info(out));
    }

    fn learn(&mut self, arg: &str, emit: &Emit) {
        let Some((path, recursive)) = parse_learn_arg(arg) else {
            return emit(ChatEvent::Error { message: "usage: /learn <path> [-r]".into(), hint: None });
        };
        let opts = LearnOptions { recursive, progress: false, ..LearnOptions::default() };
        let report = match self.sage.learn(&[path], &opts) {
            Ok(r) => r,
            Err(e) => return emit(ChatEvent::Error { message: e.to_string(), hint: None }),
        };
        let mut out: Vec<String> = report.files.iter().map(file_line).collect();
        if report.ignored > 0 {
            out.push(format!(
                "  ({} other entr{} skipped: hidden, unsupported, or subfolders{})",
                report.ignored,
                if report.ignored == 1 { "y" } else { "ies" },
                if recursive { "" } else { " without -r" }
            ));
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
        out.push(format!(
            "Learned with {}: {}. Knowledge: {} source{}, {} chunk{}.",
            report.embedder,
            parts.join(", "),
            report.store.sources,
            plural(report.store.sources),
            report.store.chunks,
            plural(report.store.chunks)
        ));
        emit(ChatEvent::Info(out.join("\n")));
    }

    fn remember(&mut self, text: &str, emit: &Emit) {
        if text.is_empty() {
            return emit(ChatEvent::Error { message: "usage: /remember <text>".into(), hint: None });
        }
        match self.sage.remember(text, false) {
            Ok(r) if r.outcome == "unchanged" => {
                emit(ChatEvent::Info(format!("Already remembered as {} ({}).", r.source, r.title)))
            }
            Ok(r) => emit(ChatEvent::Info(format!("Remembered as {} ({}).", r.source, r.title))),
            Err(e) => emit(ChatEvent::Error { message: e.to_string(), hint: None }),
        }
    }

    fn ask_forget(&mut self, arg: &str, emit: &Emit) {
        if arg.is_empty() {
            return emit(ChatEvent::Error {
                message: "usage: /forget <source>".into(),
                hint: Some("/sources lists what SAGE has learned.".into()),
            });
        }
        match self.sage.resolve_sources(arg) {
            Ok(targets) => {
                let chunks: usize = targets.iter().map(|t| t.chunks).sum();
                let mut msg = format!("This forgets {chunks} chunk{} from:", plural(chunks));
                for t in &targets {
                    msg.push_str(&format!("\n  {} ({})", t.source, t.title));
                }
                msg.push_str("\nForget? Type y to confirm; anything else keeps it.");
                emit(ChatEvent::Info(msg));
                self.pending_forget = Some(arg.to_string());
            }
            Err(e) => emit(ChatEvent::Error { message: e.to_string(), hint: None }),
        }
    }

    fn forget(&mut self, arg: &str, emit: &Emit) {
        match self.sage.forget(arg) {
            Ok(r) => {
                let lines: Vec<String> =
                    r.sources.iter().map(|(s, n)| format!("Forgot {s} ({n} chunk{}).", plural(*n))).collect();
                emit(ChatEvent::Info(lines.join("\n")));
            }
            Err(e) => emit(ChatEvent::Error { message: e.to_string(), hint: None }),
        }
    }

    fn toggle_llm(&mut self, emit: &Emit) {
        self.llm_off = !self.llm_off;
        if self.llm_off {
            return emit(ChatEvent::Info(
                "LLM off: answers are the best-matching sentence from your sources, cited. /nollm turns it back on."
                    .into(),
            ));
        }
        match &self.engine {
            Engine::Ready(e) => emit(ChatEvent::Info(format!("LLM on: {} writes the answers.", e.name()))),
            Engine::NoLlm => emit(ChatEvent::Info(format!("There is no LLM to turn on. {}", self.no_llm_note()))),
            Engine::Unchecked | Engine::Unavailable => self.choose_engine(emit),
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// The finished reply: its text and one line per cited source. A cited source that a newer
/// passage updates (corrections) gets a second line saying which, as `sage ask` shows it.
fn reply_of(a: &Answer, retrieval: &RetrievalResult) -> Reply {
    Reply {
        text: a.text.clone(),
        mode: a.mode,
        sources: a
            .citations
            .iter()
            .map(|c| {
                let line = format!("[{}] {} — {}", c.n, display_title(&c.title, &c.heading_path), c.source);
                match cited_superseded_note(a, retrieval, c.chunk_id) {
                    Some(note) => format!("{line}\n    ↳ {note}"),
                    None => line,
                }
            })
            .collect(),
        caution: a.uncited.then(|| CAUTION_UNCITED.to_string()),
    }
}

fn file_line(f: &FileReport) -> String {
    let name = f.title.as_deref().map(|t| format!("{} ({t})", f.path)).unwrap_or_else(|| f.path.clone());
    match &f.outcome {
        FileOutcome::Added { chunks } => format!("  added      {name}: {chunks} chunk{}", plural(*chunks)),
        FileOutcome::Replaced { removed, chunks } => {
            format!("  replaced   {name}: {removed} → {chunks} chunk{}", plural(*chunks))
        }
        FileOutcome::Unchanged => format!("  unchanged  {name}"),
        FileOutcome::Skipped { reason } => format!("  skipped    {}: {reason}", f.path),
        FileOutcome::Failed { reason } => format!("  FAILED     {}: {reason}", f.path),
    }
}

/// `/learn` arguments: a path (quotes and `~` allowed, spaces kept) and `-r`/`--recursive`
/// before or after it. `None` without a path.
fn parse_learn_arg(arg: &str) -> Option<(PathBuf, bool)> {
    let mut rest = arg.trim();
    let mut recursive = false;
    loop {
        let before = rest;
        for flag in ["-r", "--recursive"] {
            if rest == flag {
                rest = "";
                recursive = true;
            } else if let Some(r) = rest.strip_prefix(flag).filter(|r| r.starts_with(char::is_whitespace)) {
                rest = r.trim_start();
                recursive = true;
            } else if let Some(r) = rest.strip_suffix(flag).filter(|r| r.ends_with(char::is_whitespace)) {
                rest = r.trim_end();
                recursive = true;
            }
        }
        if rest == before {
            break;
        }
    }
    let unquoted =
        ['"', '\''].iter().find_map(|q| rest.strip_prefix(*q).and_then(|r| r.strip_suffix(*q))).unwrap_or(rest);
    if unquoted.is_empty() {
        return None;
    }
    Some((paths::expand_tilde(unquoted), recursive))
}

// ── Running ──────────────────────────────────────────────────────────────────────────────────

/// Run `sage chat`: the full-screen UI when stdin and stdout are terminals (and `--plain`
/// wasn't given), else the line-based REPL. An unreadable knowledge store is an error before
/// anything starts.
pub fn run(sage: Sage, opts: &ChatOptions) -> Result<(), Box<dyn Error>> {
    let dumb = std::env::var("TERM").is_ok_and(|t| t == "dumb");
    if !opts.plain && !dumb && io::stdin().is_terminal() && io::stdout().is_terminal() {
        run_tui(sage, opts)
    } else {
        sage.store()?;
        run_lines(sage, opts)
    }
}

// ── Line mode ────────────────────────────────────────────────────────────────────────────────

/// Writes events to stdout as plain lines: the reply as it streams, then `Sources:`. When the
/// final answer differs from what streamed (a `<think>` block or an `Answer:` label that was
/// stripped, or a reply SAGE treated as "I don't know"), the final answer follows, so what the
/// user reads is what the session records.
#[derive(Default)]
struct LinePrinter {
    /// Reply text was written without its final newline.
    mid_reply: Mutex<bool>,
    /// The text streamed for the current reply.
    streamed: Mutex<String>,
}

impl LinePrinter {
    fn print(&self, ev: ChatEvent) {
        let mut mid = self.mid_reply.lock().unwrap_or_else(|p| p.into_inner());
        let stdout = io::stdout();
        let mut out = stdout.lock();
        // A closed stdout (`sage chat | head`) is not worth a panic.
        let _ = match ev {
            ChatEvent::ReplyStart => Ok(()),
            ChatEvent::Token(t) => {
                *mid = true;
                self.streamed.lock().unwrap_or_else(|p| p.into_inner()).push_str(&t);
                out.write_all(crate::app::terminal_safe(&t).as_bytes())
            }
            ChatEvent::ReplyEnd(r) => {
                let streamed = std::mem::take(&mut *self.streamed.lock().unwrap_or_else(|p| p.into_inner()));
                let final_text = crate::app::terminal_safe(&r.text).into_owned();
                let mut text = if !std::mem::take(&mut *mid) {
                    // Nothing streamed (can't happen with `answer_streaming`, but a reply is
                    // never blank): the final text.
                    final_text
                } else if streamed.trim() != r.text.trim() {
                    format!("\n\n{final_text}")
                } else {
                    String::new()
                };
                text.push('\n');
                if let Some(c) = &r.caution {
                    text.push_str(&format!("({c})\n"));
                }
                if !r.sources.is_empty() {
                    text.push_str("Sources:\n");
                    for s in &r.sources {
                        text.push_str(&format!("  {s}\n"));
                    }
                }
                text.push('\n');
                out.write_all(text.as_bytes())
            }
            ChatEvent::Info(m) => {
                let nl = if std::mem::take(&mut *mid) { "\n" } else { "" };
                writeln!(out, "{nl}{m}")
            }
            ChatEvent::Error { message, hint } => {
                // Like a reply: a blank line after it.
                let nl = if std::mem::take(&mut *mid) { "\n" } else { "" };
                let hint = hint.map(|h| format!("\n  {h}")).unwrap_or_default();
                writeln!(out, "{nl}error: {message}{hint}\n")
            }
        };
        let _ = out.flush();
    }
}

fn run_lines(sage: Sage, opts: &ChatOptions) -> Result<(), Box<dyn Error>> {
    let printer = Arc::new(LinePrinter::default());
    let emit: Emit = {
        let p = Arc::clone(&printer);
        Arc::new(move |ev| p.print(ev))
    };
    let mut session = ChatSession::start(sage, opts, &emit)?;
    let prompt = io::stdin().is_terminal();
    let stdin = io::stdin();
    let mut line = Vec::new();
    loop {
        if prompt {
            eprint!("you> ");
            let _ = io::stderr().flush();
        }
        line.clear();
        if stdin.lock().read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if session.handle_line(&String::from_utf8_lossy(&line), &emit) == Flow::Quit {
            break;
        }
    }
    Ok(())
}

// ── Full-screen UI ───────────────────────────────────────────────────────────────────────────

const GREEN: Color = Color::Rgb(0x00, 0xff, 0x99);
const PURPLE: Color = Color::Rgb(0xa8, 0x55, 0xf7);
const CYAN: Color = Color::Rgb(0x00, 0xd5, 0xc8);
const DIM_GREEN: Color = Color::Rgb(0x00, 0x99, 0x66);
const RED: Color = Color::Rgb(0xff, 0x6b, 0x6b);
const BG: Color = Color::Rgb(0x0a, 0x0a, 0x0f);
const BAR_BG: Color = Color::Rgb(0x11, 0x11, 0x1a);
const DIM: Color = Color::Rgb(0x70, 0x70, 0x88);
const TEXT: Color = Color::Rgb(0xdd, 0xdd, 0xe6);

/// Width of the message prefixes (`"you  › "`).
const PREFIX_WIDTH: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    User,
    Sage,
    Source,
    Info,
    Error,
}

impl Kind {
    /// (prefix, prefix style, text style)
    fn look(self) -> (&'static str, Style, Style) {
        match self {
            Kind::User => {
                ("you  › ", Style::default().fg(GREEN).add_modifier(Modifier::BOLD), Style::default().fg(Color::White))
            }
            Kind::Sage => {
                ("sage › ", Style::default().fg(PURPLE).add_modifier(Modifier::BOLD), Style::default().fg(TEXT))
            }
            Kind::Source => ("       ", Style::default(), Style::default().fg(CYAN)),
            Kind::Info => ("     · ", Style::default().fg(DIM), Style::default().fg(DIM)),
            Kind::Error => ("err  › ", Style::default().fg(RED).add_modifier(Modifier::BOLD), Style::default().fg(RED)),
        }
    }
}

struct Msg {
    kind: Kind,
    text: String,
}

/// What the screen shows; the session itself lives on a worker thread while it works.
struct Ui {
    messages: Vec<Msg>,
    input: Vec<char>,
    cursor: usize,
    /// Lines scrolled up from the bottom.
    scroll: usize,
    /// A worker owns the session (starting, answering, learning).
    busy: bool,
    quit: bool,
    status: SessionStatus,
    /// The message the current reply streams into.
    reply: Option<usize>,
    /// Earlier input lines (Up/Down).
    recall: Vec<String>,
    recall_pos: Option<usize>,
}

enum UiMsg {
    Event(ChatEvent),
    /// The worker is done with the session; the UI owns it again.
    Done(Box<ChatSession>, Flow),
    /// The session could not start.
    Failed(String),
}

impl Ui {
    fn new() -> Self {
        Ui {
            messages: Vec::new(),
            input: Vec::new(),
            cursor: 0,
            scroll: 0,
            busy: true,
            quit: false,
            status: SessionStatus { answers: "starting…".into(), ..SessionStatus::default() },
            reply: None,
            recall: Vec::new(),
            recall_pos: None,
        }
    }

    fn push(&mut self, kind: Kind, text: &str) {
        self.messages.push(Msg { kind, text: sanitize(text) });
        self.scroll = 0;
    }

    fn apply(&mut self, ev: ChatEvent) {
        match ev {
            ChatEvent::ReplyStart => {
                self.push(Kind::Sage, "");
                self.reply = Some(self.messages.len() - 1);
            }
            ChatEvent::Token(t) => match self.reply {
                Some(i) => {
                    self.messages[i].text.push_str(&sanitize(&t));
                    self.scroll = 0;
                }
                None => self.push(Kind::Sage, &t),
            },
            ChatEvent::ReplyEnd(r) => {
                match self.reply.take() {
                    // The final text: citations parsed, reasoning blocks removed.
                    Some(i) => self.messages[i].text = sanitize(&r.text),
                    None => self.push(Kind::Sage, &r.text),
                }
                if let Some(c) = &r.caution {
                    self.push(Kind::Info, c);
                }
                for s in &r.sources {
                    self.push(Kind::Source, s);
                }
            }
            ChatEvent::Info(m) => self.push(Kind::Info, &m),
            ChatEvent::Error { message, hint } => {
                match self.reply.take() {
                    Some(i) => self.messages[i] = Msg { kind: Kind::Error, text: sanitize(&message) },
                    None => self.push(Kind::Error, &message),
                }
                if let Some(h) = hint {
                    self.push(Kind::Info, &h);
                }
            }
        }
    }

    /// Handle a key. Returns a line to hand to the session.
    fn key(&mut self, k: KeyEvent) -> Option<String> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('d') if ctrl && self.input.is_empty() => self.quit = true,
            KeyCode::Char('u') if ctrl => {
                self.input.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.input.len(),
            KeyCode::Char(c) if !ctrl => {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
            }
            KeyCode::Enter => return self.submit(),
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.input.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.input.len() => {
                self.input.remove(self.cursor);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.input.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.len(),
            KeyCode::Esc => {
                self.input.clear();
                self.cursor = 0;
                self.recall_pos = None;
            }
            KeyCode::PageUp => self.scroll = self.scroll.saturating_add(10),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Up if k.modifiers.contains(KeyModifiers::SHIFT) => self.scroll = self.scroll.saturating_add(3),
            KeyCode::Down if k.modifiers.contains(KeyModifiers::SHIFT) => self.scroll = self.scroll.saturating_sub(3),
            KeyCode::Up => self.recall_step(true),
            KeyCode::Down => self.recall_step(false),
            _ => {}
        }
        None
    }

    fn recall_step(&mut self, back: bool) {
        if self.recall.is_empty() {
            return;
        }
        let pos = match (self.recall_pos, back) {
            (None, true) => Some(self.recall.len() - 1),
            (None, false) => None,
            (Some(p), true) => Some(p.saturating_sub(1)),
            (Some(p), false) if p + 1 < self.recall.len() => Some(p + 1),
            (Some(_), false) => None,
        };
        self.recall_pos = pos;
        self.input = pos.map(|p| self.recall[p].chars().collect()).unwrap_or_default();
        self.cursor = self.input.len();
    }

    fn submit(&mut self) -> Option<String> {
        if self.busy {
            return None;
        }
        let line: String = self.input.iter().collect::<String>().trim().to_string();
        self.input.clear();
        self.cursor = 0;
        self.recall_pos = None;
        if line.is_empty() {
            return None;
        }
        if self.recall.last() != Some(&line) {
            self.recall.push(line.clone());
        }
        if line.eq_ignore_ascii_case("/clear") {
            self.messages.clear();
        }
        self.push(Kind::User, &line);
        Some(line)
    }

    fn draw(&self, f: &mut Frame) {
        let area = f.size();
        f.render_widget(Block::default().style(Style::default().bg(BG)), area);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1), Constraint::Min(3), Constraint::Length(3)])
            .split(area);

        let header = Paragraph::new(Line::from(vec![
            Span::styled(" SAGE chat", Style::default().fg(GREEN).add_modifier(Modifier::BOLD)),
            Span::styled("  answers from what you've taught it, with sources", Style::default().fg(PURPLE)),
            Span::styled(format!("  v{}", env!("CARGO_PKG_VERSION")), Style::default().fg(DIM)),
        ]))
        .style(Style::default().bg(BG));
        f.render_widget(header, rows[0]);

        let sep = || Span::styled("  │  ", Style::default().fg(DIM));
        let mut bar = vec![
            Span::styled(" ◉ ", Style::default().fg(CYAN)),
            Span::styled(self.status.answers.clone(), Style::default().fg(CYAN)),
            sep(),
            Span::styled(format!("knowledge: {}", self.status.knowledge), Style::default().fg(TEXT)),
            sep(),
            Span::styled(
                format!("context: {} turn{}", self.status.turns, plural(self.status.turns)),
                Style::default().fg(DIM),
            ),
        ];
        if self.busy {
            bar.push(sep());
            bar.push(Span::styled("◌ working…", Style::default().fg(PURPLE).add_modifier(Modifier::BOLD)));
        } else if self.scroll > 0 {
            bar.push(sep());
            bar.push(Span::styled("↑ scrolled (PgDn to return)", Style::default().fg(DIM)));
        }
        f.render_widget(Paragraph::new(Line::from(bar)).style(Style::default().bg(BAR_BG)), rows[1]);

        let chat_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(DIM_GREEN))
            .style(Style::default().bg(BG));
        let inner = chat_block.inner(rows[2]);
        let lines = self.chat_lines(inner.width as usize);
        let height = inner.height as usize;
        let max_scroll = lines.len().saturating_sub(height);
        let offset = self.scroll.min(max_scroll);
        let start = max_scroll - offset;
        let mut visible: Vec<Line> = lines.into_iter().skip(start).take(height).collect();
        if offset > 0 {
            if let Some(first) = visible.first_mut() {
                *first =
                    Line::from(Span::styled(" ↑ more above", Style::default().fg(CYAN).add_modifier(Modifier::BOLD)));
            }
        }
        f.render_widget(Paragraph::new(visible).block(chat_block).style(Style::default().bg(BG)), rows[2]);

        let input_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(if self.busy { DIM } else { GREEN }))
            .title(Span::styled(" you ", Style::default().fg(GREEN).add_modifier(Modifier::BOLD)))
            .title_bottom(
                Line::from(Span::styled(
                    " Enter: send · /help · ↑↓: earlier input · PgUp/PgDn: scroll · Ctrl-C: quit ",
                    Style::default().fg(DIM),
                ))
                .alignment(Alignment::Right),
            )
            .style(Style::default().bg(BG));
        let width = input_block.inner(rows[3]).width as usize;
        f.render_widget(Paragraph::new(self.input_line(width)).block(input_block), rows[3]);
    }

    /// The input with a block cursor, scrolled horizontally so the cursor stays visible.
    fn input_line(&self, width: usize) -> Line<'static> {
        let width = width.max(2);
        let start = (self.cursor + 1).saturating_sub(width);
        let before: String = self.input[start..self.cursor].iter().collect();
        let at: String = self.input.get(self.cursor).map(|c| c.to_string()).unwrap_or_else(|| " ".into());
        let after_end = (start + width).min(self.input.len());
        let after: String = if self.cursor < after_end {
            self.input[self.cursor + 1..after_end].iter().collect()
        } else {
            String::new()
        };
        Line::from(vec![
            Span::styled(before, Style::default().fg(Color::White)),
            Span::styled(at, Style::default().fg(BG).bg(if self.busy { DIM } else { GREEN })),
            Span::styled(after, Style::default().fg(Color::White)),
        ])
    }

    fn chat_lines(&self, width: usize) -> Vec<Line<'static>> {
        let body = width.saturating_sub(PREFIX_WIDTH).max(10);
        let mut out: Vec<Line<'static>> = Vec::new();
        for (i, m) in self.messages.iter().enumerate() {
            if m.kind == Kind::User && i > 0 {
                out.push(Line::from(""));
            }
            let (prefix, pstyle, tstyle) = m.kind.look();
            let text = if m.kind == Kind::Sage && m.text.is_empty() { "…" } else { m.text.as_str() };
            for (j, l) in wrap_text(text, body).into_iter().enumerate() {
                let p = if j == 0 { prefix } else { "       " };
                out.push(Line::from(vec![Span::styled(p, pstyle), Span::styled(l, tstyle)]));
            }
        }
        out
    }
}

/// Leaves the alternate screen and raw mode when dropped (also when unwinding).
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        if let Err(e) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(e);
        }
        Ok(TerminalGuard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    let _ = execute!(io::stdout(), LeaveAlternateScreen, crossterm::cursor::Show);
    let _ = disable_raw_mode();
}

fn run_tui(sage: Sage, opts: &ChatOptions) -> Result<(), Box<dyn Error>> {
    let (tx, rx) = mpsc::channel::<UiMsg>();
    // App notices (a v0.6 upgrade, a failed access record) go on screen, not to stderr.
    let sage = {
        let tx = tx.clone();
        sage.with_notice_sink(move |m| {
            let _ = tx.send(UiMsg::Event(ChatEvent::Info(m.to_string())));
        })
    };
    let emit: Emit = {
        let tx = tx.clone();
        Arc::new(move |ev| {
            let _ = tx.send(UiMsg::Event(ev));
        })
    };
    // An unreadable store is an error before the screen changes.
    sage.store()?;

    // A panic on this thread must not leave the terminal in raw mode.
    let ui_thread = thread::current().id();
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if thread::current().id() == ui_thread {
            restore_terminal();
        }
        previous_hook(info);
    }));

    // The session works on a worker thread (starting it can take a moment: the store is
    // read and the LLM probed), and comes back when it's done.
    let mut worker = {
        let (tx, emit, opts) = (tx.clone(), Arc::clone(&emit), opts.clone());
        thread::spawn(move || {
            let _ = match ChatSession::start(sage, &opts, &emit) {
                Ok(s) => tx.send(UiMsg::Done(Box::new(s), Flow::Continue)),
                Err(e) => tx.send(UiMsg::Failed(e.to_string())),
            };
        })
    };

    let mut ui = Ui::new();
    let mut session: Option<Box<ChatSession>> = None;
    let mut failed: Option<String> = None;
    let guard = TerminalGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    while !ui.quit {
        // Read before draining: a worker seen finished here has sent everything it will send.
        let worker_finished = worker.is_finished();
        while let Ok(msg) = rx.try_recv() {
            match msg {
                UiMsg::Event(ev) => ui.apply(ev),
                UiMsg::Done(s, flow) => {
                    ui.status = s.status();
                    ui.busy = false;
                    ui.quit |= flow == Flow::Quit;
                    session = Some(s);
                }
                UiMsg::Failed(e) => failed = Some(e),
            }
        }
        if failed.is_none() && session.is_none() && worker_finished {
            failed = Some("the chat session stopped unexpectedly".into());
        }
        if ui.quit || failed.is_some() {
            break;
        }
        terminal.draw(|f| ui.draw(f))?;
        if !event::poll(Duration::from_millis(40))? {
            continue;
        }
        if let Event::Key(k) = event::read()? {
            if k.kind == KeyEventKind::Release {
                continue;
            }
            if let Some(line) = ui.key(k) {
                if let Some(mut s) = session.take() {
                    ui.busy = true;
                    let (tx, emit) = (tx.clone(), Arc::clone(&emit));
                    worker = thread::spawn(move || {
                        let flow = s.handle_line(&line, &emit);
                        let _ = tx.send(UiMsg::Done(s, flow));
                    });
                }
            }
        }
    }
    drop(terminal);
    drop(guard);
    match failed {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

// ── Text helpers ─────────────────────────────────────────────────────────────────────────────

/// Drop emoji (double-width glyphs that break the layout) and control characters (escape
/// sequences from a document must not reach the terminal). Newlines are kept.
/// `text` without `[n]`-style citation markers (and the space before them).
fn strip_citation_markers(text: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\s*\[\s*(?:sources?\s*)?\d{1,3}(?:\s*(?:,|;|&|-|–|—|and)\s*(?:sources?\s*)?\d{1,3})*\s*\]").unwrap());
    re.replace_all(text, "").into_owned()
}

fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|&c| !is_emoji(c))
        .map(|c| {
            if c == '\n' {
                c
            } else if c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn is_emoji(c: char) -> bool {
    let cp = c as u32;
    (0x1F300..=0x1FAFF).contains(&cp)
        || (0x2600..=0x26FF).contains(&cp)
        || (0xFE00..=0xFE0F).contains(&cp)
        || (0xE0020..=0xE007F).contains(&cp)
        || cp == 0x200D
        || cp == 0x20E3
}

/// Word-wrap `text` to `width` characters per line. Newlines start new lines, runs of
/// spaces are kept (aligned columns stay aligned), words longer than a line are split.
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut len = 0usize;
        let mut wrapped = false;
        for (i, word) in para.split(' ').enumerate() {
            let wlen = word.chars().count();
            // A space before every word but the first; none at the start of a wrapped line.
            let sep = usize::from(i > 0 && !(wrapped && len == 0));
            if len + sep + wlen <= width {
                if sep == 1 {
                    line.push(' ');
                }
                line.push_str(word);
                len += sep + wlen;
                continue;
            }
            if len > 0 {
                out.push(std::mem::take(&mut line));
            }
            wrapped = true;
            let mut chars: Vec<char> = word.chars().collect();
            while chars.len() > width {
                out.push(chars.drain(..width).collect());
            }
            line = chars.into_iter().collect();
            len = line.chars().count();
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_keeps_indentation_and_splits_long_words() {
        assert_eq!(wrap_text("alpha beta gamma", 11), vec!["alpha beta", "gamma"]);
        assert_eq!(wrap_text("  /sources   what", 40), vec!["  /sources   what"]);
        assert_eq!(wrap_text("one\ntwo", 10), vec!["one", "two"]);
        assert_eq!(wrap_text("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(wrap_text("", 5), vec![""]);
        for l in wrap_text("Heron Deployment Guide › Environments › Production — /tmp/x/heron.md", 20) {
            assert!(l.chars().count() <= 20, "{l}");
        }
    }

    #[test]
    fn learn_arguments() {
        let p = |s: &str| parse_learn_arg(s).map(|(p, r)| (p.to_string_lossy().into_owned(), r));
        assert_eq!(p("notes/a.md"), Some(("notes/a.md".into(), false)));
        assert_eq!(p("-r notes"), Some(("notes".into(), true)));
        assert_eq!(p("notes -r"), Some(("notes".into(), true)));
        assert_eq!(p("\"my notes\" --recursive"), Some(("my notes".into(), true)));
        assert_eq!(p("my notes/a-r.md"), Some(("my notes/a-r.md".into(), false)));
        assert_eq!(p("-r"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn history_drops_citation_markers() {
        assert_eq!(strip_citation_markers("A half plot costs 25 euros [1]. Plots open in May [1, 2]."), "A half plot costs 25 euros. Plots open in May.");
    }

    #[test]
    fn sanitize_drops_escapes_and_emoji() {
        assert_eq!(sanitize("a\x1b[31mb\tc\nd 🚀e › f"), "a [31mb c\nd e › f");
    }
}
