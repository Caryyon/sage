//! Integration test for the SAGE Knowledge Loop.
//!
//! Tests the full cycle: Text → NCA Grid → Knowledge Context → LLM Response
//! Uses a mock inference engine to verify the knowledge augmentation pipeline.


use sage::inference::{ChatMessage, ChatRole, InferenceEngine};
use sage::knowledge_loop::KnowledgeLoop;
use std::error::Error;
use std::sync::{Arc, Mutex};

/// Mock engine that captures the system prompt so we can verify knowledge injection
struct CapturingEngine {
    system_prompts: Mutex<Vec<String>>,
    response: String,
}

impl CapturingEngine {
    fn new(response: &str) -> Self {
        Self {
            system_prompts: Mutex::new(Vec::new()),
            response: response.to_string(),
        }
    }

    fn last_system_prompt(&self) -> Option<String> {
        self.system_prompts.lock().unwrap().last().cloned()
    }
}

impl InferenceEngine for CapturingEngine {
    fn generate(&self, _prompt: &str, _max_tokens: usize) -> Result<String, Box<dyn Error>> {
        Ok(self.response.clone())
    }

    fn chat(&self, messages: &[ChatMessage], _max_tokens: usize) -> Result<String, Box<dyn Error>> {
        if let Some(sys) = messages.iter().find(|m| m.role == ChatRole::System) {
            self.system_prompts
                .lock()
                .unwrap()
                .push(sys.content.clone());
        }
        Ok(self.response.clone())
    }

    fn generate_streaming(
        &self,
        _prompt: &str,
        _max_tokens: usize,
        mut cb: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        cb(&self.response);
        Ok(())
    }

    fn chat_streaming(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
        mut cb: Box<dyn FnMut(&str) + Send>,
    ) -> Result<(), Box<dyn Error>> {
        let _ = self.chat(messages, max_tokens)?;
        cb(&self.response);
        Ok(())
    }

    fn name(&self) -> &str {
        "capturing-mock"
    }
    fn is_available(&self) -> bool {
        true
    }
}

#[test]
fn test_knowledge_loop_encodes_and_grows() {
    // Hermetic: default paths resolve inside a temp data dir.
    let _home_dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(_home_dir.path());
    let engine = Arc::new(CapturingEngine::new("Got it!"));
    let mut kl = KnowledgeLoop::new(engine).offline();

    let before = kl.active_cells();
    let _ = kl.chat("Rust is great for systems programming").unwrap();
    let after = kl.active_cells();

    assert!(
        after > before,
        "NCA grid should grow after chat: before={}, after={}",
        before,
        after
    );
}

#[test]
fn test_knowledge_context_injected_into_system_prompt() {
    // Hermetic: default paths resolve inside a temp data dir.
    let _home_dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(_home_dir.path());
    let engine = Arc::new(CapturingEngine::new("I remember!"));
    // Local synthesis off: the router used to send this "simple" question to
    // LocalSynthesizer, so the engine (and its system prompt) was never called —
    // that, not stochasticity, is why the assertion was dropped in a58e8cc.
    let mut kl = KnowledgeLoop::new(engine.clone())
        .offline()
        .with_local_synthesis(false);
    kl.relevance_threshold = 0.01;

    // Directly encode knowledge (bypass chat to control exactly what's stored)
    kl.encode("The secret password is swordfish", 0.95);

    let reply = kl.chat("What is the secret password?").unwrap();
    assert_eq!(reply, "I remember!", "reply must come from the engine");

    let prompt = engine
        .last_system_prompt()
        .expect("the engine's chat() must be called with a system prompt");
    assert!(prompt.contains("SAGE"), "base system prompt missing: {prompt}");
    assert!(
        prompt.contains("The secret password is swordfish"),
        "retrieved knowledge must be injected into the system prompt:\n{prompt}"
    );
}

#[test]
fn test_brain_survives_save_load_cycle() {
    // Hermetic: default paths resolve inside a temp data dir.
    let _home_dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(_home_dir.path());
    let path_buf = _home_dir.path().join("brain.bin");
    let path = path_buf.to_str().unwrap();

    let engine = Arc::new(CapturingEngine::new("ok"));
    let cells_before;

    // Phase 1: populate brain
    {
        let mut kl = KnowledgeLoop::new(engine.clone()).offline().with_brain_path(path);
        kl.encode("Integration test knowledge alpha", 0.9);
        kl.encode("Integration test knowledge beta", 0.9);
        let _ = kl.chat("Remember this conversation").unwrap();
        kl.save_brain().unwrap();
        cells_before = kl.active_cells();
        assert!(cells_before > 0, "Should have active cells before save");
    }

    // Phase 2: load and verify
    {
        let mut kl = KnowledgeLoop::new(engine).offline().with_brain_path(path);
        kl.load_brain().unwrap();
        assert_eq!(kl.active_cells(), cells_before, "load should restore every active cell");
        let ctx = kl
            .retrieve_knowledge("Integration test knowledge alpha")
            .expect("restored brain should answer an exact-match query");
        assert!(ctx.contains("Integration test knowledge alpha"), "{ctx}");
    }
}

#[test]
fn test_multiple_conversations_accumulate_knowledge() {
    // Hermetic: default paths resolve inside a temp data dir.
    let _home_dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(_home_dir.path());
    let engine = Arc::new(CapturingEngine::new("Noted."));
    let mut kl = KnowledgeLoop::new(engine).offline();

    let topics = [
        "My cat's name is Whiskers",
        "I work as a software engineer",
        "My favorite language is Rust",
        "I live in Austin, Texas",
        "I enjoy hiking on weekends",
    ];

    let mut prev_cells = 0;
    for topic in &topics {
        let _ = kl.chat(topic).unwrap();
        let cells = kl.active_cells();
        assert!(
            cells >= prev_cells,
            "Knowledge should accumulate: topic='{}', before={}, after={}",
            topic,
            prev_cells,
            cells
        );
        prev_cells = cells;
    }

    assert!(
        kl.active_cells() > 5,
        "Should have substantial knowledge after 5 conversations"
    );
}
