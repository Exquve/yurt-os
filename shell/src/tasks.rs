//! Tasks: what is running, how much it uses, and closing it.
use crate::{apps, draw::{Color, Image, Rect, Weight}, icons, lang::Lang, window::{App, CARD, Cx, Ui, Wake}};
use std::{collections::{HashMap, VecDeque}, fs, path::{Path, PathBuf}, time::{Duration, Instant}};

const POINTS: usize = 60;

#[derive(Clone, PartialEq)]
pub enum Act {
    Simple,
    Advanced,
    /// Close, stop, or end by force
    End(String),
    /// Shows or hides what the system consists of
    Parts,
}

#[derive(Default, Clone, Copy)]
struct Use {
    ticks: u64,
    /// Bytes
    memory: u64,
    disk: u64,
}

struct Known {
    app: apps::App,
    exe: PathBuf,
    /// The first argument of our own apps, which share one program
    word: Option<String>,
    icon: Option<Option<Image>>,
}

struct Row {
    id: String,
    /// A program without an entry in the menu, such as one that was started in the terminal
    job: Option<String>,
    pids: Vec<u32>,
    cpu: f32,
    memory: u64,
    disk: f32,
}

#[derive(Default)]
struct Graph {
    points: VecDeque<f32>,
}
impl Graph {
    fn add(&mut self, v: f32) {
        if self.points.len() == POINTS {
            self.points.pop_front();
        }
        self.points.push_back(v);
    }
    fn last(&self) -> f32 {
        self.points.back().copied().unwrap_or(0.0)
    }
}

pub struct Tasks {
    advanced: bool,
    known: Vec<Known>,
    rows: Vec<Row>,
    system: Use2,
    /// What the system consists of, the largest first
    parts: Vec<(String, u64)>,
    open: bool,
    before: HashMap<u32, Use>,
    totals: (u64, u64, u64, u64),
    at: Option<Instant>,
    memory: (u64, u64),
    cpu: Graph,
    ram: Graph,
    disk: Graph,
    net: Graph,
    gpu: Option<Graph>,
    heat: Option<u32>,
    /// Apps that were asked to close, and when
    asked: HashMap<String, Instant>,
}

#[derive(Default)]
struct Use2 {
    cpu: f32,
    memory: u64,
    disk: f32,
}

fn read(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

pub fn pids() -> impl Iterator<Item = u32> {
    fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok())
}

fn number(text: &str, key: &str) -> u64 {
    text.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

/// Parent, and CPU time in ticks. The name may contain spaces and brackets.
fn stat(text: &str) -> Option<(u32, u64)> {
    let f: Vec<&str> = text[text.rfind(')')? + 1..].split_whitespace().collect();
    Some((f.get(1)?.parse().ok()?, f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?))
}

/// CPU ticks used and passed on all cores.
fn cpu(text: &str) -> (u64, u64) {
    let n: Vec<u64> = text.lines().next().unwrap_or_default().split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    let all: u64 = n.iter().take(8).sum();
    (all - n.get(3).copied().unwrap_or(0) - n.get(4).copied().unwrap_or(0), all)
}

/// Bytes read and written on whole disks; partitions and layers would count twice.
fn disks(text: &str) -> u64 {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = *f.get(2)?;
            let whole = if n.starts_with("nvme") || n.starts_with("mmcblk") { !n.contains('p') } else { n.starts_with("sd") || n.starts_with("vd") || n.starts_with("hd") } && !(n.len() > 3 && n.starts_with(['s', 'v', 'h']) && n.ends_with(|c: char| c.is_ascii_digit()));
            whole.then(|| Some((f.get(5)?.parse::<u64>().ok()? + f.get(9)?.parse::<u64>().ok()?) * 512))?
        })
        .sum()
}

/// Bytes received and sent on real network cards.
pub fn net(text: &str) -> u64 {
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let name = name.trim();
            if !(name.starts_with("en") || name.starts_with("eth") || name.starts_with("wl") || name.starts_with("ww")) {
                return None;
            }
            let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            Some(f.first()? + f.get(8)?)
        })
        .sum()
}

fn heat() -> Option<u32> {
    fs::read_dir("/sys/class/hwmon").ok()?.flatten().map(|e| e.path()).find(|p| matches!(read(p.join("name")).trim(), "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"))
        .and_then(|p| Some(read(p.join("temp1_input")).trim().parse::<u32>().ok()? / 1000))
}

/// Only some drivers tell how busy the graphics card is; without that the card is not shown.
fn gpu() -> Option<f32> {
    fs::read_dir("/sys/class/drm").ok()?.flatten().find_map(|e| read(e.path().join("device/gpu_busy_percent")).trim().parse().ok())
}

/// Is this process part of the app?
fn belongs(k: &Known, exe: &Path, word: Option<&str>) -> bool {
    if let Some(w) = &k.word {
        return exe == k.exe && word == Some(w);
    }
    exe == k.exe || apps::in_folder_of(&k.exe, exe)
}

/// Which part of the system a program belongs to; its own name when it is none we know.
fn part(name: &str) -> &str {
    match name {
        "labwc" | "swaybg" | "Xwayland" => "Windows and screen",
        "yurt-shell" => "Bar and panels",
        n if n.starts_with("pipewire") || n == "wireplumber" => "Sound",
        "iwd" | "systemd-network" | "systemd-resolve" | "bluetoothd" => "Network",
        n if n.starts_with("systemd") || n.starts_with("dbus") || n.starts_with("polkit") || matches!(n, "(sd-pam)" | "login" | "agetty" | "init") => "Services",
        n => n,
    }
}

/// A name for a program that is not in the menu.
fn title(comm: &str, cmdline: &str) -> String {
    let first = cmdline.split('\0').next().and_then(|c| c.split(' ').next()).and_then(|c| c.rsplit('/').next()).unwrap_or_default();
    // some name themselves after their version
    if comm.is_empty() || comm.starts_with(|c: char| c.is_ascii_digit()) { first.into() } else { comm.into() }
}

fn is_shell(comm: &str) -> bool {
    matches!(comm.trim_start_matches('-'), "bash" | "sh" | "dash" | "zsh" | "fish" | "login" | "sudo" | "su")
}

impl Tasks {
    pub fn new(_: &Wake, _: &Lang) -> Self {
        let lang = crate::config::Config::load().language;
        let known = apps::all(&lang)
            .into_iter()
            .filter_map(|app| {
                let own = app.exec.first().is_some_and(|e| e.ends_with("yurt-shell"));
                // an app that runs in the terminal is counted there
                let terminal = app.exec.first().is_some_and(|e| e.rsplit('/').next() == Some("foot"));
                (!terminal || app.exec.len() == 1).then_some(())?;
                Some(Known { exe: apps::program(app.exec.first()?)?, word: own.then(|| app.exec.get(1).cloned()).flatten(), app, icon: None })
            })
            .collect();
        let mut t = Tasks {
            advanced: crate::config::Config::load().advanced, known, rows: vec![], system: Use2::default(), parts: vec![], open: false, before: HashMap::new(), totals: (0, 0, 0, 0), at: None, memory: (0, 1),
            cpu: Graph::default(), ram: Graph::default(), disk: Graph::default(), net: Graph::default(), gpu: gpu().map(|_| Graph::default()), heat: None, asked: HashMap::new(),
        };
        t.measure();
        t
    }

    fn measure(&mut self) {
        struct P {
            parent: u32,
            app: Option<usize>,
            now: Use,
            comm: String,
            /// Not a part of the system: from the home folder or added by hand
            foreign: bool,
        }
        let me = std::env::current_exe().ok();
        let mut all: HashMap<u32, P> = HashMap::new();
        for pid in pids() {
            let d = format!("/proc/{pid}");
            let Some((parent, ticks)) = stat(&read(format!("{d}/stat"))) else { continue };
            let s = read(format!("{d}/status"));
            let io = read(format!("{d}/io"));
            let exe = fs::read_link(format!("{d}/exe")).ok();
            let foreign = exe.as_ref().is_some_and(|e| ["/home/", "/opt/", "/usr/local/"].iter().any(|p| e.starts_with(p)));
            let app = exe.and_then(|exe| {
                let word = (Some(&exe) == me.as_ref()).then(|| read(format!("{d}/cmdline")).split('\0').nth(1).map(String::from)).flatten();
                self.known.iter().position(|k| belongs(k, &exe, word.as_deref()))
            });
            let now = Use { ticks, memory: number(&s, "RssAnon:") * 1024, disk: number(&io, "read_bytes:") + number(&io, "write_bytes:") };
            all.insert(pid, P { parent, app, now, comm: read(format!("{d}/comm")).trim().into(), foreign });
        }
        let (busy, passed) = cpu(&read("/proc/stat"));
        let (disk, net) = (disks(&read("/proc/diskstats")), net(&read("/proc/net/dev")));
        let secs = self.at.map_or(1.0, |a| a.elapsed().as_secs_f32()).max(0.05);
        let first = self.at.is_none();
        let ticks = (passed - self.totals.1.min(passed)).max(1) as f32;
        let mut sum: HashMap<String, Row> = HashMap::new();
        let mut parts: HashMap<String, u64> = HashMap::new();
        for (&pid, p) in &all {
            // a program started by an app counts for that app
            let (mut app, mut up, mut steps) = (p.app, p.parent, 0);
            // the highest one below the terminal that is no shell, or that was added by hand
            let (mut below, mut strange) = (Some(pid).filter(|_| !is_shell(&p.comm)), Some(pid).filter(|_| p.foreign));
            while app.is_none() && up > 1 && steps < 40 {
                let Some(q) = all.get(&up) else { break };
                if q.app.is_none() {
                    below = Some(up).filter(|_| !is_shell(&q.comm)).or(below);
                    strange = Some(up).filter(|_| q.foreign).or(strange);
                }
                (app, up, steps) = (q.app, q.parent, steps + 1);
            }
            let job = match app {
                Some(a) if self.known[a].app.terminal && p.app.is_none() => below,
                Some(_) => None,
                None => strange,
            }.and_then(|j| Some(title(&all.get(&j)?.comm, &read(format!("/proc/{j}/cmdline")))));
            let id = match (&job, app) {
                (Some(j), _) => format!("job:{j}"),
                (None, Some(a)) => self.known[a].app.id.clone(),
                _ => {
                    *parts.entry(part(&p.comm).to_string()).or_default() += p.now.memory;
                    continue;
                }
            };
            let old = self.before.get(&pid).copied().unwrap_or(p.now);
            let r = sum.entry(id.clone()).or_insert_with(|| Row { id, job, pids: vec![], cpu: 0.0, memory: 0, disk: 0.0 });
            r.pids.push(pid);
            r.cpu += (p.now.ticks - old.ticks.min(p.now.ticks)) as f32 * 100.0 / ticks;
            r.memory += p.now.memory;
            r.disk += (p.now.disk - old.disk.min(p.now.disk)) as f32 / secs;
        }
        let info = read("/proc/meminfo");
        let total = number(&info, "MemTotal:") * 1024;
        self.memory = (total - (number(&info, "MemAvailable:") * 1024).min(total), total.max(1));
        let rate = |new: u64, old: u64| if first { 0.0 } else { (new - old.min(new)) as f32 / secs };
        self.cpu.add(if first { 0.0 } else { (busy - self.totals.0.min(busy)) as f32 * 100.0 / ticks });
        self.ram.add(self.memory.0 as f32);
        self.disk.add(rate(disk, self.totals.2));
        self.net.add(rate(net, self.totals.3));
        if let Some(g) = &mut self.gpu {
            g.add(gpu().unwrap_or(0.0));
        }
        self.heat = heat();
        self.before = all.into_iter().map(|(k, p)| (k, p.now)).collect();
        self.totals = (busy, passed, disk, net);
        self.at = Some(Instant::now());

        let mut rows: Vec<Row> = sum.into_values().collect();
        for r in &mut rows {
            // what runs in the terminal has a row of its own
            if r.job.is_some() || self.known.iter().any(|k| k.app.id == r.id && k.app.terminal) {
                continue;
            }
            // parts of it may have been started elsewhere
            r.memory = r.memory.max(crate::sleep::memory(&r.id).unwrap_or(0));
        }
        // most memory first, without jumping about for small changes
        rows.sort_by(|a, b| (b.memory / 20_000_000, &a.id).cmp(&(a.memory / 20_000_000, &b.id)));
        self.system = Use2 {
            cpu: (self.cpu.last() - rows.iter().map(|r| r.cpu).sum::<f32>()).max(0.0),
            memory: self.memory.0.saturating_sub(rows.iter().map(|r| r.memory).sum()),
            disk: (self.disk.last() - rows.iter().map(|r| r.disk).sum::<f32>()).max(0.0),
        };
        let mut parts: Vec<_> = parts.into_iter().filter(|p| p.1 > 1_000_000).collect();
        parts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        parts.truncate(8);
        let rest = self.system.memory.saturating_sub(parts.iter().map(|p| p.1).sum());
        parts.push(("Linux itself and files kept at hand".into(), rest));
        self.parts = parts;
        self.asked.retain(|id, _| rows.iter().any(|r| r.id == *id));
        self.rows = rows;
    }

    fn windows(id: &str, all: &[crate::windows::Window]) -> usize {
        all.iter().filter(|w| w.app.eq_ignore_ascii_case(id)).count()
    }
    /// It was asked a while ago and is still there.
    fn stuck(&self, id: &str) -> bool {
        self.asked.get(id).is_some_and(|t| t.elapsed() > Duration::from_secs(5))
    }

    #[allow(clippy::too_many_arguments)]
    fn card(ui: &mut Ui<Act>, r: Rect, name: &str, value: &str, note: &str, graph: Option<(&Graph, f32)>, level: Option<f32>) {
        ui.round(r, 22.0, CARD);
        let used = ui.text(name, Weight::Medium, 15.0, r.x + 20.0, r.y + 28.0, Color::SOFT);
        let note = ui.fit(note, Weight::Medium, 14.0, r.w - used - 56.0);
        ui.right(&note, Weight::Medium, 14.0, r.x + r.w - 20.0, r.y + 28.0, Color::SOFT);
        ui.text(value, Weight::Semi, 28.0, r.x + 20.0, r.y + 61.0, Color::TEXT);
        if let Some(v) = level {
            let bar = Rect::new(r.x + 20.0, r.y + r.h - 24.0, r.w - 40.0, 8.0);
            ui.round(bar, 4.0, Color::PALE);
            ui.round(Rect { w: (bar.w * v.clamp(0.0, 1.0)).max(8.0), ..bar }, 4.0, Color::ACCENT);
        }
        if let Some((g, top)) = graph {
            let v: Vec<f32> = g.points.iter().map(|p| p / top.max(0.001)).collect();
            ui.graph(Rect::new(r.x + 20.0, r.y + r.h - 64.0, r.w - 40.0, 48.0), &v, POINTS);
        }
    }

    fn row(&mut self, ui: &mut Ui<Act>, i: Option<usize>, r: Rect, cols: &[f32]) {
        let over = i.is_none() && ui.hit(r, Act::Parts);
        ui.round(r, 20.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
        let mid = r.y + r.h / 2.0;
        let tile = Rect::new(r.x + 16.0, mid - 22.0, 44.0, 44.0);
        let l = ui.lang;
        let (name, state, warm, end, cpu, memory, disk) = match i {
            None => {
                ui.tile(icons::CHIP, tile, Color(86, 105, 109, 1.0));
                (l.t("System").to_string(), l.t(if self.open { "Linux, desktop and sound" } else { "Click to see what it consists of" }).to_string(), false, None, self.system.cpu, self.system.memory, self.system.disk)
            }
            Some(i) => {
                let row = &self.rows[i];
                let n = Self::windows(&row.id, ui.windows);
                let name = if let Some(j) = &row.job {
                    ui.tile(icons::TERMINAL, tile, Color(52, 73, 79, 1.0));
                    j.clone()
                } else {
                    let Some(k) = self.known.iter_mut().find(|k| k.app.id == row.id) else { return };
                    ui.app_icon(&k.app, &mut k.icon, tile);
                    k.app.name.clone()
                };
                let stuck = self.stuck(&row.id);
                let state = match n {
                    _ if stuck => l.t("Does not answer").to_string(),
                    _ if self.asked.contains_key(&row.id) => l.t("Closing…").to_string(),
                    _ if crate::sleep::asleep(&row.id) => l.t("Asleep").to_string(),
                    0 if row.job.is_some() => l.t("Not a part of Yurt OS").to_string(),
                    0 => l.t("Running in background").to_string(),
                    1 => l.t("1 window open").to_string(),
                    n => l.tn("{n} windows open", n),
                };
                let end = if stuck { l.t("Force quit") } else if n == 0 { l.t("Stop") } else { l.t("Close") };
                (name, state, n == 0 || stuck, Some((end, row.id.clone())), row.cpu, row.memory, row.disk)
            }
        };
        let room = cols[0] - 90.0 - tile.x - 60.0;
        let name = ui.fit(&name, Weight::Semi, 18.0, room);
        ui.text(&name, Weight::Semi, 18.0, tile.x + 60.0, mid - 11.0, Color::TEXT);
        let state = ui.fit(&state, Weight::Regular, 14.0, room);
        ui.text(&state, Weight::Regular, 14.0, tile.x + 60.0, mid + 12.0, if warm { Color::ACCENT } else { Color::SOFT });
        let all = [l.percent(cpu.round() as u32), l.size(memory), if disk < 50_000.0 { "0".into() } else { l.tn("{n}/s", l.size(disk as u64)) }];
        for (x, t) in cols.iter().zip(all) {
            ui.right(&t, Weight::Medium, 17.0, *x, mid, Color::TEXT);
        }
        let b = Rect::new(r.x + r.w - 122.0, mid - 18.0, 106.0, 36.0);
        match end {
            Some((t, id)) => ui.button(t, b, Act::End(id)),
            None => ui.centre(l.t("Needed"), Weight::Regular, 14.0, b, Color::SOFT),
        }
    }
}

impl App for Tasks {
    type Act = Act;
    const ID: &'static str = "yurt-tasks";
    const SIZE: (f32, f32) = (960.0, 760.0);
    fn title(&self) -> &'static str {
        "Tasks"
    }
    fn every(&self) -> Option<Duration> {
        Some(Duration::from_millis(1500))
    }
    fn tick(&mut self, _: &mut Cx) -> bool {
        self.measure();
        true
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        ui.icon(icons::ACTIVITY, 22.0, 28.0, 25.0, Color::ACCENT);
        ui.text(l.t("Tasks"), Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
        let x = ui.window_buttons(36.0);
        ui.choice(&[(l.t("Simple"), Act::Simple), (l.t("Advanced"), Act::Advanced)], self.advanced as usize, x, 36.0);

        let (x, w) = (28.0, ui.w - 56.0);
        let third = |n: usize, i: usize| Rect::new(x + (w + 12.0) / n as f32 * i as f32, 72.0, (w - 12.0 * (n as f32 - 1.0)) / n as f32, 0.0);
        let of = l.tn("of {n}", l.size(self.memory.1));
        let ram = l.size(self.memory.0);
        let load = l.percent(self.cpu.last().round() as u32);
        let heat = self.heat.map(|h| format!("{h} °C")).unwrap_or_default();
        let n = 2 + self.gpu.is_some() as usize;
        let mut y = 72.0;
        if self.advanced {
            let h = 156.0;
            Self::card(ui, Rect { h, ..third(n, 0) }, l.t("Processor"), &load, &heat, Some((&self.cpu, 100.0)), None);
            if let Some(g) = &self.gpu {
                Self::card(ui, Rect { h, ..third(n, 1) }, l.t("Graphics"), &l.percent(g.last() as u32), "", Some((g, 100.0)), None);
            }
            Self::card(ui, Rect { h, ..third(n, n - 1) }, l.t("RAM"), &ram, &of, Some((&self.ram, self.memory.1 as f32)), None);
            y += h + 12.0;
            let top = |g: &Graph| g.points.iter().copied().fold(1_000_000.0, f32::max);
            let speed = |v: f32| l.tn("{n}/s", l.size(if v < 1000.0 { 0 } else { v as u64 }));
            Self::card(ui, Rect { h, y, ..third(2, 0) }, l.t("Disk"), &speed(self.disk.last()), l.t("read and write"), Some((&self.disk, top(&self.disk))), None);
            Self::card(ui, Rect { h, y, ..third(2, 1) }, l.t("Network"), &speed(self.net.last()), l.t("download and upload"), Some((&self.net, top(&self.net))), None);
            y += h + 12.0;
        } else {
            let h = 112.0;
            Self::card(ui, Rect { h, ..third(n, 0) }, l.t("RAM"), &ram, &of, None, Some(self.memory.0 as f32 / self.memory.1 as f32));
            Self::card(ui, Rect { h, ..third(n, 1) }, l.t("Processor"), &load, "", None, Some(self.cpu.last() / 100.0));
            if let Some(g) = &self.gpu {
                Self::card(ui, Rect { h, ..third(n, 2) }, l.t("Graphics"), &l.percent(g.last() as u32), "", None, Some(g.last() / 100.0));
            }
            y += h + 12.0;
        }

        let end = x + w - 150.0;
        let cols: Vec<f32> = if self.advanced { vec![end - 240.0, end - 120.0, end] } else { vec![end - 120.0, end] };
        ui.text(l.t("Open apps"), Weight::Medium, 15.0, x + 18.0, y + 14.0, Color::SOFT);
        for (c, t) in cols.iter().zip([l.t("Processor"), l.t("RAM"), l.t("Disk")]) {
            ui.right(t, Weight::Medium, 15.0, *c, y + 14.0, Color::SOFT);
        }
        y += 34.0;
        let list = Rect::new(x, y, w, ui.h - y - 20.0);
        let (tall, step) = if self.advanced { (64.0, 70.0) } else { (76.0, 84.0) };
        ui.clip(Some(list));
        let mut at = y - ui.scroll / ui.s;
        for i in (0..self.rows.len()).map(Some).chain([None]) {
            if at + tall > y && at < y + list.h {
                self.row(ui, i, Rect::new(x, at, w, tall), &cols);
            }
            at += step;
        }
        if self.open {
            for (name, memory) in &self.parts {
                ui.text(l.t(name), Weight::Medium, 15.0, x + 76.0, at + 12.0, Color::SOFT);
                ui.right(&l.size(*memory), Weight::Medium, 15.0, cols[cols.len() - 2], at + 12.0, Color::SOFT);
                at += 30.0;
            }
        }
        ui.clip(None);
        let more = if self.open { self.parts.len() as f32 * 30.0 + 10.0 } else { 0.0 };
        ui.deepest = ((self.rows.len() + 1) as f32 * step - (step - tall) + more - list.h) * ui.s;
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Simple | Act::Advanced => {
                self.advanced = a == Act::Advanced;
                *cx.scroll = 0.0;
                let _ = crate::config::save("tasks", if self.advanced { "advanced" } else { "simple" });
            }
            Act::Parts => self.open = !self.open,
            Act::End(id) => {
                let Some(row) = self.rows.iter().find(|r| r.id == id) else { return };
                let mine: Vec<_> = cx.windows.iter().filter(|w| w.app.eq_ignore_ascii_case(&id)).collect();
                crate::sleep::wake(&id); // or it could not hear the request
                let force = self.stuck(&id);
                if !force && !mine.is_empty() {
                    // the app itself closes, so it can ask about unsaved work
                    mine.iter().for_each(|w| w.handle.close());
                } else {
                    for p in &row.pids {
                        // SAFETY: a plain system call; the kernel refuses other users' processes.
                        unsafe { libc::kill(*p as i32, if force { libc::SIGKILL } else { libc::SIGTERM }) };
                    }
                }
                self.asked.entry(id).or_insert_with(Instant::now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kernel_texts() {
        assert_eq!(stat("12 (a) b) (c) S 7 1 1 0 -1 4 1 2 3 4 100 23 0 0 20"), Some((7, 123)));
        assert_eq!(stat("nonsense"), None);
        assert_eq!(cpu("cpu  10 0 5 80 5 0 0 0 99 9\ncpu0 1"), (15, 100));
        let line = |n: &str| format!("8 0 {n} 1 0 100 0 1 0 50 0 0 0 0\n");
        assert_eq!(disks(&(line("sda") + &line("sda1") + &line("nvme0n1") + &line("nvme0n1p2") + &line("loop0") + &line("zram0"))), 2 * 150 * 512);
        assert_eq!(net("Inter-|\n face |bytes\n lo: 9 0 0 0 0 0 0 0 9 0\nwlan0: 5 0 0 0 0 0 0 0 7 0\n"), 12);
    }
    #[test]
    fn names_of_programs() {
        assert_eq!((title("2.1.7", "/home/a/.local/bin/claude\0--x"), title("node", "node\0a.js"), title("", "")), ("claude".into(), "node".into(), "".into()));
        assert_eq!((part("wireplumber"), part("systemd-udevd"), part("whatever")), ("Sound", "Services", "whatever"));
        assert!(is_shell("-bash") && !is_shell("claude"));
    }
    #[test]
    fn helpers_belong_to_their_app() {
        let k = |exe: &str, word: Option<&str>| Known {
            app: apps::parse("x", "[Desktop Entry]\nExec=x", "en").unwrap(), exe: exe.into(), word: word.map(Into::into), icon: None,
        };
        assert!(belongs(&k("/opt/google/chrome/google-chrome", None), Path::new("/opt/google/chrome/chrome"), None));
        assert!(!belongs(&k("/usr/bin/foot", None), Path::new("/usr/bin/bash"), None));
        let own = k("/usr/bin/yurt-shell", Some("files"));
        assert!(belongs(&own, Path::new("/usr/bin/yurt-shell"), Some("files")));
        assert!(!belongs(&own, Path::new("/usr/bin/yurt-shell"), None));
    }
}
