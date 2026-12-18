//! Control center: the tiles the user switches on and orders, and the three profiles.

use super::*;
use crate::config::Widget;
use prismglas_fan::state::FanState;
use std::path::PathBuf;

/// (folder, German, English)
const PROFILES: [(&str, &str, &str); 3] = [("play", "Spielen", "Gaming"), ("work", "Arbeit", "Work"), ("night", "Nacht", "Night")];

fn name(l: Lang, w: Widget) -> &'static str {
    match w {
        Widget::Profiles => tr(l, "Profile", "Profiles"),
        Widget::Temp => tr(l, "Temperaturverlauf", "Temperature history"),
        Widget::Cpu => tr(l, "Prozessor", "Processor"),
        Widget::Memory => tr(l, "Arbeitsspeicher", "Memory"),
        Widget::Gpu => tr(l, "Grafikkarte", "Graphics card"),
        Widget::Space => tr(l, "Speicherplatz", "Free space"),
        Widget::Fans => tr(l, "Lüfter", "Fans"),
        Widget::Network => tr(l, "Netzwerk", "Network"),
        Widget::Programs => tr(l, "Größte Programme", "Biggest programs"),
        Widget::Disks => tr(l, "Gesundheit der Laufwerke", "Drive health"),
        Widget::Batteries => tr(l, "Akkus", "Batteries"),
        Widget::Pc => tr(l, "Dein PC", "Your PC"),
    }
}

/// One number each: these sit two in a row.
fn small(w: Widget) -> bool {
    matches!(w, Widget::Cpu | Widget::Memory | Widget::Gpu | Widget::Network)
}

fn size(b: u64) -> String {
    let g = b as f64 / f64::from(1u32 << 30);
    if g >= 1000.0 {
        format!("{:.1} TB", g / 1024.0)
    } else if g >= 10.0 {
        format!("{g:.0} GB")
    } else if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} MB", b >> 20)
    }
}

fn rate(b: u64) -> String {
    match b {
        0..1_000_000 => format!("{} KB/s", b / 1000),
        _ => format!("{:.1} MB/s", b as f64 / 1e6),
    }
}

/// Small tile: title, one big value, one line below it, a bar. All four have the same height, so a row is even.
fn stat(ui: &mut Ui, title: &str, value: String, sub: String, bar: Option<f32>) {
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(dim(title));
        ui.label(egui::RichText::new(value).size(24.0).family(FontFamily::Name(ui::SEMIBOLD.into())));
        ui.add(egui::Label::new(dim(&sub)).truncate());
        ui.add_space(4.0);
        match bar {
            Some(v) => ui::bar(ui, v, v > 0.9),
            None => _ = ui.allocate_exact_size(vec2(1.0, 4.0), Sense::hover()),
        }
    });
}

fn hint(ui: &mut Ui, title: &str, text: &str) {
    card(ui, |ui| {
        ui.heading(title);
        ui.label(dim(text));
    });
}

impl App {
    pub(super) fn tab_center(&mut self, ui: &mut Ui) {
        let l = self.lang;
        self.rival_card(ui);
        self.notices(ui);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui::pill_button(ui, if self.editing { tr(l, "Fertig", "Done") } else { tr(l, "Anpassen", "Customize") }, self.editing, 0.0).clicked() {
                    self.editing = !self.editing;
                }
            });
        });
        ui::enter(ui, "edit", u64::from(self.editing), |ui| {
            if self.editing {
                return self.edit_widgets(ui);
            }
            let list = self.widgets.clone();
            if list.is_empty() {
                hint(ui, tr(l, "Noch nichts ausgewählt", "Nothing picked yet"), tr(l, "Über „Anpassen“ holst du dir Kacheln", "Use \"Customize\" to add tiles"));
            }
            let mut i = 0;
            while i < list.len() {
                match list.get(i + 1) {
                    Some(&next) if small(list[i]) && small(next) => {
                        ui.columns(2, |c| {
                            self.widget(&mut c[0], list[i]);
                            self.widget(&mut c[1], next);
                        });
                        i += 2;
                    }
                    _ => {
                        self.widget(ui, list[i]);
                        i += 1;
                    }
                }
                ui.add_space(4.0);
            }
        });
    }

    fn widget(&mut self, ui: &mut Ui, w: Widget) {
        let l = self.lang;
        let fans_run = self.fan_snap.as_ref().is_some_and(|s| s.status == fans::BackendStatus::Running);
        let no_fans = tr(l, "Braucht die Lüftersteuerung, einrichten im Reiter „Lüfter“", "Needs fan control, set it up in the \"Fans\" tab");
        match w {
            Widget::Profiles => return self.profile_card(ui),
            Widget::Temp if fans_run => return self.temperature_card(ui),
            Widget::Temp => return hint(ui, name(l, w), no_fans),
            Widget::Fans if !fans_run => return hint(ui, name(l, w), no_fans),
            Widget::Fans => return self.fan_tile(ui),
            _ => {}
        }
        // The rest needs the first reading, a moment after opening.
        let Some(s) = self.sys.clone() else { return };
        match w {
            Widget::Cpu => stat(ui, name(l, w), format!("{} %", s.load), s.pc.cpu.clone(), Some(f32::from(s.load) / 100.0)),
            Widget::Memory => {
                let share = s.pc.ram_used as f32 / s.pc.ram_total.max(1) as f32;
                stat(ui, name(l, w), size(s.pc.ram_used), format!("{} {}", tr(l, "belegt von", "in use of"), size(s.pc.ram_total)), Some(share));
            }
            Widget::Gpu => match &s.pc.gpu {
                Some(g) => stat(ui, name(l, w), format!("{} °C", g.temp), format!("{} % {}, {:.1} / {:.0} GB", g.load, tr(l, "Last", "load"), f64::from(g.used) / 1024.0, f64::from(g.total) / 1024.0), Some(g.load as f32 / 100.0)),
                None => stat(ui, name(l, w), "-".into(), tr(l, "Keine Werte (nur NVIDIA)", "No readings (NVIDIA only)").into(), None),
            },
            Widget::Network => stat(ui, tr(l, "Netzwerk, Empfangen", "Network, receiving"), rate(s.net.0), format!("{} {}", tr(l, "Senden", "Sending"), rate(s.net.1)), None),
            Widget::Space => card(ui, |ui| {
                ui.heading(name(l, w));
                for &(c, free, total) in &s.drives {
                    let used = 1.0 - free as f32 / total.max(1) as f32;
                    ui.horizontal(|ui| {
                        ui.label(format!("{c}:"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&format!("{} {} {}", size(free), tr(l, "frei von", "free of"), size(total)))));
                    });
                    ui::bar(ui, used, used > 0.9);
                }
            }),
            Widget::Programs => card(ui, |ui| {
                ui.heading(tr(l, "Braucht den meisten Arbeitsspeicher", "Uses the most memory"));
                for (n, bytes) in &s.top {
                    ui.horizontal(|ui| {
                        ui.label(n);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&size(*bytes))));
                    });
                }
            }),
            Widget::Disks => {
                for d in &s.disks {
                    self.disk_card(ui, d);
                }
            }
            Widget::Batteries => self.battery_card(ui, &s.batteries),
            Widget::Pc => self.pc_card(ui, &s.pc),
            _ => {}
        }
    }

    /// Fan mode in one click, and what each fan does.
    fn fan_tile(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let Some(snap) = self.fan_snap.clone() else { return };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Lüfter", "Fans"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let items = [(Preset::Off, "BIOS"), (Preset::Quiet, tr(l, "Leise", "Quiet")), (Preset::Normal, "Normal"), (Preset::Full, tr(l, "Voll", "Full")), (Preset::Custom, tr(l, "Eigene", "Custom"))];
                    if ui::segmented(ui, &mut self.fan.preset, &items, false) {
                        self.fan_err = None;
                        self.fan_d.poke();
                    }
                });
            });
            for f in &snap.fans {
                ui.horizontal(|ui| {
                    ui.label(fan_name(l, &f.id));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| fan_values(ui, l, f));
                });
            }
        });
    }

    // ------------------------------------------------------------ profiles

    fn profile_dir(&self, i: usize) -> PathBuf {
        self.paths.rgb.with_file_name("profiles").join(PROFILES[i].0)
    }

    /// Remember how glass, lights and fans are set right now.
    fn save_profile(&mut self, i: usize) {
        let d = self.profile_dir(i);
        let saved = std::fs::create_dir_all(&d)
            .and_then(|_| fans::save(&d.join("fans.json"), &self.fan))
            .and_then(|_| config::save_rgb(&d.join("lights.txt"), &self.rgb))
            .and_then(|_| config::save_glass(&d.join("config.txt"), &self.glass));
        self.err = saved.err().map(|e| format!("{}: {e}", d.display()));
        self.profile = Some(i);
    }

    fn apply_profile(&mut self, i: usize) {
        let d = self.profile_dir(i);
        self.glass = config::load_glass(&d.join("config.txt"));
        self.glass_d.poke();
        // Lights that were never set stay as they are.
        if let Some(lights) = config::load_rgb(&d.join("lights.txt")).filter(|s| !s.devices.is_empty()) {
            self.rgb = lights;
            self.rgb_dirty.extend(self.devices.iter().map(|d| d.index));
            self.rgb_d.poke();
        }
        if self.fan_snap.as_ref().is_some_and(|s| s.status == fans::BackendStatus::Running) {
            if let Ok(t) = std::fs::read_to_string(d.join("fans.json")) {
                self.fan = FanState::parse(&t);
                (self.fan_synced, self.fan_err) = (true, None);
                self.fan_d.poke();
            }
        }
        self.profile = Some(i);
    }

    fn profile_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (mut apply, mut save) = (None, None);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Profile", "Profiles"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(muted(tr(l, "Lüfter, Licht und Glas mit einem Klick", "Fans, lights and glass in one click"))));
            });
            let gap = 8.0;
            let wide = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (i, (_, de, en)) in PROFILES.into_iter().enumerate() {
                    let there = self.profile_dir(i).join("config.txt").is_file();
                    let sel = self.profile == Some(i);
                    ui.vertical(|ui| {
                        ui.set_width(wide);
                        let r = ui::tile(ui, vec2(wide, 64.0), 12.0, sel, |p, r| {
                            p.text(r.center() - vec2(0.0, 10.0), Align2::CENTER_CENTER, tr(l, de, en), FontId::new(16.0, FontFamily::Name(ui::SEMIBOLD.into())), ui::text());
                            let state = if !there { tr(l, "Noch leer, antippen merkt es", "Empty, click to save") } else if sel { tr(l, "Aktiv", "Active") } else { tr(l, "Antippen zum Anwenden", "Click to apply") };
                            p.text(r.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, state, FontId::proportional(12.0), ui::text2());
                        });
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, tr(l, de, en)));
                        if r.clicked() {
                            if there {
                                apply = Some(i);
                            } else {
                                save = Some(i);
                            }
                        }
                        if there && ui::pill_button(ui, tr(l, "Neu merken", "Save again"), false, wide).clicked() {
                            save = Some(i);
                        }
                    });
                }
            });
        });
        if let Some(i) = save {
            self.save_profile(i);
        }
        if let Some(i) = apply {
            self.apply_profile(i);
        }
    }

    // ------------------------------------------------------------ customize

    /// Drag a name to sort, flip the switch to show or hide.
    fn edit_widgets(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let before = self.widgets.clone();
        let off: Vec<Widget> = Widget::ALL.into_iter().filter(|w| !before.contains(w)).collect();
        card(ui, |ui| {
            ui.heading(tr(l, "Kacheln", "Tiles"));
            ui.label(dim(tr(l, "Namen ziehen zum Sortieren, Schalter zum Zeigen oder Ausblenden", "Drag a name to sort, use the switch to show or hide")));
            ui.spacing_mut().item_spacing.y = 4.0;
            for (i, w) in before.iter().copied().chain(off).enumerate() {
                let mut on = before.contains(&w);
                let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 32.0));
                let target = ui.interact(row, ui.scope_id().with(("row", w.key())), Sense::hover());
                ui.horizontal(|ui| {
                    ui.set_height(32.0);
                    let item = |ui: &mut Ui| {
                        let (grip, _) = ui.allocate_exact_size(vec2(16.0, 24.0), Sense::hover());
                        for x in [-3.0, 3.0] {
                            for y in [-5.0, 0.0, 5.0] {
                                ui.painter().circle_filled(grip.center() + vec2(x, y), 1.3, if on { ui::text2() } else { ui::w(30) });
                            }
                        }
                        ui.label(egui::RichText::new(name(l, w)).color(if on { ui::text() } else { ui::text3() }));
                    };
                    if on {
                        ui.dnd_drag_source(egui::Id::unique(("tile", w.key())), i, |ui| ui.horizontal(item));
                    } else {
                        item(ui);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::toggle(ui, &mut on).changed() {
                            self.widgets.retain(|x| *x != w);
                            if on {
                                self.widgets.push(w);
                            }
                        }
                    });
                });
                if on && target.dnd_hover_payload::<usize>().is_some() {
                    ui.painter().hline(row.x_range(), row.top() - 2.0, Stroke::new(2.0, ui::ACCENT));
                }
                if let Some(from) = target.dnd_release_payload::<usize>().filter(|_| on) {
                    reorder(&mut self.widgets, *from, i);
                }
            }
        });
        if self.widgets != before {
            self.save_prefs();
        }
    }
}

/// Move the entry at `from` to the place of the entry at `to`.
fn reorder<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from < v.len() && to < v.len() && from != to {
        let x = v.remove(from);
        v.insert(to, x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_moves_one() {
        let mut v = vec![1, 2, 3, 4];
        reorder(&mut v, 0, 2);
        assert_eq!(v, [2, 3, 1, 4]);
        reorder(&mut v, 3, 0);
        assert_eq!(v, [4, 2, 3, 1]);
        reorder(&mut v, 9, 0);
        assert_eq!(v.len(), 4);
    }

    #[test]
    fn numbers_in_words() {
        assert_eq!([size(500 << 20), size(3 << 29), size(32 << 30), size(2 << 40)], ["500 MB", "1.5 GB", "32 GB", "2.0 TB"]);
        assert_eq!([rate(30_000), rate(1_250_000)], ["30 KB/s", "1.2 MB/s"]);
    }
}
