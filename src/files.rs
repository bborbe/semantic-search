//! Choosing which files belong to the index.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use walkdir::WalkDir;

use crate::patterns::Patterns;
use crate::text::is_space;

pub const IGNORE_FILE: &str = ".semanticignore";
const MAX_IGNORE_FILE_SIZE: u64 = 1024 * 1024;

/// One vault root with its compiled `.semanticignore` rules.
#[derive(Clone, Debug)]
pub struct Root {
    path: PathBuf,
    resolved: PathBuf,
    rules: Patterns,
}

impl Root {
    pub fn open(path: &Path) -> Self {
        let resolved = resolve(path);
        let rules = load_rules(&resolved);
        Self {
            path: path.to_owned(),
            resolved,
            rules,
        }
    }

    /// The root as configured; indexed paths start with it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The root with symlinks resolved.
    pub fn resolved(&self) -> &Path {
        &self.resolved
    }

    /// Read `.semanticignore` again.
    pub fn reload(&mut self) {
        self.rules = load_rules(&self.resolved);
    }

    /// Whether the rules exclude this file. Files outside the root never are.
    pub fn is_ignored(&self, file: &Path) -> bool {
        // Listed files start with the root as configured, which can be relative
        // or a symlink. File events can name the resolved root instead.
        let Ok(relative) = file
            .strip_prefix(&self.path)
            .or_else(|_| file.strip_prefix(&self.resolved))
        else {
            return false;
        };
        relative == Path::new(IGNORE_FILE) || self.rules.ignore(relative)
    }

    /// All notes below this root that belong to the index.
    pub fn notes(&self) -> impl Iterator<Item = PathBuf> + '_ {
        notes(&self.path).filter(|path| !self.is_ignored(path))
    }
}

/// All notes below a folder, whatever the ignore rules say.
pub fn notes(folder: &Path) -> impl Iterator<Item = PathBuf> {
    WalkDir::new(folder)
        .into_iter()
        .filter_map(|entry| {
            entry
                .map_err(|e| log::warn!("Cannot list a folder: {e}"))
                .ok()
        })
        .filter(|entry| entry.depth() > 0 && !entry.file_type().is_dir())
        .map(|entry| entry.into_path())
        .filter(|path| is_note(path))
}

fn is_note(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.ends_with(".md") && !path.to_string_lossy().contains(".semantic-search")
}

/// Whether a file exists under exactly this name below the root. On a file
/// system that ignores case, `Note.md` still opens after it, or a folder above
/// it, was renamed to `note.md`.
pub fn is_present(path: &Path, root: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let (Ok(relative), Ok(real)) = (path.strip_prefix(root), path.canonicalize()) else {
        return true;
    };
    // Compare with the names on disk from the end. Behind a symlink the real
    // path is a different one, so the comparison stops there.
    let below_root = relative.components().count();
    let mut given = path;
    for (name, real) in path.iter().rev().zip(real.iter().rev()).take(below_root) {
        if given.is_symlink() {
            return true;
        }
        if name != real {
            let lower = |name: &std::ffi::OsStr| name.to_string_lossy().to_lowercase();
            return lower(name) != lower(real);
        }
        given = given.parent().unwrap_or(given);
    }
    true
}

/// Resolve symlinks and `..`. A path that does not exist keeps its missing
/// part.
pub fn resolve(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return resolved;
    }
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut resolved = PathBuf::new();
    for part in absolute.components() {
        match part {
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::CurDir => {}
            other => {
                resolved.push(other);
                if let Ok(real) = resolved.canonicalize() {
                    resolved = real;
                }
            }
        }
    }
    resolved
}

fn load_rules(root: &Path) -> Patterns {
    match read_rules(root) {
        Ok(rules) => rules,
        Err(e) => {
            log::error!("Ignoring no files below {}: {e:#}", root.display());
            Patterns::default()
        }
    }
}

fn read_rules(root: &Path) -> Result<Patterns> {
    let file = root.join(IGNORE_FILE);
    if !file.exists() {
        return Ok(Patterns::default());
    }
    let size = file
        .metadata()
        .context("cannot stat the ignore file")?
        .len();
    anyhow::ensure!(
        size <= MAX_IGNORE_FILE_SIZE,
        "{} exceeds 1 MiB",
        file.display()
    );
    let bytes = std::fs::read(&file).context("cannot read the ignore file")?;

    let mut rules = Patterns::default();
    for (number, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
        let line = line.trim_matches(is_space);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Err(e) = rules.add(line) {
            log::error!(
                "Skipping malformed pattern on line {} of {}: {e:#}",
                number + 1,
                file.display()
            );
        }
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree(files: &[&str], rules: &str) -> (tempfile::TempDir, Root) {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        fs::write(dir.path().join(IGNORE_FILE), rules).unwrap();
        let root = Root::open(&resolve(dir.path()));
        (dir, root)
    }

    fn names(root: &Root) -> Vec<String> {
        let mut names: Vec<String> = root
            .notes()
            .map(|p| p.strip_prefix(root.path()).unwrap().display().to_string())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn applies_gitignore_rules() {
        let (_dir, root) = tree(
            &[
                "a.md",
                "x.txt",
                "old/b.md",
                "s/draft.md",
                "top.md",
                "s/top.md",
                ".h/c.md",
                "k/1.md",
                "k/2.md",
            ],
            "# comment\nold/\n**/draft.md\n/top.md\nk/*\n!k/2.md\n",
        );
        assert_eq!(names(&root), [".h/c.md", "a.md", "k/2.md", "s/top.md"]);
    }

    #[test]
    fn the_last_matching_line_decides() {
        let files = &["archive/README.md", "archive/a.md", "README.md"];
        let (_dir, root) = tree(files, "!README.md\narchive/\n");
        assert_eq!(names(&root), ["README.md"]);
        let (_dir, root) = tree(files, "archive/\n!README.md\n");
        assert_eq!(names(&root), ["README.md", "archive/README.md"]);
    }

    #[test]
    fn reload_picks_up_new_rules() {
        let (dir, mut root) = tree(&["a.md", "b.md"], "");
        fs::write(dir.path().join(IGNORE_FILE), "a.md").unwrap();
        root.reload();
        assert_eq!(names(&root), ["b.md"]);
    }

    #[test]
    fn rules_apply_below_a_symlinked_root() {
        let (dir, _) = tree(&["a.md", "old/b.md"], "/old/\n");
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("vault");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let root = Root::open(&link);
        assert_eq!(names(&root), ["a.md"]);
        assert!(root.is_ignored(&link.join("old/b.md")));
        assert!(root.is_ignored(&resolve(dir.path()).join("old/b.md")));
        assert!(!root.is_ignored(&resolve(dir.path()).join("a.md")));
    }

    #[test]
    fn rules_apply_below_a_relative_root() {
        // Tests run in the folder of the crate, so this needs no other one.
        let dir = tempfile::tempdir_in(".").unwrap();
        fs::create_dir(dir.path().join("old")).unwrap();
        fs::write(dir.path().join("a.md"), "x").unwrap();
        fs::write(dir.path().join("old/b.md"), "x").unwrap();
        fs::write(dir.path().join(IGNORE_FILE), "/old/\n").unwrap();
        let relative = Path::new(".").join(dir.path().file_name().unwrap());
        let root = Root::open(&relative);
        assert_eq!(names(&root), ["a.md"]);
        assert!(root.is_ignored(&resolve(&relative).join("old/b.md")));
    }

    #[test]
    fn resolves_links_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let base = resolve(dir.path());
        fs::create_dir(base.join("real")).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
        assert_eq!(
            resolve(&base.join("link/../link/new.md")),
            base.join("real/new.md")
        );
    }
}
