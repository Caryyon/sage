//! The private-data guard: `sage observe` serves its data directory to the world, so it must
//! never be pointed at anyone's private memories, not even by accident.
//!
//! [`check_data_dir`] refuses (before anything is opened for writing or served):
//! - SAGE's own data directory ([`crate::paths::sage_home`], and `~/.sage` whatever
//!   `SAGE_HOME` says), a directory that contains it, or one inside it;
//! - a directory with v0.6 SAGE data (`hdc_store.bin`, `brain.bin`, `text_store.bin`, or
//!   such data in `.sage/` inside it), which SAGE would import;
//! - a `knowledge.bin` holding anything that didn't come from the public feed: every source
//!   must be `<…>/public/gutenberg/pg<id>.txt` **and** be recorded in
//!   `observatory.provenance.json` with the same SHA-256 the store has for it. A store built
//!   by `sage learn` has no provenance file, so it is refused whatever its paths say.
//!   A store that can't be read is refused too.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::feed::PUBLIC_DIR;
use super::sources::{doc_key_of_source, origin_of_key, DocRecord};
use crate::app::{Sage, KNOWLEDGE_FILE, LEGACY_FILE};
use crate::config::{LlmConfig, SageConfig};

/// Where each learned book came from, next to the store.
pub const PROVENANCE_FILE: &str = "observatory.provenance.json";

/// v0.6 files that SAGE would read from a data directory.
const OLD_DATA: [&str; 3] = [LEGACY_FILE, "brain.bin", "text_store.bin"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Provenance {
    pub version: u32,
    /// By Gutenberg ebook id.
    pub books: BTreeMap<u64, ProvenanceItem>,
    /// Every other shelf's documents, by their path below `public/` (absent in files from
    /// before shelves, and while there are none: such a file reads and writes as before).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, DocRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProvenanceItem {
    pub id: u64,
    /// "Title by Author" as known when it was fetched (the page shows the store's title).
    pub title: String,
    /// `seed` (`--seed-corpus`), `feed` (downloaded) or `feed-dir` (`--feed DIR`).
    pub origin: String,
    /// The ebook's page on gutenberg.org.
    pub url: String,
    /// SHA-256 (lowercase hex) of `public/gutenberg/pg<id>.txt` as written.
    pub sha256: String,
    /// Unix seconds.
    pub added_at: u64,
    /// A downloaded book: the mirror that served it (its host, e.g. `gutenberg.pglaf.org`).
    /// Absent for seed and feed-directory books, and in files from before mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
    /// A downloaded book: the exact URL it was downloaded from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
}

impl Provenance {
    pub fn load(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join(PROVENANCE_FILE);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Provenance { version: 1, ..Default::default() }),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        write_atomic(&data_dir.join(PROVENANCE_FILE), &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?)
    }

    /// Whether store source `source` with content hash `hash` came from the feed, or is a
    /// document of a shelf recorded with an accepted licence and an https original.
    pub fn vouches_for(&self, source: &str, hash: &str) -> bool {
        if hash.is_empty() {
            return false;
        }
        if let Some(id) = feed_id_of_source(source) {
            return self.books.get(&id).is_some_and(|b| b.sha256 == hash);
        }
        doc_key_of_source(source)
            .and_then(|(kind, key)| self.documents.get(&key).filter(|d| d.kind == kind))
            .is_some_and(|d| d.is_sound() && (d.sha256 == hash || d.previous_sha256.as_deref() == Some(hash)))
    }
}

/// Serialises every read-modify-write of the provenance file (the book learner and the shelves).
static PROVENANCE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Load the provenance file, change it with `f` and save it, one writer at a time.
pub fn update_provenance<T>(data_dir: &Path, f: impl FnOnce(&mut Provenance) -> T) -> Result<T, String> {
    let _held = PROVENANCE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut prov = Provenance::load(data_dir)?;
    prov.version = 1;
    let out = f(&mut prov);
    prov.save(data_dir)?;
    Ok(out)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, bytes)
        .and_then(|_| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}

/// The ebook id of a store source that is a feed book: `…/public/gutenberg/pg<id>.txt`.
pub fn feed_id_of_source(source: &str) -> Option<u64> {
    let p = Path::new(source);
    let name = p.file_name()?.to_str()?;
    let parent = p.parent()?;
    let expected: PathBuf = PUBLIC_DIR.split('/').collect();
    if !parent.ends_with(&expected) {
        return None;
    }
    super::feed::pg_file_id(name)
}

/// `gutenberg:<id>` for a feed book's source, `<kind>:<path>` for a shelf's document
/// (`wikipedia:Albert_Einstein`), else `unknown` (never the server path).
pub fn origin_of_source(source: &str) -> String {
    if let Some(id) = feed_id_of_source(source) {
        return format!("gutenberg:{id}");
    }
    doc_key_of_source(source).map(|(_, key)| origin_of_key(&key)).unwrap_or_else(|| "unknown".into())
}

fn canonical_best_effort(p: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(p) {
        return c;
    }
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    let mut tail = Vec::new();
    let mut cur = abs.as_path();
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_owned());
        }
        if let Ok(mut c) = fs::canonicalize(parent) {
            for n in tail.iter().rev() {
                c.push(n);
            }
            return c;
        }
        cur = parent;
    }
    abs
}

/// Check `data_dir` (see the module docs). `private_homes`: SAGE data directories to keep away
/// from ([`private_homes`]). Returns the canonical data directory.
pub fn check_data_dir(data_dir: &Path, private_homes: &[PathBuf]) -> Result<PathBuf, String> {
    if data_dir.as_os_str().is_empty() {
        return Err("--data-dir is empty".into());
    }
    let dir = canonical_best_effort(data_dir);
    for home in private_homes {
        let home = canonical_best_effort(home);
        if dir == home {
            return Err(format!(
                "refusing --data-dir {}: that is SAGE's own data directory, which holds your private memories. \
                 The Observatory serves its data directory to the public; give it a new, empty directory of its own \
                 (e.g. /srv/sage-observatory).",
                data_dir.display()
            ));
        }
        if home.starts_with(&dir) {
            return Err(format!(
                "refusing --data-dir {}: it contains SAGE's own data directory {} (your private memories). Give \
                 the Observatory a new, empty directory of its own.",
                data_dir.display(),
                home.display()
            ));
        }
        // Inside it (e.g. ~/.sage/corpus, where your own documents may live): the Observatory
        // would write its store and books among your private files.
        if dir.starts_with(&home) {
            return Err(format!(
                "refusing --data-dir {}: it is inside SAGE's own data directory {} (your private memories). Give \
                 the Observatory a new, empty directory of its own, outside it.",
                data_dir.display(),
                home.display()
            ));
        }
    }
    if !dir.exists() {
        return Ok(dir);
    }
    if !dir.is_dir() {
        return Err(format!("--data-dir {} is not a directory", data_dir.display()));
    }
    for f in OLD_DATA {
        if dir.join(f).exists() {
            return Err(format!(
                "refusing --data-dir {}: it holds SAGE v0.6 data ({f}), which is not from the public feed. Give the \
                 Observatory a new, empty directory of its own.",
                data_dir.display()
            ));
        }
    }
    if crate::app::old_layout_dir(&dir).is_some() {
        return Err(format!(
            "refusing --data-dir {}: its .sage/ holds SAGE data, which is not from the public feed.",
            data_dir.display()
        ));
    }
    if !dir.join(KNOWLEDGE_FILE).exists() {
        return Ok(dir);
    }
    let sage = Sage::open_at(&dir)
        .map_err(|e| e.to_string())?
        .with_config(SageConfig { llm: LlmConfig::none(), ..SageConfig::default() })
        .with_notice_sink(|_| {});
    let sources = sage.sources().map_err(|e| {
        format!("refusing --data-dir {}: its knowledge store can't be read ({e}), so it can't be checked", data_dir.display())
    })?;
    let provenance = Provenance::load(&dir).map_err(|e| format!("refusing --data-dir {}: {e}", data_dir.display()))?;
    let foreign: Vec<_> = sources.iter().filter(|s| !provenance.vouches_for(&s.source, &s.content_hash)).collect();
    if !foreign.is_empty() {
        let examples: Vec<String> = foreign.iter().take(3).map(|s| format!("'{}'", s.title)).collect();
        return Err(format!(
            "refusing --data-dir {}: its knowledge store holds {} source{} that did not come from the Observatory's \
             public feed (e.g. {}). The Observatory only serves a brain built from its public sources, each \
             recorded with its licence; give it a new, empty directory of its own.",
            data_dir.display(),
            foreign.len(),
            if foreign.len() == 1 { "" } else { "s" },
            examples.join(", ")
        ));
    }
    Ok(dir)
}

/// SAGE data directories the Observatory must stay away from: [`crate::paths::sage_home`]
/// and the default `~/.sage` (they differ when `SAGE_HOME` is set).
pub fn private_homes() -> Vec<PathBuf> {
    let mut v = vec![crate::paths::sage_home()];
    if let Some(h) = crate::paths::user_home_dir() {
        v.push(h.join(".sage"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::LearnOptions;
    use crate::embed;
    use crate::paths::HomeGuard;

    fn words(n: usize) -> String {
        (0..n).map(|i| format!("lighthouse{} keeper{} ", i % 17, i % 5)).collect()
    }

    fn learn(dir: &Path, file: &Path) {
        let mut s = Sage::open_at(dir)
            .unwrap()
            .with_config(SageConfig { llm: LlmConfig::none(), ..SageConfig::default() })
            .with_notice_sink(|_| {});
        let r = s.learn(&[file.to_path_buf()], &LearnOptions { embedder: Some(embed::HASH_V1.into()), ..LearnOptions::default() }).unwrap();
        assert_eq!(r.added, 1, "{r:?}");
    }

    /// A data dir whose store holds one feed book with provenance.
    fn public_dir() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("obs");
        let books = data.join(PUBLIC_DIR);
        fs::create_dir_all(&books).unwrap();
        let book = books.join("pg11.txt");
        let text = format!("Alice's Adventures in Wonderland by Lewis Carroll\n\n{}", words(200));
        fs::write(&book, &text).unwrap();
        learn(&data, &book);
        let mut p = Provenance::load(&data).unwrap();
        p.books.insert(
            11,
            ProvenanceItem {
                id: 11,
                title: "Alice".into(),
                origin: "seed".into(),
                url: "https://www.gutenberg.org/ebooks/11".into(),
                sha256: crate::ingest::content_hash(text.as_bytes()),
                added_at: 1,
                mirror: None,
                download_url: None,
            },
        );
        p.save(&data).unwrap();
        (t, data)
    }

    #[test]
    fn refuses_sage_home_and_its_ancestors() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join(".sage");
        fs::create_dir_all(&home).unwrap();
        let _g = HomeGuard::new(&home);
        let homes = vec![crate::paths::sage_home()];
        let err = check_data_dir(&home, &homes).unwrap_err();
        assert!(err.contains("SAGE's own data directory"), "{err}");
        // Through a symlink, or with a trailing component: same directory.
        #[cfg(unix)]
        {
            let link = t.path().join("link");
            std::os::unix::fs::symlink(&home, &link).unwrap();
            assert!(check_data_dir(&link, &homes).is_err());
        }
        assert!(check_data_dir(&home.join("."), &homes).is_err());
        let err = check_data_dir(t.path(), &homes).unwrap_err();
        assert!(err.contains("contains SAGE's own data directory"), "{err}");
        // Inside it, existing (where private documents may live) or not.
        fs::create_dir_all(home.join("corpus")).unwrap();
        for inside in [home.join("corpus"), home.join("observatory")] {
            let err = check_data_dir(&inside, &homes).unwrap_err();
            assert!(err.contains("inside SAGE's own data directory"), "{err}");
        }
        // A sibling is fine.
        assert!(check_data_dir(&t.path().join("observatory"), &homes).is_ok());
    }

    #[test]
    fn an_empty_or_new_directory_is_fine() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(check_data_dir(t.path(), &[]).unwrap(), fs::canonicalize(t.path()).unwrap());
        assert!(check_data_dir(&t.path().join("not-yet"), &[]).is_ok());
    }

    #[test]
    fn refuses_a_store_of_private_documents() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let note = t.path().join("diary.md");
        fs::write(&note, format!("# My diary\n\n{}", words(100))).unwrap();
        learn(&data, &note);
        let err = check_data_dir(&data, &[]).unwrap_err();
        assert!(err.contains("did not come from the Observatory's public feed") && err.contains("My diary"), "{err}");
    }

    #[test]
    fn refuses_feed_looking_paths_without_provenance() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let books = data.join(PUBLIC_DIR);
        fs::create_dir_all(&books).unwrap();
        // Named like a feed book, but nobody recorded where it came from.
        let fake = books.join("pg1342.txt");
        fs::write(&fake, format!("Bank statements\n\n{}", words(100))).unwrap();
        learn(&data, &fake);
        assert!(check_data_dir(&data, &[]).is_err());
    }

    #[test]
    fn accepts_a_store_built_from_the_feed_and_refuses_it_once_tampered() {
        let (_t, data) = public_dir();
        assert!(check_data_dir(&data, &[]).is_ok());

        // Provenance whose hash no longer matches what the store holds.
        let mut p = Provenance::load(&data).unwrap();
        p.books.get_mut(&11).unwrap().sha256 = "0".repeat(64);
        p.save(&data).unwrap();
        assert!(check_data_dir(&data, &[]).is_err());

        // No provenance at all.
        fs::remove_file(data.join(PROVENANCE_FILE)).unwrap();
        assert!(check_data_dir(&data, &[]).is_err());
    }

    #[test]
    fn a_private_document_added_to_a_public_store_is_caught() {
        let (t, data) = public_dir();
        let note = t.path().join("secret.txt");
        fs::write(&note, format!("Secret plans\n\n{}", words(100))).unwrap();
        learn(&data, &note);
        let err = check_data_dir(&data, &[]).unwrap_err();
        assert!(err.contains("1 source "), "{err}");
    }

    #[test]
    fn refuses_v06_data_and_unreadable_stores() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("hdc_store.bin"), b"x").unwrap();
        assert!(check_data_dir(t.path(), &[]).unwrap_err().contains("v0.6"));

        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join(KNOWLEDGE_FILE), b"definitely not a store").unwrap();
        assert!(check_data_dir(t.path(), &[]).unwrap_err().contains("can't be read"));

        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join(".sage")).unwrap();
        fs::write(t.path().join(".sage").join("brain.bin"), b"x").unwrap();
        assert!(check_data_dir(t.path(), &[]).is_err());
    }

    #[test]
    fn feed_sources_and_origins() {
        assert_eq!(feed_id_of_source("/data/public/gutenberg/pg84.txt"), Some(84));
        assert_eq!(origin_of_source("/x/public/gutenberg/pg84.txt"), "gutenberg:84");
        assert_eq!(feed_id_of_source("/home/me/notes/pg84.txt"), None);
        assert_eq!(feed_id_of_source("/data/public/gutenberg/diary.txt"), None);
        assert_eq!(feed_id_of_source("note:abcdef"), None);
        assert_eq!(origin_of_source("/home/me/x.md"), "unknown");
    }

    #[test]
    fn shelf_documents_are_accepted_only_with_a_sound_record() {
        let (_t, data) = public_dir();
        let before = fs::read_to_string(data.join(PROVENANCE_FILE)).unwrap();
        // A books-only provenance file reads and writes as before.
        update_provenance(&data, |_| ()).unwrap();
        assert_eq!(fs::read_to_string(data.join(PROVENANCE_FILE)).unwrap(), before);
        assert!(!before.contains("documents"));
        let doc = crate::observatory::sources::NewDoc {
            key: "wikipedia/Lighthouse.md".into(),
            markdown: format!("# Lighthouse\n\n{}", words(200)),
            title: "Lighthouse".into(),
            url: "https://en.wikipedia.org/wiki/Lighthouse".into(),
            license: "CC BY-SA 4.0",
            attribution: "Wikipedia contributors".into(),
            item: "Lighthouse".into(),
            fetched_from: None,
            published: None,
            revision: Some("1".into()),
        };
        let (path, record) = doc.stage(&data, 5).unwrap();
        assert_eq!(origin_of_source(path.to_str().unwrap()), "wikipedia:Lighthouse");
        learn(&data, &path);
        // Learned but not recorded: refused.
        assert!(check_data_dir(&data, &[]).unwrap_err().contains("Lighthouse"));
        update_provenance(&data, |p| p.documents.insert(doc.key.clone(), record.clone())).unwrap();
        check_data_dir(&data, &[]).unwrap();
        // A record with a licence that isn't accepted, or another hash, vouches for nothing.
        update_provenance(&data, |p| p.documents.get_mut(&doc.key).unwrap().license = "CC BY-NC 4.0".into()).unwrap();
        assert!(check_data_dir(&data, &[]).is_err());
        update_provenance(&data, |p| {
            let r = p.documents.get_mut(&doc.key).unwrap();
            r.license = "CC BY-SA 4.0".into();
            r.sha256 = "0".repeat(64);
        })
        .unwrap();
        assert!(check_data_dir(&data, &[]).is_err());
        // A document recorded under another shelf doesn't count either.
        update_provenance(&data, |p| {
            let r = p.documents.get_mut(&doc.key).unwrap();
            *r = DocRecord { kind: crate::observatory::sources::Kind::Docs, ..record.clone() };
        })
        .unwrap();
        assert!(check_data_dir(&data, &[]).is_err());
    }

    #[test]
    fn the_second_set_of_shelves_is_guarded_the_same_way() {
        let (_t, data) = public_dir();
        let doc = |key: &str, license: &'static str| crate::observatory::sources::NewDoc {
            key: key.into(),
            markdown: format!("# T\n\n{}", words(200)),
            title: "T".into(),
            url: "https://example.gov/t".into(),
            license,
            attribution: "an agency".into(),
            item: "x".into(),
            fetched_from: None,
            published: Some("2026-12-06".into()),
            revision: None,
        };
        // A licence outside the list is refused before anything is written.
        assert!(doc("govnews/nasa/2026-12-06-T.md", "All rights reserved").stage(&data, 5).is_err());
        assert!(doc("openstax/physics/0001-m1.md", "CC BY-NC-SA 4.0").stage(&data, 5).is_err());
        for (key, lic) in [("govnews/nasa/2026-12-06-T.md", "Public domain (US federal government work)"), ("arxiv/cs-AI/2026-12-07-2612-00001.md", "CC0 1.0"), ("wikisource/speeches/x.md", "Public domain"), ("openstax/physics/0001-m1.md", "CC BY 4.0"), ("docs/postgresql/ref/select.md", "PostgreSQL")] {
            let d = doc(key, lic);
            let (path, record) = d.stage(&data, 5).unwrap();
            learn(&data, &path);
            assert!(check_data_dir(&data, &[]).is_err(), "{key}: learned but not recorded");
            update_provenance(&data, |p| p.documents.insert(d.key.clone(), record.clone())).unwrap();
            check_data_dir(&data, &[]).unwrap();
        }
        // A forgotten rolling document's record may go once the store no longer holds it; while
        // it does, its record must stay.
        update_provenance(&data, |p| p.documents.remove("arxiv/cs-AI/2026-12-07-2612-00001.md").map(|_| ())).unwrap();
        assert!(check_data_dir(&data, &[]).is_err());
    }
}
