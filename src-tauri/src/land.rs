//! Pastes your words with the wave landing in the text box.
//!
//! A see-through, click-through window covers the screen you're typing on for about a
//! second. The pill's bars fly across it to your cursor, the text is pasted as they
//! arrive, and they open into the words. It never takes focus from the app you're in, and
//! if anything about it isn't possible, Parrot simply pastes.

use crate::caret::{self, Caret};
use crate::paste;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const WINDOW: &str = "fly";
/// Head start for the wave, so the text shows up just as it arrives.
const LEAD: Duration = Duration::from_millis(150);
/// How long the landing takes after the text is in, with a little to spare.
const LINGER: Duration = Duration::from_millis(1300);

/// The page has loaded and animations are switched on in Windows.
static READY: AtomicBool = AtomicBool::new(false);
/// The window is up for a dictation that hasn't pasted yet.
static WAITING: AtomicBool = AtomicBool::new(false);
/// Counts landings, so an old one never hides the window under a new one.
static TURN: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Serialize, Clone, Copy)]
struct Spot {
    x: i32,
    y: i32,
    h: i32,
}

impl From<Caret> for Spot {
    fn from(c: Caret) -> Self {
        Spot { x: c.x, y: c.y, h: c.h }
    }
}

#[derive(Serialize, Clone)]
struct Go {
    id: u64,
    /// Top-left of the see-through window, then of the pill's window (screen pixels).
    origin: Point,
    pill: Point,
    caret: Spot,
    text: String,
    ms: u128,
}

#[derive(Serialize, Clone)]
struct Landed {
    id: u64,
    caret: Option<Spot>,
}

/// Called by the page once it has loaded, and again if "animation effects" is switched.
#[tauri::command]
pub fn fly_ready(still: bool) {
    crate::plog!("Landing: {}", if still { "off (animations are off in Windows)" } else { "ready" });
    READY.store(!still, SeqCst);
}

/// Makes the (hidden) window. Windows only for now; elsewhere Parrot just pastes.
pub fn create(app: &AppHandle) {
    #[cfg(windows)]
    {
        let made = tauri::WebviewWindowBuilder::new(app, WINDOW, tauri::WebviewUrl::App("fly.html".into()))
            .title("Parrot")
            .inner_size(400.0, 300.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .visible(false)
            .build();
        match made {
            Ok(w) => {
                let _ = w.set_ignore_cursor_events(true);
            }
            Err(e) => crate::plog!("Landing window: {e}"),
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

/// Puts the window up while Parrot is still thinking, so it's awake when the words are ready.
pub fn prepare(app: &AppHandle) {
    if !READY.load(SeqCst) {
        return;
    }
    let app = app.clone();
    let turn = TURN.fetch_add(1, SeqCst) + 1;
    thread::spawn(move || {
        let Some(c) = caret::find(Duration::from_millis(400)) else { return };
        // A very quick dictation may already be landing.
        if TURN.load(SeqCst) == turn {
            WAITING.store(true, SeqCst);
            window::show(&app, c);
        }
    });
}

/// Takes the window down again if nothing was pasted.
pub fn dismiss(app: &AppHandle) {
    if WAITING.swap(false, SeqCst) {
        window::hide(app);
    }
}

/// Pastes `to_paste`, with the wave landing on `text` when it can.
pub fn paste(app: &AppHandle, text: &str, to_paste: &str, ms: u128) -> Result<(), String> {
    let id = TURN.fetch_add(1, SeqCst) + 1;
    let place = if READY.load(SeqCst) {
        caret::find(Duration::from_millis(80)).and_then(|c| window::show(app, c).map(|o| (c, o)))
    } else {
        None
    };
    let pill = app.get_webview_window("pill").and_then(|w| w.inner_position().ok());
    let (Some((from, origin)), Some(pill)) = (place, pill) else {
        dismiss(app);
        return paste::paste(to_paste);
    };
    WAITING.store(false, SeqCst);

    let _ = app.emit(
        "fly-go",
        Go { id, origin, pill: Point { x: pill.x, y: pill.y }, caret: from.into(), text: text.into(), ms },
    );
    thread::sleep(LEAD);
    let after = app.clone();
    let result = paste::paste_then(to_paste, move || {
        thread::spawn(move || {
            let now = caret::follow(from, Duration::from_millis(300));
            let _ = after.emit("fly-landed", Landed { id, caret: now.map(Spot::from) });
            thread::sleep(LINGER);
            if TURN.load(SeqCst) == id {
                window::hide(&after);
            }
        });
    });
    if result.is_err() {
        let _ = app.emit("fly-clear", ());
        window::hide(app);
    }
    result
}

#[cfg(windows)]
mod window {
    use super::{Point, WINDOW};
    use crate::caret::Caret;
    use tauri::{AppHandle, Manager};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    };

    /// Covers the screen the cursor is on and returns the window's top-left corner.
    pub fn show(app: &AppHandle, c: Caret) -> Option<Point> {
        let win = app.get_webview_window(WINDOW)?;
        let hwnd = HWND(win.hwnd().ok()?.0);
        let screens = win.available_monitors().ok()?;
        let m = screens.iter().find(|m| {
            let (p, s) = (m.position(), m.size());
            c.x >= p.x && c.x < p.x + s.width as i32 && c.y >= p.y && c.y < p.y + s.height as i32
        })?;
        let (p, s) = (m.position(), m.size());
        // One pixel short of the full screen: a window that covers all of it makes Windows
        // think you're in a game or a slideshow. Shown without activating, so your app keeps
        // the cursor. Twice, because moving to a screen with another scale resizes it.
        for _ in 0..2 {
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    p.x,
                    p.y,
                    s.width as i32,
                    s.height as i32 - 1,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
                .ok()?;
            }
        }
        Some(Point { x: p.x, y: p.y })
    }

    pub fn hide(app: &AppHandle) {
        if let Some(h) = app.get_webview_window(WINDOW).and_then(|w| w.hwnd().ok()) {
            unsafe {
                let _ = ShowWindow(HWND(h.0), SW_HIDE);
            }
        }
    }
}

#[cfg(not(windows))]
mod window {
    use super::Point;
    use crate::caret::Caret;
    use tauri::AppHandle;

    pub fn show(_: &AppHandle, _: Caret) -> Option<Point> {
        None
    }
    pub fn hide(_: &AppHandle) {}
}
