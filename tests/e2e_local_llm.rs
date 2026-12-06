//! E2E tests for local LLM fallback behavior
//!
//! Tests that verify the generation engine selection and fallback logic.

use sage::inference::local_llm::{get_preset, LocalLLM, MODEL_PRESETS};
use sage::inference::ollama::OllamaEngine;
use sage::inference::{detect_generation_backend_with, GenerationBackend};

/// An Ollama endpoint nothing listens on (TCP discard port on loopback): the probe
/// fails fast and deterministically, without contacting a real Ollama.
fn unreachable_ollama() -> OllamaEngine {
    OllamaEngine::new(None, Some("http://127.0.0.1:9".to_string()))
}

/// The default local model path is `<data dir>/model.gguf`, and it is absent in an
/// empty data dir.
#[test]
fn test_local_llm_model_exists_when_no_model() {
    let dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(dir.path());
    assert_eq!(LocalLLM::default_path(), dir.path().join("model.gguf"));
    assert!(!LocalLLM::model_exists());
}

/// With no local model, no downloaded embedded model and no Ollama, detection must
/// report Offline — and must not download anything to find that out.
#[test]
fn test_generation_backend_detection() {
    let dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(dir.path());

    let backend = detect_generation_backend_with(&unreachable_ollama());
    assert!(
        matches!(backend, GenerationBackend::Offline),
        "expected Offline, got {backend}"
    );
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        0,
        "detection must not create or download anything in the data dir"
    );
}

/// A model file at the default path is detected as the local backend.
#[test]
#[cfg(not(feature = "local-llm"))]
fn test_generation_backend_detects_local_model_file() {
    let dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(dir.path());
    std::fs::write(dir.path().join("model.gguf"), vec![0u8; 2 * 1_048_576]).unwrap();

    match detect_generation_backend_with(&unreachable_ollama()) {
        GenerationBackend::Local { model_size, .. } => assert_eq!(model_size, "2MB"),
        other => panic!("expected Local, got {other}"),
    }
}

/// Test that model presets are properly defined
#[test]
fn test_sage_model_list_shows_presets() {
    // Verify all expected presets exist
    assert!(
        get_preset("phi3-mini").is_some(),
        "phi3-mini preset should exist"
    );
    assert!(
        get_preset("tinyllama").is_some(),
        "tinyllama preset should exist"
    );
    assert!(
        get_preset("mistral-7b").is_some(),
        "mistral-7b preset should exist"
    );

    // Verify presets have required fields
    for preset in MODEL_PRESETS {
        assert!(!preset.name.is_empty(), "Preset name should not be empty");
        assert!(!preset.size.is_empty(), "Preset size should not be empty");
        assert!(
            !preset.description.is_empty(),
            "Preset description should not be empty"
        );
        assert!(!preset.url.is_empty(), "Preset URL should not be empty");
        assert!(
            preset.url.starts_with("https://"),
            "Preset URL should be HTTPS"
        );
        assert!(
            !preset.filename.is_empty(),
            "Preset filename should not be empty"
        );
        assert!(
            preset.filename.ends_with(".gguf"),
            "Preset filename should end with .gguf"
        );
    }

    // Verify there are exactly 3 presets as specified
    assert_eq!(
        MODEL_PRESETS.len(),
        3,
        "Should have exactly 3 model presets"
    );
}

/// Test that GenerationBackend formats correctly
#[test]
fn test_generation_backend_display() {
    let local = GenerationBackend::Local {
        model_name: "phi3-mini".to_string(),
        model_size: "2.3GB".to_string(),
    };
    assert_eq!(format!("{}", local), "local (phi3-mini, 2.3GB)");

    let ollama = GenerationBackend::Ollama {
        model: "qwen2.5:14b".to_string(),
    };
    assert_eq!(format!("{}", ollama), "Ollama (qwen2.5:14b)");

    let embedded = GenerationBackend::Embedded {
        model_name: "SmolLM2".to_string(),
    };
    assert_eq!(format!("{}", embedded), "embedded (SmolLM2)");

    let offline = GenerationBackend::Offline;
    assert_eq!(format!("{}", offline), "offline (retrieval only)");
}

/// Fallback chain: with no local model the backend is never Local.
#[test]
fn test_generation_falls_back_when_no_local_model() {
    let dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(dir.path());
    assert!(!LocalLLM::model_exists());
    let backend = detect_generation_backend_with(&unreachable_ollama());
    assert!(
        !matches!(backend, GenerationBackend::Local { .. }),
        "Should not detect local backend when no model exists, got {backend}"
    );
}

/// Test that nonexistent preset returns None
#[test]
fn test_get_preset_nonexistent() {
    assert!(
        get_preset("nonexistent-model").is_none(),
        "Nonexistent preset should return None"
    );
    assert!(
        get_preset("").is_none(),
        "Empty preset name should return None"
    );
    assert!(
        get_preset("phi3").is_none(),
        "Partial preset name should return None"
    );
}
