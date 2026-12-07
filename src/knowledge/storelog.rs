//! The knowledge store's append-only change log (`knowledge.log`): its on-disk framing and
//! records. The format and the rules for reading and writing it are documented in
//! [`super::store`] ("File format (version 2)"); [`super::store::KnowledgeStore`] is the only
//! user.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};

use bincode::Options;
use serde::{Deserialize, Serialize};

use super::store::{Checksum, SourceRecord, StoreHeader, StoredChunk};

/// First bytes of every log file.
pub(crate) const LOG_MAGIC: [u8; 8] = *b"SAGEKLOG";
/// The log format version this build reads and writes. A new record kind or a change to an
/// existing one bumps it, so an older SAGE refuses the log instead of misreading it.
pub(crate) const LOG_VERSION: u32 = 1;
/// magic 8 · version 4 · flags 4 · base_id 8 · base_seq 8 · checksum 8.
pub(crate) const LOG_HEADER_LEN: u64 = 40;
/// First bytes of every frame.
pub(crate) const FRAME_MAGIC: [u8; 4] = *b"SGLF";
/// magic 4 · flags 4 · seq 8 · payload_len 8.
const FRAME_HEAD_LEN: usize = 24;
/// Frame head plus the trailing checksum.
pub(crate) const FRAME_OVERHEAD: u64 = FRAME_HEAD_LEN as u64 + 8;

/// One change to a store. A frame holds the records of one save, applied in order and all
/// together. Every mutation of [`super::store::KnowledgeStore`] goes through one of these, live
/// and on replay, so the store in memory and the store on disk are the same.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum LogOp {
    /// Store `record`'s chunks (already in insertion order, ids assigned, rows L2-normalised),
    /// replacing any earlier version of `record.source`.
    Upsert { record: SourceRecord, chunks: Vec<StoredChunk>, rows: Vec<f32>, next_id: u64, updated_at: u64 },
    /// Forget a source and its chunks.
    Remove { source: String, updated_at: u64 },
    /// `access_count += 1`, `last_accessed = at` for each of `ids` still stored.
    Access { ids: Vec<u64>, at: u64 },
    /// `MemoryMeta::importance = importance` on every chunk of `source`.
    Importance { source: String, importance: Option<f32> },
    /// Replace the store header (reserved for header-only changes).
    Header { header: StoreHeader },
}

pub(crate) fn opts() -> bincode::DefaultOptions {
    bincode::DefaultOptions::new()
}

/// Append `op`'s encoding to a frame payload under construction.
pub(crate) fn encode_op(op: &LogOp, payload: &mut Vec<u8>) {
    opts().serialize_into(payload, op).expect("serialising a log record into memory cannot fail");
}

/// The records of a frame payload, in order.
pub(crate) fn decode_ops(mut payload: &[u8]) -> Result<Vec<LogOp>, String> {
    let mut ops = Vec::new();
    while !payload.is_empty() {
        ops.push(opts().deserialize_from(&mut payload).map_err(|e| format!("unreadable log record: {e}"))?);
    }
    Ok(ops)
}

pub(crate) fn encode_header(base_id: u64, base_seq: u64) -> Vec<u8> {
    let mut h = Vec::with_capacity(LOG_HEADER_LEN as usize);
    h.extend_from_slice(&LOG_MAGIC);
    h.extend_from_slice(&LOG_VERSION.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&base_id.to_le_bytes());
    h.extend_from_slice(&base_seq.to_le_bytes());
    let mut sum = Checksum::new();
    sum.update(&h);
    h.extend_from_slice(&sum.finish().to_le_bytes());
    h
}

/// A log header that can't be used: not a log, a newer format, or damaged.
#[derive(Debug)]
pub(crate) enum HeaderError {
    NotALog(String),
    Unsupported(u32),
    Damaged(String),
}

/// `(base_id, base_seq)` of a log header.
pub(crate) fn decode_header(h: &[u8]) -> Result<(u64, u64), HeaderError> {
    if h.len() < LOG_HEADER_LEN as usize || h[..8] != LOG_MAGIC {
        return Err(HeaderError::NotALog("wrong magic bytes or too short".into()));
    }
    let version = u32::from_le_bytes(h[8..12].try_into().unwrap());
    if version != LOG_VERSION {
        return Err(HeaderError::Unsupported(version));
    }
    let mut sum = Checksum::new();
    sum.update(&h[..32]);
    if sum.finish() != u64::from_le_bytes(h[32..40].try_into().unwrap()) {
        return Err(HeaderError::Damaged("header checksum mismatch".into()));
    }
    Ok((u64::from_le_bytes(h[16..24].try_into().unwrap()), u64::from_le_bytes(h[24..32].try_into().unwrap())))
}

/// A whole frame: head, payload, checksum over both, keyed with `key` (the base id: the
/// checksum is computed over its 8 LE bytes followed by the frame's). The key makes a frame
/// valid only in the log of its own base, so learned text that happens to (or was made to)
/// hold the bytes of a frame can't pass for a later intact one when a crash tears the append
/// that carries it: whoever wrote it can't know the base id, which is random.
pub(crate) fn encode_frame(key: u64, seq: u64, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(FRAME_OVERHEAD as usize + payload.len());
    f.extend_from_slice(&FRAME_MAGIC);
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&seq.to_le_bytes());
    f.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    f.extend_from_slice(payload);
    let mut sum = Checksum::new();
    sum.update(&key.to_le_bytes());
    sum.update(&f);
    f.extend_from_slice(&sum.finish().to_le_bytes());
    f
}

/// Where a scan of the log stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    /// Offset just past the last valid frame.
    pub end: u64,
    /// Sequence number of the last valid frame (the starting value if none).
    pub last_seq: u64,
    /// Valid frames read.
    pub frames: u64,
    /// Bytes after `end` that are not a valid frame: a torn tail (a write cut short by a crash,
    /// or one still in progress), which a writer truncates before its next append.
    pub torn: u64,
}

#[derive(Debug)]
pub(crate) enum ScanError {
    Io(io::Error),
    /// Committed data is damaged (a bad frame followed by valid ones, an unreadable record in a
    /// frame whose checksum is fine, or a record that doesn't fit the store).
    Corrupt(String),
}

impl From<io::Error> for ScanError {
    fn from(e: io::Error) -> Self {
        ScanError::Io(e)
    }
}

/// The frame at the start of `buf` if it is complete, intact and numbered `seq`: its length
/// and payload range.
fn frame_at(buf: &[u8], key: u64, seq: u64) -> Option<(usize, std::ops::Range<usize>)> {
    if buf.len() < FRAME_OVERHEAD as usize || buf[..4] != FRAME_MAGIC || buf[4..8] != [0; 4] {
        return None;
    }
    if u64::from_le_bytes(buf[8..16].try_into().unwrap()) != seq {
        return None;
    }
    let len = u64::from_le_bytes(buf[16..24].try_into().unwrap());
    let total = (FRAME_OVERHEAD).checked_add(len).filter(|&t| t <= buf.len() as u64)? as usize;
    let body = total - 8;
    let mut sum = Checksum::new();
    sum.update(&key.to_le_bytes());
    sum.update(&buf[..body]);
    (sum.finish() == u64::from_le_bytes(buf[body..total].try_into().unwrap())).then_some((total, FRAME_HEAD_LEN..body))
}

/// Read the frames of `file` from `offset` (where frame `last_seq + 1` is expected) up to
/// `len`, the file length when the reader looked: a writer may be appending, and anything it
/// adds later is simply not read. Each valid frame's payload goes to `apply`, in order. Stops
/// at the first frame that is incomplete or fails its checksum: that is a torn tail, unless a
/// valid later frame follows it, which means committed data is damaged ([`ScanError::Corrupt`]).
pub(crate) fn scan(
    file: &mut File,
    key: u64,
    offset: u64,
    len: u64,
    last_seq: u64,
    mut apply: impl FnMut(u64, &[u8]) -> Result<(), String>,
) -> Result<Scan, ScanError> {
    let mut s = Scan { end: offset, last_seq, frames: 0, torn: 0 };
    if len <= offset {
        return Ok(s);
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut r = BufReader::with_capacity(1 << 20, &mut *file);
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let left = len - s.end;
        if left == 0 {
            return Ok(s);
        }
        let mut head = [0u8; FRAME_HEAD_LEN];
        let complete = left >= FRAME_OVERHEAD && read_full(&mut r, &mut head)? && {
            let plen = u64::from_le_bytes(head[16..24].try_into().unwrap());
            head[..4] == FRAME_MAGIC && FRAME_OVERHEAD.checked_add(plen).is_some_and(|t| t <= left)
        };
        let frame_len = if complete {
            let plen = u64::from_le_bytes(head[16..24].try_into().unwrap()) as usize;
            buf.clear();
            buf.extend_from_slice(&head);
            buf.resize(FRAME_HEAD_LEN + plen + 8, 0);
            if read_full(&mut r, &mut buf[FRAME_HEAD_LEN..])? {
                frame_at(&buf, key, s.last_seq + 1).map(|(n, _)| n)
            } else {
                None
            }
        } else {
            None
        };
        let Some(n) = frame_len else {
            // Not a valid next frame. Torn, unless a valid later frame proves otherwise.
            drop(r);
            if let Some(at) = later_valid_frame(file, key, s.end, len, s.last_seq)? {
                return Err(ScanError::Corrupt(format!(
                    "the log record at byte {} is damaged, but a later one (at byte {at}) is intact",
                    s.end
                )));
            }
            s.torn = len - s.end;
            return Ok(s);
        };
        let seq = s.last_seq + 1;
        apply(seq, &buf[FRAME_HEAD_LEN..n - 8]).map_err(ScanError::Corrupt)?;
        s.end += n as u64;
        s.last_seq = seq;
        s.frames += 1;
    }
}

/// Offset of an intact frame numbered above `last_seq` somewhere after `from` (exclusive).
/// `read_exact`, but `Ok(false)` when the file ends first: it got shorter after its length was
/// taken (a writer cut off a torn tail under its lock while we read without one). What is left
/// past the last whole frame is then a torn tail to this read too.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    match r.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

fn later_valid_frame(file: &mut File, key: u64, from: u64, len: u64, last_seq: u64) -> io::Result<Option<u64>> {
    file.seek(SeekFrom::Start(from))?;
    let mut rest = Vec::with_capacity((len - from) as usize);
    file.take(len - from).read_to_end(&mut rest)?;
    for p in 1..rest.len().saturating_sub(FRAME_OVERHEAD as usize - 1) {
        if rest[p..p + 4] != FRAME_MAGIC {
            continue;
        }
        let seq = u64::from_le_bytes(rest[p + 8..p + 16].try_into().unwrap());
        if seq > last_seq && frame_at(&rest[p..], key, seq).is_some() {
            return Ok(Some(from + p as u64));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_frame_round_trip_and_reject_damage() {
        let h = encode_header(7, 41);
        assert_eq!(h.len() as u64, LOG_HEADER_LEN);
        assert_eq!(decode_header(&h).unwrap(), (7, 41));
        let mut bad = h.clone();
        bad[20] ^= 1;
        assert!(matches!(decode_header(&bad), Err(HeaderError::Damaged(_))));
        let mut newer = h.clone();
        newer[8] = 2;
        assert!(matches!(decode_header(&newer), Err(HeaderError::Unsupported(2))));

        let ops = vec![
            LogOp::Remove { source: "a".into(), updated_at: 3 },
            LogOp::Access { ids: vec![1, 2], at: 9 },
            LogOp::Importance { source: "b".into(), importance: Some(0.5) },
        ];
        let mut payload = Vec::new();
        for op in &ops {
            encode_op(op, &mut payload);
        }
        assert_eq!(decode_ops(&payload).unwrap(), ops);
        let f = encode_frame(7, 42, &payload);
        let (n, range) = frame_at(&f, 7, 42).unwrap();
        assert_eq!((n, &f[range]), (f.len(), &payload[..]));
        assert!(frame_at(&f, 7, 43).is_none(), "wrong sequence number");
        assert!(frame_at(&f, 8, 42).is_none(), "another base's frame");
        assert!(frame_at(&f[..f.len() - 1], 7, 42).is_none(), "incomplete");
        let mut flipped = f.clone();
        flipped[30] ^= 0x10;
        assert!(frame_at(&flipped, 7, 42).is_none(), "checksum");
    }

    #[test]
    fn a_log_that_shrinks_while_it_is_read_ends_in_a_torn_tail() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.log");
        let one = encode_frame(7, 1, b"one");
        let mut bytes = one.clone();
        bytes.extend_from_slice(&encode_frame(7, 2, b"two")[..10]);
        std::fs::write(&p, &bytes).unwrap();
        let mut file = File::open(&p).unwrap();
        // A writer cut the torn tail off (and maybe appended less) after we took the length.
        let s = scan(&mut file, 7, 0, bytes.len() as u64 + 500, 0, |_, _| Ok(())).unwrap();
        assert_eq!((s.frames, s.end, s.last_seq), (1, one.len() as u64, 1));
    }
}
