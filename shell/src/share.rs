//! Asks which screen an app may see. xdg-desktop-portal-wlr starts this, gives a screen a line, and takes the answer from standard output.
use crate::{draw::{Color, Rect, Weight}, icons, window::{App, CARD, Cx, DARK, Keysym, Ui}};
use std::io::Read;

pub struct Share(Vec<String>);

#[derive(Clone, PartialEq)]
pub enum Act {
    Show(usize),
    No,
}

/// "Monitor: eDP-1 Some maker" to "eDP-1 Some maker"
fn name(line: &str) -> &str {
    line.strip_prefix("Monitor: ").unwrap_or(line)
}

impl App for Share {
    type Act = Act;
    const ID: &'static str = "yurt-share";
    const SIZE: (f32, f32) = (560.0, 340.0);
    fn title(&self) -> &'static str {
        "Share your screen?"
    }
    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        ui.icon(icons::SCREEN, 22.0, 28.0, 25.0, Color::ACCENT);
        ui.text(l.t("Share your screen?"), Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
        ui.window_buttons(36.0);
        ui.text(l.t("An app wants to see everything on your screen"), Weight::Regular, 16.0, 28.0, 84.0, Color::SOFT);
        for (i, s) in self.0.iter().enumerate().take(((ui.h - 190.0) / 60.0).max(1.0) as usize) {
            let r = Rect::new(28.0, 112.0 + i as f32 * 60.0, ui.w - 56.0, 52.0);
            let over = ui.hit(r, Act::Show(i));
            ui.round(r, 18.0, if over { Color::ACCENT } else { CARD });
            let c = if over { DARK } else { Color::TEXT };
            ui.icon(icons::SCREEN, 20.0, r.x + 18.0, r.y + 16.0, c);
            let t = if self.0.len() == 1 { l.t("Share this screen").to_string() } else { ui.fit(name(s), Weight::Semi, 16.0, r.w - 80.0) };
            ui.text(&t, Weight::Semi, 16.0, r.x + 52.0, r.y + 26.0, c);
        }
        ui.button(l.t("Do not share"), Rect::new(28.0, ui.h - 64.0, ui.w - 56.0, 44.0), Act::No);
    }
    fn act(&mut self, a: Act, cx: &mut Cx) {
        if let Act::Show(i) = a {
            println!("{}", self.0[i]);
        }
        cx.close = true;
    }
    // a click that was on its way when the window opened must not say yes
    fn double(&mut self, _: Act, _: &mut Cx) {}
    fn key(&mut self, k: Keysym, _: &str, _: bool, cx: &mut Cx) {
        cx.close |= k == Keysym::Escape;
    }
}

pub fn ask() -> Result<(), String> {
    let mut t = String::new();
    std::io::stdin().take(10_000).read_to_string(&mut t).map_err(|e| e.to_string())?;
    let all: Vec<String> = t.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect();
    if all.is_empty() {
        return Err("share reads the names of the screens from standard input".into());
    }
    crate::window::run(|_, _| Share(all))
}
