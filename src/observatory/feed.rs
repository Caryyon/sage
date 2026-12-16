//! The public feed: the only thing the Observatory's brain ever learns.
//!
//! - The reading list ([`BUILTIN_FEED`], `data/observatory/feed.txt`): Project Gutenberg ebook
//!   ids of well-known US-public-domain works, downloaded one at a time from
//!   `<mirror>/cache/epub/<id>/pg<id>.txt`, trying the [`Mirror`]s in order (by default
//!   www.gutenberg.org, then the official PGLAF mirrors, [`DEFAULT_MIRRORS`]; [`fetch`]).
//! - `--feed DIR`: an offline mirror of such books, `pg<id>.txt` files (tests, air-gapped hosts).
//! - `--feed FILE`: another reading list in the same format.
//! - `--seed-corpus DIR`: `pg<id>.txt` files learned first (e.g. SAGE's 20-book eval corpus).
//!
//! A local file is accepted only if it is named `pg<id>.txt` **and** is either a real Project
//! Gutenberg text (its `*** START OF THE PROJECT GUTENBERG EBOOK` marker) or a book on the
//! reading list (whose title it gets). So pointing `--seed-corpus` or `--feed` at a folder of
//! your own documents learns nothing from it.
//!
//! Every accepted book is written to `<data dir>/public/gutenberg/pg<id>.txt` and learned
//! from there: the store's source id names the feed, and `observatory.provenance.json`
//! records where it came from and its SHA-256 ([`super::guard`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

/// The reading list compiled into the binary.
pub const BUILTIN_FEED: &str = include_str!("../../data/observatory/feed.txt");
/// Where books are downloaded from: `<base>/<id>/pg<id>.txt`.
pub const DEFAULT_FEED_BASE: &str = "https://www.gutenberg.org/cache/epub";
/// The download mirrors tried by default, in this order: Project Gutenberg itself, then the
/// official PGLAF mirrors, which serve the same files at the same paths. (`--feed-mirror`.)
pub const DEFAULT_MIRRORS: [&str; 3] = ["https://www.gutenberg.org", "https://gutenberg.pglaf.org", "https://aleph.pglaf.org"];
/// Where a mirror keeps the plain-text books: `<mirror>/cache/epub/<id>/pg<id>.txt`.
pub const EPUB_PATH: &str = "/cache/epub";
/// Sent with every download. Generic on purpose: no personal information.
pub const USER_AGENT: &str = "SAGE-observatory/0.7 (+https://whatssage.ai/live)";
/// Larger downloads are refused (the largest Gutenberg books are ~6 MB).
pub const MAX_BOOK_BYTES: usize = 16 * 1024 * 1024;
/// Where accepted books live inside the data directory.
pub const PUBLIC_DIR: &str = "public/gutenberg";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedEntry {
    pub id: u64,
    pub title: String,
    pub author: String,
}

impl FeedEntry {
    /// "Title by Author", as SAGE titles Gutenberg books.
    pub fn display_title(&self) -> String {
        match (self.title.trim(), self.author.trim()) {
            ("", _) => format!("Project Gutenberg ebook #{}", self.id),
            (t, "") => t.to_string(),
            (t, a) => format!("{t} by {a}"),
        }
    }

    pub fn url(&self) -> String {
        format!("https://www.gutenberg.org/ebooks/{}", self.id)
    }
}

/// Parse a reading list: `<id> | <title> | <author>` per line (title and author optional),
/// `#` comments, blank lines. Duplicate ids keep their first place.
pub fn parse_list(text: &str) -> Result<Vec<FeedEntry>, String> {
    let mut out: Vec<FeedEntry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, '|').map(str::trim);
        let id_text = parts.next().unwrap_or_default();
        let id: u64 = id_text
            .parse()
            .ok()
            .filter(|&id| id > 0)
            .ok_or_else(|| format!("line {}: '{id_text}' is not a Project Gutenberg ebook id", n + 1))?;
        let title = parts.next().unwrap_or_default().to_string();
        let author = parts.next().unwrap_or_default().to_string();
        if seen.insert(id) {
            out.push(FeedEntry { id, title, author });
        }
    }
    if out.is_empty() {
        return Err("the reading list has no entries".into());
    }
    Ok(out)
}

/// The built-in reading list.
pub fn builtin() -> Vec<FeedEntry> {
    parse_list(BUILTIN_FEED).expect("data/observatory/feed.txt parses")
}

/// The ebook id of a `pg<id>.txt` file name.
pub fn pg_file_id(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("pg")?.strip_suffix(".txt")?;
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&id| id > 0)
}

/// One place the reading list's books are downloaded from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mirror {
    /// Download base: book `id` is `<base>/<id>/pg<id>.txt`.
    pub base: String,
    /// The mirror's host (with the port, if one is given): what the log, the state, the
    /// provenance file and the page call it.
    pub host: String,
}

impl Mirror {
    /// `--feed-mirror URL`: a mirror's root (`https://gutenberg.pglaf.org`), whose books are
    /// under [`EPUB_PATH`]. A URL that already ends in `/cache/epub` is taken as the download
    /// base itself (the old `--feed-base-url`). https only, or http on a loopback address
    /// (tests); no query, fragment or credentials.
    pub fn parse(url: &str) -> Result<Mirror, String> {
        let t = url.trim().trim_end_matches('/');
        let base = if t.ends_with(EPUB_PATH) { t.to_string() } else { format!("{t}{EPUB_PATH}") };
        let u = reqwest::Url::parse(&base).map_err(|e| format!("feed mirror {url}: {e}"))?;
        if u.query().is_some() || u.fragment().is_some() || !u.username().is_empty() || u.password().is_some() {
            return Err(format!("feed mirror {url}: give the mirror's address only (no query, fragment or credentials)"));
        }
        book_url(&base, 1).map_err(|_| format!("feed mirror {url}: must be https (or http on localhost)"))?;
        let host = match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            (None, _) => return Err(format!("feed mirror {url}: no host")),
        };
        Ok(Mirror { base, host })
    }

    /// Where book `id` is on this mirror.
    pub fn url(&self, id: u64) -> String {
        format!("{}/{id}/pg{id}.txt", self.base)
    }
}

/// The mirrors to download from, in order: `urls` ([`Mirror::parse`], duplicates dropped), or
/// [`DEFAULT_MIRRORS`] when none are given.
pub fn mirrors(urls: &[String]) -> Result<Vec<Mirror>, String> {
    let mut out: Vec<Mirror> = Vec::new();
    let given: Vec<&str> = if urls.is_empty() { DEFAULT_MIRRORS.to_vec() } else { urls.iter().map(String::as_str).collect() };
    for url in given {
        let m = Mirror::parse(url)?;
        if !out.iter().any(|o| o.base == m.base) {
            out.push(m);
        }
    }
    Ok(out)
}

/// Identifies a mirror list, order included (the first 16 hex digits of the SHA-256 of the
/// download bases): kept in the feed state, which resets its backoff when the list changes.
pub fn mirrors_hash(mirrors: &[Mirror]) -> String {
    let joined: Vec<&str> = mirrors.iter().map(|m| m.base.as_str()).collect();
    crate::ingest::content_hash(joined.join("\n").as_bytes())[..16].to_string()
}

/// Where the feed comes from.
#[derive(Clone, Debug)]
pub enum Feed {
    /// Downloaded in list order, each book from the first of `mirrors` that serves it.
    List { entries: Vec<FeedEntry>, mirrors: Vec<Mirror> },
    /// `pg<id>.txt` files in a directory, in reading-list order (ids not on the list last,
    /// ascending).
    Dir { dir: PathBuf, entries: Vec<FeedEntry> },
}

impl Feed {
    pub fn entries(&self) -> &[FeedEntry] {
        match self {
            Feed::List { entries, .. } | Feed::Dir { entries, .. } => entries,
        }
    }

    /// `--feed`: none → the built-in list; a directory → [`Feed::Dir`]; a file → a list,
    /// downloaded from `mirror_urls` ([`mirrors`]; none: [`DEFAULT_MIRRORS`]). A mirror URL
    /// that [`Mirror::parse`] refuses is refused here, so a download never fails for it (which
    /// would count against every book).
    pub fn load(spec: Option<&Path>, mirror_urls: &[String]) -> Result<Feed, String> {
        if let Some(p) = spec.filter(|p| p.is_dir()) {
            let entries = local_books(p)?.into_iter().map(|(_, e)| e).collect();
            return Ok(Feed::Dir { dir: p.to_path_buf(), entries });
        }
        let mirrors = mirrors(mirror_urls)?;
        let Some(p) = spec else {
            return Ok(Feed::List { entries: builtin(), mirrors });
        };
        let text = std::fs::read_to_string(p).map_err(|e| format!("--feed {}: {e}", p.display()))?;
        Ok(Feed::List { entries: parse_list(&text).map_err(|e| format!("--feed {}: {e}", p.display()))?, mirrors })
    }

    /// The download mirrors (none for a feed directory).
    pub fn mirrors(&self) -> &[Mirror] {
        match self {
            Feed::List { mirrors, .. } => mirrors,
            Feed::Dir { .. } => &[],
        }
    }
}

/// The `pg<id>.txt` files in `dir` (not recursive), in reading-list order then by id, each
/// with its list entry (or a bare one). Other files are ignored here; whether a file is
/// acceptable is [`prepare_book`]'s call.
pub fn local_books(dir: &Path) -> Result<Vec<(PathBuf, FeedEntry)>, String> {
    let list = builtin();
    let rank = |id: u64| list.iter().position(|e| e.id == id).unwrap_or(usize::MAX);
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut books: Vec<(PathBuf, FeedEntry)> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(pg_file_id) else { continue };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let e = list.iter().find(|e| e.id == id).cloned().unwrap_or(FeedEntry { id, title: String::new(), author: String::new() });
        books.push((path, e));
    }
    books.sort_by_key(|(_, e)| (rank(e.id), e.id));
    Ok(books)
}

/// Whether `text` is a Project Gutenberg ebook: a `*** START OF ... PROJECT GUTENBERG ...`
/// line near the top.
pub fn has_gutenberg_markers(text: &str) -> bool {
    text.lines().take(600).any(|l| {
        let t = l.trim();
        t.starts_with("***") && {
            let u = t.trim_matches(|c: char| c == '*' || c.is_whitespace()).to_uppercase();
            u.starts_with("START OF") && u.contains("PROJECT GUTENBERG")
        }
    })
}

/// Whether a download is an error page rather than a book: an HTML page (Gutenberg's
/// maintenance or rate-limit page, a proxy's or captive portal's) or nothing at all. That
/// says the server had trouble, not that the book is bad: retried later like a 503.
pub fn looks_like_error_page(raw: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&raw[..raw.len().min(512)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.is_empty() || head.starts_with('<')
}

/// Check one book and return the bytes to store and learn, or why it is refused.
///
/// - Real Gutenberg texts are kept byte for byte (SAGE drops the licence header and footer
///   when it learns them, and takes the title and author from the header).
/// - Texts without the markers (SAGE's eval corpus has them stripped) must be on the
///   reading list (`listed`); they get one first line, "Title by Author", which SAGE's text
///   reader takes as the title.
pub fn prepare_book(id: u64, raw: &[u8], listed: Option<&FeedEntry>) -> Result<Vec<u8>, String> {
    if raw.len() > MAX_BOOK_BYTES {
        return Err(format!("pg{id}.txt is {} bytes, more than the {MAX_BOOK_BYTES} allowed", raw.len()));
    }
    let text = std::str::from_utf8(raw).map_err(|_| format!("pg{id}.txt is not UTF-8 text"))?;
    let head = text.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with('<') {
        return Err(format!("pg{id}.txt is an HTML page, not a book (the server may be down)"));
    }
    if head.split_whitespace().take(200).count() < 50 {
        return Err(format!("pg{id}.txt has almost no text"));
    }
    if has_gutenberg_markers(text) {
        return Ok(raw.to_vec());
    }
    match listed.filter(|e| e.id == id && !e.title.trim().is_empty()) {
        Some(e) => {
            // One line, no colon (SAGE's text reader doesn't take "Key: value" lines as titles).
            let title = e.display_title().replace(": ", " — ").replace(['\r', '\n'], " ");
            let mut out = Vec::with_capacity(raw.len() + title.len() + 2);
            out.extend_from_slice(title.as_bytes());
            out.extend_from_slice(b"\n\n");
            out.extend_from_slice(raw);
            Ok(out)
        }
        None => Err(format!(
            "pg{id}.txt is neither a Project Gutenberg text (no '*** START OF THE PROJECT GUTENBERG EBOOK' line) \
             nor a book on the Observatory's reading list; nothing from it is learned"
        )),
    }
}

#[derive(Debug)]
pub enum DownloadError {
    /// Worth trying again later, however often it happens: network errors, timeouts, HTTP
    /// 429 / 5xx / any other unexpected status.
    Transient(String),
    /// HTTP 404 or 410: Gutenberg has no such book (from [`fetch`]: no mirror has it). Given
    /// up on at once.
    Gone(String),
    /// The server sent something that can't be a book (larger than [`MAX_BOOK_BYTES`], or
    /// refused by the content checks).
    Invalid(String),
    /// From [`fetch`]: some mirrors said 404 / 410 and the others failed transiently (a mirror
    /// that is down, or can't be reached over TLS, for every book). Most likely the ebook has no
    /// plain-text file (some are LaTeX, HTML or PDF only); given up on after a few of these
    /// (the learner's `MAX_MISSING`), not at once, in case a mirror was only lagging.
    Missing(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Transient(m) | DownloadError::Gone(m) | DownloadError::Invalid(m) | DownloadError::Missing(m) => f.write_str(m),
        }
    }
}

/// `<base>/<id>/pg<id>.txt`. `base` must be https, or http on a loopback address (tests).
pub fn book_url(base: &str, id: u64) -> Result<String, String> {
    let base = base.trim_end_matches('/');
    let url = reqwest::Url::parse(base).map_err(|e| format!("feed base URL {base}: {e}"))?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]" | "::1"));
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err(format!("feed base URL {base}: must be https (or http on localhost)"));
    }
    Ok(format!("{base}/{id}/pg{id}.txt"))
}

/// Download one book (no more than [`MAX_BOOK_BYTES`]) with the generic [`USER_AGENT`] from
/// `<base>/<id>/pg<id>.txt`. Error messages start with the URL.
pub async fn download(client: &reqwest::Client, base: &str, id: u64) -> Result<Vec<u8>, DownloadError> {
    // (`Feed::load` checked the mirrors, so this doesn't fail; if it did, it isn't the book's fault.)
    let url = book_url(base, id).map_err(DownloadError::Transient)?;
    get(client, &url).await.map_err(|e| match e {
        DownloadError::Transient(m) => DownloadError::Transient(format!("{url}: {m}")),
        DownloadError::Gone(m) => DownloadError::Gone(format!("{url}: {m}")),
        DownloadError::Invalid(m) => DownloadError::Invalid(format!("{url}: {m}")),
        DownloadError::Missing(m) => DownloadError::Missing(format!("{url}: {m}")),
    })
}

/// GET `url` (no more than [`MAX_BOOK_BYTES`]), classifying what goes wrong. The messages
/// don't repeat the URL.
async fn get(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, DownloadError> {
    let mut resp = client.get(url).send().await.map_err(|e| DownloadError::Transient(describe(e)))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Err(DownloadError::Gone(format!("HTTP {status}")));
    }
    if !status.is_success() {
        return Err(DownloadError::Transient(format!("HTTP {status}")));
    }
    if resp.content_length().is_some_and(|n| n as usize > MAX_BOOK_BYTES) {
        return Err(DownloadError::Invalid(format!("larger than {MAX_BOOK_BYTES} bytes")));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| DownloadError::Transient(describe(e)))? {
        if body.len() + chunk.len() > MAX_BOOK_BYTES {
            return Err(DownloadError::Invalid(format!("larger than {MAX_BOOK_BYTES} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A network error in a few words, without the URL: "timed out", "error sending request:
/// Connection refused (os error 111)".
fn describe(e: reqwest::Error) -> String {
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

/// A book as one mirror served it ([`fetch`]).
#[derive(Clone, Debug)]
pub struct Fetched {
    /// The bytes as downloaded (`accept` took them).
    pub raw: Vec<u8>,
    /// The mirror that served it.
    pub mirror: Mirror,
    /// What it was downloaded from.
    pub url: String,
}

/// Download book `id` from the first of `mirrors` that serves it, all at the same path, one
/// request at a time. Whatever goes wrong on one mirror moves on to the next at once: a
/// transient failure (a network error, a timeout, HTTP 429 / 5xx, an error page such as a
/// maintenance page instead of the book, even with HTTP 200), a 404 / 410 (a mirror may lag
/// behind), or a download that `accept` refuses (the content checks, [`prepare_book`]).
///
/// When no mirror served a usable book: [`DownloadError::Gone`] if every one said 404 / 410;
/// [`DownloadError::Missing`] if some did and the others failed transiently; else
/// [`DownloadError::Transient`] if any failed transiently (another try may find it there);
/// else [`DownloadError::Invalid`] (what was served isn't a usable book). The message names
/// each mirror and what it did.
pub async fn fetch(
    client: &reqwest::Client,
    mirrors: &[Mirror],
    id: u64,
    accept: &(dyn Fn(&[u8]) -> Result<(), String> + Sync),
) -> Result<Fetched, DownloadError> {
    let mut failed: Vec<(&Mirror, DownloadError)> = Vec::new();
    for (i, m) in mirrors.iter().enumerate() {
        let url = m.url(id);
        let error = match get(client, &url).await {
            Ok(raw) if looks_like_error_page(&raw) => {
                DownloadError::Transient("an error page instead of the book (the server may be down or busy)".to_string())
            }
            Ok(raw) => match accept(&raw) {
                Ok(()) => return Ok(Fetched { raw, mirror: m.clone(), url }),
                Err(why) => DownloadError::Invalid(why),
            },
            Err(e) => e,
        };
        if let Some(next) = mirrors.get(i + 1) {
            super::log(&format!("feed: {} couldn't serve Gutenberg #{id} ({error}); trying {}", m.host, next.host));
        }
        failed.push((m, error));
    }
    let reason = if failed.is_empty() {
        "no download mirrors".to_string()
    } else {
        failed.iter().map(|(m, e)| format!("{}: {e}", m.host)).collect::<Vec<_>>().join("; ")
    };
    let all_gone = !failed.is_empty() && failed.iter().all(|(_, e)| matches!(e, DownloadError::Gone(_)));
    let some_gone = failed.iter().any(|(_, e)| matches!(e, DownloadError::Gone(_)));
    let only_gone_or_down = failed.iter().all(|(_, e)| matches!(e, DownloadError::Gone(_) | DownloadError::Transient(_)));
    if all_gone {
        Err(DownloadError::Gone(reason))
    } else if some_gone && only_gone_or_down {
        Err(DownloadError::Missing(reason))
    } else if failed.is_empty() || failed.iter().any(|(_, e)| matches!(e, DownloadError::Transient(_))) {
        Err(DownloadError::Transient(reason))
    } else {
        Err(DownloadError::Invalid(reason))
    }
}

/// The HTTP client for [`fetch`] and [`download`].
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(180))
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .expect("an HTTP client with static settings builds")
}

/// `--feed-interval`: `90s`, `30m`, `2h`, `1d` (or a bare number of seconds).
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let (num, unit) = match s.find(|c: char| !c.is_ascii_digit() && c != '.') {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, "s"),
    };
    let n: f64 = num.parse().map_err(|_| format!("'{s}' is not a duration (try 90s, 30m, 2h, 1d)"))?;
    let secs = match unit {
        "s" | "sec" | "secs" => n,
        "m" | "min" | "mins" => n * 60.0,
        "h" | "hr" | "hrs" => n * 3600.0,
        "d" | "day" | "days" => n * 86400.0,
        _ => return Err(format!("'{s}' is not a duration (try 90s, 30m, 2h, 1d)")),
    };
    if !(1.0..=30.0 * 86400.0).contains(&secs) {
        return Err(format!("'{s}': the interval must be between 1 second and 30 days"));
    }
    Ok(Duration::from_secs_f64(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = "The Project Gutenberg eBook of The Test Book\n\nTitle: The Test Book\nAuthor: A. Writer\n\n\
        *** START OF THE PROJECT GUTENBERG EBOOK THE TEST BOOK ***\n\nCHAPTER I\n\n";

    fn words(n: usize) -> String {
        (0..n).map(|i| format!("word{i} ")).collect()
    }

    #[test]
    fn the_builtin_list_is_a_curated_reading_list() {
        let list = builtin();
        assert!(list.len() >= 150, "{} books", list.len());
        assert!(list.iter().all(|e| !e.title.is_empty() && !e.author.is_empty()), "every entry has a title and author");
        // The seed set (the 20-book eval corpus) comes first.
        let seed: Vec<u64> = list.iter().take(20).map(|e| e.id).collect();
        for id in [1342, 84, 11, 1661, 2701, 98, 1400, 345, 174, 1260, 768, 76, 43, 5200, 1232, 2554, 1184, 244, 2814, 4300] {
            assert!(seed.contains(&id), "seed book {id}");
        }
    }

    #[test]
    fn parses_lists_and_rejects_bad_ids() {
        let l = parse_list("# c\n\n11 | Alice | Carroll\n84\n11 | dup\n").unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].display_title(), "Alice by Carroll");
        assert_eq!(l[1].display_title(), "Project Gutenberg ebook #84");
        assert!(parse_list("abc | x").is_err());
        assert!(parse_list("0").is_err());
        assert!(parse_list("# nothing\n").is_err());
    }

    #[test]
    fn pg_file_names() {
        assert_eq!(pg_file_id("pg1342.txt"), Some(1342));
        for bad in ["pg.txt", "pg12a.txt", "notes.txt", "pg0.txt", "pg1342.txt.bak", "PG11.TXT", "pg-1.txt"] {
            assert_eq!(pg_file_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn gutenberg_texts_are_kept_as_they_are() {
        let raw = format!("{BOOK}{}", words(300));
        assert_eq!(prepare_book(77, raw.as_bytes(), None).unwrap(), raw.as_bytes());
    }

    #[test]
    fn stripped_listed_books_get_their_title_line() {
        let e = FeedEntry { id: 1260, title: "Jane Eyre: An Autobiography".into(), author: "Charlotte Brontë".into() };
        let raw = format!("JANE EYRE\n\n{}", words(300));
        let out = String::from_utf8(prepare_book(1260, raw.as_bytes(), Some(&e)).unwrap()).unwrap();
        assert!(out.starts_with("Jane Eyre — An Autobiography by Charlotte Brontë\n\nJANE EYRE\n"), "{}", &out[..80]);
    }

    #[test]
    fn private_looking_files_are_refused() {
        let note = format!("My bank PIN and notes\n\n{}", words(300));
        let err = prepare_book(5, note.as_bytes(), None).unwrap_err();
        assert!(err.contains("neither a Project Gutenberg text"), "{err}");
        // Listed under a different id: still refused.
        let e = FeedEntry { id: 6, title: "T".into(), author: "A".into() };
        assert!(prepare_book(5, note.as_bytes(), Some(&e)).is_err());
        // HTML error pages, tiny files, non-UTF-8, oversized.
        assert!(prepare_book(1, b"<!DOCTYPE html><html><title>Down for maintenance</title>", Some(&e)).is_err());
        assert!(prepare_book(6, b"too short", Some(&e)).is_err());
        assert!(prepare_book(6, &[0xff, 0xfe, 0x00, 0x41], Some(&e)).is_err());
        assert!(prepare_book(6, &vec![b'a'; MAX_BOOK_BYTES + 1], Some(&e)).is_err());
    }

    #[test]
    fn local_books_only_picks_pg_files_in_list_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["pg84.txt", "pg1342.txt", "pg999999.txt", "notes.txt", "pg11.md"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        let books = local_books(dir.path()).unwrap();
        let ids: Vec<u64> = books.iter().map(|(_, e)| e.id).collect();
        assert_eq!(ids, vec![1342, 84, 999999]);
        assert_eq!(books[0].1.title, "Pride and Prejudice");
        assert!(books[2].1.title.is_empty());
    }

    #[test]
    fn book_urls_and_durations() {
        assert_eq!(book_url(DEFAULT_FEED_BASE, 84).unwrap(), "https://www.gutenberg.org/cache/epub/84/pg84.txt");
        assert_eq!(book_url("http://127.0.0.1:9999/m/", 1).unwrap(), "http://127.0.0.1:9999/m/1/pg1.txt");
        assert!(book_url("http://example.com", 1).is_err(), "plain http only on loopback");
        assert!(book_url("file:///etc", 1).is_err());
        assert_eq!(parse_duration("2h").unwrap(), Duration::from_secs(7200));
        assert_eq!(parse_duration("90s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_duration("1d").unwrap(), Duration::from_secs(86400));
        assert_eq!(parse_duration("45").unwrap(), Duration::from_secs(45));
        assert!(parse_duration("0s").is_err());
        assert!(parse_duration("2 weeks").is_err());
        assert!(parse_duration("").is_err());
    }

    #[tokio::test]
    async fn downloads_from_a_local_mirror_and_classifies_failures() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = format!("{BOOK}{}", words(300));
        let served = body.clone();
        let seen_ua = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let ua = seen_ua.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(l) = req.lines().find(|l| l.to_ascii_lowercase().starts_with("user-agent:")) {
                    *ua.lock().unwrap() = l[11..].trim().to_string();
                }
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let resp = if path == "/m/84/pg84.txt" {
                    format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", served.len(), served)
                } else if path == "/m/5/pg5.txt" {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else if path == "/m/7/pg7.txt" {
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 60\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else if path == "/m/8/pg8.txt" {
                    "HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else if path == "/m/9/pg9.txt" {
                    let page = "<!DOCTYPE html><html><title>Down for maintenance</title></html>";
                    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len())
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        let client = http_client();
        let base = format!("http://127.0.0.1:{}/m", addr.port());
        let got = download(&client, &base, 84).await.unwrap();
        assert_eq!(got, body.as_bytes());
        assert_eq!(*seen_ua.lock().unwrap(), USER_AGENT);
        assert!(!looks_like_error_page(&got));
        assert!(matches!(download(&client, &base, 5).await, Err(DownloadError::Transient(_))), "503");
        assert!(matches!(download(&client, &base, 7).await, Err(DownloadError::Transient(_))), "429");
        assert!(matches!(download(&client, &base, 6).await, Err(DownloadError::Gone(_))), "404");
        assert!(matches!(download(&client, &base, 8).await, Err(DownloadError::Gone(_))), "410");
        // A maintenance page served with 200 downloads fine; the learner takes it for what it is.
        assert!(looks_like_error_page(&download(&client, &base, 9).await.unwrap()));
        // Nobody listening: transient.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead = format!("http://127.0.0.1:{}/m", closed.local_addr().unwrap().port());
        drop(closed);
        assert!(matches!(download(&client, &dead, 84).await, Err(DownloadError::Transient(_))), "connection refused");
    }

    #[test]
    fn error_pages_are_told_from_books() {
        assert!(looks_like_error_page(b""));
        assert!(looks_like_error_page(b"  \n"));
        assert!(looks_like_error_page(b"\xef\xbb\xbf  <html><body>503</body></html>"));
        assert!(looks_like_error_page(b"<!DOCTYPE html>"));
        assert!(!looks_like_error_page(format!("{BOOK}{}", words(300)).as_bytes()));
        assert!(!looks_like_error_page(b"JANE EYRE\n\nChapter I"));
    }

    #[test]
    fn a_bad_download_base_is_refused_up_front() {
        assert!(Feed::load(None, &["http://example.com/mirror".to_string()]).is_err());
        assert!(Feed::load(None, &[DEFAULT_FEED_BASE.to_string()]).is_ok());
        let feed = Feed::load(None, &[]).unwrap();
        let hosts: Vec<&str> = feed.mirrors().iter().map(|m| m.host.as_str()).collect();
        assert_eq!(hosts, ["www.gutenberg.org", "gutenberg.pglaf.org", "aleph.pglaf.org"], "the default mirrors, in order");
    }

    #[test]
    fn mirror_urls() {
        let m = Mirror::parse("https://gutenberg.pglaf.org").unwrap();
        assert_eq!((m.base.as_str(), m.host.as_str()), ("https://gutenberg.pglaf.org/cache/epub", "gutenberg.pglaf.org"));
        assert_eq!(m.url(74), "https://gutenberg.pglaf.org/cache/epub/74/pg74.txt");
        assert_eq!(Mirror::parse("https://aleph.pglaf.org/").unwrap().url(74), "https://aleph.pglaf.org/cache/epub/74/pg74.txt");
        // A download base (the old --feed-base-url) is taken as it is.
        let m = Mirror::parse("https://www.gutenberg.org/cache/epub/").unwrap();
        assert_eq!(m.url(84), book_url(DEFAULT_FEED_BASE, 84).unwrap());
        let m = Mirror::parse("http://127.0.0.1:8080/m").unwrap();
        assert_eq!((m.url(1).as_str(), m.host.as_str()), ("http://127.0.0.1:8080/m/cache/epub/1/pg1.txt", "127.0.0.1:8080"));
        for bad in ["http://gutenberg.pglaf.org", "ftp://gutenberg.pglaf.org", "https://x.org/?q=1", "https://x.org/#f", "https://u:p@x.org", "nonsense", ""] {
            assert!(Mirror::parse(bad).is_err(), "{bad}");
        }
        // None given: the defaults. Duplicates are dropped; the order is kept.
        let defaults = mirrors(&[]).unwrap();
        assert_eq!(defaults.iter().map(|m| m.base.as_str()).collect::<Vec<_>>(), DEFAULT_MIRRORS.map(|m| format!("{m}{EPUB_PATH}")));
        let given: Vec<String> = ["https://aleph.pglaf.org", "https://gutenberg.pglaf.org/", "https://aleph.pglaf.org/cache/epub"].map(String::from).to_vec();
        let hosts: Vec<String> = mirrors(&given).unwrap().into_iter().map(|m| m.host).collect();
        assert_eq!(hosts, ["aleph.pglaf.org", "gutenberg.pglaf.org"]);
        assert!(mirrors(&["https://ok.org".to_string(), "http://bad.org".to_string()]).is_err(), "one bad mirror refuses the list");
        // The hash names the list, order included.
        let h = mirrors_hash(&defaults);
        assert_eq!(h.len(), 16);
        assert_eq!(h, mirrors_hash(&mirrors(&[]).unwrap()));
        let mut reversed = defaults.clone();
        reversed.reverse();
        assert_ne!(h, mirrors_hash(&reversed));
        assert_ne!(h, mirrors_hash(&defaults[..1]));
    }

    fn response(status: &str, content_type: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    /// A mock mirror on 127.0.0.1: `respond(path)` is the whole HTTP response. Returns the
    /// mirror and the request paths (with their User-Agent) it was sent.
    async fn mock_mirror(
        respond: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> (Mirror, std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let ua = req.lines().find(|l| l.to_ascii_lowercase().starts_with("user-agent:")).map(|l| l[11..].trim().to_string());
                log.lock().unwrap().push((path.clone(), ua.unwrap_or_default()));
                let _ = sock.write_all(respond(&path).as_bytes()).await;
            }
        });
        (Mirror::parse(&format!("http://127.0.0.1:{port}")).unwrap(), seen)
    }

    #[tokio::test]
    async fn fetch_moves_on_to_the_next_mirror() {
        let book = format!("{BOOK}{}", words(300));
        let served = book.clone();
        let (good, good_seen) = mock_mirror(move |path| {
            if path == "/cache/epub/84/pg84.txt" {
                response("200 OK", "text/plain; charset=utf-8", &served)
            } else {
                response("404 Not Found", "text/plain", "")
            }
        })
        .await;
        let (down, down_seen) = mock_mirror(|_| response("503 Service Unavailable", "text/html", "<html>Maintenance</html>")).await;
        let (down2, _) = mock_mirror(|_| response("429 Too Many Requests", "text/plain", "")).await;
        let (maintenance, maintenance_seen) =
            mock_mirror(|_| response("200 OK", "text/html", "<!DOCTYPE html><html><title>Down for maintenance</title></html>")).await;
        let (missing, _) = mock_mirror(|_| response("404 Not Found", "text/plain", "")).await;
        let (removed, _) = mock_mirror(|_| response("410 Gone", "text/plain", "")).await;
        let (junk, _) = mock_mirror(|_| response("200 OK", "text/plain", "Service temporarily unavailable, please try later")).await;
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead = Mirror::parse(&format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port())).unwrap();
        drop(closed);

        let client = http_client();
        let accept = |raw: &[u8]| prepare_book(84, raw, None).map(|_| ());
        let fetch84 = |ms: Vec<Mirror>| {
            let client = client.clone();
            async move { fetch(&client, &ms, 84, &accept).await }
        };

        // The first mirror is down (503): the second serves the book, at once.
        let got = fetch84(vec![down.clone(), good.clone()]).await.unwrap();
        assert_eq!(got.raw, book.as_bytes());
        assert_eq!(got.mirror, good);
        assert_eq!(got.url, format!("{}/84/pg84.txt", good.base));
        assert_eq!(down_seen.lock().unwrap().iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["/cache/epub/84/pg84.txt"], "the same path");
        assert!(good_seen.lock().unwrap().iter().all(|(_, ua)| ua == USER_AGENT), "the generic User-Agent everywhere");
        // A maintenance page served with HTTP 200, a 404, a 410, something that isn't a book,
        // a refused connection: each moves on to the next mirror.
        for first in [&maintenance, &missing, &removed, &junk, &dead, &down2] {
            let got = fetch84(vec![first.clone(), good.clone()]).await.unwrap_or_else(|e| panic!("after {}: {e}", first.host));
            assert_eq!(got.mirror, good, "after {}", first.host);
        }
        assert_eq!(maintenance_seen.lock().unwrap().len(), 1);
        // The first mirror that has it wins: the others aren't asked.
        let before = down_seen.lock().unwrap().len();
        assert_eq!(fetch84(vec![good.clone(), down.clone()]).await.unwrap().mirror, good);
        assert_eq!(down_seen.lock().unwrap().len(), before, "a later mirror isn't asked once one served the book");

        // Every mirror fails transiently: transient, naming each mirror.
        match fetch84(vec![down.clone(), down2.clone(), maintenance.clone()]).await {
            Err(DownloadError::Transient(why)) => {
                for m in [&down, &down2, &maintenance] {
                    assert!(why.contains(&m.host), "{why}");
                }
                assert!(why.contains("503") && why.contains("429") && why.contains("error page"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        // 404 / 410 everywhere: gone. 404 on some, down on the others: missing (given up on
        // after a few of these, as the PGLAF mirrors 404 and an unreachable mirror do for an
        // ebook with no plain-text file).
        assert!(matches!(fetch84(vec![missing.clone(), removed.clone()]).await, Err(DownloadError::Gone(_))));
        match fetch84(vec![missing.clone(), removed.clone(), dead.clone()]).await {
            Err(DownloadError::Missing(why)) => assert!(why.contains("404") && why.contains(&dead.host), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(fetch84(vec![missing.clone(), down.clone()]).await, Err(DownloadError::Missing(_))));
        // Something that isn't a book, and no mirror with the book: the book's problem.
        assert!(matches!(fetch84(vec![junk.clone(), missing.clone()]).await, Err(DownloadError::Invalid(_))));
        assert!(matches!(fetch84(vec![junk.clone(), down.clone()]).await, Err(DownloadError::Transient(_))), "unless a mirror may still have it");
        assert!(matches!(fetch84(Vec::new()).await, Err(DownloadError::Transient(_))));
    }
}
