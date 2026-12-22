//! Following file changes and applying them to the index.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use notify::event::{EventKind, ModifyKind};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::index::Index;

/// Changes are applied once it has been quiet for this long ...
const QUIET: Duration = Duration::from_secs(2);
/// ... or at the latest after this time, however busy it is.
const LATEST: Duration = Duration::from_secs(10);

/// Start watching. Stops when the returned watcher is dropped.
pub fn start(index: Arc<Index>, roots: &[PathBuf]) -> Result<RecommendedWatcher> {
    let (sender, receiver) = channel();
    let mut watcher = notify::recommended_watcher(sender).context("cannot watch files")?;
    for root in roots {
        // One missing root must not stop the others from being followed.
        match watcher.watch(root, RecursiveMode::Recursive) {
            Ok(()) => log::info!("Watching {}", root.display()),
            Err(e) => log::error!("Cannot watch {}: {e}", root.display()),
        }
    }
    std::thread::Builder::new()
        .name("watcher".into())
        .spawn(move || follow(&index, &receiver))
        .context("cannot start the watcher thread")?;
    Ok(watcher)
}

#[derive(Default)]
struct Batch {
    notes: BTreeSet<PathBuf>,
    folders: BTreeSet<PathBuf>,
    lost_events: bool,
}

fn follow(index: &Index, events: &Receiver<notify::Result<Event>>) {
    let mut batch = Batch::default();
    let mut applied = Instant::now();
    loop {
        match events.recv_timeout(QUIET) {
            Ok(event) => {
                batch.add(index, event);
                if applied.elapsed() < LATEST {
                    continue;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                batch.apply(index);
                return;
            }
        }
        // With the queue empty, the batch holds everything up to this moment.
        while let Ok(event) = events.try_recv() {
            batch.add(index, event);
        }
        let now = SystemTime::now();
        if std::mem::take(&mut batch).apply(index) {
            index.applied_until(now);
        } else {
            batch.lost_events = true;
        }
        index.save_pending(false);
        applied = Instant::now();
    }
}

/// The incremental path leaves out hidden files and folders.
fn is_hidden(path: &Path) -> bool {
    // Only names count: the first part of `./content/note.md` hides nothing.
    path.components().any(
        |part| matches!(part, Component::Normal(name) if name.to_string_lossy().starts_with('.')),
    )
}

impl Batch {
    fn add(&mut self, index: &Index, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) => event,
            Err(e) => {
                log::warn!("File watching reported a problem: {e}");
                self.lost_events = true;
                return;
            }
        };
        if event.need_rescan() {
            log::warn!("File events were lost, checking all files");
            self.lost_events = true;
        }
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for path in &event.paths {
            if index.reload_ignore_rules(path) || is_hidden(path) {
                continue;
            }
            if path.extension().is_some_and(|e| e == "md") {
                self.notes.insert(path.clone());
            } else if matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(_))
            ) && (path.is_dir() || !path.exists())
            {
                // Moving a folder reports only the folder itself.
                self.folders.insert(path.clone());
            }
        }
    }

    /// What happened to a file does not matter, only what is there now.
    /// Returns false when lost events still have to be made up for.
    fn apply(mut self, index: &Index) -> bool {
        // A build or another check of all files is already reading everything.
        let postponed = self.lost_events && index.is_busy();
        if self.lost_events && !postponed {
            index.reconcile();
        }
        if !self.folders.is_empty() {
            self.notes.extend(
                index
                    .notes_below(&self.folders)
                    .into_iter()
                    .filter(|p| !is_hidden(p)),
            );
        }
        for path in &self.notes {
            index.refresh_logged(path);
        }
        !postponed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_with_a_dot_are_hidden() {
        for path in ["./content/a.md", "../notes/a.md", "/notes/a.b/c.md"] {
            assert!(!is_hidden(Path::new(path)), "{path}");
        }
        for path in ["/notes/.git/a.md", "./content/.a.md"] {
            assert!(is_hidden(Path::new(path)), "{path}");
        }
    }
}
