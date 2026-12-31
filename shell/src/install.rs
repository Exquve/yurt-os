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
    /// The Windows partition that can give room, and at most how many GB
    beside: Option<(String, u32)>,
    /// Why Windows cannot stay
    no: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Language,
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
    Lock,
    Disk(usize),
    Erase,
    Keep(bool),
    Room(u32),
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
    /// GB for Yurt OS when Windows stays
    keep: Option<u32>,
    show: bool,
    /// The disk opens only with the password
    lock: bool,
    why: String,
    news: (Sender<News>, Receiver<News>),
}

fn disks(text: &str) -> Vec<Disk> {
    text.lines().filter_map(|l| {
        let mut p = l.split('\t').map(str::to_string);
        let (dev, identity, bytes, model, holds) = (p.next()?, p.next()?, p.next()?.parse().ok()?, p.next()?, p.next()?);
        let last = p.next().unwrap_or_default();
        let (part, rest) = last.split_once(' ').unwrap_or(("-", "none"));
        let beside = (part != "-").then(|| Some((part.to_string(), rest.parse().ok()?))).flatten();
        Some(Disk { dev, identity, bytes, model, holds, beside, no: rest.into() })
    }).collect()
}

/// How much room to offer beside Windows: a little, half, or all it can give.
fn rooms(most: u32) -> Vec<u32> {
    let mut all = vec![40.min(most), (most / 2).max(20), most];
    all.sort();
    all.dedup();
    all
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
            step: Step::Language, languages: crate::settings::languages(), language, keyboard: config::keyboard(), zones: crate::settings::zones(), zone: String::new(), texts: Default::default(), at: 0,
            disks: None, disk: None, erase: false, keep: None, show: false, lock: false, why: String::new(), news: channel(),
        };
        if let Some((_, zone)) = config::usual(&s.language) {
            s.zone = zone.into();
        }
        s.texts[4] = "yurt".into();
        s.look(wake);
        s
    }

    fn look(&mut self, wake: &Wake) {
        (self.disks, self.disk, self.erase, self.keep) = (None, None, false, None);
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
            Step::Language => true,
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
        let how = match (self.keep, &d.beside) {
            (Some(room), Some((part, _))) => format!("beside = {part}\nroom = {room}"),
            (Some(_), None) => return,
            _ => "erase = yes".into(),
        };
        let lock = if self.lock { format!("encrypt = yes\nask = {}\n", cx.lang.t("Password of this computer")) } else { String::new() };
        let answers = format!(
            "disk = {}\nidentity = {}\n{how}\nuser = {}\nname = {name}\npassword = {}\nhost = {}\nlanguage = {}\nzone = {}\nkeyboard = {keyboard}\n{lock}",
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

/// Our sign: a round tent, `size` wide. The two halves of its door go apart from closed (0) to open (1) and show the light inside.
fn tent(ui: &mut Ui<Act>, size: f32, x: f32, y: f32, open: f32) {
    let k = size / 24.0;
    // the outside stays where it is, the halves get narrower
    let door = 2.6 + 5.4 * open;
    ui.round(Rect::new(x + (12.0 - door / 2.0) * k, y + 0.8 * k, door * k, 19.0 * k), 1.6 * k, Color(255, 196, 140, 1.0));
    let side = 1.3 * (1.0 - open);
    for (path, at) in [(icons::TENT_LEFT, side), (icons::TENT_RIGHT, -side)] {
        ui.ink.solid(ui.cv, path, size * ui.s, (x + at * k) * ui.s, y * ui.s, Color(243, 240, 233, 1.0));
    }
}

impl App for Install {
    type Act = Act;
    const ID: &'static str = "yurt-install";
    const SIZE: (f32, f32) = (720.0, 640.0);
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
        let at = match self.step {
            Step::Language => 0,
            Step::Place => 1,
            Step::Person => 2,
            Step::Disk | Step::Failed => 3,
            Step::Sure => 4,
            Step::Working(_) => 5,
            Step::Done => 6,
        };
        // the door of the tent opens a little more on every page
        tent(ui, 34.0, x, 22.0, at as f32 / 6.0);
        ui.text("Yurt OS", Weight::Semi, 17.0, x + 46.0, 38.0, Color::TEXT);
        let mut end = if matches!(self.step, Step::Working(_)) { right } else { ui.window_buttons(38.0) - 12.0 };
        for i in (0..7).rev() {
            let w = if i == at { 24.0 } else { 7.0 };
            end -= w;
            ui.round(Rect::new(end, 34.5, w, 7.0), 3.5, if i <= at { Color::ACCENT } else { Color::PALE });
            end -= 7.0;
        }
        let head = |ui: &mut Ui<Act>, t: &str, what: &str| {
            ui.text(t, Weight::Semi, 28.0, x, 106.0, Color::TEXT);
            for (i, t) in ui.lines(what, 15.0, right - x).iter().take(2).enumerate() {
                ui.text(t, Weight::Regular, 15.0, x, 140.0 + i as f32 * 20.0, Color::SOFT);
            }
        };
        match self.step {
            Step::Language => {
                head(ui, l.t("Choose your language"), l.t("You can change it later in Settings"));
                // two columns, so that more languages find room
                let wide = (right - x - 12.0) / 2.0;
                for (i, (code, name)) in self.languages.iter().take(10).enumerate() {
                    let on = *code == self.language;
                    let r = Rect::new(x + (i % 2) as f32 * (wide + 12.0), 180.0 + (i / 2) as f32 * 78.0, wide, 66.0);
                    let over = ui.hit(r, Act::Language(code.clone()));
                    ui.round(r, 22.0, if on { Color::ACCENT } else if over { Color::TEXT.alpha(0.16) } else { CARD });
                    ui.text(name, Weight::Semi, 17.0, r.x + 22.0, r.y + 22.0, if on { DARK } else { Color::TEXT });
                    ui.text(l.t(if code == "en" { "Main language" } else { "Language pack" }), Weight::Regular, 14.0, r.x + 22.0, r.y + 46.0, if on { DARK } else { Color::SOFT });
                    if on {
                        ui.icon(icons::CHECK, 20.0, r.x + r.w - 44.0, r.y + 23.0, DARK);
                    }
                }
            }
            Step::Place => {
                head(ui, l.t("Keyboard and time zone"), l.t("You can change these later in Settings"));
                ui.text(l.t("Keyboard"), Weight::Semi, 18.0, x, 204.0, Color::TEXT);
                ui.keyboards(&self.keyboard, Act::Keyboard, right, 204.0);
                ui.text(l.t("Time zone"), Weight::Semi, 18.0, x, 308.0, Color::TEXT);
                ui.field(Rect::new(x, 334.0, right - x, 46.0), Some(icons::SEARCH), &self.texts[0], l.t("Search a city"));
                for (i, z) in self.found().into_iter().enumerate() {
                    let r = Rect::new(x, 392.0 + i as f32 * 48.0, right - x, 42.0);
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
                if wrong.is_empty() {
                    ui.text(l.t("Lock the disk too"), Weight::Semi, 18.0, x, 478.0, Color::TEXT);
                    let about = if self.lock { "If you forget the password, all your files are lost for good" } else { "Then nobody can read your files, even with the disk in another computer" };
                    ui.text(l.t(about), Weight::Regular, 14.0, x, 502.0, if self.lock { Color::ACCENT } else { Color::SOFT });
                    ui.switch(self.lock, right, 488.0, Act::Lock);
                }
                ui.text(wrong, Weight::Medium, 15.0, x, 478.0, Color::ACCENT);
            }
            Step::Disk => {
                head(ui, l.t("Where to install?"), l.t("Nothing is changed yet: the next page asks what to do with the disk"));
                match &self.disks {
                    None => drop(ui.text(l.t("Looking for disks…"), Weight::Medium, 17.0, x, 200.0, Color::SOFT)),
                    Some(d) if d.is_empty() => drop(ui.text(l.t("No disk with at least 16 GB was found"), Weight::Medium, 17.0, x, 200.0, Color::SOFT)),
                    Some(d) => {
                        for (i, d) in d.iter().take(4).enumerate() {
                            let r = Rect::new(x, 176.0 + i as f32 * 76.0, right - x, 66.0);
                            let over = ui.hit(r, Act::Disk(i));
                            if self.disk == Some(i) {
                                ui.round(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 24.0, Color::ACCENT);
                                ui.round(r, 22.0, Color(37, 50, 52, 1.0));
                            } else {
                                ui.round(r, 22.0, if over { Color::TEXT.alpha(0.16) } else { CARD });
                            }
                            ui.icon(icons::DISK, 24.0, r.x + 20.0, r.y + 21.0, Color::TEXT);
                            let name = ui.fit(if d.model.is_empty() { &d.dev } else { &d.model }, Weight::Semi, 17.0, r.w - 240.0);
                            ui.text(&name, Weight::Semi, 17.0, r.x + 62.0, r.y + 22.0, Color::TEXT);
                            let holds = Self::holds(l, d);
                            ui.text(&holds, Weight::Regular, 14.0, r.x + 62.0, r.y + 46.0, if d.holds == "empty" { Color::SOFT } else { Color::ACCENT });
                            ui.right(&size(d.bytes), Weight::Medium, 16.0, right - 60.0, r.y + 33.0, Color::SOFT);
                            if self.disk == Some(i) {
                                ui.icon(icons::CHECK, 20.0, right - 44.0, r.y + 23.0, Color::ACCENT);
                            }
                        }
                    }
                }
                if self.disks.is_some() {
                    ui.button(l.t("Look again"), Rect::new(x + 132.0, ui.h - 66.0, 160.0, 42.0), Act::Again);
                }
            }
            Step::Sure => {
                let Some(d) = self.chosen().cloned() else { return };
                if self.keep.is_some() {
                    head(ui, l.t("Yurt OS goes beside Windows"), l.t("Windows gets smaller. Copy important files to another disk first, in case the power goes out"));
                } else {
                    head(ui, l.t("Everything on this disk will be erased"), l.t("This cannot be undone. Copy what you want to keep to another disk first"));
                }
                let r = Rect::new(x, 180.0, right - x, 108.0);
                let erase = self.keep.is_none();
                ui.round(r, 22.0, if erase { Color(190, 70, 62, 0.42) } else { Color::ACCENT.alpha(0.16) });
                ui.icon(if erase { icons::WARNING } else { icons::DISK }, 26.0, r.x + 24.0, r.y + 41.0, if erase { Color(255, 190, 180, 1.0) } else { Color::ACCENT });
                let name = ui.fit(&format!("{}  {}", if d.model.is_empty() { &d.dev } else { &d.model }, size(d.bytes)), Weight::Semi, 21.0, r.w - 100.0);
                ui.text(&name, Weight::Semi, 21.0, r.x + 70.0, r.y + 38.0, Color::TEXT);
                let holds = Self::holds(l, &d);
                ui.text(&holds, Weight::Medium, 16.0, r.x + 70.0, r.y + 72.0, if erase { Color::TEXT } else { Color::ACCENT });
                let mut y = 338.0;
                if let Some((_, most)) = &d.beside {
                    ui.text(l.t("Windows"), Weight::Semi, 18.0, x, y, Color::TEXT);
                    ui.choice(&[(l.t("Keep"), Act::Keep(true)), (l.t("Erase"), Act::Keep(false))], self.keep.is_none() as usize, right, y);
                    y += 62.0;
                    if let Some(room) = self.keep {
                        ui.text(l.t("Room for Yurt OS"), Weight::Semi, 18.0, x, y, Color::TEXT);
                        let all = rooms(*most);
                        let names: Vec<String> = all.iter().map(|n| format!("{n} GB")).collect();
                        let show: Vec<(&str, Act)> = names.iter().zip(&all).map(|(t, n)| (t.as_str(), Act::Room(*n))).collect();
                        ui.choice(&show, all.iter().position(|n| *n == room).unwrap_or(0), right, y);
                        y += 62.0;
                    }
                } else if d.holds == "windows" {
                    let why = l.t(match d.no.as_str() {
                        "asleep" => "Windows cannot stay: it is not fully shut down. In Windows, hold Shift and click Shut down",
                        "bitlocker" => "Windows cannot stay: its disk is locked with BitLocker. Switch that off in Windows first",
                        "damaged" => "Windows cannot stay: its disk needs a check. Run chkdsk in Windows first",
                        "firmware" => "Windows cannot stay: start this USB drive in the same way, UEFI or BIOS, as Windows",
                        "slots" => "Windows cannot stay: this disk has no free place for another partition",
                        "space" => "Windows cannot stay: it does not have enough free space to give",
                        _ => "Windows cannot stay on this disk",
                    });
                    for (i, t) in ui.lines(why, 14.0, right - x).iter().take(2).enumerate() {
                        ui.text(t, Weight::Regular, 14.0, x, 312.0 + i as f32 * 19.0, Color::SOFT);
                    }
                    y += 36.0;
                }
                let (t, about) = if self.keep.is_some() { ("Make Windows smaller", "Its files stay. The start menu asks which system to open") } else { ("Erase this disk", "Programs, photos and documents on it are lost") };
                ui.text(l.t(t), Weight::Semi, 18.0, x, y, Color::TEXT);
                ui.text(l.t(about), Weight::Regular, 14.0, x, y + 24.0, Color::SOFT);
                ui.switch(self.erase, right, y + 10.0, Act::Erase);
            }
            Step::Working(n) => {
                head(ui, l.t("Installing"), l.t("Do not turn off the computer and leave the USB drive in"));
                tent(ui, 150.0, ui.w / 2.0 - 75.0, 214.0, n.min(100) as f32 / 100.0);
                let r = Rect::new(x, 470.0, right - x, 6.0);
                ui.round(r, 3.0, Color::PALE);
                ui.round(Rect { w: r.w * n.min(100) as f32 / 100.0, ..r }, 3.0, Color::TEXT);
                let t = l.percent(n);
                ui.centre(&t, Weight::Semi, 34.0, Rect::new(x, 400.0, right - x, 50.0), Color::TEXT);
            }
            Step::Done => {
                head(ui, l.t("Yurt OS is installed"), l.t("Restart, and take the USB drive out when the screen goes dark"));
                tent(ui, 190.0, ui.w / 2.0 - 95.0, 240.0, 1.0);
            }
            Step::Failed => {
                head(ui, l.t("Yurt OS could not be installed"), l.t(match self.why.as_str() {
                    "changed" | "disk" => "The disk is not the one that was chosen. Nothing was erased",
                    "small" => "The disk is too small. Nothing was erased",
                    "confirm" | "user" | "password" | "host" | "language" | "zone" | "name" | "program" => "The answers were not accepted. Nothing was erased",
                    "room" => "Windows cannot give that much room. Nothing was changed",
                    "resize" => "Windows could not be made smaller. Start Windows once and let it check its disk",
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
            Step::Done => {
                ui.hit(go, Act::Restart);
                ui.round(go, 21.0, Color::ACCENT);
                ui.centre(l.t("Restart"), Weight::Semi, 16.0, go, DARK);
            }
            Step::Failed => ui.button(l.t("Try again"), go, Act::Back),
            _ => {
                if self.step != Step::Language {
                    ui.button(l.t("Back"), back, Act::Back);
                }
                let t = l.t(if self.step == Step::Sure && self.keep.is_some() { "Install" } else if self.step == Step::Sure { "Erase and install" } else { "Next" });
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
                cx.speak = Some(c.clone());
                // both can still be changed on the next page
                if let Some((keyboard, zone)) = config::usual(&c) {
                    if !self.keyboard.starts_with(keyboard) {
                        self.act(Act::Keyboard(keyboard), cx);
                    }
                    self.zone = zone.into();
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
            Act::Lock => self.lock = !self.lock,
            Act::Show => self.show = !self.show,
            Act::Disk(i) => (self.disk, self.erase) = (Some(i), false),
            Act::Erase => self.erase = !self.erase,
            Act::Keep(k) => {
                self.erase = false;
                self.keep = self.chosen().and_then(|d| d.beside.as_ref()).filter(|_| k).map(|b| rooms(b.1)[rooms(b.1).len() / 2]);
            }
            Act::Room(n) => (self.keep, self.erase) = (Some(n), false),
            Act::Again => self.look(cx.wake),
            Act::Back => {
                self.step = match self.step {
                    Step::Place => Step::Language,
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
                Step::Language => self.step = Step::Place,
                Step::Place => (self.step, self.at) = (Step::Person, 1),
                Step::Person => self.step = Step::Disk,
                Step::Disk => {
                    self.step = Step::Sure;
                    self.act(Act::Keep(true), cx); // Windows stays unless the person says otherwise
                }
                Step::Sure => self.start(cx),
                _ => {}
            },
            Act::Next => {}
            Act::Restart => crate::control::tell("power restart"),
        }
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        let n = match self.step {
            Step::Language if k == Keysym::Return => return self.act(Act::Next, cx),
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
        let d = disks("/dev/sda\ta\t1\tX\twindows\t/dev/sda2 120\n/dev/sdb\tb\t1\tY\twindows\t- asleep\n");
        assert_eq!((d[0].beside.clone(), d[1].beside.clone(), d[1].no.as_str()), (Some(("/dev/sda2".into(), 120)), None, "asleep"));
        assert_eq!((rooms(120), rooms(20)), (vec![40, 60, 120], vec![20]));
    }
}
