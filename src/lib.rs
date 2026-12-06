// Library modules - Distributed SAGE Intelligence System
//
// The default build is the product. NCA / reservoir / KAN research code, and the
// modules only research binaries use, build only with `--features research`
// (see docs/v0.7-learning-design.md, "Quarantine", and the `research` feature in
// Cargo.toml).

#[allow(unused_assignments, dead_code, unused_imports)]
pub mod chat_tui;
pub mod answer;
/// The shared application layer (learn, search, ask, forget, ...) every front end uses.
pub mod app;
pub mod config;
pub mod distributed_knowledge;
pub mod embed;
pub mod feedback;
pub mod grid;
pub mod hdc;
pub mod inference;
pub mod ingest;
pub mod knowledge;
pub mod knowledge_loop;
pub mod knowledge_loop_intuition;
pub mod brain_activity;
pub mod brain_templates;
pub mod curriculum;
pub mod knowledge_loop_integration_tests;
pub mod mcp;
pub mod network;
/// The SAGE Observatory: a public, live 3D view of a public demo brain (`sage observe`).
#[cfg(feature = "observatory")]
pub mod observatory;
pub mod paths;
pub mod query_router_intelligent;
pub mod specialist;

/// Corrections win: newer information that corrects older memories ranks above them, and
/// `sage dream` (the concept index and the supersession records; CORR5 of the Memory Cube
/// research track; detector v4, CORR8, by default). `[memory] corrections`: on by default.
pub mod corrections;

// ── Memory Cube research track (`--features cube`) ──────────────────────────
/// The Memory Cube (docs/research/memory-cube-design.md, amendments A3–A5): bridge memories,
/// the bridge gate, the research dream and the `--cube*` flags, on top of `crate::corrections`.
/// Not in the default build.
#[cfg(feature = "cube")]
pub mod cube;

// ── Research (`--features research`) ────────────────────────────────────────
/// HDC → NCA "sleep" consolidation (used by sage_consolidate / sage_watch).
#[cfg(feature = "research")]
pub mod consolidation;
/// Pixel-art town visualisation (miniworld_server).
#[cfg(feature = "research")]
pub mod miniworld;
/// Superseded by `query_router_intelligent`; routes simple queries to the NCA predictor.
#[cfg(feature = "research")]
pub mod query_router;
/// Autonomous specialist worker loop (sage-specialist).
#[cfg(feature = "research")]
pub mod worker;

pub use grid::ConsolidationParams;

/// Whether this build includes the `research` feature.
pub const RESEARCH_ENABLED: bool = cfg!(feature = "research");

/// How to get a build with the research code in it.
pub const RESEARCH_REBUILD_HINT: &str = "Rebuild with: cargo build --release --features research";

/// Message for a product code path that needs research code in a default build.
///
/// Callers print this instead of silently doing something else, e.g.
/// `research_feature_disabled("`sage train language-head`")`.
pub fn research_feature_disabled(what: &str) -> String {
    format!(
        "{what} is not available: this SAGE was built without the `research` feature.\n   {RESEARCH_REBUILD_HINT}"
    )
}
