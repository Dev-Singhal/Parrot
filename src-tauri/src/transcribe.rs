//! Speech → text with whisper.cpp, running fully on this computer.
//!
//! Policy (agreed with Dev): use the GPU by default because it is ~3x faster.
//! Fall back to the CPU only when the GPU can't be used — no GPU found, GPU failed to
//! load, or it is short on free memory (e.g. After Effects is using it). The UI shows a
//! small "CPU" badge whenever the fallback is used.
//!
//! Speed notes:
//! - Laptops often have two GPUs (Intel Iris Xe + NVIDIA). We pick the dedicated one by
//!   name, not by list order, because Windows may list the Intel chip first.
//! - The working buffers ("state") are created once and reused instead of per dictation.
//! - A short warm-up run at startup compiles the GPU shaders, so your first real
//!   dictation isn't the slow one.
//!
//! Accuracy notes (v0.1.2):
//! - Beam search on the GPU: Whisper considers 5 candidate wordings instead of 1.
//! - We no longer shrink Whisper's 30 s window — that saved time but made Whisper
//!   repeat phrases. Repeats are also cleaned up afterwards as a safety net.
//! - If a decode looks garbled, Whisper retries it with a little randomness.

use crate::plog;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

/// Free GPU memory we want available before running a dictation on the GPU.
#[cfg(feature = "gpu")]
const MIN_FREE_VRAM: usize = 350 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputLanguage {
    English,
    Hinglish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Device {
    #[serde(rename = "GPU")]
    Gpu,
    #[serde(rename = "CPU")]
    Cpu,
}

struct Loaded {
    _ctx: WhisperContext,
    state: WhisperState,
}

impl Loaded {
    fn new(model_path: &Path, params: WhisperContextParameters) -> Result<Self, String> {
        let ctx = WhisperContext::new_with_params(model_path, params)
            .map_err(|e| format!("Could not load speech model: {e}"))?;
        let state = ctx.create_state().map_err(|e| format!("Could not prepare speech model: {e}"))?;
        Ok(Self { _ctx: ctx, state })
    }
}

struct GpuEngine {
    loaded: Loaded,
    #[allow(dead_code)]
    device_id: i32,
    name: String,
}

pub struct Engine {
    model_path: PathBuf,
    gpu: Option<GpuEngine>,
    cpu: Option<Loaded>,
}

impl Engine {
    /// Loads the model onto the GPU if there is one; otherwise prepares the CPU.
    pub fn load(model_path: &Path) -> Result<Self, String> {
        let mut engine = Engine { model_path: model_path.to_path_buf(), gpu: None, cpu: None };
        let t0 = Instant::now();
        match load_gpu(model_path) {
            Ok(g) => {
                plog!("Model loaded on GPU '{}' in {} ms", g.name, t0.elapsed().as_millis());
                engine.gpu = Some(g);
            }
            Err(e) => {
                plog!("GPU unavailable: {e}. Using CPU.");
                engine.ensure_cpu()?;
                plog!("Model loaded on CPU in {} ms", t0.elapsed().as_millis());
            }
        }
        engine.warm_up();
        Ok(engine)
    }

    /// Full GPU name as the driver reports it.
    pub fn gpu_full_name(&self) -> Option<String> {
        self.gpu.as_ref().map(|g| g.name.clone())
    }

    /// Short, readable GPU name for the UI, e.g. "RTX 3050".
    pub fn gpu_label(&self) -> Option<String> {
        self.gpu.as_ref().map(|g| short_gpu_name(&g.name))
    }

    fn ensure_cpu(&mut self) -> Result<(), String> {
        if self.cpu.is_none() {
            let mut p = WhisperContextParameters::default();
            p.use_gpu(false);
            self.cpu = Some(Loaded::new(&self.model_path, p)?);
        }
        Ok(())
    }

    /// One silent run so GPU shaders are compiled before the first real dictation.
    fn warm_up(&mut self) {
        let silence = vec![0.0f32; 16_000];
        let beam = self.gpu.is_some();
        let t0 = Instant::now();
        let target = match (&mut self.gpu, &mut self.cpu) {
            (Some(g), _) => &mut g.loaded.state,
            (None, Some(c)) => &mut c.state,
            _ => return,
        };
        let _ = run(target, &silence, OutputLanguage::English, beam, "");
        plog!("Warm-up done in {} ms", t0.elapsed().as_millis());
    }

    /// Decide where this dictation should run.
    fn pick_device(&self) -> Device {
        match &self.gpu {
            None => Device::Cpu,
            Some(_g) => {
                #[cfg(feature = "gpu")]
                {
                    if let Some(free) = free_vram(_g.device_id) {
                        if free < MIN_FREE_VRAM {
                            plog!("GPU busy ({} MB free) → CPU", free / 1_048_576);
                            return Device::Cpu;
                        }
                    }
                }
                Device::Gpu
            }
        }
    }

    pub fn transcribe(&mut self, samples: &[f32], lang: OutputLanguage, hint: &str) -> Result<(String, Device), String> {
        let device = self.pick_device();
        let t0 = Instant::now();
        let first = match device {
            Device::Gpu => run(&mut self.gpu.as_mut().unwrap().loaded.state, samples, lang, true, hint),
            Device::Cpu => {
                self.ensure_cpu()?;
                run(&mut self.cpu.as_mut().unwrap().state, samples, lang, false, hint)
            }
        };
        let result = match (first, device) {
            (Ok(text), d) => Ok((text, d)),
            // GPU failed mid-way (driver hiccup, out of memory): retry once on CPU.
            (Err(e), Device::Gpu) => {
                plog!("GPU transcription failed: {e} → retrying on CPU");
                self.ensure_cpu()?;
                run(&mut self.cpu.as_mut().unwrap().state, samples, lang, false, hint).map(|t| (t, Device::Cpu))
            }
            (Err(e), Device::Cpu) => Err(e),
        };
        plog!(
            "Transcribed {:.1}s of audio on {:?} in {} ms",
            samples.len() as f32 / 16_000.0,
            result.as_ref().map(|r| r.1).unwrap_or(device),
            t0.elapsed().as_millis()
        );
        result
    }
}

/// "NVIDIA GeForce RTX 3050 Laptop GPU" → "RTX 3050"
fn short_gpu_name(name: &str) -> String {
    let mut s = name.to_string();
    for junk in ["NVIDIA ", "GeForce ", "AMD ", "Intel(R) ", "(R)", "(TM)", " Laptop GPU", " Graphics"] {
        s = s.replace(junk, "");
    }
    s.trim().to_string()
}

/// Higher score = better choice. Dedicated GPUs win over integrated ones.
#[cfg(feature = "gpu")]
fn gpu_score(name: &str, total_vram: usize) -> i64 {
    let n = name.to_lowercase();
    let dedicated = ["nvidia", "geforce", "rtx", "gtx", "quadro", "radeon rx", "radeon pro", "arc a", "arc b"]
        .iter()
        .any(|k| n.contains(k));
    let integrated = ["intel(r) uhd", "iris", "intel(r) hd", "radeon(tm) graphics", "radeon graphics", "llvmpipe", "microsoft basic"]
        .iter()
        .any(|k| n.contains(k));
    let mut score = (total_vram / 1_048_576) as i64; // tie-breaker: more memory
    if dedicated {
        score += 1_000_000;
    }
    if integrated {
        score -= 1_000_000;
    }
    score
}

#[cfg(feature = "gpu")]
fn load_gpu(model_path: &Path) -> Result<GpuEngine, String> {
    let devices = whisper_rs::vulkan::list_devices();
    for d in &devices {
        plog!(
            "Found GPU #{}: {} ({} MB total, {} MB free)",
            d.id,
            d.name,
            d.vram.total / 1_048_576,
            d.vram.free / 1_048_576
        );
    }
    let dev = devices
        .iter()
        .max_by_key(|d| gpu_score(&d.name, d.vram.total))
        .ok_or("No GPU found")?;
    plog!("Using GPU #{}: {}", dev.id, dev.name);
    let mut p = WhisperContextParameters::default();
    // Flash attention isn't fully supported on every Vulkan driver; when it isn't,
    // parts of the work silently fall back to the CPU, which is much slower.
    p.use_gpu(true).gpu_device(dev.id).flash_attn(false);
    let loaded = Loaded::new(model_path, p).map_err(|e| format!("{e} (on {})", dev.name))?;
    Ok(GpuEngine { loaded, device_id: dev.id, name: dev.name.clone() })
}

/// Apple Silicon: whisper.cpp runs on the Mac's GPU through Metal.
#[cfg(all(feature = "metal", not(feature = "gpu")))]
fn load_gpu(model_path: &Path) -> Result<GpuEngine, String> {
    let mut p = WhisperContextParameters::default();
    p.use_gpu(true).flash_attn(false);
    let loaded = Loaded::new(model_path, p)?;
    plog!("Using Apple GPU (Metal)");
    Ok(GpuEngine { loaded, device_id: 0, name: "Apple GPU".into() })
}

#[cfg(not(any(feature = "gpu", feature = "metal")))]
fn load_gpu(_model_path: &Path) -> Result<GpuEngine, String> {
    Err("This build has no GPU support".into())
}

#[cfg(feature = "gpu")]
fn free_vram(device_id: i32) -> Option<usize> {
    whisper_rs::vulkan::list_devices()
        .into_iter()
        .find(|d| d.id == device_id)
        .map(|d| d.vram.free)
        .filter(|f| *f > 0)
}

fn run(state: &mut WhisperState, samples: &[f32], lang: OutputLanguage, beam: bool, hint: &str) -> Result<String, String> {
    let strategy = if beam {
        SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 }
    } else {
        SamplingStrategy::Greedy { best_of: 2 }
    };
    let mut params = FullParams::new(strategy);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    params.set_n_threads(threads as i32);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_no_timestamps(true);
    params.set_no_context(true);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    // Retry garbled/looping decodes with a bit of randomness (Whisper's own safety net).
    params.set_temperature_inc(0.2);
    params.set_entropy_thold(2.4);
    params.set_logprob_thold(-1.0);
    // English: the standard model, recognising English.
    // Hinglish: a separate model fine-tuned on Indian Hindi/Hinglish speech that writes
    // Roman Hinglish directly (translit.rs still converts any Devanagari it emits).
    match lang {
        OutputLanguage::English => {
            params.set_language(Some("en"));
        }
        OutputLanguage::Hinglish => {
            // The Hinglish model (Oriserve Apex) was trained to write romanized Hinglish
            // under the English language tag.
            params.set_language(Some("en"));
        }
    }
    // Example sentence + your word library as hints.
    let prompt = match lang {
        OutputLanguage::English => {
            format!("Hello, this is a clear and well-punctuated English dictation. {hint}")
        }
        // No style example for Hinglish (it already knows the style); just your words.
        OutputLanguage::Hinglish => hint.to_string(),
    };
    let prompt = prompt.trim().to_string();
    if !prompt.is_empty() {
        params.set_initial_prompt(&prompt);
    }

    // Whisper needs at least ~1 s of audio; pad short clips with silence.
    let mut audio = samples.to_vec();
    let min_len = 16_000 + 4_000;
    if audio.len() < min_len {
        audio.resize(min_len, 0.0);
    }
    // A normal dictation fits in one 30 s window: decode it as a single segment,
    // which avoids the same sentence being produced twice across segments.
    if audio.len() < 16_000 * 28 {
        params.set_single_segment(true);
    }

    state.full(params, &audio).map_err(|e| e.to_string())?;

    let mut text = String::new();
    for i in 0..state.full_n_segments() {
        if let Some(seg) = state.get_segment(i) {
            if let Ok(s) = seg.to_str_lossy() {
                text.push_str(&s);
            }
        }
    }
    Ok(remove_repeats(&clean(&text)))
}

/// Safety net for Whisper's "stuck record" habit:
/// "send the report send the report send the report" → "send the report".
/// Only phrases of 2+ words repeated back-to-back, or a single word said 3+ times,
/// are collapsed, so natural repeats like "very very" survive.
fn remove_repeats(text: &str) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let norm = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut changed = true;
    while changed {
        changed = false;
        'outer: for n in (1..=12).rev() {
            if words.len() < n * 2 {
                continue;
            }
            let mut i = 0;
            while i + n * 2 <= words.len() {
                let same = |a: usize, b: usize| (0..n).all(|k| norm(words[a + k]) == norm(words[b + k]));
                if same(i, i + n) {
                    // Count how many times it repeats in a row.
                    let mut reps = 2;
                    while i + n * (reps + 1) <= words.len() && same(i, i + n * reps) {
                        reps += 1;
                    }
                    if n >= 2 || reps >= 3 {
                        // Keep the first copy (original capitalisation) but end it the
                        // way the last copy ends (its punctuation).
                        let last_word = words[i + n * reps - 1];
                        words.drain(i + n..i + n * reps);
                        words[i + n - 1] = last_word;
                        changed = true;
                        break 'outer;
                    }
                }
                i += 1;
            }
        }
    }
    words.join(" ")
}

/// Removes Whisper artefacts like "[BLANK_AUDIO]" and stray whitespace.
fn clean(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0;
    for c in raw.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
