//! Settings. Every change is saved at once and the desktop follows.
use crate::{
    bluetooth::{Bluetooth, Code, Do}, config::{self, Config, Style, WALLPAPER}, control, controllers::{self, Controller, Test}, draw::{Color, Photo, Rect, Weight}, icons, lang::{LANG_DIR, Lang}, modules::{self, Module, State}, printers::{self, Printer}, storage, storage_page::{self, Chosen, Storage},
    system, updates::{self, Updates}, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake, reload},
};
use std::{fs, path::PathBuf, process::{Command, Stdio}, sync::mpsc::{Receiver, channel}, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Look,
    Screen,
    Sound,
    Internet,
    Bluetooth,
    Controllers,
    Printers,
    Notes,
    Apps,
    Storage,
    Modules,
    Updates,
    Language,
    Time,
    About,
    /// Inside About: whose work is in here
    Thanks,
}

/// Every page: its name on the command line, its title, its icon.
pub const PAGES: [(&str, &str, &str, Page); 15] = [
    ("appearance", "Appearance", icons::PICTURE, Page::Look), ("screen", "Screen", icons::SCREEN, Page::Screen), ("sound", "Sound", icons::VOLUME, Page::Sound),
    ("internet", "Internet", icons::GLOBE, Page::Internet), ("bluetooth", "Bluetooth", icons::BLUETOOTH, Page::Bluetooth), ("controllers", "Controllers", icons::PAD, Page::Controllers),
    ("printers", "Printers", icons::PRINTER, Page::Printers), ("notifications", "Notifications", icons::BELL, Page::Notes), ("apps", "Apps", icons::GRID, Page::Apps),
    ("storage", "Storage", icons::DISK, Page::Storage), ("modules", "Modules", icons::MODULES, Page::Modules), ("language", "Language", icons::DOCUMENT, Page::Language),
    ("updates", "Updates", icons::RESTART, Page::Updates), ("time", "Time", icons::CLOCK, Page::Time), ("about", "About", icons::INFO, Page::About),
];

/// Pages of modules that are not here are not shown.
pub fn shown(page: &str) -> bool {
    match page {
        "updates" => updates::here(),
        "bluetooth" | "controllers" => modules::here(page),
        "printers" => modules::here("printer"),
        _ => true,
    }
}

/// The work of others in Yurt OS: its name, what it does here and its licence.
type Work = (&'static str, &'static str, &'static str);
const DESKTOP: [Work; 3] = [("Smooth", "Parts of motion, search and sums", "GPL-3.0"), ("Figtree", "Font", "OFL-1.1"), ("Rust, Smithay, tiny-skia, ab_glyph, zune, image-rs", "Building blocks", "MIT, Apache-2.0, BSD-3-Clause")];
const SYSTEM: [Work; 14] = [
    ("Debian", "Base of the system", "debian.org"), ("Linux", "Kernel", "GPL-2.0"), ("systemd", "Start and services", "LGPL-2.1"), ("GRUB", "Start menu", "GPL-3.0"),
    ("labwc", "Windows", "GPL-2.0"), ("swaybg", "Wallpaper", "MIT"), ("Mesa", "Graphics", "MIT"), ("PipeWire, WirePlumber", "Sound", "MIT"), ("iwd", "Wi-Fi", "LGPL-2.1"),
    ("foot", "Terminal", "MIT"), ("mpv", "Video and music", "GPL-2.0"), ("Poppler", "PDF pages", "GPL-2.0"), ("libarchive", "Archives", "BSD-2-Clause"), ("DejaVu, Noto Emoji", "Font", "Bitstream Vera, OFL-1.1"),
];

#[derive(Clone, PartialEq)]
pub enum Act {
    Go(Page),
    Set(&'static str, &'static str),
    Indicator(&'static str),
    Wallpaper(String),
    Light,
    Volume,
    Mute,
    Output(u32),
    Language(String),
    Zone(String),
    Networks,
    Sleeps(String),
    Module(String, bool),
    Keyboard(&'static str),
    Update(&'static str),
    Restart,
    Blue(Do),
    Pad(String),
    Printer(String),
    TestPage,
    StopPrinting,
    Storage(storage_page::Act),
}

struct Output {
    id: u32,
    name: String,
    on: bool,
}

enum News {
    Updates,
    Photo(String, Option<Photo>),
    Sound(Option<(u32, bool)>, Vec<Output>),
    Zone(bool),
    Module(String, State),
    Printers(Vec<Printer>),
    Disk(Box<storage::Disk>),
    Removed(State),
}

pub struct Settings {
    blue: Option<Bluetooth>,
    pads: Vec<Controller>,
    /// Nothing while they are looked for
    printers: Option<Vec<Printer>>,
    test: Option<Test>,
    ticks: u32,
    page: Page,
    config: Config,
    pictures: Vec<(String, Option<Photo>)>,
    asked: bool,
    volume: Option<(u32, bool)>,
    outputs: Vec<Output>,
    light: Option<u32>,
    languages: Vec<(String, String)>,
    keyboard: String,
    zones: Vec<String>,
    zone: String,
    input: String,
    failed: bool,
    next_set: Instant,
    pending: Option<(bool, u32)>,
    about: Vec<(&'static str, String)>,
    /// Apps that can sleep: id and name
    apps: Vec<(String, String)>,
    modules: Vec<Module>,
    /// The module that is being added or removed, or what came of it
    change: Option<(String, State)>,
    /// None on the USB drive
    updates: Option<Updates>,
    storage: Storage,
    /// What we wait for
    asked_update: Option<&'static str>,
    news: (std::sync::mpsc::Sender<News>, Receiver<News>),
}

const COLOURS: [&str; 4] = ["#0f1e22", "#1f3f4a", "#2b2440", "#26302b"];

fn read(p: &str) -> String {
    fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

fn output(c: &str, a: &[&str]) -> String {
    Command::new(c).args(a).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// The "Sinks:" part of `wpctl status`: number, name, and whether it is the one in use.
fn sinks(text: &str) -> Vec<Output> {
    let audio = text.split("\nVideo").next().unwrap_or_default();
    audio
        .lines()
        .skip_while(|l| !l.trim_end().ends_with("Sinks:"))
        .skip(1)
        .map_while(|l| {
            let l = l.trim_start_matches(['│', ' ', '├', '─', '└']);
            let (on, l) = l.strip_prefix('*').map_or((false, l), |r| (true, r.trim_start()));
            let (id, rest) = l.split_once(". ")?;
            Some(Output { id: id.parse().ok()?, name: rest.split(" [vol:").next()?.trim().into(), on })
        })
        .collect()
}

/// Time zones people use, as "Europe/Istanbul".
/// Code and name of every language that is here.
pub fn languages() -> Vec<(String, String)> {
    let mut languages = vec![("en".to_string(), "English".to_string())];
    for e in fs::read_dir(LANG_DIR).into_iter().flatten().flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        if let Some(code) = f.strip_suffix(".conf").filter(|c| !c.contains('-')) {
            let t = fs::read_to_string(e.path()).unwrap_or_default();
            let name = config::pairs(&t).find(|p| p.0 == "name").map_or(code, |p| p.1).to_string();
            languages.push((code.into(), name));
        }
    }
    languages[1..].sort_by(|a, b| a.1.cmp(&b.1));
    languages
}

pub fn zones() -> Vec<String> {
    let mut v: Vec<String> = ["zone1970.tab", "zone.tab"]
        .iter()
        .map(|f| read(&format!("/usr/share/zoneinfo/{f}")))
        .find(|t| !t.is_empty())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2).map(String::from))
        .collect();
    v.push("UTC".into());
    v.sort();
    v
}

fn about() -> Vec<(&'static str, String)> {
    let dmi = |f: &str| read(&format!("/sys/class/dmi/id/{f}"));
    let cpu = read("/proc/cpuinfo").lines().find_map(|l| l.strip_prefix("model name").map(|r| r.trim_start_matches([' ', '\t', ':']).to_string())).unwrap_or_default();
    let ram = read("/proc/meminfo").lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    let (free, all) = crate::files::space(std::path::Path::new("/")).unwrap_or((0, 0));
    let l = Lang::load_apps(&Config::load().language);
    vec![
        ("Version", format!("Yurt OS {}", env!("CARGO_PKG_VERSION"))),
        ("Computer", format!("{} {}", dmi("sys_vendor"), dmi("product_name")).trim().to_string()),
        ("Processor", cpu.replace("(R)", "").replace("(TM)", "")),
        ("RAM", l.size(ram)),
        ("Disk", l.tn("{n} free", l.size(free)) + " / " + &l.size(all)),
        ("Linux", read("/proc/sys/kernel/osrelease")),
        ("Licence", "GPL-3.0, github.com/Exquve/yurt-os".into()),
    ]
}

impl Settings {
    /// `page` is a name from `PAGES`, or empty; `app` is one to show on the storage page.
    pub fn new(_: &Wake, _: &Lang, page: &str, app: Option<String>) -> Self {
        let modules = page == "modules";
        Settings {
            storage: Storage { want: app, ..Default::default() },
            blue: None, pads: vec![], printers: None, test: None, ticks: 0,
            page: PAGES.iter().find(|p| p.0 == page && shown(page)).map_or(Page::Look, |p| p.3), config: Config::load(), pictures: vec![], asked: false, volume: None, outputs: vec![], light: None, languages: languages(), keyboard: config::keyboard(),
            zones: vec![], zone: String::new(), input: String::new(), failed: false, next_set: Instant::now(), pending: None, about: vec![], apps: vec![], modules: if modules { modules::all() } else { vec![] }, change: None, updates: updates::here().then(updates::read), asked_update: None, news: channel(),
        }
    }

    /// Work that may take a moment happens beside the window.
    fn beside(&self, cx: &Cx, f: impl FnOnce() -> News + Send + 'static) {
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        std::thread::spawn(move || {
            let _ = tx.send(f());
            wake.now();
        });
    }

    fn add_up(&mut self, cx: &Cx) {
        let l = self.config.language.clone();
        self.beside(cx, move || News::Disk(Box::new(storage::scan(&l))));
    }

    fn sound(&self, cx: &Cx) {
        self.beside(cx, || News::Sound(control::parse_volume(&output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])), sinks(&output("wpctl", &["status"]))));
    }

    fn open(&mut self, p: Page, cx: &mut Cx) {
        self.page = p;
        self.config = Config::load(); // the panels can change it too
        *cx.scroll = 0.0;
        self.failed = false;
        self.input.clear();
        (self.blue, self.test) = (None, None);
        match p {
            Page::Bluetooth => self.blue = Bluetooth::open(cx.wake),
            Page::Controllers => self.pads = controllers::all(),
            Page::Printers => {
                self.printers = None;
                self.beside(cx, || News::Printers(printers::all()));
            }
            Page::Look => {}
            Page::Screen => self.light = system::light("/sys").map(|l| (l.1 as f32 * 100.0 / l.2 as f32).round() as u32),
            Page::Sound => self.sound(cx),
            Page::Time => {
                if self.zones.is_empty() {
                    self.zones = zones();
                }
                self.zone = fs::read_link("/etc/localtime").ok().and_then(|p| Some(p.to_str()?.split("zoneinfo/").nth(1)?.trim_start_matches("Etc/").to_string())).unwrap_or("UTC".into());
            }
            Page::Apps => self.apps = crate::apps::all(&self.config.language).into_iter().filter(|a| !a.terminal && !a.id.starts_with("yurt-")).map(|a| (a.id, a.name)).collect(),
            Page::Modules => {
                self.modules = modules::all();
                // one that was started before this window was opened
                self.change = self.change.take().or(modules::state().filter(|s| matches!(s.1, State::Working(_))));
            }
            Page::About => self.about = about(),
            Page::Thanks => self.modules = modules::all(),
            Page::Storage => {
                if !self.storage.working() {
                    self.storage.chosen = None;
                    self.storage.change = None;
                }
                self.add_up(cx);
            }
            _ => {}
        }
    }

    /// Pictures that can become the wallpaper: ours and the user's own.
    fn pictures(&mut self, cx: &Cx, w: i32, h: i32) {
        self.asked = true;
        let home = std::env::var("HOME").unwrap_or_default();
        let mut own: Vec<PathBuf> = ["Pictures", "Resimler"]
            .iter()
            .flat_map(|d| fs::read_dir(format!("{home}/{d}")).into_iter().flatten().flatten())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")))
            .collect();
        own.sort();
        self.pictures = std::iter::once(PathBuf::from(WALLPAPER)).chain(own.into_iter().take(11)).map(|p| (p.to_string_lossy().into_owned(), None)).collect();
        let (tx, Some(wake), all) = (self.news.0.clone(), cx.wake.copy(), self.pictures.iter().map(|p| p.0.clone()).collect::<Vec<_>>()) else { return };
        std::thread::spawn(move || {
            for p in all {
                let photo = Photo::load(p.as_ref(), w, h);
                let _ = tx.send(News::Photo(p, photo));
                wake.now();
            }
        });
    }

    fn set(&mut self, k: &str, v: &str) {
        self.failed = config::save(k, v).map_err(|e| eprintln!("yurt-shell: {e}")).is_err();
        self.config = Config::load();
        reload();
    }

    fn working(&self) -> bool {
        matches!(self.change, Some((_, State::Working(_))))
    }

    fn found(&self) -> Vec<&String> {
        let t = crate::apps::fold(&self.input).replace(' ', "_");
        let mut v: Vec<&String> = self.zones.iter().filter(|z| crate::apps::fold(z).contains(&t)).collect();
        v.sort_by_key(|z| **z != self.zone); // the chosen one first
        v
    }

    fn storage_act(&mut self, a: storage_page::Act, cx: &mut Cx) {
        use storage_page::Act as A;
        let s = &mut self.storage;
        let files = |p: PathBuf| {
            if let Ok(me) = std::env::current_exe() {
                crate::apps::start(&[me.to_string_lossy().into_owned(), "files".into(), p.to_string_lossy().into_owned()]);
            }
        };
        match a {
            A::Files(p) => return files(storage::home().join(p)),
            A::Trash => return files("trash".into()),
            _ if s.working() => return,
            A::Open(left, i) => {
                if let Some(e) = s.disk.as_ref().and_then(|d| if left { d.left.get(i) } else { d.apps.get(i) }) {
                    s.chosen = Some(Chosen::new(e.clone(), std::mem::take(cx.scroll)));
                }
            }
            A::Back => {
                *cx.scroll = s.chosen.take().map_or(0.0, |c| c.from);
            }
            A::Remove => {
                let Some(c) = &mut s.chosen else { return };
                c.sure = false;
                let (e, program, places) = (c.entry.clone(), c.program, c.places.iter().cloned().collect::<Vec<_>>());
                // a window nobody knows could be one of its own
                let shut = !cx.windows.iter().any(|w| crate::apps::find(&crate::apps::of_window(&w.app), "en").is_none_or(|a| a.id == e.id) || e.places.iter().any(|p| p.path.file_stem().is_some_and(|n| n == w.app.as_str())));
                s.change = Some(State::Working(1));
                return self.beside(cx, move || News::Removed(storage::remove(&e, program, &places, shut, |_| {})));
            }
            A::Program | A::Place(_) | A::Sure => {
                let Some(c) = &mut s.chosen else { return };
                c.sure = a == A::Sure;
                match a {
                    A::Program => c.program = !c.program,
                    A::Place(p) => {
                        if !c.places.remove(&p) {
                            c.places.insert(p);
                        }
                    }
                    _ => {}
                }
            }
        }
        s.change = None;
    }

    /// The slider moves faster than the hardware is asked.
    fn slow_set(&mut self) {
        if let Some((light, v)) = self.pending
            && Instant::now() >= self.next_set
        {
            self.pending = None;
            self.next_set = Instant::now() + Duration::from_millis(100);
            if let Ok(me) = std::env::current_exe() {
                crate::apps::start(&[me.to_string_lossy().into_owned(), if light { "light" } else { "volume" }.into(), "set".into(), v.to_string()]);
            }
        }
    }
}

/// Name and explanation at the left; returns the middle of the line and the place below it.
fn line(ui: &mut Ui<Act>, y: f32, name: &str, what: &str, room: f32) -> (f32, f32) {
    let x = 304.0;
    if what.is_empty() {
        ui.text(name, Weight::Semi, 18.0, x, y + 24.0, Color::TEXT);
    } else {
        ui.text(name, Weight::Semi, 18.0, x, y + 13.0, Color::TEXT);
        let what = ui.fit(what, Weight::Regular, 14.0, ui.w - x - 40.0 - room);
        ui.text(&what, Weight::Regular, 14.0, x, y + 36.0, Color::SOFT);
    }
    (y + 24.0, y + 74.0)
}

impl App for Settings {
    type Act = Act;
    const ID: &'static str = "yurt-settings";
    const SIZE: (f32, f32) = (1060.0, 700.0);
    fn title(&self) -> &'static str {
        "Settings"
    }
    fn every(&self) -> Option<Duration> {
        self.pending.map(|_| Duration::from_millis(100)).or((self.page == Page::Controllers).then_some(Duration::from_millis(50))).or((self.working() || self.storage.working() || self.asked_update.is_some()).then_some(Duration::from_millis(400))).or((!self.asked).then_some(Duration::from_millis(1)))
    }
    fn tick(&mut self, cx: &mut Cx) -> bool {
        if !self.asked {
            self.pictures(cx, 158, 100);
            match self.page {
                Page::Storage => self.add_up(cx),
                Page::Look => {}
                p => self.open(p, cx),
            }
            return true;
        }
        if self.storage.working()
            && let (Some(old), Some((_, new @ State::Working(_)))) = (&mut self.storage.change, modules::state())
            && *old != new
        {
            *old = new;
            return true;
        }
        self.slow_set();
        if self.page == Page::Controllers {
            let mut new = self.test.as_mut().is_some_and(Test::read);
            self.ticks = self.ticks.wrapping_add(1);
            if self.ticks % 20 == 0 {
                let pads = controllers::all();
                new |= pads != self.pads;
                self.pads = pads;
                if self.test.as_ref().is_some_and(|t| !self.pads.iter().any(|p| p.js == t.js)) {
                    self.test = None;
                }
            }
            return new;
        }
        if self.asked_update.is_some() {
            let new = Some(updates::read());
            return std::mem::replace(&mut self.updates, new.clone()) != new;
        }
        if self.working() {
            let s = modules::state();
            if let (Some((id, old)), Some((i, new))) = (&mut self.change, s)
                && *id == i
                && *old != new
                // before the helper starts, the file still tells of the last change
                && (matches!(new, State::Working(_)) || *old != State::Working(1))
            {
                *old = new;
                self.modules = modules::all();
                return true;
            }
        }
        false
    }
    fn woke(&mut self, cx: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Disk(d) => {
                    if let Some(e) = self.storage.want.take().and_then(|w| d.apps.iter().chain(&d.left).find(|e| e.is(&w))) {
                        self.storage.chosen = Some(Chosen::new(e.clone(), 0.0));
                    }
                    self.storage.disk = Some(*d);
                }
                News::Removed(s) => {
                    if s == State::Done {
                        *cx.scroll = self.storage.chosen.take().map_or(0.0, |c| c.from);
                        self.storage.disk = None;
                        reload();
                    }
                    self.storage.change = (s != State::Done).then_some(s);
                    self.add_up(cx);
                }
                News::Photo(p, photo) => {
                    if let Some(x) = self.pictures.iter_mut().find(|x| x.0 == p) {
                        x.1 = photo;
                    }
                }
                News::Sound(v, o) => (self.volume, self.outputs) = (v, o),
                News::Module(id, s) => {
                    if id == "bluetooth" && s == State::Done {
                        // the sound service looks for its Bluetooth part only when it starts
                        crate::apps::start(&["systemctl", "--user", "try-restart", "wireplumber"].map(String::from));
                    }
                    self.change = Some((id, s));
                    self.modules = modules::all();
                }
                News::Printers(p) => self.printers = Some(p),
                News::Updates => (self.asked_update, self.updates) = (None, Some(updates::read())),
                News::Zone(ok) => {
                    self.failed = !ok;
                    reload();
                }
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        ui.icon(icons::SLIDERS, 22.0, 28.0, 25.0, Color::ACCENT);
        ui.text(l.t("Settings"), Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
        ui.window_buttons(36.0);
        let mut y = 80.0;
        let all: Vec<_> = PAGES.iter().filter(|p| shown(p.0)).map(|p| (p.2, l.t(p.1), p.3)).collect();
        let step = ((ui.h - 96.0) / all.len() as f32).min(50.0);
        for (icon, name, p) in all {
            let (r, on) = (Rect::new(20.0, y, 236.0, step - 4.0), p == self.page || p == Page::About && self.page == Page::Thanks);
            let over = ui.hit(r, Act::Go(p));
            if on || over {
                ui.round(r, 23.0, Color::TEXT.alpha(if on { 0.13 } else { 0.06 }));
            }
            ui.icon(icon, 20.0, 38.0, r.y + r.h / 2.0 - 10.0, if on { Color::ACCENT } else { Color::SOFT });
            ui.text(name, if on { Weight::Semi } else { Weight::Medium }, 17.0, 72.0, r.y + r.h / 2.0, if on { Color::TEXT } else { Color::SOFT });
            y += step;
        }

        let (x, right, top) = (304.0, ui.w - 32.0, 84.0);
        ui.clip(Some(Rect::new(280.0, 72.0, ui.w - 288.0, ui.h - 84.0)));
        let mut y = top - ui.scroll / ui.s;
        if self.page == Page::Storage {
            y = self.storage.draw(ui, y);
        }
        let c = &self.config;
        match self.page {
            Page::Storage => {}
            Page::Look => {
                line(ui, y, l.t("Wallpaper"), l.t("Your own pictures appear here from the Pictures folder"), 0.0);
                y += 62.0;
                let (gap, cols) = (14.0, ((right - x + 14.0) / 172.0).floor().max(1.0));
                let all = COLOURS.iter().map(|c| (c.to_string(), None)).collect::<Vec<_>>();
                for (i, (p, photo)) in self.pictures.iter().map(|p| (p.0.clone(), Some(&p.1))).chain(all).enumerate() {
                    let r = Rect::new(x + (i as f32 % cols) * (158.0 + gap), y + (i as f32 / cols).floor() * (100.0 + gap), 158.0, 100.0);
                    ui.hit(r, Act::Wallpaper(p.clone()));
                    if p == c.wallpaper {
                        ui.round(Rect::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0), 20.0, Color::ACCENT);
                        ui.round(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 17.0, Color(15, 30, 34, 1.0));
                    }
                    match photo {
                        Some(Some(photo)) => ui.photo(photo, r, 16.0),
                        Some(None) => ui.round(r, 16.0, CARD),
                        None => {
                            let n = |a: usize| u8::from_str_radix(&p[a..a + 2], 16).unwrap_or(0);
                            ui.round(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 17.0, Color::EDGE);
                            ui.round(r, 16.0, Color(n(1), n(3), n(5), 1.0));
                            ui.round(Rect::new(r.x + r.w - 26.0, r.y + r.h - 26.0, 14.0, 14.0), 7.0, Color::PALE);
                        }
                    }
                }
                let rows = ((self.pictures.len() + COLOURS.len()) as f32 / cols).ceil();
                y += rows * (100.0 + gap) + 20.0;
                let style = match c.style { Style::Separate => 0, Style::Joined => 1, Style::Single => 2 };
                let (mid, next) = line(ui, y, l.t("Bar"), l.t("How the three parts at the bottom stand"), 340.0);
                ui.choice(&[(l.t("Separate"), Act::Set("style", "separate")), (l.t("Joined"), Act::Set("style", "joined")), (l.t("Single"), Act::Set("style", "single"))], style, right, mid);
                y = next;
                let (mid, next) = line(ui, y, l.t("Motion"), l.t("Choose Reduced if the desktop stutters"), 340.0);
                ui.choice(&[(l.t("Full"), Act::Set("motion", "full")), (l.t("Calm"), Act::Set("motion", "calm")), (l.t("Reduced"), Act::Set("motion", "reduced"))], if c.reduced_motion { 2 } else { c.calm as usize }, right, mid);
                y = next;
                if !c.reduced_motion {
                    let (mid, next) = line(ui, y, l.t("Speed of motion"), "", 300.0);
                    ui.choice(&[(l.t("Slow"), Act::Set("speed", "slow")), (l.t("Normal"), Act::Set("speed", "normal")), (l.t("Fast"), Act::Set("speed", "fast"))], c.speed as usize, right, mid);
                    y = next;
                }
                let (mid, next) = line(ui, y, l.t("Text size"), l.t("Texts and buttons of the desktop"), 300.0);
                let n = if c.size < 1.0 { 0 } else if c.size > 1.0 { 2 } else { 1 };
                ui.choice(&[(l.t("Small"), Act::Set("size", "small")), (l.t("Normal"), Act::Set("size", "normal")), (l.t("Large"), Act::Set("size", "large"))], n, right, mid);
                y = next;
                for (name, key, on) in [(l.t("Sound in the bar"), "volume", c.volume), (l.t("Wi-Fi in the bar"), "wifi", c.wifi), (l.t("Battery in the bar"), "battery", c.battery)] {
                    let (mid, _) = line(ui, y, name, "", 0.0);
                    ui.switch(on, right, mid, Act::Indicator(key));
                    y += 52.0;
                }
            }
            Page::Screen => {
                if let Some(v) = self.light {
                    let (mid, next) = line(ui, y, l.t("Brightness"), "", 0.0);
                    ui.slider(v as f32 / 100.0, Rect::new(right - 360.0, mid - 18.0, 290.0, 36.0), Act::Light);
                    ui.right(&l.percent(v), Weight::Medium, 16.0, right, mid, Color::SOFT);
                    y = next;
                }
                let (mid, next) = line(ui, y, l.t("Night light"), l.t("Warmer colours for the evening"), 100.0);
                ui.switch(c.night, right, mid, Act::Set("night", if c.night { "off" } else { "on" }));
                y = next;
            }
            Page::Sound => {
                if let Some((v, muted)) = self.volume {
                    let (mid, next) = line(ui, y, l.t("Volume"), "", 0.0);
                    ui.slider(if muted { 0.0 } else { v as f32 / 100.0 }, Rect::new(right - 360.0, mid - 18.0, 290.0, 36.0), Act::Volume);
                    ui.right(&if muted { l.t("Muted").to_string() } else { l.percent(v) }, Weight::Medium, 16.0, right, mid, Color::SOFT);
                    y = next - 10.0;
                    let (mid, next) = line(ui, y, l.t("Mute"), "", 0.0);
                    ui.switch(muted, right, mid, Act::Mute);
                    y = next;
                    ui.text(l.t("Where it plays"), Weight::Medium, 15.0, x, y + 8.0, Color::SOFT);
                    y += 28.0;
                    for o in &self.outputs {
                        y = pick(ui, y, right, &o.name, "", o.on, Act::Output(o.id));
                    }
                } else {
                    ui.text(l.t("No sound output found"), Weight::Medium, 17.0, x, y + 24.0, Color::SOFT);
                }
            }
            Page::Internet => {
                let state = match system::net("/sys", "/proc") {
                    system::Net::Wifi(_) => l.t("Connected with Wi-Fi"),
                    system::Net::Cable => l.t("Connected with a cable"),
                    _ => l.t("Not connected"),
                };
                let (mid, next) = line(ui, y, l.t("Internet"), state, 220.0);
                ui.button(l.t("Choose a network"), Rect::new(right - 200.0, mid - 19.0, 200.0, 38.0), Act::Networks);
                y = next;
            }
            Page::Bluetooth => {
                let b = self.blue.as_ref().map(Bluetooth::read).unwrap_or_default();
                let Some(on) = b.on else {
                    ui.text(l.t("No Bluetooth found in this computer"), Weight::Medium, 17.0, x, y + 24.0, Color::SOFT);
                    return ui.clip(None);
                };
                let (mid, next) = line(ui, y, l.t("Bluetooth"), l.t(if on { "Devices nearby are shown while this page is open" } else { "Off" }), 100.0);
                ui.switch(on, right, mid, Act::Blue(Do::Power(!on)));
                y = next;
                if let Some(code) = &b.code {
                    let r = Rect::new(x, y, right - x, 96.0);
                    ui.round(r, 24.0, Color::ACCENT.alpha(0.16));
                    let (what, n) = match code {
                        Code::Same(n) => (l.t("Does the device show the same number?"), n),
                        Code::Type(n) => (l.t("Type this on the device, then press Enter"), n),
                    };
                    ui.text(what, Weight::Medium, 15.0, x + 24.0, y + 28.0, Color::SOFT);
                    ui.text(n, Weight::Semi, 28.0, x + 24.0, y + 64.0, Color::TEXT);
                    if matches!(code, Code::Same(_)) {
                        ui.button(l.t("No"), Rect::new(right - 228.0, y + 29.0, 96.0, 38.0), Act::Blue(Do::Answer(false)));
                        ui.button(l.t("Yes"), Rect::new(right - 120.0, y + 29.0, 96.0, 38.0), Act::Blue(Do::Answer(true)));
                    }
                    y += 112.0;
                }
                for d in b.list.iter().filter(|_| on).take(30) {
                    let busy = b.busy.as_ref() == Some(&d.path);
                    let what = if busy {
                        l.t("Connecting…").to_string()
                    } else if b.failed.as_ref() == Some(&d.path) {
                        l.t("Could not connect. Is the device on, near and waiting for a new connection?").into()
                    } else if let (true, Some(n)) = (d.connected, d.battery) {
                        format!("{}, {}", l.t("Connected"), l.percent(n as u32))
                    } else {
                        l.t(if d.connected { "Connected" } else if d.paired { "Known" } else { "New" }).into()
                    };
                    let (mid, next) = line(ui, y, &d.name, &what, 260.0);
                    if !busy && b.busy.is_none() {
                        let (t, a) = if d.connected { (l.t("Disconnect"), Do::Disconnect(d.path.clone())) } else { (l.t("Connect"), Do::Connect(d.path.clone())) };
                        ui.button(t, Rect::new(right - 130.0, mid - 19.0, 130.0, 38.0), Act::Blue(a));
                        if d.paired {
                            ui.button(l.t("Forget"), Rect::new(right - 246.0, mid - 19.0, 104.0, 38.0), Act::Blue(Do::Forget(d.path.clone())));
                        }
                    }
                    y = next;
                }
                if on && b.list.is_empty() {
                    ui.text(l.t("Looking for devices…"), Weight::Medium, 17.0, x, y + 24.0, Color::SOFT);
                    y += 48.0;
                }
                if on {
                    ui.text(l.t("PlayStation: hold Create (Share) and PS until the light blinks. Xbox: hold the pair button"), Weight::Regular, 14.0, x, y + 14.0, Color::SOFT);
                    y += 40.0;
                }
            }
            Page::Controllers => {
                if self.pads.is_empty() {
                    ui.text(l.t("No controller is connected"), Weight::Semi, 18.0, x, y + 13.0, Color::TEXT);
                    ui.text(l.t(if modules::here("bluetooth") { "Plug it in with a cable, or connect it on the Bluetooth page" } else { "Plug it in with a cable. For no cable, add the Bluetooth module" }), Weight::Regular, 14.0, x, y + 36.0, Color::SOFT);
                    y += 74.0;
                }
                for p in &self.pads {
                    let mut what = l.t(if p.wireless { "Bluetooth" } else { "Cable" }).to_string();
                    if let Some(n) = p.battery {
                        what += &format!(", {} {}", l.t("battery"), l.percent(n as u32));
                    }
                    let (mid, next) = line(ui, y, &p.name, &what, 200.0);
                    let test = self.test.as_ref().filter(|t| t.js == p.js);
                    if test.is_none() {
                        ui.button(l.t("Try the buttons"), Rect::new(right - 170.0, mid - 19.0, 170.0, 38.0), Act::Pad(p.js.clone()));
                    }
                    y = next;
                    if let Some(t) = test {
                        let r = Rect::new(x, y - 8.0, right - x, 150.0);
                        ui.round(r, 24.0, Color::TEXT.alpha(0.06));
                        for i in 0..t.buttons.min(20) {
                            let r = Rect::new(x + 22.0 + (i % 10) as f32 * 42.0, y + 12.0 + (i / 10) as f32 * 44.0, 34.0, 34.0);
                            let on = t.down.contains(&i);
                            ui.round(r, 17.0, if on { Color::ACCENT } else { Color::TEXT.alpha(0.1) });
                            ui.centre(&(i + 1).to_string(), Weight::Semi, 14.0, r, if on { DARK } else { Color::SOFT });
                        }
                        for (i, a) in [(0, 1), (3, 4)].iter().enumerate() {
                            let (cx, cy) = (right - 180.0 + i as f32 * 100.0, y + 56.0);
                            ui.round(Rect::new(cx - 40.0, cy - 40.0, 80.0, 80.0), 40.0, Color::TEXT.alpha(0.1));
                            let at = |n: usize| t.axes.get(n).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 28.0;
                            ui.round(Rect::new(cx - 9.0 + at(a.0), cy - 9.0 + at(a.1), 18.0, 18.0), 9.0, Color::ACCENT);
                        }
                        ui.text(l.t(if t.buttons == 0 { "This controller cannot be read" } else { "Press the buttons and move the sticks" }), Weight::Regular, 14.0, x + 24.0, y + 118.0, Color::SOFT);
                        y += 158.0;
                    }
                }
            }
            Page::Printers => match self.printers.as_deref() {
                None => {
                    ui.text(l.t("Looking for printers…"), Weight::Semi, 18.0, x, y + 13.0, Color::TEXT);
                }
                Some([]) => {
                    ui.text(l.t("No printer was found"), Weight::Semi, 18.0, x, y + 13.0, Color::TEXT);
                    ui.text(l.t("Turn it on and plug it in, or bring it into the same network. It appears by itself"), Weight::Regular, 14.0, x, y + 36.0, Color::SOFT);
                    ui.button(l.t("Look again"), Rect::new(x, y + 62.0, 170.0, 38.0), Act::Go(Page::Printers));
                    y += 110.0;
                }
                Some(all) => {
                    for p in all {
                        let (mid, next) = line(ui, y, &p.name.replace('_', " "), l.t(if p.first { "Used for printing" } else { "Ready" }), 200.0);
                        if !p.first {
                            ui.button(l.t("Use this one"), Rect::new(right - 170.0, mid - 19.0, 170.0, 38.0), Act::Printer(p.name.clone()));
                        }
                        y = next;
                    }
                    ui.button(l.t("Print a test page"), Rect::new(x, y, 190.0, 38.0), Act::TestPage);
                    ui.button(l.t("Stop all printing"), Rect::new(x + 202.0, y, 190.0, 38.0), Act::StopPrinting);
                    y += 60.0;
                }
            },
            Page::Notes => {
                let (mid, next) = line(ui, y, l.t("Notifications"), l.t("Silent ones wait in the day panel"), 260.0);
                ui.choice(&[(l.t("On"), Act::Set("notifications", "on")), (l.t("Silent"), Act::Set("notifications", "silent"))], c.quiet as usize, right, mid);
                y = next;
            }
            Page::Apps => {
                let (mid, next) = line(ui, y, l.t("Minimised apps sleep"), l.t("They use no processor and less RAM, and wake at once"), 100.0);
                ui.switch(c.sleep, right, mid, Act::Set("sleep", if c.sleep { "off" } else { "on" }));
                y = next;
                if c.sleep {
                    ui.text(l.t("Never while playing sound, downloading or working"), Weight::Regular, 14.0, x, y - 8.0, Color::SOFT);
                    y += 22.0;
                    ui.text(l.t("May sleep; a sleeping app shows no notifications"), Weight::Medium, 15.0, x, y + 8.0, Color::SOFT);
                    y += 26.0;
                    for (id, name) in &self.apps {
                        let (mid, _) = line(ui, y, name, "", 0.0);
                        ui.switch(!c.awake.contains(id), right, mid, Act::Sleeps(id.clone()));
                        y += 48.0;
                    }
                }
            }
            Page::Modules => {
                ui.text(l.t("A module you do not add takes no disk space and no memory"), Weight::Regular, 14.0, x, y + 6.0, Color::SOFT);
                y += 30.0;
                let busy = self.working();
                for m in &self.modules {
                    if m.inside.as_ref().is_some_and(|i| self.modules.iter().any(|o| o.id == *i && !o.here)) {
                        continue;
                    }
                    let now = self.change.as_ref().filter(|c| c.0 == m.id).map(|c| &c.1);
                    let about = match now {
                        Some(State::Working(n)) => format!("{} {n}%", l.t(if m.here { "Removing…" } else { "Adding…" })),
                        Some(State::Failed(why)) if why == "internet" => l.t("No internet connection").into(),
                        Some(State::Failed(why)) if why == "secureboot" => l.t("Turn off Secure Boot in the BIOS first").into(),
                        Some(State::Failed(_)) => l.t("This could not be changed").into(),
                        _ => l.t(&m.about).to_string(),
                    };
                    let (mid, next) = line(ui, y, l.t(&m.name), &about, 160.0);
                    if !busy {
                        ui.right(&format!("{} MB", m.disk.max(1)), Weight::Regular, 14.0, right - 72.0, mid, Color::SOFT);
                        ui.switch(m.here, right, mid, Act::Module(m.id.clone(), !m.here));
                    } else if let Some(State::Working(n)) = now {
                        let r = Rect::new(right - 120.0, mid - 2.0, 120.0, 4.0);
                        ui.round(r, 2.0, Color::PALE);
                        ui.round(Rect { w: 1.2 * *n as f32, ..r }, 2.0, Color::TEXT);
                    }
                    y = next;
                }
            }
            Page::Updates => {
                let u = self.updates.clone().unwrap_or_default();
                let (title, what) = if let Some(n) = u.busy.or(self.asked_update.map(|_| 1)) {
                    (if self.asked_update == Some("run") || n > 1 { format!("{} {}", l.t("Updating…"), l.percent(n)) } else { l.t("Looking for updates…").into() }, l.t("You can go on working"))
                } else if u.restart {
                    (l.t("Restart to finish the update").to_string(), l.t("If it does not start well, the system goes back by itself"))
                } else if let Some(why) = &u.failed {
                    (l.t("The last update did not work").to_string(), l.t(match why.as_str() { "internet" => "No internet connection", "space" => "At least 3 GB must be free on the disk", _ => "It is tried again tomorrow" }))
                } else if u.back {
                    (l.t("The last update was taken back").to_string(), l.t("The system did not start well with it. Your files were not touched"))
                } else if u.waiting > 0 {
                    (format!("{} {}", u.waiting, l.t("updates are ready")), l.t("You can go on working while they are installed"))
                } else {
                    (l.t(if u.checked { "Everything is up to date" } else { "Not looked for updates yet" }).to_string(), "")
                };
                let (mid, next) = line(ui, y, &title, what, 200.0);
                if u.busy.is_none() && self.asked_update.is_none() {
                    let (t, a) = if u.restart { ("Restart", Act::Restart) } else if u.waiting > 0 && !u.back { ("Update now", Act::Update("run")) } else { ("Look now", Act::Update("check")) };
                    ui.button(l.t(t), Rect::new(right - 170.0, mid - 19.0, 170.0, 38.0), a);
                }
                y = next;
                let (mid, next) = line(ui, y, l.t("Update by itself"), l.t("Once a day, not on battery and not during games"), 100.0);
                ui.switch(u.automatic, right, mid, Act::Update(if u.automatic { "auto-off" } else { "auto-on" }));
                y = next;
            }
            Page::Language => {
                for (code, name) in &self.languages {
                    y = pick(ui, y, right, name, "", *code == c.language, Act::Language(code.clone()));
                }
                ui.text(l.t("Apps that are already open change when you open them again"), Weight::Regular, 14.0, x, y + 16.0, Color::SOFT);
                y += 52.0;
                let (mid, next) = line(ui, y, l.t("Keyboard"), l.t("Alt+Shift changes to the other one"), 340.0);
                ui.keyboards(&self.keyboard, Act::Keyboard, right, mid);
                y = next + 48.0;
            }
            Page::Time => {
                let n = system::now();
                ui.text(&format!("{:02}:{:02}", n.hour, n.minute), Weight::Semi, 34.0, x, y + 20.0, Color::TEXT);
                ui.right(&l.long_date(n.day, n.month, n.year), Weight::Medium, 16.0, right, y + 20.0, Color::SOFT);
                y += 58.0;
                ui.field(Rect::new(x, y, right - x, 46.0), Some(icons::SEARCH), &self.input, l.t("Search a city"));
                y += 60.0;
                let found = self.found();
                let (seen, tall) = ((ui.h - 84.0, 60.0), 56.0);
                for z in &found {
                    if y > -tall && y < seen.0 + seen.1 {
                        let (area, city) = z.rsplit_once('/').unwrap_or(("", z));
                        pick(ui, y, right, &city.replace('_', " "), l.t(area), **z == self.zone, Act::Zone(z.to_string()));
                    }
                    y += tall;
                }
            }
            Page::About => {
                for (name, value) in &self.about {
                    if value.is_empty() {
                        continue;
                    }
                    ui.text(l.t(name), Weight::Medium, 16.0, x, y + 20.0, Color::SOFT);
                    let v = ui.fit(value, Weight::Semi, 16.0, right - x - 160.0);
                    ui.text(&v, Weight::Semi, 16.0, x + 160.0, y + 20.0, Color::TEXT);
                    y += 44.0;
                }
                y += 10.0;
                let r = Rect::new(x, y, right - x, 50.0);
                let over = ui.hit(r, Act::Go(Page::Thanks));
                ui.round(r, 18.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
                ui.text(l.t("Open source"), Weight::Semi, 16.0, x + 20.0, y + 25.0, Color::TEXT);
                ui.icon(icons::FORWARD, 16.0, right - 32.0, y + 17.0, Color::SOFT);
                y += 60.0;
            }
            Page::Thanks => {
                let r = Rect::new(x, y - 6.0, 36.0, 36.0);
                let over = ui.hit(r, Act::Go(Page::About));
                ui.round(r, 18.0, Color::TEXT.alpha(if over { 0.2 } else { 0.09 }));
                ui.icon(icons::BACK, 18.0, r.x + 8.0, r.y + 9.0, Color::TEXT);
                ui.text(l.t("Open source"), Weight::Semi, 18.0, x + 48.0, y + 12.0, Color::TEXT);
                y += 52.0;
                ui.text(l.t("Yurt OS stands on the work of many people. Thank you!"), Weight::Regular, 14.0, x, y, Color::SOFT);
                y += 32.0;
                let mut group = |ui: &mut Ui<Act>, name: &str, all: Vec<(&str, &str, &str)>| {
                    ui.text(l.t(name), Weight::Semi, 13.5, x, y, Color::SOFT);
                    for (who, what, licence) in all {
                        y += 22.0;
                        let who = ui.fit(who, Weight::Medium, 13.0, 300.0);
                        ui.text(&who, Weight::Medium, 13.0, x, y, Color::TEXT.alpha(0.85));
                        let what = ui.fit(l.t(what), Weight::Regular, 13.0, 215.0);
                        ui.text(&what, Weight::Regular, 13.0, x + 312.0, y, Color::SOFT);
                        let licence = ui.fit(licence, Weight::Regular, 12.5, right - x - 514.0);
                        ui.right(&licence, Weight::Regular, 12.5, right, y, Color::SOFT.alpha(0.7));
                    }
                    y += 36.0;
                };
                group(ui, "Desktop", DESKTOP.to_vec());
                group(ui, "System", SYSTEM.to_vec());
                // a module says "NAME (LICENCE), NAME (LICENCE)"
                let mods = self.modules.iter().flat_map(|m| m.credits.split("), ").filter(|c| !c.is_empty()).map(|c| {
                    let (who, licence) = c.split_once(" (").unwrap_or((c, ""));
                    (who, m.name.as_str(), licence.trim_end_matches(')'))
                }));
                group(ui, "Modules", mods.collect());
                ui.text(&l.tn("The full licences are in {n}", "/usr/share/doc"), Weight::Regular, 12.5, x, y, Color::SOFT.alpha(0.7));
                y += 24.0;
            }
        }
        if self.failed {
            ui.text(l.t("This could not be changed"), Weight::Semi, 16.0, x, y + 20.0, Color::ACCENT);
            y += 40.0;
        }
        ui.clip(None);
        ui.deepest = (y + ui.scroll / ui.s - (ui.h - 20.0)) * ui.s;
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Go(p) => self.open(p, cx),
            Act::Set(k, v) => {
                self.set(k, v);
                cx.size = self.config.size;
            }
            Act::Indicator(k) => {
                let c = &self.config;
                let on: Vec<&str> = [("volume", c.volume), ("wifi", c.wifi), ("battery", c.battery)].iter().filter(|(n, on)| (*n == k) != *on).map(|x| x.0).collect();
                self.set("indicators", &if on.is_empty() { "none".into() } else { on.join(",") });
            }
            Act::Wallpaper(p) => {
                self.set("wallpaper", &p);
                crate::ground::load(&p);
                if let Ok(me) = std::env::current_exe() {
                    crate::apps::start(&[me.to_string_lossy().into_owned(), "wallpaper".into()]);
                }
            }
            Act::Blue(d) => {
                if let Some(b) = &self.blue {
                    b.tell(d);
                }
            }
            Act::Pad(js) => self.test = Some(Test::new(&js)),
            Act::Printer(n) => {
                self.printers.iter_mut().flatten().for_each(|p| p.first = p.name == n);
                std::thread::spawn(move || printers::choose(&n));
            }
            Act::TestPage => drop(std::thread::spawn(|| printers::print("/usr/share/cups/data/default-testpage.pdf"))),
            Act::StopPrinting => drop(std::thread::spawn(printers::stop)),
            Act::Networks => control::tell("open wifi"),
            Act::Sleeps(id) => {
                let mut v = self.config.awake.clone();
                if v.contains(&id) { v.retain(|a| *a != id) } else { v.push(id) }
                self.set("awake", &v.join(","));
            }
            Act::Module(id, add) => {
                if !self.working() {
                    self.change = Some((id.clone(), State::Working(1)));
                    self.beside(cx, move || News::Module(id.clone(), modules::change(&id, add)));
                }
            }
            Act::Mute => {
                output("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
                let _ = control::run(&["volume".into(), "read".into()]);
                self.sound(cx);
            }
            Act::Output(id) => {
                output("wpctl", &["set-default", &id.to_string()]);
                let _ = control::run(&["volume".into(), "read".into()]);
                self.sound(cx);
            }
            Act::Keyboard(k) => {
                self.failed = config::set_keyboard(k).is_err();
                self.keyboard = config::keyboard();
            }
            Act::Restart => control::tell("power restart"),
            Act::Update(what) => {
                if self.asked_update.is_none() {
                    self.asked_update = Some(what);
                    self.beside(cx, move || {
                        updates::ask(what);
                        News::Updates
                    });
                }
            }
            Act::Language(code) => {
                self.set("language", &code);
                cx.speak = Some(code);
            }
            Act::Zone(z) => {
                self.zone = z.clone();
                self.beside(cx, move || {
                    let run = |c: &str, a: &[&str]| Command::new(c).args(a).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
                    News::Zone(run("timedatectl", &["--no-ask-password", "set-timezone", &z]) || run("sudo", &["-n", "timedatectl", "set-timezone", &z]))
                });
            }
            Act::Light | Act::Volume => {}
            Act::Storage(a) => self.storage_act(a, cx),
        }
    }

    fn slide(&mut self, a: Act, v: f32, _: &mut Cx) {
        let n = (v * 100.0).round() as u32;
        if a == Act::Light {
            self.light = Some(n.max(1));
            self.pending = Some((true, n.max(1)));
        } else {
            self.volume = Some((n, n == 0));
            self.pending = Some((false, n));
        }
        self.slow_set();
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        if self.page == Page::Storage && k == Keysym::Escape && self.storage.chosen.is_some() {
            return self.storage_act(storage_page::Act::Back, cx);
        }
        if self.page == Page::Thanks && k == Keysym::Escape {
            return self.open(Page::About, cx);
        }
        if self.page != Page::Time || ctrl {
            return;
        }
        match k {
            Keysym::BackSpace => drop(self.input.pop()),
            Keysym::Escape => self.input.clear(),
            Keysym::Return => {
                if let Some(z) = self.found().first().map(|z| z.to_string()) {
                    self.act(Act::Zone(z), cx);
                }
            }
            _ => self.input.extend(text.chars().filter(|c| !c.is_control()).take(40usize.saturating_sub(self.input.chars().count()))),
        }
        *cx.scroll = 0.0;
    }
}

/// One of several; the chosen one has a tick. Returns the place below.
fn pick(ui: &mut Ui<Act>, y: f32, right: f32, name: &str, note: &str, on: bool, a: Act) -> f32 {
    let r = Rect::new(304.0, y, right - 304.0, 50.0);
    let over = ui.hit(r, a);
    ui.round(r, 18.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
    let name = ui.fit(name, Weight::Semi, 17.0, r.w - 200.0);
    ui.text(&name, Weight::Semi, 17.0, r.x + 20.0, y + 25.0, Color::TEXT);
    ui.right(note, Weight::Regular, 14.0, right - 52.0, y + 25.0, Color::SOFT);
    if on {
        ui.icon(icons::CHECK, 20.0, right - 40.0, y + 15.0, Color::ACCENT);
    }
    y + 56.0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sound_outputs() {
        let t = "Audio\n ├─ Devices:\n │      42. Built-in Audio [alsa]\n │\n ├─ Sinks:\n │  *   46. Built-in Audio Analog Stereo [vol: 0.40 MUTED]\n │      47. HDMI. TV [vol: 1.00]\n │\n ├─ Sources:\n │      48. Mic [vol: 1.00]\n\nVideo\n";
        let s = sinks(t);
        assert_eq!(s.iter().map(|o| (o.id, o.name.as_str(), o.on)).collect::<Vec<_>>(), [(46, "Built-in Audio Analog Stereo", true), (47, "HDMI. TV", false)]);
        assert!(sinks("").is_empty());
    }
}
