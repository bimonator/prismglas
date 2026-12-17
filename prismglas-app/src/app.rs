//! The window: tab bar + six tabs. Immediate mode, repaints only on input or new readings.

mod light;
mod pages;

use crate::config::{self, alpha_to_pct, pct_to_alpha, Glass, Kind, Layer, Look, Mode, RgbState};
use crate::fans::{self, FanState, FanWorker, Preset, Snapshot};
use crate::{fansvc, lightsetup};
use crate::rgbwork::{sort_devices, Msg, Worker};
use crate::gpu::{self, Gpu, GpuState};
use crate::sysinfo::{Search, SearchState, Snap, SysWorker};
use crate::ui::{self, card, dim, muted};
use crate::update::{Update, UpdateState};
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
    Glas,
    Licht,
    Fans,
    Drivers,
    Settings,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s {
            "overview" => Tab::Overview,
            "glas" => Tab::Glas,
            "licht" => Tab::Licht,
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
    drivers: Option<(prismglas_sys::drivers::Board, Vec<prismglas_sys::drivers::Driver>)>,
    driver_search: SearchState,
    /// Offered drivers the user switched off.
    driver_skip: HashSet<String>,
    gpu: GpuState,
    update: UpdateState,
    /// "Later" was clicked in the pop-up.
    update_later: bool,
    /// Look for a new version when the app opens.
    updates: bool,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Area {
    Taskbar,
    Start,
    Search,
    Settings,
    Explorer,
}

/// 160x96 schematic of a Windows desktop: all of it quiet grey, only the part this card changes is outlined in the
/// accent (grey while the card is off) and filled the way the chosen look renders (original = solid, clear = none, glass = tint).
fn schematic(ui: &mut Ui, area: Area, l: &Layer, on: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(160.0, 96.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12, ui::w(10));
    p.rect_stroke(rect, 12, Stroke::new(1.0, ui::w(23)), StrokeKind::Inside);
    let sq = |p: &Painter, x: f32, y: f32, s: f32, a: u8| p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(s, s)), 2, ui::w(a));
    let boxed = |p: &Painter, r: Rect, a: u8| {
        p.rect_filled(r, 4, ui::w(a));
        p.rect_stroke(r, 4, Stroke::new(1.0, ui::w(26)), StrokeKind::Inside);
    };
    let (x0, y0) = (rect.left(), rect.top());
    for y in [8.0, 24.0] {
        sq(&p, x0 + 8.0, y0 + y, 8.0, 20); // desktop icons
    }
    let bar = Rect::from_min_max(pos2(x0 + 4.0, rect.bottom() - 16.0), pos2(rect.right() - 4.0, rect.bottom() - 4.0));
    let apps = |p: &Painter, a: u8| {
        for i in 0..5 {
            sq(p, bar.center().x - 28.0 + 12.0 * i as f32, bar.center().y - 4.0, 8.0, a);
        }
    };
    // The highlighted surface: fill like the look, accent outline.
    let hl = |p: &Painter, r: Rect| {
        match l.mode {
            Mode::Default => _ = p.rect_filled(r, 4, Color32::from_rgb(24, 24, 28)),
            Mode::Clear => {}
            Mode::Acrylic | Mode::Blur => _ = p.rect_filled(r, 4, Color32::from_rgba_unmultiplied(l.rgb[0], l.rgb[1], l.rgb[2], l.alpha)),
        }
        p.rect_stroke(r, 4, Stroke::new(2.0, if on { ui::ACCENT } else { ui::w(40) }), StrokeKind::Inside);
    };
    let panel = |w: f32, h: f32| Rect::from_min_size(pos2(rect.center().x - w / 2.0, bar.top() - 4.0 - h), vec2(w, h));
    let cell = |r: Rect, x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(r.min + vec2(x, y), vec2(w, h));
    if area == Area::Taskbar {
        hl(&p, bar);
        apps(&p, 70);
        return;
    }
    boxed(&p, bar, 14);
    apps(&p, 30);
    match area {
        Area::Start => {
            let r = panel(72.0, 56.0);
            hl(&p, r);
            boxed(&p, cell(r, 8.0, 8.0, 56.0, 8.0), 30);
            for (cx, cy) in (0..8).map(|i| (i % 4, i / 4)) {
                sq(&p, r.left() + 8.0 + 16.0 * cx as f32, r.top() + 24.0 + 16.0 * cy as f32, 8.0, 50);
            }
        }
        Area::Search => {
            let r = panel(112.0, 64.0);
            hl(&p, r);
            boxed(&p, cell(r, 8.0, 8.0, 96.0, 8.0), 30);
            p.rect_filled(cell(r, 12.0, 10.0, 1.0, 4.0), 0, ui::w(90)); // text caret
            for i in 0..3 {
                p.rect_filled(cell(r, 8.0, 24.0 + 12.0 * i as f32, 40.0, 8.0), 2, ui::w(if i == 0 { 50 } else { 30 }));
            }
            boxed(&p, cell(r, 56.0, 24.0, 48.0, 32.0), 20);
        }
        Area::Explorer => {
            let r = panel(120.0, 64.0);
            boxed(&p, r, 20);
            hl(&p, cell(r, 0.0, 0.0, 120.0, 20.0));
            boxed(&p, cell(r, 8.0, 6.0, 64.0, 8.0), 30);
            for i in 0..3 {
                p.rect_filled(cell(r, 8.0, 26.0 + 12.0 * i as f32, 20.0, 8.0), 2, ui::w(30));
                p.rect_filled(cell(r, 36.0, 26.0 + 12.0 * i as f32, 76.0, 8.0), 2, ui::w(30));
            }
        }
        _ => {
            let r = panel(120.0, 64.0);
            hl(&p, r);
            for i in 0..4 {
                p.rect_filled(cell(r, 8.0, 8.0 + 12.0 * i as f32, 28.0, 8.0), 2, ui::w(if i == 0 { 50 } else { 30 }));
            }
            boxed(&p, cell(r, 44.0, 8.0, 68.0, 20.0), 20);
            boxed(&p, cell(r, 44.0, 36.0, 68.0, 20.0), 20);
        }
    }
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

/// One glass card: schematic at the left, beside it title, one-line explanation, switch, mode selector, strength + color.
/// `enabled` greys out the card controls; `toggle` draws the switch (label after it). True on any change.
#[allow(clippy::too_many_arguments)]
fn layer_card(ui: &mut Ui, lang: Lang, area: Area, title: &str, desc: &str, shown: &Layer, l: &mut Layer, enabled: bool, toggle: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut ch = false;
    card(ui, |ui| {
        ui.horizontal_top(|ui| {
            schematic(ui, area, shown, enabled);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.heading(title);
                ui.label(dim(desc));
                ui.horizontal(|ui| ch |= toggle(ui));
                ui.add_enabled_ui(enabled, |ui| {
                    let mut m = if l.mode == Mode::Blur { Mode::Acrylic } else { l.mode };
                    let items = [
                        (Mode::Default, tr(lang, "Aus (Original)", "Off (original)")),
                        (Mode::Clear, tr(lang, "Klar (durchsichtig)", "Clear (see-through)")),
                        (Mode::Acrylic, tr(lang, "Glas (Acryl)", "Glass (acrylic)")),
                    ];
                    if ui::segmented(ui, &mut m, &items, false) {
                        l.mode = m;
                        ch = true;
                    }
                });
                ui.add_enabled_ui(enabled && matches!(l.mode, Mode::Acrylic | Mode::Blur), |ui| {
                    ui.horizontal(|ui| {
                        row_label(ui, tr(lang, "Stärke", "Strength"));
                        let mut pct = alpha_to_pct(l.alpha);
                        if ui::slider(ui, &mut pct, SLIDER_W).changed() {
                            l.alpha = pct_to_alpha(pct);
                            ch = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        row_label(ui, tr(lang, "Farbe", "Color"));
                        ch |= color_row(ui, &mut l.rgb);
                    });
                });
            });
        });
    });
    ch
}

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

/// "fan3" -> "Lüfter 3" / "Fan 3".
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

/// Speed and duty of one fan, right-aligned (use inside a right-to-left layout): duty first = rightmost.
fn fan_values(ui: &mut Ui, l: Lang, f: &fans::FanStatus) {
    let pct = f.percent.map_or_else(|| "BIOS".to_string(), |p| format!("{p} %"));
    let rpm = f.rpm.map_or_else(|| "-".to_string(), |v| format!("{v} {}", tr(l, "U/min", "rpm")));
    for (w, text) in [(56.0, pct), (112.0, rpm)] {
        let (rect, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
        ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &text, 14.0, ui::TEXT);
    }
}

fn open_folder(p: &std::path::Path) {
    let _ = std::fs::create_dir_all(p);
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths, tab: Tab, lang: Option<Lang>, demo: bool) -> App {
        ui::setup(&cc.egui_ctx);
        let acrylic = ui::enable_backdrop(cc);
        let prefs = config::Prefs::load(&paths.prefs);
        let app = App {
            tab,
            lang: lang.unwrap_or(if prefs.german { Lang::De } else { Lang::En }),
            updates: prefs.updates,
            gpu: Arc::new(Mutex::new(Gpu::Unknown)),
            update: Arc::new(Mutex::new(Update::Unknown)),
            update_later: false,
            driver_search: Arc::new(Mutex::new(Search::Idle)),
            driver_skip: HashSet::new(),
            drivers: None,
            sys_worker: None,
            sys: None,
            keys: Vec::new(),
            sel_dev: 0,
            sel_zone: None,
            blink: None,
            rgb_dirty: HashSet::new(),
            history: History::default(),
            glass: config::load_glass(&paths.config),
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
        if app.updates && !app.demo {
            app.check_update(&cc.egui_ctx);
            let _ = std::fs::remove_file(gpu::file(&app.paths.logs.join("update"))); // 1 GB, left if the window was closed while downloading
            app.check_gpu(&cc.egui_ctx);
        }
        app
    }

    fn flush_glass(&mut self) {
        self.err = config::save_glass(&self.paths.config, &self.glass).err().map(|e| format!("{}: {e}", self.paths.config.display()));
    }

    fn flush_rgb(&mut self) {
        self.err = config::save_rgb(&self.paths.rgb, &self.rgb).err().map(|e| format!("{}: {e}", self.paths.rgb.display()));
        self.send_lights();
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
        if self.tab != Tab::Overview {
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
            let d = |i, n: &str, k: &str| Device { index: i, name: n.into(), kind: k.into(), native_modes: vec![], zone_modes: true };
            let z = |i, n: &str, min, max| ZoneInfo { index: i, name: n.into(), kind: "linear".into(), leds_min: min, leds_max: max, leds_count: 0 };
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
        self.devices = sort_devices(d);
        self.keys = self.devices.iter().map(|d| keys[&d.index].clone()).collect();
        self.sel_dev = self.devices.first().map_or(0, |d| d.index);
        self.status = RgbStatus::Ready;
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

    /// Title left, floating pill tab bar right.
    fn top_bar(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let tabs = [
            (Tab::Overview, tr(l, "Überblick", "Overview")),
            (Tab::Glas, tr(l, "Glas", "Glass")),
            (Tab::Licht, tr(l, "Beleuchtung", "Lighting")),
            (Tab::Fans, tr(l, "Lüfter", "Fans")),
            (Tab::Drivers, tr(l, "Treiber", "Drivers")),
            (Tab::Settings, tr(l, "Einstellungen", "Settings")),
        ];
        let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 40.0));
        ui.allocate_rect(row, Sense::hover());
        ui.painter().text(row.left_center(), Align2::LEFT_CENTER, "Prismglas", FontId::new(18.0, FontFamily::Name(ui::SEMIBOLD.into())), ui::TEXT);
        let tw = ui::seg_width(ui, tabs.iter().map(|t| t.1), true);
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(row.right() - tw, row.top()), vec2(tw, 40.0))), |ui| {
            ui::segmented(ui, &mut self.tab, &tabs, true);
        });
    }

    fn tab_glas(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let mut ch = false;
        let cur = Look::detect(&self.glass);
        card(ui, |ui| {
            ui.heading(tr(l, "Alles auf einmal", "Everything at once"));
            ui.label(dim(tr(l, "Taskleiste, Startmenü mit Suche, Einstellungen und Explorer mit einem Klick", "Taskbar, Start menu with search, Settings and File Explorer in one click")));
            let gap = 8.0;
            let w = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for look in Look::ALL {
                    let (title, desc) = match look {
                        Look::Original => (tr(l, "Original", "Original"), tr(l, "Wie Windows es liefert", "As Windows ships it")),
                        Look::Clear => (tr(l, "Klar", "Clear"), tr(l, "Taskleiste durchsichtig, der Rest leichtes Glas", "See-through taskbar, the rest light glass")),
                        Look::Glass => (tr(l, "Glas", "Glass"), tr(l, "Überall Acryl, Text bleibt gut lesbar", "Acrylic everywhere, text stays readable")),
                    };
                    let r = ui::tile(ui, vec2(w, 88.0), 12.0, cur == Some(look), |p, r| {
                        let col = if cur == Some(look) { ui::TEXT } else { ui::TEXT2 };
                        p.text(r.left_top() + vec2(16.0, 16.0), Align2::LEFT_TOP, title, FontId::new(16.0, FontFamily::Name(ui::SEMIBOLD.into())), ui::TEXT);
                        let g = p.layout(desc.to_string(), FontId::proportional(13.0), col, r.width() - 32.0);
                        p.galley(r.left_top() + vec2(16.0, 40.0), g, col);
                    });
                    if r.clicked() && cur != Some(look) {
                        look.apply(&mut self.glass);
                        ch = true;
                    }
                }
            });
        });
        ui.add_space(4.0);
        let g = &mut self.glass;
        ch |= layer_card(ui, l, Area::Taskbar, tr(l, "Taskleiste", "Taskbar"), tr(l, "Die Leiste mit deinen App-Symbolen, auf allen Monitoren", "The bar with your app icons, on every monitor"), &g.taskbar.clone(), &mut g.taskbar, true, |ui| {
            ui::toggle_end(ui, tr(l, "Trennlinie oben anzeigen", "Show the line on top"), &mut g.line)
        });
        ui.add_space(4.0);
        ch |= layer_card(ui, l, Area::Start, tr(l, "Startmenü", "Start menu"), tr(l, "Öffnet sich mit der Windows-Taste", "Opens with the Windows key"), &g.start.clone(), &mut g.start, g.start_on, |ui| {
            ui::toggle_end(ui, tr(l, "Startmenü und Suche überhaupt verändern", "Change Start menu and search at all"), &mut g.start_on)
        });
        ui.add_space(4.0);
        let shown = if g.search_follows { g.start } else { g.search };
        let (on, enabled) = (g.start_on, g.start_on && !g.search_follows);
        let mut flipped = false;
        let desc = tr(l, "Erscheint, sobald du im Startmenü tippst, oder mit Windows + S", "Appears as soon as you type in the Start menu, or with Windows + S");
        ch |= layer_card(ui, l, Area::Search, tr(l, "Suche", "Search"), desc, &shown, &mut g.search, enabled, |ui| {
            flipped = ui.add_enabled_ui(on, |ui| ui::toggle_end(ui, tr(l, "Suche folgt Startmenü", "Search follows Start menu"), &mut g.search_follows)).inner;
            flipped
        });
        if flipped {
            g.search = g.start; // unticking starts from the Start menu look
        }
        ui.add_space(4.0);
        // Without own keys the Settings window shows (and gets) the Start menu look; the first edit makes it its own.
        if g.settings_follows {
            g.settings = g.start;
        }
        let before = g.settings;
        let desc = tr(l, "Das Fenster Einstellungen, öffnet mit Windows + I", "The Settings window, opens with Windows + I");
        let on = g.settings_on;
        let mut sch = g.settings;
        let changed = layer_card(ui, l, Area::Settings, tr(l, "Windows-Einstellungen", "Windows Settings"), desc, &before, &mut sch, on, |ui| {
            ui::toggle_end(ui, tr(l, "Einstellungen verändern", "Change Settings window"), &mut g.settings_on)
        });
        if sch != before {
            g.settings = sch;
            g.settings_follows = false;
        }
        ch |= changed || g.settings_on != on;
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.horizontal_top(|ui| {
                // Windows decides strength and colour here, the picture only shows "glass" or "original".
                let look = Layer { mode: if g.explorer_on { Mode::Acrylic } else { Mode::Default }, rgb: [0, 0, 0], alpha: 64 };
                schematic(ui, Area::Explorer, &look, g.explorer_on);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.heading(tr(l, "Datei-Explorer", "File Explorer"));
                    ui.label(dim(tr(l, "Deine Ordnerfenster, öffnen mit Windows + E", "Your folder windows, open with Windows + E")));
                    ui.horizontal(|ui| ch |= ui::toggle_end(ui, tr(l, "Tab- und Adressleiste aus Glas", "Glass tab strip and address bar"), &mut g.explorer_on));
                    ui.label(dim(tr(l, "Die Dateiliste bleibt wie sie ist", "The file list stays as it is")));
                });
            });
        });
        if ch {
            self.glass_d.poke();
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
                    fansvc::Job::NoExe => _ = ui.colored_label(ui::ERR, tr(l, "prismglas-fansvc.exe fehlt neben der App", "prismglas-fansvc.exe is missing next to the app")),
                    fansvc::Job::Failed(_) => {
                        ui.colored_label(ui::ERR, tr(l, "Das hat nicht geklappt, Einzelheiten stehen in", "That did not work, details are in"));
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
            card(ui, |ui| ui.label(dim(tr(l, "Lüftersteuerung wird geprüft", "Checking fan control"))));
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
                Some((de, en)) => _ = ui.colored_label(ui::ERR, if l == Lang::De { de } else { en }),
                None => _ = ui.label(dim(tr(l, "Die Lüftersteuerung startet", "Fan control is starting"))),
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
                ui.heading(tr(l, "CPU-Temperatur", "CPU temperature"));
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
            ui.heading(tr(l, "Modus", "Mode"));
            let items = [
                (Preset::Off, tr(l, "BIOS (Standard)", "BIOS (default)")),
                (Preset::Quiet, tr(l, "Leise", "Quiet")),
                (Preset::Normal, "Normal"),
                (Preset::Full, tr(l, "Volle Leistung", "Full power")),
                (Preset::Custom, tr(l, "Eigene Kurve", "Custom curve")),
            ];
            ch |= ui::segmented(ui, &mut self.fan.preset, &items, false);
            ui.label(dim(match self.fan.preset {
                Preset::Off => tr(l, "Das BIOS regelt die Lüfter, Prismglas ändert nichts", "The BIOS controls the fans, Prismglas changes nothing"),
                Preset::Quiet => tr(l, "Lüfter bleiben bei niedriger Last sehr leise", "Fans stay very quiet at low load"),
                Preset::Normal => tr(l, "Ausgewogen zwischen Lautstärke und Kühlung", "Balanced between noise and cooling"),
                Preset::Full => tr(l, "Alle Lüfter drehen mit 100 %", "All fans run at 100 %"),
                Preset::Custom => tr(l, "Punkte ziehen, Start ist Normal, Mindestdrehzahl 20 %", "Drag the points, starts from Normal, minimum speed 20 %"),
            }));
            if let Some(e) = self.fan_err.as_deref().or(snap.error.as_ref().map(|(de, en)| if l == Lang::De { de.as_str() } else { en.as_str() })) {
                ui.colored_label(ui::ERR, e);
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
                    ui.heading(tr(l, "So folgen die Lüfter der Temperatur", "How the fans follow the temperature"));
                    ui::curve_plot(ui, &mut fans::preset_curve(self.fan.preset), false, snap.temp, self.history.temp_range());
                });
                ui.add_space(4.0);
            }
            for f in &snap.fans {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(fan_name(l, &f.id));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| fan_values(ui, l, f));
                    });
                    self.fan_chart(ui, &f.id);
                });
                ui.add_space(4.0);
            }
        } else {
            let mut apply_all = None;
            for f in &snap.fans {
                let mut curve = self.fan.active_curve(&f.id);
                let (mut changed, mut reset, mut all) = (false, false, false);
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(fan_name(l, &f.id));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| fan_values(ui, l, f));
                    });
                    changed = ui::curve_plot(ui, &mut curve, true, snap.temp, self.history.temp_range());
                    self.fan_chart(ui, &f.id);
                    ui.horizontal(|ui| {
                        reset = ui::pill_button(ui, tr(l, "Zurücksetzen", "Reset"), false, 0.0).clicked();
                        all = ui::pill_button(ui, tr(l, "Auf alle Lüfter anwenden", "Apply to all fans"), false, 0.0).clicked();
                    });
                });
                ui.add_space(4.0);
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
            }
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
        if self.tab == Tab::Licht && matches!(self.status, RgbStatus::Idle) {
            self.start_rgb(&ctx);
        }
        let fill = ui::bg(self.acrylic);
        egui::CentralPanel::default().frame(Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(24, 16))).show(ui, |ui| {
            self.top_bar(ui);
            ui.add_space(4.0);
            if let Some(e) = self.err.clone() {
                ui.colored_label(ui::ERR, format!("{} {e}", tr(self.lang, "Speichern fehlgeschlagen:", "Could not save:")));
            }
            let tab = self.tab;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.push_id(tab as u8, |ui| match tab {
                    Tab::Overview => self.tab_overview(ui),
                    Tab::Glas => self.tab_glas(ui),
                    Tab::Licht => self.tab_licht(ui),
                    Tab::Fans => self.tab_fans(ui),
                    Tab::Drivers => self.tab_drivers(ui),
                    Tab::Settings => self.tab_settings(ui),
                });
            });
        });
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

/// 64x64 straight-alpha RGBA window icon: flat accent-blue rounded square with a white glass pane outline (no gradient).
pub fn icon_rgba(n: usize) -> Vec<u8> {
    let nf = n as f32;
    let c = nf / 2.0;
    // Signed distance to a centered rounded square (half size `h`, corner radius `r`); < 0 inside.
    let sdf = |px: f32, py: f32, h: f32, r: f32| {
        let (qx, qy) = (px.abs() - (h - r), py.abs() - (h - r));
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    };
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let cover = (0.5 - sdf(px, py, c - nf * 0.0625, nf * 0.22)).clamp(0.0, 1.0);
            let pane = (0.5 - (sdf(px, py, nf * 0.27, nf * 0.09).abs() - nf * 0.03)).clamp(0.0, 1.0) * 0.92;
            let ch = |a: u8| (f32::from(a) + (255.0 - f32::from(a)) * pane) as u8;
            out.extend([ch(ui::ACCENT.r()), ch(ui::ACCENT.g()), ch(ui::ACCENT.b()), (cover * 255.0) as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{light::hue, *};

    #[test]
    fn icon_and_hue() {
        let px = icon_rgba(64);
        assert_eq!(px.len(), 64 * 64 * 4);
        assert_eq!(px[3], 0, "corner transparent");
        assert!(px[(32 * 64 + 32) * 4 + 3] >= 225, "center opaque");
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
        use crate::config::{Place, RgbState};
        let dir = std::env::temp_dir().join(format!("prismglas-click-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = |n: &str| dir.join(n);
        let paths = Paths { config: f("config.txt"), rgb: f("lights.txt"), fans: f("fans.json"), openrgb: f("x"), prefs: f("app.txt"), battery: f("b"), logs: f("l") };
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), paths, Tab::Licht, None, true);
        assert!(app.lang == Lang::En);
        let mut frame = eframe::Frame::_new_kittest();
        // Widget ids settle in the first frames; a click is press and release in frames of their own.
        let mut run = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(924.0, 1211.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame)).textures_delta.clear();
        };
        let mut click = |app: &mut App, x: f32, y: f32| {
            let b = |pressed| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [vec![], vec![egui::Event::PointerMoved(pos2(x, y))], vec![b(true)], vec![b(false)], vec![]] {
                run(app, e);
            }
        };
        click(&mut app, 592.0, 442.0);
        assert_eq!(app.sel_zone.as_deref(), Some("D_LED1"));
        click(&mut app, 400.0, 598.0);
        assert!(app.blink.is_some(), "blinks");
        click(&mut app, 266.0, 525.0);
        assert!(app.blink.is_none());
        let key = "B760 GAMING X DDR4";
        assert_eq!(app.rgb.device(key).unwrap().zone("D_LED1").unwrap().place, Some(Place::Front));
        click(&mut app, 772.0, 785.0);
        let d = app.rgb.device(key).unwrap().clone();
        assert_eq!((d.light_of("D_LED1").kind, d.light_of("LED_C1").kind), (Kind::Rainbow, Kind::Static), "only this connector");
        click(&mut app, 592.0, 406.0);
        assert_eq!(app.sel_zone, None);
        click(&mut app, 80.0, 785.0);
        let d = app.rgb.device(key).unwrap().clone();
        assert_eq!((d.light.kind, d.light_of("D_LED1").kind), (Kind::Off, Kind::Off), "everything means everything");
        app.flush_rgb();
        assert_eq!(config::load_rgb(&f("lights.txt")), Some(RgbState { devices: vec![d] }));
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
