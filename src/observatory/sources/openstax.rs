//! OpenStax textbooks (the Courses shelf, with Wikibooks): the books of
//! `data/observatory/sources/openstax.txt`, read module by module from a pinned commit of their
//! GitHub repository (raw.githubusercontent.com: the collection file for the order, then one
//! CNXML file per module). Only CC BY 4.0: the repository's LICENSE and the book's collection
//! file must both say so ([`check_license`], [`parse_collection`]), or the book is skipped.
//! Figures (their credits name others), exercises and solutions, and teacher notes are left out.

use super::xmlish::{self, Node, Rules};
use super::{markdown_doc, parse_sections, slug, word_count, DownloadError, Http, NewDoc};

pub const LIST: &str = include_str!("../../../data/observatory/sources/openstax.txt");
pub const RAW: &str = "https://raw.githubusercontent.com";
pub const LICENSE: &str = "CC BY 4.0";
/// A module shorter than this (a heading and a figure) is skipped.
pub const MIN_MODULE_WORDS: usize = 80;
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub repo: String,
    pub commit: String,
    pub collection: String,
    /// The book's slug on openstax.org.
    pub slug: String,
    pub max_modules: usize,
    /// Who the book's licence page asks to be credited ("OpenStax" unless it names more).
    pub credit: String,
}

pub fn parse_list(text: &str) -> Result<Vec<Book>, String> {
    let mut out = Vec::new();
    for s in parse_sections(text)? {
        let commit = s.need("commit")?.to_string();
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("[{}]: commit must be a full commit id", s.name));
        }
        let repo = s.need("repo")?.to_string();
        if !repo.starts_with("openstax/") || repo.split('/').count() != 2 || repo.contains("..") {
            return Err(format!("[{}]: repo must be openstax/<name>", s.name));
        }
        let book_slug = s.need("slug")?.to_string();
        if !book_slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(format!(
                "[{}]: slug must be lowercase letters, digits and -",
                s.name
            ));
        }
        out.push(Book {
            id: slug(&s.name),
            title: s.need("title")?.to_string(),
            repo,
            commit,
            collection: s.need("collection")?.trim_matches('/').to_string(),
            slug: book_slug,
            max_modules: s
                .get("max_modules")
                .and_then(|v| v.parse().ok())
                .unwrap_or(200),
            credit: s.get("credit").unwrap_or("OpenStax").to_string(),
        });
    }
    Ok(out)
}

pub fn builtin_books() -> Vec<Book> {
    parse_list(LIST).expect("data/observatory/sources/openstax.txt parses")
}

/// A file of `book`'s repository at its pinned commit.
pub fn raw_url(base: &str, book: &Book, path: &str) -> String {
    format!(
        "{}/{}/{}/{}",
        base.trim_end_matches('/'),
        book.repo,
        book.commit,
        path.trim_start_matches('/')
    )
}

/// The repository's LICENSE must be the CC BY 4.0 text (and nothing NC, ND or ShareAlike).
pub fn check_license(text: &str) -> Result<(), String> {
    let head: String = text.chars().take(4000).collect();
    if !head.contains("Attribution 4.0 International")
        || super::forbids_public_excerpts(&head)
        || head.contains("ShareAlike")
    {
        return Err(format!(
            "LICENSE is not CC BY 4.0 (it begins “{}”)",
            head.lines().next().unwrap_or("").trim()
        ));
    }
    Ok(())
}

/// One module of a book, in the book's order.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleRef {
    pub id: String,
    /// Its chapter (1-based) and place in it (0-based); `None`: front or back matter.
    pub chapter: Option<(usize, usize)>,
}

/// A collection file: the book's title and its modules in order. Refused unless its licence
/// is CC BY 4.0.
pub fn parse_collection(xml: &str) -> Result<(String, Vec<ModuleRef>), String> {
    let root = xmlish::parse(xml);
    let lic = root
        .find("md:license")
        .ok_or("the collection names no licence")?;
    let url = lic.attr("url").unwrap_or("").to_ascii_lowercase();
    if !url.contains("creativecommons.org/licenses/by/4.0") {
        return Err(format!(
            "the collection's licence is {} ({}), not CC BY 4.0",
            lic.text().trim(),
            url
        ));
    }
    let title = root
        .find("md:title")
        .map(|t| t.text().trim().to_string())
        .unwrap_or_default();
    let content = root
        .find("col:content")
        .ok_or("the collection has no content")?;
    let mut out = Vec::new();
    let mut chapter = 0;
    fn go(n: &Node, chapter: &mut usize, in_chapter: Option<usize>, out: &mut Vec<ModuleRef>) {
        let mut k = 0;
        for c in n.elements() {
            match c.local() {
                "module" => {
                    if let Some(id) = c
                        .attr("document")
                        .filter(|d| d.chars().all(|x| x.is_ascii_alphanumeric()))
                    {
                        out.push(ModuleRef {
                            id: id.to_string(),
                            chapter: in_chapter.map(|ch| (ch, k)),
                        });
                        k += 1;
                    }
                }
                "subcollection" => {
                    let Some(inner) = c.child("col:content") else {
                        continue;
                    };
                    // A chapter holds modules; a unit holds chapters.
                    if inner.elements().any(|e| e.local() == "module") {
                        *chapter += 1;
                        go(inner, chapter, Some(*chapter), out);
                    } else {
                        go(inner, chapter, None, out);
                    }
                }
                _ => {}
            }
        }
    }
    go(content, &mut chapter, None, &mut out);
    Ok((title, out))
}

/// openstax.org's page slug for a title: "1.1 Physics: Definitions" → "physics-definitions".
pub fn page_slug(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    s.trim_matches('-').to_string()
}

/// A module's page on openstax.org and the number shown before its title ("2.3").
pub fn page_url(
    book: &Book,
    chapter: Option<(usize, usize)>,
    title: &str,
    intro: bool,
) -> (String, String) {
    let base = format!("https://openstax.org/books/{}/pages", book.slug);
    match chapter {
        Some((ch, _)) if intro => (format!("{base}/{ch}-introduction"), format!("{ch}")),
        // The first module of a chapter is its introduction.
        Some((ch, k)) => (
            format!("{base}/{ch}-{}-{}", k.max(1), page_slug(title)),
            format!("{ch}.{}", k.max(1)),
        ),
        None => (format!("{base}/{}", page_slug(title)), String::new()),
    }
}

/// What a module's content holds, for [`xmlish::to_markdown`].
pub const CNXML: Rules = Rules {
    sections: &["section"],
    titles: &["title"],
    blocks: &[
        "para",
        "note",
        "example",
        "equation",
        "quote",
        "definition",
        "meaning",
        "list",
        "table",
        "glossary",
        "div",
    ],
    items: &["item"],
    code: &["preformat"],
    rows: &["row"],
    cells: &["entry"],
    drop: &[
        "metadata",
        "figure",
        "media",
        "image",
        "exercise",
        "solution",
        "commentary",
        "problem",
        "iframe",
        "label",
        "footnote",
        "cite-title",
    ],
    drop_classes: &[
        "os-teacher",
        "teacher-support",
        "os-instructor",
        "interactive",
        "os-interactive",
    ],
    inline_code: &["code"],
};

/// The key of module number `n` (its place in the book) of `book`.
pub fn module_key(book: &Book, n: usize, module: &str) -> String {
    format!("openstax/{}/{n:04}-{module}.md", book.id)
}

/// A module's CNXML as a document, or why not.
pub fn module_doc(
    book: &Book,
    m: &ModuleRef,
    n: usize,
    cnxml: &str,
    fetched_from: &str,
) -> Result<NewDoc, String> {
    let root = xmlish::parse(cnxml);
    let doc = root
        .find("document")
        .ok_or_else(|| format!("{}: not a CNXML module", m.id))?;
    let title = doc
        .child("title")
        .map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let intro = doc
        .attr("class")
        .is_some_and(|c| c.split_whitespace().any(|x| x == "introduction"));
    let content = doc
        .child("content")
        .ok_or_else(|| format!("{}: no content", m.id))?;
    let body = xmlish::to_markdown(content, &CNXML);
    let words = word_count(&body);
    if words < MIN_MODULE_WORDS {
        return Err(format!("{}: too short ({words} words)", m.id));
    }
    if let Some(mark) = super::marks_third_party(&body) {
        return Err(format!(
            "{}: marks content as someone else's (“{mark}”)",
            m.id
        ));
    }
    let (url, num) = page_url(book, m.chapter, &title, intro);
    let shown = match (num.is_empty(), intro) {
        (true, _) => title.clone(),
        (false, true) => format!("Chapter {num}: {title}"),
        (false, false) => format!("{num} {title}"),
    };
    let full = format!("{shown} — {}", book.title);
    Ok(NewDoc {
        key: module_key(book, n, &m.id),
        markdown: markdown_doc(&full, &body),
        title: full,
        url,
        license: LICENSE,
        attribution: format!("{}, {}, {LICENSE}; access for free at openstax.org", book.credit, book.title),
        item: book.id.clone(),
        fetched_from: Some(fetched_from.to_string()),
        published: None,
        revision: Some(book.commit.clone()),
    })
}

/// Fetch and check `book`'s licence and collection: its modules, at most `max_modules`.
pub async fn list_modules(
    http: &mut Http,
    base: &str,
    book: &Book,
) -> Result<Result<Vec<ModuleRef>, String>, DownloadError> {
    let lic = http
        .get_polite(&raw_url(base, book, "LICENSE"), MAX_FILE_BYTES)
        .await?;
    if let Err(e) = check_license(&String::from_utf8_lossy(&lic)) {
        return Ok(Err(format!("{}: {e}", book.title)));
    }
    let coll = http
        .get_polite(&raw_url(base, book, &book.collection), MAX_FILE_BYTES)
        .await?;
    Ok(
        parse_collection(&String::from_utf8_lossy(&coll)).map(|(_, mut m)| {
            m.truncate(book.max_modules);
            m
        }),
    )
}

/// Fetch module `m` (number `n` of `book`).
pub async fn fetch_module(
    http: &mut Http,
    base: &str,
    book: &Book,
    m: &ModuleRef,
    n: usize,
) -> Result<Result<NewDoc, String>, DownloadError> {
    let url = raw_url(base, book, &format!("modules/{}/index.cnxml", m.id));
    match http.get_polite(&url, MAX_FILE_BYTES).await {
        Ok(b) => Ok(module_doc(book, m, n, &String::from_utf8_lossy(&b), &url)),
        Err(DownloadError::Gone(e) | DownloadError::Invalid(e)) => Ok(Err(e)),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const COLLECTION: &str = r#"<?xml version="1.0"?>
<col:collection xmlns="http://cnx.rice.edu/collxml" xmlns:md="http://cnx.rice.edu/mdml" xmlns:col="http://cnx.rice.edu/collxml">
  <metadata><md:title>Physics</md:title><md:license url="http://creativecommons.org/licenses/by/4.0/">Creative Commons Attribution License</md:license><md:slug>physics</md:slug></metadata>
  <col:content>
    <col:module document="m1"/>
    <col:subcollection><md:title>What is Physics?</md:title><col:content>
      <col:module document="m2"/><col:module document="m3"/>
    </col:content></col:subcollection>
  </col:content>
</col:collection>"#;

    pub fn module(class: &str, title: &str, words: usize) -> String {
        format!(
            r#"<document xmlns="http://cnx.rice.edu/cnxml" class="{class}"><title>{title}</title><metadata><md:title>{title}</md:title></metadata>
<content><para>{}</para><figure><caption>Photo (credit: someone else)</caption></figure><note class="os-teacher"><para>Teacher only</para></note>
<section><title>Speed</title><para>Speed is distance over time.</para><exercise><problem><para>Answer key 42</para></problem></exercise></section></content></document>"#,
            "Physics studies matter and energy. ".repeat(words / 5)
        )
    }

    #[test]
    fn licences_collections_and_modules() {
        assert!(check_license("Attribution 4.0 International\n\n=====\nCreative Commons…").is_ok());
        assert!(check_license("Attribution-NonCommercial-ShareAlike 4.0 International\n").is_err());
        let (title, mods) = parse_collection(COLLECTION).unwrap();
        assert_eq!(title, "Physics");
        assert_eq!(
            mods.iter()
                .map(|m| (m.id.as_str(), m.chapter))
                .collect::<Vec<_>>(),
            vec![("m1", None), ("m2", Some((1, 0))), ("m3", Some((1, 1)))]
        );
        let nc = COLLECTION.replace("licenses/by/4.0", "licenses/by-nc-sa/4.0");
        assert!(parse_collection(&nc).unwrap_err().contains("not CC BY 4.0"));
        let book = &builtin_books()[1];
        assert_eq!(book.id, "physics");
        let d = module_doc(
            book,
            &mods[2],
            3,
            &module("", "Physics: Definitions and Applications", 120),
            "https://raw.example/m3",
        )
        .unwrap();
        assert_eq!(
            d.title,
            "1.1 Physics: Definitions and Applications — Physics"
        );
        assert_eq!(
            d.url,
            "https://openstax.org/books/physics/pages/1-1-physics-definitions-and-applications"
        );
        assert_eq!(d.key, "openstax/physics/0003-m3.md");
        assert_eq!(d.attribution, "OpenStax, Physics, CC BY 4.0; access for free at openstax.org");
        let lla = builtin_books().into_iter().find(|b| b.id == "life-liberty-and-pursuit-happiness").unwrap();
        assert!(lla.credit.starts_with("Bill of Rights Institute"));
        assert!(d
            .markdown
            .contains("## Speed\n\nSpeed is distance over time."));
        assert!(
            !d.markdown.contains("credit")
                && !d.markdown.contains("Teacher only")
                && !d.markdown.contains("Answer key")
        );
        let intro = module_doc(
            book,
            &mods[1],
            2,
            &module("introduction", "Introduction", 120),
            "x",
        )
        .unwrap();
        assert_eq!(
            (intro.title.as_str(), intro.url.as_str()),
            (
                "Chapter 1: Introduction — Physics",
                "https://openstax.org/books/physics/pages/1-introduction"
            )
        );
        assert!(module_doc(book, &mods[1], 2, &module("", "Short", 10), "x").is_err());
        assert!(module_doc(
            book,
            &mods[1],
            2,
            &module("", "Quoted", 120).replace("Speed is", "© 2020 Someone. Speed is"),
            "x"
        )
        .is_err());
        assert_eq!(builtin_books().len(), 4);
    }
}
