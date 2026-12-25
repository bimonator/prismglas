//! The window: tab bar + six tabs. Immediate mode, repaints only on input or new readings.

mod center;
mod games;
mod keys;
mod learn;
mod news;
mod glass;
mod light;
mod pages;
mod usage;

use crate::config::{self, Glass, Kind, RgbState};
use crate::fans::{self, FanState, FanWorker, Preset, Snapshot};
use crate::{fansvc, lightsetup};
use crate::rgbwork::{sort_devices, Msg, Worker};
use crate::driverjob::{self, Step};
use crate::gpu;
use crate::later::Later;
use crate::sysinfo::{Snap, SysWorker};
use crate::ui::{self, card, dim, muted};
use crate::update::{self, Update, UpdateState};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Frame, Layout, Painter, Rect, Sense, Stroke, StrokeKind, Ui};
use prismglas_rgb::{Device, ZoneInfo};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SWATCHES: [[u8; 3]; 7] =
    [[0, 0, 0], [255, 255, 255], [124, 92, 255], [40, 120, 255], [0, 200, 220], [60, 220, 120], [255, 70, 90]];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    De,
    En,
}

fn tr(l: Lang, de: &'static str, en: &'static str) -> &'static str {
    if l == Lang::De {
        de
    } else {
        en
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Overview,
    Glass,
    Lighting,
    Fans,
    Drivers,
    Settings,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s {
            "overview" => Tab::Overview,
            "glass" => Tab::Glass,
            "lighting" => Tab::Lighting,
            "fans" => Tab::Fans,
            "drivers" => Tab::Drivers,
            "settings" => Tab::Settings,
            _ => return None,
        })
    }
}

pub struct Paths {
    pub config: PathBuf,
    pub rgb: PathBuf,
    pub fans: PathBuf,
    pub openrgb: PathBuf,
    pub prefs: PathBuf,
    /// `battery.txt` of the battery widget.
    pub battery: PathBuf,
    pub logs: PathBuf,
}

enum RgbStatus {
    Idle,
    Loading,
    Ready,
    /// None = the lighting engine is not installed yet, Some = the library failed (text is not shown).
    Failed(Option<String>),
}

/// Waits until changes stop for 150 ms (but writes at the latest 400 ms after the first change).
#[derive(Default)]
struct Debounce(Option<(Instant, Instant)>);

impl Debounce {
    fn poke(&mut self) {
        let now = Instant::now();
        self.0 = Some((self.0.map_or(now, |x| x.0), now));
    }
    fn due(&mut self, ctx: &egui::Context) -> bool {
        let Some((first, last)) = self.0 else { return false };
        let at = (last + Duration::from_millis(150)).min(first + Duration::from_millis(400));
        let now = Instant::now();
        if now >= at {
            self.0 = None;
            true
        } else {
            ctx.request_repaint_after(at - now);
            false
        }
    }
}

pub struct App {
    tab: Tab,
    lang: Lang,
    paths: Paths,
    demo: bool,
    glass: Glass,
    /// What the Glass tab edits.
    area: glass::Area,
    glass_d: Debounce,
    rgb: RgbState,
    rgb_d: Debounce,
    fan: FanState,
    fan_d: Debounce,
    /// Exists only while Overview or Fans is open.
    fan_worker: Option<FanWorker>,
    fan_snap: Option<Snapshot>,
    history: History,
    fan_err: Option<String>,
    /// The service's saved setting is taken over once per visit of the tab.
    fan_synced: bool,
    /// Install / uninstall of the fan service (UAC) in the background.
    fan_job: fansvc::JobState,
    light_setup: lightsetup::SetupState,
    status: RgbStatus,
    worker: Option<Worker>,
    devices: Vec<Device>,
    /// Names of `devices` in the saved file, same order.
    keys: Vec<String>,
    /// Device and connector the Lighting tab edits; no connector = everything.
    sel_dev: u32,
    sel_zone: Option<String>,
    /// A connector blinks since then.
    blink: Option<Instant>,
    /// Devices whose look still has to be sent.
    rgb_dirty: HashSet<u32>,
    sys_worker: Option<SysWorker>,
    sys: Option<Snap>,
    drivers: Later<(prismglas_sys::drivers::Board, Vec<prismglas_sys::drivers::Driver>)>,
    driver_job: driverjob::State,
    /// Offered drivers the user switched off.
    driver_skip: HashSet<String>,
    update: UpdateState,
    /// The question whether to install the update is open.
    update_ask: bool,
    /// Look for a new version when the app opens.
    updates: bool,
    light: bool,
    keep_lights: bool,
    /// Start with Windows: wanted, and what Windows really does.
    want_start: bool,
    starts: bool,
    no_lights: bool,
    /// Water cooling in the case picture.
    aio: bool,
    follow: config::Follow,
    /// Version whose news were shown, and whether they are open.
    seen: String,
    news: bool,
    space: Later<prismglas_sys::space::Space>,
    /// The clean-up question is open.
    cleaning: bool,
    games: Later<Vec<games::Game>>,
    /// Game whose window is open, and what it switches.
    game: Option<usize>,
    game_fans: bool,
    game_light: bool,
    task: Option<learn::Task>,
    report: String,
    /// Control center: tiles in order, "customize" is open, the profile applied last.
    widgets: Vec<config::Widget>,
    /// What used the power: the numbers, when they were read, days shown, and the switch.
    usage: Later<usage::Usage>,
    usage_read: Option<Instant>,
    usage_signed: HashMap<String, bool>,
    usage_span: i64,
    usage_on: bool,
    editing: bool,
    profile: Option<usize>,
    /// Connectors per device index (for the LED-count section).
    zones: HashMap<u32, Vec<ZoneInfo>>,
    err: Option<String>,
    rgb_err: Option<String>,
    /// Window has a real backdrop (acrylic / Mica); false = solid dark surface.
    acrylic: bool,
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Swatches + the egui color popup. True if the color changed.
fn color_row(ui: &mut Ui, c: &mut [u8; 3]) -> bool {
    let mut ch = false;
    ui.spacing_mut().item_spacing.x = 4.0;
    for s in SWATCHES {
        if ui::swatch(ui, s, *c == s).clicked() {
            *c = s;
            ch = true;
        }
    }
    ui.add_space(4.0);
    ch | ui.color_edit_button_srgb(c).changed()
}

/// Height of the glass bar with the tabs.
const BAR_H: f32 = 56.0;
const SLIDER_W: f32 = 240.0;
/// Label column width, so sliders and swatches line up in every card.
const LABEL_W: f32 = 112.0;

/// Label with a fixed column width.
fn row_label(ui: &mut Ui, t: &str) {
    let w = ui.label(t).rect.width();
    ui.add_space((LABEL_W - w - ui.spacing().item_spacing.x).max(0.0));
}

fn kind_label(lang: Lang, k: &str) -> String {
    match k.to_ascii_lowercase().as_str() {
        "motherboard" => tr(lang, "Mainboard", "Motherboard").into(),
        "keyboard" => tr(lang, "Tastatur", "Keyboard").into(),
        "headset" => "Headset".into(),
        "mouse" => tr(lang, "Maus", "Mouse").into(),
        "other" | "" => tr(lang, "Sonstiges", "Other").into(),
        _ => k.to_string(),
    }
}

/// "fan3" -> "Fan 3", in German "Lüfter 3".
fn fan_name(l: Lang, id: &str) -> String {
    match id.strip_prefix("fan").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        Some(n) => format!("{} {n}", tr(l, "Lüfter", "Fan")),
        None => id.to_string(),
    }
}

/// Readings of the last minutes, only for the diagrams. Not saved.
#[derive(Default)]
struct History(VecDeque<(Instant, Option<f32>, Vec<(String, u32)>)>);

impl History {
    const SPAN: Duration = Duration::from_secs(300);

    fn push(&mut self, s: &Snapshot) {
        let now = Instant::now();
        while self.0.front().is_some_and(|x| now - x.0 > Self::SPAN) {
            self.0.pop_front();
        }
        self.0.push_back((now, s.temp, s.fans.iter().filter_map(|f| Some((f.id.clone(), f.rpm?))).collect()));
    }

    /// (seconds ago, value), oldest first. A reading counts until the next one, so the last one reaches to now.
    fn series(&self, f: impl Fn(Option<f32>, &[(String, u32)]) -> Option<f32>) -> Vec<(f32, f32)> {
        let mut v: Vec<(f32, f32)> = self.0.iter().filter_map(|x| Some((x.0.elapsed().as_secs_f32().min(Self::SPAN.as_secs_f32()), f(x.1, &x.2)?))).collect();
        v.extend(v.last().map(|x| (0.0, x.1)));
        v
    }

    fn temps(&self) -> Vec<(f32, f32)> {
        self.series(|t, _| t)
    }

    fn temp_range(&self) -> Option<(f32, f32)> {
        self.temps().iter().map(|x| x.1).fold(None, |r, t| Some(r.map_or((t, t), |(a, b): (f32, f32)| (a.min(t), b.max(t)))))
    }
}

/// What the hottest moment of the last minutes means for the fan setting.
fn advice(l: Lang, max: f32, p: Preset) -> &'static str {
    match max {
        t if t >= 90.0 => tr(l, "Zu heiß. Nimm Volle Leistung und prüfe, ob der Kühler staubfrei ist.", "Too hot. Pick Full power and check the cooler for dust."),
        t if t >= 80.0 && p != Preset::Full => tr(l, "Warm. Ein stärkerer Modus kühlt besser.", "Warm. A stronger mode cools better."),
        t if t < 60.0 && matches!(p, Preset::Normal | Preset::Full) => tr(l, "Kühl. Leise würde gerade auch reichen.", "Cool. Quiet would be enough right now."),
        _ => tr(l, "Passt, du musst nichts ändern.", "Fits, nothing to change."),
    }
}

/// Fan mode as a small curve: the higher, the louder.
fn mode_picture(p: &Painter, r: Rect, m: Preset, name: &str, sel: bool) {
    let plot = Rect::from_min_max(r.min + vec2(16.0, 14.0), pos2(r.right() - 16.0, r.bottom() - 36.0));
    let at = |t: f32, v: f32| pos2(plot.left() + plot.width() * t, plot.bottom() - plot.height() * v);
    let col = if sel { ui::ACCENT } else { ui::text3() };
    let v: Vec<egui::Pos2> = match m {
        Preset::Custom => [(0.0, 0.1), (0.3, 0.45), (0.65, 0.35), (1.0, 1.0)].map(|q| at(q.0, q.1)).to_vec(),
        _ => (0..=16).map(|k| k as f32 / 16.0).map(|t| at(t, (f32::from(fans::curve_percent(&fans::preset_curve(m), 25.0 + 70.0 * t)) - 20.0) / 80.0)).collect(),
    };
    match m {
        Preset::Off => _ = p.text(plot.center(), Align2::CENTER_CENTER, "Auto", FontId::proportional(18.0), col), // the board decides
        _ => _ = p.add(egui::Shape::line(v.clone(), Stroke::new(2.0, col))),
    }
    if m == Preset::Custom {
        for q in v {
            p.circle_filled(q, 4.0, col);
        }
    }
    p.text(pos2(r.center().x, r.bottom() - 16.0), Align2::CENTER_CENTER, name, FontId::proportional(14.0), if sel { ui::text() } else { ui::text2() });
}

/// One fan at a glance: how hard it works as a ring, its speed, and a word for how loud that is.
fn fan_head(ui: &mut Ui, l: Lang, f: &fans::FanStatus) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        ui::ring(ui.painter(), r.center(), 32.0, f.percent.map_or_else(|| f.rpm.unwrap_or(0) as f32 / 2000.0, |p| f32::from(p) / 100.0), ui::ACCENT);
        light::fan(ui.painter(), r.center(), 22.0, None, ui::text2());
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add_space(8.0);
            ui.heading(fan_name(l, &f.id));
            let word = match f.percent {
                None => tr(l, "vom BIOS gesteuert", "run by the BIOS"),
                Some(0..=39) => tr(l, "leise", "quiet"),
                Some(40..=69) => tr(l, "mittel", "medium"),
                Some(_) => tr(l, "laut", "loud"),
            };
            ui.label(dim(&f.percent.map_or_else(|| word.to_string(), |p| format!("{p} %, {word}"))));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(dim(tr(l, "U/min", "rpm")));
            ui.label(egui::RichText::new(f.rpm.map_or_else(|| "-".into(), |v| v.to_string())).size(24.0).family(FontFamily::Name(ui::SEMIBOLD.into())));
        });
    });
}

/// Curve for this PC from what it measured: quiet up to a bit above its own idle temperature, then steadily up,
/// full power from 88 °C. A PC that already got hot blows earlier.
fn best_curve((idle, hot): (f32, f32)) -> fans::Curve {
    let knee = (idle + 6.0).clamp(38.0, 55.0) as u8;
    let more = if hot >= 80.0 { 10 } else { 0 };
    [(30, 20), (knee, 28), (65, 48 + more), (78, 74 + more), (88, 100)]
}

fn has_nvidia() -> bool {
    crate::lightsetup::system_tool("nvml.dll").is_file()
}

fn open_folder(p: &std::path::Path) {
    let _ = std::fs::create_dir_all(p);
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths, tab: Tab, lang: Option<Lang>, demo: bool) -> App {
        ui::setup(&cc.egui_ctx);
        let acrylic = ui::enable_backdrop(cc);
        let mut prefs = config::Prefs::load(&paths.prefs);
        // Settings of an older version: this is the first start after an update.
        let updated = !demo && paths.prefs.is_file() && prefs.seen != crate::update::VERSION;
        if updated && prefs.seen.is_empty() {
            let at = prefs.widgets.len().min(1);
            prefs.widgets.splice(at..at, [config::Widget::Games, config::Widget::Learn]);
        }
        // New tile in 0.7.3, below the numbers of the moment.
        if updated && !prefs.widgets.contains(&config::Widget::Usage) && (prefs.seen.is_empty() || prismglas_fan::proto::older(&prefs.seen, "0.7.3")) {
            let at = prefs.widgets.iter().rposition(|w| matches!(w, config::Widget::Cpu | config::Widget::Memory | config::Widget::Gpu)).map_or(prefs.widgets.len(), |i| i + 1);
            prefs.widgets.insert(at, config::Widget::Usage);
        }
        let mut app = App {
            tab,
            lang: lang.unwrap_or(if prefs.german { Lang::De } else { Lang::En }),
            updates: prefs.updates,
            light: prefs.light,
            keep_lights: prefs.keep_lights,
            want_start: prefs.autostart,
            starts: demo || crate::autostart::is_on(),
            no_lights: prefs.no_lights,
            aio: prefs.aio,
            follow: prefs.follow,
            seen: prefs.seen,
            news: updated,
            space: Later::default(),
            cleaning: false,
            games: Later::default(),
            game: None,
            game_fans: true,
            game_light: true,
            task: None,
            report: String::new(),
            widgets: prefs.widgets,
            usage: Later::default(),
            usage_read: None,
            usage_signed: HashMap::new(),
            usage_span: 7,
            usage_on: prefs.usage,
            editing: false,
            profile: None,
            update: Arc::new(Mutex::new(if demo { Update::Available(crate::update::Release::demo()) } else { Update::Unknown })),
            update_ask: false,
            driver_job: driverjob::State::default(),
            driver_skip: HashSet::new(),
            drivers: Later::default(),
            sys_worker: None,
            sys: None,
            keys: Vec::new(),
            sel_dev: 0,
            sel_zone: None,
            blink: None,
            rgb_dirty: HashSet::new(),
            history: History::default(),
            glass: config::load_glass(&paths.config),
            area: glass::Area::All,
            rgb: config::load_rgb(&paths.rgb).unwrap_or_default(),
            demo,
            glass_d: Debounce::default(),
            rgb_d: Debounce::default(),
            fan: fans::load(&paths.fans),
            fan_d: Debounce::default(),
            fan_worker: None,
            fan_snap: None,
            fan_err: None,
            fan_synced: false,
            fan_job: fansvc::job_state(),
            light_setup: lightsetup::state(),
            status: RgbStatus::Idle,
            worker: None,
            devices: Vec::new(),
            zones: HashMap::new(),
            err: None,
            rgb_err: None,
            acrylic,
            paths,
        };
        if !demo && app.seen != crate::update::VERSION {
            app.seen = crate::update::VERSION.into();
            app.save_prefs();
        }
        if app.updates && !app.demo {
            app.check_update(&cc.egui_ctx);
            let _ = std::fs::remove_file(gpu::file(&app.paths.logs.join("update"))); // 1 GB, left if the window was closed while downloading
            app.search_drivers(&cc.egui_ctx, true);
        }
        app
    }

    fn flush_glass(&mut self) {
        self.err = config::save_glass(&self.paths.config, &self.glass).err().map(|e| format!("{}: {e}", self.paths.config.display()));
    }

    fn flush_rgb(&mut self) {
        self.err = config::save_rgb(&self.paths.rgb, &self.rgb).err().map(|e| format!("{}: {e}", self.paths.rgb.display()));
        self.send_lights();
        if self.worker.is_some() && !self.demo && crate::follow::moving(&self.rgb).is_some() {
            crate::follow::start(&self.paths);
        }
        // No lighting server of our own yet (a profile was picked outside the Lighting tab): the headless run does it.
        if self.worker.is_none() && !self.demo && self.err.is_none() {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).arg("--apply").spawn();
            }
        }
    }

    fn save_prefs(&mut self) {
        let p = config::Prefs { german: self.lang == Lang::De, updates: self.updates, light: self.light, keep_lights: self.keep_lights, autostart: self.want_start, no_lights: self.no_lights, aio: self.aio, follow: self.follow, usage: self.usage_on, seen: self.seen.clone(), widgets: self.widgets.clone() };
        self.err = p.save(&self.paths.prefs).err().map(|e| format!("{}: {e}", self.paths.prefs.display()));
    }

    /// Demo and tests never touch the registry.
    fn set_start(&mut self, on: bool) {
        if !self.demo {
            crate::autostart::set(on);
        }
        self.starts = if self.demo { on } else { crate::autostart::is_on() };
        self.want_start = on;
        self.save_prefs();
    }

    /// Demo keeps its own file (tests); the real setting goes to the service, which saves it.
    fn flush_fans(&mut self) {
        if self.demo {
            self.err = fans::save(&self.paths.fans, &self.fan).err().map(|e| format!("{}: {e}", self.paths.fans.display()));
        }
        match &self.fan_worker {
            Some(w) => w.set(&self.fan),
            None if !self.demo => self.fan_err = fansvc::set(&self.fan).err(),
            None => {}
        }
    }

    /// Drives, batteries and conflicting programs, only while the Overview is open.
    fn poll_sys(&mut self, ctx: &egui::Context) {
        if self.tab != Tab::Overview || ctx.input(|i| i.viewport().minimized).unwrap_or(false) {
            self.sys_worker = None;
            return;
        }
        let w = self.sys_worker.get_or_insert_with(|| {
            let ctx = ctx.clone();
            SysWorker::spawn(self.paths.battery.clone(), move || ctx.request_repaint())
        });
        if let Some(s) = w.rx.try_iter().last() {
            self.sys = Some(s);
        }
    }

    /// The fan worker runs only while Overview or Fans is open and the window is not minimized.
    fn poll_fans(&mut self, ctx: &egui::Context) {
        if !matches!(self.tab, Tab::Fans | Tab::Overview) {
            self.fan_worker = None;
            self.fan_synced = false;
            return;
        }
        if self.fan_worker.is_none() {
            let ctx = ctx.clone();
            let w = FanWorker::spawn(fans::backend(self.demo), move || ctx.request_repaint());
            if self.demo {
                w.set(&self.fan); // the fake fans start with the saved choice
                self.fan_synced = true;
            }
            self.fan_worker = Some(w);
        }
        let Some(w) = &self.fan_worker else { return };
        w.set_paused(ctx.input(|i| i.viewport().minimized).unwrap_or(false));
        for m in w.rx.try_iter() {
            match m {
                fans::Msg::Snap(s) => {
                    if let (false, Some(st), true) = (self.fan_synced, &s.state, self.fan_d.0.is_none()) {
                        self.fan = st.clone();
                        self.fan_synced = true;
                    }
                    self.history.push(&s);
                    self.fan_snap = Some(*s);
                }
                fans::Msg::SetFailed(e) => self.fan_err = Some(e),
            }
        }
    }

    fn run_setup(&mut self, ctx: &egui::Context, verb: &'static str) {
        let ctx = ctx.clone();
        fansvc::run_elevated(verb, &self.fan_job, move || ctx.request_repaint());
    }

    fn start_rgb(&mut self, ctx: &egui::Context) {
        if self.demo {
            let d = |i, n: &str, k: &str| Device { index: i, name: n.into(), kind: k.into(), native_modes: vec![], zone_modes: true, played: k == "Keyboard" };
            let z = |i, n: &str, min, max| ZoneInfo { index: i, name: n.into(), kind: "linear".into(), leds_min: min, leds_max: max, leds_count: 0 };
            self.zones.insert(0, vec![z(0, prismglas_rgb::keyboard::EDGE, 16, 16)]);
            self.zones.insert(1, vec![z(0, "D_LED1", 0, 1024), z(1, "D_LED2", 0, 1024), z(2, "LED_C1", 1, 1), z(3, "LED_C2", 1, 1)]);
            self.set_devices(vec![d(0, "Demo Keyboard", "Keyboard"), d(1, "B760 GAMING X DDR4", "Motherboard"), d(2, "Demo Mouse", "Mouse")]);
            self.sel_zone = self.rgb.devices.first().and_then(|d| d.zones.first()).map(|z| z.name.clone());
        } else if !self.paths.openrgb.join("OpenRGB.exe").is_file() {
            self.status = RgbStatus::Failed(None);
        } else {
            let ctx = ctx.clone();
            self.worker = Some(Worker::spawn(self.paths.openrgb.clone(), move || ctx.request_repaint()));
            self.status = RgbStatus::Loading;
        }
    }

    fn set_devices(&mut self, d: Vec<Device>) {
        // Keys follow the order of the server, so that `--apply` finds the same ones.
        let keys: HashMap<u32, String> = d.iter().map(|d| d.index).zip(config::device_keys(&d)).collect();
        let (old, sel) = (std::mem::take(&mut self.keys), self.devices.iter().position(|d| d.index == self.sel_dev));
        self.devices = sort_devices(d);
        self.keys = self.devices.iter().map(|d| keys[&d.index].clone()).collect();
        // A late one must not take the selection away, and gets the look saved for it.
        let at = sel.and_then(|i| self.keys.iter().position(|k| Some(k) == old.get(i))).unwrap_or(0);
        self.sel_dev = self.devices.get(at).map_or(0, |d| d.index);
        if !old.is_empty() {
            self.rgb_dirty.extend(self.devices.iter().zip(&self.keys).filter(|(_, k)| !old.contains(k) && self.rgb.device(k).is_some()).map(|(d, _)| d.index));
            self.send_lights();
        }
        self.status = RgbStatus::Ready;
        if !self.demo && self.no_lights != self.devices.is_empty() {
            self.no_lights = self.devices.is_empty();
            self.save_prefs();
        }
    }

    fn poll_worker(&mut self) {
        let msgs: Vec<Msg> = self.worker.as_ref().map(|w| w.rx.try_iter().collect()).unwrap_or_default();
        for m in msgs {
            match m {
                Msg::Ready(d) => self.set_devices(d),
                Msg::Zones(z) => self.zones = z.into_iter().collect(),
                Msg::Failed(e) => {
                    self.worker = None;
                    self.status = RgbStatus::Failed(Some(e));
                }
                Msg::Applied(e) => self.rgb_err = e.map(|e| e.replace("OpenRGB", "lighting")),
            }
        }
    }

    /// Glass bar over the page: the content scrolls through below it.
    fn top_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let l = self.lang;
        ui.interact(bar, ui.scope_id().with("bar"), Sense::click()); // nothing below it can be clicked
        ui.painter().add(ui::frosted(bar, BAR_H / 2.0));
        let mut tabs = vec![
            (Tab::Overview, tr(l, "Zentrale", "Home")),
            (Tab::Glass, tr(l, "Glas", "Glass")),
            (Tab::Lighting, tr(l, "Beleuchtung", "Lighting")),
            (Tab::Fans, tr(l, "Lüfter", "Fans")),
            (Tab::Drivers, tr(l, "Treiber", "Drivers")),
            (Tab::Settings, tr(l, "Einstellungen", "Settings")),
        ];
        tabs.retain(|t| t.0 != Tab::Lighting || !self.no_lights || self.tab == Tab::Lighting);
        let row = bar.shrink(8.0);
        let state = update::get(&self.update);
        let news = if state == Update::Installing { tr(l, "Lädt", "Loading") } else { "Update" };
        let there = matches!(state, Update::Available(_) | Update::Installing);
        let mut news_w = if there { ui::news_width(ui, news) + 8.0 } else { 0.0 };
        let fresh = match self.new_drivers() {
            _ if self.tab == Tab::Drivers => 0, // there they are
            _ if self.demo => 2,
            n => n,
        };
        let drivers = match fresh {
            1 => tr(l, "Neuer Treiber", "New driver").to_string(),
            n => format!("{n} {}", tr(l, "neue Treiber", "new drivers")),
        };
        let mut drivers_w = if fresh > 0 { ui::news_width(ui, &drivers) + 8.0 } else { 0.0 };
        // Narrow window: first the tabs get closer together, then the name goes.
        let width = |ui: &mut Ui, pad: f32| {
            ui.spacing_mut().button_padding.x = pad;
            ui::seg_width(ui, tabs.iter().map(|t| t.1), true)
        };
        let place = |ui: &mut Ui, x: f32, w: f32, add: &mut dyn FnMut(&mut Ui)| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, row.top()), vec2(w, 40.0))), |ui| add(ui));
        };
        let right = row.right() - 96.0;
        let tw = ui.scope(|ui| width(ui, 12.0)).inner;
        // No room for both hints even with the tabs close together: the update comes first.
        if there && fresh > 0 && right - row.left() - news_w - drivers_w < tw - 16.0 * tabs.len() as f32 {
            drivers_w = 0.0;
        }
        let update_w = news_w;
        news_w += drivers_w;
        let space = right - row.left() - news_w;
        let pad = 12.0 - ((tw - space) / (2.0 * tabs.len() as f32)).clamp(0.0, 8.0);
        let tw = ui.scope(|ui| width(ui, pad)).inner;
        if space - tw > 104.0 {
            ui.painter().text(row.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, "Prismglas", FontId::new(18.0, FontFamily::Name(ui::SEMIBOLD.into())), ui::text());
        }
        place(ui, right - tw, tw, &mut |ui| {
            ui.spacing_mut().button_padding.x = pad;
            ui::segmented(ui, &mut self.tab, &tabs, true);
        });
        place(ui, right - tw - news_w, news_w.max(8.0), &mut |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui.push_id("drivers", |ui| ui::news_pill(ui, drivers_w > 0.0, ui::Icon::Chip, &drivers)).inner {
                    self.tab = Tab::Drivers;
                }
                if update_w > 0.0 {
                    self.update_ask |= ui.push_id("update", |ui| ui::news_pill(ui, there, ui::Icon::Download, news)).inner && state != Update::Installing;
                }
            });
        });
        place(ui, row.right() - 88.0, 40.0, &mut |ui| {
            if ui::cat_button(ui, tr(l, "Prismglas auf GitHub", "Prismglas on GitHub")) {
                pages::open_url(&format!("https://github.com/{}", crate::update::REPO));
            }
        });
        let mut flipped = false;
        place(ui, row.right() - 40.0, 40.0, &mut |ui| flipped = ui::theme_button(ui, &mut self.light, tr(l, "Helles Design", "Light mode")));
        if flipped {
            self.save_prefs();
        }
    }

    /// Card with ONE sentence and at most one button; shows the progress / failure of the background job instead.
    fn setup_card(&mut self, ui: &mut Ui, verb: &'static str, sentence: &str, button: &str) {
        let (l, job) = (self.lang, fansvc::job(&self.fan_job));
        let mut go = false;
        card(ui, |ui| match job {
            fansvc::Job::Running => {
                ui.label(tr(l, "Die Einrichtung läuft, bitte kurz warten", "Setting up, one moment please"));
            }
            _ => {
                ui.label(sentence);
                match &job {
                    fansvc::Job::Declined => _ = ui.label(dim(tr(l, "Abgebrochen, es wurde nichts verändert", "Cancelled, nothing was changed"))),
                    fansvc::Job::NoExe => _ = ui.colored_label(ui::err(), tr(l, "prismglas-fansvc.exe fehlt neben der App", "prismglas-fansvc.exe is missing next to the app")),
                    fansvc::Job::Failed(_) => {
                        ui.colored_label(ui::err(), tr(l, "Das hat nicht geklappt, Einzelheiten stehen in", "That did not work, details are in"));
                        ui.label(dim(&fansvc::install_log().display().to_string()));
                    }
                    _ => {}
                }
                go = ui::pill_button(ui, button, true, 0.0).clicked();
            }
        });
        if go {
            let ctx = ui.ctx().clone();
            self.run_setup(&ctx, verb);
        }
    }

    fn tab_fans(&mut self, ui: &mut Ui) {
        use fans::BackendStatus as B;
        let l = self.lang;
        let Some(snap) = self.fan_snap.clone() else {
            for n in [2, 6, 4] {
                ui::skeleton_card(ui, n);
                ui.add_space(4.0);
            }
            return;
        };
        let footer = matches!(snap.status, B::Running | B::Unsupported | B::Starting) && fansvc::service_installed() && fansvc::job(&self.fan_job) != fansvc::Job::Running;
        match snap.status {
            B::NoDriver => {
                let mut get = false;
                card(ui, |ui| {
                    ui.label(tr(l, "Für die Lüftersteuerung fehlt der Treiber PawnIO", "Fan control needs the PawnIO driver"));
                    get = ui::pill_button(ui, tr(l, "Treiber holen", "Get the driver"), true, 0.0).clicked();
                });
                if get {
                    let _ = std::process::Command::new("explorer").arg("https://pawnio.eu").spawn();
                }
            }
            B::NotInstalled => self.setup_card(ui, "install", tr(l, "Windows fragt einmal nach Administratorrechten", "Windows asks once for administrator rights"), tr(l, "Lüftersteuerung einrichten", "Set up fan control")),
            B::Starting => card(ui, |ui| match &snap.error {
                Some((de, en)) => _ = ui.colored_label(ui::err(), if l == Lang::De { de } else { en }),
                None => {
                    ui.label(dim(tr(l, "Die Lüftersteuerung startet", "Fan control is starting")));
                    let w = ui.available_width();
                    ui::skeleton(ui, vec2(w, 88.0), 12.0);
                }
            }),
            B::Unsupported => card(ui, |ui| {
                ui.label(tr(l, "Dieses Mainboard wird für die Lüftersteuerung nicht unterstützt, die Lüfter laufen wie vom BIOS vorgesehen", "This mainboard is not supported for fan control, the fans keep running as the BIOS sets them"));
            }),
            B::Running => {
                if snap.version.as_deref().is_some_and(|v| prismglas_fan::proto::older(v, prismglas_fan::VERSION)) {
                    self.setup_card(ui, "install", tr(l, "Der Lüfterdienst ist älter als die App", "The fan service is older than the app"), tr(l, "Aktualisieren", "Update"));
                    ui.add_space(4.0);
                }
                self.fan_running(ui, &snap);
            }
        }
        if footer {
            ui.add_space(4.0);
            let mut rm = false;
            ui.horizontal(|ui| rm = ui::pill_button(ui, tr(l, "Lüftersteuerung entfernen", "Remove fan control"), false, 0.0).clicked());
            if rm {
                let ctx = ui.ctx().clone();
                self.run_setup(&ctx, "uninstall");
            }
        }
    }

    /// CPU temperature of the last five minutes and what it means.
    fn temperature_card(&self, ui: &mut Ui) {
        let l = self.lang;
        let Some(snap) = self.fan_snap.as_ref().filter(|s| s.status == fans::BackendStatus::Running) else { return };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(if self.fan.gpu { tr(l, "Wärmste Temperatur", "Warmest temperature") } else { tr(l, "CPU-Temperatur", "CPU temperature") });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(t) = snap.temp {
                        ui.heading(format!("{t:.0} °C"));
                    }
                });
            });
            let Some((lo, hi)) = self.history.temp_range() else {
                ui.label(dim(tr(l, "Keine Temperatur verfügbar", "No temperature available")));
                return;
            };
            ui.label(dim(&format!("{} {lo:.0} {} {hi:.0} °C. {}", tr(l, "Letzte 5 Minuten:", "Last 5 minutes:"), tr(l, "bis", "to"), advice(l, hi, self.fan.preset))));
            ui::history(ui, &self.history.temps(), (20.0, 100.0), "°C", History::SPAN.as_secs_f32(), tr(l, "jetzt", "now"));
        });
    }

    fn fan_chart(&self, ui: &mut Ui, id: &str) {
        let v = self.history.series(|_, f| f.iter().find(|x| x.0 == id).map(|x| x.1 as f32));
        let top = v.iter().map(|x| x.1).fold(1000.0, f32::max);
        ui::history(ui, &v, (0.0, (top / 500.0).ceil() * 500.0), tr(self.lang, "U/min", "rpm"), History::SPAN.as_secs_f32(), tr(self.lang, "jetzt", "now"));
    }

    /// Mode selection, readings, and (in "Custom curve") one editable curve per fan.
    fn fan_running(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            let items = [
                (Preset::Off, tr(l, "BIOS", "BIOS")),
                (Preset::Quiet, tr(l, "Leise", "Quiet")),
                (Preset::Normal, "Normal"),
                (Preset::Full, tr(l, "Volle Leistung", "Full power")),
                (Preset::Custom, tr(l, "Eigene Kurve", "Custom curve")),
            ];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let w = ((ui.available_width() - 32.0) / 5.0).floor();
                for (p, name) in items {
                    let sel = self.fan.preset == p;
                    let r = ui::tile(ui, vec2(w, 88.0), 12.0, sel, |pt, r| mode_picture(pt, r, p, name, sel));
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, name));
                    if r.clicked() && !sel {
                        self.fan.preset = p;
                        ch = true;
                    }
                }
            });
            // Full power is flat and the BIOS has its own curve: nothing to step there.
            if !matches!(self.fan.preset, Preset::Off | Preset::Full) {
                ui.horizontal(|ui| {
                    ui.label(dim(tr(l, "Stufen halten die Drehzahl, kurze Spitzen ändern nichts", "Steps hold the speed, short spikes change nothing")));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ch |= ui::toggle_end(ui, tr(l, "Stufen", "Steps"), &mut self.fan.steps));
                });
                if has_nvidia() {
                    ui.horizontal(|ui| {
                        ui.label(dim(tr(l, "Die Lüfter folgen der wärmeren von Prozessor und Grafikkarte", "The fans follow the warmer of processor and graphics card")));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ch |= ui::toggle_end(ui, tr(l, "Grafikkarte mitzählen", "Include graphics card"), &mut self.fan.gpu));
                    });
                }
            }
            if let Some(range) = self.history.temp_range() {
                let best = best_curve(range);
                let on = self.fan.preset == Preset::Custom && snap.fans.iter().all(|f| self.fan.active_curve(&f.id) == best);
                ui.horizontal(|ui| {
                    if ui::pill_button(ui, tr(l, "Beste Kurve für diesen PC", "Best curve for this PC"), true, 0.0).clicked() {
                        for id in snap.fans.iter().map(|f| f.id.as_str()).chain([fans::ALL]) {
                            self.fan.set_curve(id, best);
                        }
                        (self.fan.preset, self.fan.steps, self.fan.gpu) = (Preset::Custom, true, has_nvidia());
                        ch = true;
                    }
                    if on {
                        ui::icon(ui, ui::Icon::Check, ui::OK);
                    }
                    ui.label(dim(&format!("{} {} °C, {} 88 °C", tr(l, "Leise bis", "Quiet up to"), best[1].0, tr(l, "volle Kraft ab", "full power from"))));
                });
            }
            if let Some(e) = self.fan_err.as_deref().or(snap.error.as_ref().map(|(de, en)| if l == Lang::De { de.as_str() } else { en.as_str() })) {
                ui.colored_label(ui::err(), e);
            }
        });
        ui.add_space(4.0);
        self.temperature_card(ui);
        ui.add_space(4.0);
        if snap.fans.is_empty() {
            card(ui, |ui| ui.label(dim(tr(l, "Es dreht sich noch kein Lüfter, es gibt nichts zu steuern", "No fan is turning yet, there is nothing to control"))));
        } else if self.fan.preset != Preset::Custom {
            if self.fan.preset != Preset::Off {
                card(ui, |ui| {
                    ui.heading(tr(l, "Lüfterkurve", "Fan curve"));
                    ui::curve_plot(ui, &mut fans::preset_curve(self.fan.preset), false, self.fan.steps && self.fan.preset != Preset::Full, snap.temp, self.history.temp_range());
                });
                ui.add_space(4.0);
            }
            ui::flow(ui, snap.fans.len(), |ui, i| {
                card(ui, |ui| {
                    fan_head(ui, l, &snap.fans[i]);
                    self.fan_chart(ui, &snap.fans[i].id);
                });
            });
        } else {
            let mut apply_all = None;
            ui::flow(ui, snap.fans.len(), |ui, i| {
                let f = &snap.fans[i];
                let mut curve = self.fan.active_curve(&f.id);
                let (mut changed, mut reset, mut all) = (false, false, false);
                card(ui, |ui| {
                    fan_head(ui, l, f);
                    changed = ui::curve_plot(ui, &mut curve, true, self.fan.steps, snap.temp, self.history.temp_range());
                    self.fan_chart(ui, &f.id);
                    ui.horizontal(|ui| {
                        reset = ui::pill_button(ui, tr(l, "Zurücksetzen", "Reset"), false, 0.0).clicked();
                        all = ui::pill_button(ui, tr(l, "Auf alle Lüfter anwenden", "Apply to all fans"), false, 0.0).clicked();
                    });
                });
                if reset {
                    curve = fans::preset_curve(Preset::Normal);
                }
                if changed || reset {
                    self.fan.set_curve(&f.id, curve);
                    ch = true;
                }
                if all {
                    apply_all = Some(curve);
                }
            });
            if let Some(c) = apply_all {
                for id in snap.fans.iter().map(|f| f.id.as_str()).chain([fans::ALL]) {
                    self.fan.set_curve(id, c);
                }
                ch = true;
            }
        }
        if ch {
            self.fan_err = None;
            self.fan_d.poke();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker();
        if self.glass_d.due(&ctx) {
            self.flush_glass();
        }
        if self.rgb_d.due(&ctx) {
            self.flush_rgb();
        }
        if self.fan_d.due(&ctx) {
            self.flush_fans();
        }
        self.poll_fans(&ctx);
        self.poll_sys(&ctx);
        if self.tab == Tab::Lighting && matches!(self.status, RgbStatus::Idle) {
            self.start_rgb(&ctx);
        }
        ui::theme(&ctx, self.light);
        let fill = ui::bg(self.acrylic);
        egui::CentralPanel::default().frame(Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(24, 16))).show(ui, |ui| {
            // Full screen: lines and pictures do not stretch without end.
            let all = ui.max_rect();
            let page = Rect::from_center_size(all.center(), vec2(all.width().min(1440.0), all.height()));
            ui.scope_builder(egui::UiBuilder::new().max_rect(page), |ui| {
            let tab = self.tab;
            egui::ScrollArea::vertical().id_salt(tab as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(BAR_H + 8.0);
                if let Some(e) = self.err.clone() {
                    ui.colored_label(ui::err(), format!("{} {e}", tr(self.lang, "Speichern fehlgeschlagen:", "Could not save:")));
                }
                ui::enter(ui, "tab", tab as u64, |ui| {
                    ui.push_id(tab as u8, |ui| match tab {
                        Tab::Overview => self.tab_center(ui),
                        Tab::Glass => self.tab_glas(ui),
                        Tab::Lighting => self.tab_licht(ui),
                        Tab::Fans => self.tab_fans(ui),
                        Tab::Drivers => self.tab_drivers(ui),
                        Tab::Settings => self.tab_settings(ui),
                    });
                });
            });
            self.top_bar(ui, Rect::from_min_size(page.min, vec2(page.width(), BAR_H)));
            });
        });
        self.windows(&ctx);
    }

    /// Transparent window: the acrylic behind it must shine through.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

impl Drop for App {
    /// Pending debounced changes must not get lost when the window closes (the worker joins in its own Drop).
    fn drop(&mut self) {
        if self.glass_d.0.is_some() {
            self.flush_glass();
        }
        if self.rgb_d.0.is_some() {
            self.flush_rgb();
        } else if self.blink.is_some() {
            self.send_lights();
        }
        if self.fan_d.0.is_some() {
            self.flush_fans();
        }
    }
}

/// Window icon: 64x64 RGBA of `assets/logo.png`.
pub const ICON: &[u8] = include_bytes!("../../assets/icon64.rgba");

#[cfg(test)]
mod tests {
    use super::{light::hue, *};

    #[test]
    fn best_curve_rises_and_ends_full() {
        for t in [(20.0, 30.0), (38.0, 62.0), (70.0, 95.0)] {
            let c = best_curve(t);
            assert!(c.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1), "{c:?}");
            assert_eq!(fans::curve_percent(&c, 90.0), 100);
        }
    }

    #[test]
    fn icon_and_hue() {
        assert_eq!((ICON.len(), ICON[3], ICON[(32 * 64 + 32) * 4 + 3], ICON[(40 * 64 + 20) * 4 + 3]), (64 * 64 * 4, 0, 0, 255), "only the letter: corner and its hole clear, the blade opaque");
        assert_eq!(hue(0.0), Color32::from_rgb(255, 0, 0));
        assert_eq!(hue(1.0 / 3.0), Color32::from_rgb(0, 255, 0));
    }

    #[test]
    fn rrect_grad_mesh_is_valid() {
        let egui::Shape::Mesh(m) = ui::rrect_grad(Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0)), 12.0, 5, |_, _| Color32::WHITE) else { panic!("mesh") };
        assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
        assert_eq!(m.vertices.len(), 14 * 5);
    }

    #[test]
    fn debounce_waits_then_fires() {
        let ctx = egui::Context::default();
        let mut d = Debounce::default();
        assert!(!d.due(&ctx));
        d.poke();
        assert!(!d.due(&ctx));
        std::thread::sleep(Duration::from_millis(170));
        assert!(d.due(&ctx) && !d.due(&ctx));
    }

    /// Clicks through the Lighting tab without a window: pick a connector, blink, place it, color it; then "Everything".
    #[test]
    fn lighting_by_mouse() {
        use crate::config::Place;
        const FRONT: &str = "front fans";
        let dir = std::env::temp_dir().join(format!("prismglas-click-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = |n: &str| dir.join(n);
        let paths = Paths { config: f("config.txt"), rgb: f("lights.txt"), fans: f("fans.json"), openrgb: f("x"), prefs: f("app.txt"), battery: f("b"), logs: f("l") };
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), paths, Tab::Lighting, None, true);
        assert!(app.lang == Lang::En);
        let mut frame = eframe::Frame::_new_kittest();
        // Widget ids settle in the first frames; a click is press and release in frames of their own.
        let mut run = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(924.0, 2000.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            out.textures_delta.clear();
            out.shapes
        };
        for _ in 0..3 {
            run(&mut app, vec![]);
        }
        // Middle of the lowest text that reads `text`, where it is right now.
        let find = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            }).last().unwrap_or_else(|| panic!("{text} is not there"))
        };
        let press = |app: &mut App, run: &mut dyn FnMut(&mut App, Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape>, at: egui::Pos2| {
            let b = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [vec![], vec![egui::Event::PointerMoved(at)], vec![b(true)], vec![b(false)], vec![]] {
                run(app, e);
            }
        };
        let mut click = |app: &mut App, text: &str| {
            let shapes = run(app, vec![]);
            let at = match text {
                FRONT => pos2(24.0 + 16.0 + 346.0, find(&shapes, "What do you want to light?").y + 22.0 + 174.0),
                _ => find(&shapes, text),
            };
            press(app, &mut run, at);
        };
        click(&mut app, "D_LED1");
        assert_eq!(app.sel_zone.as_deref(), Some("D_LED1"));
        click(&mut app, "Where is it? Let it blink");
        assert!(app.blink.is_some(), "blinks");
        // The front fans in the picture: they sit left of the list, at its right end and half way down.
        click(&mut app, FRONT);
        assert!(app.blink.is_none());
        let key = "B760 GAMING X DDR4";
        assert_eq!(app.rgb.device(key).unwrap().zone("D_LED1").unwrap().place, Some(Place::Front));
        click(&mut app, "Rainbow");
        let d = app.rgb.device(key).unwrap().clone();
        assert_eq!((d.light_of("D_LED1").kind, d.light_of("LED_C1").kind), (Kind::Rainbow, Kind::Static), "only this connector");
        // The keyboard next: one click paints a key, the same again erases it.
        click(&mut app, "Demo Keyboard");
        click(&mut app, "Own picture");
        click(&mut app, "Clear");
        let led = |app: &App, name: &str| {
            let i = prismglas_rgb::keyboard::KEYS.iter().position(|k| k.name == name).unwrap();
            app.rgb.device("Demo Keyboard").unwrap().keys[i]
        };
        assert_eq!(led(&app, "Tab"), [0; 3]);
        click(&mut app, "Tab");
        assert_eq!((led(&app, "Tab"), led(&app, "Q")), (app.rgb.device("Demo Keyboard").unwrap().light.color, [0; 3]));
        click(&mut app, "Tab");
        assert_eq!(led(&app, "Tab"), [0; 3]);
        click(&mut app, "Heart");
        assert_eq!(led(&app, "Tab"), [0; 3]);
        assert_ne!(led(&app, "R"), [0; 3]);
        // Its side light has a look of its own, until it goes with the keys again.
        let side = |app: &App| app.rgb.device("Demo Keyboard").unwrap().zone(prismglas_rgb::keyboard::EDGE).and_then(|z| z.own).map(|l| l.kind);
        assert_eq!(side(&app), None);
        click(&mut app, "Wave");
        click(&mut app, "Solid");
        assert_eq!((side(&app), app.rgb.device("Demo Keyboard").unwrap().light.kind), (Some(Kind::Rainbow), Kind::Static), "the keys leave it alone");
        click(&mut app, "Like the keys");
        assert_eq!(side(&app), None);
        click(&mut app, "B760 GAMING X DDR4");
        click(&mut app, "Everything");
        assert_eq!(app.sel_zone, None);
        click(&mut app, "Off");
        let d = app.rgb.device(key).unwrap().clone();
        assert_eq!((d.light.kind, d.light_of("D_LED1").kind), (Kind::Off, Kind::Off), "everything means everything");
        app.flush_rgb();
        assert_eq!(config::load_rgb(&f("lights.txt")), Some(app.rgb.clone()));
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Control center without a window: drag a tile name below another, switch one off, flip the theme.
    #[test]
    fn center_by_mouse() {
        use crate::config::{Prefs, Widget};
        let dir = std::env::temp_dir().join(format!("prismglas-center-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = |n: &str| dir.join(n);
        std::fs::write(f("app.txt"), "widgets=profiles,temp,cpu\n").unwrap();
        let paths = Paths { config: f("config.txt"), rgb: f("lights.txt"), fans: f("fans.json"), openrgb: f("x"), prefs: f("app.txt"), battery: f("b"), logs: f("l") };
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), paths, Tab::Overview, None, true);
        app.editing = true;
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(940.0, 900.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            out.textures_delta.clear();
            out.shapes
        };
        let find = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
        };
        for _ in 0..30 {
            run(&mut app, vec![]);
        }
        std::thread::sleep(Duration::from_millis(250)); // the pop-in is over
        let shapes = run(&mut app, vec![]);
        let (from, to) = (find(&shapes, "Profiles").expect("row"), find(&shapes, "Processor").expect("row"));
        let b = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mv = egui::Event::PointerMoved;
        for e in [vec![mv(from)], vec![b(from, true)], vec![mv(from + vec2(0.0, 20.0))], vec![mv(to)], vec![mv(to)], vec![b(to, false)], vec![]] {
            run(&mut app, e);
        }
        assert_eq!(app.widgets, [Widget::Temp, Widget::Cpu, Widget::Profiles]);
        assert_eq!(Prefs::load(&f("app.txt")).widgets, app.widgets, "saved at once");
        let at = pos2(888.0, 44.0);
        for e in [vec![mv(at)], vec![b(at, true)], vec![b(at, false)], vec![]] {
            run(&mut app, e);
        }
        assert!(app.light && Prefs::load(&f("app.txt")).light);
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
