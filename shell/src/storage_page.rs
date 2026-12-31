//! The "Storage" page of Settings: what fills the disk, every app that was added, and removing one with all it left.
use crate::{draw::{Color, Image, Rect, Weight}, icons, lang::Lang, modules::State, settings::Act as Page, storage::{Disk, Entry, Kind, Sort}, window::{CARD, DARK, Ui}};
use std::{collections::{HashMap, HashSet}, path::PathBuf};

#[derive(Clone, PartialEq)]
pub enum Act {
    /// The page of an app, by its place in the list; true for one that is already removed
    Open(bool, usize),
    Back,
    /// Keep or remove the program, or one place
    Program,
    Place(PathBuf),
    /// Asks once more
    Sure,
    Remove,
    Files(PathBuf),
    Trash,
}

const APPS: Color = Color::ACCENT;
const MINE: Color = Color(92, 190, 168, 1.0);
const TRASH: Color = Color(219, 106, 91, 1.0);
const SYSTEM: Color = Color(140, 160, 172, 1.0);
const X: f32 = 304.0;

/// One app and what of it shall go
pub struct Chosen {
    pub entry: Entry,
    pub program: bool,
    pub places: HashSet<PathBuf>,
    pub sure: bool,
    /// Where the list stood
    pub from: f32,
}

#[derive(Default)]
pub struct Storage {
    /// Nothing while everything is added up
    pub disk: Option<Disk>,
    pub chosen: Option<Chosen>,
    pub change: Option<State>,
    /// The app to show as soon as everything is added up
    pub want: Option<String>,
    pub icons: HashMap<String, Option<Option<Image>>>,
}

impl Chosen {
    pub fn new(entry: Entry, from: f32) -> Self {
        // what only might belong to it is left to the user
        let places = entry.places.iter().filter(|p| p.sort != Sort::Maybe).map(|p| p.path.clone()).collect();
        Chosen { program: entry.kind != Kind::Gone, entry, places, sure: false, from }
    }
    fn weight(&self) -> u64 {
        self.entry.places.iter().filter(|p| self.places.contains(&p.path)).map(|p| p.size).sum::<u64>() + if self.program { self.entry.size } else { 0 }
    }
}

fn shown(ui: &Ui<Page>, y: f32, h: f32) -> bool {
    y + h > 60.0 && y < ui.h
}

impl Storage {
    pub fn working(&self) -> bool {
        matches!(self.change, Some(State::Working(_)))
    }

    fn icon(&mut self, ui: &mut Ui<Page>, e: &Entry, r: Rect) {
        match &e.app {
            Some(a) => ui.app_icon(a, self.icons.entry(format!("{}{}", e.id, r.w)).or_default(), r),
            None if e.module => ui.tile(icons::MODULES, r, Color(86, 105, 109, 1.0)),
            None => {
                ui.round(r, r.w * 0.28, Color(52, 73, 79, 1.0));
                let letter: String = e.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                ui.centre(&letter, Weight::Semi, r.w * 0.45, r, Color::TEXT);
            }
        }
    }

    /// Returns where the next thing goes.
    pub fn draw(&mut self, ui: &mut Ui<Page>, mut y: f32) -> f32 {
        let l = ui.lang;
        if let Some(c) = self.chosen.take() {
            y = self.sheet(ui, &c, y);
            self.chosen = Some(c);
            return y;
        }
        let Some(d) = self.disk.take() else {
            ui.text(l.t("Adding everything up…"), Weight::Semi, 18.0, X, y + 13.0, Color::TEXT);
            ui.text(l.t("This can take a minute on an old disk"), Weight::Regular, 14.0, X, y + 36.0, Color::SOFT);
            return y + 70.0;
        };
        y = self.list(ui, &d, y);
        self.disk = Some(d);
        y
    }

    fn list(&mut self, ui: &mut Ui<Page>, d: &Disk, mut y: f32) -> f32 {
        let (l, right) = (ui.lang, ui.w - 32.0);
        let w = right - X;
        let n = ui.text(&l.size(d.used()), Weight::Semi, 30.0, X, y + 16.0, Color::TEXT);
        ui.text(&l.tn("of {n} is used", l.size(d.total)), Weight::Medium, 16.0, X + n + 10.0, y + 19.0, Color::SOFT);
        ui.right(&l.tn("{n} free", l.size(d.free)), Weight::Semi, 16.0, right, y + 19.0, Color::TEXT);
        y += 46.0;
        let parts = [("Apps", d.programs(), APPS), ("My files", d.mine(), MINE), ("Trash", d.trash, TRASH), ("System", d.system(), SYSTEM)];
        let bar = Rect::new(X, y, w, 22.0);
        ui.round(bar, 11.0, Color::TEXT.alpha(0.1));
        // the last end is drawn first and the others over it, so only the outer ends are round
        let mut ends: Vec<(f32, Color)> = vec![];
        let mut at = 0.0;
        for (_, size, c) in parts.iter().filter(|p| p.1 > 0) {
            at = (at + (*size as f32 / d.total.max(1) as f32 * w).max(4.0)).min(w);
            ends.push((at, *c));
        }
        for (i, (end, c)) in ends.iter().enumerate().rev() {
            let gap = if i + 1 < ends.len() { 2.0 } else { 0.0 };
            ui.round(Rect { w: end.max(22.0), ..bar }, 11.0, Color(15, 30, 34, 1.0));
            ui.round(Rect { w: (end - gap).max(20.0), ..bar }, 11.0, *c);
        }
        y += 38.0;
        let mut x = X;
        for (name, size, c) in parts {
            ui.round(Rect::new(x, y + 1.0, 10.0, 10.0), 5.0, c);
            x += 16.0 + ui.text(l.t(name), Weight::Medium, 14.0, x + 16.0, y + 6.0, Color::SOFT) + 6.0;
            x += ui.text(&l.size(size), Weight::Semi, 14.0, x, y + 6.0, Color::TEXT) + 24.0;
        }
        y += 40.0;

        y = title(ui, l.t("Everything you added"), "", y);
        if d.apps.is_empty() {
            ui.text(l.t("Nothing yet"), Weight::Regular, 15.0, X, y + 8.0, Color::SOFT);
            y += 34.0;
        }
        for (i, e) in d.apps.iter().enumerate() {
            y = self.app(ui, l, e, Act::Open(false, i), y);
        }
        if d.shared > 1_000_000 {
            y = plain(ui, icons::GRID, l.t("Shared parts"), l.t("Used by several apps from Flathub; goes with the last of them"), d.shared, None, y);
        }
        if !d.left.is_empty() {
            y = title(ui, l.t("Left over from removed apps"), "", y + 14.0);
            for (i, e) in d.left.iter().enumerate() {
                y = self.app(ui, l, e, Act::Open(true, i), y);
            }
        }
        y = title(ui, l.t("My files"), "", y + 14.0);
        for (p, size) in &d.folders {
            let name = if p.as_os_str().is_empty() { l.t("Files beside the folders").to_string() } else { p.to_string_lossy().into_owned() };
            y = plain(ui, icons::FOLDER, &name, "", *size, Some(Act::Files(p.clone())), y);
        }
        y = plain(ui, icons::TRASH, l.t("Trash"), "", d.trash, Some(Act::Trash), y);
        if !d.unknown.is_empty() {
            y = title(ui, l.t("Hidden folders"), l.t("Nobody noted which app made them. Look before you delete one"), y + 14.0);
            for (p, size) in &d.unknown {
                y = plain(ui, icons::FOLDER, &p.to_string_lossy(), "", *size, Some(Act::Files(p.clone())), y);
            }
        }
        y = title(ui, l.t("System"), "", y + 14.0);
        for (icon, name, what, size) in [
            (icons::CHIP, "Linux and the desktop", "", d.linux), (icons::DISK, "Memory on the disk", "Helps when the RAM is full", d.swap), (icons::DOWNLOAD, "Lists for updates", "", d.lists),
            (icons::DOCUMENT, "Reports of the system", "For finding out what went wrong", d.reports), (icons::SLIDERS, "Settings of the desktop", "", d.settings),
            (icons::UNDO, "The rest", "Among it the last version of the system, kept to go back to", d.rest()),
        ] {
            if size > 0 {
                y = plain(ui, icon, l.t(name), l.t(what), size, None, y);
            }
        }
        y + 10.0
    }

    fn app(&mut self, ui: &mut Ui<Page>, l: &Lang, e: &Entry, a: Act, y: f32) -> f32 {
        let right = ui.w - 32.0;
        let r = Rect::new(X, y, right - X, 60.0);
        if !shown(ui, y, 60.0) {
            return y + 66.0;
        }
        let over = ui.hit(r, Page::Storage(a));
        ui.round(r, 18.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
        self.icon(ui, e, Rect::new(X + 12.0, y + 10.0, 40.0, 40.0));
        let own: u64 = e.places.iter().filter(|p| p.sort != Sort::Maybe).map(|p| p.size).sum();
        let what = match e.kind {
            Kind::Gone => l.t("Removed, but its data is still here").to_string(),
            _ if e.module => l.t("Module").into(),
            _ if own == 0 => l.t("No data of its own").into(),
            _ => format!("{} {}, {} {}", l.t("App"), l.size(e.size), l.t("its data"), l.size(own)),
        };
        let name = ui.fit(l.t(&e.name), Weight::Semi, 17.0, r.w - 220.0);
        ui.text(&name, Weight::Semi, 17.0, X + 66.0, y + 21.0, Color::TEXT);
        ui.text(&what, Weight::Regular, 13.5, X + 66.0, y + 42.0, Color::SOFT);
        let all = if e.kind == Kind::Gone { e.places.iter().map(|p| p.size).sum() } else { e.all() };
        ui.right(&l.size(all), Weight::Semi, 16.0, right - 44.0, y + 30.0, Color::TEXT);
        ui.icon(icons::FORWARD, 16.0, right - 32.0, y + 22.0, Color::SOFT);
        y + 66.0
    }

    fn sheet(&mut self, ui: &mut Ui<Page>, c: &Chosen, mut y: f32) -> f32 {
        let (l, right, e) = (ui.lang, ui.w - 32.0, &c.entry);
        let r = Rect::new(X, y - 6.0, 36.0, 36.0);
        let over = ui.hit(r, Page::Storage(Act::Back));
        ui.round(r, 18.0, Color::TEXT.alpha(if over { 0.2 } else { 0.09 }));
        ui.icon(icons::BACK, 18.0, r.x + 8.0, r.y + 9.0, Color::TEXT);
        ui.text(l.t("Storage"), Weight::Medium, 16.0, X + 48.0, y + 12.0, Color::SOFT);
        y += 50.0;
        self.icon(ui, e, Rect::new(X, y, 72.0, 72.0));
        let name = ui.fit(l.t(&e.name), Weight::Semi, 26.0, right - X - 96.0);
        ui.text(&name, Weight::Semi, 26.0, X + 92.0, y + 22.0, Color::TEXT);
        let all = if e.kind == Kind::Gone { e.places.iter().map(|p| p.size).sum() } else { e.all() };
        ui.text(&l.tn("{n} on the disk", l.size(all)), Weight::Regular, 15.0, X + 92.0, y + 52.0, Color::SOFT);
        y += 96.0;

        y = title(ui, l.t("What shall go"), "", y);
        if e.kind != Kind::Gone {
            let what = match &e.kind {
                Kind::Own(p) => p.to_string_lossy().into_owned(),
                _ => l.t("With everything that came along for it").into(),
            };
            y = tick(ui, y, l.t(if e.module { "The module itself" } else { "The app itself" }), &what, &l.size(e.size), c.program, Act::Program);
        }
        for p in &e.places {
            let name = l.t(match p.sort {
                Sort::Data => "Its data, settings and sign-ins",
                Sort::Temporary => "Temporary files",
                Sort::Maybe => "Perhaps from this app",
            });
            y = tick(ui, y, name, &p.path.to_string_lossy(), &l.size(p.size), c.places.contains(&p.path), Act::Place(p.path.clone()));
        }
        y += 8.0;
        let words = if e.places.is_empty() { "This app has no files of its own in your folders" } else { "Files you saved in your own folders stay. What is removed here does not go to the trash" };
        for t in ui.lines(l.t(words), 14.0, right - X) {
            ui.text(&t, Weight::Regular, 14.0, X, y + 8.0, Color::SOFT);
            y += 21.0;
        }
        y += 14.0;
        match &self.change {
            Some(State::Working(n)) => {
                let r = Rect::new(X, y + 17.0, 240.0, 6.0);
                ui.round(r, 3.0, Color::PALE);
                ui.round(Rect { w: 2.4 * (*n).min(100) as f32, ..r }, 3.0, Color::ACCENT);
                ui.text(&format!("{} {}", l.t("Removing…"), l.percent(*n)), Weight::Medium, 15.0, X + 256.0, y + 20.0, Color::SOFT);
            }
            _ => {
                let nothing = !c.program && c.places.is_empty();
                let whole = (c.program || e.kind == Kind::Gone) && e.places.iter().all(|p| p.sort == Sort::Maybe || c.places.contains(&p.path));
                let t = if c.sure { l.t("Really remove?").to_string() } else { l.tn(if whole { "Remove everything, {n}" } else { "Remove what is ticked, {n}" }, l.size(c.weight())) };
                let r = Rect::new(X, y, ui.width(&t, Weight::Semi, 16.0) + 48.0, 42.0);
                let over = !nothing && ui.hit(r, Page::Storage(if c.sure { Act::Remove } else { Act::Sure }));
                ui.round(r, 21.0, if nothing { Color::TEXT.alpha(0.1) } else { Color::ACCENT.alpha(if over { 0.88 } else { 1.0 }) });
                ui.centre(&t, Weight::Semi, 16.0, r, if nothing { Color::SOFT } else { DARK });
                if let Some(State::Failed(why)) = &self.change {
                    let t = l.t(match why.as_str() { "open" => "Close the app first", "left" => "Some of it could not be deleted", _ => "This could not be changed" });
                    ui.text(t, Weight::Medium, 15.0, X + r.w + 16.0, y + 21.0, Color::ACCENT);
                }
            }
        }
        y + 60.0
    }
}

fn title(ui: &mut Ui<Page>, t: &str, what: &str, y: f32) -> f32 {
    ui.text(t, Weight::Semi, 17.0, X, y + 8.0, Color::TEXT);
    if what.is_empty() {
        return y + 30.0;
    }
    let what = ui.fit(what, Weight::Regular, 14.0, ui.w - 32.0 - X);
    ui.text(&what, Weight::Regular, 14.0, X, y + 30.0, Color::SOFT);
    y + 52.0
}

fn plain(ui: &mut Ui<Page>, icon: &'static str, name: &str, what: &str, size: u64, a: Option<Act>, y: f32) -> f32 {
    let right = ui.w - 32.0;
    let r = Rect::new(X, y, right - X, 46.0);
    if shown(ui, y, 46.0) {
        let goes = a.is_some();
        let over = a.is_some_and(|a| ui.hit(r, Page::Storage(a)));
        ui.round(r, 16.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
        ui.icon(icon, 18.0, X + 16.0, y + 14.0, Color::SOFT);
        let name = ui.fit(name, Weight::Semi, 15.5, r.w - 190.0);
        let w = ui.text(&name, Weight::Semi, 15.5, X + 48.0, y + 23.0, Color::TEXT);
        let what = ui.fit(what, Weight::Regular, 13.5, r.w - 190.0 - w);
        ui.text(&what, Weight::Regular, 13.5, X + 60.0 + w, y + 24.0, Color::SOFT);
        ui.right(&ui.lang.size(size), Weight::Semi, 15.0, right - 44.0, y + 23.0, Color::TEXT);
        if goes {
            ui.icon(icons::FORWARD, 14.0, right - 31.0, y + 16.0, Color::SOFT);
        }
    }
    y + 52.0
}

fn tick(ui: &mut Ui<Page>, y: f32, name: &str, what: &str, size: &str, on: bool, a: Act) -> f32 {
    let right = ui.w - 32.0;
    let r = Rect::new(X, y, right - X, 58.0);
    let over = ui.hit(r, Page::Storage(a));
    ui.round(r, 18.0, if over { Color::TEXT.alpha(0.14) } else { CARD });
    let b = Rect::new(X + 16.0, y + 17.0, 24.0, 24.0);
    ui.round(b, 8.0, if on { Color::ACCENT } else { Color::TEXT.alpha(0.18) });
    if on {
        ui.icon(icons::CHECK, 16.0, b.x + 4.0, b.y + 4.0, DARK);
    }
    ui.text(name, Weight::Semi, 16.0, X + 56.0, y + 20.0, Color::TEXT);
    let what = ui.fit(what, Weight::Regular, 13.5, r.w - 190.0);
    ui.text(&what, Weight::Regular, 13.5, X + 56.0, y + 41.0, Color::SOFT);
    ui.right(size, Weight::Semi, 15.0, right - 20.0, y + 29.0, Color::TEXT);
    y + 64.0
}
