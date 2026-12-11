//! Historic public-domain documents (the Documents shelf): the curated list of
//! `data/observatory/sources/wikisource.txt` (founding documents, US Supreme Court opinions,
//! speeches), read from English Wikisource with the MediaWiki fetcher ([`super::wiki`]). Each
//! page's licence template is checked when it is read ([`pd_template`]): a PD-* template and
//! nothing that says otherwise, or the document is skipped.

use super::wiki::{self, long_date};
use super::{markdown_doc, parse_sections, qs, slug, word_count, DownloadError, Http, NewDoc};

pub const LIST: &str = include_str!("../../../data/observatory/sources/wikisource.txt");
pub const WIKISOURCE_API: &str = "https://en.wikisource.org/w/api.php";
pub const LICENSE: &str = "Public domain";
pub const MIN_WORDS: usize = 150;

#[derive(Clone, Debug, PartialEq)]
pub struct HistoricDoc {
    /// `founding/declaration-of-independence`.
    pub id: String,
    pub title: String,
    pub page: String,
    pub date: String,
    pub by: String,
    pub pd: String,
}

pub fn parse_list(text: &str) -> Result<Vec<HistoricDoc>, String> {
    let mut out = Vec::new();
    for s in parse_sections(text)? {
        let (group, name) = s
            .name
            .split_once('/')
            .ok_or_else(|| format!("[{}]: name it group/name", s.name))?;
        let date = s.need("date")?.to_string();
        if date.len() != 10 || date.as_bytes()[4] != b'-' {
            return Err(format!("[{}]: date must be YYYY-MM-DD", s.name));
        }
        out.push(HistoricDoc {
            id: format!("{}/{}", slug(group), slug(name)),
            title: s.need("title")?.to_string(),
            page: s.need("page")?.to_string(),
            date,
            by: s.need("by")?.to_string(),
            pd: s.need("pd")?.to_string(),
        });
    }
    Ok(out)
}

pub fn builtin_documents() -> Vec<HistoricDoc> {
    parse_list(LIST).expect("data/observatory/sources/wikisource.txt parses")
}

pub fn doc_key(d: &HistoricDoc) -> String {
    format!("wikisource/{}.md", d.id)
}

/// The API request for a page's rendered text, revision and templates (`text` false: templates only).
pub fn parse_query(api: &str, page: &str, text: bool) -> String {
    let prop = if text {
        "text%7Ctemplates%7Crevid"
    } else {
        "templates"
    };
    format!("{api}?action=parse&format=json&formatversion=2&maxlag=5&redirects=1&disablelimitreport=1&disableeditsection=1&prop={prop}&page={}", qs(page))
}

/// The page's public-domain licence template, if it has one and no template that claims
/// otherwise (a Creative Commons, copyright or non-free notice).
pub fn pd_template(templates: &[String]) -> Result<String, String> {
    let names: Vec<String> = templates
        .iter()
        .map(|t| t.trim_start_matches("Template:").to_string())
        .collect();
    if let Some(bad) = names.iter().find(|n| {
        let l = n.to_ascii_lowercase();
        l.starts_with("cc-")
            || l.starts_with("copyright")
            || l.starts_with("non-free")
            || l.starts_with("fair use")
            || l.starts_with("gfdl")
    }) {
        return Err(format!("its licence template {bad} isn't public domain"));
    }
    names
        .into_iter()
        .find(|n| n.to_ascii_uppercase().starts_with("PD-") || n.eq_ignore_ascii_case("PD"))
        .ok_or_else(|| "no public-domain licence template".to_string())
}

/// A page as Wikisource shows it: `https://en.wikisource.org/wiki/Title_with_underscores`.
pub fn page_url(api: &str, title: &str) -> String {
    let base = api.trim_end_matches("/w/api.php");
    let t: String = title
        .replace(' ', "_")
        .chars()
        .map(|c| match c {
            '?' => "%3F".to_string(),
            '#' => "%23".to_string(),
            '%' => "%25".to_string(),
            '"' => "%22".to_string(),
            c => c.to_string(),
        })
        .collect();
    format!("{base}/wiki/{t}")
}

/// The document of `d` from its rendered page, or why not.
pub fn historic_doc(
    d: &HistoricDoc,
    url: &str,
    revid: u64,
    html: &str,
    pd: &str,
    api: &str,
) -> Result<NewDoc, String> {
    if !url.starts_with("https://") {
        return Err(format!("'{}' has no https URL", d.page));
    }
    let body = super::xmlish::html_to_markdown(html);
    let words = word_count(&body);
    if words < MIN_WORDS {
        return Err(format!(
            "'{}' is too short ({words} words; a list of versions?)",
            d.page
        ));
    }
    let title = format!("{} ({})", d.title, long_date(&d.date));
    let text = format!("By {}, {}.\n\n{body}", d.by, long_date(&d.date));
    Ok(NewDoc {
        key: doc_key(d),
        markdown: markdown_doc(&title, &text),
        title,
        url: url.to_string(),
        license: LICENSE,
        attribution: format!("{}, {}; public domain ({}; Wikisource: {pd}), transcribed by Wikisource contributors (revision {revid})", d.by, long_date(&d.date), d.pd),
        item: d.id.clone(),
        fetched_from: Some(parse_query(api, &d.page, true)),
        published: Some(d.date.clone()),
        revision: Some(revid.to_string()),
    })
}

/// One parse request: (title, revid, html, templates); `Ok(Err)` when the page doesn't exist.
async fn parse_page(
    http: &mut Http,
    api: &str,
    page: &str,
    text: bool,
) -> Result<Result<(String, u64, String, Vec<String>), String>, DownloadError> {
    let url = parse_query(api, page, text);
    let v = http.get_json(&url, wiki::MAX_API_BYTES).await?;
    if let Some(e) = v.get("error") {
        let code = e.get("code").and_then(|c| c.as_str()).unwrap_or("error");
        if code == "missingtitle" || code == "invalidtitle" {
            return Ok(Err(format!("'{page}' is not on Wikisource")));
        }
        return Err(DownloadError::Transient(format!(
            "{url}: the API said {code}"
        )));
    }
    let p = v
        .get("parse")
        .ok_or_else(|| DownloadError::Transient(format!("{url}: no page in the answer")))?;
    let templates = p
        .get("templates")
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|t| t.get("title")?.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(Ok((
        p.get("title")
            .and_then(|t| t.as_str())
            .unwrap_or(page)
            .to_string(),
        p.get("revid").and_then(|r| r.as_u64()).unwrap_or_default(),
        p.get("text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_string(),
        templates,
    )))
}

/// Fetch `d`: its rendered text and templates (one request; a subpage without a licence of its
/// own is covered by its root page's, one more request).
pub async fn fetch(
    http: &mut Http,
    api: &str,
    d: &HistoricDoc,
) -> Result<Result<NewDoc, String>, DownloadError> {
    let (title, revid, html, templates) = match parse_page(http, api, &d.page, true).await? {
        Ok(p) => p,
        Err(why) => return Ok(Err(why)),
    };
    let pd = match pd_template(&templates) {
        Ok(pd) => pd,
        Err(e) if e.starts_with("no public") && title.contains('/') => {
            let root = title.split('/').next().unwrap_or(&title).to_string();
            match parse_page(http, api, &root, false).await? {
                Ok((_, _, _, t)) => match pd_template(&t) {
                    Ok(pd) => format!("{pd} on {root}"),
                    Err(e) => return Ok(Err(format!("'{}': {e} (nor on {root})", d.page))),
                },
                Err(why) => return Ok(Err(why)),
            }
        }
        Err(e) => return Ok(Err(format!("'{}': {e}", d.page))),
    };
    // The original is on Wikisource, whatever API answered (tests use a stub).
    Ok(historic_doc(
        d,
        &page_url(WIKISOURCE_API, &title),
        revid,
        &html,
        &pd,
        api,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_and_licence_templates() {
        let docs = builtin_documents();
        assert!(docs.len() >= 30);
        assert!(docs.iter().all(|d| d.date.as_str() < "2026"));
        assert_eq!(
            doc_key(&docs[0]),
            "wikisource/founding/declaration-of-independence.md"
        );
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pd_template(&t(&["Template:Header", "Template:PD-USGov"])).unwrap(),
            "PD-USGov"
        );
        assert!(pd_template(&t(&["Template:Header"])).is_err());
        assert!(pd_template(&t(&["Template:PD-old", "Template:Cc-by-sa-4.0"])).is_err());
        let html = format!("<div class=\"wst-header\">Gettysburg Address, by Abraham Lincoln</div><p>{}</p><div class=\"licenseContainer wst-license\">This work is in the public domain</div>", "Four score and seven years ago. ".repeat(40));
        let d = docs
            .iter()
            .find(|d| d.id == "speeches/gettysburg-address")
            .unwrap();
        let url = page_url(WIKISOURCE_API, "Ain't I a Woman?");
        assert_eq!(url, "https://en.wikisource.org/wiki/Ain't_I_a_Woman%3F");
        let doc = historic_doc(
            d,
            "https://en.wikisource.org/wiki/Gettysburg_Address_(Bliss_copy)",
            9,
            &html,
            "PD-old",
            WIKISOURCE_API,
        )
        .unwrap();
        assert_eq!(doc.title, "The Gettysburg Address (19 November 1863)");
        assert_eq!(doc.license, "Public domain");
        assert!(doc
            .attribution
            .starts_with("Abraham Lincoln, 19 November 1863; public domain"));
        assert!(
            !doc.markdown.contains("by Abraham Lincoln</")
                && !doc.markdown.contains("This work is in the public domain"),
            "{}",
            doc.markdown
        );
        assert!(historic_doc(
            d,
            "https://x",
            9,
            "<p>Versions: A, B</p>",
            "PD-old",
            WIKISOURCE_API
        )
        .is_err());
    }
}
