//! Helpers shared by the format parsers: section building and whitespace/character cleanup.

use crate::knowledge::Section;

/// What a format parser produces. `load_document` adds source, format and hash, falls back
/// to the file stem when `title` is `None`, and normalises every section.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub title: Option<String>,
    pub sections: Vec<Section>,
}

/// Builds [`Section`]s from a stream of headings and paragraphs, keeping a heading stack.
///
/// A heading of level `L` closes every open heading of level `>= L`. Paragraphs are
/// attached to the current heading path. Sections with no text are never emitted (their
/// headings still appear in the paths of the sections below them).
#[derive(Debug, Default)]
pub(crate) struct SectionBuilder {
    sections: Vec<Section>,
    stack: Vec<(u32, String)>,
    paras: Vec<String>,
}

impl SectionBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a new section under `text` at `level` (smaller = outer). Empty headings are ignored.
    pub fn heading(&mut self, level: u32, text: &str) {
        let text = collapse_ws(&clean_chars(text));
        if text.is_empty() {
            return;
        }
        self.flush();
        while matches!(self.stack.last(), Some((l, _)) if *l >= level) {
            self.stack.pop();
        }
        self.stack.push((level, text));
    }

    /// Start a new section at the document root (empty heading path). Used where the
    /// document's own title heading would otherwise open a section: the title already
    /// labels every chunk, so it is not repeated in heading paths.
    pub fn root(&mut self) {
        self.flush();
        self.stack.clear();
    }

    /// Append a paragraph to the current section. Blank paragraphs are ignored.
    pub fn paragraph(&mut self, text: &str) {
        let t = text.trim();
        if !t.is_empty() {
            self.paras.push(t.to_string());
        }
    }

    fn flush(&mut self) {
        if self.paras.is_empty() {
            return;
        }
        self.sections.push(Section {
            heading_path: self.stack.iter().map(|(_, t)| t.clone()).collect(),
            text: std::mem::take(&mut self.paras).join("\n\n"),
        });
    }

    pub fn finish(mut self) -> Vec<Section> {
        self.flush();
        self.sections
    }
}

/// Collapse every run of whitespace (including newlines) to one space and trim.
pub(crate) fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Collapse whitespace within each line, drop empty lines, keep the line breaks.
pub(crate) fn collapse_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.lines() {
        let l = collapse_ws(line);
        if l.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&l);
    }
    out
}

/// Character-level cleanup applied to all extracted text:
/// no-break and other fixed-width spaces become plain spaces; soft hyphens, zero-width
/// characters and byte-order marks are removed; typographic ligatures (common in PDFs) are
/// expanded; control characters other than `\n` and `\t` are dropped.
pub(crate) fn clean_chars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{2000}'..='\u{200a}' | '\u{3000}' => {
                out.push(' ')
            }
            '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{2060}' | '\u{feff}' => {}
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            '\n' | '\t' => out.push(c),
            '\r' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Number of whitespace-separated words.
pub(crate) fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

/// A loose comparison key: lowercase alphanumerics separated by single spaces.
pub(crate) fn norm_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.extend(c.to_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// Shorten `s` to at most `max` characters, cutting at a word boundary when possible.
pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    match cut.rfind(' ') {
        Some(i) if i > max / 2 => cut[..i].trim_end().to_string(),
        _ => cut,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_nests_and_pops_headings() {
        let mut b = SectionBuilder::new();
        b.paragraph("intro");
        b.heading(2, "A");
        b.heading(3, "A.1");
        b.paragraph("under a1");
        b.heading(2, "B");
        b.paragraph("under b");
        b.root();
        b.paragraph("back at root");
        let s = b.finish();
        let paths: Vec<Vec<String>> = s.iter().map(|s| s.heading_path.clone()).collect();
        assert_eq!(
            paths,
            vec![
                vec![],
                vec!["A".to_string(), "A.1".to_string()],
                vec!["B".to_string()],
                vec![],
            ]
        );
        assert_eq!(s[1].text, "under a1");
    }

    #[test]
    fn builder_skips_empty_sections_and_joins_paragraphs() {
        let mut b = SectionBuilder::new();
        b.heading(1, "Empty");
        b.heading(1, "Full");
        b.paragraph("one");
        b.paragraph("   ");
        b.paragraph("two");
        let s = b.finish();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].heading_path, vec!["Full".to_string()]);
        assert_eq!(s[0].text, "one\n\ntwo");
    }

    #[test]
    fn clean_chars_fixes_pdf_and_web_artifacts() {
        assert_eq!(
            clean_chars("a\u{a0}b\u{ad}c\u{200b}d\u{fb01}x\u{7}"),
            "a bcdfix"
        );
    }

    #[test]
    fn norm_key_ignores_case_and_punctuation() {
        assert_eq!(
            norm_key("  The *Kestrel*  Runbook! "),
            "the kestrel runbook"
        );
    }

    #[test]
    fn truncate_cuts_at_word_boundary() {
        assert_eq!(truncate_chars("alpha beta gamma", 12), "alpha beta");
        assert_eq!(truncate_chars("short", 12), "short");
    }
}
