//! The window: sidebar + four tabs (Glas, Akku, Beleuchtung, Über). Immediate mode, repaints only on input.

use crate::config::{self, alpha_to_pct, pct_to_alpha, Glass, Kind, Layer, Mode, RgbState};
use crate::rgbwork::{sort_devices, Msg, Worker};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Rect, RichText, Sense,
    Shape, Slider, Stroke, StrokeKind, Ui,
};
use prismglas_rgb::Device;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const BG: Color32 = Color32::from_rgb(16, 16, 25);
const SIDEBAR: Color32 = Color32::from_rgb(22, 22, 35);
const CARD: Color32 = Color32::from_rgb(28, 28, 43);
const BORDER: Color32 = Color32::from_rgb(48, 48, 72);
const ACCENT: Color32 = Color32::from_rgb(124, 92, 255);
const DIM: Color32 = Color32::from_rgb(150, 150, 178);
const ERR: Color32 = Color32::from_rgb(255, 120, 120);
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
    Akku,
    Licht,
    Ueber,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s {
            "glas" => Tab::Glas,
            "akku" => Tab::Akku,
            "licht" => Tab::Licht,
            "ueber" => Tab::Ueber,
            _ => return None,
        })
    }
}

pub struct Paths {
    pub config: PathBuf,
    pub rgb: PathBuf,
    pub openrgb: PathBuf,
    pub lang: PathBuf,
    pub logs: PathBuf,
}

enum RgbStatus {
    Idle,
    Loading,
    Ready,
    /// None = OpenRGB.exe missing, Some = error text from the RGB library.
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
    status: RgbStatus,
    worker: Option<Worker>,
    devices: Vec<Device>,
    err: Option<String>,
    rgb_err: Option<String>,
}

fn setup(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(12, 12, 19);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    for s in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        s.corner_radius = r;
    }
    w.inactive.weak_bg_fill = Color32::from_rgb(40, 40, 62);
    w.inactive.bg_fill = Color32::from_rgb(40, 40, 62);
    w.hovered.weak_bg_fill = Color32::from_rgb(56, 56, 86);
    w.hovered.bg_fill = Color32::from_rgb(56, 56, 86);
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(214, 214, 232));
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(10.0, 9.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.slider_width = 150.0;
        for (st, size) in [
            (egui::TextStyle::Body, 15.0),
            (egui::TextStyle::Button, 15.0),
            (egui::TextStyle::Heading, 20.0),
            (egui::TextStyle::Small, 12.5),
        ] {
            if let Some(f) = s.text_styles.get_mut(&st) {
                f.size = size;
            }
        }
    });
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(14)
        .inner_margin(16)
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.set_width(w);
            add(ui)
        })
        .inner
}

fn dim(t: &str) -> RichText {
    RichText::new(t).color(DIM)
}

/// Horizontal gradient through `stops` (a mesh: no rounded corners).
fn gradient(p: &egui::Painter, r: Rect, stops: &[Color32]) {
    let mut m = egui::Mesh::default();
    let n = stops.len();
    for (i, c) in stops.iter().enumerate() {
        let x = r.left() + r.width() * i as f32 / (n - 1) as f32;
        m.colored_vertex(pos2(x, r.top()), *c);
        m.colored_vertex(pos2(x, r.bottom()), *c);
    }
    for i in 0..(n as u32 - 1) {
        let a = 2 * i;
        m.add_triangle(a, a + 1, a + 2);
        m.add_triangle(a + 1, a + 2, a + 3);
    }
    p.add(Shape::mesh(m));
}

/// Mini preview: a "wallpaper" with the look of the surface as a bar at the bottom.
fn preview(ui: &mut Ui, l: &Layer, lang: Lang) {
    let (rect, _) = ui.allocate_exact_size(vec2(190.0, 38.0), Sense::hover());
    let p = ui.painter_at(rect);
    gradient(&p, rect, &[Color32::from_rgb(30, 90, 170), Color32::from_rgb(124, 58, 237), Color32::from_rgb(235, 90, 150)]);
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 22.0), rect.max);
    match l.mode {
        Mode::Default => {
            p.rect_filled(bar, 0, Color32::from_rgb(30, 30, 40));
            p.text(bar.center(), Align2::CENTER_CENTER, tr(lang, "Original", "Original"), FontId::proportional(12.0), DIM);
        }
        Mode::Clear => {
            p.rect_stroke(bar, 0, Stroke::new(1.0, Color32::from_white_alpha(60)), StrokeKind::Inside);
        }
        Mode::Acrylic | Mode::Blur => {
            let [r, g, b] = l.rgb;
            p.rect_filled(bar, 0, Color32::from_rgba_unmultiplied(r, g, b, l.alpha));
            p.rect_stroke(bar, 0, Stroke::new(1.0, Color32::from_white_alpha(40)), StrokeKind::Inside);
        }
    }
    p.rect_stroke(rect, 0, Stroke::new(1.0, BORDER), StrokeKind::Inside);
}

/// Swatches + the egui color popup. True if the color changed.
fn color_row(ui: &mut Ui, c: &mut [u8; 3]) -> bool {
    let mut ch = false;
    for s in SWATCHES {
        let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        let sel = *c == s;
        ui.painter().rect_filled(rect, 6, Color32::from_rgb(s[0], s[1], s[2]));
        let stroke = if sel {
            Stroke::new(2.0, ACCENT)
        } else if resp.hovered() {
            Stroke::new(1.5, Color32::WHITE)
        } else {
            Stroke::new(1.0, BORDER)
        };
        ui.painter().rect_stroke(rect, 6, stroke, StrokeKind::Outside);
        if resp.clicked() {
            *c = s;
            ch = true;
        }
    }
    ch | ui.color_edit_button_srgb(c).changed()
}

/// Mode buttons + strength slider + color of one surface. True on any change.
fn layer_controls(ui: &mut Ui, lang: Lang, l: &mut Layer) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        for (m, de, en) in [
            (Mode::Default, "Aus (Original)", "Off (original)"),
            (Mode::Clear, "Klar (durchsichtig)", "Clear (see-through)"),
            (Mode::Acrylic, "Glas (Acryl)", "Glass (acrylic)"),
        ] {
            let sel = l.mode == m || (m == Mode::Acrylic && l.mode == Mode::Blur);
            if ui.add(Button::new(tr(lang, de, en)).selected(sel).min_size(vec2(130.0, 30.0))).clicked() && !sel {
                l.mode = m;
                ch = true;
            }
        }
    });
    let glass = matches!(l.mode, Mode::Acrylic | Mode::Blur);
    ui.add_enabled_ui(glass, |ui| {
        ui.horizontal(|ui| {
            ui.label(tr(lang, "Stärke", "Strength"));
            let mut pct = alpha_to_pct(l.alpha);
            if ui.add(Slider::new(&mut pct, 0..=100).suffix(" %")).changed() {
                l.alpha = pct_to_alpha(pct);
                ch = true;
            }
            ui.add_space(8.0);
            ui.label(tr(lang, "Farbe", "Color"));
            ch |= color_row(ui, &mut l.rgb);
        });
    });
    ch
}

fn kind_label(lang: Lang, k: &str) -> String {
    match k.to_ascii_lowercase().as_str() {
        "motherboard" => tr(lang, "Mainboard", "Motherboard").into(),
        "keyboard" => tr(lang, "Tastatur", "Keyboard").into(),
        "mouse" => tr(lang, "Maus", "Mouse").into(),
        "other" | "" => tr(lang, "Sonstiges", "Other").into(),
        _ => k.to_string(),
    }
}

fn open_folder(p: &std::path::Path) {
    let _ = std::fs::create_dir_all(p);
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths, tab: Tab, lang: Option<Lang>, demo: bool) -> App {
        setup(&cc.egui_ctx);
        let lang = lang.unwrap_or_else(|| match std::fs::read_to_string(&paths.lang) {
            Ok(t) if t.lines().any(|l| l.trim().eq_ignore_ascii_case("lang=en")) => Lang::En,
            _ => Lang::De,
        });
        App {
            tab,
            lang,
            glass: config::load_glass(&paths.config),
            rgb: config::load_rgb(&paths.rgb).unwrap_or_default(),
            paths,
            demo,
            glass_d: Debounce::default(),
            rgb_d: Debounce::default(),
            status: RgbStatus::Idle,
            worker: None,
            devices: Vec::new(),
            err: None,
            rgb_err: None,
        }
    }

    fn flush_glass(&mut self) {
        self.err = config::save_glass(&self.paths.config, &self.glass).err().map(|e| format!("{}: {e}", self.paths.config.display()));
    }

    fn flush_rgb(&mut self) {
        self.err = config::save_rgb(&self.paths.rgb, &self.rgb).err().map(|e| format!("{}: {e}", self.paths.rgb.display()));
        if let Some(w) = &self.worker {
            w.apply(self.rgb.device_index, self.rgb.effect(), self.rgb.brightness);
        }
    }

    fn start_rgb(&mut self, ctx: &egui::Context) {
        if self.demo {
            let d = |i, n: &str, k: &str| Device { index: i, name: n.into(), kind: k.into(), native_modes: vec![] };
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
                Msg::Failed(e) => {
                    self.worker = None;
                    self.status = RgbStatus::Failed(Some(e));
                }
                Msg::Applied(e) => self.rgb_err = e,
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("Prismglas").size(24.0).strong().color(ACCENT));
        ui.add_space(14.0);
        let l = self.lang;
        for (tab, de, en) in [
            (Tab::Glas, "Glas", "Glass"),
            (Tab::Akku, "Akku", "Battery"),
            (Tab::Licht, "Beleuchtung", "Lighting"),
            (Tab::Ueber, "Über", "About"),
        ] {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
            let sel = self.tab == tab;
            let p = ui.painter();
            if sel {
                p.rect_filled(rect, 10, ACCENT);
            } else if resp.hovered() {
                p.rect_filled(rect, 10, Color32::from_rgb(38, 38, 58));
            }
            let col = if sel { Color32::WHITE } else { Color32::from_rgb(200, 200, 220) };
            icon(p, tab, pos2(rect.left() + 22.0, rect.center().y), col);
            p.text(pos2(rect.left() + 46.0, rect.center().y), Align2::LEFT_CENTER, tr(l, de, en), FontId::proportional(16.0), col);
            if resp.clicked() {
                self.tab = tab;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                for (lg, name) in [(Lang::De, "DE"), (Lang::En, "EN")] {
                    if ui.add(Button::new(name).selected(self.lang == lg).min_size(vec2(44.0, 28.0))).clicked() && self.lang != lg {
                        self.lang = lg;
                        let t = if lg == Lang::En { "lang=en\n" } else { "lang=de\n" };
                        let _ = config::write_atomic(&self.paths.lang, t);
                    }
                }
            });
        });
    }

    fn tab_glas(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let g = &mut self.glass;
        let mut ch = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Taskleiste", "Taskbar"));
                ch |= ui.checkbox(&mut g.line, tr(l, "Trennlinie oben anzeigen", "Show the line on top")).changed();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| preview(ui, &g.taskbar, l));
            });
            ch |= layer_controls(ui, l, &mut g.taskbar);
        });
        ui.add_space(2.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Startmenü", "Start menu"));
                ch |= ui.checkbox(&mut g.start_on, tr(l, "Startmenü und Suche überhaupt verändern", "Change Start menu and search at all")).changed();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| preview(ui, &g.start, l));
            });
            ui.add_enabled_ui(g.start_on, |ui| ch |= layer_controls(ui, l, &mut g.start));
        });
        ui.add_space(2.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Suche", "Search"));
                let on = g.start_on;
                if ui.add_enabled(on, egui::Checkbox::new(&mut g.search_follows, tr(l, "Suche folgt Startmenü", "Search follows Start menu"))).changed() {
                    g.search = g.start; // unticking starts from the Start menu look
                    ch = true;
                }
                let shown = if g.search_follows { g.start } else { g.search };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| preview(ui, &shown, l));
            });
            ui.add_enabled_ui(g.start_on && !g.search_follows, |ui| ch |= layer_controls(ui, l, &mut g.search));
        });
        if ch {
            self.glass_d.poke();
        }
    }

    fn tab_akku(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.heading(tr(l, "Akkustand in der Taskleiste", "Battery level in the taskbar"));
            ch = ui.checkbox(&mut self.glass.battery, tr(l, "Akku-Text in der Taskleiste anzeigen", "Show battery text in the taskbar")).changed();
            ui.label(dim(tr(
                l,
                "Zeigt den Akkustand von Headset und Maus als kleinen Text neben dem Tray. Die Werte liefert WirelessBattery (Datei battery.txt neben der Config).",
                "Shows the battery level of headset and mouse as small text next to the tray. WirelessBattery supplies the values (battery.txt next to the config).",
            )));
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.heading(tr(l, "Aktuelle Werte", "Current values"));
            match std::fs::read_to_string(self.paths.config.with_file_name("battery.txt")) {
                Ok(t) if t.lines().any(|x| x.contains('=')) => {
                    for line in t.lines().filter_map(|x| x.split_once('=')) {
                        let (pct, name) = line.1.split_once(",name=").unwrap_or((line.1, ""));
                        ui.label(format!("{}: {} %   {}", line.0.trim(), pct.trim(), name.trim()));
                    }
                }
                _ => {
                    ui.label(dim(tr(l, "Noch keine Daten (battery.txt fehlt). WirelessBattery läuft nicht?", "No data yet (battery.txt missing). Is WirelessBattery running?")));
                }
            }
        });
        if ch {
            self.glass_d.poke();
        }
    }

    fn tab_licht(&mut self, ui: &mut Ui) {
        let l = self.lang;
        match &self.status {
            RgbStatus::Idle | RgbStatus::Loading => {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr(l, "Suche Geräte ...", "Looking for devices ..."));
                    });
                });
                return;
            }
            RgbStatus::Failed(e) => {
                let missing = e.is_none();
                let text = match e {
                    _ if missing => tr(l, "OpenRGB nicht gefunden. Lade es mit scripts\\get-openrgb.ps1 nach:", "OpenRGB not found. Download it with scripts\\get-openrgb.ps1 to:").to_string(),
                    Some(e) if e.contains("not implemented") => tr(l, "Beleuchtung noch nicht bereit.", "Lighting is not ready yet.").to_string(),
                    Some(e) => format!("{} {e}", tr(l, "Beleuchtung nicht verfügbar:", "Lighting unavailable:")),
                    None => String::new(),
                };
                let mut retry = false;
                card(ui, |ui| {
                    ui.heading(tr(l, "Beleuchtung", "Lighting"));
                    ui.label(text);
                    if missing {
                        ui.label(dim(&self.paths.openrgb.display().to_string()));
                    }
                    retry = ui.button(tr(l, "Erneut versuchen", "Try again")).clicked();
                });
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
            ui.heading(tr(l, "Geräte", "Devices"));
            if self.devices.is_empty() {
                ui.label(dim(tr(l, "Keine Geräte gefunden.", "No devices found.")));
            }
            egui::ScrollArea::vertical().max_height(110.0).auto_shrink([false, true]).show(ui, |ui| {
                for d in &self.devices {
                    let sel = d.index == self.rgb.device_index;
                    if ui.selectable_label(sel, format!("{}   ({})", d.name, kind_label(l, &d.kind))).clicked() && !sel {
                        pick = Some(d.index);
                    }
                }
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
            let gap = 10.0;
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
                    if effect_tile(ui, vec2(w, 92.0), k, s.color, tr(l, de, en), s.kind == k).clicked() && s.kind != k {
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
                    ui.label(tr(l, "Farbe", "Color"));
                    ch |= color_row(ui, &mut s.color);
                });
            });
            ui.horizontal(|ui| {
                ui.label(tr(l, "Helligkeit", "Brightness"));
                ch |= ui.add(Slider::new(&mut s.brightness, 0..=100).suffix(" %")).changed();
            });
            ui.add_enabled_ui(s.kind.uses_speed(), |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr(l, "Geschwindigkeit", "Speed"));
                    ch |= ui.add(Slider::new(&mut s.speed, 0..=100).suffix(" %")).changed();
                });
            });
            if let Some(e) = &self.rgb_err {
                ui.colored_label(ERR, e);
            }
        });
        if ch {
            self.rgb_d.poke();
        }
    }

    fn tab_ueber(&mut self, ui: &mut Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.label(RichText::new("Prismglas").size(30.0).strong().color(ACCENT));
            ui.label(dim(&format!("{} {}", tr(l, "Version", "Version"), env!("CARGO_PKG_VERSION"))));
            ui.add_space(6.0);
            for t in [
                tr(l, "Glas: macht Taskleiste, Startmenü und Suche durchsichtig oder milchig.", "Glass: makes the taskbar, Start menu and search see-through or frosted."),
                tr(l, "Änderungen gelten sofort. Der Starter (glasleiste) muss im Tray laufen.", "Changes apply at once. The starter (glasleiste) must run in the tray."),
                tr(l, "Beleuchtung: steuert RGB über OpenRGB, ohne dessen Fenster.", "Lighting: controls RGB through OpenRGB, without its window."),
                tr(l, "Fenster schließen beendet dieses Programm; die Glas-Wirkung bleibt.", "Closing the window ends this program; the glass look stays."),
            ] {
                ui.label(t);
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
                    if ui.button(tr(l, de, en)).clicked() {
                        open_folder(&dir);
                    }
                    ui.label(dim(&dir.display().to_string()));
                });
            }
        });
    }
}

fn effect_tile(ui: &mut Ui, size: egui::Vec2, k: Kind, color: [u8; 3], label: &str, sel: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12, if resp.hovered() { Color32::from_rgb(40, 40, 62) } else { Color32::from_rgb(34, 34, 52) });
    let pv = Rect::from_min_max(rect.min + vec2(8.0, 8.0), pos2(rect.max.x - 8.0, rect.min.y + 50.0));
    let c = Color32::from_rgb(color[0], color[1], color[2]);
    let dark = Color32::from_rgb(14, 14, 20);
    match k {
        Kind::Off => _ = p.rect_filled(pv, 6, Color32::from_rgb(20, 20, 28)),
        Kind::Static => _ = p.rect_filled(pv, 6, c),
        Kind::Breathing => gradient(&p, pv, &[dark, c, dark]),
        Kind::Cycle => gradient(&p, pv, &[hue(0.0), hue(0.33), hue(0.66), hue(1.0)]),
        Kind::Rainbow => gradient(&p, pv, &[0.0, 0.17, 0.33, 0.5, 0.67, 0.83, 1.0].map(hue)),
    }
    p.text(pos2(rect.center().x, rect.bottom() - 20.0), Align2::CENTER_CENTER, label, FontId::proportional(15.0), Color32::WHITE);
    let stroke = if sel { Stroke::new(2.5, ACCENT) } else { Stroke::new(1.0, BORDER) };
    p.rect_stroke(rect, 12, stroke, StrokeKind::Inside);
    resp
}

/// Fully saturated color at hue `h` (0..=1).
fn hue(h: f32) -> Color32 {
    let ch = |o: f32| ((((h * 6.0 + o) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(ch(0.0), ch(4.0), ch(2.0))
}

/// Small drawn icons (no icon font: emoji glyphs would show as boxes).
fn icon(p: &egui::Painter, tab: Tab, c: egui::Pos2, col: Color32) {
    let st = Stroke::new(1.8, col);
    match tab {
        Tab::Glas => {
            p.rect_stroke(Rect::from_center_size(c, vec2(18.0, 13.0)), 3, st, StrokeKind::Middle);
            p.line_segment([pos2(c.x - 9.0, c.y + 3.0), pos2(c.x + 9.0, c.y + 3.0)], st);
        }
        Tab::Akku => {
            p.rect_stroke(Rect::from_center_size(c - vec2(1.0, 0.0), vec2(17.0, 10.0)), 2, st, StrokeKind::Middle);
            p.rect_filled(Rect::from_center_size(c + vec2(9.0, 0.0), vec2(2.5, 5.0)), 1, col);
            p.rect_filled(Rect::from_center_size(c - vec2(3.0, 0.0), vec2(8.0, 5.0)), 1, col);
        }
        Tab::Licht => {
            p.circle_filled(c, 4.5, col);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 7.5, c + d * 10.0], st);
            }
        }
        Tab::Ueber => {
            p.circle_stroke(c, 9.0, st);
            p.text(c, Align2::CENTER_CENTER, "i", FontId::proportional(13.0), col);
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
        if self.tab == Tab::Licht && matches!(self.status, RgbStatus::Idle) {
            self.start_rgb(&ctx);
        }
        egui::Panel::left("nav")
            .exact_size(190.0)
            .frame(Frame::new().fill(SIDEBAR).inner_margin(14))
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(BG).inner_margin(20)).show(ui, |ui| {
            if let Some(e) = self.err.clone() {
                ui.colored_label(ERR, format!("{} {e}", tr(self.lang, "Speichern fehlgeschlagen:", "Could not save:")));
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.tab {
                Tab::Glas => self.tab_glas(ui),
                Tab::Akku => self.tab_akku(ui),
                Tab::Licht => self.tab_licht(ui),
                Tab::Ueber => self.tab_ueber(ui),
            });
        });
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
    }
}

/// 64x64 straight-alpha RGBA window icon: bluish rounded glass square (same look as the tray icon).
pub fn icon_rgba(n: usize) -> Vec<u8> {
    let nf = n as f32;
    let c = nf / 2.0;
    let half = c - nf * 0.0625;
    let radius = nf * 0.28;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let (qx, qy) = (px.abs() - (half - radius), py.abs() - (half - radius));
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - d).clamp(0.0, 1.0);
            let t = y as f32 / nf;
            let gloss = ((0.45 - t) / 0.45).max(0.0) * 0.30;
            let rim = ((d + nf * 0.07) / (nf * 0.07)).clamp(0.0, 1.0) * 0.75;
            let ch = |top: f32, bottom: f32, edge: f32| mix(mix(mix(top, bottom, t), 255.0, gloss), edge, rim) as u8;
            out.extend([ch(124.0, 50.0, 215.0), ch(92.0, 70.0, 200.0), ch(255.0, 220.0, 255.0), (cover * mix(225.0, 255.0, rim)) as u8]);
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
