//! Live test: rgbtest list | zones | zonemodes | identify Z | two | live N1 N2 | static R G B | rainbow | off | breathing R G B | cycle | demo
//! Device: env RGB_DEV (number from `list`), default 0.
//! OpenRGB dir: env OPENRGB_DIR or the repo's third_party copy.
use prismglas_rgb::{Effect, Rgb, RgbManager, ZoneEffect};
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
    let dev: u32 = std::env::var("RGB_DEV").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mgr = RgbManager::start(&dir).unwrap_or_else(|e| {
        eprintln!("start failed: {e}");
        std::process::exit(1)
    });
    let rgb = |i| Rgb(num(&a, i), num(&a, i + 1), num(&a, i + 2));
    let run = |dev: u32, e: Effect| {
        match mgr.apply(dev, e, a.get(4).and_then(|s| s.parse().ok()).unwrap_or(100)) {
            Ok(()) => println!("{e:?} -> {}", mgr.state(dev).unwrap_or_else(|e| format!("state error: {e}"))),
            Err(err) => println!("{e:?} FAILED: {err}"),
        }
    };
    // active zone modes (marked `*`) read back from the server
    let active = || mgr.describe(0).unwrap_or_default().lines().filter(|l| l.starts_with("zone ") || l.contains("zone mode") && l.contains('*')).map(str::to_string).collect::<Vec<_>>().join("\n");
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
        // zone modes of every device (zone lines only)
        Some("zonemodes") => match mgr.devices() {
            Ok(ds) => {
                for d in ds {
                    println!("== device {} {} zone_modes={}", d.index, d.name, d.zone_modes);
                    for l in mgr.describe(d.index).unwrap_or_else(|e| e.to_string()).lines().filter(|l| l.contains("zone ")) {
                        println!("{l}");
                    }
                }
            }
            Err(e) => println!("devices failed: {e}"),
        },
        Some("identify") => {
            let z = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            match mgr.identify(0, z) {
                Ok(()) => println!("identify {z} -> {}\n{}", mgr.state(0).unwrap_or_else(|e| format!("state error: {e}")), active()),
                Err(e) => println!("identify FAILED: {e}"),
            }
        }
        // zone 0 red, zone 1 blue, rest green (static)
        Some("two") => {
            let zones = mgr.zones(0).unwrap_or_default();
            let own: Vec<ZoneEffect> = zones.iter().take(2).zip([Rgb(255, 0, 0), Rgb(0, 0, 255)]).map(|(z, c)| ZoneEffect { zone: z.name.clone(), effect: Effect::Static(c), brightness: 100 }).collect();
            let sizes: Vec<(String, u32)> = zones.iter().filter(|z| z.resizable()).map(|z| (z.name.clone(), z.leds_count)).collect();
            match mgr.apply_zones(0, Effect::Static(Rgb(0, 255, 0)), 100, &sizes, &own) {
                Ok(()) => println!("two -> {}\n{}", mgr.state(0).unwrap_or_else(|e| format!("state error: {e}")), active()),
                Err(e) => println!("two FAILED: {e}"),
            }
        }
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
        Some("static") => run(dev, Effect::Static(rgb(1))),
        Some("breathing") => run(dev, Effect::Breathing { color: rgb(1), speed: 50 }),
        Some("rainbow") => run(dev, Effect::Rainbow { speed: 50 }),
        Some("cycle") => run(dev, Effect::ColorCycle { speed: 50 }),
        Some("off") => run(dev, Effect::Off),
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
                run(dev, e);
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        _ => eprintln!("usage: rgbtest list | zones | zonemodes | identify Z | two | live N1 N2 | static R G B | rainbow | off | breathing R G B | cycle | demo"),
    }
    mgr.stop();
}
