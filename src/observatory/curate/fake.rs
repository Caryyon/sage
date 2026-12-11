//! A scripted writing model for hermetic tests (curate's own and the server's).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::llm::{CurateLlm, Finish, GenOptions, LlmError, Placement};
use super::{followup::REWRITE_SYSTEM, BATCH_CHECKER_SYSTEM, CHECKER_SYSTEM, SAFETY_SYSTEM, SELF_CHECK_SYSTEM, VERIFY_SYSTEM};
use crate::inference::ChatMessage;

/// What [`FakeLlm`] writes unless told otherwise.
pub(crate) const GOOD: &str =
    "From what I've read in The Lighthouse, every night the old keeper climbed the tower and lit the great lamp [1].";

/// A scripted writing model.
pub(crate) struct FakeLlm {
    pub placement: Mutex<Result<Placement, LlmError>>,
    /// Where the model is after `load()`.
    pub after_load: Mutex<Placement>,
    pub load_delay: Mutex<Duration>,
    pub label: Mutex<String>,
    /// What the second look ([`SELF_CHECK_SYSTEM`]) replies.
    pub self_check: Mutex<String>,
    pub answer: Mutex<String>,
    /// What the follow-up rewrite ([`REWRITE_SYSTEM`]) replies (empty: turned down, the rules'
    /// rewrite is searched).
    pub rewrite: Mutex<String>,
    /// What the feedback classifier ([`followup::FEEDBACK_SYSTEM`]) replies.
    pub feedback: Mutex<String>,
    /// What the search-query writer ([`requery::SEARCH_QUERY_SYSTEM`]) replies.
    pub search_query: Mutex<String>,
    /// What the writer replies when asked once more for a fuller answer (`None`: `answer`).
    pub redraft: Mutex<Option<String>>,
    /// What the checking model replies, for every sentence.
    pub picks: Mutex<String>,
    /// The strict second look's verdict for every sentence ("yes" or "no").
    pub verify: Mutex<String>,
    /// Between streamed pieces of the answer.
    pub piece_delay: Mutex<Duration>,
    pub write_error: Mutex<Option<LlmError>>,
    pub finish: Mutex<Finish>,
    pub calls: Mutex<Vec<&'static str>>,
    pub prompts: Mutex<Vec<Vec<ChatMessage>>>,
    pub writing: AtomicUsize,
    pub max_writing: AtomicUsize,
    /// Writes that ended early (stopped by the guard or cancelled).
    pub cut_short: AtomicUsize,
}

impl FakeLlm {
    pub fn new() -> Self {
        FakeLlm {
            placement: Mutex::new(Ok(Placement::OnGpu)),
            after_load: Mutex::new(Placement::OnGpu),
            load_delay: Mutex::new(Duration::ZERO),
            label: Mutex::new("OK".into()),
            self_check: Mutex::new("NO".into()),
            answer: Mutex::new(GOOD.into()),
            rewrite: Mutex::new(String::new()),
            feedback: Mutex::new("NEW".into()),
            search_query: Mutex::new(String::new()),
            redraft: Mutex::new(None),
            picks: Mutex::new("1".into()),
            verify: Mutex::new("no".into()),
            piece_delay: Mutex::new(Duration::ZERO),
            write_error: Mutex::new(None),
            finish: Mutex::new(Finish::Stop),
            calls: Mutex::new(Vec::new()),
            prompts: Mutex::new(Vec::new()),
            writing: AtomicUsize::new(0),
            max_writing: AtomicUsize::new(0),
            cut_short: AtomicUsize::new(0),
        }
    }

    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    pub fn count(&self, what: &str) -> usize {
        self.calls().iter().filter(|c| **c == what).count()
    }
}

/// Counts a write until it ends, however it ends (a cancelled future included).
struct Writing<'a>(&'a FakeLlm, bool);

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.writing.fetch_sub(1, Ordering::SeqCst);
        if !self.1 {
            self.0.cut_short.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[async_trait::async_trait]
impl CurateLlm for FakeLlm {
    fn model(&self) -> &str {
        "fake:7b"
    }

    async fn placement(&self) -> Result<Placement, LlmError> {
        self.calls.lock().unwrap().push("placement");
        self.placement.lock().unwrap().clone()
    }

    async fn load(&self) -> Result<(), LlmError> {
        self.calls.lock().unwrap().push("load");
        let d = *self.load_delay.lock().unwrap();
        tokio::time::sleep(d).await;
        let after = self.after_load.lock().unwrap().clone();
        *self.placement.lock().unwrap() = Ok(after);
        Ok(())
    }

    async fn unload(&self) -> Result<(), LlmError> {
        self.calls.lock().unwrap().push("unload");
        *self.placement.lock().unwrap() = Ok(Placement::NotLoaded { others: vec![] });
        Ok(())
    }

    async fn chat(
        &self,
        messages: &[ChatMessage],
        _opts: &GenOptions,
        on_piece: &mut (dyn for<'s> FnMut(&'s str) -> bool + Send),
    ) -> Result<Finish, LlmError> {
        self.prompts.lock().unwrap().push(messages.to_vec());
        if messages[0].content == SAFETY_SYSTEM {
            self.calls.lock().unwrap().push("pre-check");
            let label = self.label.lock().unwrap().clone();
            on_piece(&label);
            return Ok(Finish::Stop);
        }
        if messages[0].content == SELF_CHECK_SYSTEM {
            self.calls.lock().unwrap().push("self-check");
            let reply = self.self_check.lock().unwrap().clone();
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == REWRITE_SYSTEM {
            self.calls.lock().unwrap().push("rewrite");
            let reply = self.rewrite.lock().unwrap().clone();
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == super::followup::FEEDBACK_SYSTEM {
            self.calls.lock().unwrap().push("feedback");
            let reply = self.feedback.lock().unwrap().clone();
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == super::requery::SEARCH_QUERY_SYSTEM {
            self.calls.lock().unwrap().push("search-query");
            let reply = self.search_query.lock().unwrap().clone();
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == BATCH_CHECKER_SYSTEM {
            // The same picks for every numbered sentence.
            self.calls.lock().unwrap().push("batch-check");
            let picks = self.picks.lock().unwrap().clone();
            let n = messages[1].content.split("Sentences:\n").nth(1).map_or(0, |s| {
                s.lines().take_while(|l| l.split_once(". ").is_some_and(|(k, _)| k.parse::<usize>().is_ok())).count()
            });
            let reply = (1..=n).map(|i| format!("{i}: {picks}")).collect::<Vec<_>>().join("\n");
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == VERIFY_SYSTEM {
            // The strict second look: "no" to every sentence unless a test says otherwise.
            self.calls.lock().unwrap().push("verify");
            let verdict = self.verify.lock().unwrap().clone();
            let n = messages[1].content.split("Sentences:\n").nth(1).map_or(0, |s| {
                s.lines().take_while(|l| l.split_once(". ").is_some_and(|(k, _)| k.parse::<usize>().is_ok())).count()
            });
            let reply = (1..=n).map(|i| format!("{i}: {verdict}")).collect::<Vec<_>>().join("\n");
            on_piece(&reply);
            return Ok(Finish::Stop);
        }
        if messages[0].content == CHECKER_SYSTEM {
            self.calls.lock().unwrap().push("check");
            let picks = self.picks.lock().unwrap().clone();
            on_piece(&picks);
            return Ok(Finish::Stop);
        }
        self.calls.lock().unwrap().push("write");
        if let Some(e) = self.write_error.lock().unwrap().clone() {
            return Err(e);
        }
        let now = self.writing.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_writing.fetch_max(now, Ordering::SeqCst);
        let mut w = Writing(self, false);
        let asked_again = messages.last().is_some_and(|m| m.content == super::REDRAFT_SHORT || m.content == super::REDRAFT_NONE || m.content == super::REDRAFT_NONE_CONCISE);
        let answer = match self.redraft.lock().unwrap().clone() {
            Some(r) if asked_again => r,
            _ => self.answer.lock().unwrap().clone(),
        };
        let delay = *self.piece_delay.lock().unwrap();
        let chars: Vec<char> = answer.chars().collect();
        for piece in chars.chunks(7) {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let p: String = piece.iter().collect();
            if !on_piece(&p) {
                return Ok(Finish::Aborted);
            }
        }
        w.1 = true;
        Ok(*self.finish.lock().unwrap())
    }
}

