//! Probe: does the embedding model handle a language it was not trained on?
//!
//! `all-MiniLM-L6-v2` is trained on English sentence pairs. This prints cosine
//! similarity for pairs that mean the SAME thing with no shared words, in English
//! and in Turkish, plus unrelated pairs as a baseline. A model that handles a
//! language scores its related pairs far above its unrelated ones; a model that
//! does not, scores them the same.
//!
//! Usage: `cargo run --example lang_probe [model-dir]`
//! Default model dir comes from `PLINY_MODEL_DIR`.

use pliny::search::Embedder;

/// Cosine similarity. The model emits L2-normalised vectors, so this is a dot product.
fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Embed both sides of each pair and print the similarity.
fn main() -> anyhow::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .or_else(|| std::env::var("PLINY_MODEL_DIR").ok())
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("give a model dir or set PLINY_MODEL_DIR"))?;

    let embedder = Embedder::load(&dir)?;

    // label, left, right. "related" = same meaning, no shared content words.
    let pairs: [(&str, &str, &str); 6] = [
        (
            "EN related",
            "Rust's borrow checker rejects data races at compile time.",
            "Memory safety in concurrent code is enforced by the compiler.",
        ),
        (
            "TR related",
            "Rust'un ödünç denetleyicisi veri yarışlarını derleme zamanında reddeder.",
            "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
        ),
        (
            "EN<->TR cross",
            "Rust's borrow checker rejects data races at compile time.",
            "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
        ),
        (
            "TR<->EN cross",
            "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
            "Rust's borrow checker rejects data races at compile time.",
        ),
        (
            "EN unrelated",
            "Rust's borrow checker rejects data races at compile time.",
            "Sourdough needs a warm kitchen and twelve hours.",
        ),
        (
            "TR unrelated",
            "Rust'un ödünç denetleyicisi veri yarışlarını derleme zamanında reddeder.",
            "Ekşi mayalı ekmek ılık bir mutfak ve on iki saat ister.",
        ),
    ];

    println!("model dir: {}", dir.display());
    for (label, left, right) in pairs {
        let va = embedder.embed(left)?;
        let vb = embedder.embed(right)?;
        println!("  {label:14} cos = {:+.4}", cos(&va, &vb));
    }

    // A word-overlap control: Turkish query against a Turkish sentence that
    // REUSES its words. If even this is low, the tokenizer is the problem.
    let q = "ödünç denetleyicisi veri yarışlarını";
    let d = "Rust'un ödünç denetleyicisi veri yarışlarını derleme zamanında reddeder.";
    println!(
        "  TR word-overlap cos = {:+.4}",
        cos(&embedder.embed(q)?, &embedder.embed(d)?)
    );

    Ok(())
}
