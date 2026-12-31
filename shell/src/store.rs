//! "Get apps": a short list of well-known programs, added and removed by the same helper as modules, and the search on Flathub.
use crate::{config::Config, draw::{Color, Rect, Weight}, flathub, icons, lang::Lang, modules::{self, Module, State}, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake}};
use std::{sync::mpsc::{Receiver, Sender, channel}, time::{Duration, Instant}};

#[derive(Clone, PartialEq)]
pub enum Act {
    Change(String, bool),
    /// Removing asks once more
    Sure(String),
    /// An app from Flathub first tells how large it is
    Weigh(String),
}

enum News {
    Change(String, State),
    /// The typed words and what Flathub knows
    Found(String, Option<Vec<Module>>),
    Size(String, Option<u32>),
}

/// How long nobody types before the words go to Flathub
const PAUSE: Duration = Duration::from_millis(700);

pub struct Store {
    all: Vec<Module>,
    input: String,
    change: Option<(String, State)>,
    sure: Option<String>,
    news: (Sender<News>, Receiver<News>),
    typed: Option<Instant>,
    found: Vec<Module>,
    search: Search,
    size: Option<(String, Option<u32>)>,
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
    Module { id: f.id.clone(), name: f.name, about: f.about, inside: f.checked.then(String::new), group: "From Flathub".into(), disk: 0, here, flathub: Some(f.id) }
}

impl Store {
    pub fn new(_: &Wake, _: &Lang) -> Self {
        Store { all: all(), input: String::new(), change: None, sure: None, news: channel(), typed: None, found: vec![], search: Search::No, size: None }
    }
    /// Runs something slow beside the window.
    fn beside(&self, cx: &Cx, f: impl FnOnce(&dyn Fn(News)) + Send + 'static) {
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        std::thread::spawn(move || f(&|n| {
            let _ = tx.send(n);
            wake.now();
        }));
    }
    /// Its name on Flathub, when it comes from there
    fn named(&self, id: &str) -> Option<String> {
        self.all.iter().chain(&self.found).find(|m| m.id == id)?.flathub.clone()
    }
    fn working(&self) -> bool {
        matches!(self.change, Some((_, State::Working(_))))
    }
}

/// Does the app match what was typed, in its name or description?
fn fits(l: &Lang, m: &Module, want: &str) -> bool {
    let want = want.trim().to_lowercase();
    [m.name.as_str(), l.t(&m.about), l.t(&m.group)].iter().any(|t| t.to_lowercase().contains(&want))
}

impl App for Store {
    type Act = Act;
    const ID: &'static str = "yurt-store";
    const SIZE: (f32, f32) = (900.0, 680.0);
    fn title(&self) -> &'static str {
        "Get apps"
    }
    fn every(&self) -> Option<Duration> {
        (self.working() || self.typed.is_some()).then_some(Duration::from_millis(400))
    }
    fn tick(&mut self, cx: &mut Cx) -> bool {
        let words = self.input.trim().to_string();
        if self.typed.is_some_and(|t| t.elapsed() > PAUSE) {
            self.typed = None;
            if words.chars().count() > 1 {
                self.search = Search::Runs;
                self.beside(cx, move |tell| {
                    let found = flathub::search(&words).map(|f| f.into_iter().map(row).collect());
                    tell(News::Found(words, found));
                });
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
            _ => false,
        }
    }
    fn woke(&mut self, _: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Change(id, s) => {
                    if !matches!(s, State::Working(_)) {
                        self.all = all();
                        self.found.iter_mut().for_each(|f| f.here = flathub::here(&f.id));
                        self.size = None;
                    }
                    self.change = Some((id, s));
                }
                News::Found(words, found) if words == self.input.trim() => {
                    self.search = if found.is_some() { Search::Done } else { Search::Failed };
                    self.found = found.unwrap_or_default();
                }
                News::Size(id, mb) if self.size.as_ref().is_some_and(|s| s.0 == id) => self.size = Some((id, Some(mb.unwrap_or(0)))),
                _ => {}
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        ui.icon(icons::GRID, 22.0, 28.0, 25.0, Color::ACCENT);
        ui.text(l.t("Get apps"), Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
        let end = ui.window_buttons(36.0);
        ui.field(Rect::new(end - 300.0, 15.0, 280.0, 42.0), Some(icons::SEARCH), &self.input, l.t("Search"));
        let (x, right) = (28.0, ui.w - 28.0);
        ui.clip(Some(Rect::new(12.0, 72.0, ui.w - 24.0, ui.h - 84.0)));
        let (mut y, busy, mut group) = (88.0 - ui.scroll / ui.s, self.working(), "");
        let mut shown: Vec<&Module> = self.all.iter().filter(|m| fits(l, m, &self.input)).collect();
        // an app of our own list is not offered twice
        let more: Vec<&Module> = self.found.iter().filter(|f| !self.all.iter().any(|m| m.flathub == f.flathub || m.name.eq_ignore_ascii_case(&f.name))).collect();
        shown.extend(more);
        for m in &shown {
            if m.group != group {
                group = &m.group;
                ui.text(l.t(group), Weight::Medium, 15.0, x + 4.0, y + 12.0, Color::SOFT);
                y += 32.0;
            }
            let r = Rect::new(x, y, right - x, 64.0);
            ui.round(r, 20.0, CARD);
            let now = self.change.as_ref().filter(|c| c.0 == m.id).map(|c| &c.1);
            let about = match now {
                Some(State::Working(n)) => format!("{} {}", l.t(if m.here { "Removing…" } else { "Adding…" }), l.percent(*n)),
                Some(State::Failed(why)) if why == "internet" => l.t("No internet connection").into(),
                Some(State::Failed(_)) => l.t("This could not be changed").into(),
                _ => l.t(&m.about).to_string(),
            };
            let name = ui.fit(l.t(&m.name), Weight::Semi, 17.0, r.w - 330.0);
            let wide = ui.text(&name, Weight::Semi, 17.0, x + 22.0, y + 22.0, Color::TEXT);
            if m.flathub.is_some() && m.inside.is_some() {
                // comes from its maker
                ui.icon(icons::CHECK, 14.0, x + 32.0 + wide, y + 15.0, Color::ACCENT);
            }
            let about = ui.fit(&about, Weight::Regular, 14.0, r.w - 300.0);
            ui.text(&about, Weight::Regular, 14.0, x + 22.0, y + 45.0, Color::SOFT);
            let b = Rect::new(right - 136.0, y + 13.0, 120.0, 38.0);
            if let Some(State::Working(n)) = now {
                let r = Rect::new(b.x, y + 30.0, 120.0, 4.0);
                ui.round(r, 2.0, Color::PALE);
                ui.round(Rect { w: 1.2 * (*n).min(100) as f32, ..r }, 2.0, Color::TEXT);
            } else {
                if !m.here && m.disk > 0 && self.size.as_ref().is_none_or(|s| s.0 != m.id) {
                    ui.right(&format!("{} MB", m.disk), Weight::Regular, 14.0, b.x - 16.0, y + 32.0, Color::SOFT);
                }
                if busy {
                    // one after the other
                } else if m.here && self.sure.as_ref() == Some(&m.id) {
                    let r = Rect::new(b.x - 40.0, b.y, 160.0, b.h);
                    ui.hit(r, Act::Change(m.id.clone(), false));
                    ui.round(r, 19.0, Color::ACCENT);
                    ui.centre(l.t("Really remove?"), Weight::Semi, 15.0, r, DARK);
                } else if let Some((_, size)) = self.size.as_ref().filter(|s| s.0 == m.id && !m.here) {
                    let r = Rect::new(b.x - 60.0, b.y, 180.0, b.h);
                    match size {
                        None => ui.centre(l.t("Looking up the size…"), Weight::Medium, 15.0, r, Color::SOFT),
                        Some(mb) => {
                            ui.hit(r, Act::Change(m.id.clone(), true));
                            ui.round(r, 19.0, Color::ACCENT);
                            let t = if *mb > 0 { l.tn("Add, {n} MB", mb) } else { l.t("Really add?").into() };
                            ui.centre(&t, Weight::Semi, 15.0, r, DARK);
                        }
                    }
                } else if !m.here && m.flathub.is_some() {
                    ui.button(l.t("Add"), b, Act::Weigh(m.id.clone()));
                } else if m.here {
                    ui.button(l.t("Remove"), b, Act::Sure(m.id.clone()));
                } else {
                    ui.button(l.t("Add"), b, Act::Change(m.id.clone(), true));
                }
            }
            y += 72.0;
        }
        let end = match self.search {
            _ if self.typed.is_some() && self.input.trim().chars().count() > 1 => "Searching on Flathub…",
            Search::Runs => "Searching on Flathub…",
            Search::Failed => "Flathub cannot be reached",
            _ if shown.is_empty() => "Nothing found",
            Search::Done => "These apps come from flathub.org. A tick means: from the maker itself",
            Search::No => "Type a name to find more apps on Flathub",
        };
        ui.text(l.t(end), Weight::Medium, 15.0, x + 4.0, y + 20.0, Color::SOFT);
        y += 44.0;
        ui.clip(None);
        ui.deepest = (y + ui.scroll / ui.s - (ui.h - 20.0)) * ui.s;
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Sure(id) => self.sure = Some(id),
            Act::Weigh(id) => {
                let Some(app) = self.named(&id) else { return };
                self.size = Some((id.clone(), None));
                self.beside(cx, move |tell| tell(News::Size(id, flathub::size(&app))));
            }
            Act::Change(id, add) if !self.working() => {
                self.sure = None;
                self.change = Some((id.clone(), State::Working(1)));
                let app = self.named(&id);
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
