//! The window of the setup: Welcome, folder, progress, done. Plain Windows controls, so keyboard and screen readers work by themselves.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, FillRect, GetStockObject, SetBkMode, SetTextColor, UpdateWindow, CLEARTYPE_QUALITY, DEFAULT_CHARSET, HBRUSH, HDC, HFONT, TRANSPARENT, WHITE_BRUSH,
};
use windows::Win32::System::ApplicationInstallationAndServicing::{ActivateActCtx, CreateActCtxW, ACTCTXW};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::Controls::{PBM_SETMARQUEE, PBS_MARQUEE};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{perform, target, tr, Dirs, Res, DRIVER_FAILED, LIGHT_FAILED, REBOOT, SERVICE_FAILED};

const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x08;
const ACTCTX_FLAG_HMODULE_VALID: u32 = 0x80;
const NEXT: i32 = 1; // IDOK: Enter
const CANCEL: i32 = 2; // IDCANCEL: Esc
const BACK: i32 = 10;
const TITLE: i32 = 11;
const BODY: i32 = 12;
const FOLDER: i32 = 13;
const BROWSE: i32 = 14;
const NOTE: i32 = 15;
const BAR: i32 = 16;
const OPEN: i32 = 17;
const DONE: u32 = WM_APP + 1;

const W: i32 = 560;
const H: i32 = 400;
/// Height of the strip with the buttons.
const STRIP: i32 = 56;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Welcome,
    Folder,
    Working,
    Finish,
    Failed,
}

thread_local! {
    static PAGE: Cell<Page> = const { Cell::new(Page::Welcome) };
    static UPDATE: Cell<bool> = const { Cell::new(false) };
    static DIRS: RefCell<Option<Dirs>> = const { RefCell::new(None) };
    static STRIP_BRUSH: Cell<isize> = const { Cell::new(0) };
}

fn px(v: i32) -> i32 {
    // SAFETY: no arguments.
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

fn item(h: HWND, id: i32) -> HWND {
    // SAFETY: plain query.
    unsafe { GetDlgItem(Some(h), id) }.unwrap_or_default()
}

fn text(h: HWND, id: i32, s: &str) {
    // SAFETY: the string outlives the call.
    let _ = unsafe { SetWindowTextW(item(h, id), &HSTRING::from(s)) };
}

fn show(h: HWND, id: i32, on: bool) {
    // SAFETY: plain call.
    let _ = unsafe { ShowWindow(item(h, id), if on { SW_SHOW } else { SW_HIDE }) };
}

fn enable(h: HWND, id: i32, on: bool) {
    // SAFETY: plain call.
    let _ = unsafe { EnableWindow(item(h, id), on) };
}

/// The look of today for the controls (Common Controls 6), from the manifest `build.rs` puts in as resource 2.
fn modern_controls() {
    // SAFETY: all structures outlive the calls; the context stays active until the process ends.
    unsafe {
        let Ok(me) = GetModuleHandleW(None) else { return };
        let ctx = ACTCTXW { cbSize: size_of::<ACTCTXW>() as u32, dwFlags: ACTCTX_FLAG_HMODULE_VALID | ACTCTX_FLAG_RESOURCE_NAME_VALID, hModule: me, lpResourceName: PCWSTR(2 as *const u16), ..Default::default() };
        if let Ok(c) = CreateActCtxW(&ctx) {
            let mut cookie = 0usize;
            let _ = ActivateActCtx(Some(c), &mut cookie);
            // Loaded by name while the context is active: this is version 6, which registers its own window classes.
            // Not linked: a linked one would be looked for next to the setup first, and that is the download folder.
            let _ = LoadLibraryW(w!("comctl32.dll"));
        }
    }
}

/// Debug builds only: click through all pages without installing anything.
fn preview() -> bool {
    cfg!(debug_assertions) && std::env::var_os("PRISMGLAS_PREVIEW").is_some()
}

/// Shows the window until the user is done. Err = the installation failed (already shown).
pub fn run(d: Dirs, update: bool) -> Res<()> {
    modern_controls();
    let folder = d.bin.display().to_string();
    let update = update && !preview();
    UPDATE.set(update);
    DIRS.set(Some(d));
    // SAFETY: class and window live on this thread, which pumps their messages until the window is gone; GDI objects live until the process ends.
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
        let big = LoadImageW(Some(inst), PCWSTR(1 as *const u16), IMAGE_ICON, px(48), px(48), LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default();
        STRIP_BRUSH.set(CreateSolidBrush(COLORREF(0x00F3_F3F3)).0 as isize);
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, hIcon: big, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: w!("PrismglasSetup"), ..Default::default() };
        RegisterClassW(&class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut r = RECT { left: 0, top: 0, right: px(W), bottom: px(H) };
        let _ = AdjustWindowRectEx(&mut r, style, false, WS_EX_DLGMODALFRAME);
        let (cw, ch) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - cw) / 2, (GetSystemMetrics(SM_CYSCREEN) - ch) / 2);
        let h = CreateWindowExW(WS_EX_CONTROLPARENT, class.lpszClassName, w!("Prismglas Setup"), style, x, y, cw, ch, None, None, Some(inst), None).map_err(|e| e.to_string())?;

        let font = |size: i32, weight: i32| -> HFONT { CreateFontW(-px(size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, Default::default(), Default::default(), CLEARTYPE_QUALITY, 0, w!("Segoe UI")) };
        let (normal, head) = (font(14, 400), font(22, 600));
        let add = |class: PCWSTR, s: &str, st: u32, id: i32, (x, y, cx, cy): (i32, i32, i32, i32)| {
            let ex = if id == FOLDER { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) };
            if let Ok(c) = CreateWindowExW(ex, class, &HSTRING::from(s), WS_CHILD | WINDOW_STYLE(st), px(x), px(y), px(cx), px(cy), Some(h), Some(HMENU(id as usize as *mut _)), Some(inst), None) {
                SendMessageW(c, WM_SETFONT, Some(WPARAM(if id == TITLE { head } else { normal }.0 as usize)), Some(LPARAM(1)));
            }
        };
        let (vis, tab) = (WS_VISIBLE.0, WS_VISIBLE.0 | WS_TABSTOP.0);
        if let Ok(c) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(3 /* SS_ICON */), px(24), px(24), px(48), px(48), Some(h), None, Some(inst), None) {
            SendMessageW(c, STM_SETICON, Some(WPARAM(big.0 as usize)), None);
        }
        add(w!("STATIC"), "", vis | 0x80 /* SS_NOPREFIX */, TITLE, (88, 32, 448, 32));
        add(w!("STATIC"), "", vis | 0x80, BODY, (24, 96, 512, 168));
        add(w!("EDIT"), &folder, WS_TABSTOP.0 | ES_AUTOHSCROLL as u32, FOLDER, (24, 152, 392, 28));
        add(w!("BUTTON"), tr("&Durchsuchen", "B&rowse"), WS_TABSTOP.0, BROWSE, (424, 151, 112, 30));
        add(w!("STATIC"), "", 0x80, NOTE, (24, 196, 512, 120));
        add(w!("msctls_progress32"), "", PBS_MARQUEE, BAR, (24, 176, 512, 8));
        add(w!("BUTTON"), tr("Prismglas &starten", "&Start Prismglas"), WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32, OPEN, (24, 296, 512, 24));
        add(w!("BUTTON"), tr("&Zurück", "&Back"), WS_TABSTOP.0, BACK, (184, 357, 112, 30));
        add(w!("BUTTON"), "", tab | BS_DEFPUSHBUTTON as u32, NEXT, (304, 357, 112, 30));
        add(w!("BUTTON"), tr("Abbrechen", "Cancel"), tab, CANCEL, (424, 357, 112, 30));
        SendMessageW(item(h, OPEN), BM_SETCHECK, Some(WPARAM(1)), None);
        page(h, Page::Welcome);
        let _ = ShowWindow(h, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(h);
        let _ = UpdateWindow(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if !IsDialogMessageW(h, &m).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    if PAGE.get() == Page::Failed { Err(String::new()) } else { Ok(()) }
}

fn page(h: HWND, p: Page) {
    PAGE.set(p);
    let update = UPDATE.get();
    let (title, body) = match p {
        Page::Welcome if update => (
            tr("Prismglas aktualisieren", "Update Prismglas").to_string(),
            tr(
                "Deine Einstellungen bleiben.\n\nWindows fragt gleich einmal nach Administratorrechten. Unter Windows 11 verschwindet die Taskleiste kurz, und offene Ordnerfenster werden geschlossen.",
                "Your settings stay.\n\nWindows will ask for administrator rights once. On Windows 11 the taskbar disappears for a moment and open folder windows are closed.",
            ),
        ),
        Page::Welcome => (
            format!("{} {}", tr("Willkommen bei Prismglas", "Welcome to Prismglas"), env!("CARGO_PKG_VERSION")),
            tr(
                "Es wird alles eingerichtet, was Prismglas braucht:\n\n•  Prismglas mit Akkuanzeige\n•  OpenRGB für die Beleuchtung\n•  PawnIO, ein signierter Treiber für die Lüfter\n\nDie Lüfter laufen wie bisher, bis du in der App etwas einstellst. Prismglas startet mit Windows und lässt sich unter Einstellungen > Apps wieder entfernen.",
                "Everything Prismglas needs is set up:\n\n•  Prismglas with the battery display\n•  OpenRGB for the lighting\n•  PawnIO, a signed driver for the fans\n\nThe fans keep running as before until you change something in the app. Prismglas starts with Windows and can be removed in Settings > Apps.",
            ),
        ),
        Page::Folder => (
            tr("Wohin installieren?", "Where to install?").into(),
            tr("Der vorgeschlagene Ordner passt für die meisten.", "The suggested folder is right for most people."),
        ),
        Page::Working => (
            if update { tr("Wird aktualisiert", "Updating") } else { tr("Wird installiert", "Installing") }.into(),
            tr("Das dauert meist unter einer Minute. Bestätige die Windows-Abfrage, wenn sie erscheint.", "This usually takes less than a minute. Confirm the Windows prompt when it appears."),
        ),
        Page::Finish => (if update { tr("Prismglas ist aktuell", "Prismglas is up to date") } else { tr("Prismglas ist installiert", "Prismglas is installed") }.into(), ""),
        Page::Failed => (tr("Das hat nicht geklappt", "That did not work").into(), ""),
    };
    text(h, TITLE, &title);
    // Two lines where something stands below the text, so that they do not paint over each other.
    let lines = if matches!(p, Page::Folder | Page::Working) { 48 } else { 192 };
    // SAFETY: plain call.
    let _ = unsafe { MoveWindow(item(h, BODY), px(24), px(96), px(512), px(lines), true) };
    text(h, BODY, body);
    if p == Page::Folder {
        text(h, NOTE, tr("Benötigt etwa 100 MB. Wähle eine eingebaute Festplatte. Die Akkuanzeige liegt immer in deinem Benutzerordner.", "Needs about 100 MB. Choose an internal drive. The battery display is always kept in your user folder."));
    }
    let last = matches!(p, Page::Finish | Page::Failed);
    for id in [FOLDER, BROWSE, NOTE] {
        show(h, id, p == Page::Folder);
    }
    show(h, BAR, p == Page::Working);
    show(h, BACK, p == Page::Folder);
    show(h, OPEN, p == Page::Finish);
    show(h, CANCEL, !last);
    enable(h, CANCEL, p != Page::Working);
    enable(h, NEXT, p != Page::Working);
    text(h, NEXT, match p {
        Page::Welcome if update => tr("&Aktualisieren", "&Update"),
        Page::Welcome => tr("&Weiter", "&Next"),
        Page::Folder => tr("&Installieren", "&Install"),
        Page::Working => tr("Läuft", "Working"),
        Page::Finish => tr("&Fertigstellen", "&Finish"),
        Page::Failed => tr("&Schließen", "&Close"),
    });
    // SAFETY: plain calls on live windows.
    unsafe {
        SendMessageW(item(h, BAR), PBM_SETMARQUEE, Some(WPARAM(usize::from(p == Page::Working))), Some(LPARAM(30)));
        if p != Page::Working {
            let _ = SetFocus(Some(item(h, if p == Page::Folder { FOLDER } else { NEXT })));
        }
    }
}

fn next(h: HWND) {
    match PAGE.get() {
        Page::Welcome if !UPDATE.get() => page(h, Page::Folder),
        Page::Folder => {
            let mut b = [0u16; 1024];
            // SAFETY: the buffer is passed with its length.
            let n = unsafe { GetWindowTextW(item(h, FOLDER), &mut b) } as usize;
            match target(Path::new(String::from_utf16_lossy(&b[..n]).trim())) {
                Ok(p) => {
                    DIRS.with_borrow_mut(|d| if let Some(d) = d { d.bin = p });
                    work(h);
                }
                Err(e) => {
                    // SAFETY: both strings outlive the call.
                    unsafe { MessageBoxW(Some(h), &HSTRING::from(e), w!("Prismglas Setup"), MB_OK | MB_ICONWARNING) };
                }
            }
        }
        Page::Welcome => work(h),
        Page::Working => {}
        Page::Finish | Page::Failed => {
            // SAFETY: plain calls; the window belongs to this thread.
            unsafe {
                if PAGE.get() == Page::Finish && SendMessageW(item(h, OPEN), BM_GETCHECK, None, None).0 == 1 {
                    DIRS.with_borrow(|d| if let Some(d) = d { let _ = std::process::Command::new(d.bin.join("prismglas.exe")).spawn(); });
                }
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// The installation itself, on a thread of its own so that the window stays alive.
fn work(h: HWND) {
    let Some(d) = DIRS.with_borrow(Clone::clone) else { return };
    page(h, Page::Working);
    let to = h.0 as usize;
    std::thread::spawn(move || {
        // SAFETY: first COM use of this thread, which ends right after.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let r = if preview() {
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok(REBOOT | LIGHT_FAILED)
        } else {
            perform(&d, "/files")
        };
        let r = Box::into_raw(Box::new(r));
        // SAFETY: the window cannot close while this runs (`Working`); it takes the box back.
        unsafe {
            if PostMessageW(Some(HWND(to as *mut _)), DONE, WPARAM(0), LPARAM(r as isize)).is_err() {
                drop(Box::from_raw(r));
            }
        }
    });
}

fn done(h: HWND, r: Res<u8>) {
    match r {
        Ok(flags) => {
            page(h, Page::Finish);
            text(h, BODY, &notes(flags));
        }
        Err(e) => {
            page(h, Page::Failed);
            text(h, BODY, &e);
        }
    }
}

/// What the user has to know after the installation.
pub fn notes(flags: u8) -> String {
    let mut o = vec![tr("Du findest es im Startmenü und unten rechts neben der Uhr.", "You find it in the Start menu and at the bottom right next to the clock.")];
    if flags & REBOOT != 0 {
        o.push(tr("Starte den PC einmal neu, damit der Lüfter-Treiber läuft.", "Restart the PC once so that the fan driver works."));
    }
    if flags & (DRIVER_FAILED | SERVICE_FAILED) != 0 {
        o.push(tr("Die Lüftersteuerung ließ sich nicht einrichten. Alles andere läuft. Im Reiter Lüfter kannst du es noch einmal versuchen.", "Fan control could not be set up. Everything else works. You can try again on the Fans tab."));
    }
    if flags & LIGHT_FAILED != 0 {
        o.push(tr("Die Beleuchtung ließ sich nicht einrichten. Im Reiter Beleuchtung kannst du es noch einmal versuchen.", "The lighting could not be set up. You can try again on the Lighting tab."));
    }
    o.join("\n\n")
}

fn browse(h: HWND) {
    // SAFETY: COM is initialised on this thread; the returned string is freed once.
    let picked = unsafe {
        (|| -> windows::core::Result<PathBuf> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            d.Show(Some(h))?;
            let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            Ok(s.into())
        })()
    };
    if let Ok(p) = picked {
        text(h, FOLDER, &super::own_folder(&p).display().to_string());
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_COMMAND if (wp.0 >> 16) as u32 == BN_CLICKED => {
            match (wp.0 & 0xFFFF) as i32 {
                NEXT => next(h),
                BACK => page(h, Page::Welcome),
                BROWSE => browse(h),
                // SAFETY: sends WM_CLOSE to this window.
                CANCEL => _ = unsafe { SendMessageW(h, WM_CLOSE, None, None) },
                _ => {}
            }
            LRESULT(0)
        }
        // SAFETY: the box was made by `work`, the only sender inside this program. Another program could post this number too,
        // but only one of the same user, who may do anything to this process anyway.
        DONE if PAGE.get() == Page::Working && lp.0 != 0 => {
            done(h, *unsafe { Box::from_raw(lp.0 as *mut Res<u8>) });
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let dc = HDC(wp.0 as *mut _);
            let mut r = RECT::default();
            // SAFETY: the device context is valid during this message; both brushes live until the process ends.
            unsafe {
                let _ = GetClientRect(h, &mut r);
                FillRect(dc, &r, HBRUSH(GetStockObject(WHITE_BRUSH).0));
                r.top = r.bottom - px(STRIP);
                FillRect(dc, &r, HBRUSH(STRIP_BRUSH.get() as *mut _));
            }
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(wp.0 as *mut _);
            // SAFETY: as above.
            unsafe {
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0x001A_1A1A));
                LRESULT(GetStockObject(WHITE_BRUSH).0 as isize)
            }
        }
        WM_CTLCOLORBTN => LRESULT(if HWND(lp.0 as *mut _) == item(h, BROWSE) {
            // SAFETY: stock object.
            unsafe { GetStockObject(WHITE_BRUSH) }.0 as isize
        } else {
            STRIP_BRUSH.get()
        }),
        WM_CLOSE if PAGE.get() == Page::Working => LRESULT(0),
        WM_CLOSE => {
            // SAFETY: own window, own thread.
            let _ = unsafe { DestroyWindow(h) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the loop in `run`.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: everything else goes to Windows.
        _ => unsafe { DefWindowProcW(h, m, wp, lp) },
    }
}
