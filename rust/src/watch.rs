//! Following file changes and applying them to the index.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    since: Option<Instant>,
}

fn follow(index: &Index, events: &Receiver<notify::Result<Event>>) {
    let mut batch = Batch::default();
    loop {
        match events.recv_timeout(QUIET) {
            Ok(Ok(event)) => batch.add(index, &event),
            Ok(Err(e)) => {
                log::warn!("File watching reported a problem: {e}");
                batch.lost_events = true;
                batch.since.get_or_insert_with(Instant::now);
            }
            Err(RecvTimeoutError::Timeout) => {
                std::mem::take(&mut batch).apply(index);
                index.save_pending(false);
            }
            Err(RecvTimeoutError::Disconnected) => {
                batch.apply(index);
                return;
            }
        }
        if batch.since.is_some_and(|t| t.elapsed() >= LATEST) {
            std::mem::take(&mut batch).apply(index);
        }
    }
}

/// The incremental path leaves out hidden files and folders.
fn is_hidden(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
}

impl Batch {
    fn add(&mut self, index: &Index, event: &Event) {
        if event.need_rescan() {
            log::warn!("File events were lost, checking all files");
            self.lost_events = true;
            self.since.get_or_insert_with(Instant::now);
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
            } else {
                continue;
            }
            self.since.get_or_insert_with(Instant::now);
        }
    }

    /// What happened to a file does not matter, only what is there now.
    fn apply(mut self, index: &Index) {
        if self.lost_events {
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
        let (present, gone): (Vec<_>, Vec<_>) = self.notes.into_iter().partition(|p| p.exists());
        for path in &gone {
            index.remove(path);
        }
        for path in &present {
            if let Err(e) = index.update(path) {
                log::error!("Failed to index {}: {e:#}", path.display());
            }
        }
    }
}
