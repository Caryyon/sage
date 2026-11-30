//! Heading-aware chunking: [`Document`] → [`Chunk`]s sized for the embedder's token window.
//!
//! Rules (docs/v0.7-learning-design.md, "knowledge"):
//! - A chunk never spans two sections; it carries its section's `heading_path`.
//! - `embed_text` is `"{title} > {heading} > …\n\n{text}"` (empty parts omitted, so a document
//!   with no title and no headings embeds the bare text). A first heading equal to the title
//!   (a markdown H1 that is also the title) is not repeated.
//! - Tokens are estimated per sentence as the larger of `words × 1.35` and the number of word
//!   pieces a WordPiece tokenizer makes at least: each run of letters, each CJK character, each
//!   punctuation or symbol character, and one per three digits ([`estimate_tokens`]). Prose
//!   is governed by the per-word rate; tables, IPs, ports and IDs (`host-100 | 10.2.45.158 |
//!   80100`, ~18 real tokens for 7 words) by the piece count, so they can't overflow the
//!   window. Chunks are packed paragraph-first, then sentence by sentence, to ~60 % of
//!   `max_tokens`; the estimate for the whole `embed_text` (header included) never exceeds
//!   `max_tokens`. The 40 % headroom absorbs the estimate's remaining error (rare words that
//!   split into several pieces).
//! - Each line of a table (`a | b | c`, as the ingest emits rows) is a unit of its own, so a
//!   table is cut between rows, never inside one.
//! - Consecutive chunks of a section overlap by one sentence (the last sentence of a chunk
//!   starts the next one). The overlap is skipped when it can't fit under the cap, when the
//!   previous chunk is that single sentence (the next chunk would contain it entirely), and
//!   between the pieces of a split giant sentence.
//! - Text is never cut mid-sentence, except a single sentence longer than the cap, which is
//!   split into pieces of about the target size on whitespace (preferring line breaks), or
//!   between CJK characters in text without spaces. `。！？` end sentences like `.!?`.
//! - `Chunk::text` is an exact slice of the section text, so paragraph breaks and list layout are
//!   preserved for display. Ordinals are 0-based and run across the whole document.
//!
//! Degenerate case: if `max_tokens` is too small to hold even one word after the header, the
//! header is dropped first and each chunk still holds at least one word.

use super::types::{Chunk, Document};

/// Chunks are packed to this fraction of `max_tokens` (the cap stays `max_tokens`).
pub const TARGET_FRACTION: f64 = 0.6;

/// Estimated embedder tokens of `text`: `max(ceil(words × 1.35), word pieces)` (see the
/// module docs).
pub fn estimate_tokens(text: &str) -> usize {
    cost_of(text).div_ceil(100)
}

/// [`estimate_tokens`] in hundredths of a token, unrounded (so costs of parts add up).
fn cost_of(text: &str) -> usize {
    (text.split_whitespace().count() * 135).max(word_pieces(text) * 100)
}

/// A lower bound on the WordPiece tokens of `text`: runs of letters count one, CJK characters
/// one each, digits one per three, every other non-space character one.
fn word_pieces(text: &str) -> usize {
    let mut pieces = 0;
    let mut letters = false;
    let mut digits = 0usize;
    for c in text.chars() {
        if c.is_numeric() {
            digits += 1;
            letters = false;
            continue;
        }
        pieces += digits.div_ceil(3);
        digits = 0;
        if is_cjk(c) {
            pieces += 1;
            letters = false;
        } else if c.is_alphabetic() {
            if !letters {
                pieces += 1;
            }
            letters = true;
        } else {
            letters = false;
            if !c.is_whitespace() {
                pieces += 1;
            }
        }
    }
    pieces + digits.div_ceil(3)
}

/// Characters of scripts written without spaces between words (Han, kana, Thai), which
/// tokenizers and the lexical index treat one by one.
pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF     // Hiragana, Katakana
        | 0x3400..=0x4DBF   // CJK Extension A
        | 0x4E00..=0x9FFF   // CJK Unified Ideographs
        | 0xF900..=0xFAFF   // CJK Compatibility Ideographs
        | 0x31F0..=0x31FF   // Katakana phonetic extensions
        | 0x0E00..=0x0E7F   // Thai
        | 0x20000..=0x2FA1F // CJK Extensions B-F, compatibility supplement
    )
}

/// `ceil(words × 1.35)` in integer arithmetic (1.35 estimated embedder tokens per word).
#[cfg(test)]
fn tokens_for_words(words: usize) -> usize {
    (words * 135).div_ceil(100)
}

/// The largest word count whose token estimate fits in `tokens`.
fn words_for_tokens(tokens: usize) -> usize {
    tokens * 100 / 135
}

/// The context header for a chunk: title and heading path joined by `" > "`, empty parts
/// omitted, and a leading heading equal to the title not repeated.
pub fn context_header(title: &str, heading_path: &[String]) -> String {
    header_parts(title, heading_path).join(" > ")
}

/// `embed_text` for a chunk, without any length budgeting: `"{header}\n\n{text}"`, or just the
/// text when the header is empty. Useful to re-embed stored chunks (e.g. `sage reindex`).
pub fn embed_text_for(title: &str, heading_path: &[String], text: &str) -> String {
    let header = context_header(title, heading_path);
    if header.is_empty() {
        text.to_string()
    } else {
        format!("{header}\n\n{text}")
    }
}

fn header_parts<'a>(title: &'a str, heading_path: &'a [String]) -> Vec<&'a str> {
    let mut parts: Vec<&str> = Vec::with_capacity(heading_path.len() + 1);
    let title = title.trim();
    if !title.is_empty() {
        parts.push(title);
    }
    for h in heading_path {
        let h = h.trim();
        if h.is_empty() {
            continue;
        }
        if parts.last().is_some_and(|p| p.eq_ignore_ascii_case(h)) {
            continue;
        }
        parts.push(h);
    }
    parts
}

/// Build the header, shrinking it to at most `max_words` words: drop outer headings (keeping
/// the title and the most specific heading), then truncate.
fn fit_header(mut parts: Vec<&str>, max_words: usize) -> String {
    let count = |p: &[&str]| -> usize {
        p.iter().map(|s| s.split_whitespace().count()).sum::<usize>() + p.len().saturating_sub(1)
    };
    while count(&parts) > max_words && parts.len() > 2 {
        parts.remove(1);
    }
    let joined = parts.join(" > ");
    if count(&parts) <= max_words {
        return joined;
    }
    joined.split_whitespace().take(max_words).collect::<Vec<_>>().join(" ")
}

/// Split a document into chunks whose `embed_text` fits `max_tokens` (estimated).
pub fn chunk_document(doc: &Document, max_tokens: usize) -> Vec<Chunk> {
    // Budgets in hundredths of a token (see `cost_of`).
    let cap_total = max_tokens * 100;
    let target_total = (max_tokens as f64 * TARGET_FRACTION).round() as usize * 100;

    let mut out = Vec::new();
    let mut ordinal: u32 = 0;
    for section in &doc.sections {
        // The header may use at most a quarter of the window.
        let mut header = fit_header(header_parts(&doc.title, &section.heading_path), words_for_tokens(max_tokens) / 4);
        if cost_of(&header) > cap_total / 4 {
            // A header of IDs or numbers: keep what fits.
            let words: Vec<&str> = header.split_whitespace().collect();
            let mut n = words.len();
            while n > 0 && cost_of(&words[..n].join(" ")) > cap_total / 4 {
                n -= 1;
            }
            header = words[..n].join(" ");
        }
        let header_cost = cost_of(&header);
        let body_cap = cap_total.saturating_sub(header_cost).max(1);
        let body_target = target_total
            .saturating_sub(header_cost)
            .max(body_cap / 2)
            .clamp(1, body_cap);
        for (s, e) in pack_section(&section.text, body_target, body_cap) {
            let text = section.text[s..e].to_string();
            let embed_text = if header.is_empty() {
                text.clone()
            } else {
                format!("{header}\n\n{text}")
            };
            out.push(Chunk {
                heading_path: section.heading_path.clone(),
                text,
                embed_text,
                ordinal,
            });
            ordinal += 1;
        }
    }
    out
}

// ── Units: sentences (or pieces of giant sentences) as byte spans ───────────────────────────

#[derive(Clone, Copy, Debug)]
struct Unit {
    start: usize,
    end: usize,
    /// Estimated tokens, in hundredths (`cost_of`).
    words: usize,
    /// First unit of a paragraph.
    para_start: bool,
    /// A whitespace-split piece of a sentence longer than the cap (never used as overlap).
    piece: bool,
}

/// Pack a section's text into chunk byte spans. Every span is trimmed and non-empty.
fn pack_section(text: &str, target: usize, cap: usize) -> Vec<(usize, usize)> {
    let units = units_of(text, target, cap);
    if units.is_empty() {
        return Vec::new();
    }
    // Paragraph ranges in unit indices.
    let mut paras: Vec<(usize, usize)> = Vec::new();
    for (i, u) in units.iter().enumerate() {
        if u.para_start || i == 0 {
            paras.push((i, i + 1));
        } else if let Some(last) = paras.last_mut() {
            last.1 = i + 1;
        }
    }

    let mut p = Packer { units: &units, spans: Vec::new(), start: 0, end: 0, words: 0, fresh: 0 };
    for &(ps, pe) in &paras {
        let wp: usize = units[ps..pe].iter().map(|u| u.words).sum();
        // Prefer to start a paragraph in a new chunk rather than split it, unless the current
        // chunk is still small and the paragraph is too big for one chunk anyway.
        if p.fresh > 0 && p.words + wp > target && (wp <= target || p.words * 2 >= target) {
            p.break_before(ps);
        }
        if p.words + wp <= target || (wp <= target && p.fresh == 0) {
            // The whole paragraph fits (over the target only by a carried overlap sentence).
            if p.words + wp > cap {
                p.drop_overlap(ps);
            }
            p.take(ps, pe);
            continue;
        }
        for (u, unit) in units.iter().enumerate().take(pe).skip(ps) {
            if p.fresh > 0 && p.words + unit.words > target {
                p.break_before(u);
            }
            if p.words + unit.words > cap {
                p.drop_overlap(u);
            }
            p.take(u, u + 1);
        }
    }
    p.flush();
    p.spans
}

struct Packer<'a> {
    units: &'a [Unit],
    spans: Vec<(usize, usize)>,
    /// Current chunk = units[start..end].
    start: usize,
    end: usize,
    words: usize,
    /// Units in the current chunk that are not the carried-over overlap.
    fresh: usize,
}

impl Packer<'_> {
    fn take(&mut self, from: usize, to: usize) {
        debug_assert_eq!(from, self.end);
        if self.start == self.end {
            self.start = from;
        }
        self.end = to;
        self.words += self.units[from..to].iter().map(|u| u.words).sum::<usize>();
        self.fresh += to - from;
    }

    fn flush(&mut self) {
        if self.fresh > 0 {
            self.spans.push((self.units[self.start].start, self.units[self.end - 1].end));
        }
    }

    /// Emit the current chunk and start the next one with its last sentence as overlap.
    fn break_before(&mut self, next: usize) {
        debug_assert_eq!(next, self.end);
        self.flush();
        let last = self.end - 1;
        let single = self.end - self.start == 1;
        if self.fresh > 0 && !single && !self.units[last].piece && !self.units[next].piece {
            self.start = last;
            self.words = self.units[last].words;
        } else {
            self.start = next;
            self.words = 0;
        }
        self.end = next;
        self.fresh = 0;
    }

    /// Discard a carried-over overlap that doesn't fit with the next unit.
    fn drop_overlap(&mut self, next: usize) {
        if self.fresh == 0 {
            self.start = next;
            self.end = next;
            self.words = 0;
        }
    }
}

/// Split section text into units: paragraphs → blocks (list items, table rows) → sentences,
/// with sentences over the `cap` cost split into pieces of about the `target` cost.
fn units_of(text: &str, target: usize, cap: usize) -> Vec<Unit> {
    let mut units = Vec::new();
    for (ps, pe) in paragraph_spans(text) {
        let mut first = true;
        for (bs, be, content) in block_spans(text, ps, pe) {
            let mut sentences = Vec::new();
            sentence_spans_in(text, bs, be, content, &mut sentences);
            for (ss, se) in sentences {
                if text[ss..se].trim().is_empty() {
                    continue;
                }
                let cost = cost_of(&text[ss..se]);
                if cost <= cap {
                    units.push(Unit { start: ss, end: se, words: cost, para_start: first, piece: false });
                    first = false;
                } else {
                    for (a, b) in split_giant(text, ss, se, target) {
                        let cost = cost_of(&text[a..b]);
                        units.push(Unit { start: a, end: b, words: cost, para_start: first, piece: true });
                        first = false;
                    }
                }
            }
        }
    }
    units
}

/// Paragraphs: runs of non-blank lines, as trimmed byte spans.
fn paragraph_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    let mut last_end = 0;
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let line_start = pos;
        pos += line.len();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(s) = start.take() {
                spans.push((s, last_end));
            }
            continue;
        }
        if start.is_none() {
            start = Some(line_start + (line.len() - line.trim_start().len()));
        }
        last_end = line_start + line.trim_end().len();
    }
    if let Some(s) = start {
        spans.push((s, last_end));
    }
    spans
}

/// Blocks of a paragraph: each list item / table row starts a new block. Returns
/// `(start, end, content_start)` where `content_start` skips a list marker.
fn block_spans(text: &str, ps: usize, pe: usize) -> Vec<(usize, usize, usize)> {
    let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
    let mut pos = ps;
    for line in text[ps..pe].split_inclusive('\n') {
        let line_start = pos;
        pos += line.len();
        let lead = line.len() - line.trim_start().len();
        let content = line.trim();
        if content.is_empty() {
            continue;
        }
        let cs = line_start + lead;
        let ce = line_start + line.trim_end().len();
        // A table row as the ingest emits it ("cell | cell") stands alone, like a list item.
        let marker = list_marker_len(content).or_else(|| content.contains(" | ").then_some(0));
        if marker.is_some() || blocks.is_empty() {
            blocks.push((cs, ce, cs + marker.unwrap_or(0)));
        } else if let Some(b) = blocks.last_mut() {
            b.1 = ce;
        }
    }
    blocks
}

/// Byte length of a list marker (incl. the following space) at the start of a trimmed line:
/// `- `, `* `, `+ `, `• `, `1. `, `1) `, `a) `, `(a) `, `(1) `; a table row `|` has length 0.
fn list_marker_len(line: &str) -> Option<usize> {
    let mut chars = line.char_indices();
    let (_, c0) = chars.next()?;
    if c0 == '|' {
        return Some(0);
    }
    let after = |i: usize| line[i..].chars().next();
    if matches!(c0, '-' | '*' | '+' | '•' | '◦' | '‣' | '–' | '—') {
        let i = c0.len_utf8();
        return after(i).filter(|c| c.is_whitespace()).map(|_| i + 1);
    }
    // "(a) " / "(12) "
    if c0 == '(' {
        let close = line.find(')')?;
        let inner = &line[1..close];
        let ok = (!inner.is_empty() && inner.len() <= 3 && inner.chars().all(|c| c.is_ascii_digit()))
            || (inner.len() == 1 && inner.chars().all(|c| c.is_ascii_alphabetic()));
        return (ok && after(close + 1).is_some_and(|c| c.is_whitespace())).then_some(close + 2);
    }
    // "12. " / "12) " / "a) "
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let b = line.as_bytes().get(digits)?;
        if (*b == b'.' || *b == b')') && after(digits + 1).is_some_and(|c| c.is_whitespace()) {
            return Some(digits + 2);
        }
        return None;
    }
    if c0.is_ascii_alphabetic() && line.as_bytes().get(1) == Some(&b')') && after(2).is_some_and(|c| c.is_whitespace()) {
        return Some(3);
    }
    None
}

// ── Sentence splitting ───────────────────────────────────────────────────────────────────────

/// Abbreviations after which a period never ends a sentence.
const ABBREV_NEVER_END: &[&str] = &[
    "mr", "mrs", "ms", "mx", "dr", "prof", "st", "mt", "gen", "col", "capt", "cpt", "lt", "sgt",
    "maj", "cmdr", "adm", "rev", "hon", "gov", "sen", "rep", "pres", "supt", "messrs", "mme",
    "mlle", "vs", "cf", "viz", "approx", "ca", "esp", "incl", "dept", "univ", "assn", "bros",
];

/// Abbreviations after which a period doesn't end a sentence when a number follows.
const ABBREV_BEFORE_NUMBER: &[&str] = &[
    "no", "nos", "nr", "fig", "figs", "vol", "vols", "p", "pp", "ch", "chap", "sec", "art", "eq",
    "ref", "ed", "op", "tel", "ext", "pt", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep",
    "sept", "oct", "nov", "dec",
];

fn is_terminator(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…') || is_cjk_terminator(c)
}

/// Full-width sentence ends of CJK text, which no space follows.
fn is_cjk_terminator(c: char) -> bool {
    matches!(c, '。' | '！' | '？' | '．')
}

fn is_closer(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '»' | '*' | '_')
}

fn is_opener(c: char) -> bool {
    matches!(c, '"' | '\'' | '“' | '‘' | '(' | '[' | '«' | '*' | '_')
}

/// "e.g", "U.S", "Ph.D": two or more dot-separated alphabetic segments of ≤ 2 letters.
fn is_initialism(word: &str) -> bool {
    let mut n = 0;
    for seg in word.split('.') {
        if seg.is_empty() || seg.chars().count() > 2 || !seg.chars().all(char::is_alphabetic) {
            return false;
        }
        n += 1;
    }
    n >= 2
}

/// Does a single '.' after `word` end the sentence, given the next non-space char?
fn period_ends_sentence(word: &str, next: char) -> bool {
    let word = word.trim_start_matches(is_opener);
    if word.is_empty() {
        return true;
    }
    let lower = word.to_lowercase();
    if ABBREV_NEVER_END.contains(&lower.as_str()) {
        return false;
    }
    if next.is_ascii_digit() && ABBREV_BEFORE_NUMBER.contains(&lower.as_str()) {
        return false;
    }
    let mut chars = word.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_alphabetic() {
            return false; // an initial: "J. Smith"
        }
    }
    !is_initialism(word)
}

/// Sentence spans within `text[bs..be]`, searching for boundaries from `content` on (so a list
/// marker like "1." is not a sentence). Spans are trimmed and appended to `out`.
fn sentence_spans_in(text: &str, bs: usize, be: usize, content: usize, out: &mut Vec<(usize, usize)>) {
    let s = &text[bs..be];
    let from = content - bs;
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut sent_start = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let (pos, c) = chars[i];
        if pos < from || !is_terminator(c) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && is_terminator(chars[j].1) {
            j += 1;
        }
        while j < chars.len() && is_closer(chars[j].1) {
            j += 1;
        }
        if j >= chars.len() {
            break; // the block's end ends this sentence anyway
        }
        if is_cjk_terminator(c) && !chars[j].1.is_whitespace() {
            // "…保险柜里。密码是…": a boundary without a space.
            let end = chars[j].0;
            push_trimmed(s, bs, sent_start, end, out);
            sent_start = end;
            i = j;
            continue;
        }
        if !chars[j].1.is_whitespace() {
            i = j; // "3.5", "v2.3", "10.0.0.12", "example.com"
            continue;
        }
        let mut k = j;
        while k < chars.len() && chars[k].1.is_whitespace() {
            k += 1;
        }
        if k >= chars.len() {
            break;
        }
        let next = chars[k].1;
        let boundary = if next.is_lowercase() {
            false
        } else if c == '.' && chars[i + 1..j].iter().all(|&(_, ch)| !is_terminator(ch)) {
            // A single period: check the word before it.
            let word_start = s[sent_start..pos]
                .rfind(char::is_whitespace)
                .map(|w| sent_start + w + 1)
                .unwrap_or(sent_start);
            period_ends_sentence(&s[word_start..pos], next)
        } else {
            true // '!', '?', '…', "...", "?!"
        };
        if boundary {
            let end = chars[j].0;
            push_trimmed(s, bs, sent_start, end, out);
            sent_start = chars[k].0;
        }
        i = k;
    }
    push_trimmed(s, bs, sent_start, s.len(), out);
}

fn push_trimmed(s: &str, base: usize, a: usize, b: usize, out: &mut Vec<(usize, usize)>) {
    let piece = &s[a..b];
    let lead = piece.len() - piece.trim_start().len();
    let t = piece.trim();
    if !t.is_empty() {
        out.push((base + a + lead, base + a + lead + t.len()));
    }
}

/// Split a sentence over the cap into pieces of at most `target` cost (hundredths of a token)
/// each, cutting at a line break in the second half of a piece when there is one, else on
/// whitespace, or between CJK characters inside a run without spaces.
fn split_giant(text: &str, s: usize, e: usize, target: usize) -> Vec<(usize, usize)> {
    // Atoms: whitespace-separated words, except that CJK characters are atoms of their own.
    let mut atoms: Vec<(usize, usize)> = Vec::new();
    let slice = &text[s..e];
    let mut in_word: Option<usize> = None;
    for (i, c) in slice.char_indices() {
        if c.is_whitespace() {
            if let Some(ws) = in_word.take() {
                atoms.push((s + ws, s + i));
            }
        } else if is_cjk(c) {
            if let Some(ws) = in_word.take() {
                atoms.push((s + ws, s + i));
            }
            atoms.push((s + i, s + i + c.len_utf8()));
        } else if in_word.is_none() {
            in_word = Some(i);
        }
    }
    if let Some(ws) = in_word {
        atoms.push((s + ws, e));
    }
    // An atom's cost bounds its share of any piece's estimate.
    let cost: Vec<usize> = atoms.iter().map(|&(a, b)| cost_of(&text[a..b]).max(135)).collect();
    let mut pieces = Vec::new();
    let mut i = 0;
    while i < atoms.len() {
        let mut j = i;
        let mut sum = 0;
        while j < atoms.len() && (j == i || sum + cost[j] <= target) {
            sum += cost[j];
            j += 1;
        }
        if j < atoms.len() {
            // Prefer the last line break in the second half of this piece.
            let half = i + (j - i) / 2;
            for k in (half.max(i + 1)..j).rev() {
                if text[atoms[k - 1].1..atoms[k].0].contains('\n') {
                    j = k;
                    break;
                }
            }
        }
        pieces.push((atoms[i].0, atoms[j - 1].1));
        i = j;
    }
    pieces
}

/// Split plain text into sentences, with the same rules the chunker uses (abbreviations,
/// decimals, versions, list items, paragraph breaks). Useful for extractive answers.
pub fn split_sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (ps, pe) in paragraph_spans(text) {
        for (bs, be, content) in block_spans(text, ps, pe) {
            let mut spans = Vec::new();
            sentence_spans_in(text, bs, be, content, &mut spans);
            out.extend(spans.into_iter().map(|(a, b)| &text[a..b]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::types::Section;

    fn doc(title: &str, sections: Vec<(Vec<&str>, String)>) -> Document {
        Document {
            source: "/tmp/doc.md".into(),
            title: title.into(),
            format: "markdown".into(),
            sections: sections
                .into_iter()
                .map(|(h, text)| Section { heading_path: h.into_iter().map(String::from).collect(), text })
                .collect(),
            content_hash: "0".repeat(64),
        }
    }

    /// `n` sentences of `words_each` words: "Marker{prefix}{i} wa wb … ." (filler words are
    /// letters only, so they estimate like prose: one word piece each).
    fn sentences(prefix: &str, n: usize, words_each: usize) -> Vec<String> {
        let word = |w: usize| format!("w{}{}", (b'a' + (w % 26) as u8) as char, "z".repeat(w / 26));
        (0..n)
            .map(|i| {
                let filler: Vec<String> = (0..words_each - 1).map(word).collect();
                format!("Marker{prefix}{i} {}.", filler.join(" "))
            })
            .collect()
    }

    #[test]
    fn token_estimate_is_ceil_words_times_1_35() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("one"), 2);
        assert_eq!(estimate_tokens("one two three four"), 6); // 5.4 → 6
        assert_eq!(estimate_tokens(&"w ".repeat(100)), 135);
        assert_eq!(words_for_tokens(2), 1);
        assert_eq!(words_for_tokens(1), 0);
        for t in 0..600 {
            let w = words_for_tokens(t);
            assert!(tokens_for_words(w) <= t && tokens_for_words(w + 1) > t, "t={t}");
        }
    }

    #[test]
    fn sentence_splitting_handles_abbreviations_decimals_versions() {
        let text = "Dr. Smith moved to the U.S. in 2019 with approx. 3.5 tons of gear. \
                    He upgraded Kestrel to v2.3. The server at 10.0.0.12 listens on 8443/tcp! \
                    Use tools, e.g. curl or wget. See Fig. 4 for details. Is it done? Yes.";
        let got = split_sentences(text);
        assert_eq!(
            got,
            vec![
                "Dr. Smith moved to the U.S. in 2019 with approx. 3.5 tons of gear.",
                "He upgraded Kestrel to v2.3.",
                "The server at 10.0.0.12 listens on 8443/tcp!",
                "Use tools, e.g. curl or wget.",
                "See Fig. 4 for details.",
                "Is it done?",
                "Yes.",
            ]
        );
    }

    #[test]
    fn sentence_splitting_quotes_initials_and_lists() {
        let text = "He said \"Stop.\" Then J. R. Tolkien left. Mr. Darcy bowed...\n\n\
                    Steps:\n1. Install the package. Then reboot.\n2. Run sage learn.\n- a bullet item\n- another one";
        let got = split_sentences(text);
        assert_eq!(
            got,
            vec![
                "He said \"Stop.\"",
                "Then J. R. Tolkien left.",
                "Mr. Darcy bowed...",
                "Steps:",
                "1. Install the package.",
                "Then reboot.",
                "2. Run sage learn.",
                "- a bullet item",
                "- another one",
            ]
        );
    }

    #[test]
    fn empty_document_and_blank_sections_produce_no_chunks() {
        assert!(chunk_document(&doc("T", vec![]), 256).is_empty());
        let d = doc("T", vec![(vec!["A"], "   \n\n  \n".into()), (vec![], String::new())]);
        assert!(chunk_document(&d, 256).is_empty());
    }

    #[test]
    fn chunks_never_span_sections_and_carry_headings() {
        let d = doc(
            "Project Kestrel",
            vec![
                (vec!["Project Kestrel", "Deployment"], "Kestrel deploys on Fridays. The port is 8443.".into()),
                (vec!["Project Kestrel", "Team"], "Ana leads the team.".into()),
                (vec![], "Loose trailing text.".into()),
            ],
        );
        let chunks = chunk_document(&d, 256);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].text, "Kestrel deploys on Fridays. The port is 8443.");
        assert_eq!(chunks[0].heading_path, vec!["Project Kestrel", "Deployment"]);
        // H1 equal to the title is not repeated in the header.
        assert_eq!(chunks[0].embed_text, "Project Kestrel > Deployment\n\nKestrel deploys on Fridays. The port is 8443.");
        assert_eq!(chunks[1].embed_text, "Project Kestrel > Team\n\nAna leads the team.");
        assert_eq!(chunks[2].embed_text, "Project Kestrel\n\nLoose trailing text.");
        assert_eq!(chunks.iter().map(|c| c.ordinal).collect::<Vec<_>>(), vec![0, 1, 2]);

        // No title and no headings: embed_text is the bare text.
        let bare = doc("", vec![(vec![], "Just text.".into())]);
        assert_eq!(chunk_document(&bare, 256)[0].embed_text, "Just text.");
    }

    fn check_budget(chunks: &[Chunk], max_tokens: usize) {
        for c in chunks {
            let t = estimate_tokens(&c.embed_text);
            assert!(t <= max_tokens, "chunk {} has {t} tokens > {max_tokens}: {:?}", c.ordinal, c.embed_text);
            assert!(!c.text.trim().is_empty());
        }
    }

    #[test]
    fn budget_includes_header_and_packs_near_target() {
        // 40 sentences of 10 words in one paragraph, long header.
        let text = sentences("S", 40, 10).join(" ");
        let d = doc(
            "A Rather Long Document Title For Testing",
            vec![(vec!["Part One Of The Manual", "Chapter Two Installation"], text)],
        );
        let max = 128;
        let chunks = chunk_document(&d, max);
        assert!(chunks.len() >= 4, "got {}", chunks.len());
        check_budget(&chunks, max);
        let target = (max as f64 * 0.6).round() as usize;
        let sentence = estimate_tokens(&sentences("S", 40, 10)[39]);
        // All but the last chunk are filled to within one sentence (+ overlap) of the target.
        for c in &chunks[..chunks.len() - 1] {
            let t = estimate_tokens(&c.embed_text);
            assert!(t + sentence >= target, "underfilled chunk: {t} tokens");
        }
    }

    #[test]
    fn token_estimate_counts_word_pieces_of_ids_and_numbers() {
        // Prose: 1.35 per word.
        assert_eq!(estimate_tokens("Watering is allowed before nine in the morning."), 11);
        // A table row: 7 words, but BGE's WordPiece makes ~18 tokens of it.
        let row = "host-100 | 10.2.45.158 | 80100 | team-echo";
        assert!(estimate_tokens(row) >= 17, "{}", estimate_tokens(row));
        // Text without spaces: one per CJK character.
        assert_eq!(estimate_tokens("备用钥匙放在书房"), 8);
    }

    /// A markdown table as the ingest emits it: one "cell | cell" line per row, no pipes at the
    /// ends, all in one paragraph.
    fn inventory(rows: usize) -> String {
        let teams = ["alpha", "bravo", "charlie", "delta", "echo"];
        let mut lines = vec!["Host | Address | Port | Team".to_string()];
        for i in 1..=rows {
            lines.push(format!("host-{i:03} | 10.{}.{}.{} | 80{i:03} | team-{}", i % 7, i % 50, 100 + i, teams[i % 5]));
        }
        lines.join("\n")
    }

    #[test]
    fn id_heavy_tables_stay_inside_the_window_and_split_between_rows() {
        let d = doc("Inventory", vec![(vec![], inventory(120))]);
        let max = 512;
        let chunks = chunk_document(&d, max);
        // Every chunk's real size is within the window: with ~18 tokens a row, that is at most
        // ~28 rows, where the old words × 1.35 estimate packed 52.
        for c in &chunks {
            let rows = c.text.lines().count();
            assert!(rows * 18 + 10 <= max, "chunk {} holds {rows} rows", c.ordinal);
            // Cut between rows, never inside one.
            assert!(c.text.lines().all(|l| l.split(" | ").count() == 4), "{:?}", c.text);
        }
        check_budget(&chunks, max);
        for i in [1, 27, 66, 78, 100, 104, 120] {
            let id = format!("host-{i:03} ");
            assert!(chunks.iter().any(|c| c.text.contains(&id)), "lost {id}");
        }
    }

    #[test]
    fn cjk_text_without_spaces_is_split_into_sentences_and_pieces() {
        let sentence = "备用钥匙放在书房的保险柜里面密码是四位数";
        let text = (0..150).map(|i| format!("{sentence}{i}号")).collect::<Vec<_>>().join("。") + "。";
        let d = doc("家庭笔记", vec![(vec![], text.clone())]);
        let chunks = chunk_document(&d, 512);
        assert!(chunks.len() > 5, "{} chunks", chunks.len());
        check_budget(&chunks, 512);
        // Sentences end at 。 even without a following space.
        assert!(chunks.iter().all(|c| c.text.ends_with('。')), "{:?}", chunks.iter().map(|c| c.text.chars().rev().take(3).collect::<String>()).collect::<Vec<_>>());
        // One giant run without terminators is cut between characters.
        let giant: String = std::iter::repeat_n(sentence, 100).collect();
        let d = doc("", vec![(vec![], giant.clone())]);
        let chunks = chunk_document(&d, 128);
        assert!(chunks.len() > 10);
        check_budget(&chunks, 128);
        assert_eq!(chunks.iter().map(|c| c.text.as_str()).collect::<String>(), giant);
    }

    #[test]
    fn consecutive_chunks_overlap_by_exactly_one_sentence() {
        let sents = sentences("S", 30, 12);
        let d = doc("T", vec![(vec!["H"], sents.join(" "))]);
        let chunks = chunk_document(&d, 128);
        assert!(chunks.len() >= 3);
        for pair in chunks.windows(2) {
            let prev = split_sentences(&pair[0].text);
            let next = split_sentences(&pair[1].text);
            assert_eq!(prev.last(), next.first(), "chunks {} and {} don't share one sentence", pair[0].ordinal, pair[1].ordinal);
            assert_ne!(prev.get(prev.len().wrapping_sub(2)), next.get(1));
        }
        // Every sentence is somewhere, in order.
        let all: Vec<&str> = chunks.iter().flat_map(|c| split_sentences(&c.text)).collect();
        for s in &sents {
            assert!(all.contains(&s.as_str()), "lost sentence {s}");
        }
    }

    #[test]
    fn no_overlap_across_sections() {
        let d = doc(
            "T",
            vec![(vec!["A"], sentences("A", 20, 12).join(" ")), (vec!["B"], sentences("B", 20, 12).join(" "))],
        );
        let chunks = chunk_document(&d, 128);
        let first_b = chunks.iter().position(|c| c.heading_path == vec!["B"]).unwrap();
        assert!(chunks[first_b].text.starts_with("MarkerB0 "), "{}", chunks[first_b].text);
        assert!(chunks[..first_b].iter().all(|c| !c.text.contains("MarkerB")));
        assert!(chunks[first_b..].iter().all(|c| !c.text.contains("MarkerA")));
    }

    #[test]
    fn chunks_end_on_sentence_boundaries_and_keep_paragraphs_whole() {
        // Six paragraphs of 3 sentences × 8 words (24 words each); target ~ 56 words at 128.
        let paras: Vec<String> = (0..6).map(|p| sentences(&format!("P{p}x"), 3, 8).join(" ")).collect();
        let d = doc("", vec![(vec![], paras.join("\n\n"))]);
        let chunks = chunk_document(&d, 128);
        for c in &chunks {
            assert!(c.text.ends_with('.'), "chunk cut mid-sentence: {:?}", c.text);
            // Apart from the overlap sentence, a chunk starts at a paragraph start.
            let sents = split_sentences(&c.text);
            let fresh_start = if c.ordinal == 0 { sents[0] } else { sents[1] };
            assert!(fresh_start.contains("x0 "), "paragraph split across chunks: {:?}", c.text);
        }
        // Paragraph breaks are preserved in chunk text.
        assert!(chunks[0].text.contains("\n\n"));
    }

    #[test]
    fn giant_sentence_is_split_on_whitespace_within_cap() {
        let giant = (0..500).map(|i| format!("tok{i}")).collect::<Vec<_>>().join(" ");
        let text = format!("Short intro sentence here. {giant}. Short outro sentence here.");
        let d = doc("Title", vec![(vec!["Sec"], text)]);
        let max = 64;
        let chunks = chunk_document(&d, max);
        check_budget(&chunks, max);
        let joined: Vec<&str> = chunks.iter().flat_map(|c| c.text.split_whitespace()).collect();
        for i in 0..500 {
            let needle = format!("tok{i}");
            assert!(joined.iter().any(|w| w.trim_end_matches('.') == needle), "lost {needle}");
        }
        // Pieces don't overlap: each giant token appears exactly once.
        assert_eq!(joined.iter().filter(|w| **w == "tok250").count(), 1);
        assert!(chunks.last().unwrap().text.ends_with("Short outro sentence here."));
    }

    #[test]
    fn tiny_window_still_makes_progress() {
        let d = doc("A Very Long Title Indeed", vec![(vec!["Heading"], "One two three. Four five six.".into())]);
        let chunks = chunk_document(&d, 3);
        let words: usize = chunks.iter().map(|c| c.text.split_whitespace().count()).sum();
        assert!(words >= 6);
        assert!(chunks.iter().all(|c| !c.text.is_empty()));
    }

    #[test]
    fn long_gutenberg_style_text() {
        // Hard-wrapped prose (~72 columns), many paragraphs, chapters as sections.
        let mut sections = Vec::new();
        let mut all_sentences = Vec::new();
        for ch in 0..5 {
            let mut paras = Vec::new();
            for p in 0..25 {
                let sents: Vec<String> = (0..4)
                    .map(|s| {
                        let n = 8 + (ch * 7 + p * 3 + s) % 17;
                        let body: Vec<String> = (0..n).map(|w| format!("word{}", (w * 31 + p) % 97)).collect();
                        format!("Mr. Darcy c{ch}p{p}s{s} said {}.", body.join(" "))
                    })
                    .collect();
                all_sentences.extend(sents.iter().cloned());
                let mut wrapped = String::new();
                let mut col = 0;
                for w in sents.join(" ").split(' ') {
                    if col + w.len() > 72 {
                        wrapped.push('\n');
                        col = 0;
                    } else if col > 0 {
                        wrapped.push(' ');
                        col += 1;
                    }
                    wrapped.push_str(w);
                    col += w.len();
                }
                paras.push(wrapped);
            }
            sections.push(Section { heading_path: vec![format!("Chapter {}", ch + 1)], text: paras.join("\n\n") });
        }
        let d = Document {
            source: "/books/pg1342.txt".into(),
            title: "Pride and Prejudice".into(),
            format: "text".into(),
            sections,
            content_hash: "ab".repeat(32),
        };
        let max = 256;
        let chunks = chunk_document(&d, max);
        check_budget(&chunks, max);
        assert!(chunks.len() > 20, "only {} chunks", chunks.len());
        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.ordinal as usize, i);
            assert!(c.embed_text.starts_with(&format!("Pride and Prejudice > {}\n\n", c.heading_path[0])));
            // Starts at a sentence start, ends at a sentence end ("Mr." never splits).
            assert!(c.text.replace('\n', " ").starts_with("Mr. Darcy c"), "{:?}", &c.text[..40]);
            assert!(c.text.ends_with('.'));
            // Text is an exact slice of its section.
            let sec = &d.sections[c.heading_path[0][8..].parse::<usize>().unwrap() - 1];
            assert!(sec.text.contains(&c.text));
        }
        // Every sentence survives (modulo the hard wraps inside chunk text).
        let flat: String = chunks.iter().map(|c| c.text.replace('\n', " ")).collect::<Vec<_>>().join(" ");
        for s in &all_sentences {
            assert!(flat.contains(s.as_str()), "lost {s}");
        }
    }

    #[test]
    fn header_is_shrunk_when_heading_path_is_huge() {
        let long: Vec<String> = (0..40).map(|i| format!("Heading number {i}")).collect();
        let d = Document {
            source: "s".into(),
            title: "Title".into(),
            format: "markdown".into(),
            sections: vec![Section { heading_path: long, text: "Body sentence one. Body sentence two.".into() }],
            content_hash: String::new(),
        };
        let chunks = chunk_document(&d, 64);
        check_budget(&chunks, 64);
        // Outer headings are dropped until the header fits a quarter of the window (47/4 = 11
        // words): the title and the most specific headings stay.
        let header = chunks[0].embed_text.split("\n\n").next().unwrap();
        assert_eq!(header, "Title > Heading number 38 > Heading number 39");
        assert!(chunks[0].embed_text.ends_with("Body sentence one. Body sentence two."));
    }
}
