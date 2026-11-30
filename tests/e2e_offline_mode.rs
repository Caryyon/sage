//! Offline Mode E2E Tests
//!
//! SAGE operating without Ollama or network dependencies. "Offline" here is the
//! encoder's hash mode (`ollama_url = None`): deterministic, no Ollama calls, no
//! fastembed model download. Probes of an unreachable Ollama use local ports only.
//! The Ollama-down → fastembed fallback needs the model (a download), so the one
//! test that exercises it is `#[ignore]`d with the reason.

use sage::distributed_knowledge::encoder::{
    detect_embedding_status, encode_text, ollama_embeddings_available, EmbeddingStatus,
    EncoderConfig,
};
use sage::distributed_knowledge::{KnowledgeStore, NCAKnowledge};
use std::time::{Duration, Instant};

fn hash_config() -> EncoderConfig {
    EncoderConfig {
        ollama_url: None,
        ..Default::default()
    }
}

/// A dead Ollama URL is detected as unavailable, quickly (connection refused).
#[test]
fn test_initializes_without_ollama() {
    let config = EncoderConfig {
        ollama_url: Some("http://127.0.0.1:19999".to_string()),
        ..Default::default()
    };

    let start = Instant::now();
    let available = ollama_embeddings_available(&config);
    let elapsed = start.elapsed();

    assert!(!available, "Should not detect Ollama on a dead port");
    assert!(
        elapsed < Duration::from_secs(2),
        "Probing a dead Ollama should take <2s, took {:?}",
        elapsed
    );
}

/// Encode and retrieve with no embedding service: every fact is found by its own
/// text, and ranked first.
#[test]
fn test_encode_retrieve_without_ollama() {
    let mut store = NCAKnowledge::new().offline();

    let facts = [
        "The Earth orbits the Sun",
        "Water is composed of hydrogen and oxygen",
        "Computers use binary code",
        "Plants perform photosynthesis",
        "Sound travels faster in water than air",
    ];

    for fact in &facts {
        let pos = store.encode(fact, 0.9);
        assert!(pos.0 < 256 && pos.1 < 256, "Encode position should be valid");
    }

    for fact in &facts {
        let results = store.query(fact, 5);
        assert_eq!(
            results.first().and_then(|r| r.text.as_deref()),
            Some(*fact),
            "exact-text query should return its own fact first; got {:?}",
            results.iter().map(|r| r.text.clone()).collect::<Vec<_>>()
        );
    }

    // spread_radius 0: one active cell per distinct fact.
    assert_eq!(store.active_knowledge(0.01).len(), facts.len());
}

/// The status shown to users matches what `encode_text` will actually use.
#[test]
fn test_embedding_status_reflects_reality() {
    let status_none = detect_embedding_status(&hash_config());
    assert_eq!(
        status_none,
        EmbeddingStatus::HashFallback,
        "ollama_url = None means hash encoding"
    );
    let features = encode_text("status check", &hash_config());
    assert!(!features.is_semantic, "and encode_text agrees: hash, not semantic");

    let status_str = format!("{}", status_none);
    assert!(
        status_str.contains("hash"),
        "Status message should name the hash backend: {}",
        status_str
    );
}

/// With Ollama down, status never claims Ollama. This goes through the fastembed
/// fallback, which loads (and on first use downloads) its model.
#[test]
#[ignore = "needs network: with Ollama down the encoder falls back to fastembed, which downloads its model"]
fn test_embedding_status_with_dead_ollama_never_reports_ollama() {
    let _home_dir = tempfile::tempdir().unwrap();
    let _home = sage::paths::HomeGuard::new(_home_dir.path());
    let config_dead = EncoderConfig {
        ollama_url: Some("http://127.0.0.1:19999".to_string()),
        ..Default::default()
    };
    match detect_embedding_status(&config_dead) {
        EmbeddingStatus::Ollama { .. } => panic!("Should not report Ollama available on dead port"),
        EmbeddingStatus::Fastembed { dim, .. } => assert_eq!(dim, 384),
        EmbeddingStatus::HashFallback => {}
    }
}

/// Test: Encoding is deterministic for the same input (hash fallback).
///
/// Given the same input text, hash fallback should produce the same
/// grid position (for reproducibility).
#[test]
fn test_hash_encoding_deterministic() {
    let config = hash_config();

    // Encode same text twice
    let text = "deterministic encoding test";
    let features1 = encode_text(text, &config);
    let features2 = encode_text(text, &config);

    assert_eq!(
        features1.values, features2.values,
        "Hash features must be bit-identical for the same input"
    );

    // Positions should match
    let mut store1 = NCAKnowledge::new().offline();
    let mut store2 = NCAKnowledge::new().offline();

    let pos1 = store1.encode(text, 0.9);
    let pos2 = store2.encode(text, 0.9);

    assert_eq!(pos1, pos2, "Same input should encode to same position");
}

/// With every embedding service disabled the store still encodes, accumulates,
/// and answers a query about what it holds.
#[test]
fn test_graceful_degradation() {
    let mut store = NCAKnowledge::new().offline();
    assert_eq!(detect_embedding_status(&store.config), EmbeddingStatus::HashFallback);

    let pos = store.encode("graceful degradation test", 0.8);
    assert!(pos.0 < 256 && pos.1 < 256, "Encode should work in degraded mode");

    let results = store.query("graceful degradation test", 5);
    assert_eq!(
        results.first().and_then(|r| r.text.as_deref()),
        Some("graceful degradation test")
    );
    assert_eq!(store.active_knowledge(0.01).len(), 1);
}

/// Large batch encoding in offline mode: with spread_radius 0 every distinct fact
/// owns exactly one active cell (collision probing keeps them apart) and keeps its text.
#[test]
fn test_offline_batch_encoding_stability() {
    let mut store = NCAKnowledge::new().offline();
    assert_eq!(store.config.spread_radius, 0);

    let mut positions = std::collections::HashSet::new();
    for i in 0..100 {
        let fact = format!("Batch fact number {} about various topics", i);
        let pos = store.encode(&fact, 0.7);
        assert!(pos.0 < 256 && pos.1 < 256, "Position {} should be valid", i);
        positions.insert(pos);
    }

    let active = store.active_knowledge(0.01).len();
    assert_eq!(positions.len(), 100, "100 distinct facts should land on 100 cells");
    assert_eq!(
        active, 100,
        "exactly one active cell per distinct fact after batch encoding, got {}",
        active
    );
    assert_eq!(store.text_store.len(), 100);
}

/// A server that accepts but never answers (for 10 s): the Ollama probe gives up
/// at its 3 s client timeout instead of hanging until the server lets go.
#[test]
fn test_embedding_status_detection_timeout() {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("Bind should succeed");
    let port = listener.local_addr().unwrap().port();

    // Accept (but never respond to) the connection
    let _handle = std::thread::spawn(move || {
        let _conn = listener.accept();
        std::thread::sleep(Duration::from_secs(10));
    });

    let config = EncoderConfig {
        ollama_url: Some(format!("http://127.0.0.1:{}", port)),
        ..Default::default()
    };

    let start = Instant::now();
    let available = ollama_embeddings_available(&config);
    let elapsed = start.elapsed();

    assert!(!available, "A hanging server is not an available Ollama");
    assert!(
        elapsed >= Duration::from_millis(2500) && elapsed < Duration::from_secs(8),
        "Probe should give up at its 3s timeout (server holds for 10s), took {:?}",
        elapsed
    );
}
