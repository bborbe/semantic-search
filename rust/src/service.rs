//! An index that is loaded in the background and kept up to date.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use anyhow::Result;
use notify::RecommendedWatcher;

use crate::cli::embedder;
use crate::index::Index;
use crate::watch;

/// The state of the index a server works with.
pub enum State {
    Indexing,
    Ready(Arc<Index>),
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// Set once the index can answer queries, or loading has failed.
    ready: OnceLock<Result<Arc<Index>, String>>,
    /// Set as soon as there is anything worth saving.
    started: OnceLock<Arc<Index>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
}

#[derive(Clone, Default)]
pub struct Service(Arc<Shared>);

impl Service {
    /// Load the index and start following file changes. Blocks until ready.
    pub fn load(&self, roots: &[PathBuf]) {
        let result = self.try_load(roots).map_err(|e| {
            log::error!("The index could not be loaded: {e:#}");
            format!("{e:#}")
        });
        // Only fails when it is already set, which keeps the first result.
        let _ = self.0.ready.set(result);
    }

    fn try_load(&self, roots: &[PathBuf]) -> Result<Arc<Index>> {
        let (index, usable) = Index::prepare(crate::index::index_file(roots)?, roots, embedder()?);
        let index = Arc::new(index);
        let _ = self.0.started.set(index.clone());
        // Watching starts first, so no change is missed while loading.
        let watcher = watch::start(index.clone(), roots)?;
        *self
            .0
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(watcher);
        index.catch_up(usable);
        log::info!("The index is ready with {} files", index.len());
        Ok(index)
    }

    pub fn state(&self) -> State {
        match self.0.ready.get() {
            None => State::Indexing,
            Some(Ok(index)) => State::Ready(index.clone()),
            Some(Err(message)) => State::Failed(message.clone()),
        }
    }

    /// Save what has not been saved yet, before the process ends.
    pub fn save(&self) {
        if let Some(index) = self.0.started.get() {
            index.save_pending(true);
        }
    }
}
