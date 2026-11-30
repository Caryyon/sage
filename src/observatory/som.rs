//! `som-3d`, the Observatory's default layout: a 3D self-organising map (SOM) of the stored
//! embeddings. Nearby points tend to be similar passages; the axes are not individual meanings.
//!
//! # The map
//!
//! - **Lattice.** `side³` units, `side = round(cbrt(n / 6))` clamped to
//!   [`MIN_SIDE`]..=[`MAX_SIDE`] (about six passages per unit; 14³ at 17,600 passages), each
//!   with a unit-length prototype vector in embedding space.
//! - **Initialisation.** Deterministic, from PCA: unit `(x, y, z)` starts at the mean plus
//!   ±2 standard deviations along the top three principal components (normalised), as in the
//!   Memory Cube research (`eval/research/results/cube-S0.md`, branch `research/memory-cube`).
//! - **Training.** Batch SOM on the unit sphere: every epoch, each passage finds its best
//!   matching unit (BMU, highest cosine), the units' sums are smoothed with a Gaussian over the
//!   lattice whose width shrinks from `side / 2` to 0.7 over [`EPOCHS`] epochs, and each
//!   prototype becomes its smoothed sum, normalised. Rows are summed in store order and
//!   nothing depends on the thread count, so a fit is bit-for-bit reproducible.
//! - **Warm refits.** A refit starts from the previous map (resampled to the new lattice size)
//!   with a narrower neighbourhood ([`WARM_EPOCHS`] epochs from `side / 6`), so the global
//!   arrangement stays similar and points move only as far as they need to.
//! - **BMU search.** Exhaustive up to [`EXHAUSTIVE_UNITS`] units (16³). Larger maps search
//!   every other unit along each axis, then hill-climb over lattice neighbours from the
//!   [`COARSE_STARTS`] best of those (training's later epochs climb from the previous BMU).
//!
//! # Positions
//!
//! A passage sits in its BMU's cell, refined by a soft interpolation over the
//! [`SOFT_TOP_K`] best units of the BMU's 3×3×3 neighbourhood (weights `exp(β (s − s_bmu))`,
//! β = [`SOFT_BETA`], a Gaussian kernel on the distance between unit vectors): the weighted
//! mean of their lattice coordinates, its offset from the BMU scaled into the cell, plus a
//! tiny deterministic jitter (from a hash of the embedding). So passages lean toward the
//! neighbouring units they also resemble, never leave their BMU's cell, and don't stack on
//! lattice nodes or cell faces. Cells divide the cube evenly: position = (lattice coordinate
//! + 0.5) / side, in `[0, 1]³`.
//!
//! [`SomMap::place`] is a pure function of the map and the embedding: points shown while a
//! book is being learned are exactly where the stored book's points are, and positions are
//! bit-identical across restarts (the map is persisted in [`SOM_FILE`]). New passages are
//! placed with the frozen map; nothing else moves until a refit ([`super::layout::RefitPolicy`]).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::layout::{extend_positions, FitStamp, LayoutKind, MapLayout, PcaBasis, RefitPolicy, SyncOutcome};
use crate::knowledge::KnowledgeStore;

/// The map file, next to `knowledge.bin`.
pub const SOM_FILE: &str = "observatory.som.bin";
const MAGIC: &[u8; 8] = b"SAGESOM\x01";
/// Format version of [`SOM_FILE`]'s header.
pub const SOM_VERSION: u32 = 1;
pub const MIN_SIDE: usize = 8;
pub const MAX_SIDE: usize = 32;
/// Passages per unit the lattice is sized for.
pub const POINTS_PER_UNIT: f64 = 6.0;
/// Epochs of a fit from scratch (σ from `side / 2` to [`SIGMA_END`]).
pub const EPOCHS: usize = 12;
/// Epochs of a warm refit (σ from `side / 6` to [`SIGMA_END`]).
pub const WARM_EPOCHS: usize = 8;
pub const SIGMA_END: f32 = 0.7;
/// Sharpness of the soft interpolation, per unit of cosine similarity.
pub const SOFT_BETA: f32 = 30.0;
/// Units the soft interpolation averages over (from the BMU's 3×3×3 neighbourhood).
pub const SOFT_TOP_K: usize = 8;
/// Largest jitter, in lattice cells (±): enough to part passages that would otherwise land on
/// exactly the same spot, small enough to cost next to nothing (kNN@10 kept 0.224 without it,
/// 0.22 with it on the 20-book store; 0.205 at ±0.12).
pub const JITTER: f32 = 0.02;
/// Maps up to this many units are searched exhaustively.
pub const EXHAUSTIVE_UNITS: usize = 4096;
/// Coarse candidates a large map's search climbs from.
pub const COARSE_STARTS: usize = 4;
/// Epochs of a fit from scratch that search the whole (coarse) map before climbing from the
/// previous epoch's BMU.
const GLOBAL_EPOCHS: usize = 4;
/// Points per block in the exhaustive search (one prototype is read once per block).
const BLOCK: usize = 16;

/// The lattice side for a store of `n` passages.
pub fn side_for(n: usize) -> usize {
    ((n as f64 / POINTS_PER_UNIT).cbrt().round() as usize).clamp(MIN_SIDE, MAX_SIDE)
}

/// Everything about a map but its prototypes (the file header).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SomInfo {
    pub version: u32,
    pub embedder_id: String,
    pub dim: usize,
    pub side: usize,
    /// Rows in the store when fitted (growth is measured against this).
    pub fit_points: usize,
    /// Unix seconds.
    pub fitted_at: u64,
    /// Fitted on the first vectors of the very first book (never persisted).
    #[serde(default)]
    pub provisional: bool,
    pub epochs: usize,
    /// Started from the previous map rather than from PCA.
    #[serde(default)]
    pub warm_start: bool,
    /// Units that are no fitted row's BMU in the last epoch.
    #[serde(default)]
    pub empty_units: usize,
}

/// Knobs for measurements and tests; the defaults are what the Observatory uses.
#[derive(Clone, Copy, Debug, Default)]
pub struct SomParams {
    /// Lattice side (default [`side_for`] the rows).
    pub side: Option<usize>,
    /// Epochs (default [`EPOCHS`], or [`WARM_EPOCHS`] for a warm refit).
    pub epochs: Option<usize>,
    /// Search exhaustively whatever the size (default: up to [`EXHAUSTIVE_UNITS`]).
    pub exhaustive: bool,
    /// Ignore the previous map: fit from PCA.
    pub cold: bool,
}

/// A fitted map: `side³` unit-length prototypes of `dim` floats, unit `(x, y, z)` at index
/// `(x · side + y) · side + z`.
#[derive(Clone, Debug, PartialEq)]
pub struct SomMap {
    pub info: SomInfo,
    pub codebook: Vec<f32>,
}

#[inline]
fn coords(side: usize, u: usize) -> [usize; 3] {
    [u / (side * side), (u / side) % side, u % side]
}

#[inline]
fn unit_at(side: usize, c: [usize; 3]) -> usize {
    (c[0] * side + c[1]) * side + c[2]
}

/// Units within Chebyshev distance 1 of `u` (itself included), in index order.
fn neighbours(side: usize, u: usize, out: &mut Vec<usize>) {
    out.clear();
    let c = coords(side, u);
    let range = |a: usize| a.saturating_sub(1)..=(a + 1).min(side - 1);
    for x in range(c[0]) {
        for y in range(c[1]) {
            for z in range(c[2]) {
                out.push(unit_at(side, [x, y, z]));
            }
        }
    }
}

/// Dot product with eight independent accumulators (vectorises; the summation order is fixed,
/// so results don't depend on where it runs).
#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let (ca, ra) = a.as_chunks::<8>();
    let (cb, rb) = b.as_chunks::<8>();
    for (x, y) in ca.iter().zip(cb) {
        for (k, acc) in acc.iter_mut().enumerate() {
            *acc += x[k] * y[k];
        }
    }
    let mut s = ((acc[0] + acc[4]) + (acc[1] + acc[5])) + ((acc[2] + acc[6]) + (acc[3] + acc[7]));
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    s
}

fn normalise(v: &mut [f32]) -> f32 {
    let n = dot(v, v).sqrt();
    if n > 1e-12 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    n
}

/// `(s, u)` beats `(t, v)`: higher similarity, then lower index (a total order, so searches
/// are deterministic).
#[inline]
fn better(s: f32, u: usize, t: f32, v: usize) -> bool {
    s > t || (s == t && u < v)
}

/// Per-thread scratch for the searches: memoised similarities of the units looked at for the
/// current point.
struct Scratch {
    stamp: Vec<u32>,
    sim: Vec<f32>,
    now: u32,
    nbrs: Vec<usize>,
    cand: Vec<(f32, usize)>,
}

impl Scratch {
    fn new(units: usize) -> Self {
        Scratch { stamp: vec![0; units], sim: vec![0.0; units], now: 0, nbrs: Vec::with_capacity(27), cand: Vec::new() }
    }

    fn next_point(&mut self) {
        self.now = self.now.wrapping_add(1);
        if self.now == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.now = 1;
        }
    }

    #[inline]
    fn sim(&mut self, map: &SomMap, x: &[f32], u: usize) -> f32 {
        if self.stamp[u] != self.now {
            self.stamp[u] = self.now;
            self.sim[u] = dot(x, map.prototype(u));
        }
        self.sim[u]
    }
}

impl SomMap {
    pub fn units(&self) -> usize {
        self.info.side.pow(3)
    }

    pub fn side(&self) -> usize {
        self.info.side
    }

    pub fn dim(&self) -> usize {
        self.info.dim
    }

    #[inline]
    pub fn prototype(&self, u: usize) -> &[f32] {
        let d = self.info.dim;
        &self.codebook[u * d..(u + 1) * d]
    }

    fn exhaustive(&self) -> bool {
        self.units() <= EXHAUSTIVE_UNITS
    }

    /// The coarse units of a large map: every other unit along each axis, and the last one.
    fn coarse_units(&self) -> Vec<usize> {
        let side = self.info.side;
        let mut axis: Vec<usize> = (0..side).step_by(2).collect();
        if axis.last() != Some(&(side - 1)) {
            axis.push(side - 1);
        }
        let mut out = Vec::with_capacity(axis.len().pow(3));
        for &x in &axis {
            for &y in &axis {
                for &z in &axis {
                    out.push(unit_at(side, [x, y, z]));
                }
            }
        }
        out
    }

    /// Hill-climb over lattice neighbours from `start` to a unit none of whose neighbours is
    /// better.
    fn climb(&self, x: &[f32], start: usize, s: &mut Scratch) -> (usize, f32) {
        let side = self.info.side;
        let mut cur = (start, s.sim(self, x, start));
        let mut nbrs = std::mem::take(&mut s.nbrs);
        loop {
            neighbours(side, cur.0, &mut nbrs);
            let mut best = cur;
            for &v in &nbrs {
                let t = s.sim(self, x, v);
                if better(t, v, best.1, best.0) {
                    best = (v, t);
                }
            }
            if best.0 == cur.0 {
                s.nbrs = nbrs;
                return cur;
            }
            cur = best;
        }
    }

    /// The BMU of `x` and its similarity: exhaustive for maps up to [`EXHAUSTIVE_UNITS`],
    /// else coarse search plus hill-climbing. `coarse`: [`SomMap::coarse_units`] (large maps).
    fn locate(&self, x: &[f32], coarse: &[usize], s: &mut Scratch) -> (usize, f32) {
        if self.exhaustive() {
            let mut best = (0usize, f32::NEG_INFINITY);
            for u in 0..self.units() {
                let t = s.sim(self, x, u);
                if better(t, u, best.1, best.0) {
                    best = (u, t);
                }
            }
            return best;
        }
        let mut cand = std::mem::take(&mut s.cand);
        cand.clear();
        for &u in coarse {
            cand.push((s.sim(self, x, u), u));
        }
        let k = COARSE_STARTS.min(cand.len());
        let cmp = |a: &(f32, usize), b: &(f32, usize)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
        if k < cand.len() {
            cand.select_nth_unstable_by(k, cmp);
        }
        cand.truncate(k);
        cand.sort_by(cmp);
        let mut best = (0usize, f32::NEG_INFINITY);
        for &(_, start) in &cand {
            let r = self.climb(x, start, s);
            if better(r.1, r.0, best.1, best.0) {
                best = r;
            }
        }
        s.cand = cand;
        best
    }

    /// The position of `x` given its BMU (see the module docs).
    fn soft_position(&self, x: &[f32], bmu: (usize, f32), inv_norm: f32, s: &mut Scratch) -> [f32; 3] {
        let side = self.info.side;
        let mut nbrs = std::mem::take(&mut s.nbrs);
        neighbours(side, bmu.0, &mut nbrs);
        let mut cand = std::mem::take(&mut s.cand);
        cand.clear();
        for &v in &nbrs {
            cand.push((s.sim(self, x, v), v));
        }
        cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let (mut num, mut den) = ([0f64; 3], 0f64);
        for &(t, v) in cand.iter().take(SOFT_TOP_K) {
            let w = (SOFT_BETA * (t - bmu.1) * inv_norm).min(0.0).exp() as f64;
            let c = coords(side, v);
            for a in 0..3 {
                num[a] += w * c[a] as f64;
            }
            den += w;
        }
        s.nbrs = nbrs;
        s.cand = cand;
        let cb = coords(side, bmu.0);
        let jitter = jitter(x);
        std::array::from_fn(|a| {
            // The weighted mean lies less than one cell from the BMU (the BMU itself has the
            // largest weight); scaled into the cell, plus the jitter, it stays strictly inside.
            let offset = if den > 0.0 { (num[a] / den) as f32 - cb[a] as f32 } else { 0.0 };
            let p = cb[a] as f32 + (0.5 - JITTER) * offset.clamp(-1.0, 1.0) + jitter[a];
            ((p + 0.5) / side as f32).clamp(0.0, 1.0)
        })
    }

    /// Where `x` (an embedding of this map's dimension) goes in `[0, 1]³`.
    pub fn place(&self, x: &[f32]) -> [f32; 3] {
        let coarse = if self.exhaustive() { Vec::new() } else { self.coarse_units() };
        let mut s = Scratch::new(self.units());
        self.place_with(x, &coarse, &mut s)
    }

    fn place_with(&self, x: &[f32], coarse: &[usize], s: &mut Scratch) -> [f32; 3] {
        let n = dot(x, x).sqrt();
        if x.len() != self.info.dim || !n.is_finite() || n <= 1e-12 {
            return [0.5; 3];
        }
        s.next_point();
        let bmu = self.locate(x, coarse, s);
        self.soft_position(x, bmu, 1.0 / n, s)
    }

    /// [`SomMap::place`] for every row of `rows` (`n × dim`), in parallel (same results).
    pub fn place_all(&self, rows: &[f32]) -> Vec<[f32; 3]> {
        let d = self.info.dim;
        let coarse = if self.exhaustive() { Vec::new() } else { self.coarse_units() };
        rows.par_chunks(d)
            .with_min_len(64)
            .map_init(|| Scratch::new(self.units()), |s, x| self.place_with(x, &coarse, s))
            .collect()
    }

    /// [`SomMap::place`] for rows `idx` of `matrix` (`n × dim`), in parallel.
    pub fn place_rows(&self, matrix: &[f32], idx: &[usize]) -> Vec<[f32; 3]> {
        let d = self.info.dim;
        let coarse = if self.exhaustive() { Vec::new() } else { self.coarse_units() };
        idx.par_iter()
            .with_min_len(64)
            .map_init(|| Scratch::new(self.units()), |s, &r| self.place_with(&matrix[r * d..(r + 1) * d], &coarse, s))
            .collect()
    }

    /// The BMU of every row (as [`SomMap::place`] finds it).
    pub fn bmus(&self, rows: &[f32]) -> Vec<u32> {
        let d = self.info.dim;
        let coarse = if self.exhaustive() { Vec::new() } else { self.coarse_units() };
        rows.par_chunks(d)
            .with_min_len(64)
            .map_init(
                || Scratch::new(self.units()),
                |s, x| {
                    s.next_point();
                    self.locate(x, &coarse, s).0 as u32
                },
            )
            .collect()
    }

    /// The exhaustive BMU of every row, blocked (one prototype read per [`BLOCK`] rows).
    pub fn bmus_exhaustive(&self, rows: &[f32]) -> Vec<u32> {
        let d = self.info.dim;
        let units = self.units();
        rows.par_chunks(d * BLOCK)
            .flat_map_iter(|block| {
                let k = block.len() / d;
                let mut best = vec![(0usize, f32::NEG_INFINITY); k];
                for u in 0..units {
                    let w = self.prototype(u);
                    for (p, b) in best.iter_mut().enumerate() {
                        let t = dot(&block[p * d..(p + 1) * d], w);
                        if better(t, u, b.1, b.0) {
                            *b = (u, t);
                        }
                    }
                }
                best.into_iter().map(|b| b.0 as u32)
            })
            .collect()
    }

    /// Fit a map on `rows` (`n × dim`, row-major, L2-normalised), from `previous` when it is
    /// given and compatible (same embedder and dimension: a warm refit), else from PCA.
    /// `None` when there are no rows.
    pub fn fit(
        rows: &[f32],
        dim: usize,
        embedder_id: &str,
        previous: Option<&SomMap>,
        params: &SomParams,
        now: u64,
    ) -> Option<SomMap> {
        if dim == 0 || rows.is_empty() || !rows.len().is_multiple_of(dim) {
            return None;
        }
        let n = rows.len() / dim;
        let side = params.side.unwrap_or_else(|| side_for(n)).clamp(2, MAX_SIDE);
        let previous = previous.filter(|p| !params.cold && p.info.dim == dim && p.info.embedder_id == embedder_id);
        let (codebook, sigma0, epochs) = match previous {
            Some(p) => (resample(p, side), (side as f32 / 6.0).max(1.5), params.epochs.unwrap_or(WARM_EPOCHS)),
            None => (pca_init(rows, dim, side, embedder_id)?, side as f32 / 2.0, params.epochs.unwrap_or(EPOCHS)),
        };
        let mut map = SomMap {
            info: SomInfo {
                version: SOM_VERSION,
                embedder_id: embedder_id.to_string(),
                dim,
                side,
                fit_points: n,
                fitted_at: now,
                provisional: false,
                epochs,
                warm_start: previous.is_some(),
                empty_units: 0,
            },
            codebook,
        };
        let sigma0 = sigma0.max(SIGMA_END);
        let sigmas: Vec<f32> = (0..epochs)
            .map(|e| if epochs > 1 { sigma0 * (SIGMA_END / sigma0).powf(e as f32 / (epochs - 1) as f32) } else { SIGMA_END })
            .collect();
        let mut prev_bmus: Option<Vec<u32>> = None;
        let units = map.units();
        let coarse = if map.exhaustive() || params.exhaustive { Vec::new() } else { map.coarse_units() };
        for (e, &sigma) in sigmas.iter().enumerate() {
            let bmus: Vec<u32> = if map.exhaustive() || params.exhaustive {
                map.bmus_exhaustive(rows)
            } else {
                let from_prev = prev_bmus.as_ref().filter(|_| previous.is_some() || e >= GLOBAL_EPOCHS);
                let m = &map;
                let coarse = &coarse;
                rows.par_chunks(dim)
                    .enumerate()
                    .with_min_len(64)
                    .map_init(
                        || Scratch::new(units),
                        |s, (i, x)| {
                            s.next_point();
                            match from_prev {
                                Some(p) => m.climb(x, p[i] as usize, s).0 as u32,
                                None => m.locate(x, coarse, s).0 as u32,
                            }
                        },
                    )
                    .collect()
            };
            // Sum each unit's rows, in store order.
            let mut sums = vec![0f32; units * dim];
            let mut hits = vec![0u32; units];
            for (i, &b) in bmus.iter().enumerate() {
                let b = b as usize;
                hits[b] += 1;
                for (acc, &v) in sums[b * dim..(b + 1) * dim].iter_mut().zip(&rows[i * dim..(i + 1) * dim]) {
                    *acc += v;
                }
            }
            let smoothed = gauss_smooth(&sums, side, dim, sigma);
            for (w, sm) in map.codebook.chunks_mut(dim).zip(smoothed.chunks(dim)) {
                let norm = dot(sm, sm).sqrt();
                if norm > 1e-9 && norm.is_finite() {
                    for (a, b) in w.iter_mut().zip(sm) {
                        *a = b / norm;
                    }
                }
            }
            map.info.empty_units = hits.iter().filter(|&&h| h == 0).count();
            prev_bmus = Some(bmus);
        }
        Some(map)
    }

    // ── File ─────────────────────────────────────────────────────────────────────────────

    /// `MAGIC | u32 header_len | header JSON | 0–3 zero bytes | side³ × dim f32` (little-endian).
    pub fn encode(&self) -> Vec<u8> {
        let json = serde_json::to_vec(&self.info).expect("the header serialises");
        let mut out = Vec::with_capacity(16 + json.len() + self.codebook.len() * 4);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        for x in &self.codebook {
            out.extend_from_slice(&x.to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<SomMap, String> {
        if bytes.get(..8) != Some(MAGIC) {
            return Err("not a SAGE Observatory map".into());
        }
        let hlen = bytes.get(8..12).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize).ok_or("truncated")?;
        let json = bytes.get(12..12 + hlen).ok_or("truncated header")?;
        let info: SomInfo = serde_json::from_slice(json).map_err(|e| format!("header: {e}"))?;
        if info.version != SOM_VERSION || info.side < 2 || info.side > MAX_SIDE || info.dim == 0 {
            return Err(format!("unsupported map (version {}, side {}, dim {})", info.version, info.side, info.dim));
        }
        let start = (12 + hlen).div_ceil(4) * 4;
        let want = info.side.pow(3) * info.dim;
        let body = bytes.get(start..).ok_or("truncated")?;
        if body.len() != want * 4 {
            return Err(format!("{} prototype bytes, expected {}", body.len(), want * 4));
        }
        let codebook: Vec<f32> = body.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        if codebook.iter().any(|x| !x.is_finite()) {
            return Err("non-finite prototype".into());
        }
        Ok(SomMap { info, codebook })
    }

    fn stamp(&self) -> FitStamp<'_> {
        FitStamp {
            embedder_id: &self.info.embedder_id,
            dim: self.info.dim,
            fit_points: self.info.fit_points,
            fitted_at: self.info.fitted_at,
            provisional: self.info.provisional,
        }
    }
}

/// A deterministic offset in `[-JITTER, JITTER]³` lattice cells from the embedding's bits.
fn jitter(x: &[f32]) -> [f32; 3] {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in x {
        h ^= v.to_bits() as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // splitmix64 finaliser, then three 21-bit fractions.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    std::array::from_fn(|a| {
        let f = ((h >> (a * 21)) & 0x1f_ffff) as f32 / 0x20_0000 as f32;
        (f - 0.5) * 2.0 * JITTER
    })
}

/// Prototypes from PCA: the mean plus ±2 standard deviations along the top three principal
/// components across the lattice, normalised.
fn pca_init(rows: &[f32], dim: usize, side: usize, embedder_id: &str) -> Option<Vec<f32>> {
    let pca = PcaBasis::fit(rows, dim, embedder_id)?;
    let half = (side as f32 - 1.0) / 2.0;
    let mut out = vec![0f32; side.pow(3) * dim];
    out.par_chunks_mut(dim).enumerate().for_each(|(u, w)| {
        let c = coords(side, u);
        w.copy_from_slice(&pca.mean);
        for ((&ca, variance), component) in c.iter().zip(pca.variance).zip(&pca.components) {
            let t = if half > 0.0 { (ca as f32 - half) / half } else { 0.0 };
            let s = t * 2.0 * variance.max(0.0).sqrt();
            for (r, p) in w.iter_mut().zip(component) {
                *r += s * p;
            }
        }
        if normalise(w) <= 1e-12 {
            // A degenerate store (all rows equal to minus the mean, say): any unit vector.
            w.iter_mut().for_each(|x| *x = 0.0);
            w[0] = 1.0;
        }
    });
    Some(out)
}

/// `previous`'s prototypes on a `side³` lattice (trilinear in lattice coordinates, normalised).
fn resample(previous: &SomMap, side: usize) -> Vec<f32> {
    let (ps, d) = (previous.info.side, previous.info.dim);
    if ps == side {
        return previous.codebook.clone();
    }
    let scale = if side > 1 { (ps - 1) as f32 / (side - 1) as f32 } else { 0.0 };
    let mut out = vec![0f32; side.pow(3) * d];
    out.par_chunks_mut(d).enumerate().for_each(|(u, w)| {
        let c = coords(side, u);
        let f: [(usize, usize, f32); 3] = std::array::from_fn(|a| {
            let x = c[a] as f32 * scale;
            let lo = (x.floor() as usize).min(ps - 1);
            let hi = (lo + 1).min(ps - 1);
            (lo, hi, x - lo as f32)
        });
        for corner in 0..8 {
            let pick = |a: usize| if corner >> a & 1 == 1 { (f[a].1, f[a].2) } else { (f[a].0, 1.0 - f[a].2) };
            let (x, wx) = pick(0);
            let (y, wy) = pick(1);
            let (z, wz) = pick(2);
            let wt = wx * wy * wz;
            if wt == 0.0 {
                continue;
            }
            for (o, p) in w.iter_mut().zip(previous.prototype(unit_at(ps, [x, y, z]))) {
                *o += wt * p;
            }
        }
        normalise(w);
    });
    out
}

/// Separable Gaussian smoothing of per-unit vectors over the lattice (not periodic; the kernel
/// is cut at 4σ).
fn gauss_smooth(data: &[f32], side: usize, dim: usize, sigma: f32) -> Vec<f32> {
    let r = ((4.0 * sigma).ceil() as usize).min(side - 1);
    let g: Vec<f32> = (0..=r).map(|t| (-((t * t) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let mut cur = data.to_vec();
    for axis in 0..3 {
        let stride = side.pow(2 - axis as u32);
        // Each line along `axis` starts at a unit whose coordinate on that axis is 0.
        let starts: Vec<usize> = (0..side.pow(3)).filter(|&u| coords(side, u)[axis] == 0).collect();
        let lines: Vec<(usize, Vec<f32>)> = starts
            .par_iter()
            .map(|&s| {
                let mut line = vec![0f32; side * dim];
                for i in 0..side {
                    let out = &mut line[i * dim..(i + 1) * dim];
                    for j in i.saturating_sub(r)..=(i + r).min(side - 1) {
                        let w = g[i.abs_diff(j)];
                        let src = &cur[(s + j * stride) * dim..(s + j * stride + 1) * dim];
                        for (o, v) in out.iter_mut().zip(src) {
                            *o += w * v;
                        }
                    }
                }
                (s, line)
            })
            .collect();
        for (s, line) in lines {
            for i in 0..side {
                cur[(s + i * stride) * dim..(s + i * stride + 1) * dim].copy_from_slice(&line[i * dim..(i + 1) * dim]);
            }
        }
    }
    cur
}

// ── The layout ────────────────────────────────────────────────────────────────────────────

/// [`MapLayout`] by a 3D self-organising map (see the module docs). Persists its map in `dir`.
#[derive(Clone)]
pub struct SomLayout {
    dir: Option<PathBuf>,
    map: Option<Arc<SomMap>>,
    positions: HashMap<u64, [f32; 3]>,
    generation: u64,
    policy: RefitPolicy,
    params: SomParams,
}

impl SomLayout {
    /// A layout that keeps its map in `dir` ([`SOM_FILE`]), loading one already there. An
    /// unreadable map is ignored (the next sync fits a new one).
    pub fn open(dir: &Path, policy: RefitPolicy) -> Self {
        let map = fs::read(dir.join(SOM_FILE)).ok().and_then(|b| SomMap::decode(&b).ok()).map(Arc::new);
        SomLayout { dir: Some(dir.to_path_buf()), map, positions: HashMap::new(), generation: 1, policy, params: SomParams::default() }
    }

    /// A layout that persists nothing (tests, measurements).
    pub fn in_memory(policy: RefitPolicy) -> Self {
        SomLayout { dir: None, map: None, positions: HashMap::new(), generation: 1, policy, params: SomParams::default() }
    }

    pub fn with_params(mut self, params: SomParams) -> Self {
        self.params = params;
        self
    }

    pub fn map(&self) -> Option<&SomMap> {
        self.map.as_deref()
    }

    pub fn placed(&self) -> usize {
        self.positions.len()
    }

    fn persist(&self) {
        let (Some(dir), Some(map)) = (&self.dir, &self.map) else { return };
        if let Err(e) = super::guard::write_atomic(&dir.join(SOM_FILE), &map.encode()) {
            super::log(&format!("warning: could not save the map: {e}"));
        }
    }
}

impl MapLayout for SomLayout {
    fn name(&self) -> &'static str {
        LayoutKind::Som3d.name()
    }

    fn description(&self) -> &'static str {
        "A learned 3D map of these memories (a self-organising map trained on their embeddings): each passage \
         sits in the map cell that matches it best, so nearby points tend to be similar passages. The axes are \
         not individual meanings."
    }

    fn position(&self, chunk_id: u64) -> Option<[f32; 3]> {
        self.positions.get(&chunk_id).copied()
    }

    fn place(&self, embedding: &[f32]) -> Option<[f32; 3]> {
        let m = self.map.as_ref()?;
        (embedding.len() == m.info.dim).then(|| m.place(embedding))
    }

    fn sync_at(&mut self, store: &KnowledgeStore, now: u64) -> SyncOutcome {
        if store.is_empty() {
            let removed = self.positions.len();
            self.positions.clear();
            return if removed > 0 { SyncOutcome::Extended { added: 0, removed } } else { SyncOutcome::Unchanged };
        }
        if self.refit_due(store, now) {
            let Some(map) =
                SomMap::fit(store.embedding_matrix(), store.dim(), store.embedder_id(), self.map.as_deref(), &self.params, now)
            else {
                return SyncOutcome::Unchanged;
            };
            let placed = map.place_all(store.embedding_matrix());
            self.positions = store.chunks().iter().map(|c| c.id).zip(placed).collect();
            self.map = Some(Arc::new(map));
            self.generation += 1;
            self.persist();
            return SyncOutcome::Refitted;
        }
        let Some(map) = self.map.clone() else { return SyncOutcome::Unchanged };
        extend_positions(&mut self.positions, store, |rows| map.place_rows(store.embedding_matrix(), rows))
    }

    fn generation(&self) -> u64 {
        self.generation
    }

    fn is_fitted(&self) -> bool {
        self.map.is_some()
    }

    fn fit_provisional(&mut self, rows: &[f32], dim: usize, embedder_id: &str) {
        let now = crate::knowledge::store::now_secs();
        if let Some(mut m) = SomMap::fit(rows, dim, embedder_id, None, &self.params, now) {
            m.info.provisional = true;
            self.map = Some(Arc::new(m));
            self.generation += 1;
        }
    }

    fn refit_due(&self, store: &KnowledgeStore, now: u64) -> bool {
        self.policy.reason(self.map.as_deref().map(SomMap::stamp), store, now).is_some()
    }

    fn boxed_clone(&self) -> Box<dyn MapLayout> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Chunk, Document, Section};
    use rand::{Rng, SeedableRng};

    /// `n` unit vectors in `dim` dimensions around `clusters` random centres; row `i` belongs
    /// to cluster `i % clusters`.
    fn clustered(n: usize, dim: usize, clusters: usize, seed: u64) -> Vec<f32> {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let centres: Vec<Vec<f32>> = (0..clusters).map(|_| (0..dim).map(|_| rng.gen_range(-1.0..1.0f32)).collect()).collect();
        let mut out = Vec::with_capacity(n * dim);
        for i in 0..n {
            let mut v: Vec<f32> = centres[i % clusters].iter().map(|c| c + rng.gen_range(-0.35..0.35f32)).collect();
            normalise(&mut v);
            out.extend(v);
        }
        out
    }

    fn store_with(rows: &[f32], dim: usize, docs: usize, first: usize, s: Option<KnowledgeStore>) -> KnowledgeStore {
        let mut s = s.unwrap_or_else(|| KnowledgeStore::new("test:som", dim));
        let n = rows.len() / dim;
        let per = n.div_ceil(docs);
        for (d, part) in rows.chunks(per * dim).enumerate() {
            let doc = Document {
                source: format!("doc-{}", first + d),
                title: format!("Doc {}", first + d),
                format: "text".into(),
                sections: vec![Section { heading_path: vec![], text: "x".into() }],
                content_hash: format!("{:064}", first + d),
            };
            let chunks: Vec<Chunk> = (0..part.len() / dim)
                .map(|i| Chunk { heading_path: vec![], text: format!("c{i}"), embed_text: String::new(), ordinal: i as u32 })
                .collect();
            s.upsert_document(&doc, chunks, part.chunks(dim).map(|r| r.to_vec()).collect()).unwrap();
        }
        s
    }

    fn quick() -> RefitPolicy {
        RefitPolicy { min_interval: 0, ..RefitPolicy::default() }
    }

    /// Share of each point's `k` nearest neighbours (by `dist`) among its `k` nearest by
    /// `truth` (both: larger is closer).
    fn knn_kept(n: usize, k: usize, truth: impl Fn(usize, usize) -> f32, mapped: impl Fn(usize, usize) -> f32) -> f64 {
        let top = |i: usize, f: &dyn Fn(usize, usize) -> f32| {
            let mut v: Vec<(f32, usize)> = (0..n).filter(|&j| j != i).map(|j| (f(i, j), j)).collect();
            v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            v.truncate(k);
            v.into_iter().map(|x| x.1).collect::<Vec<_>>()
        };
        (0..n).map(|i| {
            let t = top(i, &truth);
            let m = top(i, &mapped);
            t.iter().filter(|x| m.contains(x)).count() as f64 / k as f64
        })
        .sum::<f64>()
            / n as f64
    }

    #[test]
    fn the_lattice_grows_with_the_store() {
        assert_eq!(side_for(0), MIN_SIDE);
        assert_eq!(side_for(48), MIN_SIDE);
        assert_eq!(side_for(17_623), 14, "about six passages per unit (the research's 14³ at 17k)");
        assert_eq!(side_for(85_000), 24);
        assert_eq!(side_for(10_000_000), MAX_SIDE);
        let mut n = Vec::new();
        neighbours(4, unit_at(4, [0, 0, 0]), &mut n);
        assert_eq!(n.len(), 8, "a corner has 7 neighbours and itself");
        neighbours(4, unit_at(4, [1, 2, 1]), &mut n);
        assert_eq!(n.len(), 27);
        assert_eq!(coords(5, unit_at(5, [4, 1, 3])), [4, 1, 3]);
    }

    #[test]
    fn fits_and_positions_are_deterministic_whatever_the_thread_count() {
        let dim = 24;
        let rows = clustered(1500, dim, 9, 1);
        let fit = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(|| {
                let m = SomMap::fit(&rows, dim, "e", None, &SomParams::default(), 7).unwrap();
                let p = m.place_all(&rows);
                (m, p)
            })
        };
        let (a, pa) = fit(1);
        let (b, pb) = fit(5);
        assert_eq!(a.codebook.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), b.codebook.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
        assert_eq!(a.info, b.info);
        let bits = |p: &[[f32; 3]]| p.iter().map(|q| q.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(&pa), bits(&pb));
        // `place` one at a time is `place_all`.
        for (i, row) in rows.chunks(dim).enumerate().step_by(97) {
            assert_eq!(a.place(row).map(f32::to_bits), pa[i].map(f32::to_bits));
        }
        // And prototypes are unit vectors.
        for u in 0..a.units() {
            let n = dot(a.prototype(u), a.prototype(u)).sqrt();
            assert!((n - 1.0).abs() < 1e-4, "unit {u}: |w| = {n}");
        }
    }

    #[test]
    fn positions_fill_the_cube_without_stacking() {
        let dim = 16;
        let rows = clustered(3000, dim, 20, 2);
        let s = store_with(&rows, dim, 4, 0, None);
        let mut l = SomLayout::in_memory(quick());
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        let pts: Vec<[f32; 3]> = s.chunks().iter().map(|c| l.position(c.id).unwrap()).collect();
        let side = l.map().unwrap().side() as f32;
        for a in 0..3 {
            let (lo, hi) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[a]), hi.max(p[a])));
            assert!(pts.iter().all(|p| (0.0..=1.0).contains(&p[a]) && p[a].is_finite()), "inside the cube");
            assert!(lo < 1.5 / side && hi > 1.0 - 1.5 / side, "axis {a} spans the cube: {lo}..{hi}");
        }
        // Points of one unit spread inside its cell: no two passages share a position, and
        // few sit on a lattice node.
        let mut uniq: Vec<[u32; 3]> = pts.iter().map(|p| p.map(f32::to_bits)).collect();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), pts.len(), "every passage has a place of its own");
        let on_node = pts
            .iter()
            .filter(|p| p.iter().all(|&x| ((x * side - 0.5) - (x * side - 0.5).round()).abs() < 1e-3))
            .count();
        assert!(on_node * 100 < pts.len(), "{on_node} of {} on lattice nodes", pts.len());
    }

    #[test]
    fn neighbours_on_the_map_are_neighbours_in_meaning() {
        let dim = 32;
        let n = 1200;
        let rows = clustered(n, dim, 12, 3);
        let map = SomMap::fit(&rows, dim, "e", None, &SomParams::default(), 1).unwrap();
        let pos = map.place_all(&rows);
        let row = |i: usize| &rows[i * dim..(i + 1) * dim];
        let d2 = |a: [f32; 3], b: [f32; 3]| -(0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
        let som = knn_kept(n, 10, |i, j| dot(row(i), row(j)), |i, j| d2(pos[i], pos[j]));
        let pca = PcaBasis::fit(&rows, dim, "e").unwrap();
        let ppos: Vec<[f32; 3]> = (0..n).map(|i| pca.place(row(i))).collect();
        let pca_kept = knn_kept(n, 10, |i, j| dot(row(i), row(j)), |i, j| d2(ppos[i], ppos[j]));
        assert!(som > pca_kept, "the map keeps more neighbours than the projection: {som:.3} vs {pca_kept:.3}");
        // Same cluster ⇒ same region.
        let mut same = 0usize;
        for i in 0..n {
            let mut v: Vec<(f32, usize)> = (0..n).filter(|&j| j != i).map(|j| (d2(pos[i], pos[j]), j)).collect();
            v.sort_by(|a, b| b.0.total_cmp(&a.0));
            same += v.iter().take(10).filter(|(_, j)| j % 12 == i % 12).count();
        }
        assert!(same as f64 / (n * 10) as f64 > 0.9, "same-cluster share of map neighbours {}", same as f64 / (n * 10) as f64);
    }

    #[test]
    fn existing_points_stay_put_and_refits_are_rate_limited() {
        let dim = 16;
        let mut s = store_with(&clustered(2000, dim, 10, 4), dim, 4, 0, None);
        let mut l = SomLayout::in_memory(RefitPolicy::default());
        let t0 = 2_000_000;
        assert!(l.refit_due(&s, t0));
        assert_eq!(l.sync_at(&s, t0), SyncOutcome::Refitted);
        let g = l.generation();
        let before: Vec<(u64, [f32; 3])> = s.chunks().iter().map(|c| (c.id, l.position(c.id).unwrap())).collect();
        let check = |l: &SomLayout| {
            for (id, p) in &before {
                assert_eq!(l.position(*id).unwrap().map(f32::to_bits), p.map(f32::to_bits), "chunk {id} moved");
            }
        };
        // +40%: placed with the frozen map.
        s = store_with(&clustered(800, dim, 10, 5), dim, 1, 100, Some(s));
        assert_eq!(l.sync_at(&s, t0 + 10), SyncOutcome::Extended { added: 800, removed: 0 });
        check(&l);
        let last = s.chunks().last().unwrap();
        assert_eq!(l.position(last.id), l.place(s.embedding_row(s.row_of(last.id).unwrap())), "stored = placed live");
        // +95% within the hour: still frozen.
        s = store_with(&clustered(1100, dim, 10, 6), dim, 2, 200, Some(s));
        assert!(!l.refit_due(&s, t0 + 3599));
        assert!(matches!(l.sync_at(&s, t0 + 3599), SyncOutcome::Extended { added: 1100, .. }));
        check(&l);
        assert_eq!(l.generation(), g);
        // More than twice the fit: due at once, hour or not.
        let doubled = store_with(&clustered(200, dim, 10, 7), dim, 1, 300, Some(s.clone()));
        assert!(doubled.len() > 2 * 2000 && l.refit_due(&doubled, t0 + 11));
        // An hour later: a warm refit, a new generation.
        assert!(l.refit_due(&s, t0 + 3600));
        let mut next = l.boxed_clone();
        assert_eq!(next.sync_at(&s, t0 + 3600), SyncOutcome::Refitted);
        assert_eq!(next.generation(), g + 1);
        assert_eq!(l.generation(), g, "the copy refitted, not the original");
        let warm = SomMap::fit(s.embedding_matrix(), dim, "test:som", l.map(), &SomParams::default(), 0).unwrap();
        assert!(warm.info.warm_start && warm.info.epochs == WARM_EPOCHS);
        // Forgetting drops positions without moving the rest.
        s.remove_source("doc-100");
        assert!(matches!(l.sync_at(&s, t0 + 20), SyncOutcome::Extended { added: 0, removed: 800 }));
        check(&l);
    }

    #[test]
    fn a_warm_refit_keeps_the_arrangement() {
        let dim = 24;
        let rows = clustered(4000, dim, 16, 8);
        let first = SomMap::fit(&rows[..2000 * dim], dim, "e", None, &SomParams::default(), 1).unwrap();
        let old = first.place_all(&rows[..2000 * dim]);
        let warm = SomMap::fit(&rows, dim, "e", Some(&first), &SomParams::default(), 2).unwrap();
        let cold = SomMap::fit(&rows, dim, "e", Some(&first), &SomParams { cold: true, ..Default::default() }, 2).unwrap();
        let moved = |m: &SomMap| {
            let p = m.place_all(&rows[..2000 * dim]);
            p.iter().zip(&old).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()).sum::<f32>() / old.len() as f32
        };
        let (w, c) = (moved(&warm), moved(&cold));
        assert!(w < 0.2 && w < c, "points move less in a warm refit: {w:.3} vs {c:.3} from scratch");
    }

    #[test]
    fn large_maps_search_coarsely_and_find_the_best_unit_almost_always() {
        let dim = 16;
        let rows = clustered(6000, dim, 30, 9);
        let params = SomParams { side: Some(18), ..Default::default() };
        let map = SomMap::fit(&rows, dim, "e", None, &params, 1).unwrap();
        assert!(map.units() > EXHAUSTIVE_UNITS);
        let fast = map.bmus(&rows);
        let exact = map.bmus_exhaustive(&rows);
        let agree = fast.iter().zip(&exact).filter(|(a, b)| a == b).count() as f64 / fast.len() as f64;
        assert!(agree > 0.95, "coarse search finds the exhaustive BMU for {:.1}% of rows", agree * 100.0);
        let pos = map.place_all(&rows);
        assert!(pos.iter().all(|p| p.iter().all(|x| (0.0..=1.0).contains(x))));
    }

    #[test]
    fn the_map_is_persisted_and_restarts_place_points_identically() {
        let dir = tempfile::tempdir().unwrap();
        let dim = 12;
        let s = store_with(&clustered(900, dim, 6, 10), dim, 3, 0, None);
        let mut l = SomLayout::open(dir.path(), RefitPolicy::default());
        assert!(!l.is_fitted());
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        let first: Vec<[u32; 3]> = s.chunks().iter().map(|c| l.position(c.id).unwrap().map(f32::to_bits)).collect();
        let bytes = fs::read(dir.path().join(SOM_FILE)).unwrap();
        assert_eq!(&SomMap::decode(&bytes).unwrap(), l.map().unwrap());
        let mut again = SomLayout::open(dir.path(), RefitPolicy::default());
        assert!(again.is_fitted());
        assert_eq!(again.sync(&s), SyncOutcome::Extended { added: 900, removed: 0 }, "no refit on restart");
        let second: Vec<[u32; 3]> = s.chunks().iter().map(|c| again.position(c.id).unwrap().map(f32::to_bits)).collect();
        assert_eq!(first, second, "bit-identical across restarts");
        // Another embedder: refit at once, rate limit or not.
        let other = store_with(&clustered(900, dim, 6, 10), dim, 3, 0, Some(KnowledgeStore::new("test:other", dim)));
        assert!(again.refit_due(&other, again.map().unwrap().info.fitted_at));
        // A damaged file is ignored (the next sync fits anew).
        fs::write(dir.path().join(SOM_FILE), &bytes[..bytes.len() - 3]).unwrap();
        assert!(!SomLayout::open(dir.path(), RefitPolicy::default()).is_fitted());
        assert!(SomMap::decode(b"SAGESOM\x01\xff\xff\xff\xff").is_err());
        assert!(SomMap::decode(b"nope").is_err());
    }

    #[test]
    fn a_provisional_map_places_the_first_book_then_gives_way() {
        let dim = 384;
        let rows = clustered(300, dim, 3, 11);
        let s = store_with(&rows, dim, 1, 0, None);
        let mut l = SomLayout::in_memory(RefitPolicy::default());
        assert_eq!(l.place(&rows[..dim]), None, "nothing to place with yet");
        l.fit_provisional(&rows[..48 * dim], dim, "test:som");
        let g = l.generation();
        let p = l.place(&rows[..dim]).unwrap();
        assert!(p.iter().all(|x| (0.0..=1.0).contains(x)));
        assert!(l.map().unwrap().info.provisional);
        assert!(l.refit_due(&s, l.map().unwrap().info.fitted_at), "no rate limit after a provisional fit");
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        assert!(!l.map().unwrap().info.provisional && l.generation() == g + 1);
        assert!(l.map().unwrap().info.warm_start, "grown from the provisional map");
        // A wrong-sized embedding isn't placed; a zero vector goes to the centre.
        assert_eq!(l.place(&rows[..10]), None);
        assert_eq!(l.map().unwrap().place(&vec![0.0; dim]), [0.5; 3]);
    }

    #[test]
    fn jitter_is_tiny_and_deterministic() {
        let a = jitter(&[0.1, 0.2, 0.3]);
        assert_eq!(a, jitter(&[0.1, 0.2, 0.3]));
        assert_ne!(a, jitter(&[0.1, 0.2, 0.30001]));
        for x in 0..200 {
            let j = jitter(&[x as f32, 1.0]);
            assert!(j.iter().all(|v| v.abs() <= JITTER), "{j:?}");
        }
    }
}
