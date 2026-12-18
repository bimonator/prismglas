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
fn scene(p: &Painter, rect: Rect, area: Area, g: &Glass) {
    let k = rect.width() / 160.0;
    let h = rect.height() / k;
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(rect.min + vec2(x, y) * k, vec2(w, h) * k);
    let p = &p.with_clip_rect(rect.intersect(p.clip_rect()));
    let blob = |p: &Painter, soft: bool| {
        p.rect_filled(rect, 0, NIGHT);
        for (x, y, r, c) in BLOBS {
            let c0 = rect.min + vec2(x, y * h / 100.0) * k;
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
    surface(at(0.0, h - 14.0, 160.0, 14.0), &g.taskbar, true);
    for i in 0..5 {
        bit(54.0 + 11.0 * i as f32, h - 10.5, 7.0, 7.0, 210);
    }
    let top = h - 20.0 - 60.0;
    match area {
        Area::Taskbar => {}
        Area::Start => {
            surface(at(42.0, top, 76.0, 60.0), &g.start, true);
            bit(48.0, top + 6.0, 64.0, 6.0, 90);
            for i in 0..12 {
                bit(51.0 + 16.0 * (i % 4) as f32, top + 18.0 + 13.0 * (i / 4) as f32, 8.0, 8.0, 210);
            }
        }
        Area::Search => {
            surface(at(24.0, top, 112.0, 60.0), &g.search, true);
            bit(30.0, top + 6.0, 100.0, 8.0, 90);
            p.circle_stroke(at(34.0, top + 9.0, 0.0, 0.0).min, 2.0 * k, Stroke::new(k, Color32::from_white_alpha(230)));
            for i in 0..4 {
                bit(30.0, top + 20.0 + 9.0 * i as f32, 6.0, 6.0, 210);
                bit(40.0, top + 21.0 + 9.0 * i as f32, 40.0 - 6.0 * (i % 2) as f32, 4.0, 170);
            }
            bit(92.0, top + 20.0, 38.0, 33.0, 46);
        }
        Area::Settings => {
            surface(at(20.0, top, 120.0, 60.0), &g.settings, false);
            for i in 0..5 {
                bit(26.0, top + 8.0 + 9.5 * i as f32, 24.0, 5.0, if i == 1 { 210 } else { 110 });
            }
            for i in 0..3 {
                bit(58.0, top + 8.0 + 16.0 * i as f32, 76.0, 12.0, 40);
                p.rect_filled(at(120.0, top + 11.0 + 16.0 * i as f32, 10.0, 6.0), 3.0 * k, if i == 1 { Color32::from_white_alpha(90) } else { ui::ACCENT });
            }
        }
        Area::All | Area::Explorer => {
            // Only the header of a folder window is glass, the rest stays as Windows draws it.
            surface(at(20.0, top, 120.0, 60.0), &Layer { mode: Mode::Default, ..g.explorer }, false);
            surface(at(20.0, top, 120.0, 14.0), &g.explorer, false);
            bit(26.0, top + 5.0, 70.0, 6.0, 80);
            bit(102.0, top + 5.0, 32.0, 6.0, 80);
            for i in 0..4 {
                bit(26.0, top + 18.0 + 10.0 * i as f32, 20.0, 4.0, 130);
            }
            for i in 0..8 {
                let (x, y) = (56.0 + 20.0 * (i % 4) as f32, top + 18.0 + 20.0 * (i / 4) as f32);
                p.rect_filled(at(x, y, 13.0, 10.0), 1.5 * k, Color32::from_rgb(255, 202, 74));
                bit(x, y + 12.0, 13.0, 2.0, 170);
            }
        }
    }
}

/// Picture with a word below it.
fn picture(ui: &mut Ui, size: egui::Vec2, sel: bool, label: &str, area: Area, g: &Glass) -> egui::Response {
    let r = ui::tile(ui, size, 12.0, sel, |p, r| {
        let pic = Rect::from_min_max(r.min + vec2(8.0, 8.0), pos2(r.right() - 8.0, r.bottom() - 32.0));
        scene(p, pic, area, g);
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
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let w = cell(ui, 6.0);
            for a in Area::ALL {
                if picture(ui, vec2(w, (w - 16.0) * 0.62 + 40.0), self.area == a, a.name(l), a, &old).clicked() {
                    self.area = a;
                }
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
                let w = cell(ui, 3.0);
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
                    if picture(ui, vec2(w, (w - 16.0) * 0.62 + 40.0), cur == Some(*look), label, area, &preview).clicked() && cur != Some(*look) {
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
