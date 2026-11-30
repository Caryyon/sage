//! The default embedder's model files, compiled into the binary
//! (`--features bundled-models`, on for releases).
//!
//! Fetch the files first with `scripts/fetch-models.sh`, which pins the HuggingFace commit
//! and checks SHA-256 sums; see `models/README.md`. The bytes go through the same
//! [`build_model`] as downloaded files, so a bundled model produces exactly the vectors of a
//! downloaded one (checked by `bundled_matches_downloaded` below).

use super::fast::{build_model, FastSpec};
use super::EmbedError;
use fastembed::{TextEmbedding, TokenizerFiles};

/// Id of the model compiled into this binary.
pub(crate) const BUNDLED_ID: &str = super::BGE_SMALL;

macro_rules! bundled_file {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/models/bge-small-en-v1.5/",
            $file
        ))
    };
}

static ONNX: &[u8] = bundled_file!("model.onnx");
static TOKENIZER: &[u8] = bundled_file!("tokenizer.json");
static CONFIG: &[u8] = bundled_file!("config.json");
static SPECIAL_TOKENS_MAP: &[u8] = bundled_file!("special_tokens_map.json");
static TOKENIZER_CONFIG: &[u8] = bundled_file!("tokenizer_config.json");

/// Total bytes compiled in.
#[cfg(test)]
fn bundled_bytes() -> usize {
    ONNX.len() + TOKENIZER.len() + CONFIG.len() + SPECIAL_TOKENS_MAP.len() + TOKENIZER_CONFIG.len()
}

/// Build the bundled model if `spec` is the bundled one; `None` otherwise.
pub(crate) fn load(spec: &FastSpec) -> Option<Result<TextEmbedding, EmbedError>> {
    if spec.id != BUNDLED_ID {
        return None;
    }
    let tokenizer = TokenizerFiles {
        tokenizer_file: TOKENIZER.to_vec(),
        config_file: CONFIG.to_vec(),
        special_tokens_map_file: SPECIAL_TOKENS_MAP.to_vec(),
        tokenizer_config_file: TOKENIZER_CONFIG.to_vec(),
    };
    Some(build_model(spec, ONNX.to_vec(), tokenizer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::fast::model_tests::model_test_home;

    #[test]
    fn bundled_model_is_the_default_and_needs_no_files() {
        assert_eq!(BUNDLED_ID, crate::embed::DEFAULT_EMBEDDER);
        let dir = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(dir.path());
        assert!(crate::embed::is_model_available_offline(BUNDLED_ID));
        let info = crate::embed::available_embedders()
            .into_iter()
            .find(|i| i.id == BUNDLED_ID)
            .unwrap();
        assert!(info.bundled);
        assert_eq!(info.approx_download_mb, 0);
        // onnx/model.onnx (133,093,490 bytes) plus the four tokenizer files (712,570 bytes).
        assert_eq!(bundled_bytes(), 133_093_490 + 712_570);
    }

    #[test]
    #[ignore = "needs network: downloads the model with fastembed to compare"]
    fn bundled_matches_downloaded() {
        // Bundled bytes vs fastembed's own download of the same built-in model.
        let empty = tempfile::tempdir().unwrap();
        let _home = crate::paths::HomeGuard::new(empty.path());
        let bundled = crate::embed::embedder_for_id(BUNDLED_ID).unwrap();
        assert!(
            !crate::paths::fastembed_cache_dir().exists(),
            "loading the bundled model must not download anything"
        );
        let spec = crate::embed::fast::spec(BUNDLED_ID).unwrap();
        let downloaded = fastembed::TextEmbedding::try_new(
            fastembed::InitOptions::new(spec.model.clone())
                .with_cache_dir(model_test_home().join("fastembed-builtin")),
        )
        .unwrap();
        let texts: Vec<String> = crate::embed::testdata::SENTENCE_PAIRS
            .iter()
            .flat_map(|(a, b, _)| [a.to_string(), b.to_string()])
            .chain(crate::embed::testdata::passages_200_words(8))
            .collect();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        let ours = bundled.embed_documents(&refs).unwrap();
        let theirs = downloaded.embed(refs.clone(), Some(32)).unwrap();
        assert_eq!(ours, theirs, "bundled and downloaded embeddings differ");
        let q = bundled.embed_query("where is the server").unwrap();
        let q_ref = downloaded
            .embed(
                vec![format!(
                    "{}where is the server",
                    super::super::fast::BGE_QUERY_PREFIX
                )],
                None,
            )
            .unwrap()
            .remove(0);
        assert_eq!(q, q_ref);
        eprintln!("bundled == downloaded for {} texts + 1 query", refs.len());
    }
}
