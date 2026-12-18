//! Puts text into whatever app has the cursor: copy → Ctrl+V → restore the clipboard.

use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::thread::sleep;
use std::time::Duration;

pub fn paste(text: &str) -> Result<(), String> {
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

    // Give the target app time to read the clipboard before restoring it.
    sleep(Duration::from_millis(250));
    if let Some(prev) = previous {
        let _ = clipboard.set_text(prev);
    }
    Ok(())
}
