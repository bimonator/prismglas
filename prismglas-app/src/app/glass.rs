//! Glass tab: pick a part of Windows by its picture, then pick a look by its picture. Controls that do nothing are not shown.

use super::*;
use crate::config::{alpha_to_pct, pct_to_alpha, Layer, Look, Mode, SEARCH_MIN_PCT};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    All,
    Taskbar,
    Start,
    Search,
    Settings,
    Explorer,
}

impl Area {
    const ALL: [Area; 6] = [Area::All, Area::Taskbar, Area::Start, Area::Search, Area::Settings, Area::Explorer];

    fn name(self, l: Lang) -> &'static str {
        match self {
            Area::All => tr(l, "Alles", "Everything"),
            Area::Taskbar => tr(l, "Taskleiste", "Taskbar"),
            Area::Start => tr(l, "Startmenü", "Start menu"),
            Area::Search => tr(l, "Suche", "Search"),
            Area::Settings => tr(l, "Einstellungen", "Settings"),
            Area::Explorer => tr(l, "Explorer", "Explorer"),
        }
    }

    /// What it is, for people who do not know the names Windows gives things.
    fn what(self, l: Lang) -> &'static str {
        match self {
            Area::All => "",
            Area::Taskbar => tr(l, "Die Leiste am Bildschirmrand mit deinen Programmen und der Uhr", "The bar at the edge of the screen with your programs and the clock"),
            Area::Start => tr(l, "Öffnet sich mit der Windows-Taste, hier startest du Programme", "Opens with the Windows key, starts your programs"),
            Area::Search => tr(l, "Findet Programme und Dateien, sobald du lostippst", "Finds programs and files as soon as you type"),
            Area::Settings => tr(l, "WLAN, Ton, Bildschirm: hier stellst du Windows ein", "Wi-Fi, sound, display: where you set up Windows"),
            Area::Explorer => tr(l, "Der Dateimanager mit deinen Ordnern, Bildern und Downloads", "The file manager with your folders, pictures and downloads"),
        }
    }

    fn icon(self) -> ui::Icon {
        match self {
            Area::All | Area::Taskbar => ui::Icon::Taskbar,
            Area::Start => ui::Icon::Start,
            Area::Search => ui::Icon::Search,
            Area::Settings => ui::Icon::Gear,
            Area::Explorer => ui::Icon::Folder,
        }
    }

    /// The taskbar stands for `All`.
    fn layer(self, g: &mut Glass) -> &mut Layer {
        match self {
            Area::All | Area::Taskbar => &mut g.taskbar,
            Area::Start => &mut g.start,
            Area::Search => &mut g.search,
            Area::Settings => &mut g.settings,
            Area::Explorer => &mut g.explorer,
        }
    }

    /// The search is only text, a clear one could not be read. Explorer's header is Windows' own glass: on or off.
    fn looks(self) -> &'static [Look] {
        if matches!(self, Area::Search | Area::Explorer) {
            &[Look::Original, Look::Glass]
        } else {
            &Look::ALL
        }
    }

    fn current(self, g: &Glass) -> Option<Look> {
        if self == Area::All {
            return Look::detect(g);
        }
        Some(match self.layer(&mut g.clone()).mode {
            Mode::Default => Look::Original,
            Mode::Clear if self != Area::Explorer => Look::Clear,
            _ => Look::Glass,
        })
    }

    fn choose(self, look: Look, g: &mut Glass) {
        if self == Area::All {
            return look.apply(g);
        }
        let l = self.layer(g);
        l.mode = match look {
            Look::Original => Mode::Default,
            Look::Clear => Mode::Clear,
            Look::Glass => Mode::Acrylic,
        };
        if look == Look::Glass && l.alpha < pct_to_alpha(20) {
            l.alpha = pct_to_alpha(45); // otherwise it would look like "Clear"
        }
    }

    /// Strength and colour, for `All` on every surface.
    fn tint(self, rgb: [u8; 3], pct: u8, g: &mut Glass) {
        let one = [self];
        for a in if self == Area::All { &Area::ALL[1..] } else { &one[..] } {
            let l = a.layer(g);
            l.rgb = rgb;
            l.alpha = pct_to_alpha(if *a == Area::Search { pct.max(SEARCH_MIN_PCT) } else { pct });
        }
    }
}

/// Wallpaper of the pictures, 160 x 100 units: (x, y, radius, colour). Strong shapes, so clear and frosted differ at a glance.
const BLOBS: [(f32, f32, f32, [u8; 3]); 3] = [(38.0, 40.0, 34.0, [232, 74, 128]), (124.0, 72.0, 40.0, [44, 132, 240]), (96.0, 12.0, 22.0, [250, 176, 72])];
const NIGHT: Color32 = Color32::from_rgb(30, 34, 62);

/// Small desktop in which `area` (and the taskbar) look like `g` says.
fn scene(p: &Painter, rect: Rect, l: Lang, area: Area, g: &Glass) {
    desktop(p, rect, l, 160.0, &[(area, egui::Vec2::ZERO)], g);
}

/// Big desktop with every window at once: units wide and high, and how far each window moves from its place in the small one.
const MAP: egui::Vec2 = vec2(280.0, 170.0);
const WINDOWS: [(Area, egui::Vec2); 4] = [(Area::Explorer, vec2(-8.0, -76.0)), (Area::Settings, vec2(128.0, -76.0)), (Area::Start, vec2(-8.0, 0.0)), (Area::Search, vec2(128.0, 0.0))];

/// Place of a window in units, `h` = height of the desktop.
fn window(area: Area, h: f32) -> Rect {
    let (x, w) = match area {
        Area::Start => (42.0, 76.0),
        Area::Search => (24.0, 112.0),
        _ => (20.0, 120.0),
    };
    Rect::from_min_size(pos2(x, h - 80.0), vec2(w, 60.0))
}

fn desktop(p: &Painter, rect: Rect, l: Lang, wide: f32, windows: &[(Area, egui::Vec2)], g: &Glass) {
    let k = rect.width() / wide;
    let h = rect.height() / k;
    let shift = std::cell::Cell::new(egui::Vec2::ZERO);
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(rect.min + (vec2(x, y) + shift.get()) * k, vec2(w, h) * k);
    let big = if wide > 160.0 { 1.6 } else { 1.0 };
    let p = &p.with_clip_rect(rect.intersect(p.clip_rect()));
    let blob = |p: &Painter, soft: bool| {
        p.rect_filled(rect, 0, NIGHT);
        for (x, y, r, c) in BLOBS {
            let c0 = rect.min + vec2(x * wide / 160.0, y * h / 100.0) * k;
            let r = r * big;
            if soft {
                for i in 0..10 {
                    p.circle_filled(c0, r * k * (1.45 - 0.1 * i as f32), Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 34));
                }
            } else {
                p.circle_filled(c0, r * k, rgb(c));
            }
        }
    };
    blob(p, false);
    // `sharp`: "clear" really is see-through there, windows keep the frosted backdrop without a tint.
    let surface = |r: Rect, l: &Layer, sharp: bool| {
        match l.mode {
            Mode::Default => _ = p.rect_filled(r, 3.0 * k, Color32::from_rgb(36, 36, 40)),
            Mode::Clear if sharp => {}
            m => {
                blob(&p.with_clip_rect(r.intersect(p.clip_rect())), true);
                let a = if m == Mode::Clear { 24 } else { l.alpha };
                p.rect_filled(r, 0, Color32::from_rgba_unmultiplied(l.rgb[0], l.rgb[1], l.rgb[2], a));
            }
        }
        p.rect_stroke(r, if l.mode == Mode::Default { 3.0 * k } else { 0.0 }, Stroke::new(1.0, Color32::from_white_alpha(60)), StrokeKind::Inside);
    };
    let bit = |x: f32, y: f32, w: f32, h: f32, a: u8| _ = p.rect_filled(at(x, y, w, h), 1.5 * k, Color32::from_white_alpha(a));
    let word = |x: f32, y: f32, size: f32, t: &str, a: u8| _ = p.text(at(x, y, 0.0, 0.0).min, Align2::LEFT_CENTER, t, FontId::proportional(size * k), Color32::from_white_alpha(a));
    let color = |x: f32, y: f32, w: f32, h: f32, c: Color32| _ = p.rect_filled(at(x, y, w, h), 1.5 * k, c);
    let folder = |x: f32, y: f32, z: f32| {
        color(x, y, 6.0 * z, 4.0 * z, Color32::from_rgb(222, 160, 40));
        color(x, y + 1.6 * z, 13.0 * z, 8.6 * z, Color32::from_rgb(255, 202, 74));
    };
    let logo = |x: f32, y: f32| {
        for (a, b) in [(0.0, 0.0), (3.8, 0.0), (0.0, 3.8), (3.8, 3.8)] {
            p.rect_filled(at(x + a, y + b, 3.3, 3.3), 0, Color32::from_rgb(76, 178, 255));
        }
    };
    const APPS: [Color32; 6] = [Color32::from_rgb(64, 156, 255), Color32::from_rgb(52, 199, 123), Color32::from_rgb(255, 122, 80), Color32::from_rgb(176, 122, 255), Color32::from_rgb(255, 196, 64), Color32::from_rgb(240, 92, 140)];
    surface(Rect::from_min_max(pos2(rect.left(), rect.bottom() - 14.0 * k), rect.max), &g.taskbar, true);
    let mid = wide / 2.0;
    logo(mid - 27.0, h - 10.6);
    folder(mid - 15.5, h - 10.4, 0.62);
    for i in 0..3 {
        color(mid - 3.5 + 11.0 * i as f32, h - 10.5, 7.0, 7.0, APPS[i]);
    }
    word(wide - 19.0, h - 7.0, 5.4, "12:45", 230);
    let top = h - 20.0 - 60.0;
    for (area, by) in windows {
        shift.set(*by);
        match area {
            Area::Taskbar => {}
            Area::Start => {
                surface(at(42.0, top, 76.0, 60.0), &g.start, true);
                bit(48.0, top + 5.0, 64.0, 7.0, 60);
                word(56.0, top + 8.6, 4.8, tr(l, "Suchen", "Search"), 170);
                p.circle_stroke(at(52.0, top + 8.3, 0.0, 0.0).min, 1.5 * k, Stroke::new(0.7 * k, Color32::from_white_alpha(220)));
                word(48.0, top + 17.5, 5.0, tr(l, "Angeheftet", "Pinned"), 230);
                for i in 0..8 {
                    let (x, y) = (50.0 + 16.5 * (i % 4) as f32, top + 22.5 + 17.0 * (i / 4) as f32);
                    color(x, y, 10.0, 10.0, APPS[(i * 5 + 1) % 6]);
                    bit(x, y + 11.5, 10.0, 1.6, 140);
                }
            }
            Area::Search => {
                surface(at(24.0, top, 112.0, 60.0), &g.search, true);
                bit(30.0, top + 5.0, 100.0, 9.0, 60);
                p.circle_stroke(at(35.0, top + 9.2, 0.0, 0.0).min, 1.9 * k, Stroke::new(0.8 * k, Color32::from_white_alpha(230)));
                p.line_segment([at(36.4, top + 10.6, 0.0, 0.0).min, at(38.2, top + 12.4, 0.0, 0.0).min], Stroke::new(0.8 * k, Color32::from_white_alpha(230)));
                word(41.0, top + 9.6, 5.6, tr(l, "foto|", "photo|"), 240);
                for (i, t) in [tr(l, "Fotos", "Photos"), tr(l, "Fotoalbum", "Photo album"), tr(l, "Fotodrucker", "Photo printer")].into_iter().enumerate() {
                    let y = top + 19.0 + 13.0 * i as f32;
                    color(31.0, y, 8.0, 8.0, APPS[(i * 2 + 3) % 6]);
                    word(43.0, y + 4.2, 5.4, t, 220);
                }
                bit(92.0, top + 18.0, 38.0, 36.0, 40);
                color(103.0, top + 24.0, 16.0, 16.0, APPS[3]);
                bit(101.0, top + 44.0, 20.0, 3.0, 170);
            }
            Area::Settings => {
                surface(at(20.0, top, 120.0, 60.0), &g.settings, false);
                word(26.0, top + 7.5, 5.8, tr(l, "Einstellungen", "Settings"), 240);
                for i in 0..5 {
                    color(26.0, top + 14.5 + 8.6 * i as f32, 5.0, 5.0, APPS[i]);
                    bit(33.0, top + 15.5 + 8.6 * i as f32, 18.0, 3.0, 130);
                }
                for (i, t) in [tr(l, "WLAN", "Wi-Fi"), "Bluetooth", tr(l, "Nachtmodus", "Night light")].into_iter().enumerate() {
                    let y = top + 14.0 + 14.6 * i as f32;
                    bit(58.0, y, 76.0, 12.0, 34);
                    word(62.0, y + 6.2, 5.4, t, 225);
                    let on = i != 2;
                    p.rect_filled(at(119.0, y + 3.0, 11.0, 6.0), 3.0 * k, if on { ui::ACCENT } else { Color32::from_white_alpha(70) });
                    p.circle_filled(at(if on { 127.0 } else { 122.0 }, y + 6.0, 0.0, 0.0).min, 2.1 * k, Color32::WHITE);
                }
            }
            Area::All | Area::Explorer => {
                // Only the header of a folder window is glass, the rest stays as Windows draws it.
                surface(at(20.0, top, 120.0, 60.0), &Layer { mode: Mode::Default, ..g.explorer }, false);
                surface(at(20.0, top, 120.0, 14.0), &g.explorer, false);
                folder(25.0, top + 4.0, 0.56);
                word(35.0, top + 7.2, 5.6, tr(l, "Dieser PC", "This PC"), 240);
                for up in [1.0, -1.0] {
                    // The cross that closes the window.
                    let c = at(132.0, top + 7.0, 0.0, 0.0).min;
                    p.line_segment([c + vec2(-1.8, -1.8 * up) * k, c + vec2(1.8, 1.8 * up) * k], Stroke::new(0.8 * k, Color32::from_white_alpha(200)));
                }
                for i in 0..4 {
                    folder(26.0, top + 18.0 + 10.0 * i as f32, 0.42);
                    bit(34.0, top + 19.0 + 10.0 * i as f32, 14.0, 3.0, 120);
                }
                for (i, t) in [tr(l, "Bilder", "Pictures"), tr(l, "Musik", "Music"), "Videos", tr(l, "Dokumente", "Documents"), "Downloads", "Desktop"].into_iter().enumerate() {
                    let (x, y) = (60.0 + 27.0 * (i % 3) as f32, top + 17.0 + 21.0 * (i / 3) as f32);
                    folder(x, y, 1.05);
                    p.text(at(x + 6.8, y + 15.0, 0.0, 0.0).min, Align2::CENTER_CENTER, t, FontId::proportional(4.6 * k), Color32::from_white_alpha(215));
                }
            }
        }
    }
}

/// The desktop in the middle, and beside every part what it is. Picture and explanations are one control: both can be clicked.
fn map(ui: &mut Ui, l: Lang, sel: Area, g: &Glass) -> Option<Area> {
    const GAP: f32 = 16.0;
    const BAR: f32 = 48.0;
    let all = ui.available_width();
    let side = (all * 0.235).clamp(148.0, 240.0);
    let wide = (all - 2.0 * (side + GAP)).min(720.0);
    let k = wide / MAP.x;
    let high = MAP.y * k;
    let (whole, base) = ui.allocate_exact_size(vec2(all, high + 8.0 + BAR), Sense::hover());
    let rect = Rect::from_min_size(pos2(whole.center().x - wide / 2.0, whole.top()), vec2(wide, high));
    let p = ui.painter().clone();
    desktop(&p, rect, l, MAP.x, &WINDOWS, g);
    let units = |r: Rect| Rect::from_min_max(rect.min + r.min.to_vec2() * k, rect.min + r.max.to_vec2() * k);
    let bar = Rect::from_min_max(pos2(0.0, MAP.y - 14.0), pos2(MAP.x, MAP.y));
    let half = (high - 8.0) / 2.0;
    let mut hit = None;
    for (i, (a, part)) in WINDOWS.iter().map(|(a, by)| (*a, window(*a, MAP.y).translate(*by))).chain([(Area::Taskbar, bar)]).enumerate() {
        let (part, left) = (units(part), i % 2 == 0);
        let note = if a == Area::Taskbar {
            Rect::from_min_size(rect.left_bottom() + vec2(0.0, 8.0), vec2(wide, BAR))
        } else {
            let x = if left { rect.left() - GAP - side } else { rect.right() + GAP };
            Rect::from_min_size(pos2(x, rect.top() + (half + 8.0) * (i / 2) as f32), vec2(side, half))
        };
        let there = ui.interact(part, base.id.with(("part", a as u8)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = sel == a || sel == Area::All;
        let tile = ui
            .scope_builder(egui::UiBuilder::new().max_rect(note), |ui| {
                ui::tile(ui, note.size(), 12.0, on, |p, r| {
                    let text = |t: &str, z: f32, bold: bool, c: Color32, w: f32| {
                        let font = if bold { FontId::new(z, FontFamily::Name(ui::SEMIBOLD.into())) } else { FontId::proportional(z) };
                        p.layout(t.into(), font, c, w)
                    };
                    ui::icon_at(p, r.min + vec2(12.0, 12.0), 1.0, a.icon(), ui::text());
                    p.galley(r.min + vec2(44.0, 14.0), text(a.name(l), 14.0, true, ui::text(), r.width() - 52.0), ui::text());
                    if a == Area::Taskbar {
                        let g = text(a.what(l), 12.0, false, ui::text2(), r.width() - 140.0);
                        p.galley(pos2(r.left() + 132.0, r.center().y - g.size().y / 2.0), g, ui::text2());
                    } else {
                        p.galley(r.min + vec2(12.0, 44.0), text(a.what(l), 12.0, false, ui::text2(), r.width() - 24.0), ui::text2());
                    }
                })
            })
            .inner;
        tile.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel == a, a.name(l)));
        let over = there.hovered() || tile.hovered() || tile.has_focus();
        let c = if on { ui::ACCENT } else { Color32::from_white_alpha(if over { 230 } else { 0 }) };
        p.rect_stroke(part, 4, Stroke::new(2.0, c), StrokeKind::Outside);
        // The line that ties the words to the picture.
        let c = if on { ui::ACCENT } else { ui::w(if over { 200 } else { 70 }) };
        let ends = if a == Area::Taskbar {
            [pos2(rect.center().x, part.bottom()), pos2(rect.center().x, note.top())]
        } else if left {
            [pos2(note.right(), part.center().y), pos2(part.left(), part.center().y)]
        } else {
            [pos2(note.left(), part.center().y), pos2(part.right(), part.center().y)]
        };
        p.line_segment(ends, Stroke::new(2.0, c));
        if there.clicked() || tile.clicked() {
            hit = Some(a);
        }
    }
    hit
}

/// Picture with a word below it.
fn picture(ui: &mut Ui, l: Lang, size: egui::Vec2, sel: bool, label: &str, area: Area, g: &Glass) -> egui::Response {
    let r = ui::tile(ui, size, 12.0, sel, |p, r| {
        let pic = Rect::from_min_max(r.min + vec2(8.0, 8.0), pos2(r.right() - 8.0, r.bottom() - 32.0));
        scene(p, pic, l, area, g);
        p.text(pos2(r.center().x, r.bottom() - 16.0), Align2::CENTER_CENTER, label, FontId::proportional(14.0), if sel { ui::text() } else { ui::text2() });
    });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, label));
    r
}

impl App {
    pub(super) fn tab_glas(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let old = self.glass;
        let gap = 8.0;
        let cell = |ui: &Ui, n: f32| ((ui.available_width() - (n - 1.0) * gap) / n).floor();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Was soll anders aussehen?", "What should look different?"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::pill_button(ui, tr(l, "Alles auf einmal", "Everything at once"), self.area == Area::All, 0.0).clicked() {
                        self.area = Area::All;
                    }
                });
            });
            if let Some(a) = map(ui, l, self.area, &old) {
                self.area = a;
            }
        });
        ui.add_space(4.0);
        let (area, g) = (self.area, &mut self.glass);
        ui::enter(ui, "area", area as u64, |ui| card(ui, |ui| {
            ui.heading(area.name(l));
            if area == Area::Explorer {
                ui.label(dim(tr(l, "Tab- und Adressleiste", "Tab and address bar")));
            }
            let cur = area.current(g);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let w = cell(ui, 3.0).min(400.0);
                for look in area.looks() {
                    let label = match look {
                        Look::Original => tr(l, "Original", "Original"),
                        Look::Clear => tr(l, "Klar", "Clear"),
                        Look::Glass => tr(l, "Glas", "Glass"),
                    };
                    let mut preview = old;
                    if cur != Some(*look) {
                        area.choose(*look, &mut preview);
                    }
                    if picture(ui, l, vec2(w, (w - 16.0) * 0.62 + 40.0), cur == Some(*look), label, area, &preview).clicked() && cur != Some(*look) {
                        area.choose(*look, g);
                    }
                }
            });
            if area != Area::Explorer && area.current(g) == Some(Look::Glass) {
                let now = *area.layer(g);
                let (mut c, mut pct) = (now.rgb, alpha_to_pct(now.alpha));
                ui.horizontal(|ui| {
                    row_label(ui, tr(l, "Stärke", "Strength"));
                    ui::slider(ui, &mut pct, SLIDER_W);
                    ui.add_space(24.0);
                    ui.label(tr(l, "Farbe", "Color"));
                    ui.add_space(8.0);
                    color_row(ui, &mut c);
                });
                if (c, pct) != (now.rgb, alpha_to_pct(now.alpha)) {
                    area.tint(c, pct, g);
                }
            }
            if area == Area::Taskbar && g.taskbar.mode != Mode::Default {
                ui.horizontal(|ui| ui::toggle_end(ui, tr(l, "Trennlinie oben", "Line on top"), &mut g.line));
            }
        }));
        if self.glass != old {
            self.glass_d.poke();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices() {
        let mut g = Glass::default();
        for a in Area::ALL {
            for look in a.looks() {
                a.choose(*look, &mut g);
                assert_eq!(a.current(&g), Some(*look), "{a:?}");
            }
        }
        Area::All.choose(Look::Glass, &mut g);
        Area::All.tint([1, 2, 3], 10, &mut g);
        assert_eq!((alpha_to_pct(g.explorer.alpha), alpha_to_pct(g.search.alpha), g.start.rgb), (10, SEARCH_MIN_PCT, [1, 2, 3]));
        g.settings = Layer { mode: Mode::Clear, rgb: [0; 3], alpha: 0 };
        Area::Settings.choose(Look::Glass, &mut g);
        assert!(g.settings.alpha > 0, "glass must differ from clear");
    }
}
