//! Turning the raw bytes of a text-based file (`.txt`, `.md`, `.html`) into a `String`.
//!
//! - UTF-8 (with or without BOM) is used as is.
//! - UTF-16 with a BOM is decoded.
//! - Files containing NUL bytes, or many other control bytes, are rejected as binary.
//! - Invalid UTF-8 that contains no valid multi-byte UTF-8 sequence at all is treated as a
//!   legacy 8-bit Western encoding and decoded as Windows-1252 (a superset of ISO-8859-1,
//!   the usual encoding of older Project Gutenberg and Windows text files), which is lossless
//!   for those files, unlike lossy UTF-8 decoding.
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

pub(crate) fn decode_text(bytes: &[u8]) -> Result<String, DecodeError> {
    let text = decode_inner(bytes)?;
    Ok(normalize_newlines(&text))
}

fn decode_inner(bytes: &[u8]) -> Result<String, DecodeError> {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return decode_inner(rest);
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
        return Ok(s.to_string());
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
    if valid_multibyte == 0 {
        let high = bytes.iter().filter(|&&b| b >= 0x80).count();
        if high as f64 > bytes.len() as f64 * MAX_HIGH_BYTE_FRACTION {
            return Err(DecodeError::Encoding(format!(
                "not UTF-8, and {high} of {} bytes are non-ASCII, so it isn't a Western 8-bit encoding either; \
                 convert it to UTF-8 and try again",
                bytes.len()
            )));
        }
        return Ok(bytes.iter().map(|&b| windows_1252(b)).collect());
    }
    if invalid_sequences as f64 <= chars.max(1) as f64 * MAX_LOSSY_FRACTION {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }
    Err(DecodeError::Encoding(format!(
        "not valid UTF-8 ({invalid_sequences} invalid byte sequences in {chars} characters); \
         convert it to UTF-8 and try again"
    )))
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
    fn utf16le_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "Hi ünï".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes).unwrap(), "Hi ünï");
    }
}
