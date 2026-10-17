//! Probe: compare embedding models on a FIXED multilingual pair set.
//!
//! `all-MiniLM-L6-v2` is trained on English sentence pairs; the multilingual
//! `paraphrase-multilingual-MiniLM-L12-v2` claims 100+ languages and
//! cross-lingual alignment. This prints cosine similarity for an identical set
//! of pairs against each model named on the command line, so the two tables are
//! directly comparable.
//!
//! For each language there is a same-meaning pair with NO shared content words
//! and an unrelated pair as that language's baseline; separation is
//! `related - baseline`. Cross-lingual pairs are same-meaning across two
//! languages. A model that handles a language scores related far above
//! baseline; a model that does not scores them alike.
//!
//! Usage: `cargo run --example lang_probe [model-dir] [subdir ...]`
//! The model dir defaults to `PLINY_MODEL_DIR`; the subdir list defaults to the
//! env-selected model (`PLINY_EMBED_MODEL`) or `all-MiniLM-L6-v2`.

use anyhow::Result;
use pliny::search::{DEFAULT_MODEL, Embedder, MODEL_ENV};
use std::path::{Path, PathBuf};

/// How a pair is categorised.
#[derive(Clone, Copy)]
enum Kind {
    /// Same meaning, no shared content words — the model should score this high.
    Related,
    /// Unrelated — the language's baseline; separation = related - baseline.
    Baseline,
    /// Same meaning across two languages — the cross-lingual test.
    Cross,
}

/// One fixed probe pair.
struct Pair {
    /// Short label shown in the table.
    id: &'static str,
    /// Category used for the separation summary.
    kind: Kind,
    /// Language tag, e.g. `"EN"` or `"EN<->TR"`.
    lang: &'static str,
    /// Left sentence.
    left: &'static str,
    /// Right sentence.
    right: &'static str,
}

/// The fixed pair set. Every `Related` has a matching `Baseline` in the same
/// language; the English pair is the control the other languages are judged
/// against.
const PAIRS: &[Pair] = &[
    Pair {
        id: "EN related",
        kind: Kind::Related,
        lang: "EN",
        left: "Rust's borrow checker rejects data races at compile time.",
        right: "Memory safety in concurrent code is enforced by the compiler.",
    },
    Pair {
        id: "EN baseline",
        kind: Kind::Baseline,
        lang: "EN",
        left: "Rust's borrow checker rejects data races at compile time.",
        right: "Sourdough needs a warm kitchen and twelve hours.",
    },
    Pair {
        id: "TR related",
        kind: Kind::Related,
        lang: "TR",
        left: "Rust'un ödünç denetleyicisi veri yarışlarını derleme zamanında reddeder.",
        right: "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
    },
    Pair {
        id: "TR baseline",
        kind: Kind::Baseline,
        lang: "TR",
        left: "Rust'un ödünç denetleyicisi veri yarışlarını derleme zamanında reddeder.",
        right: "Ekşi mayalı ekmek ılık bir mutfak ve on iki saat ister.",
    },
    Pair {
        id: "ES related",
        kind: Kind::Related,
        lang: "ES",
        left: "El verificador de préstamos de Rust rechaza las carreras de datos en tiempo de compilación.",
        right: "La seguridad de la memoria en el código concurrente la garantiza el compilador.",
    },
    Pair {
        id: "ES baseline",
        kind: Kind::Baseline,
        lang: "ES",
        left: "El verificador de préstamos de Rust rechaza las carreras de datos en tiempo de compilación.",
        right: "La masa madre necesita una cocina cálida y doce horas.",
    },
    Pair {
        id: "ZH related",
        kind: Kind::Related,
        lang: "ZH",
        left: "这套借用检查机制能在代码跑起来之前挡下数据竞争。",
        right: "多线程环境里的内存安全，由编译器负责保障。",
    },
    Pair {
        id: "ZH baseline",
        kind: Kind::Baseline,
        lang: "ZH",
        left: "这套借用检查机制能在代码跑起来之前挡下数据竞争。",
        right: "面团发酵需要温暖的厨房和十二个小时。",
    },
    Pair {
        id: "EN<->TR cross",
        kind: Kind::Cross,
        lang: "EN<->TR",
        left: "Rust's borrow checker rejects data races at compile time.",
        right: "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
    },
    Pair {
        id: "EN<->ZH cross",
        kind: Kind::Cross,
        lang: "EN<->ZH",
        left: "Rust's borrow checker rejects data races at compile time.",
        right: "多线程环境里的内存安全，由编译器负责保障。",
    },
    Pair {
        id: "ES<->TR cross",
        kind: Kind::Cross,
        lang: "ES<->TR",
        left: "El verificador de préstamos de Rust rechaza las carreras de datos en tiempo de compilación.",
        right: "Eşzamanlı kodda bellek güvenliği derleyici tarafından sağlanır.",
    },
];

/// Language tags that have a related/baseline pair, in table order.
const LANGS: [&str; 4] = ["EN", "TR", "ES", "ZH"];
/// Cross-lingual pairs, in table order.
const CROSS: [&str; 3] = ["EN<->TR", "EN<->ZH", "ES<->TR"];

/// Cosine similarity. The model emits L2-normalised vectors, so this is a dot
/// product.
fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Human-readable kind label.
fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Related => "related",
        Kind::Baseline => "baseline",
        Kind::Cross => "cross",
    }
}

/// Index of the first pair matching a language and category.
fn find(lang: &str, kind: Kind) -> Option<usize> {
    PAIRS.iter().position(|p| {
        p.lang == lang
            && matches!(
                (p.kind, kind),
                (Kind::Related, Kind::Related)
                    | (Kind::Baseline, Kind::Baseline)
                    | (Kind::Cross, Kind::Cross)
            )
    })
}

/// Related minus baseline for one language, when both pairs are present.
fn separation(scores: &[f32], lang: &str) -> Option<f32> {
    let rel = find(lang, Kind::Related)?;
    let base = find(lang, Kind::Baseline)?;
    Some(scores[rel] - scores[base])
}

/// Load each named model, score the fixed pair set, and print the tables.
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .or_else(|| std::env::var("PLINY_MODEL_DIR").ok())
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("give a model dir or set PLINY_MODEL_DIR"))?;

    let mut subdirs: Vec<String> = args.collect();
    if subdirs.is_empty() {
        subdirs.push(std::env::var(MODEL_ENV).unwrap_or_else(|_| DEFAULT_MODEL.to_string()));
    }

    // name -> one score per fixed pair.
    let mut models: Vec<(String, Vec<f32>)> = Vec::new();
    for subdir in &subdirs {
        let embedder = Embedder::load_model(&dir, subdir)?;
        let mut scores = Vec::with_capacity(PAIRS.len());
        for pair in PAIRS {
            let a = embedder.embed(pair.left)?;
            let b = embedder.embed(pair.right)?;
            scores.push(cos(&a, &b));
        }
        models.push((embedder.model_name().to_string(), scores));
    }

    print_table(&dir, &models);
    print_separation(&models);
    print_cross(&models);
    Ok(())
}

/// Print the per-pair cosine table, one column per loaded model.
fn print_table(dir: &Path, models: &[(String, Vec<f32>)]) {
    let name_w = models
        .iter()
        .map(|(n, _)| n.len())
        .chain(std::iter::once("model".len()))
        .max()
        .unwrap_or(5);
    let col_w = name_w.max(10);

    println!("model dir: {}", dir.display());
    println!(
        "fixed pair set: {} pairs, {} model(s)",
        PAIRS.len(),
        models.len()
    );
    println!();

    print!("{:<18} {:<9}", "pair", "kind");
    for (name, _) in models {
        print!("  {:>col_w$}", name);
    }
    println!();
    for (i, pair) in PAIRS.iter().enumerate() {
        print!("{:<18} {:<9}", pair.id, kind_label(pair.kind));
        for (_, scores) in models {
            print!("  {:>+col_w$.4}", scores[i]);
        }
        println!();
    }
}

/// Print related-minus-baseline per language, next to the English control.
fn print_separation(models: &[(String, Vec<f32>)]) {
    let name_w = models
        .iter()
        .map(|(n, _)| n.len())
        .chain(std::iter::once("model".len()))
        .max()
        .unwrap_or(5);

    println!();
    println!("separation (related - baseline); English control target >= 0.29:");
    print!("  {:<name_w$}", "model");
    for lang in LANGS {
        print!("  {:>10}", lang);
    }
    println!();
    for (name, scores) in models {
        print!("  {:<name_w$}", name);
        for lang in LANGS {
            match separation(scores, lang) {
                Some(s) => print!("  {:>+10.4}", s),
                None => print!("  {:>10}", "-"),
            }
        }
        println!();
    }
}

/// Print the cross-lingual same-meaning scores; target >= +0.40.
fn print_cross(models: &[(String, Vec<f32>)]) {
    let name_w = models
        .iter()
        .map(|(n, _)| n.len())
        .chain(std::iter::once("model".len()))
        .max()
        .unwrap_or(5);

    println!();
    println!("cross-lingual same-meaning; target >= +0.40:");
    print!("  {:<name_w$}", "model");
    for tag in CROSS {
        print!("  {:>12}", tag);
    }
    println!();
    for (name, scores) in models {
        print!("  {:<name_w$}", name);
        for tag in CROSS {
            match find(tag, Kind::Cross).map(|i| scores[i]) {
                Some(s) => print!("  {:>+12.4}", s),
                None => print!("  {:>12}", "-"),
            }
        }
        println!();
    }
}
