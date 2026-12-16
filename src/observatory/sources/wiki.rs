//! Wikipedia (the Encyclopedia shelf) and Wikinews (the News shelf), through the MediaWiki
//! Action API: one article per request (`prop=extracts`, plain text with `== section ==`
//! headings), one request at a time, with `maxlag=5` (a lagged server answers `maxlag`, which
//! counts as a transient failure: the shelf backs off).
//!
//! - **Wikipedia**: the titles of `data/observatory/sources/wikipedia.txt` (Vital Articles,
//!   level 3), then those of `vital4.txt` (level 4, made by `scripts/observatory-vital4.py`), then
//!   those of `vital5.txt` (a batch of level 5, made by `scripts/observatory-vital5.py`), in
//!   that order. Disambiguation pages and stubs (fewer than [`MIN_ARTICLE_WORDS`])
//!   are skipped; "See also", "References", "External links" and the like are dropped.
//!   CC BY-SA 4.0, credited to Wikipedia's contributors, with the revision read.
//! - **Wikinews**: the members of `Category:Published`, newest first ([`NEWS_INITIAL`] to start
//!   with), checked again every `--news-check` for new ones; once those are read, a check lists
//!   back through the archive up to the shelf's cap. The publication date goes
//!   into the title ("… (3 May 2026)"), so a recall shows it. The licence follows the date, as
//!   Wikinews states it: public domain before 25 September 2005, CC BY 2.5 until 16 December
//!   2024, CC BY 4.0 after ([`wikinews_license`]). (Wikinews closed to new articles in May 2026;
//!   its archive stays readable.)

use serde::{Deserialize, Serialize};

use super::{markdown_doc, qs, slug, word_count, Http, NewDoc};
use crate::observatory::feed::DownloadError;

pub const WIKIPEDIA_LIST: &str = include_str!("../../../data/observatory/sources/wikipedia.txt");
/// Vital Articles, level 4, less what the other lists hold (made by `scripts/observatory-vital4.py`),
/// read after level 3.
pub const VITAL4_LIST: &str = include_str!("../../../data/observatory/sources/vital4.txt");
/// A batch of the Vital Articles of level 5, less what the other lists hold (made by
/// `scripts/observatory-vital5.py`), read after level 4.
pub const VITAL5_LIST: &str = include_str!("../../../data/observatory/sources/vital5.txt");
/// Companion articles of the reading list: `<gutenberg id> | <article or -> | <author article or ->`
/// (made by `scripts/observatory-companions.py`).
pub const COMPANIONS_LIST: &str = include_str!("../../../data/observatory/sources/companions.txt");
/// The explainers: articles on the topics visitors ask about and the other shelves cover
/// (`explainers.txt`, made by `scripts/observatory-explainers.py`), learned first.
pub const EXPLAINERS_LIST: &str = include_str!("../../../data/observatory/sources/explainers.txt");
pub const WIKIPEDIA_API: &str = "https://en.wikipedia.org/w/api.php";
pub const WIKINEWS_API: &str = "https://en.wikinews.org/w/api.php";
pub const WIKIBOOKS_API: &str = "https://en.wikibooks.org/w/api.php";
/// Wikinews' category of published articles.
pub const NEWS_CATEGORY: &str = "Published";
/// How many of the newest articles the News shelf starts with.
pub const NEWS_INITIAL: usize = 200;
/// Wikibooks' category of featured books.
pub const FEATURED_BOOKS: &str = "Featured books";
/// Wikibooks' category of completed books, read after the featured ones (those left out).
pub const MORE_BOOKS: &str = "Completed books";
/// Wikibooks' category of books nearing completion ("75%"), read after the completed ones
/// (featured and completed ones left out).
pub const NEARLY_DONE_BOOKS: &str = "Books nearing completion";
/// At most this many chapters of one book, in the book's order.
pub const MAX_CHAPTERS: usize = 40;
/// A chapter shorter than this is a table of contents or a stub: skipped.
pub const MIN_CHAPTER_WORDS: usize = 120;
/// Largest API response accepted.
pub const MAX_API_BYTES: usize = 8 * 1024 * 1024;
/// Fewer words than this: a stub, skipped.
pub const MIN_ARTICLE_WORDS: usize = 250;
/// A news article shorter than this isn't worth a memory.
pub const MIN_NEWS_WORDS: usize = 60;

/// Sections that hold no prose of the article's own.
const DROP_SECTIONS: &[&str] = &[
    "see also",
    "notes",
    "references",
    "further reading",
    "external links",
    "bibliography",
    "sources",
    "citations",
    "footnotes",
    "notes and references",
    "references and notes",
    "explanatory notes",
    "works cited",
    "related news",
    "sister links",
    "related articles",
    "gallery",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiEntry {
    pub title: String,
    /// The list's section (People, History, …).
    pub section: String,
}

/// `wikipedia.txt`: `<title> | <section>` per line, `#` comments. Duplicates keep their first place.
pub fn parse_wikipedia_list(text: &str) -> Result<Vec<WikiEntry>, String> {
    let mut out: Vec<WikiEntry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (title, section) = line.split_once('|').map(|(t, s)| (t.trim(), s.trim())).unwrap_or((line, ""));
        if title.is_empty() || title.len() > 250 {
            return Err(format!("'{line}' is not a Wikipedia title"));
        }
        if seen.insert(title.to_string()) {
            out.push(WikiEntry { title: title.to_string(), section: section.to_string() });
        }
    }
    if out.is_empty() {
        return Err("the Wikipedia list has no titles".into());
    }
    Ok(out)
}

/// The Vital Articles: level 3, then level 4, then level 5.
pub fn builtin_wikipedia() -> Vec<WikiEntry> {
    parse_wikipedia_list(&format!("{WIKIPEDIA_LIST}\n{VITAL4_LIST}\n{VITAL5_LIST}"))
        .expect("data/observatory/sources/wikipedia.txt, vital4.txt and vital5.txt parse")
}

/// The explainers, in their list's order (`explainers.txt` has the Vital Articles' format).
pub fn builtin_explainers() -> Vec<WikiEntry> {
    parse_wikipedia_list(EXPLAINERS_LIST).expect("data/observatory/sources/explainers.txt parses")
}

/// A book's companion articles on the Encyclopedia shelf: the article about the work and the
/// one about its author (`None`: no confident match).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Companion {
    pub book: u64,
    pub article: Option<String>,
    pub author: Option<String>,
}

/// `companions.txt`: `<gutenberg id> | <article or -> | <author article or ->` per line, `#` comments.
pub fn parse_companions(text: &str) -> Result<Vec<Companion>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        let book = f[0].parse::<u64>().map_err(|_| format!("line {}: '{}' is not a Gutenberg id", n + 1, f[0]))?;
        let title = |i: usize| f.get(i).filter(|t| !t.is_empty() && **t != "-").map(|t| t.to_string());
        out.push(Companion { book, article: title(1), author: title(2) });
    }
    Ok(out)
}

pub fn builtin_companions() -> Vec<Companion> {
    parse_companions(COMPANIONS_LIST).expect("data/observatory/sources/companions.txt parses")
}

/// The Encyclopedia shelf's reading order: the explainers, then the companions of `books`
/// (learned books, in the order they were learned: each work's article, then its author's), then
/// the Vital Articles. Each title once (a title on two lists keeps its first place).
pub fn wikipedia_reading_list(books: &[u64], companions: &[Companion], explainers: Vec<WikiEntry>, vital: Vec<WikiEntry>) -> Vec<WikiEntry> {
    let by_book: std::collections::HashMap<u64, &Companion> = companions.iter().map(|c| (c.book, c)).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<WikiEntry> = explainers.into_iter().filter(|e| seen.insert(wikipedia_key(&e.title))).collect();
    for c in books.iter().filter_map(|b| by_book.get(b)) {
        for (title, section) in [(&c.article, "Books"), (&c.author, "Authors")] {
            if let Some(t) = title {
                if seen.insert(wikipedia_key(t)) {
                    out.push(WikiEntry { title: t.clone(), section: section.to_string() });
                }
            }
        }
    }
    out.extend(vital.into_iter().filter(|e| seen.insert(wikipedia_key(&e.title))));
    out
}

/// The document key of a Wikipedia list title.
pub fn wikipedia_key(title: &str) -> String {
    format!("wikipedia/{}.md", slug(&title.replace(' ', "_")))
}

/// The document key of a Wikinews article (by page id: titles can be long).
pub fn wikinews_key(item: &NewsItem) -> String {
    format!("wikinews/{}-{}.md", item.published, item.pageid)
}

/// One article as the API returned it.
#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    pub title: String,
    pub pageid: u64,
    pub revid: u64,
    pub url: String,
    pub extract: String,
    pub disambiguation: bool,
}

/// The API request for one article's plain text.
pub fn article_query(api: &str, title: &str) -> String {
    format!(
        "{api}?action=query&format=json&formatversion=2&maxlag=5&redirects=1&prop=extracts%7Cinfo%7Cpageprops\
         &explaintext=1&exsectionformat=wiki&inprop=url&ppprop=disambiguation&titles={}",
        qs(title)
    )
}

/// An API answer that is an error (`maxlag`, …): transient.
fn api_error(v: &serde_json::Value, url: &str) -> Option<DownloadError> {
    let e = v.get("error")?;
    let code = e.get("code").and_then(|c| c.as_str()).unwrap_or("error");
    let info = e.get("info").and_then(|c| c.as_str()).unwrap_or("");
    Some(DownloadError::Transient(format!("{url}: the API said {code}: {}", info.chars().take(200).collect::<String>())))
}

/// Fetch one article's plain text. A page that doesn't exist is [`DownloadError::Gone`].
pub async fn fetch_article(http: &mut Http, api: &str, title: &str) -> Result<Article, DownloadError> {
    let url = article_query(api, title);
    let v = http.get_json(&url, MAX_API_BYTES).await?;
    if let Some(e) = api_error(&v, &url) {
        return Err(e);
    }
    let page = v.pointer("/query/pages/0").ok_or_else(|| DownloadError::Transient(format!("{url}: no page in the answer")))?;
    if page.get("missing").is_some() || page.get("invalid").is_some() {
        return Err(DownloadError::Gone(format!("{url}: no such page")));
    }
    let s = |k: &str| page.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let n = |k: &str| page.get(k).and_then(|x| x.as_u64()).unwrap_or_default();
    Ok(Article {
        title: s("title"),
        pageid: n("pageid"),
        revid: n("lastrevid"),
        url: s("fullurl"),
        extract: s("extract"),
        disambiguation: page.pointer("/pageprops/disambiguation").is_some(),
    })
}

/// Plain text with `== Heading ==` lines into Markdown: `##` per level, the sections in
/// [`DROP_SECTIONS`] (and everything under them) dropped, lines that Markdown would read as
/// headings or quotes escaped, empty sections left out.
pub fn extract_to_markdown(extract: &str) -> String {
    let mut blocks: Vec<String> = Vec::new();
    // While inside a dropped section: its level.
    let mut dropping: Option<usize> = None;
    // Headings not written yet (written once text follows; an empty section never is).
    let mut pending: Vec<(usize, String)> = Vec::new();
    for line in extract.lines() {
        let t = line.trim();
        if let Some((level, heading)) = wiki_heading(t) {
            if dropping.is_some_and(|d| level > d) {
                continue;
            }
            dropping = None;
            pending.retain(|(l, _)| *l < level);
            if DROP_SECTIONS.contains(&heading.to_lowercase().as_str()) {
                dropping = Some(level);
            } else {
                pending.push((level, format!("{} {heading}", "#".repeat(level.clamp(2, 6)))));
            }
            continue;
        }
        if dropping.is_some() || t.is_empty() {
            continue;
        }
        blocks.extend(pending.drain(..).map(|(_, h)| h));
        // Each line of an extract is a paragraph.
        let escaped = if t.starts_with('#') || t.starts_with('>') || t.starts_with("---") || t.starts_with("===") {
            format!("\\{t}")
        } else {
            t.to_string()
        };
        blocks.push(escaped);
    }
    blocks.join("\n\n")
}

/// `== Heading ==` → (2, "Heading").
fn wiki_heading(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|&c| c == '=').count();
    if !(2..=6).contains(&level) || !line.ends_with(&"=".repeat(level)) || line.len() <= 2 * level {
        return None;
    }
    let inner = line[level..line.len() - level].trim();
    (!inner.is_empty() && !inner.starts_with('=')).then_some((level, inner))
}

/// A Wikipedia article as a document, or why not (a disambiguation page, a stub, no https URL).
pub fn wikipedia_doc(entry: &WikiEntry, a: &Article, api: &str) -> Result<NewDoc, String> {
    if a.disambiguation {
        return Err(format!("'{}' is a disambiguation page", a.title));
    }
    if !a.url.starts_with("https://") {
        return Err(format!("'{}' has no https URL", a.title));
    }
    let body = extract_to_markdown(&a.extract);
    let words = word_count(&body);
    if words < MIN_ARTICLE_WORDS {
        return Err(format!("'{}' is a stub ({words} words)", a.title));
    }
    let title = if a.title.is_empty() { entry.title.clone() } else { a.title.clone() };
    Ok(NewDoc {
        key: wikipedia_key(&entry.title),
        markdown: markdown_doc(&title, &body),
        title: title.clone(),
        url: a.url.clone(),
        license: "CC BY-SA 4.0",
        attribution: format!("“{title}”, Wikipedia, the free encyclopedia, by its contributors (revision {})", a.revid),
        item: entry.title.clone(),
        fetched_from: Some(article_query(api, &entry.title)),
        published: None,
        revision: Some(a.revid.to_string()),
    })
}

// ── Curiosity: a topic to an article ────────────────────────────────────────────────────────

/// The English Wikipedia article a curiosity topic names ([`crate::observatory::curiosity`],
/// docs/OBSERVATORY_CURIOSITY.md): `Ok(Ok(title))`, or `Ok(Err(why))` when there is none or it
/// is refused ([`crate::observatory::curiosity::refusal`]). Two or three requests, one at a time:
/// the page whose title matches the topic ignoring case and punctuation (`srwhat=nearmatch`),
/// else an ordinary search's best result only when its title is the topic's words
/// ([`title_matches`]); then the page itself, redirects followed, with its categories.
pub async fn resolve_topic(http: &mut Http, api: &str, topic: &str) -> Result<Result<String, String>, DownloadError> {
    // The requests' URLs hold the topic: an error says what went wrong without them, so it can
    // be logged, kept in the shelf's state or as a refusal (docs/OBSERVATORY_CURIOSITY.md).
    resolve_topic_inner(http, api, topic).await.map_err(topic_free)
}

/// `e` without anything of its message but the kind of failure (an HTTP status, an API error
/// code, a size limit): the URL, and so the topic, is dropped.
pub fn topic_free(e: DownloadError) -> DownloadError {
    let say = |m: &str| -> String {
        let status = m.find("HTTP ").map(|i| m[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == ' ').take(8).collect::<String>());
        let code = m.find("the API said ").map(|i| m[i + 13..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect::<String>());
        let what = if let Some(s) = status {
            s.trim().to_string()
        } else if let Some(c) = code {
            format!("the API said {c}")
        } else if m.contains("larger than") {
            "too large".to_string()
        } else if m.contains("robots.txt") {
            "robots.txt disallows it".to_string()
        } else if m.contains("timed out") {
            "timed out".to_string()
        } else {
            "the request failed".to_string()
        };
        format!("a curiosity lookup on Wikipedia: {what}")
    };
    match e {
        DownloadError::Transient(m) => DownloadError::Transient(say(&m)),
        DownloadError::Gone(m) => DownloadError::Gone(say(&m)),
        DownloadError::Invalid(m) => DownloadError::Invalid(say(&m)),
        DownloadError::Missing(m) => DownloadError::Missing(say(&m)),
    }
}

async fn resolve_topic_inner(http: &mut Http, api: &str, topic: &str) -> Result<Result<String, String>, DownloadError> {
    let search = |what: &str, limit: usize| {
        format!(
            "{api}?action=query&format=json&formatversion=2&maxlag=5&list=search&srsearch={}{what}&srnamespace=0&srlimit={limit}&srprop=",
            qs(topic)
        )
    };
    let titles = |v: &serde_json::Value| -> Vec<String> {
        v.pointer("/query/search").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|p| p.get("title")?.as_str().map(str::to_string)).collect()).unwrap_or_default()
    };
    let url = search("&srwhat=nearmatch", 1);
    let v = http.get_json(&url, MAX_API_BYTES).await?;
    if let Some(e) = api_error(&v, &url) {
        return Err(e);
    }
    let mut title = titles(&v).into_iter().next();
    if title.is_none() {
        let url = search("", 3);
        let v = http.get_json(&url, MAX_API_BYTES).await?;
        if let Some(e) = api_error(&v, &url) {
            return Err(e);
        }
        title = titles(&v).into_iter().find(|t| title_matches(topic, t));
    }
    let Some(title) = title else { return Ok(Err("no article by that name".into())) };
    let url = format!(
        "{api}?action=query&format=json&formatversion=2&maxlag=5&redirects=1&prop=info%7Cpageprops%7Ccategories\
         &ppprop=disambiguation&clshow=!hidden&cllimit=max&titles={}",
        qs(&title)
    );
    let v = http.get_json(&url, MAX_API_BYTES).await?;
    if let Some(e) = api_error(&v, &url) {
        return Err(e);
    }
    let Some(page) = v.pointer("/query/pages/0") else { return Ok(Err("no page in the answer".into())) };
    if page.get("missing").is_some() || page.get("invalid").is_some() {
        return Ok(Err("no such page".into()));
    }
    if page.get("ns").and_then(|n| n.as_u64()) != Some(0) {
        return Ok(Err("not an article".into()));
    }
    let title = page.get("title").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    if title.is_empty() || title.len() > 250 {
        return Ok(Err("no title".into()));
    }
    let categories: Vec<String> =
        page.get("categories").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|c| c.get("title")?.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let disambiguation = page.pointer("/pageprops/disambiguation").is_some();
    if let Some(why) = crate::observatory::curiosity::refusal(&title, &categories, disambiguation) {
        return Ok(Err(why));
    }
    Ok(Ok(title))
}

/// Whether a search result's `title` is the topic: every topic word shares a stem with a word
/// of the title (their first five letters, or the whole of a shorter one with at most a plural's ending more), and the title has at
/// most one content word more ("history byzantine empire" → "History of the Byzantine Empire",
/// not "Byzantine–Ottoman wars").
pub fn title_matches(topic: &str, title: &str) -> bool {
    let content = |t: &str| -> Vec<String> {
        crate::observatory::curate::requery::words(&t.replace(['–', '—', '-', '_', '(', ')', ','], " "))
            .into_iter()
            .filter(|w| !crate::observatory::curate::requery::ASKING.contains(&w.as_str()))
            .collect()
    };
    let stem = |a: &str, b: &str| {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let n = a.len().min(b.len()).min(5);
        n >= 3 && a[..n] == b[..n] && (n == 5 || a.len().abs_diff(b.len()) <= 2)
    };
    let (topic, title) = (content(topic), content(title));
    !topic.is_empty() && title.len() <= topic.len() + 1 && topic.iter().all(|w| title.iter().any(|t| stem(w, t)))
}

// ── Wikinews ────────────────────────────────────────────────────────────────────────────────

/// A published Wikinews article, as the category lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsItem {
    pub title: String,
    pub pageid: u64,
    /// YYYY-MM-DD (when it was published: added to the category).
    pub published: String,
}

/// The newest `limit` members of the published category, newest first (several requests of
/// up to 500 when `limit` is larger).
pub async fn published_news(http: &mut Http, api: &str, category: &str, limit: usize) -> Result<Vec<NewsItem>, DownloadError> {
    category_members(http, api, category, true, limit).await
}

/// The members of `Category:<category>` (articles only): newest first by the time they were
/// added (`newest`), else in the category's own order. `published`: the day each was added.
pub async fn category_members(http: &mut Http, api: &str, category: &str, newest: bool, limit: usize) -> Result<Vec<NewsItem>, DownloadError> {
    let mut out: Vec<NewsItem> = Vec::new();
    let mut cont: Option<String> = None;
    while out.len() < limit {
        let mut url = format!(
            "{api}?action=query&format=json&formatversion=2&maxlag=5&list=categorymembers&cmtitle={}\
             &cmsort={}&cmnamespace=0&cmprop=title%7Cids%7Ctimestamp&cmlimit={}",
            qs(&format!("Category:{category}")),
            if newest { "timestamp&cmdir=desc" } else { "sortkey" },
            (limit - out.len()).clamp(1, 500)
        );
        if let Some(c) = &cont {
            url.push_str(&format!("&cmcontinue={}", qs(c)));
        }
        let v = http.get_json(&url, MAX_API_BYTES).await?;
        if let Some(e) = api_error(&v, &url) {
            return Err(e);
        }
        let members = v.pointer("/query/categorymembers").and_then(|m| m.as_array()).cloned().unwrap_or_default();
        for m in &members {
            let title = m.get("title").and_then(|t| t.as_str()).unwrap_or_default();
            let pageid = m.get("pageid").and_then(|t| t.as_u64()).unwrap_or_default();
            let ts = m.get("timestamp").and_then(|t| t.as_str()).unwrap_or_default();
            let published = ts.get(..10).unwrap_or_default();
            if title.is_empty() || pageid == 0 || !is_date(published) {
                continue;
            }
            out.push(NewsItem { title: title.to_string(), pageid, published: published.to_string() });
        }
        cont = v.pointer("/continue/cmcontinue").and_then(|c| c.as_str()).map(str::to_string);
        if cont.is_none() || members.is_empty() {
            break;
        }
    }
    out.truncate(limit);
    Ok(out)
}

fn is_date(s: &str) -> bool {
    s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

/// The licence of a Wikinews article published on `date` (YYYY-MM-DD), as Wikinews states it.
pub fn wikinews_license(date: &str) -> &'static str {
    if date < "2005-09-25" {
        "Public domain"
    } else if date < "2024-12-16" {
        "CC BY 2.5"
    } else {
        "CC BY 4.0"
    }
}

/// "3 May 2026" for 2026-05-03.
pub fn long_date(date: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let y = date.get(..4).unwrap_or_default();
    let m: usize = date.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0);
    let d: u32 = date.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(0);
    match MONTHS.get(m.wrapping_sub(1)) {
        Some(month) if d > 0 => format!("{d} {month} {y}"),
        _ => date.to_string(),
    }
}

/// A news article's title with its date: "Pope Leo XIV visits four nations in Africa (24 April 2026)".
pub fn news_title(title: &str, date: &str) -> String {
    format!("{title} ({})", long_date(date))
}

/// A Wikinews article as a document, or why not.
pub fn wikinews_doc(item: &NewsItem, a: &Article, api: &str) -> Result<NewDoc, String> {
    if !a.url.starts_with("https://") {
        return Err(format!("'{}' has no https URL", a.title));
    }
    let body = extract_to_markdown(&a.extract);
    let words = word_count(&body);
    if words < MIN_NEWS_WORDS {
        return Err(format!("'{}' is too short ({words} words)", a.title));
    }
    let title = news_title(if a.title.is_empty() { &item.title } else { &a.title }, &item.published);
    Ok(NewDoc {
        key: wikinews_key(item),
        markdown: markdown_doc(&title, &body),
        title: title.clone(),
        url: a.url.clone(),
        license: wikinews_license(&item.published),
        attribution: format!("“{}”, Wikinews, {}", if a.title.is_empty() { &item.title } else { &a.title }, long_date(&item.published)),
        item: item.pageid.to_string(),
        fetched_from: Some(article_query(api, &item.title)),
        published: Some(item.published.clone()),
        revision: Some(a.revid.to_string()),
    })
}

// ── Wikibooks (the Courses shelf) ───────────────────────────────────────────────────────────

/// The chapters of Wikibooks book `book`, in the order its main page links them: links to its
/// own subpages (`[[/Chapter/]]`, `[[Book/Chapter|…]]`), at most [`MAX_CHAPTERS`]. A book whose
/// main page links none: its subpages in title order.
pub async fn book_chapters(http: &mut Http, api: &str, book: &str) -> Result<Vec<String>, DownloadError> {
    let url = format!("{api}?action=parse&format=json&formatversion=2&maxlag=5&redirects=1&prop=wikitext&page={}", qs(book));
    let v = http.get_json(&url, MAX_API_BYTES).await?;
    if let Some(e) = api_error(&v, &url) {
        return Err(if v.pointer("/error/code").and_then(|c| c.as_str()) == Some("missingtitle") {
            DownloadError::Gone(format!("{url}: no such book"))
        } else {
            e
        });
    }
    let text = v.pointer("/parse/wikitext").and_then(|t| t.as_str()).unwrap_or_default();
    let mut chapters = chapter_links(book, text);
    if chapters.len() < 2 {
        let url = format!(
            "{api}?action=query&format=json&formatversion=2&maxlag=5&list=allpages&apnamespace=0&aplimit={}&apprefix={}",
            MAX_CHAPTERS,
            qs(&format!("{book}/"))
        );
        let v = http.get_json(&url, MAX_API_BYTES).await?;
        if let Some(e) = api_error(&v, &url) {
            return Err(e);
        }
        let pages = v.pointer("/query/allpages").and_then(|p| p.as_array()).cloned().unwrap_or_default();
        chapters = pages.iter().filter_map(|p| p.get("title")?.as_str().map(str::to_string)).collect();
    }
    chapters.truncate(MAX_CHAPTERS);
    Ok(chapters)
}

/// The subpages of `book` that its wikitext links, in order, each once.
pub fn chapter_links(book: &str, wikitext: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = wikitext;
    while let Some(at) = rest.find("[[") {
        rest = &rest[at + 2..];
        let Some(end) = rest.find("]]") else { break };
        let target = rest[..end].split('|').next().unwrap_or_default().split('#').next().unwrap_or_default().trim();
        rest = &rest[end..];
        let full = if let Some(sub) = target.strip_prefix('/') {
            format!("{book}/{}", sub.trim_end_matches('/'))
        } else {
            target.replace('_', " ")
        };
        let full = full.trim().trim_end_matches('/').to_string();
        let ok = full.len() > book.len() + 1
            && full.starts_with(book)
            && full[book.len()..].starts_with('/')
            && !full.contains(':')
            && !BACK_MATTER.contains(&full.rsplit('/').next().unwrap_or_default().to_lowercase().as_str());
        if ok && !out.contains(&full) {
            out.push(full);
        }
    }
    out
}

/// Chapters about the book rather than its subject: not read.
const BACK_MATTER: &[&str] = &[
    "print version", "printable version", "contributors", "authors", "about", "about the book", "how to contribute",
    "contributing", "license", "gnu free documentation license", "cover", "contents", "table of contents", "index",
];

/// `wikibooks/<book>/<nn>-<chapter>.md`: chapters sort in the book's order.
pub fn wikibooks_key(book: &str, n: usize, chapter: &str) -> String {
    let short = chapter.strip_prefix(book).unwrap_or(chapter).trim_start_matches('/');
    format!("wikibooks/{}/{:02}-{}.md", slug(&book.replace(' ', "_")), n + 1, slug(&short.replace(' ', "_")))
}

/// The document of chapter `n` of `book`. Refused: no https URL, fewer than [`MIN_CHAPTER_WORDS`].
pub fn wikibooks_doc(book: &str, n: usize, chapter: &str, a: &Article, api: &str) -> Result<NewDoc, String> {
    if !a.url.starts_with("https://") {
        return Err(format!("'{}' has no https URL", a.title));
    }
    let body = extract_to_markdown(&a.extract);
    let words = word_count(&body);
    if words < MIN_CHAPTER_WORDS {
        return Err(format!("'{}' is too short ({words} words)", a.title));
    }
    let short = chapter.strip_prefix(book).unwrap_or(chapter).trim_start_matches('/').replace('/', " › ");
    let title = format!("{book} — {short}");
    Ok(NewDoc {
        key: wikibooks_key(book, n, chapter),
        markdown: markdown_doc(&title, &body),
        title: title.clone(),
        url: a.url.clone(),
        license: "CC BY-SA 4.0",
        attribution: format!("“{short}”, from the Wikibooks book “{book}”, by its contributors (revision {})", a.revid),
        item: book.to_string(),
        fetched_from: Some(article_query(api, chapter)),
        published: None,
        revision: Some(a.revid.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companions_come_first_in_learning_order_each_title_once() {
        let comp = parse_companions("# c\n1 | Work A | Author X\n2 | - | Author X\n3 | Work C | -\nx | bad\n").unwrap_err();
        assert!(comp.contains("line 5"), "{comp}");
        let comp = parse_companions("# c\n1 | Work A | Author X\n2 | - | Author X\n3 | Work C | Earth\n").unwrap();
        assert_eq!(comp[1], Companion { book: 2, article: None, author: Some("Author X".into()) });
        let vital = vec![WikiEntry { title: "Earth".into(), section: "Science".into() }, WikiEntry { title: "Moon".into(), section: "Science".into() }];
        let titles = |books: &[u64]| wikipedia_reading_list(books, &comp, Vec::new(), vital.clone()).into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(titles(&[]), ["Earth", "Moon"]);
        assert_eq!(titles(&[3, 2, 1, 9]), ["Work C", "Earth", "Author X", "Work A", "Moon"]);
        // The explainers come before everything else; a title on two lists keeps its first place.
        let explainers = vec![WikiEntry { title: "Node.js".into(), section: "Programming".into() }, WikiEntry { title: "Moon".into(), section: "Science".into() }];
        let list = wikipedia_reading_list(&[3], &comp, explainers, vital.clone());
        let got: Vec<(&str, &str)> = list.iter().map(|e| (e.title.as_str(), e.section.as_str())).collect();
        assert_eq!(got, [("Node.js", "Programming"), ("Moon", "Science"), ("Work C", "Books"), ("Earth", "Authors")]);
    }

    const EXTRACT: &str = "Photosynthesis is a system of biological processes.\nIt makes oxygen.\n\n\n== Overview ==\nMost plants do it.\n# not a heading\n\n=== Z scheme ===\nElectrons move.\n\n== Empty ==\n\n\n== See also ==\n\n\n=== Books ===\nA book.\n\n== References ==\nRef 1\n\n== External links ==\nA link\n";

    #[test]
    fn extracts_become_markdown_without_the_back_matter() {
        let md = extract_to_markdown(EXTRACT);
        assert_eq!(
            md,
            "Photosynthesis is a system of biological processes.\n\nIt makes oxygen.\n\n## Overview\n\nMost plants do it.\n\n\\# not a heading\n\n### Z scheme\n\nElectrons move."
        );
        assert_eq!(wiki_heading("== See also =="), Some((2, "See also")));
        assert_eq!(wiki_heading("==== On land ===="), Some((4, "On land")));
        assert_eq!(wiki_heading("== x ="), None);
        assert_eq!(wiki_heading("2 == 2"), None);
        assert_eq!(wiki_heading("===="), None);
    }

    fn article(extract: &str) -> Article {
        Article { title: "Photosynthesis".into(), pageid: 1, revid: 42, url: "https://en.wikipedia.org/wiki/Photosynthesis".into(), extract: extract.into(), disambiguation: false }
    }

    #[test]
    fn wikipedia_documents_are_attributed_and_stubs_skipped() {
        let entry = WikiEntry { title: "Photosynthesis".into(), section: "Science".into() };
        let long = format!("{}\n\n== More ==\n{}", "Plants make sugar from light. ".repeat(60), "Chlorophyll is green. ".repeat(40));
        let d = wikipedia_doc(&entry, &article(&long), WIKIPEDIA_API).unwrap();
        assert_eq!(d.key, "wikipedia/Photosynthesis.md");
        assert!(d.markdown.starts_with("# Photosynthesis\n\nPlants make sugar"), "{}", &d.markdown[..60]);
        assert!(d.markdown.contains("\n## More\n"));
        assert_eq!(d.license, "CC BY-SA 4.0");
        assert!(d.attribution.contains("Wikipedia") && d.attribution.contains("revision 42"), "{}", d.attribution);
        assert_eq!(d.revision.as_deref(), Some("42"));
        assert!(wikipedia_doc(&entry, &article("A stub."), WIKIPEDIA_API).unwrap_err().contains("stub"));
        let mut dis = article(&long);
        dis.disambiguation = true;
        assert!(wikipedia_doc(&entry, &dis, WIKIPEDIA_API).unwrap_err().contains("disambiguation"));
        let mut http = article(&long);
        http.url = "http://en.wikipedia.org/wiki/X".into();
        assert!(wikipedia_doc(&entry, &http, WIKIPEDIA_API).is_err());
    }

    #[test]
    fn the_builtin_lists() {
        let list = builtin_wikipedia();
        assert!(list.len() >= 950 + 8000 + 15_000, "{}", list.len());
        // Level 3 first, then level 4 (also interleaved, none a level 3 article again).
        assert_eq!(list[0].title, "Hammurabi");
        let l3 = parse_wikipedia_list(WIKIPEDIA_LIST).unwrap();
        assert!(list[..l3.len()] == l3[..]);
        let l4: Vec<&WikiEntry> = list[l3.len()..].iter().collect();
        let sublists: std::collections::HashSet<&str> = l4.iter().take(20).map(|e| e.section.as_str()).collect();
        assert!(sublists.len() >= 8, "{sublists:?}");
        assert!(list.iter().any(|e| e.title == "Ada Lovelace" || e.title == "Toshiro Mifune"));
        assert!(list.iter().any(|e| e.title == "Photosynthesis"));
        // Level 5 after level 4, interleaved too.
        let l4n = parse_wikipedia_list(VITAL4_LIST).unwrap().len();
        let l5 = &list[l3.len() + l4n..];
        assert!((15_000..=18_000).contains(&l5.len()), "{}", l5.len());
        let first5: std::collections::HashSet<&str> = l5.iter().take(40).map(|e| e.section.as_str()).collect();
        assert!(first5.len() >= 15, "{first5:?}");
        assert!(list.iter().all(|e| !e.section.is_empty()));
        let comp = builtin_companions();
        assert!(comp.len() >= 400 && comp.iter().filter(|c| c.article.is_some()).count() >= 300, "{}", comp.len());
        assert!(comp.iter().any(|c| c.book == 1342 && c.article.as_deref() == Some("Pride and Prejudice") && c.author.as_deref() == Some("Jane Austen")));
        // Interleaved: the first dozen come from several sections.
        let first: std::collections::HashSet<&str> = list.iter().take(12).map(|e| e.section.as_str()).collect();
        assert!(first.len() >= 8, "{first:?}");
        let keys: std::collections::HashSet<String> = list.iter().map(|e| wikipedia_key(&e.title)).collect();
        assert_eq!(keys.len(), list.len(), "every title has its own file");
        // The explainers: about 300 new articles, none already a Vital Article or a companion.
        let ex = builtin_explainers();
        assert!((300..=400).contains(&ex.len()), "{}", ex.len());
        let companions: std::collections::HashSet<String> = comp.iter().flat_map(|c| [c.article.clone(), c.author.clone()]).flatten().map(|t| wikipedia_key(&t)).collect();
        assert!(ex.iter().all(|e| !keys.contains(&wikipedia_key(&e.title)) && !companions.contains(&wikipedia_key(&e.title))), "explainers are new articles");
        for t in ["Node.js", "React (software)", "Kubernetes", "Recursion (computer science)", "Diffusion model", "Confidence interval", "Patent", "Captain Nemo"] {
            assert!(ex.iter().any(|e| e.title == t), "{t} is an explainer");
        }
        let ex_keys: std::collections::HashSet<String> = ex.iter().map(|e| wikipedia_key(&e.title)).collect();
        assert_eq!(ex_keys.len(), ex.len());
        let all = wikipedia_reading_list(&[], &comp, ex.clone(), list.clone());
        assert!(ex.len() + companions.len() + list.len() <= crate::observatory::shelves::default_cap(super::super::Kind::Wikipedia), "the cap leaves room for all three lists");
        assert_eq!(all[0].title, ex[0].title, "explainers first");
    }

    #[test]
    fn wikibooks_chapters_in_the_books_order() {
        let text = "Intro [[/Getting Started/]] then [[Cookbook/Eggs|eggs]] and [[Cookbook/Eggs#Boiled]], \
                    [[Other book/Page]], [[File:X.png]], [[Cookbook/Bread/]] [[Cookbook]] [[/How to contribute/]] [[Cookbook/Print version]]";
        assert_eq!(chapter_links("Cookbook", text), ["Cookbook/Getting Started", "Cookbook/Eggs", "Cookbook/Bread"]);
        assert_eq!(wikibooks_key("Cookbook", 1, "Cookbook/Eggs"), "wikibooks/Cookbook/02-Eggs.md");
        let a = Article { title: "Cookbook/Eggs".into(), pageid: 1, revid: 9, url: "https://en.wikibooks.org/wiki/Cookbook/Eggs".into(), extract: "Eggs are boiled in water. ".repeat(40), disambiguation: false };
        let d = wikibooks_doc("Cookbook", 1, "Cookbook/Eggs", &a, WIKIBOOKS_API).unwrap();
        assert_eq!((d.title.as_str(), d.license), ("Cookbook — Eggs", "CC BY-SA 4.0"));
        assert!(d.attribution.contains("Wikibooks") && d.attribution.contains("revision 9"));
        let short = Article { extract: "Contents".into(), ..a };
        assert!(wikibooks_doc("Cookbook", 1, "Cookbook/Eggs", &short, WIKIBOOKS_API).is_err());
    }

    #[test]
    fn a_failed_lookup_says_nothing_of_the_topic() {
        let url = "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch=john+smith+elm+street";
        for e in [
            DownloadError::Transient(format!("{url}: HTTP 503 Service Unavailable, retry after 5 s")),
            DownloadError::Transient(format!("{url}: the API said maxlag: Waiting for db: 6 seconds lagged (john smith)")),
            DownloadError::Invalid(format!("{url}: larger than 2000000 bytes")),
            DownloadError::Transient(format!("error sending request for url ({url}): connection refused")),
            DownloadError::Gone(format!("{url}: HTTP 404 Not Found")),
        ] {
            let kind = std::mem::discriminant(&e);
            let out = topic_free(e);
            assert_eq!(std::mem::discriminant(&out), kind, "the kind is kept (transient backs off)");
            let m = out.to_string();
            assert!(!m.contains("john") && !m.contains("smith") && !m.contains("elm") && !m.contains("srsearch"), "{m}");
            assert!(m.starts_with("a curiosity lookup on Wikipedia: "), "{m}");
        }
        assert!(topic_free(DownloadError::Transient("x: HTTP 503 Service".into())).to_string().ends_with("HTTP 503"));
        assert!(topic_free(DownloadError::Transient("x: the API said maxlag: y".into())).to_string().ends_with("the API said maxlag"));
    }

    #[test]
    fn search_results_must_be_the_topic() {
        assert!(title_matches("history byzantine empire", "History of the Byzantine Empire"));
        assert!(title_matches("black holes", "Black hole"));
        assert!(!title_matches("krebs cycle", "Citric acid cycle (Krebs cycle)"), "two more words");
        assert!(!title_matches("byzantine empire", "Byzantine–Ottoman wars"));
        assert!(!title_matches("cat", "Catalonia"), "a short word must be the whole word");
        assert!(title_matches("cat", "Cat"));
        assert!(!title_matches("", "Anything"));
    }

    #[test]
    fn news_licences_follow_the_date() {
        assert_eq!(wikinews_license("2005-01-02"), "Public domain");
        assert_eq!(wikinews_license("2005-09-25"), "CC BY 2.5");
        assert_eq!(wikinews_license("2024-12-15"), "CC BY 2.5");
        assert_eq!(wikinews_license("2024-12-16"), "CC BY 4.0");
        assert_eq!(wikinews_license("2026-05-03"), "CC BY 4.0");
        for l in ["Public domain", "CC BY 2.5", "CC BY 4.0"] {
            assert!(super::super::license_allowed(l));
        }
        assert_eq!(long_date("2026-05-03"), "3 May 2026");
        assert_eq!(news_title("Wikinews closes", "2026-05-03"), "Wikinews closes (3 May 2026)");
        let item = NewsItem { title: "Wikinews closes".into(), pageid: 3088290, published: "2026-05-03".into() };
        assert_eq!(wikinews_key(&item), "wikinews/2026-05-03-3088290.md");
        let body = "Sunday, May 3, 2026\n\nThe foundation closed the site after many years of volunteer reporting. ".repeat(8) + "\n== Sources ==\nA source";
        let a = Article { title: item.title.clone(), pageid: 3088290, revid: 7, url: "https://en.wikinews.org/wiki/Wikinews_closes".into(), extract: body, disambiguation: false };
        let d = wikinews_doc(&item, &a, WIKINEWS_API).unwrap();
        assert!(d.markdown.starts_with("# Wikinews closes (3 May 2026)\n"), "{}", d.markdown);
        assert!(!d.markdown.contains("A source"));
        assert_eq!((d.license, d.published.as_deref()), ("CC BY 4.0", Some("2026-05-03")));
        assert!(d.attribution.contains("Wikinews"));
    }
}
