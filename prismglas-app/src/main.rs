//! Prismglas: one window for the taskbar glass (`config.txt`, read live by the glasleiste DLL) and RGB lighting
//! (OpenRGB through `prismglas-rgb`). Lives only while the window is open.
//!   prismglas.exe                       the window
//!   prismglas.exe --apply               headless: apply the saved lighting once, then exit (log: apply.log), or stay if the lights follow the game or the screen or a keyboard effect has to be played
//!   prismglas.exe --follow              only the second half of that
//!   prismglas.exe --install-drivers IDS|- [NVIDIA INSTALLER] headless, elevated: install these Windows Update drivers and NVIDIA's
//! Options: `--config <path>`, `--rgb-config <path>`, `--fan-config <path>`, `--openrgb-dir <dir>`, `--tab overview|glass|lighting|fans|drivers|settings`,
//! `--lang de|en`, `--demo` (fake lighting devices, for screenshots).
#![windows_subsystem = "windows"]

mod app;
mod autostart;
mod config;
mod fans;
mod fansvc;
mod follow;
mod driverjob;
mod gpu;
mod later;
mod lens;
mod lightsetup;
mod rgbwork;
mod sysinfo;
mod ui;
mod update;

use app::{App, Lang, Paths, Tab};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};

const TITLE: &str = "Prismglas";

/// The glass needs its starter in the tray. It ends itself if one is already running, so no check here.
fn start_glass() {
    use std::{os::windows::process::CommandExt, process::{Command, Stdio}};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(me) = std::env::current_exe() else { return };
    let _ = Command::new(me.with_file_name("glasleiste.exe")).arg("run").creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[derive(Default)]
struct Args {
    apply: bool,
    follow: bool,
    demo: bool,
    config: Option<PathBuf>,
    rgb: Option<PathBuf>,
    fans: Option<PathBuf>,
    openrgb: Option<PathBuf>,
    tab: Option<Tab>,
    lang: Option<Lang>,
    /// Test only: skip the single-instance lock.
    test_instance: bool,
}

fn parse_args(args: &[String]) -> Args {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--apply" => a.apply = true,
            "--follow" => a.follow = true,
            "--demo" => a.demo = true,
            "--test-instance" => a.test_instance = true,
            "--config" => a.config = it.next().map(PathBuf::from),
            "--rgb-config" => a.rgb = it.next().map(PathBuf::from),
            "--fan-config" => a.fans = it.next().map(PathBuf::from),
            "--openrgb-dir" => a.openrgb = it.next().map(PathBuf::from),
            "--tab" => a.tab = it.next().and_then(|t| Tab::parse(t)),
            "--lang" => a.lang = it.next().and_then(|l| (l == "en").then_some(Lang::En).or((l == "de").then_some(Lang::De))),
            _ => {}
        }
    }
    a
}

fn env_dir(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_default())
}

/// The lighting engine the setup puts next to this program.
fn bundled_openrgb() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.with_file_name("openrgb");
    dir.join("OpenRGB.exe").is_file().then_some(dir)
}

fn paths(a: &Args) -> Paths {
    let roaming = env_dir("APPDATA");
    let local = env_dir("LOCALAPPDATA").join("prismglas");
    let rgb = a.rgb.clone().unwrap_or_else(|| roaming.join("prismglas").join("lights.txt"));
    Paths {
        config: a.config.clone().unwrap_or_else(|| roaming.join("glasleiste").join("config.txt")),
        prefs: rgb.with_file_name("app.txt"),
        battery: roaming.join("glasleiste").join("battery.txt"),
        fans: a.fans.clone().unwrap_or_else(|| roaming.join("prismglas").join("fans.json")),
        rgb,
        openrgb: a.openrgb.clone().or_else(bundled_openrgb).unwrap_or_else(|| local.join("openrgb")),
        logs: local,
    }
}

/// Headless: saved state -> OpenRGB -> apply -> keep the server ~3 s so the hardware takes it -> stop.
fn apply(p: &Paths) -> Result<(), String> {
    let Some(state) = config::load_rgb(&p.rgb) else { return Ok(()) }; // nothing saved, nothing to do
    let mgr = prismglas_rgb::RgbManager::start(&p.openrgb).map_err(|e| format!("start: {e}"))?;
    // Wireless devices report some seconds after the others.
    let (until, mut done, mut failed) = (Instant::now() + Duration::from_secs(12), Vec::new(), Vec::new());
    while state.devices.iter().any(|d| !done.contains(&d.key)) && Instant::now() < until {
        match mgr.devices() {
            Ok(devs) => {
                for (d, key) in devs.iter().zip(config::device_keys(&devs)) {
                    if let Some(cfg) = state.device(&key).filter(|_| !done.contains(&key)) {
                        failed.extend(rgbwork::apply_state(&mgr, d.index, cfg).err().map(|e| format!("{key}: {e}")));
                        done.push(key);
                    }
                }
            }
            Err(e) => {
                failed.push(format!("devices: {e}"));
                break;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    std::thread::sleep(Duration::from_secs(3));
    mgr.stop();
    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Some(rest) = argv.strip_prefix(&[driverjob::INSTALL_ARG.to_string()]) {
        std::process::exit(driverjob::install_elevated(rest) as i32);
    }
    let a = parse_args(&argv);
    let p = paths(&a);
    if a.apply {
        if let Err(e) = apply(&p) {
            let _ = std::fs::create_dir_all(&p.logs);
            let _ = std::fs::write(p.logs.join("apply.log"), format!("{e}\n"));
        }
    }
    if a.apply || a.follow {
        return follow::run(&p);
    }

    // Single instance: a second start raises the first window.
    // SAFETY: plain Win32 calls with static strings; the mutex handle lives until the process ends.
    let _single = unsafe {
        let m = CreateMutexW(None, false, w!("Local\\Prismglas"));
        if GetLastError() == ERROR_ALREADY_EXISTS && !a.test_instance {
            if let Ok(h) = FindWindowW(w!("Window Class"), w!("Prismglas")) {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
            }
            return;
        }
        m
    };
    if !a.demo && !a.test_instance && a.config.is_none() {
        start_glass();
    }

    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_transparent(true) // acrylic shows through (see ui::enable_backdrop)
            .with_inner_size([940.0, 700.0])
            .with_min_inner_size([760.0, 560.0])
            .with_maximized(false) // nothing is persisted (no eframe persistence feature): every start is the small window
            .with_fullscreen(false)
            .with_icon(eframe::egui::IconData { rgba: app::ICON.to_vec(), width: 64, height: 64 }),
        ..Default::default()
    };
    let tab = a.tab.filter(|t| *t != Tab::Glass || prismglas_sys::windows_11()).unwrap_or(Tab::Overview);
    let (lang, demo) = (a.lang, a.demo);
    let _ = eframe::run_native(TITLE, native, Box::new(move |cc| Ok(Box::new(App::new(cc, p, tab, lang, demo)))));
}
