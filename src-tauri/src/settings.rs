//! Settings window back end: word library, hotkeys and pill position.

use crate::words::WordEntry;
use crate::{emit, plog, save_settings, AppState, UiEvent};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

pub const DEFAULT_TALK: &str = "Ctrl+Backquote";
pub const DEFAULT_SWITCH: &str = "Ctrl+Shift+Backquote";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PillPosition {
    #[default]
    BottomCenter,
    BottomLeft,
    BottomRight,
    TopCenter,
    TopLeft,
    TopRight,
}

impl PillPosition {
    fn vertical(self) -> &'static str {
        match self {
            Self::TopCenter | Self::TopLeft | Self::TopRight => "top",
            _ => "bottom",
        }
    }
    fn horizontal(self) -> &'static str {
        match self {
            Self::BottomLeft | Self::TopLeft => "left",
            Self::BottomRight | Self::TopRight => "right",
            _ => "center",
        }
    }
}

// ---------- Hotkeys ----------

/// "Ctrl+Shift+Backquote" → "Ctrl + Shift + `"
pub fn pretty(accel: &str) -> String {
    accel
        .split('+')
        .map(|p| match p {
            "Backquote" => "`".to_string(),
            "Space" => "Space".to_string(),
            "Super" => "Win".to_string(),
            "Minus" => "-".to_string(),
            "Equal" => "=".to_string(),
            "Comma" => ",".to_string(),
            "Period" => ".".to_string(),
            "Slash" => "/".to_string(),
            "Backslash" => "\\".to_string(),
            "Semicolon" => ";".to_string(),
            "Quote" => "'".to_string(),
            "BracketLeft" => "[".to_string(),
            "BracketRight" => "]".to_string(),
            k if k.starts_with("Key") && k.len() == 4 => k[3..].to_string(),
            k if k.starts_with("Digit") && k.len() == 6 => k[5..].to_string(),
            k => k.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

pub fn parse(accel: &str) -> Option<Shortcut> {
    Shortcut::from_str(accel).ok()
}

/// Registers the hotkeys saved in settings (falls back to the defaults if one is broken).
pub fn register_from_settings(app: &AppHandle) {
    let (talk, switch) = {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        (s.talk_hotkey, s.switch_hotkey)
    };
    let talk_sc = parse(&talk).or_else(|| parse(DEFAULT_TALK)).unwrap();
    let switch_sc = parse(&switch).or_else(|| parse(DEFAULT_SWITCH)).unwrap();
    let gs = app.global_shortcut();
    if let Err(e) = gs.register(talk_sc) {
        plog!("Could not register talk hotkey {talk}: {e}");
    }
    if let Err(e) = gs.register(switch_sc) {
        plog!("Could not register switch hotkey {switch}: {e}");
    }
    *app.state::<AppState>().hotkeys.lock().unwrap() = (talk_sc, switch_sc);
}

fn refresh_hint(app: &AppHandle) {
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    if let Some(item) = app.state::<AppState>().hint_item.lock().unwrap().as_ref() {
        let _ = item.set_text(format!(
            "Hold {} to dictate · {} to switch language",
            pretty(&s.talk_hotkey),
            pretty(&s.switch_hotkey)
        ));
    }
}

// ---------- Pill placement ----------

pub fn place_pill(app: &AppHandle) {
    let Some(win) = app.get_webview_window("pill") else { return };
    // Click-through and never steals focus from the app you're typing in.
    let _ = win.set_ignore_cursor_events(true);
    let _ = win.set_focusable(false);
    let pos = app.state::<AppState>().settings.lock().unwrap().pill_position;
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let area = monitor.work_area();
        let size = win.outer_size().unwrap_or_default();
        let margin = (8.0 * monitor.scale_factor()) as i32;
        let x = match pos.horizontal() {
            "left" => area.position.x + margin,
            "right" => area.position.x + area.size.width as i32 - size.width as i32 - margin,
            _ => area.position.x + (area.size.width as i32 - size.width as i32) / 2,
        };
        let y = match pos.vertical() {
            "top" => area.position.y + margin,
            _ => area.position.y + area.size.height as i32 - size.height as i32 - margin,
        };
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
    let _ = app.emit_to("pill", "parrot-layout", layout_of(pos));
}

#[derive(Clone, Serialize)]
pub struct Layout {
    vertical: &'static str,
    horizontal: &'static str,
}

fn layout_of(pos: PillPosition) -> Layout {
    Layout { vertical: pos.vertical(), horizontal: pos.horizontal() }
}

// ---------- Commands for the windows ----------

#[derive(Serialize)]
pub struct SettingsView {
    version: &'static str,
    words: Vec<WordEntry>,
    talk_hotkey: String,
    talk_pretty: String,
    switch_hotkey: String,
    switch_pretty: String,
    pill_position: PillPosition,
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsView {
    let s = state.settings.lock().unwrap().clone();
    SettingsView {
        version: env!("CARGO_PKG_VERSION"),
        words: s.words,
        talk_pretty: pretty(&s.talk_hotkey),
        talk_hotkey: s.talk_hotkey,
        switch_pretty: pretty(&s.switch_hotkey),
        switch_hotkey: s.switch_hotkey,
        pill_position: s.pill_position,
    }
}

#[tauri::command]
pub fn pill_layout(state: State<'_, AppState>) -> Layout {
    layout_of(state.settings.lock().unwrap().pill_position)
}

#[tauri::command]
pub fn save_word(app: AppHandle, word: String, heard_as: Vec<String>, replace: Option<String>) -> Result<Vec<WordEntry>, String> {
    let word = word.trim().to_string();
    if word.is_empty() {
        return Err("Type a word first.".into());
    }
    let heard_as: Vec<String> = heard_as
        .into_iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty() && !h.eq_ignore_ascii_case(&word))
        .collect();
    let state = app.state::<AppState>();
    let mut s = state.settings.lock().unwrap();
    // Editing an existing entry (possibly renamed), or adding a new one.
    let key = replace.unwrap_or_else(|| word.clone()).to_lowercase();
    let entry = WordEntry { word: word.clone(), heard_as };
    match s.words.iter().position(|w| w.word.to_lowercase() == key) {
        Some(i) => s.words[i] = entry,
        None => {
            if s.words.iter().any(|w| w.word.eq_ignore_ascii_case(&word)) {
                return Err(format!("“{word}” is already in your library."));
            }
            s.words.insert(0, entry);
        }
    }
    save_settings(&app, &s);
    plog!("Word library: saved {word:?}");
    Ok(s.words.clone())
}

#[tauri::command]
pub fn remove_word(app: AppHandle, word: String) -> Vec<WordEntry> {
    let state = app.state::<AppState>();
    let mut s = state.settings.lock().unwrap();
    s.words.retain(|w| !w.word.eq_ignore_ascii_case(&word));
    save_settings(&app, &s);
    s.words.clone()
}

/// Turns the global hotkeys off while the settings window records a new combination
/// (otherwise pressing it would start a dictation).
#[tauri::command]
pub fn pause_hotkeys(app: AppHandle, paused: bool) {
    let gs = app.global_shortcut();
    if paused {
        let _ = gs.unregister_all();
    } else {
        let _ = gs.unregister_all();
        register_from_settings(&app);
    }
}

/// `which` is "talk" or "switch"; `accel` like "Ctrl+Shift+KeyD" (browser key codes).
#[tauri::command]
pub fn set_hotkey(app: AppHandle, which: String, accel: String) -> Result<String, String> {
    let sc = parse(&accel).ok_or("Parrot can't use that key combination.")?;
    let parts: Vec<&str> = accel.split('+').collect();
    let key = parts.last().copied().unwrap_or("");
    let has_modifier = parts.len() > 1;
    let is_fkey = key.len() >= 2 && key.starts_with('F') && key[1..].chars().all(|c| c.is_ascii_digit());
    if !has_modifier && !is_fkey {
        return Err("Add Ctrl, Alt, Shift or Win — a single key would type into your apps.".into());
    }
    let state = app.state::<AppState>();
    {
        let s = state.settings.lock().unwrap();
        let other = if which == "talk" { &s.switch_hotkey } else { &s.talk_hotkey };
        if parse(other) == Some(sc) {
            return Err("That's already your other Parrot shortcut.".into());
        }
    }

    // Try the new one; if another app owns it, keep the old one.
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if gs.register(sc).is_err() {
        register_from_settings(&app);
        return Err(format!("{} is already used by another app. Try a different one.", pretty(&accel)));
    }
    let _ = gs.unregister(sc);
    {
        let mut s = state.settings.lock().unwrap();
        if which == "talk" {
            s.talk_hotkey = accel.clone();
        } else {
            s.switch_hotkey = accel.clone();
        }
        save_settings(&app, &s);
    }
    register_from_settings(&app);
    refresh_hint(&app);
    plog!("Hotkey ({which}) set to {accel}");
    if which == "talk" {
        emit(&app, UiEvent::Info { message: format!("Hold {} to dictate", pretty(&accel)) });
    }
    Ok(pretty(&accel))
}

#[tauri::command]
pub fn set_pill_position(app: AppHandle, position: PillPosition) {
    {
        let state = app.state::<AppState>();
        let mut s = state.settings.lock().unwrap();
        s.pill_position = position;
        save_settings(&app, &s);
    }
    place_pill(&app);
    // Show the pill briefly in its new spot.
    emit(&app, UiEvent::Info { message: "Parrot will appear here".into() });
}

pub fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("settings-opened", ());
    }
}
