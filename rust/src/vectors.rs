//! The in-memory vector table and its file format.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{bail, ensure, Context, Result};
use md5::{Digest, Md5};

const MAGIC: &[u8; 8] = b"SEMSRCH\n";
const VERSION: u32 = 1;
const CHECKSUM: usize = 16;
/// Temporary files older than this were left behind by a killed process.
const ABANDONED: Duration = Duration::from_secs(60 * 60);

/// Paths with their vectors. Rows stay dense: a removed row is replaced by the
/// last one, so there is nothing to compact.
#[derive(Clone, Debug)]
pub struct Table {
    dimension: usize,
    paths: Vec<Arc<Path>>,
    vectors: Vec<f32>,
    rows: HashMap<Arc<Path>, usize>,
}

impl Table {
    pub fn new(dimension: usize) -> Self {
        Self {
            dimension,
            paths: vec![],
            vectors: vec![],
            rows: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.rows.contains_key(path)
    }

    pub fn paths(&self) -> &[Arc<Path>] {
        &self.paths
    }

    /// Add a path or replace its vector.
    pub fn put(&mut self, path: PathBuf, vector: &[f32]) -> Result<()> {
        ensure!(
            vector.len() == self.dimension,
            "a vector has the wrong length"
        );
        if let Some(row) = self.rows.get(path.as_path()) {
            let start = row * self.dimension;
            self.vectors[start..start + self.dimension].copy_from_slice(vector);
        } else {
            let path: Arc<Path> = path.into();
            self.rows.insert(path.clone(), self.paths.len());
            self.paths.push(path);
            self.vectors.extend_from_slice(vector);
        }
        Ok(())
    }

    /// Remove a path; returns whether it was there.
    pub fn remove(&mut self, path: &Path) -> bool {
        let Some(row) = self.rows.remove(path) else {
            return false;
        };
        let last = self.paths.len() - 1;
        self.paths.swap_remove(row);
        let width = self.dimension;
        self.vectors
            .copy_within(last * width..(last + 1) * width, row * width);
        self.vectors.truncate(last * width);
        if row < last {
            self.rows.insert(self.paths[row].clone(), row);
        }
        true
    }

    /// Every row with its score, best first. Equal scores are ordered by path.
    pub fn ranked(&self, query: &[f32]) -> Vec<(f32, Arc<Path>)> {
        let mut scored: Vec<(f32, &Arc<Path>)> = self
            .vectors
            .chunks_exact(self.dimension)
            .zip(&self.paths)
            .map(|(vector, path)| (dot(vector, query), path))
            .collect();
        scored.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        scored
            .into_iter()
            .map(|(score, path)| (score, path.clone()))
            .collect()
    }

    /// Write the table to a temporary file and rename it into place. The file
    /// gets `modified` as its modification time.
    pub fn save(&self, file: &Path, model: &str, modified: SystemTime) -> Result<()> {
        let folder = file.parent().context("the index file has no folder")?;
        std::fs::create_dir_all(folder)
            .with_context(|| format!("cannot create {}", folder.display()))?;
        remove_abandoned(folder);
        // Several processes may share an index file, but never a temporary one.
        let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
        let written = self.write(&temporary, model, modified).and_then(|()| {
            std::fs::rename(&temporary, file).context("cannot replace the index file")
        });
        if written.is_err() {
            // Already failing; a leftover temporary file is overwritten next time.
            let _ = std::fs::remove_file(&temporary);
        }
        written.with_context(|| format!("cannot save {}", file.display()))
    }

    fn write(&self, file: &Path, model: &str, modified: SystemTime) -> Result<()> {
        use std::os::unix::ffi::OsStrExt;
        let mut out = Checked {
            inner: BufWriter::new(File::create(file)?),
            digest: Md5::new(),
        };
        out.put(MAGIC)?;
        out.put(&VERSION.to_le_bytes())?;
        out.bytes(model.as_bytes())?;
        out.put(&u32::try_from(self.dimension)?.to_le_bytes())?;
        out.put(&u32::try_from(self.paths.len())?.to_le_bytes())?;
        for path in &self.paths {
            out.bytes(path.as_os_str().as_bytes())?;
        }
        for vector in self.vectors.chunks(4096) {
            let raw: Vec<u8> = vector.iter().flat_map(|x| x.to_le_bytes()).collect();
            out.put(&raw)?;
        }
        let checksum = out.digest.finalize();
        out.inner.write_all(&checksum)?;
        let written = out.inner.into_inner().map_err(|e| e.into_error())?;
        written.set_modified(modified)?;
        written.sync_all()?;
        Ok(())
    }

    /// Read a table. Anything unexpected in the file is an error.
    pub fn load(file: &Path, model: &str, dimension: usize) -> Result<Self> {
        use std::os::unix::ffi::OsStringExt;
        let source = File::open(file).with_context(|| format!("cannot read {}", file.display()))?;
        let size = usize::try_from(source.metadata()?.len())?;
        // Read piece by piece, so the file is never in memory as a whole.
        let mut input = Input {
            inner: BufReader::new(source),
            digest: Md5::new(),
            left: size
                .checked_sub(CHECKSUM)
                .context("the index file is truncated")?,
        };
        ensure!(
            input.take(MAGIC.len())? == MAGIC,
            "this is not an index file"
        );
        let version = input.number()?;
        ensure!(
            version == VERSION as usize,
            "index format {version} is not supported"
        );
        ensure!(
            input.bytes()? == model.as_bytes(),
            "the index belongs to another model"
        );
        ensure!(
            input.number()? == dimension,
            "the index has another vector length"
        );
        let count = input.number()?;
        let mut table = Self::new(dimension);
        for row in 0..count {
            let path = PathBuf::from(std::ffi::OsString::from_vec(input.bytes()?));
            let path: Arc<Path> = path.into();
            if table.rows.insert(path.clone(), row).is_some() {
                bail!("the index lists {} twice", path.display());
            }
            table.paths.push(path);
        }
        let expected = count
            .checked_mul(dimension * 4)
            .context("the index is too large")?;
        ensure!(input.left == expected, "the index has the wrong size");
        table.vectors.reserve_exact(count * dimension);
        while input.left > 0 {
            let raw = input.take(input.left.min(4096 * 4))?;
            let numbers = raw.as_chunks::<4>().0.iter();
            table
                .vectors
                .extend(numbers.map(|b| f32::from_le_bytes(*b)));
        }
        let mut checksum = [0; CHECKSUM];
        input.inner.read_exact(&mut checksum)?;
        ensure!(
            input.digest.finalize().as_slice() == checksum,
            "the index file is damaged"
        );
        Ok(table)
    }
}

/// Delete temporary files of processes that were killed while saving.
fn remove_abandoned(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let created = entry.metadata().and_then(|m| m.created());
        let old = created.is_ok_and(|t| t.elapsed().is_ok_and(|age| age > ABANDONED));
        if old && entry.path().extension().is_some_and(|e| e == "tmp") {
            if let Err(e) = std::fs::remove_file(entry.path()) {
                log::warn!("Cannot remove {}: {e}", entry.path().display());
            }
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Eight independent sums let the compiler use vector instructions.
    let mut sums = [0.0f32; 8];
    let ((a8, a_rest), (b8, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum();
    for (x, y) in a8.iter().zip(b8) {
        for i in 0..8 {
            sums[i] += x[i] * y[i];
        }
    }
    sums.iter().sum::<f32>() + rest
}

struct Checked<W> {
    inner: W,
    digest: Md5,
}

impl<W: Write> Checked<W> {
    fn put(&mut self, data: &[u8]) -> Result<()> {
        self.digest.update(data);
        self.inner.write_all(data)?;
        Ok(())
    }

    fn bytes(&mut self, data: &[u8]) -> Result<()> {
        self.put(&u32::try_from(data.len())?.to_le_bytes())?;
        self.put(data)
    }
}

struct Input<R> {
    inner: R,
    digest: Md5,
    /// Bytes that may still be read before the checksum.
    left: usize,
}

impl<R: Read> Input<R> {
    fn take(&mut self, length: usize) -> Result<Vec<u8>> {
        ensure!(length <= self.left, "the index file is truncated");
        let mut data = vec![0; length];
        self.inner.read_exact(&mut data)?;
        self.digest.update(&data);
        self.left -= length;
        Ok(data)
    }

    fn number(&mut self) -> Result<usize> {
        let raw = self.take(4)?;
        Ok(u32::from_le_bytes(raw.as_slice().try_into()?) as usize)
    }

    fn bytes(&mut self) -> Result<Vec<u8>> {
        let length = self.number()?;
        self.take(length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        let mut table = Table::new(2);
        for (name, vector) in [("a", [1.0, 0.0]), ("b", [0.0, 1.0]), ("c", [0.6, 0.8])] {
            table.put(name.into(), &vector).unwrap();
        }
        table
    }

    fn order(table: &Table) -> Vec<String> {
        table
            .ranked(&[1.0, 0.0])
            .iter()
            .map(|(_, p)| p.display().to_string())
            .collect()
    }

    #[test]
    fn ranks_replaces_and_removes() {
        let mut t = table();
        assert_eq!(order(&t), ["a", "c", "b"]);
        t.put("b".into(), &[0.9, 0.1]).unwrap();
        assert_eq!(order(&t), ["a", "b", "c"]);
        assert!(t.remove(Path::new("a")) && !t.remove(Path::new("a")));
        assert_eq!(order(&t), ["b", "c"]);
        t.put("c".into(), &[1.0, 0.0]).unwrap();
        assert_eq!(order(&t), ["c", "b"]);
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x/index.bin");
        table().save(&file, "m", SystemTime::now()).unwrap();
        assert_eq!(order(&Table::load(&file, "m", 2).unwrap()), ["a", "c", "b"]);
        assert!(Table::load(&file, "other", 2).is_err());
        assert!(Table::load(&file, "m", 3).is_err());
        assert_eq!(std::fs::read_dir(dir.path().join("x")).unwrap().count(), 1);
    }

    #[test]
    fn refuses_damaged_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("index.bin");
        table().save(&file, "m", SystemTime::now()).unwrap();
        let good = std::fs::read(&file).unwrap();
        for cut in [0, 5, 20, good.len() - 1] {
            std::fs::write(&file, &good[..cut]).unwrap();
            assert!(Table::load(&file, "m", 2).is_err(), "cut at {cut}");
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 1;
            std::fs::write(&file, &bad).unwrap();
            assert!(Table::load(&file, "m", 2).is_err(), "flipped byte {at}");
        }
    }
}
