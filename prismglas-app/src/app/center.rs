//! Control center: the tiles the user switches on and orders, and the three profiles.

use super::*;
use crate::config::Widget;
use prismglas_fan::state::FanState;
use prismglas_sys::network::{dns_kind, Dns, Link};
use prismglas_sys::space::{self, Space};
use std::path::PathBuf;

/// (folder, German, English)
const PROFILES: [(&str, &str, &str); 3] = [("play", "Spielen", "Gaming"), ("work", "Arbeit", "Work"), ("night", "Nacht", "Night")];

fn name(l: Lang, w: Widget) -> &'static str {
    match w {
        Widget::Profiles => tr(l, "Profile", "Profiles"),
        Widget::Games => tr(l, "Spiele", "Games"),
        Widget::Usage => tr(l, "Was Leistung frisst", "What uses the power"),
        Widget::Learn => tr(l, "Mehr aus deinem PC", "More from your PC"),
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

/// One number each: up to three of them share a row.
fn small(w: Widget) -> bool {
    matches!(w, Widget::Cpu | Widget::Memory | Widget::Gpu)
}

pub(super) fn size(b: u64) -> String {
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
            // Rows: a small tile takes up to two small neighbours along.
            let mut rows: Vec<Vec<Widget>> = Vec::new();
            for w in list {
                match rows.last_mut() {
                    Some(r) if small(w) && small(r[0]) && r.len() < 3 => r.push(w),
                    _ => rows.push(vec![w]),
                }
            }
            ui::flow(ui, rows.len(), |ui, i| match &rows[i][..] {
                [w] => self.widget(ui, *w),
                row => ui.columns(row.len(), |c| row.iter().zip(c).for_each(|(w, ui)| self.widget(ui, *w))),
            });
        });
    }

    fn widget(&mut self, ui: &mut Ui, w: Widget) {
        let l = self.lang;
        let fans_run = self.fan_snap.as_ref().is_some_and(|s| s.status == fans::BackendStatus::Running);
        let no_fans = tr(l, "Braucht die Lüftersteuerung, einrichten im Reiter „Lüfter“", "Needs fan control, set it up in the \"Fans\" tab");
        match w {
            Widget::Profiles => return self.profile_card(ui),
            Widget::Games => return self.games_card(ui),
            Widget::Usage => return self.usage_card(ui),
            Widget::Temp if fans_run => return self.temperature_card(ui),
            Widget::Temp => return hint(ui, name(l, w), no_fans),
            Widget::Fans if !fans_run => return hint(ui, name(l, w), no_fans),
            Widget::Fans => return self.fan_tile(ui),
            _ => {}
        }
        // The rest needs the first reading, a moment after opening.
        let Some(s) = self.sys.clone() else {
            return ui::skeleton_card(ui, match w {
                Widget::Cpu | Widget::Memory | Widget::Gpu => 2,
                Widget::Space | Widget::Pc => 6,
                _ => 3,
            });
        };
        match w {
            Widget::Learn => self.learn_card(ui, &s),
            Widget::Cpu => stat(ui, name(l, w), format!("{} %", s.load), s.pc.cpu.clone(), Some(f32::from(s.load) / 100.0)),
            Widget::Memory => {
                let share = s.pc.ram_used as f32 / s.pc.ram_total.max(1) as f32;
                stat(ui, name(l, w), size(s.pc.ram_used), format!("{} {}", tr(l, "belegt von", "in use of"), size(s.pc.ram_total)), Some(share));
            }
            Widget::Gpu => match &s.pc.gpu {
                Some(g) => stat(ui, name(l, w), format!("{} °C", g.temp), format!("{} % {}, {:.1} / {:.0} GB", g.load, tr(l, "Last", "load"), f64::from(g.used) / 1024.0, f64::from(g.total) / 1024.0), Some(g.load as f32 / 100.0)),
                None => stat(ui, name(l, w), "-".into(), tr(l, "Keine Werte (nur NVIDIA)", "No readings (NVIDIA only)").into(), None),
            },
            Widget::Network => self.network_card(ui, &s),
            Widget::Space => self.space_card(ui, &s),
            Widget::Programs => card(ui, |ui| {
                ui.heading(tr(l, "Braucht den meisten Arbeitsspeicher", "Uses the most memory"));
                for (n, bytes) in &s.top {
                    ui::row(ui, |ui| {
                        ui.label(n);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&size(*bytes))));
                    });
                }
            }),
            Widget::Disks => {
                for (i, d) in s.disks.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(4.0);
                    }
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
                fan_head(ui, l, f);
            }
        });
    }

    // ------------------------------------------------------------ space

    /// Every drive as one bar: what fills it, what is free, and what can go.
    fn space_card(&mut self, ui: &mut Ui, s: &Snap) {
        let l = self.lang;
        let (demo, drives, dark) = (self.demo, s.drives.clone(), ui.visuals().dark_mode);
        let ctx = ui.ctx().clone();
        let file = self.paths.logs.join("space.txt");
        let space = self.space.get(&ctx, move || if demo { demo_space(&drives) } else { space::cached(&file, &drives) });
        let mut clean = false;
        // The part the pointer is on, in one of the bars or in the list below them: lit up in all of them.
        let id = ui.scope_id().with("part");
        let hot: Option<usize> = ui.data(|d| d.get_temp(id)).flatten();
        let mut now = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Speicherplatz", "Free space"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match space {
                    Some(x) if x.temp + x.bin >= 1 << 20 => clean = ui::pill_button(ui, &format!("{} {}", size(x.temp + x.bin), tr(l, "aufräumen", "to clean up")), true, 0.0).clicked(),
                    Some(_) => _ = ui.label(dim(tr(l, "Schon aufgeräumt", "Already clean"))),
                    None => _ = ui.label(dim(tr(l, "Sieht nach, was drauf ist", "Looking at what is on them"))),
                });
            });
            let mut seen = [0u64; 8];
            for (c, free, total) in &s.drives {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("{c}:")).family(FontFamily::Name(ui::SEMIBOLD.into())));
                    if let Some(d) = s.disks.iter().find(|d| d.letters.contains(c)) {
                        ui.label(dim(&d.model));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let t = format!("{} {} {}", size(*free), tr(l, "frei von", "free of"), size(*total));
                        ui.label(egui::RichText::new(t).color(if free * 10 < *total { ui::err() } else { ui::text() }));
                    });
                });
                match space.and_then(|x| x.drives.iter().find(|d| d.0 == *c)) {
                    Some((_, parts)) => {
                        let v: Vec<_> = parts.iter().enumerate().map(|(i, n)| (*n, part_color(i, dark), format!("{}  {}", part_name(l, i), size(*n)))).collect();
                        now = ui::stack(ui, *total, &v, hot).or(now);
                        seen.iter_mut().zip(parts).for_each(|(a, b)| *a += b);
                    }
                    None if space.is_none() => ui::skeleton(ui, vec2(ui.available_width(), 16.0), 4.0),
                    None => ui::bar(ui, (total - free) as f32 / (*total).max(1) as f32, free * 10 < *total),
                }
            }
            let Some(x) = space else { return };
            ui.add_space(4.0);
            seen[5] += std::mem::take(&mut seen[6]);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (i, n) in seen.iter().enumerate().filter(|(_, n)| **n >= 1 << 20) {
                    // Dot, name and size move to the next line together.
                    let text = format!("{} {}", part_name(l, i), size(*n));
                    let w = ui.painter().layout_no_wrap(text, FontId::proportional(14.0), Color32::WHITE).size().x + 28.0;
                    if ui.available_size_before_wrap().x < w {
                        ui.end_row();
                    }
                    let r = ui.scope(|ui| {
                        ui::status_dot(ui, part_color(i, dark));
                        ui.label(egui::RichText::new(part_name(l, i)).color(if hot.is_none_or(|h| h == i || (h == 6 && i == 5)) { ui::text() } else { ui::text2() }));
                        ui.label(dim(&size(*n)));
                    });
                    if ui.rect_contains_pointer(r.response.rect) {
                        now = Some(i);
                    }
                    ui.add_space(12.0);
                }
            });
            egui::CollapsingHeader::new(tr(l, "Größte Programme und Dateien", "Biggest programs and files")).show(ui, |ui| {
                for (n, b) in &x.programs {
                    ui::row(ui, |ui| {
                        ui.add(egui::Label::new(n).truncate());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&size(*b))));
                    });
                }
                if ui::pill_button(ui, tr(l, "Programme in Windows entfernen", "Remove programs in Windows"), false, 0.0).clicked() {
                    pages::open_url("ms-settings:appsfeatures");
                }
                ui.add_space(4.0);
                for (p, b) in &x.files {
                    ui::row(ui, |ui| {
                        let name = p.file_name().unwrap_or_default().to_string_lossy();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui::pill_button(ui, tr(l, "Ordner zeigen", "Show folder"), false, 0.0).clicked() {
                                if let Some(d) = p.parent() {
                                    open_folder(d);
                                }
                            }
                            ui.label(dim(&size(*b)));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(&*name).truncate()).on_hover_text(p.display().to_string()));
                        });
                    });
                }
            });
        });
        if now != hot {
            ui.data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
        if clean {
            self.cleaning = true;
        }
    }

    /// Deleting cannot be undone, so it says how much and asks.
    pub(super) fn clean_window(&mut self, ctx: &egui::Context) {
        if !self.cleaning {
            return;
        }
        let l = self.lang;
        let found = self.space.ready().map(|x| (x.temp, x.bin));
        let ((go, no), closed) = ui::modal(ctx, "clean", 400.0, |ui| {
            ui.heading(tr(l, "Aufräumen?", "Clean up?"));
            match found {
                Some((temp, bin)) => {
                    for (i, t, n) in [(ui::Icon::Broom, tr(l, "Alte temporäre Dateien", "Old temporary files"), temp), (ui::Icon::Disk, tr(l, "Papierkorb", "Recycle bin"), bin)] {
                        ui.horizontal(|ui| {
                            ui::icon(ui, i, ui::text2());
                            ui.label(t);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(size(n)));
                        });
                    }
                    ui.label(dim(tr(l, "Wird endgültig gelöscht. Programme und eigene Ordner bleiben, wie sie sind.", "Deleted for good. Programs and your own folders stay as they are.")));
                }
                None => ui::skeleton(ui, vec2(400.0, 48.0), 8.0),
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let go = found.is_some_and(|f| f.0 + f.1 > 0) && ui::pill_button(ui, tr(l, "Endgültig löschen", "Delete for good"), true, 0.0).clicked();
                (go, ui::pill_button(ui, tr(l, "Abbrechen", "Cancel"), false, 0.0).clicked())
            })
            .inner
        });
        if go && !self.demo {
            self.space.reset();
            let file = self.paths.logs.join("space.txt");
            self.space.get(ctx, move || {
                space::clean();
                space::rescan(&file, &prismglas_sys::stats::drives())
            });
        }
        self.cleaning = !(go || no || closed);
    }

    // ------------------------------------------------------------ network

    /// The way into the internet as a picture, and one line on what would be better.
    fn network_card(&self, ui: &mut Ui, s: &Snap) {
        let l = self.lang;
        let n = &s.way;
        let kind = n.dns.map(|ip| dns_kind(ip, n.vpn.is_some(), n.dns_near));
        let dns = match &kind {
            Some(Dns::Router) => tr(l, "dein Router", "your router").into(),
            Some(Dns::Network) => tr(l, "in deinem Netz", "in your network").into(),
            Some(Dns::Vpn) => tr(l, "vom VPN", "from the VPN").into(),
            Some(Dns::Known(name, _)) => (*name).to_string(),
            _ => n.dns.map_or_else(|| "-".into(), |ip| ip.to_string()),
        };
        if n.adapter.is_empty() {
            return hint(ui, tr(l, "Netzwerk", "Network"), tr(l, "Kein Internet: kein Kabel steckt und kein WLAN ist verbunden", "No internet: no cable is plugged in and no Wi-Fi is connected"));
        }
        let (icon, link) = match n.link {
            Link::Cable => (ui::Icon::Screen, tr(l, "Kabel", "Cable")),
            Link::Wifi => (ui::Icon::Wifi, tr(l, "WLAN", "Wi-Fi")),
            Link::Mobile => (ui::Icon::Wifi, tr(l, "Mobilfunk", "Mobile data")),
        };
        let mut nodes = vec![(icon, tr(l, "Dein PC", "Your PC"), link.to_string())];
        nodes.extend(n.router.map(|ip| (ui::Icon::Router, "Router", ip.to_string())));
        nodes.push((ui::Icon::Shield, "VPN", n.vpn.clone().unwrap_or_else(|| tr(l, "aus", "off").into())));
        nodes.push((ui::Icon::Book, "DNS", dns));
        nodes.push((ui::Icon::Globe, "Internet", n.ping.map_or_else(|| "-".into(), |p| format!("{p} ms"))));
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Netzwerk", "Network"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&format!("↓ {}   ↑ {}", rate(s.net.0), rate(s.net.1)))));
            });
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
            let (p, w) = (ui.painter(), r.width() / nodes.len() as f32);
            for (i, (icon, title, value)) in nodes.iter().enumerate() {
                let c = pos2(r.left() + w * (i as f32 + 0.5), r.top() + 24.0);
                if i > 0 {
                    p.line_segment([c - vec2(w - 28.0, 0.0), c - vec2(28.0, 0.0)], Stroke::new(1.5, ui::w(70)));
                }
                // Without a VPN the way leads past it.
                let off = *icon == ui::Icon::Shield && n.vpn.is_none();
                p.circle_stroke(c, 20.0, Stroke::new(1.5, ui::w(if off { 30 } else { 70 })));
                ui::icon_at(p, c - vec2(12.0, 12.0), 1.0, *icon, if off { ui::text3() } else { ui::text() });
                p.text(c + vec2(0.0, 34.0), Align2::CENTER_CENTER, title, FontId::proportional(12.0), ui::text2());
                let mut job = egui::text::LayoutJob::simple(value.clone(), FontId::proportional(14.0), ui::text(), w - 8.0);
                (job.wrap.max_rows, job.wrap.break_anywhere) = (1, true);
                let g = p.layout_job(job);
                p.galley(pos2(c.x - g.size().x / 2.0, c.y + 43.0), g, ui::text());
            }
            let tip = match (&kind, n.ping) {
                (_, Some(60..)) if n.vpn.is_some() => tr(l, "Ein VPN-Server in deiner Nähe antwortet schneller", "A VPN server closer to you answers faster"),
                (Some(Dns::Router | Dns::Known(_, false)), _) if n.vpn.is_none() => tr(l, "Quad9 (9.9.9.9) als DNS verrät weniger über dich", "Quad9 (9.9.9.9) as DNS reveals less about you"),
                _ => return,
            };
            ui.horizontal(|ui| {
                ui.label(dim(tip));
                if n.vpn.is_none() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::pill_button(ui, tr(l, "Ändern", "Change"), false, 0.0).clicked() {
                            pages::open_url("ms-settings:network");
                        }
                    });
                }
            });
        });
    }

    // ------------------------------------------------------------ profiles

    fn profile_dir(&self, i: usize) -> PathBuf {
        self.paths.rgb.with_file_name("profiles").join(PROFILES[i].0)
    }

    /// Remember how glass, lights and fans are set right now. False = not saved.
    pub(super) fn save_to(&mut self, d: &std::path::Path) -> bool {
        let saved = std::fs::create_dir_all(d)
            .and_then(|_| fans::save(&d.join("fans.json"), &self.fan))
            .and_then(|_| config::save_rgb(&d.join("lights.txt"), &self.rgb))
            .and_then(|_| config::save_glass(&d.join("config.txt"), &self.glass));
        self.err = saved.err().map(|e| format!("{}: {e}", d.display()));
        self.err.is_none()
    }

    pub(super) fn apply_from(&mut self, d: &std::path::Path) {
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
    }

    fn profile_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (mut apply, mut save) = (None, None);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Profile", "Profiles"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(muted(if prismglas_sys::windows_11() { tr(l, "Lüfter, Licht und Glas mit einem Klick", "Fans, lights and glass in one click") } else { tr(l, "Lüfter und Licht mit einem Klick", "Fans and lights in one click") })));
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
            let d = self.profile_dir(i);
            self.save_to(&d);
            self.profile = Some(i);
        }
        if let Some(i) = apply {
            let d = self.profile_dir(i);
            self.apply_from(&d);
            self.profile = Some(i);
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
                        let id = egui::Id::unique(("tile", w.key()));
                        ui.dnd_drag_source(id, i, |ui| {
                            // In the hand it is a piece of glass, the rows below shine through.
                            let (held, slot) = (ui.ctx().is_being_dragged(id), ui.painter().add(egui::Shape::Noop));
                            let r = ui.horizontal(|ui| {
                                item(ui);
                                if held {
                                    ui.add_space(96.0);
                                }
                            });
                            if held {
                                ui.painter().set(slot, ui::frosted(r.response.rect.expand2(vec2(16.0, 8.0)), 20.0));
                            }
                        });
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

/// Colors of the parts on the space bar, in the order of `Part::ALL` (dark, light): checked for color blindness.
/// Temporary files and the bin share one. The button counts less: files in use or younger than a few days stay.
const PARTS: [(u32, u32); 7] = [(0x338ced, 0x257de0), (0xe76624, 0xf47230), (0x00a888, 0x00b894), (0xd28e05, 0xf2a600), (0xe24d8b, 0xee7fac), (0x0aac23, 0x008a17), (0x0aac23, 0x008a17)];

fn part_color(i: usize, dark: bool) -> Color32 {
    PARTS.get(i).map_or(ui::w(90), |c| {
        let [_, r, g, b] = if dark { c.0 } else { c.1 }.to_be_bytes();
        Color32::from_rgb(r, g, b)
    })
}

fn part_name(l: Lang, i: usize) -> &'static str {
    match i {
        0 => "Windows",
        1 => tr(l, "Programme", "Programs"),
        2 => tr(l, "Spiele", "Games"),
        3 => tr(l, "Bilder", "Pictures"),
        4 => tr(l, "Deine Dateien", "Your files"),
        5 | 6 => tr(l, "Temporär", "Temporary"),
        _ => tr(l, "Rest", "Other"),
    }
}

/// Demo: a plausible split instead of reading the drives.
fn demo_space(drives: &[(char, u64, u64)]) -> Space {
    let split = |used: u64| [22, 14, 30, 8, 12, 2, 1, 11].map(|p| used / 100 * p);
    Space { drives: drives.iter().map(|(c, free, total)| (*c, split(total - free))).collect(), temp: 3 << 30, bin: 1 << 30, programs: vec![("Demo Studio".into(), 9 << 30), ("Demo Player".into(), 2 << 30)], files: vec![] }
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
