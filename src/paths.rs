//! The single source of truth for where SAGE keeps its data.
//!
//! Rule: `SAGE_HOME`, when set, IS the data directory (e.g. `~/.sage`).
//! When unset, the data directory is `$HOME/.sage`.
//!
//! Nothing else in the crate may build paths from `dirs::home_dir()` or read
//! `SAGE_HOME` directly — call these functions instead. That is what makes
//! tests and sandboxes unable to touch a user's real brain.
//!
//! Tests should call [`set_thread_home`] with a temp dir. The override is
//! thread-local, so parallel tests (one thread each) cannot interfere.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

thread_local! {
    static THREAD_HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Override the data directory for the current thread only (tests, sandboxes).
/// Pass `None` to clear the override.
pub fn set_thread_home(home: Option<PathBuf>) {
    THREAD_HOME.with(|h| *h.borrow_mut() = home);
}

/// RAII guard that sets a thread-local home and clears it on drop.
pub struct HomeGuard;

impl HomeGuard {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        set_thread_home(Some(home.into()));
        HomeGuard
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        set_thread_home(None);
    }
}

/// The SAGE data directory. Not created automatically; see [`ensure_dir`].
pub fn sage_home() -> PathBuf {
    if let Some(p) = THREAD_HOME.with(|h| h.borrow().clone()) {
        return p;
    }
    if let Ok(p) = std::env::var("SAGE_HOME") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".sage")
}

/// Join a relative path onto the data directory.
pub fn in_home(rel: impl AsRef<Path>) -> PathBuf {
    sage_home().join(rel)
}

/// v0.7+ knowledge store (documents, chunks, embeddings).
pub fn knowledge_store_path() -> PathBuf {
    in_home("knowledge.bin")
}

/// Pre-v0.7 flat embedding store. Read-only input for migration.
pub fn legacy_hdc_store_path() -> PathBuf {
    in_home("hdc_store.bin")
}

/// Downloaded model files (embedders, rerankers, GGUF LLMs).
pub fn models_dir() -> PathBuf {
    in_home("models")
}

/// Hired specialist knowledge packs.
pub fn specialists_dir() -> PathBuf {
    in_home("specialists")
}

/// User configuration file.
pub fn config_path() -> PathBuf {
    in_home("config.toml")
}

/// Create a directory (and parents) if missing, returning it.
pub fn ensure_dir(p: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let p = p.as_ref();
    std::fs::create_dir_all(p)?;
    Ok(p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_override_wins_and_clears() {
        let dir = std::env::temp_dir().join("sage-paths-test-override");
        {
            let _g = HomeGuard::new(&dir);
            assert_eq!(sage_home(), dir);
            assert_eq!(knowledge_store_path(), dir.join("knowledge.bin"));
        }
        assert_ne!(sage_home(), dir);
    }
}
