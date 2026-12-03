//! The SAGE Observatory (`sage observe`, cargo feature `observatory`): a public, live 3D view
//! of a SAGE brain learning. See docs/observatory.md.
//!
//! It serves a **dedicated public demo brain** that only ever learns public-domain books from
//! Project Gutenberg ([`feed`]), never anyone's private memories ([`guard`]). Visitors can
//! watch and run rate-limited searches; nothing they send is shown to anyone else, and there
//! is no way to write. With `--llm on`, a small local LLM writes short answers from the
//! recalled passages, server side, checked before they are shown ([`curate`]).
//!
//! - [`layout`]: where memories sit in the cube ([`MapLayout`]): [`som`] (a learned 3D
//!   self-organising map, the default) or a PCA projection.
//! - [`background`]: learning and refits run on fewer threads, at a lower priority, than
//!   searches.
//! - [`snapshot`]: `GET /api/snapshot`, every point in one binary body.
//! - [`events`]: `GET /api/events`, the live Server-Sent Events schema.
//! - [`learner`]: seeds the brain and learns the next book every `--feed-interval`.
//! - [`server`]: the HTTP routes, security headers and the search endpoint.
//! - [`curate`]: written answers (`--llm on`): budget, safety pre-check, grounded writing,
//!   checks, the answer stream.
//!
//! Knowledge goes through [`crate::app::Sage`] like every other front end: learning takes the
//! store's write lock and saves atomically.

mod assets;
pub mod background;
pub mod curate;
pub mod events;
pub mod feed;
pub mod guard;
pub mod layout;
pub mod learner;
pub mod ratelimit;
pub mod server;
pub mod shelves;
pub mod snapshot;
pub mod som;
pub mod sources;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

pub use layout::{LayoutKind, MapLayout, PcaLayout, RefitPolicy};
pub use som::SomLayout;

/// Everything `sage observe` was told.
#[derive(Clone, Debug)]
pub struct ObserveConfig {
    /// The Observatory's own data directory (checked by [`guard::check_data_dir`]).
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    /// URL prefix of every route, e.g. `/live` (empty: the root).
    pub base_path: String,
    /// `--feed`: a reading list file or a directory of `pg<id>.txt` (default: built-in list).
    pub feed: Option<PathBuf>,
    /// `--feed-mirror`: where the reading list's books are downloaded from, tried in this
    /// order ([`feed::mirrors`]; empty: [`feed::DEFAULT_MIRRORS`]).
    pub feed_mirrors: Vec<String>,
    pub feed_interval: Duration,
    pub seed_corpus: Option<PathBuf>,
    /// With an empty store and no seed corpus: books fetched back to back on first start.
    pub bootstrap: usize,
    /// Embedder for a new store (default: SAGE's default embedder).
    pub embedder: Option<String>,
    /// Searches per minute per client.
    pub search_per_minute: u32,
    /// Rerank search hits (and fetch the reranker if it isn't bundled or downloaded).
    pub rerank: bool,
    /// `--layout`: where memories sit in the cube.
    pub layout: LayoutKind,
    /// `--learn-threads`: background threads (learning, refits); 0: half the CPUs.
    pub learn_threads: usize,
    /// A layout refit for growth waits at least this long after the last fit.
    pub refit_interval: Duration,
    /// `--llm …`: written answers (off by default).
    pub curate: curate::CurateConfig,
    /// `--source …`: the shelves besides books (none by default).
    pub shelves: shelves::ShelvesConfig,
}

/// Normalise `--base-path`: `""`/`"/"` → `""`; otherwise `/segment[/segment…]` without a
/// trailing slash, made of URL-safe characters only.
pub fn normalise_base_path(p: &str) -> Result<String, String> {
    let t = p.trim().trim_end_matches('/');
    if t.is_empty() {
        return Ok(String::new());
    }
    let t = if t.starts_with('/') { t.to_string() } else { format!("/{t}") };
    let ok = t[1..].split('/').all(|seg| {
        !seg.is_empty() && seg != "." && seg != ".." && seg.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
    });
    if !ok {
        return Err(format!("--base-path '{p}': use a path like /live (letters, digits, - . _ ~ and /)"));
    }
    Ok(t)
}

/// Run `sage observe` until Ctrl-C / SIGTERM: check the data directory, then serve and learn.
pub fn run(cfg: ObserveConfig) -> Result<(), String> {
    let data_dir = guard::check_data_dir(&cfg.data_dir, &guard::private_homes())?;
    if let Some(seed) = &cfg.seed_corpus {
        let seed = std::fs::canonicalize(seed).map_err(|e| format!("--seed-corpus {}: {e}", seed.display()))?;
        if seed.starts_with(&data_dir) {
            return Err("--seed-corpus must be outside --data-dir".into());
        }
    }
    std::fs::create_dir_all(data_dir.join(feed::PUBLIC_DIR)).map_err(|e| format!("{}: {e}", data_dir.display()))?;
    let feed = feed::Feed::load(cfg.feed.as_deref(), &cfg.feed_mirrors)?;
    let cfg = ObserveConfig { data_dir, base_path: normalise_base_path(&cfg.base_path)?, ..cfg };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("sage-observe")
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;
    let result = rt.block_on(server::serve(cfg, feed));
    // Don't wait for a book that is still being learned (minutes): it isn't saved, and the
    // next start learns it again. Saves are atomic, so stopping mid-save loses nothing else.
    rt.shutdown_timeout(Duration::from_secs(2));
    result
}

pub(crate) fn now_secs() -> u64 {
    crate::knowledge::store::now_secs()
}

pub(crate) fn log(msg: &str) {
    eprintln!("[observe {}] {msg}", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_paths() {
        assert_eq!(normalise_base_path("/live").unwrap(), "/live");
        assert_eq!(normalise_base_path("live/").unwrap(), "/live");
        assert_eq!(normalise_base_path("/").unwrap(), "");
        assert_eq!(normalise_base_path("").unwrap(), "");
        assert_eq!(normalise_base_path("/a/b-c").unwrap(), "/a/b-c");
        for bad in ["/a//b", "/../x", "/a b", "/<script>", "/a?x=1", "/%2e%2e"] {
            assert!(normalise_base_path(bad).is_err(), "{bad}");
        }
    }
}
