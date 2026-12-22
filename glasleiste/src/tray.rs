//! Tray icon of the starter: hidden top-level window on its own thread (a message-only window would not
//! get the `TaskbarCreated` broadcast). Double click / "Einstellungen" starts `prismglas.exe` (fallback `glasleiste-settings.exe`),
//! "Beenden" ends the whole starter (the DLL then restores the original taskbar).
//! The icon is the one of the exe (`assets/prismglas.ico`, see build.rs).

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const ID_SETTINGS: usize = 1;
const ID_EXIT: usize = 2;
const RETRY_TIMER: usize = 1;

/// `--config` of the starter, handed on to the settings app.
static CONFIG: OnceLock<Option<PathBuf>> = OnceLock::new();
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// Window and icon handles (raw), for `nid` and `remove` from any thread.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ICON: AtomicIsize = AtomicIsize::new(0);

/// Own thread, returns at once: must not delay the injection.
pub fn spawn(config: Option<PathBuf>) {
    if let Err(e) = std::thread::Builder::new().name("glasleiste-tray".into()).spawn(move || run_loop(config)) {
        eprintln!("glasleiste: tray thread: {e}");
    }
}

/// Blocks (message loop). Ends only through "Beenden" (process exit).
pub fn run_loop(config: Option<PathBuf>) {
    let _ = CONFIG.set(config);
    // SAFETY: plain Win32 calls on this thread; every pointer passed is valid for the call.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("GlasleisteTray");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        if RegisterClassW(&wc) == 0 {
            eprintln!("glasleiste: tray: RegisterClassW failed");
            return;
        }
        // Icon 1 of this exe in the size of the tray; built without windres there is none, then the plain Windows one.
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let own = LoadImageW(Some(hinst.into()), PCWSTR(1 as _), IMAGE_ICON, w, h, LR_DEFAULTCOLOR).map(|i| i.0);
        ICON.store(own.or_else(|_| LoadIconW(None, IDI_APPLICATION).map(|i| i.0)).unwrap_or_default() as isize, SeqCst);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), SeqCst);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("Glasleiste"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            eprintln!("glasleiste: tray: CreateWindowExW failed");
            return;
        };
        WINDOW.store(hwnd.0 as isize, SeqCst);
        add_or_retry(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Removes the icon (no ghost left after the starter dies). No-op without a tray.
pub fn remove() {
    let h = WINDOW.load(SeqCst);
    if h != 0 {
        // SAFETY: NIM_DELETE only needs hWnd/uID; a stale handle just makes the call fail.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid(HWND(h as *mut c_void)));
        }
    }
}

fn nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut n = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: HICON(ICON.load(SeqCst) as *mut c_void),
        ..Default::default()
    };
    for (d, s) in n.szTip.iter_mut().zip("Prismglas".encode_utf16()) {
        *d = s;
    }
    n
}

/// Explorer may not have its tray yet (logon) or was restarted: retry by timer until it works,
/// and again on every `TaskbarCreated`.
fn add_or_retry(hwnd: HWND) {
    let n = nid(hwnd);
    // SAFETY: `n` is fully initialised; the timer belongs to our own window.
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &n).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &n).as_bool() {
            let _ = KillTimer(Some(hwnd), RETRY_TIMER);
        } else {
            SetTimer(Some(hwnd), RETRY_TIMER, 3000, None);
        }
    }
}

fn lights_off() {
    if crate::lights::wanted() {
        crate::lights::off();
    }
}

fn open_settings() {
    let Ok(exe) = std::env::current_exe() else { return };
    // prismglas.exe if installed next to us, else the old small settings app.
    let mut app = exe.with_file_name("prismglas.exe");
    if !app.is_file() {
        app = exe.with_file_name("glasleiste-settings.exe");
    }
    let mut cmd = std::process::Command::new(&app);
    if let Some(Some(cfg)) = CONFIG.get() {
        cmd.arg("--config").arg(cfg);
    }
    // Both apps allow only one window (named mutex), so repeated clicks are harmless.
    if let Err(e) = cmd.spawn() {
        eprintln!("glasleiste: cannot start {}: {e}", app.display());
    }
}

/// SAFETY (caller): UI thread of `hwnd`.
unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    // English unless the app is set to German.
    let de = std::env::var_os("APPDATA").is_some_and(|d| std::fs::read_to_string(PathBuf::from(d).join("prismglas").join("app.txt")).is_ok_and(|t| t.lines().any(|l| l.trim() == "lang=de")));
    let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, if de { w!("Einstellungen") } else { w!("Settings") });
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, if de { w!("Beenden") } else { w!("Quit") });
    let _ = SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // Without foreground the menu would not close on a click elsewhere.
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None);
    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let created = TASKBAR_CREATED.load(SeqCst);
    if created != 0 && msg == created {
        add_or_retry(hwnd);
        return LRESULT(0);
    }
    match msg {
        // Classic (non-v4) callback: lParam is the mouse message.
        WM_TRAY => match lp.0 as u32 {
            WM_LBUTTONDBLCLK => open_settings(),
            WM_RBUTTONUP => show_menu(hwnd),
            _ => {}
        },
        WM_COMMAND => match wp.0 & 0xffff {
            ID_SETTINGS => open_settings(),
            ID_EXIT => {
                remove();
                crate::folders::restore();
                std::process::exit(0);
            }
            _ => {}
        },
        WM_TIMER => add_or_retry(hwnd),
        // The session really ends (wParam 0 = someone cancelled it), or the PC goes to sleep.
        WM_ENDSESSION if wp.0 != 0 => lights_off(),
        WM_POWERBROADCAST => {
            match wp.0 as u32 {
                PBT_APMSUSPEND => lights_off(),
                PBT_APMRESUMEAUTOMATIC if crate::lights::wanted() => crate::apply_rgb(),
                _ => {}
            }
            return LRESULT(1);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
