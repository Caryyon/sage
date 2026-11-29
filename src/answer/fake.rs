//! A scripted [`InferenceEngine`] for hermetic answer tests.

use std::error::Error;
use std::sync::Mutex;

use crate::inference::{ChatMessage, InferenceEngine};

enum Behaviour {
    Reply(String),
    Fail(String),
    MustNotBeCalled,
}

/// Records every message list it receives and replies with canned text (streamed in a few
/// pieces by `chat_streaming`), fails with a canned error, or panics if it is called at all.
pub(crate) struct FakeEngine {
    behaviour: Behaviour,
    calls: Mutex<Vec<(Vec<ChatMessage>, usize)>>,
}

impl FakeEngine {
    pub fn replying(text: &str) -> Self {
        Self {
            behaviour: Behaviour::Reply(text.to_string()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn failing(err: &str) -> Self {
        Self {
            behaviour: Behaviour::Fail(err.to_string()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn must_not_be_called() -> Self {
        Self {
            behaviour: Behaviour::MustNotBeCalled,
            calls: Mutex::new(Vec::new()),
        }
    }

    /// Each call's messages and `max_tokens`.
    pub fn calls(&self) -> Vec<(Vec<ChatMessage>, usize)> {
        self.calls.lock().unwrap().clone()
    }

    fn respond(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
    ) -> Result<String, Box<dyn Error>> {
        match &self.behaviour {
            Behaviour::MustNotBeCalled => panic!("FakeEngine: the engine must not be called here"),
            Behaviour::Fail(e) => {
                self.calls
                    .lock()
                    .unwrap()
                    .push((messages.to_vec(), max_tokens));
                Err(e.clone().into())
            }
            Behaviour::Reply(t) => {
                self.calls
                    .lock()
                    .unwrap()
                    .push((messages.to_vec(), max_tokens));
                Ok(t.clone())
            }
        }
    }
}

/// Split into ~3 pieces on char boundaries.
fn pieces(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let step = chars.len().div_ceil(3).max(1);
    chars.chunks(step).map(|c| c.iter().collect()).collect()
}

impl InferenceEngine for FakeEngine {
    fn generate(&self, _prompt: &str, _max_tokens: usize) -> Result<String, Box<dyn Error>> {
        panic!("FakeEngine: answering must use chat, not generate")
    }

    fn chat(&self, messages: &[ChatMessage], max_tokens: usize) -> Result<String, Box<dyn Error>> {
        self.respond(messages, max_tokens)
    }

    fn generate_streaming(
        &self,
        _prompt: &str,
        _max_tokens: usize,
        _callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        panic!("FakeEngine: answering must use chat_streaming, not generate_streaming")
    }

    fn chat_streaming(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        mut callback: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let text = self.respond(messages, max_tokens)?;
        for p in pieces(&text) {
            callback(&p);
        }
        Ok(())
    }

    fn name(&self) -> &str {
        "fake"
    }

    fn is_available(&self) -> bool {
        true
    }
}
