//! Speech → text with whisper.cpp, running fully on this computer.
//!
//! Policy (agreed with Dev): use the GPU by default because it is ~3x faster.
//! Fall back to the CPU only when the GPU can't be used — no GPU found, GPU failed to
//! load, or it is short on free memory (e.g. After Effects is using it). The UI shows a
//! small "CPU" badge whenever the fallback is used.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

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

struct GpuEngine {
    ctx: WhisperContext,
    #[allow(dead_code)]
    device_id: i32,
    name: String,
}

pub struct Engine {
    model_path: PathBuf,
    gpu: Option<GpuEngine>,
    cpu: Option<WhisperContext>,
    pub gpu_problem: Option<String>,
}

impl Engine {
    /// Loads the model onto the GPU if there is one; otherwise prepares the CPU.
    pub fn load(model_path: &Path) -> Result<Self, String> {
        let mut engine = Engine {
            model_path: model_path.to_path_buf(),
            gpu: None,
            cpu: None,
            gpu_problem: None,
        };
        match load_gpu(model_path) {
            Ok(g) => engine.gpu = Some(g),
            Err(e) => {
                eprintln!("[parrot] GPU unavailable: {e}");
                engine.gpu_problem = Some(e);
                engine.ensure_cpu()?;
            }
        }
        Ok(engine)
    }

    pub fn gpu_name(&self) -> Option<&str> {
        self.gpu.as_ref().map(|g| g.name.as_str())
    }

    fn ensure_cpu(&mut self) -> Result<(), String> {
        if self.cpu.is_none() {
            let mut p = WhisperContextParameters::default();
            p.use_gpu(false);
            let ctx = WhisperContext::new_with_params(&self.model_path, p)
                .map_err(|e| format!("Could not load speech model: {e}"))?;
            self.cpu = Some(ctx);
        }
        Ok(())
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
                            eprintln!("[parrot] GPU busy ({} MB free) → CPU", free / 1_048_576);
                            return Device::Cpu;
                        }
                    }
                }
                Device::Gpu
            }
        }
    }

    pub fn transcribe(&mut self, samples: &[f32], lang: OutputLanguage) -> Result<(String, Device), String> {
        let device = self.pick_device();
        let first = match device {
            Device::Gpu => run(&self.gpu.as_ref().unwrap().ctx, samples, lang),
            Device::Cpu => {
                self.ensure_cpu()?;
                run(self.cpu.as_ref().unwrap(), samples, lang)
            }
        };
        match (first, device) {
            (Ok(text), d) => Ok((text, d)),
            // GPU failed mid-way (driver hiccup, out of memory): retry once on CPU.
            (Err(e), Device::Gpu) => {
                eprintln!("[parrot] GPU transcription failed: {e} → retrying on CPU");
                self.ensure_cpu()?;
                run(self.cpu.as_ref().unwrap(), samples, lang).map(|t| (t, Device::Cpu))
            }
            (Err(e), Device::Cpu) => Err(e),
        }
    }
}

#[cfg(feature = "gpu")]
fn load_gpu(model_path: &Path) -> Result<GpuEngine, String> {
    let devices = whisper_rs::vulkan::list_devices();
    // ggml lists dedicated GPUs (e.g. the RTX 3050) before integrated ones (Iris Xe).
    let dev = devices.first().ok_or("No GPU found")?;
    let mut p = WhisperContextParameters::default();
    p.use_gpu(true).gpu_device(dev.id).flash_attn(true);
    let ctx = WhisperContext::new_with_params(model_path, p)
        .map_err(|e| format!("Could not load model on {}: {e}", dev.name))?;
    Ok(GpuEngine { ctx, device_id: dev.id, name: dev.name.clone() })
}

#[cfg(not(feature = "gpu"))]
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

fn run(ctx: &WhisperContext, samples: &[f32], lang: OutputLanguage) -> Result<String, String> {
    let mut state = ctx.create_state().map_err(|e| e.to_string())?;
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    params.set_n_threads(threads as i32);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_no_context(true);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    // Both modes ask Whisper for Latin-script output. The example sentence ("prompt")
    // nudges the style: proper English, or romanized Hinglish as spoken.
    // This is an early approximation — the local LLM in v1 makes the toggle reliable.
    params.set_language(Some("en"));
    match lang {
        OutputLanguage::English => params.set_initial_prompt(
            "Hello, this is a clear and well-punctuated English dictation.",
        ),
        OutputLanguage::Hinglish => params.set_initial_prompt(
            "Haan bhai, kal ki meeting ka summary bhej dena. Main abhi report likh raha hoon, theek hai?",
        ),
    }

    // Pad very short clips: Whisper needs at least ~1 s of audio.
    let mut audio = samples.to_vec();
    if audio.len() < 16_000 + 4_000 {
        audio.resize(16_000 + 4_000, 0.0);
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
    Ok(clean(&text))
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
