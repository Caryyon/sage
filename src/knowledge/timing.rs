//! Per-stage timings of a search, to stderr, when `SAGE_TIMING` is set (profiling only).

use std::sync::OnceLock;
use std::time::Instant;

/// Whether `SAGE_TIMING` is set (and not `0`); read once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SAGE_TIMING").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Log how long `stage` took since `since` (and return now, for the next stage).
pub fn mark(stage: &str, since: Instant) -> Instant {
    if enabled() {
        eprintln!("timing {stage} {:.1} ms", since.elapsed().as_secs_f64() * 1e3);
    }
    Instant::now()
}
