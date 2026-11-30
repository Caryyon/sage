//! Where each memory sits in the Observatory's unit cube.
//!
//! [`MapLayout`] is the seam. Two layouts implement it ([`LayoutKind`], `--layout`):
//!
//! - `som-3d` (the default, [`super::som::SomLayout`]): a learned 3D self-organising map of
//!   the stored embeddings; nearby points tend to be similar passages.
//! - `pca-3d` ([`PcaLayout`]): a 3D projection of meaning (the top three principal components).
//!
//! Both keep their fit next to the store and follow the same [`RefitPolicy`]: existing points
//! never move until a refit, which happens only when the store's embedder changes or the
//! store has grown by more than half since the last fit, and then at most once an hour
//! (unless it has more than doubled: [`REFIT_OUTGROWN`]).
//!
//! # PCA projection
//!
//! - **Fit**: the top three principal components of the store's (L2-normalised) embedding
//!   matrix, by power iteration with deflation on the covariance matrix. At most
//!   [`MAX_FIT_ROWS`] rows take part (an even stride through the store). Rows are summed in
//!   fixed blocks and the blocks added in order, so a fit is bit-for-bit deterministic for the
//!   same store. Each component's sign is fixed (its largest coordinate is positive).
//! - **Fill the cube**: each axis is rank-normalised into `[0, 1]` through a quantile table of
//!   the fitted store's projections (piecewise linear between [`QUANTILES`] breakpoints), so
//!   points spread over the whole cube instead of a thin ellipsoid in its middle.
//! - A store with fewer rows than dimensions is fitted through its Gram matrix (`X Xᵀ`)
//!   instead of the covariance matrix: same components, far less work.
//! - **Stability**: the basis (mean, components, quantile tables) is fitted once and persisted
//!   next to the store ([`LAYOUT_FILE`]). New memories are projected with it, so existing
//!   points never move. It is refitted only as [`RefitPolicy`] says (a new embedder at once;
//!   growth by more than half, at most once an hour unless the store more than doubled);
//!   every position then changes, and
//!   [`MapLayout::generation`] goes up.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::knowledge::KnowledgeStore;

/// The basis file, next to `knowledge.bin`.
pub const LAYOUT_FILE: &str = "observatory.layout.json";
/// Rows that take part in a fit, at most.
pub const MAX_FIT_ROWS: usize = 50_000;
/// Breakpoints in each axis' quantile table, at most.
pub const QUANTILES: usize = 1025;
/// Refit when the store holds more than this many times the rows it was fitted on.
pub const REFIT_GROWTH: f64 = 1.5;
/// ... but not sooner than this after the last fit ...
pub const REFIT_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3600);
/// ... unless the store holds more than this many times the rows of the last fit: then at
/// once. A fit on less than half of the memories places most of them with what it learned
/// from others (a new store's first fit is on its first book: on the 20-book corpus, a som-3d
/// map of the first book kept kNN@10 0.023 for all 20 books, no better than pca-3d, until the
/// hour was up). Doubling bounds these refits to log2 of the store's growth.
pub const REFIT_OUTGROWN: f64 = 2.0;
/// Format version of [`LAYOUT_FILE`].
const BASIS_VERSION: u32 = 1;
/// Rows summed per block (fixed, so fits are deterministic whatever the thread count).
const BLOCK_ROWS: usize = 1024;

/// Where memories sit in the unit cube.
pub trait MapLayout: Send + Sync {
    /// Short name, shown on the page and in the snapshot ("som-3d", "pca-3d").
    fn name(&self) -> &'static str;
    /// One honest sentence: what a position means.
    fn description(&self) -> &'static str;
    /// The position of chunk `chunk_id` in `[0, 1]³` (`None`: not placed, e.g. not in the
    /// store the layout was last synced with).
    fn position(&self, chunk_id: u64) -> Option<[f32; 3]>;
    /// Where a memory with this (L2-normalised) embedding goes, for memories that are being
    /// learned and aren't in the store yet. `None` until the layout has a fit. Stored memories
    /// are placed by the same function, so a point doesn't move once its book is stored.
    fn place(&self, embedding: &[f32]) -> Option<[f32; 3]>;
    /// Catch up with `store` at time `now` (Unix seconds): place new chunks, drop removed
    /// ones, or refit (as the layout's [`RefitPolicy`] says).
    fn sync_at(&mut self, store: &KnowledgeStore, now: u64) -> SyncOutcome;
    /// [`MapLayout::sync_at`] now.
    fn sync(&mut self, store: &KnowledgeStore) -> SyncOutcome {
        self.sync_at(store, crate::knowledge::store::now_secs())
    }
    /// Goes up whenever every position changed at once (a refit). Positions within one
    /// generation never move.
    fn generation(&self) -> u64;
    /// Whether the layout has a fit, i.e. [`MapLayout::place`] places anything.
    fn is_fitted(&self) -> bool;
    /// Fit a provisional layout on the first vectors of the very first book (`rows`: `n ×
    /// dim`, row-major, L2-normalised), so its first memories can be shown before anything
    /// is stored. It is never persisted and doesn't count toward the refit rate limit: the
    /// next sync refits on the real store.
    fn fit_provisional(&mut self, rows: &[f32], dim: usize, embedder_id: &str);
    /// Whether the next sync with `store` would refit. Refits are slow (a SOM takes seconds to
    /// minutes): callers sync a [`MapLayout::boxed_clone`] off the lock and swap it in.
    fn refit_due(&self, store: &KnowledgeStore, now: u64) -> bool;
    /// A copy (cheap: fitted maps are shared).
    fn boxed_clone(&self) -> Box<dyn MapLayout>;
}

/// The layouts `sage observe --layout` offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutKind {
    /// A learned 3D self-organising map ([`super::som::SomLayout`]).
    #[default]
    Som3d,
    /// A 3D projection: the top three principal components ([`PcaLayout`]).
    Pca3d,
}

impl LayoutKind {
    pub const ALL: [LayoutKind; 2] = [LayoutKind::Som3d, LayoutKind::Pca3d];

    pub fn name(self) -> &'static str {
        match self {
            LayoutKind::Som3d => "som-3d",
            LayoutKind::Pca3d => "pca-3d",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL.into_iter().find(|k| k.name() == s.trim()).ok_or_else(|| {
            format!("--layout {s}: use one of {}", Self::ALL.map(LayoutKind::name).join(", "))
        })
    }

    /// The layout, with the fit it persisted in `dir` (if any).
    pub fn open(self, dir: &Path, policy: RefitPolicy) -> Box<dyn MapLayout> {
        match self {
            LayoutKind::Som3d => Box::new(super::som::SomLayout::open(dir, policy)),
            LayoutKind::Pca3d => Box::new(PcaLayout::open(dir).with_policy(policy)),
        }
    }
}

/// When a layout refits. A refit moves every point, so it is rare: a missing, provisional or
/// incompatible fit (another embedder, after `sage reindex`) is refitted at once; growth only
/// when the store holds more than [`RefitPolicy::growth`] times the rows of the last fit, and
/// never sooner than [`RefitPolicy::min_interval`] after it, unless it holds more than
/// [`RefitPolicy::outgrown`] times those rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefitPolicy {
    pub growth: f64,
    /// Seconds.
    pub min_interval: u64,
    /// Growth past which `min_interval` doesn't apply.
    pub outgrown: f64,
}

impl Default for RefitPolicy {
    fn default() -> Self {
        RefitPolicy { growth: REFIT_GROWTH, min_interval: REFIT_MIN_INTERVAL.as_secs(), outgrown: REFIT_OUTGROWN }
    }
}

/// What a policy needs to know about a fit.
#[derive(Clone, Copy, Debug)]
pub struct FitStamp<'a> {
    pub embedder_id: &'a str,
    pub dim: usize,
    pub fit_points: usize,
    pub fitted_at: u64,
    pub provisional: bool,
}

/// Why a layout refits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefitReason {
    /// No fit yet (or an unreadable one).
    NoFit,
    /// The store's embedder or dimension isn't the fit's.
    Embedder,
    /// The fit was the provisional one of the first book.
    Provisional,
    /// The store grew past [`RefitPolicy::growth`] and the last fit is old enough, or it grew
    /// past [`RefitPolicy::outgrown`].
    Growth,
}

impl RefitPolicy {
    /// Why `store` needs a new fit at `now`, if it does. An empty store never does.
    pub fn reason(&self, fit: Option<FitStamp<'_>>, store: &KnowledgeStore, now: u64) -> Option<RefitReason> {
        if store.is_empty() {
            return None;
        }
        let Some(f) = fit else { return Some(RefitReason::NoFit) };
        if f.embedder_id != store.embedder_id() || f.dim != store.dim() {
            return Some(RefitReason::Embedder);
        }
        if f.provisional {
            return Some(RefitReason::Provisional);
        }
        let n = store.len() as f64;
        let grown = n > (f.fit_points as f64) * self.growth;
        let outgrown = n > (f.fit_points as f64) * self.outgrown;
        (grown && (outgrown || now >= f.fitted_at.saturating_add(self.min_interval))).then_some(RefitReason::Growth)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Nothing changed.
    Unchanged,
    /// Chunks were placed with the current basis or dropped; nothing else moved.
    Extended { added: usize, removed: usize },
    /// A new basis: every position changed.
    Refitted,
}

/// A fitted 3D projection: mean, three principal components, per-axis quantile tables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PcaBasis {
    pub version: u32,
    pub embedder_id: String,
    pub dim: usize,
    pub mean: Vec<f32>,
    /// Unit vectors, orthogonal, by decreasing variance.
    pub components: [Vec<f32>; 3],
    /// Share of the total variance each component explains.
    pub explained: [f32; 3],
    /// The variance along each component (its eigenvalue).
    #[serde(default)]
    pub variance: [f32; 3],
    /// Ascending raw projections: breakpoint `i` maps to `i / (len - 1)`.
    pub quantiles: [Vec<f32>; 3],
    /// Rows in the store when fitted (growth is measured against this).
    pub fit_points: usize,
    /// Unix seconds.
    pub fitted_at: u64,
    /// Fitted on the first vectors of the very first book (never persisted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provisional: bool,
}

impl PcaBasis {
    /// Fit on `rows` (`n × dim`, row-major). `None` when there are no rows.
    pub fn fit(rows: &[f32], dim: usize, embedder_id: &str) -> Option<Self> {
        if dim == 0 || rows.len() < dim || !rows.len().is_multiple_of(dim) {
            return None;
        }
        let n = rows.len() / dim;
        let stride = n.div_ceil(MAX_FIT_ROWS).max(1);
        let sample: Vec<usize> = (0..n).step_by(stride).collect();

        // Mean, then covariance, both summed in fixed blocks added in order.
        let blocks: Vec<&[usize]> = sample.chunks(BLOCK_ROWS).collect();
        let partial_means: Vec<Vec<f64>> = blocks
            .par_iter()
            .map(|b| {
                let mut s = vec![0f64; dim];
                for &r in b.iter() {
                    for (acc, &x) in s.iter_mut().zip(&rows[r * dim..(r + 1) * dim]) {
                        *acc += x as f64;
                    }
                }
                s
            })
            .collect();
        let mut mean = vec![0f64; dim];
        for p in &partial_means {
            for (m, x) in mean.iter_mut().zip(p) {
                *m += x;
            }
        }
        let m_count = sample.len() as f64;
        mean.iter_mut().for_each(|m| *m /= m_count);

        let (comps, eig, total_var) = if sample.len() < dim {
            dual_components(rows, dim, &sample, &mean)
        } else {
            primal_components(rows, dim, &blocks, &mean)
        };

        let components: [Vec<f32>; 3] =
            std::array::from_fn(|k| comps[k].iter().map(|&x| x as f32).collect::<Vec<f32>>());
        let explained = std::array::from_fn(|k| if total_var > 0.0 { (eig[k] / total_var) as f32 } else { 0.0 });
        let mean: Vec<f32> = mean.iter().map(|&m| m as f32).collect();
        let mut basis = PcaBasis {
            version: BASIS_VERSION,
            embedder_id: embedder_id.to_string(),
            dim,
            mean,
            components,
            explained,
            variance: std::array::from_fn(|k| eig[k] as f32),
            quantiles: [Vec::new(), Vec::new(), Vec::new()],
            fit_points: n,
            fitted_at: crate::knowledge::store::now_secs(),
            provisional: false,
        };
        // Quantile tables from every row's projection (not just the sample).
        let raw: Vec<[f32; 3]> = rows.par_chunks(dim).map(|r| basis.project_raw(r)).collect();
        basis.quantiles = std::array::from_fn(|a| {
            let mut v: Vec<f32> = raw.iter().map(|p| p[a]).collect();
            v.sort_by(f32::total_cmp);
            quantile_table(&v)
        });
        Some(basis)
    }

    /// The three raw principal-component coordinates of `v`.
    pub fn project_raw(&self, v: &[f32]) -> [f32; 3] {
        std::array::from_fn(|k| {
            let c = &self.components[k];
            let mut s = 0f32;
            for ((x, m), w) in v.iter().zip(&self.mean).zip(c) {
                s += (x - m) * w;
            }
            s
        })
    }

    /// `v`'s position in `[0, 1]³`.
    pub fn place(&self, v: &[f32]) -> [f32; 3] {
        let raw = self.project_raw(v);
        std::array::from_fn(|a| normalise(&self.quantiles[a], raw[a]))
    }

    /// Well-formed (a file from another version, or a damaged one, isn't).
    fn well_formed(&self) -> bool {
        self.version == BASIS_VERSION
            && self.mean.len() == self.dim
            && self.components.iter().all(|c| c.len() == self.dim)
            && self.quantiles.iter().all(|q| !q.is_empty())
    }

    fn stamp(&self) -> FitStamp<'_> {
        FitStamp {
            embedder_id: &self.embedder_id,
            dim: self.dim,
            fit_points: self.fit_points,
            fitted_at: self.fitted_at,
            provisional: self.provisional,
        }
    }
}

/// The top three principal components from the `dim × dim` covariance matrix (summed in the
/// fixed `blocks`). Returns components, eigenvalues and the total variance.
fn primal_components(rows: &[f32], dim: usize, blocks: &[&[usize]], mean: &[f64]) -> (Vec<Vec<f64>>, [f64; 3], f64) {
    let count: usize = blocks.iter().map(|b| b.len()).sum();
    let partial_covs: Vec<Vec<f64>> = blocks
        .par_iter()
        .map(|b| {
            let mut c = vec![0f64; dim * dim];
            let mut centred = vec![0f64; dim];
            for &r in b.iter() {
                for ((d, &x), m) in centred.iter_mut().zip(&rows[r * dim..(r + 1) * dim]).zip(mean) {
                    *d = x as f64 - m;
                }
                for i in 0..dim {
                    let ci = centred[i];
                    if ci == 0.0 {
                        continue;
                    }
                    let row = &mut c[i * dim..(i + 1) * dim];
                    for j in i..dim {
                        row[j] += ci * centred[j];
                    }
                }
            }
            c
        })
        .collect();
    let mut cov = vec![0f64; dim * dim];
    for p in &partial_covs {
        for (a, b) in cov.iter_mut().zip(p) {
            *a += b;
        }
    }
    for i in 0..dim {
        for j in i..dim {
            let v = cov[i * dim + j] / count as f64;
            cov[i * dim + j] = v;
            cov[j * dim + i] = v;
        }
    }
    let total_var: f64 = (0..dim).map(|i| cov[i * dim + i]).sum();
    let mut comps: Vec<Vec<f64>> = Vec::with_capacity(3);
    let mut eig = [0f64; 3];
    for (k, e) in eig.iter_mut().enumerate() {
        let (v, lambda) = power_iteration(&cov, dim, &comps, k);
        *e = lambda;
        comps.push(v);
    }
    (comps, eig, total_var)
}

/// The same from the `m × m` Gram matrix when there are fewer rows than dimensions (a small
/// store): eigenvectors `u` of `X Xᵀ / m` give components `Xᵀ u`, normalised.
fn dual_components(rows: &[f32], dim: usize, sample: &[usize], mean: &[f64]) -> (Vec<Vec<f64>>, [f64; 3], f64) {
    let m = sample.len();
    let centred: Vec<Vec<f64>> =
        sample.iter().map(|&r| rows[r * dim..(r + 1) * dim].iter().zip(mean).map(|(&x, mu)| x as f64 - mu).collect()).collect();
    let mut gram = vec![0f64; m * m];
    for i in 0..m {
        for j in i..m {
            let v = centred[i].iter().zip(&centred[j]).map(|(a, b)| a * b).sum::<f64>() / m as f64;
            gram[i * m + j] = v;
            gram[j * m + i] = v;
        }
    }
    let total_var: f64 = (0..m).map(|i| gram[i * m + i]).sum();
    let mut us: Vec<Vec<f64>> = Vec::with_capacity(3);
    let mut comps: Vec<Vec<f64>> = Vec::with_capacity(3);
    let mut eig = [0f64; 3];
    for (k, e) in eig.iter_mut().enumerate() {
        let (u, lambda) = power_iteration(&gram, m, &us, k);
        let mut v = vec![0f64; dim];
        for (ui, row) in u.iter().zip(&centred) {
            for (vj, x) in v.iter_mut().zip(row) {
                *vj += ui * x;
            }
        }
        // Keep the components orthogonal to each other despite rounding.
        for p in &comps {
            let d: f64 = v.iter().zip(p).map(|(a, b)| a * b).sum();
            for (x, y) in v.iter_mut().zip(p) {
                *x -= d * y;
            }
        }
        let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        let v = if lambda > 0.0 && n > 1e-12 { fix_sign(v.into_iter().map(|x| x / n).collect()) } else { unit_orthogonal(dim, &comps) };
        *e = lambda;
        us.push(u);
        comps.push(v);
    }
    (comps, eig, total_var)
}

/// Largest eigenvector of symmetric `cov` (`dim × dim`) orthogonal to `prev`, and its
/// eigenvalue. Deterministic start vector; sign fixed so the largest coordinate is positive.
fn power_iteration(cov: &[f64], dim: usize, prev: &[Vec<f64>], k: usize) -> (Vec<f64>, f64) {
    let orthogonalise = |v: &mut Vec<f64>| {
        for p in prev {
            let d: f64 = v.iter().zip(p).map(|(a, b)| a * b).sum();
            for (x, y) in v.iter_mut().zip(p) {
                *x -= d * y;
            }
        }
    };
    let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    // A fixed, irregular start (golden-ratio fractions) that is very unlikely to be
    // orthogonal to the eigenvector we want.
    let mut v: Vec<f64> = (0..dim).map(|j| 0.5 + ((j + 7 * k + 1) as f64 * 0.618_033_988_75).fract()).collect();
    orthogonalise(&mut v);
    let n0 = norm(&v);
    if n0 == 0.0 {
        return (unit_orthogonal(dim, prev), 0.0);
    }
    v.iter_mut().for_each(|x| *x /= n0);
    let mut lambda = 0.0;
    let mut w = vec![0f64; dim];
    for _ in 0..1000 {
        for (i, wi) in w.iter_mut().enumerate() {
            *wi = cov[i * dim..(i + 1) * dim].iter().zip(&v).map(|(a, b)| a * b).sum();
        }
        orthogonalise(&mut w);
        let n = norm(&w);
        if n <= 1e-12 {
            // No variance left in the remaining directions.
            return (fix_sign(if prev.is_empty() { v } else { unit_orthogonal(dim, prev) }), 0.0);
        }
        let next: Vec<f64> = w.iter().map(|x| x / n).collect();
        let delta: f64 = next.iter().zip(&v).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt();
        v = next;
        lambda = n;
        if delta < 1e-10 {
            break;
        }
    }
    (fix_sign(v), lambda)
}

/// A unit vector orthogonal to `prev` (for degenerate data with fewer than three directions).
fn unit_orthogonal(dim: usize, prev: &[Vec<f64>]) -> Vec<f64> {
    for axis in 0..dim {
        let mut v = vec![0f64; dim];
        v[axis] = 1.0;
        for p in prev {
            let d: f64 = v.iter().zip(p).map(|(a, b)| a * b).sum();
            for (x, y) in v.iter_mut().zip(p) {
                *x -= d * y;
            }
        }
        let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if n > 1e-6 {
            return fix_sign(v.into_iter().map(|x| x / n).collect());
        }
    }
    vec![0f64; dim]
}

fn fix_sign(mut v: Vec<f64>) -> Vec<f64> {
    let mut best = 0usize;
    for (i, x) in v.iter().enumerate() {
        if x.abs() > v[best].abs() {
            best = i;
        }
    }
    if v.get(best).is_some_and(|&x| x < 0.0) {
        v.iter_mut().for_each(|x| *x = -*x);
    }
    v
}

/// Up to [`QUANTILES`] evenly spaced order statistics of ascending `sorted`.
fn quantile_table(sorted: &[f32]) -> Vec<f32> {
    let n = sorted.len();
    if n == 0 {
        return Vec::new();
    }
    let k = n.min(QUANTILES);
    if k == 1 {
        return vec![sorted[0]];
    }
    (0..k).map(|i| sorted[(i * (n - 1) + (k - 1) / 2) / (k - 1)]).collect()
}

/// Map raw projection `x` through quantile table `q` into `[0, 1]`.
fn normalise(q: &[f32], x: f32) -> f32 {
    let k = q.len();
    if k < 2 || !x.is_finite() {
        return 0.5;
    }
    if x <= q[0] {
        return 0.0;
    }
    if x >= q[k - 1] {
        return 1.0;
    }
    // Last breakpoint <= x (exists: x > q[0]); x < q[k-1] so i < k - 1.
    let i = q.partition_point(|&b| b <= x) - 1;
    let (lo, hi) = (q[i], q[i + 1]);
    let frac = if hi > lo { (x - lo) / (hi - lo) } else { 0.0 };
    ((i as f32 + frac) / (k - 1) as f32).clamp(0.0, 1.0)
}

/// [`MapLayout`] by PCA projection (see the module docs). Persists its basis in `dir`.
#[derive(Clone)]
pub struct PcaLayout {
    dir: Option<PathBuf>,
    basis: Option<std::sync::Arc<PcaBasis>>,
    positions: HashMap<u64, [f32; 3]>,
    generation: u64,
    policy: RefitPolicy,
}

impl PcaLayout {
    /// A layout that keeps its basis in `dir` ([`LAYOUT_FILE`]), loading one already there.
    /// An unreadable basis file is ignored (the next sync refits).
    pub fn open(dir: &Path) -> Self {
        let basis = fs::read(dir.join(LAYOUT_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<PcaBasis>(&b).ok())
            .filter(PcaBasis::well_formed)
            .map(std::sync::Arc::new);
        PcaLayout { dir: Some(dir.to_path_buf()), basis, positions: HashMap::new(), generation: 1, policy: RefitPolicy::default() }
    }

    /// A layout that persists nothing (tests).
    pub fn in_memory() -> Self {
        PcaLayout { dir: None, basis: None, positions: HashMap::new(), generation: 1, policy: RefitPolicy::default() }
    }

    pub fn with_policy(mut self, policy: RefitPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn basis(&self) -> Option<&PcaBasis> {
        self.basis.as_deref()
    }

    pub fn placed(&self) -> usize {
        self.positions.len()
    }

    fn persist(&self) {
        let (Some(dir), Some(b)) = (&self.dir, &self.basis) else { return };
        let Ok(json) = serde_json::to_vec(&**b) else { return };
        let path = dir.join(LAYOUT_FILE);
        let tmp = dir.join(format!("{LAYOUT_FILE}.tmp"));
        if fs::write(&tmp, json).and_then(|_| fs::rename(&tmp, &path)).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }

    fn refit_reason(&self, store: &KnowledgeStore, now: u64) -> Option<RefitReason> {
        self.policy.reason(self.basis.as_deref().map(PcaBasis::stamp), store, now)
    }
}

impl MapLayout for PcaLayout {
    fn name(&self) -> &'static str {
        LayoutKind::Pca3d.name()
    }

    fn description(&self) -> &'static str {
        "A 3D projection of meaning: the three directions in which these memories' embeddings vary most \
         (principal components), each spread evenly over the cube. Nearby points tend to be related; the axes \
         have no fixed human meaning."
    }

    fn position(&self, chunk_id: u64) -> Option<[f32; 3]> {
        self.positions.get(&chunk_id).copied()
    }

    fn place(&self, embedding: &[f32]) -> Option<[f32; 3]> {
        let b = self.basis.as_ref()?;
        (embedding.len() == b.dim).then(|| b.place(embedding))
    }

    fn sync_at(&mut self, store: &KnowledgeStore, now: u64) -> SyncOutcome {
        if store.is_empty() {
            let removed = self.positions.len();
            self.positions.clear();
            return if removed > 0 { SyncOutcome::Extended { added: 0, removed } } else { SyncOutcome::Unchanged };
        }
        if self.refit_reason(store, now).is_some() {
            let Some(mut basis) = PcaBasis::fit(store.embedding_matrix(), store.dim(), store.embedder_id()) else {
                return SyncOutcome::Unchanged;
            };
            basis.fitted_at = now;
            let placed: Vec<(u64, [f32; 3])> = store
                .chunks()
                .par_iter()
                .enumerate()
                .map(|(row, c)| (c.id, basis.place(store.embedding_row(row))))
                .collect();
            self.positions = placed.into_iter().collect();
            self.basis = Some(std::sync::Arc::new(basis));
            self.generation += 1;
            self.persist();
            return SyncOutcome::Refitted;
        }
        let Some(basis) = self.basis.clone() else { return SyncOutcome::Unchanged };
        extend_positions(&mut self.positions, store, |rows| {
            rows.par_iter().map(|&r| basis.place(store.embedding_row(r))).collect()
        })
    }

    fn generation(&self) -> u64 {
        self.generation
    }

    fn is_fitted(&self) -> bool {
        self.basis.is_some()
    }

    fn fit_provisional(&mut self, rows: &[f32], dim: usize, embedder_id: &str) {
        if let Some(mut b) = PcaBasis::fit(rows, dim, embedder_id) {
            b.provisional = true;
            self.basis = Some(std::sync::Arc::new(b));
            self.generation += 1;
        }
    }

    fn refit_due(&self, store: &KnowledgeStore, now: u64) -> bool {
        self.refit_reason(store, now).is_some()
    }

    fn boxed_clone(&self) -> Box<dyn MapLayout> {
        Box::new(self.clone())
    }
}

/// Place the chunks of `store` that `positions` doesn't have yet (`place_rows`: the positions
/// of these store rows) and drop the ones the store no longer has. Nothing else moves.
pub(crate) fn extend_positions(
    positions: &mut HashMap<u64, [f32; 3]>,
    store: &KnowledgeStore,
    place_rows: impl FnOnce(&[usize]) -> Vec<[f32; 3]>,
) -> SyncOutcome {
    let (rows, ids): (Vec<usize>, Vec<u64>) =
        store.chunks().iter().enumerate().filter(|(_, c)| !positions.contains_key(&c.id)).map(|(row, c)| (row, c.id)).unzip();
    let added = rows.len();
    if added > 0 {
        positions.extend(ids.into_iter().zip(place_rows(&rows)));
    }
    let removed = if positions.len() > store.len() {
        let live: HashSet<u64> = store.chunks().iter().map(|c| c.id).collect();
        let before = positions.len();
        positions.retain(|id, _| live.contains(id));
        before - positions.len()
    } else {
        0
    };
    if added == 0 && removed == 0 {
        SyncOutcome::Unchanged
    } else {
        SyncOutcome::Extended { added, removed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{Chunk, Document, Section};
    use rand::{Rng, SeedableRng};

    /// `n` unit vectors in `dim` dimensions: three Gaussian blobs along fixed directions with
    /// decreasing spread, plus noise.
    fn blobs(n: usize, dim: usize, seed: u64) -> Vec<f32> {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let mut out = Vec::with_capacity(n * dim);
        for i in 0..n {
            let mut v: Vec<f32> = (0..dim).map(|_| rng.gen_range(-0.05..0.05)).collect();
            v[0] += 3.0 * rng.gen_range(-1.0..1.0f32);
            v[1] += 2.0 * rng.gen_range(-1.0..1.0f32);
            v[2] += 1.0 * rng.gen_range(-1.0..1.0f32);
            v[3 + i % 3] += 0.5;
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.iter_mut().for_each(|x| *x /= n);
            out.extend(v);
        }
        out
    }

    fn store_with(rows: &[f32], dim: usize, docs: usize) -> KnowledgeStore {
        let mut s = KnowledgeStore::new("test:pca", dim);
        add_docs(&mut s, rows, dim, docs, 0);
        s
    }

    fn add_docs(s: &mut KnowledgeStore, rows: &[f32], dim: usize, docs: usize, first: usize) {
        let n = rows.len() / dim;
        let per = n.div_ceil(docs);
        for (d, part) in rows.chunks(per * dim).enumerate() {
            let k = part.len() / dim;
            let doc = Document {
                source: format!("doc-{}", first + d),
                title: format!("Doc {}", first + d),
                format: "text".into(),
                sections: vec![Section { heading_path: vec![], text: "x".into() }],
                content_hash: format!("{:064}", first + d),
            };
            let chunks: Vec<Chunk> = (0..k)
                .map(|i| Chunk { heading_path: vec![], text: format!("c{i}"), embed_text: String::new(), ordinal: i as u32 })
                .collect();
            let vecs: Vec<Vec<f32>> = part.chunks(dim).map(|r| r.to_vec()).collect();
            s.upsert_document(&doc, chunks, vecs).unwrap();
        }
    }

    #[test]
    fn finds_the_directions_of_largest_variance() {
        let dim = 24;
        let rows = blobs(3000, dim, 7);
        let b = PcaBasis::fit(&rows, dim, "test:pca").unwrap();
        for (k, axis) in [0usize, 1, 2].into_iter().enumerate() {
            let c = &b.components[k];
            let norm: f32 = c.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-4, "unit length: {norm}");
            assert!(c[axis].abs() > 0.95, "component {k} is mostly axis {axis}: {:?}", &c[..6]);
        }
        let d01: f32 = b.components[0].iter().zip(&b.components[1]).map(|(a, b)| a * b).sum();
        assert!(d01.abs() < 1e-4, "orthogonal: {d01}");
        assert!(b.explained[0] > b.explained[1] && b.explained[1] > b.explained[2], "{:?}", b.explained);
    }

    #[test]
    fn small_stores_use_the_gram_matrix_and_agree_with_the_covariance() {
        // Fewer rows than dimensions: the dual path.
        let dim = 64;
        let rows = blobs(40, dim, 21);
        let dual = PcaBasis::fit(&rows, dim, "e").unwrap();
        for k in 0..3 {
            let c = &dual.components[k];
            assert!((c.iter().map(|x| x * x).sum::<f32>().sqrt() - 1.0).abs() < 1e-4);
            for j in 0..k {
                let d: f32 = c.iter().zip(&dual.components[j]).map(|(a, b)| a * b).sum();
                assert!(d.abs() < 1e-3, "components {j} and {k} orthogonal: {d}");
            }
        }
        // Same data padded to more rows than dimensions (every row twice): same components.
        let twice: Vec<f32> = rows.iter().chain(rows.iter()).copied().collect::<Vec<_>>();
        let padded: Vec<f32> = (0..2).flat_map(|_| twice.iter().copied()).collect();
        assert!(padded.len() / dim > dim);
        let primal = PcaBasis::fit(&padded, dim, "e").unwrap();
        for k in 0..3 {
            let d: f32 = dual.components[k].iter().zip(&primal.components[k]).map(|(a, b)| a * b).sum();
            assert!(d > 0.999, "component {k}: dual and primal agree (cos {d})");
        }
    }

    #[test]
    fn fit_is_deterministic() {
        let dim = 32;
        let rows = blobs(5000, dim, 11);
        let a = PcaBasis::fit(&rows, dim, "e").unwrap();
        let b = PcaBasis::fit(&rows, dim, "e").unwrap();
        assert_eq!(a.mean, b.mean);
        assert_eq!(a.components, b.components);
        assert_eq!(a.quantiles, b.quantiles);
        let s = store_with(&rows, dim, 4);
        let (mut l1, mut l2) = (PcaLayout::in_memory(), PcaLayout::in_memory());
        l1.sync(&s);
        l2.sync(&s);
        for c in s.chunks() {
            assert_eq!(l1.position(c.id).unwrap().map(f32::to_bits), l2.position(c.id).unwrap().map(f32::to_bits));
        }
    }

    #[test]
    fn positions_fill_the_unit_cube() {
        let dim = 32;
        let rows = blobs(4000, dim, 3);
        let s = store_with(&rows, dim, 5);
        let mut l = PcaLayout::in_memory();
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        let pts: Vec<[f32; 3]> = s.chunks().iter().map(|c| l.position(c.id).unwrap()).collect();
        for a in 0..3 {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            let mut quarters = [0usize; 4];
            for p in &pts {
                assert!((0.0..=1.0).contains(&p[a]), "inside the cube: {p:?}");
                lo = lo.min(p[a]);
                hi = hi.max(p[a]);
                quarters[((p[a] * 4.0) as usize).min(3)] += 1;
            }
            assert!(lo < 0.01 && hi > 0.99, "axis {a} spans the cube: {lo}..{hi}");
            for q in quarters {
                let share = q as f64 / pts.len() as f64;
                assert!((share - 0.25).abs() < 0.03, "axis {a} evenly filled: {quarters:?}");
            }
        }
    }

    #[test]
    fn existing_points_stay_put_until_the_store_grows_by_half() {
        let dim = 16;
        let rows = blobs(2000, dim, 5);
        let mut s = store_with(&rows, dim, 4);
        let mut l = PcaLayout::in_memory();
        let t0 = 1_000_000;
        l.sync_at(&s, t0);
        let generation = l.generation();
        let before: Vec<(u64, [f32; 3])> = s.chunks().iter().map(|c| (c.id, l.position(c.id).unwrap())).collect();

        // +40%: placed with the same basis; nobody moves.
        let more = blobs(800, dim, 6);
        add_docs(&mut s, &more, dim, 2, 100);
        assert_eq!(l.sync(&s), SyncOutcome::Extended { added: 800, removed: 0 });
        assert_eq!(l.generation(), generation);
        for (id, p) in &before {
            assert_eq!(l.position(*id).unwrap().map(f32::to_bits), p.map(f32::to_bits), "chunk {id} moved");
        }
        // New points are placed where `place` says, inside the cube.
        let c = s.chunks().last().unwrap();
        let row = s.row_of(c.id).unwrap();
        assert_eq!(l.position(c.id), l.place(s.embedding_row(row)));
        assert_eq!(l.sync(&s), SyncOutcome::Unchanged);

        // Forgetting drops positions without moving the rest.
        s.remove_source("doc-100");
        assert!(matches!(l.sync(&s), SyncOutcome::Extended { added: 0, removed } if removed > 0));
        assert_eq!(l.generation(), generation);

        // Past +50% of the fit (but not twice it), within the hour: placed with the same basis,
        // nobody moves.
        let lots = blobs(1500, dim, 8);
        add_docs(&mut s, &lots, dim, 2, 200);
        assert!(s.len() > 3000 && s.len() <= 4000, "{}", s.len());
        assert!(!l.refit_due(&s, t0 + 3599));
        assert!(matches!(l.sync_at(&s, t0 + 3599), SyncOutcome::Extended { added: 1500, removed: 0 }));
        assert_eq!(l.generation(), generation);
        for (id, p) in before.iter().filter(|(id, _)| s.row_of(*id).is_some()) {
            assert_eq!(l.position(*id).unwrap().map(f32::to_bits), p.map(f32::to_bits), "chunk {id} moved");
        }
        // An hour after the fit: refit, new generation.
        assert!(l.refit_due(&s, t0 + 3600));
        assert_eq!(l.sync_at(&s, t0 + 3600), SyncOutcome::Refitted);
        assert!(l.generation() > generation);
        assert!(!l.refit_due(&s, t0 + 7200), "fitted on everything: no growth since");
    }

    #[test]
    fn the_refit_policy() {
        let dim = 8;
        let s = store_with(&blobs(300, dim, 2), dim, 2);
        let p = RefitPolicy::default();
        let stamp = |points: usize, at: u64, provisional: bool, embedder: &'static str| FitStamp {
            embedder_id: embedder,
            dim,
            fit_points: points,
            fitted_at: at,
            provisional,
        };
        let t = 50_000;
        assert_eq!(p.reason(None, &s, t), Some(RefitReason::NoFit));
        assert_eq!(p.reason(Some(stamp(300, t, false, "test:pca")), &s, t), None);
        assert_eq!(p.reason(Some(stamp(300, t, false, "test:other")), &s, t), Some(RefitReason::Embedder), "a new embedder: at once");
        assert_eq!(p.reason(Some(stamp(48, t, true, "test:pca")), &s, t), Some(RefitReason::Provisional), "provisional: at once");
        assert_eq!(p.reason(Some(stamp(200, t, false, "test:pca")), &s, t), None, "exactly +50% is not more than half");
        assert_eq!(p.reason(Some(stamp(199, t, false, "test:pca")), &s, t + 3599), None, "grown, but fitted within the hour");
        assert_eq!(p.reason(Some(stamp(199, t, false, "test:pca")), &s, t + 3600), Some(RefitReason::Growth));
        let quick = RefitPolicy { min_interval: 0, ..p };
        assert_eq!(quick.reason(Some(stamp(199, t, false, "test:pca")), &s, t), Some(RefitReason::Growth));
        // More than doubled: at once, whatever the hour (a new store's first books).
        assert_eq!(p.reason(Some(stamp(150, t, false, "test:pca")), &s, t + 1), None, "exactly twice is not more");
        assert_eq!(p.reason(Some(stamp(149, t, false, "test:pca")), &s, t + 1), Some(RefitReason::Growth), "outgrown");
        assert_eq!(p.reason(None, &KnowledgeStore::new("test:pca", dim), t), None, "an empty store never refits");
        assert_eq!(LayoutKind::parse("som-3d"), Ok(LayoutKind::Som3d));
        assert_eq!(LayoutKind::parse("pca-3d"), Ok(LayoutKind::Pca3d));
        assert_eq!(LayoutKind::default(), LayoutKind::Som3d);
        assert!(LayoutKind::parse("tsne").is_err());
    }

    #[test]
    fn a_provisional_basis_is_replaced_on_the_first_sync() {
        let dim = 16;
        let rows = blobs(600, dim, 4);
        let s = store_with(&rows, dim, 2);
        let mut l = PcaLayout::in_memory();
        assert!(!l.is_fitted());
        l.fit_provisional(&rows[..48 * dim], dim, "test:pca");
        assert!(l.is_fitted() && l.basis().unwrap().provisional);
        let g = l.generation();
        // Even right away (no rate limit for a provisional fit).
        assert!(l.refit_due(&s, l.basis().unwrap().fitted_at));
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        assert!(!l.basis().unwrap().provisional && l.generation() > g);
    }

    #[test]
    fn a_new_embedder_means_a_refit_and_the_basis_is_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let dim = 16;
        let rows = blobs(500, dim, 9);
        let s = store_with(&rows, dim, 2);
        let mut l = PcaLayout::open(dir.path());
        assert_eq!(l.sync(&s), SyncOutcome::Refitted);
        let first = l.position(s.chunks()[0].id).unwrap();

        // Reopened: the persisted basis is used, nothing refits, positions are identical.
        let mut again = PcaLayout::open(dir.path());
        assert!(again.basis().is_some());
        assert_eq!(again.sync(&s), SyncOutcome::Extended { added: 500, removed: 0 });
        assert_eq!(again.position(s.chunks()[0].id), Some(first));

        // Same vectors under another embedder id (a reindex): refit.
        let mut other = KnowledgeStore::new("test:other", dim);
        add_docs(&mut other, &rows, dim, 2, 0);
        assert_eq!(again.sync(&other), SyncOutcome::Refitted);
    }

    #[test]
    fn tiny_and_degenerate_stores_stay_inside_the_cube() {
        let dim = 8;
        let one = blobs(1, dim, 1);
        let s = store_with(&one, dim, 1);
        let mut l = PcaLayout::in_memory();
        l.sync(&s);
        let p = l.position(s.chunks()[0].id).unwrap();
        assert!(p.iter().all(|x| (0.0..=1.0).contains(x)), "{p:?}");
        // All-equal rows: no variance at all.
        let same: Vec<f32> = (0..10).flat_map(|_| one.clone()).collect();
        let b = PcaBasis::fit(&same, dim, "e").unwrap();
        let q = b.place(&one);
        assert!(q.iter().all(|x| (0.0..=1.0).contains(x) && x.is_finite()), "{q:?}");
        assert!(PcaBasis::fit(&[], dim, "e").is_none());
    }

    #[test]
    fn quantile_normalisation_is_monotonic_and_clamped() {
        let q = quantile_table(&[0.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(q, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(normalise(&q, -5.0), 0.0);
        assert_eq!(normalise(&q, 9.0), 1.0);
        assert_eq!(normalise(&q, 2.0), 0.5);
        assert!((normalise(&q, 1.5) - 0.375).abs() < 1e-6);
        let mut last = -1.0;
        for i in 0..100 {
            let x = normalise(&q, i as f32 * 0.05 - 0.5);
            assert!(x >= last);
            last = x;
        }
        // Ties don't divide by zero.
        assert_eq!(normalise(&[1.0, 1.0, 1.0, 2.0], 1.0), 0.0);
        assert!(normalise(&[1.0, 1.0, 1.0, 2.0], 1.5).is_finite());
    }
}
