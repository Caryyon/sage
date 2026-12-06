//! Plain text (`.txt`, `.text`), including Project Gutenberg e-books.
//!
//! Paragraphs are separated by blank lines. Inside a paragraph, hard-wrapped lines are joined
//! with spaces, but line breaks are kept before list items, `Key: value` lines, log lines
//! starting with a time or date, and lines that look like headings, and after lines that are
//! clearly short on purpose (address blocks, verse). Whether a file is hard-wrapped at all is
//! decided once per file from its line lengths; files with one paragraph per line keep every
//! line break.
//!
//! **Project Gutenberg** files (`*** START OF ... PROJECT GUTENBERG ...` / `*** END OF ...`):
//! title and author come from the header (`Title:` / `Author:`), and the document title is
//! `"{title} by {author}"`. The licence header and footer, producer credits, bare
//! `[Illustration]` markers and `_italics_` underscores are removed. Sections are split at
//! chapter-like headings: a paragraph that is `CHAPTER`/`Chapter`, `BOOK`, `PART`, `LETTER`,
//! `STAVE` or `VOLUME` + a roman, arabic or spelled-out number (optionally followed by a title
//! on the same line, the next line, or as the next one-line paragraph), plus `PREFACE`,
//! `INTRODUCTION`, `PROLOGUE`, `EPILOGUE` and similar. VOLUME > BOOK/PART > CHAPTER/LETTER/STAVE
//! in the heading path. Candidates with almost no text before the next heading of the same or
//! higher rank are table-of-contents entries and stay as text.
//!
//! **Other text**: the title is the first line if it is short (< 80 characters), doesn't end
//! with a period and isn't a salutation, a `Key: value` line, a bare place-and-date line, a
//! bare numeral or an editorial note (`[...`); otherwise the caller falls back to the file
//! stem. A first line used as the title is removed from the body. Headings: underlined with
//! `===` / `---`, `#` Markdown-style, ALL-CAPS one-line paragraphs, and numbered one-line
//! paragraphs (`3. Root cause`, `2.1 Scope`). Heading levels follow the order in which
//! heading styles first appear (as in reStructuredText); within a numbered or `#` style,
//! deeper numbering nests deeper. A run of same-style candidates with nothing between them is
//! a list, not headings, and stays as text. A text with at least two chapter-like headings is
//! treated as a book (a Gutenberg text without its markers, say): only its chapter structure
//! is used, because ALL-CAPS and numbered lines in books are mostly signatures and emphasis.
//!
//! A line containing `[` is never a chapter heading (it opens an editorial note such as
//! `[Illustration: ...]`); a trailing `]` closing such a note is ignored. Bare `[Illustration]`
//! lines are dropped from all plain text.

use std::sync::LazyLock;

use regex::Regex;

use super::decode::normalize_newlines;
use super::util::{collapse_ws, word_count, Parsed, SectionBuilder};

/// A chapter heading needs at least this many words of text before the next sibling heading;
/// otherwise it's a table-of-contents entry.
const MIN_CHAPTER_WORDS: usize = 8;

pub(crate) fn parse(text: &str) -> Parsed {
    let text = normalize_newlines(text);
    let all: Vec<&str> = text.lines().collect();
    let gutenberg = detect_gutenberg(&all);

    let body: &[&str] = match &gutenberg {
        Some(g) => &all[g.start + 1..g.end],
        None => &all,
    };
    let is_gutenberg = gutenberg.is_some();
    let mut blocks = split_blocks(body, is_gutenberg);
    if is_gutenberg {
        drop_gutenberg_boilerplate(&mut blocks);
    }
    blocks.retain(|b| b.iter().any(|l| l.chars().any(char::is_alphanumeric)));

    let mut wrap = analyze_wrap(&blocks);
    if !wrap.wrapped && is_line_per_paragraph(&blocks) {
        blocks = blocks.into_iter().flatten().map(|l| vec![l]).collect();
        wrap = Wrap {
            wrapped: false,
            width: 0,
        };
    }

    let title = match &gutenberg {
        Some(g) => g.display_title(),
        None => take_first_line_title(&mut blocks, &wrap),
    };

    let mut items: Vec<Item> = blocks
        .into_iter()
        .flat_map(|b| classify(b, is_gutenberg))
        .collect();
    demote_false_headings(&mut items, is_gutenberg);
    absorb_chapter_titles(&mut items);
    let levels = Levels::new(&items);

    let mut b = SectionBuilder::new();
    for item in &items {
        match item {
            Item::Heading { style, text, .. } => b.heading(levels.of(*style), text),
            Item::Body(lines) => b.paragraph(&join_block(lines, &wrap)),
        }
    }
    Parsed {
        title,
        sections: b.finish(),
    }
}

// ── Project Gutenberg ──────────────────────────────────────────────────────

#[derive(Debug)]
struct Gutenberg {
    start: usize,
    end: usize,
    title: Option<String>,
    author: Option<String>,
}

impl Gutenberg {
    fn display_title(&self) -> Option<String> {
        let title = self
            .title
            .as_deref()
            .map(collapse_ws)
            .filter(|t| !t.is_empty())?;
        match self
            .author
            .as_deref()
            .map(collapse_ws)
            .filter(|a| !a.is_empty())
        {
            Some(a) => Some(format!("{title} by {a}")),
            None => Some(title),
        }
    }
}

fn gutenberg_marker(line: &str, which: &str) -> bool {
    let t = line.trim();
    if !t.starts_with("***") {
        return false;
    }
    let u = t
        .trim_matches(|c: char| c == '*' || c.is_whitespace())
        .to_uppercase();
    u.starts_with(&format!("{which} OF")) && u.contains("PROJECT GUTENBERG")
}

/// A START marker further into the file than this is a quotation, not a book's header.
const MAX_GUTENBERG_HEADER_LINES: usize = 500;

fn detect_gutenberg(lines: &[&str]) -> Option<Gutenberg> {
    let start = lines.iter().take(MAX_GUTENBERG_HEADER_LINES).position(|l| gutenberg_marker(l, "START"))?;
    let end_marker = lines[start + 1..].iter().position(|l| gutenberg_marker(l, "END")).map(|i| i + start + 1);
    let end = end_marker.unwrap_or(lines.len());
    let header = &lines[..start];
    // Only a real Project Gutenberg file loses what precedes the marker: one that has nothing
    // before it, a Gutenberg header (a "Project Gutenberg" line or a Title: field), or a
    // matching END marker. A note that quotes the marker keeps all its text.
    let nothing_lost = header.iter().all(|l| l.trim().is_empty());
    let gutenberg_header = header.iter().filter(|l| !l.trim().is_empty()).take(30).any(|l| {
        let u = l.to_uppercase();
        u.contains("PROJECT GUTENBERG") || u.trim_start().starts_with("TITLE:")
    });
    if !(nothing_lost || gutenberg_header || end_marker.is_some()) {
        return None;
    }
    let mut title = header_field(header, "Title");
    let mut author = header_field(header, "Author");

    if title.is_none() {
        static FIRST_LINE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?i)^\W*(?:the\s+)?project\s+gutenberg(?:'s|’s)?\s+(?:e-?(?:book|text)\s+(?:of\s+)?)?(?P<t>.+?)(?:,\s+by\s+(?P<a>.+?))?\s*$",
            )
            .unwrap()
        });
        if let Some(first) = header.iter().find(|l| !l.trim().is_empty()) {
            if let Some(c) = FIRST_LINE.captures(first.trim()) {
                title = Some(c["t"].trim().to_string());
                if author.is_none() {
                    author = c.name("a").map(|a| a.as_str().trim().to_string());
                }
            }
        }
    }
    if title.is_none() {
        static MARKER_TITLE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)\bE-?BOOK\b\s*(?:OF\s+)?(?P<t>.*?)[\s*]*$").unwrap());
        if let Some(c) = MARKER_TITLE.captures(lines[start].trim()) {
            let rest = c["t"].trim();
            if !rest.is_empty() {
                title = Some(title_case(rest));
            }
        }
    }
    Some(Gutenberg {
        start,
        end,
        title,
        author,
    })
}

/// `Title: Pride and Prejudice` (plus indented continuation lines).
fn header_field(header: &[&str], key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    let i = header
        .iter()
        .position(|l| l.trim_start().starts_with(&prefix))?;
    let mut value = header[i].trim_start()[prefix.len()..].trim().to_string();
    for l in &header[i + 1..] {
        if l.trim().is_empty() || !l.starts_with(char::is_whitespace) {
            break;
        }
        value.push(' ');
        value.push_str(l.trim());
    }
    let value = collapse_ws(&value);
    (!value.is_empty()).then_some(value)
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f
                    .to_uppercase()
                    .chain(cs.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Gutenberg's `_italic_` markup: drop underscores at word boundaries (keep `snake_case`).
fn strip_italics(s: &str) -> String {
    if !s.contains('_') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            let before = i > 0 && chars[i - 1].is_alphanumeric();
            let after = chars.get(i + 1).is_some_and(|c| c.is_alphanumeric());
            if !(before && after) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn drop_gutenberg_boilerplate(blocks: &mut Vec<Vec<String>>) {
    const CREDITS: &[&str] = &[
        "produced by",
        "e-text prepared by",
        "etext prepared by",
        "this etext was prepared by",
        "this e-text was prepared by",
        "this ebook was produced by",
        "transcribed from",
        "transcribed by",
    ];
    let mut i = 0;
    while i < blocks.len().min(3) {
        let lower = blocks[i].join(" ").to_lowercase();
        if CREDITS.iter().any(|c| lower.starts_with(c)) {
            blocks.remove(i);
        } else {
            i += 1;
        }
    }
    for _ in 0..2 {
        let is_end = blocks.last().is_some_and(|b| {
            let lower = b.join(" ").to_lowercase();
            lower.starts_with("end of the project gutenberg")
                || lower.starts_with("end of project gutenberg")
                || lower.starts_with("end of this project gutenberg")
        });
        if is_end {
            blocks.pop();
        }
    }
}

// ── Blocks and line wrapping ───────────────────────────────────────────────

/// Split lines into blank-line-separated blocks of non-empty lines, each trimmed and with
/// runs of spaces collapsed (column alignment carries no meaning once extracted).
fn split_blocks(lines: &[&str], gutenberg: bool) -> Vec<Vec<String>> {
    let mut blocks = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for raw in lines {
        let mut line = collapse_ws(raw);
        if line.eq_ignore_ascii_case("[illustration]") {
            line.clear(); // a bare marker for a picture that isn't there
        } else if gutenberg {
            line = strip_italics(&line);
        }
        // A line-per-paragraph file produces one-line blocks; that is handled later.
        if line.is_empty() {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(line);
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks
}

#[derive(Debug, Clone, Copy)]
struct Wrap {
    /// The file is hard-wrapped: lines inside a paragraph are joined.
    wrapped: bool,
    /// Estimated wrap width in characters (meaningful only when `wrapped`).
    width: usize,
}

fn analyze_wrap(blocks: &[Vec<String>]) -> Wrap {
    let mut lens: Vec<usize> = blocks
        .iter()
        .filter(|b| b.len() >= 2)
        .flat_map(|b| b[..b.len() - 1].iter())
        .filter(|l| !is_list_item(l) && !is_field_line(l))
        .map(|l| l.chars().count())
        .collect();
    if lens.len() < 3 {
        return Wrap {
            wrapped: false,
            width: 0,
        };
    }
    lens.sort_unstable();
    let width = lens[((lens.len() - 1) as f64 * 0.95).round() as usize];
    if !(40..=120).contains(&width) {
        return Wrap {
            wrapped: false,
            width,
        };
    }
    let long = lens
        .iter()
        .filter(|&&l| l as f64 >= 0.75 * width as f64)
        .count();
    Wrap {
        wrapped: long as f64 >= 0.6 * lens.len() as f64,
        width,
    }
}

/// One paragraph per line, no blank lines (e.g. text exported from a word processor).
fn is_line_per_paragraph(blocks: &[Vec<String>]) -> bool {
    let lines: usize = blocks.iter().map(Vec::len).sum();
    lines >= 20 && blocks.len() * 10 <= lines
}

fn first_word_len(s: &str) -> usize {
    s.split_whitespace().next().map_or(0, |w| w.chars().count())
}

/// Should `next` be joined onto `prev` (same wrapped line of prose)?
fn should_join(prev: &str, next: &str, wrap: &Wrap) -> bool {
    if !wrap.wrapped {
        return false;
    }
    if is_list_item(next)
        || is_field_line(next)
        || looks_like_heading(next)
        || looks_like_heading(prev)
    {
        return false;
    }
    let w = wrap.width as f64;
    let lp = prev.chars().count();
    // A long line was broken by the wrapper; a short one only if the next word didn't fit.
    lp as f64 >= 0.8 * w || (lp + 1 + first_word_len(next)) as f64 > 0.95 * w
}

/// Turn a block's lines into paragraph text.
fn join_block(lines: &[String], wrap: &Wrap) -> String {
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        if i == 0 {
            out.push_str(line);
            continue;
        }
        let prev = &lines[i - 1];
        if should_join(prev, line, wrap) {
            // Keep a line-final hyphen glued to the next word: "well-\nknown" → "well-known".
            let glue = prev.ends_with('-')
                && prev.chars().rev().nth(1).is_some_and(char::is_alphabetic)
                && line.starts_with(|c: char| c.is_lowercase());
            if !glue {
                out.push(' ');
            }
        } else {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

// ── Line shapes ────────────────────────────────────────────────────────────

static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[-*+•·▪◦‣–]\s+\S|\(?\d{1,3}[.)]\s+\S|\(?[a-z][.)]\s+\S|\([ivx]{1,4}\)\s+\S|\d{1,2}:\d{2}(?::\d{2})?\b|\d{4}-\d{2}-\d{2}\b|\[\d)",
    )
    .unwrap()
});

/// `- item`, `1. item`, `(a) item`, or a log line starting with a time or ISO date.
fn is_list_item(l: &str) -> bool {
    LIST_ITEM.is_match(l)
}

static FIELD_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<label>[A-Z][A-Za-z0-9'&/().-]*(?: [A-Za-z0-9'&/().-]+){0,3}):\s+\S").unwrap()
});

/// `To: All staff`, `Meeting date: 9 September`.
fn is_field_line(l: &str) -> bool {
    FIELD_LINE
        .captures(l)
        .is_some_and(|c| c["label"].chars().count() <= 30)
}

fn looks_like_heading(l: &str) -> bool {
    is_allcaps_heading(l) || chapter_rank(l).is_some() || hash_heading(l).is_some()
}

fn underline_char(l: &str) -> Option<char> {
    let first = l.chars().next()?;
    (matches!(first, '=' | '-') && l.chars().count() >= 3 && l.chars().all(|c| c == first))
        .then_some(first)
}

static HASH_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)(?:\s+#+)?\s*$").unwrap());

fn hash_heading(l: &str) -> Option<(u8, String)> {
    let c = HASH_HEADING.captures(l)?;
    Some((c[1].len() as u8, c[2].trim().to_string()))
}

static CHAPTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<kw>VOLUME|Volume|VOL\.|Vol\.|BOOK|Book|PART|Part|CHAPTER|Chapter|CHAP\.|Chap\.|LETTER|Letter|STAVE|Stave)\s+(?:(?:THE|The|the)\s+)?(?P<num>[IVXLCDM]+|[ivxlcdm]+|\d{1,4}|(?i:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|twenty|first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth|thirteenth|fourteenth|fifteenth|sixteenth|seventeenth|eighteenth|nineteenth|twentieth|last))\b(?P<rest>.*)$",
    )
    .unwrap()
});

static ROMAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^M{0,4}(?:CM|CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$").unwrap()
});

/// Rank of a chapter-like heading line: 1 = VOLUME, 2 = BOOK/PART, 3 = CHAPTER/LETTER/STAVE.
fn chapter_rank(l: &str) -> Option<u8> {
    // A line that opens an editorial note ("[Illustration: Chapter 34]") is not a heading, but
    // the last line of a caption that ends with the chapter label ("Chapter I.]") is.
    if l.chars().count() > 80 || l.contains('[') {
        return None;
    }
    let c = CHAPTER.captures(strip_note_end(l))?;
    let num = &c["num"];
    if num.chars().all(|ch| ch.is_ascii_alphabetic())
        && num.chars().all(|ch| "IVXLCDMivxlcdm".contains(ch))
        && !ROMAN.is_match(num)
    {
        return None;
    }
    let rest = &c["rest"];
    let rest_ok = rest.is_empty()
        || rest.starts_with(['.', ':', ',', ')', '—', '–', '-'])
        || rest.trim_start().starts_with(|ch: char| {
            ch.is_uppercase() || ch.is_ascii_digit() || "\"“‘'([".contains(ch)
        });
    if !rest_ok {
        return None;
    }
    Some(match &c["kw"].to_uppercase()[..] {
        "VOLUME" | "VOL." => 1,
        "BOOK" | "PART" => 2,
        _ => 3,
    })
}

/// `Chapter I.]` → `Chapter I.`
fn strip_note_end(l: &str) -> &str {
    l.trim_end_matches(']').trim_end()
}

static STANDALONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:PREFACE|Preface|INTRODUCTION|Introduction|PROLOGUE|Prologue|EPILOGUE|Epilogue|AFTERWORD|Afterword|FOREWORD|Foreword|CONCLUSION|Conclusion|APPENDIX|Appendix)\.?$",
    )
    .unwrap()
});

fn is_allcaps_heading(l: &str) -> bool {
    let n = l.chars().count();
    if !(2..=70).contains(&n) || l.chars().any(char::is_lowercase) {
        return false;
    }
    let letters = l.chars().filter(|c| c.is_alphabetic()).count();
    let visible = l.chars().filter(|c| !c.is_whitespace()).count();
    letters >= 2
        && letters * 2 >= visible
        && !l.ends_with(['.', ',', ';'])
        && !l.contains(": ")
        && word_count(l) <= 10
        && !is_list_item(l)
}

static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?P<num>\d{1,2}(?:\.\d{1,2}){0,3})\.?\s+(?P<rest>\S.*)$").unwrap()
});

/// `3. Root cause` → depth 1, `2.1 Scope` → depth 2.
fn numbered_heading(l: &str) -> Option<u8> {
    let c = NUMBERED.captures(l)?;
    let rest = c["rest"].trim_end_matches(':');
    let ok = l.chars().count() <= 80
        && rest.starts_with(char::is_uppercase)
        && word_count(rest) <= 12
        && !rest.ends_with(['.', ',', ';', '!', '?']);
    ok.then(|| c["num"].split('.').count() as u8)
}

static DATELINE: LazyLock<Regex> = LazyLock::new(|| {
    let month = r"(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?";
    Regex::new(&format!(
        r"(?i)^(?:[\p{{L}} .'-]+,\s*)?(?:\d{{1,2}}(?:st|nd|rd|th)?\s+{month},?\s+\d{{4}}|{month}\s+\d{{1,2}}(?:st|nd|rd|th)?,?\s+\d{{4}}|\d{{4}}-\d{{2}}-\d{{2}}|\d{{1,2}}[./]\d{{1,2}}[./]\d{{2,4}})$"
    ))
    .unwrap()
});

/// Could this first line be the document's title?
fn is_title_line(l: &str) -> bool {
    let lower = l.to_lowercase();
    let bare_number = ROMAN.is_match(l.trim_end_matches('.'))
        || l.trim_end_matches('.').chars().all(|c| c.is_ascii_digit());
    l.chars().count() < 80
        && l.chars().any(char::is_alphabetic)
        && !bare_number
        && !l.starts_with('[') // an editorial note such as "[Illustration: ...]"
        && !l.ends_with(['.', ',', ';'])
        && !is_list_item(l)
        && !is_field_line(l)
        && underline_char(l).is_none()
        && chapter_rank(l).is_none()
        && !lower.starts_with("dear ")
        && !DATELINE.is_match(l)
}

/// Take the title from the first line, removing it from the body. `None` → use the file stem.
fn take_first_line_title(blocks: &mut Vec<Vec<String>>, wrap: &Wrap) -> Option<String> {
    let first = blocks.first()?;
    let l0 = first[0].clone();
    let (title, consumed) = if first.len() >= 2
        && underline_char(&first[1]).is_some()
        && underline_char(&l0).is_none()
        && l0.chars().count() < 100
    {
        (l0, 2)
    } else if let Some((_, t)) = hash_heading(&l0) {
        (t, 1)
    } else if is_title_line(&l0) && (first.len() == 1 || !should_join(&l0, &first[1], wrap)) {
        (l0, 1)
    } else {
        return None;
    };
    let first = &mut blocks[0];
    first.drain(..consumed);
    if first.is_empty() {
        blocks.remove(0);
    }
    Some(title)
}

// ── Headings ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Family {
    Chapter,
    Hash,
    Underline,
    AllCaps,
    Numbered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Style {
    family: Family,
    depth: u8,
}

#[derive(Debug)]
enum Item {
    Heading {
        style: Style,
        text: String,
        /// The lines the heading came from (restored if it turns out not to be a heading).
        orig: Vec<String>,
        /// The heading is a single line (a title paragraph may follow).
        single_line: bool,
    },
    Body(Vec<String>),
}

impl Item {
    fn style(&self) -> Option<Style> {
        match self {
            Item::Heading { style, .. } => Some(*style),
            Item::Body(_) => None,
        }
    }
    fn words(&self) -> usize {
        match self {
            Item::Heading { .. } => 0,
            Item::Body(lines) => lines.iter().map(|l| word_count(l)).sum(),
        }
    }
}

fn join_heading(a: &str, b: &str) -> String {
    if a.ends_with(['.', ':', '—', '–', '-']) {
        format!("{a} {b}")
    } else {
        format!("{a}: {b}")
    }
}

fn heading_then_rest(style: Style, text: String, mut block: Vec<String>, n: usize) -> Vec<Item> {
    let rest = block.split_off(n);
    let mut out = vec![Item::Heading {
        style,
        text,
        single_line: block.len() == 1,
        orig: block,
    }];
    if !rest.is_empty() {
        out.push(Item::Body(rest));
    }
    out
}

fn classify(block: Vec<String>, gutenberg: bool) -> Vec<Item> {
    let l0 = block[0].clone();
    if !gutenberg {
        if let Some((depth, text)) = hash_heading(&l0) {
            let style = Style {
                family: Family::Hash,
                depth,
            };
            return heading_then_rest(style, text, block, 1);
        }
        if block.len() >= 2 {
            if let Some(ch) = underline_char(&block[1]) {
                if underline_char(&l0).is_none() && l0.chars().count() <= 100 && !is_list_item(&l0)
                {
                    let depth = if ch == '=' { 1 } else { 2 };
                    let style = Style {
                        family: Family::Underline,
                        depth,
                    };
                    return heading_then_rest(style, l0, block, 2);
                }
            }
        }
    }
    if let Some(rank) = chapter_rank(&l0) {
        let style = Style {
            family: Family::Chapter,
            depth: rank,
        };
        if block[1..].iter().any(|l| chapter_rank(l).is_some()) {
            return vec![Item::Body(block)]; // a contents list
        }
        let head = strip_note_end(&l0).to_string();
        if block.len() == 2 && block[1].chars().count() <= 80 && !is_list_item(&block[1]) {
            let text = join_heading(&head, &block[1]);
            return heading_then_rest(style, text, block, 2);
        }
        return heading_then_rest(style, head, block, 1);
    }
    if block.len() == 1 {
        if gutenberg {
            if STANDALONE.is_match(&l0) {
                let style = Style {
                    family: Family::Chapter,
                    depth: 3,
                };
                let text = l0.trim_end_matches('.').to_string();
                return heading_then_rest(style, text, block, 1);
            }
        } else if is_allcaps_heading(&l0) {
            let style = Style {
                family: Family::AllCaps,
                depth: 1,
            };
            let text = l0.trim_end_matches(':').trim().to_string();
            return heading_then_rest(style, text, block, 1);
        } else if let Some(depth) = numbered_heading(&l0) {
            let style = Style {
                family: Family::Numbered,
                depth,
            };
            let text = l0.trim_end_matches(':').trim().to_string();
            return heading_then_rest(style, text, block, 1);
        }
    }
    vec![Item::Body(block)]
}

/// A one-line paragraph right after `CHAPTER IV` that is the chapter's title.
fn is_chapter_title_line(l: &str) -> bool {
    let n = l.chars().count();
    n <= 70
        && l.chars().any(char::is_alphabetic)
        && word_count(l) <= 12
        && !l.starts_with(['[', '"', '“', '‘', '\'', '('])
        && !is_list_item(l)
        && !l.ends_with([',', ';', ':'])
        && (!l.ends_with(['.', '!', '?']) || !l.chars().any(char::is_lowercase))
        && chapter_rank(l).is_none()
}

fn demote_false_headings(items: &mut [Item], gutenberg: bool) {
    demote_pass(items, gutenberg);
    // A plain text with real chapter headings is a book. Its ALL-CAPS and numbered one-line
    // paragraphs are letter signatures, emphasis or lists far more often than sections, so
    // only the chapter structure is kept (PREFACE-style words join it), then re-checked.
    let book = !gutenberg
        && items
            .iter()
            .any(|it| it.style().is_some_and(|s| s.family == Family::Chapter));
    if book {
        for it in items.iter_mut() {
            let Item::Heading {
                style, text, orig, ..
            } = it
            else {
                continue;
            };
            if !matches!(style.family, Family::AllCaps | Family::Numbered) {
                continue;
            }
            if STANDALONE.is_match(text) {
                *style = Style {
                    family: Family::Chapter,
                    depth: 3,
                };
            } else {
                let lines = std::mem::take(orig);
                *it = Item::Body(lines);
            }
        }
        demote_pass(items, true);
    }
}

fn demote_pass(items: &mut [Item], gutenberg: bool) {
    let heads: Vec<usize> = (0..items.len())
        .filter(|&i| items[i].style().is_some())
        .collect();
    let mut demote = vec![false; items.len()];
    for (k, &i) in heads.iter().enumerate() {
        let style = items[i].style().unwrap();
        let next = heads.get(k + 1).copied();
        let end = next.unwrap_or(items.len());
        let next_style = next.and_then(|j| items[j].style());
        if style.family == Family::Chapter {
            // Don't count a chapter title paragraph as chapter text.
            let mut from = i + 1;
            if let (
                Item::Heading {
                    single_line: true, ..
                },
                Some(Item::Body(lines)),
            ) = (&items[i], items.get(from))
            {
                if from < end && lines.len() == 1 && is_chapter_title_line(&lines[0]) {
                    from += 1;
                }
            }
            let words: usize = items[from.min(end)..end].iter().map(Item::words).sum();
            let next_is_child =
                next_style.is_some_and(|s| s.family != Family::Chapter || s.depth > style.depth);
            if words < MIN_CHAPTER_WORDS && !next_is_child {
                demote[i] = true;
            }
        } else {
            let words: usize = items[i + 1..end].iter().map(Item::words).sum();
            let same_next = words == 0 && next_style == Some(style);
            let same_prev = k > 0 && {
                let p = heads[k - 1];
                items[p].style() == Some(style)
                    && items[p + 1..i].iter().map(Item::words).sum::<usize>() == 0
            };
            let trailing_empty = next.is_none() && words == 0;
            if same_next || same_prev || trailing_empty {
                demote[i] = true;
            }
        }
    }
    if !gutenberg {
        let chapters = heads
            .iter()
            .filter(|&&i| {
                !demote[i]
                    && items[i]
                        .style()
                        .is_some_and(|s| s.family == Family::Chapter)
            })
            .count();
        if chapters < 2 {
            for &i in &heads {
                if items[i]
                    .style()
                    .is_some_and(|s| s.family == Family::Chapter)
                {
                    demote[i] = true;
                }
            }
        }
    }
    for (i, d) in demote.into_iter().enumerate() {
        if d {
            if let Item::Heading { orig, .. } = &mut items[i] {
                items[i] = Item::Body(std::mem::take(orig));
            }
        }
    }
}

fn absorb_chapter_titles(items: &mut Vec<Item>) {
    // One pass into a new Vec (removing in place shifted the tail for every chapter:
    // quadratic in the number of chapters).
    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    let mut just_absorbed = false;
    for item in std::mem::take(items) {
        if !just_absorbed {
            if let (
                Some(Item::Heading {
                    style,
                    single_line: true,
                    text,
                    ..
                }),
                Item::Body(lines),
            ) = (out.last_mut(), &item)
            {
                if style.family == Family::Chapter && lines.len() == 1 && is_chapter_title_line(&lines[0]) {
                    *text = join_heading(text, &lines[0]);
                    just_absorbed = true;
                    continue;
                }
            }
        }
        just_absorbed = false;
        out.push(item);
    }
    *items = out;
}

/// Heading levels: styles ordered by the first appearance of their family, then by depth.
struct Levels(Vec<(usize, u8)>, Vec<Family>);

impl Levels {
    fn new(items: &[Item]) -> Self {
        let mut families = Vec::new();
        let mut keys = Vec::new();
        for s in items.iter().filter_map(Item::style) {
            if !families.contains(&s.family) {
                families.push(s.family);
            }
            let key = (
                families.iter().position(|f| *f == s.family).unwrap(),
                s.depth,
            );
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys.sort_unstable();
        Levels(keys, families)
    }

    fn of(&self, s: Style) -> u32 {
        let fam = self.1.iter().position(|f| *f == s.family).unwrap_or(0);
        self.0
            .iter()
            .position(|k| *k == (fam, s.depth))
            .unwrap_or(0) as u32
            + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(p: &Parsed) -> Vec<Vec<String>> {
        p.sections.iter().map(|s| s.heading_path.clone()).collect()
    }

    #[test]
    fn chapter_rank_accepts_common_forms() {
        assert_eq!(chapter_rank("CHAPTER I."), Some(3));
        assert_eq!(chapter_rank("Chapter 12"), Some(3));
        assert_eq!(chapter_rank("CHAPTER 1. Loomings."), Some(3));
        assert_eq!(chapter_rank("STAVE ONE"), Some(3));
        assert_eq!(chapter_rank("Letter 4"), Some(3));
        assert_eq!(chapter_rank("BOOK THE FIRST--Recalled to Life"), Some(2));
        assert_eq!(chapter_rank("Book the First--Recalled to Life"), Some(2));
        assert_eq!(chapter_rank("PART II"), Some(2));
        assert_eq!(chapter_rank("VOLUME III"), Some(1));
    }

    #[test]
    fn chapter_rank_rejects_prose_and_bad_numerals() {
        assert_eq!(chapter_rank("Part I think was the best"), None);
        assert_eq!(chapter_rank("chapter 3 of the manual"), None);
        assert_eq!(chapter_rank("CHAPTER IIII"), None);
        assert_eq!(chapter_rank("Booklet 3"), None);
    }

    #[test]
    fn hard_wrapped_paragraphs_are_joined_but_lists_and_fields_are_not() {
        let text = "Office memo\n\n\
To: All staff\n\
From: Facilities\n\
Date: 3 March\n\n\
The building will be closed for maintenance on Saturday while the\n\
contractors replace the lifts and repaint the stairwells on every\n\
floor, so please take your laptops home on Friday evening before you\n\
leave. Bring them back on Monday morning when the doors reopen.\n\n\
Things to take home:\n\
- your laptop and its charger\n\
- any confidential paper files\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("Office memo"));
        assert_eq!(p.sections.len(), 1);
        let paras: Vec<&str> = p.sections[0].text.split("\n\n").collect();
        assert_eq!(paras[0], "To: All staff\nFrom: Facilities\nDate: 3 March");
        assert!(paras[1].starts_with(
            "The building will be closed for maintenance on Saturday while the contractors replace"
        ));
        assert!(
            !paras[1].contains('\n'),
            "wrapped prose should be one line: {:?}",
            paras[1]
        );
        assert_eq!(
            paras[2],
            "Things to take home:\n- your laptop and its charger\n- any confidential paper files"
        );
    }

    #[test]
    fn unwrapped_text_keeps_line_breaks() {
        let text = "Log\n\n03:12 Certificate expires. Northline handshakes start failing.\n03:15 Alert fires.\n03:22 On-call is paged after the decline rate passes 12 percent for ten minutes.\n";
        let p = parse(text);
        assert_eq!(p.sections[0].text.lines().count(), 3);
    }

    #[test]
    fn plain_headings_allcaps_numbered_underlined() {
        let text = "Team handbook\n=============\n\nWelcome to the team. Read this first.\n\nKEY DATES\n\nThe move happens on 13 March and the office reopens on Monday.\n\n1. Summary\n\nThe certificate expired at 03:12 and nobody noticed for ten minutes.\n\nParking\n-------\n\nThere are eighteen spaces, given out by lottery each quarter.\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("Team handbook"));
        assert_eq!(
            paths(&p),
            vec![
                vec![],
                vec!["KEY DATES".to_string()],
                vec!["KEY DATES".to_string(), "1. Summary".to_string()],
                vec![
                    "KEY DATES".to_string(),
                    "1. Summary".to_string(),
                    "Parking".to_string()
                ],
            ]
        );
        assert!(!p.sections[0].text.contains("Team handbook"));
    }

    #[test]
    fn numbered_list_paragraphs_are_not_headings() {
        let text = "Actions\n\nWe agreed on the following.\n\n1. Owen adds an alert\n\n2. Maria rotates the keys\n\n3. Jun updates the runbook\n\nThat is all for this week, thanks everyone for coming along.\n";
        let p = parse(text);
        assert_eq!(p.sections.len(), 1, "{:?}", p.sections);
        assert!(p.sections[0].text.contains("1. Owen adds an alert"));
        assert!(p.sections[0].text.contains("3. Jun updates the runbook"));
    }

    #[test]
    fn letter_dateline_and_salutation_are_not_titles() {
        let p = parse(
            "Szentmarot, 2 October 2026\n\nMy dear Zsofi,\n\nThank you for the photographs.\n",
        );
        assert_eq!(p.title, None);
        assert!(p.sections[0].text.starts_with("Szentmarot, 2 October 2026"));
        let p = parse("Dear Sam,\n\nThanks.\n");
        assert_eq!(p.title, None);
    }

    #[test]
    fn long_or_sentence_first_line_is_not_a_title() {
        let p = parse("This is a sentence.\n\nMore.\n");
        assert_eq!(p.title, None);
        let long = "x".repeat(85);
        assert_eq!(parse(&format!("{long}\n\nbody\n")).title, None);
    }

    #[test]
    fn hard_wrapped_first_line_is_not_a_title() {
        let text = "It was the best of times, it was the worst of times, it was the age of\n\
wisdom, it was the age of foolishness, it was the epoch of belief, it\n\
was the epoch of incredulity, it was the season of Light, it was the\n\
season of Darkness, it was the spring of hope, it was the winter.\n";
        let p = parse(text);
        assert_eq!(p.title, None);
        assert!(p.sections[0].text.starts_with(
            "It was the best of times, it was the worst of times, it was the age of wisdom"
        ));
    }

    #[test]
    fn line_per_paragraph_files_split_into_paragraphs() {
        let mut text = String::from("A Book\n\n");
        text.push_str("CHAPTER I. The Start\n");
        // Unwrapped paragraphs: lines of very different lengths, mostly long.
        for i in 0..12 {
            let filler = "and it keeps going with more words ".repeat(2 + i % 5);
            text.push_str(&format!(
                "Paragraph {i} of the first chapter starts here {filler}until it stops.\n"
            ));
        }
        text.push_str("CHAPTER II. The End\n");
        for i in 0..12 {
            let filler = "and it keeps going with more words ".repeat(2 + i % 4);
            text.push_str(&format!(
                "Paragraph {i} of the second chapter starts here {filler}until it stops.\n"
            ));
        }
        let p = parse(&text);
        assert_eq!(
            paths(&p),
            vec![
                vec!["CHAPTER I. The Start".to_string()],
                vec!["CHAPTER II. The End".to_string()]
            ]
        );
        assert_eq!(p.sections[0].text.split("\n\n").count(), 12);
    }

    #[test]
    fn book_without_gutenberg_markers_keeps_chapters_only() {
        let text = "My Novel\n\n[Illustration]\n\nPREFACE\n\nA few words about why this book was written at all.\n\n\
CHAPTER I.\n\nIt was a cold night and the wind howled over the moor all evening long.\n\n\
Yours faithfully,\n\n\u{201c}CAROLINE BINGLEY.\u{201d}\n\nMore text in chapter one continues here for a while.\n\n\
CHAPTER II.\n\nMorning came and the sun rose over the hills to the east.\n\nTHE END\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("My Novel"));
        assert_eq!(
            paths(&p),
            vec![
                vec!["PREFACE".to_string()],
                vec!["CHAPTER I.".to_string()],
                vec!["CHAPTER II.".to_string()]
            ]
        );
        assert!(p.sections[1]
            .text
            .contains("\u{201c}CAROLINE BINGLEY.\u{201d}"));
        assert!(p.sections[2].text.ends_with("THE END"));
        assert!(!p.sections.iter().any(|s| s.text.contains("[Illustration]")));
    }

    #[test]
    fn editorial_notes_and_bare_numerals_are_not_titles_or_chapters() {
        assert_eq!(
            parse("[Illustration: A man at a gate]\n\nThe story begins.\n").title,
            None
        );
        assert_eq!(
            parse("I\n\nOne morning, as Gregor woke from troubled dreams.\n").title,
            None
        );
        assert_eq!(chapter_rank("[Illustration: Chapter I.]"), None);
        assert_eq!(chapter_rank("_Chapter I.]"), None);
        // The last line of a caption that is the chapter label.
        assert_eq!(chapter_rank("Chapter I.]"), Some(3));
        let p = parse("Book\n\n[Illustration: TITLE\n\nChapter I.]\n\nIt is a truth universally acknowledged, that a single man in possession.\n\nChapter II.\n\nMr. Bennet was among the earliest of those who waited on Mr. Bingley.\n");
        assert_eq!(
            paths(&p),
            vec![
                vec![],
                vec!["Chapter I.".to_string()],
                vec!["Chapter II.".to_string()]
            ]
        );
    }

    #[test]
    fn gutenberg_contents_entries_separated_by_blank_lines_stay_text() {
        let text = "Title: Sea Tales\nAuthor: H. M.\n\n*** START OF THE PROJECT GUTENBERG EBOOK SEA TALES ***\n\n\
CONTENTS\n\nCHAPTER 1. Loomings.\n\nCHAPTER 2. The Carpet-Bag.\n\n\
CHAPTER 1. Loomings.\n\nCall me Ishmael. Some years ago, never mind how long precisely, having little money.\n\n\
CHAPTER 2. The Carpet-Bag.\n\nI stuffed a shirt or two into my old carpet-bag, tucked it under my arm, and started.\n\n\
*** END OF THE PROJECT GUTENBERG EBOOK SEA TALES ***\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("Sea Tales by H. M."));
        assert_eq!(
            paths(&p),
            vec![
                vec![],
                vec!["CHAPTER 1. Loomings.".to_string()],
                vec!["CHAPTER 2. The Carpet-Bag.".to_string()]
            ]
        );
        assert_eq!(
            p.sections[0].text,
            "CONTENTS\n\nCHAPTER 1. Loomings.\n\nCHAPTER 2. The Carpet-Bag."
        );
    }

    #[test]
    fn strip_italics_keeps_snake_case() {
        assert_eq!(
            strip_italics("_very_ odd and snake_case _x_"),
            "very odd and snake_case x"
        );
    }

    #[test]
    fn gutenberg_header_title_and_marker_fallback() {
        let text = "The Project Gutenberg eBook of Tiny Tales, by Ann Author\n\n*** START OF THE PROJECT GUTENBERG EBOOK TINY TALES ***\n\nOnce upon a time.\n\n*** END OF THE PROJECT GUTENBERG EBOOK TINY TALES ***\nlicence text\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("Tiny Tales by Ann Author"));
        assert_eq!(p.sections.len(), 1);
        assert_eq!(p.sections[0].text, "Once upon a time.");

        let text = "*** START OF THE PROJECT GUTENBERG EBOOK TINY TALES ***\n\nOnce.\n";
        assert_eq!(parse(text).title.as_deref(), Some("Tiny Tales"));
    }

    #[test]
    fn a_note_quoting_the_start_marker_keeps_its_text_and_title() {
        let text = "Parsing notes for the ebook importer\n\nWe download books from the archive and strip the licence.\n\nThe start of the text is marked like this:\n\n*** START OF THE PROJECT GUTENBERG EBOOK MOBY DICK ***\n\nEverything after that line is the book itself.\n";
        let p = parse(text);
        assert_eq!(p.title.as_deref(), Some("Parsing notes for the ebook importer"));
        let all: String = p.sections.iter().map(|s| s.text.clone()).collect::<Vec<_>>().join("\n\n");
        assert!(all.contains("We download books from the archive") && all.contains("Everything after that line"), "{all}");
    }

    fn roman(mut n: usize) -> String {
        let mut out = String::new();
        for (v, r) in [(10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
            while n >= v {
                out.push_str(r);
                n -= v;
            }
        }
        out
    }

    #[test]
    fn many_chapters_with_title_lines_parse_in_linear_time() {
        let chapters: String = (1..=80_000)
            .map(|i| {
                format!(
                    "CHAPTER {}\n\nThe Long Night\n\nIt was dark in chapter {i}. The wind howled across the moor, and nobody in the\nhouse slept until the grey morning finally came over the hills.\n\n",
                    roman(i % 40 + 1)
                )
            })
            .collect();
        let start = std::time::Instant::now();
        let p = parse(&chapters);
        // Debug build: the quadratic version took minutes here.
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "{:?}", start.elapsed());
        let headings: Vec<&str> = p.sections.iter().filter_map(|s| s.heading_path.last().map(String::as_str)).collect();
        assert!(headings.contains(&"CHAPTER II: The Long Night"), "{:?}", &headings[..5.min(headings.len())]);
        assert!(p.sections.iter().any(|s| s.text.contains("It was dark in chapter 80000.")));
    }
}
