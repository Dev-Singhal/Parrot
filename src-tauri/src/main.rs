// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod log;
mod model;
mod paste;
mod transcribe;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};
use transcribe::{Device, Engine, OutputLanguage};

/// Hold to talk, release to paste.
const HOTKEY_LABEL: &str = "Ctrl + `";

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
enum UiEvent {
    /// First-run model download.
    Setup { progress: f32 },
    /// Model loading into memory.
    Loading,
    Ready { device: String },
    Listening,
    Level { value: f32 },
    Thinking,
    Done { text: String, device: Device, ms: u128 },
    Nothing,
    Error { message: String },
}

fn emit(app: &AppHandle, ev: UiEvent) {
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

// ---------- Settings ----------

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    output: OutputLanguage,
}

impl Default for Settings {
    fn default() -> Self {
        Self { output: OutputLanguage::English }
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

fn save_settings(app: &AppHandle, s: &Settings) {
    if let Some(p) = settings_path(app) {
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(p, serde_json::to_string_pretty(s).unwrap_or_default());
    }
}

// ---------- App state ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Starting,
    Ready,
    Recording,
    Processing,
}

struct AppState {
    phase: Mutex<Phase>,
    started_at: Mutex<Option<Instant>>,
    recorder: audio::Recorder,
    engine: Arc<Mutex<Option<Engine>>>,
    settings: Mutex<Settings>,
    status_item: Mutex<Option<MenuItem<tauri::Wry>>>,
    english_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    hinglish_item: Mutex<Option<CheckMenuItem<tauri::Wry>>>,
    last_status: Mutex<Option<UiEvent>>,
}

fn set_status(app: &AppHandle, text: &str) {
    if let Some(item) = app.state::<AppState>().status_item.lock().unwrap().as_ref() {
        let _ = item.set_text(text);
    }
}

// ---------- Hotkey flow ----------

fn on_press(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut phase = state.phase.lock().unwrap();
    match *phase {
        Phase::Ready => {
            *phase = Phase::Recording;
            *state.started_at.lock().unwrap() = Some(Instant::now());
            state.recorder.start();
            emit(app, UiEvent::Listening);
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
    {
        let mut phase = state.phase.lock().unwrap();
        if *phase != Phase::Recording {
            return;
        }
        *phase = Phase::Processing;
    }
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
        emit(&app, UiEvent::Thinking);
        let lang = state.settings.lock().unwrap().output;
        let t0 = Instant::now();
        let result = {
            let mut guard = state.engine.lock().unwrap();
            match guard.as_mut() {
                Some(engine) => engine.transcribe(&samples, lang),
                None => Err("Speech model isn't loaded yet".into()),
            }
        };
        let ms = t0.elapsed().as_millis();

        match result {
            Ok((text, _)) if text.is_empty() => emit(&app, UiEvent::Nothing),
            Ok((text, device)) => {
                // Trailing space so the next dictation doesn't glue onto this one.
                let to_paste = format!("{text} ");
                match paste::paste(&to_paste) {
                    Ok(()) => emit(&app, UiEvent::Done { text, device, ms }),
                    Err(e) => emit(&app, UiEvent::Error { message: e }),
                }
            }
            Err(e) => emit(&app, UiEvent::Error { message: e }),
        }
        finish(&app);
    });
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
        let path = model::model_path(&data_dir);
        if !model::is_ready(&path) {
            set_status(&app, "Downloading speech model (one time, ~875 MB)…");
            emit(&app, UiEvent::Setup { progress: 0.0 });
            let app2 = app.clone();
            if let Err(e) = model::download(&path, |p| emit(&app2, UiEvent::Setup { progress: p })) {
                set_status(&app, "Setup failed — restart Parrot to retry");
                emit(&app, UiEvent::Error { message: e });
                return;
            }
        }

        model::remove_old(&path);
        set_status(&app, "Loading speech model…");
        emit(&app, UiEvent::Loading);
        match Engine::load(&path) {
            Ok(engine) => {
                let device = engine.gpu_label().unwrap_or_else(|| "CPU".to_string());
                let state = app.state::<AppState>();
                *state.engine.lock().unwrap() = Some(engine);
                *state.phase.lock().unwrap() = Phase::Ready;
                set_status(&app, &format!("Ready on {device} — hold {HOTKEY_LABEL}"));
                emit(&app, UiEvent::Ready { device });
            }
            Err(e) => {
                set_status(&app, "Could not load speech model");
                emit(&app, UiEvent::Error { message: e });
            }
        }
    });
}

// ---------- Tray menu ----------

fn set_output(app: &AppHandle, lang: OutputLanguage) {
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
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let output = app.state::<AppState>().settings.lock().unwrap().output;
    let status = MenuItem::with_id(app, "status", "Starting…", false, None::<&str>)?;
    let hint = MenuItem::with_id(app, "hint", format!("Hold {HOTKEY_LABEL} to dictate"), false, None::<&str>)?;
    let english = CheckMenuItem::with_id(app, "out_en", "Type in English", true, output == OutputLanguage::English, None::<&str>)?;
    let hinglish = CheckMenuItem::with_id(app, "out_hi", "Type in Hinglish (beta)", true, output == OutputLanguage::Hinglish, None::<&str>)?;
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
            &PredefinedMenuItem::separator(app)?,
            &open_log,
            &quit,
        ],
    )?;

    let state = app.state::<AppState>();
    *state.status_item.lock().unwrap() = Some(status);
    *state.english_item.lock().unwrap() = Some(english);
    *state.hinglish_item.lock().unwrap() = Some(hinglish);

    TrayIconBuilder::with_id("parrot")
        .icon(app.default_window_icon().cloned().expect("app icon missing"))
        .tooltip("Parrot — private dictation")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "out_en" => set_output(app, OutputLanguage::English),
            "out_hi" => set_output(app, OutputLanguage::Hinglish),
            "log" => {
                if let Some(p) = log::path() {
                    let _ = std::process::Command::new("notepad").arg(p).spawn();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

// ---------- Pill window ----------

fn place_pill(app: &AppHandle) {
    let Some(win) = app.get_webview_window("pill") else { return };
    // Click-through and never steals focus from the app you're typing in.
    let _ = win.set_ignore_cursor_events(true);
    let _ = win.set_focusable(false);
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let area = monitor.work_area();
        let size = win.outer_size().unwrap_or_default();
        let x = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
        let y = area.position.y + area.size.height as i32 - size.height as i32 - (12.0 * monitor.scale_factor()) as i32;
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
}

fn main() {
    let hotkey = Shortcut::new(Some(Modifiers::CONTROL), Code::Backquote);

    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_shortcuts([hotkey])
                .expect("hotkey")
                .with_handler(move |app, shortcut, event| {
                    if shortcut == &hotkey {
                        match event.state {
                            ShortcutState::Pressed => on_press(app),
                            ShortcutState::Released => on_release(app),
                        }
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![current_status])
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
                started_at: Mutex::new(None),
                recorder,
                engine: Arc::new(Mutex::new(None)),
                settings: Mutex::new(settings),
                status_item: Mutex::new(None),
                english_item: Mutex::new(None),
                hinglish_item: Mutex::new(None),
                last_status: Mutex::new(None),
            });
            build_tray(&handle)?;
            place_pill(&handle);
            boot_engine(handle);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Parrot");
}
