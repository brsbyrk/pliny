//! Measure the cosine similarity a query actually gets against the stored
//! embeddings, so a relevance floor can be chosen from data instead of guessed.
//!
//! Run: `PLINY_DATA_DIR=... cargo run --example sim_probe -- <db-path>`

use pliny::store::Store;

fn main() -> anyhow::Result<()> {
    let db = std::env::args().nth(1).expect("usage: sim_probe <db-path>");
    let store = Store::open(std::path::Path::new(&db))?;
    let embedder = pliny::search::load_for(&store)
        .expect("no embedder available (model missing, or vectors from another model)");

    let queries = [
        "rust async",
        "ripgrep",
        "shell tools",
        "zzzqqqxyz",
        "quantum chromodynamics",
        "the price of tea in Istanbul",
    ];

    for q in queries {
        let e = embedder.embed(q)?;
        let hits = store.search_vec(&e, 10)?;
        println!("{q:?}");
        if hits.is_empty() {
            println!("    (no vectors)");
        }
        for (id, s) in hits {
            println!("    {s:+.4}  {id}");
        }
        println!();
    }
    Ok(())
}
