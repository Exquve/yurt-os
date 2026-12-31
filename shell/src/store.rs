//! "Get apps": well-known programs and the search on Flathub, as cards with their logos. A click opens the page of an app
//! with pictures and a description. Our own list is added and removed by the same helper as modules.
use crate::{apps, config::Config, draw::{Color, Image, Photo, Rect, Weight}, flathub, icons, lang::Lang, modules::{self, Module, State}, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake}};
use std::{collections::HashMap, sync::mpsc::{Receiver, Sender, channel}, time::{Duration, Instant}};

#[derive(Clone, PartialEq)]
pub enum Act {
    Change(String, bool),
    /// Removing happens in Settings, where all its files are shown
    Remove(String),
    Open(String),
    Start(String),
    Back,
    /// Which apps are shown
    Kind(usize),
    /// The row of pictures moves to this one
    Pic(usize),
    /// One picture in the whole window
    Large(usize),
    Small,
}

enum News {
    Change(String, State),
    /// The typed words and what Flathub knows
    Found(String, Option<Vec<Module>>),
    Popular(Vec<Module>),
    Size(String, Option<u32>),
    Icons,
    Hero(Photo),
    Page(String, Option<flathub::Page>),
    Shot(String, usize, Option<Photo>),
    Large(String, usize, Option<Photo>),
}

/// How long nobody types before the words go to Flathub
const PAUSE: Duration = Duration::from_millis(700);
const FRAME: Duration = Duration::from_millis(16);
const SIDE: f32 = 28.0;
const TOP: f32 = 72.0;
const HERO: f32 = 208.0;
const SHOT: f32 = 290.0;
/// Behind pictures with see-through parts
const GROUND: Color = Color(30, 49, 55, 1.0);

/// The page of one app
struct Page {
    app: Module,
    facts: Option<Option<flathub::Page>>,
    /// Outer nothing: still on its way
    shots: Vec<Option<Option<Photo>>>,
    first: usize,
    at: f32,
    slides: bool,
    large: Option<(usize, Option<Photo>)>,
    /// The description, broken into lines for a width
    lines: (f32, Vec<(bool, String)>),
    size: Option<Option<u32>>,
    /// Where the list stood
    from: f32,
}

impl Page {
    /// MB on the disk, 0 when nobody knows. What an app from Flathub needs depends on what is there already.
    fn weight(&self) -> u32 {
        self.size.flatten().unwrap_or(if self.app.flathub.is_some() && !self.app.here { 0 } else { self.app.disk })
    }
}

pub struct Store {
    all: Vec<Module>,
    popular: Vec<Module>,
    input: String,
    kind: usize,
    change: Option<(String, State)>,
    /// The app Settings was opened for
    leaving: Option<String>,
    news: (Sender<News>, Receiver<News>),
    typed: Option<Instant>,
    found: Vec<Module>,
    search: Search,
    page: Option<Page>,
    /// Logos in the sizes that were drawn; nothing where there is none
    logos: HashMap<(String, i32), Option<Image>>,
    hero: Option<(String, Option<Photo>)>,
    asked: bool,
    lang: String,
    moves: bool,
}

#[derive(PartialEq)]
enum Search {
    No,
    Runs,
    Done,
    Failed,
}

/// Our own list, then what else was installed from Flathub.
fn all() -> Vec<Module> {
    let mut v = modules::apps();
    let more = flathub::installed(&Config::load().language).into_iter().filter(|f| !v.iter().any(|m| m.flathub.as_ref() == Some(&f.id))).map(row).collect::<Vec<_>>();
    v.extend(more);
    v
}
fn row(f: flathub::Found) -> Module {
    let here = flathub::here(&f.id);
    let id = Some(f.id.clone());
    Module { id: f.id, name: f.name, about: f.about, inside: f.checked.then(String::new), group: "From Flathub".into(), credits: String::new(), disk: 0, here, flathub: id.clone(), looks: id.clone(), opens: id }
}
fn logos_of(all: &[Module]) -> Vec<String> {
    all.iter().filter_map(|m| m.looks.clone()).collect()
}

impl Store {
    pub fn new(_: &Wake, _: &Lang) -> Self {
        let (all, config) = (all(), Config::load());
        // another of the well-known ones every day
        let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as usize;
        let new: Vec<&Module> = all.iter().filter(|m| !m.here && m.looks.is_some() && m.group != "Tools").collect();
        // steps of 7 mix the kinds
        let hero = (!new.is_empty()).then(|| (new[day * 7 % new.len()].id.clone(), None));
        Store {
            all, popular: vec![], input: String::new(), kind: 0, change: None, leaving: None, news: channel(), typed: None, found: vec![], search: Search::No, page: None,
            logos: HashMap::new(), hero, asked: false, moves: !config.reduced_motion, lang: config.language,
        }
    }
    /// Runs something slow beside the window.
    fn beside(&self, cx: &Cx, f: impl FnOnce(&dyn Fn(News)) + Send + 'static) {
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        std::thread::spawn(move || f(&|n| {
            let _ = tx.send(n);
            wake.now();
        }));
    }
    fn get(&self, id: &str) -> Option<&Module> {
        self.all.iter().chain(&self.found).chain(&self.popular).chain(self.page.as_ref().map(|p| &p.app)).find(|m| m.id == id)
    }
    fn working(&self) -> bool {
        matches!(self.change, Some((_, State::Working(_))))
    }
    /// Something was added or removed.
    fn refresh(&mut self) {
        self.all = all();
        self.found.iter_mut().chain(&mut self.popular).for_each(|f| f.here = flathub::here(&f.id));
        if let Some(p) = &mut self.page {
            p.app.here = self.all.iter().chain(&self.found).chain(&self.popular).find(|m| m.id == p.app.id).is_some_and(|m| m.here);
        }
    }
    /// Logos, the picture of the day and what is popular; once, when the window is there.
    fn first(&mut self, cx: &Cx) {
        self.asked = true;
        let own = logos_of(&self.all);
        let (lang, scale) = (self.lang.clone(), cx.scale);
        let hero = self.hero.as_ref().and_then(|h| self.get(&h.0)?.looks.clone());
        self.beside(cx, move |tell| {
            for part in own.chunks(10) {
                flathub::icons(part);
                tell(News::Icons);
            }
            if let Some(p) = flathub::popular() {
                let p: Vec<Module> = p.into_iter().map(row).collect();
                let more = logos_of(&p);
                tell(News::Popular(p));
                flathub::icons(&more);
                tell(News::Icons);
            }
            flathub::tidy();
        });
        self.beside(cx, move |tell| {
            let size = ((400.0 * scale) as i32, (HERO * scale) as i32);
            let photo = hero.and_then(|h| flathub::page(&h, &lang)).and_then(|p| flathub::shot(p.shots.first()?, size, true, GROUND));
            if let Some(p) = photo {
                tell(News::Hero(p));
            }
        });
    }
    fn open(&mut self, id: &str, cx: &mut Cx) {
        let Some(app) = self.get(id).cloned() else { return };
        let from = self.page.as_ref().map_or(*cx.scroll, |p| p.from);
        *cx.scroll = 0.0;
        let (looks, lang, scale, name) = (app.looks.clone(), self.lang.clone(), cx.scale, app.id.clone());
        let weigh = app.flathub.clone().filter(|_| !app.here);
        self.page = Some(Page { facts: looks.is_none().then_some(None), size: weigh.is_none().then_some(None), app, shots: vec![], first: 0, at: 0.0, slides: false, large: None, lines: (0.0, vec![]), from });
        if let Some(f) = weigh {
            let id = name.clone();
            self.beside(cx, move |tell| tell(News::Size(id, flathub::size(&f))));
        }
        let (Some(looks), flat) = (looks, self.page.as_ref().is_some_and(|p| p.app.flathub.is_some())) else { return };
        self.beside(cx, move |tell| {
            let mut page = flathub::page(&looks, &lang);
            // notes about Flathub's own package do not fit the one from Debian
            if let Some(p) = page.as_mut().filter(|_| !flat) {
                p.about.retain(|(_, t)| !t.to_lowercase().contains("flatpak"));
            }
            let shots = page.as_ref().map(|p| p.shots.clone()).unwrap_or_default();
            tell(News::Page(name.clone(), page));
            for (i, s) in shots.iter().enumerate() {
                tell(News::Shot(name.clone(), i, flathub::shot(s, ((620.0 * scale) as i32, (SHOT * scale) as i32), false, GROUND)));
            }
        });
    }
    fn large(&mut self, i: usize, cx: &Cx) {
        let Some(p) = &mut self.page else { return };
        let Some(sizes) = p.facts.as_ref().and_then(|f| f.as_ref()?.shots.get(i)).cloned() else { return };
        p.large = Some((i, None));
        let (id, h) = (p.app.id.clone(), cx.height - 2.0 * TOP * cx.scale);
        // the window is wider than high; what is too wide is made smaller when drawn
        let size = ((h * 1.55) as i32, h as i32);
        self.beside(cx, move |tell| tell(News::Large(id, i, flathub::shot(&sizes, size, false, GROUND))));
    }

    fn logo(&mut self, ui: &mut Ui<Act>, m: &Module, r: Rect) {
        let clip = ui.cv.clip;
        if (r.y + r.h) * ui.s < clip.y || r.y * ui.s > clip.y + clip.h {
            return;
        }
        let size = (r.w * ui.s) as i32;
        let i = self.logos.entry((m.id.clone(), size)).or_insert_with(|| {
            let png = m.looks.as_ref().and_then(|l| flathub::icon(l)).or_else(|| apps::icon_png(&apps::find(m.opens.as_ref()?, "en")?.icon));
            Image::from_png(&png?, size, false)
        });
        match i {
            Some(i) => ui.cv.image(i, r.x * ui.s, r.y * ui.s, 1.0),
            None if m.opens.as_deref().and_then(icons::own).is_some() => {
                if let Some((i, c)) = m.opens.as_deref().and_then(icons::own) {
                    ui.tile(i, r, c);
                }
            }
            None => {
                ui.round(r, r.w * 0.24, Color(52, 73, 79, 1.0));
                let letter: String = m.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                ui.centre(&letter, Weight::Semi, r.w * 0.45, r, Color::TEXT);
            }
        }
    }

    /// What stands under the name: the description, or how far a change is.
    fn about(&self, l: &Lang, m: &Module) -> String {
        match self.change.as_ref().filter(|c| c.0 == m.id).map(|c| &c.1) {
            Some(State::Working(n)) => format!("{} {}", l.t(if m.here { "Removing…" } else { "Adding…" }), l.percent(*n)),
            Some(State::Failed(why)) if why == "internet" => l.t("No internet connection").into(),
            Some(State::Failed(_)) => l.t("This could not be changed").into(),
            _ => l.t(&m.about).to_string(),
        }
    }
    fn progress(&self, m: &Module) -> Option<u32> {
        match &self.change {
            Some((id, State::Working(n))) if *id == m.id => Some((*n).min(100)),
            _ => None,
        }
    }
    /// "Add" or "Open", ending at `right`.
    /// The small button at the right of a card. Returns how wide it is.
    fn pill(&self, ui: &mut Ui<Act>, m: &Module, right: f32, mid: f32) -> f32 {
        let l = ui.lang;
        if let Some(n) = self.progress(m) {
            let r = Rect::new(right - 64.0, mid - 2.0, 64.0, 4.0);
            ui.round(r, 2.0, Color::PALE);
            ui.round(Rect { w: 0.64 * n as f32, ..r }, 2.0, Color::ACCENT);
            return r.w;
        }
        let (t, a) = match () {
            _ if m.here && m.opens.is_some() => ("Open", Act::Start(m.id.clone())),
            _ if m.here => return 0.0,
            // how large it is stands on its page
            _ if m.flathub.is_some() || self.working() => ("Add", Act::Open(m.id.clone())),
            _ => ("Add", Act::Change(m.id.clone(), true)),
        };
        let w = ui.width(l.t(t), Weight::Semi, 14.0) + 32.0;
        let r = Rect::new(right - w, mid - 16.0, w, 32.0);
        let over = ui.hit(r, a);
        ui.round(r, 16.0, Color::TEXT.alpha(if over { 0.24 } else { 0.13 }));
        ui.centre(l.t(t), Weight::Semi, 14.0, r, if m.here { Color::TEXT } else { Color::ACCENT });
        w
    }

    fn card(&mut self, ui: &mut Ui<Act>, m: &Module, r: Rect) {
        let l = ui.lang;
        let over = ui.hit(r, Act::Open(m.id.clone()));
        ui.round(r, 22.0, if over { Color::TEXT.alpha(0.13) } else { CARD });
        self.logo(ui, m, Rect::new(r.x + 14.0, r.y + 14.0, 56.0, 56.0));
        let pill = self.pill(ui, m, r.x + r.w - 14.0, r.y + r.h / 2.0);
        let room = r.w - 84.0 - 24.0 - pill;
        let name = ui.fit(l.t(&m.name), Weight::Semi, 16.0, room);
        let mut about = ui.lines(&self.about(l, m), 13.5, room);
        if about.len() > 2 {
            // the rest stands on its page
            let rest = about.split_off(1).join(" ");
            about.push(ui.fit(&rest, Weight::Regular, 13.5, room));
        }
        let up = if about.len() > 1 { 8.0 } else { 0.0 };
        ui.text(&name, Weight::Semi, 16.0, r.x + 84.0, r.y + 31.0 - up, Color::TEXT);
        for (i, t) in about.iter().enumerate() {
            ui.text(t, Weight::Regular, 13.5, r.x + 84.0, r.y + 53.0 - up + i as f32 * 18.0, Color::SOFT);
        }
    }

    /// Cards beside and below each other. Returns where the next thing goes.
    fn cards(&mut self, ui: &mut Ui<Act>, title: &str, apps: &[Module], mut y: f32) -> f32 {
        if apps.is_empty() {
            return y;
        }
        if !title.is_empty() {
            ui.text(ui.lang.t(title), Weight::Semi, 19.0, SIDE + 4.0, y + 14.0, Color::TEXT);
            y += 40.0;
        }
        let (full, gap) = (ui.w - 2.0 * SIDE, 12.0);
        let n = ((full + gap) / 300.0).floor().max(1.0);
        let w = (full + gap) / n - gap;
        for (i, m) in apps.iter().enumerate() {
            let (col, line) = ((i % n as usize) as f32, (i / n as usize) as f32);
            self.card(ui, m, Rect::new(SIDE + col * (w + gap), y + line * 96.0, w, 84.0));
        }
        y + (apps.len() as f32 / n).ceil() * 96.0 + 14.0
    }

    fn today(&mut self, ui: &mut Ui<Act>, y: f32) -> f32 {
        let Some((id, photo)) = self.hero.take() else { return y };
        let Some(m) = self.get(&id).cloned() else { return y };
        let l = ui.lang;
        let r = Rect::new(SIDE, y, ui.w - 2.0 * SIDE, HERO);
        let over = ui.hit(r, Act::Open(id.clone()));
        ui.round(r, 26.0, if over { Color::TEXT.alpha(0.13) } else { CARD });
        let mut room = r.w - 56.0;
        if let Some(p) = &photo {
            let w = p.w as f32 / ui.s;
            if r.w - w > 380.0 {
                ui.photo(p, Rect::new(r.x + r.w - w, r.y, w, HERO), 26.0);
                room -= w;
            }
        }
        ui.text(l.t("App of the day"), Weight::Semi, 14.0, r.x + 28.0, r.y + 32.0, Color::ACCENT);
        self.logo(ui, &m, Rect::new(r.x + 28.0, r.y + 54.0, 72.0, 72.0));
        let name = ui.fit(l.t(&m.name), Weight::Semi, 26.0, room - 92.0);
        ui.text(&name, Weight::Semi, 26.0, r.x + 118.0, r.y + 78.0, Color::TEXT);
        let kind = ui.fit(l.t(&m.group), Weight::Regular, 15.0, room - 92.0);
        ui.text(&kind, Weight::Regular, 15.0, r.x + 118.0, r.y + 106.0, Color::SOFT);
        let about = self.about(l, &m);
        let about = ui.fit(&about, Weight::Regular, 15.0, room - 110.0);
        ui.text(&about, Weight::Regular, 15.0, r.x + 28.0, r.y + 164.0, Color::SOFT);
        self.pill(ui, &m, r.x + 28.0 + room, r.y + 164.0);
        self.hero = Some((id, photo));
        y + HERO + 24.0
    }

    fn list(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        let mut y = TOP + 12.0 - ui.scroll / ui.s;
        let words = self.input.trim().to_string();
        let foot;
        if words.is_empty() {
            let mut groups: Vec<String> = vec![];
            for m in &self.all {
                if !groups.contains(&m.group) && m.group != "From Flathub" {
                    groups.push(m.group.clone());
                }
            }
            // the kinds, and at the end what is installed
            let names: Vec<String> = std::iter::once("All apps".to_string()).chain(groups.iter().cloned()).chain(["Installed".to_string()]).collect();
            self.kind = self.kind.min(names.len() - 1);
            let mut x = SIDE;
            for (i, n) in names.iter().enumerate() {
                let w = ui.width(l.t(n), Weight::Semi, 14.5) + 30.0;
                if x + w > ui.w - SIDE {
                    x = SIDE;
                    y += 42.0;
                }
                let r = Rect::new(x, y, w, 34.0);
                let over = ui.hit(r, Act::Kind(i));
                let on = i == self.kind;
                ui.round(r, 17.0, if on { Color::ACCENT } else { Color::TEXT.alpha(if over { 0.16 } else { 0.08 }) });
                ui.centre(l.t(n), Weight::Semi, 14.5, r, if on { DARK } else { Color::SOFT });
                x += w + 8.0;
            }
            y += 54.0;
            let all = self.all.clone();
            if self.kind == 0 {
                y = self.today(ui, y);
                let known: Vec<Module> = self.popular.iter().filter(|p| !all.iter().any(|m| m.looks == p.looks)).take(12).cloned().collect();
                for g in &groups {
                    let these: Vec<Module> = all.iter().filter(|m| m.group == *g).cloned().collect();
                    y = self.cards(ui, g, &these, y);
                }
                y = self.cards(ui, "Popular on Flathub", &known, y);
            } else {
                let last = self.kind == names.len() - 1;
                let these: Vec<Module> = all.iter().filter(|m| if last { m.here } else { m.group == names[self.kind] }).cloned().collect();
                y = self.cards(ui, "", &these, y);
                if these.is_empty() {
                    ui.text(l.t("Nothing installed from here yet"), Weight::Medium, 15.0, SIDE + 4.0, y + 12.0, Color::SOFT);
                    y += 34.0;
                }
            }
            foot = "Type a name to find more apps on Flathub";
        } else {
            let own: Vec<Module> = self.all.iter().filter(|m| fits(l, m, &words)).cloned().collect();
            // an app of our own list is not offered twice
            let more: Vec<Module> = self.found.iter().filter(|f| !self.all.iter().any(|m| m.looks == f.looks || m.name.eq_ignore_ascii_case(&f.name))).cloned().collect();
            y = self.cards(ui, "", &own, y);
            y = self.cards(ui, "From Flathub", &more, y);
            foot = match self.search {
                _ if self.typed.is_some() && words.chars().count() > 1 => "Searching on Flathub…",
                Search::Runs => "Searching on Flathub…",
                Search::Failed => "Flathub cannot be reached",
                _ if own.is_empty() && more.is_empty() => "Nothing found",
                _ => "",
            };
        }
        ui.text(l.t(foot), Weight::Medium, 15.0, SIDE + 4.0, y + 12.0, Color::SOFT);
        ui.deepest = (y + 36.0 + ui.scroll / ui.s - (ui.h - 20.0)) * ui.s;
    }

    /// Adding, opening and removing on the page. Starts at `x`.
    fn buttons(&self, ui: &mut Ui<Act>, p: &Page, mut x: f32, y: f32) {
        let (l, m) = (ui.lang, &p.app);
        if let Some(n) = self.progress(m) {
            let r = Rect::new(x, y + 17.0, 240.0, 6.0);
            ui.round(r, 3.0, Color::PALE);
            ui.round(Rect { w: 2.4 * n as f32, ..r }, 3.0, Color::ACCENT);
            ui.text(&self.about(l, m), Weight::Medium, 15.0, x + 256.0, y + 20.0, Color::SOFT);
            return;
        }
        let mut strong = |ui: &mut Ui<Act>, t: &str, a: Option<Act>| {
            let r = Rect::new(x, y, ui.width(t, Weight::Semi, 16.0) + 48.0, 40.0);
            let live = a.is_some();
            let over = a.is_some_and(|a| ui.hit(r, a));
            ui.round(r, 20.0, if live { Color::ACCENT.alpha(if over { 0.88 } else { 1.0 }) } else { Color::TEXT.alpha(0.1) });
            ui.centre(t, Weight::Semi, 16.0, r, if live { DARK } else { Color::SOFT });
            x += r.w + 12.0;
        };
        if m.here {
            if m.opens.is_some() {
                strong(ui, l.t("Open"), Some(Act::Start(m.id.clone())));
            }
            if !self.working() {
                let w = ui.width(l.t("Remove"), Weight::Semi, 15.0) + 44.0;
                ui.button(l.t("Remove"), Rect::new(x, y, w, 40.0), Act::Remove(m.id.clone()));
                x += w + 12.0;
            }
        } else {
            match p.size {
                None => strong(ui, l.t("Looking up the size…"), None),
                _ => {
                    let mb = p.weight();
                    let t = if mb > 0 { l.tn("Add, {n} MB", mb) } else { l.t("Add").to_string() };
                    strong(ui, &t, (!self.working()).then(|| Act::Change(m.id.clone(), true)));
                }
            }
        }
        let bad = matches!(&self.change, Some((id, State::Failed(_))) if *id == m.id);
        if bad || (self.working() && !m.here) {
            let t = if bad { self.about(l, m) } else { l.t("Another app is being changed").to_string() };
            let t = ui.fit(&t, Weight::Medium, 15.0, ui.w - SIDE - x);
            ui.text(&t, Weight::Medium, 15.0, x + 4.0, y + 20.0, if bad { Color::ACCENT } else { Color::SOFT });
        }
    }

    fn sheet(&mut self, ui: &mut Ui<Act>, p: &mut Page) {
        let l = ui.lang;
        let (x, w) = (SIDE + 4.0, ui.w - 2.0 * SIDE - 8.0);
        let mut y = TOP + 16.0 - ui.scroll / ui.s;
        let facts = p.facts.as_ref().and_then(|f| f.as_ref());
        self.logo(ui, &p.app, Rect::new(x, y, 112.0, 112.0));
        let tx = x + 136.0;
        let name = ui.fit(l.t(&p.app.name), Weight::Semi, 30.0, w - 136.0);
        ui.text(&name, Weight::Semi, 30.0, tx, y + 16.0, Color::TEXT);
        let about = ui.fit(l.t(&p.app.about), Weight::Regular, 15.5, w - 136.0);
        ui.text(&about, Weight::Regular, 15.5, tx, y + 47.0, Color::SOFT);
        self.buttons(ui, p, tx, y + 72.0);
        y += 140.0;

        // a few facts beside each other
        let from = match (&p.app.flathub, p.app.id.as_str()) {
            (Some(_), _) => "Flathub",
            (_, "chrome") => "Google",
            _ => "Debian",
        };
        let mb = p.weight();
        let mut tiles = vec![("Comes from", from.to_string())];
        if let Some(f) = facts.filter(|f| !f.maker.is_empty()) {
            tiles.insert(0, ("Maker", f.maker.clone()));
        }
        if mb > 0 {
            tiles.push(("On the disk", format!("{mb} MB")));
        }
        if let Some(f) = facts {
            // Debian has a version of its own
            if p.app.flathub.is_some() && !f.version.is_empty() {
                tiles.push(("Version", f.version.clone()));
            }
            tiles.push(("Code", l.t(if f.free { "Open to everyone" } else { "Closed" }).into()));
        }
        let each = (w + 10.0) / tiles.len() as f32 - 10.0;
        for (i, (t, v)) in tiles.iter().enumerate() {
            let r = Rect::new(x + i as f32 * (each + 10.0), y, each, 62.0);
            ui.round(r, 18.0, CARD);
            ui.centre(l.t(t), Weight::Regular, 13.0, Rect::new(r.x + 8.0, r.y + 10.0, r.w - 16.0, 16.0), Color::SOFT);
            ui.centre(v, Weight::Semi, 15.0, Rect::new(r.x + 8.0, r.y + 32.0, r.w - 16.0, 18.0), Color::TEXT);
        }
        y += 84.0;

        // pictures
        let sizes: Vec<f32> = p.shots.iter().map(|s| match s {
            Some(Some(s)) => s.w as f32 / ui.s,
            None => SHOT * 1.5,
            Some(None) => 0.0,
        }).collect();
        if p.facts.is_none() || sizes.iter().any(|s| *s > 0.0) {
            if p.facts.is_none() {
                ui.round(Rect::new(x, y, SHOT * 1.5, SHOT), 18.0, CARD);
            }
            let old = ui.cv.clip;
            let strip = Rect::new(x, y, w, SHOT);
            let s = ui.s;
            ui.cv.clip = Rect::new(strip.x * s, strip.y * s, strip.w * s, strip.h * s).cut(old);
            let whole = sizes.iter().filter(|s| **s > 0.0).map(|s| s + 14.0).sum::<f32>() - 14.0;
            let to = sizes[..p.first.min(sizes.len())].iter().filter(|s| **s > 0.0).map(|s| s + 14.0).sum::<f32>().min(whole - w).max(0.0);
            p.at = if self.moves && (p.at - to).abs() > 1.0 { p.at + (to - p.at) * 0.22 } else { to };
            p.slides = p.at != to;
            let mut sx = x - (p.at * s).round() / s;
            for (i, sw) in sizes.iter().enumerate().filter(|s| *s.1 > 0.0) {
                let r = Rect::new((sx * s).round() / s, (y * s).round() / s, *sw, SHOT);
                match &p.shots[i] {
                    Some(Some(photo)) => {
                        let h = photo.h as f32 / s;
                        let r = Rect { y: ((y + (SHOT - h) / 2.0) * s).round() / s, h, ..r };
                        ui.photo(photo, r, 18.0);
                        ui.hit(r, Act::Large(i));
                    }
                    _ => ui.round(r, 18.0, CARD),
                }
                sx += sw + 14.0;
            }
            ui.cv.clip = old;
            if to > 0.0 {
                arrow(ui, icons::BACK, x + 12.0, y + SHOT / 2.0, Act::Pic(p.first.saturating_sub(1)));
            }
            if to < whole - w {
                arrow(ui, icons::FORWARD, x + w - 56.0, y + SHOT / 2.0, Act::Pic(p.first + 1));
            }
            y += SHOT + 26.0;
        }

        // the description
        if let Some(f) = facts {
            let max = w.min(820.0);
            if p.lines.0 != max {
                let mut v = vec![];
                for (point, t) in &f.about {
                    let lines = ui.lines(t, 15.5, max - if *point { 20.0 } else { 0.0 });
                    v.extend(lines.into_iter().enumerate().map(|(i, t)| (*point, if *point && i == 0 { format!("•{t}") } else { t })));
                    v.push((false, String::new()));
                }
                p.lines = (max, v);
            }
            for (point, t) in &p.lines.1 {
                if t.is_empty() {
                    y += 10.0;
                    continue;
                }
                let t = match t.strip_prefix('•').filter(|_| *point) {
                    Some(t) => {
                        ui.round(Rect::new(x + 4.0, y + 9.0, 6.0, 6.0), 3.0, Color::ACCENT);
                        t
                    }
                    None => t,
                };
                ui.text(t, Weight::Regular, 15.5, x + if *point { 20.0 } else { 0.0 }, y + 12.0, Color::SOFT);
                y += 24.0;
            }
        }
        let note = match (&p.facts, &p.app.flathub, &p.app.inside) {
            (None, ..) => "Loading…",
            (Some(None), ..) if p.app.looks.is_some() => "No pictures: Flathub cannot be reached",
            // our own list says nothing about it
            (_, Some(f), Some(_)) if *f == p.app.id => "Flathub has checked that it comes from its maker",
            (_, Some(f), None) if *f == p.app.id && !p.app.here => "Flathub has not checked who made this package",
            _ => "",
        };
        ui.text(l.t(note), Weight::Medium, 14.5, x, y + 14.0, Color::SOFT);
        ui.deepest = (y + 40.0 + ui.scroll / ui.s - (ui.h - 20.0)) * ui.s;
    }

    /// One picture over everything else
    fn wide(&self, ui: &mut Ui<Act>, p: &Page, i: usize, photo: &Option<Photo>) {
        let all = Rect::new(0.0, TOP, ui.w, ui.h - TOP);
        ui.hit(all, Act::Small);
        if let Some(f) = photo.as_ref().or(p.shots.get(i).and_then(|s| s.as_ref()?.as_ref())) {
            let (w, h) = (f.w as f32 / ui.s, f.h as f32 / ui.s);
            let k = ((ui.w - 2.0 * SIDE) / w).min((ui.h - TOP - SIDE) / h).min(if photo.is_some() { 1.0 } else { 9.0 });
            let (w, h) = (w * k, h * k);
            let s = ui.s;
            ui.photo(f, Rect::new(((ui.w - w) / 2.0 * s).round() / s, ((TOP + (ui.h - TOP - SIDE - h) / 2.0) * s).round() / s, w, h), 16.0);
        }
        if i > 0 {
            arrow(ui, icons::BACK, SIDE + 12.0, ui.h / 2.0, Act::Large(i - 1));
        }
        if i + 1 < p.shots.len() {
            arrow(ui, icons::FORWARD, ui.w - SIDE - 56.0, ui.h / 2.0, Act::Large(i + 1));
        }
    }
}

fn arrow(ui: &mut Ui<Act>, icon: &'static str, x: f32, mid: f32, a: Act) {
    let r = Rect::new(x, mid - 22.0, 44.0, 44.0);
    let over = ui.hit(r, a);
    ui.round(r, 22.0, Color(16, 32, 37, if over { 0.95 } else { 0.8 }));
    ui.icon(icon, 20.0, r.x + 12.0, r.y + 12.0, Color::TEXT);
}

/// Does the app match what was typed, in its name or description?
fn fits(l: &Lang, m: &Module, want: &str) -> bool {
    let want = want.trim().to_lowercase();
    [m.name.as_str(), l.t(&m.about), l.t(&m.group)].iter().any(|t| t.to_lowercase().contains(&want))
}

impl App for Store {
    type Act = Act;
    const ID: &'static str = "yurt-store";
    const SIZE: (f32, f32) = (1000.0, 720.0);
    fn title(&self) -> &'static str {
        "Get apps"
    }
    fn every(&self) -> Option<Duration> {
        let slides = self.page.as_ref().is_some_and(|p| p.slides && p.large.is_none());
        match () {
            _ if !self.asked || slides => Some(FRAME),
            _ if self.working() || self.typed.is_some() => Some(Duration::from_millis(400)),
            _ => self.leaving.is_some().then_some(Duration::from_secs(2)),
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> bool {
        if !self.asked {
            self.first(cx);
        }
        let words = self.input.trim().to_string();
        if self.typed.is_some_and(|t| t.elapsed() > PAUSE) {
            self.typed = None;
            if words.chars().count() > 1 {
                self.search = Search::Runs;
                self.beside(cx, move |tell| {
                    let found: Option<Vec<Module>> = flathub::search(&words).map(|f| f.into_iter().map(row).collect());
                    let logos = logos_of(found.as_deref().unwrap_or_default());
                    tell(News::Found(words, found));
                    for part in logos.chunks(9) {
                        flathub::icons(part);
                        tell(News::Icons);
                    }
                });
                return true;
            }
        }
        if let Some(id) = &self.leaving {
            let here = match self.get(id).and_then(|m| m.flathub.clone()) {
                Some(f) => flathub::here(&f),
                None => modules::apps().iter().any(|m| m.id == *id && m.here),
            };
            if !here {
                self.leaving = None;
                self.refresh();
                return true;
            }
        }
        match (&mut self.change, modules::state()) {
            (Some((id, old)), Some((i, new @ State::Working(_)))) if *id == i && *old != new => {
                *old = new;
                true
            }
            // Flatpak itself comes before the first app
            (Some((id, old @ State::Working(_))), Some((i, State::Working(n)))) if i == "flathub" && id.contains('.') && *old != State::Working(1 + n / 25) => {
                *old = State::Working(1 + n / 25);
                true
            }
            _ => self.page.as_ref().is_some_and(|p| p.slides),
        }
    }
    fn woke(&mut self, _: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            let page = self.page.as_mut();
            match n {
                News::Change(id, s) => {
                    let done = !matches!(s, State::Working(_));
                    self.change = Some((id, s));
                    if done {
                        self.refresh();
                        continue;
                    }
                }
                News::Found(words, found) if words == self.input.trim() => {
                    self.search = if found.is_some() { Search::Done } else { Search::Failed };
                    self.found = found.unwrap_or_default();
                }
                News::Popular(p) => self.popular = p,
                News::Icons => self.logos.retain(|_, i| i.is_some()),
                News::Hero(p) => {
                    if let Some(h) = &mut self.hero {
                        h.1 = Some(p);
                    }
                }
                News::Size(id, mb) => {
                    if let Some(p) = page.filter(|p| p.app.id == id) {
                        p.size = Some(mb);
                    }
                }
                News::Page(id, f) => {
                    if let Some(p) = page.filter(|p| p.app.id == id) {
                        p.shots = f.as_ref().map(|f| f.shots.iter().map(|_| None).collect()).unwrap_or_default();
                        p.facts = Some(f);
                    }
                }
                News::Shot(id, i, s) => {
                    if let Some(to) = page.filter(|p| p.app.id == id).and_then(|p| p.shots.get_mut(i)) {
                        *to = Some(s);
                    }
                }
                News::Large(id, i, s) => {
                    if let Some(to) = page.filter(|p| p.app.id == id).and_then(|p| p.large.as_mut()).filter(|l| l.0 == i) {
                        to.1 = s;
                    }
                }
                News::Found(..) => {}
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        if self.page.is_some() {
            let r = Rect::new(18.0, 18.0, 36.0, 36.0);
            let over = ui.hit(r, if self.page.as_ref().is_some_and(|p| p.large.is_some()) { Act::Small } else { Act::Back });
            ui.round(r, 18.0, Color::TEXT.alpha(if over { 0.2 } else { 0.09 }));
            ui.icon(icons::BACK, 18.0, 26.0, 27.0, Color::TEXT);
        } else {
            ui.icon(icons::GRID, 22.0, 28.0, 25.0, Color::ACCENT);
        }
        ui.text(l.t("Get apps"), Weight::Semi, 19.0, 66.0, 36.0, Color::TEXT);
        let end = ui.window_buttons(36.0);
        ui.field(Rect::new(end - 300.0, 15.0, 280.0, 42.0), Some(icons::SEARCH), &self.input, l.t("Search"));
        ui.clip(Some(Rect::new(12.0, TOP, ui.w - 24.0, ui.h - TOP - 12.0)));
        match self.page.take() {
            Some(p) if p.large.is_some() => {
                if let Some((i, photo)) = &p.large {
                    self.wide(ui, &p, *i, photo);
                }
                self.page = Some(p);
            }
            Some(mut p) => {
                self.sheet(ui, &mut p);
                self.page = Some(p);
            }
            None => self.list(ui),
        }
        ui.clip(None);
    }

    fn double(&mut self, a: Act, cx: &mut Cx) {
        // quick clicks through the pictures
        if matches!(a, Act::Pic(_) | Act::Large(_)) {
            self.act(a, cx);
        }
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Remove(id) => {
                if let Ok(me) = std::env::current_exe() {
                    crate::apps::start(&[me.to_string_lossy().into_owned(), "settings".into(), "storage".into(), id.clone()]);
                }
                self.leaving = Some(id);
            }
            Act::Open(id) => self.open(&id, cx),
            Act::Back => {
                if let Some(p) = self.page.take() {
                    *cx.scroll = p.from;
                }
            }
            Act::Kind(i) => {
                self.kind = i;
                *cx.scroll = 0.0;
            }
            Act::Pic(i) => {
                if let Some(p) = &mut self.page {
                    p.first = i.min(p.shots.len().saturating_sub(1));
                }
            }
            Act::Large(i) => self.large(i, cx),
            Act::Small => {
                if let Some(p) = &mut self.page {
                    p.large = None;
                }
            }
            Act::Start(id) => {
                if let Some(a) = self.get(&id).and_then(|m| apps::find(m.opens.as_ref()?, &self.lang)) {
                    crate::sleep::start(&a, None);
                }
            }
            Act::Change(id, add) if !self.working() => {
                self.change = Some((id.clone(), State::Working(1)));
                let app = self.get(&id).and_then(|m| m.flathub.clone());
                self.beside(cx, move |tell| {
                    let s = match app {
                        Some(app) => flathub::change(&app, add, |p| tell(News::Change(id.clone(), State::Working(p)))),
                        None => modules::change(&id, add),
                    };
                    tell(News::Change(id, s));
                });
            }
            Act::Change(..) => {}
        }
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        if let Some(p) = &self.page {
            let (at, many) = (p.large.as_ref().map(|l| l.0), p.shots.len());
            let step = |i: usize| if k == Keysym::Left { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < many) };
            match (k, at) {
                (Keysym::Escape, Some(_)) => return self.act(Act::Small, cx),
                (Keysym::Escape, None) => return self.act(Act::Back, cx),
                (Keysym::Left | Keysym::Right, Some(i)) => return step(i).map_or((), |i| self.act(Act::Large(i), cx)),
                (Keysym::Left | Keysym::Right, None) => return step(p.first).map_or((), |i| self.act(Act::Pic(i), cx)),
                _ if ctrl || !text.chars().any(|c| !c.is_control()) => return,
                // typing goes back to the search
                _ => self.page = None,
            }
        }
        match k {
            _ if ctrl => return,
            Keysym::BackSpace => drop(self.input.pop()),
            Keysym::Escape => self.input.clear(),
            _ => self.input.extend(text.chars().filter(|c| !c.is_control()).take(40usize.saturating_sub(self.input.chars().count()))),
        }
        *cx.scroll = 0.0;
        (self.found, self.search, self.typed) = (vec![], Search::No, Some(Instant::now()));
    }
}
