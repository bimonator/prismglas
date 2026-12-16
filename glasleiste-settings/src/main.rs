//! Small native settings window for glasleiste. Plain Win32, no UI framework; it only lives while
//! the window is open and writes `config.txt` (debounced) so the DLL reloads it live.
#![windows_subsystem = "windows"]

mod config;

use config::{alpha_to_pct, pct_to_alpha, Mode, Settings};
use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, HBRUSH, HFONT, HGDIOBJ, InvalidateRect,
    COLOR_BTNFACE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TBM_SETPAGESIZE, TBM_SETPOS,
    TBM_SETRANGE, TBM_SETTICFREQ, TRACKBAR_CLASSW,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLIENT_W: i32 = 404;
const CLIENT_H: i32 = 370;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
// Not exported by the windows crate (alias of WM_USER / macro value).
const TBM_GETPOS: u32 = 0x400;
const TBS_AUTOTICKS: u32 = 1;
const DEBOUNCE_TIMER: usize = 1;

const ID_ACRYLIC: i32 = 101;
const ID_CLEAR: i32 = 102;
const ID_DEFAULT: i32 = 103;
const ID_BLUR: i32 = 104;
const ID_START: i32 = 110;
const ID_LINE: i32 = 113;
const ID_BATTERY: i32 = 114;
const ID_PICK: i32 = 111;
const ID_TRACK: i32 = 112;
const MODES: [(i32, Mode, &str); 4] = [
    (ID_ACRYLIC, Mode::Acrylic, "Glas (acrylic)"),
    (ID_CLEAR, Mode::Clear, "Klar / komplett transparent (clear)"),
    (ID_DEFAULT, Mode::Default, "Standard / aus (default)"),
    (ID_BLUR, Mode::Blur, "Weichzeichner (blur) \u{2013} bald"),
];

struct App {
    path: PathBuf,
    s: Settings,
    dpi: u32,
    font: HFONT,
    swatch_brush: HBRUSH,
    pending: bool,
    /// Every child with its rect in 96-dpi units.
    items: Vec<(HWND, [i32; 4])>,
    radios: [HWND; 4],
    track: HWND,
    pct: HWND,
    swatch: HWND,
    start: HWND,
    line: HWND,
    battery: HWND,
    status: HWND,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn sc(v: i32, dpi: u32) -> i32 {
    v * dpi as i32 / 96
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF(rgb[0] as u32 | (rgb[1] as u32) << 8 | (rgb[2] as u32) << 16)
}

unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0
}

/// SAFETY (callers): the pointer is set in WM_NCCREATE, cleared in WM_NCDESTROY, and only used on the
/// UI thread. Never keep the reference across a call that pumps messages (ChooseColorW).
unsafe fn app<'a>(hwnd: HWND) -> Option<&'a mut App> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App).as_mut()
}

unsafe fn child(
    parent: HWND,
    items: &mut Vec<(HWND, [i32; 4])>,
    class: PCWSTR,
    text: &str,
    style: u32,
    id: i32,
    rect: [i32; 4],
) -> HWND {
    let t = wide(text);
    let h = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        PCWSTR(t.as_ptr()),
        WINDOW_STYLE(style | WS_CHILD.0 | WS_VISIBLE.0),
        0,
        0,
        0,
        0,
        Some(parent),
        Some(HMENU(id as usize as *mut _)),
        None,
        None,
    )
    .unwrap_or_default();
    items.push((h, rect));
    h
}

unsafe fn create_controls(hwnd: HWND, a: &mut App) {
    let it = &mut a.items;
    child(hwnd, it, w!("BUTTON"), "Modus", BS_GROUPBOX as u32, 0, [12, 8, 380, 128]);
    for (i, (id, _, label)) in MODES.iter().enumerate() {
        let first = if i == 0 { WS_GROUP.0 | WS_TABSTOP.0 } else { 0 };
        let off = if *id == ID_BLUR { WS_DISABLED.0 } else { 0 };
        a.radios[i] = child(
            hwnd,
            it,
            w!("BUTTON"),
            label,
            BS_AUTORADIOBUTTON as u32 | first | off,
            *id,
            [28, 30 + 24 * i as i32, 350, 22],
        );
    }
    child(hwnd, it, w!("STATIC"), "Glasst\u{e4}rke", 0, 0, [14, 146, 300, 20]);
    a.track = child(
        hwnd,
        it,
        TRACKBAR_CLASSW,
        "",
        TBS_AUTOTICKS | WS_GROUP.0 | WS_TABSTOP.0,
        ID_TRACK,
        [10, 168, 320, 32],
    );
    a.pct = child(hwnd, it, w!("STATIC"), "", 0, 0, [340, 174, 56, 20]);
    child(hwnd, it, w!("STATIC"), "Farbe der T\u{f6}nung", 0, 0, [14, 214, 300, 20]);
    child(
        hwnd,
        it,
        w!("BUTTON"),
        "Farbe w\u{e4}hlen\u{2026}",
        BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
        ID_PICK,
        [14, 238, 140, 28],
    );
    a.swatch = child(hwnd, it, w!("STATIC"), "", WS_BORDER.0, 0, [164, 238, 48, 28]);
    a.start = child(
        hwnd,
        it,
        w!("BUTTON"),
        "Startmen\u{fc} auch als Glas",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        ID_START,
        [14, 278, 376, 22],
    );
    a.line = child(
        hwnd,
        it,
        w!("BUTTON"),
        "Trennlinie oben anzeigen",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        ID_LINE,
        [14, 302, 376, 22],
    );
    a.battery = child(
        hwnd,
        it,
        w!("BUTTON"),
        "Akkuanzeige in der Taskleiste",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        ID_BATTERY,
        [14, 326, 376, 22],
    );
    a.status = child(hwnd, it, w!("STATIC"), "", 0, 0, [14, 350, 376, 18]);

    send(a.track, TBM_SETRANGE, 1, 100 << 16);
    send(a.track, TBM_SETTICFREQ, 10, 0);
    send(a.track, TBM_SETPAGESIZE, 0, 10);
    sync_ui(a);
}

/// Settings -> controls.
unsafe fn sync_ui(a: &mut App) {
    for (i, (_, m, _)) in MODES.iter().enumerate() {
        send(a.radios[i], BM_SETCHECK, (*m == a.s.mode) as usize, 0);
    }
    let p = alpha_to_pct(a.s.alpha);
    send(a.track, TBM_SETPOS, 1, p as isize);
    let _ = SetWindowTextW(a.pct, PCWSTR(wide(&format!("{p} %")).as_ptr()));
    send(a.start, BM_SETCHECK, a.s.start as usize, 0);
    send(a.line, BM_SETCHECK, a.s.line as usize, 0);
    send(a.battery, BM_SETCHECK, a.s.battery as usize, 0);
    set_swatch(a);
}

unsafe fn set_swatch(a: &mut App) {
    let _ = DeleteObject(HGDIOBJ(a.swatch_brush.0));
    a.swatch_brush = CreateSolidBrush(colorref(a.s.rgb));
    let _ = InvalidateRect(Some(a.swatch), None, true);
}

/// Font, child positions and window size for the current DPI.
unsafe fn relayout(hwnd: HWND, a: &mut App) {
    let mut m = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    let ok = SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS.0,
        m.cbSize,
        Some(&mut m as *mut _ as *mut _),
        0,
        a.dpi,
    )
    .is_ok();
    let old = a.font;
    a.font = if ok { CreateFontIndirectW(&m.lfMessageFont) } else { HFONT::default() };
    for (h, r) in &a.items {
        let d = a.dpi;
        let _ = MoveWindow(*h, sc(r[0], d), sc(r[1], d), sc(r[2], d), sc(r[3], d), true);
        send(*h, WM_SETFONT, a.font.0 as usize, 1);
    }
    if !old.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(old.0));
    }
    let mut rc = RECT { left: 0, top: 0, right: sc(CLIENT_W, a.dpi), bottom: sc(CLIENT_H, a.dpi) };
    if AdjustWindowRectExForDpi(&mut rc, STYLE, false, WINDOW_EX_STYLE(0), a.dpi).is_ok() {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe fn changed(hwnd: HWND) {
    if let Some(a) = app(hwnd) {
        a.pending = true;
        SetTimer(Some(hwnd), DEBOUNCE_TIMER, 150, None);
    }
}

unsafe fn flush(hwnd: HWND) {
    let _ = KillTimer(Some(hwnd), DEBOUNCE_TIMER);
    let Some(a) = app(hwnd) else { return };
    if !a.pending {
        return;
    }
    a.pending = false;
    let msg = match config::save(&a.path, &a.s) {
        Ok(()) => String::new(),
        Err(e) => format!("Speichern fehlgeschlagen: {e}"),
    };
    let _ = SetWindowTextW(a.status, PCWSTR(wide(&msg).as_ptr()));
}

unsafe fn pick_color(hwnd: HWND) {
    let Some(rgb) = app(hwnd).map(|a| a.s.rgb) else { return };
    let mut custom = [COLORREF(0x00FF_FFFF); 16];
    let mut cc = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: colorref(rgb),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    // The dialog pumps messages (timer, paint), so no `&mut App` is held across this call.
    if !ChooseColorW(&mut cc).as_bool() {
        return;
    }
    let c = cc.rgbResult.0;
    if let Some(a) = app(hwnd) {
        a.s.rgb = [c as u8, (c >> 8) as u8, (c >> 16) as u8];
        set_swatch(a);
        changed(hwnd);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = lp.0 as *const CREATESTRUCTW;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        WM_CREATE => {
            if let Some(a) = app(hwnd) {
                a.dpi = GetDpiForWindow(hwnd);
                create_controls(hwnd, a);
                relayout(hwnd, a);
            }
        }
        WM_DPICHANGED => {
            if let Some(a) = app(hwnd) {
                a.dpi = (wp.0 >> 16 & 0xffff) as u32;
                relayout(hwnd, a);
            }
        }
        WM_COMMAND => {
            let id = (wp.0 & 0xffff) as i32;
            let clicked = (wp.0 >> 16) & 0xffff == 0; // BN_CLICKED
            match id {
                2 => {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                ID_PICK if clicked => pick_color(hwnd),
                ID_START if clicked => {
                    if let Some(a) = app(hwnd) {
                        a.s.start = send(a.start, BM_GETCHECK, 0, 0) == 1;
                        changed(hwnd);
                    }
                }
                ID_LINE if clicked => {
                    if let Some(a) = app(hwnd) {
                        a.s.line = send(a.line, BM_GETCHECK, 0, 0) == 1;
                        changed(hwnd);
                    }
                }
                ID_BATTERY if clicked => {
                    if let Some(a) = app(hwnd) {
                        a.s.battery = send(a.battery, BM_GETCHECK, 0, 0) == 1;
                        changed(hwnd);
                    }
                }
                _ if clicked => {
                    if let (Some(a), Some((_, m, _))) = (app(hwnd), MODES.iter().find(|m| m.0 == id)) {
                        a.s.mode = *m;
                        changed(hwnd);
                    }
                }
                _ => {}
            }
        }
        WM_HSCROLL => {
            if let Some(a) = app(hwnd) {
                let p = send(a.track, TBM_GETPOS, 0, 0).clamp(0, 100) as u8;
                a.s.alpha = pct_to_alpha(p);
                let _ = SetWindowTextW(a.pct, PCWSTR(wide(&format!("{p} %")).as_ptr()));
                changed(hwnd);
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(a) = app(hwnd) {
                if lp.0 == a.swatch.0 as isize {
                    return LRESULT(a.swatch_brush.0 as isize);
                }
            }
        }
        WM_TIMER if wp.0 == DEBOUNCE_TIMER => flush(hwnd),
        WM_CLOSE => {
            flush(hwnd);
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => PostQuitMessage(0),
        WM_NCDESTROY => {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !p.is_null() {
                // SAFETY: allocated by Box::into_raw in main, freed exactly once here.
                let a = Box::from_raw(p);
                let _ = DeleteObject(HGDIOBJ(a.font.0));
                let _ = DeleteObject(HGDIOBJ(a.swatch_brush.0));
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn config_path() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        if a == "--config" {
            return args.next().map(PathBuf::from);
        }
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("glasleiste").join("config.txt"))
}

fn main() {
    // SAFETY: plain Win32 calls on the main thread; all pointers passed are valid for the call.
    unsafe {
        let Some(path) = config_path() else {
            MessageBoxW(None, w!("APPDATA ist nicht gesetzt."), w!("Glasleiste"), MB_ICONERROR);
            return;
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });
        let class = w!("GlasleisteSettings");
        // One window only: a second start (tray double click) raises the existing one and exits.
        // The mutex handle lives until the process ends.
        let _single = CreateMutexW(None, false, w!("Local\\GlasleisteSettings"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(w) = FindWindowW(class, PCWSTR::null()) {
                if IsIconic(w).as_bool() {
                    let _ = ShowWindow(w, SW_RESTORE);
                }
                let _ = SetForegroundWindow(w);
            }
            return;
        }
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let a = Box::new(App {
            s: config::load(&path),
            path,
            dpi: GetDpiForSystem(),
            font: HFONT::default(),
            swatch_brush: HBRUSH::default(),
            pending: false,
            items: Vec::new(),
            radios: [HWND::default(); 4],
            track: HWND::default(),
            pct: HWND::default(),
            swatch: HWND::default(),
            start: HWND::default(),
            line: HWND::default(),
            battery: HWND::default(),
            status: HWND::default(),
        });
        let p = Box::into_raw(a);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Glasleiste \u{2013} Einstellungen"),
            STYLE | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            420,
            384,
            None,
            None,
            Some(hinst.into()),
            Some(p as *const _),
        );
        if hwnd.is_err() {
            drop(Box::from_raw(p));
            return;
        }
        let hwnd = hwnd.unwrap_or_default();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
