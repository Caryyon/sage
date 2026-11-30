//! PDF text extraction with the pure-Rust `pdf-extract` crate (on top of `lopdf`).
//!
//! `pdf-extract` reports every glyph with its position and font size to an output device. A
//! custom device here groups glyphs into lines (the same spacing and line-break rules as the
//! crate's own plain-text output) and keeps each line's page, position and font size. From
//! those lines:
//! - **Headers/footers**: a line among the first or last two of a page whose text (digits
//!   ignored) recurs on at least half the pages (and at least two) is dropped, as are bare page
//!   numbers (`12`, `Page 3`, `3 of 10`, `- 4 -`) in those positions.
//! - **Headings**: from the PDF's outline (bookmarks) when it has one that matches the text:
//!   outline entries are matched in order to lines (or runs of up to four lines) with the same
//!   text, and their nesting gives the heading levels. Word processors export the outline from
//!   the document's heading styles, so this is the most reliable source (a level-2 and a
//!   level-3 heading are often set in the same font size). Otherwise, lines set in a font
//!   clearly larger than the body text (>= 1.15× and +1 pt) become headings, larger sizes
//!   nesting outside smaller ones.
//! - **Paragraphs**: a vertical gap clearly larger than the normal line pitch, a font-size
//!   change or a heading ends a paragraph. Wrapped lines are joined; list items (`•`, `-`,
//!   `1.`) start new lines; a paragraph continues across a page break when the page ended
//!   mid-sentence and the next page starts in lower case.
//! - **Hyphenation**: `compo-` + `nent` → `component`, unless the document also writes the
//!   hyphenated form mid-line (`well-known`), in which case the hyphen is kept.
//! - **Title**: the PDF's `/Title` metadata (unless it is empty or a file name such as
//!   `report.docx`), else the first line if it is short, else (caller) the file stem.
//!
//! Scanned (image-only) PDFs have no text layer: that's [`PdfError::NoText`]; SAGE has no OCR.
//! `pdf-extract` panics on some malformed files; panics are caught and reported as parse
//! errors (this relies on the default `panic = "unwind"`), and the panic message is not
//! printed for them. What a panic can't catch is refused up front: form XObjects that draw
//! themselves (endless recursion), nest absurdly deep or multiply into hundreds of thousands
//! of draws, and Flate streams that inflate to more than 512 MB. Extraction runs on a thread
//! with a 64 MiB stack, and a document drawing over 20 million characters is cut off.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{LazyLock, Once};

use pdf_extract::{MediaBox, Object, OutputDev, OutputError, Transform};
use regex::Regex;

use super::util::{clean_chars, collapse_ws, norm_key, Parsed, SectionBuilder};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PdfError {
    /// Encrypted, malformed, or the extractor failed.
    Parse(String),
    /// No extractable text (scanned PDF).
    NoText(String),
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Parsed, PdfError> {
    let raw = extract(bytes)?;
    let lines = clean_lines(raw.pages);
    if lines.iter().all(|l| l.text.is_empty()) {
        return Err(PdfError::NoText(
            "no extractable text: this looks like a scanned (image-only) PDF, and SAGE doesn't do OCR. \
             Run it through an OCR tool first (for example `ocrmypdf in.pdf out.pdf`)"
                .into(),
        ));
    }
    Ok(structure(lines, raw.title, &raw.outline))
}

// ── Extraction (inside catch_unwind) ───────────────────────────────────────

thread_local! {
    static QUIET_PANICS: Cell<bool> = const { Cell::new(false) };
}
static HOOK: Once = Once::new();

/// Install (once) a panic hook that stays silent for panics inside PDF extraction on this
/// thread and defers to the previous hook otherwise.
fn install_quiet_hook() {
    HOOK.call_once(|| {
        let prev = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if !QUIET_PANICS.with(Cell::get) {
                prev(info);
            }
        }));
    });
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// What comes out of the PDF before any interpretation.
struct Extracted {
    /// `/Title` metadata, unless junk.
    title: Option<String>,
    /// Outline (bookmark) entries in document order: (depth starting at 1, title).
    outline: Vec<(u32, String)>,
    pages: Vec<Page>,
}

/// Stack for the extraction thread. `pdf-extract` recurses for every nested form XObject; the
/// graph check below bounds the depth, and this is the backstop.
const EXTRACT_STACK: usize = 64 * 1024 * 1024;
/// Nesting depth of form XObjects allowed (real documents use a handful).
const MAX_FORM_DEPTH: usize = 32;
/// Form XObject invocations allowed per page, counting repeats (a form drawn twice by each of
/// 20 nested forms is drawn 2^20 times).
const MAX_FORM_INVOCATIONS: u64 = 200_000;
/// Decompressed bytes allowed for all of a PDF's Flate streams together.
const MAX_INFLATED_BYTES: u64 = 512 * 1024 * 1024;
/// Glyphs allowed per document before extraction is called runaway.
const MAX_GLYPHS: u64 = 20_000_000;

/// Raw lines for every page, plus metadata. Runs on a thread of its own with a large stack.
fn extract(bytes: &[u8]) -> Result<Extracted, PdfError> {
    let owned = bytes.to_vec();
    let handle = std::thread::Builder::new()
        .name("sage-pdf".into())
        .stack_size(EXTRACT_STACK)
        .spawn(move || extract_caught(&owned))
        .map_err(|e| PdfError::Parse(format!("couldn't start the PDF reader: {e}")))?;
    handle.join().unwrap_or_else(|p| {
        Err(PdfError::Parse(format!("the PDF reader crashed on this file ({})", panic_message(p.as_ref()))))
    })
}

fn extract_caught(bytes: &[u8]) -> Result<Extracted, PdfError> {
    install_quiet_hook();
    QUIET_PANICS.with(|q| q.set(true));
    let result = panic::catch_unwind(AssertUnwindSafe(|| extract_inner(bytes)));
    QUIET_PANICS.with(|q| q.set(false));
    match result {
        Ok(r) => r,
        Err(p) => Err(PdfError::Parse(format!(
            "the PDF reader crashed on this file ({}); it may be damaged or use an unsupported feature",
            panic_message(p.as_ref())
        ))),
    }
}

fn extract_inner(bytes: &[u8]) -> Result<Extracted, PdfError> {
    let mut doc = pdf_extract::Document::load_mem(bytes)
        .map_err(|e| PdfError::Parse(format!("not a readable PDF: {e}")))?;
    if doc.is_encrypted() {
        doc.decrypt("").map_err(|_| {
            PdfError::Parse(
                "the PDF is encrypted with a password; save an unencrypted copy and try again"
                    .into(),
            )
        })?;
    }
    check_inflated_size(&doc, MAX_INFLATED_BYTES)?;
    let title = metadata_title(&doc);
    let outline = outline_entries(&doc);
    let mut dev = Collector::default();
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(PdfError::NoText("the PDF has no pages".into()));
    }
    for (&n, &page_id) in &pages {
        check_form_xobjects(&doc, page_id).map_err(|why| PdfError::Parse(format!("page {n}: {why}")))?;
        pdf_extract::output_doc_page(&doc, &mut dev, n).map_err(|e| {
            if dev.glyphs > MAX_GLYPHS {
                PdfError::Parse(format!("page {n} draws more than {MAX_GLYPHS} characters; the file looks broken or hostile"))
            } else {
                PdfError::Parse(format!("couldn't extract text from page {n}: {e:?}"))
            }
        })?;
    }
    dev.finish_line();
    Ok(Extracted {
        title,
        outline,
        pages: dev.pages,
    })
}

/// Refuse a PDF whose Flate streams inflate to more than [`MAX_INFLATED_BYTES`] together (a
/// decompression bomb: kilobytes on disk, gigabytes in memory once `pdf-extract` inflates it).
/// Measured with a streaming decoder, so the check itself uses no memory.
fn check_inflated_size(doc: &pdf_extract::Document, limit: u64) -> Result<(), PdfError> {
    use std::io::Read;
    let mut total: u64 = 0;
    for obj in doc.objects.values() {
        let Ok(stream) = obj.as_stream() else { continue };
        let flate = stream.filters().is_ok_and(|f| f.first().is_some_and(|f| *f == b"FlateDecode"));
        if !flate {
            continue;
        }
        let budget = limit - total;
        let mut dec = flate2::read::ZlibDecoder::new(&stream.content[..]).take(budget + 1);
        let n = std::io::copy(&mut dec, &mut std::io::sink()).unwrap_or(0);
        total += n;
        if total > limit {
            return Err(PdfError::Parse(format!(
                "its compressed streams inflate to more than {} MB (a decompression bomb?)",
                limit / (1024 * 1024)
            )));
        }
    }
    Ok(())
}

/// Walk the form XObjects a page draws (`Do`), the way `pdf-extract` will, and refuse a page
/// whose forms draw themselves (a cycle: endless recursion, a stack overflow that no
/// `catch_unwind` can stop), nest deeper than [`MAX_FORM_DEPTH`], or add up to more than
/// [`MAX_FORM_INVOCATIONS`] draws.
fn check_form_xobjects(doc: &pdf_extract::Document, page_id: pdf_extract::ObjectId) -> Result<(), String> {
    use pdf_extract::{content::Content, Dictionary};
    fn dict<'a>(doc: &'a pdf_extract::Document, o: &'a Object) -> Option<&'a Dictionary> {
        deref(doc, o).and_then(|o| o.as_dict().ok())
    }
    /// Names drawn with `Do` in a content stream, in order.
    fn drawn(content: &[u8]) -> Vec<Vec<u8>> {
        Content::decode(content)
            .map(|c| {
                c.operations
                    .iter()
                    .filter(|op| op.operator == "Do")
                    .filter_map(|op| op.operands.first().and_then(|o| o.as_name().ok()).map(<[u8]>::to_vec))
                    .collect()
            })
            .unwrap_or_default()
    }
    struct Walk<'a> {
        doc: &'a pdf_extract::Document,
        on_path: HashSet<pdf_extract::ObjectId>,
        names: HashMap<pdf_extract::ObjectId, Vec<Vec<u8>>>,
        invocations: u64,
    }
    impl<'a> Walk<'a> {
        fn visit(&mut self, resources: Option<&'a Dictionary>, names: &[Vec<u8>], depth: usize) -> Result<(), String> {
            for name in names {
                let Some(xobjects) = resources.and_then(|r| r.get(b"XObject").ok()).and_then(|x| dict(self.doc, x)) else {
                    continue;
                };
                let Ok(entry) = xobjects.get(name) else { continue };
                let Object::Reference(id) = entry else { continue };
                let Ok(stream) = self.doc.get_object(*id).and_then(Object::as_stream) else { continue };
                if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form".as_slice()) {
                    continue;
                }
                self.invocations += 1;
                if self.invocations > MAX_FORM_INVOCATIONS {
                    return Err(format!("its forms are drawn more than {MAX_FORM_INVOCATIONS} times; the file looks broken or hostile"));
                }
                if depth >= MAX_FORM_DEPTH {
                    return Err(format!("its forms nest more than {MAX_FORM_DEPTH} deep; the file looks broken or hostile"));
                }
                if !self.on_path.insert(*id) {
                    return Err("a form draws itself (a cycle); the file is broken or hostile".into());
                }
                let inner: Vec<Vec<u8>> = match self.names.get(id) {
                    Some(n) => n.clone(),
                    None => {
                        let content = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
                        let n = drawn(&content);
                        self.names.insert(*id, n.clone());
                        n
                    }
                };
                let own = stream.dict.get(b"Resources").ok().and_then(|r| dict(self.doc, r));
                self.visit(own.or(resources), &inner, depth + 1)?;
                self.on_path.remove(id);
            }
            Ok(())
        }
    }
    // Page resources, inherited through the page tree like pdf-extract does.
    let mut resources = None;
    let mut node = doc.get_dictionary(page_id).ok();
    let mut hops = 0;
    while let Some(d) = node {
        if let Some(r) = d.get(b"Resources").ok().and_then(|r| dict(doc, r)) {
            resources = Some(r);
            break;
        }
        hops += 1;
        if hops > 64 {
            break;
        }
        node = d.get(b"Parent").ok().and_then(|p| dict(doc, p));
    }
    let content = doc.get_page_content(page_id).unwrap_or_default();
    let mut walk = Walk { doc, on_path: HashSet::new(), names: HashMap::new(), invocations: 0 };
    walk.visit(resources, &drawn(&content), 0)
}

fn deref<'a>(doc: &'a pdf_extract::Document, o: &'a Object) -> Option<&'a Object> {
    match o {
        Object::Reference(id) => doc.get_object(*id).ok(),
        o => Some(o),
    }
}

/// The document outline, flattened in order. Walks the outline dictionaries directly with a
/// visited set and depth/size limits, so a malformed (cyclic) outline can't loop forever.
fn outline_entries(doc: &pdf_extract::Document) -> Vec<(u32, String)> {
    const MAX_DEPTH: u32 = 16;
    const MAX_ENTRIES: usize = 5000;
    fn walk(
        doc: &pdf_extract::Document,
        first: Option<&Object>,
        depth: u32,
        seen: &mut HashSet<(u32, u16)>,
        out: &mut Vec<(u32, String)>,
    ) {
        let mut next = first;
        while let Some(Object::Reference(id)) = next {
            if depth > MAX_DEPTH || out.len() >= MAX_ENTRIES || !seen.insert(*id) {
                return;
            }
            let Ok(item) = doc.get_dictionary(*id) else {
                return;
            };
            if let Some(t) = item.get(b"Title").ok().and_then(|t| deref(doc, t)) {
                if let Ok(title) = pdf_extract::decode_text_string(t) {
                    out.push((depth, collapse_ws(&clean_chars(&title))));
                }
            }
            walk(doc, item.get(b"First").ok(), depth + 1, seen, out);
            next = item.get(b"Next").ok();
        }
    }
    let mut out = Vec::new();
    let root = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Outlines").ok())
        .and_then(|o| deref(doc, o))
        .and_then(|o| o.as_dict().ok());
    if let Some(root) = root {
        walk(
            doc,
            root.get(b"First").ok(),
            1,
            &mut HashSet::new(),
            &mut out,
        );
    }
    out
}

fn metadata_title(doc: &pdf_extract::Document) -> Option<String> {
    let info = deref(doc, doc.trailer.get(b"Info").ok()?)?;
    let title = deref(doc, info.as_dict().ok()?.get(b"Title").ok()?)?;
    let t = collapse_ws(&clean_chars(&pdf_extract::decode_text_string(title).ok()?));
    let lower = t.to_lowercase();
    const FILE_EXTS: &[&str] = &[
        ".doc", ".docx", ".odt", ".rtf", ".pdf", ".tex", ".dvi", ".indd", ".txt", ".md", ".ps",
    ];
    let junk = t.is_empty()
        || lower == "untitled"
        || lower.starts_with("microsoft word - ")
        || FILE_EXTS.iter().any(|e| lower.ends_with(e));
    (!junk).then_some(t)
}

#[derive(Debug, Clone)]
struct Line {
    page: u32,
    /// Baseline, measured down from the top of the page.
    y: f64,
    /// Largest font size on the line.
    size: f64,
    text: String,
}

#[derive(Debug, Default)]
struct Page {
    /// Page height in points (0 if unknown).
    height: f64,
    lines: Vec<Line>,
}

/// Output device that records lines with geometry. The spacing and line-break rules follow
/// `pdf_extract::PlainTextOutput`.
#[derive(Default)]
struct Collector {
    /// Characters seen so far (a runaway page fails at [`MAX_GLYPHS`]).
    glyphs: u64,
    pages: Vec<Page>,
    cur: Option<Line>,
    page: u32,
    /// Top edge of the page (media box `ury`): y is measured down from here.
    top: f64,
    last_end: f64,
    last_y: f64,
    first_char: bool,
}

impl Collector {
    fn finish_line(&mut self) {
        if let Some(l) = self.cur.take() {
            if let Some(p) = self.pages.last_mut() {
                p.lines.push(l);
            }
        }
    }
}

impl OutputDev for Collector {
    fn begin_page(
        &mut self,
        page_num: u32,
        media_box: &MediaBox,
        _art_box: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        self.finish_line();
        self.page = page_num;
        self.top = media_box.ury;
        self.pages.push(Page {
            height: media_box.ury - media_box.lly,
            lines: Vec::new(),
        });
        self.last_end = 100_000.0;
        self.last_y = 0.0;
        self.first_char = false;
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        self.finish_line();
        Ok(())
    }

    fn output_character(
        &mut self,
        trm: &Transform,
        width: f64,
        _spacing: f64,
        font_size: f64,
        ch: &str,
    ) -> Result<(), OutputError> {
        self.glyphs += 1;
        if self.glyphs > MAX_GLYPHS {
            return Err(OutputError::IoError(std::io::Error::other("too many characters")));
        }
        let x = trm.m31;
        let y = self.top - trm.m32;
        let vx = font_size * (trm.m11 + trm.m21);
        let vy = font_size * (trm.m12 + trm.m22);
        let size = (vx * vy).abs().sqrt();
        if !size.is_finite() || !x.is_finite() || !y.is_finite() {
            return Ok(());
        }
        let mut new_line = self.cur.is_none();
        let mut space = false;
        if self.first_char && self.cur.is_some() {
            let dy = (y - self.last_y).abs();
            if dy > size * 1.5 || (x < self.last_end && dy > size * 0.5) {
                new_line = true;
            } else if x > self.last_end + size * 0.1 {
                space = true;
            }
        }
        if new_line {
            self.finish_line();
            self.cur = Some(Line {
                page: self.page,
                y,
                size: 0.0,
                text: String::new(),
            });
        }
        let line = self.cur.as_mut().expect("line started above");
        if space && !line.text.ends_with(' ') {
            line.text.push(' ');
        }
        line.text.push_str(ch);
        line.size = line.size.max(size);
        let end = x + width * size;
        self.first_char = false;
        self.last_y = y;
        self.last_end = end;
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        self.first_char = true;
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

// ── Cleanup: headers, footers, page numbers ────────────────────────────────

static PAGE_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:page\s+)?(?P<n>\w{1,8})(?:\s*(?:/|of)\s*\d{1,4})?$|^[-–—]\s*\d{1,4}\s*[-–—]$",
    )
    .unwrap()
});
static ROMAN_NUMERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^m{0,3}(?:cm|cd|d?c{0,3})(?:xc|xl|l?x{0,3})(?:ix|iv|v?i{0,3})$").unwrap()
});

/// `12`, `Page 3`, `3 of 10`, `iv`, `- 4 -`.
fn is_page_number(t: &str) -> bool {
    PAGE_NUMBER.captures(t).is_some_and(|c| match c.name("n") {
        None => true, // the "- 4 -" form
        Some(n) => {
            let n = n.as_str();
            (n.len() <= 4 && n.chars().all(|ch| ch.is_ascii_digit())) || ROMAN_NUMERAL.is_match(n)
        }
    })
}

fn repeat_key(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect();
    collapse_ws(&s.to_lowercase())
}

fn clean_lines(pages: Vec<Page>) -> Vec<Line> {
    let mut pages: Vec<Page> = pages
        .into_iter()
        .map(|mut p| {
            for l in &mut p.lines {
                l.text = collapse_ws(&clean_chars(&l.text));
            }
            p.lines.retain(|l| !l.text.is_empty());
            p
        })
        .collect();

    // Header/footer candidates: among the first or last two lines of a page, and in the top or
    // bottom 12% of it (when the page size is known).
    const EDGE: usize = 2;
    let edge = |p: &Page, i: usize| {
        let n = p.lines.len();
        let in_margin = p.height <= 0.0 || {
            let rel = p.lines[i].y / p.height;
            !(0.12..=0.88).contains(&rel)
        };
        (i < EDGE || i + EDGE >= n) && in_margin
    };
    let mut counts: HashMap<String, usize> = HashMap::new();
    for p in &pages {
        let keys: HashSet<String> = (0..p.lines.len())
            .filter(|&i| edge(p, i))
            .map(|i| repeat_key(&p.lines[i].text))
            .collect();
        for k in keys {
            *counts.entry(k).or_default() += 1;
        }
    }
    let min_repeats = 2usize.max(pages.len().div_ceil(2));
    for p in &mut pages {
        let drop: Vec<bool> = (0..p.lines.len())
            .map(|i| {
                let t = &p.lines[i].text;
                edge(p, i)
                    && (is_page_number(t)
                        || counts
                            .get(&repeat_key(t))
                            .is_some_and(|&c| c >= min_repeats))
            })
            .collect();
        let mut i = 0;
        p.lines.retain(|_| {
            i += 1;
            !drop[i - 1]
        });
    }
    pages.into_iter().flat_map(|p| p.lines).collect()
}

// ── Structure: headings, paragraphs, title ─────────────────────────────────

fn round_half(x: f64) -> i64 {
    (x * 2.0).round() as i64
}

/// Most common font size, weighted by characters.
fn body_size(lines: &[Line]) -> f64 {
    let mut weight: HashMap<i64, usize> = HashMap::new();
    for l in lines {
        *weight.entry(round_half(l.size)).or_default() += l.text.chars().count();
    }
    weight
        .into_iter()
        .max_by_key(|&(size, w)| (w, -size))
        .map_or(10.0, |(s, _)| s as f64 / 2.0)
}

fn is_heading_size(size: f64, body: f64) -> bool {
    size >= body * 1.15 && size >= body + 1.0
}

static LIST_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[•●○◦▪■□‣∙·\-–*]|\d{1,3}[.)]|[a-z][.)])\s+").unwrap());

static HYPHENATED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\p{L}+)-(\p{L}+)\b").unwrap());

/// A heading that starts at some line and spans `lines` lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeadingAt {
    level: u32,
    lines: usize,
}

/// How many outline entries ahead to look for the next heading (entries whose text never
/// shows up as a line are skipped this way).
const OUTLINE_LOOKAHEAD: usize = 5;

/// Headings from the outline: entries are matched in order to a line, or a run of up to
/// four lines on one page, with the same text. `None` unless at least half the entries are
/// found (an outline that doesn't describe the text is ignored).
fn headings_from_outline(
    lines: &[Line],
    outline: &[(u32, String)],
) -> Option<HashMap<usize, HeadingAt>> {
    let keys: Vec<String> = outline.iter().map(|(_, t)| norm_key(t)).collect();
    if keys.iter().all(String::is_empty) {
        return None;
    }
    let mut found = HashMap::new();
    let mut cursor = 0;
    let mut i = 0;
    while i < lines.len() && cursor < keys.len() {
        let mut hit = None;
        let window = keys.iter().enumerate().skip(cursor).take(OUTLINE_LOOKAHEAD);
        'entries: for (k, key) in window {
            if key.is_empty() {
                continue;
            }
            let mut joined = String::new();
            for n in 0..4 {
                let Some(l) = lines.get(i + n).filter(|l| l.page == lines[i].page) else {
                    break;
                };
                if !joined.is_empty() {
                    joined.push(' ');
                }
                joined.push_str(&l.text);
                let jk = norm_key(&joined);
                if jk == *key {
                    hit = Some((k, n + 1));
                    break 'entries;
                }
                if jk.is_empty() || !key.starts_with(&jk) {
                    break;
                }
            }
        }
        match hit {
            Some((k, n)) => {
                found.insert(
                    i,
                    HeadingAt {
                        level: outline[k].0,
                        lines: n,
                    },
                );
                cursor = k + 1;
                i += n;
            }
            None => i += 1,
        }
    }
    (found.len() * 2 >= keys.len()).then_some(found)
}

/// Headings from font sizes: runs of lines in a clearly larger font than the body text.
fn headings_from_sizes(lines: &[Line], body: f64) -> HashMap<usize, HeadingAt> {
    let is_heading =
        |l: &Line| is_heading_size(l.size, body) && l.text.chars().any(char::is_alphabetic);
    let mut sizes: Vec<i64> = lines
        .iter()
        .filter(|l| is_heading(l))
        .map(|l| round_half(l.size))
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes.dedup();
    let mut out = HashMap::new();
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        if !is_heading(l) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < lines.len()
            && round_half(lines[j].size) == round_half(l.size)
            && lines[j].page == l.page
            && lines[j].y - lines[j - 1].y < l.size * 1.6
        {
            j += 1;
        }
        let level = sizes
            .iter()
            .position(|&s| s == round_half(l.size))
            .unwrap_or(0) as u32
            + 1;
        out.insert(
            i,
            HeadingAt {
                level,
                lines: j - i,
            },
        );
        i = j;
    }
    out
}

fn join_texts(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn structure(lines: Vec<Line>, meta_title: Option<String>, outline: &[(u32, String)]) -> Parsed {
    let lines: Vec<Line> = lines.into_iter().filter(|l| !l.text.is_empty()).collect();
    let body = body_size(&lines);
    let headings =
        headings_from_outline(&lines, outline).unwrap_or_else(|| headings_from_sizes(&lines, body));
    let in_heading: HashSet<usize> = headings.iter().flat_map(|(&i, h)| i..i + h.lines).collect();

    // Typical line pitch among body lines (lower quartile of positive gaps).
    let mut gaps: Vec<f64> = (1..lines.len())
        .filter(|&i| {
            lines[i].page == lines[i - 1].page
                && !in_heading.contains(&i)
                && !in_heading.contains(&(i - 1))
        })
        .map(|i| lines[i].y - lines[i - 1].y)
        .filter(|&g| g > 0.0 && g < body * 4.0)
        .collect();
    gaps.sort_unstable_by(|a, b| a.total_cmp(b));
    let pitch = gaps
        .get(gaps.len() / 4)
        .copied()
        .unwrap_or(body * 1.2)
        .max(body * 0.8);
    let para_gap = pitch * 1.3;
    let starts_paragraph = |prev: &Line, line: &Line| {
        line.y - prev.y > para_gap
            || line.y < prev.y
            || round_half(line.size) != round_half(prev.size)
    };

    // Hyphenated compounds written mid-line ("well-known") keep their hyphen when split.
    let compounds: HashSet<String> = lines
        .iter()
        .flat_map(|l| {
            let t = l.text.trim_end_matches('-');
            HYPHENATED
                .captures_iter(t)
                .map(|c| format!("{}-{}", &c[1], &c[2]).to_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();

    // Title: metadata; else a heading on the first line; else the first line, if it is short
    // and stands alone (then it is consumed as the title).
    let mut skip_first = false;
    let title = meta_title.or_else(|| {
        if let Some(h) = headings.get(&0) {
            return Some(join_texts(&lines[..h.lines]));
        }
        let first = lines.first()?;
        let alone = lines
            .get(1)
            .is_none_or(|next| next.page != first.page || starts_paragraph(first, next));
        let ok = alone
            && first.text.chars().count() < 80
            && !first.text.ends_with('.')
            && first.text.chars().any(char::is_alphabetic);
        skip_first = ok;
        ok.then(|| first.text.clone())
    });
    let title_key = title.as_deref().map(norm_key);
    // The title printed at the top of the first page (a heading or a "Title" paragraph, up to
    // four lines) is consumed: it is the document's title, not body text.
    let title_lines = title_key
        .as_deref()
        .filter(|k| !k.is_empty())
        .and_then(|key| {
            (1..=lines.len().min(4)).find(|&n| {
                lines[..n].iter().all(|l| l.page == lines[0].page)
                    && norm_key(&join_texts(&lines[..n])) == key
            })
        });
    let start = title_lines.unwrap_or(usize::from(skip_first));

    let mut b = SectionBuilder::new();
    let mut para: Vec<String> = Vec::new(); // logical lines of the current paragraph
    let mut prev: Option<&Line> = None;
    // Only the first heading may be the title heading (then it opens the root section).
    let mut first_heading = start == 0;
    let flush = |b: &mut SectionBuilder, para: &mut Vec<String>| {
        if !para.is_empty() {
            b.paragraph(&std::mem::take(para).join("\n"));
        }
    };

    let mut i = start;
    while i < lines.len() {
        if let Some(h) = headings.get(&i) {
            let text = join_texts(&lines[i..i + h.lines]);
            flush(&mut b, &mut para);
            // The document's own title heading opens the root section, as in Markdown.
            if first_heading && title_key.as_deref() == Some(norm_key(&text).as_str()) {
                b.root();
            } else {
                b.heading(h.level, &text);
            }
            first_heading = false;
            prev = None;
            i += h.lines;
            continue;
        }
        let line = &lines[i];
        let new_para = match prev {
            None => true,
            Some(p) if p.page != line.page => {
                let last = para.last().map(String::as_str).unwrap_or("");
                let ended = last.ends_with(['.', '!', '?', ':', '"', '”', '’', ')']);
                ended || !line.text.starts_with(char::is_lowercase)
            }
            Some(p) => starts_paragraph(p, line),
        };
        if new_para {
            flush(&mut b, &mut para);
        }
        let is_item = LIST_MARKER.is_match(&line.text);
        let text = normalize_bullet(&line.text);
        match para.last_mut() {
            Some(last) if !is_item && !new_para => join_wrapped(last, &text, &compounds),
            _ => para.push(text),
        }
        prev = Some(line);
        i += 1;
    }
    flush(&mut b, &mut para);
    Parsed {
        title,
        sections: b.finish(),
    }
}

/// `• item` / `● item` → `- item`.
fn normalize_bullet(s: &str) -> String {
    let mut cs = s.chars();
    match cs.next() {
        Some('•' | '●' | '○' | '◦' | '▪' | '■' | '□' | '‣' | '∙' | '·') => {
            format!("- {}", cs.as_str().trim_start())
        }
        _ => s.to_string(),
    }
}

/// Append a wrapped line to `last`, undoing end-of-line hyphenation.
fn join_wrapped(last: &mut String, next: &str, compounds: &HashSet<String>) {
    let hyphenated = last.ends_with('-')
        && last.chars().rev().nth(1).is_some_and(char::is_alphabetic)
        && next.starts_with(char::is_lowercase);
    if hyphenated {
        let before: String = last[..last.len() - 1]
            .chars()
            .rev()
            .take_while(|c| c.is_alphabetic())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let after: String = next.chars().take_while(|c| c.is_alphabetic()).collect();
        let compound = format!("{before}-{after}").to_lowercase();
        if !compounds.contains(&compound) {
            last.pop();
        }
        last.push_str(next);
    } else {
        last.push(' ');
        last.push_str(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(page: u32, y: f64, size: f64, text: &str) -> Line {
        Line {
            page,
            y,
            size,
            text: text.to_string(),
        }
    }

    #[test]
    fn dehyphenates_unless_compound_is_known() {
        let compounds: HashSet<String> = ["well-known".to_string()].into_iter().collect();
        let mut s = "the compo-".to_string();
        join_wrapped(&mut s, "nent works", &compounds);
        assert_eq!(s, "the component works");
        let mut s = "a well-".to_string();
        join_wrapped(&mut s, "known fact", &compounds);
        assert_eq!(s, "a well-known fact");
        let mut s = "ends with a dash -".to_string();
        join_wrapped(&mut s, "next", &compounds);
        assert_eq!(s, "ends with a dash - next");
    }

    #[test]
    fn page_number_shapes() {
        for yes in [
            "12",
            "Page 3",
            "page 3 of 10",
            "3/10",
            "iv",
            "XII",
            "- 4 -",
            "— 17 —",
        ] {
            assert!(is_page_number(yes), "{yes}");
        }
        for no in ["civil", "Ill", "Page", "12345", "Chapter 3", "Total 3"] {
            assert!(!is_page_number(no), "{no}");
        }
    }

    #[test]
    fn repeated_headers_footers_and_page_numbers_are_removed() {
        let mut pages = Vec::new();
        for p in 1..=3u32 {
            pages.push(Page {
                height: 800.0,
                lines: vec![
                    line(p, 40.0, 9.0, "Acme Annual Report 2026"),
                    line(p, 300.0, 11.0, "The same opening line on every page."),
                    line(p, 314.0, 11.0, &format!("Body text {p}.")),
                    line(p, 780.0, 9.0, &format!("Page {p} of 3")),
                ],
            });
        }
        let lines = clean_lines(pages);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        // Repeated body lines in mid-page are content, not headers.
        assert_eq!(
            texts,
            vec![
                "The same opening line on every page.",
                "Body text 1.",
                "The same opening line on every page.",
                "Body text 2.",
                "The same opening line on every page.",
                "Body text 3.",
            ]
        );
    }

    #[test]
    fn structure_finds_headings_paragraphs_and_lists() {
        let lines = vec![
            line(1, 50.0, 20.0, "Espresso Manual"),
            line(1, 90.0, 14.0, "Cleaning"),
            line(
                1,
                110.0,
                11.0,
                "Descale the machine every two months. Use the",
            ),
            line(1, 123.0, 11.0, "supplied descaler only."),
            line(1, 145.0, 11.0, "Rinse the group head after every use and"),
            line(1, 158.0, 11.0, "wipe the steam wand."),
            line(1, 171.0, 11.0, "• Empty the drip tray"),
            line(1, 184.0, 11.0, "• Refill the tank"),
            line(1, 210.0, 14.0, "Warranty"),
            line(1, 230.0, 11.0, "Two years from the date of purchase."),
        ];
        let p = structure(lines, None, &[]);
        assert_eq!(p.title.as_deref(), Some("Espresso Manual"));
        let paths: Vec<Vec<String>> = p.sections.iter().map(|s| s.heading_path.clone()).collect();
        assert_eq!(
            paths,
            vec![vec!["Cleaning".to_string()], vec!["Warranty".to_string()]]
        );
        assert_eq!(
            p.sections[0].text,
            "Descale the machine every two months. Use the supplied descaler only.\n\n\
Rinse the group head after every use and wipe the steam wand.\n- Empty the drip tray\n- Refill the tank"
        );
    }

    fn outline(entries: &[(u32, &str)]) -> Vec<(u32, String)> {
        entries.iter().map(|(l, t)| (*l, t.to_string())).collect()
    }

    #[test]
    fn outline_gives_levels_that_font_sizes_cannot() {
        // "Care" (level 2) and "Daily" (level 3) are set in the same size.
        let lines = vec![
            line(1, 50.0, 20.0, "Espresso"),
            line(1, 68.0, 20.0, "Manual"),
            line(1, 100.0, 14.0, "Care"),
            line(1, 130.0, 14.0, "Daily"),
            line(1, 150.0, 11.0, "Rinse the drip tray."),
            line(1, 180.0, 14.0, "Weekly"),
            line(1, 200.0, 11.0, "Backflush the group."),
            line(1, 230.0, 14.0, "Warranty"),
            line(1, 250.0, 11.0, "Two years."),
        ];
        let toc = outline(&[
            (1, "Espresso Manual"),
            (2, "Care"),
            (3, "Daily"),
            (3, "Weekly"),
            (2, "Warranty"),
        ]);
        let p = structure(lines.clone(), None, &toc);
        assert_eq!(p.title.as_deref(), Some("Espresso Manual"));
        let paths: Vec<Vec<String>> = p.sections.iter().map(|s| s.heading_path.clone()).collect();
        assert_eq!(
            paths,
            vec![
                vec!["Care".to_string(), "Daily".to_string()],
                vec!["Care".to_string(), "Weekly".to_string()],
                vec!["Warranty".to_string()],
            ]
        );
        // Without the outline, "Care" looks like an empty sibling of "Daily" and is lost.
        let p = structure(lines.clone(), None, &[]);
        assert_eq!(p.sections[0].heading_path, vec!["Daily".to_string()]);
        // An outline that doesn't match the text is ignored.
        let wrong = outline(&[(1, "Something else"), (2, "Entirely")]);
        let p = structure(lines, None, &wrong);
        assert_eq!(p.sections[0].heading_path, vec!["Daily".to_string()]);
    }

    #[test]
    fn short_first_line_is_title_only_if_it_stands_alone() {
        let lines = vec![
            line(1, 50.0, 11.0, "Quarterly figures for the"),
            line(1, 63.0, 11.0, "northern region are below."),
        ];
        let p = structure(lines, None, &[]);
        assert_eq!(p.title, None);
        assert_eq!(
            p.sections[0].text,
            "Quarterly figures for the northern region are below."
        );
    }

    #[test]
    fn paragraph_continues_across_pages_mid_sentence() {
        let lines = vec![
            line(1, 100.0, 11.0, "The pump pressure is checked at"),
            line(2, 60.0, 11.0, "every service visit. It should"),
            line(2, 73.0, 11.0, "read nine bar."),
            line(2, 100.0, 11.0, "New paragraph here."),
        ];
        let p = structure(lines, Some("T".into()), &[]);
        assert_eq!(
            p.sections[0].text,
            "The pump pressure is checked at every service visit. It should read nine bar.\n\nNew paragraph here."
        );
    }

    /// A PDF from object bodies (object `i + 1` is `objects[i]`; 1 is the catalog).
    fn pdf(objects: &[String]) -> Vec<u8> {
        pdf_raw(&objects.iter().map(|o| o.as_bytes().to_vec()).collect::<Vec<_>>())
    }

    fn pdf_raw(objects: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend(o);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        out
    }

    fn stream(dict: &str, data: &[u8]) -> String {
        format!("<< {dict} /Length {} >>\nstream\n{}\nendstream", data.len(), String::from_utf8_lossy(data))
    }

    /// One page with text "Outside form" that draws `/X0`; objects 6.. are the forms.
    fn page_with_forms(forms: Vec<String>) -> Vec<u8> {
        let xobjects: String = (0..forms.len()).map(|i| format!("/X{i} {} 0 R ", i + 6)).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> /XObject << {xobjects}>> >> /Contents 4 0 R >>"),
            stream("", b"BT /F1 12 Tf 72 720 Td (Outside form) Tj ET /X0 Do"),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        objects.extend(forms);
        pdf(&objects)
    }

    fn form(content: &str) -> String {
        stream("/Type /XObject /Subtype /Form /BBox [0 0 612 792]", content.as_bytes())
    }

    #[test]
    fn a_form_xobject_is_read_but_one_that_draws_itself_is_refused() {
        let ok = page_with_forms(vec![form("BT /F1 12 Tf 72 700 Td (Inside form) Tj ET")]);
        let p = parse(&ok).unwrap();
        let text: String = p.sections.iter().map(|s| s.text.clone()).collect();
        assert!(text.contains("Outside form") && text.contains("Inside form"), "{text}");

        // /X0 draws /X0: pdf-extract would recurse until the stack overflows (an abort).
        let cyclic = page_with_forms(vec![form("BT /F1 12 Tf 72 700 Td (Loop) Tj ET /X0 Do")]);
        match parse(&cyclic) {
            Err(PdfError::Parse(m)) => assert!(m.contains("cycle"), "{m}"),
            other => panic!("expected a parse error, got {other:?}"),
        }
        // A two-form cycle too.
        let two = page_with_forms(vec![form("/X1 Do"), form("/X0 Do")]);
        assert!(matches!(parse(&two), Err(PdfError::Parse(m)) if m.contains("cycle")));
    }

    #[test]
    fn forms_that_multiply_into_millions_of_draws_are_refused() {
        // Each of 24 forms draws the next twice: 2^24 draws from a few kilobytes.
        let n = 24;
        let forms: Vec<String> = (0..n)
            .map(|i| if i + 1 < n { form(&format!("/X{} Do /X{} Do", i + 1, i + 1)) } else { form("BT /F1 12 Tf 72 700 Td (Leaf) Tj ET") })
            .collect();
        let start = std::time::Instant::now();
        match parse(&page_with_forms(forms)) {
            Err(PdfError::Parse(m)) => assert!(m.contains("drawn more than"), "{m}"),
            other => panic!("expected a parse error, got {other:?}"),
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "{:?}", start.elapsed());
    }

    #[test]
    fn a_decompression_bomb_is_refused() {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![b' '; 3 * 1024 * 1024]).unwrap();
        let bomb = z.finish().unwrap();
        let mut stream = format!("<< /Filter /FlateDecode /Length {} >>\nstream\n", bomb.len()).into_bytes();
        stream.extend(&bomb);
        stream.extend(b"\nendstream");
        let out = pdf_raw(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_vec(),
            stream,
        ]);
        let doc = pdf_extract::Document::load_mem(&out).unwrap();
        assert!(check_inflated_size(&doc, 4 * 1024 * 1024).is_ok());
        match check_inflated_size(&doc, 1024 * 1024) {
            Err(PdfError::Parse(m)) => assert!(m.contains("decompression bomb"), "{m}"),
            other => panic!("expected a parse error, got {other:?}"),
        }
    }

    #[test]
    fn garbage_is_a_parse_error_not_a_panic() {
        assert!(matches!(
            parse(b"%PDF-1.4\n garbage"),
            Err(PdfError::Parse(_))
        ));
        assert!(matches!(
            parse(b"not a pdf at all"),
            Err(PdfError::Parse(_))
        ));
    }
}
