//! What is on the main screen, small: only to take one colour from it. Nothing is stored.

use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, COLORONCOLOR, DIB_RGB_COLORS, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, SM_CXSCREEN, SM_CYSCREEN};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

const W: i32 = 96;
const H: i32 = 54;

/// RGBA of the main screen in 96 x 54. None if Windows refuses (locked, administrator prompt).
pub fn small() -> Option<Vec<u8>> {
    // SAFETY: plain GDI calls; everything created is released, the pixels are copied before the bitmap goes.
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: W, biHeight: -H, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bmp) = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mem, bmp.into());
            SetStretchBltMode(mem, COLORONCOLOR);
            if StretchBlt(mem, 0, 0, W, H, Some(screen), 0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), SRCCOPY).as_bool() && !bits.is_null() {
                let _ = GdiFlush();
                let px = std::slice::from_raw_parts(bits.cast::<u8>(), (W * H * 4) as usize);
                out = Some(px.as_chunks::<4>().0.iter().flat_map(|&[b, g, r, _]| [r, g, b, 255]).collect());
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

/// Program of the window in front, in lower case.
pub fn front_program() -> Option<std::path::PathBuf> {
    let mut pid = 0;
    let mut b = [0u16; 1024];
    let mut n = b.len() as u32;
    // SAFETY: plain queries, `n` is the length of the buffer; the handle is closed.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.ok()?;
    }
    Some(String::from_utf16_lossy(&b[..n as usize]).to_lowercase().into())
}
