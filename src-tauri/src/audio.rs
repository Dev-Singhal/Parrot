//! Microphone capture.
//!
//! The mic is only opened while the hotkey is held, so Windows' "microphone in use"
//! indicator only shows while you are actually dictating.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample, StreamConfig};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Whisper expects 16 kHz mono audio.
pub const TARGET_RATE: u32 = 16_000;

enum Cmd {
    Start,
    Stop(Sender<Recording>),
}

pub struct Recording {
    /// 16 kHz mono samples in the range -1.0..1.0
    pub samples: Vec<f32>,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Recorder {
    tx: Sender<Cmd>,
}

impl Recorder {
    /// `on_level` is called ~30 times a second with a loudness value between 0 and 1.
    pub fn spawn<F>(on_level: F) -> Self
    where
        F: Fn(f32) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let on_level = Arc::new(on_level);
        thread::Builder::new()
            .name("parrot-audio".into())
            .spawn(move || audio_thread(rx, on_level))
            .expect("failed to start audio thread");
        Self { tx }
    }

    pub fn start(&self) {
        let _ = self.tx.send(Cmd::Start);
    }

    pub fn stop(&self) -> Recording {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Cmd::Stop(tx)).is_err() {
            return Recording { samples: vec![], error: Some("Audio thread stopped".into()) };
        }
        rx.recv_timeout(Duration::from_secs(3)).unwrap_or(Recording {
            samples: vec![],
            error: Some("Microphone did not respond".into()),
        })
    }
}

struct Active {
    _stream: cpal::Stream,
    buffer: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

fn audio_thread(rx: Receiver<Cmd>, on_level: Arc<dyn Fn(f32) + Send + Sync>) {
    let mut active: Option<Active> = None;
    let mut open_error: Option<String> = None;
    for cmd in rx {
        match cmd {
            Cmd::Start => {
                active = None;
                open_error = None;
                match open_stream(on_level.clone()) {
                    Ok(a) => active = Some(a),
                    Err(e) => open_error = Some(e),
                }
            }
            Cmd::Stop(reply) => {
                let rec = match active.take() {
                    Some(a) => {
                        let raw = std::mem::take(&mut *a.buffer.lock().unwrap());
                        drop(a._stream);
                        Recording { samples: resample(&raw, a.rate, TARGET_RATE), error: None }
                    }
                    None => Recording {
                        samples: vec![],
                        error: Some(open_error.take().unwrap_or_else(|| "Not recording".into())),
                    },
                };
                let _ = reply.send(rec);
            }
        }
    }
}

fn open_stream(on_level: Arc<dyn Fn(f32) + Send + Sync>) -> Result<Active, String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or("No microphone found. Check Windows sound settings.")?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Microphone unavailable: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let rate = config.sample_rate;
    let buffer = Arc::new(Mutex::new(Vec::<f32>::with_capacity(rate as usize * 30)));

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, buffer.clone(), on_level),
        SampleFormat::I16 => build::<i16>(&device, config, buffer.clone(), on_level),
        SampleFormat::U16 => build::<u16>(&device, config, buffer.clone(), on_level),
        SampleFormat::I32 => build::<i32>(&device, config, buffer.clone(), on_level),
        other => return Err(format!("Unsupported microphone format: {other:?}")),
    }?;
    stream.play().map_err(|e| format!("Could not start microphone: {e}"))?;
    Ok(Active { _stream: stream, buffer, rate })
}

trait ToF32 {
    fn to_f32(self) -> f32;
}
impl ToF32 for f32 {
    fn to_f32(self) -> f32 { self }
}
impl ToF32 for i16 {
    fn to_f32(self) -> f32 { self as f32 / 32768.0 }
}
impl ToF32 for u16 {
    fn to_f32(self) -> f32 { (self as f32 - 32768.0) / 32768.0 }
}
impl ToF32 for i32 {
    fn to_f32(self) -> f32 { self as f32 / 2147483648.0 }
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    buffer: Arc<Mutex<Vec<f32>>>,
    on_level: Arc<dyn Fn(f32) + Send + Sync>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + ToF32 + Copy + 'static,
{
    let channels = config.channels.max(1) as usize;
    let mut last_emit = Instant::now();
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let mut buf = buffer.lock().unwrap();
                for frame in data.chunks(channels) {
                    // Down-mix to mono.
                    let s = frame.iter().map(|x| x.to_f32()).sum::<f32>() / frame.len() as f32;
                    buf.push(s);
                    sum_sq += s * s;
                    count += 1;
                }
                drop(buf);
                if last_emit.elapsed() >= Duration::from_millis(33) && count > 0 {
                    let rms = (sum_sq / count as f32).sqrt();
                    // Speech RMS is usually 0.01–0.2; map it to a pleasant 0..1 range.
                    let level = ((rms * 12.0).sqrt()).min(1.0);
                    on_level(level);
                    sum_sq = 0.0;
                    count = 0;
                    last_emit = Instant::now();
                }
            },
            |e| eprintln!("[parrot] audio stream error: {e}"),
            None,
        )
        .map_err(|e| format!("Could not open microphone: {e}"))
}

/// High-quality resampling (rubato). Falls back to simple interpolation if it fails.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if input.is_empty() || from == to {
        return input.to_vec();
    }
    resample_hq(input, from, to).unwrap_or_else(|| resample_linear(input, from, to))
}

fn resample_hq(input: &[f32], from: u32, to: u32) -> Option<Vec<f32>> {
    use rubato::{FftFixedIn, Resampler};
    const CHUNK: usize = 1024;
    let mut r = FftFixedIn::<f32>::new(from as usize, to as usize, CHUNK, 2, 1).ok()?;
    let delay = r.output_delay();
    let mut out = Vec::with_capacity(input.len() * to as usize / from as usize + CHUNK);
    let mut pos = 0;
    while pos + CHUNK <= input.len() {
        let o = r.process(&[&input[pos..pos + CHUNK]], None).ok()?;
        out.extend_from_slice(&o[0]);
        pos += CHUNK;
    }
    if pos < input.len() {
        let o = r.process_partial(Some(&[&input[pos..]]), None).ok()?;
        out.extend_from_slice(&o[0]);
    }
    // Flush what's still inside the filter.
    let o = r.process_partial::<&[f32]>(None, None).ok()?;
    out.extend_from_slice(&o[0]);
    let expected = (input.len() as u64 * to as u64 / from as u64) as usize;
    let start = delay.min(out.len());
    let end = (start + expected).min(out.len());
    Some(out[start..end].to_vec())
}

fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let ratio = from as f64 / to as f64;
    let out_len = (input.len() as f64 / ratio) as usize;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            let a = input[idx.min(input.len() - 1)];
            let b = input[(idx + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

/// Cleans up a 16 kHz recording before recognition:
/// - trims silence at the start and end (silence is where Whisper tends to invent or
///   repeat words), keeping a little padding;
/// - evens out the volume so quiet speech is as clear as loud speech.
pub fn prepare(samples: &[f32]) -> Vec<f32> {
    const WIN: usize = 320; // 20 ms
    if samples.len() < WIN * 4 {
        return samples.to_vec();
    }
    let energies: Vec<f32> = samples
        .chunks(WIN)
        .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    // Noise floor = quiet 10th percentile; speech is well above it.
    let mut sorted = energies.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let floor = sorted[sorted.len() / 10];
    let loudest = sorted[sorted.len() - 1];
    let threshold = (floor * 3.0).max(loudest * 0.08).max(0.004);

    let first = energies.iter().position(|&e| e > threshold);
    let last = energies.iter().rposition(|&e| e > threshold);
    let (Some(first), Some(last)) = (first, last) else {
        return Vec::new(); // nothing but silence
    };
    let pad = 15; // 300 ms either side
    let a = first.saturating_sub(pad) * WIN;
    let b = ((last + 1 + pad) * WIN).min(samples.len());
    let mut out = samples[a..b].to_vec();

    // Remove DC offset, then normalise peak to ~0.9 (max 8x boost).
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    out.iter_mut().for_each(|x| *x -= mean);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 1e-4 {
        let gain = (0.9 / peak).min(8.0);
        out.iter_mut().for_each(|x| *x *= gain);
    }
    out
}
