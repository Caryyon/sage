//! Cross-encoder rerankers: a model that reads the query and one passage together and scores
//! how well the passage answers the query. Slower than comparing embeddings, so it only
//! reorders the retriever's best few candidates ([`crate::knowledge::Retriever::with_reranker`]).
//!
//! One model: [`JINA_TURBO`], jina-reranker-v1-turbo-en (Apache-2.0, 37.8M parameters, a
//! 6-layer English cross-encoder), as the int8 ONNX export `onnx/model_quantized.onnx` (38 MB)
//! of [jinaai/jina-reranker-v1-turbo-en](https://huggingface.co/jinaai/jina-reranker-v1-turbo-en)
//! pinned to one commit. Its score is a relevance logit (sigmoid = probability of relevance).
//!
//! Loaded like the embedders ([`super::FastEmbedder`]): from bytes compiled into the binary
//! (`--features bundled-models`, which implies `bundled-reranker`; files fetched into
//! `models/jina-reranker-v1-turbo-en/` by `scripts/fetch-models.sh`), else from
//! [`paths::fastembed_cache_dir`] (the hf-hub cache layout, pinned commit). Unlike the embedder,
//! the reranker is **never downloaded implicitly**: [`load_offline`] only uses what is already
//! there, and [`download`] fetches it on request. A missing reranker is not an error: search
//! then ranks without it, and `sage status` says so.
//!
//! Why the int8 file is safe here: its activations are quantized per run (dynamic quantization),
//! so a passage's score would depend on the other passages in its batch. SAGE scores every
//! (query, passage) pair in a run of its own ([`Reranker::score`]), so a score depends only on
//! the pair. Nothing is persisted. On the dev eval split the int8 model ranked exactly like the
//! fp32 one (eval/results/tuning-v0.7.md).
//!
//! Tuning results (dev split only): reranking the 10 best fused candidates raised answerable
//! hit@1 from 0.790 to 0.887 and paraphrase hit@1 from 0.4 to 0.6. Since gate 7
//! (eval/perf/rerank-RESULTS.md) search reranks the best 5 by default: same dev recall and
//! abstention as 10, ~35% faster; see
//! [`crate::knowledge::calibration`] for how its scores decide confidence.

use super::fast::TOKENIZER_FILES;
use super::EmbedError;
use crate::paths;
use fastembed::{
    RerankInitOptionsUserDefined, RerankerModel, TextRerank, TokenizerFiles,
    UserDefinedRerankingModel,
};
use hf_hub::{api::sync::ApiBuilder, Cache, Repo, RepoType};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// jina-reranker-v1-turbo-en, int8 ONNX. The default (and only) reranker.
pub const JINA_TURBO: &str = "fastembed:jina-reranker-v1-turbo-en";
/// The reranker search uses when it is available offline.
pub const DEFAULT_RERANKER: &str = JINA_TURBO;

/// What SAGE needs to know about one reranker.
pub(crate) struct RerankSpec {
    pub id: &'static str,
    /// fastembed's built-in model (for the HuggingFace repo name).
    pub model: RerankerModel,
    /// HuggingFace commit the files are pinned to.
    pub revision: &'static str,
    /// ONNX file within the repo.
    pub onnx_file: &'static str,
    /// Tokens the model reads per (query, passage) pair; longer pairs are truncated.
    pub max_tokens: usize,
    pub approx_download_mb: u32,
}

pub(crate) static SPECS: &[RerankSpec] = &[RerankSpec {
    id: JINA_TURBO,
    model: RerankerModel::JINARerankerV1TurboEn,
    revision: "b8c14f4e723d9e0aab4732a7b7b93741eeeb77c2",
    onnx_file: "onnx/model_quantized.onnx",
    max_tokens: 512,
    approx_download_mb: 39,
}];

pub(crate) fn spec(id: &str) -> Option<&'static RerankSpec> {
    SPECS.iter().find(|s| s.id == id)
}

/// Every reranker id SAGE knows.
pub fn known_rerankers() -> Vec<&'static str> {
    SPECS.iter().map(|s| s.id).collect()
}

/// A model that scores (query, passage) pairs.
pub trait Reranker: Send + Sync {
    /// Stable id, e.g. [`JINA_TURBO`].
    fn id(&self) -> &str;
    /// One relevance score per passage, in input order (higher is more relevant; for
    /// [`JINA_TURBO`] a logit). A passage's score doesn't depend on the other passages.
    fn score(&self, query: &str, passages: &[&str]) -> Result<Vec<f32>, EmbedError>;
}

fn unavailable(spec: &RerankSpec, reason: impl Into<String>) -> EmbedError {
    EmbedError::Unavailable {
        id: spec.id.to_string(),
        reason: reason.into(),
    }
}

fn repo(spec: &RerankSpec) -> Repo {
    let info = TextRerank::get_model_info(&spec.model);
    Repo::with_revision(info.model_code, RepoType::Model, spec.revision.to_string())
}

struct ModelFiles {
    onnx: PathBuf,
    tokenizer: [PathBuf; 4],
}

/// The pinned commit's files in an hf-hub cache, if all are present (see `fast::cached_files`).
fn cached_files(spec: &RerankSpec, cache_dir: &Path) -> Option<ModelFiles> {
    let snapshot = cache_dir
        .join(repo(spec).folder_name())
        .join("snapshots")
        .join(spec.revision);
    let file = |name: &str| {
        let p = snapshot.join(name);
        p.is_file().then_some(p)
    };
    let [a, b, c, d] = TOKENIZER_FILES;
    Some(ModelFiles {
        onnx: file(spec.onnx_file)?,
        tokenizer: [file(a)?, file(b)?, file(c)?, file(d)?],
    })
}

fn is_bundled(id: &str) -> bool {
    #[cfg(feature = "bundled-reranker")]
    {
        id == bundled::BUNDLED_ID
    }
    #[cfg(not(feature = "bundled-reranker"))]
    {
        let _ = id;
        false
    }
}

/// Whether the reranker `id` can be loaded without downloading anything: compiled in, or all
/// of its files in [`paths::fastembed_cache_dir`]. Reads the filesystem only.
pub fn is_available_offline(id: &str) -> bool {
    match spec(id) {
        Some(s) => is_bundled(id) || cached_files(s, &paths::fastembed_cache_dir()).is_some(),
        None => false,
    }
}

/// Whether the reranker `id` is compiled into this binary.
pub fn is_reranker_bundled(id: &str) -> bool {
    is_bundled(id)
}

/// Download the reranker's pinned files into [`paths::fastembed_cache_dir`] (progress on
/// stderr). A no-op when they are already there or the model is bundled.
pub fn download(id: &str) -> Result<(), EmbedError> {
    let spec = spec(id).ok_or_else(|| EmbedError::UnknownEmbedder(id.to_string()))?;
    let dir = paths::fastembed_cache_dir();
    if is_bundled(id) || cached_files(spec, &dir).is_some() {
        return Ok(());
    }
    paths::ensure_dir(&dir)
        .map_err(|e| unavailable(spec, format!("can't create {}: {e}", dir.display())))?;
    eprintln!(
        "Downloading reranker {} (~{} MB, one time) into {}",
        spec.id,
        spec.approx_download_mb,
        dir.display()
    );
    let mut builder = ApiBuilder::from_cache(Cache::new(dir.clone())).with_progress(true);
    if let Some(endpoint) = std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        builder = builder.with_endpoint(endpoint);
    }
    let api = builder
        .build()
        .map_err(|e| unavailable(spec, format!("can't set up the model download: {e}")))?;
    let api_repo = api.repo(repo(spec));
    for file in std::iter::once(spec.onnx_file).chain(TOKENIZER_FILES) {
        api_repo.get(file).map_err(|e| {
            unavailable(
                spec,
                format!("downloading {} failed: {e}. Check the network connection (or HF_ENDPOINT) and try again", api_repo.url(file)),
            )
        })?;
    }
    Ok(())
}

/// How a loaded reranker reads its input (`[search]` in config.toml; see
/// eval/perf/rerank-PREREG.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RerankOptions {
    /// Tokens per (query, passage) pair; longer pairs are truncated. Capped at the spec's
    /// [`RerankSpec::max_tokens`].
    pub max_tokens: usize,
    /// Score all passages of one call in a single padded ONNX run instead of one run per pair.
    /// Faster, but with the int8 (dynamically quantized) model a passage's score can then
    /// depend slightly on the other passages in the batch.
    pub batch: bool,
}

impl Default for RerankOptions {
    fn default() -> Self {
        RerankOptions { max_tokens: 512, batch: false }
    }
}

/// Build a reranker from raw file bytes, truncating pairs at `max_tokens`.
pub(crate) fn build_model(
    spec: &RerankSpec,
    onnx: Vec<u8>,
    tokenizer: TokenizerFiles,
    max_tokens: usize,
) -> Result<TextRerank, EmbedError> {
    let mut opts = RerankInitOptionsUserDefined::default();
    opts.max_length = max_tokens.clamp(1, spec.max_tokens);
    TextRerank::try_new_from_user_defined(UserDefinedRerankingModel::new(onnx, tokenizer), opts)
        .map_err(|e| unavailable(spec, format!("loading the ONNX model failed: {e:#}")))
}

fn load_from_files(spec: &RerankSpec, files: &ModelFiles, max_tokens: usize) -> Result<TextRerank, EmbedError> {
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
    build_model(spec, read(&files.onnx)?, tokenizer, max_tokens)
}

/// Rerankers loaded in this process, by id and truncation length.
#[allow(clippy::type_complexity)]
static LOADED: OnceLock<Mutex<HashMap<(&'static str, usize), Arc<TextRerank>>>> = OnceLock::new();

/// The loaded model, if it is bundled or cached (`None`: not available offline).
fn shared_model_offline(spec: &'static RerankSpec, max_tokens: usize) -> Option<Result<Arc<TextRerank>, EmbedError>> {
    let max_tokens = max_tokens.clamp(1, spec.max_tokens);
    let map = LOADED.get_or_init(Default::default);
    let mut loaded = map.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = loaded.get(&(spec.id, max_tokens)) {
        return Some(Ok(m.clone()));
    }
    #[cfg(feature = "bundled-reranker")]
    let bundled = bundled::load(spec, max_tokens);
    #[cfg(not(feature = "bundled-reranker"))]
    let bundled: Option<Result<TextRerank, EmbedError>> = None;
    let model = match bundled {
        Some(m) => m,
        None => {
            let files = cached_files(spec, &paths::fastembed_cache_dir())?;
            load_from_files(spec, &files, max_tokens)
        }
    };
    Some(model.map(|m| {
        let m = Arc::new(m);
        loaded.insert((spec.id, max_tokens), m.clone());
        m
    }))
}

/// A fastembed cross-encoder behind the [`Reranker`] trait.
pub struct FastReranker {
    spec: &'static RerankSpec,
    model: Arc<TextRerank>,
    batch: bool,
}

impl std::fmt::Debug for FastReranker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FastReranker")
            .field("id", &self.spec.id)
            .finish_non_exhaustive()
    }
}

/// Load the reranker `id` if it is available offline (bundled or cached); never downloads.
/// `None`: not available (see [`download`]). `Some(Err)`: the files are there but can't be
/// loaded.
pub fn load_offline(id: &str) -> Option<Result<FastReranker, EmbedError>> {
    load_offline_with(id, RerankOptions::default())
}

/// [`load_offline`] with these [`RerankOptions`].
pub fn load_offline_with(id: &str, opts: RerankOptions) -> Option<Result<FastReranker, EmbedError>> {
    let Some(spec) = spec(id) else {
        return Some(Err(EmbedError::UnknownEmbedder(id.to_string())));
    };
    shared_model_offline(spec, opts.max_tokens).map(|r| r.map(|model| FastReranker { spec, model, batch: opts.batch }))
}

impl Reranker for FastReranker {
    fn id(&self) -> &str {
        self.spec.id
    }

    fn score(&self, query: &str, passages: &[&str]) -> Result<Vec<f32>, EmbedError> {
        // Default: batch size 1, one ONNX run per pair (fastembed runs them in parallel),
        // because with dynamic quantization a batch's scores depend on each other. With
        // `batch`, one padded run for all passages.
        let batch = if self.batch { passages.len().max(1) } else { 1 };
        let results = self
            .model
            .rerank(query, passages.to_vec(), false, Some(batch))
            .map_err(|e| EmbedError::Failed(format!("{}: {e:#}", self.spec.id)))?;
        let mut out = vec![f32::NAN; passages.len()];
        for r in results {
            if let Some(slot) = out.get_mut(r.index) {
                *slot = r.score;
            }
        }
        if out.iter().any(|s| !s.is_finite()) {
            return Err(EmbedError::Failed(format!(
                "{}: no score for a passage",
                self.spec.id
            )));
        }
        Ok(out)
    }
}

/// The reranker's files compiled into the binary (`--features bundled-reranker`, implied by
/// `bundled-models`). `scripts/fetch-models.sh` fetches them into
/// `models/jina-reranker-v1-turbo-en/` (the repo's names, `onnx/` dropped) from
/// `https://huggingface.co/jinaai/jina-reranker-v1-turbo-en/resolve/<revision>/<remote path>`
/// and checks these sums (keep the script, this table and the spec's `revision` in step):
///
/// | file (remote path) | bytes | sha256 |
/// |---|---|---|
/// | `model_quantized.onnx` (`onnx/model_quantized.onnx`) | 38,295,104 | `3defdef1ae34e119bd704216087743e79665934c96aebabcb6077c239dc3ae66` |
/// | `tokenizer.json` | 2,030,772 | `0046da43cc8c424b317f56b092b0512aaaa65c4f925d2f16af9d9eeb4d0ef902` |
/// | `config.json` | 1,206 | `e050ff6a15ae9295e84882fa0e98051bd8754856cd5201395ebf00ce9f2d609b` |
/// | `special_tokens_map.json` | 280 | `06e405a36dfe4b9604f484f6a1e619af1a7f7d09e34a8555eb0b77b66318067f` |
/// | `tokenizer_config.json` | 1,215 | `d291c6652d96d56ffdbcf1ea19d9bae5ed79003f7648c627e725a619227ce8fa` |
#[cfg(feature = "bundled-reranker")]
mod bundled {
    use super::{build_model, RerankSpec};
    use crate::embed::EmbedError;
    use fastembed::{TextRerank, TokenizerFiles};

    pub(crate) const BUNDLED_ID: &str = super::JINA_TURBO;

    macro_rules! bundled_file {
        ($file:literal) => {
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/models/jina-reranker-v1-turbo-en/",
                $file
            ))
        };
    }

    static ONNX: &[u8] = bundled_file!("model_quantized.onnx");
    static TOKENIZER: &[u8] = bundled_file!("tokenizer.json");
    static CONFIG: &[u8] = bundled_file!("config.json");
    static SPECIAL_TOKENS_MAP: &[u8] = bundled_file!("special_tokens_map.json");
    static TOKENIZER_CONFIG: &[u8] = bundled_file!("tokenizer_config.json");

    pub(crate) fn load(spec: &RerankSpec, max_tokens: usize) -> Option<Result<TextRerank, EmbedError>> {
        if spec.id != BUNDLED_ID {
            return None;
        }
        let tokenizer = TokenizerFiles {
            tokenizer_file: TOKENIZER.to_vec(),
            config_file: CONFIG.to_vec(),
            special_tokens_map_file: SPECIAL_TOKENS_MAP.to_vec(),
            tokenizer_config_file: TOKENIZER_CONFIG.to_vec(),
        };
        Some(build_model(spec, ONNX.to_vec(), tokenizer, max_tokens))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_is_pinned_and_known() {
        let s = spec(JINA_TURBO).unwrap();
        assert_eq!(s.revision.len(), 40, "pin a full commit hash");
        assert_eq!(
            repo(s).folder_name(),
            "models--jinaai--jina-reranker-v1-turbo-en"
        );
        assert_eq!(known_rerankers(), vec![JINA_TURBO]);
        assert_eq!(DEFAULT_RERANKER, JINA_TURBO);
        assert!(spec("fastembed:bge-reranker-base").is_none());
        assert!(matches!(
            load_offline("nope"),
            Some(Err(EmbedError::UnknownEmbedder(_)))
        ));
        assert!(matches!(
            download("nope"),
            Err(EmbedError::UnknownEmbedder(_))
        ));
    }

    #[test]
    fn offline_lookup_never_downloads_and_needs_every_file() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        assert_eq!(is_available_offline(JINA_TURBO), is_bundled(JINA_TURBO));
        if !is_bundled(JINA_TURBO) {
            assert!(
                load_offline(JINA_TURBO).is_none(),
                "not cached, not bundled: nothing to load"
            );
        }
        assert!(
            !paths::fastembed_cache_dir().exists(),
            "a lookup must not create anything"
        );
        assert!(!is_available_offline("fastembed:unknown"));

        let s = spec(JINA_TURBO).unwrap();
        let snap = paths::fastembed_cache_dir()
            .join(repo(s).folder_name())
            .join("snapshots")
            .join(s.revision);
        std::fs::create_dir_all(snap.join("onnx")).unwrap();
        for f in TOKENIZER_FILES {
            std::fs::write(snap.join(f), b"{}").unwrap();
        }
        assert!(
            cached_files(s, &paths::fastembed_cache_dir()).is_none(),
            "ONNX file missing"
        );
        std::fs::write(snap.join(s.onnx_file), b"not a model").unwrap();
        assert!(cached_files(s, &paths::fastembed_cache_dir()).is_some());
        assert!(is_available_offline(JINA_TURBO));
        // Files that are there but broken: an error, not a silent skip.
        if !is_bundled(JINA_TURBO) {
            assert!(matches!(
                load_offline(JINA_TURBO),
                Some(Err(EmbedError::Unavailable { .. }))
            ));
        }
    }

    #[cfg(feature = "bundled-reranker")]
    #[test]
    fn bundled_reranker_needs_no_files_and_ranks() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        assert!(is_reranker_bundled(JINA_TURBO) && is_available_offline(JINA_TURBO));
        let r = load_offline(JINA_TURBO).expect("bundled").unwrap();
        let s = r
            .score(
                "How long are raw event files kept?",
                &[
                    "The espresso machine needs descaling every two months.",
                    "Raw event files are retained for 400 days.",
                ],
            )
            .unwrap();
        assert!(s[1] > s[0], "{s:?}");
        assert!(
            !paths::fastembed_cache_dir().exists(),
            "loading the bundled model must not download anything"
        );
    }

    /// Per-pair and batched logits for fixed pairs (passages of very different lengths).
    #[cfg(feature = "bundled-reranker")]
    fn per_pair_and_batched(max_tokens: usize) -> (Vec<f32>, Vec<f32>) {
        let q = "How long are raw event files kept before they are deleted?";
        let long = "The retention policy was reviewed by the platform group in March. ".repeat(40);
        let passages = [
            "The espresso machine needs descaling every two months.",
            "Raw event files are retained in object storage for 400 days, then deleted.",
            "The capital of France is Paris.",
            long.as_str(),
            "Backups of the metrics database are kept for 35 days; raw event files for 400 days. Older objects are removed by a nightly job.",
            "Staging uses port 8443 and production uses port 9443.",
            "Old event files are deleted after a retention period of about thirteen months.",
        ];
        let one = load_offline_with(JINA_TURBO, RerankOptions { max_tokens, batch: false }).unwrap().unwrap();
        let all = load_offline_with(JINA_TURBO, RerankOptions { max_tokens, batch: true }).unwrap().unwrap();
        (one.score(q, &passages).unwrap(), all.score(q, &passages).unwrap())
    }

    #[cfg(feature = "bundled-reranker")]
    fn order(s: &[f32]) -> Vec<usize> {
        let mut i: Vec<usize> = (0..s.len()).collect();
        i.sort_by(|&x, &y| s[y].total_cmp(&s[x]));
        i
    }

    /// C3 of eval/perf/rerank-PREREG.md, with the pre-registered tolerance: one batched ONNX
    /// run must score like one run per pair (|Δlogit| <= 0.05 each, same order). It FAILS with
    /// the int8 model (dynamic quantization scales over the whole batch: max |Δ| ~0.09 at 512
    /// tokens, ~0.11 at 256, and at 256 two near-tied irrelevant passages swap places), so
    /// batching is not output-equivalent; kept as the record, see
    /// eval/perf/rerank-RESULTS.md. Run: `cargo test --features bundled-models --lib
    /// batched_scoring -- --ignored`.
    #[cfg(feature = "bundled-reranker")]
    #[test]
    #[ignore = "fails with the int8 model: batched logits differ by up to ~0.1 (rerank-RESULTS.md)"]
    fn batched_scoring_matches_per_pair_scoring() {
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        let mut fails = Vec::new();
        for max_tokens in [512, 256] {
            let (a, b) = per_pair_and_batched(max_tokens);
            let max_d = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
            eprintln!("max_tokens {max_tokens}: max |Δlogit| {max_d:.4}; per-pair {a:?}; batched {b:?}");
            if max_d > 0.05 || order(&a) != order(&b) {
                fails.push(max_tokens);
            }
        }
        assert!(fails.is_empty(), "not equivalent at max_tokens {fails:?}");
    }

    /// Needs the model: `cargo test --lib embed::rerank -- --ignored` (downloads ~39 MB into a
    /// persistent temp dir).
    #[test]
    #[ignore = "needs network: downloads the reranker model"]
    fn reranks_relevant_passages_first_and_scores_pairs_independently() {
        let home = crate::embed::fast::model_tests::model_test_home();
        let _home = crate::paths::HomeGuard::new(&home);
        download(JINA_TURBO).unwrap();
        let r = load_offline(JINA_TURBO).unwrap().unwrap();
        let q = "How long are raw event files kept?";
        let passages = [
            "The espresso machine needs descaling every two months.",
            "Raw event files are retained in object storage for 400 days, then deleted.",
            "The capital of France is Paris.",
        ];
        let s = r.score(q, &passages).unwrap();
        assert!(s[1] > s[0] && s[1] > s[2], "{s:?}");
        assert!(s[1] > 0.0 && s[2] < 0.0, "{s:?}");
        // A pair's score doesn't depend on its neighbours.
        let alone = r.score(q, &passages[1..2]).unwrap();
        assert_eq!(alone[0], s[1]);
    }
}
