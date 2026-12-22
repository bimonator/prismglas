//! Games widget: start a game with its own light and full cooling, and go back with one click.

use super::*;
use crate::config::Light;
use prismglas_sys::{games, picture};

/// One installed game; cover and its main color are worked out in the background.
pub struct Game {
    id: u32,
    name: String,
    cover: Option<egui::TextureHandle>,
    color: Option<[u8; 3]>,
}

const COVER: egui::Vec2 = vec2(104.0, 156.0);

fn load(ctx: &egui::Context) -> Vec<Game> {
    let mut v = games::installed();
    v.truncate(12);
    v.into_iter()
        .map(|g| {
            let pic = g.cover.as_deref().and_then(|p| picture::load(p, 256));
            let color = pic.as_ref().and_then(|p| picture::main_color(&p.px));
            let cover = pic.map(|p| ctx.load_texture(format!("game{}", g.id), egui::ColorImage::from_rgba_unmultiplied(p.size, &p.px), egui::TextureOptions::LINEAR));
            Game { id: g.id, name: g.name, cover, color }
        })
        .collect()
}

/// Made up, so that pictures of the demo show nobody's games.
fn demo() -> Vec<Game> {
    [("Rocket Garden", [255, 122, 40]), ("Deep Orbit", [60, 90, 230]), ("Moss Kingdom", [40, 170, 90])].into_iter().map(|(n, c)| Game { id: 0, name: n.into(), cover: None, color: Some(c) }).collect()
}

/// The cover fills the tile, what does not fit is cut off at both sides.
fn paint_cover(p: &Painter, r: Rect, g: &Game) {
    let Some(t) = &g.cover else {
        p.rect_filled(r, 12, g.color.map_or(ui::w(20), rgb));
        let job = egui::text::LayoutJob::simple(g.name.clone(), FontId::proportional(14.0), if g.color.is_some() { Color32::WHITE } else { ui::text() }, r.width() - 16.0);
        let text = p.layout_job(job);
        p.galley(pos2(r.left() + 8.0, r.bottom() - 8.0 - text.size().y), text, Color32::WHITE);
        return;
    };
    let [w, h] = t.resolution().map(|x| x as f32);
    let (tile, own) = (r.width() / r.height(), w / h);
    let part = if own > tile { vec2(tile / own, 1.0) } else { vec2(1.0, own / tile) };
    p.add(egui::epaint::RectShape::filled(r, 12, Color32::WHITE).with_texture(t.id(), Rect::from_center_size(pos2(0.5, 0.5), part)));
}

impl App {
    /// How everything was set before the first game was started.
    fn before(&self) -> PathBuf {
        self.paths.rgb.with_file_name("profiles").join("before-game")
    }

    pub(super) fn games_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (c, demo_on) = (ui.ctx().clone(), self.demo);
        let ctx = ui.ctx().clone();
        let back = self.before().join("config.txt").is_file();
        let mut reset = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Spiele", "Games"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if back {
                        reset = ui::pill_button(ui, tr(l, "Zurück zu vorher", "Back to before"), true, 0.0).clicked();
                    }
                });
            });
            let n = ((ui.available_width() + 8.0) / (COVER.x + 8.0)).floor().max(1.0) as usize;
            ui.spacing_mut().item_spacing.x = 8.0;
            let Some(v) = self.games.get(&ctx, move || if demo_on { demo() } else { load(&c) }) else {
                ui.horizontal(|ui| (0..n).for_each(|_| ui::skeleton(ui, COVER, 12.0)));
                return;
            };
            if v.is_empty() {
                ui.label(dim(tr(l, "Keine Steam-Spiele gefunden", "No Steam games found")));
            }
            ui.horizontal(|ui| {
                for (i, g) in v.iter().take(n).enumerate() {
                    let r = ui::tile(ui, COVER, 12.0, false, |p, r| paint_cover(p, r, g));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &g.name));
                    if r.hovered() {
                        ui.painter().rect_stroke(r.rect, 12, Stroke::new(2.0, ui::ACCENT), StrokeKind::Inside);
                    }
                    if r.on_hover_text(&g.name).clicked() {
                        self.game = Some(i);
                    }
                }
            });
        });
        if reset {
            let d = self.before();
            self.apply_from(&d);
            // Only the three files `save_to` wrote.
            for f in ["fans.json", "lights.txt", "config.txt"] {
                let _ = std::fs::remove_file(d.join(f));
            }
        }
    }

    pub(super) fn game_window(&mut self, ctx: &egui::Context) {
        let Some(g) = self.game.and_then(|i| self.games.ready()?.get(i)) else { return };
        let l = self.lang;
        let cools = self.fan_snap.as_ref().is_some_and(|s| s.status == fans::BackendStatus::Running);
        let lights = g.color.filter(|_| !self.rgb.devices.is_empty());
        let (id, color) = (g.id, g.color);
        let (fan_on, light_on) = (&mut self.game_fans, &mut self.game_light);
        let ((play, no), closed) = ui::modal(ctx, "game", 400.0, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(COVER, Sense::hover());
                paint_cover(ui.painter(), r, g);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.heading(&g.name);
                    ui.add_space(8.0);
                    if cools {
                        ui.horizontal(|ui| {
                            ui::toggle(ui, fan_on);
                            ui.label(tr(l, "Lüfter volle Leistung", "Fans at full power"));
                        });
                    }
                    if let Some(c) = lights {
                        ui.horizontal(|ui| {
                            ui::toggle(ui, light_on);
                            ui.label(tr(l, "Licht in Spielfarbe", "Lights in the game's color"));
                            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 7.0, rgb(c));
                        });
                    }
                    if !cools && lights.is_none() {
                        ui.label(dim(tr(l, "Richte Lüfter oder Beleuchtung ein, dann stellt Prismglas sie hier passend ein", "Set up fans or lighting and Prismglas adjusts them here")));
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let play = ui::pill_button(ui, tr(l, "Spielen", "Play"), true, 0.0).clicked();
                (play, ui::pill_button(ui, tr(l, "Abbrechen", "Cancel"), false, 0.0).clicked())
            })
            .inner
        });
        if play || no || closed {
            self.game = None;
        }
        if !play {
            return;
        }
        let (fan, light) = (cools && self.game_fans, lights.is_some() && self.game_light);
        let d = self.before();
        // Second game in a row: the way back still leads to the first state. Without a way back nothing is changed.
        let safe = d.join("config.txt").is_file() || ((fan || light) && self.save_to(&d));
        if safe && fan {
            self.fan.preset = Preset::Full;
            (self.fan_synced, self.fan_err) = (true, None);
            self.fan_d.poke();
        }
        if let (true, true, Some(color)) = (safe, light, color) {
            for d in &mut self.rgb.devices {
                d.zones.iter_mut().for_each(|z| z.own = None);
                // What is off stays off.
                if d.light.kind != Kind::Off {
                    d.light = Light { kind: Kind::Static, color, ..d.light };
                }
            }
            self.rgb_dirty.extend(self.devices.iter().map(|d| d.index));
            self.rgb_d.poke();
        }
        if !self.demo {
            pages::open_url(&format!("steam://rungameid/{id}"));
        }
    }
}
