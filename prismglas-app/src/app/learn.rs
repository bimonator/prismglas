//! "More from your PC": short tasks that Prismglas checks itself, each explained in plain words.

use super::*;
use prismglas_sys::network::{dns_kind, Dns};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Task {
    Ram,
    Start,
    Space,
    Drives,
    Cool,
    Drivers,
    Dns,
    Rival,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Done,
    Open,
    Unknown,
}

impl Task {
    const ALL: [Task; 8] = [Task::Ram, Task::Start, Task::Space, Task::Drives, Task::Cool, Task::Drivers, Task::Dns, Task::Rival];

    fn icon(self) -> ui::Icon {
        match self {
            Task::Ram => ui::Icon::Ram,
            Task::Start => ui::Icon::Power,
            Task::Space => ui::Icon::Broom,
            Task::Drives => ui::Icon::Disk,
            Task::Cool => ui::Icon::Gauge,
            Task::Drivers => ui::Icon::Download,
            Task::Dns => ui::Icon::Shield,
            Task::Rival => ui::Icon::Warn,
        }
    }

    fn name(self, l: Lang) -> &'static str {
        match self {
            Task::Ram => tr(l, "RAM mit vollem Takt", "Memory at full speed"),
            Task::Start => tr(l, "Start mit Windows", "Start with Windows"),
            Task::Space => tr(l, "Genug Platz", "Enough space"),
            Task::Drives => tr(l, "Laufwerke gesund", "Drives healthy"),
            Task::Cool => tr(l, "Kühler Prozessor", "Cool processor"),
            Task::Drivers => tr(l, "Treiber aktuell", "Drivers up to date"),
            Task::Dns => tr(l, "Privat im Netz", "Private online"),
            Task::Rival => tr(l, "Nichts im Weg", "Nothing in the way"),
        }
    }

    fn why(self, l: Lang) -> &'static str {
        match self {
            Task::Ram => tr(l, "Arbeitsspeicher läuft ab Werk oft langsamer, als auf der Packung steht. Im BIOS schaltet das Profil XMP (Intel) oder EXPO (AMD) den vollen Takt ein. Das bringt vor allem Spielen mehr Bilder pro Sekunde.", "Memory often runs slower than the box says until you change it. In the BIOS, the profile XMP (Intel) or EXPO (AMD) turns on the full speed. Games gain the most from it."),
            Task::Start if !prismglas_sys::windows_11() => tr(l, "Startet Prismglas mit Windows, sind Licht und Lüfter sofort so, wie du sie eingestellt hast.", "If Prismglas starts with Windows, lights and fans are right from the first second."),
            Task::Start => tr(l, "Startet Prismglas mit Windows, sind Licht, Lüfter und Glas sofort so, wie du sie eingestellt hast.", "If Prismglas starts with Windows, lights, fans and glass are right from the first second."),
            Task::Space => tr(l, "Windows und SSDs brauchen freien Platz zum Arbeiten. Unter etwa 10 % wird der PC spürbar langsamer, und Updates können scheitern.", "Windows and SSDs need free room to work. Below about 10 % the PC gets noticeably slower and updates can fail."),
            Task::Drives => tr(l, "Jedes Laufwerk nutzt sich ab und meldet selbst, wie viel Leben es noch hat. Wer das im Blick hat, sichert seine Daten rechtzeitig.", "Every drive wears out and reports how much life is left. Keep an eye on it and you back up your data in time."),
            Task::Cool => tr(l, "Wird der Prozessor zu heiß, bremst er sich selbst. Unter 80 °C hat er Reserve. Staub und zu leise Lüfter sind die häufigsten Ursachen für Hitze.", "A processor that gets too hot slows itself down. Below 80 °C it has room to spare. Dust and fans set too quiet are the usual causes."),
            Task::Drivers => tr(l, "Treiber sind die Übersetzer zwischen Windows und deinen Geräten. Neue beheben Abstürze und machen aktuelle Spiele schneller.", "Drivers translate between Windows and your devices. New ones fix crashes and make recent games faster."),
            Task::Dns => tr(l, "DNS ist das Telefonbuch des Internets: Es übersetzt Namen in Adressen. Wer es betreibt, sieht, welche Seiten du öffnest. Quad9 (9.9.9.9), Cloudflare (1.1.1.1) oder ein VPN speichern das nach eigenen Angaben nicht dauerhaft.", "DNS is the phone book of the internet: it turns names into addresses. Whoever runs it sees which sites you open. Quad9 (9.9.9.9), Cloudflare (1.1.1.1) or a VPN say they do not keep that."),
            Task::Rival => tr(l, "Zwei Programme, die dieselben Lüfter und Lichter steuern, überschreiben sich gegenseitig. Eins reicht.", "Two programs that control the same fans and lights keep overwriting each other. One is enough."),
        }
    }
}

/// Newest known facts for the check, apart from the readings.
struct Facts<'a> {
    starts: bool,
    /// Hottest processor moment of the last minutes.
    hot: Option<f32>,
    drivers: &'a driverjob::Drivers,
}

fn state(t: Task, s: &Snap, f: &Facts) -> State {
    let is = |x: Option<bool>| x.map_or(State::Unknown, |ok| if ok { State::Done } else { State::Open });
    match t {
        Task::Ram => is(s.pc.bios.ram.as_ref().map(|r| r.full_speed())),
        Task::Start => is(Some(f.starts)),
        Task::Space => is((!s.drives.is_empty()).then(|| s.drives.iter().all(|(_, free, total)| *free as f64 >= *total as f64 * 0.1))),
        Task::Drives => {
            let known: Vec<bool> = s.disks.iter().filter(|d| d.warning || d.health.is_some()).map(|d| !d.warning && d.health.is_some_and(|h| h > 10)).collect();
            is((!known.is_empty()).then(|| known.iter().all(|x| *x)))
        }
        Task::Cool => is(f.hot.map(|t| t < 80.0)),
        Task::Drivers => match f.drivers {
            d if d.nvidia.is_some() || !d.windows.is_empty() => State::Open,
            d if d.full && d.step == Step::Ready && !d.nvidia_silent && d.windows_error.is_none() => State::Done,
            _ => State::Unknown,
        },
        Task::Dns => match s.way.dns.map(|ip| dns_kind(ip, s.way.vpn.is_some(), s.way.dns_near)) {
            _ if s.way.vpn.is_some() => State::Done,
            Some(Dns::Known(_, private)) => is(Some(private)),
            Some(Dns::Router) => State::Open,
            _ => State::Unknown,
        },
        Task::Rival => is(Some(s.rivals.is_empty())),
    }
}

/// What this PC says about the task.
fn value(t: Task, l: Lang, s: &Snap, f: &Facts) -> Option<String> {
    Some(match t {
        Task::Ram => s.pc.bios.ram.as_ref().map(|r| format!("{} {}, {} {} MHz", tr(l, "Läuft mit", "Runs at"), r.now, tr(l, "möglich sind", "possible are"), r.rated))?,
        Task::Space => s.drives.iter().map(|(c, free, total)| format!("{c}: {} %", free * 100 / total.max(&1))).collect::<Vec<_>>().join("  ") + tr(l, " frei", " free"),
        Task::Drives => s.disks.iter().filter_map(|d| Some(format!("{} {} %", d.letters.first().map_or_else(|| d.model.clone(), |c| format!("{c}:")), d.health?))).collect::<Vec<_>>().join("  ") + tr(l, " Restleben", " life left"),
        Task::Cool => format!("{} {:.0} °C", tr(l, "Höchstens", "At most"), f.hot?),
        Task::Rival if !s.rivals.is_empty() => s.rivals.join(", "),
        Task::Dns => s.way.vpn.clone().or_else(|| s.way.dns.map(|ip| format!("DNS {ip}")))?,
        _ => return None,
    })
}

impl App {
    fn hot(&self) -> Option<f32> {
        self.history.temp_range().map(|r| r.1)
    }

    pub(super) fn learn_card(&mut self, ui: &mut Ui, s: &Snap) {
        let l = self.lang;
        let d = driverjob::get(&self.driver_job);
        let f = Facts { starts: self.starts, hot: self.hot(), drivers: &d };
        let states = Task::ALL.map(|t| state(t, s, &f));
        let done = states.iter().filter(|x| **x == State::Done).count();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Mehr aus deinem PC", "More from your PC"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(dim(&format!("{done} {} {}", tr(l, "von", "of"), Task::ALL.len()))));
            });
            ui::bar(ui, done as f32 / Task::ALL.len() as f32, false);
            let w = ((ui.available_width() - 24.0) / 4.0).floor();
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for row in 0..2 {
                ui.horizontal(|ui| {
                    for (t, st) in Task::ALL.into_iter().zip(states).skip(row * 4).take(4) {
                        let r = ui::tile(ui, vec2(w, 88.0), 12.0, false, |p, r| {
                            ui::icon_at(p, r.center_top() + vec2(-18.0, 12.0), 1.5, t.icon(), if st == State::Open { ui::text() } else { ui::text2() });
                            let mut job = egui::text::LayoutJob::simple(t.name(l).into(), FontId::proportional(12.0), ui::text(), w - 12.0);
                            (job.wrap.max_rows, job.wrap.break_anywhere) = (1, false);
                            let g = p.layout_job(job);
                            p.galley(pos2(r.center().x - g.size().x / 2.0, r.bottom() - 26.0), g, ui::text());
                            let corner = r.right_top() + vec2(-28.0, 6.0);
                            match st {
                                State::Done => ui::icon_at(p, corner, 0.9, ui::Icon::Check, ui::OK),
                                State::Open => _ = p.circle_filled(corner + vec2(14.0, 10.0), 4.0, ui::ACCENT),
                                State::Unknown => {}
                            }
                        });
                        let word = match st {
                            State::Done => tr(l, "erledigt", "done"),
                            State::Open => tr(l, "offen", "to do"),
                            State::Unknown => tr(l, "noch nicht geprüft", "not checked yet"),
                        };
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {word}", t.name(l))));
                        if r.on_hover_text(format!("{}, {word}", t.name(l))).clicked() {
                            self.task = Some(t);
                        }
                    }
                });
            }
        });
    }

    pub(super) fn task_window(&mut self, ctx: &egui::Context) {
        let (Some(t), Some(s)) = (self.task, &self.sys) else { return };
        let l = self.lang;
        let d = driverjob::get(&self.driver_job);
        let f = Facts { starts: self.starts, hot: self.hot(), drivers: &d };
        let (st, own) = (state(t, s, &f), value(t, l, s, &f));
        let act = match t {
            Task::Start if st == State::Open => Some(tr(l, "Einschalten", "Turn on")),
            Task::Space => Some(tr(l, "Aufräumen", "Clean up")),
            Task::Cool => Some(tr(l, "Zu den Lüftern", "Go to fans")),
            Task::Drivers => Some(tr(l, "Zu den Treibern", "Go to drivers")),
            Task::Dns if st == State::Open => Some(tr(l, "Netzwerk-Einstellungen", "Network settings")),
            Task::Rival if st == State::Open => Some(tr(l, "Autostart-Programme", "Startup programs")),
            _ => None,
        };
        let ((go, ok), closed) = ui::modal(ctx, "task", 440.0, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, t.icon(), ui::text2());
                ui.heading(t.name(l));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match st {
                    State::Done => ui::icon(ui, ui::Icon::Check, ui::OK),
                    State::Open => _ = ui.label(tr(l, "Hier geht noch was", "Room to improve")),
                    State::Unknown => _ = ui.label(dim(tr(l, "Noch nicht geprüft", "Not checked yet"))),
                });
            });
            if let Some(v) = own {
                ui.label(egui::RichText::new(v).size(16.0).family(FontFamily::Name(ui::SEMIBOLD.into())));
            }
            ui.label(dim(t.why(l)));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let go = act.is_some_and(|a| ui::pill_button(ui, a, true, 0.0).clicked());
                (go, ui::pill_button(ui, tr(l, "Schließen", "Close"), false, 0.0).clicked())
            })
            .inner
        });
        if go || ok || closed {
            self.task = None;
        }
        if go {
            match t {
                Task::Start => self.set_start(true),
                Task::Space => self.cleaning = true,
                Task::Cool => self.tab = Tab::Fans,
                Task::Drivers => self.tab = Tab::Drivers,
                Task::Dns => pages::open_url("ms-settings:network"),
                Task::Rival => pages::open_url("ms-settings:startupapps"),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_itself() {
        let mut s = Snap { drives: vec![('C', 5, 100)], ..Snap::default() };
        let mut d = driverjob::Drivers::default();
        let st = |t, s: &Snap, d: &driverjob::Drivers, hot| state(t, s, &Facts { starts: false, hot, drivers: d });
        assert_eq!(st(Task::Space, &s, &d, None), State::Open);
        assert_eq!([Task::Ram, Task::Drives, Task::Cool, Task::Drivers, Task::Dns].map(|t| st(t, &s, &d, None)), [State::Unknown; 5]);
        assert_eq!((st(Task::Cool, &s, &d, Some(79.0)), st(Task::Cool, &s, &d, Some(91.0))), (State::Done, State::Open));
        s.drives[0].1 = 10;
        assert_eq!(st(Task::Space, &s, &d, None), State::Done);
        // The router passes the questions on to the provider; in a VPN the same kind of address is fine.
        s.way.dns = "192.168.1.1".parse().ok();
        assert_eq!(st(Task::Dns, &s, &d, None), State::Open);
        s.way.vpn = Some("x".into());
        assert_eq!(st(Task::Dns, &s, &d, None), State::Done);
        // Only a full search can say that everything is current.
        d.step = Step::Ready;
        assert_eq!(st(Task::Drivers, &s, &d, None), State::Unknown);
        d.full = true;
        assert_eq!(st(Task::Drivers, &s, &d, None), State::Done);
    }
}
