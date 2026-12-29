//! "Get apps": a short list of well-known programs, added and removed by the same helper as modules.
use crate::{draw::{Color, Rect, Weight}, icons, lang::Lang, modules::{self, Module, State}, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake}};
use std::{sync::mpsc::{Receiver, Sender, channel}, time::Duration};

#[derive(Clone, PartialEq)]
pub enum Act {
    Change(String, bool),
    /// Removing asks once more
    Sure(String),
}

pub struct Store {
    all: Vec<Module>,
    input: String,
    change: Option<(String, State)>,
    sure: Option<String>,
    news: (Sender<(String, State)>, Receiver<(String, State)>),
}

impl Store {
    pub fn new(_: &Wake, _: &Lang) -> Self {
        Store { all: modules::apps(), input: String::new(), change: None, sure: None, news: channel() }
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
        self.working().then_some(Duration::from_millis(400))
    }
    fn tick(&mut self, _: &mut Cx) -> bool {
        match (&mut self.change, modules::state()) {
            (Some((id, old)), Some((i, new @ State::Working(_)))) if *id == i && *old != new => {
                *old = new;
                true
            }
            _ => false,
        }
    }
    fn woke(&mut self, _: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            self.change = Some(n);
            self.all = modules::apps();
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
        let shown: Vec<&Module> = self.all.iter().filter(|m| fits(l, m, &self.input)).collect();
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
            ui.text(l.t(&m.name), Weight::Semi, 17.0, x + 22.0, y + 22.0, Color::TEXT);
            let about = ui.fit(&about, Weight::Regular, 14.0, r.w - 300.0);
            ui.text(&about, Weight::Regular, 14.0, x + 22.0, y + 45.0, Color::SOFT);
            let b = Rect::new(right - 136.0, y + 13.0, 120.0, 38.0);
            if let Some(State::Working(n)) = now {
                let r = Rect::new(b.x, y + 30.0, 120.0, 4.0);
                ui.round(r, 2.0, Color::PALE);
                ui.round(Rect { w: 1.2 * (*n).min(100) as f32, ..r }, 2.0, Color::TEXT);
            } else {
                if !m.here {
                    ui.right(&format!("{} MB", m.disk), Weight::Regular, 14.0, b.x - 16.0, y + 32.0, Color::SOFT);
                }
                if busy {
                    // one after the other
                } else if m.here && self.sure.as_ref() == Some(&m.id) {
                    let r = Rect::new(b.x - 40.0, b.y, 160.0, b.h);
                    ui.hit(r, Act::Change(m.id.clone(), false));
                    ui.round(r, 19.0, Color::ACCENT);
                    ui.centre(l.t("Really remove?"), Weight::Semi, 15.0, r, DARK);
                } else if m.here {
                    ui.button(l.t("Remove"), b, Act::Sure(m.id.clone()));
                } else {
                    ui.button(l.t("Add"), b, Act::Change(m.id.clone(), true));
                }
            }
            y += 72.0;
        }
        if shown.is_empty() {
            ui.text(l.t("Nothing found"), Weight::Medium, 17.0, x + 4.0, y + 20.0, Color::SOFT);
        }
        ui.clip(None);
        ui.deepest = (y + ui.scroll / ui.s - (ui.h - 20.0)) * ui.s;
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Sure(id) => self.sure = Some(id),
            Act::Change(id, add) if !self.working() => {
                self.sure = None;
                self.change = Some((id.clone(), State::Working(1)));
                let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
                std::thread::spawn(move || {
                    let s = modules::change(&id, add);
                    let _ = tx.send((id, s));
                    wake.now();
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
    }
}
