//! The cube's file container (§4.1), shared by `cube.index.bin` (fast layer) and `cube.bin`
//! (written by `sage dream` only).
//!
//! ```text
//! offset  size     field
//! 0       6        magic  b"SAGECI" (cube.index.bin) | b"SAGECB" (cube.bin)
//! 6       4        format_version u32 LE (1: A3's records; 2: A5's detector-v2 records; 3: A6's
//!                  detector-v3 records with slots, `WSEQ` and `SVEC`; 4: format 3 and `CEMB`,
//!                  the embedder the records and statement vectors were computed with)
//! 10      8        header_len u64 LE
//! 18      …        bincode(Header)                      [bincode DefaultOptions, as the store]
//! …       4        n_sections u32 LE
//! …       n·32     directory: { tag [u8;4], offset u64, len u64, checksum u64, pad u32 }
//! …       …        sections (bincode values or little-endian f32 arrays)
//! …       8        file checksum u64 over every preceding byte (the store's `Checksum`)
//! ```
//!
//! Lengths are checked against the file size before anything is allocated; every section has
//! its own checksum; saves are atomic (temp file, fsync, rename, directory fsync). Unknown tags
//! are skipped; a newer `format_version` is an error ("upgrade SAGE"). A missing file is not an
//! error (the caller's defined empty state); an unreadable, damaged or foreign one is (I9).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use bincode::Options;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::knowledge::store::{create_unique_temp, dir_sync_unsupported, sync_dir, Checksum};
use crate::knowledge::KnowledgeStore;

pub const INDEX_MAGIC: [u8; 6] = *b"SAGECI";
pub const CUBE_MAGIC: [u8; 6] = *b"SAGECB";
/// The newest format this build reads and writes. Version 2 (amendment A5) differs from version 1
/// only in the layout of supersession records (`SUPP`, `CONT`): they carry the detector, the
/// sentence cosine and the cue's position. A file whose records are all A3's (detector v1),
/// written by detector v1, is still written as version 1, byte for byte as the A3 build wrote it.
/// Version 3 (amendment A6, detector v3) adds slots to the records and the sections `WSEQ` (the
/// write sequence) and `SVEC` (stored statement vectors); it is written only by detector v3, so a
/// detector-v2 writer still writes version 2, byte for byte as v0.8 did. v0.8 rejects version 3
/// ("upgrade SAGE").
///
/// Version 4 is version 3 with `CEMB`: the embedder (id and dimension) every record's cosine and
/// every statement vector of the file was computed with. Version 3 didn't say: a store moved to
/// another embedder of the same dimension (`sage reindex`) kept its records and statement vectors,
/// and query-aware application then compared query vectors of one embedder with statement vectors
/// of another. A version-3 file's embedder is unknown, so it is out of date: its records act on no
/// search until `sage learn` or `sage dream` rebuilds it ([`built_with`]). Detectors v3 and v4
/// write version 4; detector v2 still writes version 2.
pub const FORMAT_VERSION: u32 = 4;
/// A3's format.
pub const FORMAT_V1: u32 = 1;
/// A5's format (detector-v2 records; v0.8's files).
pub const FORMAT_V2: u32 = 2;
/// A6's format (detector-v3 and -v4 records, `WSEQ`, `SVEC`), without `CEMB`.
pub const FORMAT_V3: u32 = 3;
/// `CDET` (format 2 and later): the corrections detector of the file's writer (u32: 1, 2, 3 or 4).
pub const CDET: Tag = *b"CDET";
/// `CEMB` (format 4): the embedder the file's records and statement vectors were computed with
/// ([`CorrEmbedder`]).
pub const CEMB: Tag = *b"CEMB";

pub const INDEX_FILE: &str = "cube.index.bin";
pub const CUBE_FILE: &str = "cube.bin";
pub const DREAMS_LOG: &str = "cube.dreams.jsonl";

pub type Tag = [u8; 4];

/// Binds a cube file to its store (§4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// `StoreHeader::created_at`; a different value is a foreign store.
    pub store_created_at: u64,
    pub embedder_id: String,
    pub dim: u32,
    /// `StoreHeader::next_id` when the file was written: ids at or above it are new since.
    pub store_next_id_seen: u64,
    /// Xor-fold of splitmix64(id) over the covered chunks.
    pub id_digest: u64,
    pub n_chunks: u64,
}

pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl Binding {
    pub fn of(store: &KnowledgeStore) -> Binding {
        let h = store.header();
        Binding {
            store_created_at: h.created_at,
            embedder_id: h.embedder_id.clone(),
            dim: h.dim,
            store_next_id_seen: h.next_id,
            id_digest: store.chunks().iter().fold(0u64, |a, c| a ^ splitmix64(c.id)),
            n_chunks: store.len() as u64,
        }
    }

    /// Same store, same chunks.
    pub fn covers(&self, other: &Binding) -> bool {
        self.store_created_at == other.store_created_at && self.id_digest == other.id_digest && self.n_chunks == other.n_chunks
    }
}

/// The embedder a cube file's records were found with and its statement vectors computed with
/// (`CEMB`): the store's embedder when the file was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrEmbedder {
    pub id: String,
    pub dim: u32,
}

impl CorrEmbedder {
    /// The store's embedder.
    pub fn of(store: &KnowledgeStore) -> CorrEmbedder {
        CorrEmbedder { id: store.embedder_id().to_string(), dim: store.dim() as u32 }
    }

    /// Whether this is the store's embedder.
    pub fn is_store_embedder(&self, store: &KnowledgeStore) -> bool {
        self.id == store.embedder_id() && self.dim as usize == store.dim()
    }
}

/// The `CEMB` section a writer of format 4 adds: the store's embedder, which is the only one the
/// writers run (`update`, `dream`; they refuse any other).
pub fn embedder_section(store: &KnowledgeStore) -> (Tag, Vec<u8>) {
    (CEMB, enc(&CorrEmbedder::of(store)))
}

/// The embedder a cube file's records were computed with, as far as the file says (`None`:
/// unknown). Format 4: its `CEMB` (`None` without one). Format 3: unknown (written before SAGE
/// recorded it; a store moved to another embedder kept such a file's records and statement
/// vectors). Formats 1 and 2 (detector-v1 and -v2 records: no statement vectors, applied
/// statically): the store's embedder when the file was written, from its binding.
pub fn built_with<H>(path: &Path, f: &CubeFile<H>, binding: &Binding) -> Result<Option<CorrEmbedder>, CubeFileError> {
    Ok(match f.version {
        FORMAT_V1 | FORMAT_V2 => Some(CorrEmbedder { id: binding.embedder_id.clone(), dim: binding.dim }),
        FORMAT_V3 => None,
        _ => match f.section(&CEMB) {
            Some(b) => Some(dec(path, "CEMB", b)?),
            None => None,
        },
    })
}

/// Why a cube file's records can't be used with `store` (`None`: they can): they were found with
/// another embedder, or with one the file doesn't name ([`built_with`]).
pub fn embedder_mismatch(built: Option<&CorrEmbedder>, store: &KnowledgeStore) -> Option<String> {
    match built {
        Some(e) if e.is_store_embedder(store) => None,
        Some(e) if e.id == store.embedder_id() => {
            Some(format!("records found with {} at {} dimensions; the store now has {}", e.id, e.dim, store.dim()))
        }
        Some(e) => Some(format!("records found with {}; the store now uses {}", e.id, store.embedder_id())),
        None => Some(format!("written before SAGE recorded which embedder found its records; the store uses {}", store.embedder_id())),
    }
}

#[derive(Debug)]
pub enum CubeFileError {
    Io { path: PathBuf, action: &'static str, error: std::io::Error },
    NotACubeFile { path: PathBuf, reason: String },
    Newer { path: PathBuf, found: u32 },
    Corrupt { path: PathBuf, reason: String },
    Foreign { path: PathBuf },
}

impl fmt::Display for CubeFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `learn --cube` exists only in the research build; the product's `sage dream` rebuilds
        // either file without it being deleted first.
        let hint = if cfg!(feature = "cube") {
            "it holds derived state only: delete it to start over (`sage dream` and `learn --cube` rebuild it)"
        } else {
            "it holds derived state only: `sage dream` rebuilds it"
        };
        match self {
            CubeFileError::Io { path, action, error } => write!(f, "could not {action} {}: {error}", path.display()),
            CubeFileError::NotACubeFile { path, reason } => {
                write!(f, "{} is not a SAGE cube file ({reason}); {hint}", path.display())
            }
            CubeFileError::Newer { path, found } => write!(
                f,
                "{} was written by a newer SAGE (cube format {found}, this build reads {FORMAT_VERSION}); upgrade SAGE",
                path.display()
            ),
            CubeFileError::Corrupt { path, reason } => write!(f, "{} is damaged ({reason}); {hint}", path.display()),
            CubeFileError::Foreign { path } => write!(
                f,
                "{} belongs to another knowledge store (the store was deleted and rebuilt since); {hint}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for CubeFileError {}

fn opts() -> impl Options {
    bincode::DefaultOptions::new()
}

pub fn enc<T: Serialize>(v: &T) -> Vec<u8> {
    opts().serialize(v).expect("cube values serialize")
}

pub fn dec<T: DeserializeOwned>(path: &Path, what: &str, bytes: &[u8]) -> Result<T, CubeFileError> {
    opts()
        .with_limit(bytes.len() as u64 + 64)
        .deserialize(bytes)
        .map_err(|e| CubeFileError::Corrupt { path: path.to_path_buf(), reason: format!("section {what}: {e}") })
}

pub fn f32s_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

pub fn bytes_to_f32s(path: &Path, b: &[u8]) -> Result<Vec<f32>, CubeFileError> {
    if !b.len().is_multiple_of(4) {
        return Err(CubeFileError::Corrupt { path: path.to_path_buf(), reason: "f32 section length".into() });
    }
    Ok(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect())
}

/// Checksum of a byte slice (the store's algorithm).
pub fn checksum(b: &[u8]) -> u64 {
    let mut c = Checksum::new();
    c.update(b);
    c.finish()
}

/// The bytes of a cube file of format `version` (1 to 4).
pub fn encode_file<H: Serialize>(magic: [u8; 6], version: u32, header: &H, sections: &[(Tag, Vec<u8>)]) -> Vec<u8> {
    debug_assert!((FORMAT_V1..=FORMAT_VERSION).contains(&version));
    let hb = enc(header);
    let mut out = Vec::new();
    out.extend_from_slice(&magic);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&(hb.len() as u64).to_le_bytes());
    out.extend_from_slice(&hb);
    out.extend_from_slice(&(sections.len() as u32).to_le_bytes());
    let dir_start = out.len();
    let mut offset = (dir_start + sections.len() * 32) as u64;
    for (tag, data) in sections {
        out.extend_from_slice(tag);
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&checksum(data).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        offset += data.len() as u64;
    }
    for (_, data) in sections {
        out.extend_from_slice(data);
    }
    let sum = checksum(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// Write `bytes` to `path` atomically. Returns the size.
pub fn save_atomic(path: &Path, bytes: &[u8]) -> Result<u64, CubeFileError> {
    let io = |action: &'static str| move |error| CubeFileError::Io { path: path.to_path_buf(), action, error };
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&dir).map_err(io("create the directory of"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "cube".into());
    let (tmp, mut file) = create_unique_temp(&dir, &name)
        .map_err(|e| CubeFileError::Io { path: path.to_path_buf(), action: "create a temp file for", error: std::io::Error::other(e.to_string()) })?;
    let r = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if let Err(e) = r {
        let _ = fs::remove_file(&tmp);
        return Err(io("save")(e));
    }
    if let Err(e) = sync_dir(&dir) {
        if !dir_sync_unsupported(&e) {
            eprintln!("warning: saved {}, but could not flush its directory to disk ({e})", path.display());
        }
    }
    Ok(bytes.len() as u64)
}

/// A decoded cube file: its header and sections by tag.
pub struct CubeFile<H> {
    /// The format version (1 to 4).
    pub version: u32,
    pub header: H,
    pub sections: BTreeMap<Tag, Vec<u8>>,
    pub bytes: u64,
}

impl<H> CubeFile<H> {
    pub fn section(&self, tag: &Tag) -> Option<&[u8]> {
        self.sections.get(tag).map(Vec::as_slice)
    }
}

/// Parse a cube file's bytes, verifying every length and checksum.
pub fn decode_file<H: DeserializeOwned>(path: &Path, magic: [u8; 6], b: &[u8]) -> Result<CubeFile<H>, CubeFileError> {
    let corrupt = |r: &str| CubeFileError::Corrupt { path: path.to_path_buf(), reason: r.to_string() };
    if b.len() < 6 + 4 + 8 + 4 + 8 {
        return Err(CubeFileError::NotACubeFile { path: path.to_path_buf(), reason: "too short".into() });
    }
    if b[..6] != magic {
        return Err(CubeFileError::NotACubeFile { path: path.to_path_buf(), reason: "wrong magic bytes".into() });
    }
    let version = u32::from_le_bytes(b[6..10].try_into().unwrap());
    if version > FORMAT_VERSION {
        return Err(CubeFileError::Newer { path: path.to_path_buf(), found: version });
    }
    if version == 0 {
        return Err(corrupt("format version 0"));
    }
    let body = b.len() - 8;
    let file_sum = u64::from_le_bytes(b[body..].try_into().unwrap());
    if checksum(&b[..body]) != file_sum {
        return Err(corrupt("file checksum mismatch"));
    }
    let hlen = u64::from_le_bytes(b[10..18].try_into().unwrap());
    let hend = 18u64.checked_add(hlen).filter(|&e| e + 4 <= body as u64).ok_or_else(|| corrupt("header length"))? as usize;
    let header: H = dec(path, "header", &b[18..hend])?;
    let n = u32::from_le_bytes(b[hend..hend + 4].try_into().unwrap()) as usize;
    let dir = hend + 4;
    let dir_end = n.checked_mul(32).and_then(|x| x.checked_add(dir)).filter(|&e| e <= body).ok_or_else(|| corrupt("directory length"))?;
    let mut sections = BTreeMap::new();
    for i in 0..n {
        let e = &b[dir + i * 32..dir + (i + 1) * 32];
        let tag: Tag = e[..4].try_into().unwrap();
        let off = u64::from_le_bytes(e[4..12].try_into().unwrap());
        let len = u64::from_le_bytes(e[12..20].try_into().unwrap());
        let sum = u64::from_le_bytes(e[20..28].try_into().unwrap());
        let end = off.checked_add(len).ok_or_else(|| corrupt("section bounds"))?;
        if off < dir_end as u64 || end > body as u64 {
            return Err(corrupt("section bounds"));
        }
        let data = &b[off as usize..end as usize];
        if checksum(data) != sum {
            return Err(corrupt(&format!("section {} checksum", String::from_utf8_lossy(&tag))));
        }
        sections.insert(tag, data.to_vec());
    }
    Ok(CubeFile { version, header, sections, bytes: b.len() as u64 })
}

/// Read and verify a cube file; `Ok(None)` when it doesn't exist.
pub fn read_file<H: DeserializeOwned>(path: &Path, magic: [u8; 6]) -> Result<Option<CubeFile<H>>, CubeFileError> {
    match fs::read(path) {
        Ok(b) => decode_file(path, magic, &b).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(CubeFileError::Io { path: path.to_path_buf(), action: "read", error }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct H {
        a: u32,
        s: String,
    }

    #[test]
    fn roundtrip_and_damage() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("cube.bin");
        let h = H { a: 7, s: "x".into() };
        let bytes = encode_file(CUBE_MAGIC, FORMAT_V1, &h, &[(*b"AAAA", vec![1, 2, 3]), (*b"BBBB", f32s_to_bytes(&[1.5, -2.0]))]);
        save_atomic(&p, &bytes).unwrap();
        let f: CubeFile<H> = read_file(&p, CUBE_MAGIC).unwrap().unwrap();
        assert_eq!(f.header, h);
        assert_eq!(f.version, FORMAT_V1);
        assert_eq!(f.section(b"AAAA"), Some(&[1u8, 2, 3][..]));
        // Format 2 (A5) reads too, and reports its version.
        let p2 = dir.path().join("cube2.bin");
        save_atomic(&p2, &encode_file(CUBE_MAGIC, FORMAT_V2, &h, &[(*b"AAAA", vec![9])])).unwrap();
        assert_eq!(read_file::<H>(&p2, CUBE_MAGIC).unwrap().unwrap().version, 2);
        assert_eq!(bytes_to_f32s(&p, f.section(b"BBBB").unwrap()).unwrap(), vec![1.5, -2.0]);
        assert!(f.section(b"CCCC").is_none());
        // Missing → None; wrong magic, damage, newer version → errors.
        assert!(read_file::<H>(&dir.path().join("none.bin"), CUBE_MAGIC).unwrap().is_none());
        assert!(matches!(read_file::<H>(&p, INDEX_MAGIC), Err(CubeFileError::NotACubeFile { .. })));
        let mut bad = bytes.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 0xFF;
        fs::write(&p, &bad).unwrap();
        assert!(matches!(read_file::<H>(&p, CUBE_MAGIC), Err(CubeFileError::Corrupt { .. })));
        // Formats 3 (A6) and 4 (with `CEMB`) read too.
        let p3 = dir.path().join("cube3.bin");
        save_atomic(&p3, &encode_file(CUBE_MAGIC, 3, &h, &[(*b"AAAA", vec![9])])).unwrap();
        assert_eq!(read_file::<H>(&p3, CUBE_MAGIC).unwrap().unwrap().version, 3);
        let p4 = dir.path().join("cube4.bin");
        save_atomic(&p4, &encode_file(CUBE_MAGIC, 4, &h, &[(*b"AAAA", vec![9])])).unwrap();
        assert_eq!(read_file::<H>(&p4, CUBE_MAGIC).unwrap().unwrap().version, 4);
        let mut newer = bytes.clone();
        newer[6..10].copy_from_slice(&5u32.to_le_bytes());
        fs::write(&p, &newer).unwrap();
        let e = read_file::<H>(&p, CUBE_MAGIC).err().unwrap();
        assert!(matches!(e, CubeFileError::Newer { found: 5, .. }) && e.to_string().contains("upgrade SAGE"), "{e}");
        fs::write(&p, b"short").unwrap();
        assert!(matches!(read_file::<H>(&p, CUBE_MAGIC), Err(CubeFileError::NotACubeFile { .. })));
    }
}
