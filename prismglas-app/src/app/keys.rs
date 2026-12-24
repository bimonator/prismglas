//! Own picture on the keyboard: every key is one pixel.

use super::*;
use crate::config::DeviceCfg;
use prismglas_rgb::keyboard::{Key, KEYS};

const DARK: [u8; 3] = [0, 0, 0];
/// Pixels of a drawing: `#` = lit. One character per key width, one line per row of keys. The first row has gaps and the last one the space bar, so both stay empty.
type Art = [&'static str; 6];
const HEART: Art = [".......", ".##.##.", "#######", ".#####.", "...#...", "......."];
const SMILE: Art = [".......", ".#...#.", ".......", "#.....#", ".#####.", "......."];
const ARROW: Art = [".......", "...#...", "..###..", ".#####.", "...#...", "......."];
const BOLT: Art = [".......", "...##..", "..##...", "..####.", "...##..", "......."];

/// The key under a point (in key widths). Between two keys: none.
fn key_at(x: f32, y: f32) -> Option<usize> {
    KEYS.iter().position(|k| x >= k.x && x < k.x + k.w && y >= k.y && y < k.y + 1.0)
}

/// Lays a drawing over the keys, its left edge at key width `left`. The middle of a key decides which pixel it shows.
fn draw(a: &Art, left: f32, c: [u8; 3]) -> Vec<[u8; 3]> {
    let lit = |k: &Key| {
        let x = k.x + k.w / 2.0 - left;
        x >= 0.0 && a[k.y as usize].as_bytes().get(x as usize) == Some(&b'#')
    };
    KEYS.iter().map(|k| if lit(k) { c } else { DARK }).collect()
}

fn named(names: &[&str], c: [u8; 3]) -> Vec<[u8; 3]> {
    KEYS.iter().map(|k| if names.contains(&k.name) { c } else { DARK }).collect()
}

/// From the chosen colour at the left to its opposite at the right.
fn fade(c: [u8; 3]) -> Vec<[u8; 3]> {
    KEYS.iter().map(|k| { let t = (k.x + k.w / 2.0) / 16.5; c.map(|v| (f32::from(v) * (1.0 - t) + f32::from(255 - v) * t) as u8) }).collect()
}

/// Heart for the effect tile.
pub(super) fn preview(p: &Painter, r: Rect, c: [u8; 3]) {
    p.rect_filled(r, 4, Color32::from_rgb(20, 21, 26));
    let s = r.height() / 6.0;
    let o = pos2(r.center().x - 3.5 * s, r.top());
    for (y, line) in HEART.iter().enumerate() {
        for (x, _) in line.bytes().enumerate().filter(|b| b.1 == b'#') {
            p.rect_filled(Rect::from_min_size(o + vec2(x as f32, y as f32) * s, vec2(s - 1.0, s - 1.0)), 1, rgb(c));
        }
    }
}

/// Drawing to paint on, and ready-made pictures.
pub(super) fn card(ui: &mut Ui, l: Lang, cfg: &mut DeviceCfg) {
    let color = cfg.light.color;
    if cfg.keys.len() != KEYS.len() {
        cfg.keys = draw(&HEART, 4.0, color); // something to start from
    }
    super::card(ui, |ui| {
        ui.heading(tr(l, "Eigenes Bild", "Own picture"));
        ui.label(dim(tr(l, "Jede Taste ist ein Pixel. Farbe unter „Farbe“ wählen, dann klicken oder mit gedrückter Maus malen. Noch einmal auf dieselbe Farbe löscht.", "Every key is a pixel. Pick a color under \"Color\", then click or paint with the button held. The same color again erases.")));
        let u = (ui.available_width() / 16.5).min(52.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0 * u), Sense::hover());
        let board = Rect::from_center_size(rect.center(), vec2(16.5 * u, 6.0 * u));
        let resp = ui.interact(board, ui.scope_id().with("keys"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Crosshair);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr(l, "Tastatur zum Bemalen", "Keyboard to paint on")));
        let find = |q: egui::Pos2| key_at((q.x - board.left()) / u, (q.y - board.top()) / u);
        let brush = resp.id.with("brush");
        // The first key of a stroke decides: paint, or erase if it has this colour already.
        if ui.input(|i| i.pointer.primary_pressed()) && resp.is_pointer_button_down_on() {
            if let Some(i) = resp.interact_pointer_pos().and_then(find) {
                ui.data_mut(|d| d.insert_temp(brush, if cfg.keys[i] == color { DARK } else { color }));
            }
        }
        if resp.is_pointer_button_down_on() {
            if let (Some(i), Some(c)) = (resp.interact_pointer_pos().and_then(find), ui.data(|d| d.get_temp(brush))) {
                cfg.keys[i] = c;
            }
        } else {
            ui.data_mut(|d| d.remove::<[u8; 3]>(brush));
        }
        let over = resp.hover_pos().and_then(find);
        let p = ui.painter();
        for (i, k) in KEYS.iter().enumerate() {
            let r = Rect::from_min_size(board.min + vec2(k.x, k.y) * u, vec2(k.w * u, u)).shrink(2.0);
            let t = ui.ctx().animate_bool_with_time(resp.id.with(i), over == Some(i), 0.12);
            let r = r.expand2(vec2(1.5, 1.5) * t);
            let c = cfg.keys[i];
            let on = c != DARK;
            p.rect_filled(r, 6, if on { rgb(c) } else { ui::w(14 + (16.0 * t) as u8) });
            p.rect_stroke(r, 6, Stroke::new(1.0, ui::w(if over == Some(i) { 160 } else { 40 })), StrokeKind::Inside);
            let light = u32::from(c[0]) * 3 + u32::from(c[1]) * 6 + u32::from(c[2]) > 1400;
            let ink = if !on { ui::text3() } else if light { Color32::from_rgb(20, 20, 24) } else { Color32::WHITE };
            p.text(r.center(), Align2::CENTER_CENTER, k.name, FontId::proportional(if k.name.chars().count() > 2 { 11.0 } else { 13.0 }), ink);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let mut pick = |ui: &mut Ui, name: &str, keys: &dyn Fn() -> Vec<[u8; 3]>| {
                if ui::pill_button(ui, name, false, 0.0).clicked() {
                    cfg.keys = keys();
                }
            };
            for (name, art) in [(tr(l, "Herz", "Heart"), &HEART), ("Smiley", &SMILE), (tr(l, "Pfeil", "Arrow"), &ARROW), (tr(l, "Blitz", "Bolt"), &BOLT)] {
                pick(ui, name, &|| draw(art, 4.0, color));
            }
            pick(ui, "WASD", &|| named(&["W", "A", "S", "D"], color));
            pick(ui, tr(l, "Verlauf", "Fade"), &|| fade(color));
            pick(ui, tr(l, "Alles füllen", "Fill all"), &|| vec![color; KEYS.len()]);
            pick(ui, tr(l, "Leeren", "Clear"), &|| vec![DARK; KEYS.len()]);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(v: &[[u8; 3]]) -> String {
        KEYS.iter().zip(v).filter(|x| *x.1 != DARK).map(|x| x.0.name).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_point_finds_its_key() {
        let name = |x, y| key_at(x, y).map(|i| KEYS[i].name);
        assert_eq!((name(0.5, 0.5), name(1.5, 0.5), name(6.0, 5.5), name(2.0, 2.5)), (Some("Esc"), None, Some(" "), Some("Q")));
        assert_eq!((name(-1.0, 0.0), name(0.0, 6.5)), (None, None));
    }

    #[test]
    fn drawings_fit_the_keys() {
        let red = [255, 0, 0];
        for a in [&HEART, &SMILE, &ARROW, &BOLT] {
            assert!(a.iter().all(|l| l.len() == 7));
            let n = lit(&draw(a, 4.0, red)).split(' ').count();
            assert!((9..30).contains(&n), "{n}");
        }
        assert_eq!(lit(&named(&["W", "A", "S", "D"], red)), "W A S D");
        assert_eq!(fade(red).len(), KEYS.len());
    }
}
