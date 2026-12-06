//! The Docs shelf: Markdown documentation read from a pinned commit of a GitHub repository,
//! downloaded once as its tarball (`codeload.github.com/<repo>/tar.gz/<commit>`, streamed to
//! a file, size-limited) and read without unpacking it.
//!
//! The collections are listed in `data/observatory/sources/docs.txt` ([`Collection`]): the
//! repository and commit, the directory and the sub-directories to read (taken in turn, so a
//! capped collection still covers each), the page cap, the licence, how a page's URL is made,
//! and a licence file of the tarball that must contain a given phrase (or the collection is
//! refused). Front matter, Hugo shortcodes (`{{< … >}}`), MDN macros (`{{jsxref("Array")}}`:
//! their text, or nothing) and mdBook includes are stripped.

use std::io::Read;
use std::path::Path;

use super::xmlish::{self, Rules};
use super::{markdown_doc, parse_sections, slug, word_count, Http, NewDoc, ALLOWED_LICENSES};
use crate::observatory::feed::DownloadError;

pub const DOCS_LIST: &str = include_str!("../../../data/observatory/sources/docs.txt");
pub const CODELOAD: &str = "https://codeload.github.com";
/// A tarball larger than this is refused (`max_mb` in the list lowers or raises it).
pub const MAX_TARBALL_BYTES: u64 = 1024 * 1024 * 1024;
/// A tarball's download may take this long in all (the client's usual limit is minutes).
pub const TARBALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// A download that sends nothing for this long has stalled.
pub const STALL: std::time::Duration = std::time::Duration::from_secs(60);
/// A page larger than this is not documentation prose: skipped.
pub const MAX_PAGE_BYTES: u64 = 512 * 1024;
/// A page shorter than this (a section index, a redirect) is skipped.
pub const MIN_PAGE_WORDS: usize = 80;

/// One collection of `docs.txt`.
#[derive(Clone, Debug, PartialEq)]
pub struct Collection {
    pub id: String,
    pub title: String,
    /// `owner/name` on GitHub.
    pub repo: String,
    /// The pinned commit (40 hex digits).
    pub commit: String,
    /// The directory of the pages, below the repository root.
    pub dir: String,
    /// Sub-directories of `dir` to read, taken in turn (empty: all of `dir`).
    pub include: Vec<String>,
    /// Sub-paths of `dir` to leave out.
    pub exclude: Vec<String>,
    /// A page's original: `{stem}` (its path below `dir`, without `.md`), `{hugo}` (the same,
    /// without a final `index`/`_index`, as a directory) or `{slug}` (its front matter's slug).
    pub url: String,
    pub license: &'static str,
    pub attribution: String,
    pub max_pages: usize,
    pub max_bytes: u64,
    /// A file of the tarball (below the repository root) that must contain `license_phrase`.
    pub license_file: String,
    pub license_phrase: String,
    /// A page below `dir` whose links give the pages' order (mdBook's `SUMMARY.md`); pages it
    /// doesn't link come after, in path order.
    pub order: Option<String>,
    /// What the pages are written in.
    pub format: Format,
    /// The pages' file extension (`.md`; reST `.rst` or `.txt`; DocBook `.sgml`).
    pub ext: String,
}

/// What a collection's pages are written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    /// reStructuredText ([`super::rest`]).
    Rest,
    /// DocBook written as XML (PostgreSQL's `.sgml` files), [`DOCBOOK`].
    DocBook,
}

/// What DocBook elements are, for [`xmlish::to_markdown`].
pub const DOCBOOK: Rules = Rules {
    sections: &["chapter", "sect1", "sect2", "sect3", "sect4", "sect5", "section", "refsect1", "refsect2", "refsect3", "refsynopsisdiv", "simplesect", "appendix", "preface", "part", "partintro"],
    titles: &["title"],
    blocks: &[
        "para", "simpara", "note", "tip", "warning", "caution", "important", "formalpara", "refnamediv", "variablelist", "varlistentry", "term", "itemizedlist", "orderedlist",
        "blockquote", "example", "informalexample", "table", "informaltable", "procedure", "step", "glosslist", "glossentry", "glossterm", "glossdef", "abstract",
    ],
    items: &["listitem"],
    code: &["programlisting", "screen", "synopsis", "literallayout", "cmdsynopsis", "funcsynopsis"],
    rows: &["row"],
    cells: &["entry"],
    drop: &["indexterm", "refmeta", "comment", "remark", "figure", "mediaobject", "toc", "index", "tocentry", "titleabbrev", "bookinfo", "info"],
    drop_classes: &[],
    inline_code: &["literal", "command", "function", "type", "varname", "structfield", "structname", "parameter", "option", "filename", "symbol", "envar", "returnvalue", "token"],
};

pub fn parse_docs_list(text: &str) -> Result<Vec<Collection>, String> {
    let mut out = Vec::new();
    for s in parse_sections(text)? {
        let list = |k: &str| -> Vec<String> {
            s.get(k).unwrap_or_default().split(',').map(|x| x.trim().trim_matches('/').to_string()).filter(|x| !x.is_empty()).collect()
        };
        let license = s.need("license")?;
        let license = ALLOWED_LICENSES
            .iter()
            .find(|(n, _)| *n == license)
            .map(|(n, _)| *n)
            .ok_or_else(|| format!("[{}]: licence {license} is not one the Observatory shows", s.name))?;
        let commit = s.need("commit")?.to_string();
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("[{}]: commit must be a full commit id", s.name));
        }
        let url = s.need("url")?.to_string();
        if !url.starts_with("https://") {
            return Err(format!("[{}]: url must be https", s.name));
        }
        let repo = s.need("repo")?.to_string();
        if repo.split('/').count() != 2 || !repo.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) || repo.contains("..") {
            return Err(format!("[{}]: repo must be owner/name", s.name));
        }
        out.push(Collection {
            id: slug(&s.name),
            title: s.need("title")?.to_string(),
            repo,
            commit,
            dir: s.need("dir")?.trim_matches('/').to_string(),
            include: list("include"),
            exclude: list("exclude"),
            url,
            license,
            attribution: s.need("attribution")?.to_string(),
            max_pages: s.get("max_pages").and_then(|v| v.parse().ok()).unwrap_or(500),
            max_bytes: s.get("max_mb").and_then(|v| v.parse::<u64>().ok()).map(|m| m * 1024 * 1024).unwrap_or(MAX_TARBALL_BYTES),
            license_file: s.need("license_file")?.to_string(),
            license_phrase: s.need("license_phrase")?.to_string(),
            order: s.get("order").filter(|v| !v.is_empty()).map(str::to_string),
            format: match s.get("format").unwrap_or("markdown") {
                "markdown" | "md" => Format::Markdown,
                "rst" | "rest" => Format::Rest,
                "docbook" => Format::DocBook,
                f => return Err(format!("[{}]: unknown format {f}", s.name)),
            },
            ext: s.get("ext").map(str::to_string).unwrap_or_else(|| match s.get("format").unwrap_or("markdown") {
                "rst" | "rest" => ".rst".into(),
                "docbook" => ".sgml".into(),
                _ => ".md".into(),
            }),
        });
    }
    if out.is_empty() {
        return Err("the docs list has no collections".into());
    }
    Ok(out)
}

pub fn builtin_docs() -> Vec<Collection> {
    parse_docs_list(DOCS_LIST).expect("data/observatory/sources/docs.txt parses")
}

pub fn tarball_url(base: &str, c: &Collection) -> String {
    format!("{}/{}/tar.gz/{}", base.trim_end_matches('/'), c.repo, c.commit)
}

/// Download `url` to `dest` (streamed; refused past `max` bytes). Returns the size.
pub async fn download_to(http: &mut Http, url: &str, dest: &Path, max: u64) -> Result<u64, DownloadError> {
    use tokio::io::AsyncWriteExt;
    super::check_url(url).map_err(DownloadError::Invalid)?;
    http.pace().await;
    let io = |e: std::io::Error| DownloadError::Transient(format!("{}: {e}", dest.display()));
    // A large tarball over a slow link: up to half an hour in all (not the client's few
    // minutes), but a minute without a byte is a stall.
    let mut resp = http.client.get(url).timeout(TARBALL_TIMEOUT).send().await.map_err(|e| DownloadError::Transient(format!("{url}: {}", super::describe(e))))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        return Err(DownloadError::Gone(format!("{url}: HTTP {status}")));
    }
    if !status.is_success() {
        return Err(DownloadError::Transient(format!("{url}: HTTP {status}")));
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(io)?;
    let mut n: u64 = 0;
    loop {
        let chunk = match tokio::time::timeout(STALL, resp.chunk()).await {
            Err(_) => {
                drop(file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err(DownloadError::Transient(format!("{url}: stalled (nothing for {} s)", STALL.as_secs())));
            }
            Ok(r) => r,
        };
        let chunk = match chunk {
            Ok(Some(c)) => {
                // A long download (330 MB) shows life every 8 MB; a stall is bounded above.
                if (n + c.len() as u64) >> 23 != n >> 23 {
                    http.beat("downloading a docs tarball");
                }
                c
            }
            Ok(None) => break,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err(DownloadError::Transient(format!("{url}: {}", super::describe(e))));
            }
        };
        n += chunk.len() as u64;
        if n > max {
            drop(file);
            let _ = tokio::fs::remove_file(dest).await;
            return Err(DownloadError::Invalid(format!("{url}: larger than {} MiB", max / 1024 / 1024)));
        }
        file.write_all(&chunk).await.map_err(io)?;
    }
    file.flush().await.map_err(io)?;
    Ok(n)
}

/// The path of a tarball entry below the repository root (the tarball's top directory dropped).
fn inner_path(entry_path: &Path) -> Option<String> {
    let mut parts = entry_path.components();
    parts.next()?;
    let rest: Vec<&str> = parts.map(|c| c.as_os_str().to_str()).collect::<Option<_>>()?;
    (!rest.is_empty() && rest.iter().all(|p| !p.is_empty() && *p != ".." && *p != ".")).then(|| rest.join("/"))
}

fn walk(path: &Path, mut f: impl FnMut(&str, u64, &mut dyn Read) -> Result<bool, String>) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    for entry in ar.entries().map_err(|e| format!("not a tarball: {e}"))? {
        let mut entry = entry.map_err(|e| format!("a broken tarball: {e}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let Some(p) = entry.path().ok().and_then(|p| inner_path(&p)) else { continue };
        let size = entry.header().size().unwrap_or(u64::MAX);
        if !f(&p, size, &mut entry)? {
            break;
        }
    }
    Ok(())
}

/// Which include (index into `c.include`, 0 when there are none) a page path below the
/// repository root belongs to, if it is one of the collection's pages.
fn bucket(c: &Collection, p: &str) -> Option<usize> {
    let rel = p.strip_prefix(&c.dir)?.strip_prefix('/')?;
    if !rel.ends_with(c.ext.as_str()) || rel.split('/').any(|s| s.starts_with('.')) {
        return None;
    }
    if c.exclude.iter().any(|x| rel == x || rel.starts_with(&format!("{x}/"))) {
        return None;
    }
    if c.include.is_empty() {
        return Some(0);
    }
    c.include.iter().position(|x| rel == x || rel.starts_with(&format!("{x}/")))
}

/// The pages of `c` in the tarball at `path`: its licence file checked, then at most
/// `max_pages`, the includes taken in turn, each in path order. Blocking (two passes over the file).
pub fn pages_from_tarball(path: &Path, c: &Collection, fetched_from: &str) -> Result<(Vec<NewDoc>, usize), String> {
    let mut candidates: Vec<Vec<String>> = vec![Vec::new(); c.include.len().max(1)];
    let mut license_ok = false;
    let order_file = c.order.as_ref().map(|o| format!("{}/{o}", c.dir));
    let mut listed: Vec<String> = Vec::new();
    walk(path, |p, size, r| {
        if Some(p) == order_file.as_deref() {
            let mut text = String::new();
            r.take(MAX_PAGE_BYTES).read_to_string(&mut text).map_err(|e| format!("{p}: {e}"))?;
            listed = text.split("](").skip(1).filter_map(|t| t.split(')').next()).map(|t| format!("{}/{}", c.dir, t.trim_start_matches("./"))).collect();
        }
        if p == c.license_file {
            let mut text = String::new();
            r.take(1024 * 1024).read_to_string(&mut text).map_err(|e| format!("{p}: {e}"))?;
            license_ok = text.contains(&c.license_phrase) && !super::forbids_public_excerpts(&text);
        } else if size <= MAX_PAGE_BYTES {
            if let Some(b) = bucket(c, p) {
                candidates[b].push(p.to_string());
            }
        }
        Ok(true)
    })?;
    if !license_ok {
        return Err(format!("{}: {} does not say “{}”: not learned", c.title, c.license_file, c.license_phrase));
    }
    let mut chosen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let rank = |p: &String| listed.iter().position(|l| l == p).unwrap_or(usize::MAX);
    for b in candidates.iter_mut() {
        b.sort_by(|x, y| rank(x).cmp(&rank(y)).then(x.cmp(y)));
    }
    let mut i = 0;
    // Round robin over the includes, a few more than the cap (some pages are skipped as short).
    let want = c.max_pages + c.max_pages / 4 + 8;
    while chosen.len() < want && candidates.iter().any(|b| i < b.len()) {
        for b in &candidates {
            if let Some(p) = b.get(i) {
                chosen.insert(p.clone());
            }
        }
        i += 1;
    }
    let mut pages: Vec<(String, String)> = Vec::new();
    walk(path, |p, _, r| {
        if chosen.contains(p) {
            let mut raw = Vec::new();
            r.take(MAX_PAGE_BYTES).read_to_end(&mut raw).map_err(|e| format!("{p}: {e}"))?;
            pages.push((p.to_string(), String::from_utf8_lossy(&raw).into_owned()));
        }
        Ok(pages.len() < chosen.len())
    })?;
    // Back into the round-robin order.
    let order: std::collections::HashMap<&str, (usize, usize)> = candidates
        .iter()
        .enumerate()
        .flat_map(|(b, list)| list.iter().enumerate().map(move |(i, p)| (p.as_str(), (i, b))))
        .collect();
    pages.sort_by_key(|(p, _)| order.get(p.as_str()).copied().unwrap_or((usize::MAX, 0)));
    let mut skipped = 0;
    let mut out = Vec::new();
    for (p, raw) in pages {
        if out.len() >= c.max_pages {
            break;
        }
        match page_doc(c, &p, &raw, fetched_from) {
            Ok(d) => out.push(d),
            Err(_) => skipped += 1,
        }
    }
    Ok((out, skipped))
}

/// Front matter (`---` … `---` at the top): its `key: value` lines, and the rest.
pub fn split_front_matter(raw: &str) -> (Vec<(String, String)>, &str) {
    let t = raw.trim_start_matches('\u{feff}');
    let Some(after) = t.strip_prefix("---\n").or_else(|| t.strip_prefix("---\r\n")) else { return (Vec::new(), t) };
    let Some(end) = after.find("\n---") else { return (Vec::new(), t) };
    let fields = after[..end]
        .lines()
        .filter(|l| !l.starts_with(' ') && !l.starts_with('-'))
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
        .collect();
    let rest = &after[end + 4..];
    (fields, rest.split_once('\n').map(|(_, r)| r).unwrap_or(""))
}

/// The text of macro or shortcode `inner` (between the braces), if it shows any.
fn macro_text(inner: &str) -> Option<String> {
    let inner = inner.trim();
    if let Some(at) = inner.find("text=\"") {
        let rest = &inner[at + 6..];
        return rest.find('"').map(|e| rest[..e].to_string());
    }
    let name: String = inner.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let n = name.to_ascii_lowercase();
    const INLINE: [&str; 12] =
        ["glossary", "htmlelement", "svgelement", "mathmlelement", "httpheader", "httpmethod", "httpstatus", "event", "rfc", "cssxref", "jsxref", "domxref"];
    if !(INLINE.contains(&n.as_str()) || n.ends_with("xref")) {
        return None;
    }
    let args: Vec<&str> = inner[name.len()..]
        .split(['"', '\''])
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s)
        .collect();
    let shown = args.get(1).filter(|s| !s.trim().is_empty() && !s.contains('(') || s.ends_with("()")).or(args.first())?;
    Some(shown.to_string())
}

/// Markdown without front matter, HTML comments, shortcodes, macros and mdBook includes.
pub fn clean_markdown(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    loop {
        let next = [rest.find("{{"), rest.find("<!--")].into_iter().flatten().min();
        let Some(at) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("<!--") {
            rest = tail.find("-->").map(|e| &tail[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(end) = tail.find("}}") else {
            out.push_str(tail);
            break;
        };
        let inner = &tail[2..end];
        let inner = inner.trim_start_matches(['<', '%']).trim_end_matches(['>', '%']);
        if !inner.trim_start().starts_with('#') && !inner.trim_start().starts_with('/') {
            if let Some(t) = macro_text(inner) {
                out.push_str(&t);
            }
        }
        rest = &tail[end + 2..];
    }
    out.lines()
        .filter(|l| {
            let t = l.trim_start();
            !(t.starts_with("<Listing") || t.starts_with("</Listing"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn page_url(c: &Collection, rel_stem: &str, front: &[(String, String)], id: Option<&str>) -> Result<String, String> {
    let get = |k: &str| front.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
    let hugo = {
        let s = rel_stem.strip_suffix("_index").or_else(|| rel_stem.strip_suffix("index")).unwrap_or(rel_stem);
        let s = s.trim_end_matches('/');
        if s.is_empty() { String::new() } else { format!("{s}/") }
    };
    let mut url = c.url.replace("{stem}", rel_stem).replace("{hugo}", &hugo).replace("{dir}", hugo.trim_end_matches('/'));
    if url.contains("{slug}") {
        let slug = get("slug").ok_or("no slug in its front matter")?;
        url = url.replace("{slug}", slug);
    }
    if url.contains("{permalink}") {
        let p = get("permalink").filter(|p| p.starts_with('/')).ok_or("no permalink in its front matter")?;
        url = url.replace("{permalink}", p);
    }
    if url.contains("{id}") {
        let id = id.filter(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')).ok_or("no id on its root element")?;
        url = url.replace("{id}", &id.to_ascii_lowercase());
    }
    if url.contains(char::is_whitespace) || !url.starts_with("https://") {
        return Err(format!("not a URL: {url}"));
    }
    Ok(url)
}

/// The document of page `p` (its path below the repository root).
pub fn page_doc(c: &Collection, p: &str, raw: &str, fetched_from: &str) -> Result<NewDoc, String> {
    let rel = p.strip_prefix(&c.dir).unwrap_or(p).trim_start_matches('/');
    let stem = rel.strip_suffix(c.ext.as_str()).unwrap_or(rel);
    let (front, body) = if c.format == Format::Markdown { split_front_matter(raw) } else { (Vec::new(), raw) };
    let get = |k: &str| front.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
    if get("draft") == Some("true") {
        return Err(format!("{p}: a draft"));
    }
    let mut root_id: Option<String> = None;
    let mut doc_title: Option<String> = None;
    let body = match c.format {
        // Heading anchors (`## Title {#anchor}`, Go's pages) dropped.
        Format::Markdown => clean_markdown(body)
            .lines()
            .map(|l| match (l.starts_with('#'), l.trim_end().strip_suffix('}').and_then(|x| x.rfind(" {#").map(|at| &l[..at]))) {
                (true, Some(head)) => head.to_string(),
                _ => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Format::Rest => super::rest::to_markdown(body),
        Format::DocBook => {
            let tree = xmlish::parse(body);
            let root = tree.elements().next().ok_or_else(|| format!("{p}: no root element"))?;
            root_id = root.attr("id").or_else(|| root.attr("xml:id")).map(str::to_string);
            let t = root.find("refentrytitle").or_else(|| root.child("title")).or_else(|| root.find("refname")).map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" "));
            doc_title = t.filter(|t| !t.is_empty());
            xmlish::to_markdown(root, &DOCBOOK)
        }
    };
    let words = word_count(&body);
    if words < MIN_PAGE_WORDS {
        return Err(format!("{p}: too short ({words} words)"));
    }
    let heading = body
        .lines()
        .find(|l| l.starts_with('#') && l.trim_start_matches('#').starts_with(' '))
        .map(|l| clean_markdown(l.trim_start_matches('#')).trim().to_string());
    let page = get("title").map(str::to_string).or(doc_title).or(heading).filter(|t| !t.is_empty()).unwrap_or_else(|| stem.rsplit('/').next().unwrap_or(stem).to_string());
    let page = page.replace('`', "").replace(" --- ", " — ");
    let url = page_url(c, stem, &front, root_id.as_deref())?;
    let title = format!("{page} — {}", c.title);
    let segments: Vec<String> = stem.split('/').map(|s| slug(s)).collect();
    Ok(NewDoc {
        key: format!("docs/{}/{}.md", c.id, segments.join("/")),
        markdown: markdown_doc(&title, &body),
        title,
        url,
        license: c.license,
        attribution: c.attribution.clone(),
        item: c.id.clone(),
        fetched_from: Some(fetched_from.to_string()),
        published: None,
        revision: Some(c.commit.clone()),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (p, text) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, format!("repo-abc/{p}"), text.as_bytes()).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn mdbook_pages_follow_their_summary_and_take_any_first_heading() {
        let list = "[book]\ntitle = B\nrepo = o/b\ncommit = 0123456789abcdef0123456789abcdef01234567\ndir = src\n\
                    url = https://example.org/{stem}.html\nlicense = MIT\nattribution = A\nlicense_file = LICENSE\n\
                    license_phrase = MIT\norder = SUMMARY.md\nmax_pages = 2\n";
        let c = &parse_docs_list(list).unwrap()[0];
        let page = |h: &str| format!("{h}\n\n{}", words(100));
        let (a, b, z) = (page("## Appendix A: Keywords"), page("# Getting Started"), page("# Ownership"));
        let files = [
            ("LICENSE", "MIT License"),
            ("src/SUMMARY.md", "- [Start](ch01-00-getting-started.md)\n- [Own](./ch04-00-ownership.md)"),
            ("src/appendix-01-keywords.md", a.as_str()),
            ("src/ch01-00-getting-started.md", b.as_str()),
            ("src/ch04-00-ownership.md", z.as_str()),
        ];
        let dir = tempfile::tempdir().unwrap();
        let tgz = dir.path().join("t.tgz");
        std::fs::write(&tgz, tarball(&files)).unwrap();
        let (docs, _) = pages_from_tarball(&tgz, c, "x").unwrap();
        let titles: Vec<&str> = docs.iter().map(|d| d.title.as_str()).collect();
        assert_eq!(titles, ["Getting Started — B", "Ownership — B"]);
        let d = page_doc(c, "src/appendix-01-keywords.md", &a, "x").unwrap();
        assert_eq!(d.title, "Appendix A: Keywords — B");
    }

    pub const LIST: &str = "[guide]\ntitle = The Guide\nrepo = o/guide\ncommit = 0123456789abcdef0123456789abcdef01234567\n\
        dir = content/en/docs\ninclude = concepts, tasks\nexclude = tasks/skip\nurl = https://example.org/docs/{hugo}\n\
        license = CC BY 4.0\nattribution = The Guide authors\nmax_pages = 3\nlicense_file = LICENSE\nlicense_phrase = Attribution 4.0 International\n";

    fn words(n: usize) -> String {
        "pods run containers on nodes ".repeat(n / 5 + 1)
    }

    #[test]
    fn the_builtin_list() {
        let list = builtin_docs();
        let ids: Vec<&str> = list.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["rust-book", "kubernetes", "mdn", "python", "django", "go", "nodejs", "react", "typescript", "postgresql"]);
        assert!(list.iter().all(|c| c.max_pages <= 1500 && c.url.starts_with("https://")));
        let total: usize = list.iter().map(|c| c.max_pages).sum();
        assert!(total <= crate::observatory::shelves::default_cap(super::super::Kind::Docs) + 400, "the shelf's cap leaves room for every collection");
    }

    #[test]
    fn rest_and_docbook_pages() {
        let list = builtin_docs();
        let py = list.iter().find(|c| c.id == "python").unwrap();
        let raw = format!(":mod:`json` --- JSON encoder and decoder\n=========================================\n\n{}\n\n.. function:: dumps(obj)\n\n   Serialize *obj*.\n", "The json module encodes and decodes JSON documents for you. ".repeat(12));
        let d = page_doc(py, "Doc/library/json.rst", &raw, "https://codeload.example/x").unwrap();
        assert_eq!(d.title, "json — JSON encoder and decoder — The Python Documentation");
        assert_eq!(d.url, "https://docs.python.org/3.14/library/json.html");
        assert_eq!(d.key, "docs/python/library/json.md");
        assert_eq!(d.license, "PSF-2.0");
        assert!(d.markdown.contains("`dumps(obj)`"));
        let dj = list.iter().find(|c| c.id == "django").unwrap();
        let d = page_doc(dj, "docs/topics/db/models.txt", &format!("======\nModels\n======\n\n{}", "A model is the single source of truth about your data. ".repeat(12)), "x").unwrap();
        assert_eq!((d.title.as_str(), d.url.as_str()), ("Models — The Django Documentation", "https://docs.djangoproject.com/en/5.2/topics/db/models/"));
        let pg = list.iter().find(|c| c.id == "postgresql").unwrap();
        let sgml = format!("<!-- doc/src/sgml/ref/select.sgml -->\n<refentry id=\"SQL-SELECT\">\n <indexterm zone=\"sql-select\"><primary>SELECT</primary></indexterm>\n <refmeta><refentrytitle>SELECT</refentrytitle></refmeta>\n <refnamediv><refname>SELECT</refname><refpurpose>retrieve rows from a table or view</refpurpose></refnamediv>\n <refsect1><title>Description</title><para>{} &version; <command>SELECT</command> &mdash; rows.</para><programlisting>SELECT * FROM t WHERE a &lt; 3;</programlisting></refsect1>\n</refentry>", "SELECT retrieves rows from zero or more tables in the database. ".repeat(10));
        let d = page_doc(pg, "doc/src/sgml/ref/select.sgml", &sgml, "x").unwrap();
        assert_eq!((d.title.as_str(), d.url.as_str()), ("SELECT — PostgreSQL Documentation", "https://www.postgresql.org/docs/18/sql-select.html"));
        assert!(d.markdown.contains("## Description") && d.markdown.contains("```\nSELECT * FROM t WHERE a < 3;\n```") && d.markdown.contains("`SELECT` — rows."), "{}", d.markdown);
        assert!(!d.markdown.contains("primary") && !d.markdown.contains("refentrytitle"));
        let ts = list.iter().find(|c| c.id == "typescript").unwrap();
        let md = format!("---\ntitle: Everyday Types\npermalink: /docs/handbook/2/everyday-types.html\n---\n\n{}", "Types describe the shape of values in your program. ".repeat(12));
        assert_eq!(page_doc(ts, "packages/documentation/copy/en/handbook-v2/Everyday Types.md", &md, "x").unwrap().url, "https://www.typescriptlang.org/docs/handbook/2/everyday-types.html");
        let react = list.iter().find(|c| c.id == "react").unwrap();
        let md = format!("---\ntitle: Thinking in React\n---\n\n{}", "React can change how you think about designs. ".repeat(12));
        assert_eq!(page_doc(react, "src/content/learn/thinking-in-react.md", &md, "x").unwrap().url, "https://react.dev/learn/thinking-in-react");
        let go = list.iter().find(|c| c.id == "go").unwrap();
        let md = format!("# Canceling database operations {{#timeout_cancel}}\n\n{}", "Go code can cancel a query after a timeout. ".repeat(12));
        assert_eq!(page_doc(go, "_content/doc/database/cancel-operations.md", &md, "x").unwrap().title, "Canceling database operations — Go Documentation");
    }

    #[test]
    fn macros_shortcodes_and_front_matter_are_stripped() {
        let raw = "---\ntitle: \"Array\"\nslug: Web/JavaScript/Reference/Global_Objects/Array\ntags:\n  - x\n---\n\n\
                   {{JSRef}}\nThe {{jsxref(\"Array\")}} object, see {{Glossary(\"Primitive\", \"primitives\")}}.\n\
                   {{< note >}}Keep {{< glossary_tooltip text=\"pods\" term_id=\"pod\" >}} small.{{< /note >}}\n\
                   <!-- hidden -->\n```rust\n{{#rustdoc_include ../listings/x.rs}}\n```\n<Listing number=\"1\">\n";
        let (front, body) = split_front_matter(raw);
        assert_eq!(front.iter().find(|(k, _)| k == "title").unwrap().1, "Array");
        let md = clean_markdown(body);
        assert!(md.contains("The Array object, see primitives."), "{md}");
        assert!(md.contains("Keep pods small."), "{md}");
        assert!(!md.contains("{{") && !md.contains("hidden") && !md.contains("Listing") && !md.contains("JSRef"), "{md}");
    }

    #[test]
    fn pages_come_from_the_tarball_in_turn_with_their_licence_checked() {
        let c = &parse_docs_list(LIST).unwrap()[0];
        let page = |t: &str| format!("---\ntitle: {t}\n---\n{}", words(100));
        let (a, b, d, e) = (page("Pods"), page("Nodes"), page("Run a job"), page("Skipped"));
        let files = [
            ("LICENSE", "Creative Commons Attribution 4.0 International"),
            ("content/en/docs/concepts/pods.md", a.as_str()),
            ("content/en/docs/concepts/nodes/_index.md", b.as_str()),
            ("content/en/docs/concepts/tiny.md", "---\ntitle: Tiny\n---\nToo short."),
            ("content/en/docs/tasks/job.md", d.as_str()),
            ("content/en/docs/tasks/skip/x.md", e.as_str()),
            ("content/fr/docs/concepts/pods.md", a.as_str()),
        ];
        let dir = tempfile::tempdir().unwrap();
        let tgz = dir.path().join("t.tgz");
        std::fs::write(&tgz, tarball(&files)).unwrap();
        let (docs, skipped) = pages_from_tarball(&tgz, c, "https://codeload.example/o/guide").unwrap();
        let titles: Vec<&str> = docs.iter().map(|d| d.title.as_str()).collect();
        assert_eq!(titles, ["Nodes — The Guide", "Run a job — The Guide", "Pods — The Guide"]);
        assert_eq!(skipped, 0);
        assert_eq!(docs[0].url, "https://example.org/docs/concepts/nodes/");
        assert!(docs[0].key.starts_with("docs/guide/concepts/nodes/index-") && docs[0].key.ends_with(".md"), "{}", docs[0].key);
        assert_eq!(docs[2].key, "docs/guide/concepts/pods.md");
        assert_eq!(docs[2].url, "https://example.org/docs/concepts/pods/");
        assert_eq!((docs[0].license, docs[0].revision.as_deref()), ("CC BY 4.0", Some(c.commit.as_str())));
        // A tarball whose licence file doesn't say what the list says: nothing is learned.
        std::fs::write(&tgz, tarball(&[("LICENSE", "Attribution-NonCommercial 4.0 International"), files[1]])).unwrap();
        assert!(pages_from_tarball(&tgz, c, "x").unwrap_err().contains("not learned"));
        assert!(pages_from_tarball(&dir.path().join("none"), c, "x").is_err());
    }

    #[test]
    fn bad_lists_are_refused() {
        assert!(parse_docs_list(&LIST.replace("CC BY 4.0", "CC BY-NC 4.0")).is_err());
        assert!(parse_docs_list(&LIST.replace("https://example.org", "http://example.org")).is_err());
        assert!(parse_docs_list(&LIST.replace("0123456789abcdef0123456789abcdef01234567", "main")).is_err());
    }
}
