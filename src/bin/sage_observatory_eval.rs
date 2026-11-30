//! `sage-observatory-eval`: measurements of the Observatory's layouts (docs/observatory.md,
//! "Measurements"). Reads an Observatory data directory's `knowledge.bin`; writes nothing there
//! unless asked to (`write-map`).
//!
//! ```text
//! sage-observatory-eval layouts --data-dir DIR [--threads N] [--out FILE.json]
//!     kNN@10 kept and same-book share of map neighbours for som-3d, pca-3d, PCA-3 (raw),
//!     som-3d with document centring (γ = 0.5) and random placement; fit and place times.
//! sage-observatory-eval scale --data-dir DIR [--copies 5] [--threads N] [--out FILE.json]
//!     fit, place and warm-refit time and peak memory at the store's size and on a synthetic
//!     store of `copies` × its rows (the real rows plus perturbed copies).
//! sage-observatory-eval write-map --data-dir DIR --rows N --fitted-ago SECS
//!     fit a map on the first N rows and save it as the data directory's som-3d map, as if
//!     fitted SECS seconds ago (to watch a real refit happen).
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use rand::{Rng, SeedableRng};
use rayon::prelude::*;
use sage::knowledge::{Chunk, Document, KnowledgeStore, Section};
use sage::observatory::layout::PcaBasis;
use sage::observatory::som::{dot, side_for, SomLayout, SomMap, SomParams, SOM_FILE};
use sage::observatory::{MapLayout, RefitPolicy};
use serde_json::{json, Value};

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(1);
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// `VmRSS` / `VmHWM` from /proc/self/status, in MB.
fn mem_mb(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        .map(|kb| kb / 1024.0)
        .unwrap_or(f64::NAN)
}

/// Reset the peak resident set size (`VmHWM`) to the current one.
fn reset_peak() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

/// Run `f`, returning its value, seconds, and the peak RSS above the RSS before it (MB).
fn measured<R>(f: impl FnOnce() -> R) -> (R, f64, f64) {
    reset_peak();
    let base = mem_mb("VmRSS:");
    let t = Instant::now();
    let r = f();
    let secs = t.elapsed().as_secs_f64();
    (r, secs, mem_mb("VmHWM:") - base)
}

fn load_store(args: &[String]) -> KnowledgeStore {
    let dir = PathBuf::from(arg(args, "--data-dir").unwrap_or_else(|| fail("--data-dir is required")));
    let sage = sage::app::Sage::open_at(&dir).unwrap_or_else(|e| fail(e));
    let store = sage.store().unwrap_or_else(|e| fail(e)).unwrap_or_else(|| fail("no knowledge.bin there")).clone();
    eprintln!("{}: {} passages from {} books, {} ({} dims)", dir.display(), store.len(), store.sources().len(), store.embedder_id(), store.dim());
    store
}

fn pool(args: &[String]) -> rayon::ThreadPool {
    let n = arg(args, "--threads").and_then(|t| t.parse().ok()).unwrap_or(0);
    rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()
}

/// Indices of the `k` largest `score(j)`, `j ≠ i`, best first (ties by index).
fn top_k(n: usize, i: usize, k: usize, score: impl Fn(usize) -> f32) -> Vec<u32> {
    let mut v: Vec<(f32, u32)> = (0..n).filter(|&j| j != i).map(|j| (score(j), j as u32)).collect();
    let cmp = |a: &(f32, u32), b: &(f32, u32)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
    let k = k.min(v.len());
    if k < v.len() {
        v.select_nth_unstable_by(k, cmp);
        v.truncate(k);
    }
    v.sort_by(cmp);
    v.into_iter().map(|x| x.1).collect()
}

fn map_knn(pos: &[[f32; 3]], k: usize) -> Vec<Vec<u32>> {
    let n = pos.len();
    (0..n)
        .into_par_iter()
        .map(|i| {
            let p = pos[i];
            top_k(n, i, k, |j| -((p[0] - pos[j][0]).powi(2) + (p[1] - pos[j][1]).powi(2) + (p[2] - pos[j][2]).powi(2)))
        })
        .collect()
}

struct Truth {
    exact10: Vec<Vec<u32>>,
    book: Vec<u32>,
}

fn quality(truth: &Truth, pos: &[[f32; 3]]) -> Value {
    let n = pos.len();
    let m10 = map_knn(pos, 10);
    let kept = (0..n).map(|i| truth.exact10[i].iter().filter(|x| m10[i].contains(x)).count() as f64 / 10.0).sum::<f64>() / n as f64;
    let same = (0..n).map(|i| m10[i].iter().filter(|&&j| truth.book[j as usize] == truth.book[i]).count() as f64 / 10.0).sum::<f64>()
        / n as f64;
    json!({"knn10_kept": kept, "same_book_map10": same})
}

fn layouts(args: &[String]) {
    let store = load_store(args);
    let pool = pool(args);
    let (n, d) = (store.len(), store.dim());
    let rows = store.embedding_matrix();
    let row = |i: usize| &rows[i * d..(i + 1) * d];
    let mut books: HashMap<&str, u32> = HashMap::new();
    let book: Vec<u32> = store
        .chunks()
        .iter()
        .map(|c| {
            let k = books.len() as u32;
            *books.entry(c.source.as_str()).or_insert(k)
        })
        .collect();
    let t = Instant::now();
    let exact10: Vec<Vec<u32>> = (0..n).into_par_iter().map(|i| top_k(n, i, 10, |j| dot(row(i), row(j)))).collect();
    eprintln!("exact 10-NN in {:.1} s", t.elapsed().as_secs_f64());
    let same_exact =
        (0..n).map(|i| exact10[i].iter().filter(|&&j| book[j as usize] == book[i]).count() as f64 / 10.0).sum::<f64>() / n as f64;
    let truth = Truth { exact10, book };
    let mut out = serde_json::Map::new();
    out.insert("meta".into(), json!({"passages": n, "books": books.len(), "dim": d, "embedder": store.embedder_id(),
        "threads": pool.current_num_threads(), "same_book_exact10": same_exact, "side": side_for(n)}));

    // som-3d, as the Observatory fits it (SomLayout::sync: fit + place every passage).
    let (layout, secs, mem) = measured(|| {
        pool.install(|| {
            let mut l = SomLayout::in_memory(RefitPolicy::default());
            l.sync(&store);
            l
        })
    });
    let pos: Vec<[f32; 3]> = store.chunks().iter().map(|c| layout.position(c.id).unwrap()).collect();
    let map = layout.map().unwrap().clone();
    let (_, place_secs, _) = measured(|| pool.install(|| map.place_all(rows)));
    let mut q = quality(&truth, &pos);
    q["fit_and_place_s"] = json!(secs);
    q["place_s"] = json!(place_secs);
    q["peak_extra_mb"] = json!(mem);
    q["side"] = json!(map.side());
    q["empty_units"] = json!(map.info.empty_units);
    // Occupancy and the share of passages on their own: how evenly the map is used.
    let bmus = map.bmus(rows);
    let mut occ = vec![0usize; map.units()];
    for &b in &bmus {
        occ[b as usize] += 1;
    }
    let mut used: Vec<usize> = occ.iter().copied().filter(|&c| c > 0).collect();
    used.sort_unstable();
    q["median_per_used_unit"] = json!(used.get(used.len() / 2));
    q["max_per_unit"] = json!(used.last());
    eprintln!("som-3d: {q}");
    out.insert("som-3d".into(), q);

    // Document centring (the research's γ): x = normalise(e − γ · mean of its book).
    for gamma in [0.5f32] {
        let mut mean = vec![0f32; books.len() * d];
        let mut count = vec![0f32; books.len()];
        for i in 0..n {
            let b = truth.book[i] as usize;
            count[b] += 1.0;
            for (m, v) in mean[b * d..(b + 1) * d].iter_mut().zip(row(i)) {
                *m += v;
            }
        }
        for b in 0..books.len() {
            mean[b * d..(b + 1) * d].iter_mut().for_each(|m| *m /= count[b]);
        }
        let mut x = rows.to_vec();
        for i in 0..n {
            let b = truth.book[i] as usize;
            let r = &mut x[i * d..(i + 1) * d];
            for (v, m) in r.iter_mut().zip(&mean[b * d..(b + 1) * d]) {
                *v -= gamma * m;
            }
            let norm = dot(r, r).sqrt();
            r.iter_mut().for_each(|v| *v /= norm);
        }
        let (pos, secs, _) = measured(|| {
            pool.install(|| {
                let m = SomMap::fit(&x, d, store.embedder_id(), None, &SomParams::default(), 0).unwrap();
                m.place_all(&x)
            })
        });
        let mut q = quality(&truth, &pos);
        q["fit_and_place_s"] = json!(secs);
        eprintln!("som-3d γ={gamma}: {q}");
        out.insert(format!("som-3d-centred-{gamma}"), q);
    }

    // pca-3d as served (rank-normalised axes) and the raw projection (as in the research).
    let (basis, secs, mem) = measured(|| pool.install(|| PcaBasis::fit(rows, d, store.embedder_id()).unwrap()));
    let pos: Vec<[f32; 3]> = (0..n).map(|i| basis.place(row(i))).collect();
    let mut q = quality(&truth, &pos);
    q["fit_s"] = json!(secs);
    q["peak_extra_mb"] = json!(mem);
    eprintln!("pca-3d: {q}");
    out.insert("pca-3d".into(), q);
    let raw: Vec<[f32; 3]> = (0..n).map(|i| basis.project_raw(row(i))).collect();
    let q = quality(&truth, &raw);
    eprintln!("pca-3 raw: {q}");
    out.insert("pca-3-raw".into(), q);

    let mut rng = rand::rngs::StdRng::seed_from_u64(42);
    let random: Vec<[f32; 3]> = (0..n).map(|_| [rng.gen(), rng.gen(), rng.gen()]).collect();
    let q = quality(&truth, &random);
    eprintln!("random: {q}");
    out.insert("random".into(), q);
    finish(args, Value::Object(out));
}

fn finish(args: &[String], v: Value) {
    let text = serde_json::to_string_pretty(&v).unwrap();
    match arg(args, "--out") {
        Some(p) => std::fs::write(&p, text).unwrap_or_else(|e| fail(format!("{p}: {e}"))),
        None => println!("{text}"),
    }
}

/// A store of `copies` × `store`'s rows: the real rows, then `copies − 1` perturbed copies of
/// them (Gaussian noise, cosine ≈ 0.93 to the original), each copy its own set of books.
fn synthetic(store: &KnowledgeStore, copies: usize) -> KnowledgeStore {
    let d = store.dim();
    let mut out = KnowledgeStore::new(store.embedder_id(), d);
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let mut by_source: Vec<(String, Vec<usize>)> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (row, c) in store.chunks().iter().enumerate() {
        let k = *index.entry(c.source.as_str()).or_insert_with(|| {
            by_source.push((c.source.clone(), Vec::new()));
            by_source.len() - 1
        });
        by_source[k].1.push(row);
    }
    for copy in 0..copies {
        for (source, rows) in &by_source {
            let doc = Document {
                source: format!("copy{copy}/{source}"),
                title: format!("{source} (copy {copy})"),
                format: "text".into(),
                sections: vec![Section { heading_path: vec![], text: "x".into() }],
                content_hash: format!("{copy:032}{:032}", rows.len()),
            };
            let chunks: Vec<Chunk> = (0..rows.len())
                .map(|i| Chunk { heading_path: vec![], text: format!("c{i}"), embed_text: String::new(), ordinal: i as u32 })
                .collect();
            let vecs: Vec<Vec<f32>> = rows
                .iter()
                .map(|&r| {
                    let mut v = store.embedding_row(r).to_vec();
                    if copy > 0 {
                        for x in v.iter_mut() {
                            // Box–Muller: N(0, 0.4² / d) per coordinate.
                            let (u1, u2): (f64, f64) = (rng.gen_range(1e-12..1.0), rng.gen());
                            let g = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
                            *x += (0.4 * g / (d as f64).sqrt()) as f32;
                        }
                        let n = dot(&v, &v).sqrt();
                        v.iter_mut().for_each(|x| *x /= n);
                    }
                    v
                })
                .collect();
            out.upsert_document(&doc, chunks, vecs).unwrap_or_else(|e| fail(e));
        }
    }
    out
}

fn scale(args: &[String]) {
    let real = load_store(args);
    let copies: usize = arg(args, "--copies").and_then(|c| c.parse().ok()).unwrap_or(5);
    let pool = pool(args);
    let mut out = serde_json::Map::new();
    out.insert("meta".into(), json!({"threads": pool.current_num_threads(), "real_passages": real.len(), "copies": copies}));
    let big = synthetic(&real, copies);
    eprintln!("synthetic store: {} passages", big.len());
    for (name, store) in [("real", &real), ("synthetic", &big)] {
        let (n, d) = (store.len(), store.dim());
        // From scratch: what a first start (or a new embedder) costs.
        let (layout, secs, mem) = measured(|| {
            pool.install(|| {
                let mut l = SomLayout::in_memory(RefitPolicy::default());
                l.sync(store);
                l
            })
        });
        let map = layout.map().unwrap().clone();
        // A restart: place every passage with the saved map.
        let (_, place_secs, place_mem) = measured(|| pool.install(|| map.place_all(store.embedding_matrix())));
        // A warm refit after growth: the map fitted on the first 2/3 of the rows, then refitted
        // on all of them.
        let first = n * 2 / 3;
        let older = pool.install(|| SomMap::fit(&store.embedding_matrix()[..first * d], d, store.embedder_id(), None, &SomParams::default(), 0).unwrap());
        let old_pos = pool.install(|| older.place_all(&store.embedding_matrix()[..first * d]));
        let (refit, refit_secs, refit_mem) = measured(|| {
            pool.install(|| {
                let m = SomMap::fit(store.embedding_matrix(), d, store.embedder_id(), Some(&older), &SomParams::default(), 0).unwrap();
                let p = m.place_all(store.embedding_matrix());
                (m, p)
            })
        });
        let moved = old_pos.iter().zip(&refit.1).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt() as f64).sum::<f64>()
            / first as f64;
        let cold = pool.install(|| {
            let m = SomMap::fit(store.embedding_matrix(), d, store.embedder_id(), Some(&older), &SomParams { cold: true, ..Default::default() }, 0)
                .unwrap();
            m.place_all(&store.embedding_matrix()[..first * d])
        });
        let moved_cold =
            old_pos.iter().zip(&cold).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt() as f64).sum::<f64>() / first as f64;
        let mut v = json!({"passages": n, "side": map.side(), "units": map.units(),
            "fit_and_place_s": secs, "fit_peak_extra_mb": mem,
            "place_all_s": place_secs, "place_peak_extra_mb": place_mem,
            "warm_refit_s": refit_secs, "warm_refit_peak_extra_mb": refit_mem, "warm_refit_side_from": older.side(),
            "mean_move_warm": moved, "mean_move_cold": moved_cold,
            "codebook_mb": (map.codebook.len() * 4) as f64 / 1e6});
        if map.units() > sage::observatory::som::EXHAUSTIVE_UNITS {
            // How often the coarse search finds the exhaustive BMU (a sample of rows).
            let step = (n / 5000).max(1);
            let sample: Vec<f32> = store.embedding_matrix().chunks(d).step_by(step).flatten().copied().collect();
            let fast = map.bmus(&sample);
            let exact = map.bmus_exhaustive(&sample);
            v["coarse_search_agreement"] = json!(fast.iter().zip(&exact).filter(|(a, b)| a == b).count() as f64 / fast.len() as f64);
        }
        eprintln!("{name}: {v}");
        out.insert(name.into(), v);
    }
    finish(args, Value::Object(out));
}

fn write_map(args: &[String]) {
    let store = load_store(args);
    let dir = PathBuf::from(arg(args, "--data-dir").unwrap());
    let rows: usize = arg(args, "--rows").and_then(|r| r.parse().ok()).unwrap_or_else(|| fail("--rows N"));
    let ago: u64 = arg(args, "--fitted-ago").and_then(|r| r.parse().ok()).unwrap_or(0);
    let d = store.dim();
    let rows = rows.min(store.len());
    let mut map = SomMap::fit(&store.embedding_matrix()[..rows * d], d, store.embedder_id(), None, &SomParams::default(), now_secs() - ago)
        .unwrap_or_else(|| fail("nothing to fit"));
    map.info.fit_points = rows;
    std::fs::write(dir.join(SOM_FILE), map.encode()).unwrap_or_else(|e| fail(e));
    eprintln!("wrote {} (side {}, fitted on {rows} rows, {ago} s ago)", dir.join(SOM_FILE).display(), map.side());
}

/// Position variants on one fitted map (soft interpolation: neighbourhood size, β, clipping
/// vs scaling, jitter), to choose the defaults.
fn variants(args: &[String]) {
    let store = load_store(args);
    let pool = pool(args);
    let (n, d) = (store.len(), store.dim());
    let rows = store.embedding_matrix();
    let row = |i: usize| &rows[i * d..(i + 1) * d];
    let mut books: HashMap<&str, u32> = HashMap::new();
    let book: Vec<u32> = store.chunks().iter().map(|c| { let k = books.len() as u32; *books.entry(c.source.as_str()).or_insert(k) }).collect();
    let exact10: Vec<Vec<u32>> = (0..n).into_par_iter().map(|i| top_k(n, i, 10, |j| dot(row(i), row(j)))).collect();
    let truth = Truth { exact10, book };
    let map = pool.install(|| SomMap::fit(rows, d, store.embedder_id(), None, &SomParams::default(), 0).unwrap());
    let side = map.side();
    let bmus = map.bmus(rows);
    let coords = |u: usize| [u / (side * side), (u / side) % side, u % side];
    let mut out = serde_json::Map::new();
    for &(k, beta, scaled, jit) in &[
        (8usize, 30f32, true, 0.12f32), (8, 30.0, true, 0.0), (27, 30.0, false, 0.0), (8, 30.0, true, 0.03),
        (8, 30.0, true, 0.05), (8, 30.0, true, 0.08), (8, 45.0, true, 0.05), (12, 30.0, true, 0.05),
    ] {
        let pos: Vec<[f32; 3]> = (0..n).into_par_iter().map(|i| {
            let x = row(i);
            let b = bmus[i] as usize;
            let cb = coords(b);
            let sb = dot(x, map.prototype(b));
            let mut cand: Vec<(f32, usize)> = Vec::new();
            for dx in -1i64..=1 { for dy in -1i64..=1 { for dz in -1i64..=1 {
                let c = [cb[0] as i64 + dx, cb[1] as i64 + dy, cb[2] as i64 + dz];
                if c.iter().any(|&v| v < 0 || v >= side as i64) { continue; }
                let u = ((c[0] as usize) * side + c[1] as usize) * side + c[2] as usize;
                cand.push((dot(x, map.prototype(u)), u));
            }}}
            cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let (mut num, mut den) = ([0f64; 3], 0f64);
            for &(t, u) in cand.iter().take(k) {
                let w = ((beta * (t - sb)).min(0.0) as f64).exp();
                let c = coords(u);
                for a in 0..3 { num[a] += w * c[a] as f64; }
                den += w;
            }
            let mut h: u64 = 0xcbf29ce484222325;
            for v in x { h ^= v.to_bits() as u64; h = h.wrapping_mul(0x100000001b3); }
            std::array::from_fn(|a| {
                let off = (num[a] / den) as f32 - cb[a] as f32;
                let j = ((((h >> (a * 21)) & 0x1fffff) as f32 / 2097152.0) - 0.5) * 2.0 * jit;
                let p = if scaled { cb[a] as f32 + (0.5 - jit) * off + j } else { cb[a] as f32 + off.clamp(-0.5, 0.5) + j };
                (p + 0.5) / side as f32
            })
        }).collect();
        let mut q = quality(&truth, &pos);
        // Passages within 0.05 cells of their unit's node on every axis, and the median distance
        // to the node (cells).
        let mut dist: Vec<f32> = (0..n)
            .map(|i| {
                let c = coords(bmus[i] as usize);
                (0..3).map(|a| (pos[i][a] * side as f32 - 0.5 - c[a] as f32).powi(2)).sum::<f32>().sqrt()
            })
            .collect();
        let near = (0..n)
            .filter(|&i| { let c = coords(bmus[i] as usize); (0..3).all(|a| (pos[i][a] * side as f32 - 0.5 - c[a] as f32).abs() < 0.05) })
            .count();
        dist.sort_by(f32::total_cmp);
        q["near_node_share"] = json!(near as f64 / n as f64);
        q["median_node_distance_cells"] = json!(dist[n / 2]);
        let name = format!("k{k}-b{beta}-{}-j{jit}", if scaled { "scaled" } else { "clipped" });
        eprintln!("{name}: {q}");
        out.insert(name, q);
    }
    finish(args, Value::Object(out));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("layouts") => layouts(&args),
        Some("scale") => scale(&args),
        Some("write-map") => write_map(&args),
        Some("variants") => variants(&args),
        _ => fail("usage: sage-observatory-eval layouts|scale|write-map --data-dir DIR [...] (see the source)"),
    }
}
