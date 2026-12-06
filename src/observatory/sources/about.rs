//! About SAGE (`--source self`): the pages of SAGE's own site, written by its makers and
//! MIT-licensed like the code, so SAGE can answer questions about itself. Five pages, fetched
//! at start and every few hours; a page whose text changed is learned again (the store replaces
//! a source by its id), so the old version never lingers.

use std::time::Duration;

use super::{markdown_doc, word_count, DownloadError, Http, NewDoc};

/// The site, as people open it (every page's original).
pub const SITE: &str = "https://whatssage.ai";
pub const LICENSE: &str = "MIT";
/// The project's licence file (the site's pages are part of the project).
pub const LICENSE_URL: &str = "https://github.com/Caryyon/sage/blob/main/LICENSE";
pub const ATTRIBUTION: &str = "SAGE project, whatssage.ai";
/// A page is read only up to this size.
pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
/// Fewer words than this: not the page (an error page, a placeholder).
pub const MIN_PAGE_WORDS: usize = 40;
/// How often the pages are fetched again (`--source-interval self=…` changes it).
pub const RECHECK: Duration = Duration::from_secs(3 * 3600);
/// Pages learned at most.
pub const CAP: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    /// Below the site, e.g. `/memory/`.
    pub path: &'static str,
    /// Its file below `public/self/`, without `.md`.
    pub slug: &'static str,
    /// As the page's sources show it ("About SAGE: How SAGE remembers").
    pub title: &'static str,
}

pub const PAGES: &[Page] = &[
    Page { path: "/", slug: "home", title: "What SAGE is" },
    Page { path: "/memory/", slug: "memory", title: "How SAGE remembers" },
    Page { path: "/docs/", slug: "docs", title: "Getting started with SAGE" },
    Page { path: "/research/", slug: "research", title: "How SAGE earns its claims" },
    Page { path: "/whitepaper/", slug: "whitepaper", title: "The SAGE whitepaper" },
];

/// Its document key (`self/memory.md`).
pub fn key(p: &Page) -> String {
    format!("self/{}.md", p.slug)
}

/// A page's HTML as Markdown: headings kept; navigation, header, footer, scripts, SVG drawings
/// code blocks (`<pre>`) and pictures (their alt text) dropped; the text of `<details>` kept.
pub fn page_markdown(page: &Page, html: &str) -> Result<String, String> {
    static PRE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)<pre\b.*?</pre\s*>").expect("valid"));
    // Pictures' descriptions describe a picture, not SAGE.
    static IMG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)<img\b[^>]*>").expect("valid"));
    let html = PRE.replace_all(html, "");
    let html = IMG.replace_all(&html, "");
    let (_, body) = crate::ingest::html_to_markdown(&html);
    if word_count(&body) < MIN_PAGE_WORDS {
        return Err(format!("{}: only {} words", page.path, word_count(&body)));
    }
    Ok(markdown_doc(page.title, &body))
}

/// The document of `page`, from its HTML fetched from `from`.
pub fn page_doc(page: &Page, html: &[u8], from: &str) -> Result<NewDoc, String> {
    let text = String::from_utf8_lossy(html);
    if !text.trim_start().starts_with('<') || !text.to_ascii_lowercase().contains("<body") {
        return Err(format!("{}: not an HTML page", page.path));
    }
    Ok(NewDoc {
        key: key(page),
        markdown: page_markdown(page, &text)?,
        title: page.title.to_string(),
        url: format!("{SITE}{}", page.path),
        license: LICENSE,
        attribution: ATTRIBUTION.to_string(),
        item: page.path.to_string(),
        fetched_from: Some(from.to_string()),
        published: None,
        revision: None,
    })
}

/// Fetch `page` from `base` (the site, or a stand-in in tests). `Ok(Err(why))`: the page can't
/// be used this time (its last version stays).
pub async fn fetch_page(http: &mut Http, base: &str, page: &Page) -> Result<Result<NewDoc, String>, DownloadError> {
    let url = format!("{}{}", base.trim_end_matches('/'), page.path);
    match http.get(&url, MAX_PAGE_BYTES).await {
        Ok(body) => Ok(page_doc(page, &body, &url)),
        Err(DownloadError::Transient(e)) => Err(DownloadError::Transient(e)),
        Err(e) => Ok(Err(e.to_string())),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn html(title: &str, words: usize) -> String {
        let body = (0..words).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
        format!(
            "<!doctype html><html><head><title>{title} - SAGE</title><style>p{{color:red}}</style></head><body>\
             <nav><a href=\"/\">Home</a> <a href=\"/memory/\">Memory</a></nav>\
             <main><h1>{title}</h1><p>SAGE is a learning memory. {body}</p>\
             <h2>Storage</h2><p>It keeps everything in one file, knowledge.bin.</p>\
             <svg><text>axis label</text></svg><img src=\"cube.png\" alt=\"A screenshot of glowing points\">\
             <pre><code>sage learn ~/notes</code></pre>\
             <details><summary>Why not a database?</summary><p>One file is simpler to check.</p></details>\
             </main><footer>Made by the SAGE project</footer><script>var x = 1;</script></body></html>"
        )
    }

    #[test]
    fn pages_become_markdown_with_headings_and_without_chrome() {
        let p = &PAGES[1];
        let doc = page_doc(p, html("How SAGE remembers", 60).as_bytes(), "https://whatssage.ai/memory/").unwrap();
        let md = &doc.markdown;
        assert!(md.starts_with("# How SAGE remembers\n"), "{md}");
        assert!(md.contains("## Storage") && md.contains("knowledge.bin"), "{md}");
        assert!(md.contains("Why not a database?") && md.contains("One file is simpler"), "details kept: {md}");
        for gone in ["Home", "axis label", "screenshot", "sage learn", "Made by", "var x", "color:red"] {
            assert!(!md.contains(gone), "{gone} in {md}");
        }
        assert_eq!((doc.key.as_str(), doc.url.as_str(), doc.license), ("self/memory.md", "https://whatssage.ai/memory/", "MIT"));
        assert_eq!(doc.attribution, ATTRIBUTION);
    }

    #[test]
    fn short_or_non_html_pages_are_refused() {
        assert!(page_doc(&PAGES[0], html("SAGE", 2).as_bytes(), "x").is_err());
        assert!(page_doc(&PAGES[0], b"{\"error\": 1}", "x").is_err());
    }
}
