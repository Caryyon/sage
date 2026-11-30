//! The public feed: the only thing the Observatory's brain ever learns.
//!
//! - The reading list ([`BUILTIN_FEED`], `data/observatory/feed.txt`): Project Gutenberg ebook
//!   ids of well-known US-public-domain works, downloaded one at a time from
//!   `https://www.gutenberg.org/cache/epub/<id>/pg<id>.txt` ([`download`]).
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

/// Where the feed comes from.
#[derive(Clone, Debug)]
pub enum Feed {
    /// Downloaded from `base` (normally [`DEFAULT_FEED_BASE`]) in list order.
    List { entries: Vec<FeedEntry>, base: String },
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

    /// `--feed`: none → the built-in list; a directory → [`Feed::Dir`]; a file → a list.
    /// A download base that [`book_url`] refuses is refused here, so a download never fails
    /// for it (which would count against every book).
    pub fn load(spec: Option<&Path>, base: &str) -> Result<Feed, String> {
        if let Some(p) = spec.filter(|p| p.is_dir()) {
            let entries = local_books(p)?.into_iter().map(|(_, e)| e).collect();
            return Ok(Feed::Dir { dir: p.to_path_buf(), entries });
        }
        book_url(base, 1)?;
        let Some(p) = spec else {
            return Ok(Feed::List { entries: builtin(), base: base.to_string() });
        };
        let text = std::fs::read_to_string(p).map_err(|e| format!("--feed {}: {e}", p.display()))?;
        Ok(Feed::List { entries: parse_list(&text).map_err(|e| format!("--feed {}: {e}", p.display()))?, base: base.to_string() })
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
    /// HTTP 404 or 410: Gutenberg has no such book. Given up on at once.
    Gone(String),
    /// The server sent something that can't be a book (larger than [`MAX_BOOK_BYTES`]).
    Invalid(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::Transient(m) | DownloadError::Gone(m) | DownloadError::Invalid(m) => f.write_str(m),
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

/// Download one book (no more than [`MAX_BOOK_BYTES`]) with the generic [`USER_AGENT`].
pub async fn download(client: &reqwest::Client, base: &str, id: u64) -> Result<Vec<u8>, DownloadError> {
    // (`Feed::load` checked the base, so this doesn't fail; if it did, it isn't the book's fault.)
    let url = book_url(base, id).map_err(DownloadError::Transient)?;
    let mut resp = client.get(&url).send().await.map_err(|e| DownloadError::Transient(format!("{url}: {e}")))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Err(DownloadError::Gone(format!("{url}: HTTP {status}")));
    }
    if !status.is_success() {
        return Err(DownloadError::Transient(format!("{url}: HTTP {status}")));
    }
    if resp.content_length().is_some_and(|n| n as usize > MAX_BOOK_BYTES) {
        return Err(DownloadError::Invalid(format!("{url}: larger than {MAX_BOOK_BYTES} bytes")));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| DownloadError::Transient(format!("{url}: {e}")))? {
        if body.len() + chunk.len() > MAX_BOOK_BYTES {
            return Err(DownloadError::Invalid(format!("{url}: larger than {MAX_BOOK_BYTES} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The HTTP client for [`download`].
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
        assert!(Feed::load(None, "http://example.com/mirror").is_err());
        assert!(Feed::load(None, DEFAULT_FEED_BASE).is_ok());
    }
}
