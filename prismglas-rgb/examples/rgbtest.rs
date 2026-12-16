//! Live test: rgbtest list | zones | live N1 N2 | static R G B | rainbow | off | breathing R G B | demo
//! OpenRGB dir: env OPENRGB_DIR or the repo's third_party copy.
use prismglas_rgb::{Effect, Rgb, RgbManager};
use std::{path::PathBuf, time::Duration};

fn num(a: &[String], i: usize) -> u8 {
    a.get(i).and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        eprintln!("need R G B numbers 0-255");
        std::process::exit(2)
    })
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::var_os("OPENRGB_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../third_party/openrgb-dl/x/OpenRGB Windows 64-bit")
    });
    let mgr = RgbManager::start(&dir).unwrap_or_else(|e| {
        eprintln!("start failed: {e}");
        std::process::exit(1)
    });
    let rgb = |i| Rgb(num(&a, i), num(&a, i + 1), num(&a, i + 2));
    let run = |dev: u32, e: Effect| {
        match mgr.apply(dev, e, 100) {
            Ok(()) => println!("{e:?} -> {}", mgr.state(dev).unwrap_or_else(|e| format!("state error: {e}"))),
            Err(err) => println!("{e:?} FAILED: {err}"),
        }
    };
    match a.first().map(String::as_str) {
        Some("list") => match mgr.devices() {
            Ok(ds) => {
                for d in ds {
                    println!("{} {} [{}] {:?}", d.index, d.name, d.kind, d.native_modes);
                    println!("  {}", mgr.state(d.index).unwrap_or_else(|e| e.to_string()));
                }
            }
            Err(e) => println!("devices failed: {e}"),
        },
        Some("zones") => match mgr.devices() {
            Ok(ds) => {
                for d in ds {
                    println!("== device {}", d.index);
                    println!("{}", mgr.describe(d.index).unwrap_or_else(|e| e.to_string()));
                }
            }
            Err(e) => println!("devices failed: {e}"),
        },
        // live N1 N2: set D_LED1/D_LED2 LED counts, then red/green/blue 3 s each (read back), then white.
        Some("live") => {
            let n = |i: usize| a.get(i).and_then(|s: &String| s.parse().ok()).unwrap_or(24u32);
            let sizes = vec![("D_LED1".to_string(), n(1)), ("D_LED2".to_string(), n(2))];
            for c in [Rgb(255, 0, 0), Rgb(0, 255, 0), Rgb(0, 0, 255), Rgb(255, 255, 255)] {
                let e = Effect::Static(c);
                match mgr.apply_sized(0, e, 100, &sizes) {
                    Ok(()) => {
                        let z: Vec<String> = mgr.zones(0).unwrap_or_default().iter().map(|z| format!("{}={}", z.name, z.leds_count)).collect();
                        println!("{e:?} sent, zones {z:?} -> {}", mgr.state(0).unwrap_or_else(|e| format!("state error: {e}")));
                    }
                    Err(err) => println!("{e:?} FAILED: {err}"),
                }
                if c != Rgb(255, 255, 255) {
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
        Some("static") => run(0, Effect::Static(rgb(1))),
        Some("breathing") => run(0, Effect::Breathing { color: rgb(1), speed: 50 }),
        Some("rainbow") => run(0, Effect::Rainbow { speed: 50 }),
        Some("off") => run(0, Effect::Off),
        Some("demo") => {
            for e in [
                Effect::Static(Rgb(255, 0, 0)),
                Effect::Static(Rgb(0, 255, 0)),
                Effect::Static(Rgb(0, 0, 255)),
                Effect::Breathing { color: Rgb(255, 0, 255), speed: 50 },
                Effect::ColorCycle { speed: 50 },
                Effect::Rainbow { speed: 50 },
                Effect::Off,
                Effect::Static(Rgb(255, 255, 255)),
            ] {
                run(0, e);
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        _ => eprintln!("usage: rgbtest list | zones | live N1 N2 | static R G B | rainbow | off | breathing R G B | demo"),
    }
    mgr.stop();
}
