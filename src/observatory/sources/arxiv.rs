//! arXiv abstracts (the Research shelf): each weekday's new submissions in a few categories,
//! read from arXiv's RSS feeds (rss.arxiv.org; export.arxiv.org, the API's host, disallows
//! crawlers in its robots.txt). Only descriptive metadata is read: title, authors, abstract,
//! categories, date, link. arXiv offers it under CC0 1.0
//! (<https://info.arxiv.org/help/api/tou.html>); papers themselves are never fetched. At most one
//! request every three seconds ([`super::host_gap`]). The shelf is a rolling window per category.

use super::wiki::long_date;
use super::xmlish;
use super::{markdown_doc, word_count, DownloadError, Http, NewDoc};

pub const RSS: &str = "https://rss.arxiv.org";
pub const LICENSE: &str = "CC0 1.0";
pub const MAX_FEED_BYTES: usize = 16 * 1024 * 1024;
pub const MIN_ABSTRACT_WORDS: usize = 30;

/// The categories read, with their names.
pub const CATEGORIES: &[(&str, &str)] = &[
    ("cs.AI", "Artificial Intelligence"),
    ("cs.CL", "Computation and Language"),
    ("cs.LG", "Machine Learning"),
    ("physics", "Physics"),
    ("astro-ph", "Astrophysics"),
    ("q-bio", "Quantitative Biology"),
    ("math", "Mathematics"),
];

/// One new paper's metadata.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paper {
    /// `2412.01234` (no version).
    pub id: String,
    pub title: String,
    pub authors: String,
    pub abstract_text: String,
    /// The first is the primary category.
    pub categories: Vec<String>,
    /// YYYY-MM-DD (announced).
    pub date: String,
}

pub fn feed_url(base: &str, category: &str) -> String {
    format!("{}/rss/{category}", base.trim_end_matches('/'))
}

/// The new submissions (not cross-lists, not replacements) of an arXiv RSS feed.
pub fn parse_feed(xml: &str) -> Vec<Paper> {
    let root = xmlish::parse(xml);
    let mut out = Vec::new();
    for it in root.find_all("item") {
        let desc = it.child_text("description");
        let announce = it.child_text("arxiv:announce_type");
        let announce = if announce.is_empty() {
            desc.split("Announce Type:")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .unwrap_or("")
                .to_string()
        } else {
            announce
        };
        if announce != "new" {
            continue;
        }
        let link = it.child_text("link");
        let raw_id = link.rsplit("/abs/").next().unwrap_or("").trim();
        // Without its version (`v2`).
        let id = match raw_id.rsplit_once('v') {
            Some((base, ver)) if !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit()) => {
                base.to_string()
            }
            _ => raw_id.to_string(),
        };
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '/')
            || !link.contains("/abs/")
        {
            continue;
        }
        let abstract_text = desc
            .split_once("Abstract:")
            .map(|(_, a)| a)
            .unwrap_or(&desc)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        out.push(Paper {
            id,
            title: it
                .child_text("title")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            authors: it
                .child_text("dc:creator")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            abstract_text,
            categories: it
                .find_all("category")
                .iter()
                .map(|c| c.text().trim().to_string())
                .filter(|c| !c.is_empty())
                .collect(),
            date: super::govnews::feed_date(&it.child_text("pubDate")).unwrap_or_default(),
        });
    }
    out
}

pub fn category_name(c: &str) -> &str {
    CATEGORIES
        .iter()
        .find(|(k, _)| *k == c)
        .map(|(_, n)| *n)
        .unwrap_or(c)
}

/// `arxiv/<category>/<date>-<id>.md`: newest last when sorted.
pub fn paper_key(category: &str, p: &Paper) -> String {
    format!(
        "arxiv/{}/{}-{}.md",
        category.replace('.', "-"),
        p.date,
        p.id.replace(['.', '/'], "-")
    )
}

/// A paper's abstract as a document (listed under `category`), or why not.
pub fn paper_doc(category: &str, p: &Paper, fetched_from: &str) -> Result<NewDoc, String> {
    let words = word_count(&p.abstract_text);
    if words < MIN_ABSTRACT_WORDS {
        return Err(format!(
            "arXiv:{}: abstract too short ({words} words)",
            p.id
        ));
    }
    if p.title.is_empty() || p.date.is_empty() {
        return Err(format!("arXiv:{}: no title or date", p.id));
    }
    let url = format!("https://arxiv.org/abs/{}", p.id);
    let primary = p.categories.first().map(String::as_str).unwrap_or(category);
    let also: Vec<&str> = p.categories.iter().skip(1).map(String::as_str).collect();
    let mut body = format!(
        "Authors: {}\n\nCategory: {primary} ({})",
        p.authors,
        category_name(primary)
    );
    if !also.is_empty() {
        body.push_str(&format!("; also {}", also.join(", ")));
    }
    body.push_str(&format!(
        "\n\nAnnounced on arXiv on {} as arXiv:{} ({url}).\n\n## Abstract\n\n{}",
        long_date(&p.date),
        p.id,
        p.abstract_text
    ));
    let title = format!("{} (arXiv:{}, {})", p.title, p.id, long_date(&p.date));
    Ok(NewDoc {
        key: paper_key(category, p),
        markdown: markdown_doc(&title, &body),
        title,
        url,
        license: LICENSE,
        attribution: format!(
            "{}, “{}”, arXiv:{} (metadata from arXiv, CC0 1.0)",
            if p.authors.is_empty() {
                "Unknown authors"
            } else {
                &p.authors
            },
            p.title,
            p.id
        ),
        item: category.to_string(),
        fetched_from: Some(fetched_from.to_string()),
        published: Some(p.date.clone()),
        revision: None,
    })
}

/// The newest papers of `category` (one request).
pub async fn list(
    http: &mut Http,
    base: &str,
    category: &str,
) -> Result<Vec<Paper>, DownloadError> {
    let url = feed_url(base, category);
    let body = http.get_polite(&url, MAX_FEED_BYTES).await?;
    Ok(parse_feed(&String::from_utf8_lossy(&body)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn feed(items: &[(&str, &str, &str)]) -> String {
        let mut s = String::from(
            r#"<?xml version='1.0' encoding='UTF-8'?><rss xmlns:arxiv="http://arxiv.org/schemas/atom" xmlns:dc="http://purl.org/dc/elements/1.1/" version="2.0"><channel><title>cs.AI updates on arXiv.org</title>"#,
        );
        for (id, kind, date) in items {
            s.push_str(&format!(
                "<item><title>Learning to {id}</title><link>https://arxiv.org/abs/{id}</link><description>arXiv:{id}v1 Announce Type: {kind} \nAbstract: {}</description><guid isPermaLink=\"false\">oai:arXiv.org:{id}v1</guid><category>cs.AI</category><category>cs.LG</category><pubDate>{date}</pubDate><arxiv:announce_type>{kind}</arxiv:announce_type><dc:rights>http://arxiv.org/licenses/nonexclusive-distrib/1.0/</dc:rights><dc:creator>Ada Lovelace, Alan Turing</dc:creator></item>",
                "We study how machines learn from memories and show that the method works well on many tasks. ".repeat(4)
            ));
        }
        s.push_str("</channel></rss>");
        s
    }

    #[test]
    fn new_submissions_only_as_abstract_documents() {
        let papers = parse_feed(&feed(&[
            ("2612.00001", "new", "Mon, 07 Dec 2026 00:00:00 -0500"),
            ("2612.00002", "cross", "Mon, 07 Dec 2026 00:00:00 -0500"),
            ("2611.09999", "replace", "Mon, 07 Dec 2026 00:00:00 -0500"),
        ]));
        assert_eq!(papers.len(), 1);
        let p = &papers[0];
        assert_eq!(
            (p.id.as_str(), p.date.as_str(), p.authors.as_str()),
            ("2612.00001", "2026-12-07", "Ada Lovelace, Alan Turing")
        );
        assert!(p.abstract_text.starts_with("We study how machines learn"));
        let d = paper_doc("cs.AI", p, "https://rss.arxiv.org/rss/cs.AI").unwrap();
        assert_eq!(d.key, "arxiv/cs-AI/2026-12-07-2612-00001.md");
        assert_eq!(d.url, "https://arxiv.org/abs/2612.00001");
        assert_eq!(
            d.title,
            "Learning to 2612.00001 (arXiv:2612.00001, 7 December 2026)"
        );
        assert_eq!(d.license, "CC0 1.0");
        assert!(
            d.markdown.contains("Authors: Ada Lovelace, Alan Turing")
                && d.markdown
                    .contains("Category: cs.AI (Artificial Intelligence); also cs.LG")
        );
        assert!(paper_doc(
            "cs.AI",
            &Paper {
                abstract_text: "Too short.".into(),
                ..p.clone()
            },
            "x"
        )
        .is_err());
    }
}
