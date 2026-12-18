//! AI cleanup of dictated text, fully on this computer.
//!
//! Model: Spokenly Cleanup 1 (0.6B, Apache-2.0) — trained specifically to clean up
//! dictation: removes fillers, applies spoken corrections ("five hours, actually no,
//! three" → "3 hours"), formats numbers and punctuation, and never answers or acts on
//! what you said. English only for now.
//!
//! It runs inside llama.cpp's `llama-server.exe`, which ships with Parrot and runs as a
//! hidden background process on the same GPU as the speech model. If anything goes
//! wrong (slow, crashed, odd output) Parrot just pastes the uncleaned text.

use crate::plog;
use serde_json::json;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PORT: u16 = 47821;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(90);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

pub struct Cleanup {
    child: Option<Child>,
    client: reqwest::blocking::Client,
    pub device: String,
}

fn base() -> String {
    format!("http://127.0.0.1:{PORT}")
}

fn healthy(client: &reqwest::blocking::Client) -> bool {
    client
        .get(format!("{}/health", base()))
        .timeout(Duration::from_millis(800))
        .send()
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

/// Asks llama-server which GPUs it can see, e.g. "Vulkan1: NVIDIA GeForce RTX 3050 …".
fn list_devices(server: &Path) -> Vec<(String, String)> {
    let mut cmd = Command::new(server);
    cmd.arg("--list-devices").stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut cmd);
    let Ok(out) = cmd.output() else { return vec![] };
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (id, rest) = l.split_once(':')?;
            if !id.starts_with("Vulkan") || id.contains(' ') {
                return None;
            }
            let name = rest.trim().split(" (").next().unwrap_or("").trim().to_string();
            Some((id.to_string(), name))
        })
        .collect()
}

impl Cleanup {
    /// Starts llama-server with the cleanup model. `prefer_gpu` is the name of the GPU
    /// the speech model uses (so both share the RTX instead of the Intel chip).
    pub fn start(server: &Path, model: &Path, prefer_gpu: Option<&str>) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;

        // A server left over from a previous run (e.g. after a crash): reuse it.
        if healthy(&client) {
            plog!("Cleanup: reusing running server on port {PORT}");
            return Ok(Self { child: None, client, device: "GPU".into() });
        }
        if !server.exists() {
            return Err(format!("llama-server not found at {}", server.display()));
        }

        let devices = list_devices(server);
        for (id, name) in &devices {
            plog!("Cleanup: llama-server sees {id}: {name}");
        }
        let chosen = prefer_gpu.and_then(|want| {
            devices
                .iter()
                .find(|(_, name)| name == want)
                .or_else(|| devices.iter().find(|(_, n)| {
                    let n = n.to_lowercase();
                    ["nvidia", "geforce", "rtx", "radeon rx"].iter().any(|k| n.contains(k))
                }))
        });

        let mut cmd = Command::new(server);
        cmd.arg("-m").arg(model)
            .args(["--host", "127.0.0.1", "--port", &PORT.to_string()])
            .args(["-c", "4096", "-np", "1"]);
        // Macs: llama.cpp uses the GPU through Metal automatically.
        #[cfg(target_os = "macos")]
        let device = {
            let _ = chosen;
            cmd.args(["-ngl", "99"]);
            "Apple GPU".to_string()
        };
        #[cfg(not(target_os = "macos"))]
        let device = match chosen {
            Some((id, name)) => {
                cmd.args(["--device", id.as_str(), "-ngl", "99"]);
                name.clone()
            }
            None => {
                cmd.args(["-ngl", "0"]);
                "CPU".to_string()
            }
        };
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("Could not start cleanup engine: {e}"))?;
        plog!("Cleanup: starting llama-server on {device}");

        let t0 = Instant::now();
        loop {
            if healthy(&client) {
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("Cleanup engine exited ({status})"));
            }
            if t0.elapsed() > STARTUP_TIMEOUT {
                let _ = child.kill();
                return Err("Cleanup engine took too long to start".into());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        plog!("Cleanup: ready in {} ms", t0.elapsed().as_millis());
        let me = Self { child: Some(child), client, device };
        // Warm-up so the first real cleanup is fast.
        let _ = me.clean("um so this is a test");
        Ok(me)
    }

    /// Returns cleaned text, or an error (caller then uses the raw text).
    pub fn clean(&self, raw: &str) -> Result<String, String> {
        let t0 = Instant::now();
        // Format from the model card: "key: value" lines, then "out:".
        let prompt = format!("tone: formal\ntext: {raw}\nout:");
        let budget = (raw.split_whitespace().count() as f32 * 2.5) as usize + 48;
        let body = json!({
            "prompt": prompt,
            "n_predict": budget,
            "temperature": 0.0,
            "top_k": 1,
            "cache_prompt": true,
            "stop": ["\ntext:", "\ntone:", "\nout:"],
        });
        let resp: serde_json::Value = self
            .client
            .post(format!("{}/completion", base()))
            .json(&body)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| format!("cleanup request failed: {e}"))?;
        let out = resp["content"].as_str().unwrap_or("").trim().to_string();
        plog!("Cleanup: {} ms", t0.elapsed().as_millis());

        // Sanity checks: never paste something wildly different from what was said.
        let (r, o) = (raw.chars().count(), out.chars().count());
        if out.is_empty() {
            return Err("cleanup returned nothing".into());
        }
        if o > r * 2 + 40 || o * 4 < r {
            return Err(format!("cleanup output looked wrong ({r} → {o} chars)"));
        }
        Ok(out)
    }

    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop();
    }
}
