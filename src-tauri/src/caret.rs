//! Finds the text cursor in whatever app you're typing in, so the wave can fly there.
//!
//! Only a position on screen is read, never any text. Everything here is a nicety: when
//! an app doesn't say where its cursor is, the pill just shows its tick.

use std::sync::mpsc;
use std::time::Duration;

/// The text cursor, in real screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: i32,
    pub y: i32,
    pub h: i32,
}

/// Looks for the cursor, giving up after `wait` so a busy app can never hold up a paste.
pub fn find(wait: Duration) -> Option<Caret> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(imp::find());
    });
    rx.recv_timeout(wait).ok().flatten()
}

/// Waits for the cursor to move away from `from`, as it does when pasted text lands.
pub fn follow(from: Caret, wait: Duration) -> Option<Caret> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let end = std::time::Instant::now() + wait;
        let mut last = None;
        while std::time::Instant::now() < end {
            let now = imp::find().filter(|c| *c != from);
            // Believe it once it's been in the same place twice.
            if now.is_some() && now == last {
                let _ = tx.send(now);
                return;
            }
            last = now;
            std::thread::sleep(Duration::from_millis(if now.is_some() { 6 } else { 8 }));
        }
        let _ = tx.send(last);
    });
    rx.recv_timeout(wait + Duration::from_millis(60)).ok().flatten()
}

/// Cursors are thin and about a line tall. Anything else is some app's placeholder.
#[cfg(any(windows, test))]
fn plausible(x: i32, y: i32, w: i32, h: i32) -> Option<Caret> {
    ((8..=160).contains(&h) && (0..=24).contains(&w) && (x, y) != (0, 0)).then_some(Caret { x, y, h })
}

#[cfg(windows)]
mod imp {
    use super::{plausible, Caret};
    use windows::core::Interface;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Ole::{
        SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        AccessibleObjectFromWindow, CUIAutomation, IAccessible, IUIAutomation, IUIAutomationTextPattern2,
        IUIAutomationTextRange, TextUnit_Character, UIA_TextPattern2Id,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO, OBJID_CARET,
    };

    pub fn find() -> Option<Caret> {
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let found = look();
            if com {
                CoUninitialize();
            }
            found
        }
    }

    unsafe fn look() -> Option<Caret> {
        let front = GetForegroundWindow();
        if front.is_invalid() {
            return None;
        }
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let thread = GetWindowThreadProcessId(front, None);
        let have = GetGUIThreadInfo(thread, &mut info).is_ok();
        if have {
            if let Some(c) = classic(&info) {
                return Some(c);
            }
        }
        let focus = if have && !info.hwndFocus.is_invalid() { info.hwndFocus } else { front };
        if let Some(c) = msaa(focus).or_else(|| if focus != front { msaa(front) } else { None }) {
            return Some(c);
        }
        // Asking browsers and Electron apps this way switches on their screen-reader mode,
        // which slows them down (and VS Code asks about it), so leave those alone.
        if is_browser(front) {
            return None;
        }
        uia()
    }

    /// Older apps: Windows itself knows where the cursor is.
    unsafe fn classic(info: &GUITHREADINFO) -> Option<Caret> {
        if info.hwndCaret.is_invalid() {
            return None;
        }
        let r = info.rcCaret;
        let mut p = POINT { x: r.left, y: r.top };
        ClientToScreen(info.hwndCaret, &mut p).ok().ok()?;
        plausible(p.x, p.y, r.right - r.left, r.bottom - r.top)
    }

    /// Chrome, Edge, WhatsApp, Slack and others keep this cursor up to date for magnifiers.
    unsafe fn msaa(hwnd: HWND) -> Option<Caret> {
        let mut out = std::ptr::null_mut();
        AccessibleObjectFromWindow(hwnd, OBJID_CARET.0 as u32, &IAccessible::IID, &mut out).ok()?;
        if out.is_null() {
            return None;
        }
        let acc = IAccessible::from_raw(out);
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        acc.accLocation(&mut x, &mut y, &mut w, &mut h, &VARIANT::from(0i32)).ok()?;
        plausible(x, y, w, h)
    }

    /// Newer Windows apps (Notepad, Word, Teams' text boxes…).
    unsafe fn uia() -> Option<Caret> {
        let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = auto.GetFocusedElement().ok()?;
        let text: IUIAutomationTextPattern2 = el.GetCurrentPatternAs(UIA_TextPattern2Id).ok()?;
        let mut active = windows::core::BOOL(0);
        let range = text.GetCaretRange(&mut active).ok()?;
        if let Some([x, y, w, h]) = rect(&range) {
            if let Some(c) = plausible(x as i32, y as i32, w as i32, h as i32) {
                return Some(c);
            }
        }
        // An empty range often has no box: measure the letter next to the cursor instead.
        range.ExpandToEnclosingUnit(TextUnit_Character).ok()?;
        let [x, y, _, h] = rect(&range)?;
        plausible(x as i32, y as i32, 1, h as i32)
    }

    unsafe fn rect(range: &IUIAutomationTextRange) -> Option<[f64; 4]> {
        let arr = range.GetBoundingRectangles().ok()?;
        if arr.is_null() {
            return None;
        }
        let n = SafeArrayGetUBound(arr, 1).ok()? - SafeArrayGetLBound(arr, 1).ok()? + 1;
        let mut out = None;
        if n >= 4 {
            let mut data = std::ptr::null_mut();
            if SafeArrayAccessData(arr, &mut data).is_ok() {
                out = Some(*(data as *const [f64; 4]));
                let _ = SafeArrayUnaccessData(arr);
            }
        }
        let _ = SafeArrayDestroy(arr);
        out
    }

    pub unsafe fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    unsafe fn is_browser(hwnd: HWND) -> bool {
        let c = class_of(hwnd);
        c.starts_with("Chrome_WidgetWin") || c.starts_with("Mozilla")
    }

    /// For the test bench: what each way of asking says.
    #[cfg(feature = "lab")]
    pub fn report() -> String {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let front = GetForegroundWindow();
            let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            let ok = GetGUIThreadInfo(GetWindowThreadProcessId(front, None), &mut info).is_ok();
            let t = std::time::Instant::now();
            let m = msaa(if ok && !info.hwndFocus.is_invalid() { info.hwndFocus } else { front });
            let m2 = msaa(front);
            format!("{} focus={} classic={:?} msaa={:?} front={:?} ({:?})", class_of(front), class_of(info.hwndFocus), classic(&info), m, m2, t.elapsed())
        }
    }
}

#[cfg(all(windows, feature = "lab"))]
pub use imp::report;

#[cfg(not(windows))]
mod imp {
    pub fn find() -> Option<super::Caret> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_believes_real_cursors() {
        assert!(plausible(100, 200, 1, 18).is_some());
        assert!(plausible(-900, 200, 2, 30).is_some()); // a screen to the left
        assert!(plausible(0, 0, 1, 18).is_none()); // "don't know"
        assert!(plausible(100, 200, 1, 1).is_none()); // placeholder
        assert!(plausible(100, 200, 600, 40).is_none()); // the whole box
    }
}
