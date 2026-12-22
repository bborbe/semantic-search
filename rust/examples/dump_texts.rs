//! Print an MD5 of the prepared text of every note, for `scripts/rust-compare-texts.py`.

use std::path::Path;

use md5::{Digest, Md5};
use semantic_search::{files::Root, text};

fn main() {
    for root in std::env::args().skip(1) {
        for note in Root::open(Path::new(&root)).notes() {
            let digest = text::read_note(&note)
                .and_then(|content| text::prepare(&note, &content))
                .map_or("error".into(), |t| {
                    Md5::digest(t.as_bytes())
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                });
            println!("{digest}\t{}", note.display());
        }
    }
}
