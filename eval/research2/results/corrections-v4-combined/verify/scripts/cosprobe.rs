//! Cosine of detector v4's (j) passages, as the merged build computes them (`v3::passage`: the index
//! title) and as the pre-merge build did for a note ("Note from <date>" in the header).
//! usage: cosprobe STORE DATE OLD:START:LEN,NEW:START:LEN ... [-- "OLD SENTENCE|NEW SENTENCE" ...]
use std::path::Path;
use sage::corrections::{correct::SENT_TOKENS, text::cut_tokens, v3};
use sage::embed::embedder_for_id;
use sage::knowledge::chunk::embed_text_for;
use sage::knowledge::store::KnowledgeStore;

fn cos(a: &[f32], b: &[f32]) -> f32 {
    let d: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    d / (na * nb)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = KnowledgeStore::open(Path::new(&a[1])).expect("store");
    let date = &a[2];
    let emb = embedder_for_id(store.embedder_id()).expect("embedder");
    let mut free = false;
    for spec in &a[3..] {
        if spec == "--" {
            free = true;
            continue;
        }
        let (po, pn, do_, dn) = if free {
            let (o, n) = spec.split_once('|').unwrap();
            let u = |s: &str| embed_text_for("Note", &[], &cut_tokens(s, SENT_TOKENS));
            let d = |s: &str| embed_text_for(&format!("Note from {date}"), &[], &cut_tokens(s, SENT_TOKENS));
            (u(o), u(n), d(o), d(n))
        } else {
            let side = |s: &str| -> (String, String) {
                let p: Vec<u64> = s.split(':').map(|x| x.parse().unwrap()).collect();
                let row = store.row_of(p[0]).expect("chunk");
                let c = &store.chunks()[row];
                let undated = v3::passage(&store, row, p[1] as usize, p[2] as usize);
                let dated = if c.source.starts_with("note:") {
                    let sent = c.text.get(p[1] as usize..(p[1] + p[2]) as usize).unwrap_or("");
                    embed_text_for(&format!("Note from {date}"), &c.heading_path, &cut_tokens(sent, SENT_TOKENS))
                } else {
                    undated.clone()
                };
                (undated, dated)
            };
            let (o, n) = spec.split_once(',').unwrap();
            let ((uo, d_o), (un, d_n)) = (side(o), side(n));
            (uo, un, d_o, d_n)
        };
        let v = emb.embed_documents(&[&po, &pn, &do_, &dn]).expect("embed");
        println!("{spec}\n  merged (index title): {:.4}   pre-merge (note dated {date}): {:.4}", cos(&v[0], &v[1]), cos(&v[2], &v[3]));
        println!("  old passage: {:?}\n  new passage: {:?}", po, pn);
    }
}
