//! Temperature of an NVIDIA graphics card, asked from the driver's own library. No card or no driver: `None`.

use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type Init = unsafe extern "C" fn() -> i32;
type Handle = unsafe extern "C" fn(u32, *mut usize) -> i32;
type Temp = unsafe extern "C" fn(usize, u32, *mut u32) -> i32;

/// The library stays loaded once found: (function, device).
fn nvml() -> Option<(Temp, usize)> {
    static NVML: std::sync::OnceLock<Option<(Temp, usize)>> = std::sync::OnceLock::new();
    // SAFETY: only from System32 (the service runs as SYSTEM); the three functions have the signatures of NVIDIA's `nvml.h`.
    *NVML.get_or_init(|| unsafe {
        let lib = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let init: Init = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
        let handle: Handle = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
        let temp: Temp = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
        let mut device = 0;
        (init() == 0 && handle(0, &mut device) == 0).then_some((temp, device))
    })
}

/// Degrees C of the first card.
pub fn temperature() -> Option<f32> {
    let (temp, device) = nvml()?;
    let mut t = 0;
    // SAFETY: `device` came from the library; 0 = the sensor on the chip; `t` outlives the call.
    (unsafe { temp(device, 0, &mut t) } == 0).then_some(t as f32)
}

/// The warmer of processor and card. Without a processor reading the card alone is not enough to cool the PC: `None`.
pub fn warmest(cpu: Option<f32>, gpu: Option<f32>) -> Option<f32> {
    cpu.map(|c| gpu.map_or(c, |g| c.max(g)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs an NVIDIA card"]
    fn real_card_answers() {
        let t = temperature().expect("temperature");
        println!("graphics card {t} C");
        assert!((1.0..120.0).contains(&t));
    }

    #[test]
    fn warmer_one_counts() {
        assert_eq!([warmest(Some(40.0), Some(70.0)), warmest(Some(70.0), Some(40.0)), warmest(Some(50.0), None), warmest(None, Some(60.0))], [Some(70.0), Some(70.0), Some(50.0), None]);
    }
}
