//! US federal news (the News shelf, with Wikinews): the agencies of
//! `data/observatory/sources/govnews.txt` (NASA, NOAA, USGS, CDC, the Voice of America, NSF),
//! read from their official feeds. Works of the US federal government are in the public domain
//! (17 U.S.C. 105); an article that marks any of its text as someone else's is skipped
//! ([`super::marks_third_party`]), as is one with a credit line that is not the agency's own or
//! one naming a wire service it republishes under licence ([`credit_problem`]: VOA carries AP,
//! Reuters and AFP copy), and images are never read. The shelf is a rolling window: the newest articles of each agency
//! are kept, the oldest forgotten ([`super::super::shelves`]).

use super::wiki::{long_date, news_title};
use super::xmlish;
use super::{markdown_doc, parse_sections, slug, word_count, DownloadError, Http, NewDoc};

pub const LIST: &str = include_str!("../../../data/observatory/sources/govnews.txt");
pub const LICENSE: &str = "Public domain (US federal government work)";
pub const MAX_FEED_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
/// CDC's content syndication API.
pub const CDC_API: &str = "https://tools.cdc.gov/api/v2/resources/media";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The feed's own full text.
    Feed,
    /// The article's page, its main part.
    Page,
    /// CDC's syndication API.
    Cdc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agency {
    pub id: String,
    pub title: String,
    pub feeds: Vec<String>,
    pub mode: Mode,
    pub hosts: Vec<String>,
    pub exclude: Vec<String>,
    /// Page mode: CSS selectors of the main part, the first that matches with enough words wins.
    pub main: Vec<String>,
    pub min_words: usize,
    pub attribution: String,
    /// Names the agency goes by: a credit line that names it is its own ([`credit_problem`]).
    pub own: Vec<String>,
    /// News agencies (wire services) and others whose copy the agency republishes under licence:
    /// an article naming any of them anywhere (title, byline, text) is skipped.
    pub wire: Vec<String>,
    /// Page mode: CSS selectors of the byline. When set, an article needs a byline (or a note
    /// that it is the agency's own) and no byline may name a wire service.
    pub byline: Vec<String>,
    /// Page mode: CSS selectors of more of the page whose text is checked (not learned): a
    /// credit line or a wire service there skips the article (NSF notes "This article was
    /// originally published by …" below its body).
    pub check: Vec<String>,
}

pub fn parse_list(text: &str) -> Result<Vec<Agency>, String> {
    let mut out = Vec::new();
    for s in parse_sections(text)? {
        let list = |k: &str| -> Vec<String> {
            s.get(k)
                .unwrap_or_default()
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        };
        let feeds: Vec<String> = s.all("feed").into_iter().map(str::to_string).collect();
        if feeds.is_empty() || feeds.iter().any(|f| !f.starts_with("https://")) {
            return Err(format!("[{}]: needs https feeds", s.name));
        }
        let mode = match s.need("mode")? {
            "feed" => Mode::Feed,
            "page" => Mode::Page,
            "cdc" => Mode::Cdc,
            m => return Err(format!("[{}]: unknown mode {m}", s.name)),
        };
        out.push(Agency {
            id: slug(&s.name),
            title: s.need("title")?.to_string(),
            feeds,
            mode,
            hosts: list("hosts"),
            exclude: list("exclude"),
            main: list("main"),
            min_words: s
                .get("min_words")
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
            attribution: s.need("attribution")?.to_string(),
            own: match list("own") {
                o if o.is_empty() => vec![s.need("title")?.to_string()],
                o => o,
            },
            wire: list("wire"),
            byline: list("byline"),
            check: list("check"),
        });
    }
    Ok(out)
}

pub fn builtin_agencies() -> Vec<Agency> {
    parse_list(LIST).expect("data/observatory/sources/govnews.txt parses")
}

/// An item of a feed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedItem {
    pub title: String,
    pub link: String,
    /// YYYY-MM-DD.
    pub date: String,
    /// The item's HTML (its full text, or a teaser).
    pub html: String,
}

/// YYYY-MM-DD of an RFC 822 date ("Sun, 06 Dec 2026 05:05:00 +0000") or an ISO one.
pub fn feed_date(s: &str) -> Option<String> {
    let s = s.trim();
    if s.len() >= 10
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && s[..4].chars().all(|c| c.is_ascii_digit())
    {
        return Some(s[..10].to_string());
    }
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let toks: Vec<&str> = s.split([' ', ',']).filter(|t| !t.is_empty()).collect();
    let mi = toks
        .iter()
        .position(|t| t.len() >= 3 && MONTHS.contains(&t[..3].to_ascii_lowercase().as_str()))?;
    let m = MONTHS
        .iter()
        .position(|x| *x == toks[mi][..3].to_ascii_lowercase())?
        + 1;
    let d: u32 = toks.get(mi.checked_sub(1)?)?.parse().ok()?;
    let y: u32 = toks.get(mi + 1)?.parse().ok()?;
    ((1..=31).contains(&d) && (1990..=2200).contains(&y)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A feed's link, repaired: template comments some feeds leak into it removed (USGS), tracking
/// parameters and fragments dropped, path segments of underscores only dropped.
pub fn repair_link(link: &str) -> String {
    let mut s = xmlish::decode_entities(link.trim());
    if s.contains("%3C%21--") || s.contains("<!--") {
        s = percent_decode(&s);
        while let Some(a) = s.find("<!--") {
            match s[a..].find("-->") {
                Some(e) => s.replace_range(a..a + e + 3, ""),
                None => s.truncate(a),
            }
        }
    }
    let s = s.split(['#']).next().unwrap_or("").to_string();
    let (base, query) = s.split_once('?').unwrap_or((&s, ""));
    let kept: Vec<&str> = query
        .split('&')
        .filter(|kv| !kv.is_empty() && !kv.starts_with("utm_") && !kv.starts_with("amp;utm_"))
        .collect();
    let (scheme_host, path) = match base
        .find("://")
        .and_then(|p| base[p + 3..].find('/').map(|q| p + 3 + q))
    {
        Some(at) => (&base[..at], &base[at..]),
        None => (base, ""),
    };
    let segs: Vec<&str> = path
        .split('/')
        .filter(|seg| !seg.chars().all(|c| c == '_') || seg.is_empty())
        .collect();
    let mut out = format!("{scheme_host}{}", segs.join("/"));
    if out.ends_with('/') && !path.ends_with('/') {
        out.pop();
    }
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    out
}

/// The items of an RSS or Atom feed.
pub fn parse_feed(xml: &str) -> Vec<FeedItem> {
    let root = xmlish::parse(xml);
    let mut items: Vec<&xmlish::Node> = root.find_all("item");
    if items.is_empty() {
        items = root.find_all("entry");
    }
    items
        .into_iter()
        .map(|it| {
            let link = match it.child("link") {
                Some(l) if l.text().trim().is_empty() => l.attr("href").unwrap_or("").to_string(),
                Some(l) => l.text(),
                None => String::new(),
            };
            let date = ["pubDate", "published", "updated", "dc:date"]
                .iter()
                .find_map(|k| feed_date(&it.child_text(k)))
                .unwrap_or_default();
            let enc = it.child_text("content:encoded");
            let desc = [
                it.child_text("description"),
                it.child_text("content"),
                it.child_text("summary"),
            ]
            .into_iter()
            .max_by_key(|d| d.len())
            .unwrap_or_default();
            FeedItem {
                title: it
                    .child_text("title")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                link: repair_link(&link),
                date,
                html: if enc.len() > desc.len() { enc } else { desc },
            }
        })
        .collect()
}

/// The host of `url` (lowercase), if it is https.
pub fn https_host(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "https")?;
    u.host_str().map(str::to_ascii_lowercase)
}

/// Whether `agency` reads `item` at all: on one of its hosts, not excluded, dated, titled.
pub fn wanted(agency: &Agency, item: &FeedItem) -> bool {
    let host_ok = match agency.mode {
        // CDC's feed links to its API; the article's own host is checked when it is read.
        Mode::Cdc => cdc_media_id(&item.link).is_some(),
        _ => https_host(&item.link).is_some_and(|h| agency.hosts.iter().any(|x| *x == h)),
    };
    host_ok
        && !item.title.is_empty()
        && !item.date.is_empty()
        && !agency.exclude.iter().any(|x| {
            item.link
                .to_ascii_lowercase()
                .contains(&x.to_ascii_lowercase())
        })
}

pub fn news_key(agency: &Agency, date: &str, title: &str) -> String {
    format!(
        "govnews/{}/{date}-{}.md",
        agency.id,
        slug(&title.chars().take(80).collect::<String>())
    )
}

/// CDC's media id in a feed link (`…download.asp?m=132608&c=766843` → 766843).
pub fn cdc_media_id(link: &str) -> Option<String> {
    let q = link.split_once('?')?.1;
    q.split('&')
        .filter_map(|kv| kv.trim_start_matches("amp;").strip_prefix("c="))
        .find(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

/// Phrases of a credit line: the article (or part of it) is someone else's work, or was
/// reported with someone else. A sentence holding one is fine only when it names the agency
/// itself ("adapted from the original VOA Mandarin article", "VOA's … contributed").
pub const CREDIT_PHRASES: &[&str] = &[
    "contributed to this report",
    "contributed to this story",
    "contributed to this article",
    "contributed reporting",
    "contributed to the reporting",
    "additional reporting",
    "with reporting by",
    "reporting by",
    "information for this report",
    "information in this report",
    "information from this report",
    "some information",
    "material for this report",
    "material from",
    "report came from",
    "this report includes",
    "this report contains",
    "wire services",
    "wire reports",
    "news agencies",
    "agencies contributed",
    "originally published",
    "originally appeared",
    "first published",
    "first appeared",
    "adapted from",
    "translated from",
    "excerpted from",
    "reproduced from",
    "republished",
    "reprinted",
    "courtesy of",
];

/// Where `word` first is in `text` as a whole word (not inside another): its byte range. Names
/// of four letters or fewer ("AP", "AFP", "dpa") are matched as written; longer ones ignoring
/// case (ASCII case, so the range is the same in `text`).
pub fn find_word(text: &str, word: &str) -> Option<(usize, usize)> {
    let w = word.trim();
    if w.is_empty() {
        return None;
    }
    let exact = w.chars().count() <= 4;
    let (hay, needle) = if exact { (text.to_string(), w.to_string()) } else { (text.to_ascii_lowercase(), w.to_ascii_lowercase()) };
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let mut from = 0;
    while let Some(at) = hay[from..].find(&needle) {
        let a = from + at;
        let e = a + needle.len();
        if boundary(hay[..a].chars().next_back()) && boundary(hay[e..].chars().next()) {
            return Some((a, e));
        }
        from = a + needle.len().max(1);
        while !hay.is_char_boundary(from) {
            from += 1;
        }
    }
    None
}

/// Whether `word` is in `text` as a whole word ([`find_word`]).
pub fn has_word(text: &str, word: &str) -> bool {
    find_word(text, word).is_some()
}

/// The sentences of a text (split at full stops, ! ? and line ends: "U.S." splits a sentence
/// too, which only ever makes a credit line stricter).
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', '!', '?', '\n']).map(str::trim).filter(|s| !s.is_empty())
}

/// Credit phrases that name who is credited before them ("Jane Doe contributed to this
/// report"); the others name them after ("adapted from …", "courtesy of …").
fn credited_before(phrase: &str) -> bool {
    phrase.starts_with("contributed") || phrase == "agencies contributed"
}

/// Credit phrases that are never an agency's own (it is no news agency or wire service).
const NEVER_OWN: &[&str] = &["wire services", "wire reports", "news agencies", "agencies contributed"];

/// Words that may stand between a credit phrase and the agency's name ("adapted from the
/// original VOA Mandarin article", "came from NIH's …"), in any case.
const LINKING: &[&str] = &[
    "a", "an", "the", "original", "of", "by", "from", "in", "for", "this", "that", "its", "our", "report", "story", "article",
    "release", "news", "came", "come", "comes", "was", "were", "is", "are", "has", "have", "been", "editor's", "note", "note:",
];

/// Joining another party into a credit ("VOA Mandarin and the Kyiv Independent").
const JOINERS: &[&str] = &[" and ", ",", ";", " with ", "&", " as well as ", " plus ", " along ", "/", "(", " via "];

/// The first credit phrase of `sentence` that credits someone other than `agency`, if any.
/// Each phrase is read with its own part of the sentence (up to the next phrase): the party it
/// credits must be the agency, named next to it (only linking words between: "the original",
/// "came from"), and no one joined to it ("and", a comma, "with" …). When in doubt: not its own.
pub fn foreign_credit(agency: &Agency, sentence: &str) -> Option<&'static str> {
    let l = sentence.to_ascii_lowercase();
    let mut hits: Vec<(usize, usize, &'static str)> = Vec::new();
    for p in CREDIT_PHRASES {
        let mut from = 0;
        while let Some(at) = l[from..].find(p) {
            hits.push((from + at, from + at + p.len(), p));
            from += at + p.len();
        }
    }
    hits.sort();
    // Overlapping phrases are one ("some information for this report came from"), credited
    // before if any of them is.
    let mut merged: Vec<(usize, usize, &'static str)> = Vec::new();
    for h in hits {
        match merged.last_mut() {
            Some(m) if h.0 < m.1 => {
                m.1 = m.1.max(h.1);
                if NEVER_OWN.contains(&h.2) || (credited_before(h.2) && !NEVER_OWN.contains(&m.2)) {
                    m.2 = h.2;
                }
            }
            _ => merged.push(h),
        }
    }
    let hits = merged;
    let joined = |t: &str| {
        let t = t.to_ascii_lowercase();
        JOINERS.iter().any(|j| t.contains(j))
    };
    for &(a, e, p) in &hits {
        if NEVER_OWN.contains(&p) {
            return Some(p);
        }
        let ok = if credited_before(p) {
            let start = hits.iter().filter(|h| h.1 <= a).map(|h| h.1).max().unwrap_or(0);
            let part = &sentence[start..a];
            agency.own.iter().any(|o| has_word(part, o)) && !joined(part)
        } else {
            let end = hits.iter().filter(|h| h.0 >= e).map(|h| h.0).min().unwrap_or(sentence.len());
            let part = &sentence[e..end];
            match agency.own.iter().filter_map(|o| find_word(part, o)).min() {
                None => false,
                Some((oa, oe)) => {
                    let linking = part[..oa].split_whitespace().all(|w| {
                        let lw = w.to_lowercase();
                        LINKING.contains(&lw.as_str()) || (w == lw && !w.chars().any(|c| c.is_ascii_digit()))
                    });
                    linking && !joined(&part[..oa]) && !joined(&part[oe..])
                }
            }
        };
        if !ok {
            return Some(p);
        }
    }
    None
}

/// Why an article's credit makes it someone else's work, if it does (conservative: when in
/// doubt, skip). `bylines` are the page's bylines (`None` when the agency has none to read):
///
/// 1. a wire service of `agency.wire` named anywhere: the title, a byline, the text;
/// 2. a credit line ([`CREDIT_PHRASES`]) that does not credit the agency alone ([`foreign_credit`]);
/// 3. an agency with a byline selector: no byline, unless the text notes it is the agency's
///    own (a sentence naming it with "original"), is not known to be the agency's own work.
pub fn credit_problem(agency: &Agency, title: &str, body: &str, bylines: Option<&[String]>) -> Option<String> {
    let names = bylines.unwrap_or_default();
    for w in &agency.wire {
        if has_word(title, w) || names.iter().any(|b| has_word(b, w)) || has_word(body, w) {
            return Some(format!("names a wire service ({w})"));
        }
    }
    let own = |s: &str| agency.own.iter().any(|o| has_word(s, o));
    for s in sentences(body) {
        if let Some(p) = foreign_credit(agency, s) {
            return Some(format!("a credit line (“{p}”) that is not {}'s", agency.title));
        }
    }
    if bylines.is_some_and(|b| b.is_empty()) && !agency.byline.is_empty() && !sentences(body).any(|s| own(s) && s.to_lowercase().contains("original")) {
        return Some(format!("no byline, nothing to say it is {}'s own", agency.title));
    }
    None
}

/// All the text of the parts of a page `selectors` match, credit and "related" blocks included
/// (which [`xmlish::html_to_markdown`] leaves out); only scripts and styles are left out, and
/// images' alt text is not text. Each text node on a line of its own.
pub fn checked_text(html: &str, selectors: &[String]) -> String {
    let doc = scraper::Html::parse_document(html);
    let mut out = String::new();
    for sel in selectors {
        let Ok(s) = scraper::Selector::parse(sel) else { continue };
        for el in doc.select(&s) {
            for node in el.descendants() {
                let Some(t) = node.value().as_text() else { continue };
                let code = node.ancestors().filter_map(|a| a.value().as_element()).any(|e| matches!(e.name(), "script" | "style" | "noscript" | "template"));
                let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !code && !t.is_empty() {
                    out.push_str(&t);
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// The bylines of an article page: the text of each element of `selectors`, without "By".
pub fn bylines(html: &str, selectors: &[String]) -> Vec<String> {
    let doc = scraper::Html::parse_document(html);
    let mut out: Vec<String> = Vec::new();
    for sel in selectors {
        let Ok(s) = scraper::Selector::parse(sel) else { continue };
        for el in doc.select(&s) {
            let t = el.text().collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
            let t = match t.strip_prefix("By") {
                Some(rest) if rest.is_empty() || rest.starts_with(' ') => rest.trim().to_string(),
                _ => t,
            };
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// An article as a document, or why not.
pub fn article_doc(
    agency: &Agency,
    title: &str,
    date: &str,
    url: &str,
    body: &str,
    fetched_from: &str,
) -> Result<NewDoc, String> {
    if !url.starts_with("https://") {
        return Err(format!("{title}: no https URL"));
    }
    let words = word_count(body);
    if words < agency.min_words {
        return Err(format!("{title}: too short ({words} words; a teaser?)"));
    }
    // A feed's test or placeholder item (NOAA's feed has carried a "Test NOAA News Item").
    if body.to_ascii_lowercase().contains("lorem ipsum") {
        return Err(format!("{title}: placeholder text, not an article"));
    }
    if let Some(mark) = super::marks_third_party(body) {
        return Err(format!(
            "{title}: marks content as someone else's (“{mark}”)"
        ));
    }
    if let Some(why) = credit_problem(agency, title, body, None) {
        return Err(format!("{title}: {why}"));
    }
    let full = news_title(&format!("{title} — {}", agency.title), date);
    let text = format!(
        "Published by {} on {}.\n\n{body}",
        agency.title,
        long_date(date)
    );
    Ok(NewDoc {
        key: news_key(agency, date, title),
        markdown: markdown_doc(&full, &text),
        title: full,
        url: url.to_string(),
        license: LICENSE,
        attribution: format!("“{title}”, {}, {}", agency.attribution, long_date(date)),
        item: agency.id.clone(),
        fetched_from: Some(fetched_from.to_string()),
        published: Some(date.to_string()),
        revision: None,
    })
}

/// The main part of an article page as Markdown: the first of `selectors` that matches with at
/// least `min_words` words.
pub fn main_text(html: &str, selectors: &[String], min_words: usize) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    for sel in selectors
        .iter()
        .chain(["main".to_string(), "article".to_string()].iter())
    {
        let Ok(s) = scraper::Selector::parse(sel) else {
            continue;
        };
        for el in doc.select(&s) {
            let md = xmlish::html_to_markdown(&el.html());
            if word_count(&md) >= min_words {
                return Some(md);
            }
        }
    }
    None
}

/// The document of an article page (`Mode::Page`): its main part, its credit checked (with
/// its bylines, when the agency has a byline selector).
pub fn page_doc(agency: &Agency, title: &str, date: &str, link: &str, html: &str) -> Result<NewDoc, String> {
    let Some(body) = main_text(html, &agency.main, agency.min_words) else {
        return Err(format!("{title}: no main text found"));
    };
    if !agency.byline.is_empty() {
        if let Some(why) = credit_problem(agency, title, &body, Some(&bylines(html, &agency.byline))) {
            return Err(format!("{title}: {why}"));
        }
    }
    if !agency.check.is_empty() {
        let rest = checked_text(html, &agency.check);
        if let Some(why) = super::marks_third_party(&rest).map(|m| format!("marks content as someone else's (“{m}”)")).or_else(|| credit_problem(agency, title, &rest, None)) {
            return Err(format!("{title}: {why} (outside its body)"));
        }
    }
    article_doc(agency, title, date, link, &body, link)
}

/// The items of `agency`'s feeds (each feed one request), newest first, wanted ones only.
pub async fn list(http: &mut Http, agency: &Agency) -> Result<Vec<FeedItem>, DownloadError> {
    let mut all: Vec<FeedItem> = Vec::new();
    for feed in &agency.feeds {
        let body = http.get_polite(feed, MAX_FEED_BYTES).await?;
        for it in parse_feed(&String::from_utf8_lossy(&body)) {
            if wanted(agency, &it) && !all.iter().any(|x| x.link == it.link) {
                all.push(it);
            }
        }
    }
    all.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(all)
}

/// The document of a feed item whose text is in the feed (`Mode::Feed`).
pub fn feed_doc(agency: &Agency, item: &FeedItem, feed_url: &str) -> Result<NewDoc, String> {
    let body = xmlish::html_to_markdown(&item.html);
    article_doc(agency, &item.title, &item.date, &item.link, &body, feed_url)
}

/// Read an article of a page or CDC agency.
pub async fn fetch(
    http: &mut Http,
    agency: &Agency,
    title: &str,
    date: &str,
    link: &str,
) -> Result<Result<NewDoc, String>, DownloadError> {
    let skip = |e: DownloadError| -> Result<Result<NewDoc, String>, DownloadError> {
        match e {
            DownloadError::Gone(m) | DownloadError::Invalid(m) => Ok(Err(m)),
            e => Err(e),
        }
    };
    match agency.mode {
        Mode::Feed => Ok(Err("its text is in the feed".into())),
        Mode::Page => {
            let html = match http.get_polite(link, MAX_PAGE_BYTES).await {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) => return skip(e),
            };
            Ok(page_doc(agency, title, date, link, &html))
        }
        Mode::Cdc => {
            let Some(id) = cdc_media_id(link) else {
                return Ok(Err(format!("{title}: no CDC media id")));
            };
            let api = format!("{CDC_API}/{id}/syndicate.json");
            let v: serde_json::Value = match http.get_polite(&api, MAX_PAGE_BYTES).await {
                Ok(b) => match serde_json::from_slice(&b) {
                    Ok(v) => v,
                    Err(e) => {
                        return Err(DownloadError::Transient(format!("{api}: not JSON ({e})")))
                    }
                },
                Err(e) => return skip(e),
            };
            let r = v.get("results").cloned().unwrap_or_default();
            let source = r
                .get("sourceUrl")
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .replace("http://", "https://");
            if !https_host(&source).is_some_and(|h| agency.hosts.contains(&h)) {
                return Ok(Err(format!(
                    "{title}: not a page of {} ({source})",
                    agency.hosts.join(", ")
                )));
            }
            let html = r
                .get("content")
                .and_then(|s| s.as_str())
                .unwrap_or_default();
            let mut body = xmlish::html_to_markdown(html);
            // The syndicated copy repeats the title first.
            if let Some(rest) = body.strip_prefix(title) {
                body = rest.trim_start().to_string();
            }
            Ok(article_doc(agency, title, date, &source, &body, &api))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn rss(items: &[(&str, &str, &str, &str)]) -> String {
        let mut s = String::from("<?xml version=\"1.0\"?><rss version=\"2.0\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\"><channel><title>Feed</title><link>https://x.test/</link>");
        for (title, link, date, html) in items {
            s.push_str(&format!(
                "<item><title><!-- THEME DEBUG -->{title}</title><link>{link}</link><pubDate>{date}</pubDate><description>teaser</description><content:encoded><![CDATA[{html}]]></content:encoded></item>"
            ));
        }
        s.push_str("</channel></rss>");
        s
    }

    #[test]
    fn feeds_links_and_dates() {
        assert_eq!(
            feed_date("Sun, 06 Dec 2026 05:05:00 +0000").as_deref(),
            Some("2026-12-06")
        );
        assert_eq!(
            feed_date("Thu, 12 Nov 2026 10:57:52 EST").as_deref(),
            Some("2026-11-12")
        );
        assert_eq!(
            feed_date("2026-11-17T16:10:00Z").as_deref(),
            Some("2026-11-17")
        );
        assert_eq!(feed_date("soon"), None);
        let usgs = "https://www.usgs.gov/__%3C%21--%20THEME%20DEBUG%20--%3E_%3C%21--%20BEGIN%20OUTPUT%20--%3E_/news/national-news-release/usgs-projects-2030?utm_source=comms&amp;amp%3Butm_medium=rss&amp;amp%3Butm_campaign=news_%3C%21--%20END%20OUTPUT%20--%3E__";
        assert_eq!(
            repair_link(usgs),
            "https://www.usgs.gov/news/national-news-release/usgs-projects-2030"
        );
        assert_eq!(
            repair_link("https://www.nasa.gov/news-release/a/"),
            "https://www.nasa.gov/news-release/a/"
        );
        assert_eq!(
            cdc_media_id(
                "https://tools.cdc.gov/api/embed/downloader/download.asp?m=132608&amp;c=766843"
            )
            .as_deref(),
            Some("766843")
        );
        let items = parse_feed(&rss(&[(
            "Moon",
            "https://www.nasa.gov/news-release/moon/",
            "Sun, 06 Dec 2026 05:05:00 +0000",
            "<p>Full text</p>",
        )]));
        assert_eq!(items[0].title, "Moon");
        assert_eq!(items[0].date, "2026-12-06");
        assert_eq!(items[0].html, "<p>Full text</p>");
        let a = &builtin_agencies()[0];
        assert_eq!(a.id, "nasa");
        assert!(wanted(a, &items[0]));
        assert!(!wanted(
            a,
            &FeedItem {
                link: "https://science.nasa.gov/image-article/apod-x/".into(),
                ..items[0].clone()
            }
        ));
        assert!(!wanted(
            a,
            &FeedItem {
                link: "https://www.nasa.gov/image-article/x/".into(),
                ..items[0].clone()
            }
        ));
        let long = format!(
            "<p>{}</p>",
            "NASA astronauts tested the lander today. ".repeat(30)
        );
        let d = feed_doc(
            a,
            &FeedItem {
                html: long.clone(),
                ..items[0].clone()
            },
            "https://www.nasa.gov/news-release/feed/",
        )
        .unwrap();
        assert_eq!(d.title, "Moon — NASA (6 December 2026)");
        assert_eq!(d.key, "govnews/nasa/2026-12-06-Moon.md");
        assert_eq!(d.license, LICENSE);
        assert!(d.markdown.contains("Published by NASA on 6 December 2026."));
        assert!(feed_doc(a, &items[0], "f")
            .unwrap_err()
            .contains("too short"));
        let marked = format!("{long}<p>Photo text © 2026 Wire Service. All rights reserved.</p>");
        assert!(feed_doc(
            a,
            &FeedItem {
                html: marked,
                ..items[0].clone()
            },
            "f"
        )
        .unwrap_err()
        .contains("someone else"));
        let lorem = format!("<p>{}</p>", "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(30));
        assert!(feed_doc(a, &FeedItem { html: lorem, ..items[0].clone() }, "f")
            .unwrap_err()
            .contains("placeholder"));
        let cdc = builtin_agencies().into_iter().find(|a| a.id == "cdc").unwrap();
        assert!(cdc.attribution.contains("no endorsement") && cdc.attribution.contains("free of charge"));
        let page = format!("<html><body><nav>Menu Menu</nav><main><div class=\"field-text-with-media\">{long}</div></main><footer>Footer</footer></body></html>");
        let md = main_text(&page, &[".field-text-with-media".into()], 100).unwrap();
        assert!(
            md.starts_with("NASA astronauts") && !md.contains("Menu") && !md.contains("Footer")
        );
    }

    const VOA_FEED: &str = include_str!("../../../tests/fixtures/govnews/voa-top.xml");
    const VOA_PAGE: &str = include_str!("../../../tests/fixtures/govnews/voa-article.html");
    const VOA_NO_BYLINE: &str = include_str!("../../../tests/fixtures/govnews/voa-no-byline.html");
    const NSF_FEED: &str = include_str!("../../../tests/fixtures/govnews/nsf-news.xml");
    const NSF_PAGE: &str = include_str!("../../../tests/fixtures/govnews/nsf-article.html");
    const NCI_NEWS: &str = include_str!("../../../tests/fixtures/govnews/nci-news.xml");
    const NCI_BLOG: &str = include_str!("../../../tests/fixtures/govnews/nci-currents.xml");
    const NCI_PAGE: &str = include_str!("../../../tests/fixtures/govnews/nci-release.html");

    fn agency(id: &str) -> Agency {
        builtin_agencies().into_iter().find(|a| a.id == id).unwrap()
    }

    /// The VOA page with its last paragraph followed by `extra` (HTML).
    fn voa_with(extra: &str) -> String {
        let at = VOA_PAGE.rfind("</p>").unwrap() + 4;
        format!("{}{extra}{}", &VOA_PAGE[..at], &VOA_PAGE[at..])
    }

    const VOA_URL: &str = "https://www.voanews.com/a/serbia-extradites-russian-accused-in-50m-us-fraud-scheme/8232602.html";

    #[test]
    fn voa_and_nsf_are_listed_with_their_licences() {
        let voa = agency("voa");
        assert_eq!((voa.mode, voa.feeds.as_slice()), (Mode::Page, &["https://www.voanews.com/api/".to_string()][..]));
        assert!(voa.own.contains(&"VOA".to_string()) && voa.wire.iter().any(|w| w == "AP") && voa.wire.iter().any(|w| w == "Reuters"));
        assert!(!voa.byline.is_empty());
        let nsf = agency("nsf");
        assert!(nsf.attribution.starts_with("Courtesy: U.S. National Science Foundation"));
        assert_eq!(agency("nasa").own, vec!["NASA".to_string()], "own defaults to the title");
        assert!(builtin_agencies().iter().all(|a| !a.feeds.iter().any(|f| f.contains("www.nih.gov"))), "www.nih.gov blocks this crawler");
        assert!(LIST.contains("voanews.com/p/5338.html") && LIST.contains("nsf.gov/policies/digital"));
    }

    #[test]
    fn voa_feed_and_page_parse() {
        let voa = agency("voa");
        let items: Vec<FeedItem> = parse_feed(VOA_FEED).into_iter().filter(|i| wanted(&voa, i)).collect();
        assert_eq!(items.len(), 5, "{items:?}");
        assert_eq!(items[0].date, "2026-12-11");
        assert!(items[0].title.starts_with("France’s UN ambassador tells VOA"));
        // The same story twice (an article, then its video page): one key, the article first.
        assert_eq!(news_key(&voa, &items[0].date, &items[0].title), news_key(&voa, &items[1].date, &items[1].title));
        assert!(items[0].link.ends_with("/8233955.html"));
        assert_eq!(items.iter().find(|i| i.title.starts_with("Rubio")).unwrap().title, "Rubio tells VOA U.S. has ‘no quarrel’ with Iranian people, criticizes Tehran’s policies");
        assert_eq!(bylines(VOA_PAGE, &voa.byline), vec!["VOA Russian".to_string()]);
        assert!(bylines(VOA_NO_BYLINE, &voa.byline).is_empty());
        let d = page_doc(&voa, "Serbia Extradites Russian Accused in $50M US Fraud Scheme", "2026-12-08", VOA_URL, VOA_PAGE).unwrap();
        assert!(d.key.starts_with("govnews/voa/2026-12-08-Serbia_Extradites_Russian_Accused_in_50M_US_Fraud_Scheme"), "{}", d.key);
        assert!(d.markdown.contains("Published by VOA on 8 December 2026."));
        assert!(d.markdown.contains("Viacheslav Slabenko") && !d.markdown.contains("Menu") && !d.markdown.contains("Footer"));
        assert!(d.attribution.contains("Voice of America") && d.license == LICENSE);
        // No byline, but the editor's note says it is VOA's own (translated from VOA Persian).
        assert!(page_doc(&voa, "Mai Sato", "2026-12-10", VOA_URL, VOA_NO_BYLINE).is_ok());
    }

    #[test]
    fn voa_wire_and_credit_filter() {
        let voa = agency("voa");
        let why = |html: &str| match page_doc(&voa, "Serbia Extradites Russian", "2026-12-08", VOA_URL, html) {
            Ok(d) => panic!("kept: {}", &d.markdown[d.markdown.len().saturating_sub(300)..]),
            Err(e) => e,
        };
        // A wire service's byline.
        let ap = VOA_PAGE.replace(">VOA Russian<", ">Associated Press<");
        assert!(why(&ap).contains("wire service (Associated Press)"));
        let reuters = VOA_PAGE.replace(">VOA Russian<", ">Reuters<");
        assert!(why(&reuters).contains("(Reuters)"));
        // A credit line naming a wire service, a dateline, a photo credit, a citation.
        for (extra, wire) in [
            ("<p>Some information for this report came from Reuters and AFP.</p>", "Reuters"),
            ("<p>(AP) — Officials said more on Tuesday.</p>", "AP"),
            ("<p>Officials said so on Tuesday. (AP Photo/Jane Doe)</p>", "AP"),
            ("<p>According to documents reviewed by Reuters, the plant was rebuilt.</p>", "Reuters"),
            ("<p>The Associated Press contributed to this report.</p>", "Associated Press"),
            ("<p>Agence France-Presse said the talks would go on.</p>", "Agence France-Presse"),
            ("<p>Xinhua reported the visit.</p>", "Xinhua"),
            ("<p>Photo: Getty Images.</p>", "Getty"),
        ] {
            assert!(why(&voa_with(extra)).contains(&format!("({wire})")), "{extra}");
        }
        // A credit line that is not VOA's: someone else contributed, the text is adapted.
        assert!(why(&voa_with("<p>Jane Doe contributed to this report from Qamishlo.</p>")).contains("contributed to this report"));
        assert!(why(&voa_with("<p>This story was adapted from an article by the Kyiv Independent.</p>")).contains("adapted from"));
        assert!(why(&voa_with("<p>Additional reporting by John Roe.</p>")).contains("additional reporting"));
        assert!(why(&voa_with("<p>This story originally appeared in The Diplomat.</p>")).contains("originally appeared"));
        // Copyright notices (the shared check).
        assert!(why(&voa_with("<p>© 2026 Some Paper. All rights reserved.</p>")).contains("someone else"));
        // VOA's own credit lines are fine.
        assert!(page_doc(&voa, "S", "2026-12-08", VOA_URL, &voa_with("<p>VOA's Jane Doe contributed to this report.</p>")).is_ok());
        assert!(page_doc(&voa, "S", "2026-12-08", VOA_URL, &voa_with("<p>Some information for this report came from VOA Mandarin.</p>")).is_ok());
        // A credit line naming VOA and someone else, or someone else next to VOA, is not VOA's
        // (seen on VOA: "translated from the original VOA Persian article", whose wording a
        // third party's credit can share).
        for extra in [
            "<p>Some information for this report came from VOA Mandarin and Meduza.</p>",
            "<p>Editor's note: this story was adapted from the original VOA Russian article, with additional reporting by Meduza.</p>",
            "<p>Editor's note: this story was adapted from the original VOA Russian article with reporting by Meduza.</p>",
            "<p>This story was adapted from a Meduza report for VOA.</p>",
            "<p>This story was translated from a Meduza article.</p>",
            "<p>Editor's note: this story was translated from the original Mandarin article.</p>",
            "<p>VOA's Jane Doe and Kyiv Independent reporters contributed to this report.</p>",
            "<p>Material from VOA and wire services was used.</p>",
        ] {
            assert!(page_doc(&voa, "S", "2026-12-08", VOA_URL, &voa_with(extra)).is_err(), "{extra}");
        }
        for extra in [
            "<p>Editor's note: this story was translated from the original VOA Persian article.</p>",
            "<p>Editor's Note: This story was adapted from the original VOA Mandarin article.</p>",
            "<p>VOA Korean's Jane Doe contributed to this report from Seoul.</p>",
        ] {
            assert!(page_doc(&voa, "S", "2026-12-08", VOA_URL, &voa_with(extra)).is_ok(), "{extra}");
        }
        assert_eq!(foreign_credit(&voa, "Some information for this report came from VOA Mandarin"), None);
        assert_eq!(foreign_credit(&voa, "Some information for this report came from VOA Mandarin and Meduza"), Some("some information"));
        // No byline and no note that it is VOA's own: not known to be VOA's.
        let a = VOA_PAGE.find("<p><em>Editor").unwrap();
        let e = a + VOA_PAGE[a..].find("</p>").unwrap() + 4;
        let anon = format!("{}{}", &VOA_PAGE[..a], &VOA_PAGE[e..]).replace("VOA Russian</a>", "</a>");
        assert!(why(&anon).contains("no byline"), "{}", why(&anon));
        // A wire service in the title.
        assert!(page_doc(&voa, "AP: talks resume", "2026-12-08", VOA_URL, VOA_PAGE).unwrap_err().contains("(AP)"));
        // Whole words only: "AAPI", "Apple", "laptop", "TASSEL" do not name a wire service.
        assert!(!has_word("AAPI lawmakers met. Apple laptops. TASSEL. rapport", "AP"));
        assert!(!has_word("TASSEL", "TASS") && has_word("said TASS.", "TASS"));
        assert!(!has_word("ap", "AP") && has_word("(AP)", "AP"));
        assert!(has_word("the associated press said", "Associated Press"));
    }

    #[test]
    fn nsf_feed_page_and_republished_articles() {
        let nsf = agency("nsf");
        let items: Vec<FeedItem> = parse_feed(NSF_FEED).into_iter().filter(|i| wanted(&nsf, i)).collect();
        assert_eq!(items.len(), 3, "the podcast is left out: {items:?}");
        assert!(items.iter().all(|i| !i.link.contains("podcast")));
        assert_eq!(items[0].date, "2026-12-11");
        let url = "https://www.nsf.gov/news/nsf-awards-funding-expand-student-educator-participation";
        let d = page_doc(&nsf, &items[1].title, &items[1].date, url, NSF_PAGE).unwrap();
        assert!(d.markdown.contains("Published by NSF on 10 December 2026.") && d.markdown.contains("supplemental funding"));
        assert!(!d.markdown.contains("Organizations") && !d.markdown.contains("Footer"));
        assert_eq!(d.url, url);
        assert!(d.attribution.contains("Courtesy: U.S. National Science Foundation"));
        // Republished from someone else: skipped. NSF's own credit lines: kept.
        let with = |extra: &str| NSF_PAGE.replacen("</div>", &format!("{extra}</div>"), 1);
        assert!(page_doc(&nsf, "Dwarf planet", "2026-10-27", url, &with("<p>This article was originally published by Rubin Observatory. It has been edited for length and style.</p>")).unwrap_err().contains("originally published"));
        assert!(page_doc(&nsf, "Lasers", "2026-10-27", url, &with("<p>Image courtesy of the University of Somewhere.</p>")).unwrap_err().contains("courtesy of"));
        assert!(page_doc(&nsf, "Lasers", "2026-10-27", url, &with("<p>This story was adapted from an NSF news release.</p>")).is_ok());
        // The note below the body, as NSF puts it (in its related links, not the body).
        let below = NSF_PAGE.replace("<div class=\"field--name-field-news-organizations\">", "<div class=\"field-news-related-links\"><h2 class=\"headline--left\">This article was originally published by Rubin Observatory. It has been edited for length and style.</h2><ul><li><a href=\"https://rubinobservatory.org/news/x\">Read the full story</a></li></ul></div><div class=\"field--name-field-news-organizations\">");
        assert_ne!(below, NSF_PAGE);
        let why = page_doc(&nsf, "Dwarf planet", "2026-10-27", url, &below).unwrap_err();
        assert!(why.contains("originally published") && why.contains("outside its body"), "{why}");
        let rights = NSF_PAGE.replace("<footer>Footer</footer>", "<footer>Footer</footer>").replace("<div class=\"field--name-field-news-organizations\">", "<p>Text © 2026 A Journal</p><div class=\"field--name-field-news-organizations\">");
        assert!(page_doc(&nsf, "Lasers", "2026-10-27", url, &rights).unwrap_err().contains("outside its body"));
        // NSF has no byline selector: no byline is no reason to skip.
        assert!(nsf.byline.is_empty());
    }

    #[test]
    fn nih_news_from_nci_with_its_credit_rules() {
        let nci = agency("nci");
        assert_eq!(nci.mode, Mode::Page);
        assert_eq!(nci.feeds.len(), 2);
        assert!(nci.own.contains(&"National Cancer Institute".to_string()) && nci.own.contains(&"NIH".to_string()));
        assert!(nci.attribution.starts_with("Originally published by the National Cancer Institute"));
        assert!(LIST.contains("cancer.gov/policies/copyright-reuse"));
        // The feeds: news releases and the Cancer Currents blog, items only (not the channel).
        let news: Vec<FeedItem> = parse_feed(NCI_NEWS).into_iter().filter(|i| wanted(&nci, i)).collect();
        assert_eq!(news.len(), 3, "{news:?}");
        assert_eq!(news[0].date, "2026-05-06");
        assert_eq!(news[0].title, "NIH-funded study suggests that testosterone suppresses brain tumor growth in males");
        assert!(news[0].link.starts_with("https://www.cancer.gov/news-events/press-releases/2026/"));
        let blog: Vec<FeedItem> = parse_feed(NCI_BLOG).into_iter().filter(|i| wanted(&nci, i)).collect();
        assert_eq!(blog.len(), 3, "{blog:?}");
        assert!(blog.iter().all(|i| i.link.contains("/cancer-currents-blog/2026/")), "{blog:?}");
        assert_eq!(blog[0].date, "2026-10-08");
        // The release: its body, without the image (or its credit), the contact or the footer.
        let url = news[0].link.as_str();
        let d = page_doc(&nci, &news[0].title, "2026-05-06", url, NCI_PAGE).unwrap();
        assert!(d.markdown.contains("Published by NCI on 6 May 2026."));
        assert!(d.markdown.contains("supplemental testosterone was significantly associated with improved survival"));
        assert!(!d.markdown.contains("Michelle Monje") && !d.markdown.contains("NIH Press Office") && !d.markdown.contains("Menu") && !d.markdown.contains("Footer"));
        assert!(!d.markdown.contains("Reuse of NCI Information"));
        assert!(d.attribution.contains("National Institutes of Health") && d.license == LICENSE);
        // Its footer says it "was originally published by the National Cancer Institute": NCI's own.
        assert!(checked_text(NCI_PAGE, &nci.check).contains("originally published by the National Cancer Institute"));
        // A release adapted from someone else's, in its body or in its footer: skipped.
        let body_end = NCI_PAGE.find("</p></div>").unwrap() + 4;
        let adapted = format!("{}<p>This release was adapted from a Cleveland Clinic news release.</p>{}", &NCI_PAGE[..body_end], &NCI_PAGE[body_end..]);
        assert!(page_doc(&nci, "Testosterone", "2026-05-06", url, &adapted).unwrap_err().contains("adapted from"));
        let footer = NCI_PAGE.replace("<div class=\"cgdp-public-use\">", "<div class=\"cgdp-public-use\"><p>This story first appeared in the Cleveland Clinic Newsroom.</p>");
        assert_ne!(footer, NCI_PAGE);
        let why = page_doc(&nci, "Testosterone", "2026-05-06", url, &footer).unwrap_err();
        assert!(why.contains("first appeared") && why.contains("outside its body"), "{why}");
        let rights = NCI_PAGE.replace("<div class=\"cgdp-public-use\">", "<div class=\"cgdp-public-use\"><p>Text © 2026 Cleveland Clinic. Used with permission.</p>");
        assert!(page_doc(&nci, "Testosterone", "2026-05-06", url, &rights).unwrap_err().contains("outside its body"));
        // A credit line naming NCI or NIH is its own.
        let own = format!("{}<p>Some information in this report came from NIH's National Cancer Institute.</p>{}", &NCI_PAGE[..body_end], &NCI_PAGE[body_end..]);
        assert!(page_doc(&nci, "Testosterone", "2026-05-06", url, &own).is_ok());
        // NCI has no byline selector and no wire list: wire names are only a credit line's.
        assert!(nci.byline.is_empty() && nci.wire.is_empty());
    }
}

