//! fastembed (ONNX Runtime) embedders: BGE-small-en-v1.5 and the legacy all-MiniLM-L6-v2.
//!
//! Models are loaded through fastembed's user-defined-model API from files SAGE fetches
//! itself (or, with `--features bundled-models`, from bytes compiled into the binary). Every
//! setting that decides the vectors comes from fastembed's own tables for the matching
//! built-in [`EmbeddingModel`]: the HuggingFace repo and ONNX file
//! ([`TextEmbedding::get_model_info`]), pooling ([`TextEmbedding::get_default_pooling_method`]),
//! quantization mode ([`TextEmbedding::get_quantization_mode`]) and fastembed's default
//! `max_length` (512, capped by the tokenizer's `model_max_length`). So the vectors are the
//! ones `TextEmbedding::try_new(InitOptions::new(model))` produces (the ignored tests below
//! check this bit for bit).
//!
//! Why not call `TextEmbedding::try_new` directly: fastembed downloads into `$HF_HOME`
//! whenever that variable is set, ignoring the cache dir it is given, and tracks the moving
//! `main` revision. SAGE keeps model files under [`paths::fastembed_cache_dir`] and pins each
//! repo to a commit, so a downloaded model is byte-identical to the bundled one and
//! [`is_cached`] can answer "is it on disk?" without touching the network.

use super::{EmbedError, Embedder};
use crate::paths;
use fastembed::{
    EmbeddingModel, InitOptionsUserDefined, TextEmbedding, TokenizerFiles,
    UserDefinedEmbeddingModel,
};
use hf_hub::{api::sync::ApiBuilder, Cache, Repo, RepoType};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// What SAGE needs to know about one fastembed model beyond fastembed's own tables.
pub(crate) struct FastSpec {
    /// Stable SAGE id (persisted in store headers).
    pub id: &'static str,
    /// The fastembed built-in model whose files, pooling and quantization mode are used.
    pub model: EmbeddingModel,
    /// HuggingFace commit the files are pinned to (the same files `scripts/fetch-models.sh`
    /// bundles).
    pub revision: &'static str,
    pub dim: usize,
    /// Tokens the model sees: fastembed truncates at min(512, tokenizer `model_max_length`).
    pub max_tokens: usize,
    pub query_prefix: &'static str,
    pub document_prefix: &'static str,
    /// Approximate download size (ONNX model + tokenizer files), in MB (10^6 bytes).
    pub approx_download_mb: u32,
    pub description: &'static str,
}

/// BGE's instruction for short retrieval queries (none for passages).
pub const BGE_QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";

pub(crate) static SPECS: &[FastSpec] = &[
    FastSpec {
        id: super::BGE_SMALL,
        model: EmbeddingModel::BGESmallENV15,
        revision: "ea104dacec62c0de699686887e3f920caeb4f3e3",
        dim: 384,
        max_tokens: 512,
        query_prefix: BGE_QUERY_PREFIX,
        document_prefix: "",
        approx_download_mb: 134,
        description: "BAAI bge-small-en-v1.5, fp32 ONNX (Xenova/bge-small-en-v1.5). \
                      384-dim, 512-token window. The default.",
    },
    FastSpec {
        id: super::LEGACY_MINILM,
        model: EmbeddingModel::AllMiniLML6V2,
        revision: "d13954661f83248295ba75c1ed411eef3b7b936e",
        dim: 384,
        max_tokens: 256,
        query_prefix: "",
        document_prefix: "",
        approx_download_mb: 91,
        description: "sentence-transformers all-MiniLM-L6-v2 (Qdrant/all-MiniLM-L6-v2-onnx), \
                      as used by SAGE v0.6. 384-dim, 256-token window. For v0.6 stores.",
    },
];

/// The tokenizer files fastembed reads, in [`TokenizerFiles`] field order.
pub(crate) const TOKENIZER_FILES: [&str; 4] = [
    "tokenizer.json",
    "config.json",
    "special_tokens_map.json",
    "tokenizer_config.json",
];

/// Batching: texts are grouped by token length and each group is one ONNX run (since v0.8 a
/// few runs go at once, [`super::run_pool`]; each also uses ONNX Runtime's intra-op threads). A
/// group may hold at most `MAX_BATCH` texts and at most `ATTENTION_BUDGET` = batch × (longest
/// sequence)², the size of one attention map per head. Measured with BGE-small on a 24-thread
/// i7-13700KF: 200-word passages (~370 tokens) ran 2–4× faster one per run than in batches
/// of 4–32 (whose attention maps no longer fit in cache), while one-sentence texts ran 3–4×
/// faster in batches of 32 than one by one. With this budget texts over 256 tokens run
/// alone, 128-token texts in eights, sentences in 32s. It also bounds memory. A text's
/// vector doesn't depend on its batch (checked bit for bit in the tests), so grouping may
/// reorder freely.
const MAX_BATCH: usize = 32;
const ATTENTION_BUDGET: usize = 2 * 256 * 256;

/// Group text indices into ONNX runs (see [`MAX_BATCH`]); `lens` are token counts.
fn plan_batches(lens: &[usize]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..lens.len()).collect();
    order.sort_by_key(|&i| lens[i]);
    let mut batches = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for i in order {
        // Ascending order: this text is the longest in the batch if it joins.
        let l = lens[i].max(1);
        let full = current.len() == MAX_BATCH || (current.len() + 1) * l * l > ATTENTION_BUDGET;
        if !current.is_empty() && full {
            batches.push(std::mem::take(&mut current));
        }
        current.push(i);
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

pub(crate) fn spec(id: &str) -> Option<&'static FastSpec> {
    SPECS.iter().find(|s| s.id == id)
}

fn unavailable(spec: &FastSpec, reason: impl Into<String>) -> EmbedError {
    EmbedError::Unavailable {
        id: spec.id.to_string(),
        reason: reason.into(),
    }
}

fn hf_repo(spec: &FastSpec) -> Result<(Repo, String), EmbedError> {
    let info = TextEmbedding::get_model_info(&spec.model)
        .map_err(|e| unavailable(spec, format!("fastembed doesn't know this model: {e}")))?;
    if !info.additional_files.is_empty() {
        // External-data ONNX files can't be loaded from memory; none of SAGE's models have any.
        return Err(unavailable(
            spec,
            format!(
                "model needs extra files {:?}, which SAGE can't load",
                info.additional_files
            ),
        ));
    }
    Ok((
        Repo::with_revision(
            info.model_code.clone(),
            RepoType::Model,
            spec.revision.to_string(),
        ),
        info.model_file.clone(),
    ))
}

/// On-disk locations of one model's files.
struct ModelFiles {
    onnx: PathBuf,
    tokenizer: [PathBuf; 4],
}

/// The pinned commit's files in an hf-hub cache (`<repo folder>/snapshots/<commit>/<file>`),
/// if all are present. Looks at the snapshot directly rather than through `refs/`, so a
/// snapshot of the same commit fetched through `refs/main` (fastembed's own download) counts.
fn cached_files(spec: &FastSpec, cache_dir: &Path) -> Option<ModelFiles> {
    let (repo, model_file) = hf_repo(spec).ok()?;
    let snapshot = cache_dir
        .join(repo.folder_name())
        .join("snapshots")
        .join(spec.revision);
    let file = |name: &str| {
        let p = snapshot.join(name);
        p.is_file().then_some(p) // follows the blob symlink; a dangling link doesn't count
    };
    let [a, b, c, d] = TOKENIZER_FILES;
    Some(ModelFiles {
        onnx: file(&model_file)?,
        tokenizer: [file(a)?, file(b)?, file(c)?, file(d)?],
    })
}

/// Whether all of the model's files are already in [`paths::fastembed_cache_dir`].
/// Reads the filesystem only.
pub(crate) fn is_cached(spec: &FastSpec) -> bool {
    cached_files(spec, &paths::fastembed_cache_dir()).is_some()
}

fn download_files(spec: &FastSpec, cache_dir: &Path) -> Result<ModelFiles, EmbedError> {
    let (repo, model_file) = hf_repo(spec)?;
    paths::ensure_dir(cache_dir)
        .map_err(|e| unavailable(spec, format!("can't create {}: {e}", cache_dir.display())))?;
    eprintln!(
        "Downloading embedding model {} (~{} MB, one time) into {}",
        spec.id,
        spec.approx_download_mb,
        cache_dir.display()
    );
    // `from_cache` (not `new`/`from_env`): no reads of ~/.cache/huggingface or $HF_HOME.
    let mut builder =
        ApiBuilder::from_cache(Cache::new(cache_dir.to_path_buf())).with_progress(true);
    if let Some(endpoint) = std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        builder = builder.with_endpoint(endpoint); // mirrors, as fastembed honours it
    }
    let api = builder
        .build()
        .map_err(|e| unavailable(spec, format!("can't set up the model download: {e}")))?;
    let api_repo = api.repo(repo);
    let get = |file: &str| {
        api_repo.get(file).map_err(|e| {
            unavailable(
                spec,
                format!(
                    "downloading {} failed: {e}. Check the network connection (or HF_ENDPOINT) and try again",
                    api_repo.url(file)
                ),
            )
        })
    };
    let onnx = get(&model_file)?;
    let [a, b, c, d] = TOKENIZER_FILES;
    let tokenizer = [get(a)?, get(b)?, get(c)?, get(d)?];
    Ok(ModelFiles { onnx, tokenizer })
}

/// Build a fastembed model from raw file bytes, with the pooling and quantization mode
/// fastembed uses for the built-in `spec.model`.
pub(crate) fn build_model(
    spec: &FastSpec,
    onnx: Vec<u8>,
    tokenizer: TokenizerFiles,
) -> Result<TextEmbedding, EmbedError> {
    let mut user = UserDefinedEmbeddingModel::new(onnx, tokenizer)
        .with_quantization(TextEmbedding::get_quantization_mode(&spec.model));
    if let Some(pooling) = TextEmbedding::get_default_pooling_method(&spec.model) {
        user = user.with_pooling(pooling);
    }
    // `InitOptionsUserDefined::new()` carries fastembed's default max_length (512), the same
    // value `InitOptions::new(model)` uses.
    TextEmbedding::try_new_from_user_defined(user, InitOptionsUserDefined::new())
        .map_err(|e| unavailable(spec, format!("loading the ONNX model failed: {e:#}")))
}

fn load_from_disk(spec: &FastSpec) -> Result<TextEmbedding, EmbedError> {
    let dir = paths::fastembed_cache_dir();
    let files = match cached_files(spec, &dir) {
        Some(f) => f,
        None => download_files(spec, &dir)?,
    };
    let read = |p: &Path| {
        std::fs::read(p).map_err(|e| unavailable(spec, format!("reading {}: {e}", p.display())))
    };
    let [a, b, c, d] = &files.tokenizer;
    let tokenizer = TokenizerFiles {
        tokenizer_file: read(a)?,
        config_file: read(b)?,
        special_tokens_map_file: read(c)?,
        tokenizer_config_file: read(d)?,
    };
    build_model(spec, read(&files.onnx)?, tokenizer)
}

fn load_model(spec: &'static FastSpec) -> Result<TextEmbedding, EmbedError> {
    #[cfg(feature = "bundled-models")]
    if let Some(model) = super::bundled::load(spec) {
        return model;
    }
    load_from_disk(spec)
}

/// Models loaded in this process, by id. Loading happens under the lock, so concurrent
/// first uses of one model load (and download) it once.
static LOADED: OnceLock<Mutex<HashMap<&'static str, Arc<TextEmbedding>>>> = OnceLock::new();

fn shared_model(spec: &'static FastSpec) -> Result<Arc<TextEmbedding>, EmbedError> {
    let map = LOADED.get_or_init(Default::default);
    let mut loaded = map.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(m) = loaded.get(spec.id) {
        return Ok(m.clone());
    }
    let model = Arc::new(load_model(spec)?);
    loaded.insert(spec.id, model.clone());
    Ok(model)
}

/// A fastembed model behind the [`Embedder`] trait. Cheap to create once the model is
/// loaded: every `FastEmbedder` for one id shares a single process-wide model.
pub struct FastEmbedder {
    spec: &'static FastSpec,
    model: Arc<TextEmbedding>,
}

impl FastEmbedder {
    /// Load the model with this id: from the binary when bundled, else from
    /// [`paths::fastembed_cache_dir`], downloading it there first if needed (progress on
    /// stderr). Ids: see [`super::available_embedders`].
    pub fn new(id: &str) -> Result<Self, EmbedError> {
        let spec = spec(id).ok_or_else(|| EmbedError::UnknownEmbedder(id.to_string()))?;
        Ok(Self {
            spec,
            model: shared_model(spec)?,
        })
    }

    /// Like [`FastEmbedder::new`], but with a model of its own (its own ONNX Runtime session
    /// and threads, created on the calling thread) instead of the one this process shares.
    /// The vectors are the same. Costs a second copy of the model in memory.
    pub fn new_private(id: &str) -> Result<Self, EmbedError> {
        let spec = spec(id).ok_or_else(|| EmbedError::UnknownEmbedder(id.to_string()))?;
        Ok(Self {
            spec,
            model: Arc::new(load_model(spec)?),
        })
    }

    /// Number of tokens the model sees for `text` as a document (after truncation, including
    /// the special tokens).
    pub fn token_count(&self, text: &str) -> Result<usize, EmbedError> {
        let text = format!("{}{}", self.spec.document_prefix, text);
        self.model
            .tokenizer
            .encode(text, true)
            .map(|enc| enc.len())
            .map_err(|e| EmbedError::Failed(format!("tokenizing: {e}")))
    }

    fn embed_with_prefix(&self, prefix: &str, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let inputs: Vec<Cow<'_, str>> = texts
            .iter()
            .map(|t| {
                if prefix.is_empty() {
                    Cow::Borrowed(*t)
                } else {
                    Cow::Owned(format!("{prefix}{t}"))
                }
            })
            .collect();
        if inputs.len() <= 1 {
            return self.run(&inputs.iter().map(|s| s.as_ref()).collect::<Vec<_>>());
        }
        let lens: Vec<usize> = inputs
            .iter()
            .map(|t| {
                self.model
                    .tokenizer
                    .encode(t.as_ref(), true)
                    .map(|enc| enc.len())
                    .unwrap_or(self.spec.max_tokens)
            })
            .collect();
        let mut out: Vec<Option<Vec<f32>>> = vec![None; inputs.len()];
        let batches = plan_batches(&lens);
        let run_batch = |batch: &Vec<usize>| -> Result<Vec<Vec<f32>>, EmbedError> {
            let batch_texts: Vec<&str> = batch.iter().map(|&i| inputs[i].as_ref()).collect();
            self.run(&batch_texts)
        };
        // Several runs at once (see [`super::run_pool`]): a vector doesn't depend on its batch or
        // on what else runs, so this gives the same vectors as one run after another. Inside a
        // caller's own pool the runs go one after another (the caller already runs several).
        let results: Vec<Result<Vec<Vec<f32>>, EmbedError>> = if batches.len() > 1 && rayon::current_thread_index().is_none() {
            use rayon::prelude::*;
            super::run_pool().install(|| batches.par_iter().map(run_batch).collect())
        } else {
            batches.iter().map(run_batch).collect()
        };
        for (batch, vs) in batches.into_iter().zip(results) {
            for (i, v) in batch.into_iter().zip(vs?) {
                out[i] = Some(v);
            }
        }
        Ok(out
            .into_iter()
            .map(|v| v.expect("every text is in one batch"))
            .collect())
    }

    /// One ONNX run over `batch`.
    fn run(&self, batch: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        let embs = self
            .model
            .embed(batch.to_vec(), Some(batch.len()))
            .map_err(|e| EmbedError::Failed(format!("{}: {e:#}", self.spec.id)))?;
        if embs.len() != batch.len() || embs.iter().any(|v| v.len() != self.spec.dim) {
            return Err(EmbedError::Failed(format!(
                "{}: model returned {} vectors of unexpected shape for {} texts",
                self.spec.id,
                embs.len(),
                batch.len()
            )));
        }
        // fastembed already L2-normalizes (v / (|v| + 1e-12)); keep its values unchanged so
        // stores written by v0.6 (which stored them as-is) stay bit-compatible.
        Ok(embs)
    }

    /// Fixed-size batches in input order (for measurements).
    #[cfg(test)]
    fn embed_fixed_batches(
        &self,
        texts: &[&str],
        batch_size: usize,
    ) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(batch_size.max(1)) {
            out.extend(self.run(batch)?);
        }
        Ok(out)
    }
}

impl Embedder for FastEmbedder {
    fn id(&self) -> &str {
        self.spec.id
    }

    fn dim(&self) -> usize {
        self.spec.dim
    }

    fn max_tokens(&self) -> usize {
        self.spec.max_tokens
    }

    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.embed_with_prefix(self.spec.document_prefix, texts)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        let mut v = self.embed_with_prefix(self.spec.query_prefix, &[text])?;
        Ok(v.remove(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastembed::Pooling;

    #[test]
    fn specs_agree_with_fastembed_tables() {
        for s in SPECS {
            let info = TextEmbedding::get_model_info(&s.model).unwrap();
            assert_eq!(info.dim, s.dim, "{}", s.id);
            assert!(info.additional_files.is_empty(), "{}", s.id);
            assert_eq!(s.revision.len(), 40, "{}: pin a full commit hash", s.id);
            assert!(
                s.document_prefix.is_empty(),
                "{}: no document prefixes",
                s.id
            );
        }
        let pooling = |id| TextEmbedding::get_default_pooling_method(&spec(id).unwrap().model);
        assert_eq!(pooling(super::super::BGE_SMALL), Some(Pooling::Cls));
        assert_eq!(pooling(super::super::LEGACY_MINILM), Some(Pooling::Mean));
        let quant = |id| TextEmbedding::get_quantization_mode(&spec(id).unwrap().model);
        assert_eq!(
            quant(super::super::BGE_SMALL),
            fastembed::QuantizationMode::None
        );
        assert_eq!(
            quant(super::super::LEGACY_MINILM),
            fastembed::QuantizationMode::None
        );
        // v0.6 compatibility: the legacy id is fastembed's AllMiniLML6V2 with no prefixes.
        let legacy = spec(super::super::LEGACY_MINILM).unwrap();
        assert_eq!(legacy.model, EmbeddingModel::AllMiniLML6V2);
        assert!(legacy.query_prefix.is_empty());
        let bge = spec(super::super::BGE_SMALL).unwrap();
        assert_eq!(bge.model, EmbeddingModel::BGESmallENV15);
        assert_eq!(
            bge.query_prefix,
            "Represent this sentence for searching relevant passages: "
        );
    }

    #[test]
    fn cache_lookup_never_downloads_and_finds_complete_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        let s = spec(super::super::LEGACY_MINILM).unwrap();
        assert!(!is_cached(s));
        assert!(
            !paths::fastembed_cache_dir().exists(),
            "a lookup must not create anything"
        );

        // Lay out hf-hub cache snapshots by hand: <repo folder>/snapshots/<commit>/<files>.
        let (repo, model_file) = hf_repo(s).unwrap();
        assert_eq!(repo.folder_name(), "models--Qdrant--all-MiniLM-L6-v2-onnx");
        let root = paths::fastembed_cache_dir().join(repo.folder_name());
        let write_snapshot = |commit: &str, files: &[&str]| {
            let snap = root.join("snapshots").join(commit);
            std::fs::create_dir_all(&snap).unwrap();
            for f in files {
                std::fs::write(snap.join(f), b"{}").unwrap();
            }
        };
        let all: Vec<&str> = std::iter::once(model_file.as_str())
            .chain(TOKENIZER_FILES)
            .collect();
        // Another commit of the same repo (e.g. a newer `main`) doesn't count.
        write_snapshot("0123456789abcdef0123456789abcdef01234567", &all);
        assert!(!is_cached(s));
        write_snapshot(s.revision, &all[..4]);
        assert!(!is_cached(s), "one tokenizer file still missing");
        write_snapshot(s.revision, &all[4..]);
        assert!(is_cached(s));
        // A dangling blob link (interrupted cleanup) doesn't count.
        #[cfg(unix)]
        {
            let snap = root.join("snapshots").join(s.revision);
            std::fs::remove_file(snap.join(&model_file)).unwrap();
            std::os::unix::fs::symlink("../../blobs/missing", snap.join(&model_file)).unwrap();
            assert!(!is_cached(s));
        }
        assert!(
            !is_cached(spec(super::super::BGE_SMALL).unwrap()),
            "other models unaffected"
        );
    }

    #[test]
    fn batch_plan_covers_every_text_once_within_budget() {
        // 25 sentences (12–31 tokens), 10 passages (365–410), 12 truncated chunks (512), mixed.
        let mut lens = Vec::new();
        for i in 0..47 {
            lens.push(match i % 9 {
                0..=4 if i < 45 => 12 + i % 20,
                5 | 6 if i < 45 => 360 + i,
                _ => 512,
            });
        }
        let batches = plan_batches(&lens);
        let mut seen: Vec<usize> = batches.iter().flatten().copied().collect();
        seen.sort_unstable();
        assert_eq!(
            seen,
            (0..lens.len()).collect::<Vec<_>>(),
            "each text exactly once"
        );
        for b in &batches {
            let longest = b.iter().map(|&i| lens[i]).max().unwrap();
            assert!(b.len() <= MAX_BATCH);
            assert!(
                b.len() == 1 || b.len() * longest * longest <= ATTENTION_BUDGET,
                "{b:?}"
            );
        }
        // Long texts run alone; short ones share runs.
        for b in &batches {
            if b.iter().any(|&i| lens[i] > 256) {
                assert_eq!(b.len(), 1, "a long text shares a run: {b:?}");
            }
        }
        let sizes = |lens: &[usize]| plan_batches(lens).iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(sizes(&[300; 3]), vec![1, 1, 1]);
        assert_eq!(sizes(&[256; 3]), vec![2, 1]);
        assert_eq!(sizes(&[128; 16]), vec![8, 8]);
        assert_eq!(sizes(&[64; 40]), vec![32, 8]);
        let short_runs = batches.iter().filter(|b| lens[b[0]] < 40).count();
        let short_texts = lens.iter().filter(|&&l| l < 40).count();
        assert!(
            short_runs * 8 <= short_texts,
            "{short_runs} runs for {short_texts} short texts"
        );

        assert!(plan_batches(&[]).is_empty());
        assert_eq!(
            plan_batches(&[0, 0]),
            vec![vec![0, 1]],
            "empty texts still get embedded"
        );
        assert_eq!(
            plan_batches(&[5; 70]).len(),
            3,
            "MAX_BATCH caps short batches"
        );
    }

    #[test]
    fn unknown_fastembed_id_is_rejected_without_loading() {
        match FastEmbedder::new("fastembed:does-not-exist") {
            Err(EmbedError::UnknownEmbedder(id)) => assert_eq!(id, "fastembed:does-not-exist"),
            Err(e) => panic!("expected UnknownEmbedder, got {e}"),
            Ok(_) => panic!("expected UnknownEmbedder, got an embedder"),
        }
    }
}

/// Model-backed checks. They download ~450 MB on the first run (SAGE's copies plus
/// fastembed's own, for comparison) into a persistent directory under the OS temp dir,
/// shared between runs; nothing outside the temp dir is touched:
/// `cargo test --lib embed:: -- --ignored --nocapture`. Throughput numbers need `--release`.
#[cfg(test)]
pub(crate) mod model_tests {
    use super::*;
    use crate::embed::testdata::{passages_200_words, SENTENCE_PAIRS};
    use crate::embed::{BGE_SMALL, LEGACY_MINILM};
    use std::time::Instant;

    /// Data dir for model tests: a fixed path in the temp dir so models download once.
    pub(crate) fn model_test_home() -> PathBuf {
        std::env::temp_dir().join("sage-embed-model-tests")
    }

    fn cos(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    fn norm(v: &[f32]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>().sqrt()
    }

    fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    }

    /// Reference vectors straight from fastembed's own `TextEmbedding::try_new` (the v0.6
    /// code path), cached in a separate directory.
    fn fastembed_builtin(model: EmbeddingModel) -> TextEmbedding {
        assert!(
            std::env::var_os("HF_HOME").is_none(),
            "unset HF_HOME: fastembed would download into it"
        );
        let dir = model_test_home().join("fastembed-builtin");
        TextEmbedding::try_new(
            fastembed::InitOptions::new(model)
                .with_cache_dir(dir)
                .with_show_download_progress(true),
        )
        .expect("fastembed built-in model")
    }

    fn reference_texts() -> Vec<String> {
        let mut texts: Vec<String> = SENTENCE_PAIRS
            .iter()
            .take(10)
            .flat_map(|(a, b, _)| [a.to_string(), b.to_string()])
            .collect();
        texts.push(String::new());
        // Longer than every window, so truncation is part of the comparison.
        texts.push(passages_200_words(4).join(" "));
        texts.extend(passages_200_words(3));
        texts
    }

    #[test]
    #[ignore = "needs network: downloads the fastembed models (~450 MB)"]
    fn matches_fastembed_builtin_bit_for_bit() {
        // Proves the SAGE loading path (pinned files + user-defined model) is the v0.6 path:
        // `TextEmbedding::try_new(InitOptions::new(model))`, default options, no prefixes.
        let _home = crate::paths::HomeGuard::new(model_test_home());
        let texts = reference_texts();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        for s in SPECS {
            let ours = FastEmbedder::new(s.id).unwrap();
            let theirs = fastembed_builtin(s.model.clone());
            // SAGE groups by length; fastembed's default batch (256) puts all 25 texts in one run.
            let a = ours.embed_documents(&refs).unwrap();
            let b = theirs.embed(refs.clone(), None).unwrap();
            assert_eq!(
                a, b,
                "{}: SAGE's vectors differ from fastembed's built-in model",
                s.id
            );

            // v0.6 mostly embedded one text at a time (`embed(vec![text], None)`); batching
            // pads to the longest text, which could in principle move the last bits.
            let mut worst = 0.0f32;
            for (t, v) in refs.iter().zip(&a) {
                let single = theirs.embed(vec![*t], None).unwrap().remove(0);
                worst = worst.max(max_abs_diff(v, &single));
            }
            eprintln!(
                "{}: identical to fastembed's built-in model on {} texts; batched vs one-at-a-time max |diff| = {worst:.2e}",
                s.id,
                refs.len()
            );
            assert!(
                worst < 1e-4,
                "{}: batching changed vectors by {worst}",
                s.id
            );
        }
    }

    #[test]
    #[ignore = "needs network: downloads the fastembed models (~225 MB)"]
    fn outputs_are_normalized_and_windows_are_real() {
        let _home = crate::paths::HomeGuard::new(model_test_home());
        let long = "word ".repeat(3000);
        for s in SPECS {
            let e = FastEmbedder::new(s.id).unwrap();
            assert!(is_cached(s) || cfg!(feature = "bundled-models"));
            let docs = e.embed_documents(&["hello world", "", &long]).unwrap();
            let q = e.embed_query("what is the port?").unwrap();
            for v in docs.iter().chain(std::iter::once(&q)) {
                assert_eq!(v.len(), s.dim);
                assert!((norm(v) - 1.0).abs() < 1e-5, "{}: norm {}", s.id, norm(v));
            }
            // The tokenizer truncates exactly at the advertised window.
            assert_eq!(e.token_count(&long).unwrap(), s.max_tokens, "{}", s.id);
            assert!(e.token_count("hello world").unwrap() < 10);
            // Text past the window is invisible to the model; text inside it is not.
            let past = format!("{long} completely different trailing words about volcanoes");
            let inside = format!("volcanoes erupt {long}");
            let v = e.embed_documents(&[&past, &inside]).unwrap();
            let d_past = max_abs_diff(&v[0], &docs[2]);
            let d_inside = max_abs_diff(&v[1], &docs[2]);
            assert!(
                d_past < 1e-5,
                "{}: words past the window changed the vector by {d_past}",
                s.id
            );
            assert!(
                d_inside > 1e-3,
                "{}: words inside the window had no effect",
                s.id
            );
            eprintln!(
                "{}: window {} tokens; |norm-1| < 1e-5; past-window |diff| {d_past:.1e}, in-window {d_inside:.1e}",
                s.id, s.max_tokens
            );
        }
    }

    #[test]
    #[ignore = "needs network: downloads the default model (~134 MB)"]
    fn repeated_loads_share_one_model() {
        let _home = crate::paths::HomeGuard::new(model_test_home());
        let t0 = Instant::now();
        let a = FastEmbedder::new(crate::embed::DEFAULT_EMBEDDER).unwrap();
        let first = t0.elapsed();
        let t1 = Instant::now();
        let b = crate::embed::embedder_for_id(crate::embed::DEFAULT_EMBEDDER).unwrap();
        let second = t1.elapsed();
        let c = FastEmbedder::new(crate::embed::DEFAULT_EMBEDDER).unwrap();
        assert!(
            Arc::ptr_eq(&a.model, &c.model),
            "second load must reuse the model"
        );
        assert_eq!(a.embed_query("x").unwrap(), b.embed_query("x").unwrap());
        eprintln!("first load {first:?}, cached load {second:?}");
        assert!(
            second < std::time::Duration::from_millis(50),
            "cached load took {second:?}"
        );
    }

    #[test]
    #[ignore = "needs network: downloads the fastembed models (~225 MB)"]
    fn bge_paraphrases_closer_than_unrelated() {
        let _home = crate::paths::HomeGuard::new(model_test_home());
        // Asserted for BGE (the default); the legacy MiniLM numbers are printed for reference.
        for id in [BGE_SMALL, LEGACY_MINILM] {
            let e = FastEmbedder::new(id).unwrap();
            let mut by_label: HashMap<&str, Vec<f32>> = HashMap::new();
            for &(a, b, label) in SENTENCE_PAIRS {
                let v = e.embed_documents(&[a, b]).unwrap();
                by_label.entry(label).or_default().push(cos(&v[0], &v[1]));
            }
            let mean = |l: &str| {
                let v = &by_label[l];
                v.iter().sum::<f32>() / v.len() as f32
            };
            let min_para = by_label["paraphrase"]
                .iter()
                .cloned()
                .fold(f32::MAX, f32::min);
            let max_unrel = by_label["unrelated"]
                .iter()
                .cloned()
                .fold(f32::MIN, f32::max);
            eprintln!(
                "{id}: mean cos paraphrase {:.3} / related {:.3} / unrelated {:.3}; min paraphrase {:.3}, max unrelated {:.3}",
                mean("paraphrase"), mean("related"), mean("unrelated"), min_para, max_unrel
            );
            if id != BGE_SMALL {
                continue;
            }
            assert!(mean("paraphrase") > mean("related"), "{id}");
            assert!(mean("related") > mean("unrelated"), "{id}");
            assert!(
                min_para > max_unrel,
                "{id}: every paraphrase pair beats every unrelated pair"
            );

            // Query instruction: a question finds its passage among distractors.
            let passages = [
                "Project Kestrel moved its staging server to Oslo in March 2025.",
                "The admin console listens on port 9443; port 8443 is deprecated.",
                "Grandma's bread recipe needs 500 g of flour and a long, slow rise.",
                "The quarterly report shows revenue grew 12% in the European market.",
                "Backups run nightly at 02:00 UTC and are kept for thirty days.",
            ];
            let questions = [
                "Where is the Kestrel staging server now?",
                "Which port does the admin console use?",
                "How much flour goes into the bread?",
                "How did revenue change in Europe?",
                "When do backups run?",
            ];
            let pv = e.embed_documents(&passages).unwrap();
            for (i, q) in questions.iter().enumerate() {
                let qv = e.embed_query(q).unwrap();
                let best = (0..pv.len())
                    .max_by(|&a, &b| cos(&qv, &pv[a]).partial_cmp(&cos(&qv, &pv[b])).unwrap())
                    .unwrap();
                assert_eq!(best, i, "{id}: {q:?} matched {:?}", passages[best]);
            }
            // The prefix is applied to queries only.
            let as_doc = e.embed_documents(&[questions[0]]).unwrap().remove(0);
            assert_ne!(as_doc, e.embed_query(questions[0]).unwrap());
        }
    }

    #[test]
    #[ignore = "needs network: downloads the fastembed models (~225 MB); use --release for real numbers"]
    fn throughput_each_fastembed_model() {
        let _home = crate::paths::HomeGuard::new(model_test_home());
        let passages = passages_200_words(96);
        let refs: Vec<&str> = passages.iter().map(|s| s.as_str()).collect();
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        eprintln!(
            "{} passages of 200 words, {} threads, {} build",
            refs.len(),
            threads,
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        );
        for s in SPECS {
            let e = FastEmbedder::new(s.id).unwrap();
            if let Some(f) = cached_files(s, &paths::fastembed_cache_dir()) {
                let mb = std::fs::metadata(&f.onnx).unwrap().len() as f64 / 1e6;
                eprintln!("{}: ONNX file {mb:.1} MB", s.id);
            }
            let tokens: usize = refs.iter().map(|t| e.token_count(t).unwrap()).sum();
            e.embed_documents(&refs[..8]).unwrap(); // warm-up
            let t = Instant::now();
            let out = e.embed_documents(&refs).unwrap();
            let secs = t.elapsed().as_secs_f64();
            let qt = Instant::now();
            for q in [
                "where is the staging server",
                "which port does the console use",
            ] {
                e.embed_query(q).unwrap();
            }
            let q_ms = qt.elapsed().as_secs_f64() * 1000.0 / 2.0;
            assert_eq!(out.len(), refs.len());
            eprintln!(
                "{:32} {:6.1} passages/s ({:.0} tokens/passage seen), query {:.1} ms",
                s.id,
                refs.len() as f64 / secs,
                tokens as f64 / refs.len() as f64,
                q_ms
            );
            assert!(
                refs.len() as f64 / secs > 1.0,
                "{}: under 1 passage/s",
                s.id
            );

            // Fixed batch sizes vs the length-aware plan (0), interleaved over rounds so machine
            // load hits every setting alike.
            let sentences: Vec<&str> = SENTENCE_PAIRS
                .iter()
                .flat_map(|&(a, b, _)| [a, b])
                .collect();
            let sizes = [0usize, 1, 4, 8, 32];
            let mut best = vec![(0.0f64, 0.0f64); sizes.len()];
            for _round in 0..3 {
                for (k, &bs) in sizes.iter().enumerate() {
                    let embed = |texts: &[&str]| {
                        if bs == 0 {
                            e.embed_documents(texts).unwrap()
                        } else {
                            e.embed_fixed_batches(texts, bs).unwrap()
                        }
                    };
                    let t = Instant::now();
                    let v = embed(&refs);
                    let long_rate = refs.len() as f64 / t.elapsed().as_secs_f64();
                    assert_eq!(v, out, "{}: batching {bs} changed the vectors", s.id);
                    let t = Instant::now();
                    embed(&sentences);
                    let short_rate = sentences.len() as f64 / t.elapsed().as_secs_f64();
                    best[k].0 = best[k].0.max(long_rate);
                    best[k].1 = best[k].1.max(short_rate);
                }
            }
            for (k, bs) in sizes.iter().enumerate() {
                let label = if *bs == 0 {
                    "planned ".to_string()
                } else {
                    format!("batch {bs:2}")
                };
                eprintln!(
                    "    {label}: 200-word passages {:6.1}/s, sentences {:7.1}/s (best of 3)",
                    best[k].0, best[k].1
                );
            }
        }
    }
}
