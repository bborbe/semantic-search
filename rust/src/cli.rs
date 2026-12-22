//! The one-shot `search` and `duplicates` commands.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use clap::Parser;

use crate::embed::{Embedder, MiniLm};
use crate::index::{Hit, Index, DUPLICATE_THRESHOLD};
use crate::logging::expand_home;

/// Search for semantically related notes
#[derive(Parser)]
#[command(name = "search")]
struct Search {
    /// Search query
    #[arg(required = true)]
    query: Vec<String>,
    /// Number of results
    #[arg(short = 'n', long, default_value_t = 5, allow_negative_numbers = true)]
    top_k: i64,
    /// Show more details
    #[arg(short, long)]
    verbose: bool,
}

/// Find potential duplicate notes
#[derive(Parser)]
#[command(name = "duplicates")]
struct Duplicates {
    /// File to check for duplicates (absolute or relative to vault)
    file: String,
    /// Similarity threshold
    #[arg(short, long, default_value_t = DUPLICATE_THRESHOLD, allow_negative_numbers = true)]
    threshold: f64,
    /// Show more details
    #[arg(short, long)]
    verbose: bool,
}

/// The model, or its stand-in when built for tests.
pub fn embedder() -> Result<Arc<dyn Embedder>> {
    #[cfg(feature = "fake-embedder")]
    if std::env::var_os("SEMANTIC_SEARCH_FAKE").is_some() {
        return Ok(Arc::new(crate::embed::FakeEmbedder));
    }
    Ok(Arc::new(MiniLm::load()?))
}

/// Split a comma-separated list of roots.
pub fn content_roots(value: &str) -> Vec<PathBuf> {
    value
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(expand_home)
        .collect()
}

/// Run a subcommand. Returns None when there is no such subcommand.
pub fn run(command: &str, args: &[String]) -> Option<Result<i32>> {
    let args = std::iter::once(command.to_owned()).chain(args.iter().cloned());
    match command {
        "search" => Some(search(&Search::parse_from(args))),
        "duplicates" => Some(duplicates(&Duplicates::parse_from(args))),
        _ => None,
    }
}

fn open(verbose: bool, label: &str, value: &str) -> Result<Option<Index>> {
    let Some(path) = std::env::var("CONTENT_PATH").ok().filter(|p| !p.is_empty()) else {
        eprintln!("Error: CONTENT_PATH environment variable not set");
        eprintln!("Usage: CONTENT_PATH=/path/to/content semantic-search <query>");
        return Ok(None);
    };
    if verbose {
        eprintln!("Content path: {path}\n{label}: {value}\n");
    }
    // The Python tool treats the whole value as one path here.
    Index::open(&[expand_home(&path)], embedder()?).map(Some)
}

fn print(hits: &[Hit], none: &str) {
    if hits.is_empty() {
        println!("{none}");
    }
    for hit in hits {
        println!("{:.3}  {}", hit.score, hit.path);
    }
}

fn search(args: &Search) -> Result<i32> {
    let query = args.query.join(" ");
    let Some(index) = open(args.verbose, "Query", &query)? else {
        return Ok(1);
    };
    print(
        &index.search(&query, args.top_k, None)?,
        "No results found.",
    );
    Ok(0)
}

fn duplicates(args: &Duplicates) -> Result<i32> {
    let Some(index) = open(args.verbose, "File", &args.file)? else {
        return Ok(1);
    };
    match index.duplicates(Path::new(&args.file), args.threshold, None)? {
        Ok(hits) => {
            print(&hits, "No duplicates found.");
            Ok(0)
        }
        Err(message) => {
            eprintln!("Error: {message}");
            Ok(1)
        }
    }
}
