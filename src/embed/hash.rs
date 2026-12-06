//! `hash:v1`: a deterministic, dependency-free, **lexical-only** embedder.
//!
//! It knows nothing about meaning: two texts are close only when they share words (or
//! adjacent word pairs). Use it for tests and when a user explicitly opts into a store
//! with no model at all. It is never chosen automatically.
//!
//! The algorithm is frozen: vectors are persisted in stores tagged `hash:v1`, so any change
//! to it needs a new id (`hash:v2`).
//!
//! 1. Tokens: maximal runs of Unicode alphanumeric characters (`char::is_alphanumeric`),
//!    lowercased with `char::to_lowercase`. Everything else separates tokens.
//! 2. Features: every token (weight 1.0) and every pair of adjacent tokens, hashed as the
//!    bytes `"{left} {right}"` (weight 0.5). A text with no tokens gets the single feature
//!    `""` so that it still maps to a unit vector.
//! 3. Each feature's 64-bit FNV-1a hash `h` (UTF-8 bytes) is folded to `f = h ^ (h >> 32)`;
//!    bucket = `f % 1024`, sign = `-1` if bit 63 of `h` is set, else `+1`. The weighted,
//!    signed counts are summed per bucket.
//! 4. The 1024-dim result is L2-normalized.

use super::{EmbedError, Embedder, HASH_V1};

/// Output dimensionality of `hash:v1`.
pub const HASH_DIM: usize = 1024;

/// `hash:v1` has no token window; this is only a budget cap for chunkers so they don't
/// produce unbounded chunks.
pub const HASH_MAX_TOKENS: usize = 8192;

const UNIGRAM_WEIGHT: f32 = 1.0;
const BIGRAM_WEIGHT: f32 = 0.5;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 64-bit FNV-1a over `bytes`.
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Lowercase alphanumeric tokens of `text` (see module docs).
pub(crate) fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            current.extend(c.to_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn add_feature(v: &mut [f32], feature: &[u8], weight: f32) {
    let h = fnv1a64(feature);
    let folded = h ^ (h >> 32);
    let bucket = (folded % HASH_DIM as u64) as usize;
    let sign = if h >> 63 == 1 { -1.0 } else { 1.0 };
    v[bucket] += sign * weight;
}

fn normalize_in_place(v: &mut [f32]) -> bool {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        v.iter_mut().for_each(|x| *x /= norm);
        true
    } else {
        false
    }
}

fn empty_text_vector() -> Vec<f32> {
    let mut v = vec![0.0; HASH_DIM];
    add_feature(&mut v, b"", UNIGRAM_WEIGHT);
    normalize_in_place(&mut v);
    v
}

/// Embed one text with `hash:v1`.
pub fn hash_embed(text: &str) -> Vec<f32> {
    let tokens = tokenize(text);
    if tokens.is_empty() {
        return empty_text_vector();
    }
    let mut v = vec![0.0f32; HASH_DIM];
    for t in &tokens {
        add_feature(&mut v, t.as_bytes(), UNIGRAM_WEIGHT);
    }
    let mut pair = Vec::new();
    for w in tokens.windows(2) {
        pair.clear();
        pair.extend_from_slice(w[0].as_bytes());
        pair.push(b' ');
        pair.extend_from_slice(w[1].as_bytes());
        add_feature(&mut v, &pair, BIGRAM_WEIGHT);
    }
    if normalize_in_place(&mut v) {
        v
    } else {
        // Every feature cancelled out (opposite signs in the same buckets). Vanishingly rare;
        // keep the unit-vector contract rather than return zeros.
        empty_text_vector()
    }
}

/// The `hash:v1` embedder. Lexical-only; see the module docs.
#[derive(Clone, Copy, Debug, Default)]
pub struct HashEmbedder;

impl HashEmbedder {
    pub fn new() -> Self {
        HashEmbedder
    }
}

impl Embedder for HashEmbedder {
    fn id(&self) -> &str {
        HASH_V1
    }

    fn dim(&self) -> usize {
        HASH_DIM
    }

    fn max_tokens(&self) -> usize {
        HASH_MAX_TOKENS
    }

    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| hash_embed(t)).collect())
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(hash_embed(text))
    }
}

/// Tests only: a second deterministic embedder of `hash:v1`'s dimension ([`super::HASH_PERMUTED`]),
/// so that a test can move a store between two embedders of the same dimension, as a v0.6 store
/// moves from `fastembed:all-minilm-l6-v2` to `fastembed:bge-small-en-v1.5` (both 384-dim), without
/// a model. Its vector of a text is `hash:v1`'s with the buckets permuted (bucket `i` goes to
/// `(389 i + 17) mod 1024`) and the odd buckets' signs flipped: an orthogonal map, so two texts
/// are as close as under `hash:v1` (what is found is the same), but a vector of one embedder
/// compared with a vector of the other means nothing.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PermutedHashEmbedder;

#[cfg(test)]
impl PermutedHashEmbedder {
    pub fn vector(text: &str) -> Vec<f32> {
        let v = hash_embed(text);
        let mut out = vec![0.0f32; HASH_DIM];
        for (i, x) in v.into_iter().enumerate() {
            out[(389 * i + 17) % HASH_DIM] = if i % 2 == 1 { -x } else { x };
        }
        out
    }
}

#[cfg(test)]
impl Embedder for PermutedHashEmbedder {
    fn id(&self) -> &str {
        super::HASH_PERMUTED
    }

    fn dim(&self) -> usize {
        HASH_DIM
    }

    fn max_tokens(&self) -> usize {
        HASH_MAX_TOKENS
    }

    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|t| Self::vector(t)).collect())
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(Self::vector(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cos(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    fn norm(v: &[f32]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>().sqrt()
    }

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        // Published FNV-1a 64-bit test vectors.
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn tokenizer_lowercases_and_splits_on_non_alphanumerics() {
        assert_eq!(
            tokenize("Port 9443, v0.7-beta; Ünïcode CAFÉ!"),
            vec!["port", "9443", "v0", "7", "beta", "ünïcode", "café"]
        );
        assert!(tokenize("  ... --- !!! ").is_empty());
    }

    fn nonzero(v: &[f32]) -> Vec<(usize, f32)> {
        v.iter()
            .enumerate()
            .filter(|(_, x)| **x != 0.0)
            .map(|(i, x)| (i, *x))
            .collect()
    }

    fn assert_sparse_eq(got: &[f32], want: &[(usize, f32)]) {
        let got = nonzero(got);
        assert_eq!(got.len(), want.len(), "{got:?}");
        for ((gi, gx), (wi, wx)) in got.iter().zip(want) {
            assert_eq!(gi, wi, "{got:?}");
            assert!((gx - wx).abs() < 1e-6, "bucket {gi}: {gx} vs {wx}");
        }
    }

    #[test]
    fn hash_v1_is_frozen() {
        // Stores persist these vectors, so the algorithm must never change under this id.
        // Expected values were computed by an independent Python implementation of the
        // module-doc algorithm.
        assert_sparse_eq(
            &hash_embed("Hello, World!"),
            &[(333, -2.0 / 3.0), (429, 2.0 / 3.0), (768, 1.0 / 3.0)],
        );
        let a = 0.371_390_7; // 1 / sqrt(7.25)
        let b = 0.185_695_3;
        assert_sparse_eq(
            &hash_embed("The admin console uses port 9443"),
            &[
                (46, -b),
                (94, b),
                (101, a),
                (171, -a),
                (308, -a),
                (329, a),
                (614, -b),
                (698, -b),
                (801, b),
                (833, a),
                (937, -a),
            ],
        );
    }

    #[test]
    fn deterministic_across_calls_and_instances() {
        let text = "Project Kestrel moved its staging server to Oslo; port 9443.";
        let a = HashEmbedder::new().embed_query(text).unwrap();
        let b = HashEmbedder.embed_documents(&[text]).unwrap().remove(0);
        assert_eq!(a, b);
        assert_eq!(a, hash_embed(text));
        // Case and punctuation don't matter; word order does (bigrams).
        assert_eq!(
            a,
            hash_embed("project KESTREL moved its staging server to oslo port 9443")
        );
        assert_ne!(hash_embed("dog bites man"), hash_embed("man bites dog"));
    }

    #[test]
    fn outputs_are_unit_length_with_right_dim() {
        let e = HashEmbedder::new();
        assert_eq!(e.dim(), HASH_DIM);
        assert_eq!(e.id(), "hash:v1");
        let texts = ["a", "hello world", "", "!!!", &"long text ".repeat(5000)];
        for v in e.embed_documents(&texts).unwrap() {
            assert_eq!(v.len(), 1024);
            assert!((norm(&v) - 1.0).abs() < 1e-5, "norm {}", norm(&v));
        }
        // Texts without tokens all map to the same unit vector.
        assert_eq!(hash_embed(""), hash_embed("?!"));
    }

    #[test]
    fn related_texts_are_closer_than_unrelated() {
        let q = hash_embed("which port does the admin console use");
        let related = hash_embed("The admin console listens on port 9443.");
        let unrelated = hash_embed("Bake the bread for forty minutes at high heat.");
        let c_rel = cos(&q, &related);
        let c_unrel = cos(&q, &unrelated);
        assert!(c_rel > 0.3, "related cosine {c_rel}");
        assert!(
            c_rel > c_unrel + 0.2,
            "related {c_rel} vs unrelated {c_unrel}"
        );

        let doc = hash_embed("the quick brown fox jumps over the lazy dog");
        let near = hash_embed("a quick brown fox jumped over a lazy dog");
        let far = hash_embed("quarterly revenue grew in the european market");
        assert!(cos(&doc, &near) > cos(&doc, &far));
    }

    #[test]
    fn the_permuted_test_embedder_keeps_cosines_but_not_vectors() {
        let texts = ["The admin console listens on port 9443.", "which port does the admin console use", "Bake the bread."];
        let a: Vec<Vec<f32>> = texts.iter().map(|t| hash_embed(t)).collect();
        let b = PermutedHashEmbedder.embed_documents(&texts).unwrap();
        assert_eq!((PermutedHashEmbedder.id(), PermutedHashEmbedder.dim()), ("test:hash-permuted", HASH_DIM));
        for i in 0..texts.len() {
            assert!((norm(&b[i]) - 1.0).abs() < 1e-5);
            assert_ne!(a[i], b[i]);
            for j in 0..texts.len() {
                assert!((cos(&a[i], &a[j]) - cos(&b[i], &b[j])).abs() < 1e-5, "{i} {j}");
            }
        }
        // Across the two embedders, a text isn't even close to itself.
        assert!(cos(&a[0], &b[0]).abs() < 0.5, "{}", cos(&a[0], &b[0]));
    }

    #[test]
    fn empty_batch_is_empty() {
        assert!(HashEmbedder.embed_documents(&[]).unwrap().is_empty());
    }
}
