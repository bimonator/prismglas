//! The window: tab bar + four tabs (Glas, Beleuchtung, Lüfter, Über). Immediate mode, repaints only on input.

use crate::config::{self, alpha_to_pct, pct_to_alpha, Glass, Kind, Layer, Look, Mode, RgbState};
use crate::fans::{self, FanState, FanWorker, Preset, Snapshot};
use crate::{fansvc, lightsetup};
use crate::rgbwork::{sort_devices, Msg, Worker};
use crate::ui::{self, card, dim, muted};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Frame, Layout, Painter, Rect, Sense, Stroke, StrokeKind, Ui};
use prismglas_rgb::{Device, ZoneInfo};
use std::collections::HashMap;
use std::path::PathBuf;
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
    Glas,
    Licht,
    Fans,
    Ueber,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s {
            "glas" => Tab::Glas,
            "licht" => Tab::Licht,
            "fans" => Tab::Fans,
            "ueber" => Tab::Ueber,
            _ => return None,
        })
    }
}

pub struct Paths {
    pub config: PathBuf,
    pub rgb: PathBuf,
    pub fans: PathBuf,
    pub openrgb: PathBuf,
    pub lang: PathBuf,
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
    /// Exists only while the Fans tab is open.
    fan_worker: Option<FanWorker>,
    fan_snap: Option<Snapshot>,
    fan_err: Option<String>,
    /// The service's saved setting is taken over once per visit of the tab.
    fan_synced: bool,
    /// Install / uninstall of the fan service (UAC) in the background.
    fan_job: fansvc::JobState,
    light_setup: lightsetup::SetupState,
    status: RgbStatus,
    worker: Option<Worker>,
    devices: Vec<Device>,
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
        let lang = lang.unwrap_or_else(|| match std::fs::read_to_string(&paths.lang) {
            Ok(t) if t.lines().any(|l| l.trim().eq_ignore_ascii_case("lang=en")) => Lang::En,
            _ => Lang::De,
        });
        App {
            tab,
            lang,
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
        }
    }

    fn flush_glass(&mut self) {
        self.err = config::save_glass(&self.paths.config, &self.glass).err().map(|e| format!("{}: {e}", self.paths.config.display()));
    }

    fn flush_rgb(&mut self) {
        self.err = config::save_rgb(&self.paths.rgb, &self.rgb).err().map(|e| format!("{}: {e}", self.paths.rgb.display()));
        if let Some(w) = &self.worker {
            w.apply(self.rgb.device_index, self.rgb.clone());
        }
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

    /// The fan worker runs only while the Fans tab is open and the window is not minimized.
    fn poll_fans(&mut self, ctx: &egui::Context) {
        if self.tab != Tab::Fans {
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
            let d = |i, n: &str, k: &str| Device { index: i, name: n.into(), kind: k.into(), native_modes: vec![] };
            let z = |i, n: &str, min, max| ZoneInfo { index: i, name: n.into(), kind: "linear".into(), leds_min: min, leds_max: max, leds_count: 0 };
            self.zones.insert(1, vec![z(0, "D_LED1", 0, 1024), z(1, "D_LED2", 0, 1024), z(2, "LED_C1", 1, 1)]);
            self.set_devices(vec![d(0, "Demo Keyboard", "Keyboard"), d(1, "B760 GAMING X DDR4", "Motherboard"), d(2, "Demo Mouse", "Mouse")]);
        } else if !self.paths.openrgb.join("OpenRGB.exe").is_file() {
            self.status = RgbStatus::Failed(None);
        } else {
            let ctx = ctx.clone();
            self.worker = Some(Worker::spawn(self.paths.openrgb.clone(), move || ctx.request_repaint()));
            self.status = RgbStatus::Loading;
        }
    }

    fn set_devices(&mut self, d: Vec<Device>) {
        self.devices = sort_devices(d);
        if let Some(i) = self.rgb.resolve(&self.devices).or(self.devices.first().map(|d| d.index)) {
            self.select(i);
        }
        self.status = RgbStatus::Ready;
    }

    /// Remember a device without writing anything (writing happens on the next user change).
    fn select(&mut self, index: u32) {
        if let Some(d) = self.devices.iter().find(|d| d.index == index) {
            self.rgb.device_index = d.index;
            self.rgb.device_name = d.name.clone();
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

    /// Title left, floating pill tab bar centered, language switch right.
    fn top_bar(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let tabs = [
            (Tab::Glas, tr(l, "Glas", "Glass")),
            (Tab::Licht, tr(l, "Beleuchtung", "Lighting")),
            (Tab::Fans, tr(l, "Lüfter", "Fans")),
            (Tab::Ueber, tr(l, "Über", "About")),
        ];
        let langs = [(Lang::De, "DE"), (Lang::En, "EN")];
        let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 40.0));
        ui.allocate_rect(row, Sense::hover());
        ui.painter().text(row.left_center(), Align2::LEFT_CENTER, "Prismglas", FontId::new(18.0, FontFamily::Name(ui::SEMIBOLD.into())), ui::TEXT);
        let tw = ui::seg_width(ui, tabs.iter().map(|t| t.1), true);
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(row.center(), vec2(tw, 40.0))), |ui| {
            ui::segmented(ui, &mut self.tab, &tabs, true);
        });
        let lw = ui::seg_width(ui, langs.iter().map(|t| t.1), false);
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(row.right() - lw, row.center().y - 16.0), vec2(lw, 32.0))), |ui| {
            if ui::segmented(ui, &mut self.lang, &langs, false) {
                let t = if self.lang == Lang::En { "lang=en\n" } else { "lang=de\n" };
                let _ = config::write_atomic(&self.paths.lang, t);
            }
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
                if snap.version.as_deref().is_some_and(|v| prismglas_fan::proto::older(v, fansvc::APP_VERSION)) {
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

    /// Mode selection, readings, and (in "Custom curve") one editable curve per fan.
    fn fan_running(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Modus", "Mode"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(t) = snap.temp {
                        let (rect, _) = ui.allocate_exact_size(vec2(56.0, 24.0), Sense::hover());
                        ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &format!("{t:.0} °C"), 14.0, ui::TEXT);
                        ui.label(dim("CPU"));
                    }
                });
            });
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
        if snap.fans.is_empty() {
            card(ui, |ui| ui.label(dim(tr(l, "Es dreht sich noch kein Lüfter, es gibt nichts zu steuern", "No fan is turning yet, there is nothing to control"))));
        } else if self.fan.preset != Preset::Custom {
            card(ui, |ui| {
                for f in &snap.fans {
                    ui.horizontal(|ui| {
                        ui.label(fan_name(l, &f.id));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| fan_values(ui, l, f));
                    });
                }
            });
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
                    changed = ui::curve_plot(ui, &mut curve, true, snap.temp);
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

    fn tab_licht(&mut self, ui: &mut Ui) {
        let l = self.lang;
        match &self.status {
            RgbStatus::Idle | RgbStatus::Loading => {
                card(ui, |ui| ui.label(tr(l, "Suche Geräte", "Looking for devices")));
                return;
            }
            RgbStatus::Failed(e) => {
                let missing = e.is_none();
                let text = match e {
                    Some(e) if e.contains("not implemented") => tr(l, "Beleuchtung noch nicht bereit", "Lighting is not ready yet"),
                    Some(_) => tr(l, "Beleuchtung nicht verfügbar", "Lighting unavailable"),
                    None => tr(l, "Für die Beleuchtung fehlt noch eine Komponente", "Lighting needs one more component"),
                };
                if missing && lightsetup::get(&self.light_setup) == lightsetup::Setup::Idle && self.paths.openrgb.join("OpenRGB.exe").is_file() {
                    self.status = RgbStatus::Idle; // the setup just finished
                    return;
                }
                let setup = lightsetup::get(&self.light_setup);
                let (mut go, mut retry) = (false, false);
                card(ui, |ui| {
                    ui.heading(tr(l, "Beleuchtung", "Lighting"));
                    if setup == lightsetup::Setup::Running {
                        ui.label(tr(l, "Wird eingerichtet, das dauert einen Moment", "Setting up, this takes a moment"));
                        return;
                    }
                    ui.label(text);
                    if let lightsetup::Setup::Failed(f) = setup {
                        ui.colored_label(ui::ERR, match f {
                            lightsetup::Fail::Download => tr(l, "Der Download hat nicht geklappt, ist das Internet an?", "The download failed, is the internet connected?"),
                            lightsetup::Fail::Hash => tr(l, "Die Datei ist nicht die erwartete, es wurde nichts installiert", "The file is not the expected one, nothing was installed"),
                            lightsetup::Fail::Unpack => tr(l, "Das Entpacken hat nicht geklappt", "Unpacking failed"),
                            lightsetup::Fail::Install => tr(l, "Der Ordner konnte nicht angelegt werden", "The folder could not be created"),
                        });
                    }
                    if missing {
                        go = ui::pill_button(ui, tr(l, "Beleuchtung einrichten", "Set up lighting"), true, 0.0).clicked();
                        ui.label(dim(tr(l, "Einmaliger Download, etwa 22 MB: eine Open-Source-Komponente von openrgb.org", "One-time download, about 22 MB: an open-source component from openrgb.org")));
                    } else {
                        retry = ui::pill_button(ui, tr(l, "Erneut versuchen", "Try again"), true, 0.0).clicked();
                    }
                });
                if go {
                    let ctx = ui.ctx().clone();
                    lightsetup::start(self.paths.openrgb.clone(), &self.light_setup, move || ctx.request_repaint());
                }
                if retry {
                    self.status = RgbStatus::Idle;
                }
                return;
            }
            RgbStatus::Ready => {}
        }
        let mut ch = false;
        let mut pick = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Geräte", "Devices"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(muted(tr(l, "Beleuchtung bereit", "Lighting ready")));
                    ui::status_dot(ui, ui::OK);
                });
            });
            if self.devices.is_empty() {
                ui.label(dim(tr(l, "Keine Geräte gefunden", "No devices found")));
            }
            egui::ScrollArea::vertical().max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.add_space(2.0);
                for d in &self.devices {
                    let sel = d.index == self.rgb.device_index;
                    let size = vec2(ui.available_width() - 4.0, 40.0);
                    let r = ui::tile(ui, size, 8.0, sel, |p, r| {
                        p.text(r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, &d.name, FontId::proportional(14.0), ui::TEXT);
                        p.text(r.right_center() - vec2(16.0, 0.0), Align2::RIGHT_CENTER, kind_label(l, &d.kind), FontId::proportional(14.0), ui::TEXT2);
                    });
                    if r.clicked() && !sel {
                        pick = Some(d.index);
                    }
                }
                ui.add_space(2.0);
            });
        });
        if let Some(i) = pick {
            self.select(i);
            ch = true;
        }
        ui.add_space(4.0);
        let s = &mut self.rgb;
        card(ui, |ui| {
            ui.heading(tr(l, "Effekt", "Effect"));
            let gap = 8.0;
            let w = ((ui.available_width() - 4.0 * gap) / 5.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for k in Kind::ALL {
                    let (de, en) = match k {
                        Kind::Off => ("Aus", "Off"),
                        Kind::Static => ("Einfarbig", "Solid"),
                        Kind::Breathing => ("Atmen", "Breathing"),
                        Kind::Cycle => ("Farbwechsel", "Color cycle"),
                        Kind::Rainbow => ("Regenbogen", "Rainbow"),
                    };
                    if effect_tile(ui, vec2(w, 88.0), k, s.color, tr(l, de, en), s.kind == k).clicked() && s.kind != k {
                        s.kind = k;
                        ch = true;
                    }
                }
            });
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.add_enabled_ui(s.kind.uses_color(), |ui| {
                ui.horizontal(|ui| {
                    row_label(ui, tr(l, "Farbe", "Color"));
                    ch |= color_row(ui, &mut s.color);
                });
            });
            ui.horizontal(|ui| {
                row_label(ui, tr(l, "Helligkeit", "Brightness"));
                ch |= ui::slider(ui, &mut s.brightness, SLIDER_W).changed();
            });
            ui.add_enabled_ui(s.kind.uses_speed(), |ui| {
                ui.horizontal(|ui| {
                    row_label(ui, tr(l, "Geschwindigkeit", "Speed"));
                    ch |= ui::slider(ui, &mut s.speed, SLIDER_W).changed();
                });
            });
            if let Some(e) = &self.rgb_err {
                ui.colored_label(ui::ERR, e);
            }
        });
        let zones: Vec<ZoneInfo> = self.zones.get(&self.rgb.device_index).map(|z| z.iter().filter(|z| z.resizable()).cloned().collect()).unwrap_or_default();
        if !zones.is_empty() {
            ui.add_space(4.0);
            card(ui, |ui| {
                ui.heading(tr(l, "Angeschlossene LEDs", "Connected LEDs"));
                ui.label(dim(tr(l, "Adressierbare Anschlüsse (D_LED) leuchten erst, wenn die Anzahl der LEDs bekannt ist", "Addressable headers (D_LED) only light up once the LED count is known")));
                for z in &zones {
                    let mut n = self.rgb.leds_of(&z.name);
                    let before = n;
                    let mut items = vec![
                        (24, tr(l, "3 Lüfter (je 8) = 24", "3 fans (8 each) = 24")),
                        (30, tr(l, "LED-Streifen = 30", "LED strip = 30")),
                        (0, tr(l, "Nichts angeschlossen = 0", "Nothing connected = 0")),
                    ];
                    if !items.iter().any(|p| p.0 == n) {
                        items.push((n, tr(l, "Eigene Zahl", "Custom number")));
                    }
                    ui.horizontal(|ui| {
                        ui.label(&z.name);
                        ui.add(egui::DragValue::new(&mut n).range(z.leds_min..=z.leds_max).suffix(tr(l, " LEDs", " LEDs")));
                    });
                    ui::segmented(ui, &mut n, &items, false);
                    if n != before {
                        self.rgb.set_leds(&z.name, n.clamp(z.leds_min, z.leds_max));
                        ch = true;
                    }
                }
            });
        }
        if ch {
            self.rgb_d.poke();
        }
    }

    fn tab_ueber(&mut self, ui: &mut Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Prismglas");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&format!("{} {}", tr(l, "Version", "Version"), env!("CARGO_PKG_VERSION")))));
            });
            for t in [
                tr(l, "Glas: macht Taskleiste, Startmenü und Suche durchsichtig oder milchig", "Glass: makes the taskbar, Start menu and search see-through or frosted"),
                tr(l, "Änderungen gelten sofort", "Changes apply at once"),
                tr(l, "Beleuchtung: steuert das RGB deines Mainboards und anderer Geräte", "Lighting: controls the RGB of your mainboard and other devices"),
                tr(l, "Lüfter: Modus und Kurven, die Steuerung läuft als Windows-Dienst auch bei geschlossenem Fenster", "Fans: mode and curves, the control runs as a Windows service even when the window is closed"),
                tr(l, "Fenster schließen beendet dieses Programm, die Glas-Wirkung bleibt", "Closing the window ends this program, the glass look stays"),
            ] {
                ui.label(t);
            }
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.heading(tr(l, "Lizenzen", "Licenses"));
            for (name, lic) in [
                ("OpenRGB", tr(l, "GPL-2.0, eigenes Programm, openrgb.org", "GPL-2.0, separate program, openrgb.org")),
                (tr(l, "PawnIO-Module", "PawnIO modules"), "LGPL-2.1"),
                ("Unslop", "CC BY 4.0, Damir Sokolovsky"),
                (tr(l, "WirelessBattery-Fork", "WirelessBattery fork"), "GPL-3.0"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.label(dim(lic));
                });
            }
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.heading(tr(l, "Ordner", "Folders"));
            let rgb_dir = self.paths.rgb.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let cfg_dir = self.paths.config.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            for (de, en, dir) in [
                ("Config-Ordner öffnen", "Open config folder", cfg_dir),
                ("Beleuchtungs-Ordner öffnen", "Open lighting folder", rgb_dir),
                ("Log-Ordner öffnen", "Open log folder", self.paths.logs.clone()),
            ] {
                ui.horizontal(|ui| {
                    if ui::pill_button(ui, tr(l, de, en), false, 240.0).clicked() {
                        open_folder(&dir);
                    }
                    ui.label(dim(&dir.display().to_string()));
                });
            }
        });
    }
}

/// Effect tile: radius 12, padding 8, so the preview strip gets 4. The strip shows the effect as it looks on the LEDs.
fn effect_tile(ui: &mut Ui, size: egui::Vec2, k: Kind, color: [u8; 3], label: &str, sel: bool) -> egui::Response {
    ui::tile(ui, size, 12.0, sel, |p, r| {
        let pv = Rect::from_min_max(r.min + vec2(8.0, 8.0), pos2(r.max.x - 8.0, r.min.y + 48.0));
        let c = rgb(color);
        let dark = Color32::from_rgb(14, 14, 20);
        let shape = match k {
            Kind::Off => ui::rrect_grad(pv, 4.0, 2, |_, _| Color32::from_rgb(20, 20, 28)),
            Kind::Static => ui::rrect_grad(pv, 4.0, 2, |_, _| c),
            Kind::Breathing => ui::rrect_grad(pv, 4.0, 3, |u, _| dark.lerp_to_gamma(c, 1.0 - (u * 2.0 - 1.0).abs())),
            Kind::Cycle => ui::rrect_grad(pv, 4.0, 4, |u, _| hue(u)),
            Kind::Rainbow => ui::rrect_grad(pv, 4.0, 13, |u, _| hue(u)),
        };
        p.add(shape);
        p.rect_stroke(pv, 4, Stroke::new(1.0, ui::w(40)), StrokeKind::Inside);
        let col = if sel { ui::TEXT } else { ui::TEXT2 };
        p.text(pos2(r.center().x, r.bottom() - 20.0), Align2::CENTER_CENTER, label, FontId::proportional(14.0), col);
    })
}

/// Fully saturated color at hue `h` (0..=1).
fn hue(h: f32) -> Color32 {
    let ch = |o: f32| ((((h * 6.0 + o) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(ch(0.0), ch(4.0), ch(2.0))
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
                    Tab::Glas => self.tab_glas(ui),
                    Tab::Licht => self.tab_licht(ui),
                    Tab::Fans => self.tab_fans(ui),
                    Tab::Ueber => self.tab_ueber(ui),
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
    use super::*;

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
}
