//! The window: sidebar + four tabs (Glas, Akku, Beleuchtung, Über). Immediate mode, repaints only on input.

use crate::config::{self, alpha_to_pct, pct_to_alpha, Glass, Kind, Layer, Mode, RgbState};
use crate::rgbwork::{sort_devices, Msg, Worker};
use crate::ui::{self, card, dim, muted};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Frame, Layout, Rect, Sense, Stroke, StrokeKind, Ui};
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

/// Mini preview of the real result: a dark photo-like field with a "window" behind a taskbar strip that is drawn
/// the way the chosen mode renders (original = solid, clear = see-through, glass = tint over the field).
fn preview(ui: &mut Ui, l: &Layer) {
    let (rect, _) = ui.allocate_exact_size(vec2(160.0, 48.0), Sense::hover());
    let p = ui.painter_at(rect);
    let field = [rgb([60, 66, 76]), rgb([40, 43, 50]), rgb([24, 26, 31])];
    p.add(ui::rrect_grad(rect, 12.0, 3, |u, _| if u < 0.5 { field[0].lerp_to_gamma(field[1], u * 2.0) } else { field[1].lerp_to_gamma(field[2], u * 2.0 - 1.0) }));
    let win = Rect::from_min_max(pos2(rect.left() + 24.0, rect.top() + 8.0), pos2(rect.left() + 104.0, rect.bottom() - 16.0));
    p.rect_filled(win, 4, ui::w(34));
    p.rect_stroke(win, 4, Stroke::new(1.0, ui::w(26)), StrokeKind::Inside);
    let bar = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 24.0), pos2(rect.right() - 8.0, rect.bottom() - 8.0));
    match l.mode {
        Mode::Default => {
            p.rect_filled(bar, 4, Color32::from_rgb(24, 24, 28));
        }
        Mode::Clear => {}
        Mode::Acrylic | Mode::Blur => {
            let [r, g, b] = l.rgb;
            p.rect_filled(bar, 4, Color32::from_rgba_unmultiplied(r, g, b, l.alpha));
        }
    }
    p.rect_stroke(bar, 4, Stroke::new(1.0, ui::w(30)), StrokeKind::Inside);
    p.rect_stroke(rect, 12, Stroke::new(1.0, ui::w(30)), StrokeKind::Inside);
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

/// One glass card: title + preview, mode selector with an optional switch at the row end, strength + color.
/// `enabled` greys out the card controls; `toggle` draws the switch (runs in a right-to-left row). True on any change.
fn layer_card(ui: &mut Ui, lang: Lang, title: &str, shown: &Layer, l: &mut Layer, enabled: bool, toggle: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut ch = false;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.heading(title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| preview(ui, shown));
        });
        ui.horizontal(|ui| {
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ch |= toggle(ui));
        });
        let glass = enabled && matches!(l.mode, Mode::Acrylic | Mode::Blur);
        ui.add_enabled_ui(glass, |ui| {
            ui.horizontal(|ui| {
                row_label(ui, tr(lang, "Stärke", "Strength"));
                let mut pct = alpha_to_pct(l.alpha);
                if ui::slider(ui, &mut pct, SLIDER_W).changed() {
                    l.alpha = pct_to_alpha(pct);
                    ch = true;
                }
                ui.add_space(16.0);
                ui.label(tr(lang, "Farbe", "Color"));
                ch |= color_row(ui, &mut l.rgb);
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
            paths,
            demo,
            glass_d: Debounce::default(),
            rgb_d: Debounce::default(),
            status: RgbStatus::Idle,
            worker: None,
            devices: Vec::new(),
            zones: HashMap::new(),
            err: None,
            rgb_err: None,
            acrylic,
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
                Msg::Applied(e) => self.rgb_err = e,
            }
        }
    }

    /// Title left, floating pill tab bar centered, language switch right.
    fn top_bar(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let tabs = [
            (Tab::Glas, tr(l, "Glas", "Glass")),
            (Tab::Akku, tr(l, "Akku", "Battery")),
            (Tab::Licht, tr(l, "Beleuchtung", "Lighting")),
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
        let g = &mut self.glass;
        let mut ch = layer_card(ui, l, tr(l, "Taskleiste", "Taskbar"), &g.taskbar.clone(), &mut g.taskbar, true, |ui| {
            ui::toggle_end(ui, tr(l, "Trennlinie oben anzeigen", "Show the line on top"), &mut g.line)
        });
        ui.add_space(4.0);
        ch |= layer_card(ui, l, tr(l, "Startmenü", "Start menu"), &g.start.clone(), &mut g.start, g.start_on, |ui| {
            ui::toggle_end(ui, tr(l, "Startmenü und Suche überhaupt verändern", "Change Start menu and search at all"), &mut g.start_on)
        });
        ui.add_space(4.0);
        let shown = if g.search_follows { g.start } else { g.search };
        let (on, enabled) = (g.start_on, g.start_on && !g.search_follows);
        let mut flipped = false;
        ch |= layer_card(ui, l, tr(l, "Suche", "Search"), &shown, &mut g.search, enabled, |ui| {
            flipped = ui.add_enabled_ui(on, |ui| ui::toggle_end(ui, tr(l, "Suche folgt Startmenü", "Search follows Start menu"), &mut g.search_follows)).inner;
            flipped
        });
        if flipped {
            g.search = g.start; // unticking starts from the Start menu look
        }
        if ch {
            self.glass_d.poke();
        }
    }

    fn tab_akku(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.heading(tr(l, "Akkustand in der Taskleiste", "Battery level in the taskbar"));
            ch = ui::toggle_row(ui, tr(l, "Akku-Text in der Taskleiste anzeigen", "Show battery text in the taskbar"), &mut self.glass.battery);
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
                        ui.horizontal(|ui| {
                            row_label(ui, &kind_label(l, line.0.trim()));
                            let (rect, _) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::hover());
                            ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &format!("{} %", pct.trim()), 14.0, ui::TEXT);
                            ui.add_space(8.0);
                            ui.label(dim(name.trim()));
                        });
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
                        ui.label(tr(l, "Suche Geräte", "Looking for devices"));
                    });
                });
                return;
            }
            RgbStatus::Failed(e) => {
                let missing = e.is_none();
                let text = match e {
                    _ if missing => tr(l, "OpenRGB nicht gefunden. Lade es mit scripts\\get-openrgb.ps1 nach:", "OpenRGB not found. Download it with scripts\\get-openrgb.ps1 to:").to_string(),
                    Some(e) if e.contains("not implemented") => tr(l, "Beleuchtung noch nicht bereit", "Lighting is not ready yet").to_string(),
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
                    retry = ui::pill_button(ui, tr(l, "Erneut versuchen", "Try again"), true, 0.0).clicked();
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
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Geräte", "Devices"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(muted(tr(l, "OpenRGB verbunden", "OpenRGB connected")));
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
                tr(l, "Änderungen gelten sofort, der Starter (glasleiste) muss im Tray laufen", "Changes apply at once, the starter (glasleiste) must run in the tray"),
                tr(l, "Beleuchtung: steuert RGB über OpenRGB, ohne dessen Fenster", "Lighting: controls RGB through OpenRGB, without its window"),
                tr(l, "Fenster schließen beendet dieses Programm, die Glas-Wirkung bleibt", "Closing the window ends this program, the glass look stays"),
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
                    Tab::Akku => self.tab_akku(ui),
                    Tab::Licht => self.tab_licht(ui),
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
