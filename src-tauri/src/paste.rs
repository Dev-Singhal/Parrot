//! Puts text into whatever app has the cursor: copy → Ctrl+V → restore the clipboard.

use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::thread::sleep;
use std::time::Duration;

/// Cmd on Mac, Ctrl elsewhere.
#[cfg(target_os = "macos")]
const MOD: Key = Key::Meta;
#[cfg(not(target_os = "macos"))]
const MOD: Key = Key::Control;

/// Copies whatever is selected in the active app and returns it (None if nothing is
/// selected). The clipboard is put back the way it was.
pub fn copy_selection() -> Result<Option<String>, String> {
    let mut clipboard = Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    let previous = clipboard.get_text().ok();
    // Empty the clipboard so we can tell whether the copy did anything.
    let _ = clipboard.clear();
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| format!("Keyboard unavailable: {e}"))?;
    enigo.key(MOD, Direction::Press).map_err(|e| e.to_string())?;
    let r = enigo.key(Key::Unicode('c'), Direction::Click);
    enigo.key(MOD, Direction::Release).map_err(|e| e.to_string())?;
    r.map_err(|e| e.to_string())?;
    let mut selected = None;
    for _ in 0..12 {
        sleep(Duration::from_millis(40));
        if let Ok(t) = clipboard.get_text() {
            if !t.trim().is_empty() {
                selected = Some(t);
                break;
            }
        }
    }
    match previous {
        Some(prev) => {
            let _ = clipboard.set_text(prev);
        }
        None => {
            let _ = clipboard.clear();
        }
    }
    Ok(selected)
}

pub fn paste(text: &str) -> Result<(), String> {
    paste_then(text, || {})
}

/// Pastes, and calls `sent` the moment the keys are pressed (before the short wait for the
/// app to read the clipboard).
pub fn paste_then(text: &str, sent: impl FnOnce()) -> Result<(), String> {
    let mut clipboard = Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    let previous = clipboard.get_text().ok();

    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("Could not copy text: {e}"))?;
    sleep(Duration::from_millis(40));

    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| format!("Keyboard unavailable: {e}"))?;
    // Only Ctrl+V. (Earlier versions also sent "release Alt/Shift/Win" first; a stray
    // Alt release makes Chrome and other apps move focus to their menu, so the paste
    // landed in the wrong place.)
    // Paste is Cmd+V on Mac, Ctrl+V elsewhere.
    #[cfg(target_os = "macos")]
    let paste_mod = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let paste_mod = Key::Control;
    enigo.key(paste_mod, Direction::Press).map_err(|e| e.to_string())?;
    let r = enigo.key(Key::Unicode('v'), Direction::Click);
    enigo.key(paste_mod, Direction::Release).map_err(|e| e.to_string())?;
    r.map_err(|e| e.to_string())?;
    sent();

    // Give the target app time to read the clipboard before restoring it.
    sleep(Duration::from_millis(250));
    if let Some(prev) = previous {
        let _ = clipboard.set_text(prev);
    }
    Ok(())
}
