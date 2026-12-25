//! Acrylic backdrop for File Explorer windows, set from outside through the documented DWM window attribute. It shows at the tab strip
//! and address bar; the rest of the window is made transparent by the DLL (`glasleiste-tap/src/folder.rs`, `winui.rs`).
//! Also keeps the glass of these windows and of the Settings window while another window has the focus (`keep_glass`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, IsIconic, KillTimer,
    SendNotifyMessageW, SetTimer, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, MSG, OBJID_WINDOW, WA_ACTIVE, WINEVENT_OUTOFCONTEXT,
    WM_ACTIVATE, WM_NCACTIVATE, WM_TIMER,
};

const CLASS: PCWSTR = w!("CabinetWClass");
const ACRYLIC: i32 = 3; // DWMSBT_TRANSIENTWINDOW
const ORIGINAL: i32 = 4; // DWMSBT_TABBEDWINDOW, what Explorer sets itself

static CONFIG: OnceLock<PathBuf> = OnceLock::new();

fn enabled() -> bool {
    prismglas_sys::windows_11() && CONFIG.get().is_some_and(|c| crate::enabled(c, "explorer"))
}

pub fn spawn(config: &Path) {
    let _ = CONFIG.set(config.to_path_buf());
    if let Err(e) = std::thread::Builder::new().name("glasleiste-folders".into()).spawn(run_loop) {
        eprintln!("glasleiste: cannot start the Explorer window thread: {e}");
    }
}

fn run_loop() {
    // SAFETY: hook and timer belong to this thread, which pumps messages until the process ends.
    unsafe {
        let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT);
        if hook.is_invalid() {
            eprintln!("glasleiste: no window events, new Explorer windows turn to glass with up to 2 s delay");
        }
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_focus), 0, 0, WINEVENT_OUTOFCONTEXT);
        // Picks up the switch in the config (and windows opened before we started).
        let poll = SetTimer(None, 0, 2000, None);
        let mut was_on = false;
        let mut no_battery = None;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.wParam.0 != poll {
                // One-shot from `on_focus`.
                let _ = KillTimer(None, msg.wParam.0);
                keep_glass();
            } else if msg.message == WM_TIMER {
                let on = enabled();
                if on {
                    set_all(ACRYLIC);
                } else if was_on {
                    release();
                }
                was_on = on;
                // `battery=off`: the battery program hides its own readout while somebody holds this name (the DLL does while it draws one).
                let off = CONFIG.get().is_some_and(|c| crate::has(c, "battery", "off"));
                if off && no_battery.is_none() {
                    no_battery = CreateMutexW(None, false, w!("Local\\glasleiste-battery-embedded")).ok();
                } else if !off {
                    if let Some(m) = no_battery.take() {
                        let _ = CloseHandle(m);
                    }
                }
            }
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    let mut name = [0u16; 32];
    // SAFETY: the buffer length is passed by the slice; a stale window handle just fails.
    let n = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
    // SAFETY: CLASS is a static NUL-terminated string.
    if name[..n] == *unsafe { CLASS.as_wide() } && enabled() {
        set(hwnd, ACRYLIC);
    }
}

unsafe extern "system" fn on_focus(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    keep_glass();
    // Again right after: the window that lost the focus mostly handles its own deactivation after our message (a busy one later).
    for ms in [15, 150] {
        // SAFETY: thread timer of the message loop in `run_loop`, which kills it when it fires.
        unsafe { SetTimer(None, 0, ms, None) };
    }
}

/// Windows swaps glass for a plain colour as soon as a window loses the focus. Telling the window that it is still
/// active keeps it: the frame of folder windows, and for Settings the inner window that XAML watches.
/// Only the drawing follows these messages; the real focus and the keyboard stay where they are.
fn keep_glass() {
    if !prismglas_sys::windows_11() {
        return;
    }
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() };
    if enabled() {
        each(None, CLASS, |h| if h != front { frame(h, true) });
    }
    if CONFIG.get().is_some_and(|c| crate::enabled(c, "settings")) {
        each(None, w!("ApplicationFrameWindow"), |f| {
            // SAFETY: plain query. A minimized Settings window is suspended and draws nothing.
            if f == front || unsafe { IsIconic(f) }.as_bool() {
                return;
            }
            each(Some(f), w!("Windows.UI.Core.CoreWindow"), |core| {
                let mut pid = 0;
                // SAFETY: `pid` outlives the call; a closed window leaves it 0. The message carries no pointers.
                unsafe {
                    GetWindowThreadProcessId(core, Some(&mut pid));
                    if crate::exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("SystemSettings.exe")) {
                        let _ = SendNotifyMessageW(core, WM_ACTIVATE, WPARAM(WA_ACTIVE as usize), LPARAM(0));
                    }
                }
            });
        });
    }
}

/// Draw the frame of `hwnd` as active/inactive.
fn frame(hwnd: HWND, active: bool) {
    // SAFETY: the message carries no pointers; SendNotifyMessage does not wait for a hanging window.
    let _ = unsafe { SendNotifyMessageW(hwnd, WM_NCACTIVATE, WPARAM(active as usize), LPARAM(0)) };
}

fn each(parent: Option<HWND>, class: PCWSTR, mut f: impl FnMut(HWND)) {
    let mut h = None;
    // SAFETY: plain window enumeration by class; ends at the first error (no more windows).
    while let Ok(next) = unsafe { FindWindowExW(parent, h, class, PCWSTR::null()) } {
        f(next);
        h = Some(next);
    }
}

fn set_all(value: i32) {
    each(None, CLASS, |h| set(h, value));
}

/// Folder windows look and behave as without us.
fn release() {
    set_all(ORIGINAL);
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() };
    each(None, CLASS, |h| if h != front { frame(h, false) });
}

fn set(hwnd: HWND, value: i32) {
    let mut cur = 0i32;
    // SAFETY: `cur`/`value` are i32 as the attribute requires; a window that just closed only returns an error.
    unsafe {
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &mut cur as *mut i32 as *mut _, 4);
        if cur != value {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &value as *const i32 as *const _, 4);
        }
    }
}

/// Before the starter ends: give open windows their normal look back.
pub fn restore() {
    if enabled() {
        release();
    }
}
