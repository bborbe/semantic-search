//! The searchable index: building, updating, saving and querying.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{ensure, Context, Result};
use md5::{Digest, Md5};

use crate::embed::{Embedder, MODEL};
use crate::files::{self, resolve, Root, IGNORE_FILE};
use crate::text;
use crate::vectors::Table;

pub const DUPLICATE_THRESHOLD: f64 = 0.85;

/// Saving rewrites the whole file, so steady changes must not cause steady
/// saves. Whatever a crash loses is found again by `reconcile`.
const SAVE_INTERVAL: Duration = Duration::from_secs(2 * 60 * 60);

/// Changes this close before a save may not have been indexed yet.
const RECONCILE_MARGIN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    pub score: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    pub path: String,
    pub content: String,
    pub mode: &'static str,
}

#[derive(Debug, PartialEq)]
pub enum ContentError {
    OutsideRoots,
    NotFound,
    Unreadable,
}

/// What to return of a file.
#[derive(Clone, Debug, Default)]
pub struct Excerpt {
    pub snippet: bool,
    pub query: Option<String>,
    pub context_lines: i64,
}

#[derive(Default)]
struct SaveState {
    pending: bool,
    last: Option<Instant>,
}

pub struct Index {
    embedder: Arc<dyn Embedder>,
    roots: RwLock<Vec<Root>>,
    table: RwLock<Table>,
    file: PathBuf,
    save: Mutex<SaveState>,
    /// While a rebuild runs: the paths that changed meanwhile, and whether
    /// each one still exists.
    rebuild: Mutex<Option<BTreeMap<PathBuf, bool>>>,
}

// A panic in one thread must not take the service down, and every critical
// section below leaves the data consistent, so poisoning is ignored.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}
fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// The index file for a set of roots, next to the Python service's own cache.
pub fn index_file(roots: &[PathBuf]) -> Result<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = || set("HOME").context("HOME is not set");
    let cache = if cfg!(target_os = "macos") {
        home()?.join("Library/Caches")
    } else {
        match set("XDG_CACHE_HOME") {
            Some(cache) => cache,
            None => home()?.join(".cache"),
        }
    };
    let joined: Vec<String> = roots
        .iter()
        .map(|r| resolve(r).display().to_string())
        .collect();
    let digest = Md5::digest(joined.join(",").as_bytes());
    let name: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    Ok(cache
        .join("semantic-search")
        .join(name)
        .join("rust/index.bin"))
}

impl Index {
    /// Load the index for these roots and bring it up to date, or build it.
    pub fn open(roots: &[PathBuf], embedder: Arc<dyn Embedder>) -> Result<Self> {
        Self::open_at(index_file(roots)?, roots, embedder)
    }

    pub fn open_at(file: PathBuf, roots: &[PathBuf], embedder: Arc<dyn Embedder>) -> Result<Self> {
        let (index, usable) = Self::prepare(file, roots, embedder);
        index.catch_up(usable);
        Ok(index)
    }

    /// Read the index file. Returns whether it was usable; either way
    /// `catch_up` has to follow before the index is complete.
    pub fn prepare(file: PathBuf, roots: &[PathBuf], embedder: Arc<dyn Embedder>) -> (Self, bool) {
        let mut table = Table::new(embedder.dimension());
        let mut usable = false;
        if file.exists() {
            match Table::load(&file, MODEL, embedder.dimension()) {
                Ok(loaded) => {
                    log::info!("Loaded index with {} entries", loaded.len());
                    table = loaded;
                    usable = true;
                }
                Err(e) => log::warn!("Discarding unusable index {}: {e:#}", file.display()),
            }
        }
        let index = Self {
            roots: RwLock::new(roots.iter().map(|r| Root::open(r)).collect()),
            table: RwLock::new(table),
            embedder,
            file,
            save: Mutex::default(),
            rebuild: Mutex::default(),
        };
        (index, usable)
    }

    /// Apply what changed since the index was saved, or build it.
    pub fn catch_up(&self, usable: bool) {
        if usable {
            self.reconcile();
        } else {
            self.guarded_rebuild("Building the initial index");
        }
    }

    /// Indexed notes below these folders, plus the notes that are there now.
    pub fn notes_below(&self, folders: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
        let below = |path: &Path| folders.iter().any(|folder| path.starts_with(folder));
        let known = read(&self.table);
        let known = known.paths().iter().filter(|p| below(p)).cloned();
        known
            .chain(
                folders
                    .iter()
                    .filter(|f| f.is_dir())
                    .flat_map(|f| files::notes(f)),
            )
            .collect()
    }

    pub fn len(&self) -> usize {
        read(&self.table).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn vector(&self, path: &Path) -> Result<Vec<f32>> {
        self.embedder
            .embed(&text::prepare(path, &text::read_note(path)?)?)
    }

    /// Rebuild from the files on disk. Returns false when a rebuild is
    /// already running. Queries keep using the old index meanwhile.
    pub fn rebuild(&self) -> bool {
        self.guarded_rebuild("Manual reindex requested, rebuilding index")
    }

    fn guarded_rebuild(&self, reason: &str) -> bool {
        {
            let mut running = lock(&self.rebuild);
            if running.is_some() {
                log::info!("A rebuild is already in progress");
                return false;
            }
            *running = Some(BTreeMap::new());
        }
        log::info!("{reason}");
        // Clears the marker even if the build panics.
        struct Running<'a>(&'a Index);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                *lock(&self.0.rebuild) = None;
            }
        }
        let running = Running(self);

        let table = self.build();
        let count = table.len();
        *write(&self.table) = table;
        let changed = lock(&self.rebuild).take().unwrap_or_default();
        drop(running);
        for (path, exists) in changed {
            if exists {
                self.update_logged(&path);
            } else {
                self.remove(&path);
            }
        }
        self.save_logged();
        log::info!("Rebuilt index with {count} files");
        true
    }

    fn build(&self) -> Table {
        let mut table = Table::new(self.embedder.dimension());
        let roots = read(&self.roots).clone();
        for root in &roots {
            for path in root.notes() {
                let added = self.vector(&path).and_then(|v| table.put(path.clone(), &v));
                match added {
                    Err(e) => log::error!("Failed to index {}: {e:#}", path.display()),
                    Ok(()) if table.len().is_multiple_of(1000) => {
                        log::info!("Indexed {} files...", table.len())
                    }
                    Ok(()) => {}
                }
            }
        }
        table
    }

    /// Apply everything that changed on disk since the last save.
    pub fn reconcile(&self) {
        let saved = self.file.metadata().and_then(|m| m.modified()).ok();
        let since = saved
            .and_then(|t| t.checked_sub(RECONCILE_MARGIN))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let roots = read(&self.roots).clone();
        let modified = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
        let changed: Vec<PathBuf> = roots
            .iter()
            .flat_map(Root::notes)
            .filter(|p| modified(p).is_some_and(|t| t > since) || !read(&self.table).contains(p))
            .collect();
        let gone: Vec<PathBuf> = read(&self.table)
            .paths()
            .iter()
            .filter(|p| !p.exists())
            .cloned()
            .collect();
        if changed.is_empty() && gone.is_empty() {
            return;
        }
        // Saving halfway would move the reference time past files that are
        // not indexed yet, so the only save comes at the end.
        lock(&self.save).last = Some(Instant::now());
        for path in &gone {
            self.remove(path);
        }
        for path in &changed {
            self.update_logged(path);
        }
        self.save_logged();
        log::info!(
            "Reconciled: {} changed or new, {} removed",
            changed.len(),
            gone.len()
        );
    }

    /// Add a file or refresh it. Files that do not belong to the index are left out.
    pub fn update(&self, path: &Path) -> Result<()> {
        if !path.exists() || path.extension().is_none_or(|e| e != "md") {
            return Ok(());
        }
        if self.is_ignored(path) {
            return Ok(());
        }
        let vector = self.vector(path)?;
        write(&self.table).put(path.to_owned(), &vector)?;
        self.changed(path, true);
        log::info!("Indexed {}", path.display());
        Ok(())
    }

    fn update_logged(&self, path: &Path) {
        if let Err(e) = self.update(path) {
            log::error!("Failed to index {}: {e:#}", path.display());
        }
    }

    pub fn remove(&self, path: &Path) {
        let removed = write(&self.table).remove(path);
        // Recorded even if unknown: a running rebuild may have read the file already.
        self.changed(path, false);
        if removed {
            log::info!("Removed {}", path.display());
        }
    }

    fn changed(&self, path: &Path, exists: bool) {
        if let Some(changes) = lock(&self.rebuild).as_mut() {
            changes.insert(path.to_owned(), exists);
        }
        lock(&self.save).pending = true;
    }

    /// Whether the rules of the root that owns this file exclude it.
    pub fn is_ignored(&self, path: &Path) -> bool {
        let resolved = resolve(path);
        read(&self.roots)
            .iter()
            .find(|root| resolved.starts_with(root.resolved()))
            .is_some_and(|root| root.is_ignored(path))
    }

    /// If this is an ignore file, reload the rules of its root and return true.
    pub fn reload_ignore_rules(&self, path: &Path) -> bool {
        if path.file_name().is_none_or(|name| name != IGNORE_FILE) {
            return false;
        }
        let resolved = resolve(path);
        let mut roots = write(&self.roots);
        match roots
            .iter_mut()
            .find(|root| resolved.starts_with(root.resolved()))
        {
            Some(root) => {
                root.reload();
                log::info!("Reloaded the ignore rules of {}", root.path().display());
                true
            }
            None => false,
        }
    }

    /// Save pending changes when the interval has passed, or at once with `force`.
    pub fn save_pending(&self, force: bool) {
        let due = {
            let state = lock(&self.save);
            state.pending && (force || state.last.is_none_or(|t| t.elapsed() >= SAVE_INTERVAL))
        };
        if due {
            self.save_logged();
        }
    }

    fn save_logged(&self) {
        // Set first: a failing disk is then retried once per interval, and a
        // change made during the save stays pending.
        *lock(&self.save) = SaveState {
            pending: false,
            last: Some(Instant::now()),
        };
        let saved = read(&self.table).save(&self.file, MODEL);
        match saved {
            Ok(()) => log::info!("Index saved"),
            Err(e) => {
                lock(&self.save).pending = true;
                log::error!("Index not saved: {e:#}");
            }
        }
    }

    /// The best matches, only from below `scope` when one is given.
    pub fn search(&self, query: &str, top_k: i64, scope: Option<&[PathBuf]>) -> Result<Vec<Hit>> {
        if self.is_empty() {
            return Ok(vec![]);
        }
        ensure!(top_k > 0, "top_k must be positive");
        let vector = self.embedder.embed(query)?;
        let scope = scope.map(Scope::new);
        let table = read(&self.table);
        Ok(table
            .ranked(&vector)
            .into_iter()
            .filter(|(_, path)| scope.as_ref().is_none_or(|s| s.contains(path)))
            .take(usize::try_from(top_k)?)
            .map(|(score, path)| Hit {
                path: path.display().to_string(),
                score: score.into(),
            })
            .collect())
    }

    /// Notes that are similar to a file. The inner error is meant for the
    /// caller, the outer one is an internal failure.
    pub fn duplicates(
        &self,
        file: &Path,
        threshold: f64,
        scope: Option<&[PathBuf]>,
    ) -> Result<Result<Vec<Hit>, String>> {
        let candidate = read(&self.roots)
            .iter()
            .map(|root| root.path().join(file))
            .find(|p| p.exists());
        let file = match candidate {
            Some(found) if !file.is_absolute() => found,
            _ => file.to_owned(),
        };
        if !file.exists() {
            return Ok(Err(format!("File not found: {}", file.display())));
        }
        let vector = self.vector(&file)?;
        let itself = resolve(&file);
        let scope = scope.map(Scope::new);
        let table = read(&self.table);
        Ok(Ok(table
            .ranked(&vector)
            .into_iter()
            .take_while(|(score, _)| f64::from(*score) > threshold)
            .filter(|(_, path)| scope.as_ref().is_none_or(|s| s.contains(path)))
            .filter(|(_, path)| resolve(path) != itself)
            .map(|(score, path)| Hit {
                path: path.display().to_string(),
                score: score.into(),
            })
            .collect()))
    }

    /// The content of a file below the scope, or below any root without one.
    pub fn content(
        &self,
        path: &str,
        excerpt: &Excerpt,
        scope: Option<&[PathBuf]>,
    ) -> Result<Content, ContentError> {
        let resolved = resolve(Path::new(path));
        let allowed = match scope {
            Some(roots) => Scope::new(roots),
            None => Scope(
                read(&self.roots)
                    .iter()
                    .map(|r| r.resolved().to_owned())
                    .collect(),
            ),
        };
        // Checked before existence, so nobody can probe for files elsewhere.
        if !allowed.0.iter().any(|root| resolved.starts_with(root)) {
            return Err(ContentError::OutsideRoots);
        }
        if !resolved.exists() {
            return Err(ContentError::NotFound);
        }
        let full = text::read_note(&resolved).map_err(|e| {
            log::warn!("{e:#}");
            ContentError::Unreadable
        })?;
        let path = resolved.display().to_string();
        Ok(if excerpt.snippet {
            Content {
                path,
                content: snippet(&full, excerpt),
                mode: "snippet",
            }
        } else {
            Content {
                path,
                content: full,
                mode: "full",
            }
        })
    }
}

/// Roots with symlinks resolved, for repeated membership checks.
struct Scope(Vec<PathBuf>);

impl Scope {
    fn new(roots: &[PathBuf]) -> Self {
        Self(roots.iter().map(|r| resolve(r)).collect())
    }

    fn contains(&self, path: &Path) -> bool {
        let resolved = resolve(path);
        self.0.iter().any(|root| resolved.starts_with(root))
    }
}

/// The lines around the best match, or the head of the file without a match.
fn snippet(content: &str, excerpt: &Excerpt) -> String {
    let around = usize::try_from(excerpt.context_lines).unwrap_or(0);
    let lines: Vec<&str> = content.split('\n').collect();
    let query = excerpt.query.as_deref().unwrap_or_default().to_lowercase();
    let wanted: Vec<&str> = text::words(&query).collect();
    let mut best = (0, 0);
    for (number, line) in lines.iter().enumerate() {
        let line = line.to_lowercase();
        let score = wanted.iter().filter(|word| line.contains(**word)).count();
        if score > best.0 {
            best = (score, number);
        }
    }
    let (start, end) = match best {
        (0, _) => (0, around.saturating_mul(2).saturating_add(1)),
        (_, line) => (
            line.saturating_sub(around),
            line.saturating_add(around).saturating_add(1),
        ),
    };
    lines[start..end.min(lines.len())].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::FakeEmbedder;
    use std::fs;

    struct Vault {
        dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Vault {
        fn new(notes: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = resolve(dir.path()).join("vault");
            for (name, body) in notes {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, body).unwrap();
            }
            Self { dir, root }
        }

        fn file(&self) -> PathBuf {
            self.dir.path().join("cache/rust/index.bin")
        }

        fn open(&self) -> Index {
            Index::open_at(
                self.file(),
                std::slice::from_ref(&self.root),
                Arc::new(FakeEmbedder),
            )
            .unwrap()
        }

        fn age_index(&self, by: Duration) {
            let file = fs::File::options().write(true).open(self.file()).unwrap();
            file.set_modified(SystemTime::now() - by).unwrap();
        }
    }

    fn best(index: &Index, query: &str) -> String {
        let hits = index.search(query, 1, None).unwrap();
        Path::new(&hits[0].path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    const NOTES: &[(&str, &str)] = &[
        ("apple.md", "apple tart recipe"),
        ("sub/kafka.md", "kafka broker backup"),
        ("tart.md", "apple tart recipe baking"),
    ];

    #[test]
    fn finds_notes_within_a_scope() {
        let vault = Vault::new(NOTES);
        let index = vault.open();
        assert_eq!(best(&index, "kafka backup"), "kafka.md");
        let scope = [vault.root.join("sub")];
        let hits = index.search("apple tart", 5, Some(&scope)).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("sub/kafka.md"));
        assert!(index.search("x", 0, None).is_err());
    }

    #[test]
    fn finds_duplicates_but_not_the_file_itself() {
        let vault = Vault::new(NOTES);
        let index = vault.open();
        let hits = index
            .duplicates(Path::new("apple.md"), 0.4, None)
            .unwrap()
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("tart.md"));
        let missing = index.duplicates(Path::new("no.md"), 0.5, None).unwrap();
        assert_eq!(missing, Err("File not found: no.md".to_owned()));
    }

    #[test]
    fn updates_and_removes_files() {
        let vault = Vault::new(NOTES);
        let index = vault.open();
        let new = vault.root.join("zebra.md");
        fs::write(&new, "zebra stripes").unwrap();
        index.update(&new).unwrap();
        assert_eq!(best(&index, "zebra stripes"), "zebra.md");
        index.remove(&new);
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn reopening_applies_what_changed_meanwhile() {
        let vault = Vault::new(NOTES);
        drop(vault.open());
        vault.age_index(Duration::from_secs(3600));
        fs::remove_file(vault.root.join("tart.md")).unwrap();
        fs::write(vault.root.join("apple.md"), "submarine periscope").unwrap();
        fs::write(vault.root.join("new.md"), "volcano lava").unwrap();
        let index = vault.open();
        assert_eq!(index.len(), 3);
        assert_eq!(best(&index, "submarine periscope"), "apple.md");
        assert_eq!(best(&index, "volcano lava"), "new.md");
    }

    #[test]
    fn a_damaged_index_is_rebuilt_and_the_python_cache_stays() {
        let vault = Vault::new(NOTES);
        let python = vault.dir.path().join("cache/vector_index.faiss");
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, "python data").unwrap();
        let before = python.metadata().unwrap().modified().unwrap();
        drop(vault.open());
        let good = fs::read(vault.file()).unwrap();
        fs::write(vault.file(), &good[..good.len() / 2]).unwrap();
        assert_eq!(best(&vault.open(), "kafka backup"), "kafka.md");
        assert_eq!(fs::read(vault.file()).unwrap().len(), good.len());
        assert_eq!(fs::read(&python).unwrap(), b"python data");
        assert_eq!(python.metadata().unwrap().modified().unwrap(), before);
    }

    #[test]
    fn saves_are_throttled_unless_forced() {
        let vault = Vault::new(NOTES);
        let index = vault.open();
        let saved = fs::read(vault.file()).unwrap();
        index.remove(&vault.root.join("apple.md"));
        index.save_pending(false);
        assert_eq!(fs::read(vault.file()).unwrap(), saved);
        index.save_pending(true);
        assert_ne!(fs::read(vault.file()).unwrap(), saved);
    }

    /// Changes a note while the rebuild is embedding, and tries a second rebuild.
    struct Meddler {
        index: std::sync::OnceLock<std::sync::Weak<Index>>,
        note: PathBuf,
        done: Mutex<bool>,
    }

    impl Embedder for Meddler {
        fn dimension(&self) -> usize {
            FakeEmbedder.dimension()
        }
        fn embed(&self, text: &str) -> Result<Vec<f32>> {
            if let Some(index) = self.index.get().and_then(std::sync::Weak::upgrade) {
                if !std::mem::replace(&mut *lock(&self.done), true) {
                    assert!(!index.rebuild(), "only one rebuild at a time");
                    assert_eq!(index.len(), 3, "the old index stays available");
                    fs::write(&self.note, "submarine periscope").unwrap();
                    index.update(&self.note).unwrap();
                    index.remove(&self.note.with_file_name("tart.md"));
                }
            }
            FakeEmbedder.embed(text)
        }
    }

    #[test]
    fn changes_during_a_rebuild_are_kept() {
        let vault = Vault::new(NOTES);
        let embedder = Arc::new(Meddler {
            index: std::sync::OnceLock::new(),
            note: vault.root.join("apple.md"),
            done: Mutex::new(false),
        });
        let index = Arc::new(
            Index::open_at(
                vault.file(),
                std::slice::from_ref(&vault.root),
                embedder.clone(),
            )
            .unwrap(),
        );
        embedder.index.set(Arc::downgrade(&index)).unwrap();
        assert!(index.rebuild());
        assert_eq!(best(&index, "submarine periscope"), "apple.md");
        assert_eq!(index.len(), 2, "the removed note must not come back");
        assert!(index.rebuild(), "the guard is released");
    }

    #[test]
    fn content_stays_inside_the_roots() {
        let vault = Vault::new(&[("a.md", "1\n2\n3 Fox\n4\n5"), ("sub/b.md", "b")]);
        let outside = vault.dir.path().join("secret.md");
        fs::write(&outside, "secret").unwrap();
        std::os::unix::fs::symlink(&outside, vault.root.join("link.md")).unwrap();
        let index = vault.open();
        let get = |path: PathBuf, excerpt: &Excerpt, scope: Option<&[PathBuf]>| {
            index
                .content(path.to_str().unwrap(), excerpt, scope)
                .map(|c| c.content)
        };
        let full = Excerpt::default();
        assert_eq!(
            get(vault.root.join("a.md"), &full, None).unwrap(),
            "1\n2\n3 Fox\n4\n5"
        );
        for path in ["link.md", "../secret.md", "../missing.md"] {
            assert_eq!(
                get(vault.root.join(path), &full, None),
                Err(ContentError::OutsideRoots)
            );
        }
        assert_eq!(
            get(vault.root.join("no.md"), &full, None),
            Err(ContentError::NotFound)
        );
        let scope = [vault.root.join("sub")];
        assert_eq!(
            get(vault.root.join("a.md"), &full, Some(&scope)),
            Err(ContentError::OutsideRoots)
        );

        let near = Excerpt {
            snippet: true,
            query: Some("fox".into()),
            context_lines: 1,
        };
        assert_eq!(
            get(vault.root.join("a.md"), &near, None).unwrap(),
            "2\n3 Fox\n4"
        );
        let head = Excerpt {
            query: Some("owl".into()),
            ..near
        };
        assert_eq!(
            get(vault.root.join("a.md"), &head, None).unwrap(),
            "1\n2\n3 Fox"
        );
    }
}
