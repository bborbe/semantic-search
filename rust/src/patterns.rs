//! The pattern language of `.semanticignore`.
//!
//! It is close to gitignore, but follows the Python service where the two
//! differ: `docs/*` covers only the files directly in `docs`, and a file can be
//! brought back even if its folder is excluded.

use std::path::Path;

use anyhow::{bail, ensure, Result};
use regex::Regex;

/// Compiled patterns; the last one that matches a file decides.
#[derive(Clone, Debug, Default)]
pub struct Patterns(Vec<Pattern>);

#[derive(Clone, Debug)]
struct Pattern {
    regex: Regex,
    ignores: bool,
}

impl Patterns {
    /// Add a pattern. A line that is not a valid pattern changes nothing.
    pub fn add(&mut self, line: &str) -> Result<()> {
        let (glob, ignores) = match line.strip_prefix('!') {
            Some(rest) => (rest, false),
            None => (line, true),
        };
        let regex = Regex::new(&regex_of(glob)?)?;
        self.0.push(Pattern { regex, ignores });
        Ok(())
    }

    /// Whether a file, given relative to the root, is ignored.
    pub fn ignore(&self, file: &Path) -> bool {
        let file = file.to_string_lossy();
        let deciding = self.0.iter().rev().find(|p| p.regex.is_match(&file));
        deciding.is_some_and(|p| p.ignores)
    }
}

fn regex_of(glob: &str) -> Result<String> {
    ensure!(!glob.is_empty(), "the pattern is empty");
    if glob == "/" {
        return Ok(".".into());
    }
    let (glob, folder_only) = match glob.strip_suffix('/') {
        Some(rest) => (rest, true),
        None => (glob, false),
    };
    // A slash before the end ties the pattern to the root.
    let rooted = glob.contains('/');
    let glob = glob.strip_prefix('/').unwrap_or(glob);

    let mut parts: Vec<&str> = glob.split('/').collect();
    if !rooted {
        parts.insert(0, "**");
    }
    if folder_only {
        parts.push("**");
    }
    parts.dedup_by(|a, b| a == b && *a == "**");
    match parts[..] {
        // Everything, or everything that is in some folder.
        ["**"] | ["**", "*"] if !folder_only => return Ok(".".into()),
        ["**"] | ["**", "*", "**"] => return Ok("/".into()),
        _ => {}
    }

    let mut regex = String::from("^");
    let last = parts.len() - 1;
    for (i, part) in parts.iter().enumerate() {
        if *part == "**" {
            regex.push_str(match i {
                0 => "(?:.+/)?",
                _ if i == last => "/",
                _ => "(?:/.+)?",
            });
            continue;
        }
        if i > 1 || (i == 1 && parts[0] != "**") {
            regex.push('/');
        }
        match *part {
            "*" if i == last => regex.push_str("[^/]+/?$"),
            "*" => regex.push_str("[^/]+"),
            _ => {
                push_part(&mut regex, part)?;
                if i == last {
                    regex.push_str("(?:/|$)");
                }
            }
        }
    }
    Ok(regex)
}

/// Append the regex for one part of a path.
fn push_part(regex: &mut String, part: &str) -> Result<()> {
    let mut rest = part;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '*' => regex.push_str("[^/]*"),
            '?' => regex.push_str("[^/]"),
            '\\' => {
                let Some(literal) = rest.chars().next() else {
                    bail!("nothing follows the last backslash");
                };
                rest = &rest[literal.len_utf8()..];
                push_literal(regex, literal);
            }
            '[' => match split_set(rest) {
                Some((negated, set, after)) => {
                    regex.push_str(if negated { "[^" } else { "[" });
                    for c in set.chars() {
                        match c {
                            '-' => regex.push('-'),
                            c => push_literal(regex, c),
                        }
                    }
                    regex.push(']');
                    rest = after;
                }
                // Without an end it is an ordinary bracket.
                None => push_literal(regex, c),
            },
            c => push_literal(regex, c),
        }
    }
    Ok(())
}

fn push_literal(regex: &mut String, c: char) {
    regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
}

/// Split the text after `[` into: negated or not, the characters, the rest.
fn split_set(text: &str) -> Option<(bool, &str, &str)> {
    let set = text.strip_prefix(['!', '^']);
    let (negated, set) = (set.is_some(), set.unwrap_or(text));
    // A bracket in first place belongs to the set.
    let skip = usize::from(set.starts_with(']'));
    let end = skip + set[skip..].find(']')?;
    Some((negated, &set[..end], &set[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_like_the_python_service() {
        let cases = [
            ("*.md", "a/x.md", true),
            ("a", "b/a/x.md", true),
            ("/a", "b/a/x.md", false),
            ("a/", "a", false),
            ("docs/*", "docs/x.md", true),
            ("docs/*", "docs/a/x.md", false),
            ("docs/**", "docs/a/x.md", true),
            ("a/**/x.md", "a/x.md", true),
            ("a/**/x.md", "a/b/c/x.md", true),
            ("**/", "x.md", false),
            ("**/", "a/x.md", true),
            ("*", "x.md", true),
            ("[!x].md", "x.md", false),
            ("[]a].md", "].md", true),
            ("[a-c&].md", "&.md", true),
            ("x[.md", "x[.md", true),
            (r"\*.md", "x.md", false),
            (r"\!x.md", "!x.md", true),
        ];
        for (pattern, file, expected) in cases {
            let mut patterns = Patterns::default();
            patterns.add(pattern).unwrap();
            let found = patterns.ignore(Path::new(file));
            assert_eq!(found, expected, "{pattern} on {file}");
        }
    }

    #[test]
    fn refuses_invalid_patterns() {
        for bad in ["", "!", "a\\", "[c-a]"] {
            assert!(Patterns::default().add(bad).is_err(), "{bad}");
        }
    }
}
