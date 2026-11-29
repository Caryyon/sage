//! Specialists: ready-made **knowledge packs** of curated facts about one field (accounting,
//! software engineering, ...), answered through exactly the same retrieval and answer path as
//! `sage ask`. See docs/specialists.md.
//!
//! A specialist is a curriculum shipped inside the binary (`curricula/*.json`, compiled in with
//! `include_str!`): a few dozen short facts grouped by topic. [`Specialist::hire`] builds a
//! [`crate::knowledge::KnowledgeStore`] from it locally, at
//! `paths::specialists_dir()/<name>/knowledge.bin`: one chunk per fact, the topic as its
//! heading, source `specialist:<name>`. Nothing is downloaded except, in builds without the
//! `bundled-models` feature, the embedding model on its first use (as for `sage learn`).
//! [`Specialist::ask`] opens that directory with [`crate::app::Sage`] and the user's own
//! `config.toml`, so retrieval, calibration, abstention and the answer engine (`[llm]`, or
//! extractive) are those of `sage ask`. A question outside the pack gets "I don't know".
//!
//! Each domain pack holds only its own field's facts. (The v0.6 specialists were NCA "brain
//! templates", ~42 MB downloads that also carried 175 high-school facts, so they answered
//! off-domain questions with trivia.) `high-school-graduate` is a specialist of its own.
//!
//! v0.6 files (`templates/*.template`, `specialists/*.specialist`) are never read, changed or
//! removed; [`Specialist::legacy_files`] and [`legacy_files_all`] report them. Their profile
//! types live on in [`profile`] for the hub server and the research build.

mod pack;
pub mod profile;

pub use pack::{
    catalog, find, legacy_files_all, names, FireReport, HireOutcome, HireReport, PackState, Specialist,
    SpecialistError, SpecialistInfo, Topic, TopicSummary, PACK_FORMAT_NAME, SOURCE_PREFIX,
};
pub use profile::{
    Capability, ExperienceLevel, HiringInfo, QualityMetrics, SpecialistProfile, SpecialistPrompt, SpecialistRole,
    TopicQuality,
};
#[cfg(feature = "research")]
pub use profile::{default_specialists_dir, find_specialist, list_specialists, presets};

#[cfg(test)]
mod tests;
