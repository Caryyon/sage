//! Grid Stress Integration Tests
//!
//! Tests NCA knowledge grid under heavy load: 1000+ items,
//! retrieval quality, collision detection, and encode/decode benchmarks.

use sage::distributed_knowledge::encoder::encode_text;
use sage::distributed_knowledge::{KnowledgeStore, NCAKnowledge};
use sage::grid::Grid;
use std::time::Instant;

/// An offline store on a `size`×`size` grid holding `items` facts.
fn populated(size: usize, items: usize, prefix: &str) -> NCAKnowledge {
    let mut store = NCAKnowledge::new().offline().with_grid(Grid::new(size, size));
    for i in 0..items {
        store.encode(&format!("{} item {}", prefix, i), 0.8);
    }
    store
}

/// Mean microseconds per call of `small` and of `large` over `n` calls each, after
/// one warm-up call of each. Calls are interleaved so both see the same machine
/// load, which keeps their ratio meaningful on a busy box.
fn interleaved_us(
    n: usize,
    mut small: impl FnMut(usize),
    mut large: impl FnMut(usize),
) -> (f64, f64) {
    small(0);
    large(0);
    let (mut small_total, mut large_total) = (0u128, 0u128);
    for i in 0..n {
        let t = Instant::now();
        small(i);
        small_total += t.elapsed().as_micros();
        let t = Instant::now();
        large(i);
        large_total += t.elapsed().as_micros();
    }
    (small_total as f64 / n as f64, large_total as f64 / n as f64)
}

// Speed is asserted as *scaling*, not as an absolute time: both workloads are timed
// in the same process, back to back, so the ratio does not depend on how fast or
// loaded the machine is — unlike the old absolute limit (500 ms/op, relaxed to 5 s
// for slow CI runners in bde47c4). Cost may grow at most linearly with the input;
// 2× slack is allowed for timing noise before calling it super-linear.
const SLACK: f64 = 2.0;

#[test]
fn encode_1000_items_without_panic() {
    let mut store = NCAKnowledge::new().offline();

    for i in 0..1000 {
        let text = format!("knowledge item number {} about topic area {}", i, i % 50);
        store.encode(&text, 0.8);
    }

    let active = store.active_knowledge(0.01);
    assert!(
        !active.is_empty(),
        "Should have active knowledge after 1000 encodes"
    );
}

#[test]
fn retrieval_quality_with_many_items() {
    let mut store = NCAKnowledge::new().offline();

    // Encode items across 10 distinct topic areas
    let topics = [
        "astronomy stars planets galaxies universe",
        "biology cells dna genes evolution",
        "chemistry molecules reactions elements bonds",
        "mathematics algebra calculus geometry proofs",
        "physics quantum gravity relativity forces",
        "history ancient civilizations empires wars",
        "literature novels poetry authors fiction",
        "music harmony rhythm melody instruments",
        "geography continents oceans mountains rivers",
        "computer science algorithms data structures programming",
    ];

    for (i, topic) in topics.iter().enumerate() {
        for j in 0..20 {
            let text = format!("{} detail number {} variant {}", topic, j, j % 7);
            store.encode(&text, 0.8);
        }
        eprintln!("Encoded topic {} ({}/10)", i, i + 1);
    }

    // Query each topic and verify we get results
    let mut found_count = 0;
    for topic in &topics {
        let query_word = topic.split_whitespace().next().unwrap();
        let results = store.query(query_word, 5);
        if !results.is_empty() {
            found_count += 1;
        }
    }

    assert!(
        found_count >= 5,
        "Should find results for at least half the topics: found {}/{}",
        found_count,
        topics.len()
    );
}

#[test]
fn grid_capacity_and_collision_detection() {
    let mut store = NCAKnowledge::new().offline();
    let config = store.config.clone();

    let mut position_counts = std::collections::HashMap::new();

    // Track where each item lands
    for i in 0..500 {
        let text = format!("unique item {}", i);
        let features = encode_text(&text, &config);
        let pos = sage::distributed_knowledge::encoder::feature_to_position(
            &features,
            store.grid.width,
            store.grid.height,
        );
        *position_counts.entry(pos).or_insert(0usize) += 1;
        store.encode(&text, 0.8);
    }

    let total_positions = position_counts.len();
    let max_collisions = position_counts.values().max().copied().unwrap_or(0);
    let avg_collisions = 500.0 / total_positions as f64;

    eprintln!("Grid capacity report:");
    eprintln!("  Total unique positions used: {}", total_positions);
    eprintln!("  Max items at one position: {}", max_collisions);
    eprintln!("  Average items per position: {:.2}", avg_collisions);
    eprintln!(
        "  Grid utilization: {:.1}% of {}x{} = {} cells",
        total_positions as f64 / (store.grid.width * store.grid.height) as f64 * 100.0,
        store.grid.width,
        store.grid.height,
        store.grid.width * store.grid.height
    );

    // With 500 items and a 32x32=1024 cell grid, we expect some collisions
    // but not everything in one cell
    assert!(
        total_positions > 1,
        "Should use more than 1 grid position for 500 items"
    );
}

#[test]
fn benchmark_encode_speed() {
    let mut store = NCAKnowledge::new().offline();
    let n = 100;

    let start = Instant::now();
    for i in 0..n {
        let text = format!("benchmark encode item {} with some padding text here", i);
        store.encode(&text, 0.8);
    }
    let elapsed = start.elapsed();

    let per_item_us = elapsed.as_micros() as f64 / n as f64;
    eprintln!(
        "Encode benchmark: {} items in {:?} ({:.1} µs/item, {:.0} items/sec)",
        n,
        elapsed,
        per_item_us,
        n as f64 / elapsed.as_secs_f64()
    );

    // Sanity: encoding should complete (generous limit for debug builds)
    assert!(
        per_item_us < 500_000.0,
        "Encoding too slow: {:.1} µs/item",
        per_item_us
    );
}

/// Query cost is dominated by scoring the active (text-bearing) cells, so it must
/// grow at most linearly with the number of stored facts.
#[test]
fn benchmark_query_speed() {
    const SMALL: usize = 50;
    const LARGE: usize = 200;
    let small = populated(256, SMALL, "preloaded knowledge");
    let large = populated(256, LARGE, "preloaded knowledge");
    assert_eq!(large.active_knowledge(0.01).len(), LARGE);

    let n = 20;
    let query = |store: &NCAKnowledge, i: usize| {
        let results = store.query(&format!("preloaded knowledge item {}", i % SMALL), 5);
        assert!(!results.is_empty());
    };
    let (small_us, large_us) = interleaved_us(n, |i| query(&small, i), |i| query(&large, i));
    let ratio = (LARGE / SMALL) as f64;
    let scaling = large_us / small_us;
    eprintln!(
        "Query benchmark: {:.1} µs/query with {} facts, {:.1} µs/query with {} facts ({:.1}× for {}× facts)",
        small_us, SMALL, large_us, LARGE, scaling, ratio
    );

    assert!(
        scaling < ratio * SLACK,
        "Query cost grows super-linearly with stored facts: {:.1}× for {}× the facts \
         ({:.1} µs → {:.1} µs per query)",
        scaling,
        ratio,
        small_us,
        large_us
    );
}

#[test]
fn benchmark_diff_speed() {
    let small_a = populated(64, 200, "diff benchmark");
    let small_b = NCAKnowledge::new().offline().with_grid(Grid::new(64, 64));
    let large_a = populated(256, 200, "diff benchmark");
    let large_b = NCAKnowledge::new().offline();

    // The diff against an empty grid carries every active cell.
    assert_eq!(large_a.diff(&large_b.grid).changes.len(), large_a.active_knowledge(0.01).len());

    let n = 20;
    let (small_us, large_us) = interleaved_us(
        n,
        |_| {
            let _ = small_a.diff(&small_b.grid);
        },
        |_| {
            let _ = large_a.diff(&large_b.grid);
        },
    );
    // A diff compares every cell, so it scales with the grid: 256×256 = 16× 64×64.
    let ratio = 16.0;
    let scaling = large_us / small_us;
    eprintln!(
        "Diff benchmark: {:.1} µs/diff on 64×64, {:.1} µs/diff on 256×256 ({:.1}× for 16× cells)",
        small_us, large_us, scaling
    );

    assert!(
        scaling < ratio * SLACK,
        "Diff cost grows super-linearly with grid size: {:.1}× for {}× the cells \
         ({:.1} µs → {:.1} µs per diff)",
        scaling,
        ratio,
        small_us,
        large_us
    );
}

#[test]
fn activation_saturation_under_load() {
    let mut store = NCAKnowledge::new().offline();

    // Track max activation as we add more items
    let mut max_activations = Vec::new();

    for batch in 0..20 {
        for i in 0..50 {
            let text = format!("batch {} item {} saturation test content", batch, i);
            store.encode(&text, 0.9);
        }

        let max_act: f64 = store
            .active_knowledge(0.01)
            .iter()
            .map(|k| k.activation)
            .fold(0.0, f64::max);
        max_activations.push(max_act);
    }

    // Activations should be clamped to [0, 1]
    for (i, &act) in max_activations.iter().enumerate() {
        assert!(
            act <= 1.0 + 1e-10,
            "Activation should not exceed 1.0 at batch {}: got {}",
            i,
            act
        );
    }

    eprintln!("Max activation over 20 batches (50 items each):");
    for (i, act) in max_activations.iter().enumerate() {
        eprintln!("  Batch {}: {:.4}", i, act);
    }
}

#[test]
fn many_items_active_knowledge_count() {
    let mut store = NCAKnowledge::new().offline();

    let mut counts = Vec::new();
    for batch in 0..10 {
        for i in 0..100 {
            store.encode(&format!("item {}_{}", batch, i), 0.7);
        }
        counts.push(store.active_knowledge(0.01).len());
    }

    eprintln!("Active cell counts after each batch of 100:");
    for (i, c) in counts.iter().enumerate() {
        eprintln!("  After {} items: {} active cells", (i + 1) * 100, c);
    }

    // Should have active cells throughout
    assert!(
        counts.last().copied().unwrap_or(0) > 0,
        "Should have active cells after 1000 items"
    );
}

#[test]
fn save_load_large_grid() {
    let mut store = NCAKnowledge::new().offline();

    for i in 0..500 {
        store.encode(&format!("persistence stress item {}", i), 0.8);
    }

    let tmp_dir = tempfile::tempdir().unwrap();
    let path_buf = tmp_dir.path().join("brain.bin");
    let path = path_buf.to_str().unwrap();
    let start = Instant::now();
    store.save(path).expect("Save should succeed");
    let save_time = start.elapsed();

    let start = Instant::now();
    let mut loaded = NCAKnowledge::new().offline();
    loaded.load(path).expect("Load should succeed");
    let load_time = start.elapsed();

    eprintln!(
        "Large grid persistence: save={:?} load={:?}",
        save_time, load_time
    );

    let orig_active = store.active_knowledge(0.01).len();
    let loaded_active = loaded.active_knowledge(0.01).len();
    assert_eq!(
        orig_active, loaded_active,
        "Active count should match after load"
    );

    let _ = std::fs::remove_file(path);
}
