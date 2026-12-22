//! Turning text into unit vectors with all-MiniLM-L6-v2.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use parking_lot::FairMutex;
use tokenizers::{Tokenizer, TruncationParams};

pub const MODEL: &str = "all-MiniLM-L6-v2";
const REPOSITORY: &str = "sentence-transformers/all-MiniLM-L6-v2";
const FILES: [&str; 3] = ["config.json", "tokenizer.json", "model.safetensors"];
const MAX_TOKENS: usize = 256;

/// Computes vectors of length 1 for texts.
pub trait Embedder: Send + Sync {
    fn dimension(&self) -> usize;
    fn embed(&self, text: &str) -> Result<Vec<f32>>;
}

/// The sentence-transformers model, run by candle.
pub struct MiniLm {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
    dimension: usize,
    /// The model runs one text at a time. The lock is fair, so a search does
    /// not have to wait for a whole rebuild.
    turn: FairMutex<()>,
}

impl MiniLm {
    /// Load the model from the Hugging Face cache, downloading it when missing.
    pub fn load() -> Result<Self> {
        let folder = match cached_model() {
            Some(folder) => folder,
            None => download().with_context(|| {
                format!("model {REPOSITORY} is not cached and could not be downloaded")
            })?,
        };
        Self::from_folder(&folder, device()?)
    }

    fn from_folder(folder: &Path, device: Device) -> Result<Self> {
        let config = std::fs::read_to_string(folder.join(FILES[0]))
            .context("cannot read the model config")?;
        let config: Config = serde_json::from_str(&config).context("invalid model config")?;
        let mut tokenizer = Tokenizer::from_file(folder.join(FILES[1]))
            .map_err(|e| anyhow!("invalid tokenizer: {e}"))?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|e| anyhow!("cannot set the token limit: {e}"))?;
        let weights =
            std::fs::read(folder.join(FILES[2])).context("cannot read the model weights")?;
        let weights = VarBuilder::from_buffered_safetensors(weights, DType::F32, &device)?;
        let model = BertModel::load(weights, &config).context("cannot load the model")?;
        log::info!(
            "Loaded {MODEL} on {}",
            if device.is_metal() { "Metal" } else { "CPU" }
        );
        Ok(Self {
            model,
            tokenizer,
            device,
            dimension: config.hidden_size,
            turn: FairMutex::new(()),
        })
    }
}

impl Embedder for MiniLm {
    fn dimension(&self) -> usize {
        self.dimension
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow!("cannot tokenize: {e}"))?;
        let _turn = self.turn.lock();
        with_autorelease_pool(|| {
            let ids = Tensor::new(encoding.get_ids(), &self.device)?.unsqueeze(0)?;
            // A single text has no padding, so every token counts and the
            // attention mask can be left out.
            let hidden = self.model.forward(&ids, &ids.zeros_like()?, None)?;
            let mut vector = hidden.mean(1)?.squeeze(0)?.to_vec1::<f32>()?;
            normalize(&mut vector)?;
            Ok(vector)
        })
    }
}

/// Metal objects are released through Objective-C autorelease pools. Worker
/// threads have none, so without this every call would leak a little.
#[cfg(target_os = "macos")]
fn with_autorelease_pool<T>(work: impl FnOnce() -> T) -> T {
    objc2::rc::autoreleasepool(|_| work())
}

#[cfg(not(target_os = "macos"))]
fn with_autorelease_pool<T>(work: impl FnOnce() -> T) -> T {
    work()
}

fn normalize(vector: &mut [f32]) -> Result<()> {
    let norm = vector
        .iter()
        .map(|x| f64::from(*x).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm == 0.0 {
        bail!("the model returned an unusable vector");
    }
    for x in vector {
        *x = (f64::from(*x) / norm) as f32;
    }
    Ok(())
}

fn device() -> Result<Device> {
    let wanted = std::env::var("SEMANTIC_SEARCH_DEVICE").unwrap_or_default();
    match wanted.as_str() {
        "cpu" => Ok(Device::Cpu),
        "metal" => Device::new_metal(0).context("Metal is not available"),
        "" if cfg!(target_os = "macos") => Ok(Device::new_metal(0).unwrap_or_else(|e| {
            log::warn!("Metal is not available, using the CPU: {e}");
            Device::Cpu
        })),
        "" => Ok(Device::Cpu),
        other => bail!("SEMANTIC_SEARCH_DEVICE must be cpu or metal, not {other:?}"),
    }
}

fn hub_cache() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    set("HF_HUB_CACHE")
        .or_else(|| set("HF_HOME").map(|home| home.join("hub")))
        .or_else(|| set("HOME").map(|home| home.join(".cache/huggingface/hub")))
}

fn cached_model() -> Option<PathBuf> {
    let repository = hub_cache()?.join(format!("models--{}", REPOSITORY.replace('/', "--")));
    let revision = std::fs::read_to_string(repository.join("refs/main")).ok()?;
    let folder = repository.join("snapshots").join(revision.trim());
    FILES
        .iter()
        .all(|file| folder.join(file).exists())
        .then_some(folder)
}

fn download() -> Result<PathBuf> {
    log::info!("Downloading {REPOSITORY}");
    let mut builder = hf_hub::api::sync::ApiBuilder::from_env().with_progress(false);
    if let Some(cache) = hub_cache() {
        builder = builder.with_cache_dir(cache);
    }
    let repository = builder.build()?.model(REPOSITORY.to_owned());
    let mut folder = None;
    for file in FILES {
        folder = repository.get(file)?.parent().map(Path::to_owned);
    }
    folder.context("the download produced no files")
}

/// A stand-in for tests: counts words into a few buckets. Texts that share
/// words get similar vectors.
#[cfg(any(test, feature = "fake-embedder"))]
pub struct FakeEmbedder;

#[cfg(any(test, feature = "fake-embedder"))]
impl Embedder for FakeEmbedder {
    fn dimension(&self) -> usize {
        64
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let mut vector = vec![0.0; self.dimension()];
        vector[0] = 0.01;
        for word in crate::text::words(text) {
            let bucket = word
                .to_lowercase()
                .bytes()
                .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
            vector[1 + bucket as usize % 63] += 1.0;
        }
        normalize(&mut vector)?;
        Ok(vector)
    }
}
