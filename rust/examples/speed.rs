//! Measure embedding speed over a folder of notes: `speed FOLDER [PASSES]`.

use std::time::Instant;

use semantic_search::{cli::embedder, files::Root, text};

fn main() -> anyhow::Result<()> {
    let folder = std::env::args().nth(1).unwrap_or_default();
    let passes = std::env::args().nth(2).map_or(Ok(2), |p| p.parse())?;
    let start = Instant::now();
    let embedder = embedder()?;
    embedder.embed("warm up")?;
    println!("load {:.2}s", start.elapsed().as_secs_f64());
    let texts: Vec<String> = Root::open(folder.as_ref())
        .notes()
        .filter_map(|p| text::prepare(&p, &text::read_note(&p).ok()?).ok())
        .collect();
    for pass in 1..=passes {
        for chunk in texts.chunks(100.max(texts.len() / 4)) {
            let start = Instant::now();
            for text in chunk {
                embedder.embed(text)?;
            }
            println!(
                "pass {pass}: {:.1} notes/s",
                chunk.len() as f64 / start.elapsed().as_secs_f64()
            );
        }
    }
    Ok(())
}
