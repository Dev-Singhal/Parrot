// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod caret;
mod cleanup;
mod evals;
mod format;
mod guard;
mod land;
mod log;
mod model;
mod paste;
mod rewrite;
mod settings;
mod snippets;
mod spell;
mod transcribe;
mod translit;
mod updates;
mod words;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::{Shortcut, ShortcutState};
use transcribe::{Device, Engine, OutputLanguage};

/// The current hold-to-talk hotkey, for messages ("Ctrl + `").
fn talk_label(app: &AppHandle) -> String {
    settings::pretty(&app.state::<AppState>().settings.lock().unwrap().talk_hotkey)
}

// Ask laptop graphics drivers to run Parrot on the dedicated GPU (NVIDIA / AMD)
// instead of the power-saving integrated one. build.rs exports these symbols.
#[cfg(windows)]
#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;
#[cfg(windows)]
#[no_mangle]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;
/// Anything shorter is treated as an accidental tap.
const MIN_RECORDING: Duration = Duration::from_millis(350);

// ---------- Messages to the pill UI ----------

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiEvent {
    /// First-run model download.
    Setup { progress: f32, label: String },
    /// A short message in the pill.
    Info { message: String },
    /// Model loading into memory.
    Loading,
    Ready { device: String },
    /// `mode` is "EN", "HI" or "EDIT", shown as a small tag on the pill.
    /// `locked`: hands-free recording (tap the shortcut again to finish).
    Listening { mode: String, locked: bool },
    Level { value: f32 },
    /// `label` like "Writing…" or "Rewriting…".
    Thinking { label: String },
    Done { text: String, device: Device, ms: u128 },
    Nothing,
    Error { message: String },
}

pub fn emit(app: &AppHandle, ev: UiEvent) {
    if let UiEvent::Error { message } = &ev {
        plog!("Error shown: {message}");
    }
    // Remember setup/ready states so the pill can catch up if it loads late.
    if matches!(ev, UiEvent::Setup { .. } | UiEvent::Loading | UiEvent::Ready { .. }) {
        if let Some(state) = app.try_state::<AppState>() {
            *state.last_status.lock().unwrap() = Some(ev.clone());
        }
    }
    let _ = app.emit("parrot", ev);
}

/// Called by the pill when it first loads.
#[tauri::command]
fn current_status(state: tauri::State<'_, AppState>) -> Option<UiEvent> {
    state.last_status.lock().unwrap().clone()
}

/// Lets the widget write problems into parrot.log, so they can be diagnosed.
#[tauri::command]
fn ui_log(message: String) {
    let m: String = message.chars().take(500).collect();
    plog!("Widget: {m}");
}

// ---------- Settings ----------

fn yes() -> bool {
    true
}

fn default_talk() -> String {
    settings::DEFAULT_TALK.into()
}
fn default_switch() -> String {
    settings::DEFAULT_SWITCH.into()
}
fn default_rewrite() -> String {
    settings::DEFAULT_REWRITE.into()
}

/// Running totals shown in the widget. Counted on this computer only.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    pub words: u64,
    pub dictations: u64,
    /// Seconds spent speaking.
    pub speaking_secs: f64,
}

impl Stats {
    /// Typing speed used for "time saved" (a typical typing speed).
    pub const TYPING_WPM: f64 = 40.0;
    pub fn add(&mut self, words: usize, spoke_secs: f64) {
        self.words += words as u64;
        self.dictations += 1;
        self.speaking_secs += spoke_secs;
    }
    /// Time it would take to type these words, minus the time spent speaking them.
    pub fn saved_secs(&self) -> f64 {
        (self.words as f64 / Self::TYPING_WPM * 60.0 - self.speaking_secs).max(0.0)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    output: OutputLanguage,
    /// AI cleanup of English dictations (fillers, corrections, numbers).
    #[serde(default = "yes")]
    cleanup: bool,
    /// Hold-to-talk hotkey, e.g. "Ctrl+Backquote".
    #[serde(default = "default_talk")]
    pub talk_hotkey: String,
    /// Switch English/Hinglish, e.g. "Ctrl+Shift+Backquote".
    #[serde(default = "default_switch")]
    pub switch_hotkey: String,
    /// Personal word library.
    #[serde(default)]
    pub words: Vec<words::WordEntry>,
    /// Where you dragged the pill (screen pixels); None = bottom centre.
    #[serde(default)]
    pub pill_xy: Option<(i32, i32)>,
    /// Set once the first-run walkthrough is finished or skipped.
    #[serde(default)]
    pub onboarded: bool,
    /// Say a phrase, paste saved text.
    #[serde(default)]
    pub snippets: Vec<snippets::Snippet>,
    /// Hold to rewrite the selected text by voice, e.g. "Ctrl+Alt+Backquote".
    #[serde(default = "default_rewrite")]
    pub rewrite_hotkey: String,
    /// Light mode: a smaller, faster English speech model for computers without a GPU.
    #[serde(default)]
    pub light: bool,
    #[serde(default)]
    pub stats: Stats,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output: OutputLanguage::English,
            cleanup: true,
            talk_hotkey: default_talk(),
            switch_hotkey: default_switch(),
            words: Vec::new(),
            pill_xy: None,
            onboarded: false,
            snippets: Vec::new(),
            rewrite_hotkey: default_rewrite(),
            light: false,
            stats: Stats::default(),
        }
    }
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

fn load_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(app: &AppHandle, s: &Settings) {
    if let Some(p) = settings_path(app) {
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(p, serde_json::to_string_pretty(s).unwrap_or_default());
    }
}

// ---------- App state ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Dictate,
    Rewrite,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Starting,
    Ready,
    Recording,
    Processing,
}

pub struct AppState {
    phase: Mutex<Phase>,
    /// (hold-to-talk, switch-language, rewrite) as currently registered.
    hotkeys: Mutex<(Shortcut, Shortcut, Shortcut)>,
    /// What the current recording is for.
    kind: Mutex<Kind>,
    /// Hands-free: a quick tap started a recording that runs until the next tap.
    locked: Mutex<bool>,
    /// The tap that ends a hands-free recording also sends a "released"; skip it.
    ignore_release: Mutex<bool>,
    /// Counts recordings, so a timer can tell if it's still the same one.
    session: Mutex<u64>,
    rewriter: Mutex<Option<rewrite::Rewrite>>,
    /// The rewrite model is downloading or starting.
    rewriter_starting: Mutex<bool>,
    /// The GPU the speech model runs on (the local AI models use the same one).
    gpu_name: Mutex<Option<String>>,
    hint_item: Mutex<Option<MenuItem<tauri::Wry>>>,
    /// True while the pill can be dragged around (from the widget).
    moving_pill: Mutex<bool>,
    started_at: Mutex<Option<Instant>>,
    recorder: audio::Recorder,
    engine: Arc<Mutex<Option<Engine>>>,
    pub settings: Mutex<Settings>,
    pub status_item: Mutex<Option<MenuItem<tauri::Wry>>>,
    english_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    hinglish_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    pub cleanup_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    last_status: Mutex<Option<UiEvent>>,
    cleaner: Mutex<Option<cleanup::Cleanup>>,
    /// Which speech model is currently loaded.
    loaded_lang: Mutex<Option<OutputLanguage>>,
    /// Whether the loaded English model is the light one.
    loaded_light: Mutex<bool>,
}

fn set_status(app: &AppHandle, text: &str) {
    if let Some(item) = app.state::<AppState>().status_item.lock().unwrap().as_ref() {
        let _ = item.set_text(text);
    }
    let _ = app.emit_to("settings", "parrot-status", text.to_string());
}

// ---------- Hotkey flow ----------

/// A press shorter than this starts hands-free recording instead of hold-to-talk.
const TAP: Duration = Duration::from_millis(350);
/// Hands-free recordings stop on their own after this long.
const HANDS_FREE_LIMIT: Duration = Duration::from_secs(5 * 60);

fn mode_tag(app: &AppHandle, kind: Kind) -> String {
    match kind {
        Kind::Rewrite => "EDIT".into(),
        Kind::Dictate => match app.state::<AppState>().settings.lock().unwrap().output {
            OutputLanguage::English => "EN".into(),
            OutputLanguage::Hinglish => "HI".into(),
        },
    }
}

fn on_press(app: &AppHandle, kind: Kind) {
    let state = app.state::<AppState>();
    let mut phase = state.phase.lock().unwrap();
    match *phase {
        Phase::Ready => {
            *phase = Phase::Recording;
            *state.kind.lock().unwrap() = kind;
            *state.locked.lock().unwrap() = false;
            *state.session.lock().unwrap() += 1;
            *state.started_at.lock().unwrap() = Some(Instant::now());
            state.recorder.start();
            emit(app, UiEvent::Listening { mode: mode_tag(app, kind), locked: false });
        }
        // Second tap of a hands-free recording: finish it now.
        Phase::Recording if *state.locked.lock().unwrap() => {
            *state.locked.lock().unwrap() = false;
            *state.ignore_release.lock().unwrap() = true;
            drop(phase);
            stop_and_process(app);
        }
        Phase::Starting => emit(
            app,
            UiEvent::Error { message: "Parrot is still getting ready…".into() },
        ),
        // Key auto-repeat while held, or still busy with the last dictation.
        Phase::Recording | Phase::Processing => {}
    }
}

fn on_release(app: &AppHandle) {
    let state = app.state::<AppState>();
    if std::mem::take(&mut *state.ignore_release.lock().unwrap()) {
        return;
    }
    if *state.phase.lock().unwrap() != Phase::Recording || *state.locked.lock().unwrap() {
        return;
    }
    let held = state.started_at.lock().unwrap().map(|t| t.elapsed()).unwrap_or_default();
    if held < TAP {
        // A quick tap: keep recording hands-free until the next tap.
        *state.locked.lock().unwrap() = true;
        let kind = *state.kind.lock().unwrap();
        emit(app, UiEvent::Listening { mode: mode_tag(app, kind), locked: true });
        plog!("Hands-free recording started");
        let session = *state.session.lock().unwrap();
        let app = app.clone();
        thread::spawn(move || {
            thread::sleep(HANDS_FREE_LIMIT);
            let state = app.state::<AppState>();
            let still = *state.session.lock().unwrap() == session
                && *state.locked.lock().unwrap()
                && *state.phase.lock().unwrap() == Phase::Recording;
            if still {
                plog!("Hands-free recording hit the time limit");
                *state.locked.lock().unwrap() = false;
                stop_and_process(&app);
            }
        });
        return;
    }
    stop_and_process(app);
}

/// Stops recording and turns it into text (or a rewrite), then pastes it.
fn stop_and_process(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut phase = state.phase.lock().unwrap();
        if *phase != Phase::Recording {
            return;
        }
        *phase = Phase::Processing;
    }
    let kind = *state.kind.lock().unwrap();
    let held = state
        .started_at
        .lock()
        .unwrap()
        .take()
        .map(|t| t.elapsed())
        .unwrap_or_default();
    let recording = state.recorder.stop();

    let app = app.clone();
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let finish = |app: &AppHandle| *app.state::<AppState>().phase.lock().unwrap() = Phase::Ready;

        if let Some(err) = recording.error {
            emit(&app, UiEvent::Error { message: err });
            return finish(&app);
        }
        if held < MIN_RECORDING || recording.samples.len() < (audio::TARGET_RATE as usize / 4) {
            emit(&app, UiEvent::Nothing);
            return finish(&app);
        }

        let samples = audio::prepare(&recording.samples);
        if samples.len() < (audio::TARGET_RATE as usize / 4) {
            emit(&app, UiEvent::Nothing);
            return finish(&app);
        }
        let spoke_secs = samples.len() as f64 / audio::TARGET_RATE as f64;
        if kind == Kind::Rewrite {
            run_rewrite(&app, &samples, spoke_secs);
            return finish(&app);
        }
        emit(&app, UiEvent::Thinking { label: "Writing…".into() });
        land::prepare(&app);
        let (lang, library, snips) = {
            let s = state.settings.lock().unwrap();
            (s.output, s.words.clone(), s.snippets.clone())
        };
        let mut hint = words::prompt_hint(&library);
        let snip_words = snippets::prompt_words(&snips);
        if !snip_words.is_empty() {
            hint = format!("{hint} {snip_words}.").trim().to_string();
        }
        let t0 = Instant::now();
        let result = {
            let mut guard = state.engine.lock().unwrap();
            match guard.as_mut() {
                Some(engine) => engine.transcribe(&samples, lang, &hint),
                None => Err("Speech model isn't loaded yet".into()),
            }
        };

        // AI cleanup (English only), then small formatting fixes.
        let result = result.map(|(text, device)| {
            if text.is_empty() {
                return (text, device);
            }
            // A dictation that is just a snippet phrase pastes the saved text instead.
            if let Some((trigger, filled)) = snippets::find(&words::apply(&text, &library), &snips) {
                plog!("Snippet {trigger:?} ← {text:?}");
                return (filled, device);
            }
            let settings = state.settings.lock().unwrap().clone();
            let mut text = text;
            if lang == OutputLanguage::Hinglish {
                let roman = spell::chat_spelling(&translit::to_hinglish(&text));
                plog!("Hindi: {text:?} → Hinglish: {roman:?}");
                text = roman;
            }
            if lang == OutputLanguage::English {
                text = guard::strip_fillers(&text);
            }
            if settings.cleanup && lang == OutputLanguage::English {
                if let Some(c) = state.cleaner.lock().unwrap().as_ref() {
                    match c.clean(&text) {
                        Ok(cleaned) => {
                            plog!("Raw: {text:?} → Clean: {cleaned:?}");
                            text = cleaned;
                        }
                        Err(e) => plog!("Cleanup skipped: {e}"),
                    }
                }
            }
            (format::apply(&words::apply(&text, &library)), device)
        });
        let ms = t0.elapsed().as_millis();

        match result {
            Ok((text, _)) if text.is_empty() => emit(&app, UiEvent::Nothing),
            Ok((text, device)) => {
                // Trailing space so the next dictation doesn't glue onto this one.
                let to_paste = format!("{text} ");
                match land::paste(&app, &text, &to_paste, ms) {
                    Ok(()) => {
                        add_stats(&app, &text, spoke_secs);
                        emit(&app, UiEvent::Done { text, device, ms });
                    }
                    Err(e) => emit(&app, UiEvent::Error { message: e }),
                }
            }
            Err(e) => emit(&app, UiEvent::Error { message: e }),
        }
        land::dismiss(&app);
        finish(&app);
    });
}

/// Adds a finished dictation to the totals and tells the widget.
fn add_stats(app: &AppHandle, text: &str, spoke_secs: f64) {
    let state = app.state::<AppState>();
    let stats = {
        let mut s = state.settings.lock().unwrap();
        s.stats.add(text.split_whitespace().count(), spoke_secs);
        save_settings(app, &s);
        s.stats.clone()
    };
    let _ = app.emit_to("settings", "parrot-stats", settings::stats_view(&stats));
}

/// The rewrite shortcut: the recording is an instruction for the selected text.
fn run_rewrite(app: &AppHandle, samples: &[f32], spoke_secs: f64) {
    let state = app.state::<AppState>();
    if state.rewriter.lock().unwrap().is_none() {
        start_rewriter(app.clone());
        emit(app, UiEvent::Error {
            message: "Rewrite is setting up (one-time 1.1 GB download). Try again in a few minutes.".into(),
        });
        return;
    }
    emit(app, UiEvent::Thinking { label: "Listening to your instruction…".into() });
    let t0 = Instant::now();
    let instruction = {
        let mut guard = state.engine.lock().unwrap();
        match guard.as_mut() {
            Some(engine) => engine.transcribe(samples, state.settings.lock().unwrap().output, ""),
            None => Err("Speech model isn't loaded yet".into()),
        }
    };
    let (instruction, device) = match instruction {
        Ok((t, d)) if !t.trim().is_empty() => (t, d),
        Ok(_) => return emit(app, UiEvent::Nothing),
        Err(e) => return emit(app, UiEvent::Error { message: e }),
    };
    // Copy the selection only now: the shortcut's keys are released by this point,
    // so Ctrl+C isn't mixed up with them.
    let selection = match paste::copy_selection() {
        Ok(s) => s,
        Err(e) => return emit(app, UiEvent::Error { message: e }),
    };
    plog!("Rewrite instruction {instruction:?}, selection: {} chars", selection.as_deref().map_or(0, |s| s.chars().count()));
    emit(app, UiEvent::Thinking {
        label: if selection.is_some() { "Rewriting…".into() } else { "Writing…".into() },
    });
    let result = match state.rewriter.lock().unwrap().as_ref() {
        Some(r) => r.run(&instruction, selection.as_deref()),
        None => Err("Rewrite isn't ready yet".into()),
    };
    match result {
        Ok(text) => {
            // Pasting over a selection replaces it.
            let to_paste = if selection.is_some() { text.clone() } else { format!("{text} ") };
            match paste::paste(&to_paste) {
                Ok(()) => {
                    add_stats(app, &text, spoke_secs);
                    emit(app, UiEvent::Done { text, device, ms: t0.elapsed().as_millis() });
                }
                Err(e) => emit(app, UiEvent::Error { message: e }),
            }
        }
        Err(e) => emit(app, UiEvent::Error { message: e }),
    }
}

/// "Set up rewrite" in the widget.
#[tauri::command]
fn setup_rewrite(app: AppHandle) {
    start_rewriter(app);
}

/// Downloads (first time) and starts the rewrite model in the background.
fn start_rewriter(app: AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut starting = state.rewriter_starting.lock().unwrap();
        if *starting {
            return;
        }
        *starting = true;
    }
    let _ = app.emit_to("settings", "parrot-rewrite", "starting");
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let done = |app: &AppHandle| {
            *app.state::<AppState>().rewriter_starting.lock().unwrap() = false;
            let ready = app.state::<AppState>().rewriter.lock().unwrap().is_some();
            let _ = app.emit_to("settings", "parrot-rewrite", if ready { "ready" } else { "off" });
        };
        let Ok(data_dir) = app.path().app_local_data_dir() else { return done(&app) };
        let path = model::path(&data_dir, &model::REWRITE);
        if !model::is_ready(&path, &model::REWRITE) {
            if let Err(e) = download_with_progress(&app, &path, &model::REWRITE, "Downloading rewrite model") {
                plog!("Rewrite model download failed: {e}");
                emit(&app, UiEvent::Error { message: "Couldn't download the rewrite model. Check your internet and try again.".into() });
                return done(&app);
            }
        }
        let server = llama_server_path(&app);
        let gpu = state.gpu_name.lock().unwrap().clone();
        match rewrite::Rewrite::start(&server, &path, gpu.as_deref()) {
            Ok(r) => {
                plog!("Rewrite ready on {}", r.device);
                *state.rewriter.lock().unwrap() = Some(r);
                let label = settings::pretty(&state.settings.lock().unwrap().rewrite_hotkey);
                set_status_ready(&app);
                emit(&app, UiEvent::Info { message: format!("Rewrite ready: select text, hold {label}") });
            }
            Err(e) => {
                plog!("Rewrite unavailable: {e}");
                emit(&app, UiEvent::Error { message: "Rewrite couldn't start. See the log for details.".into() });
            }
        }
        done(&app);
    });
}

fn llama_server_path(app: &AppHandle) -> PathBuf {
    app.path()
        .resource_dir()
        .map(|d| d.join("llm").join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" }))
        .unwrap_or_default()
}

/// Puts the "ready" status back after a download message replaced it.
fn set_status_ready(app: &AppHandle) {
    let state = app.state::<AppState>();
    let lang = *state.loaded_lang.lock().unwrap();
    let light = *state.loaded_light.lock().unwrap();
    if let Some(lang) = lang {
        let which = match lang {
            OutputLanguage::English if light => "English (light)",
            OutputLanguage::English => "English",
            OutputLanguage::Hinglish => "Hinglish",
        };
        let device = state.engine.lock().unwrap().as_ref().and_then(|e| e.gpu_label()).unwrap_or_else(|| "CPU".into());
        set_status(app, &format!("{which} · ready on {device} — hold {}", talk_label(app)));
    }
}

// ---------- Startup: download + load the model ----------

fn boot_engine(app: AppHandle) {
    thread::spawn(move || {
        let data_dir = match app.path().app_local_data_dir() {
            Ok(d) => d,
            Err(e) => {
                emit(&app, UiEvent::Error { message: format!("No data folder: {e}") });
                return;
            }
        };
        model::remove_old(&data_dir);

        // 1) Speech model for the chosen language (English or Hinglish).
        let lang = app.state::<AppState>().settings.lock().unwrap().output;
        let gpu_name = match load_speech(&app, lang) {
            Ok(full) => full,
            Err(()) => return,
        };
        *app.state::<AppState>().gpu_name.lock().unwrap() = gpu_name.clone();

        // 2) AI cleanup model (Parrot already works while this sets up).
        let cpath = model::path(&data_dir, &model::CLEANUP);
        if !model::is_ready(&cpath, &model::CLEANUP) {
            if let Err(e) = download_with_progress(&app, &cpath, &model::CLEANUP, "Downloading AI cleanup") {
                plog!("Cleanup model download failed: {e}");
                return;
            }
        }
        let server = llama_server_path(&app);
        match cleanup::Cleanup::start(&server, &cpath, gpu_name.as_deref()) {
            Ok(c) => {
                plog!("AI cleanup ready on {}", c.device);
                *app.state::<AppState>().cleaner.lock().unwrap() = Some(c);
                if *app.state::<AppState>().phase.lock().unwrap() == Phase::Ready {
                    emit(&app, UiEvent::Info { message: "AI cleanup ready".into() });
                }
            }
            Err(e) => plog!("AI cleanup unavailable: {e}"),
        }

        // 3) Rewrite model, if it was downloaded before (first use downloads it).
        if model::is_ready(&model::path(&data_dir, &model::REWRITE), &model::REWRITE) {
            start_rewriter(app.clone());
        }
    });
}

/// Downloads (if needed) and loads the speech model for `lang`, replacing whatever was
/// loaded before. Only one speech model is kept on the GPU at a time.
/// Returns the GPU's full name (used to put the cleanup model on the same GPU).
fn load_speech(app: &AppHandle, lang: OutputLanguage) -> Result<Option<String>, ()> {
    let state = app.state::<AppState>();
    let fail = |msg: String| {
        set_status(app, "Could not load speech model — restart Parrot to retry");
        emit(app, UiEvent::Error { message: msg });
    };
    let Ok(data_dir) = app.path().app_local_data_dir() else {
        fail("No data folder".into());
        return Err(());
    };
    let light = state.settings.lock().unwrap().light;
    let (spec, first_label) = match lang {
        OutputLanguage::English if light => (&model::SPEECH_LIGHT, "Downloading light model"),
        OutputLanguage::English => (&model::SPEECH, "Setting up Parrot"),
        OutputLanguage::Hinglish => (&model::HINGLISH, "Downloading Hinglish model"),
    };
    let path = model::path(&data_dir, spec);
    if !model::is_ready(&path, spec) {
        if let Err(e) = download_with_progress(app, &path, spec, first_label) {
            fail(e);
            return Err(());
        }
    }
    set_status(app, "Loading speech model…");
    emit(app, UiEvent::Loading);
    // Free the old model's GPU memory before loading the new one.
    *state.engine.lock().unwrap() = None;
    match Engine::load(&path) {
        Ok(engine) => {
            let device = engine.gpu_label().unwrap_or_else(|| "CPU".to_string());
            let full = engine.gpu_full_name();
            *state.engine.lock().unwrap() = Some(engine);
            *state.loaded_lang.lock().unwrap() = Some(lang);
            *state.loaded_light.lock().unwrap() = light && lang == OutputLanguage::English;
            *state.phase.lock().unwrap() = Phase::Ready;
            let which = match lang {
                OutputLanguage::English if light => "English (light)",
                OutputLanguage::English => "English",
                OutputLanguage::Hinglish => "Hinglish",
            };
            plog!("{which} speech model ready ({})", spec.file);
            set_status(app, &format!("{which} · ready on {device} — hold {}", talk_label(app)));
            emit(app, UiEvent::Ready { device: format!("{device} · {which}") });
            Ok(full)
        }
        Err(e) => {
            fail(e);
            Err(())
        }
    }
}

/// Downloads a model, showing progress in the pill when Parrot isn't busy dictating.
fn download_with_progress(
    app: &AppHandle,
    path: &std::path::Path,
    spec: &model::ModelSpec,
    label: &str,
) -> Result<(), String> {
    let busy = |app: &AppHandle| {
        matches!(*app.state::<AppState>().phase.lock().unwrap(), Phase::Recording | Phase::Processing)
    };
    let mut last = -1i32;
    model::download(path, spec, |p| {
        let pct = (p * 100.0) as i32;
        if pct != last {
            last = pct;
            set_status(app, &format!("{label}… {pct}%"));
            if !busy(app) {
                emit(app, UiEvent::Setup { progress: p, label: label.to_string() });
            }
        }
    })
}

// ---------- Tray menu ----------

pub fn set_output(app: &AppHandle, lang: OutputLanguage) {
    let state = app.state::<AppState>();
    {
        let mut s = state.settings.lock().unwrap();
        s.output = lang;
        save_settings(app, &s);
    }
    if let Some(i) = state.english_item.lock().unwrap().as_ref() {
        let _ = i.set_checked(lang == OutputLanguage::English);
    }
    if let Some(i) = state.hinglish_item.lock().unwrap().as_ref() {
        let _ = i.set_checked(lang == OutputLanguage::Hinglish);
    };

    let name = match lang {
        OutputLanguage::English => "English",
        OutputLanguage::Hinglish => "Hinglish",
    };
    plog!("Switched to {name}");
    let _ = app.emit_to("settings", "parrot-language", if lang == OutputLanguage::Hinglish { "hinglish" } else { "english" });
    emit(app, UiEvent::Info { message: format!("Switched to {name}") });

    // Swap the speech model if a different one is needed (after any dictation in progress).
    if *state.loaded_lang.lock().unwrap() == Some(lang) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let mut waited = 0;
        loop {
            {
                let mut phase = state.phase.lock().unwrap();
                if *phase == Phase::Ready || waited > 120 {
                    *phase = Phase::Starting;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(250));
            waited += 1;
        }
        // The user may have toggled back meanwhile.
        let want = state.settings.lock().unwrap().output;
        if *state.loaded_lang.lock().unwrap() == Some(want) {
            *state.phase.lock().unwrap() = Phase::Ready;
            return;
        }
        let _ = load_speech(&app, want);
    });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let output = app.state::<AppState>().settings.lock().unwrap().output;
    let status = MenuItem::with_id(app, "status", "Starting…", false, None::<&str>)?;
    let (talk, switch) = {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        (settings::pretty(&s.talk_hotkey), settings::pretty(&s.switch_hotkey))
    };
    let hint = MenuItem::with_id(app, "hint", format!("Hold {talk} to dictate · {switch} to switch language"), false, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let english = CheckMenuItem::with_id(app, "out_en", "Type in English", true, output == OutputLanguage::English, None::<&str>)?;
    let hinglish = CheckMenuItem::with_id(app, "out_hi", "Type in Hinglish (beta)", true, output == OutputLanguage::Hinglish, None::<&str>)?;
    let cleanup_on = app.state::<AppState>().settings.lock().unwrap().cleanup;
    let cleanup_item = CheckMenuItem::with_id(app, "cleanup", "AI cleanup (English)", true, cleanup_on, None::<&str>)?;
    let open_log = MenuItem::with_id(app, "log", "Open log", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Parrot", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &hint,
            &PredefinedMenuItem::separator(app)?,
            &english,
            &hinglish,
            &cleanup_item,
            &PredefinedMenuItem::separator(app)?,
            &settings_item,
            &open_log,
            &quit,
        ],
    )?;

    let state = app.state::<AppState>();
    *state.status_item.lock().unwrap() = Some(status);
    *state.hint_item.lock().unwrap() = Some(hint);
    *state.english_item.lock().unwrap() = Some(english);
    *state.hinglish_item.lock().unwrap() = Some(hinglish);
    *state.cleanup_item.lock().unwrap() = Some(cleanup_item);

    TrayIconBuilder::with_id("parrot")
        .icon(app.default_window_icon().cloned().expect("app icon missing"))
        .tooltip("Parrot — private dictation")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "out_en" => set_output(app, OutputLanguage::English),
            "out_hi" => set_output(app, OutputLanguage::Hinglish),
            "cleanup" => {
                let state = app.state::<AppState>();
                let on = {
                    let mut s = state.settings.lock().unwrap();
                    s.cleanup = !s.cleanup;
                    save_settings(app, &s);
                    s.cleanup
                };
                if let Some(i) = state.cleanup_item.lock().unwrap().as_ref() {
                    let _ = i.set_checked(on);
                };
            }
            "settings" => settings::open_window(app),
            "log" => {
                if let Some(p) = log::path() {
                    #[cfg(target_os = "macos")]
                    let _ = std::process::Command::new("open").arg("-t").arg(p).spawn();
                    #[cfg(not(target_os = "macos"))]
                    let _ = std::process::Command::new("notepad").arg(p).spawn();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

fn main() {
    // Command-line evals (used by CI): parrot --eval-cleanup …
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--eval-cleanup") {
        std::process::exit(evals::cli_cleanup(&args[2..]));
    }
    tauri::Builder::default()
        // Opening Parrot again (Start menu / desktop shortcut) just shows the widget.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            settings::open_window(app);
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    let (talk, switch, rewrite) = *app.state::<AppState>().hotkeys.lock().unwrap();
                    if shortcut == &switch {
                        if event.state == ShortcutState::Pressed {
                            let next = match app.state::<AppState>().settings.lock().unwrap().output {
                                OutputLanguage::English => OutputLanguage::Hinglish,
                                OutputLanguage::Hinglish => OutputLanguage::English,
                            };
                            set_output(app, next);
                        }
                    } else if shortcut == &talk || shortcut == &rewrite {
                        let kind = if shortcut == &rewrite { Kind::Rewrite } else { Kind::Dictate };
                        match event.state {
                            ShortcutState::Pressed => on_press(app, kind),
                            ShortcutState::Released => on_release(app),
                        }
                    }
                })
                .build(),
        )
        // The settings window hides instead of closing, so Parrot keeps running.
        .on_window_event(|window, event| {
            if window.label() == "pill" {
                if let WindowEvent::Moved(pos) = event {
                    let app = window.app_handle();
                    if *app.state::<AppState>().moving_pill.lock().unwrap() {
                        settings::save_pill_xy(app, pos.x, pos.y);
                    }
                }
            }
            if window.label() == "settings" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                    // In case it was closed mid-way through recording a shortcut or moving the pill.
                    let app = window.app_handle().clone();
                    settings::pause_hotkeys(app.clone(), false);
                    if *app.state::<AppState>().moving_pill.lock().unwrap() {
                        settings::move_pill(app, false);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            current_status,
            settings::get_settings,
            settings::save_word,
            settings::remove_word,
            settings::pause_hotkeys,
            settings::set_hotkey,
            settings::move_pill,
            settings::reset_pill,
            settings::set_language,
            settings::set_cleanup,
            settings::finish_onboarding,
            settings::set_light,
            setup_rewrite,
            land::fly_ready,
            ui_log,
            evals::eval_info,
            evals::eval_record_start,
            evals::eval_record_stop,
            evals::eval_run,
            evals::eval_open_folder,
            settings::save_snippet,
            settings::remove_snippet,
            updates::check_for_update,
            updates::pending_update,
            updates::install_update,
            settings::quit_parrot
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            if let Ok(dir) = handle.path().app_local_data_dir() {
                log::init(&dir);
            }
            plog!("Parrot {} starting", env!("CARGO_PKG_VERSION"));
            let level_handle = handle.clone();
            let recorder = audio::Recorder::spawn(move |v| emit(&level_handle, UiEvent::Level { value: v }));
            let settings = load_settings(&handle);
            app.manage(AppState {
                phase: Mutex::new(Phase::Starting),
                hotkeys: Mutex::new((
                    settings::parse(settings::DEFAULT_TALK).unwrap(),
                    settings::parse(settings::DEFAULT_SWITCH).unwrap(),
                    settings::parse(settings::DEFAULT_REWRITE).unwrap(),
                )),
                kind: Mutex::new(Kind::Dictate),
                locked: Mutex::new(false),
                ignore_release: Mutex::new(false),
                session: Mutex::new(0),
                rewriter: Mutex::new(None),
                rewriter_starting: Mutex::new(false),
                gpu_name: Mutex::new(None),
                loaded_light: Mutex::new(false),
                hint_item: Mutex::new(None),
                moving_pill: Mutex::new(false),
                started_at: Mutex::new(None),
                recorder,
                engine: Arc::new(Mutex::new(None)),
                settings: Mutex::new(settings),
                status_item: Mutex::new(None),
                english_item: Mutex::new(None),
                hinglish_item: Mutex::new(None),
                cleanup_item: Mutex::new(None),
                last_status: Mutex::new(None),
                cleaner: Mutex::new(None),
                loaded_lang: Mutex::new(None),
            });
            build_tray(&handle)?;
            settings::register_from_settings(&handle);
            settings::place_pill(&handle);
            land::create(&handle);
            #[cfg(feature = "lab")]
            lab(handle);
            #[cfg(not(feature = "lab"))]
            {
            settings::open_window(&handle);
            updates::start_background_checks(handle.clone());
            boot_engine(handle);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Parrot")
        .run(|app, event| {
            // Shut the background cleanup engine down with Parrot.
            if let RunEvent::Exit = event {
                if let Some(mut r) = app.state::<AppState>().rewriter.lock().unwrap().take() {
                    r.stop();
                }
                if let Some(mut c) = app.state::<AppState>().cleaner.lock().unwrap().take() {
                    c.stop();
                }
            }
        });
}

#[cfg(feature = "lab")]
fn lab(app: AppHandle) {
    use std::io::Write;
    thread::spawn(move || {
        let mut log = fs::File::create("lab.log").unwrap();
        loop {
            thread::sleep(Duration::from_millis(50));
            let Ok(text) = fs::read_to_string("go.txt") else { continue };
            let _ = fs::remove_file("go.txt");
            let text = text.trim().to_string();
            #[cfg(windows)]
            let _ = writeln!(log, "before {}", caret::report());
            emit(&app, UiEvent::Listening { mode: "EN".into(), locked: false });
            for i in 0..24 { emit(&app, UiEvent::Level { value: 0.25 + 0.6 * ((i * 37 % 11) as f32 / 11.0) }); thread::sleep(Duration::from_millis(40)); }
            emit(&app, UiEvent::Thinking { label: "Writing…".into() });
            land::prepare(&app);
            thread::sleep(Duration::from_millis(700));
            #[cfg(windows)]
            let _ = writeln!(log, "shown  {}", caret::report());
            let t = Instant::now();
            let r = land::paste(&app, &text, &format!("{text} "), 700);
            emit(&app, UiEvent::Done { text: text.clone(), device: Device::Gpu, ms: 700 });
            let _ = writeln!(log, "paste {r:?} {:?}", t.elapsed());
            thread::sleep(Duration::from_millis(1800));
            #[cfg(windows)]
            let _ = writeln!(log, "after  {}", caret::report());
            let _ = fs::write("done.txt", "x");
        }
    });
}
