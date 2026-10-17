//! Embedding inference via ONNX Runtime.
//!
//! Two sentence-transformer models are supported, both 384-dimensional:
//!
//! * `all-MiniLM-L6-v2` (English) — the **default**, shipped in
//!   `PLINY_MODEL_DIR/all-MiniLM-L6-v2/`.
//! * `paraphrase-multilingual-MiniLM-L12-v2` (100+ languages) — selected with
//!   `PLINY_EMBED_MODEL=paraphrase-multilingual-MiniLM-L12-v2`.
//!
//! The input and output names are read from the ONNX session instead of being
//! hardcoded, so a differently-exported sentence transformer still loads: it
//! needs the usual BERT inputs (`input_ids`, `attention_mask`, and optionally
//! `token_type_ids`) and either a pooled (`[batch, hidden]`) or token-level
//! (`[batch, seq, hidden]`) embedding output.

use anyhow::{Result, anyhow};
use ort::value::{DynValue, Shape, Tensor};
use std::path::Path;
use std::sync::Mutex;
use tokenizers::Tokenizer;

/// 384-dimensional embeddings, shared by every supported model.
pub const EMBEDDING_DIM: usize = 384;
/// Token limit for one embedding. Longer text is truncated to the model's
/// window rather than erroring.
const MAX_LENGTH: usize = 256;
/// Subdirectory of the model dir holding the default English model.
pub const DEFAULT_MODEL: &str = "all-MiniLM-L6-v2";
/// Environment variable naming an alternative model subdirectory to load.
pub const MODEL_ENV: &str = "PLINY_EMBED_MODEL";

/// How the selected ONNX output encodes a sentence embedding.
#[derive(Debug, Clone, Copy)]
enum OutputKind {
    /// A token-level tensor `[batch, seq, hidden]` needing masked mean pooling.
    TokenLevel,
    /// An already-pooled `[batch, hidden]` tensor — only normalization remains.
    Pooled,
}

/// ONNX sentence embedder — turns text into the 384-dim vectors vector search
/// compares. The model is chosen at load time; see [`Embedder::load`].
pub struct Embedder {
    /// The ONNX Runtime session, behind a `Mutex` because a run takes `&mut`.
    session: Mutex<ort::session::Session>,
    /// The HuggingFace tokenizer matching the model.
    tokenizer: Tokenizer,
    /// Names of the graph's inputs, in declared order, read from the session.
    input_names: Vec<String>,
    /// Name of the output tensor the embedding is read from.
    output_name: String,
    /// Whether that output is token-level or already pooled.
    output_kind: OutputKind,
    /// The model subdirectory this embedder loaded, for logging and errors.
    model_name: String,
}

impl Embedder {
    /// The model subdirectory to load: `PLINY_EMBED_MODEL` when set, otherwise
    /// the default English model.
    pub fn selected_model() -> String {
        std::env::var(MODEL_ENV).unwrap_or_else(|_| DEFAULT_MODEL.to_string())
    }

    /// Load the default (or env-selected) ONNX model from `model_dir`.
    pub fn load(model_dir: &Path) -> Result<Self> {
        Self::load_model(model_dir, &Self::selected_model())
    }

    /// Load a named model subdirectory explicitly. This is the constructor the
    /// probe uses to compare two models in a single process, bypassing the env.
    pub fn load_model(model_dir: &Path, model: &str) -> Result<Self> {
        let dir = model_dir.join(model);
        let model_path = dir.join("model.onnx");
        let tokenizer_path = dir.join("tokenizer.json");

        if !model_path.exists() {
            return Err(anyhow!(
                "ONNX model not found at {}. Run: pliny setup",
                model_path.display()
            ));
        }

        let session = ort::session::Session::builder()?.commit_from_file(&model_path)?;

        // Read the interface from the session itself rather than assuming it.
        let input_names: Vec<String> = session
            .inputs()
            .iter()
            .map(|input| input.name().to_string())
            .collect();
        let (output_name, output_kind) = pick_output(&session)?;

        let tokenizer = Tokenizer::from_file(&tokenizer_path)
            .map_err(|e| anyhow!("Failed to load tokenizer: {e}"))?;

        tracing::info!(
            "Embedder loaded: {model} ({EMBEDDING_DIM} dims, inputs {input_names:?}, output {output_name} {output_kind:?})"
        );
        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            input_names,
            output_name,
            output_kind,
            model_name: model.to_string(),
        })
    }

    /// The model subdirectory this embedder loaded.
    pub fn model_name(&self) -> &str {
        &self.model_name
    }

    /// Generate a 384-dim L2-normalized embedding.
    pub fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow!("Tokenization failed: {e}"))?;

        let ids: Vec<i64> = encoding.get_ids().iter().map(|&id| id as i64).collect();
        let mask: Vec<i64> = encoding
            .get_attention_mask()
            .iter()
            .map(|&m| m as i64)
            .collect();
        let len = ids.len().min(MAX_LENGTH);
        let ids = &ids[..len];
        let mask = &mask[..len];

        // Feed exactly the inputs the graph declares, matched by name. A model
        // that drops `token_type_ids`, or reorders its inputs, still loads.
        let mut inputs: Vec<(String, DynValue)> = Vec::with_capacity(self.input_names.len());
        for name in &self.input_names {
            let tensor = match name.as_str() {
                "input_ids" => Tensor::from_array((vec![1i64, len as i64], ids.to_vec()))?,
                "attention_mask" => Tensor::from_array((vec![1i64, len as i64], mask.to_vec()))?,
                "token_type_ids" => Tensor::from_array((vec![1i64, len as i64], vec![0i64; len]))?,
                other => {
                    return Err(anyhow!(
                        "model '{}' expects input '{other}', which the embedder cannot fill",
                        self.model_name
                    ));
                }
            };
            inputs.push((name.clone(), tensor.into_dyn()));
        }

        let mut session = self
            .session
            .lock()
            .map_err(|e| anyhow!("session mutex poisoned: {e}"))?;
        let outputs = session.run(inputs)?;

        let output = outputs
            .get(&self.output_name)
            .ok_or_else(|| anyhow!("model did not produce output '{}'", self.output_name))?;
        let (shape, data): (&Shape, &[f32]) = output
            .try_extract_tensor()
            .map_err(|e| anyhow!("Failed to extract tensor: {e}"))?;

        let mut embedding = match self.output_kind {
            // Already pooled: one row, `[batch, hidden]`, batch = 1.
            OutputKind::Pooled => data.to_vec(),
            OutputKind::TokenLevel => {
                let seq_len = shape[1] as usize;
                let hidden_dim = shape[2] as usize;

                // Mean pooling weighted by the attention mask.
                let mut pooled = vec![0.0f32; hidden_dim];
                let mut mask_sum = 0.0f32;
                for t in 0..seq_len.min(mask.len()) {
                    let m = mask[t] as f32;
                    if m > 0.0 {
                        mask_sum += m;
                        for d in 0..hidden_dim {
                            pooled[d] += data[t * hidden_dim + d] * m;
                        }
                    }
                }
                if mask_sum > 0.0 {
                    for v in pooled.iter_mut() {
                        *v /= mask_sum;
                    }
                }
                pooled
            }
        };

        // L2 normalize.
        let norm: f32 = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in embedding.iter_mut() {
                *v /= norm;
            }
        }

        Ok(embedding)
    }

    /// Check whether the default (or env-selected) model is available.
    pub fn is_available(model_dir: &Path) -> bool {
        Self::is_model_available(model_dir, &Self::selected_model())
    }

    /// Check whether a named model subdirectory is available.
    ///
    /// `model.onnx` and `tokenizer.json` are always required. The shipped
    /// English model keeps its weights in an external `model.onnx_data` file, so
    /// a download that stopped before it must report *unavailable* to let
    /// `pliny setup` finish. Models with inlined weights (a single
    /// `model.onnx`) need no such file.
    pub fn is_model_available(model_dir: &Path, model: &str) -> bool {
        let dir = model_dir.join(model);
        if !dir.join("model.onnx").exists() || !dir.join("tokenizer.json").exists() {
            return false;
        }
        model != DEFAULT_MODEL || dir.join("model.onnx_data").exists()
    }

    /// Generate embedding for short text (title + first 500 chars of content).
    pub fn embed_entry(title: &str, content: &str) -> String {
        let preview: String = content.chars().take(500).collect();
        format!("{} {}", title, preview)
    }
}

/// Choose the embedding output from the session and classify its layout.
///
/// A sentence-transformers export may emit a pooled `sentence_embedding`
/// (`[batch, hidden]`) or a token-level `last_hidden_state` / `token_embeddings`
/// (`[batch, seq, hidden]`). Failing those names, the first output is used and
/// the rank decides the treatment.
fn pick_output(session: &ort::session::Session) -> Result<(String, OutputKind)> {
    /// Output names preferred, in order, when choosing the embedding source.
    const PREFERRED: [&str; 3] = [
        "sentence_embedding",
        "last_hidden_state",
        "token_embeddings",
    ];

    let output = PREFERRED
        .iter()
        .find_map(|name| session.outputs().iter().find(|o| o.name() == *name))
        .or_else(|| session.outputs().first())
        .ok_or_else(|| anyhow!("model exposes no outputs"))?;

    let rank = output
        .dtype()
        .tensor_shape()
        .map(|shape| shape.len())
        .ok_or_else(|| anyhow!("embedding output '{}' is not a tensor", output.name()))?;

    let kind = match rank {
        2 => OutputKind::Pooled,
        3 => OutputKind::TokenLevel,
        other => {
            return Err(anyhow!(
                "embedding output '{}' has unsupported rank {other}; expected 2 (pooled) or 3 (token-level)",
                output.name()
            ));
        }
    };
    Ok((output.name().to_string(), kind))
}

/// Load the configured embedder **only if** the vectors already stored are
/// comparable with it.
///
/// One decision point, so the HTTP server, the MCP server and the CLI cannot
/// disagree about whether semantic search is safe.
///
/// Two embedding models place text in different spaces, and both are
/// 384-dimensional, so nothing about the data reveals a mismatch. Setting
/// `PLINY_EMBED_MODEL` and forgetting `pliny reindex` would otherwise rank by
/// cosine similarity between incomparable vectors — a number with no meaning
/// that still looks like a relevance score. Refusing the embedder degrades to
/// keyword search, which is honest; `pliny reindex` restores the full path.
pub fn load_for(store: &crate::store::Store) -> Option<Embedder> {
    let dir = crate::config::model_dir()?;
    if !Embedder::is_available(&dir) {
        return None;
    }
    let embedder = Embedder::load(&dir).ok()?;
    match store.vectors_match(embedder.model_name()) {
        Ok(true) => Some(embedder),
        Ok(false) => {
            tracing::warn!(
                "stored embeddings were produced by a different model than {:?} — \
                 semantic search is DISABLED until `pliny reindex` rebuilds them",
                embedder.model_name()
            );
            None
        }
        Err(e) => {
            tracing::warn!("could not check which model made the stored embeddings: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedder_not_available_without_model() {
        let temp = std::env::temp_dir().join("pliny-test-nonexistent");
        assert!(!Embedder::is_available(&temp));
    }

    #[test]
    fn embedding_dimension_is_384() {
        assert_eq!(EMBEDDING_DIM, 384);
    }

    #[test]
    fn embed_text_format() {
        let text = Embedder::embed_entry(
            "Rust Guide",
            "How to write async code in Rust with Tokio...",
        );
        assert!(text.contains("Rust Guide"));
        assert!(text.contains("Tokio"));
    }
}
