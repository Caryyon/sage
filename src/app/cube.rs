//! The Memory Cube's application layer (research build, `--features cube`; design §6.1, §10.3,
//! amendment A3). A child module of `app`, so it reaches the private `Sage::loaded()`,
//! `embedder()`, `reranker()` and `begin_write()`. Nothing here runs unless a `--cube` flag or
//! `sage dream` asks for it: the plain commands never open a cube file (I10).

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use super::{
    ask_json, embedder_error, search_json, AppError, AskOptions, ForgetReport, LearnOptions, LearnReport, RememberReport,
    Sage, SearchOptions,
};
use crate::answer::{self, Answer, AnswerOptions};
use crate::cube::concepts::ConceptIndex;
use crate::cube::correct::{self, Check, Record, Status};
use crate::cube::format::{CubeFileError, CUBE_FILE, DREAMS_LOG, INDEX_FILE};
use crate::cube::infer::{self as a7infer, render_passage, Route};
use crate::cube::recall::{self, A7Inputs, Inputs, LazyIndex, Llmq};
use crate::cube::{dream, index, params_hash};
use crate::knowledge::vecmath::l2_normalize;
use crate::knowledge::{Confidence, KnowledgeStore, RetrievalResult, RetrieveError, RetrieveOptions, Retriever};

pub use crate::cube::{Arm, CubeOptions, Detector, DreamOptions, Gate, HitCube};

/// A `--cube` search: a plain-compatible result (confidence = plain, I3), per-hit annotations
/// and the `cube` object.
#[derive(Clone, Debug)]
pub struct CubeRetrieval {
    pub result: RetrievalResult,
    pub hit_info: Vec<HitCube>,
    pub info: Value,
}

/// What `learn/remember/forget --cube` did to `cube.index.bin`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct IndexReport {
    pub chunks: usize,
    pub concepts: usize,
    /// Chunks the online supersession check ran for.
    pub checked: usize,
    pub new_records: usize,
    pub records: usize,
    pub confirmed: usize,
    /// The corrections detector that ran: 1 (A3) or 2 (A5's detector v2, `--cube-corr a5`).
    pub detector: u32,
    pub bytes: u64,
    pub elapsed_ms: u64,
}

/// Notice when reconciliation is this far behind (§5.2).
const LAG_NOTICE: usize = 2000;

fn cube_err(e: CubeFileError) -> AppError {
    AppError::InvalidInput(e.to_string())
}

fn retrieve_err(store: &KnowledgeStore, e: RetrieveError) -> AppError {
    match e {
        RetrieveError::Embed(error) => embedder_error(store.embedder_id(), error),
        other => AppError::Retrieve(other),
    }
}

impl Sage {
    /// The online supersession check (§5.3, §18.3; detector v2: §20.3) for `rows` of `store`.
    fn cube_online_check(
        &self,
        store: &KnowledgeStore,
        idx: &ConceptIndex,
        rows: &[usize],
        detector: Detector,
    ) -> Result<Vec<Record>, AppError> {
        if rows.is_empty() || store.is_empty() {
            return Ok(vec![]);
        }
        let embedder = self.embedder(store.embedder_id())?;
        let reranker = self.reranker();
        let mut retriever = Retriever::new(store, Some(embedder.as_ref()))?;
        if let Some(r) = reranker.as_deref() {
            retriever = retriever.with_reranker(r);
        }
        let ro = RetrieveOptions { top_k: correct::PLAIN_CANDIDATES, ..RetrieveOptions::default() };
        let mut failure: Option<RetrieveError> = None;
        let mut plain = |row: usize| -> Vec<u64> {
            match retriever.retrieve(&store.chunks()[row].text, &ro) {
                Ok(r) => r.hits.iter().map(|h| h.chunk_id).collect(),
                Err(e) => {
                    failure.get_or_insert(e);
                    vec![]
                }
            }
        };
        let check = match detector {
            Detector::V1 => Check::V1,
            Detector::V2 => Check::V2(embedder.as_ref()),
        };
        let recs = correct::online_check(store, idx, rows, &mut plain, check);
        if let Some(e) = failure {
            return Err(retrieve_err(store, e));
        }
        recs.map_err(|error| embedder_error(store.embedder_id(), error))
    }

    /// Bring `cube.index.bin` up to date with the store, under the store's write lock: rebuild
    /// the concept index, run the online check for every chunk the file hasn't seen, keep the
    /// records whose chunks are still live, save atomically. `detector`: the check's detector
    /// (`--cube-corr`); `None` runs the one recorded in the file (v1 without one).
    pub fn cube_index_update(&mut self, detector: Option<Detector>) -> Result<IndexReport, AppError> {
        let t = Instant::now();
        let (lock, loaded) = self.begin_write()?;
        let Some(loaded) = loaded else {
            drop(lock);
            return Ok(IndexReport::default());
        };
        let report = {
            let store = &loaded.store;
            let prev = index::read_index(&self.home, store).map_err(cube_err)?;
            let detector = detector.unwrap_or_else(|| prev.as_ref().map(|p| p.detector).unwrap_or_default());
            let idx = ConceptIndex::build(store);
            let lag: Vec<usize> = match &prev {
                Some(p) => p.lag_rows(store),
                None => (0..store.len()).collect(),
            };
            let live = |id: u64| store.row_of(id).is_some();
            let mut supp: Vec<Record> =
                prev.map(|p| p.supp).unwrap_or_default().into_iter().filter(|r| live(r.old) && live(r.new)).collect();
            let fresh = self.cube_online_check(store, &idx, &lag, detector)?;
            let new_records = fresh.len();
            for r in fresh {
                if !supp.iter().any(|x| x.old == r.old && x.new == r.new) {
                    supp.push(r);
                }
            }
            supp.sort_by_key(|r| (r.new, r.old));
            let bytes = index::write_index(&self.home, store, &idx, &supp, detector).map_err(cube_err)?;
            IndexReport {
                chunks: store.len(),
                concepts: idx.concepts.len(),
                checked: lag.len(),
                new_records,
                records: supp.len(),
                confirmed: supp.iter().filter(|r| r.status == Status::Confirmed).count(),
                detector: detector.version(),
                bytes,
                elapsed_ms: t.elapsed().as_millis() as u64,
            }
        };
        self.store = OnceLock::from(Ok(Some(loaded)));
        drop(lock);
        Ok(report)
    }

    /// `sage learn --cube [--cube-corr a3|a5]`: learn, then update the fast layer (§5.2) with the
    /// online check of `detector`.
    pub fn learn_cube(
        &mut self,
        paths: &[std::path::PathBuf],
        opts: &LearnOptions,
        detector: Detector,
    ) -> Result<(LearnReport, IndexReport), AppError> {
        let r = self.learn_with(paths, opts, false)?;
        let i = self.cube_index_update(Some(detector))?;
        Ok((r, i))
    }

    /// `sage remember --cube [--cube-corr a3|a5]`.
    pub fn remember_cube(&mut self, text: &str, important: bool, detector: Detector) -> Result<(RememberReport, IndexReport), AppError> {
        let r = self.remember_with(text, important, None, false)?;
        let i = self.cube_index_update(Some(detector))?;
        Ok((r, i))
    }

    /// `sage forget --cube` (the detector recorded in `cube.index.bin`).
    pub fn forget_cube(&mut self, arg: &str) -> Result<(ForgetReport, IndexReport), AppError> {
        let r = self.forget_with(arg, false)?;
        let i = self.cube_index_update(None)?;
        Ok((r, i))
    }

    /// Amendment A9 (§A9.5): use this LLM prompt set for the dream's inference calls and LLMQ
    /// (`--infer-prompts`, `--cube-prompts`); `None` (the default) keeps A7's prompts.
    pub fn with_llm_prompts(mut self, prompts: Option<Arc<crate::cube::prompts::PromptSet>>) -> Self {
        self.llm_prompts = prompts;
        self
    }

    /// `sage search --cube` (§6.1, §18.3, §18.6).
    pub fn search_cube(&self, query: &str, opts: &SearchOptions, c: &CubeOptions) -> Result<CubeRetrieval, AppError> {
        if opts.limit == 0 {
            return Err(AppError::InvalidInput("the number of passages to return must be at least 1".into()));
        }
        let Some(loaded) = self.loaded()? else {
            let ph = format!("{:016x}", params_hash(c.gate, Detector::V1));
            let result = RetrievalResult { query: query.to_string(), hits: Vec::new(), confidence: Confidence::None, elapsed_ms: 0 };
            let info = json!({"arm": c.arm.as_str(), "gate": c.gate.as_str(), "dreams": 0, "index_lag": 0, "load_ms": 0,
                              "cube_ms": 0, "params_hash": ph, "judge": "none"});
            return Ok(CubeRetrieval { result, hit_info: vec![], info });
        };
        let store = &loaded.store;
        let embedder = if opts.lexical_only || store.is_empty() { None } else { Some(self.embedder(store.embedder_id())?) };
        let reranker = if embedder.is_some() { self.reranker() } else { None };
        let mut retriever = Retriever::new(store, embedder.as_deref())?;
        if let Some(r) = reranker.as_deref() {
            retriever = retriever.with_reranker(r);
        }
        let ro = RetrieveOptions { top_k: opts.limit, ..RetrieveOptions::default() };
        // The plain retrieval, exactly as `Sage::search` runs it (the query is embedded with
        // the same `embed_query`, so hits and order are the plain ones).
        let t_plain = Instant::now();
        let qemb = match embedder.as_deref() {
            Some(e) if !query.trim().is_empty() => Some(e.embed_query(query).map_err(|error| embedder_error(store.embedder_id(), error))?),
            _ => None,
        };
        let trace = retriever.retrieve_embedded(query, qemb.as_deref(), &ro).map_err(|e| retrieve_err(store, e))?;
        let plain_ms = t_plain.elapsed().as_millis() as u64;
        let plain = trace.result;

        // Load what the arm reads.
        let t_load = Instant::now();
        let idx_file = if c.arm.corrections() || c.arm.bridges() || c.arm.is_a7() {
            index::read_index(&self.home, store).map_err(cube_err)?
        } else {
            None
        };
        // The detector in force: the one recorded in cube.index.bin (a reconciliation runs it).
        let detector = idx_file.as_ref().map(|f| f.detector).unwrap_or_default();
        let ph = if c.arm.is_a7() {
            // A7's arms: the gate's hash followed by A7's recall parameters.
            let base = format!(
                "{:016x};{}",
                params_hash(c.gate, detector),
                a7infer::recall_params_string(c.arm.as_str(), self.llm_prompts.as_deref())
            );
            format!("{:016x}", crate::corrections::text::fnv64(base.as_bytes()))
        } else {
            format!("{:016x}", params_hash(c.gate, detector))
        };
        let cube = dream::load_cube(&self.home, store).map_err(cube_err)?;
        let lazy = LazyIndex::new(|| match idx_file.as_ref().and_then(|f| f.index(store)) {
            Some(Ok(i)) => i,
            _ => ConceptIndex::build(store),
        });
        let lag_rows: Vec<usize> = match &idx_file {
            Some(f) => f.lag_rows(store),
            None => (0..store.len()).collect(),
        };
        let mut records: Vec<Record> = vec![];
        let mut reconciled = 0usize;
        if c.arm.corrections() {
            records.extend(idx_file.as_ref().map(|f| f.supp.clone()).unwrap_or_default());
            if !lag_rows.is_empty() && plain.confidence != Confidence::None {
                if lag_rows.len() > LAG_NOTICE {
                    self.notice(&format!("the cube index is {} chunks behind; run `sage learn --cube` on them", lag_rows.len()));
                }
                let mut rows = lag_rows.clone();
                rows.sort_by_key(|&r| store.chunks()[r].id);
                rows.truncate(correct::RECONCILE_LIMIT);
                reconciled = rows.len();
                let fresh = self.cube_online_check(store, lazy.get(), &rows, detector)?;
                records.extend(fresh);
            }
            if let Some(cb) = &cube {
                records.extend(cb.cont.iter().cloned());
            }
        }
        let load_ms = t_load.elapsed().as_millis() as u64;

        let qn: Option<Vec<f32>> = qemb.map(|mut q| {
            l2_normalize(&mut q);
            q
        });
        let inputs = Inputs {
            store,
            lexical: retriever.lexical_index(),
            reranker: reranker.as_deref(),
            query,
            qn: qn.as_deref(),
            k: opts.limit,
            records: &records,
            bridges: cube.as_ref().map(|cb| &cb.bridges),
            index: &lazy,
        };
        // A7: the inference memories, and LLMQ's LLM (made on first use) and second retrieval.
        let make_llm = || crate::cube::llm::from_config(&self.config.llm).map_err(|e| e.to_string());
        let retrieve_q2 = |q2: &str| -> Result<RetrievalResult, String> {
            let e = match embedder.as_deref() {
                Some(e) => Some(e.embed_query(q2).map_err(|e| e.to_string())?),
                None => None,
            };
            retriever.retrieve_embedded(q2, e.as_deref(), &ro).map(|t| t.result).map_err(|e| e.to_string())
        };
        let a7 = A7Inputs {
            inferences: if c.arm.infer() { cube.as_ref().map(|cb| &cb.inferences) } else { None },
            llmq: if c.arm.llmq() {
                Some(Llmq { llm: &make_llm, retrieve: &retrieve_q2, prompts: self.llm_prompts.as_deref() })
            } else {
                None
            },
        };
        let index_ms_before = lazy.ms.get();
        let t_cube = Instant::now();
        let out = recall::recall_with(&inputs, &a7, plain, c);
        let lazy_ms = if lazy.ms.get() != index_ms_before { lazy.ms.get() } else { 0 };
        let cube_ms = (t_cube.elapsed().as_millis() as u64).saturating_sub(lazy_ms);
        let mut result = out.result;
        result.elapsed_ms = plain_ms + cube_ms;
        let mut info = out.info;
        info["cube_ms"] = json!(cube_ms);
        info["load_ms"] = json!(load_ms + lazy_ms);
        info["dreams"] = json!(cube.as_ref().map(|cb| cb.header.dreams).unwrap_or(0));
        info["keys"] = json!(cube.as_ref().map(|cb| cb.bridges.keys.len()).unwrap_or(0));
        if c.arm.infer() {
            info["inferences"] = json!(cube.as_ref().map(|cb| cb.inferences.mems.len()).unwrap_or(0));
        }
        info["index_lag"] = json!(lag_rows.len());
        info["reconciled"] = json!(reconciled);
        info["detector"] = json!(detector.version());
        info["params_hash"] = json!(ph);
        if let (true, Some(p)) = (c.arm.is_a7(), self.llm_prompts.as_deref()) {
            info["prompt_set"] = json!({"id": p.id, "sha256": p.sha256});
        }
        Ok(CubeRetrieval { result, hit_info: out.hit_info, info })
    }

    /// `sage ask --cube`: retrieve with the cube, then answer exactly as [`Sage::ask`] does.
    pub fn ask_cube(&self, question: &str, opts: &AskOptions, c: &CubeOptions) -> Result<(Answer, CubeRetrieval), AppError> {
        if opts.top_k == 0 {
            return Err(AppError::InvalidInput("the number of passages to answer from must be at least 1".into()));
        }
        let mut r = self.search_cube(question, &SearchOptions { limit: opts.top_k, lexical_only: opts.lexical_only }, c)?;
        let retrieval = &r.result;
        let answerable = retrieval.confidence != Confidence::None && !retrieval.hits.is_empty();
        let engine = if opts.no_llm || !answerable { None } else { answer::select_engine(&self.config.llm)? };
        if let Some(e) = engine.as_deref() {
            if let Some(n) = answer::remote_notice_for(&self.config.llm, e) {
                self.notice(&n);
            }
        }
        let mut aopts = AnswerOptions::from_llm_config(&self.config.llm);
        aopts.max_sources = opts.top_k.max(1);
        let a = if c.arm.infer() {
            // A7 §A7.4: the note, when a memory acted and both its chunks are numbered sources.
            let acted = &r.info["inference"]["acted"];
            let note = match (acted["a"].as_u64(), acted["b"].as_u64(), acted["statement"].as_str()) {
                (Some(a), Some(b), Some(s)) => Some(answer::InferenceNote { a, b, statement: s.to_string() }),
                _ => None,
            };
            let (a, outcome) = answer::answer_with_inference(question, retrieval, engine.as_deref(), &aopts, note.as_ref())?;
            r.info["inference"]["note"] = json!(outcome);
            a
        } else {
            answer::answer(question, retrieval, engine.as_deref(), &aopts)?
        };
        if opts.record_access && !a.is_abstained() && !a.citations.is_empty() {
            if let Err(e) = self.record_access(&a) {
                self.notice(&format!("warning: could not record which passages were used: {e}"));
            }
        }
        Ok((a, r))
    }

    /// `sage dream` (A3, §18.4). Never takes the store's write lock; leaves `knowledge.bin`
    /// untouched. An empty data directory is "nothing to do", not an error.
    pub fn dream_cube(&self, o: &DreamOptions) -> Result<Value, AppError> {
        let Some(store) = self.store()? else {
            return Ok(json!({"dream": null, "store": {"chunks": 0, "sources": 0},
                             "digest": ["Nothing learned yet: nothing to dream about."]}));
        };
        if store.is_empty() {
            return Ok(json!({"dream": null, "store": {"chunks": 0, "sources": store.sources().len()},
                             "digest": ["Nothing learned yet: nothing to dream about."]}));
        }
        let embedder = self.embedder(store.embedder_id())?;
        let llm = if o.llm && o.llm_verify { answer::select_engine(&self.config.llm)? } else { None };
        // A7 (`--llm --infer`): the LLM [llm] configures, and the reranker for DI's diagnostics.
        let a7llm = if o.infer {
            if !o.llm {
                return Err(AppError::InvalidInput("--infer needs --llm".into()));
            }
            Some(crate::cube::llm::from_config(&self.config.llm)?.ok_or_else(|| {
                AppError::InvalidInput("--infer needs an LLM: set [llm] provider = \"ollama\" and model in config.toml".into())
            })?)
        } else {
            None
        };
        let reranker = if o.infer { self.reranker() } else { None };
        if self.llm_prompts.is_some() && !o.infer {
            return Err(AppError::InvalidInput("a prompt set (--infer-prompts) needs --infer".into()));
        }
        let a7 = a7llm.as_deref().map(|l| dream::A7Dream { llm: l, reranker: reranker.as_deref(), prompts: self.llm_prompts.as_deref() });
        dream::dream_with(&self.home, store, embedder.as_ref(), llm.as_deref(), a7, o).map_err(|e| AppError::InvalidInput(e.to_string()))
    }

    /// `sage cube inferences [--json] [--text]` (A7 §A7.3, read-only): every inference memory in
    /// `cube.bin` with its statement, both chunks and their sources, the route and the group
    /// (the display form of its concept in the store's concept index); `text` adds both
    /// passages as the LLM read them. Opens no lock and writes nothing.
    pub fn cube_inferences(&self, text: bool) -> Result<Value, AppError> {
        let Some(store) = self.store()? else {
            return Ok(json!({"cube": null, "inferences": []}));
        };
        let cube = dream::load_cube(&self.home, store).map_err(cube_err)?;
        let Some(cube) = cube else { return Ok(json!({"cube": null, "inferences": []})) };
        let idx = if cube.inferences.mems.iter().any(|m| m.group.is_some()) { Some(ConceptIndex::build(store)) } else { None };
        let source = |id: u64| store.chunk(id).map(|c| json!(c.source)).unwrap_or(Value::Null);
        let mut out = vec![];
        for m in &cube.inferences.mems {
            let group = m.group.and_then(|g| idx.as_ref().filter(|i| (g as usize) < i.concepts.len()).map(|i| i.concept(g).display.clone()));
            let mut v = json!({
                "id": m.id,
                "statement": m.statement,
                "a": m.a,
                "b": m.b,
                "a_source": source(m.a),
                "b_source": source(m.b),
                "route": Route::from_u8(m.route).map(Route::as_str),
                "group": group,
                "live": store.row_of(m.a).is_some() && store.row_of(m.b).is_some(),
            });
            if text {
                v["a_passage"] = json!(render_passage(store, m.a));
                v["b_passage"] = json!(render_passage(store, m.b));
            }
            out.push(v);
        }
        Ok(json!({
            "cube": {"dreams": cube.header.dreams, "bytes": cube.bytes, "pairs_cached": cube.pair_cache.as_ref().map(|c| c.pairs.len())},
            "inferences": out,
        }))
    }

    /// `sage cube review --json` (read-only; §10.2 lists `cube review`, here without
    /// `--accept`/`--reject`): every supersession record in `cube.index.bin` (`SUPP`, online) and
    /// `cube.bin` (`CONT`, the dream's), with both chunks' sources and sentence spans, the type,
    /// the detector, the cue and its position, and the cosine; `text` adds the two sentences.
    /// Opens no lock and writes nothing.
    pub fn cube_review(&self, text: bool) -> Result<Value, AppError> {
        let Some(store) = self.store()? else {
            return Ok(json!({"index": null, "cube": null, "records": [], "confirmed": 0, "suspect": 0}));
        };
        let idx = index::read_index(&self.home, store).map_err(cube_err)?;
        let cube = dream::load_cube(&self.home, store).map_err(cube_err)?;
        let sentence = |id: u64, span: (u32, u32)| -> Value {
            store
                .chunk(id)
                .and_then(|c| c.text.get(span.0 as usize..(span.0 + span.1) as usize))
                .map(|t| json!(t))
                .unwrap_or(Value::Null)
        };
        let source = |id: u64| store.chunk(id).map(|c| json!(c.source)).unwrap_or(Value::Null);
        let mut records = vec![];
        let mut add = |section: &str, recs: &[Record]| {
            for r in recs {
                let mut v = json!({
                    "section": section,
                    "status": r.status,
                    "origin": r.origin,
                    "detector": r.detector,
                    "vtype": r.vtype,
                    "old": r.old,
                    "new": r.new,
                    "old_source": source(r.old),
                    "new_source": source(r.new),
                    "old_span": [r.old_span.0, r.old_span.1],
                    "new_span": [r.new_span.0, r.new_span.1],
                    "concept": r.concept,
                    "cue": r.cue,
                    "cue_pos": r.cue_pos,
                    "cosine": r.cosine,
                    "new_learned_at": r.new_learned_at,
                    "live": store.row_of(r.old).is_some() && store.row_of(r.new).is_some(),
                });
                if text {
                    v["old_sentence"] = sentence(r.old, r.old_span);
                    v["new_sentence"] = sentence(r.new, r.new_span);
                }
                records.push(v);
            }
        };
        if let Some(f) = &idx {
            add("SUPP", &f.supp);
        }
        if let Some(c) = &cube {
            add("CONT", &c.cont);
        }
        let live: Vec<&Value> = records.iter().filter(|v| v["live"] == true).collect();
        let confirmed = live.iter().filter(|v| v["status"] == "confirmed").count();
        let suspect = live.len() - confirmed;
        Ok(json!({
            "index": idx.as_ref().map(|f| json!({"detector": f.detector.version(), "records": f.supp.len(), "bytes": f.bytes})),
            "cube": cube.as_ref().map(|c| json!({"detector": c.detector.version(), "records": c.cont.len(), "dreams": c.header.dreams, "bytes": c.bytes})),
            "confirmed": confirmed,
            "suspect": suspect,
            "records": records,
        }))
    }

    /// `"cube"` in `sage status --json` (§10.2): file sizes and the last dream, read without
    /// opening `cube.bin` or `cube.index.bin`.
    pub fn cube_status(&self) -> Value {
        let size = |n: &str| std::fs::metadata(self.home.join(n)).map(|m| m.len()).ok();
        let last: Option<Value> = std::fs::read_to_string(self.home.join(DREAMS_LOG))
            .ok()
            .and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty()).and_then(|l| serde_json::from_str(l).ok()));
        json!({
            "index": {"bytes": size(INDEX_FILE)},
            "bytes": size(CUBE_FILE),
            "dreams": last.as_ref().and_then(|v| v.get("dream").cloned()).unwrap_or(json!(0)),
            "last_bridges": last.as_ref().and_then(|v| v.pointer("/bridges/made").cloned()),
            "last_set_hash": last.as_ref().and_then(|v| v.pointer("/bridges/set_hash").cloned()),
        })
    }
}

/// `sage search --cube --json`: the plain search object (a superset, so the harness keeps
/// working) with `chunk_id` and `rerank_score` on every hit, `via` on an inserted hit,
/// `superseded_by` on a superseded one, and the `cube` object.
pub fn cube_search_json(r: &CubeRetrieval) -> Value {
    let mut v = search_json(&r.result);
    if let Some(hits) = v.get_mut("hits").and_then(Value::as_array_mut) {
        for (i, h) in hits.iter_mut().enumerate() {
            let src = &r.result.hits[i];
            h["chunk_id"] = json!(src.chunk_id);
            h["rerank_score"] = json!(src.rerank_score);
            if let Some(c) = r.hit_info.get(i) {
                if let Some(via) = &c.via {
                    h["via"] = via.clone();
                }
                if let Some(by) = c.superseded_by {
                    h["superseded_by"] = json!(by);
                }
            }
        }
    }
    v["cube"] = r.info.clone();
    v
}

/// `sage ask --cube --json`: the plain ask object with the cube search object as `retrieval`.
pub fn cube_ask_json(question: &str, a: &Answer, r: &CubeRetrieval) -> Value {
    let mut v = ask_json(question, a, &r.result);
    v["retrieval"] = cube_search_json(r);
    v
}

#[cfg(test)]
mod tests;
