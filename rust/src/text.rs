//! Reading notes and preparing the weighted text that gets embedded.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use regex::Regex;

use crate::pyyaml::{safe_load, Value};

const BODY_WORDS: usize = 500;

static INLINE_TAG: LazyLock<Regex> = LazyLock::new(|| {
    // A literal pattern, covered by the tests.
    Regex::new(r"#([\p{L}\p{N}_\-/]+)").expect("literal pattern compiles")
});

/// Read a note as Python's text mode does: UTF-8, else Latin-1, with all line
/// endings turned into `\n`.
pub fn read_note(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => e.as_bytes().iter().map(|b| char::from(*b)).collect(),
    };
    if text.contains('\r') {
        Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Ok(text)
    }
}

/// Whitespace as `str.isspace` sees it.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `str.split()` without arguments.
pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_space).filter(|w| !w.is_empty())
}

fn is_word(c: char) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        // A literal pattern, covered by the tests.
        Regex::new(r"^[\p{L}\p{N}_]$").expect("literal pattern compiles")
    });
    c == '_'
        || c.is_ascii_alphanumeric()
        || (!c.is_ascii() && WORD.is_match(c.encode_utf8(&mut [0; 4])))
}

fn inline_tags(body: &str) -> impl Iterator<Item = &str> {
    INLINE_TAG.captures_iter(body).filter_map(move |m| {
        let start = m.get(0)?.start();
        let glued = body[..start].chars().next_back().is_some_and(is_word);
        if glued {
            None
        } else {
            m.get(1).map(|tag| tag.as_str())
        }
    })
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.iter().map(Value::py_str).collect(),
        single => vec![single.py_str()],
    }
}

/// Split a note into its metadata and its body.
///
/// Metadata that is not a mapping is an error, as it is in the Python service.
fn split_frontmatter<'a>(path: &Path, content: &'a str) -> Result<(Value, &'a str)> {
    let none = Value::Map(vec![]);
    let Some(rest) = content.strip_prefix("---") else {
        return Ok((none, content));
    };
    let Some(end) = rest.find("---") else {
        return Ok((none, content));
    };
    let body = strip(&rest[end + 3..]);
    match safe_load(strip(&rest[..end])) {
        Err(e) => {
            log::warn!("Failed to parse frontmatter in {}: {e:#}", path.display());
            Ok((none, body))
        }
        Ok(map @ Value::Map(_)) => Ok((map, body)),
        Ok(value) if !value.truthy() => Ok((none, body)),
        Ok(_) => bail!("frontmatter in {} is not a mapping", path.display()),
    }
}

/// Build the weighted text for a note; see the contract for the weights.
pub fn prepare(path: &Path, content: &str) -> Result<String> {
    let mut parts: Vec<String> = Vec::new();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = stem.replace(['-', '_'], " ");
    parts.extend(std::iter::repeat_n(name, 3));

    let (meta, body) = split_frontmatter(path, content)?;
    let field = |key: &str| meta.get(key).filter(|v| v.truthy());

    if let Some(title) = field("title") {
        parts.extend(std::iter::repeat_n(title.py_str(), 3));
    }

    let mut seen = HashSet::new();
    let mut labels: Vec<String> = field("tags")
        .map(strings)
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .chain(inline_tags(body))
        .map(str::to_lowercase)
        .filter(|tag| seen.insert(tag.clone()))
        .collect();
    labels.extend(field("aliases").map(strings).unwrap_or_default());
    if !labels.is_empty() {
        parts.extend(std::iter::repeat_n(labels.join(" "), 2));
    }

    if let Some(heading) = body
        .split('\n')
        .map(strip)
        .find_map(|l| l.strip_prefix("# "))
    {
        parts.extend(std::iter::repeat_n(strip(heading).to_owned(), 2));
    }

    let body_words: Vec<&str> = words(body).take(BODY_WORDS).collect();
    if !body_words.is_empty() {
        parts.push(body_words.join(" "));
    }
    Ok(parts.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(content: &str) -> String {
        prepare(Path::new("/v/my-note_a.md"), content).unwrap()
    }

    #[test]
    fn weights_every_part() {
        let text =
            prepared("---\ntitle: T\ntags: [B, a]\naliases: Al\n---\n# Head\nx #a #New y#no");
        assert_eq!(
            text,
            "my note a\nmy note a\nmy note a\nT\nT\nT\nb a new Al\nb a new Al\nHead\nHead\n# Head x #a #New y#no"
        );
    }

    #[test]
    fn marker_inside_a_value_ends_the_frontmatter() {
        assert!(prepared("---\ntitle: a---b\n---\nx").ends_with("a\na\na\nb --- x"));
    }

    #[test]
    fn unclosed_or_broken_frontmatter_keeps_the_body() {
        assert!(prepared("---\ntitle: T").ends_with("--- title: T"));
        assert!(prepared("---\ntitle: [T\n---\nbody").ends_with("my note a\nbody"));
    }

    #[test]
    fn frontmatter_that_is_no_mapping_is_an_error() {
        assert!(prepare(Path::new("a.md"), "---\njust text\n---\nx").is_err());
        assert!(prepare(Path::new("a.md"), "---\n---\nx").is_ok());
    }

    #[test]
    fn body_is_cut_after_500_words() {
        let text = prepared(&"w ".repeat(600));
        assert_eq!(words(text.lines().last().unwrap()).count(), 500);
    }

    #[test]
    fn reads_latin1_and_foreign_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        std::fs::write(&path, b"caf\xe9\r\nb\rc").unwrap();
        assert_eq!(read_note(&path).unwrap(), "caf\u{e9}\nb\nc");
    }
}
