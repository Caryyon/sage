//! Markdown (`.md`, `.markdown`), parsed with pulldown-cmark (CommonMark + tables,
//! strikethrough, task lists and footnotes).
//!
//! - **Title**: `title:` from YAML front matter (`---` … `---`, or TOML `+++` … `+++` with
//!   `title = "…"`), else the first H1, else the file stem. The rest of the front matter is
//!   dropped.
//! - **Heading paths**: a heading stack (H1 outermost). Convention: *the H1 that serves as the
//!   document title is not part of any heading path*. Text directly under it has an empty
//!   path and an `## Install` below it has the path `["Install"]`, because the chunker already
//!   puts the title in front of every heading path and `"Guide > Guide > Install"` would add
//!   nothing. The title H1 is the first H1 when the title came from it, or an H1 whose text
//!   equals the front-matter title. Every other H1 is an ordinary level-1 heading.
//! - **Blocks**: paragraphs (soft breaks become spaces); lists one item per line, `- ` for
//!   bullets and `N. ` for numbered items, nested items indented two spaces per level; tables
//!   one row per line as `cell | cell`, header row first; code blocks verbatim as their own
//!   paragraph; block quotes as plain paragraphs. Link text is kept and URLs dropped; images
//!   keep their alt text. Raw HTML blocks are reduced to their text.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::util::{collapse_lines, collapse_ws, norm_key, Parsed, SectionBuilder};

pub(crate) fn parse(text: &str) -> Parsed {
    let (front_title, body) = split_front_matter(text);
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_FOOTNOTES);
    let events: Vec<Event> = Parser::new_ext(body, opts).collect();

    let first_h1 = first_h1_text(&events);
    let (title, title_h1_key) = match (front_title, first_h1) {
        (Some(t), Some(h)) => {
            let key = (norm_key(&t) == norm_key(&h)).then(|| norm_key(&h));
            (Some(t), key)
        }
        (Some(t), None) => (Some(t), None),
        (None, Some(h)) => {
            let key = Some(norm_key(&h));
            (Some(h), key)
        }
        (None, None) => (None, None),
    };

    let mut r = Renderer {
        title_h1_key,
        ..Renderer::default()
    };
    for ev in events {
        r.event(ev);
    }
    r.flush_paragraph();
    r.flush_list();
    Parsed {
        title,
        sections: r.b.finish(),
    }
}

/// Split off YAML (`---`) or TOML (`+++`) front matter. Returns its `title`, if any, and the rest.
fn split_front_matter(text: &str) -> (Option<String>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, text);
    };
    let fence = first.trim_end();
    let toml = match fence {
        "---" => false,
        "+++" => true,
        _ => return (None, text),
    };
    let mut consumed = first.len();
    let mut inner = Vec::new();
    let mut closed = false;
    for line in lines {
        consumed += line.len();
        let t = line.trim_end();
        if t == fence || (!toml && t == "...") {
            closed = true;
            break;
        }
        inner.push(t);
    }
    // Must close, start right after the fence (like pulldown-cmark's metadata blocks), and be
    // metadata line by line: a horizontal rule, prose with a "Warning: ..." line and another
    // rule is not front matter, and swallowing it would drop that prose.
    let starts_at_once = inner.first().is_some_and(|l| !l.trim().is_empty());
    let has_key = inner.iter().any(|l| metadata_key(l, toml).is_some());
    let all_metadata = inner.iter().all(|l| {
        let t = l.trim();
        t.is_empty()
            || t.starts_with('#')
            || l.starts_with([' ', '\t'])
            || metadata_key(l, toml).is_some()
            || (!toml && t.starts_with("- "))
            || (toml && t.starts_with('[') && t.ends_with(']'))
            || (toml && matches!(t.chars().next(), Some('"' | '\'' | ']' | '}')))
    });
    if !closed || !starts_at_once || !has_key || !all_metadata {
        return (None, text);
    }
    let title = if toml {
        toml_title(&inner)
    } else {
        yaml_title(&inner)
    };
    (title, &text[consumed..])
}

/// The key of a front-matter line: YAML `key:` / `key: value` (key without spaces, or
/// quoted), TOML `key = value`.
fn metadata_key(line: &str, toml: bool) -> Option<&str> {
    let l = line.trim_start();
    let (key, rest) = if toml { l.split_once('=')? } else { l.split_once(':')? };
    if !toml && !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None; // "http://..." or "12:30"
    }
    let key = key.trim_end();
    let quoted = key.len() >= 2 && ((key.starts_with('"') && key.ends_with('"')) || (key.starts_with('\'') && key.ends_with('\'')));
    let bare = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
    (quoted || bare).then_some(key)
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let unq = if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        &v[1..v.len() - 1]
    } else {
        v
    };
    collapse_ws(&unq.replace("\\\"", "\"").replace("''", "'"))
}

fn yaml_title(lines: &[&str]) -> Option<String> {
    let i = lines.iter().position(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("title:")
    })?;
    let value = lines[i]["title:".len()..].trim();
    let title = if value.is_empty() || value.starts_with(['|', '>']) {
        // Block scalar or value on the following indented lines.
        let cont: Vec<&str> = lines[i + 1..]
            .iter()
            .take_while(|l| l.starts_with([' ', '\t']))
            .map(|l| l.trim())
            .collect();
        unquote(&cont.join(" "))
    } else {
        // Strip a trailing comment.
        let v = if value.starts_with(['"', '\'']) {
            value
        } else {
            value.split(" #").next().unwrap_or(value)
        };
        unquote(v)
    };
    (!title.is_empty()).then_some(title)
}

fn toml_title(lines: &[&str]) -> Option<String> {
    let line = lines.iter().find(|l| {
        let l = l.trim_start();
        l.strip_prefix("title")
            .is_some_and(|r| r.trim_start().starts_with('='))
    })?;
    let value = line.split_once('=')?.1;
    let title = unquote(value);
    (!title.is_empty()).then_some(title)
}

fn first_h1_text(events: &[Event]) -> Option<String> {
    let mut inside = false;
    let mut text = String::new();
    for ev in events {
        match ev {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            }) => inside = true,
            Event::End(TagEnd::Heading(HeadingLevel::H1)) if inside => {
                let t = collapse_ws(&text);
                if !t.is_empty() {
                    return Some(t);
                }
                inside = false;
                text.clear();
            }
            Event::Text(t) | Event::Code(t) if inside => text.push_str(t),
            Event::SoftBreak | Event::HardBreak if inside => text.push(' '),
            _ => {}
        }
    }
    None
}

fn level_num(l: HeadingLevel) -> u32 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[derive(Default)]
struct Renderer {
    b: SectionBuilder,
    /// `norm_key` of the H1 used as the title; dropped from heading paths (once).
    title_h1_key: Option<String>,
    /// Inline text of the current paragraph, list item or table cell.
    inline: String,
    heading: Option<(HeadingLevel, String)>,
    /// One entry per open list: the next number for ordered lists.
    lists: Vec<Option<u64>>,
    /// Lines of the outermost open list.
    list_lines: Vec<String>,
    /// Prefix (indent + marker) for the current list item's text.
    item_prefix: String,
    code: Option<String>,
    html: Option<String>,
    table_rows: Vec<String>,
    cells: Vec<String>,
    /// Prepended to the next paragraph (footnote labels).
    pending_prefix: Option<String>,
}

impl Renderer {
    fn push_text(&mut self, s: &str) {
        if let Some(c) = &mut self.code {
            c.push_str(s);
        } else if let Some(h) = &mut self.html {
            h.push_str(s);
        } else if let Some((_, h)) = &mut self.heading {
            h.push_str(s);
        } else {
            self.inline.push_str(s);
        }
    }

    fn in_list(&self) -> bool {
        !self.lists.is_empty()
    }

    fn indent(&self) -> String {
        "  ".repeat(self.lists.len().saturating_sub(1))
    }

    /// Emit the current paragraph (outside lists).
    fn flush_paragraph(&mut self) {
        let mut t = collapse_lines(&self.inline);
        self.inline.clear();
        if t.is_empty() {
            return;
        }
        if let Some(p) = self.pending_prefix.take() {
            t = format!("{p}{t}");
        }
        if self.in_list() {
            self.list_lines
                .push(format!("{}{}", self.item_prefix, t.replace('\n', " ")));
            self.item_prefix = format!("{}  ", self.indent());
        } else {
            self.b.paragraph(&t);
        }
    }

    /// Emit the lines of a finished outermost list as one paragraph.
    fn flush_list(&mut self) {
        if !self.list_lines.is_empty() {
            let text = std::mem::take(&mut self.list_lines).join("\n");
            self.b.paragraph(&text);
        }
    }

    /// A multi-line block (code, table) at the current position.
    fn block_lines(&mut self, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        if self.in_list() {
            let indent = format!("{}  ", self.indent());
            self.list_lines
                .extend(lines.into_iter().map(|l| format!("{indent}{l}")));
        } else {
            self.b.paragraph(&lines.join("\n"));
        }
    }

    fn event(&mut self, ev: Event) {
        match ev {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) | Event::Code(t) => self.push_text(&t),
            Event::InlineMath(t) | Event::DisplayMath(t) => self.push_text(&t),
            Event::Html(t) => {
                if let Some(h) = &mut self.html {
                    h.push_str(&t);
                }
            }
            // Inline tags carry no text of their own (the text between them arrives as Text).
            Event::InlineHtml(t) => {
                let tag = t.trim().to_ascii_lowercase();
                if tag.starts_with("<br") {
                    self.push_text("\n");
                }
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => {
                let br = if self.heading.is_some() || !self.cells.is_empty() || self.in_list() {
                    " "
                } else {
                    "\n"
                };
                self.push_text(br);
            }
            Event::Rule => self.flush_paragraph(),
            Event::FootnoteReference(l) => self.push_text(&format!("[{l}]")),
            Event::TaskListMarker(done) => self.push_text(if done { "[x] " } else { "[ ] " }),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Heading { level, .. } => {
                if self.in_list() {
                    return; // treat as ordinary item text
                }
                self.flush_paragraph();
                self.heading = Some((level, String::new()));
            }
            Tag::List(start) => {
                // Inside a list this emits the parent item's text before its sub-items.
                self.flush_paragraph();
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush_paragraph();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => "- ".to_string(),
                };
                self.item_prefix = format!("{}{marker}", self.indent());
            }
            Tag::CodeBlock(_) => {
                self.flush_paragraph();
                self.code = Some(String::new());
            }
            Tag::HtmlBlock => {
                self.flush_paragraph();
                self.html = Some(String::new());
            }
            Tag::Table(_) => {
                self.flush_paragraph();
                self.table_rows.clear();
            }
            Tag::TableHead | Tag::TableRow => self.cells.clear(),
            Tag::TableCell => self.inline.clear(),
            Tag::FootnoteDefinition(label) => {
                self.flush_paragraph();
                self.pending_prefix = Some(format!("[{label}] "));
            }
            Tag::BlockQuote(_) => self.flush_paragraph(),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => {
                let Some((level, text)) = self.heading.take() else {
                    return; // heading inside a list: its text stays inline
                };
                let text = collapse_ws(&text);
                if text.is_empty() {
                    return;
                }
                if level == HeadingLevel::H1
                    && self.title_h1_key.as_deref() == Some(norm_key(&text).as_str())
                {
                    self.title_h1_key = None;
                    self.b.root();
                } else {
                    self.b.heading(level_num(level), &text);
                }
            }
            TagEnd::Paragraph => {
                if self.in_list() {
                    self.inline.push(' ');
                } else {
                    self.flush_paragraph();
                }
            }
            TagEnd::Item => {
                self.flush_paragraph();
            }
            TagEnd::List(_) => {
                self.flush_paragraph();
                self.lists.pop();
                if !self.in_list() {
                    self.flush_list();
                }
            }
            TagEnd::CodeBlock => {
                let code = self.code.take().unwrap_or_default();
                let lines: Vec<String> = code
                    .lines()
                    .map(|l| l.trim_end().to_string())
                    .filter(|l| !l.trim().is_empty())
                    .collect();
                self.block_lines(lines);
            }
            TagEnd::HtmlBlock => {
                let html = self.html.take().unwrap_or_default();
                for p in super::html::fragment_paragraphs(&html) {
                    if self.in_list() {
                        self.inline.push_str(&p);
                        self.inline.push(' ');
                    } else {
                        self.b.paragraph(&p);
                    }
                }
            }
            TagEnd::TableCell => {
                let cell = collapse_ws(&self.inline);
                self.inline.clear();
                self.cells.push(cell);
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if self.cells.iter().any(|c| !c.is_empty()) {
                    self.table_rows.push(self.cells.join(" | "));
                }
                self.cells.clear();
            }
            TagEnd::Table => {
                let rows = std::mem::take(&mut self.table_rows);
                self.block_lines(rows);
            }
            TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition if !self.in_list() => {
                self.flush_paragraph();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(p: &Parsed) -> Vec<Vec<String>> {
        p.sections.iter().map(|s| s.heading_path.clone()).collect()
    }

    #[test]
    fn title_h1_is_not_repeated_in_paths() {
        let p = parse("# Guide\n\nIntro text.\n\n## Install\n\nRun it.\n\n### Linux\n\nUse apt.\n\n## Use\n\nCall it.\n");
        assert_eq!(p.title.as_deref(), Some("Guide"));
        assert_eq!(
            paths(&p),
            vec![
                vec![],
                vec!["Install".to_string()],
                vec!["Install".to_string(), "Linux".to_string()],
                vec!["Use".to_string()],
            ]
        );
        assert_eq!(p.sections[0].text, "Intro text.");
    }

    #[test]
    fn second_h1_stays_in_paths() {
        let p = parse("# One\n\nA.\n\n# Two\n\nB.\n\n## Sub\n\nC.\n");
        assert_eq!(p.title.as_deref(), Some("One"));
        assert_eq!(
            paths(&p),
            vec![
                vec![],
                vec!["Two".to_string()],
                vec!["Two".to_string(), "Sub".to_string()]
            ]
        );
    }

    #[test]
    fn front_matter_title_wins_and_is_stripped() {
        let p =
            parse("---\ntitle: \"Field Notes\"\ntags: [a, b]\n---\n\n# Something Else\n\nBody.\n");
        assert_eq!(p.title.as_deref(), Some("Field Notes"));
        // The H1 differs from the title, so it is a real heading.
        assert_eq!(paths(&p), vec![vec!["Something Else".to_string()]]);
        assert!(!p.sections[0].text.contains("tags"));

        let p = parse("---\ntitle: Same\n---\n# Same\n\nBody.\n");
        assert_eq!(paths(&p), vec![Vec::<String>::new()]);

        let p = parse("+++\ntitle = \"Toml Title\"\n+++\nBody.\n");
        assert_eq!(p.title.as_deref(), Some("Toml Title"));
        assert_eq!(p.sections[0].text, "Body.");
    }

    #[test]
    fn leading_rule_is_not_front_matter() {
        let p = parse("---\n\nJust prose after a rule.\n");
        assert_eq!(p.title, None);
        assert_eq!(p.sections[0].text, "Just prose after a rule.");
    }

    #[test]
    fn a_rule_then_prose_with_colons_then_a_rule_is_not_front_matter() {
        let p = parse("---\n\nWarning: this runbook is for the legacy cluster only.\n\nRestart order: api, worker, scheduler.\n\nThe primary database is db-07.\n\n---\n\nSee also the new runbook.\n");
        assert_eq!(p.title, None);
        let t: String = p.sections.iter().map(|s| s.text.clone()).collect::<Vec<_>>().join("\n\n");
        for keep in ["legacy cluster", "Restart order", "db-07", "See also"] {
            assert!(t.contains(keep), "{keep:?} lost: {t:?}");
        }
        // (Markdown reads "text\n---" as a setext heading; the text is kept either way.)
        let p = parse("---\nNote that: x\nmore prose\n---\nBody\n");
        assert_eq!(p.title, None);
        assert!(p.sections.iter().any(|s| s.text.contains("more prose") || s.heading_path.iter().any(|h| h.contains("more prose"))), "{:?}", p.sections);
        // Real front matter with lists, comments and nested values still works.
        let p = parse("---\ntitle: Notes\n# a comment\ntags:\n  - a\n  - b\nauthor:\n  name: Ann\n---\nBody.\n");
        assert_eq!(p.title.as_deref(), Some("Notes"));
        assert_eq!(p.sections[0].text, "Body.");
    }

    #[test]
    fn no_h1_means_no_title() {
        let p = parse("## Only H2\n\nText.\n");
        assert_eq!(p.title, None);
        assert_eq!(paths(&p), vec![vec!["Only H2".to_string()]]);
    }

    #[test]
    fn lists_tables_code_links_images() {
        let md = "# T\n\n\
Some *emphasis* and a [link](https://example.com/x) and ![a diagram](d.png).\n\
Second line of the same paragraph.\n\n\
- first\n- second\n  - nested\n- third\n\n\
1. one\n2. two\n\n\
| Port | Env |\n|------|-----|\n| 8443 | prod |\n| 9443 | staging |\n\n\
```sh\nsystemctl restart kestrel\n\nkestrel --check\n```\n";
        let p = parse(md);
        let paras: Vec<&str> = p.sections[0].text.split("\n\n").collect();
        assert_eq!(
            paras[0],
            "Some emphasis and a link and a diagram. Second line of the same paragraph."
        );
        assert!(!p.sections[0].text.contains("example.com"));
        assert_eq!(paras[1], "- first\n- second\n  - nested\n- third");
        assert_eq!(paras[2], "1. one\n2. two");
        assert_eq!(paras[3], "Port | Env\n8443 | prod\n9443 | staging");
        assert_eq!(paras[4], "systemctl restart kestrel\nkestrel --check");
    }

    #[test]
    fn loose_list_items_and_task_lists() {
        let p = parse("- [x] done thing\n- [ ] open thing\n\n- para one\n\n  para two\n");
        let t = &p.sections[0].text;
        assert!(t.contains("- [x] done thing"), "{t}");
        assert!(t.contains("- [ ] open thing"), "{t}");
        assert!(t.contains("para one para two"), "{t}");
    }

    #[test]
    fn blockquote_and_html_block() {
        let p = parse(
            "> Quoted words.\n\n<div class=\"note\">\n<p>Inside &amp; html</p>\n</div>\n\nAfter.\n",
        );
        let paras: Vec<&str> = p.sections[0].text.split("\n\n").collect();
        assert_eq!(paras, vec!["Quoted words.", "Inside & html", "After."]);
    }

    #[test]
    fn setext_headings_and_inline_code_in_headings() {
        let p =
            parse("Title\n=====\n\nIntro.\n\nThe `run` command\n-----------------\n\nDetails.\n");
        assert_eq!(p.title.as_deref(), Some("Title"));
        assert_eq!(paths(&p), vec![vec![], vec!["The run command".to_string()]]);
    }
}
