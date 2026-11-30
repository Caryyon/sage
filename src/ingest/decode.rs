//! Turning the raw bytes of a text-based file (`.txt`, `.md`, `.html`) into a `String`.
//!
//! - UTF-8 (with or without BOM) is used as is.
//! - UTF-16 with a BOM is decoded.
//! - Files containing NUL bytes, or many other control bytes, are rejected as binary.
//! - Invalid UTF-8 in an HTML file that declares its charset (`<meta charset="windows-1251">`,
//!   or `http-equiv="Content-Type" content="text/html; charset=…"`) is decoded with that
//!   encoding (any WHATWG label: Cyrillic, Greek, Central European, CJK, ...).
//! - Other invalid UTF-8 that is mostly invalid sequences (more than twice as many as valid
//!   multi-byte ones, so a stray `ß“` that happens to form valid UTF-8 doesn't count) is
//!   treated as a legacy 8-bit Western encoding and decoded as Windows-1252 (a superset of
//!   ISO-8859-1, the usual encoding of older Project Gutenberg and Windows text files), which
//!   is lossless for those files, unlike lossy UTF-8 decoding. Unless it doesn't look Western:
//!   more than 30% of its bytes are non-ASCII, or its non-ASCII bytes come in runs (Cyrillic,
//!   Greek or Central European words are runs of high bytes; Western accents are isolated).
//!   Then it is rejected: decoding it as Windows-1252 would store mojibake.
//! - Otherwise invalid UTF-8 is decoded lossily (U+FFFD) when at most 1% of the characters
//!   are affected, and rejected beyond that.
//!
//! Newlines are normalised to `\n`.

/// Why bytes couldn't be decoded as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DecodeError {
    Binary(String),
    Encoding(String),
}

/// Share of characters that may be replaced by U+FFFD in a mostly-UTF-8 file.
const MAX_LOSSY_FRACTION: f64 = 0.01;
/// Share of bytes that may be C0 control characters (other than tab/newline/CR/FF) in text.
const MAX_CONTROL_FRACTION: f64 = 0.01;
/// Share of bytes >= 0x80 above which an 8-bit file is not plausibly Western-European text
/// (French or Portuguese prose is under ~10%; Cyrillic or Greek 8-bit encodings are 50%+).
const MAX_HIGH_BYTE_FRACTION: f64 = 0.30;

/// Of the non-ASCII bytes of a Western 8-bit text, at most this share may sit in runs of
/// three or more (French "été" or German "Größe" have none; Russian "Новости" is one run of 7).
const MAX_HIGH_RUN_FRACTION: f64 = 0.15;

#[cfg(test)]
pub(crate) fn decode_text(bytes: &[u8]) -> Result<String, DecodeError> {
    decode_text_declared(bytes, None)
}

/// [`decode_text`], with the encoding the file declares (an HTML `<meta charset>`), used when
/// the bytes aren't valid UTF-8.
pub(crate) fn decode_text_declared(bytes: &[u8], declared: Option<&'static encoding_rs::Encoding>) -> Result<String, DecodeError> {
    let text = decode_inner(bytes, declared)?;
    Ok(normalize_newlines(&text))
}

/// The charset an HTML file declares in a `<meta>` tag within its first 4 KiB, unless it is
/// UTF-8 or UTF-16 (which a `<meta>` can't declare; BOMs handle those).
pub(crate) fn html_declared_charset(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let head = &bytes[..bytes.len().min(4096)];
    let lower: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
    let mut from = 0;
    while let Some(i) = find(&lower[from..], b"<meta") {
        let start = from + i;
        let end = find(&lower[start..], b">").map_or(lower.len(), |e| start + e);
        let tag = &lower[start..end];
        if let Some(c) = find(tag, b"charset") {
            let mut rest = &tag[c + b"charset".len()..];
            rest = trim_ascii_start(rest);
            if let Some(r) = rest.strip_prefix(b"=") {
                let r = trim_ascii_start(r);
                let r = r.strip_prefix(b"\"").or_else(|| r.strip_prefix(b"'")).unwrap_or(r);
                let label: Vec<u8> = r
                    .iter()
                    .copied()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
                    .collect();
                if let Some(enc) = encoding_rs::Encoding::for_label(&label) {
                    let unicode = enc == encoding_rs::UTF_8 || enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE;
                    return (!unicode).then_some(enc);
                }
            }
        }
        from = end.max(start + 1);
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn trim_ascii_start(b: &[u8]) -> &[u8] {
    let n = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    &b[n..]
}

fn decode_inner(bytes: &[u8], declared: Option<&'static encoding_rs::Encoding>) -> Result<String, DecodeError> {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return decode_inner(rest, None);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return decode_utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return decode_utf16(rest, u16::from_be_bytes);
    }
    if let Some(pos) = bytes.iter().position(|&b| b == 0) {
        return Err(DecodeError::Binary(format!(
            "contains NUL bytes (first at byte {pos}), so it looks like a binary file, not text"
        )));
    }
    let controls = bytes.iter().filter(|&&b| is_suspicious_control(b)).count();
    if controls > 8 && controls as f64 > bytes.len() as f64 * MAX_CONTROL_FRACTION {
        return Err(DecodeError::Binary(format!(
            "{controls} control bytes in {} bytes, so it looks like a binary file, not text",
            bytes.len()
        )));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        // Valid UTF-8 wins over a declaration: a page saved again as UTF-8 often keeps its old
        // <meta charset>.
        return Ok(s.to_string());
    }
    if let Some(enc) = declared {
        let (text, _, _) = enc.decode(bytes);
        return Ok(text.into_owned());
    }

    // Invalid UTF-8. Count what kind of non-ASCII content there is.
    let mut invalid_sequences = 0usize;
    let mut valid_multibyte = 0usize;
    let mut chars = 0usize;
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            chars += 1;
            if !c.is_ascii() {
                valid_multibyte += 1;
            }
        }
        if !chunk.invalid().is_empty() {
            invalid_sequences += 1;
            chars += 1;
        }
    }
    // A Windows-1252 file has many invalid sequences and, by accident, few valid ones ("ß“" is
    // DF 93, valid UTF-8 for U+07D3); a UTF-8 file with a stray bad byte has the opposite mix.
    let looks_8bit = invalid_sequences > 2 * valid_multibyte;
    let lossy_ok = invalid_sequences as f64 <= chars.max(1) as f64 * MAX_LOSSY_FRACTION;
    if looks_8bit || !lossy_ok {
        match western_8bit(bytes) {
            Ok(text) => return Ok(text),
            Err(e) if looks_8bit => return Err(e),
            Err(_) => {}
        }
    }
    if lossy_ok {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }
    Err(DecodeError::Encoding(format!(
        "not valid UTF-8 ({invalid_sequences} invalid byte sequences in {chars} characters); \
         convert it to UTF-8 and try again"
    )))
}

/// Decode as Windows-1252 if the bytes plausibly are Western-European 8-bit text.
fn western_8bit(bytes: &[u8]) -> Result<String, DecodeError> {
    let high = bytes.iter().filter(|&&b| b >= 0x80).count();
    let not_western = |why: String| {
        DecodeError::Encoding(format!(
            "not UTF-8, and {why}, so it doesn't look like a Western 8-bit encoding either (Cyrillic, \
             Greek or Central European text?); convert it to UTF-8 and try again"
        ))
    };
    // (Shares mean little in a handful of bytes.)
    if bytes.len() >= 64 && high as f64 > bytes.len() as f64 * MAX_HIGH_BYTE_FRACTION {
        return Err(not_western(format!("{high} of {} bytes are non-ASCII", bytes.len())));
    }
    let mut in_runs = 0usize;
    let mut run = 0usize;
    for &b in bytes.iter().chain(std::iter::once(&b' ')) {
        if b >= 0x80 {
            run += 1;
        } else {
            if run >= 3 {
                in_runs += run;
            }
            run = 0;
        }
    }
    if high >= 20 && in_runs as f64 > high as f64 * MAX_HIGH_RUN_FRACTION {
        return Err(not_western(format!("{in_runs} of its {high} non-ASCII bytes come in runs, as in non-Latin words")));
    }
    Ok(bytes.iter().map(|&b| windows_1252(b)).collect())
}

fn decode_utf16(bytes: &[u8], f: fn([u8; 2]) -> u16) -> Result<String, DecodeError> {
    let units = bytes.chunks(2).map(|c| f([c[0], *c.get(1).unwrap_or(&0)]));
    let mut out = String::with_capacity(bytes.len() / 2);
    let mut bad = 0usize;
    let mut total = 0usize;
    for r in char::decode_utf16(units) {
        total += 1;
        match r {
            Ok('\0') => {
                return Err(DecodeError::Binary(
                    "UTF-16 text containing NUL characters, so it looks like a binary file".into(),
                ))
            }
            Ok(c) => out.push(c),
            Err(_) => {
                bad += 1;
                out.push('\u{FFFD}');
            }
        }
    }
    if bad as f64 > total.max(1) as f64 * MAX_LOSSY_FRACTION {
        return Err(DecodeError::Encoding(format!(
            "invalid UTF-16 ({bad} bad code units of {total})"
        )));
    }
    Ok(out)
}

fn is_suspicious_control(b: u8) -> bool {
    matches!(b, 0x01..=0x08 | 0x0E..=0x1A | 0x1C..=0x1F | 0x7F)
}

/// `\r\n` and lone `\r` become `\n`.
pub(crate) fn normalize_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Windows-1252 byte → char. Bytes undefined in Windows-1252 map to the C1 control of the
/// same value, as browsers do.
fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}',
        '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}',
        '\u{9D}', '\u{017E}', '\u{0178}',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_with_bom_and_crlf() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFa\r\nb\rc").unwrap(), "a\nb\nc");
    }

    #[test]
    fn nul_bytes_are_binary() {
        let err = decode_text(b"PK\x03\x04\x00\x00abc").unwrap_err();
        assert!(
            matches!(err, DecodeError::Binary(ref m) if m.contains("NUL")),
            "{err:?}"
        );
    }

    #[test]
    fn many_control_bytes_are_binary() {
        let bytes: Vec<u8> = (0..400u32)
            .map(|i| if i % 5 == 0 { 0x02 } else { b'a' })
            .collect();
        assert!(matches!(decode_text(&bytes), Err(DecodeError::Binary(_))));
    }

    #[test]
    fn latin1_text_decodes_as_windows_1252() {
        // "Le café est très bon – naïve" in Windows-1252
        let bytes = b"Le caf\xE9 est tr\xE8s bon \x96 na\xEFve";
        assert_eq!(decode_text(bytes).unwrap(), "Le café est très bon – naïve");
    }

    #[test]
    fn mostly_utf8_with_one_bad_byte_is_decoded_lossily() {
        let mut bytes = "héllo wörld ".repeat(20).into_bytes();
        bytes.push(0xFF);
        let s = decode_text(&bytes).unwrap();
        assert!(s.starts_with("héllo wörld"));
        assert!(s.ends_with('\u{FFFD}'));
    }

    #[test]
    fn mostly_invalid_utf8_is_an_encoding_error() {
        let mut bytes = "é".as_bytes().to_vec(); // one valid multi-byte char
        for _ in 0..50 {
            bytes.extend_from_slice(b"ab\xC3"); // truncated sequences
        }
        assert!(matches!(decode_text(&bytes), Err(DecodeError::Encoding(_))));
    }

    #[test]
    fn high_bit_8bit_text_is_rejected() {
        let bytes: Vec<u8> = (0..200u32)
            .map(|i| if i % 2 == 0 { 0xE0 } else { b' ' })
            .collect();
        assert!(matches!(decode_text(&bytes), Err(DecodeError::Encoding(_))));
    }

    #[test]
    fn an_accidental_valid_utf8_pair_doesnt_stop_windows_1252_decoding() {
        // DF 93 ("ß“") and C9 A0 ("É" + no-break space) happen to be valid UTF-8.
        assert_eq!(decode_text(b"Spa\xDF\x93 und M\xFCller").unwrap(), "Spaß“ und Müller");
        assert_eq!(decode_text(b"\xC9T\xC9\xA0caf\xE9").unwrap(), "ÉTÉ\u{A0}café");
        let mut german = Vec::new();
        for _ in 0..100 {
            german.extend_from_slice(b"Herr M\xFCller sagte: \x84Das hat richtig Spa\xDF\x93. ");
        }
        let s = decode_text(&german).unwrap();
        assert!(s.contains("Herr Müller sagte: „Das hat richtig Spaß“."), "{}", &s[..80]);
        // Mostly ASCII with one Windows-1252 line: no U+FFFD either.
        let mut mostly = "plain ascii text here. ".repeat(200).into_bytes();
        mostly.extend_from_slice(b"Herr M\xFCller sagte: \x84Das hat richtig Spa\xDF\x93. Caf\xE9.");
        let s = decode_text(&mostly).unwrap();
        assert!(s.ends_with("Herr Müller sagte: „Das hat richtig Spaß“. Café."), "{}", &s[s.len() - 60..]);
    }

    #[test]
    fn non_western_8bit_text_is_rejected_not_turned_into_mojibake() {
        // Greek ISO-8859-7 README with code blocks: few high bytes overall, but in runs.
        let mut greek = b"# \xCF\xE4\xE7\xE3\xFC\xF2 \xE5\xE3\xEA\xE1\xF4\xDC\xF3\xF4\xE1\xF3\xE7\xF2\n\n".to_vec();
        greek.extend("```bash\ncargo build --release\nsudo make install PREFIX=/usr/local\n```\n".repeat(20).as_bytes());
        greek.extend(b"\xD4\xF1\xDD\xEE\xF4\xE5 \xF4\xEF \xF3\xE5\xEd\xDC\xF1\xE9\xEF.\n");
        match decode_text(&greek) {
            Err(DecodeError::Encoding(m)) => assert!(m.contains("Western"), "{m}"),
            other => panic!("expected an encoding error, got {other:?}"),
        }
        // Polish Windows-1250 prose.
        let polish = b"Za\xBF\xF3\xB3\xE6 g\xEA\x9Cl\xB9 ja\x9F\xF1. \xA3\xF3d\x9F to miasto. ".repeat(10);
        assert!(matches!(decode_text(&polish), Err(DecodeError::Encoding(_))));
    }

    #[test]
    fn html_meta_charset_decodes_legacy_encodings() {
        let html = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1251\">\
<title>\xCD\xEE\xE2\xEE\xF1\xF2\xE8 \xF0\xE5\xE3\xE8\xEE\xED\xE0</title></head><body><script>var x=1;</script></body></html>";
        let enc = html_declared_charset(html);
        assert_eq!(enc, Some(encoding_rs::WINDOWS_1251));
        assert!(decode_text_declared(html, enc).unwrap().contains("Новости региона"));
        let greek = b"<html><head><meta charset='iso-8859-7'></head><body>\xC5\xE3\xEA\xE1\xF4\xDC\xF3\xF4\xE1\xF3\xE7</body></html>";
        assert!(decode_text_declared(greek, html_declared_charset(greek)).unwrap().contains("Εγκατάσταση"));
        // A page saved again as UTF-8 keeps its old meta: valid UTF-8 wins.
        let resaved = "<meta charset=\"windows-1251\"><p>Новости</p>".as_bytes();
        assert_eq!(decode_text_declared(resaved, html_declared_charset(resaved)).unwrap(), "<meta charset=\"windows-1251\"><p>Новости</p>");
        assert_eq!(html_declared_charset(b"<meta charset=utf-8>"), None);
        assert_eq!(html_declared_charset(b"<p>no meta</p>"), None);
    }

    #[test]
    fn utf16le_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "Hi ünï".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes).unwrap(), "Hi ünï");
    }
}
