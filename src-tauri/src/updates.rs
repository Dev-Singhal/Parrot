//! Auto-updates from GitHub Releases.
//!
//! Parrot checks for a new version shortly after it starts and then every few hours.
//! When one exists, the widget shows "Update and restart", and the pill mentions it once.
//! Updates are signed with Parrot's update key; the app refuses any file that isn't.

use crate::{emit, plog, AppState, UiEvent};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// The newest update found, waiting for the user to install it.
static PENDING: Mutex<Option<Update>> = Mutex::new(None);
/// The version we've already told the user about in the pill.
static ANNOUNCED: Mutex<Option<String>> = Mutex::new(None);

const FIRST_CHECK: Duration = Duration::from_secs(25);
const EVERY: Duration = Duration::from_secs(2 * 60 * 60);
/// Opening the widget checks again if the last check is older than this.
const ON_OPEN_AFTER: Duration = Duration::from_secs(10 * 60);

/// When we last checked, so opening the widget doesn't check every time.
static LAST_CHECK: Mutex<Option<std::time::Instant>> = Mutex::new(None);

#[derive(Serialize, Clone)]
pub struct UpdateInfo {
    version: String,
    notes: String,
}

fn info(u: &Update) -> UpdateInfo {
    UpdateInfo { version: u.version.clone(), notes: u.body.clone().unwrap_or_default() }
}

/// Stops the AI cleanup server so the installer can replace its files.
fn stop_helpers(app: &AppHandle) {
    if let Some(mut c) = app.state::<AppState>().cleaner.lock().unwrap().take() {
        c.stop();
    }
    if let Some(mut r) = app.state::<AppState>().rewriter.lock().unwrap().take() {
        r.stop();
    }
}

async fn check_now(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    *LAST_CHECK.lock().unwrap() = Some(std::time::Instant::now());
    let handle = app.clone();
    let updater = app
        .updater_builder()
        .on_before_exit(move || stop_helpers(&handle))
        .build()
        .map_err(|e| e.to_string())?;
    match updater.check().await.map_err(|e| e.to_string())? {
        Some(u) => {
            let i = info(&u);
            plog!("Update available: {}", i.version);
            *PENDING.lock().unwrap() = Some(u);
            let _ = app.emit_to("settings", "parrot-update", i.clone());
            let mut said = ANNOUNCED.lock().unwrap();
            if said.as_deref() != Some(i.version.as_str()) {
                *said = Some(i.version.clone());
                emit(app, UiEvent::Info { message: format!("Parrot {} is ready to install", i.version) });
            }
            Ok(Some(i))
        }
        None => {
            *PENDING.lock().unwrap() = None;
            Ok(None)
        }
    }
}

/// Checks in the background: once soon after startup, then every 6 hours.
pub fn start_background_checks(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            if let Err(e) = tauri::async_runtime::block_on(check_now(&app)) {
                plog!("Update check failed: {e}");
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Called when the widget opens: checks in the background unless we checked recently.
pub fn check_if_stale(app: &AppHandle) {
    let stale = LAST_CHECK.lock().unwrap().map_or(true, |t| t.elapsed() > ON_OPEN_AFTER);
    if !stale {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = tauri::async_runtime::block_on(check_now(&app)) {
            plog!("Update check failed: {e}");
        }
    });
}

/// "Check for updates" in the widget.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    let r = check_now(&app).await;
    match &r {
        Ok(None) => plog!("Update check: up to date"),
        Err(e) => plog!("Update check failed: {e}"),
        _ => {}
    }
    r
}

/// An update already found, for the widget to show when it opens.
#[tauri::command]
pub fn pending_update() -> Option<UpdateInfo> {
    PENDING.lock().unwrap().as_ref().map(info)
}

/// Downloads the update, installs it and restarts Parrot.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let Some(update) = PENDING.lock().unwrap().clone() else {
        return Err("No update to install. Try checking again.".into());
    };
    plog!("Installing update {}", update.version);
    let mut got: usize = 0;
    let mut last = -1i64;
    let progress = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                got += chunk;
                if let Some(t) = total.filter(|t| *t > 0) {
                    let pct = (got as u64 * 100 / t) as i64;
                    if pct != last {
                        last = pct;
                        let _ = progress.emit_to("settings", "parrot-update-progress", pct);
                    }
                }
            },
            || {},
        )
        .await
        .map_err(|e| {
            plog!("Update failed: {e}");
            format!("Couldn't install the update: {e}")
        })?;
    // Windows exits on its own once the installer starts. Elsewhere, restart now.
    stop_helpers(&app);
    app.restart();
}
