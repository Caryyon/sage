//! US federal science and health news (the News shelf, with Wikinews): the agencies of
//! `data/observatory/sources/govnews.txt` (NASA, NOAA, USGS, CDC), read from their official
//! feeds. Works of the US federal government are in the public domain (17 U.S.C. 105); an
//! article that marks any of its text as someone else's is skipped ([`super::marks_third_party`]),
//! and images are never read. The shelf is a rolling window: the newest articles of each agency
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
            match main_text(&html, &agency.main, agency.min_words) {
                Some(body) => Ok(article_doc(agency, title, date, link, &body, link)),
                None => Ok(Err(format!("{title}: no main text found"))),
            }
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
}
