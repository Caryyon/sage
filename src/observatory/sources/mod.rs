//! Public sources: the shelves the Observatory's brain reads from, and the only things it
//! ever learns.
//!
//! | kind        | shelf        | what                                                     | licence                        |
//! |-------------|--------------|----------------------------------------------------------|--------------------------------|
//! | `gutenberg` | Books        | the reading list of Project Gutenberg ebooks ([`super::feed`]) | public domain in the USA  |
//! | `wikipedia` | Encyclopedia | Wikipedia's Vital Articles, levels 3, 4 and 5 ([`wiki`]) | CC BY-SA 4.0                   |
//! | `wikinews`  | News         | Wikinews' published articles, newest first ([`wiki`])    | by date: CC BY 4.0, CC BY 2.5, public domain ([`wiki::wikinews_license`]) |
//! | `wikibooks` | Courses      | Wikibooks' featured, completed, then nearly done books, by chapter ([`wiki`]) | CC BY-SA 4.0                   |
//! | `docs`      | Docs         | open documentation from repositories: Markdown, reST, DocBook ([`docs`]) | MIT / Apache-2.0 / BSD-3-Clause / PSF-2.0 / PostgreSQL, CC BY 4.0, CC BY-SA 2.5 |
//! | `govnews`   | News         | NASA, NOAA, USGS, CDC, VOA, NSF and NIH (NCI) news, a rolling window ([`govnews`]) | public domain (US federal government work) |
//! | `arxiv`     | Research     | arXiv abstracts (metadata only), a rolling window ([`arxiv`]) | CC0 1.0 |
//! | `wikisource`| Documents    | public-domain primary sources on Wikisource ([`history`]) | public domain |
//!
//! `openstax` (OpenStax textbooks, Courses) was withdrawn in December 2026 ([`withdrawn`]): it is
//! never read, and what was learned from it is forgotten at start
//! ([`super::shelves::forget_withdrawn`]).
//!
//! Books are on by default; every other kind is opt-in (`--source`). Each kind has a curated
//! list compiled into the binary (`data/observatory/sources/`). A document is written to
//! `<data dir>/public/<kind>/…/<name>.md` (Markdown with its title as the first heading) and
//! recorded in `observatory.provenance.json` ([`DocRecord`]: kind, title, canonical URL,
//! licence and its URL, attribution, retrieval time, SHA-256) before it is learned; the guard
//! ([`super::guard`]) refuses a store holding anything else. Only licences that allow showing
//! excerpts in public with attribution are accepted ([`license_allowed`]): never NC or ND.
//!
//! Network etiquette, for every fetcher ([`Http`]): the generic [`USER_AGENT`], one request at a
//! time with a pause between two ([`Http::gap`]), https only, size limits, and a failure on
//! HTTP 429 / 5xx ends the batch (the shelf backs off, [`super::shelves`]).

pub mod about;
pub mod arxiv;
pub mod docs;
pub mod govnews;
pub mod history;
pub mod rest;
pub mod robots;
pub mod wiki;
pub mod xmlish;

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::feed::DownloadError;
pub use super::feed::USER_AGENT;

/// Where everything the brain learns is kept, inside the data directory.
pub const PUBLIC_ROOT: &str = "public";

/// A kind of public source: one shelf.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Gutenberg,
    Wikipedia,
    Wikinews,
    Wikibooks,
    Docs,
    /// About SAGE: SAGE's own site ([`about`]).
    #[serde(rename = "self")]
    About,
    /// Courses too: OpenStax textbooks. Withdrawn ([`withdrawn`]): kept only so older state
    /// and records still read, and so what was learned from it can be forgotten.
    Openstax,
    /// News too: US federal agencies' science and health news ([`govnews`]).
    Govnews,
    /// Research: arXiv abstracts ([`arxiv`]).
    Arxiv,
    /// Documents: public-domain primary sources on Wikisource ([`history`]).
    Wikisource,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::Gutenberg,
        Kind::Wikipedia,
        Kind::Wikinews,
        Kind::Wikibooks,
        Kind::Docs,
        Kind::About,
        Kind::Openstax,
        Kind::Govnews,
        Kind::Arxiv,
        Kind::Wikisource,
    ];
    /// The kinds learned as documents in batches (everything but books).
    pub const DOCUMENTS: [Kind; 8] =
        [Kind::Wikipedia, Kind::Wikinews, Kind::Wikibooks, Kind::Docs, Kind::About, Kind::Govnews, Kind::Arxiv, Kind::Wikisource];

    /// Its name in flags, origins and directories.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Gutenberg => "gutenberg",
            Kind::Wikipedia => "wikipedia",
            Kind::Wikinews => "wikinews",
            Kind::Wikibooks => "wikibooks",
            Kind::Docs => "docs",
            Kind::About => "self",
            Kind::Openstax => "openstax",
            Kind::Govnews => "govnews",
            Kind::Arxiv => "arxiv",
            Kind::Wikisource => "wikisource",
        }
    }

    /// The shelf the page shows it on.
    pub fn shelf(self) -> &'static str {
        match self {
            Kind::Gutenberg => "books",
            Kind::Wikipedia => "encyclopedia",
            Kind::Wikinews => "news",
            Kind::Wikibooks => "courses",
            Kind::Docs => "docs",
            Kind::About => "about",
            Kind::Openstax => "courses",
            Kind::Govnews => "news",
            Kind::Arxiv => "research",
            Kind::Wikisource => "documents",
        }
    }

    /// The shelf's name, capitalised.
    pub fn shelf_title(self) -> &'static str {
        match self {
            Kind::Gutenberg => "Books",
            Kind::Wikipedia => "Encyclopedia",
            Kind::Wikinews => "News",
            Kind::Wikibooks => "Courses",
            Kind::Docs => "Docs",
            Kind::About => "About SAGE",
            Kind::Openstax => "Courses",
            Kind::Govnews => "News",
            Kind::Arxiv => "Research",
            Kind::Wikisource => "Documents",
        }
    }

    /// A kind by its name, or by its shelf's (the shelf's first kind: `news` is Wikinews).
    pub fn from_name(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s || k.shelf() == s)
    }

    /// `<data dir>/public/<kind>`.
    pub fn dir(self, data_dir: &Path) -> PathBuf {
        data_dir.join(PUBLIC_ROOT).join(self.name())
    }
}

/// Why a kind of source is withdrawn, if it is: never read again (`--source` refuses it, `all`
/// leaves it out), and what was learned from it is forgotten at start
/// ([`super::shelves::forget_withdrawn`]).
pub fn withdrawn(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Openstax => Some(
            "OpenStax was removed in December 2026 at the owner's request: openstax.org's terms now forbid using its content with LLMs and generative AI",
        ),
        _ => None,
    }
}

/// `--source …`: kind names (`wikipedia`), shelf names (`encyclopedia`), `all`, comma lists.
/// Books are always in. A withdrawn kind ([`withdrawn`]) is refused, and not in `all`. Returns
/// the kinds in [`Kind::ALL`] order.
pub fn parse_sources(given: &[String]) -> Result<Vec<Kind>, String> {
    let mut on = vec![Kind::Gutenberg];
    for g in given.iter().flat_map(|g| g.split(',')).map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
        if g == "all" {
            on.extend(Kind::ALL.into_iter().filter(|k| withdrawn(*k).is_none()));
            continue;
        }
        let k = Kind::from_name(&g).ok_or_else(|| {
            format!("--source {g}: unknown source (use gutenberg, wikipedia, wikinews, wikibooks, docs, self, govnews, arxiv, wikisource, or all)")
        })?;
        if let Some(why) = withdrawn(k) {
            return Err(format!("--source {g}: not available; {why}. What was learned from it is forgotten at start; remove it from --source"));
        }
        on.push(k);
    }
    on.sort();
    on.dedup();
    Ok(on)
}

// ── Licences ────────────────────────────────────────────────────────────────────────────────

/// The licences the Observatory accepts: every one lets the passages be shown in public with
/// attribution. No NonCommercial, no NoDerivatives.
pub const ALLOWED_LICENSES: &[(&str, &str)] = &[
    ("Public domain", "https://creativecommons.org/publicdomain/mark/1.0/"),
    ("Public domain in the USA", "https://www.gutenberg.org/policy/license.html"),
    ("CC0 1.0", "https://creativecommons.org/publicdomain/zero/1.0/"),
    ("CC BY 2.5", "https://creativecommons.org/licenses/by/2.5/"),
    ("CC BY 4.0", "https://creativecommons.org/licenses/by/4.0/"),
    ("CC BY-SA 2.5", "https://creativecommons.org/licenses/by-sa/2.5/"),
    ("CC BY-SA 4.0", "https://creativecommons.org/licenses/by-sa/4.0/"),
    ("MIT", "https://opensource.org/license/mit"),
    ("Apache-2.0", "https://www.apache.org/licenses/LICENSE-2.0"),
    ("MIT OR Apache-2.0", "https://opensource.org/license/mit"),
    ("BSD-3-Clause", "https://opensource.org/license/bsd-3-clause"),
    ("PSF-2.0", "https://docs.python.org/3/license.html"),
    ("PostgreSQL", "https://www.postgresql.org/about/licence/"),
    ("Public domain (US federal government work)", "https://www.usa.gov/government-copyright"),
];

/// Whether a document under licence `name` may be learned and shown.
pub fn license_allowed(name: &str) -> bool {
    ALLOWED_LICENSES.iter().any(|(n, _)| *n == name)
}

/// The URL of an allowed licence.
pub fn license_url(name: &str) -> Option<&'static str> {
    ALLOWED_LICENSES.iter().find(|(n, _)| *n == name).map(|(_, u)| *u)
}

/// Whether a licence text (a repository's LICENSE file, a licence URL or name) is one that
/// forbids what the Observatory does: commercial-use or derivative restrictions.
pub fn forbids_public_excerpts(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["noncommercial", "non-commercial", "noderivatives", "noderivs", "no derivatives", "by-nc", "-nc-", "by-nd", "-nd/", "-nd-"]
        .iter()
        .any(|m| t.contains(m))
}

/// Whether a public-domain or openly licensed text marks part of itself as someone else's
/// (a copyright notice, a reprint permission): the phrase found, if so. Such documents are
/// skipped whole.
pub fn marks_third_party(text: &str) -> Option<&'static str> {
    let t = text.to_ascii_lowercase();
    ["©", "(c) copyright", "all rights reserved", "used with permission", "reprinted with permission", "reproduced with permission", "copyrighted", "copyright 19", "copyright 20"]
        .into_iter()
        .find(|m| t.contains(m))
}

// ── Provenance of a document ────────────────────────────────────────────────────────────────

/// Where one learned document came from (in `observatory.provenance.json`, under `documents`,
/// keyed by its path below `public/`, e.g. `wikipedia/Albert_Einstein.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocRecord {
    pub kind: Kind,
    /// As the page shows it (the document's first heading).
    pub title: String,
    /// The original, for people: https only.
    pub url: String,
    /// One of [`ALLOWED_LICENSES`].
    pub license: String,
    pub license_url: String,
    /// Who to credit, as the page shows it under the passage.
    pub attribution: String,
    /// Unix seconds.
    pub retrieved_at: u64,
    /// SHA-256 (lowercase hex) of the file as written.
    pub sha256: String,
    /// The list item it belongs to (a Wikipedia title, a book slug, a docs collection).
    pub item: String,
    /// What it was downloaded from (an API URL, a tarball).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_from: Option<String>,
    /// News: the publication date (YYYY-MM-DD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    /// The revision it was read at (a wiki revision id, a git commit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// A document being learned again (About SAGE, when a page changed): the SHA-256 of the
    /// version the store still holds until the new one is learned (then cleared), so a failed
    /// or interrupted re-learn leaves a store the guard still accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_sha256: Option<String>,
}

impl DocRecord {
    /// Whether this record can vouch for a document at all: a known licence, an https URL.
    pub fn is_sound(&self) -> bool {
        license_allowed(&self.license) && self.url.starts_with("https://") && !self.sha256.is_empty() && self.kind != Kind::Gutenberg
    }
}

/// A document fetched and checked, ready to be written and learned.
#[derive(Clone, Debug, PartialEq)]
pub struct NewDoc {
    /// Its path below `public/` (`wikipedia/Albert_Einstein.md`).
    pub key: String,
    pub markdown: String,
    pub title: String,
    pub url: String,
    pub license: &'static str,
    pub attribution: String,
    pub item: String,
    pub fetched_from: Option<String>,
    pub published: Option<String>,
    pub revision: Option<String>,
}

impl NewDoc {
    /// Write it to `public/<key>` (atomically) and return its file and provenance record.
    /// Refused: a licence not in [`ALLOWED_LICENSES`], a URL that isn't https, a key that
    /// isn't a document key of a known kind.
    pub fn stage(&self, data_dir: &Path, now: u64) -> Result<(PathBuf, DocRecord), String> {
        if !license_allowed(self.license) {
            return Err(format!("{}: licence {} is not one the Observatory shows", self.key, self.license));
        }
        if !self.url.starts_with("https://") {
            return Err(format!("{}: no https URL for the original", self.key));
        }
        let path = doc_path(data_dir, &self.key);
        let kind = match path.to_str().and_then(doc_key_of_source) {
            Some((kind, key)) if key == self.key => kind,
            _ => return Err(format!("{}: not a document path", self.key)),
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let bytes = self.markdown.as_bytes();
        super::guard::write_atomic(&path, bytes)?;
        let record = DocRecord {
            kind,
            title: self.title.clone(),
            url: self.url.clone(),
            license: self.license.to_string(),
            license_url: if kind == Kind::About { about::LICENSE_URL.to_string() } else { license_url(self.license).unwrap_or_default().to_string() },
            attribution: self.attribution.clone(),
            retrieved_at: now,
            sha256: crate::ingest::content_hash(bytes),
            item: self.item.clone(),
            fetched_from: self.fetched_from.clone(),
            published: self.published.clone(),
            revision: self.revision.clone(),
            previous_sha256: None,
        };
        Ok((path, record))
    }
}

/// The key of a store source that is a public document: its path below `public/`
/// (`wikipedia/Albert_Einstein.md`), or `None` for anything else (books included).
pub fn doc_key_of_source(source: &str) -> Option<(Kind, String)> {
    let p = Path::new(source);
    let parts: Vec<&str> = p.components().map(|c| match c {
        Component::Normal(s) => s.to_str(),
        _ => Some(""),
    }).collect::<Option<Vec<_>>>()?;
    // The last `public/<kind>/` in the path.
    let at = (0..parts.len().saturating_sub(2)).rev().find(|&i| parts[i] == PUBLIC_ROOT && Kind::from_name(parts[i + 1]).is_some_and(|k| k.name() == parts[i + 1]))?;
    let kind = Kind::from_name(parts[at + 1])?;
    if kind == Kind::Gutenberg {
        return None;
    }
    let rest = &parts[at + 2..];
    if rest.is_empty() || rest.iter().any(|s| s.is_empty() || *s == "." || *s == ".." || s.starts_with('.')) {
        return None;
    }
    if !rest.last()?.ends_with(".md") {
        return None;
    }
    Some((kind, format!("{}/{}", kind.name(), rest.join("/"))))
}

/// `<kind>:<key without the kind and .md>`: a document's origin, as the page and events name it.
pub fn origin_of_key(key: &str) -> String {
    let (kind, rest) = key.split_once('/').unwrap_or(("unknown", key));
    format!("{kind}:{}", rest.strip_suffix(".md").unwrap_or(rest))
}

/// The file of document `key` (`wikipedia/Albert_Einstein.md`) in `data_dir`.
pub fn doc_path(data_dir: &Path, key: &str) -> PathBuf {
    let mut p = data_dir.join(PUBLIC_ROOT);
    for part in key.split('/') {
        p.push(part);
    }
    p
}

/// A file name made of a title: letters, digits, `-` and `_` only (others become `_`), at
/// most 100 characters; a title that changes when cleaned gets a short hash so two titles
/// never share a name.
pub fn slug(title: &str) -> String {
    let mut s: String = title
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    while s.contains("__") {
        s = s.replace("__", "_");
    }
    let s = s.trim_matches('_').chars().take(100).collect::<String>();
    let clean = s == title.trim() && !s.is_empty();
    if clean {
        s
    } else {
        let h = &crate::ingest::content_hash(title.as_bytes())[..8];
        if s.is_empty() {
            h.to_string()
        } else {
            format!("{s}-{h}")
        }
    }
}

/// A Markdown document: `# title`, then `body` (whose first heading is dropped when it only
/// repeats the title). One line for the title: no newlines, no `#` run that would end it.
pub fn markdown_doc(title: &str, body: &str) -> String {
    let title = title.replace(['\r', '\n'], " ").trim().to_string();
    let mut body = body.trim_start();
    if let Some(first) = body.lines().next() {
        let h = first.trim_start_matches('#').trim();
        if first.starts_with('#') && !h.is_empty() && norm(h) == norm(&title) {
            body = body[first.len()..].trim_start();
        }
    }
    format!("# {title}\n\n{}\n", body.trim_end())
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How many words `text` has.
/// Whether a title (a page's, a document's, a section's) is one of a page about a document
/// rather than its subject: "About this documentation", a contents or index page, a licence, how
/// to contribute, a changelog. Docs pages like this are not learned; search ranks them last.
pub fn is_boilerplate_title(title: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)^\s*(?:about (?:this|these|the) (?:documentation|documents|docs|manual|guide|book|site|reference)|(?:table of )?contents|index|indices and tables|licen[cs]e|copyright|contributing|contribute|how to (?:use|read) (?:this|these|the) (?:documentation|docs|manual|guide)|changelog|change ?log|release notes|what'?s new|colophon|acknowledg(?:e)?ments?|navigation|search|sitemap|glossary|documentation conventions|conventions used|reporting (?:bugs|issues)|stability index|deprecated apis|dealing with bugs)\s*(?:$|[—–|:(-])",
        )
        .unwrap()
    });
    re.is_match(title)
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

// ── Curated lists ───────────────────────────────────────────────────────────────────────────

/// A `[section]` of a curated list file, with its `key = value` lines (a key may repeat).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub name: String,
    pub entries: Vec<(String, String)>,
}

impl Section {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn all(&self, key: &str) -> Vec<&str> {
        self.entries.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    pub fn need(&self, key: &str) -> Result<&str, String> {
        self.get(key).filter(|v| !v.is_empty()).ok_or_else(|| format!("[{}]: no {key}", self.name))
    }
}

/// Parse an INI-like list: `# comments`, `[name]` sections, `key = value` lines.
pub fn parse_sections(text: &str) -> Result<Vec<Section>, String> {
    let mut out: Vec<Section> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push(Section { name: name.trim().to_string(), entries: Vec::new() });
            continue;
        }
        let (k, v) = line.split_once('=').ok_or_else(|| format!("line {}: expected key = value", n + 1))?;
        let s = out.last_mut().ok_or_else(|| format!("line {}: a value before any [section]", n + 1))?;
        s.entries.push((k.trim().to_string(), v.trim().to_string()));
    }
    Ok(out)
}

// ── HTTP, politely ──────────────────────────────────────────────────────────────────────────

/// `url` is https, or http on a loopback address (tests), with no credentials.
pub fn check_url(url: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]" | "::1"));
    if !(u.scheme() == "https" || (u.scheme() == "http" && loopback)) {
        return Err(format!("{url}: must be https"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(format!("{url}: no credentials in URLs"));
    }
    Ok(u)
}

/// One request at a time, at least [`Http::gap`] apart, with the generic User-Agent.
/// [`Http::get_polite`] also keeps to each host's robots.txt and its own pace ([`host_gap`]).
pub struct Http {
    pub client: reqwest::Client,
    /// The pause between two requests (one second by default; zero in tests).
    pub gap: Duration,
    last: Option<Instant>,
    /// Requests made (tests, logs).
    pub requests: usize,
    /// Tests: URL prefixes sent elsewhere (`https://www.nasa.gov` → a stub server).
    pub rewrite: Vec<(String, String)>,
    /// robots.txt per host, when it was read (`None`: none, so everything is allowed).
    robots: std::collections::HashMap<String, (Instant, Option<robots::Robots>)>,
    host_last: std::collections::HashMap<String, Instant>,
    /// The loop this client fetches for (the watchdog): every answer is a sign of life.
    pub heart: Option<super::watchdog::Heart>,
}

/// How long a robots.txt is kept before it is read again (RFC 9309 asks for at most a day).
pub const ROBOTS_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// The least time between two requests to `host`: arXiv asks for three seconds
/// (<https://info.arxiv.org/help/api/tou.html>), everyone else gets [`Http::gap`] or what their
/// robots.txt's Crawl-delay asks.
pub fn host_gap(host: &str) -> Duration {
    if host == "arxiv.org" || host.ends_with(".arxiv.org") {
        Duration::from_secs(3)
    } else {
        Duration::ZERO
    }
}

impl Http {
    pub fn new(client: reqwest::Client, gap: Duration) -> Self {
        Http { client, gap, last: None, requests: 0, rewrite: Vec::new(), robots: Default::default(), host_last: Default::default(), heart: None }
    }

    /// Wait until the next request may go.
    pub async fn pace(&mut self) {
        if let Some(last) = self.last {
            let since = last.elapsed();
            if since < self.gap {
                tokio::time::sleep(self.gap - since).await;
            }
        }
        self.last = Some(Instant::now());
        self.requests += 1;
    }

    fn target(&self, url: &str) -> String {
        for (from, to) in &self.rewrite {
            if let Some(rest) = url.strip_prefix(from.as_str()) {
                return format!("{to}{rest}");
            }
        }
        url.to_string()
    }

    /// GET `url` (at most `max` bytes): the body, or why not ([`DownloadError`]: 404 / 410
    /// gone, 429 / 5xx / network transient, too large invalid). The message starts with the URL.
    pub async fn get(&mut self, url: &str, max: usize) -> Result<Vec<u8>, DownloadError> {
        check_url(url).map_err(DownloadError::Invalid)?;
        self.pace().await;
        let target = self.target(url);
        let got = get_limited(&self.client, &target, max).await.map_err(|e| prefix(url, e));
        self.beat("fetching");
        got
    }

    /// A sign of life for the watchdog (an answer, a chunk of a long download).
    pub fn beat(&self, doing: &str) {
        if let Some(h) = &self.heart {
            h.beat(doing);
        }
    }

    /// [`Http::get`] for pages and feeds of sites (not APIs made for programs): only what the
    /// host's robots.txt allows (read again after [`ROBOTS_MAX_AGE`]), and no faster than [`host_gap`] or its
    /// Crawl-delay. A URL robots.txt disallows is [`DownloadError::Invalid`].
    pub async fn get_polite(&mut self, url: &str, max: usize) -> Result<Vec<u8>, DownloadError> {
        let u = check_url(url).map_err(DownloadError::Invalid)?;
        let host = u.host_str().unwrap_or_default().to_string();
        if self.robots.get(&host).is_none_or(|(at, _)| at.elapsed() >= ROBOTS_MAX_AGE) {
            let robots_url = format!("{}://{}/robots.txt", u.scheme(), u.authority());
            // Re-read after a day: still no sooner than the host's own pace after its last request.
            if let Some(since) = self.host_last.get(&host).map(Instant::elapsed) {
                if since < host_gap(&host) {
                    tokio::time::sleep(host_gap(&host) - since).await;
                }
            }
            let r = match self.get(&robots_url, 512 * 1024).await {
                Ok(b) => Some(robots::Robots::parse(&String::from_utf8_lossy(&b), USER_AGENT)),
                Err(DownloadError::Gone(_)) => None,
                Err(e) => return Err(e),
            };
            self.host_last.insert(host.clone(), Instant::now());
            self.robots.insert(host.clone(), (Instant::now(), r));
        }
        let rules = self.robots.get(&host).and_then(|(_, r)| r.clone());
        let path = match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        };
        if let Some(r) = &rules {
            if !r.allowed(&path) {
                return Err(DownloadError::Invalid(format!("{url}: robots.txt disallows it")));
            }
        }
        let wait = host_gap(&host).max(rules.as_ref().map(|r| r.crawl_delay).unwrap_or_default()).min(Duration::from_secs(60));
        if let Some(last) = self.host_last.get(&host) {
            let since = last.elapsed();
            if since < wait {
                tokio::time::sleep(wait - since).await;
            }
        }
        let r = self.get(url, max).await;
        self.host_last.insert(host, Instant::now());
        r
    }

    /// GET a JSON document.
    pub async fn get_json(&mut self, url: &str, max: usize) -> Result<serde_json::Value, DownloadError> {
        let body = self.get(url, max).await?;
        if super::feed::looks_like_error_page(&body) {
            return Err(DownloadError::Transient(format!("{url}: an error page instead of JSON")));
        }
        serde_json::from_slice(&body).map_err(|e| DownloadError::Transient(format!("{url}: not JSON ({e})")))
    }
}

fn prefix(url: &str, e: DownloadError) -> DownloadError {
    match e {
        DownloadError::Transient(m) => DownloadError::Transient(format!("{url}: {m}")),
        DownloadError::Gone(m) => DownloadError::Gone(format!("{url}: {m}")),
        DownloadError::Invalid(m) => DownloadError::Invalid(format!("{url}: {m}")),
        DownloadError::Missing(m) => DownloadError::Missing(format!("{url}: {m}")),
    }
}

/// GET `url`, at most `max` bytes, classifying what goes wrong (messages without the URL).
pub async fn get_limited(client: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>, DownloadError> {
    let mut resp = client.get(url).send().await.map_err(|e| DownloadError::Transient(describe(e)))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Err(DownloadError::Gone(format!("HTTP {status}")));
    }
    if !status.is_success() {
        let wait = resp.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).map(|v| format!(", retry after {v} s")).unwrap_or_default();
        return Err(DownloadError::Transient(format!("HTTP {status}{wait}")));
    }
    if resp.content_length().is_some_and(|n| n as usize > max) {
        return Err(DownloadError::Invalid(format!("larger than {max} bytes")));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| DownloadError::Transient(describe(e)))? {
        if body.len() + chunk.len() > max {
            return Err(DownloadError::Invalid(format!("larger than {max} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A network error in a few words, without the URL.
pub fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".to_string();
    }
    let mut cause = None;
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        cause = Some(s.to_string());
        src = s.source();
    }
    let head = e.without_url().to_string();
    match cause {
        Some(c) if !head.contains(&c) => format!("{head}: {c}"),
        _ => head,
    }
}

/// Percent-encode a query value (RFC 3986 unreserved characters kept).
pub fn qs(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ── Colours ─────────────────────────────────────────────────────────────────────────────────

/// The hue (OKLCH degrees) of each shelf: eight families far apart on the wheel.
pub fn shelf_hue(kind: Kind) -> f64 {
    match kind {
        Kind::Gutenberg => 75.0,  // amber
        Kind::Wikipedia => 235.0, // sky blue
        Kind::Wikinews => 18.0,   // coral red
        Kind::Wikibooks => 148.0,  // green
        Kind::Docs => 305.0,      // violet
        Kind::About => 190.0,     // teal
        // More of a shelf's kinds share its family.
        Kind::Openstax => 148.0,
        Kind::Govnews => 18.0,
        Kind::Arxiv => 270.0,      // indigo
        Kind::Wikisource => 340.0, // rose
    }
}

/// The colour of a shelf as the legend shows it.
pub fn shelf_color(kind: Kind) -> String {
    let [r, g, b] = super::snapshot::oklch_to_srgb(0.78, 0.14, shelf_hue(kind));
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The colour of one document on its shelf: the shelf's hue, varied a little per document
/// (hue ±14°, three lightness steps) by a hash of its origin, so documents on one shelf are
/// told apart but the shelf reads as one family.
pub fn document_color(kind: Kind, origin: &str) -> String {
    let h = crate::ingest::content_hash(origin.as_bytes());
    let byte = |i: usize| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap_or(0) as f64;
    let hue = shelf_hue(kind) + (byte(0) / 255.0 - 0.5) * 28.0;
    let (l, c) = [(0.78, 0.14), (0.70, 0.15), (0.86, 0.10)][(byte(1) as usize) % 3];
    let [r, g, b] = super::snapshot::oklch_to_srgb(l, c, (hue + 360.0) % 360.0);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The kind of an origin (`wikipedia:Albert_Einstein` → Wikipedia), if it names one.
pub fn kind_of_origin(origin: &str) -> Option<Kind> {
    Kind::from_name(origin.split(':').next()?).filter(|k| origin.starts_with(&format!("{}:", k.name())))
}

// ── What the page shows under a passage ────────────────────────────────────────────────────

type Records = std::sync::Arc<std::collections::BTreeMap<String, DocRecord>>;
static DOC_CACHE: std::sync::Mutex<Option<(std::path::PathBuf, Option<std::time::SystemTime>, Records)>> = std::sync::Mutex::new(None);

/// The documents' records, re-read when the provenance file changes.
fn doc_records(data_dir: &Path) -> Records {
    let file = data_dir.join(super::guard::PROVENANCE_FILE);
    let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let mut cache = DOC_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((dir, at, r)) = cache.as_ref() {
        if dir == data_dir && *at == mtime {
            return std::sync::Arc::clone(r);
        }
    }
    let r: Records = std::sync::Arc::new(super::guard::Provenance::load(data_dir).map(|p| p.documents).unwrap_or_default());
    *cache = Some((data_dir.to_path_buf(), mtime, std::sync::Arc::clone(&r)));
    r
}

/// Whether any shelf's document is recorded (then the log says "sources" rather than "books").
pub fn doc_records_exist(data_dir: &Path) -> bool {
    !doc_records(data_dir).is_empty()
}

/// For a search hit from store source `source`: its shelf, and (when known) the original's
/// URL, licence, licence URL and attribution. Never a server path.
pub fn doc_info(data_dir: &Path, source: &str) -> serde_json::Value {
    if let Some(id) = super::guard::feed_id_of_source(source) {
        let license = "Public domain in the USA";
        return serde_json::json!({
            "shelf": Kind::Gutenberg.shelf(),
            "url": format!("https://www.gutenberg.org/ebooks/{id}"),
            "license": license,
            "license_url": license_url(license),
            "attribution": "Project Gutenberg",
        });
    }
    let Some((kind, key)) = doc_key_of_source(source) else { return serde_json::Value::Null };
    match doc_records(data_dir).get(&key).filter(|r| r.is_sound()) {
        Some(r) => serde_json::json!({
            "shelf": kind.shelf(),
            "url": r.url,
            "license": r.license,
            "license_url": r.license_url,
            "attribution": r.attribution,
            "published": r.published,
        }),
        None => serde_json::json!({ "shelf": kind.shelf() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_parse_with_books_always_in() {
        assert_eq!(parse_sources(&[]).unwrap(), vec![Kind::Gutenberg]);
        assert_eq!(parse_sources(&["wikipedia".into(), "news".into()]).unwrap(), vec![Kind::Gutenberg, Kind::Wikipedia, Kind::Wikinews]);
        assert_eq!(parse_sources(&["docs,courses".into()]).unwrap(), vec![Kind::Gutenberg, Kind::Wikibooks, Kind::Docs]);
        assert_eq!(parse_sources(&["all".into()]).unwrap(), Kind::ALL.into_iter().filter(|k| *k != Kind::Openstax).collect::<Vec<_>>());
        assert!(parse_sources(&["reddit".into()]).is_err());
    }

    #[test]
    fn licences_allow_attribution_only() {
        for ok in ["CC BY-SA 4.0", "CC BY 2.5", "CC BY 4.0", "MIT OR Apache-2.0", "Public domain", "CC0 1.0", "CC BY-SA 2.5"] {
            assert!(license_allowed(ok), "{ok}");
        }
        for no in ["CC BY-NC-SA 4.0", "CC BY-ND 4.0", "CC BY-NC 4.0", "All rights reserved", ""] {
            assert!(!license_allowed(no), "{no}");
        }
        assert!(forbids_public_excerpts("Attribution-NonCommercial-ShareAlike 4.0 International"));
        assert!(forbids_public_excerpts("http://creativecommons.org/licenses/by-nc-sa/4.0/"));
        assert!(forbids_public_excerpts("https://creativecommons.org/licenses/by-nd/4.0/"));
        assert!(!forbids_public_excerpts("Attribution 4.0 International"));
        assert!(!forbids_public_excerpts("http://creativecommons.org/licenses/by/4.0/"));
        assert!(!forbids_public_excerpts("Permission is hereby granted, free of charge"));
    }

    #[test]
    fn document_keys_and_origins() {
        assert_eq!(doc_key_of_source("/data/public/wikipedia/Albert_Einstein.md"), Some((Kind::Wikipedia, "wikipedia/Albert_Einstein.md".into())));
        assert_eq!(
            doc_key_of_source("/srv/x/public/docs/mdn-javascript/reference/array/map.md"),
            Some((Kind::Docs, "docs/mdn-javascript/reference/array/map.md".into()))
        );
        assert_eq!(origin_of_key("docs/rust-book/ch04-01.md"), "docs:rust-book/ch04-01");
        for bad in [
            "/data/public/gutenberg/pg84.txt",
            "/data/public/wikipedia/x.txt",
            "/data/public/wikipedia/.hidden.md",
            "/data/public/reddit/x.md",
            "/home/me/notes/x.md",
            "/data/public/wikipedia",
            "note:abc",
        ] {
            assert_eq!(doc_key_of_source(bad), None, "{bad}");
        }
        assert_eq!(doc_path(Path::new("/d"), "docs/a/b.md"), PathBuf::from("/d/public/docs/a/b.md"));
        assert_eq!(kind_of_origin("wikipedia:Albert_Einstein"), Some(Kind::Wikipedia));
        assert_eq!(kind_of_origin("gutenberg:84"), Some(Kind::Gutenberg));
        assert_eq!(kind_of_origin("unknown"), None);
    }

    #[test]
    fn slugs_are_safe_and_distinct() {
        assert_eq!(slug("Albert_Einstein"), "Albert_Einstein");
        let a = slug("Albert Einstein");
        assert!(a.starts_with("Albert_Einstein-") && a.len() == "Albert_Einstein-".len() + 8, "{a}");
        assert_ne!(slug("C++"), slug("C#"));
        assert!(slug("../../etc/passwd").chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert!(!slug("").is_empty());
        assert!(slug(&"x".repeat(500)).len() <= 110);
    }

    #[test]
    fn markdown_docs_have_one_title() {
        let d = markdown_doc("What Is Ownership?", "## What Is Ownership?\n\nOwnership is a set of rules.\n\n### The Stack\n\nPlates.");
        assert_eq!(d, "# What Is Ownership?\n\nOwnership is a set of rules.\n\n### The Stack\n\nPlates.\n");
        let d = markdown_doc("Pods\nand more", "Text.");
        assert!(d.starts_with("# Pods and more\n\nText."), "{d}");
    }

    #[test]
    fn list_sections() {
        let s = parse_sections("# c\n[a]\ntitle = A b\nx = 1\nx = 2\n\n[b]\ntitle=B\n").unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].get("title"), Some("A b"));
        assert_eq!(s[0].all("x"), vec!["1", "2"]);
        assert_eq!(s[1].need("title").unwrap(), "B");
        assert!(s[1].need("url").is_err());
        assert!(parse_sections("x = 1").is_err());
        assert!(parse_sections("[a]\nnonsense").is_err());
    }

    #[test]
    fn urls_and_query_strings() {
        assert!(check_url("https://en.wikipedia.org/w/api.php").is_ok());
        assert!(check_url("http://127.0.0.1:9/x").is_ok());
        assert!(check_url("http://en.wikipedia.org/").is_err());
        assert!(check_url("https://u:p@x.org/").is_err());
        assert!(check_url("file:///etc/passwd").is_err());
        assert_eq!(qs("Albert Einstein & co/é"), "Albert%20Einstein%20%26%20co%2F%C3%A9");
    }

    #[test]
    fn shelf_colours_are_families() {
        let shelves: Vec<String> = Kind::ALL.iter().map(|&k| shelf_color(k)).collect();
        let unique: std::collections::HashSet<_> = shelves.iter().collect();
        let names: std::collections::HashSet<_> = Kind::ALL.iter().map(|k| k.shelf()).collect();
        assert_eq!(unique.len(), names.len(), "one colour family per shelf");
        assert_eq!(shelf_color(Kind::Openstax), shelf_color(Kind::Wikibooks));
        assert_eq!(shelf_color(Kind::Govnews), shelf_color(Kind::Wikinews));
        let a = document_color(Kind::Wikipedia, "wikipedia:A");
        let b = document_color(Kind::Wikipedia, "wikipedia:B");
        assert_eq!(a, document_color(Kind::Wikipedia, "wikipedia:A"), "stable");
        assert!(a.len() == 7 && b.len() == 7);
        // Blue-ish: more blue than red, whatever the variation.
        for o in ["wikipedia:A", "wikipedia:B", "wikipedia:C", "wikipedia:Zebra"] {
            let c = document_color(Kind::Wikipedia, o);
            let r = u8::from_str_radix(&c[1..3], 16).unwrap();
            let b = u8::from_str_radix(&c[5..7], 16).unwrap();
            assert!(b > r, "{o} {c}");
        }
    }
}
