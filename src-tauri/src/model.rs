//! Finds the speech model on disk, downloading it once on first run.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// 8-bit version of large-v3-turbo: noticeably more accurate than the 5-bit one we
/// started with, for ~300 MB more and a small speed cost.
pub const MODEL_FILE: &str = "ggml-large-v3-turbo-q8_0.bin";
const MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin";
/// Older model files we no longer use; deleted to free disk space.
const OLD_MODELS: &[&str] = &["ggml-large-v3-turbo-q5_0.bin"];
/// Anything smaller than this is a broken/partial download.
const MIN_BYTES: u64 = 800 * 1024 * 1024;

/// Removes model files from earlier Parrot versions.
pub fn remove_old(path: &Path) {
    if let Some(dir) = path.parent() {
        for old in OLD_MODELS {
            let _ = fs::remove_file(dir.join(old));
        }
    }
}

pub fn model_path(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join(MODEL_FILE)
}

pub fn is_ready(path: &Path) -> bool {
    fs::metadata(path).map(|m| m.len() >= MIN_BYTES).unwrap_or(false)
}

/// Downloads the model. `on_progress` receives 0.0..=1.0.
pub fn download<F: FnMut(f32)>(path: &Path, mut on_progress: F) -> Result<(), String> {
    let dir = path.parent().ok_or("bad model path")?;
    fs::create_dir_all(dir).map_err(|e| format!("Could not create model folder: {e}"))?;
    let tmp = path.with_extension("part");

    let client = reqwest::blocking::Client::builder()
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client
        .get(MODEL_URL)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not download the speech model: {e}"))?;
    let total = resp.content_length().unwrap_or(874_000_000);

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
    if done < MIN_BYTES {
        let _ = fs::remove_file(&tmp);
        return Err("The speech model download was incomplete. Restart Parrot to retry.".into());
    }
    fs::rename(&tmp, path).map_err(|e| format!("Could not save model: {e}"))?;
    Ok(())
}
