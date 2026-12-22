//! Logging to stderr, or to a size-limited file named by `LOG_FILE`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result};
use log::{LevelFilter, Log, Metadata, Record};

const MAX_BYTES: u64 = 50 * 1024 * 1024;
const BACKUPS: u32 = 3;

struct Rotating {
    path: PathBuf,
    file: File,
    size: u64,
    limit: u64,
}

impl Rotating {
    fn open(path: &Path, limit: u64) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("cannot create {}", folder.display()))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        let size = file.metadata()?.len();
        Ok(Self {
            path: path.to_owned(),
            file,
            size,
            limit,
        })
    }

    fn write(&mut self, line: &str) -> Result<()> {
        if self.size > 0 && self.size + line.len() as u64 > self.limit {
            let backup = |n: u32| {
                let mut name = self.path.clone().into_os_string();
                name.push(format!(".{n}"));
                PathBuf::from(name)
            };
            for n in (1..BACKUPS).rev() {
                if backup(n).exists() {
                    std::fs::rename(backup(n), backup(n + 1))?;
                }
            }
            std::fs::rename(&self.path, backup(1))?;
            *self = Self::open(&self.path, self.limit)?;
        }
        self.file.write_all(line.as_bytes())?;
        self.size += line.len() as u64;
        Ok(())
    }
}

struct Logger {
    file: Option<Mutex<Rotating>>,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Libraries only get through with warnings, unless DEBUG is set.
        metadata.target().starts_with("semantic_search")
            || metadata.level() <= log::Level::Warn
            || log::max_level() >= LevelFilter::Debug
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:<8} [{}:{}] {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            record.level(),
            record.target(),
            record.line().unwrap_or(0),
            record.args()
        );
        // There is nowhere left to report a failing log.
        let _ = match &self.file {
            Some(file) => file
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .write(&line),
            None => std::io::stderr()
                .write_all(line.as_bytes())
                .map_err(Into::into),
        };
    }

    fn flush(&self) {}
}

/// Set up logging from `LOG_LEVEL` and `LOG_FILE`.
pub fn init() -> Result<()> {
    let level = match std::env::var("LOG_LEVEL")
        .unwrap_or_default()
        .to_uppercase()
        .as_str()
    {
        "DEBUG" => LevelFilter::Debug,
        "WARNING" | "WARN" => LevelFilter::Warn,
        "ERROR" | "CRITICAL" => LevelFilter::Error,
        _ => LevelFilter::Info,
    };
    let file = match std::env::var("LOG_FILE") {
        Ok(path) if !path.is_empty() => {
            Some(Mutex::new(Rotating::open(&expand_home(&path), MAX_BYTES)?))
        }
        _ => None,
    };
    log::set_boxed_logger(Box::new(Logger { file })).context("logging is already set up")?;
    log::set_max_level(level);
    Ok(())
}

/// Replace a leading `~` with the home directory.
pub fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            Path::new(&home).join(rest.trim_start_matches('/'))
        }
        _ => path.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_and_keeps_three_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs/app.log");
        let mut log = Rotating::open(&path, 10).unwrap();
        for n in 0..6 {
            log.write(&format!("line {n}\n")).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "line 5\n");
        assert_eq!(
            std::fs::read_to_string(path.with_extension("log.3")).unwrap(),
            "line 2\n"
        );
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            4
        );
    }
}
