//! HTML (`.html`, `.htm`), parsed with html5ever (via `scraper`), so entities, implied tags
//! and broken markup are handled the way a browser would.
//!
//! **Removed**: `script`, `style`, `noscript`, `template`, `nav`, `aside`, `form`, `footer`,
//! site-level `header` (a `header` inside `main`/`article` is kept: it holds the article's
//! heading), embedded/interactive elements (`iframe`, `svg`, `canvas`, `button`, `select`,
//! `textarea`, `object`, `video`, ...), elements that are `hidden`, `aria-hidden="true"` or
//! `display:none`, and elements with ARIA roles `navigation`, `banner`, `contentinfo`,
//! `complementary`, `search`, `menu` or `menubar`.
//!
//! **Boilerplate heuristics** (never applied to `html`, `body`, `main`, `article`,
//! `role="main"`, or anything that contains one of those):
//! - `id`/`class` containing `nav` (but not `unav…`, as in "unavailable"), `menu`, `sidebar`,
//!   `footer`, `breadcrumb`, `cookie`, `editsection` (wiki "[edit]" links), or the token `toc`;
//! - link-dense blocks: at least 3 links, and links make up >= 75% of the block's text
//!   (navigation bars, link lists, tables of contents).
//!
//! Boilerplate is never the bulk of a page, so an element matched by these heuristics is
//! removed only if it holds less than half of the page's text: a content wrapper such as
//! `<div class="with-sidebar">` survives. If the heuristics still leave no text at all, the
//! tag-only result is used: losing the content is worse than keeping some navigation.
//!
//! **Structure**: title from `<title>`, else the first `<h1>`. `h1`–`h6` build heading paths;
//! the first `<h1>` is left out of paths when it is the title (or `<title>` contains it, as in
//! "Page - Site"), following the Markdown convention. Block elements become paragraphs, lists
//! one item per line (`- ` / `N. `), definition lists `term: definition`, tables one row per
//! line as `cell | cell` (layout tables, i.e. tables containing tables, are read as blocks),
//! `<pre>` keeps its line breaks, `<br>` is a line break, images keep their alt text.
//! Whitespace is collapsed as a browser would.

use scraper::{ElementRef, Html, Node, Selector};

use super::util::{collapse_lines, collapse_ws, norm_key, word_count, Parsed, SectionBuilder};

pub(crate) fn parse(text: &str) -> Parsed {
    let doc = Html::parse_document(text);
    let page_title = page_title(&doc);
    let body = Selector::parse("body")
        .ok()
        .and_then(|s| doc.select(&s).next())
        .unwrap_or_else(|| doc.root_element());

    let page_chars = link_stats(body, usize::MAX).map_or(0, |s| s.chars);
    let strict = render(body, page_title.as_deref(), Some(page_chars));
    let chosen = if strict.words == 0 {
        render(body, page_title.as_deref(), None)
    } else {
        strict
    };
    Parsed {
        title: page_title.or(chosen.first_h1),
        sections: chosen.sections,
    }
}

/// Paragraphs of an HTML fragment (raw HTML inside Markdown). Headings become paragraphs;
/// only tag-based removal applies.
pub(crate) fn fragment_paragraphs(html: &str) -> Vec<String> {
    let doc = Html::parse_fragment(html);
    let mut w = Walker::new(None, None);
    w.headings_as_text = true;
    w.visit_children(doc.root_element(), Ctx::default());
    w.flush();
    w.b.finish()
        .into_iter()
        .flat_map(|s| s.text.split("\n\n").map(str::to_string).collect::<Vec<_>>())
        .collect()
}

fn page_title(doc: &Html) -> Option<String> {
    let sel = Selector::parse("head > title").ok()?;
    let t = doc.select(&sel).next()?;
    let t = collapse_ws(&t.text().collect::<String>());
    (!t.is_empty()).then_some(t)
}

struct Rendered {
    sections: Vec<crate::knowledge::Section>,
    first_h1: Option<String>,
    words: usize,
}

/// `heuristics`: `Some(visible characters on the page)` to apply the boilerplate heuristics.
fn render(body: ElementRef, page_title: Option<&str>, heuristics: Option<usize>) -> Rendered {
    let mut w = Walker::new(heuristics, page_title.map(norm_key));
    w.visit(body, Ctx::default());
    w.flush();
    let first_h1 = w.first_h1.take();
    let sections = w.b.finish();
    let words = sections.iter().map(|s| word_count(&s.text)).sum();
    Rendered {
        sections,
        first_h1,
        words,
    }
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    /// Inside `main`, `article` or `role="main"`.
    in_main: bool,
}

/// Always dropped, with everything inside.
const DROP_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "nav", "aside", "form", "head", "title", "iframe",
    "frame", "frameset", "svg", "canvas", "button", "select", "option", "textarea", "input",
    "object", "embed", "audio", "video", "map", "datalist", "link", "meta",
];

const DROP_ROLES: &[&str] = &[
    "navigation",
    "banner",
    "contentinfo",
    "complementary",
    "search",
    "menu",
    "menubar",
];

const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "html",
    "legend",
    "li",
    "main",
    "ol",
    "output",
    "p",
    "section",
    "search",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// Containers checked for link density.
const LINK_DENSITY_TAGS: &[&str] = &[
    "div", "section", "ul", "ol", "menu", "p", "table", "dl", "td", "span",
];

fn is_block(name: &str) -> bool {
    BLOCK_TAGS.contains(&name) || name.contains('-') // custom elements are usually blocks
}

fn is_main_like(el: ElementRef) -> bool {
    matches!(el.value().name(), "html" | "body" | "main" | "article")
        || el.attr("role") == Some("main")
}

/// Never removed by the boilerplate heuristics.
fn is_protected(el: ElementRef) -> bool {
    is_main_like(el) || el.descendent_elements().skip(1).any(is_main_like)
}

fn has_boilerplate_attr(el: ElementRef) -> bool {
    let mut s = String::new();
    if let Some(id) = el.attr("id") {
        s.push_str(id);
    }
    if let Some(class) = el.attr("class") {
        s.push(' ');
        s.push_str(class);
    }
    if s.trim().is_empty() {
        return false;
    }
    let s = s.to_ascii_lowercase();
    if [
        "menu",
        "sidebar",
        "footer",
        "breadcrumb",
        "cookie",
        "editsection",
    ]
    .iter()
    .any(|k| s.contains(k))
    {
        return true;
    }
    if s.match_indices("nav").any(|(i, _)| !s[..i].ends_with('u')) {
        return true;
    }
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| t == "toc")
}

#[derive(Default)]
struct LinkStats {
    chars: usize,
    link_chars: usize,
    links: usize,
}

/// Visible-character counts for link density; `None` if the block has more than `budget`
/// characters (big blocks are content, and this keeps the check cheap).
fn link_stats(el: ElementRef, budget: usize) -> Option<LinkStats> {
    fn acc(el: ElementRef, in_link: bool, st: &mut LinkStats, budget: usize) -> bool {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => {
                    let n = t.chars().filter(|c| !c.is_whitespace()).count();
                    st.chars += n;
                    if in_link {
                        st.link_chars += n;
                    }
                    if st.chars > budget {
                        return false;
                    }
                }
                Node::Element(e) => {
                    if DROP_TAGS.contains(&e.name()) {
                        continue;
                    }
                    let Some(c) = ElementRef::wrap(child) else {
                        continue;
                    };
                    let is_link = e.name() == "a";
                    if is_link {
                        st.links += 1;
                    }
                    if !acc(c, in_link || is_link, st, budget) {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }
    let mut st = LinkStats::default();
    acc(el, false, &mut st, budget).then_some(st)
}

struct Walker {
    b: SectionBuilder,
    inline: String,
    /// `Some(visible characters on the page)`: apply the class/id and link-density heuristics.
    heuristics: Option<usize>,
    /// `norm_key` of `<title>`; `None` means the first `<h1>` is the title.
    title_key: Option<String>,
    first_h1: Option<String>,
    headings_as_text: bool,
}

impl Walker {
    fn new(heuristics: Option<usize>, title_key: Option<String>) -> Self {
        Walker {
            b: SectionBuilder::new(),
            inline: String::new(),
            heuristics,
            title_key,
            first_h1: None,
            headings_as_text: false,
        }
    }

    fn flush(&mut self) {
        let t = collapse_lines(&self.inline);
        self.inline.clear();
        self.b.paragraph(&t);
    }

    fn skip(&self, el: ElementRef, ctx: Ctx) -> bool {
        let e = el.value();
        let name = e.name();
        if DROP_TAGS.contains(&name) || name == "footer" || (name == "header" && !ctx.in_main) {
            return true;
        }
        if e.attr("hidden").is_some() || e.attr("aria-hidden") == Some("true") {
            return true;
        }
        if let Some(style) = e.attr("style") {
            let s: String = style
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            if s.contains("display:none") || s.contains("visibility:hidden") {
                return true;
            }
        }
        if let Some(role) = e.attr("role") {
            if DROP_ROLES.contains(&role.trim().to_ascii_lowercase().as_str()) {
                return true;
            }
        }
        let Some(page_chars) = self.heuristics else {
            return false;
        };
        // Boilerplate is small: never remove an element holding half the page's text or more.
        let small = page_chars / 2;
        let hit = if has_boilerplate_attr(el) {
            link_stats(el, small).is_some()
        } else {
            LINK_DENSITY_TAGS.contains(&name)
                && link_stats(el, small.min(2000))
                    .is_some_and(|st| st.links >= 3 && st.link_chars * 4 >= st.chars * 3)
        };
        hit && !is_protected(el)
    }

    fn push_text(&mut self, t: &str) {
        for c in t.chars() {
            if c.is_whitespace() {
                if !self.inline.ends_with([' ', '\n']) && !self.inline.is_empty() {
                    self.inline.push(' ');
                }
            } else {
                self.inline.push(c);
            }
        }
    }

    fn visit_children(&mut self, el: ElementRef, ctx: Ctx) {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => self.push_text(t),
                Node::Element(_) => {
                    if let Some(c) = ElementRef::wrap(child) {
                        self.visit(c, ctx);
                    }
                }
                _ => {}
            }
        }
    }

    fn visit(&mut self, el: ElementRef, ctx: Ctx) {
        if self.skip(el, ctx) {
            return;
        }
        let name = el.value().name();
        let ctx = Ctx {
            in_main: ctx.in_main
                || matches!(name, "main" | "article")
                || el.attr("role") == Some("main"),
        };
        match name {
            "br" => self.inline.push('\n'),
            "img" | "area" => {
                if let Some(alt) = el.attr("alt").map(collapse_ws).filter(|a| !a.is_empty()) {
                    self.push_text(" ");
                    self.push_text(&alt);
                    self.push_text(" ");
                }
            }
            "hr" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.heading(el, ctx),
            "ul" | "ol" | "menu" => {
                self.flush();
                let mut lines = Vec::new();
                self.list_lines(el, 0, &mut lines, ctx);
                self.b.paragraph(&lines.join("\n"));
            }
            "dl" => {
                self.flush();
                let lines = self.dl_lines(el, ctx);
                self.b.paragraph(&lines.join("\n"));
            }
            "table" => self.table(el, ctx),
            "pre" => {
                self.flush();
                let mut raw = String::new();
                self.raw_text(el, ctx, &mut raw);
                let lines: Vec<&str> = raw
                    .lines()
                    .map(str::trim_end)
                    .filter(|l| !l.trim().is_empty())
                    .collect();
                self.b.paragraph(&lines.join("\n"));
            }
            n if is_block(n) => {
                self.flush();
                self.visit_children(el, ctx);
                self.flush();
            }
            _ => self.visit_children(el, ctx),
        }
    }

    fn heading(&mut self, el: ElementRef, ctx: Ctx) {
        self.flush();
        let text = self.inline_text(el, ctx);
        if text.is_empty() {
            return;
        }
        if self.headings_as_text {
            self.b.paragraph(&text);
            return;
        }
        let level: u32 = el.value().name()[1..].parse().unwrap_or(6);
        if level == 1 && self.first_h1.is_none() {
            self.first_h1 = Some(text.clone());
            let key = norm_key(&text);
            let is_title = match &self.title_key {
                None => true,
                Some(t) => {
                    !key.is_empty() && (*t == key || format!(" {t} ").contains(&format!(" {key} ")))
                }
            };
            if is_title {
                self.b.root();
                return;
            }
        }
        self.b.heading(level, &text);
    }

    /// The collapsed text of an element, with the removal rules applied.
    fn inline_text(&self, el: ElementRef, ctx: Ctx) -> String {
        let mut out = String::new();
        self.collect_inline(el, ctx, &mut out);
        collapse_ws(&out)
    }

    fn collect_inline(&self, el: ElementRef, ctx: Ctx, out: &mut String) {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => {
                    let Some(c) = ElementRef::wrap(child) else {
                        continue;
                    };
                    if self.skip(c, ctx) {
                        continue;
                    }
                    match e.name() {
                        "br" => out.push(' '),
                        "img" | "area" => {
                            if let Some(alt) = e.attr("alt") {
                                out.push(' ');
                                out.push_str(alt);
                                out.push(' ');
                            }
                        }
                        n if is_block(n)
                            || matches!(n, "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre") =>
                        {
                            out.push(' ');
                            self.collect_inline(c, ctx, out);
                            out.push(' ');
                        }
                        _ => self.collect_inline(c, ctx, out),
                    }
                }
                _ => {}
            }
        }
    }

    fn raw_text(&self, el: ElementRef, ctx: Ctx, out: &mut String) {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => {
                    let Some(c) = ElementRef::wrap(child) else {
                        continue;
                    };
                    if self.skip(c, ctx) {
                        continue;
                    }
                    if e.name() == "br" {
                        out.push('\n');
                    } else {
                        self.raw_text(c, ctx, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn list_lines(&self, list: ElementRef, depth: usize, lines: &mut Vec<String>, ctx: Ctx) {
        let ordered = list.value().name() == "ol";
        let mut n: i64 = list
            .attr("start")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1);
        let indent = "  ".repeat(depth);
        for item in list.child_elements() {
            if self.skip(item, ctx) {
                continue;
            }
            if matches!(item.value().name(), "ul" | "ol") {
                self.list_lines(item, depth + 1, lines, ctx);
                continue;
            }
            let mut text = String::new();
            let mut nested = Vec::new();
            for child in item.children() {
                match child.value() {
                    Node::Text(t) => text.push_str(t),
                    Node::Element(e) => {
                        let Some(c) = ElementRef::wrap(child) else {
                            continue;
                        };
                        if self.skip(c, ctx) {
                            continue;
                        }
                        if matches!(e.name(), "ul" | "ol" | "menu") {
                            nested.push(c);
                        } else {
                            text.push(' ');
                            self.collect_inline_wrapper(c, ctx, &mut text);
                            text.push(' ');
                        }
                    }
                    _ => {}
                }
            }
            let text = collapse_ws(&text);
            if !text.is_empty() {
                let marker = if ordered {
                    format!("{n}. ")
                } else {
                    "- ".to_string()
                };
                lines.push(format!("{indent}{marker}{text}"));
            }
            n += 1;
            for sub in nested {
                self.list_lines(sub, depth + 1, lines, ctx);
            }
        }
    }

    /// `collect_inline` for an element itself (not just its children).
    fn collect_inline_wrapper(&self, el: ElementRef, ctx: Ctx, out: &mut String) {
        match el.value().name() {
            "br" => out.push(' '),
            "img" | "area" => {
                if let Some(alt) = el.attr("alt") {
                    out.push_str(alt);
                }
            }
            _ => self.collect_inline(el, ctx, out),
        }
    }

    fn dl_lines(&self, dl: ElementRef, ctx: Ctx) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut after_dt = false;
        let mut dds = 0;
        let mut entries = Vec::new();
        for c in dl.child_elements() {
            if c.value().name() == "div" {
                entries.extend(c.child_elements());
            } else {
                entries.push(c);
            }
        }
        for c in entries {
            if self.skip(c, ctx) {
                continue;
            }
            let text = self.inline_text(c, ctx);
            if text.is_empty() {
                continue;
            }
            match c.value().name() {
                "dt" => {
                    lines.push(text);
                    after_dt = true;
                    dds = 0;
                }
                "dd" if after_dt => {
                    let l = lines.last_mut().expect("dt pushed a line");
                    l.push_str(if dds == 0 { ": " } else { "; " });
                    l.push_str(&text);
                    dds += 1;
                }
                _ => {
                    lines.push(text);
                    after_dt = false;
                }
            }
        }
        lines
    }

    fn table(&mut self, table: ElementRef, ctx: Ctx) {
        self.flush();
        let layout = table.attr("role") == Some("presentation")
            || table
                .descendent_elements()
                .skip(1)
                .any(|e| e.value().name() == "table");
        if layout {
            self.visit_children(table, ctx);
            self.flush();
            return;
        }
        let mut rows = Vec::new();
        let mut trs = Vec::new();
        for c in table.child_elements() {
            match c.value().name() {
                "caption" => {
                    let t = self.inline_text(c, ctx);
                    if !t.is_empty() {
                        rows.push(t);
                    }
                }
                "tr" => trs.push(c),
                "thead" | "tbody" | "tfoot" => {
                    trs.extend(c.child_elements().filter(|r| r.value().name() == "tr"))
                }
                _ => {}
            }
        }
        for tr in trs {
            if self.skip(tr, ctx) {
                continue;
            }
            let cells: Vec<String> = tr
                .child_elements()
                .filter(|c| matches!(c.value().name(), "td" | "th") && !self.skip(*c, ctx))
                .map(|c| self.inline_text(c, ctx))
                .collect();
            if cells.iter().any(|c| !c.is_empty()) {
                rows.push(cells.join(" | "));
            }
        }
        self.b.paragraph(&rows.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(p: &Parsed) -> Vec<Vec<String>> {
        p.sections.iter().map(|s| s.heading_path.clone()).collect()
    }

    fn all_text(p: &Parsed) -> String {
        p.sections
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    #[test]
    fn removes_navigation_noise_and_keeps_content() {
        let html = r#"<!DOCTYPE html><html><head><title>Widgets - Acme Wiki</title>
<style>.x { color: red }</style><script>var tracking = 1;</script></head>
<body>
<div id="top-bar"><a href="/">Home</a> | <a href="/a">About</a> | <a href="/b">Blog</a> | <a href="/c">Contact</a></div>
<nav><a href="/">Main navigation link</a></nav>
<div class="sidebar"><p>Sidebar promo text</p></div>
<div class="cookie-banner">We use cookies</div>
<main>
<h1>Widgets</h1>
<div class="breadcrumbs">Home &gt; Products &gt; Widgets</div>
<p>Widgets are &amp; always will be <b>great</b>.</p>
<h2>Sizes <span class="mw-editsection">[<a href="/edit">edit</a>]</span></h2>
<p>Small is 10&nbsp;cm.<br>Large is 30 cm.</p>
</main>
<footer><p>Copyright Acme</p></footer>
<div class="printfooter">Retrieved from somewhere</div>
</body></html>"#;
        let p = parse(html);
        assert_eq!(p.title.as_deref(), Some("Widgets - Acme Wiki"));
        assert_eq!(paths(&p), vec![vec![], vec!["Sizes".to_string()]]);
        let t = all_text(&p);
        assert!(t.contains("Widgets are & always will be great."), "{t}");
        assert!(t.contains("Small is 10 cm.\nLarge is 30 cm."), "{t}");
        for noise in [
            "tracking",
            "color",
            "Home",
            "Main navigation",
            "Sidebar",
            "cookies",
            "Products",
            "Copyright",
            "Retrieved",
            "edit",
        ] {
            assert!(!t.contains(noise), "{noise:?} leaked into {t:?}");
        }
    }

    #[test]
    fn lists_tables_and_definition_lists() {
        let html = "<html><body>\
<ol start=\"3\"><li>Three <b>bold</b></li><li>Four<ul><li>sub</li></ul></li></ol>\
<table><thead><tr><th>Code</th><th>Meaning</th></tr></thead>\
<tbody><tr><td>E1</td><td>Bad <i>input</i></td></tr></tbody></table>\
<dl><dt>KST-400</dt><dd>Malformed request</dd><dt>KST-401</dt><dd>Bad signature</dd><dd>Check the key</dd></dl>\
</body></html>";
        let p = parse(html);
        let paras: Vec<&str> = p.sections[0].text.split("\n\n").collect();
        assert_eq!(paras[0], "3. Three bold\n4. Four\n  - sub");
        assert_eq!(paras[1], "Code | Meaning\nE1 | Bad input");
        assert_eq!(
            paras[2],
            "KST-400: Malformed request\nKST-401: Bad signature; Check the key"
        );
    }

    #[test]
    fn title_falls_back_to_h1_and_h1_is_not_in_paths() {
        let p = parse(
            "<html><body><h1>Only Heading</h1><p>Intro.</p><h2>Part</h2><p>More.</p></body></html>",
        );
        assert_eq!(p.title.as_deref(), Some("Only Heading"));
        assert_eq!(paths(&p), vec![vec![], vec!["Part".to_string()]]);
    }

    #[test]
    fn h1_unrelated_to_title_stays_in_paths() {
        let p = parse("<html><head><title>Site</title></head><body><h1>Chapter</h1><p>Text.</p></body></html>");
        assert_eq!(paths(&p), vec![vec!["Chapter".to_string()]]);
    }

    #[test]
    fn content_inside_sidebar_class_is_recovered() {
        let body = "Real content sentence number one goes here. ".repeat(10);
        let html = format!(
            "<html><body><div class=\"layout-with-sidebar\"><p>{body}</p></div></body></html>"
        );
        let p = parse(&html);
        assert!(all_text(&p).contains("Real content sentence number one"));
    }

    #[test]
    fn unavailable_is_not_nav() {
        let p = parse(
            "<html><body><p class=\"status-unavailable\">Service is down today.</p></body></html>",
        );
        assert_eq!(all_text(&p), "Service is down today.");
    }

    #[test]
    fn header_inside_article_is_kept() {
        let p = parse(
            "<html><body><header>Site name</header><article><header><h1>Post</h1><p>By Ann</p></header><p>Body.</p></article></body></html>",
        );
        assert_eq!(p.title.as_deref(), Some("Post"));
        let t = all_text(&p);
        assert!(
            t.contains("By Ann") && t.contains("Body.") && !t.contains("Site name"),
            "{t}"
        );
    }

    #[test]
    fn pre_keeps_lines_and_hidden_is_dropped() {
        let p = parse("<html><body><pre>line one\n  line two</pre><p hidden>secret</p><p style=\"display: none\">gone</p></body></html>");
        assert_eq!(all_text(&p), "line one\n  line two");
    }

    #[test]
    fn fragments_reduce_to_text() {
        assert_eq!(
            fragment_paragraphs("<div><h2>Note</h2><p>A &lt; B</p><script>x()</script></div>"),
            vec!["Note".to_string(), "A < B".to_string()]
        );
    }
}
