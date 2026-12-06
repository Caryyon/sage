//! HTML (`.html`, `.htm`), parsed with html5ever (via `scraper`), so entities, implied tags
//! and broken markup are handled the way a browser would.
//!
//! **Removed**: `script`, `style`, `noscript`, `template`, `nav`, `aside`, `footer`, a page
//! banner `header` (one not inside `main`, `article`, `section`, `aside` or `nav`; those hold a
//! heading and intro), embedded/interactive elements (`iframe`, `svg`, `canvas`, `select`,
//! `textarea`, `input`, `object`, `video`, ...), elements that are `hidden`, `aria-hidden="true"`
//! or `display:none`, and elements with ARIA roles `navigation`, `banner`, `contentinfo`,
//! `complementary`, `search`, `menu` or `menubar`. Kept on purpose: a `form` (ASP.NET and
//! SharePoint wrap the whole page in one; its controls are dropped anyway), the text of a
//! `button` that toggles something (`aria-expanded`/`aria-controls`/`data-bs-toggle`) or sits
//! in a heading (accordion questions), and `hidden` panels that a control reveals
//! (`role="tabpanel"`/`"region"`, an id some `aria-controls` names, `hidden="until-found"`).
//!
//! **Boilerplate heuristics** (never applied to `html`, `body`, `main`, `article`,
//! `role="main"`, or anything that contains one of those):
//! - a class (or, except on sections and headings, whose ids are generated from the heading
//!   text, an id) that names navigation, menus, sidebars, footers, breadcrumbs, cookie banners,
//!   ads or wiki "[edit]" links: a whole token like `nav`, `sidebar`, `toc`, `adsbygoogle`, or
//!   a hyphenated one whose first or last part is such a word (`site-footer`, `main-menu`,
//!   `sidebar-left`, `ad-slot`), but not WordPress taxonomy or state classes (`category-cookies`,
//!   `has-sidenav`, `with-sidebar`) or words that merely contain one (`bg-navy`,
//!   `status-unavailable`). `menu` counts only as a whole token or a last part
//!   (`main-menu`), so a restaurant's `menu-section` is content;
//! - link-dense blocks: at least 3 links, and links make up >= 75% of the block's text
//!   (navigation bars, link lists, tables of contents);
//! - a `form` holding little of the page (a search or login box).
//!
//! Boilerplate is never the bulk of a page, so an element matched by these heuristics is
//! removed only if it holds less than half of the page's visible text (text outside footers,
//! banners and hidden elements): a content wrapper such as `<div class="with-sidebar">`
//! survives. If the heuristics leave less than a quarter of what the tag rules alone keep,
//! the tag-only result is used: losing the content is worse than keeping some navigation.
//!
//! **Structure**: title from `<title>`, else the first `<h1>`. `h1`–`h6` build heading paths;
//! the first `<h1>` is left out of paths when it is the title (or `<title>` contains it, as in
//! "Page - Site"), following the Markdown convention. Block elements become paragraphs, lists
//! one item per line (`- ` / `N. `), definition lists `term: definition`, tables one row per
//! line as `cell | cell` (layout tables, i.e. tables containing tables, are read as blocks),
//! `<pre>` keeps its line breaks, `<br>` is a line break, images keep their alt text.
//! Whitespace is collapsed as a browser would.
//!
//! **Depth**: nesting deeper than [`MAX_DEPTH`] elements (broken exports with thousands of
//! unclosed tags) is read as flat text, without recursion, so it can't overflow the stack.

use std::collections::HashSet;

use scraper::{ElementRef, Html, Node, Selector};

use super::util::{collapse_lines, collapse_ws, norm_key, word_count, Parsed, SectionBuilder};

/// Elements nested deeper than this are read as flat text.
pub(crate) const MAX_DEPTH: usize = 256;

/// Elements a link-density check looks at before calling a block "big" (content).
const STAT_NODE_BUDGET: usize = 20_000;

pub(crate) fn parse(text: &str) -> Parsed {
    let doc = Html::parse_document(text);
    let page_title = page_title(&doc);
    let body = Selector::parse("body")
        .ok()
        .and_then(|s| doc.select(&s).next())
        .unwrap_or_else(|| doc.root_element());
    // Ids that a control reveals: `hidden` panels with these ids are content (accordions).
    let controlled: HashSet<String> = Selector::parse("[aria-controls]")
        .ok()
        .map(|sel| {
            doc.select(&sel)
                .filter_map(|e| e.attr("aria-controls"))
                .flat_map(|v| v.split_whitespace().map(str::to_string).collect::<Vec<_>>())
                .collect()
        })
        .unwrap_or_default();

    let page_chars = visible_chars(body);
    let strict = render(body, page_title.as_deref(), Some(page_chars), &controlled);
    let tag_only = render(body, page_title.as_deref(), None, &controlled);
    // The heuristics remove boilerplate, which is rarely most of a page: if they removed more
    // than three quarters of the text, they hit content.
    let chosen = if strict.words * 4 < tag_only.words { tag_only } else { strict };
    Parsed {
        title: page_title.or(chosen.first_h1),
        sections: chosen.sections,
    }
}

/// Paragraphs of an HTML fragment (raw HTML inside Markdown). Headings become paragraphs;
/// only tag-based removal applies.
pub(crate) fn fragment_paragraphs(html: &str) -> Vec<String> {
    let doc = Html::parse_fragment(html);
    let controlled = HashSet::new();
    let mut w = Walker::new(None, None, &controlled);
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
fn render(body: ElementRef, page_title: Option<&str>, heuristics: Option<usize>, controlled: &HashSet<String>) -> Rendered {
    let mut w = Walker::new(heuristics, page_title.map(norm_key), controlled);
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
    /// Inside `section`, `article`, `aside`, `nav` or `main`: a `header` here is a section's
    /// heading and intro, not the page banner.
    in_section: bool,
    /// Inside `h1`–`h6`.
    in_heading: bool,
    /// Element nesting depth.
    depth: usize,
}

impl Ctx {
    fn enter(self, el: ElementRef) -> Ctx {
        let name = el.value().name();
        let main = matches!(name, "main" | "article") || el.attr("role") == Some("main");
        Ctx {
            in_main: self.in_main || main,
            in_section: self.in_section || main || matches!(name, "section" | "aside" | "nav"),
            in_heading: self.in_heading || matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"),
            depth: self.depth + 1,
        }
    }
}

/// Always dropped, with everything inside. (`button` is dropped unless it holds content; see
/// `Walker::skip`.)
const DROP_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "nav", "aside", "head", "title", "iframe",
    "frame", "frameset", "svg", "canvas", "select", "option", "textarea", "input",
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
    "form",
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

/// Whole class tokens that mark boilerplate.
const BOILERPLATE_TOKENS: &[&str] = &[
    "nav", "navbar", "navigation", "sidenav", "subnav", "menu", "menubar", "sidebar", "footer",
    "breadcrumb", "breadcrumbs", "toc", "editsection", "cookieconsent", "cookiebanner",
    "adsbygoogle", "advert", "adverts", "advertisement", "advertising", "sponsored",
];

/// Parts of hyphenated tokens that mark boilerplate when they come first or last
/// (`site-footer`, `main-menu`, `sidebar-left`, `ad-slot`, `cookie-banner`).
const BOILERPLATE_PARTS: &[&str] = &[
    "nav", "navbar", "navigation", "sidenav", "menu", "menubar", "sidebar", "footer",
    "breadcrumb", "breadcrumbs", "toc", "editsection", "ad", "ads", "advert", "advertisement",
    "sponsor", "sponsored", "cookie", "cookies", "consent",
];

/// Prefixes of classes that describe the content, not the element's role: WordPress taxonomy
/// classes (`category-cookies`, `tag-navigation`) and state classes (`has-sidenav`).
const CONTENT_CLASS_PREFIXES: &[&str] = &[
    "category", "tag", "post", "type", "format", "has", "with", "no", "is", "page", "single",
    "term", "taxonomy", "bg", "text", "color",
];

/// "menu" is a navigation menu, but a restaurant's too: only as a whole token or a last part.
const LEADING_PART_EXCEPTIONS: &[&str] = &["menu", "menubar", "cookie", "cookies", "consent", "ad", "ads"];

fn is_boilerplate_token(token: &str) -> bool {
    let t = token.to_ascii_lowercase();
    if BOILERPLATE_TOKENS.contains(&t.as_str()) {
        return true;
    }
    let parts: Vec<&str> = t.split(['-', '_']).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        // One word glued from two: "printfooter", "leftsidebar", "topnavbar".
        const GLUED: &[&str] = &["footer", "sidebar", "navbar", "navigation", "breadcrumb", "breadcrumbs", "menubar"];
        return GLUED.iter().any(|g| t.len() > g.len() && (t.ends_with(g) || t.starts_with(g)));
    }
    if CONTENT_CLASS_PREFIXES.contains(&parts[0]) {
        return false;
    }
    let first = parts[0];
    let last = parts[parts.len() - 1];
    if BOILERPLATE_PARTS.contains(&last) && !matches!(last, "cookie" | "cookies" | "consent" | "ad" | "ads") {
        return true;
    }
    // cookie-banner, cookie-consent, ad-slot, ads-container, sidebar-left, nav-tabs
    if BOILERPLATE_PARTS.contains(&first) && !LEADING_PART_EXCEPTIONS.contains(&first) {
        return true;
    }
    if matches!(first, "cookie" | "cookies") && parts.iter().any(|p| matches!(*p, "banner" | "consent" | "notice" | "bar" | "popup" | "law" | "modal")) {
        return true;
    }
    if matches!(first, "ad" | "ads") && parts.iter().any(|p| matches!(*p, "slot" | "unit" | "container" | "wrapper" | "banner" | "box" | "block" | "space" | "zone" | "placeholder" | "leaderboard")) {
        return true;
    }
    if matches!(last, "ad" | "ads") && parts.len() == 2 && matches!(first, "banner" | "sidebar" | "header" | "footer" | "inline" | "top" | "bottom" | "sticky" | "google" | "display") {
        return true;
    }
    false
}

fn has_boilerplate_attr(el: ElementRef) -> bool {
    let name = el.value().name();
    // Sections' and headings' ids are generated from their heading ("navigation-menus").
    let id_counts = !matches!(name, "section" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "article" | "main");
    if id_counts && el.attr("id").is_some_and(|id| id.split_whitespace().any(is_boilerplate_token)) {
        return true;
    }
    el.attr("class").is_some_and(|c| c.split_whitespace().any(is_boilerplate_token))
}

#[derive(Default)]
struct LinkStats {
    chars: usize,
    link_chars: usize,
    links: usize,
}

/// Visible-character counts for link density; `None` if the block has more than `budget`
/// characters or [`STAT_NODE_BUDGET`] nodes (big blocks are content, and this keeps the check
/// cheap). Iterative, so any nesting depth is fine.
fn link_stats(el: ElementRef, budget: usize) -> Option<LinkStats> {
    text_stats(el, budget, Some(STAT_NODE_BUDGET), false)
}

/// Characters of the page's visible text: what the tag rules keep, outside footers, page
/// banners, hidden elements and dropped roles.
fn visible_chars(body: ElementRef) -> usize {
    text_stats(body, usize::MAX, None, true).map_or(0, |s| s.chars)
}

fn text_stats(root: ElementRef, budget: usize, node_budget: Option<usize>, visible_only: bool) -> Option<LinkStats> {
    let mut st = LinkStats::default();
    let mut nodes = 0usize;
    // (node, inside a link, inside a section-like element)
    let mut stack: Vec<_> = root.children().rev().map(|c| (c, false, false)).collect();
    while let Some((node, in_link, in_section)) = stack.pop() {
        nodes += 1;
        if node_budget.is_some_and(|b| nodes > b) {
            return None;
        }
        match node.value() {
            Node::Text(t) => {
                let n = t.chars().filter(|c| !c.is_whitespace()).count();
                st.chars += n;
                if in_link {
                    st.link_chars += n;
                }
                if st.chars > budget {
                    return None;
                }
            }
            Node::Element(e) => {
                let name = e.name();
                if DROP_TAGS.contains(&name) || name == "button" {
                    continue;
                }
                if visible_only {
                    let hidden = e.attr("hidden").is_some()
                        || e.attr("aria-hidden") == Some("true")
                        || e.attr("role").is_some_and(|r| DROP_ROLES.contains(&r.trim().to_ascii_lowercase().as_str()));
                    if hidden || name == "footer" || (name == "header" && !in_section) {
                        continue;
                    }
                }
                let is_link = name == "a";
                if is_link {
                    st.links += 1;
                }
                let section = in_section || matches!(name, "main" | "article" | "section" | "aside");
                for c in node.children().rev() {
                    stack.push((c, in_link || is_link, section));
                }
            }
            _ => {}
        }
    }
    Some(st)
}

/// The text under `el`, flattened (no structure), skipping what the tag rules drop. For
/// subtrees nested deeper than [`MAX_DEPTH`].
fn flat_text(el: ElementRef, out: &mut String) {
    let mut stack: Vec<_> = el.children().rev().collect();
    while let Some(node) = stack.pop() {
        match node.value() {
            Node::Text(t) => {
                out.push_str(t);
            }
            Node::Element(e) => {
                if DROP_TAGS.contains(&e.name()) || e.name() == "button" {
                    continue;
                }
                if is_block(e.name()) || e.name() == "br" {
                    out.push(' ');
                }
                stack.extend(node.children().rev());
            }
            _ => {}
        }
    }
}

struct Walker<'c> {
    b: SectionBuilder,
    inline: String,
    /// `Some(visible characters on the page)`: apply the class/id and link-density heuristics.
    heuristics: Option<usize>,
    /// `norm_key` of `<title>`; `None` means the first `<h1>` is the title.
    title_key: Option<String>,
    first_h1: Option<String>,
    headings_as_text: bool,
    /// Ids named by some `aria-controls`.
    controlled: &'c HashSet<String>,
}

impl<'c> Walker<'c> {
    fn new(heuristics: Option<usize>, title_key: Option<String>, controlled: &'c HashSet<String>) -> Self {
        Walker {
            b: SectionBuilder::new(),
            inline: String::new(),
            heuristics,
            title_key,
            first_h1: None,
            headings_as_text: false,
            controlled,
        }
    }

    /// A `hidden` element that is content: a tab or accordion panel some control reveals.
    fn revealable(&self, el: ElementRef) -> bool {
        let e = el.value();
        e.attr("hidden").is_some_and(|h| h.eq_ignore_ascii_case("until-found"))
            || e.attr("role").is_some_and(|r| matches!(r.trim().to_ascii_lowercase().as_str(), "tabpanel" | "region"))
            || e.attr("id").is_some_and(|id| self.controlled.contains(id))
    }

    fn flush(&mut self) {
        let t = collapse_lines(&self.inline);
        self.inline.clear();
        self.b.paragraph(&t);
    }

    fn skip(&self, el: ElementRef, ctx: Ctx) -> bool {
        let e = el.value();
        let name = e.name();
        if DROP_TAGS.contains(&name) || name == "footer" || (name == "header" && !ctx.in_section) {
            return true;
        }
        if name == "button" {
            // An accordion's question (`<h2><button aria-expanded>Q</button></h2>`) is
            // content; a plain control's label isn't.
            let toggles = ["aria-expanded", "aria-controls", "data-bs-toggle", "data-toggle"].iter().any(|a| e.attr(a).is_some());
            if !(toggles || ctx.in_heading) {
                return true;
            }
        }
        if (e.attr("hidden").is_some() && !self.revealable(el)) || e.attr("aria-hidden") == Some("true") {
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
        let hit = if name == "form" || has_boilerplate_attr(el) {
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
        if ctx.depth > MAX_DEPTH {
            let mut t = String::new();
            flat_text(el, &mut t);
            self.push_text(&t);
            return;
        }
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
        let ctx = ctx.enter(el);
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
        if ctx.depth > MAX_DEPTH {
            flat_text(el, out);
            return;
        }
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
                            self.collect_inline(c, ctx.enter(c), out);
                            out.push(' ');
                        }
                        _ => self.collect_inline(c, ctx.enter(c), out),
                    }
                }
                _ => {}
            }
        }
    }

    fn raw_text(&self, el: ElementRef, ctx: Ctx, out: &mut String) {
        if ctx.depth > MAX_DEPTH {
            flat_text(el, out);
            return;
        }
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
                        self.raw_text(c, ctx.enter(c), out);
                    }
                }
                _ => {}
            }
        }
    }

    fn list_lines(&self, list: ElementRef, depth: usize, lines: &mut Vec<String>, ctx: Ctx) {
        if ctx.depth > MAX_DEPTH {
            let mut t = String::new();
            flat_text(list, &mut t);
            let t = collapse_ws(&t);
            if !t.is_empty() {
                lines.push(format!("{}- {t}", "  ".repeat(depth.min(8))));
            }
            return;
        }
        let ctx = ctx.enter(list);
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
    fn a_form_wrapping_the_whole_page_is_content_but_a_search_box_is_not() {
        let html = "<html><head><title>Permit Applications - City of Springfield</title></head><body>\
<form id=\"aspnetForm\" method=\"post\" action=\"./permits.aspx\"><input type=\"hidden\" name=\"__VIEWSTATE\" value=\"x\">\
<h1>Permit Applications</h1><p>A garage permit costs 85 dollars and needs form B-12 with a site plan.</p>\
<p>The Planning Office processes applications within ten working days.</p>\
</form></body></html>";
        let t = all_text(&parse(html));
        assert!(t.contains("garage permit costs 85 dollars") && t.contains("ten working days"), "{t}");
        let html = "<html><body><form class=\"site-search\"><label>Search the site</label><input name=\"q\"><button>Go</button></form>\
<p>A garage permit costs 85 dollars and needs form B-12 with a site plan.</p>\
<p>The Planning Office processes applications within ten working days.</p></body></html>";
        let t = all_text(&parse(html));
        assert!(t.contains("garage permit costs 85 dollars"), "{t}");
        assert!(!t.contains("Search the site"), "{t}");
    }

    #[test]
    fn content_classes_that_contain_boilerplate_words_are_kept() {
        let recipe = "Brown the butter and chill the dough overnight before baking the cookies at 180 degrees.";
        let html = format!(
            "<html><body><div class=\"site\"><div id=\"content\">\
<div class=\"post-12 post type-post status-publish category-cookies tag-baking\"><h1 class=\"entry-title\">Brown Butter Cookies</h1><p>{recipe}</p></div>\
<div class=\"col-md-9 docs-content has-sidenav\"><h2>Install</h2><p>Run the installer with the default options and restart.</p></div>\
<section class=\"menu-section\"><h2>Mains</h2><p>Slow-roasted lamb shoulder with rosemary potatoes.</p></section>\
<div class=\"plan bg-navy\"><h2>Enterprise</h2><p>Enterprise includes single sign-on and a named contact.</p></div>\
</div><div class=\"sidebar\"><p>About me</p></div><div class=\"site-footer\"><p>Lots of footer text about the site.</p></div></div></body></html>"
        );
        let t = all_text(&parse(&html));
        for keep in [recipe, "default options", "lamb shoulder", "single sign-on"] {
            assert!(t.contains(keep), "{keep:?} lost from {t:?}");
        }
        assert!(!t.contains("About me") && !t.contains("footer text"), "{t}");
    }

    #[test]
    fn generated_section_ids_inside_main_do_not_remove_sections() {
        let html = "<html><body><div class=\"body\" role=\"main\"><h1>Installation</h1>\
<section id=\"navigation-menus\"><h2>Navigation menus</h2><p>Menus are configured in the theme file.</p></section>\
<section id=\"session-cookies\"><h2>Session cookies</h2><p>Sessions expire after thirty minutes.</p></section>\
<section id=\"footer-widgets\"><h2>Footer widgets</h2><p>Widgets take a title and a body.</p></section>\
</div></body></html>";
        let t = all_text(&parse(html));
        for keep in ["theme file", "thirty minutes", "title and a body"] {
            assert!(t.contains(keep), "{keep:?} lost from {t:?}");
        }
    }

    #[test]
    fn accordions_keep_their_questions_and_collapsed_answers() {
        let html = "<html><body><main><h1>FAQ</h1>\
<h2><button aria-expanded=\"true\" aria-controls=\"p1\">Can I get a refund after cancelling?</button></h2>\
<div id=\"p1\"><p>Yes, within 14 days of the charge we refund it in full.</p></div>\
<h2><button aria-expanded=\"false\" aria-controls=\"p2\">What payment methods do you accept?</button></h2>\
<div id=\"p2\" hidden><p>Visa, Mastercard and SEPA transfers.</p></div>\
<div role=\"tabpanel\" hidden><p>On Windows, run setup.exe as an administrator.</p></div>\
<h2 class=\"accordion-header\"><button class=\"accordion-button\" data-bs-toggle=\"collapse\">Do you ship lithium batteries?</button></h2>\
<div class=\"accordion-collapse collapse\"><div class=\"accordion-body\">No, carriers refuse them.</div></div>\
<p hidden>Internal draft note.</p><button type=\"submit\">Send</button>\
</main></body></html>";
        let p = parse(html);
        let headings: Vec<String> = p.sections.iter().filter_map(|s| s.heading_path.last().cloned()).collect();
        assert!(headings.contains(&"Can I get a refund after cancelling?".to_string()), "{headings:?}");
        assert!(headings.contains(&"Do you ship lithium batteries?".to_string()), "{headings:?}");
        let t = all_text(&p);
        for keep in ["within 14 days", "SEPA transfers", "setup.exe", "carriers refuse them"] {
            assert!(t.contains(keep), "{keep:?} lost from {t:?}");
        }
        assert!(!t.contains("Internal draft") && !t.contains("Send"), "{t}");
    }

    #[test]
    fn a_header_inside_a_section_is_the_sections_heading_not_the_page_banner() {
        let html = "<html><body><header><p>Site banner</p></header>\
<section><header><h2>Performance</h2><p>Gateway median latency is 800 ms.</p></header><p>Benchmarks were run on three nodes.</p></section>\
<section><header><h2>Limits</h2><p>The API allows 2,000 req/s per tenant.</p></header></section></body></html>";
        let p = parse(html);
        let t = all_text(&p);
        assert!(t.contains("800 ms") && t.contains("2,000 req/s"), "{t}");
        assert!(!t.contains("Site banner"), "{t}");
        assert!(paths(&p).contains(&vec!["Performance".to_string()]), "{:?}", paths(&p));
    }

    #[test]
    fn ads_are_dropped() {
        let body = "<p>Keep mowing until the grass stops growing, lowering the blade a notch each time.</p>".repeat(3);
        let html = format!(
            "<html><body><article><h1>Fall Lawn Care</h1>\
<div class=\"ad-slot leaderboard\"><p>ADVERTISEMENT SuperGro Turf Builder: 50% off this week</p></div>{body}\
<ins class=\"adsbygoogle\">Buy now</ins><p class=\"sponsored-inline\">Sponsored: Try LawnBot Pro today.</p>\
<p>Water deeply once a week until the ground freezes.</p></article></body></html>"
        );
        let t = all_text(&parse(&html));
        assert!(t.contains("Keep mowing") && t.contains("ground freezes"), "{t}");
        for ad in ["SuperGro", "Buy now", "LawnBot"] {
            assert!(!t.contains(ad), "{ad:?} leaked into {t:?}");
        }
    }

    #[test]
    fn deep_nesting_is_read_without_overflowing_a_small_stack() {
        // 5,000 levels overflowed the old recursive walker on a 2 MiB stack. (html5ever's own
        // tree building is quadratic in depth, so far deeper documents are slow in debug builds.)
        let depth = 5_000;
        let nested = format!("{}<p>Deep content survives.</p>{}", "<div>".repeat(depth), "</div>".repeat(depth));
        let unclosed: String = (0..3_000).map(|i| format!("<div>line {i} ")).collect();
        let doc = format!("<html><body><p>Top.</p>{nested}</body></html>");
        // The MCP worker's stack is 2 MiB; parse there.
        let (text, frag, open) = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let t = all_text(&parse(&doc));
                let f = fragment_paragraphs(&nested).join("\n");
                let o = all_text(&parse(&format!("<html><body>{unclosed}</body></html>")));
                (t, f, o)
            })
            .unwrap()
            .join()
            .expect("no stack overflow");
        assert!(text.contains("Top.") && text.contains("Deep content survives."), "{text}");
        assert!(frag.contains("Deep content survives."), "{frag}");
        assert!(open.contains("line 0") && open.contains("line 2999"), "{}", &open[..200.min(open.len())]);
    }

    #[test]
    fn fragments_reduce_to_text() {
        assert_eq!(
            fragment_paragraphs("<div><h2>Note</h2><p>A &lt; B</p><script>x()</script></div>"),
            vec!["Note".to_string(), "A < B".to_string()]
        );
    }
}
