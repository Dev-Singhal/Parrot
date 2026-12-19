//! Finds Parrot's two AI models on disk, downloading each once on first run.
//!
//! - Speech model: Whisper large-v3-turbo (8-bit), turns your voice into text.
//! - Cleanup model: Spokenly Cleanup 1 (8-bit), removes "um"s, applies spoken
//!   corrections ("five hours, actually no, three" → "3 hours"), fixes numbers and
//!   punctuation. English only for now.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct ModelSpec {
    pub file: &'static str,
    pub url: &'static str,
    /// Anything smaller than this is a broken/partial download.
    pub min_bytes: u64,
    pub approx_bytes: u64,
    pub label: &'static str,
}

pub const SPEECH: ModelSpec = ModelSpec {
    file: "ggml-large-v3-turbo-q8_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
    min_bytes: 800 * 1024 * 1024,
    approx_bytes: 874_000_000,
    label: "speech model",
};

/// Oriserve Whisper-Hindi2Hinglish-Apex (Apache-2.0), converted for whisper.cpp.
/// A Whisper fine-tune that writes Hindi / Hinglish speech directly in Roman script,
/// with roughly 40% fewer errors than standard Whisper on Hindi test sets.
pub const HINGLISH: ModelSpec = ModelSpec {
    file: "ggml-apex-hinglish-q8_0.bin",
    url: "https://huggingface.co/gouravg8/gtm-hi2hing-ggml/resolve/main/ggml-apex-hinglish-q8_0.bin",
    min_bytes: 800 * 1024 * 1024,
    approx_bytes: 874_000_000,
    label: "Hinglish speech model",
};

/// Light mode: Whisper small (English, 8-bit). About a third the size of the default
/// model and several times faster on a processor, a little less accurate.
pub const SPEECH_LIGHT: ModelSpec = ModelSpec {
    file: "ggml-small.en-q8_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q8_0.bin",
    min_bytes: 230 * 1024 * 1024,
    approx_bytes: 264_000_000,
    label: "light speech model",
};

/// Rewrite by voice: Qwen2.5 1.5B Instruct (Apache-2.0), 4-bit. Downloaded the first
/// time you use the rewrite shortcut.
pub const REWRITE: ModelSpec = ModelSpec {
    file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
    url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf",
    min_bytes: 1000 * 1024 * 1024,
    approx_bytes: 1_120_000_000,
    label: "rewrite model",
};

pub const CLEANUP: ModelSpec = ModelSpec {
    file: "cleanup-1-q8_0.gguf",
    url: "https://huggingface.co/spokenly/cleanup-1-gguf/resolve/main/cleanup-1-q8_0.gguf",
    min_bytes: 550 * 1024 * 1024,
    approx_bytes: 639_000_000,
    label: "cleanup model",
};

/// Older model files we no longer use; deleted to free disk space.
const OLD_MODELS: &[&str] = &["ggml-large-v3-turbo-q5_0.bin"];

/// Removes model files from earlier Parrot versions.
pub fn remove_old(data_dir: &Path) {
    for old in OLD_MODELS {
        let _ = fs::remove_file(data_dir.join("models").join(old));
    }
}

pub fn path(data_dir: &Path, spec: &ModelSpec) -> PathBuf {
    data_dir.join("models").join(spec.file)
}

pub fn is_ready(path: &Path, spec: &ModelSpec) -> bool {
    fs::metadata(path).map(|m| m.len() >= spec.min_bytes).unwrap_or(false)
}

/// Downloads a model. `on_progress` receives 0.0..=1.0.
pub fn download<F: FnMut(f32)>(path: &Path, spec: &ModelSpec, mut on_progress: F) -> Result<(), String> {
    let dir = path.parent().ok_or("bad model path")?;
    fs::create_dir_all(dir).map_err(|e| format!("Could not create model folder: {e}"))?;
    let tmp = path.with_extension("part");

    let client = reqwest::blocking::Client::builder()
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client
        .get(spec.url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not download the {}: {e}", spec.label))?;
    let total = resp.content_length().unwrap_or(spec.approx_bytes);

    let mut file = File::create(&tmp).map_err(|e| format!("Could not save model: {e}"))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut done: u64 = 0;
    let mut last_pct = -1i32;
    loop {
        let n = resp.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("Could not save model: {e}"))?;
        done += n as u64;
        let pct = ((done as f64 / total as f64) * 100.0) as i32;
        if pct != last_pct {
            last_pct = pct;
            on_progress((done as f32 / total as f32).min(1.0));
        }
    }
    file.flush().ok();
    drop(file);
    if done < spec.min_bytes {
        let _ = fs::remove_file(&tmp);
        return Err(format!("The {} download was incomplete. Restart Parrot to retry.", spec.label));
    }
    fs::rename(&tmp, path).map_err(|e| format!("Could not save model: {e}"))?;
    Ok(())
}
