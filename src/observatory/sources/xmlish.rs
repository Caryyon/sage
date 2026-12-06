//! A lenient reader for the XML the newer shelves fetch: RSS feeds, OpenStax's CNXML and
//! collection files, PostgreSQL's DocBook (SGML written as XML). It builds a small tree and never
//! fails: unknown entities are dropped, unclosed tags are closed at the end, a stray closing tag
//! is ignored. Nothing is ever fetched (no DTDs, no external entities).

/// An element: its name as written (`md:title`), attributes, children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Child {
    El(Node),
    Text(String),
}

/// Deeper elements are read as text of their parent.
const MAX_DEPTH: usize = 256;

impl Node {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }

    /// The name without its namespace prefix.
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }

    pub fn elements(&self) -> impl Iterator<Item = &Node> {
        self.children.iter().filter_map(|c| match c {
            Child::El(n) => Some(n),
            Child::Text(_) => None,
        })
    }

    /// The first direct child named `name` (full name, e.g. `content:encoded`).
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.elements().find(|n| n.name == name)
    }

    /// Every element named `name` below this one, in document order (not below a match).
    pub fn find_all(&self, name: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        fn go<'a>(n: &'a Node, name: &str, out: &mut Vec<&'a Node>) {
            for c in n.elements() {
                if c.name == name {
                    out.push(c);
                } else {
                    go(c, name, out);
                }
            }
        }
        go(self, name, &mut out);
        out
    }

    pub fn find(&self, name: &str) -> Option<&Node> {
        fn go<'a>(n: &'a Node, name: &str) -> Option<&'a Node> {
            for c in n.elements() {
                if c.name == name {
                    return Some(c);
                }
                if let Some(f) = go(c, name) {
                    return Some(f);
                }
            }
            None
        }
        go(self, name)
    }

    /// All the text below, as written.
    pub fn text(&self) -> String {
        let mut s = String::new();
        fn go(n: &Node, s: &mut String) {
            for c in &n.children {
                match c {
                    Child::Text(t) => s.push_str(t),
                    Child::El(e) => go(e, s),
                }
            }
        }
        go(self, &mut s);
        s
    }

    /// The text of child `name`, trimmed ("" when there is none).
    pub fn child_text(&self, name: &str) -> String {
        self.child(name)
            .map(|n| n.text().trim().to_string())
            .unwrap_or_default()
    }
}

/// Decode `&…;` entities: the XML five, numeric references and common HTML names; any other
/// named entity is dropped.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let end = tail.find(';').filter(|e| {
            *e <= 32
                && tail[..*e].chars().all(|c| {
                    c.is_ascii_alphanumeric() || c == '#' || c == '.' || c == '-' || c == '_'
                })
        });
        let Some(end) = end else {
            out.push('&');
            rest = tail;
            continue;
        };
        let name = &tail[..end];
        let ch: Option<String> =
            if let Some(num) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(num, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(String::from)
            } else if let Some(num) = name.strip_prefix('#') {
                num.parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(String::from)
            } else {
                Some(
                    match name {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        "nbsp" => " ",
                        "mdash" => "—",
                        "ndash" => "–",
                        "hellip" => "…",
                        "lsquo" => "‘",
                        "rsquo" => "’",
                        "ldquo" => "“",
                        "rdquo" => "”",
                        "copy" => "©",
                        "reg" => "®",
                        "trade" => "™",
                        "deg" => "°",
                        "times" => "×",
                        "minus" => "−",
                        "middot" => "·",
                        "bull" => "•",
                        "eacute" => "é",
                        "egrave" => "è",
                        "aacute" => "á",
                        "oacute" => "ó",
                        "uuml" => "ü",
                        "ouml" => "ö",
                        "auml" => "ä",
                        "szlig" => "ß",
                        "ccedil" => "ç",
                        "ntilde" => "ñ",
                        "le" => "≤",
                        "ge" => "≥",
                        "ne" => "≠",
                        "pi" => "π",
                        "micro" => "µ",
                        "frac12" => "½",
                        "sect" => "§",
                        "para" => "¶",
                        "laquo" => "«",
                        "raquo" => "»",
                        // DocBook / SGML: version entities and the like say nothing on their own.
                        _ => "",
                    }
                    .to_string(),
                )
            };
        out.push_str(&ch.unwrap_or_default());
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        let name = &s[start..i];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let vs = i + 1;
                i = vs;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                value = decode_entities(&s[vs..i.min(b.len())]);
                i += 1;
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = decode_entities(&s[vs..i]);
            }
        }
        if !name.is_empty() {
            out.push((name.to_string(), value));
        }
    }
    out
}

/// Parse `src` into a tree under a nameless root.
pub fn parse(src: &str) -> Node {
    let mut stack: Vec<Node> = vec![Node::default()];
    let mut rest = src.trim_start_matches('\u{feff}');
    fn add(stack: &mut [Node], c: Child) {
        if let Some(top) = stack.last_mut() {
            if let (Child::Text(t), Some(Child::Text(prev))) = (&c, top.children.last_mut()) {
                prev.push_str(t);
                return;
            }
            top.children.push(c);
        }
    }
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            add(&mut stack, Child::Text(decode_entities(rest)));
            break;
        };
        if at > 0 {
            add(&mut stack, Child::Text(decode_entities(&rest[..at])));
        }
        let tail = &rest[at..];
        if let Some(t) = tail.strip_prefix("<!--") {
            rest = t.find("-->").map(|e| &t[e + 3..]).unwrap_or("");
            continue;
        }
        if let Some(t) = tail.strip_prefix("<![CDATA[") {
            let end = t.find("]]>").unwrap_or(t.len());
            add(&mut stack, Child::Text(t[..end].to_string()));
            rest = t.get(end + 3..).unwrap_or("");
            continue;
        }
        let Some(close) = tail.find('>') else {
            add(&mut stack, Child::Text(decode_entities(tail)));
            break;
        };
        let inner = &tail[1..close];
        rest = &tail[close + 1..];
        if inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }
        if let Some(name) = inner.strip_prefix('/') {
            let name = name.trim();
            if let Some(pos) = stack.iter().rposition(|n| n.name == name) {
                if pos > 0 {
                    while stack.len() > pos {
                        let n = stack.pop().unwrap_or_default();
                        add(&mut stack, Child::El(n));
                    }
                }
            }
            continue;
        }
        let self_closing = inner.ends_with('/');
        let inner = inner.trim_end_matches('/');
        let name_end = inner
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(inner.len());
        let name = inner[..name_end].to_string();
        if name.is_empty()
            || !name
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            add(&mut stack, Child::Text(decode_entities(&tail[..close + 1])));
            continue;
        }
        let node = Node {
            name,
            attrs: parse_attrs(&inner[name_end..]),
            children: Vec::new(),
        };
        if self_closing || stack.len() > MAX_DEPTH {
            add(&mut stack, Child::El(node));
        } else {
            stack.push(node);
        }
    }
    while stack.len() > 1 {
        let n = stack.pop().unwrap_or_default();
        add(&mut stack, Child::El(n));
    }
    stack.pop().unwrap_or_default()
}

// ── Markdown out of XML prose ───────────────────────────────────────────────────────────────

/// Which elements of a vocabulary (CNXML, DocBook) are what. Names are local names.
pub struct Rules {
    /// Open a deeper heading level; their `title` child is the heading.
    pub sections: &'static [&'static str],
    pub titles: &'static [&'static str],
    /// Paragraph-like blocks.
    pub blocks: &'static [&'static str],
    /// List items (a `- ` bullet).
    pub items: &'static [&'static str],
    /// Code: kept verbatim in a fence.
    pub code: &'static [&'static str],
    pub rows: &'static [&'static str],
    pub cells: &'static [&'static str],
    /// Left out with everything inside.
    pub drop: &'static [&'static str],
    /// Elements with one of these `class` values are left out too.
    pub drop_classes: &'static [&'static str],
    /// Inline elements whose text is set in backticks.
    pub inline_code: &'static [&'static str],
}

struct Out {
    md: String,
    cur: String,
}

impl Out {
    fn flush(&mut self) {
        let t = self.cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() && t != "-" {
            self.md.push_str(&t);
            self.md.push_str("\n\n");
        }
        self.cur.clear();
    }
}

/// Markdown of `node`'s prose: headings (`##` and deeper, by section depth), paragraphs,
/// bullets, fenced code, table rows as `a | b`; what [`Rules::drop`] names is left out.
pub fn to_markdown(node: &Node, rules: &Rules) -> String {
    let mut out = Out {
        md: String::new(),
        cur: String::new(),
    };
    walk(node, rules, 1, &mut out);
    out.flush();
    let mut md = out.md;
    while md.contains("\n\n\n") {
        md = md.replace("\n\n\n", "\n\n");
    }
    md.trim().to_string()
}

fn walk(node: &Node, rules: &Rules, level: usize, out: &mut Out) {
    for c in &node.children {
        match c {
            Child::Text(t) => out.cur.push_str(t),
            Child::El(e) => element(e, rules, level, out),
        }
    }
}

fn element(e: &Node, rules: &Rules, level: usize, out: &mut Out) {
    let name = e.local();
    let class = e.attr("class").unwrap_or("");
    if rules.drop.contains(&name)
        || (!class.is_empty()
            && class
                .split_whitespace()
                .any(|c| rules.drop_classes.contains(&c)))
    {
        return;
    }
    if rules.sections.contains(&name) {
        out.flush();
        walk(e, rules, (level + 1).min(6), out);
        out.flush();
    } else if rules.titles.contains(&name) {
        out.flush();
        let t = e.text().split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.md
                .push_str(&format!("{} {}\n\n", "#".repeat(level.max(2)), t));
        }
    } else if rules.code.contains(&name) || (name == "code" && e.attr("display") == Some("block")) {
        out.flush();
        let t = e.text();
        let t = t.trim_matches('\n');
        if !t.trim().is_empty() {
            out.md.push_str(&format!("```\n{}\n```\n\n", t.trim_end()));
        }
    } else if rules.items.contains(&name) {
        out.flush();
        out.cur.push_str("- ");
        walk(e, rules, level, out);
        out.flush();
    } else if rules.rows.contains(&name) {
        out.flush();
        let cells: Vec<String> = e
            .elements()
            .filter(|c| rules.cells.contains(&c.local()))
            .map(|c| c.text().split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        let line = cells.join(" | ");
        if !line.trim_matches([' ', '|']).is_empty() {
            out.md.push_str(&line);
            out.md.push_str("\n\n");
        }
    } else if rules.blocks.contains(&name) {
        out.flush();
        walk(e, rules, level, out);
        out.flush();
    } else if rules.inline_code.contains(&name) {
        let t = e.text();
        let t = t.trim();
        if !t.is_empty() {
            out.cur.push_str(&format!(" `{t}` "));
        }
    } else {
        walk(e, rules, level, out);
    }
}

/// HTML (a feed's article, a page's main part) to plain paragraphs: block elements start new
/// paragraphs, headings become `##`, list items bullets; scripts, styles, navigation, figures
/// and forms are left out.
pub fn html_to_markdown(html: &str) -> String {
    let frag = scraper::Html::parse_fragment(html);
    let mut out = Out {
        md: String::new(),
        cur: String::new(),
    };
    html_walk(frag.root_element(), &mut out);
    out.flush();
    out.md.trim().to_string()
}

fn html_walk(el: scraper::ElementRef, out: &mut Out) {
    for child in el.children() {
        if let Some(t) = child.value().as_text() {
            out.cur.push_str(t);
            continue;
        }
        let Some(e) = scraper::ElementRef::wrap(child) else {
            continue;
        };
        let name = e.value().name();
        let classes = e.value().attr("class").unwrap_or("").to_ascii_lowercase();
        if matches!(
            name,
            "script"
                | "style"
                | "nav"
                | "aside"
                | "footer"
                | "header"
                | "figure"
                | "figcaption"
                | "form"
                | "button"
                | "noscript"
                | "iframe"
                | "svg"
                | "img"
                | "video"
                | "audio"
                | "template"
                | "select"
        ) || [
            "share",
            "breadcrumb",
            "related",
            "social",
            "caption",
            "credit",
            "visually-hidden",
            "sr-only",
            "subscribe",
            "newsletter",
            "wst-header",
            "wst-license",
            "licensecontainer",
            "ws-noexport",
            "noprint",
            "mw-editsection",
            "mw-references-wrap",
            "reference",
        ]
        .iter()
        .any(|c| classes.contains(c))
        {
            continue;
        }
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                out.flush();
                let level = name[1..].parse::<usize>().unwrap_or(2).clamp(2, 6);
                let t = e
                    .text()
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if !t.is_empty() {
                    out.md.push_str(&format!("{} {t}\n\n", "#".repeat(level)));
                }
            }
            "li" => {
                out.flush();
                out.cur.push_str("- ");
                html_walk(e, out);
                out.flush();
            }
            "pre" => {
                out.flush();
                let t = e.text().collect::<String>();
                if !t.trim().is_empty() {
                    out.md.push_str(&format!(
                        "```\n{}\n```\n\n",
                        t.trim_matches('\n').trim_end()
                    ));
                }
            }
            "br" => out.cur.push(' '),
            "p" | "div" | "section" | "article" | "main" | "blockquote" | "ul" | "ol" | "table"
            | "tr" | "dl" | "dt" | "dd" | "body" | "html" => {
                out.flush();
                html_walk(e, out);
                out.flush();
            }
            "td" | "th" => {
                html_walk(e, out);
                out.cur.push_str(" | ");
            }
            _ => html_walk(e, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lenient_tree() {
        let t = parse("<?xml version='1.0'?><!-- c --><rss><item><title>A &amp; B</title><link>https://x.test/a</link><description><![CDATA[<p>Hi</p>]]></description><x:y z='1'/></item><item><title>Two<b>bold</title></item></rss>");
        let items = t.find_all("item");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].child_text("title"), "A & B");
        assert_eq!(items[0].child_text("link"), "https://x.test/a");
        assert_eq!(items[0].child_text("description"), "<p>Hi</p>");
        assert_eq!(items[0].child("x:y").and_then(|n| n.attr("z")), Some("1"));
        assert_eq!(items[1].child_text("title"), "Twobold");
        assert_eq!(
            decode_entities("&version; 5 &lt; 6 &#233;&#x41; & so"),
            " 5 < 6 éA & so"
        );
    }

    #[test]
    fn prose_into_markdown() {
        const R: Rules = Rules {
            sections: &["section"],
            titles: &["title"],
            blocks: &["para"],
            items: &["item"],
            code: &["programlisting"],
            rows: &["row"],
            cells: &["entry"],
            drop: &["figure", "metadata"],
            drop_classes: &["os-teacher"],
            inline_code: &["literal"],
        };
        let t = parse("<doc><metadata>no</metadata><para>One\n  two <literal>x</literal>.</para><section><title>Sub</title><para>Three</para><note class='os-teacher'>skip</note><list><item>a</item><item>b</item></list><programlisting>let x = 1;\n  y</programlisting><figure><caption>(credit)</caption></figure><row><entry>1</entry><entry>2</entry></row></section></doc>");
        let md = to_markdown(&t, &R);
        assert_eq!(
            md,
            "One two `x` .\n\n## Sub\n\nThree\n\n- a\n\n- b\n\n```\nlet x = 1;\n  y\n```\n\n1 | 2"
        );
        let h = html_to_markdown("<div><h2>Head</h2><p>Text <b>bold</b></p><figure><figcaption>Image credit: X</figcaption></figure><script>x()</script><ul><li>one</li></ul></div>");
        assert_eq!(h, "## Head\n\nText bold\n\n- one");
    }
}
