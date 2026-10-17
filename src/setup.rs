//! One-time setup helpers — model download.

use anyhow::Result;

/// Download the embedding model if not present. Returns true if downloaded.
pub async fn ensure_model(config: &crate::config::Config) -> Result<bool> {
    let model_dir = config.model_dir.join("all-MiniLM-L6-v2");
    if crate::search::Embedder::is_available(&config.model_dir) {
        return Ok(false);
    }

    std::fs::create_dir_all(&model_dir)?;
    let client = reqwest::Client::new();

    let files = [
        (
            "model.onnx",
            "https://huggingface.co/onnx-community/all-MiniLM-L6-v2-ONNX/resolve/main/onnx/model.onnx",
        ),
        (
            "model.onnx_data",
            "https://huggingface.co/onnx-community/all-MiniLM-L6-v2-ONNX/resolve/main/onnx/model.onnx_data",
        ),
        (
            "tokenizer.json",
            "https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/main/tokenizer.json",
        ),
    ];

    for (name, url) in files {
        let dest = model_dir.join(name);
        if dest.exists() {
            continue;
        }
        tracing::info!("Downloading {name}...");
        let bytes = client.get(url).send().await?.bytes().await?;
        std::fs::write(&dest, &bytes)?;
    }

    Ok(true)
}
