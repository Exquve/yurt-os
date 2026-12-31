//! The menu: pinned, recent and all apps, and one search for apps, sums, settings, files and the web. The order of
//! the groups and the shape of the search follow Smooth, see `crate::find`.
use super::*;
use super::panel::{Act, Panel};
use crate::{calc, files, find::{self, Only, Thing}, settings};
use std::{path::PathBuf, sync::mpsc::TryRecvError};

pub const MENU_W: f32 = 640.0;
const WIDE: f32 = MENU_W - 48.0;
const COLS: usize = 5;
const CELL: f32 = 112.0;
const HEAD: f32 = 38.0;
const LINE: f32 = 54.0;

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    App(usize),
    /// The result of a sum
    Sum(String),
    /// A page of Settings: its name on the command line, its title and its icon
    Page(&'static str, &'static str, &'static str),
    File(Thing),
    /// A title and an address
    Web(String, String),
}

/// Something that can be chosen, and where it stands in the list
pub struct Row {
    pub what: What,
    at: Rect,
    grid: bool,
}

#[derive(Default)]
pub struct List {
    pub rows: Vec<Row>,
    heads: Vec<(String, f32)>,
    tall: f32,
}

impl List {
    fn head(&mut self, t: &str) {
        if self.tall > 0.0 {
            self.tall += 10.0;
        }
        self.heads.push((t.into(), self.tall));
        self.tall += HEAD;
    }
    fn grid(&mut self, all: impl Iterator<Item = usize>) {
        let (w, top) = (WIDE / COLS as f32, self.tall);
        let mut n = 0;
        for i in all {
            self.rows.push(Row { what: What::App(i), at: Rect::new((n % COLS) as f32 * w, top + (n / COLS) as f32 * CELL, w, CELL), grid: true });
            n += 1;
        }
        self.tall = top + n.div_ceil(COLS) as f32 * CELL;
    }
    fn line(&mut self, what: What, tall: f32) {
        self.rows.push(Row { what, at: Rect::new(0.0, self.tall, WIDE, tall), grid: false });
        self.tall += tall;
    }
    /// The next choice in a direction: the nearest one in the next line.
    pub fn next(&self, from: usize, down: bool) -> usize {
        let Some(at) = self.rows.get(from).map(|r| r.at) else { return 0 };
        let far = |r: &Rect| ((if down { r.y - at.y } else { at.y - r.y }), (r.x + r.w / 2.0 - at.x - at.w / 2.0).abs());
        let other = self.rows.iter().enumerate().map(|(i, r)| (i, far(&r.at))).filter(|r| r.1.0 > 1.0);
        other.min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)).map_or(from, |r| r.0)
    }
}

impl Shell {
    /// Puts the list together for what is typed.
    pub(super) fn arrange(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let mut l = List::default();
        let typed = p.input.trim().to_string();
        let place = |id: &String| p.apps.iter().position(|a| a.0.id.eq_ignore_ascii_case(id));
        if typed.is_empty() {
            let pins: Vec<usize> = self.config.pins.iter().filter_map(place).collect();
            let recent: Vec<usize> = apps::recent().iter().filter_map(place).filter(|i| !pins.contains(i)).take(COLS).collect();
            for (title, some) in [("Pinned", pins), ("Recent", recent)] {
                if !some.is_empty() {
                    l.head(p.words.t(title));
                    l.grid(some.into_iter());
                }
            }
            l.head(p.words.t("All apps"));
            l.grid(0..p.apps.len());
            p.list = l;
            return;
        }
        let (only, text) = find::only(&typed, &p.words);
        let text = text.to_string();
        let mut apps: Vec<(i32, What)> = vec![];
        if matches!(only, Only::All | Only::Apps) {
            apps = p.apps.iter().enumerate().filter_map(|(i, a)| Some((if text.is_empty() { 0 } else { find::score(&text, &a.0.name).max(find::score(&text, &a.0.id).map(|s| s / 2))? }, What::App(i)))).collect();
        }
        let mut pages: Vec<(i32, What)> = vec![];
        if only == Only::All {
            pages = settings::PAGES.iter().filter(|g| settings::shown(g.0)).filter_map(|g| Some((find::score(&text, p.words.t(g.1)).max(find::score(&text, g.1))? - 60, What::Page(g.0, g.1, g.2)))).collect();
            pages.sort_by_key(|r| -r.0);
            pages.truncate(4);
        }
        apps.sort_by_key(|r| -r.0);
        apps.truncate(if only == Only::All { 5 } else { 30 });
        let comma = p.words.t(".") == ",";
        let sum = (only == Only::All).then(|| calc::eval(&text, comma)).flatten().map(|v| calc::show(v, comma));
        let address = (only == Only::All).then(|| find::shortcut(&typed).map(|(n, a)| (n.to_string(), a)).or_else(|| find::as_url(&typed).map(|a| (typed.clone(), a)))).flatten();
        if let Some(v) = sum {
            l.head(p.words.t("Result"));
            l.line(What::Sum(v), 64.0);
        } else if let Some((name, a)) = &address {
            l.head(p.words.t("Web"));
            l.line(What::Web(name.clone(), a.clone()), LINE);
        } else {
            let first = |v: &[(i32, What)]| v.first().map_or(i32::MIN, |r| r.0);
            let from = if first(&apps) >= first(&pages) { &mut apps } else { &mut pages };
            if !from.is_empty() && only == Only::All {
                l.head(p.words.t("Top hit"));
                l.line(from.remove(0).1, 72.0);
            }
        }
        for (title, some) in [("Apps", apps), ("Settings", pages)] {
            if !some.is_empty() {
                l.head(p.words.t(title));
                some.into_iter().for_each(|r| l.line(r.1, LINE));
            }
        }
        if only != Only::Apps && (text.chars().count() > 1 || only != Only::All) {
            let hits = find::best(&p.things, &text, &only, if only == Only::All { 6 } else { 40 });
            if !hits.is_empty() {
                l.head(p.words.t("Files"));
                hits.into_iter().for_each(|i| l.line(What::File(p.things[i].clone()), LINE));
            }
        }
        if only == Only::All && address.is_none() && p.browser {
            l.head(p.words.t("Web"));
            l.line(What::Web(p.words.t("Search the web for “{n}”").replace("{n}", &text), format!("https://www.google.com/search?q={}", find::encode(&text))), LINE);
        }
        p.list = l;
    }

    /// The typed text changed.
    pub(super) fn typed(&mut self) {
        let Some(p) = &mut self.panel else { return };
        if p.finder.is_none() && !p.looked && p.input.trim().chars().count() > 1 {
            p.finder = std::env::var_os("HOME").map(|h| find::things(PathBuf::from(h)));
            p.looked = true;
            p.browser = opener("x-scheme-handler/https", &self.config.language).is_some();
        }
        p.pick = 0;
        p.scroll.to(0.0);
        self.arrange();
    }

    /// Files that were found in the meantime. Returns whether the walk goes on.
    pub(super) fn found_more(&mut self) -> bool {
        let Some(p) = &mut self.panel else { return false };
        let Some(rx) = &p.finder else { return false };
        let before = p.things.len();
        let on = loop {
            match rx.try_recv() {
                Ok(v) => p.things.extend(v),
                Err(TryRecvError::Empty) => break true,
                Err(TryRecvError::Disconnected) => break false,
            }
        };
        if !on {
            p.finder = None;
        }
        if p.things.len() != before {
            // the choice stays on what it was on
            let old = p.list.rows.get(p.pick).map(|r| r.what.clone());
            self.arrange();
            if let Some(p) = &mut self.panel {
                p.pick = old.and_then(|o| p.list.rows.iter().position(|r| r.what == o)).unwrap_or(0);
            }
            self.dirty = true;
        }
        on
    }

    pub(super) fn choose(&mut self, n: usize) {
        let Some(p) = &mut self.panel else { return };
        let Some(what) = p.list.rows.get(n).map(|r| r.what.clone()) else { return };
        match what {
            What::App(i) => sleep::start(&p.apps[i].0, None),
            // go on calculating with it
            What::Sum(v) => {
                p.input = v;
                return self.typed();
            }
            What::Page(id, ..) => self.own(&["settings", id]),
            What::File(t) => {
                let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(&*t.path);
                let app = if t.folder { None } else { files::opener(&path, &apps::with_types(&self.config.language)) };
                match app {
                    Some(a) => sleep::start(&a, Some(path.to_string_lossy().into_owned())),
                    // the folder itself, or the one with a file that nothing opens
                    None => self.own(&["files", &if t.folder { path.clone() } else { path.parent().map(PathBuf::from).unwrap_or_default() }.to_string_lossy()]),
                }
            }
            What::Web(_, address) => {
                if let Some(a) = opener("x-scheme-handler/https", &self.config.language) {
                    sleep::start(&a, Some(address));
                }
            }
        }
        self.close_panel();
    }

    /// Up, down, left and right.
    pub(super) fn walk(&mut self, sym: Keysym) {
        let Some(p) = &mut self.panel else { return };
        let last = p.list.rows.len().saturating_sub(1);
        p.pick = match sym {
            Keysym::Left => p.pick.saturating_sub(1),
            Keysym::Right => (p.pick + 1).min(last),
            Keysym::Up => p.list.next(p.pick, false),
            _ => p.list.next(p.pick, true),
        };
        p.hover = None;
        p.follow = true;
    }

    pub(super) fn menu(&mut self, cv: &mut Canvas, s: f32, from: Rect, bottom: f32, show: f32) {
        let Some(p) = &mut self.panel else { return };
        let room = bottom / s - 24.0 - (24.0 + 52.0 + 16.0 + 16.0 + 40.0 + 20.0);
        // while searching the height stays, so that the field does not jump at every letter
        let grid = if p.input.is_empty() { p.list.tall } else { p.seen }.clamp(CELL, room.min(600.0));
        p.seen = grid;
        let full = (24.0 + 52.0 + 16.0 + grid + 16.0 + 40.0 + 20.0) * s;
        if p.height.x == 0.0 {
            p.height.jump(full);
        }
        p.height.to(full);
        let most = ((p.list.tall - grid) * s).max(0.0);
        if std::mem::take(&mut p.follow)
            && let Some(r) = p.list.rows.get(p.pick)
        {
            // the first line shows its heading too
            let top = if p.pick < COLS { 0.0 } else { r.at.y };
            let to = p.scroll.target.clamp(((r.at.y + r.at.h - grid) * s).max(0.0), (top * s).max(0.0));
            p.scroll.to(to);
        }
        let to = p.scroll.target.clamp(0.0, most);
        p.scroll.to(to);
        let (scroll, tall, pick) = (p.scroll.x, p.height.x, p.pick);
        let grow = |a: f32, b: f32| a + (b - a) * show;
        let card = Rect::new(from.x, bottom - grow(BAR * s, tall), grow(from.w, MENU_W * s), grow(BAR * s, tall));
        p.cards.push(card);
        cv.alpha = (show * 2.0).min(1.0);
        cv.glass(card, 32.0 * s, s);
        cv.alpha = (show * 1.6 - 0.6).max(0.0);
        let whole = cv.clip;
        cv.clip = card.cut(whole);
        let (x, y, w) = (card.x + 24.0 * s, bottom - tall + 24.0 * s, WIDE * s);
        // search
        cv.round(Rect::new(x, y, w, 52.0 * s), 26.0 * s, Color::PALE.alpha(0.6));
        self.ink.icon(cv, icons::SEARCH, 21.0 * s, x + 19.0 * s, y + 15.5 * s, Color::SOFT);
        let Some(p) = &self.panel else { return };
        let (text, hint, none) = (p.input.clone(), p.words.t("Search apps, files and settings").to_string(), p.finder.is_some());
        let (tx, mid) = (x + 54.0 * s, y + 26.0 * s);
        if text.is_empty() {
            self.ink.text(cv, &hint, Weight::Regular, 17.0 * s, tx, mid, Color::SOFT);
        } else {
            let end = self.ink.text(cv, &text, Weight::Medium, 18.0 * s, tx, mid, Color::TEXT);
            cv.round(Rect::new(tx + end + 2.0 * s, mid - 11.0 * s, 2.0 * s, 22.0 * s), s, Color::ACCENT);
        }
        // the list
        let area = Rect::new(x - 8.0 * s, y + 68.0 * s, w + 16.0 * s, grid * s);
        let inner = cv.clip;
        cv.clip = area.cut(inner);
        let list = self.panel.as_mut().map(|p| std::mem::take(&mut p.list)).unwrap_or_default();
        if list.rows.is_empty() && !none {
            let t = self.lang.nothing.clone();
            self.ink.text(cv, &t, Weight::Regular, 17.0 * s, x + 8.0 * s, area.y + 30.0 * s, Color::SOFT);
        }
        for (t, at) in &list.heads {
            self.ink.text(cv, t, Weight::Semi, 14.0 * s, x + 8.0 * s, area.y + (at + 16.0) * s - scroll, Color::SOFT);
        }
        for (n, r) in list.rows.iter().enumerate() {
            let at = Rect::new(x + r.at.x * s, area.y + r.at.y * s - scroll, r.at.w * s, r.at.h * s);
            if at.y + at.h < area.y || at.y > area.y + area.h {
                continue;
            }
            let over = self.hit(at, cv.clip, Act::Choose(n));
            if over || n == pick {
                cv.round(at, 18.0 * s, Color::PALE.alpha(if over { 0.8 } else { 0.55 }));
            }
            if r.grid { self.cell(cv, s, &r.what, at) } else { self.found(cv, s, &r.what, at, n == pick) }
        }
        // how far down the list is
        if most > 1.0 {
            let h = (grid * s * grid / list.tall).max(28.0 * s);
            cv.round(Rect::new(area.x + area.w - 4.0 * s, area.y + (area.h - h) * (scroll / most).clamp(0.0, 1.0), 3.0 * s, h), 1.5 * s, Color::PALE);
        }
        if let Some(p) = &mut self.panel {
            p.list = list;
        }
        cv.clip = inner;
        self.last_line(cv, s, x, w, bottom - 60.0 * s);
        cv.clip = whole;
    }

    /// The user on the left, power on the right.
    fn last_line(&mut self, cv: &mut Canvas, s: f32, x: f32, w: f32, fy: f32) {
        let Some(p) = &self.panel else { return };
        let (open, user) = (p.power, p.user.clone());
        let mid = fy + 20.0 * s;
        match self.confirm_text().filter(|_| open) {
            Some(t) => drop(self.ink.text(cv, &t, Weight::Medium, 16.0 * s, x + 4.0 * s, mid, Color::ACCENT)),
            None if user.is_empty() => {}
            None => {
                let letter: String = user.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                cv.round(Rect::new(x, fy + 2.0 * s, 36.0 * s, 36.0 * s), 18.0 * s, Color::ACCENT);
                let lw = self.ink.width(&letter, Weight::Semi, 17.0 * s);
                self.ink.text(cv, &letter, Weight::Semi, 17.0 * s, x + 18.0 * s - lw / 2.0, mid, Color::DARK);
                let name = self.ink.fit(&user, Weight::Medium, 16.0 * s, 300.0 * s);
                self.ink.text(cv, &name, Weight::Medium, 16.0 * s, x + 48.0 * s, mid, Color::TEXT);
            }
        }
        let mut pen = x + w - 40.0 * s;
        let more = [(icons::RESTART, Act::Restart), (icons::MOON, Act::Sleep), (icons::LOCK, Act::Lock)];
        let settings = [(icons::SLIDERS, Act::Settings)];
        for (i, a) in std::iter::once((icons::POWER, Act::PowerMenu)).chain(if open { more.to_vec() } else { settings.to_vec() }) {
            let (r, on) = (Rect::new(pen, fy, 40.0 * s, 40.0 * s), open && a == Act::PowerMenu);
            let over = self.hit(r, cv.clip, a);
            cv.round(r, 20.0 * s, Color::PALE.alpha(if over || on { 1.1 } else { 0.5 }));
            self.ink.icon(cv, i, 20.0 * s, r.x + 10.0 * s, r.y + 10.0 * s, if on { Color::ACCENT } else { Color::TEXT });
            pen -= 48.0 * s;
        }
    }

    fn cell(&mut self, cv: &mut Canvas, s: f32, what: &What, at: Rect) {
        let What::App(i) = *what else { return };
        let side = (56.0 * s).round();
        self.app_tile(cv, s, i, 0, Rect::new(at.x + (at.w - side) / 2.0, at.y + 14.0 * s, side, side));
        let Some(name) = self.panel.as_ref().map(|p| p.apps[i].0.name.clone()) else { return };
        let name = self.ink.fit(&name, Weight::Medium, 15.0 * s, at.w - 8.0 * s);
        let tw = self.ink.width(&name, Weight::Medium, 15.0 * s);
        self.ink.text(cv, &name, Weight::Medium, 15.0 * s, at.x + (at.w - tw) / 2.0, at.y + 90.0 * s, Color::TEXT);
    }

    /// One line of the results.
    fn found(&mut self, cv: &mut Canvas, s: f32, what: &What, at: Rect, pick: bool) {
        let mid = at.y + at.h / 2.0;
        let side = (36.0 * s).round();
        let tile = Rect::new(at.x + 12.0 * s, (mid - side / 2.0).round(), side, side);
        let Some(p) = &self.panel else { return };
        let (title, about, icon) = match what {
            What::App(i) => (p.apps[*i].0.name.clone(), p.words.t("App").to_string(), None),
            What::Sum(v) => (format!("= {v}"), String::new(), Some(icons::CALCULATOR)),
            What::Page(_, t, i) => (p.words.t(t).to_string(), p.words.t("Settings").to_string(), Some(*i)),
            What::File(t) => (t.name().to_string(), t.path.rsplit_once('/').map_or(String::new(), |d| d.0.replace('/', " › ")), Some(files::sign(t.name(), t.folder))),
            What::Web(t, _) => (t.clone(), String::new(), Some(icons::GLOBE)),
        };
        match (icon, what) {
            (None, What::App(i)) => self.app_tile(cv, s, *i, 1, tile),
            (Some(i), _) => {
                cv.round(tile, 11.0 * s, Color::PALE.alpha(0.7));
                self.ink.icon(cv, i, 20.0 * s, tile.x + 8.0 * s, tile.y + 8.0 * s, Color::TEXT);
            }
            _ => {}
        }
        let (x, mut edge) = (at.x + 62.0 * s, at.x + at.w - 14.0 * s);
        if pick {
            self.ink.icon(cv, icons::ENTER, 17.0 * s, edge - 17.0 * s, mid - 8.5 * s, Color::SOFT);
        }
        edge -= 28.0 * s;
        let size = if matches!(what, What::Sum(_)) { 24.0 } else { 17.0 };
        let up = if about.is_empty() { 0.0 } else { 9.0 * s };
        let title = self.ink.fit(&title, Weight::Semi, size * s, edge - x);
        self.ink.text(cv, &title, Weight::Semi, size * s, x, mid - up, Color::TEXT);
        let about = self.ink.fit(&about, Weight::Regular, 13.5 * s, edge - x);
        self.ink.text(cv, &about, Weight::Regular, 13.5 * s, x, mid + 11.0 * s, Color::SOFT);
    }

    /// The picture of an app, in one of two sizes: for the grid and for a line.
    fn app_tile(&mut self, cv: &mut Canvas, s: f32, i: usize, size: usize, r: Rect) {
        let Some(Panel { apps, .. }) = &mut self.panel else { return };
        let (app, icon) = &mut apps[i];
        let own = icons::own(&app.id);
        let icon = icon[size].get_or_insert_with(|| if own.is_some() { None } else { apps::icon_png(&app.icon).and_then(|b| Image::from_png(&b, r.w as i32, false)) });
        if let Some(i) = icon {
            return cv.image(i, r.x, r.y, 1.0);
        }
        cv.round(r, r.w * 0.28, own.map_or(Color(52, 73, 79, 1.0), |o| o.1));
        if let Some((path, _)) = own {
            let k = r.w * 0.53;
            return self.ink.icon(cv, path, k, r.x + (r.w - k) / 2.0, r.y + (r.w - k) / 2.0, Color::TEXT);
        }
        let _ = s;
        let letter: String = app.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let w = self.ink.width(&letter, Weight::Semi, r.w * 0.47);
        self.ink.text(cv, &letter, Weight::Semi, r.w * 0.47, r.x + (r.w - w) / 2.0, r.y + r.h / 2.0, Color::TEXT);
    }
}

fn opener(kind: &str, lang: &str) -> Option<apps::App> {
    apps::with_types(lang).into_iter().find(|a| a.1.split(';').any(|m| m == kind)).map(|a| a.0)
}

/// The user's full name, or the one to log in with.
pub fn user() -> String {
    // SAFETY: a plain system call.
    let id = unsafe { libc::getuid() }.to_string();
    let all = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let full = all.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|l| l.get(2) == Some(&id.as_str()));
    let name = |l: &Vec<&str>| Some(l.get(4)?.split(',').next()?.trim().to_string()).filter(|n| !n.is_empty()).or_else(|| Some(l[0].to_string()));
    full.as_ref().and_then(name).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_through_the_list() {
        let mut l = List::default();
        l.head("Pinned");
        l.grid(0..7);
        l.head("Files");
        l.line(What::Sum("1".into()), LINE);
        // straight down where there is something, to the nearest where there is not
        assert_eq!((l.next(1, true), l.next(4, true), l.next(6, true), l.next(7, true)), (6, 6, 7, 7));
        assert_eq!((l.next(7, false), l.next(6, false), l.next(0, false)), (6, 1, 0));
        assert_eq!(List::default().next(3, true), 0);
    }
}
