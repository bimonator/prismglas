//! Pictures through Windows' own decoder: covers of games, and the main colour of a picture (wallpaper).

use std::path::{Path, PathBuf};
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

pub struct Picture {
    pub size: [usize; 2],
    /// RGBA, 4 bytes per pixel.
    pub px: Vec<u8>,
}

/// Decoded and scaled to `wide` pixels. Call it on a thread of its own.
pub fn load(path: &Path, wide: u32) -> Option<Picture> {
    decode(path, wide).ok()
}

fn decode(path: &Path, wide: u32) -> Result<Picture> {
    // SAFETY: plain COM calls; the pixel buffer has exactly stride * height bytes.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        // A strip of absurd height must not ask for gigabytes.
        let high = (u64::from(h) * u64::from(wide) / u64::from(w.max(1))).clamp(1, u64::from(wide) * 4) as u32;
        let s = f.CreateBitmapScaler()?;
        s.Initialize(&frame, wide, high, WICBitmapInterpolationModeFant)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut px = vec![0u8; (wide * high * 4) as usize];
        c.CopyPixels(std::ptr::null(), wide * 4, &mut px)?;
        Ok(Picture { size: [wide as usize, high as usize], px })
    }
}

/// The colour a light should take from a picture: the strongest hue in it, at full brightness.
/// None = nothing colourful in there (black and white photo).
pub fn main_color(px: &[u8]) -> Option<[u8; 3]> {
    const N: usize = 24;
    let mut bins = [(0f32, [0f32; 3]); N];
    let mut all = 0f32;
    for p in px.chunks_exact(4) {
        let c = [p[0], p[1], p[2]].map(f32::from);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let d = hi - lo;
        all += 1.0;
        if d < 24.0 {
            continue;
        }
        let h = if hi == c[0] { ((c[1] - c[2]) / d).rem_euclid(6.0) } else if hi == c[1] { (c[2] - c[0]) / d + 2.0 } else { (c[0] - c[1]) / d + 4.0 };
        let b = &mut bins[(h / 6.0 * N as f32) as usize % N];
        let weight = d / 255.0;
        b.0 += weight;
        for k in 0..3 {
            b.1[k] += c[k] * weight;
        }
    }
    let (n, sum) = bins.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if n <= all * 0.005 {
        return None;
    }
    let c = sum.map(|x| x / n);
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    // LEDs wash out: pull most of the grey out of it, then to full brightness.
    let grey = lo * 0.75;
    Some(c.map(|x| ((x - grey) / (hi - grey) * 255.0).round() as u8))
}

/// The picture on the desktop: the preview of Wallpaper Engine while it runs, else what Windows shows.
pub fn wallpaper() -> Option<PathBuf> {
    if crate::rivals::names().iter().any(|n| n == "wallpaper64.exe" || n == "wallpaper32.exe") {
        for lib in crate::games::libraries() {
            let Ok(t) = std::fs::read_to_string(lib.join(r"steamapps\common\wallpaper_engine\config.json")) else { continue };
            // The first list is the current one, the later ones are the recently used.
            let file = t.split_once("\"selectedwallpapers\"").and_then(|x| crate::games::value(x.1, "file")).map(PathBuf::from);
            if let Some(dir) = file.as_deref().and_then(Path::parent) {
                let found = ["preview.jpg", "preview.png", "preview.gif"].map(|n| dir.join(n)).into_iter().find(|p| p.is_file());
                if found.is_some() {
                    return found;
                }
            }
        }
    }
    let p = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strongest_hue_wins() {
        let img = |parts: &[([u8; 3], usize)]| parts.iter().flat_map(|(c, n)| [c[0], c[1], c[2], 255].repeat(*n)).collect::<Vec<u8>>();
        // Mostly grey sky, a bit of green, more dark blue: blue, bright.
        let c = main_color(&img(&[([120, 120, 124], 700), ([20, 40, 110], 200), ([60, 90, 60], 100)])).unwrap();
        assert!(c[2] == 255 && c[0] < 60 && c[1] < 110, "{c:?}");
        assert_eq!(main_color(&img(&[([90, 90, 90], 500), ([255, 255, 255], 500)])), None);
        assert_eq!(main_color(&[]), None);
    }
}
