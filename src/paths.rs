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

/// The user's OS home directory, for paths that are *not* SAGE data: a source tree
/// the user points SAGE at (`~/Code`), another application's config
/// (`~/.openclaw`), a report destination. SAGE data must use [`sage_home`] instead.
/// Ignores `SAGE_HOME` and [`HomeGuard`]. This is the only place outside
/// [`sage_home`] that asks the OS for the home directory, so the rule "nothing else
/// calls `dirs::home_dir()`" stays greppable.
pub fn user_home_dir() -> Option<PathBuf> {
    dirs::home_dir()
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

/// fastembed's model cache (`InitOptions::with_cache_dir`). Never the CWD.
pub fn fastembed_cache_dir() -> PathBuf {
    models_dir().join("fastembed")
}

/// Cache for models fetched with `hf-hub` (embedded LLMs, candle embedders).
pub fn hf_cache_dir() -> PathBuf {
    models_dir().join("huggingface")
}

/// The user's standard HuggingFace hub cache (`$HF_HOME/hub`, else
/// `~/.cache/huggingface/hub`), where SAGE before v0.7 downloaded models.
/// Read-only: SAGE now downloads into [`hf_cache_dir`]; this is only consulted so an
/// upgrade doesn't re-download a model the user already has. `None` while a
/// thread-local override ([`HomeGuard`]) is active, so tests never see the user's files.
pub fn legacy_hf_hub_cache() -> Option<PathBuf> {
    if THREAD_HOME.with(|h| h.borrow().is_some()) {
        return None;
    }
    if let Ok(h) = std::env::var("HF_HOME") {
        if !h.trim().is_empty() {
            return Some(PathBuf::from(h).join("hub"));
        }
    }
    dirs::home_dir().map(|h| h.join(".cache").join("huggingface").join("hub"))
}

/// Hired specialist knowledge packs.
pub fn specialists_dir() -> PathBuf {
    in_home("specialists")
}

/// User configuration file.
pub fn config_path() -> PathBuf {
    in_home("config.toml")
}

/// Expand a user-supplied path that starts with `~`.
///
/// `~/.sage` and `~/.sage/<rest>` mean the SAGE data directory, so they resolve
/// through [`sage_home`] (and therefore honour `SAGE_HOME` and [`HomeGuard`]).
/// Any other `~/<rest>` is the user's home directory: that is a path the user
/// typed, not SAGE data. Paths without a leading `~` are returned unchanged.
pub fn expand_tilde(path: &str) -> PathBuf {
    if path == "~/.sage" || path == "~/.sage/" {
        return sage_home();
    }
    if let Some(rest) = path.strip_prefix("~/.sage/") {
        return in_home(rest);
    }
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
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

    #[test]
    fn expand_tilde_maps_sage_dir_into_data_dir() {
        let dir = std::env::temp_dir().join("sage-paths-test-tilde");
        let _g = HomeGuard::new(&dir);
        assert_eq!(expand_tilde("~/.sage"), dir);
        assert_eq!(expand_tilde("~/.sage/corpus/"), dir.join("corpus/"));
        assert_eq!(expand_tilde("~/.sage/brain.bin"), dir.join("brain.bin"));
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
        assert_eq!(expand_tilde("relative/x"), PathBuf::from("relative/x"));
        assert_eq!(fastembed_cache_dir(), dir.join("models").join("fastembed"));
    }
}
