//! Lighting tab: devices, case picture with one look per connector, effect, color.

use super::*;
use crate::config::{Light, Place, DEFAULT_LEDS};
use crate::rgbwork::Cmd;

/// A forgotten blink test ends by itself.
const BLINK: Duration = Duration::from_secs(30);

fn place_label(l: Lang, p: Place) -> &'static str {
    match p {
        Place::Top => tr(l, "Oben", "Top"),
        Place::Rear => tr(l, "Hinten", "Rear"),
        Place::Cooler => tr(l, "CPU", "CPU"),
        Place::Memory => "RAM",
        Place::Graphics => tr(l, "Grafikkarte", "Graphics card"),
        Place::Front => tr(l, "Vorne", "Front"),
        Place::Bottom => tr(l, "Unten", "Bottom"),
    }
}

const CASE: egui::Vec2 = vec2(264.0, 272.0);

/// Side view into an open case: rear at the left, front at the right.
fn place_rect(p: Place) -> Rect {
    let (x, y, w, h) = match p {
        Place::Top => (64.0, 12.0, 120.0, 28.0),
        Place::Rear => (12.0, 56.0, 56.0, 64.0),
        Place::Cooler => (84.0, 60.0, 56.0, 56.0),
        Place::Memory => (152.0, 52.0, 36.0, 72.0),
        Place::Graphics => (28.0, 144.0, 160.0, 40.0),
        Place::Front => (200.0, 52.0, 52.0, 168.0),
        Place::Bottom => (28.0, 232.0, 160.0, 28.0),
    };
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

/// The case; every place shows the light of its connector. `lit` = look per place, `sel` = outlined place. Returns the clicked one.
fn case_picture(ui: &mut Ui, l: Lang, lit: &[(Place, Light)], sel: Option<Place>, placing: bool) -> Option<Place> {
    let (rect, base) = ui.allocate_exact_size(CASE, Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 12, Color32::from_black_alpha(56));
    p.rect_stroke(rect, 12, Stroke::new(1.0, ui::w(46)), StrokeKind::Inside);
    let mut hit = None;
    for pl in Place::ALL {
        let r = place_rect(pl).translate(rect.min.to_vec2());
        let resp = ui.interact(r, base.id.with(pl as u8), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, place_label(l, pl)));
        let light = lit.iter().find(|x| x.0 == pl).map(|x| x.1);
        p.rect_filled(r, 8, ui::w(if resp.hovered() { 30 } else { 14 }));
        // Strip of light at the lower edge, so the label stays readable on any color.
        let strip = Rect::from_min_max(pos2(r.left() + 6.0, r.bottom() - 12.0), pos2(r.right() - 6.0, r.bottom() - 6.0));
        if let Some(x) = light {
            p.add(light_shape(strip, x.kind, x.color));
        }
        let (stroke, wide) = if sel == Some(pl) || resp.has_focus() { (ui::ACCENT, 2.0) } else { (ui::w(if placing { 110 } else { 40 }), 1.0) };
        p.rect_stroke(r, 8, Stroke::new(wide, stroke), StrokeKind::Inside);
        let g = p.layout(place_label(l, pl).into(), FontId::proportional(12.0), if light.is_some() { ui::text() } else { ui::text2() }, r.width() - 4.0);
        let dy = if light.is_some() { 5.0 } else { 0.0 };
        p.galley(r.center() - g.size() / 2.0 - vec2(0.0, dy), g, ui::text());
        if resp.clicked() {
            hit = Some(pl);
        }
    }
    hit
}

impl App {
    fn light_key(&self) -> String {
        self.devices.iter().position(|d| d.index == self.sel_dev).and_then(|i| self.keys.get(i).cloned()).unwrap_or_default()
    }

    /// Show the saved look again (also ends the blinking).
    pub(super) fn send_lights(&mut self) {
        self.blink = None;
        for (d, key) in self.devices.iter().zip(&self.keys) {
            if let (Some(w), true) = (&self.worker, self.rgb_dirty.remove(&d.index)) {
                w.send(Cmd::Apply { device: d.index, cfg: self.rgb.device(key).cloned().unwrap_or_default() });
            }
        }
    }

    /// The lighting component is missing, starting or broken.
    fn light_setup_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let RgbStatus::Failed(e) = &self.status else {
            card(ui, |ui| ui.label(tr(l, "Suche Geräte", "Looking for devices")));
            return;
        };
        let missing = e.is_none();
        let setup = lightsetup::get(&self.light_setup);
        if missing && setup == lightsetup::Setup::Idle && self.paths.openrgb.join("OpenRGB.exe").is_file() {
            self.status = RgbStatus::Idle; // the setup just finished
            return;
        }
        let (mut go, mut retry) = (false, false);
        card(ui, |ui| {
            ui.heading(tr(l, "Beleuchtung", "Lighting"));
            if setup == lightsetup::Setup::Running {
                ui.label(tr(l, "Wird eingerichtet, das dauert einen Moment", "Setting up, this takes a moment"));
                return;
            }
            ui.label(if missing { tr(l, "Für die Beleuchtung fehlt noch eine Komponente", "Lighting needs one more component") } else { tr(l, "Beleuchtung nicht verfügbar", "Lighting unavailable") });
            if let lightsetup::Setup::Failed(f) = setup {
                ui.colored_label(ui::err(), match f {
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
    }

    pub(super) fn tab_licht(&mut self, ui: &mut Ui) {
        if !matches!(self.status, RgbStatus::Ready) {
            return self.light_setup_card(ui);
        }
        if let Some(t) = self.blink {
            match BLINK.checked_sub(t.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => self.send_lights(),
            }
        }
        self.device_card(ui);
        let key = self.light_key();
        if key.is_empty() {
            return;
        }
        let zones = self.zones.get(&self.sel_dev).cloned().unwrap_or_default();
        let mut cfg = self.rgb.device(&key).cloned().unwrap_or_default();
        cfg.key = key.clone();
        let before = cfg.clone();
        if zones.len() > 1 && self.devices.iter().any(|d| d.index == self.sel_dev && d.kind == "Motherboard") {
            ui.add_space(4.0);
            self.case_card(ui, &zones, &mut cfg);
        } else {
            self.sel_zone = None;
        }
        ui.add_space(4.0);
        let mut light = self.sel_zone.as_ref().map_or(cfg.light, |z| cfg.light_of(z));
        if self.effect_cards(ui, &mut light) {
            match &self.sel_zone {
                Some(z) => cfg.zone_mut(z).own = Some(light),
                None => {
                    cfg.light = light;
                    cfg.zones.iter_mut().for_each(|z| z.own = None); // "everything" means everything
                }
            }
        }
        ui.add_space(4.0);
        // The boards hold the last color on standby power, and Windows starts no program while it shuts down.
        ui.label(dim(tr(self.lang, "Licht nach dem Herunterfahren noch an? Im BIOS „LEDs in Sleep, Hibernation, and Soft Off States“ ausschalten (Gigabyte).", "Lights still on after shutdown? Turn off \"LEDs in Sleep, Hibernation, and Soft Off States\" in the BIOS (Gigabyte).")));
        if cfg != before {
            *self.rgb.device_mut(&key) = cfg;
            self.rgb_dirty.insert(self.sel_dev);
            self.rgb_d.poke();
        }
    }

    fn device_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (mut pick, mut all) = (None, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Geräte", "Devices"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.devices.len() > 1 {
                        all = ui::pill_button(ui, tr(l, "Für alle Geräte übernehmen", "Use on all devices"), false, 0.0).clicked();
                    }
                });
            });
            if self.devices.is_empty() {
                ui.label(tr(l, "Keine Geräte gefunden", "No devices found"));
            }
            for d in &self.devices {
                let sel = d.index == self.sel_dev;
                let r = ui::tile(ui, vec2(ui.available_width(), 40.0), 8.0, sel, |p, r| {
                    p.text(r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, &d.name, FontId::proportional(14.0), ui::text());
                    p.text(r.right_center() - vec2(16.0, 0.0), Align2::RIGHT_CENTER, kind_label(l, &d.kind), FontId::proportional(14.0), ui::text2());
                });
                if r.clicked() && !sel {
                    pick = Some(d.index);
                }
            }
        });
        if let Some(i) = pick {
            if self.blink.is_some() {
                self.send_lights();
            }
            (self.sel_dev, self.sel_zone) = (i, None);
        }
        if all {
            let key = self.light_key();
            let light = self.rgb.device(&key).map_or_else(Light::default, |d| self.sel_zone.as_ref().map_or(d.light, |z| d.light_of(z)));
            for (d, key) in self.devices.iter().zip(&self.keys) {
                let c = self.rgb.device_mut(key);
                c.light = light;
                c.zones.iter_mut().for_each(|z| z.own = None);
                self.rgb_dirty.insert(d.index);
            }
            self.rgb_d.poke();
        }
    }

    /// Case picture at the left, the connectors at the right. The user tells where a connector shines; the board cannot know.
    fn case_card(&mut self, ui: &mut Ui, zones: &[ZoneInfo], cfg: &mut crate::config::DeviceCfg) {
        let l = self.lang;
        let lit: Vec<(Place, Light)> = zones.iter().filter_map(|z| Some((cfg.zone(&z.name)?.place?, cfg.light_of(&z.name)))).collect();
        let place_of = |cfg: &crate::config::DeviceCfg, n: &str| cfg.zone(n).and_then(|z| z.place);
        let sel_place = self.sel_zone.as_ref().and_then(|z| place_of(cfg, z));
        let (mut pick, mut blink, mut stop) = (None, None, false);
        card(ui, |ui| {
            ui.heading(tr(l, "Was willst du beleuchten?", "What do you want to light?"));
            ui.horizontal_top(|ui| {
                let hit = case_picture(ui, l, &lit, sel_place, self.blink.is_some());
                if let Some(p) = hit {
                    match &self.sel_zone {
                        Some(z) if self.blink.is_some() || sel_place.is_none() => {
                            cfg.zone_mut(z).place = Some(p);
                            stop = true;
                        }
                        // Several connectors may shine at one place: every click takes the next one.
                        _ => {
                            let here: Vec<&ZoneInfo> = zones.iter().filter(|z| place_of(cfg, &z.name) == Some(p)).collect();
                            let next = here.iter().position(|z| Some(&z.name) == self.sel_zone.as_ref()).map_or(0, |i| i + 1);
                            pick = here.get(next).or(here.first()).map(|z| Some(z.name.clone()));
                        }
                    }
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let mut row = |ui: &mut Ui, name: Option<&str>, title: &str, light: Option<Light>| {
                        let sel = self.sel_zone.as_deref() == name;
                        let r = ui::tile(ui, vec2(ui.available_width(), 32.0), 8.0, sel, |p, r| {
                            p.text(r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(14.0), ui::text());
                            if let (Some(n), Some(x)) = (name, light) {
                                p.add(light_shape(Rect::from_center_size(r.right_center() - vec2(24.0, 0.0), vec2(24.0, 8.0)), x.kind, x.color));
                                p.text(r.right_center() - vec2(48.0, 0.0), Align2::RIGHT_CENTER, n, FontId::proportional(12.0), ui::text3());
                            }
                        });
                        if r.clicked() && !sel {
                            pick = Some(name.map(String::from));
                        }
                    };
                    row(ui, None, tr(l, "Alles zusammen", "Everything"), None);
                    for z in zones {
                        let title = place_of(cfg, &z.name).map_or(tr(l, "Anschluss ohne Platz", "Connector without a place"), |p| place_label(l, p));
                        row(ui, Some(&z.name), title, Some(cfg.light_of(&z.name)));
                    }
                    ui.add_space(4.0);
                    let Some(z) = self.sel_zone.as_ref().and_then(|n| zones.iter().find(|z| z.name == *n)) else {
                        return;
                    };
                    ui.horizontal(|ui| {
                        if self.blink.is_some() {
                            stop |= ui::pill_button(ui, tr(l, "Stopp", "Stop"), false, 0.0).clicked();
                            ui.label(tr(l, "Klick im Bild an, wo es blinkt", "Click in the picture where it blinks"));
                        } else if ui::pill_button(ui, tr(l, "Wo ist das? Blinken lassen", "Where is it? Let it blink"), sel_place.is_none(), 0.0).clicked() {
                            blink = Some(z.index);
                        }
                    });
                    if z.resizable() {
                        self.led_count(ui, z, cfg);
                    }
                });
            });
        });
        if let Some(p) = pick {
            stop |= self.blink.is_some();
            self.sel_zone = p;
        }
        if stop {
            // A change of `cfg` is sent by the caller; otherwise the saved look has to come back here.
            self.rgb_dirty.insert(self.sel_dev);
            self.send_lights();
        }
        if let Some(zone) = blink {
            self.blink = Some(Instant::now());
            self.rgb_dirty.insert(self.sel_dev);
            if let Some(w) = &self.worker {
                w.send(Cmd::Identify { device: self.sel_dev, zone });
            }
        }
    }

    fn led_count(&self, ui: &mut Ui, z: &ZoneInfo, cfg: &mut crate::config::DeviceCfg) {
        let l = self.lang;
        let mut n = cfg.leds_of(&z.name).clamp(z.leds_min, z.leds_max);
        let before = n;
        ui.horizontal(|ui| {
            ui.label(tr(l, "Anzahl der LEDs", "Number of LEDs"));
            ui.add(egui::DragValue::new(&mut n).range(z.leds_min..=z.leds_max));
        });
        let mut items = vec![(24, tr(l, "3 Lüfter", "3 fans")), (DEFAULT_LEDS, tr(l, "Streifen", "Strip")), (0, tr(l, "Nichts", "Nothing"))];
        if !items.iter().any(|p| p.0 == n) {
            items.push((n, tr(l, "Eigene Zahl", "Custom")));
        }
        ui::segmented(ui, &mut n, &items, false);
        if n != before {
            cfg.zone_mut(&z.name).leds = Some(n);
        }
    }

    /// Effect, color, brightness, speed of what is selected. True on a change.
    fn effect_cards(&self, ui: &mut Ui, s: &mut Light) -> bool {
        let l = self.lang;
        let before = *s;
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
                    if effect_tile(ui, vec2(w, 88.0), k, s.color, tr(l, de, en), s.kind == k).clicked() {
                        s.kind = k;
                    }
                }
            });
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.add_enabled_ui(s.kind.uses_color(), |ui| {
                ui.horizontal(|ui| {
                    row_label(ui, tr(l, "Farbe", "Color"));
                    color_row(ui, &mut s.color);
                });
            });
            ui.horizontal(|ui| {
                row_label(ui, tr(l, "Helligkeit", "Brightness"));
                ui::slider(ui, &mut s.brightness, SLIDER_W);
            });
            ui.add_enabled_ui(s.kind.uses_speed(), |ui| {
                ui.horizontal(|ui| {
                    row_label(ui, tr(l, "Geschwindigkeit", "Speed"));
                    ui::slider(ui, &mut s.speed, SLIDER_W);
                });
            });
            if let Some(e) = &self.rgb_err {
                ui.colored_label(ui::err(), e);
            }
        });
        *s != before
    }
}

fn light_shape(r: Rect, k: Kind, color: [u8; 3]) -> egui::Shape {
    let c = rgb(color);
    let dark = Color32::from_rgb(14, 14, 20);
    match k {
        Kind::Off => ui::rrect_grad(r, 4.0, 2, |_, _| Color32::from_rgb(20, 20, 28)),
        Kind::Static => ui::rrect_grad(r, 4.0, 2, |_, _| c),
        Kind::Breathing => ui::rrect_grad(r, 4.0, 3, |u, _| dark.lerp_to_gamma(c, 1.0 - (u * 2.0 - 1.0).abs())),
        Kind::Cycle => ui::rrect_grad(r, 4.0, 4, |u, _| hue(u)),
        Kind::Rainbow => ui::rrect_grad(r, 4.0, 13, |u, _| hue(u)),
    }
}

/// Effect tile: radius 12, padding 8, so the preview strip gets 4. The strip shows the effect as it looks on the LEDs.
fn effect_tile(ui: &mut Ui, size: egui::Vec2, k: Kind, color: [u8; 3], label: &str, sel: bool) -> egui::Response {
    ui::tile(ui, size, 12.0, sel, |p, r| {
        let pv = Rect::from_min_max(r.min + vec2(8.0, 8.0), pos2(r.max.x - 8.0, r.min.y + 48.0));
        p.add(light_shape(pv, k, color));
        p.rect_stroke(pv, 4, Stroke::new(1.0, ui::w(40)), StrokeKind::Inside);
        let col = if sel { ui::text() } else { ui::text2() };
        p.text(pos2(r.center().x, r.bottom() - 20.0), Align2::CENTER_CENTER, label, FontId::proportional(14.0), col);
    })
}

/// Fully saturated color at hue `h` (0..=1).
pub(super) fn hue(h: f32) -> Color32 {
    let ch = |o: f32| ((((h * 6.0 + o) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(ch(0.0), ch(4.0), ch(2.0))
}
