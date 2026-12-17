//! Tray icon of the starter: hidden top-level window on its own thread (a message-only window would not
//! get the `TaskbarCreated` broadcast). Double click / "Einstellungen" starts `prismglas.exe` (fallback `glasleiste-settings.exe`),
//! "Beenden" ends the whole starter (the DLL then restores the original taskbar).
//! The icon is drawn at runtime, no asset.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::OnceLock;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const ID_SETTINGS: usize = 1;
const ID_EXIT: usize = 2;
const RETRY_TIMER: usize = 1;
const ICON_SIZE: usize = 32;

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
        let Some(icon) = make_icon() else {
            eprintln!("glasleiste: tray: icon creation failed");
            return;
        };
        ICON.store(icon.0 as isize, SeqCst);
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
    for (d, s) in n.szTip.iter_mut().zip("Glasleiste".encode_utf16()) {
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
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// Premultiplied BGRA (0xAARRGGBB) of a rounded, bluish glass square: vertical gradient, gloss on the
/// upper half, light rim, anti-aliased edge.
fn icon_pixels(n: usize) -> Vec<u32> {
    let nf = n as f32;
    let c = nf / 2.0;
    let half = c - nf * 0.0625; // margin
    let radius = nf * 0.28;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            // signed distance to the rounded rectangle (negative inside)
            let (qx, qy) = (px.abs() - (half - radius), py.abs() - (half - radius));
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - d).clamp(0.0, 1.0);
            let t = y as f32 / nf;
            let gloss = ((0.45 - t) / 0.45).max(0.0) * 0.30;
            let rim = ((d + nf * 0.07) / (nf * 0.07)).clamp(0.0, 1.0) * 0.75;
            let ch = |top: f32, bottom: f32, edge: f32| {
                let v = mix(mix(top, bottom, t), 255.0, gloss);
                mix(v, edge, rim)
            };
            let (r, g, b) = (ch(120.0, 40.0, 215.0), ch(190.0, 105.0, 235.0), ch(255.0, 220.0, 255.0));
            let a = cover * mix(225.0, 255.0, rim);
            let p = |v: f32| (v * a / 255.0 + 0.5) as u32;
            out.push((a.round() as u32) << 24 | p(r) << 16 | p(g) << 8 | p(b));
        }
    }
    out
}

fn make_icon() -> Option<HICON> {
    let px = icon_pixels(ICON_SIZE);
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ICON_SIZE as i32,
            biHeight: -(ICON_SIZE as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = null_mut();
    // SAFETY: the DIB section owns `ICON_SIZE`^2 u32 at `bits`; we write exactly that many. Both
    // bitmaps are deleted after CreateIconIndirect copied them.
    unsafe {
        let color = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(color.0));
            return None;
        }
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u32>(), px.len());
        let mask = CreateBitmap(ICON_SIZE as i32, ICON_SIZE as i32, 1, 1, None); // all 0 = opaque, alpha rules
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_shape() {
        let n = ICON_SIZE;
        let px = icon_pixels(n);
        assert_eq!(px.len(), n * n);
        assert_eq!(px[0] >> 24, 0, "corner transparent");
        assert!(px[n / 2 * n + n / 2] >> 24 >= 225, "center opaque");
        // premultiplied: no channel above alpha
        assert!(px.iter().all(|&p| (p >> 16 & 0xff) <= p >> 24 && (p >> 8 & 0xff) <= p >> 24 && (p & 0xff) <= p >> 24));
    }
}
