//! Exact top-k cosine search that reads a quarter of the memory: an int8 copy of the
//! embedding matrix with per-row error bounds.
//!
//! A full f32 scan reads `rows × dim × 4` bytes per query (800 MB at 500k memories of 384
//! dims): memory bandwidth, not arithmetic, is its limit. [`DenseIndex::top_k`] scans the int8
//! copy instead, then rescans in f32 only the rows that could still be among the best: with
//! `x' = scale · codes` (the row as stored in int8) and `q'` likewise for the query,
//! `|q·x − q'·x'| ≤ ‖q − q'‖ + ‖q'‖·‖x − x'‖` (Cauchy–Schwarz, `‖x‖ = 1`). Every row whose
//! upper bound reaches the k-th best lower bound is rescored exactly, so the result is the
//! one the full f32 scan gives: the same rows, the same scores (bit for bit), the same order.

use rayon::prelude::*;

use super::vecmath::dot;

/// Rows per parallel task.
const MIN_ROWS: usize = 2048;
/// Allowance for f32 rounding in the scores (on top of the quantisation bound).
const SLACK: f32 = 1e-4;

pub struct DenseIndex {
    dim: usize,
    codes: Vec<i8>,
    /// Per row: the value of one code step.
    scale: Vec<f32>,
    /// Per row: `‖x − x'‖`, the int8 copy's distance from the row.
    err: Vec<f32>,
}

/// `v` as int8 codes and the value of one step (`max |v| / 127`); also `‖v − v'‖` and `‖v'‖`.
fn quantize(v: &[f32], codes: &mut [i8]) -> (f32, f32, f32) {
    let max = v.iter().fold(0f32, |m, x| m.max(x.abs()));
    if max == 0.0 || !max.is_finite() {
        codes.fill(0);
        return (0.0, v.iter().map(|x| x * x).sum::<f32>().sqrt(), 0.0);
    }
    let scale = max / 127.0;
    let (mut e2, mut n2) = (0f64, 0f64);
    for (c, &x) in codes.iter_mut().zip(v) {
        let q = (x / scale).round().clamp(-127.0, 127.0);
        *c = q as i8;
        let back = q as f64 * scale as f64;
        e2 += (x as f64 - back).powi(2);
        n2 += back * back;
    }
    (scale, e2.sqrt() as f32, n2.sqrt() as f32)
}

fn dot_i8_portable(a: &[i8], b: &[i8]) -> i32 {
    let mut acc = [0i32; 16];
    let (ca, ra) = a.as_chunks::<16>();
    let (cb, rb) = b.as_chunks::<16>();
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..16 {
            acc[i] += x[i] as i16 as i32 * y[i] as i16 as i32;
        }
    }
    acc.iter().sum::<i32>() + ra.iter().zip(rb).map(|(&x, &y)| x as i32 * y as i32).sum::<i32>()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_i8_avx2(a: &[i8], b: &[i8]) -> i32 {
    // The same loop; with AVX2 enabled the compiler vectorises it with 256-bit multiply-adds.
    dot_i8_portable(a, b)
}

fn dot_i8(a: &[i8], b: &[i8], avx2: bool) -> i32 {
    #[cfg(target_arch = "x86_64")]
    if avx2 {
        // SAFETY: `avx2` is only true when the CPU has AVX2 (checked in `top_k`).
        return unsafe { dot_i8_avx2(a, b) };
    }
    let _ = avx2;
    dot_i8_portable(a, b)
}

impl DenseIndex {
    /// Index `matrix` (row-major, `dim` columns, rows L2-normalised).
    pub fn build(matrix: &[f32], dim: usize) -> Self {
        let rows = if dim == 0 { 0 } else { matrix.len() / dim };
        let mut codes = vec![0i8; rows * dim];
        let mut scale = vec![0f32; rows];
        let mut err = vec![0f32; rows];
        if dim > 0 {
            codes
                .par_chunks_mut(dim)
                .zip(scale.par_iter_mut().zip(err.par_iter_mut()))
                .enumerate()
                .with_min_len(MIN_ROWS)
                .for_each(|(r, (c, (s, e)))| {
                    let (sc, er, _) = quantize(&matrix[r * dim..(r + 1) * dim], c);
                    *s = sc;
                    *e = er;
                });
        }
        DenseIndex { dim, codes, scale, err }
    }

    pub fn len(&self) -> usize {
        self.scale.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scale.is_empty()
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.codes.len() + 8 * self.scale.len()
    }

    /// The `k` rows of `matrix` (the matrix this index was built from) with the largest
    /// `dot(row, q)`, best first, ties by row, with those scores: exactly what scoring every
    /// row in f32 and sorting would give. `q` must have `dim` entries.
    pub fn top_k(&self, matrix: &[f32], q: &[f32], k: usize) -> Vec<(usize, f32)> {
        let dim = self.dim;
        debug_assert_eq!(matrix.len(), self.len() * dim);
        let k = k.min(self.len());
        if k == 0 {
            return Vec::new();
        }
        let exact = |r: usize| dot(&matrix[r * dim..(r + 1) * dim], q);
        let mut qc = vec![0i8; dim];
        let (qs, q_err, q_norm) = quantize(q, &mut qc);
        #[cfg(target_arch = "x86_64")]
        let avx2 = std::arch::is_x86_feature_detected!("avx2");
        #[cfg(not(target_arch = "x86_64"))]
        let avx2 = false;
        // Bounds on every row's score from the int8 copy.
        let bounds: Vec<(f32, f32)> = self
            .codes
            .par_chunks(dim)
            .zip(self.scale.par_iter().zip(self.err.par_iter()))
            .with_min_len(MIN_ROWS)
            .map(|(c, (&s, &e))| {
                let approx = qs * s * dot_i8(c, &qc, avx2) as f32;
                let slack = q_err + q_norm * e + SLACK;
                (approx - slack, approx + slack)
            })
            .collect();
        // The k-th best lower bound: no row whose upper bound is below it can be in the top k.
        let mut lower: Vec<f32> = bounds.par_iter().with_min_len(MIN_ROWS).map(|b| b.0).collect();
        let (_, kth, _) = lower.select_nth_unstable_by(k - 1, |a, b| b.total_cmp(a));
        let floor = *kth;
        drop(lower);
        let mut cands: Vec<(usize, f32)> = bounds
            .par_iter()
            .enumerate()
            .with_min_len(MIN_ROWS)
            .filter(|(_, b)| b.1 >= floor)
            .map(|(r, _)| (r, exact(r)))
            .collect();
        cands.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        cands.truncate(k);
        cands
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::vecmath::l2_normalize;

    fn rows(n: usize, dim: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        let mut m: Vec<f32> = (0..n * dim).map(|_| next()).collect();
        // Clusters of near-duplicates, as in a store that learned similar passages.
        for r in (1..n).step_by(3) {
            for d in 0..dim {
                m[r * dim + d] = m[(r - 1) * dim + d] + 0.01 * next();
            }
        }
        for row in m.chunks_mut(dim) {
            l2_normalize(row);
        }
        m
    }

    #[test]
    fn top_k_is_the_exact_scan() {
        for (n, dim, k) in [(5000, 384, 50), (1000, 37, 10), (7, 16, 50), (300, 8, 1)] {
            let m = rows(n, dim, n as u64);
            let idx = DenseIndex::build(&m, dim);
            assert_eq!(idx.len(), n);
            for t in 0..5 {
                let q: Vec<f32> = m[t * dim..(t + 1) * dim].iter().zip(&m[(t + 9) % n * dim..]).map(|(a, b)| a + 0.3 * b).collect();
                let mut q = q;
                l2_normalize(&mut q);
                let mut all: Vec<(usize, f32)> = m.chunks(dim).map(|r| dot(r, &q)).enumerate().collect();
                all.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                all.truncate(k);
                let got = idx.top_k(&m, &q, k);
                assert_eq!(got.len(), all.len());
                for (g, e) in got.iter().zip(&all) {
                    assert_eq!((g.0, g.1.to_bits()), (e.0, e.1.to_bits()), "n={n} dim={dim} k={k}");
                }
            }
        }
    }

    #[test]
    fn int8_dot_matches_naive() {
        let a: Vec<i8> = (0..389).map(|i| ((i * 37) % 255 - 127) as i8).collect();
        let b: Vec<i8> = (0..389).map(|i| ((i * 91) % 255 - 127) as i8).collect();
        let naive: i32 = a.iter().zip(&b).map(|(&x, &y)| x as i32 * y as i32).sum();
        assert_eq!(dot_i8(&a, &b, false), naive);
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            assert_eq!(dot_i8(&a, &b, true), naive);
        }
    }
}
