//! The CLI must never replace a store it could not read with an empty one.
//!
//! Runs the real `sage` binary against a throwaway data dir (`SAGE_HOME` and `HOME`
//! both point into a temp dir), with Ollama pointed at a closed local port.

use std::process::Command;

fn sage(home: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sage-cli"));
    cmd.env("SAGE_HOME", home)
        .env("HOME", home)
        .env("OLLAMA_URL", "http://127.0.0.1:9")
        .env("OLLAMA_HOST", "http://127.0.0.1:9");
    cmd
}

#[test]
fn learn_refuses_to_replace_an_unreadable_store() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join("hdc_store.bin");
    let garbage = b"this is not an HDC store".to_vec();
    std::fs::write(&store, &garbage).unwrap();

    let doc = home.path().join("notes.txt");
    std::fs::write(
        &doc,
        "Project Kestrel listens on port 7443. The deploy runs every Tuesday at noon. \
         Backups are kept for thirty days on the NAS.",
    )
    .unwrap();

    let out = sage(home.path())
        .args(["learn", doc.to_str().unwrap()])
        .output()
        .expect("run sage learn");
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert!(!out.status.success(), "learn must fail; stderr:\n{stderr}");
    // v0.7 reads a v0.6 hdc_store.bin through the read-only migration (src/knowledge/migrate.rs).
    assert!(
        stderr.contains("could not import legacy store") && stderr.contains("was not modified"),
        "error should say the store is unreadable and untouched; stderr:\n{stderr}"
    );
    assert_eq!(
        std::fs::read(&store).unwrap(),
        garbage,
        "the unreadable store must be left byte-for-byte untouched"
    );
}
