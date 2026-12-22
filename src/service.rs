//! An index that is loaded in the background and kept up to date.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
    ready: Mutex<Option<Result<Arc<Index>, String>>>,
    /// Set as soon as there is anything worth saving.
    started: Mutex<Option<Arc<Index>>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    /// Held while loading, so concurrent calls load only once.
    loading: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Default)]
pub struct Service(Arc<Shared>);

impl Service {
    /// Load the index and start following file changes. Blocks until ready.
    /// Does nothing when it is loaded; after a failure it tries again.
    pub fn load(&self, roots: &[PathBuf]) {
        let _loading = lock(&self.0.loading);
        if matches!(self.state(), State::Ready(_)) {
            return;
        }
        let result = self.try_load(roots).map_err(|e| {
            log::error!("The index could not be loaded: {e:#}");
            format!("{e:#}")
        });
        *lock(&self.0.ready) = Some(result);
    }

    /// Record that loading has failed.
    pub fn fail(&self, reason: String) {
        log::error!("The index could not be loaded: {reason}");
        *lock(&self.0.ready) = Some(Err(reason));
    }

    fn try_load(&self, roots: &[PathBuf]) -> Result<Arc<Index>> {
        let (index, usable) = Index::prepare(crate::index::index_file(roots)?, roots, embedder()?);
        let index = Arc::new(index);
        *lock(&self.0.started) = Some(index.clone());
        // Watching starts first, so no change is missed while loading.
        let watcher = watch::start(index.clone(), roots)?;
        *lock(&self.0.watcher) = Some(watcher);
        index.catch_up(usable);
        log::info!("The index is ready with {} files", index.len());
        Ok(index)
    }

    pub fn state(&self) -> State {
        match lock(&self.0.ready).as_ref() {
            None => State::Indexing,
            Some(Ok(index)) => State::Ready(index.clone()),
            Some(Err(message)) => State::Failed(message.clone()),
        }
    }

    /// Save what has not been saved yet, before the process ends.
    pub fn save(&self) {
        let index = lock(&self.0.started).clone();
        if let Some(index) = index {
            index.save_pending(true);
        }
    }
}
