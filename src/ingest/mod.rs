//! Reading files into [`crate::knowledge::Document`]s (text, markdown, HTML, PDF).
//! See docs/v0.7-learning-design.md, section "ingest".
//!
//! ```no_run
//! use std::path::PathBuf;
//! let found = sage::ingest::discover_with_skips(&[PathBuf::from("notes")], true);
//! for path in &found.files {
//!     match sage::ingest::load_document(path) {
//!         Ok(doc) => println!("{} ({} sections)", doc.title, doc.sections.len()),
//!         Err(e) => eprintln!("skipped {e}"),
//!     }
//! }
//! ```
//!
//! Every [`Document`] produced here has:
//! - `source`: the canonical absolute path of the file;
//! - `content_hash`: lowercase hex SHA-256 of the file's raw bytes;
//! - `format`: `"text"`, `"markdown"`, `"html"` or `"pdf"`;
//! - `title`: from the document itself (see each format's module docs), else the file stem;
//! - `sections`: at least one, none empty. Section text is plain text with paragraphs
//!   separated by `"\n\n"`; single `"\n"`s inside a paragraph are deliberate line breaks (list
//!   items, table rows, code). The heading that serves as the document's title (a Markdown
//!   or HTML H1, a PDF title heading) is left out of the heading paths: the chunker already
//!   puts the title in front of every path.
//!
//! Format details are documented at the top of `src/ingest/text.rs` (plain text and Project
//! Gutenberg), `markdown.rs`, `html.rs` and `pdf.rs`. File discovery rules: [`discover`].

mod decode;
mod discover;
mod html;
mod markdown;
mod pdf;
mod text;
mod util;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// An HTML page as Markdown, read as learning an `.html` file reads it (navigation, banners,
/// footers, scripts and drawings removed): its title (`<title>`, else the first `<h1>`) and its
/// text, each section under its headings (`##` for the outermost, as the first `<h1>` is the
/// title), paragraphs separated by blank lines.
pub fn html_to_markdown(html: &str) -> (Option<String>, String) {
    let parsed = html::parse(html);
    let mut out = String::new();
    let mut prev: Vec<String> = Vec::new();
    for s in &parsed.sections {
        let same = prev.iter().zip(&s.heading_path).take_while(|(a, b)| a == b).count();
        for (depth, h) in s.heading_path.iter().enumerate().skip(same) {
            let h = h.replace(['\r', '\n'], " ");
            out.push_str(&format!("{} {}\n\n", "#".repeat((depth + 2).min(6)), h.trim()));
        }
        let text = s.text.trim();
        if !text.is_empty() {
            out.push_str(text);
            out.push_str("\n\n");
        }
        prev = s.heading_path.clone();
    }
    (parsed.title, out)
}


use sha2::{Digest, Sha256};

use crate::knowledge::{Document, Section};

/// Character cleanup every ingested text gets (control characters other than `\n`/`\t`
/// dropped, odd spaces normalised); also applied to notes.
pub(crate) use util::clean_chars;

pub use discover::{
    discover, discover_with_skips, Discovery, SkipReason, Skipped, IGNORED_DIR_NAMES,
};

/// Files larger than this are not ingested (50 MB).
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// File extensions SAGE can read (lowercase, without the dot; matched case-insensitively).
pub const SUPPORTED_EXTENSIONS: &[&str] = &["txt", "text", "md", "markdown", "html", "htm", "pdf"];

/// Longest title kept (characters); longer titles are cut at a word boundary.
const MAX_TITLE_CHARS: usize = 200;

/// The `Document::format` string for a path, from its extension, or `None` if unsupported.
pub fn format_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "text" => Some("text"),
        "md" | "markdown" => Some("markdown"),
        "html" | "htm" => Some("html"),
        "pdf" => Some("pdf"),
        _ => None,
    }
}

/// Why a file couldn't be turned into a [`Document`]. Every variant carries the path and
/// a human-readable reason; `Display` prints `"<path>: <reason>"`.
#[derive(Debug)]
pub enum IngestError {
    /// Not a supported file type (or not a regular file).
    Unsupported { path: PathBuf, reason: String },
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge { path: PathBuf, reason: String },
    /// A text-format file whose bytes look binary.
    Binary { path: PathBuf, reason: String },
    /// Text that isn't valid UTF-8 (or a recognisable legacy encoding).
    Encoding { path: PathBuf, reason: String },
    /// The file couldn't be parsed (damaged or encrypted PDF, ...).
    Parse { path: PathBuf, reason: String },
    /// Parsed, but there is no text in it (empty file, scanned PDF, ...).
    NoText { path: PathBuf, reason: String },
    /// Reading the file failed.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl IngestError {
    /// The file this error is about.
    pub fn path(&self) -> &Path {
        match self {
            IngestError::Unsupported { path, .. }
            | IngestError::TooLarge { path, .. }
            | IngestError::Binary { path, .. }
            | IngestError::Encoding { path, .. }
            | IngestError::Parse { path, .. }
            | IngestError::NoText { path, .. }
            | IngestError::Io { path, .. } => path,
        }
    }

    /// The human-readable reason, without the path.
    pub fn reason(&self) -> String {
        match self {
            IngestError::Unsupported { reason, .. }
            | IngestError::TooLarge { reason, .. }
            | IngestError::Binary { reason, .. }
            | IngestError::Encoding { reason, .. }
            | IngestError::Parse { reason, .. }
            | IngestError::NoText { reason, .. } => reason.clone(),
            IngestError::Io { source, .. } => source.to_string(),
        }
    }
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path().display(), self.reason())
    }
}

impl std::error::Error for IngestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IngestError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn content_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Read one file into a [`Document`].
pub fn load_document(path: &Path) -> Result<Document, IngestError> {
    let io = |source: std::io::Error| IngestError::Io {
        path: path.to_path_buf(),
        source,
    };
    let meta = fs::metadata(path).map_err(io)?;
    if !meta.is_file() {
        return Err(IngestError::Unsupported {
            path: path.to_path_buf(),
            reason: "not a regular file".into(),
        });
    }
    let Some(format) = format_for_path(path) else {
        let ext = path
            .extension()
            .map(|e| format!("'.{}'", e.to_string_lossy()))
            .unwrap_or_else(|| "with no extension".into());
        return Err(IngestError::Unsupported {
            path: path.to_path_buf(),
            reason: format!(
                "unsupported file type {ext} (supported: {})",
                SUPPORTED_EXTENSIONS
                    .iter()
                    .map(|e| format!(".{e}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    };
    let too_large = |bytes: u64| IngestError::TooLarge {
        path: path.to_path_buf(),
        reason: format!(
            "{:.1} MB is over the {} MB limit",
            bytes as f64 / (1024.0 * 1024.0),
            MAX_FILE_BYTES / (1024 * 1024)
        ),
    };
    if meta.len() > MAX_FILE_BYTES {
        return Err(too_large(meta.len()));
    }
    let bytes = fs::read(path).map_err(io)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(too_large(bytes.len() as u64));
    }
    let canonical = fs::canonicalize(path).map_err(io)?;
    let Some(source) = canonical.to_str().map(str::to_string) else {
        // The source key is the path as text; a lossy conversion would let two different
        // files share one key, and one would silently replace the other.
        return Err(IngestError::Unsupported {
            path: path.to_path_buf(),
            reason: SkipReason::NonUtf8Path.to_string(),
        });
    };
    let stem = canonical
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    build_document(&bytes, format, None, path, source, stem)
}

/// A [`Document`] from bytes already read (`sage watch`: a file read once and hashed, or a web
/// page): `format` is `"text"`, `"markdown"`, `"html"` or `"pdf"`, read exactly as a file of
/// that format is. `source` is the document's key, `fallback_title` its title when the
/// document has none (a file's stem, a page's URL). `charset` is a declared charset label (an
/// HTTP `Content-Type` parameter), which wins over an HTML `<meta charset>`. Same limits as
/// [`load_document`] ([`MAX_FILE_BYTES`], binary detection, no text). `content_hash` is the
/// SHA-256 of `bytes`.
pub fn document_from_bytes(
    bytes: &[u8],
    format: &str,
    source: &str,
    fallback_title: &str,
    charset: Option<&str>,
) -> Result<Document, IngestError> {
    let path = Path::new(source);
    let Some(format) = ["text", "markdown", "html", "pdf"].into_iter().find(|f| *f == format) else {
        return Err(IngestError::Unsupported { path: path.to_path_buf(), reason: format!("unsupported format {format}") });
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(IngestError::TooLarge {
            path: path.to_path_buf(),
            reason: format!(
                "{:.1} MB is over the {} MB limit",
                bytes.len() as f64 / (1024.0 * 1024.0),
                MAX_FILE_BYTES / (1024 * 1024)
            ),
        });
    }
    let declared = charset.and_then(|c| encoding_rs::Encoding::for_label(c.trim().as_bytes()));
    build_document(bytes, format, declared, path, source.to_string(), fallback_title.to_string())
}

/// Parse `bytes` and assemble the [`Document`] ([`load_document`], [`document_from_bytes`]).
fn build_document(
    bytes: &[u8],
    format: &'static str,
    declared: Option<&'static encoding_rs::Encoding>,
    path: &Path,
    source: String,
    stem: String,
) -> Result<Document, IngestError> {
    let parsed = parse_bytes(bytes, format, declared).map_err(|e| e.with_path(path))?;
    let doc_title = parsed
        .title
        .map(|t| util::collapse_ws(&util::clean_chars(&t)))
        .filter(|t| !t.is_empty());
    let mut sections = normalize_sections(parsed.sections);
    if sections.is_empty() {
        // A file whose only text is its title (a one-line note): the title is the content.
        match &doc_title {
            Some(t) => sections.push(Section {
                heading_path: Vec::new(),
                text: t.clone(),
            }),
            None => {
                return Err(IngestError::NoText {
                    path: path.to_path_buf(),
                    reason: "the file contains no text".into(),
                })
            }
        }
    }
    let title = doc_title
        .map(|t| util::truncate_chars(&t, MAX_TITLE_CHARS))
        .unwrap_or(stem);
    Ok(Document {
        source,
        title,
        format: format.to_string(),
        sections,
        content_hash: content_hash(bytes),
    })
}

/// A parse failure before the path is attached.
enum ParseFailure {
    Binary(String),
    Encoding(String),
    Parse(String),
    NoText(String),
}

impl ParseFailure {
    fn with_path(self, path: &Path) -> IngestError {
        let path = path.to_path_buf();
        match self {
            ParseFailure::Binary(reason) => IngestError::Binary { path, reason },
            ParseFailure::Encoding(reason) => IngestError::Encoding { path, reason },
            ParseFailure::Parse(reason) => IngestError::Parse { path, reason },
            ParseFailure::NoText(reason) => IngestError::NoText { path, reason },
        }
    }
}

fn parse_bytes(
    bytes: &[u8],
    format: &str,
    charset: Option<&'static encoding_rs::Encoding>,
) -> Result<util::Parsed, ParseFailure> {
    if format == "pdf" {
        return pdf::parse(bytes).map_err(|e| match e {
            pdf::PdfError::Parse(r) => ParseFailure::Parse(r),
            pdf::PdfError::NoText(r) => ParseFailure::NoText(r),
        });
    }
    let declared = match charset {
        Some(c) => Some(c),
        None if format == "html" => decode::html_declared_charset(bytes),
        None => None,
    };
    let text = decode::decode_text_declared(bytes, declared).map_err(|e| match e {
        decode::DecodeError::Binary(r) => ParseFailure::Binary(r),
        decode::DecodeError::Encoding(r) => ParseFailure::Encoding(r),
    })?;
    Ok(match format {
        "markdown" => markdown::parse(&text),
        "html" => html::parse(&text),
        _ => text::parse(&text),
    })
}

/// Final cleanup shared by all formats: clean characters, trim line ends, drop blank lines
/// inside paragraphs, drop empty paragraphs and sections.
fn normalize_sections(sections: Vec<Section>) -> Vec<Section> {
    sections
        .into_iter()
        .filter_map(|s| {
            let paras: Vec<String> = s
                .text
                .split("\n\n")
                .map(|p| {
                    util::clean_chars(p)
                        .lines()
                        .map(str::trim_end)
                        .filter(|l| !l.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|p| !p.is_empty())
                .collect();
            if paras.is_empty() {
                return None;
            }
            Some(Section {
                heading_path: s
                    .heading_path
                    .iter()
                    .map(|h| util::collapse_ws(&util::clean_chars(h)))
                    .filter(|h| !h.is_empty())
                    .collect(),
                text: paras.join("\n\n"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
