//! `explorer=on`: file list, navigation pane and status bar of File Explorer windows become glass.
//! These parts are drawn with GDI into a memory picture that is copied to the window. Two imports of the drawing libraries are
//! replaced (import table only, no code is patched): just before the copy, pixels of the plain dark background get transparent,
//! everything else (text, icons, selection) gets opaque. Only the dark theme has these colours; in the light one nothing happens.

use std::cell::{Cell, RefCell};
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::Once;

use windows::core::{w, BOOL, HRESULT, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetObjectW, RedrawWindow, SelectObject, WindowFromDC, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, LOGBRUSH, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, ROP_CODE, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Memory::{VirtualProtect, PAGE_PROTECTION_FLAGS, PAGE_READWRITE};
use windows::Win32::System::ProcessStatus::EnumProcessModules;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};
use windows::Win32::UI::Controls::{GetBufferedPaintBits, GetBufferedPaintTargetDC, GetBufferedPaintTargetRect, MARGINS};
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, EnumWindows, GetAncestor, GetClassNameW, GetWindowThreadProcessId, GA_ROOT};

use crate::log::log;

/// Backgrounds of the dark theme: file list, status bar, gap beside the navigation pane.
const DARK: [u32; 3] = [0x191919, 0x1c1c1c, 0x131313];
const MODULES: [&str; 6] = ["shell32.dll", "explorerframe.dll", "dui70.dll", "duser.dll", "comctl32.dll", "uxtheme.dll"];

static ON: AtomicBool = AtomicBool::new(false);
/// The glass as a premultiplied pixel, 0xAARRGGBB.
static GLASS: AtomicU32 = AtomicU32::new(0);
static FILL_RECT: AtomicUsize = AtomicUsize::new(0);
static BIT_BLT: AtomicUsize = AtomicUsize::new(0);
static END_PAINT: AtomicUsize = AtomicUsize::new(0);

type FillRectFn = unsafe extern "system" fn(HDC, *const RECT, HBRUSH) -> i32;
type BitBltFn = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, ROP_CODE) -> BOOL;
type EndPaintFn = unsafe extern "system" fn(isize, BOOL) -> HRESULT;

thread_local! {
    /// Does this thread own a folder window? Only a yes is remembered.
    static FOLDER: Cell<bool> = const { Cell::new(false) };
    /// Folder window whose whole area already shows the glass behind it.
    static EXTENDED: Cell<usize> = const { Cell::new(0) };
    static CANVAS: RefCell<Option<Canvas>> = const { RefCell::new(None) };
}

/// Our own 32-bit picture, grown on demand and kept per thread.
struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Option<Canvas> {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: plain GDI object creation; both objects are freed in Drop, the bitmap stays selected until then.
        unsafe {
            let bmp = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() || bits.is_null() {
                let _ = DeleteObject(bmp.into());
                return None;
            }
            SelectObject(dc, bmp.into());
            Some(Canvas { dc, bmp, bits: bits.cast(), w, h })
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created in `new`, freed once.
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp.into());
        }
    }
}

/// Plain background becomes `glass`, every other pixel opaque. Glass stays glass: some pictures pass two of our hooks.
fn make_glass(px: &mut [u32], glass: u32) {
    for p in px {
        let rgb = *p & 0xff_ffff;
        *p = if *p == glass || DARK.contains(&rgb) { glass } else { rgb | 0xff00_0000 };
    }
}

fn class_is(h: HWND, want: PCWSTR) -> bool {
    let mut b = [0u16; 32];
    // SAFETY: the slice carries its length; `want` is a static NUL-terminated name.
    unsafe {
        let n = GetClassNameW(h, &mut b) as usize;
        b[..n] == *want.as_wide()
    }
}

unsafe extern "system" fn find_folder(h: HWND, found: LPARAM) -> BOOL {
    let hit = class_is(h, w!("CabinetWClass"));
    if hit {
        // SAFETY: `found` points to the bool of `folder_thread`, which waits for this enumeration.
        unsafe { *(found.0 as *mut bool) = true };
    }
    (!hit).into()
}

fn folder_thread() -> bool {
    FOLDER.get() || {
        let mut found = false;
        // SAFETY: the callback only runs during this call, `found` outlives it.
        unsafe {
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(find_folder), LPARAM(&raw mut found as isize));
        }
        FOLDER.set(found);
        found
    }
}

/// The window behind `dc` if it belongs to a folder window that has to show glass.
fn folder_dc(dc: HDC) -> bool {
    if !ON.load(Relaxed) || !folder_thread() {
        return false;
    }
    // SAFETY: plain queries; a memory DC has no window.
    let root = unsafe {
        let h = WindowFromDC(dc);
        if h.is_invalid() {
            return false;
        }
        GetAncestor(h, GA_ROOT)
    };
    if EXTENDED.get() != root.0 as usize {
        if !class_is(root, w!("CabinetWClass")) {
            return false;
        }
        extend(root, true);
        crate::winui::attach();
        EXTENDED.set(root.0 as usize);
    }
    true
}

/// Whole window (or nothing) transparent to the backdrop of the window manager.
fn extend(root: HWND, on: bool) {
    let m = if on { -1 } else { 0 };
    // SAFETY: plain call with a local struct.
    let _ = unsafe { DwmExtendFrameIntoClientArea(root, &MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m }) };
}

/// Copies `src` to the folder window as glass. False = nothing drawn, the caller does it the normal way.
fn copy_glass(dst: HDC, x: i32, y: i32, w: i32, h: i32, fill: impl FnOnce(&mut Canvas) -> bool) -> bool {
    if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
        return false;
    }
    CANVAS.with(|c| {
        let Ok(mut slot) = c.try_borrow_mut() else { return false };
        if slot.as_ref().is_none_or(|c| c.w < w || c.h < h) {
            let (ow, oh) = slot.as_ref().map_or((0, 0), |c| (c.w, c.h));
            *slot = Canvas::new(w.max(ow), h.max(oh));
        }
        let Some(c) = slot.as_mut() else { return false };
        if !fill(c) {
            return false;
        }
        // SAFETY: GDI is done with the bits after GdiFlush; rows lie inside the w x h picture. The original BitBlt is called directly.
        unsafe {
            let _ = GdiFlush();
            let glass = GLASS.load(Relaxed);
            for row in 0..h as usize {
                make_glass(std::slice::from_raw_parts_mut(c.bits.add(row * c.w as usize), w as usize), glass);
            }
            blit()(dst, x, y, w, h, c.dc, 0, 0, SRCCOPY).as_bool()
        }
    })
}

fn blit() -> BitBltFn {
    // SAFETY: set to the real function before any hook is in place.
    unsafe { std::mem::transmute(BIT_BLT.load(Relaxed)) }
}

unsafe extern "system" fn bit_blt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, op: ROP_CODE) -> BOOL {
    crate::winui::sync();
    // SAFETY: same arguments as the caller gave us.
    unsafe {
        if op == SRCCOPY && !src.is_invalid() && folder_dc(dst) && copy_glass(dst, x, y, w, h, |c| blit()(c.dc, 0, 0, w, h, src, sx, sy, SRCCOPY).as_bool()) {
            return true.into();
        }
        blit()(dst, x, y, w, h, src, sx, sy, op)
    }
}

/// Erasing a background directly on the window.
unsafe extern "system" fn fill_rect(dc: HDC, r: *const RECT, brush: HBRUSH) -> i32 {
    // SAFETY: `r` and `brush` come from the caller of FillRect, who guarantees them.
    unsafe {
        let mut b = LOGBRUSH::default();
        if ON.load(Relaxed)
            && !r.is_null()
            && brush.0 as usize > 64 // smaller = a system colour number, no brush
            && GetObjectW(brush.into(), size_of::<LOGBRUSH>() as i32, Some((&raw mut b).cast())) != 0
            && b.lbStyle.0 == 0
            && DARK.contains(&b.lbColor.0)
            && folder_dc(dc)
        {
            let (r, colour) = (*r, b.lbColor.0);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if copy_glass(dc, r.left, r.top, w, h, |c| {
                for row in 0..h as usize {
                    std::slice::from_raw_parts_mut(c.bits.add(row * c.w as usize), w as usize).fill(colour);
                }
                true
            }) {
                return 1;
            }
        }
        let f: FillRectFn = std::mem::transmute(FILL_RECT.load(Relaxed));
        f(dc, r, brush)
    }
}

/// Buffered painting of the common controls (navigation pane).
unsafe extern "system" fn end_paint(buffer: isize, update: BOOL) -> HRESULT {
    // SAFETY: the buffer is alive until the real function ends it; its bits are `row` x height pixels.
    unsafe {
        if update.as_bool() && folder_dc(GetBufferedPaintTargetDC(buffer)) {
            let (mut bits, mut row) = (std::ptr::null_mut(), 0);
            let r = GetBufferedPaintTargetRect(buffer).unwrap_or_default();
            if GetBufferedPaintBits(buffer, &mut bits, &mut row).is_ok() && !bits.is_null() && row > 0 {
                let _ = GdiFlush();
                make_glass(std::slice::from_raw_parts_mut(bits.cast(), (row * (r.bottom - r.top).max(0)) as usize), GLASS.load(Relaxed));
            }
        }
        let f: EndPaintFn = std::mem::transmute(END_PAINT.load(Relaxed));
        f(buffer, update)
    }
}

/// `Some(r, g, b, alpha)` = on.
pub fn set(look: Option<[u8; 4]>) {
    let was = ON.load(Relaxed);
    let Some([r, g, b, a]) = look else {
        if was {
            ON.store(false, Relaxed);
            crate::winui::set(None);
            refresh(false);
        }
        return;
    };
    let a = a.max(1); // never equal to what GDI leaves behind for black
    let pre = |v: u8| u32::from(v) * u32::from(a) / 255;
    let glass = u32::from(a) << 24 | pre(r) << 16 | pre(g) << 8 | pre(b);
    static ONCE: Once = Once::new();
    ONCE.call_once(|| log(&format!("folder windows: {} imports replaced", install())));
    if GLASS.swap(glass, Relaxed) != glass || !was {
        ON.store(true, Relaxed);
        crate::winui::set(Some(u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)));
        refresh(true);
    }
}

/// Every folder window of this process draws itself again.
fn refresh(on: bool) {
    unsafe extern "system" fn each(h: HWND, on: LPARAM) -> BOOL {
        if class_is(h, w!("CabinetWClass")) {
            let mut pid = 0;
            // SAFETY: plain calls; a window closed meanwhile just fails.
            unsafe {
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == std::process::id() {
                    extend(h, on.0 != 0);
                    let _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
                }
            }
        }
        true.into()
    }
    // SAFETY: the callback has no state beyond its argument.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(on.into())) };
}

fn install() -> usize {
    // SAFETY: system libraries from System32 only, never unloaded. Loading them now means they are there when the first window opens.
    unsafe {
        let load = |n: PCWSTR| LoadLibraryExW(n, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok();
        let _ = (load(w!("shell32.dll")), load(w!("explorerframe.dll")), load(w!("dui70.dll")), load(w!("duser.dll")));
        let (Some(user), Some(gdi), Some(ux)) = (load(w!("user32.dll")), load(w!("gdi32.dll")), load(w!("uxtheme.dll"))) else { return 0 };
        let mut hooks = Vec::new();
        for (m, name, slot, hook) in [
            (user, c"FillRect", &FILL_RECT, fill_rect as *const () as usize),
            (gdi, c"BitBlt", &BIT_BLT, bit_blt as *const () as usize),
            (ux, c"EndBufferedPaint", &END_PAINT, end_paint as *const () as usize),
        ] {
            let Some(f) = GetProcAddress(m, windows::core::PCSTR(name.as_ptr().cast())) else { return 0 };
            slot.store(f as usize, Relaxed);
            hooks.push((name, f as usize, hook));
        }
        let mut mods = vec![HMODULE::default(); 2048];
        let mut bytes = 0;
        if EnumProcessModules(GetCurrentProcess(), mods.as_mut_ptr(), (mods.len() * size_of::<HMODULE>()) as u32, &mut bytes).is_err() {
            return 0;
        }
        mods.truncate(bytes as usize / size_of::<HMODULE>());
        mods.into_iter()
            .filter(|m| {
                let mut b = [0u16; 512];
                let n = GetModuleFileNameW(Some(*m), &mut b) as usize;
                let path = String::from_utf16_lossy(&b[..n]).to_ascii_lowercase();
                MODULES.iter().any(|x| path.rsplit('\\').next() == Some(x))
            })
            .map(|m| patch(m.0 as usize, &hooks))
            .sum()
    }
}

/// Replaces `(name, real, hook)` in the import tables of the module at `base`; returns how many.
///
/// # Safety
/// `base` must be a loaded 64-bit module that stays loaded.
unsafe fn patch(base: usize, hooks: &[(&CStr, usize, usize)]) -> usize {
    // SAFETY: offsets as in the PE format; the loader has already validated the image.
    unsafe {
        let at = |rva: u32| base + rva as usize;
        let nt = at(*(at(0x3c) as *const u32));
        let dir = |i: usize| *((nt + 24 + 112 + i * 8) as *const u32);
        let mut n = 0;
        let mut put = |slot: *mut usize, hook: usize| {
            let mut old = PAGE_PROTECTION_FLAGS(0);
            if VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut old).is_ok() {
                (*slot.cast::<AtomicUsize>()).store(hook, Relaxed);
                let _ = VirtualProtect(slot.cast(), 8, old, &mut old);
                n += 1;
            }
        };
        // Normal imports are resolved: compare addresses. Descriptor = 5 x u32, [3] name, [4] address table.
        if dir(1) != 0 {
            let mut d = at(dir(1)) as *const u32;
            while *d.add(3) != 0 {
                let mut slot = at(*d.add(4)) as *mut usize;
                while *slot != 0 {
                    if let Some(h) = hooks.iter().find(|h| h.1 == *slot) {
                        put(slot, h.2);
                    }
                    slot = slot.add(1);
                }
                d = d.add(5);
            }
        }
        // Delay-loaded ones may not be resolved yet: compare names. Descriptor = 8 x u32, [0] flags, [1] name, [3] addresses, [4] names.
        if dir(13) != 0 {
            let mut d = at(dir(13)) as *const u32;
            while *d.add(1) != 0 {
                if *d & 1 == 1 {
                    let (mut slot, mut name) = (at(*d.add(3)) as *mut usize, at(*d.add(4)) as *const u64);
                    while *name != 0 {
                        if *name >> 63 == 0 {
                            let s = CStr::from_ptr((at(*name as u32) + 2) as *const _);
                            if let Some(h) = hooks.iter().find(|h| h.0 == s) {
                                put(slot, h.2);
                            }
                        }
                        (slot, name) = (slot.add(1), name.add(1));
                    }
                }
                d = d.add(8);
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_background_turns_to_glass() {
        let mut p = [0x00191919, 0xff1c1c1c, 0x00ffffff, 0x001a1919, 0x00333333];
        make_glass(&mut p, 0x8000_0000);
        assert_eq!(p, [0x8000_0000, 0x8000_0000, 0xffff_ffff, 0xff1a_1919, 0xff33_3333]);
    }

    #[test]
    fn replaces_imports_of_a_real_library() {
        set(Some([0, 0, 0, 128]));
        assert!(FILL_RECT.load(Relaxed) != 0 && END_PAINT.load(Relaxed) != 0);
        set(None);
        assert!(!ON.load(Relaxed));
    }
}
