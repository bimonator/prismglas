//! Overview, Drivers and Settings tabs.

use super::*;
use crate::config::Prefs;
use crate::sysinfo::{self, Battery};
use crate::update;
use prismglas_sys::{disks::Disk, drivers};

/// A drive in words: what matters first, and what to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Good,
    Hot,
    Worn,
    Failing,
    Unknown,
}

fn verdict(d: &Disk) -> Verdict {
    match d {
        _ if d.warning || d.health == Some(0) => Verdict::Failing,
        Disk { health: Some(h), .. } if *h <= 10 => Verdict::Worn,
        Disk { temp: Some(t), .. } if *t >= 70 => Verdict::Hot,
        Disk { health: None, .. } => Verdict::Unknown,
        _ => Verdict::Good,
    }
}

fn verdict_text(l: Lang, v: Verdict) -> &'static str {
    match v {
        Verdict::Good => tr(l, "Alles in Ordnung", "All good"),
        Verdict::Hot => tr(l, "Zu warm, mehr Luft am Laufwerk hilft", "Too warm, more air around the drive helps"),
        Verdict::Worn => tr(l, "Fast verbraucht, bald ersetzen", "Nearly worn out, replace it soon"),
        Verdict::Failing => tr(l, "Meldet einen Fehler, sichere jetzt deine Daten", "Reports a fault, back up your data now"),
        Verdict::Unknown => tr(l, "Gibt seinen Zustand nicht preis", "Does not report its health"),
    }
}

/// 2 TB, 512 GB (as printed on the drive, powers of ten).
fn bytes(n: u64) -> String {
    match n {
        0..1_000_000 => format!("{} KB", n / 1000),
        1_000_000..1_000_000_000 => format!("{} MB", n / 1_000_000),
        1_000_000_000..1_000_000_000_000 => format!("{} GB", n / 1_000_000_000),
        _ => format!("{:.1} TB", n as f64 / 1e12),
    }
}

fn open_url(url: &str) {
    let _ = std::process::Command::new("explorer").arg(url).spawn();
}

/// Label above value, in five columns of equal width so that they line up between cards.
fn facts(ui: &mut Ui, items: &[(&str, String)]) {
    let w = ui.available_width() / 5.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    for (i, (k, v)) in items.iter().enumerate() {
        let at = rect.left_top() + vec2(w * i as f32, 0.0);
        ui.painter().text(at, Align2::LEFT_TOP, k, FontId::proportional(12.0), ui::TEXT2);
        ui.painter().text(at + vec2(0.0, 18.0), Align2::LEFT_TOP, v, FontId::proportional(16.0), ui::TEXT);
    }
}

impl App {
    pub(super) fn tab_overview(&mut self, ui: &mut Ui) {
        self.rival_card(ui);
        if matches!(update::get(&self.update), Update::Available(_) | Update::Installing) {
            self.update_card(ui);
            ui.add_space(4.0);
        }
        self.update_popup(ui.ctx());
        if matches!(gpu::get(&self.gpu), Gpu::Available(_) | Gpu::Downloading(_) | Gpu::Installing) {
            self.gpu_card(ui);
            ui.add_space(4.0);
        }
        self.temperature_card(ui);
        let Some(s) = self.sys.clone() else { return };
        for d in &s.disks {
            ui.add_space(4.0);
            self.disk_card(ui, d);
        }
        ui.add_space(4.0);
        self.battery_card(ui, &s.batteries);
    }

    /// Another program for the same fans and lights is running.
    pub(super) fn rival_card(&self, ui: &mut Ui) {
        let l = self.lang;
        let Some(r) = self.sys.as_ref().map(|s| &s.rivals).filter(|r| !r.is_empty()) else { return };
        card(ui, |ui| {
            ui.heading(format!("{} {}", r.join(", "), tr(l, "läuft gleichzeitig", "is running too")));
            ui.label(tr(l, "Steuert dieselben Lüfter und Lichter wie Prismglas, beide überschreiben sich gegenseitig. Benutze nur eins davon.", "Controls the same fans and lights as Prismglas, so they keep overwriting each other. Use only one of them."));
        });
        ui.add_space(4.0);
    }

    fn disk_card(&self, ui: &mut Ui, d: &Disk) {
        let l = self.lang;
        let v = verdict(d);
        let bad = matches!(v, Verdict::Worn | Verdict::Failing | Verdict::Hot);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let letters: String = d.letters.iter().map(|c| format!("{c}:  ")).collect();
                ui.heading(format!("{letters}{}", d.model));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(egui::RichText::new(verdict_text(l, v)).color(if bad { ui::ERR } else { ui::TEXT2 }));
                    if v != Verdict::Unknown {
                        ui::status_dot(ui, if bad { ui::ERR } else { ui::OK });
                    }
                });
            });
            let mut f = Vec::new();
            if let Some(h) = d.health {
                f.push((tr(l, "Restleben", "Life left"), format!("{h} %")));
            }
            if let Some(t) = d.temp {
                f.push((tr(l, "Temperatur", "Temperature"), format!("{t} °C")));
            }
            if let Some(h) = d.hours {
                f.push((tr(l, "Betriebsstunden", "Hours in use"), format!("{h} h")));
            }
            if let Some(w) = d.written {
                f.push((tr(l, "Geschrieben", "Written"), bytes(w)));
            }
            f.push((tr(l, "Größe", "Size"), bytes(d.size)));
            facts(ui, &f);
            if let Some(h) = d.health {
                ui::bar(ui, f32::from(h) / 100.0, h <= 10);
            }
        });
    }

    fn battery_card(&mut self, ui: &mut Ui, b: &[Battery]) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Akkus", "Batteries"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ch = ui::toggle_end(ui, tr(l, "In der Taskleiste zeigen", "Show in the taskbar"), &mut self.glass.battery));
            });
            if b.is_empty() {
                ui.label(dim(tr(l, "Kein kabelloses Gerät mit Akku gefunden", "No wireless device with a battery found")));
            }
            for x in b {
                ui.horizontal(|ui| {
                    ui.label(&x.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(48.0, 24.0), Sense::hover());
                        ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &format!("{} %", x.pct), 14.0, ui::TEXT);
                        if x.charging {
                            ui.label(dim(tr(l, "lädt", "charging")));
                        }
                    });
                });
                ui::bar(ui, f32::from(x.pct) / 100.0, x.pct <= 15 && !x.charging);
            }
        });
        if ch {
            self.glass_d.poke();
        }
    }

    // ------------------------------------------------------------ drivers

    pub(super) fn tab_drivers(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (board, list) = self.drivers.get_or_insert_with(|| (drivers::board(), drivers::installed())).clone();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(&board.model);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::pill_button(ui, tr(l, "Seite des Herstellers", "Maker's website"), false, 0.0).clicked() {
                        open_url(&drivers::support_url(&board));
                    }
                });
            });
            ui.label(dim(&format!("{}, BIOS {}, {}", board.maker, board.bios, board.bios_date)));
        });
        ui.add_space(4.0);
        if gpu::card(&list).is_some() {
            if gpu::get(&self.gpu) == Gpu::Unknown {
                self.check_gpu(ui.ctx());
            }
            self.gpu_card(ui);
            ui.add_space(4.0);
        }
        self.driver_updates(ui);
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.heading(tr(l, "Installierte Treiber", "Installed drivers"));
            for d in &list {
                ui.horizontal(|ui| {
                    ui.label(&d.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(url) = drivers::gpu_url(&d.name).filter(|_| d.class == drivers::Class::Graphics && gpu::card(&list).is_none()) {
                            if ui::pill_button(ui, tr(l, "Neuesten holen", "Get the latest"), false, 0.0).clicked() {
                                open_url(url);
                            }
                        }
                        // Intel dates its chipset drivers 1968 on purpose, so that they never look newer than others.
                        let date = if d.date.as_str() < "1990" { String::new() } else { format!(", {}", d.date) };
                        ui.label(dim(&format!("{}{date}", d.version)));
                    });
                });
            }
        });
    }

    pub(super) fn check_gpu(&self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        gpu::check(&self.gpu, move || ctx.request_repaint());
    }

    fn gpu_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let st = gpu::get(&self.gpu);
        let dir = self.paths.logs.join("update");
        let (mut go, mut check) = (None, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(match &st {
                    Gpu::Available(r) | Gpu::Downloading(r) => format!("{} {}", tr(l, "NVIDIA-Grafiktreiber", "NVIDIA graphics driver"), r.version),
                    _ => tr(l, "NVIDIA-Grafiktreiber", "NVIDIA graphics driver").into(),
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &st {
                    Gpu::Available(r) => {
                        if ui::pill_button(ui, tr(l, "Laden und installieren", "Download and install"), true, 0.0).clicked() {
                            go = Some(r.clone());
                        }
                    }
                    Gpu::Unknown | Gpu::Checking | Gpu::Downloading(_) | Gpu::Installing => {}
                    _ => check = ui::pill_button(ui, tr(l, "Erneut suchen", "Check again"), false, 0.0).clicked(),
                });
            });
            let t = match &st {
                Gpu::Unknown | Gpu::Checking => tr(l, "Fragt NVIDIA nach dem neuesten Treiber", "Asking NVIDIA for the latest driver").into(),
                Gpu::Current => tr(l, "Du hast den neuesten Treiber", "You have the latest driver").into(),
                Gpu::Available(r) => format!("{} {}. {}", tr(l, "Direkt von NVIDIA,", "Straight from NVIDIA,"), r.size, tr(l, "Danach öffnet sich das Installationsprogramm von NVIDIA.", "NVIDIA's installer opens afterwards.")),
                Gpu::Downloading(r) => {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                    let done = std::fs::metadata(gpu::file(&dir)).map_or(0, |m| m.len());
                    format!("{}: {} {} {}", tr(l, "Wird geladen", "Downloading"), bytes(done), tr(l, "von", "of"), r.size)
                }
                Gpu::Installing => tr(l, "Folge dem Fenster von NVIDIA. Der Bildschirm kann kurz schwarz werden.", "Follow NVIDIA's window. The screen may go black briefly.").into(),
                Gpu::Installed => tr(l, "Installiert, fertig", "Installed, all done").into(),
                Gpu::Unreachable => tr(l, "NVIDIA antwortet gerade nicht", "NVIDIA does not answer right now").into(),
                Gpu::Declined => tr(l, "Abgebrochen, es wurde nichts verändert", "Cancelled, nothing was changed").into(),
                Gpu::Failed => tr(l, "Der Download hat nicht geklappt, es wurde nichts verändert", "The download failed, nothing was changed").to_string(),
            };
            ui.label(egui::RichText::new(t).color(if st == Gpu::Failed { ui::ERR } else { ui::TEXT2 }));
        });
        if st == Gpu::Installed {
            self.drivers = None; // read the new version
        }
        if check {
            self.check_gpu(ui.ctx());
        }
        if let Some(r) = go {
            let ctx = ui.ctx().clone();
            gpu::install(&self.gpu, r, dir, move || ctx.request_repaint());
        }
    }

    fn driver_updates(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let st = sysinfo::search_state(&self.driver_search);
        let (mut search, mut install) = (false, None);
        card(ui, |ui| {
            ui.heading(tr(l, "Treiber-Updates", "Driver updates"));
            let mut note = |t: &str| _ = ui.label(t);
            match &st {
                Search::Idle => note(tr(l, "Fragt Windows Update. Dort liegen nur Treiber, die zu genau deiner Hardware passen.", "Asks Windows Update. It only offers drivers that fit exactly your hardware.")),
                Search::Running => return note(tr(l, "Suche läuft, das kann eine Minute dauern", "Searching, this can take a minute")),
                Search::Installing => return note(tr(l, "Wird installiert, lass den PC bitte an. Der Bildschirm kann kurz flackern.", "Installing, please keep the PC on. The screen may flicker briefly.")),
                Search::Installed { reboot: true } => note(tr(l, "Installiert. Starte den PC neu, damit es wirkt.", "Installed. Restart the PC to finish.")),
                Search::Installed { reboot: false } => note(tr(l, "Installiert, fertig", "Installed, all done")),
                Search::Declined => note(tr(l, "Abgebrochen, es wurde nichts verändert", "Cancelled, nothing was changed")),
                Search::InstallFailed => _ = ui.colored_label(ui::ERR, tr(l, "Windows konnte den Treiber nicht installieren. Versuch es über Einstellungen > Windows Update.", "Windows could not install the driver. Try Settings > Windows Update.")),
                Search::Failed(f) => {
                    ui.colored_label(ui::ERR, match f {
                        drivers::Fail::Offline => tr(l, "Windows Update ist nicht erreichbar, ist das Internet an?", "Windows Update cannot be reached, is the internet connected?"),
                        drivers::Fail::Blocked => tr(l, "Windows Update ist auf diesem PC abgeschaltet", "Windows Update is turned off on this PC"),
                        drivers::Fail::Other(_) => tr(l, "Windows Update hat einen Fehler gemeldet, versuch es später noch einmal", "Windows Update reported an error, try again later"),
                    });
                }
                Search::Found(v) if v.is_empty() => note(tr(l, "Alles aktuell, Windows Update hat nichts Neueres", "Up to date, Windows Update has nothing newer")),
                Search::Found(v) => {
                    for u in v {
                        let mut on = !self.driver_skip.contains(&u.id);
                        ui.horizontal(|ui| {
                            ui.label(&u.title);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui::toggle(ui, &mut on).changed() && !self.driver_skip.remove(&u.id) {
                                    self.driver_skip.insert(u.id.clone());
                                }
                                ui.label(dim(&bytes(u.size)));
                            });
                        });
                    }
                    let ids: Vec<String> = v.iter().filter(|u| !self.driver_skip.contains(&u.id)).map(|u| u.id.clone()).collect();
                    ui.add_enabled_ui(!ids.is_empty(), |ui| {
                        if ui::pill_button(ui, tr(l, "Ausgewählte installieren", "Install selected"), true, 0.0).clicked() {
                            install = Some(ids);
                        }
                    });
                    ui.label(dim(tr(l, "Windows fragt einmal nach Administratorrechten", "Windows asks once for administrator rights")));
                    return;
                }
            }
            search = ui::pill_button(ui, tr(l, "Nach Treibern suchen", "Look for drivers"), st == Search::Idle, 0.0).clicked();
        });
        let ctx = ui.ctx().clone();
        if search {
            sysinfo::search(&self.driver_search, move || ctx.request_repaint());
        } else if let Some(ids) = install {
            sysinfo::install(&self.driver_search, ids, move || ctx.request_repaint());
        }
    }

    // ------------------------------------------------------------ settings

    pub(super) fn check_update(&self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        update::check(&self.update, move || ctx.request_repaint());
    }

    /// Once per start, over the Overview. "Later" leaves the card there.
    fn update_popup(&mut self, ctx: &egui::Context) {
        let Update::Available(r) = update::get(&self.update) else { return };
        if self.update_later {
            return;
        }
        let l = self.lang;
        let frame = Frame::new().fill(ctx.global_style().visuals.window_fill).corner_radius(16.0).inner_margin(24.0).stroke(Stroke::new(1.0, ui::w(24)));
        let m = egui::Modal::new(egui::Id::unique("update")).frame(frame).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(format!("Prismglas {} {}", r.version(), tr(l, "ist da", "is out")));
            ui.label(tr(l, "Empfohlen: Updates beheben Fehler und bringen Neues. Deine Einstellungen bleiben.", "Recommended: updates fix problems and bring new features. Your settings stay."));
            ui.label(dim(tr(l, "Die Taskleiste kann kurz verschwinden, offene Ordnerfenster werden dann geschlossen.", "The taskbar may disappear for a moment, open folder windows are closed then.")));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let go = ui::pill_button(ui, tr(l, "Update installieren", "Install update"), true, 0.0).clicked();
                (go, ui::pill_button(ui, tr(l, "Später", "Later"), false, 0.0).clicked())
            })
            .inner
        });
        let (go, later) = m.inner;
        if go {
            let c = ctx.clone();
            update::install(&self.update, r, self.paths.logs.join("update"), move || c.request_repaint());
        }
        self.update_later = go || later || m.should_close();
    }

    fn update_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let st = update::get(&self.update);
        let (mut go, mut check) = (None, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(match &st {
                    Update::Available(r) => format!("Version {} {}", r.version(), tr(l, "ist da", "is out")),
                    _ => format!("Prismglas {}", update::VERSION),
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &st {
                    Update::Available(r) => {
                        if ui::pill_button(ui, tr(l, "Update installieren", "Install update"), true, 0.0).clicked() {
                            go = Some(r.clone());
                        }
                    }
                    Update::Checking | Update::Installing => {}
                    _ => check = ui::pill_button(ui, tr(l, "Nach Updates suchen", "Check for updates"), false, 0.0).clicked(),
                });
            });
            let t = match &st {
                Update::Unknown => return,
                Update::Checking => tr(l, "Suche nach Updates", "Checking for updates"),
                Update::Current => tr(l, "Du hast die neueste Version", "You have the latest version"),
                Update::Unreachable => tr(l, "Gerade ist kein Update abrufbar", "No update available right now"),
                Update::Failed => tr(l, "Der Download hat nicht geklappt, es wurde nichts verändert", "The download failed, nothing was changed"),
                Update::Installing => tr(l, "Wird geladen. Prismglas startet danach von selbst neu.", "Downloading. Prismglas restarts by itself afterwards."),
                Update::Available(_) => tr(l, "Die Taskleiste verschwindet kurz und offene Ordnerfenster werden geschlossen. Deine Einstellungen bleiben.", "The taskbar disappears for a moment and open folder windows are closed. Your settings stay."),
            };
            ui.label(egui::RichText::new(t).color(if st == Update::Failed { ui::ERR } else { ui::TEXT2 }));
        });
        let ctx = ui.ctx().clone();
        if check {
            self.check_update(&ctx);
        }
        if let Some(r) = go {
            update::install(&self.update, r, self.paths.logs.join("update"), move || ctx.request_repaint());
        }
    }

    pub(super) fn tab_settings(&mut self, ui: &mut Ui) {
        let l = self.lang;
        self.update_card(ui);
        ui.add_space(4.0);
        let before = (self.lang, self.updates);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr(l, "Sprache", "Language"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::segmented(ui, &mut self.lang, &[(Lang::En, "English"), (Lang::De, "Deutsch")], false));
            });
            ui.horizontal(|ui| {
                ui.label(tr(l, "Beim Öffnen nach Updates suchen", "Look for updates when opening"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::toggle(ui, &mut self.updates));
            });
        });
        if (self.lang, self.updates) != before {
            let p = Prefs { german: self.lang == Lang::De, updates: self.updates };
            self.err = p.save(&self.paths.prefs).err().map(|e| format!("{}: {e}", self.paths.prefs.display()));
        }
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr(l, "Etwas klappt nicht?", "Something does not work?"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::pill_button(ui, tr(l, "Log-Ordner öffnen", "Open log folder"), false, 0.0).clicked() {
                        open_folder(&self.paths.logs);
                    }
                });
            });
            // The licences ask for these names.
            ui.label(muted("OpenRGB GPL-2.0, PawnIO modules LGPL-2.1, WirelessBattery GPL-3.0, Unslop by Damir Sokolovsky CC BY 4.0"));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_in_words() {
        let d = |health, temp, warning| Disk { index: 0, model: String::new(), firmware: String::new(), size: 0, letters: vec![], usb: false, ssd: true, health, temp, hours: None, written: None, spare: None, warning };
        assert_eq!(verdict(&d(Some(82), Some(40), false)), Verdict::Good);
        assert_eq!(verdict(&d(Some(82), Some(75), false)), Verdict::Hot);
        assert_eq!(verdict(&d(Some(9), Some(75), false)), Verdict::Worn);
        assert_eq!(verdict(&d(Some(82), None, true)), Verdict::Failing);
        assert_eq!(verdict(&d(None, None, false)), Verdict::Unknown);
        assert_eq!((bytes(1_000_204_886_016).as_str(), bytes(512_110_190_592).as_str(), bytes(101_998).as_str()), ("1.0 TB", "512 GB", "101 KB"));
    }
}
