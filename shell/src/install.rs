//! The installer: asks a few questions and hands the answers to `yurt-install`, which does the work as root.
//! Nothing is written before the last page, where the disk is named again.
use crate::{config, draw::{Color, Rect, Weight}, icons, lang::Lang, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake}};
use std::{fs, io::Write, process::{Command, Stdio}, sync::mpsc::{Receiver, Sender, channel}, time::Duration};

const HELPER: &str = "/usr/lib/yurt/yurt-install";

#[derive(Clone, PartialEq, Debug)]
struct Disk {
    dev: String,
    identity: String,
    bytes: u64,
    model: String,
    holds: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Place,
    Person,
    Disk,
    Sure,
    Working(u32),
    Done,
    Failed,
}

#[derive(Clone, PartialEq)]
pub enum Act {
    Language(String),
    Keyboard(&'static str),
    Zone(String),
    Type(usize),
    Show,
    Disk(usize),
    Erase,
    Again,
    Back,
    Next,
    Restart,
}

enum News {
    Disks(Vec<Disk>),
    Ended(bool),
}

pub struct Install {
    step: Step,
    languages: Vec<(String, String)>,
    language: String,
    keyboard: String,
    zones: Vec<String>,
    zone: String,
    /// City, name, password, password again, computer
    texts: [String; 5],
    at: usize,
    disks: Option<Vec<Disk>>,
    disk: Option<usize>,
    erase: bool,
    show: bool,
    why: String,
    news: (Sender<News>, Receiver<News>),
}

fn disks(text: &str) -> Vec<Disk> {
    text.lines().filter_map(|l| {
        let mut p = l.split('\t').map(str::to_string);
        Some(Disk { dev: p.next()?, identity: p.next()?, bytes: p.next()?.parse().ok()?, model: p.next()?, holds: p.next()? })
    }).collect()
}

/// A login name from a person's name: small letters without accents.
fn login(name: &str) -> String {
    let t: String = name.to_lowercase().chars().filter_map(|c| match c {
        'a'..='z' | '0'..='9' => Some(c),
        'ç' => Some('c'), 'ğ' => Some('g'), 'ı' | 'î' | 'í' => Some('i'), 'ö' | 'ó' => Some('o'), 'ş' => Some('s'), 'ü' | 'û' | 'ú' => Some('u'),
        'â' | 'á' | 'à' | 'ä' => Some('a'), 'é' | 'è' | 'ê' => Some('e'), 'ñ' => Some('n'), ' ' | '-' => Some('-'),
        _ => None,
    }).collect();
    let t: String = t.trim_matches(|c: char| c == '-' || c.is_ascii_digit()).chars().take(24).collect();
    let t = t.trim_end_matches('-');
    if t.is_empty() { "user".into() } else { t.into() }
}

/// The same, but not one the system already uses.
fn free_login(name: &str) -> String {
    let taken = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let l = login(name);
    // "yurt" belongs to the USB drive and is not taken along
    if l != "yurt" && taken.lines().any(|t| t.split(':').next() == Some(&l)) { format!("{l}1") } else { l }
}

fn host(t: &str) -> bool {
    !t.is_empty() && t.len() < 64 && !t.starts_with('-') && !t.ends_with('-') && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn size(b: u64) -> String {
    if b >= 1_000_000_000_000 { format!("{:.1} TB", b as f64 / 1e12) } else { format!("{} GB", b / 1_000_000_000) }
}

impl Install {
    pub fn new(wake: &Wake, _: &Lang) -> Self {
        let language = config::Config::load().language;
        let mut s = Install {
            step: Step::Place, languages: crate::settings::languages(), language, keyboard: config::keyboard(), zones: crate::settings::zones(), zone: String::new(), texts: Default::default(), at: 0,
            disks: None, disk: None, erase: false, show: false, why: String::new(), news: channel(),
        };
        if s.language == "tr" {
            s.zone = "Europe/Istanbul".into();
        }
        s.texts[4] = "yurt".into();
        s.look(wake);
        s
    }

    fn look(&mut self, wake: &Wake) {
        (self.disks, self.disk, self.erase) = (None, None, false);
        let (tx, Some(wake)) = (self.news.0.clone(), wake.copy()) else { return };
        std::thread::spawn(move || {
            let o = Command::new("sudo").args(["-n", HELPER, "disks"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            let _ = tx.send(News::Disks(o.map(|o| disks(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()));
            wake.now();
        });
    }

    fn chosen(&self) -> Option<&Disk> {
        self.disks.as_ref()?.get(self.disk?)
    }

    fn found(&self) -> Vec<&String> {
        let want = self.texts[0].to_lowercase().replace(' ', "_");
        self.zones.iter().filter(|z| if want.is_empty() { **z == self.zone } else { z.to_lowercase().contains(&want) }).take(3).collect()
    }

    /// May the next page open?
    fn ready(&self) -> bool {
        match self.step {
            Step::Place => !self.zone.is_empty(),
            Step::Person => !self.texts[1].trim().is_empty() && !self.texts[2].is_empty() && self.texts[2] == self.texts[3] && host(&self.texts[4]),
            Step::Disk => self.chosen().is_some(),
            Step::Sure => self.erase && self.chosen().is_some(),
            _ => false,
        }
    }

    fn start(&mut self, cx: &Cx) {
        let Some(d) = self.chosen().cloned() else { return };
        let name = self.texts[1].trim();
        // the same as now, or the password could not be typed again
        let keyboard = config::keyboard();
        let answers = format!(
            "disk = {}\nidentity = {}\nerase = yes\nuser = {}\nname = {name}\npassword = {}\nhost = {}\nlanguage = {}\nzone = {}\nkeyboard = {keyboard}\n",
            d.dev, d.identity, free_login(name), self.texts[2], self.texts[4], self.language, self.zone
        );
        self.step = Step::Working(0);
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        std::thread::spawn(move || {
            let ok = Command::new("sudo").args(["-n", HELPER]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().and_then(|mut c| {
                if let Some(mut i) = c.stdin.take() {
                    i.write_all(answers.as_bytes())?;
                }
                c.wait()
            });
            let _ = tx.send(News::Ended(ok.is_ok_and(|s| s.success())));
            wake.now();
        });
    }

    fn holds(l: &Lang, d: &Disk) -> String {
        l.t(match d.holds.as_str() {
            "windows" => "Windows and its files are on this disk",
            "linux" => "Another Linux system is on this disk",
            "empty" => "Empty",
            _ => "There may be files on this disk",
        }).into()
    }
}

/// A line to type in; only the one in use has a cursor.
fn field(ui: &mut Ui<Act>, r: Rect, label: &str, text: &str, used: bool, n: usize) {
    ui.text(label, Weight::Medium, 15.0, r.x + 4.0, r.y - 14.0, Color::SOFT);
    ui.hit(r, Act::Type(n));
    if used {
        ui.round(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), r.h / 2.0 + 2.0, Color::ACCENT.alpha(0.5));
        ui.round(r, r.h / 2.0, Color(15, 30, 34, 1.0));
        ui.field(r, None, text, "");
    } else {
        ui.round(r, r.h / 2.0, Color::TEXT.alpha(0.1));
        let t = ui.fit(text, Weight::Medium, 16.0, r.w - 36.0);
        ui.text(&t, Weight::Medium, 16.0, r.x + 18.0, r.y + r.h / 2.0, Color::TEXT);
    }
}

impl App for Install {
    type Act = Act;
    const ID: &'static str = "yurt-install";
    const SIZE: (f32, f32) = (820.0, 620.0);
    fn title(&self) -> &'static str {
        "Install Yurt OS"
    }
    fn every(&self) -> Option<Duration> {
        matches!(self.step, Step::Working(_)).then_some(Duration::from_millis(700))
    }
    fn tick(&mut self, _: &mut Cx) -> bool {
        let now = fs::read_to_string("/run/yurt/install").ok().and_then(|t| t.trim().parse().ok());
        match (self.step, now) {
            (Step::Working(old), Some(n)) if n != old => {
                self.step = Step::Working(n);
                true
            }
            _ => false,
        }
    }
    fn woke(&mut self, _: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Disks(d) => {
                    self.disk = (d.len() == 1).then_some(0);
                    self.disks = Some(d);
                }
                News::Ended(ok) => {
                    self.step = if ok { Step::Done } else { Step::Failed };
                    self.why = fs::read_to_string("/run/yurt/install").unwrap_or_default().trim().trim_start_matches("failed ").into();
                }
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        let (x, right) = (48.0, ui.w - 48.0);
        ui.icon(icons::DOWNLOAD, 22.0, 28.0, 25.0, Color::ACCENT);
        ui.text(l.t("Install Yurt OS"), Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
        if !matches!(self.step, Step::Working(_)) {
            ui.window_buttons(36.0);
        }
        let head = |ui: &mut Ui<Act>, t: &str, what: &str| {
            ui.text(t, Weight::Semi, 26.0, x, 108.0, Color::TEXT);
            ui.text(what, Weight::Regular, 15.0, x, 140.0, Color::SOFT);
        };
        match self.step {
            Step::Place => {
                head(ui, l.t("Language and place"), l.t("You can change these later in Settings"));
                let on = self.languages.iter().position(|n| n.0 == self.language).unwrap_or(0);
                ui.text(l.t("Language"), Weight::Semi, 18.0, x, 196.0, Color::TEXT);
                let all: Vec<(&str, Act)> = self.languages.iter().map(|(c, n)| (n.as_str(), Act::Language(c.clone()))).collect();
                ui.choice(&all, on, right, 196.0);
                ui.text(l.t("Keyboard"), Weight::Semi, 18.0, x, 252.0, Color::TEXT);
                let all: Vec<(&str, Act)> = config::KEYBOARDS.iter().map(|k| (k.0, Act::Keyboard(k.1))).collect();
                let on = config::KEYBOARDS.iter().position(|k| self.keyboard.split(',').next() == Some(k.1)).unwrap_or(0);
                ui.choice(&all, on, right, 252.0);
                ui.text(l.t("Time zone"), Weight::Semi, 18.0, x, 308.0, Color::TEXT);
                ui.field(Rect::new(x, 334.0, right - x, 46.0), Some(icons::SEARCH), &self.texts[0], l.t("Search a city"));
                for (i, z) in self.found().into_iter().enumerate() {
                    let r = Rect::new(x, 390.0 + i as f32 * 46.0, right - x, 42.0);
                    let over = ui.hit(r, Act::Zone(z.clone()));
                    ui.round(r, 16.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
                    let (area, city) = z.rsplit_once('/').unwrap_or(("", z));
                    ui.text(&city.replace('_', " "), Weight::Semi, 16.0, r.x + 18.0, r.y + 21.0, Color::TEXT);
                    ui.right(l.t(area), Weight::Regular, 14.0, right - 50.0, r.y + 21.0, Color::SOFT);
                    if *z == self.zone {
                        ui.icon(icons::CHECK, 18.0, right - 36.0, r.y + 12.0, Color::ACCENT);
                    }
                }
            }
            Step::Person => {
                head(ui, l.t("Who will use this computer?"), l.t("The password opens the lock screen. Do not forget it: nobody can read it back"));
                let half = (right - x - 24.0) / 2.0;
                let show = self.show;
                let dots = |t: &str| if show { t.to_string() } else { "•".repeat(t.chars().count()) };
                field(ui, Rect::new(x, 204.0, right - x, 46.0), l.t("Your name"), &self.texts[1], self.at == 1, 1);
                field(ui, Rect::new(x, 296.0, half, 46.0), l.t("Password"), &dots(&self.texts[2]), self.at == 2, 2);
                field(ui, Rect::new(x + half + 24.0, 296.0, half, 46.0), l.t("Password again"), &dots(&self.texts[3]), self.at == 3, 3);
                field(ui, Rect::new(x, 388.0, half, 46.0), l.t("Name of the computer"), &self.texts[4], self.at == 4, 4);
                ui.text(l.t("Show the password"), Weight::Medium, 16.0, x + half + 28.0, 411.0, Color::TEXT);
                ui.switch(show, right, 411.0, Act::Show);
                let wrong = if !self.texts[3].is_empty() && !self.texts[2].starts_with(self.texts[3].as_str()) {
                    l.t("The two passwords are not the same")
                } else if !self.texts[4].is_empty() && !host(&self.texts[4]) {
                    l.t("Only small letters, digits and - in the computer's name")
                } else {
                    ""
                };
                ui.text(wrong, Weight::Medium, 15.0, x, 470.0, Color::ACCENT);
            }
            Step::Disk => {
                head(ui, l.t("Where to install?"), l.t("The whole disk is used and everything on it is erased"));
                match &self.disks {
                    None => drop(ui.text(l.t("Looking for disks…"), Weight::Medium, 17.0, x, 200.0, Color::SOFT)),
                    Some(d) if d.is_empty() => drop(ui.text(l.t("No disk with at least 16 GB was found"), Weight::Medium, 17.0, x, 200.0, Color::SOFT)),
                    Some(d) => {
                        for (i, d) in d.iter().take(4).enumerate() {
                            let r = Rect::new(x, 176.0 + i as f32 * 76.0, right - x, 66.0);
                            let over = ui.hit(r, Act::Disk(i));
                            ui.round(r, 20.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
                            let name = ui.fit(if d.model.is_empty() { &d.dev } else { &d.model }, Weight::Semi, 17.0, r.w - 260.0);
                            ui.text(&name, Weight::Semi, 17.0, r.x + 22.0, r.y + 22.0, Color::TEXT);
                            let holds = Self::holds(l, d);
                            ui.text(&holds, Weight::Regular, 14.0, r.x + 22.0, r.y + 46.0, if d.holds == "empty" { Color::SOFT } else { Color::ACCENT });
                            ui.right(&size(d.bytes), Weight::Medium, 16.0, right - 60.0, r.y + 33.0, Color::SOFT);
                            if self.disk == Some(i) {
                                ui.icon(icons::CHECK, 20.0, right - 44.0, r.y + 23.0, Color::ACCENT);
                            }
                        }
                    }
                }
                if self.disks.is_some() {
                    ui.button(l.t("Look again"), Rect::new(ui.w / 2.0 - 80.0, ui.h - 66.0, 160.0, 42.0), Act::Again);
                }
            }
            Step::Sure => {
                let Some(d) = self.chosen().cloned() else { return };
                head(ui, l.t("Everything on this disk will be erased"), l.t("This cannot be undone. Copy what you want to keep to another disk first"));
                let r = Rect::new(x, 180.0, right - x, 108.0);
                ui.round(r, 24.0, Color::ACCENT.alpha(0.16));
                let name = ui.fit(&format!("{}  {}", if d.model.is_empty() { &d.dev } else { &d.model }, size(d.bytes)), Weight::Semi, 21.0, r.w - 56.0);
                ui.text(&name, Weight::Semi, 21.0, r.x + 28.0, r.y + 38.0, Color::TEXT);
                let holds = Self::holds(l, &d);
                ui.text(&holds, Weight::Medium, 16.0, r.x + 28.0, r.y + 72.0, Color::ACCENT);
                ui.text(l.t("Erase this disk"), Weight::Semi, 18.0, x, 338.0, Color::TEXT);
                ui.text(l.t("Programs, photos and documents on it are lost"), Weight::Regular, 14.0, x, 362.0, Color::SOFT);
                ui.switch(self.erase, right, 348.0, Act::Erase);
            }
            Step::Working(n) => {
                head(ui, l.t("Installing"), l.t("Do not turn off the computer and leave the USB drive in"));
                let r = Rect::new(x, 300.0, right - x, 6.0);
                ui.round(r, 3.0, Color::PALE);
                ui.round(Rect { w: r.w * n.min(100) as f32 / 100.0, ..r }, 3.0, Color::TEXT);
                let t = l.percent(n);
                ui.centre(&t, Weight::Semi, 34.0, Rect::new(x, 220.0, right - x, 50.0), Color::TEXT);
            }
            Step::Done => {
                head(ui, l.t("Yurt OS is installed"), l.t("Restart, and take the USB drive out when the screen goes dark"));
                ui.icon(icons::CHECK, 96.0, ui.w / 2.0 - 48.0, 230.0, Color::ACCENT);
            }
            Step::Failed => {
                head(ui, l.t("Yurt OS could not be installed"), l.t(match self.why.as_str() {
                    "changed" | "disk" => "The disk is not the one that was chosen. Nothing was erased",
                    "small" => "The disk is too small. Nothing was erased",
                    "confirm" | "user" | "password" | "host" | "language" | "zone" | "name" | "program" => "The answers were not accepted. Nothing was erased",
                    "write" | "copy" => "The disk could not be written. It may be damaged",
                    _ => "Something went wrong. You can try again",
                }));
                let why = format!("({})", self.why);
                ui.text(&why, Weight::Regular, 14.0, x, 176.0, Color::SOFT);
            }
        }
        let (go, back) = (Rect::new(right - 180.0, ui.h - 66.0, 180.0, 42.0), Rect::new(x, ui.h - 66.0, 120.0, 42.0));
        match self.step {
            Step::Working(_) => {}
            Step::Done => ui.button(l.t("Restart"), go, Act::Restart),
            Step::Failed => ui.button(l.t("Try again"), go, Act::Back),
            _ => {
                if self.step != Step::Place {
                    ui.button(l.t("Back"), back, Act::Back);
                }
                let t = l.t(if self.step == Step::Sure { "Erase and install" } else { "Next" });
                if self.ready() {
                    ui.hit(go, Act::Next);
                    ui.round(go, 21.0, Color::ACCENT);
                    ui.centre(t, Weight::Semi, 16.0, go, DARK);
                } else {
                    ui.round(go, 21.0, Color::TEXT.alpha(0.06));
                    ui.centre(t, Weight::Semi, 16.0, go, Color::SOFT.alpha(0.5));
                }
            }
        }
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Language(c) => {
                self.language = c.clone();
                if config::save("language", &c).is_ok() {
                    crate::window::reload();
                }
            }
            Act::Keyboard(k) => {
                let _ = config::set_keyboard(k);
                self.keyboard = config::keyboard();
            }
            Act::Zone(z) => {
                self.zone = z;
                self.texts[0].clear();
            }
            Act::Type(n) => self.at = n,
            Act::Show => self.show = !self.show,
            Act::Disk(i) => (self.disk, self.erase) = (Some(i), false),
            Act::Erase => self.erase = !self.erase,
            Act::Again => self.look(cx.wake),
            Act::Back => {
                self.step = match self.step {
                    Step::Person => Step::Place,
                    Step::Disk => Step::Person,
                    Step::Failed => {
                        self.look(cx.wake);
                        Step::Disk
                    }
                    _ => Step::Disk,
                };
                self.erase = false;
            }
            Act::Next if self.ready() => match self.step {
                Step::Place => (self.step, self.at) = (Step::Person, 1),
                Step::Person => self.step = Step::Disk,
                Step::Disk => (self.step, self.erase) = (Step::Sure, false),
                Step::Sure => self.start(cx),
                _ => {}
            },
            Act::Next => {}
            Act::Restart => crate::control::tell("power restart"),
        }
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        let n = match self.step {
            Step::Place => 0,
            Step::Person => self.at,
            _ => return, // the pages about the disk need a click
        };
        match k {
            _ if ctrl => {}
            Keysym::BackSpace => drop(self.texts[n].pop()),
            Keysym::Tab if n > 0 => self.at = n % 4 + 1,
            Keysym::Return if n == 0 && !self.texts[0].is_empty() => {
                if let Some(z) = self.found().first().map(|z| z.to_string()) {
                    self.act(Act::Zone(z), cx);
                }
            }
            Keysym::Return if self.ready() => self.act(Act::Next, cx),
            Keysym::Return if n > 0 => self.at = n % 4 + 1,
            _ => {
                let room = 60usize.saturating_sub(self.texts[n].chars().count());
                // `:` and `,` separate the fields of the user list
                self.texts[n].extend(text.chars().filter(|c| !c.is_control() && !(n == 1 && ":,".contains(*c))).take(room));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(login("Ayşe Gül Işık"), "ayse-gul-isik");
        assert_eq!((login("42"), login("李"), login(" İnci ")), ("user".into(), "user".into(), "inci".into()));
        assert_eq!(free_login("root"), "root1");
        assert!(host("old-pc") && !host("Old") && !host("-a") && !host(""));
    }
    #[test]
    fn disk_list() {
        let d = disks("/dev/sda\tid_1\t640135028736\tTOSHIBA MK\twindows\nbroken\n");
        assert_eq!((d.len(), d[0].holds.as_str(), size(d[0].bytes)), (1, "windows", "640 GB".into()));
    }
}
