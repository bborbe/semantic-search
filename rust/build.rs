//! Takes the version from the changelog: a release commit renames its
//! `## Unreleased` section to the version, so the tagged source always names it.

use std::fs;

const CHANGELOG: &str = "../CHANGELOG.md";

fn main() {
    println!("cargo:rerun-if-changed={CHANGELOG}");
    let text = fs::read_to_string(CHANGELOG).unwrap_or_default();
    let mut titles = text.lines().filter_map(|line| line.strip_prefix("## "));
    let released = |title: &str| title.trim().strip_prefix('v').map(str::to_owned);
    let version = match titles.next() {
        Some(first) => released(first).unwrap_or_else(|| {
            let last = titles.find_map(released);
            format!("{}+unreleased", last.as_deref().unwrap_or("0.0.0"))
        }),
        None => "0.0.0+unknown".to_owned(),
    };
    println!("cargo:rustc-env=SEMANTIC_SEARCH_VERSION={version}");
}
