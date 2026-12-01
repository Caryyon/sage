//! Corrections win: when a newer memory corrects an older one ("the console moved to port
//! 7643"), the newer passage is ranked directly above the older one and the older one is marked
//! as updated. Nothing is deleted or hidden.
//!
//! This is the Memory Cube research track's CORR5 mechanism
//! (`docs/research/memory-cube-design.md` §18.3 and amendment A5 §20.3, detector v2), moved into
//! the product unchanged after it passed the research dev split and, once, the sealed test split
//! (`eval/research/results/cube-A5.md`, `cube-A5-sealed.md`). Its parameters are frozen: the
//! product records the same `params_hash` as the frozen research configuration
//! ([`params::product_params_hash`], `f19d411e95325ef6`).
//!
//! - [`concepts`]: concept extraction (extractor v2) and the concept index, a pure function of
//!   the store;
//! - [`correct`]: the detectors (v2 is the product's; v1 stays for the research build), the
//!   online check run when something is learned, and the store-wide pass `sage dream` runs;
//! - [`index`]: `cube.index.bin`, the concept index and the supersession records found when
//!   learning;
//! - [`dream`]: `sage dream`, the offline consolidation command, and `cube.bin`, the records it
//!   finds;
//! - [`apply`]: what a record does to a search result (a reorder inside the returned hits and an
//!   annotation; never an insertion or deletion);
//! - [`format`]: the file container both files use; [`text`]: tokenisation helpers;
//! - [`params`]: the registered parameters and `params_hash`;
//! - [`v3`] and [`target`]: amendment A6's detector v3 and its query-aware application (CORR6,
//!   design §21), selected by `[memory] corrections_detector = "v3"`, and amendment A8's detector
//!   v4 (CORR8, §22: v3 with (d) on windows names don't partition and the qualifier test (q)),
//!   `corrections_detector = "v4"`; research, not the default.
//!
//! What it does not do: it never changes which passages a search returns or the search's
//! confidence; it never deletes, inserts or rewrites a memory; it never writes `knowledge.bin`.
//! A record supersedes a whole chunk although only one statement in it changed, so a chunk that
//! also holds still-true facts is marked too; the marking says which newer passage updates it.

pub mod apply;
pub mod concepts;
pub mod correct;
pub mod dream;
pub mod format;
pub mod index;
pub mod params;
pub mod target;
pub mod text;
pub mod update;
pub mod v3;

#[cfg(test)]
mod perf;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_v3;
#[cfg(test)]
mod tests_v4;

pub use apply::{apply_records, Applied};
pub use correct::{Detector, Record, Status};
pub use params::{params_hash, product_params_hash};
