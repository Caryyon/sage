//! The Memory Cube, research build only (`--features cube`).
//!
//! What is built is amendment A3 of `docs/research/memory-cube-design.md` (§18), with the
//! implementation readings of amendment A4, and amendment A5 (§20): the bridge gate GB5′
//! (`--cube-gate a5`, [`recall`]) and corrections detector v2 (`--cube-corr a5`, [`correct`]).
//! A3's flags keep A3's behaviour.
//!
//! - [`concepts`], [`index`], [`correct`], [`format`], [`text`]: the concept index, `cube.index.bin`
//!   and corrections (CORR and CORR5). Since v0.8 they are the product's `crate::corrections`,
//!   re-exported here;
//! - [`bridges`]: bridge memories (§18.5) and their retrieval;
//! - [`recall`]: the `corr`, `bridge` and `bridge-corr` arms (§18.3, §18.6);
//! - [`dream`]: the A3 dream (§18.4) and `cube.bin`;
//! - [`prompts`]: amendment A9 (`docs/research/amendment-A9-llm-dream-v2.md`): prompt sets as
//!   JSON files (example turns, a JSON schema as Ollama's `format`) and their structured parsers;
//! - [`infer`], [`llm`]: amendment A7 (`docs/research/amendment-A7-llm-dream.md`): inference
//!   memories built while dreaming (`sage dream --llm --infer`), the `infer`, `llmq` and
//!   `infer-llmq` arms' prompts and parsers, and the LLM they call.
//!
//! The default build has none of the research parts (bridges, the bridge gate, the research
//! dream and the `--cube*` flags); `knowledge.bin` is never written by cube code (I1).

pub mod bridges;
pub mod dream;
pub mod infer;
pub mod llm;
pub mod prompts;
pub mod recall;

// The corrections machinery (concept index, detectors, `cube.index.bin`, the file container) is a
// product feature since v0.8 (`crate::corrections`); the research code reaches it here under its
// old paths.
pub use crate::corrections::{concepts, correct, format, index, text};

pub use correct::Detector;
pub use dream::DreamOptions;
pub use recall::{Arm, CubeOptions, Gate, HitCube};

/// A hash of every A3 parameter (and the gate in force), recorded in the files, the digest and
/// each `--cube` search (`params_hash`). With an A3 gate and detector v1 it is A3's hash exactly;
/// with A5's gate or detector v2 it also covers every A5 parameter, the gate and the detector.
pub fn params_hash(gate: recall::Gate, detector: correct::Detector) -> u64 {
    crate::corrections::params::params_hash(&gate.params(), detector)
}

#[cfg(test)]
mod tests;
