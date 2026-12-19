//! The Parrot widget's back end: word library, hotkeys, language, and moving the pill.

use crate::transcribe::OutputLanguage;
use crate::words::WordEntry;
use crate::{emit, plog, save_settings, set_output, AppState, UiEvent};
use serde::Serialize;
use std::str::FromStr;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

pub const DEFAULT_TALK: &str = "Ctrl+Backquote";
pub const DEFAULT_SWITCH: &str = "Ctrl+Shift+Backquote";
pub const DEFAULT_REWRITE: &str = "Ctrl+Alt+Backquote";

// ---------- Hotkeys ----------

/// "Ctrl+Shift+Backquote" → "Ctrl + Shift + `"
pub fn pretty(accel: &str) -> String {
    accel
        .split('+')
        .map(|p| match p {
            "Backquote" => "`".to_string(),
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
    let (talk, switch, rewrite) = {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        (s.talk_hotkey, s.switch_hotkey, s.rewrite_hotkey)
    };
    let talk_sc = parse(&talk).or_else(|| parse(DEFAULT_TALK)).unwrap();
    let switch_sc = parse(&switch).or_else(|| parse(DEFAULT_SWITCH)).unwrap();
    let rewrite_sc = parse(&rewrite).or_else(|| parse(DEFAULT_REWRITE)).unwrap();
    let gs = app.global_shortcut();
    for (sc, name) in [(talk_sc, &talk), (switch_sc, &switch), (rewrite_sc, &rewrite)] {
        if let Err(e) = gs.register(sc) {
            plog!("Could not register hotkey {name}: {e}");
        }
    }
    *app.state::<AppState>().hotkeys.lock().unwrap() = (talk_sc, switch_sc, rewrite_sc);
}

fn refresh_hint(app: &AppHandle) {
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    if let Some(item) = app.state::<AppState>().hint_item.lock().unwrap().as_ref() {
        let _ = item.set_text(format!(
            "Hold {} to dictate · {} to switch language · {} to rewrite",
            pretty(&s.talk_hotkey),
            pretty(&s.switch_hotkey),
            pretty(&s.rewrite_hotkey)
        ));
    }
}

// ---------- Pill placement ----------

/// Puts the pill where you dragged it last, or bottom-centre of the main screen.
pub fn place_pill(app: &AppHandle) {
    let Some(win) = app.get_webview_window("pill") else { return };
    // Click-through and never steals focus from the app you're typing in.
    let _ = win.set_ignore_cursor_events(true);
    let _ = win.set_focusable(false);
    let saved = app.state::<AppState>().settings.lock().unwrap().pill_xy;
    let size = win.outer_size().unwrap_or_default();

    // Use the saved spot only if it's still on a connected screen.
    if let Some((x, y)) = saved {
        let on_screen = win
            .available_monitors()
            .unwrap_or_default()
            .iter()
            .any(|m| {
                let (p, s) = (m.position(), m.size());
                let cx = x + size.width as i32 / 2;
                let cy = y + size.height as i32 / 2;
                cx >= p.x && cx < p.x + s.width as i32 && cy >= p.y && cy < p.y + s.height as i32
            });
        if on_screen {
            let _ = win.set_position(PhysicalPosition::new(x, y));
            return;
        }
    }
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let area = monitor.work_area();
        let margin = (8.0 * monitor.scale_factor()) as i32;
        let x = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
        let y = area.position.y + area.size.height as i32 - size.height as i32 - margin;
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
}

/// Makes the pill draggable (or puts it back to click-through and saves where it is).
#[tauri::command]
pub fn move_pill(app: AppHandle, moving: bool) {
    let Some(win) = app.get_webview_window("pill") else { return };
    *app.state::<AppState>().moving_pill.lock().unwrap() = moving;
    if moving {
        let _ = win.set_ignore_cursor_events(false);
        let _ = win.set_focusable(true);
        let _ = app.emit_to("pill", "pill-move", true);
        plog!("Pill: move mode on");
    } else {
        if let Ok(pos) = win.outer_position() {
            save_pill_xy(&app, pos.x, pos.y);
        }
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.set_focusable(false);
        let _ = app.emit_to("pill", "pill-move", false);
        plog!("Pill: move mode off");
    }
}

pub fn save_pill_xy(app: &AppHandle, x: i32, y: i32) {
    let state = app.state::<AppState>();
    let mut s = state.settings.lock().unwrap();
    s.pill_xy = Some((x, y));
    save_settings(app, &s);
}

#[tauri::command]
pub fn reset_pill(app: AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut s = state.settings.lock().unwrap();
        s.pill_xy = None;
        save_settings(&app, &s);
    }
    place_pill(&app);
    if *app.state::<AppState>().moving_pill.lock().unwrap() {
        // Stay draggable if we're in move mode.
        if let Some(win) = app.get_webview_window("pill") {
            let _ = win.set_ignore_cursor_events(false);
        }
    } else {
        emit(&app, UiEvent::Info { message: "Back to bottom centre".into() });
    }
}

// ---------- Commands for the widget ----------

#[derive(Serialize)]
pub struct SettingsView {
    version: &'static str,
    words: Vec<WordEntry>,
    talk_pretty: String,
    switch_pretty: String,
    language: &'static str,
    cleanup: bool,
    pill_moved: bool,
    status: String,
    /// False until the first-run walkthrough is done.
    onboarded: bool,
    /// The speech model is loaded and dictation works.
    ready: bool,
    snippets: Vec<crate::snippets::Snippet>,
    rewrite_pretty: String,
    light: bool,
    /// Speech runs on the processor (no usable GPU): suggest light mode.
    on_cpu: bool,
    stats: StatsView,
    /// "off", "starting" or "ready".
    rewrite: &'static str,
}

#[derive(Serialize, Clone)]
pub struct StatsView {
    words: u64,
    dictations: u64,
    saved_minutes: u64,
}

pub fn stats_view(s: &crate::Stats) -> StatsView {
    StatsView { words: s.words, dictations: s.dictations, saved_minutes: (s.saved_secs() / 60.0).round() as u64 }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsView {
    let s = state.settings.lock().unwrap().clone();
    let status = state
        .status_item
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|i| i.text().ok())
        .unwrap_or_default();
    SettingsView {
        version: env!("CARGO_PKG_VERSION"),
        words: s.words,
        talk_pretty: pretty(&s.talk_hotkey),
        switch_pretty: pretty(&s.switch_hotkey),
        language: match s.output {
            OutputLanguage::English => "english",
            OutputLanguage::Hinglish => "hinglish",
        },
        cleanup: s.cleanup,
        pill_moved: s.pill_xy.is_some(),
        status,
        onboarded: s.onboarded,
        ready: *state.phase.lock().unwrap() == crate::Phase::Ready,
        snippets: s.snippets,
        rewrite_pretty: pretty(&s.rewrite_hotkey),
        light: s.light,
        on_cpu: state.engine.lock().unwrap().as_ref().is_some_and(|e| e.gpu_label().is_none()),
        stats: stats_view(&s.stats),
        rewrite: if state.rewriter.lock().unwrap().is_some() {
            "ready"
        } else if *state.rewriter_starting.lock().unwrap() {
            "starting"
        } else {
            "off"
        },
    }
}

/// Light mode on or off. Reloads the English speech model if it's the one in use.
#[tauri::command]
pub fn set_light(app: AppHandle, on: bool) {
    let state = app.state::<AppState>();
    {
        let mut s = state.settings.lock().unwrap();
        if s.light == on {
            return;
        }
        s.light = on;
        save_settings(&app, &s);
    }
    plog!("Light mode {}", if on { "on" } else { "off" });
    let english = *state.loaded_lang.lock().unwrap() == Some(OutputLanguage::English);
    if !english {
        return;
    }
    emit(&app, UiEvent::Info { message: if on { "Switching to light mode".into() } else { "Switching to the full model".into() } });
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        // Wait for any dictation in progress to finish.
        for _ in 0..240 {
            {
                let mut phase = state.phase.lock().unwrap();
                if *phase == crate::Phase::Ready {
                    *phase = crate::Phase::Starting;
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let lang = state.settings.lock().unwrap().output;
        if crate::load_speech(&app, lang).is_err() {
            plog!("Light mode: model reload failed");
        }
    });
}

#[tauri::command]
pub fn set_language(app: AppHandle, language: String) {
    let lang = if language == "hinglish" { OutputLanguage::Hinglish } else { OutputLanguage::English };
    set_output(&app, lang);
}

#[tauri::command]
pub fn set_cleanup(app: AppHandle, on: bool) {
    let state = app.state::<AppState>();
    {
        let mut s = state.settings.lock().unwrap();
        s.cleanup = on;
        save_settings(&app, &s);
    }
    if let Some(i) = state.cleanup_item.lock().unwrap().as_ref() {
        let _ = i.set_checked(on);
    };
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

/// Turns the global hotkeys off while the widget records a new combination
/// (otherwise pressing it would start a dictation).
#[tauri::command]
pub fn pause_hotkeys(app: AppHandle, paused: bool) {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if !paused {
        register_from_settings(&app);
    }
}

/// `which` is "talk", "switch" or "rewrite"; `accel` like "Ctrl+Shift+KeyD" (browser key codes).
#[tauri::command]
pub fn set_hotkey(app: AppHandle, which: String, accel: String) -> Result<String, String> {
    let sc = parse(&accel).ok_or("Parrot can't use that key combination.")?;
    let parts: Vec<&str> = accel.split('+').collect();
    let key = parts.last().copied().unwrap_or("");
    let has_modifier = parts.len() > 1;
    let is_fkey = key.len() >= 2 && key.starts_with('F') && key[1..].chars().all(|c| c.is_ascii_digit());
    if !has_modifier && !is_fkey {
        return Err("Add Ctrl, Alt, Shift or Win. A single key would type into your apps.".into());
    }
    let state = app.state::<AppState>();
    {
        let s = state.settings.lock().unwrap();
        let others: Vec<&String> = [("talk", &s.talk_hotkey), ("switch", &s.switch_hotkey), ("rewrite", &s.rewrite_hotkey)]
            .into_iter()
            .filter(|(w, _)| *w != which)
            .map(|(_, h)| h)
            .collect();
        if others.iter().any(|o| parse(o) == Some(sc)) {
            return Err("That's already one of your other Parrot shortcuts.".into());
        }
    }
    // Try the new one; if another app owns it, keep the old one.
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if gs.register(sc).is_err() {
        register_from_settings(&app);
        return Err(format!("{} is used by another app. Try a different one.", pretty(&accel)));
    }
    let _ = gs.unregister(sc);
    {
        let mut s = state.settings.lock().unwrap();
        match which.as_str() {
            "talk" => s.talk_hotkey = accel.clone(),
            "rewrite" => s.rewrite_hotkey = accel.clone(),
            _ => s.switch_hotkey = accel.clone(),
        }
        save_settings(&app, &s);
    }
    register_from_settings(&app);
    refresh_hint(&app);
    plog!("Hotkey ({which}) set to {accel}");
    Ok(pretty(&accel))
}

#[tauri::command]
pub fn quit_parrot(app: AppHandle) {
    app.exit(0);
}

pub fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("settings-opened", ());
    }
    crate::updates::check_if_stale(app);
}

/// The first-run walkthrough was finished or skipped.
#[tauri::command]
pub fn finish_onboarding(app: AppHandle, state: State<'_, AppState>) {
    let mut s = state.settings.lock().unwrap();
    s.onboarded = true;
    crate::save_settings(&app, &s);
}

/// Adds a snippet, or replaces the one whose phrase was `replace`.
#[tauri::command]
pub fn save_snippet(
    app: AppHandle,
    state: State<'_, AppState>,
    trigger: String,
    text: String,
    replace: Option<String>,
) -> Result<Vec<crate::snippets::Snippet>, String> {
    use crate::snippets;
    let trigger = trigger.split_whitespace().collect::<Vec<_>>().join(" ");
    if snippets::word_count(&trigger) < 2 {
        return Err("Use a phrase of at least two words, so it doesn't fire by accident.".into());
    }
    if text.trim().is_empty() {
        return Err("Add the text Parrot should paste.".into());
    }
    let said = snippets::blanks(&trigger);
    let mut rest = text.as_str();
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        let Some(j) = after.find('}') else { break };
        let name = after[..j].trim().to_lowercase();
        if !name.is_empty() && !said.contains(&name) {
            return Err(format!("The text uses {{{name}}}, but the phrase has no {{{name}}} to fill it."));
        }
        rest = &after[j + 1..];
    }
    let mut s = state.settings.lock().unwrap();
    let key = |t: &str| t.to_lowercase();
    let old = replace.as_deref().map(key);
    if s.snippets.iter().any(|x| key(&x.trigger) == key(&trigger) && Some(key(&x.trigger)) != old) {
        return Err("You already have a snippet with that phrase.".into());
    }
    let entry = snippets::Snippet { trigger, text };
    match old.and_then(|o| s.snippets.iter().position(|x| key(&x.trigger) == o)) {
        Some(i) => s.snippets[i] = entry,
        None => s.snippets.insert(0, entry),
    }
    save_settings(&app, &s);
    Ok(s.snippets.clone())
}

#[tauri::command]
pub fn remove_snippet(app: AppHandle, state: State<'_, AppState>, trigger: String) -> Vec<crate::snippets::Snippet> {
    let mut s = state.settings.lock().unwrap();
    s.snippets.retain(|x| !x.trigger.eq_ignore_ascii_case(&trigger));
    save_settings(&app, &s);
    s.snippets.clone()
}
