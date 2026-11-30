//! The specialist catalogue (curricula compiled into the binary) and their knowledge packs.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::answer::Answer;
use crate::app::{AppError, AskOptions, Sage, KNOWLEDGE_FILE};
use crate::config;
use crate::embed;
use crate::ingest;
use crate::knowledge::chunk::embed_text_for;
use crate::knowledge::{Chunk, Document, RetrievalResult, Section, UpsertOutcome, WriteLock};
use crate::paths;

/// Prefix of a pack's source: `specialist:<name>`.
pub const SOURCE_PREFIX: &str = "specialist:";

/// `Document::format` of a pack.
pub const PACK_FORMAT_NAME: &str = "curriculum";

/// Bump when the way a pack is built from its curriculum changes, so `hire` rebuilds old packs.
const PACK_VERSION: u32 = 1;

/// One entry of the catalogue.
struct Def {
    /// Canonical name: the pack's directory and `specialist:<name>` source.
    name: &'static str,
    /// Document title of the pack (shown in citations: "Accounting › Payroll basics").
    title: &'static str,
    /// What the facts cover, for "a knowledge pack of N curated facts about …".
    about: &'static str,
    /// Other names it answers to (v0.6 hub names, short forms).
    aliases: &'static [&'static str],
    /// A question the pack answers, for help text.
    example: &'static str,
    curriculum: &'static str,
}

const DEFS: &[Def] = &[
    Def {
        name: "accounting",
        title: "Accounting",
        about: "bookkeeping, financial statements, tax, payroll and auditing basics",
        aliases: &["accounting-specialist", "accountant", "bookkeeping"],
        example: "What is a trial balance?",
        curriculum: include_str!("../../curricula/accounting.json"),
    },
    Def {
        name: "content-writer",
        title: "Technical writing",
        about: "technical writing, developer relations, and Markdown and documentation tools",
        aliases: &["content-writer-specialist", "writer", "technical-writer"],
        example: "What should a README answer?",
        curriculum: include_str!("../../curricula/content-writer.json"),
    },
    Def {
        name: "customer-support",
        title: "Customer support",
        about: "customer communication, support tools and metrics, sales techniques and conflict resolution",
        aliases: &["customer-support-specialist", "support"],
        example: "What does first contact resolution measure?",
        curriculum: include_str!("../../curricula/customer-support.json"),
    },
    Def {
        name: "data-analyst",
        title: "Data analysis",
        about: "statistics, SQL, data visualization, spreadsheets, and data cleaning and reporting",
        aliases: &["data-analyst-specialist", "analyst"],
        example: "What does the WHERE clause do?",
        curriculum: include_str!("../../curricula/data-analyst.json"),
    },
    Def {
        name: "devops-engineer",
        title: "DevOps",
        about: "Docker, Kubernetes, CI/CD and infrastructure as code",
        aliases: &["devops-engineer-specialist", "devops", "sre"],
        example: "What is a Kubernetes Pod?",
        curriculum: include_str!("../../curricula/devops-engineer.json"),
    },
    Def {
        name: "high-school-graduate",
        title: "High-school general knowledge",
        about: "high-school math, science, English, history, civics, economics, technology and geography",
        aliases: &["high-school"],
        example: "What is photosynthesis?",
        curriculum: include_str!("../../curricula/high-school-graduate.json"),
    },
    Def {
        name: "junior-react-dev",
        title: "React frontend development",
        about: "React, TypeScript, Next.js, Tailwind CSS and frontend testing",
        aliases: &["junior-react-dev-specialist", "react", "react-dev", "frontend-dev"],
        example: "What does useEffect do?",
        curriculum: include_str!("../../curricula/junior-react-dev.json"),
    },
    Def {
        name: "marketing",
        title: "Marketing",
        about: "marketing principles, content strategy, social media, SEO and analytics, and copywriting",
        aliases: &["marketing-specialist"],
        example: "What is customer acquisition cost?",
        curriculum: include_str!("../../curricula/marketing-specialist.json"),
    },
    Def {
        name: "paralegal",
        title: "Paralegal basics",
        about: "the US legal system, contracts, legal research, legal documents and legal ethics",
        aliases: &["paralegal-specialist", "legal"],
        example: "What is the burden of proof in a civil case?",
        curriculum: include_str!("../../curricula/paralegal.json"),
    },
    Def {
        name: "software-engineer",
        title: "Software engineering",
        about: "programming basics, data structures, algorithms, Git, the development lifecycle, testing and web APIs",
        aliases: &["software-engineer-specialist", "software", "swe"],
        example: "What is a hash table?",
        curriculum: include_str!("../../curricula/software-engineer.json"),
    },
];

// ── Curriculum files ─────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CurriculumFile {
    topics: Vec<CurriculumTopic>,
}

#[derive(Deserialize)]
struct CurriculumTopic {
    name: String,
    facts: Vec<CurriculumFact>,
}

/// `{"fact": "...", "query": "..."}` or a bare string.
#[derive(Deserialize)]
#[serde(untagged)]
enum CurriculumFact {
    Object { fact: String },
    Text(String),
}

impl CurriculumFact {
    fn text(&self) -> &str {
        match self {
            CurriculumFact::Object { fact } | CurriculumFact::Text(fact) => fact,
        }
    }
}

/// `"bookkeeping-fundamentals"` → `"Bookkeeping fundamentals"`, `"sql-basics"` → `"SQL basics"`,
/// `"science-biology"` → `"Science: biology"`.
fn topic_title(id: &str) -> String {
    const WORDS: &[(&str, &str)] = &[
        ("api", "API"),
        ("cd", "CD"),
        ("ci", "CI"),
        ("crm", "CRM"),
        ("css", "CSS"),
        ("devops", "DevOps"),
        ("docker", "Docker"),
        ("english", "English"),
        ("git", "Git"),
        ("javascript", "JavaScript"),
        ("kubernetes", "Kubernetes"),
        ("nextjs", "Next.js"),
        ("react", "React"),
        ("seo", "SEO"),
        ("sql", "SQL"),
        ("tailwind", "Tailwind"),
        ("typescript", "TypeScript"),
        ("us", "US"),
    ];
    // School subjects with a sub-topic: "Mathematics: algebra".
    const SUBJECTS: &[(&str, &str)] =
        &[("mathematics-", "Mathematics"), ("science-", "Science"), ("social-studies-", "Social studies")];
    if id == "ci-cd" {
        return "CI/CD".to_string();
    }
    let words = |s: &str| -> Vec<String> {
        s.split(['-', '_', ' '])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let lower = w.to_ascii_lowercase();
                WORDS.iter().find(|(k, _)| *k == lower).map(|(_, v)| v.to_string()).unwrap_or(lower)
            })
            .collect()
    };
    let capitalized = |mut v: Vec<String>| -> String {
        if let Some(first) = v.first_mut() {
            let mut cs = first.chars();
            if let Some(c) = cs.next() {
                *first = c.to_uppercase().chain(cs).collect();
            }
        }
        v.join(" ")
    };
    for (prefix, subject) in SUBJECTS {
        if let Some(rest) = id.strip_prefix(prefix).filter(|r| !r.is_empty()) {
            return format!("{subject}: {}", words(rest).join(" "));
        }
    }
    capitalized(words(id))
}

/// A fact as stored: trimmed, ending with a full stop so it reads (and splits) as a sentence.
fn fact_sentence(raw: &str) -> Option<String> {
    let t = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return None;
    }
    Some(if t.ends_with(['.', '!', '?']) { t } else { format!("{t}.") })
}

// ── Specialists ──────────────────────────────────────────────────────────────────────────────

/// One topic of a specialist's curriculum.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Topic {
    /// The curriculum's topic name, e.g. `bookkeeping-fundamentals`.
    pub id: String,
    /// The heading its facts get in the pack, e.g. "Bookkeeping fundamentals".
    pub title: String,
    pub facts: Vec<String>,
}

/// A specialist from the catalogue (see [`catalog`] and [`find`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Specialist {
    /// Canonical name, e.g. `accounting`.
    pub name: &'static str,
    /// The pack's document title, e.g. "Accounting".
    pub title: &'static str,
    /// What the facts cover.
    pub about: &'static str,
    /// Other names [`find`] accepts.
    pub aliases: &'static [&'static str],
    /// A question the pack answers.
    pub example: &'static str,
    pub topics: Vec<Topic>,
}

/// Every specialist, in catalogue order (alphabetical).
pub fn catalog() -> Vec<Specialist> {
    DEFS.iter().map(parse).collect()
}

/// Canonical names, in catalogue order.
pub fn names() -> Vec<&'static str> {
    DEFS.iter().map(|d| d.name).collect()
}

/// The specialist `name` refers to: its canonical name or an alias, case-insensitive, with or
/// without a `-specialist` suffix (`accounting`, `accounting-specialist`, `Marketing`).
pub fn find(name: &str) -> Result<Specialist, SpecialistError> {
    let key = name.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    let short = key.strip_suffix("-specialist").unwrap_or(&key);
    DEFS.iter()
        .find(|d| [key.as_str(), short].iter().any(|k| d.name == *k || d.aliases.contains(k)))
        .map(parse)
        .ok_or_else(|| SpecialistError::Unknown { name: name.trim().to_string() })
}

fn parse(def: &Def) -> Specialist {
    // The curricula are compiled in; `tests::every_curriculum_parses_and_matches_the_file_on_disk`
    // keeps them valid.
    let file: CurriculumFile = serde_json::from_str(def.curriculum)
        .unwrap_or_else(|e| panic!("the {} curriculum shipped in the binary is invalid JSON: {e}", def.name));
    let topics = file
        .topics
        .iter()
        .map(|t| Topic {
            id: t.name.clone(),
            title: topic_title(&t.name),
            facts: t.facts.iter().filter_map(|f| fact_sentence(f.text())).collect(),
        })
        .filter(|t| !t.facts.is_empty())
        .collect();
    Specialist { name: def.name, title: def.title, about: def.about, aliases: def.aliases, example: def.example, topics }
}

/// What [`Specialist::hire`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HireOutcome {
    /// The pack was built.
    Hired,
    /// An existing pack was rebuilt (older curriculum or pack format, or another embedder).
    Rebuilt,
    /// The pack was already up to date: nothing was written.
    Unchanged,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HireReport {
    pub name: &'static str,
    pub description: String,
    pub outcome: HireOutcome,
    pub facts: usize,
    pub embedder: String,
    pub path: PathBuf,
    /// v0.6 files for this specialist (left alone).
    pub legacy: Vec<PathBuf>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FireReport {
    pub name: &'static str,
    /// The pack directory that was removed.
    pub path: PathBuf,
    /// v0.6 files for this specialist (left alone).
    pub legacy: Vec<PathBuf>,
}

/// The state of a specialist's pack on disk.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum PackState {
    NotHired,
    Hired {
        path: PathBuf,
        embedder: String,
        /// Chunks in the pack (one per fact).
        facts: usize,
        file_bytes: u64,
        /// Unix seconds.
        built_at: u64,
        /// Built from another curriculum or pack format than this binary ships: `hire` rebuilds it.
        outdated: bool,
    },
    /// `knowledge.bin` exists but can't be read. Like every store, it is never silently replaced:
    /// `fire` removes it, then `hire` builds a new one.
    Unreadable { path: PathBuf, message: String },
}

impl PackState {
    pub fn is_hired(&self) -> bool {
        !matches!(self, PackState::NotHired)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TopicSummary {
    pub title: String,
    pub facts: usize,
}

/// Everything `sage specialist list` / `info` show about one specialist.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpecialistInfo {
    pub name: &'static str,
    pub title: &'static str,
    /// "a knowledge pack of N curated facts about …"
    pub description: String,
    pub about: &'static str,
    pub aliases: &'static [&'static str],
    pub facts: usize,
    pub topics: Vec<TopicSummary>,
    pub example: &'static str,
    pub source: String,
    pub hired: bool,
    pub pack: PackState,
    /// v0.6 files for this specialist (never used by this version).
    pub legacy: Vec<PathBuf>,
}

#[derive(Debug)]
pub enum SpecialistError {
    /// No specialist has this name or alias.
    Unknown { name: String },
    /// The specialist has no pack (`hire` builds it).
    NotHired { name: &'static str },
    /// Reading, building or answering from the pack failed.
    App(AppError),
    Io { path: PathBuf, error: std::io::Error },
}

impl fmt::Display for SpecialistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpecialistError::Unknown { name } => write!(
                f,
                "there is no specialist called '{name}'. Specialists: {} (`sage specialist list` describes them)",
                names().join(", ")
            ),
            SpecialistError::NotHired { name } => write!(
                f,
                "{name} is not hired. Hire it with `sage specialist hire {name}` (builds its knowledge pack \
                 locally from the curated facts shipped with SAGE)"
            ),
            SpecialistError::App(e) => write!(f, "{e}"),
            SpecialistError::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for SpecialistError {}

impl From<AppError> for SpecialistError {
    fn from(e: AppError) -> Self {
        SpecialistError::App(e)
    }
}

impl Specialist {
    pub fn fact_count(&self) -> usize {
        self.topics.iter().map(|t| t.facts.len()).sum()
    }

    /// "a knowledge pack of 46 curated facts about bookkeeping, …"
    pub fn description(&self) -> String {
        format!("a knowledge pack of {} curated facts about {}", self.fact_count(), self.about)
    }

    /// `specialist:<name>`.
    pub fn source(&self) -> String {
        format!("{SOURCE_PREFIX}{}", self.name)
    }

    /// `paths::specialists_dir()/<name>`.
    pub fn dir(&self) -> PathBuf {
        paths::specialists_dir().join(self.name)
    }

    /// `paths::specialists_dir()/<name>/knowledge.bin`.
    pub fn knowledge_path(&self) -> PathBuf {
        self.dir().join(KNOWLEDGE_FILE)
    }

    /// The pack's document and its chunks: one chunk per fact, headed by its topic, numbered in
    /// curriculum order. `content_hash` covers everything stored and embedded (and
    /// [`PACK_VERSION`]), so a pack is rebuilt exactly when any of it changes.
    pub fn document(&self) -> (Document, Vec<Chunk>) {
        let mut sections = Vec::with_capacity(self.topics.len());
        let mut chunks: Vec<Chunk> = Vec::with_capacity(self.fact_count());
        let mut hashed = format!("sage specialist pack v{PACK_VERSION}\n{}\n{}\n", self.name, self.title);
        for t in &self.topics {
            let heading_path = vec![t.title.clone()];
            for fact in &t.facts {
                let embed_text = embed_text_for(self.title, &heading_path, fact);
                hashed.push_str(&embed_text);
                hashed.push('\n');
                chunks.push(Chunk {
                    heading_path: heading_path.clone(),
                    text: fact.clone(),
                    embed_text,
                    ordinal: chunks.len() as u32,
                });
            }
            sections.push(Section { heading_path, text: t.facts.join("\n\n") });
        }
        let doc = Document {
            source: self.source(),
            title: self.title.to_string(),
            format: PACK_FORMAT_NAME.to_string(),
            sections,
            content_hash: ingest::content_hash(hashed.as_bytes()),
        };
        (doc, chunks)
    }

    /// Build the pack (embedder `embedder`, default [`embed::DEFAULT_EMBEDDER`]) unless an
    /// up-to-date one with that embedder exists. Never touches v0.6 files.
    pub fn hire(&self, embedder: Option<&str>) -> Result<HireReport, SpecialistError> {
        let start = Instant::now();
        let embedder = embedder.unwrap_or(embed::DEFAULT_EMBEDDER);
        let dir = self.dir();
        let existed = dir.exists();
        let (doc, chunks) = self.document();
        let facts = chunks.len();
        let result = Sage::open_at(&dir).and_then(|mut sage| sage.rebuild_with_document(&doc, chunks, embedder));
        let outcome = match result {
            Ok(o) => o,
            Err(e) => {
                // Don't leave an empty pack directory (just the lock file) behind. Not when
                // another hire holds the lock (it owns the directory), and only under the lock
                // and only if nothing but the lock file is there.
                if !existed && !e.is_locked() {
                    self.remove_empty_dir();
                }
                let e = e.with_embedder_hint(format!(
                    "`sage specialist hire {} --embedder {}` builds the pack without a model.",
                    self.name,
                    embed::HASH_V1
                ));
                return Err(e.into());
            }
        };
        Ok(HireReport {
            name: self.name,
            description: self.description(),
            outcome: match outcome {
                UpsertOutcome::Added { .. } => HireOutcome::Hired,
                UpsertOutcome::Replaced { .. } => HireOutcome::Rebuilt,
                UpsertOutcome::Unchanged => HireOutcome::Unchanged,
            },
            facts,
            embedder: embedder.to_string(),
            path: self.knowledge_path(),
            legacy: self.legacy_files(),
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    /// The pack directory, if it holds nothing but its lock file: removed under the lock.
    fn remove_empty_dir(&self) {
        let knowledge = self.knowledge_path();
        let Ok(lock) = WriteLock::try_acquire(&knowledge) else { return };
        let only_lock = fs::read_dir(self.dir())
            .map(|entries| entries.flatten().all(|e| e.path() == lock.lock_path()))
            .unwrap_or(false);
        if only_lock {
            let _ = fs::remove_file(lock.lock_path());
            let _ = fs::remove_dir(self.dir());
        }
    }

    /// Remove the pack directory. v0.6 files are left alone.
    ///
    /// Everything is removed while holding the pack's write lock, the lock file last: a hire
    /// that starts meanwhile waits for the lock, then finds its lock file gone and takes a
    /// fresh one ([`WriteLock`] checks), instead of building into a directory being deleted.
    pub fn fire(&self) -> Result<FireReport, SpecialistError> {
        let dir = self.dir();
        if !dir.is_dir() {
            return Err(SpecialistError::NotHired { name: self.name });
        }
        let knowledge = self.knowledge_path();
        // Not while another process is writing it (fails fast, like every write).
        let lock = WriteLock::try_acquire(&knowledge).map_err(AppError::from)?;
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |error| SpecialistError::Io { path, error }
        };
        for entry in fs::read_dir(&dir).map_err(io(&dir))? {
            let path = entry.map_err(io(&dir))?.path();
            if path == lock.lock_path() {
                continue;
            }
            let removed = if path.is_dir() && !path.is_symlink() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            match removed {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(SpecialistError::Io { path, error }),
            }
        }
        let _ = fs::remove_file(lock.lock_path());
        let removed = fs::remove_dir(&dir);
        drop(lock);
        removed.map_err(io(&dir))?;
        Ok(FireReport { name: self.name, path: dir, legacy: self.legacy_files() })
    }

    /// The pack, opened like any SAGE data directory, with the user's `config.toml` (so `[llm]`
    /// picks the answer engine as for `sage ask`).
    pub fn open(&self) -> Result<Sage, SpecialistError> {
        if !self.knowledge_path().exists() {
            return Err(SpecialistError::NotHired { name: self.name });
        }
        Ok(Sage::open_at(self.dir())?.with_config(config::load_config()))
    }

    /// Answer from the pack: [`Sage::ask`] on it (retrieve, then answer with the `[llm]`
    /// engine, extractively, or abstain).
    pub fn ask(&self, question: &str, opts: &AskOptions) -> Result<(Answer, RetrievalResult), SpecialistError> {
        let sage = self.open()?;
        Ok(sage.ask(question, opts)?)
    }

    /// The pack on disk. Reads it (a pack is small).
    pub fn state(&self) -> PackState {
        let path = self.knowledge_path();
        if !path.exists() {
            return PackState::NotHired;
        }
        let sage = match Sage::open_at(self.dir()) {
            Ok(s) => s,
            Err(e) => return PackState::Unreadable { path, message: e.to_string() },
        };
        match sage.store() {
            Ok(Some(store)) => {
                let (doc, _) = self.document();
                let current = store.sources().len() == 1 && store.is_unchanged(&doc.source, &doc.content_hash);
                PackState::Hired {
                    file_bytes: fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                    path,
                    embedder: store.embedder_id().to_string(),
                    facts: store.len(),
                    built_at: store.header().updated_at,
                    outdated: !current,
                }
            }
            Ok(None) => PackState::NotHired,
            Err(e) => PackState::Unreadable { path, message: e.to_string() },
        }
    }

    /// v0.6 files for this specialist: `templates/<name>.template` and
    /// `specialists/<name>.specialist` under any of its names (e.g. `accounting-specialist`).
    pub fn legacy_files(&self) -> Vec<PathBuf> {
        let mut stems = vec![self.name.to_string(), format!("{}-specialist", self.name)];
        stems.extend(self.aliases.iter().map(|a| a.to_string()));
        stems.dedup();
        let templates = paths::in_home("templates");
        let profiles = paths::specialists_dir();
        let mut out = Vec::new();
        for s in &stems {
            for p in [templates.join(format!("{s}.template")), profiles.join(format!("{s}.specialist"))] {
                if p.is_file() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    }

    pub fn info(&self) -> SpecialistInfo {
        let pack = self.state();
        SpecialistInfo {
            name: self.name,
            title: self.title,
            description: self.description(),
            about: self.about,
            aliases: self.aliases,
            facts: self.fact_count(),
            topics: self.topics.iter().map(|t| TopicSummary { title: t.title.clone(), facts: t.facts.len() }).collect(),
            example: self.example,
            source: self.source(),
            hired: pack.is_hired(),
            pack,
            legacy: self.legacy_files(),
        }
    }
}

/// Every v0.6 specialist file in the data directory: `templates/*.template` (NCA brain
/// templates, ~40 MB each) and `specialists/*.specialist` (profiles). This version never uses them.
pub fn legacy_files_all() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for (dir, ext) in [(paths::in_home("templates"), "template"), (paths::specialists_dir(), "specialist")] {
        if let Ok(entries) = fs::read_dir(&dir) {
            out.extend(
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == ext)),
            );
        }
    }
    out.sort();
    out
}
