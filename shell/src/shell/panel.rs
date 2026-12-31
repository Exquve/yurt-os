//! The parts that open from the bar: menu, control panel and day panel. A panel exists only while
//! it is open: its lists, pictures and connections are gone when it closes.
use super::*;
use super::menu::List;
use crate::{find::Thing, night, wifi::{Network, Wifi}};
use std::sync::mpsc::Receiver;
use smithay_client_toolkit::{seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers}, shell::wlr_layer::KeyboardInteractivity};
use smithay_client_toolkit::reexports::client::protocol::wl_keyboard;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Menu,
    Control,
    /// Date, the song that plays, past notifications
    Day,
}
impl Kind {
    /// The panel that is the pill itself, grown
    pub fn pill(self) -> bool {
        self == Kind::Day
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// A place in the list of the menu
    Choose(usize),
    Focus,
    Shot,
    Blue,
    /// More or fewer minutes for the timer
    Minutes(i32),
    Begin,
    Wait,
    End,
    /// The to-do list instead of the notifications
    Tab(bool),
    Done(usize),
    PowerMenu,
    Lock,
    Sleep,
    Settings,
    Restart,
    Off,
    Quiet,
    Night,
    WifiPage,
    Main,
    WifiPower,
    Join(Network),
    Volume,
    Light,
    Mute,
    Month,
    Clear,
    PlayPause,
    Next,
    Previous,
    Shuffle,
    Repeat,
    Heart,
    Seek,
}

pub struct Panel {
    pub kind: Kind,
    pub layer: LayerSurface,
    pool: SlotPool,
    pub ready: bool,
    size: (u32, u32),
    pub show: Spring,
    pub closing: bool,
    pub height: Spring,
    fresh: bool,
    hits: Vec<(Rect, Act)>,
    pub cards: Vec<Rect>,
    drawn: Rect,
    pub hover: Option<Act>,
    pub drag: Option<Act>,
    /// Apps, and their pictures in two sizes once they were seen
    pub apps: Vec<(apps::App, [Option<Option<Image>>; 2])>,
    pub list: List,
    pub input: String,
    pub pick: usize,
    /// The choice moved with the keys: show it
    pub follow: bool,
    /// How high the list was before the search
    pub seen: f32,
    /// Files and folders of the user, and the walk that looks for them
    pub things: Vec<Thing>,
    pub finder: Option<Receiver<Vec<Thing>>>,
    pub looked: bool,
    pub browser: bool,
    /// The language with all texts, only while a panel is open
    pub words: Lang,
    pub user: String,
    blue: Option<bool>,
    shots: bool,
    todo: bool,
    pub scroll: Spring,
    pub power: bool,
    pub confirm: Option<(Act, Instant)>,
    pub wifi: Option<Wifi>,
    wifi_page: bool,
    ask: Option<Network>,
    month: bool,
}

pub const CONTROL_W: f32 = 400.0;
const DAY_W: f32 = 560.0;
/// How high the song is between the date and the notifications
const PLAYER: f32 = 208.0;

impl Shell {
    pub(super) fn is_open(&self, k: Kind) -> bool {
        self.panel.as_ref().is_some_and(|p| p.kind == k && !p.closing)
    }

    pub(super) fn toggle_panel(&mut self, kind: Kind) {
        if self.is_open(kind) {
            return self.close_panel();
        }
        self.drop_panel();
        let qh = self.qh.clone();
        let surface = self.compositor.create_surface(&qh);
        let layer = self.layers.create_layer_surface(&qh, surface, Layer::Overlay, Some("yurt-panel"), self.output.as_ref());
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.wl_surface().set_buffer_scale(self.factor);
        layer.commit();
        let Ok(pool) = SlotPool::new(4096, &self.shm) else { return };
        let mut p = Panel {
            kind, layer, pool, ready: false, size: (0, 0), show: Spring::at(0.0), closing: false, height: Spring::at(0.0), fresh: true,
            hits: vec![], cards: vec![], drawn: Rect::default(), hover: None, drag: None, apps: vec![], list: List::default(), input: String::new(), pick: 0, follow: false, seen: 0.0,
            things: vec![], finder: None, looked: false, browser: false, words: Lang::load_apps(&self.config.language), user: super::menu::user(), blue: None, shots: false, todo: false,
            scroll: Spring::at(0.0), power: false, confirm: None, wifi: None, wifi_page: false, ask: None, month: false,
        };
        p.show.to(1.0);
        match kind {
            Kind::Menu => {
                p.apps = apps::all(&self.config.language).into_iter().map(|a| (a, [None, None])).collect();
            }
            Kind::Control => {
                p.blue = system::bluetooth("/sys");
                p.shots = crate::modules::here("screenshots");
                p.wifi = matches!(self.net, Net::Wifi(_) | Net::WifiOff | Net::Cable).then(Wifi::connect).flatten();
                if let Some((_, now, max)) = system::light("/sys") {
                    self.light_x.jump(now as f32 / max as f32);
                }
            }
            Kind::Day => {
                p.todo = self.past.is_empty() && !self.todo.is_empty();
                self.bus.iter_mut().for_each(|b| b.refresh());
                self.loved = self.track.as_ref().and_then(|t| loved(&t.url));
                // everything is in the list now
                for (v, _) in std::mem::take(&mut self.notes) {
                    if let (View::Note { note, .. }, Some(b)) = (v, &mut self.bus)
                        && note.id > 0
                    {
                        b.closed(note.id, 1);
                    }
                }
            }
        }
        self.panel = Some(p);
        if kind == Kind::Menu {
            self.arrange();
        }
        if let Some(s) = &self.seat {
            self.keyboard = self.seats.get_keyboard(&qh, s, None).ok();
        }
        self.dirty = true;
    }

    pub(super) fn close_panel(&mut self) {
        if let Some(p) = &mut self.panel {
            p.closing = true;
            p.show.to(0.0);
            p.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            // the desktop can be clicked at once, not only when the motion ends
            if let Ok(r) = Region::new(&self.compositor) {
                p.layer.wl_surface().set_input_region(Some(r.wl_region()));
            }
            p.layer.commit();
            self.dirty = true;
        }
        self.drop_keyboard();
    }

    pub(super) fn drop_keyboard(&mut self) {
        self.held = None;
        if let Some(k) = self.keyboard.take() {
            k.release();
        }
    }

    pub(super) fn drop_panel(&mut self) {
        if self.panel.take().is_some() {
            self.drop_keyboard();
            // hand the memory of lists and pictures back to the system
            // SAFETY: a plain C library call without arguments that matter to us.
            unsafe { libc::malloc_trim(0) };
        }
    }

    pub(super) fn panel_moving(&self) -> bool {
        self.panel.as_ref().is_some_and(|p| p.ready && (p.closing || [&p.show, &p.height, &p.scroll].iter().any(|s| s.moving())))
    }
    /// How far below the top of the panel's surface the bar's surface starts.
    pub(super) fn panel_above(&self) -> f32 {
        self.panel.as_ref().map_or(0.0, |p| (p.size.1 as i32 - self.surface_height() as i32) as f32 * self.factor as f32)
    }

    /// Sizes the bar's own parts take while a panel is open.
    pub(super) fn grown_pill(&mut self, s: f32) -> Option<(f32, f32)> {
        let kind = self.panel.as_ref().filter(|p| p.ready && !p.closing).map(|p| p.kind)?;
        match kind {
            Kind::Day => Some((DAY_W * s, self.day(None, s, Rect::default()))),
            _ => None,
        }
    }

    pub(super) fn step_panel(&mut self, dt: Duration, reduced: bool) {
        if let Some(p) = &mut self.panel {
            for x in [&mut p.show, &mut p.height, &mut p.scroll] {
                x.step(dt, reduced);
            }
            // never beyond closed: a closing panel does not bounce back
            if p.closing && p.show.x <= 0.004 {
                self.drop_panel();
                self.dirty = true;
            }
        }
    }

    pub(super) fn draw_panel(&mut self, s: f32) {
        let above = self.panel_above();
        let Some(p) = &mut self.panel else { return };
        if !p.ready {
            return;
        }
        let (w, h) = (p.size.0 as i32 * self.factor, p.size.1 as i32 * self.factor);
        p.hits.clear();
        p.cards.clear();
        let show = p.show.x.clamp(0.0, 1.0);
        let kind = p.kind;
        let up = above;
        let place = |r: Rect| Rect { y: r.y + up, ..r };
        let (left, pill, right) = (place(self.rects[0]), place(self.rects[1]), place(self.rects[2]));
        let screen = place(self.screen((self.surface_height() as i32 * self.factor) as f32));
        let Some(Ok((buffer, px))) = self.panel.as_mut().map(|p| p.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)) else { return };
        // SAFETY: the pixels belong to the buffer, which lives until the end of this function and is
        // not touched through the pool meanwhile; the drawing code below only needs `self` for text.
        let px: &mut [u8] = unsafe { std::slice::from_raw_parts_mut(px.as_mut_ptr(), px.len()) };
        px.fill(0);
        let mut cv = Canvas::new(px, w, h, screen);
        let top = self.rects[0].y + up - 8.0 * s;
        match kind {
            Kind::Menu => self.menu(&mut cv, s, left, top, show),
            Kind::Control => self.control(&mut cv, s, right, top, show),
            Kind::Day => {
                cv.glass(pill, (BAR / 2.0 + 12.0 * show) * s, s);
                cv.clip = pill;
                cv.alpha = (show * 1.6 - 0.6).max(0.0);
                let wide = DAY_W * s;
                let full = Rect::new(pill.x + (pill.w - wide) / 2.0, pill.y, wide, pill.h);
                self.day(Some(&mut cv), s, full);
                // what the pill shows otherwise, on its way out or back in
                if show < 0.4 {
                    cv.alpha = 1.0;
                    let v = self.view.clone();
                    let (vw, vh) = self.pill(&v, None, s, 0.0, 0.0);
                    self.pill(&v, Some((&mut cv, 1.0 - show * 2.5)), s, pill.x + (pill.w - vw) / 2.0, pill.y + pill.h - vh);
                }
                if let Some(p) = &mut self.panel {
                    p.cards.push(pill);
                }
            }
        }
        let Some(p) = &mut self.panel else { return };
        let now = p.cards.iter().fold(Rect::default(), |a, c| join(a, *c));
        let pad = 40.0 * s;
        let now = Rect::new(now.x - pad, now.y - pad, now.w + 2.0 * pad, now.h + 2.0 * pad);
        let d = if p.fresh { Rect::new(0.0, 0.0, w as f32, h as f32) } else { join(p.drawn, now) };
        (p.drawn, p.fresh) = (now, false);
        let surface = p.layer.wl_surface();
        surface.damage_buffer(d.x as i32, d.y as i32, d.w.ceil() as i32 + 1, d.h.ceil() as i32 + 1);
        if buffer.attach_to(surface).is_ok() {
            p.layer.commit();
        }
    }

    pub(super) fn hit(&mut self, r: Rect, clip: Rect, a: Act) -> bool {
        let r = r.cut(clip);
        let Some(p) = &mut self.panel else { return false };
        if r.w > 0.0 && r.h > 0.0 {
            p.hits.push((r, a.clone()));
        }
        p.hover == Some(a)
    }

    pub(super) fn confirm_text(&self) -> Option<String> {
        match self.panel.as_ref()?.confirm.as_ref()?.0 {
            Act::Off => Some(self.lang.again_off.clone()),
            Act::Restart => Some(self.lang.again_restart.clone()),
            _ => None,
        }
    }

    // ---- control panel ----

    /// The right part of the bar while the control panel is open.
    pub(super) fn foot(&mut self, cv: &mut Canvas, s: f32, x: f32, y: f32) {
        let mid = y + BAR * s / 2.0;
        let asks = self.confirm_text();
        let sure = asks.is_some();
        let (t, c) = match asks {
            Some(t) => (t, Color::ACCENT),
            None => (self.lang.settings.clone(), Color::TEXT),
        };
        let b = Rect::new(x + 8.0 * s, mid - 20.0 * s, if sure { 206.0 } else { 170.0 } * s, 40.0 * s);
        if self.mouse.is_some_and(|(x, y)| b.has(x, y)) {
            cv.round(b, 20.0 * s, Color::PALE.alpha(0.4));
        }
        self.hits.push((b, Hit::Act(3)));
        self.ink.icon(cv, icons::SLIDERS, 20.0 * s, x + 22.0 * s, mid - 10.0 * s, Color::SOFT);
        let t = self.ink.fit(&t, Weight::Semi, 16.0 * s, if sure { 164.0 } else { 122.0 } * s);
        self.ink.text(cv, &t, Weight::Semi, 16.0 * s, x + 52.0 * s, mid, c);
        for (i, icon, act) in [(3.0, icons::LOCK, Act::Lock), (2.0, icons::MOON, Act::Sleep), (1.0, icons::RESTART, Act::Restart), (0.0, icons::POWER, Act::Off)] {
            // the question needs the room
            if sure && i > 1.0 {
                continue;
            }
            let b = Rect::new(x + (CONTROL_W - 20.0 - 40.0 - i * 44.0) * s, mid - 20.0 * s, 40.0 * s, 40.0 * s);
            if self.mouse.is_some_and(|(x, y)| b.has(x, y)) {
                cv.round(b, 20.0 * s, Color::PALE.alpha(0.6));
            }
            self.ink.icon(cv, icon, 22.0 * s, b.x + 9.0 * s, b.y + 9.0 * s, Color::TEXT);
            self.hits.push((b, Hit::Act(match act { Act::Lock => 0, Act::Restart => 1, Act::Sleep => 4, _ => 2 })));
        }
    }

    fn control(&mut self, cv: &mut Canvas, s: f32, right: Rect, bottom: f32, show: f32) {
        let x = right.x + right.w - CONTROL_W * s;
        let wifi_page = self.panel.as_ref().is_some_and(|p| p.wifi_page);
        let whole = cv.clip;
        // from the bottom up, each card a little later than the one below it
        let mut y = bottom;
        let mut nth = 0.0;
        let mut card = |me: &mut Self, cv: &mut Canvas, h: f32| {
            let t = (show * 1.5 - nth * 0.2).clamp(0.0, 1.0);
            nth += 1.0;
            let r = Rect::new(x, y - h * s + (1.0 - t) * 36.0 * s, CONTROL_W * s, h * s);
            y -= (h + 8.0) * s;
            cv.alpha = t;
            cv.glass(r, 32.0 * s, s);
            if let Some(p) = &mut me.panel {
                p.cards.push(r);
            }
            cv.clip = r.cut(whole);
            r
        };
        let light = system::light("/sys").is_some();
        let bars = if light { 44.0 + 8.0 } else { 0.0 } + 44.0;
        if wifi_page {
            let r = card(self, cv, bars + 28.0);
            self.sliders(cv, s, r, r.y + 14.0 * s, light);
            cv.clip = whole;
            let list = self.panel.as_ref().and_then(|p| p.wifi.as_ref()).map(|w| w.list.clone()).unwrap_or_default();
            let asking = self.panel.as_ref().is_some_and(|p| p.ask.is_some());
            let rows = if asking { 2 } else { list.len().clamp(1, 7) };
            let r = card(self, cv, 72.0 + rows as f32 * 50.0);
            self.networks(cv, s, r, &list[..list.len().min(7)]);
        } else {
            let tiles = self.tiles();
            let small = self.toggles();
            let rows = tiles.len().div_ceil(2) as f32;
            let r = card(self, cv, 16.0 + rows * 72.0 + bars + 8.0 + 72.0 + 16.0);
            let (x, w) = (r.x + 16.0 * s, r.w - 32.0 * s);
            let half = (w - 8.0 * s) / 2.0;
            for (i, t) in tiles.iter().enumerate() {
                // the last one of an odd number is as wide as two
                let wide = i + 1 == tiles.len() && i % 2 == 0;
                self.tile(cv, s, Rect::new(x + (i % 2) as f32 * (half + 8.0 * s), r.y + (16.0 + (i / 2) as f32 * 72.0) * s, if wide { w } else { half }, 64.0 * s), t);
            }
            let y = r.y + (16.0 + rows * 72.0) * s;
            self.sliders(cv, s, r, y, light);
            let each = (w - 8.0 * s * (small.len() - 1) as f32) / small.len() as f32;
            for (i, (icon, name, on, act)) in small.into_iter().enumerate() {
                let b = Rect::new(x + i as f32 * (each + 8.0 * s), y + (bars + 8.0) * s, each, 72.0 * s);
                let over = self.hit(b, cv.clip, act);
                cv.round(b, 20.0 * s, if on { Color::ACCENT.alpha(if over { 0.9 } else { 1.0 }) } else { Color::PALE.alpha(if over { 0.8 } else { 0.4 }) });
                let c = if on { Color::DARK } else { Color::TEXT };
                self.ink.icon(cv, icon, 22.0 * s, b.x + (each - 22.0 * s) / 2.0, b.y + 13.0 * s, c);
                let t = self.ink.fit(&name, Weight::Medium, 13.0 * s, each - 8.0 * s);
                let tw = self.ink.width(&t, Weight::Medium, 13.0 * s);
                self.ink.text(cv, &t, Weight::Medium, 13.0 * s, b.x + (each - tw) / 2.0, b.y + 53.0 * s, c);
            }
        }
        cv.clip = whole;
        cv.alpha = 1.0;
    }

    /// Connections and the battery, as far as this computer has them.
    fn tiles(&self) -> Vec<Tile> {
        let Some(p) = &self.panel else { return vec![] };
        let mut v = vec![];
        if let Some(w) = &p.wifi {
            let name = w.list.iter().find(|n| n.connected).map(|n| n.name.clone());
            let state = name.unwrap_or(if w.on { self.lang.not_connected.clone() } else { self.lang.off.clone() });
            v.push(Tile { icon: icons::WIFI[3], title: self.lang.wifi.clone(), state, on: w.on, act: Some(Act::WifiPage) });
        } else if self.net == Net::Cable {
            v.push(Tile { icon: icons::CABLE, title: p.words.t("Internet").into(), state: p.words.t("Cable").into(), on: true, act: None });
        }
        if let Some(on) = p.blue {
            v.push(Tile { icon: icons::BLUETOOTH, title: "Bluetooth".into(), state: if on { self.lang.on.clone() } else { self.lang.off.clone() }, on, act: Some(Act::Blue) });
        }
        if let Some(b) = self.battery {
            let left = if b.full { Some(self.lang.plugged.clone()) } else if b.charging { Some(self.lang.charging.clone()) } else { system::battery_minutes("/sys").map(|m| self.lang.time_left(m)) };
            v.push(Tile { icon: icons::BOLT, title: self.lang.percent(b.percent), state: left.unwrap_or(self.lang.battery.clone()), on: b.charging, act: None });
        }
        v
    }

    fn toggles(&self) -> Vec<(&'static str, String, bool, Act)> {
        let Some(p) = &self.panel else { return vec![] };
        let mut v = vec![(icons::BELL, self.lang.silent.clone(), self.quiet, Act::Quiet), (icons::TARGET, p.words.t("Focus").to_string(), self.timer.as_ref().is_some_and(|t| t.focus), Act::Focus)];
        if self.gamma.is_some() {
            v.push((icons::MOON, self.lang.night.clone(), !self.nights.is_empty(), Act::Night));
        }
        if p.shots {
            v.push((icons::PICTURE, p.words.t("Screenshot").to_string(), false, Act::Shot));
        }
        v
    }

    fn tile(&mut self, cv: &mut Canvas, s: f32, r: Rect, t: &Tile) {
        let over = t.act.clone().is_some_and(|a| self.hit(r, cv.clip, a));
        cv.round(r, 22.0 * s, Color::PALE.alpha(if over { 0.85 } else if t.on { 0.6 } else { 0.4 }));
        let mid = r.y + r.h / 2.0;
        cv.round(Rect::new(r.x + 12.0 * s, mid - 20.0 * s, 40.0 * s, 40.0 * s), 20.0 * s, if t.on { Color::ACCENT } else { Color::PALE });
        self.ink.icon(cv, t.icon, 21.0 * s, r.x + 21.5 * s, mid - 10.5 * s, if t.on { Color::DARK } else { Color::TEXT });
        let mut w = r.w - 74.0 * s;
        if t.act.is_some() {
            self.ink.icon(cv, icons::FORWARD, 15.0 * s, r.x + r.w - 25.0 * s, mid - 7.5 * s, Color::SOFT);
            w -= 20.0 * s;
        }
        let title = self.ink.fit(&t.title, Weight::Semi, 16.0 * s, w);
        self.ink.text(cv, &title, Weight::Semi, 16.0 * s, r.x + 62.0 * s, mid - 10.0 * s, Color::TEXT);
        let state = self.ink.fit(&t.state, Weight::Regular, 13.0 * s, w);
        self.ink.text(cv, &state, Weight::Regular, 13.0 * s, r.x + 62.0 * s, mid + 10.0 * s, Color::SOFT);
    }

    /// One row of a card: icon, name, state, and an arrow or mark at the end.
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, cv: &mut Canvas, s: f32, card: Rect, mid: f32, icon: &'static str, name: &str, state: &str, on: bool, end: Option<&'static str>, a: Act) {
        let row = Rect::new(card.x + 8.0 * s, mid - 22.0 * s, card.w - 16.0 * s, 44.0 * s);
        if self.hit(row, cv.clip, a) {
            cv.round(row, 22.0 * s, Color::PALE.alpha(0.5));
        }
        self.ink.icon(cv, icon, 22.0 * s, card.x + 22.0 * s, mid - 11.0 * s, if on { Color::ACCENT } else { Color::SOFT });
        let mut edge = card.x + card.w - 20.0 * s;
        if let Some(i) = end {
            self.ink.icon(cv, i, 18.0 * s, edge - 18.0 * s, mid - 9.0 * s, if i == icons::CHECK { Color::ACCENT } else { Color::SOFT });
            edge -= 30.0 * s;
        }
        let state = self.ink.fit(state, Weight::Regular, 15.0 * s, 150.0 * s);
        let sw = self.ink.width(&state, Weight::Regular, 15.0 * s);
        self.ink.text(cv, &state, Weight::Regular, 15.0 * s, edge - sw, mid, Color::SOFT);
        let x = card.x + 58.0 * s;
        let name = self.ink.fit(name, Weight::Semi, 17.0 * s, edge - sw - 10.0 * s - x);
        self.ink.text(cv, &name, Weight::Semi, 17.0 * s, x, mid, Color::TEXT);
    }

    fn networks(&mut self, cv: &mut Canvas, s: f32, r: Rect, list: &[Network]) {
        let Some((on, connecting, failed)) = self.panel.as_ref().and_then(|p| p.wifi.as_ref()).map(|w| (w.on, w.connecting.clone(), w.failed)) else { return };
        let ask = self.panel.as_ref().and_then(|p| p.ask.clone());
        let mid = r.y + 36.0 * s;
        let back = Rect::new(r.x + 8.0 * s, mid - 22.0 * s, 250.0 * s, 44.0 * s);
        if self.hit(back, cv.clip, Act::Main) {
            cv.round(back, 22.0 * s, Color::PALE.alpha(0.5));
        }
        self.ink.icon(cv, icons::BACK, 20.0 * s, r.x + 20.0 * s, mid - 10.0 * s, Color::SOFT);
        let title = ask.as_ref().map_or(self.lang.wifi.clone(), |n| n.name.clone());
        let title = self.ink.fit(&title, Weight::Semi, 19.0 * s, 200.0 * s);
        self.ink.text(cv, &title, Weight::Semi, 19.0 * s, r.x + 50.0 * s, mid, Color::TEXT);
        if ask.is_none() {
            let sw = Rect::new(r.x + r.w - 66.0 * s, mid - 13.0 * s, 46.0 * s, 26.0 * s);
            self.hit(sw, cv.clip, Act::WifiPower);
            cv.round(sw, 13.0 * s, if on { Color::ACCENT } else { Color::PALE });
            cv.round(Rect::new(sw.x + if on { 23.0 } else { 3.0 } * s, sw.y + 3.0 * s, 20.0 * s, 20.0 * s), 10.0 * s, Color::TEXT);
        }
        let mut y = mid + 50.0 * s;
        let note = |me: &mut Self, cv: &mut Canvas, t: String, c| {
            me.ink.text(cv, &t, Weight::Regular, 15.0 * s, r.x + 24.0 * s, y, c);
        };
        if ask.is_some() {
            let field = Rect::new(r.x + 16.0 * s, y - 22.0 * s, r.w - 32.0 * s, 44.0 * s);
            cv.round(field, 22.0 * s, Color::PALE.alpha(0.6));
            let n = self.panel.as_ref().map_or(0, |p| p.input.chars().count());
            if n == 0 {
                let t = self.lang.password.clone();
                self.ink.text(cv, &t, Weight::Regular, 16.0 * s, field.x + 20.0 * s, y, Color::SOFT);
            }
            for i in 0..n.min(24) {
                cv.round(Rect::new(field.x + (20.0 + i as f32 * 13.0) * s, y - 4.0 * s, 8.0 * s, 8.0 * s), 4.0 * s, Color::TEXT);
            }
            y += 50.0 * s;
            if connecting.is_some() {
                let t = self.lang.connecting.clone();
                self.ink.text(cv, &t, Weight::Regular, 15.0 * s, r.x + 24.0 * s, y, Color::SOFT);
            } else if failed {
                let t = self.lang.wrong.clone();
                self.ink.text(cv, &t, Weight::Regular, 15.0 * s, r.x + 24.0 * s, y, Color::ACCENT);
            }
            return;
        }
        if list.is_empty() {
            let t = if on { self.lang.no_networks.clone() } else { self.lang.off.clone() };
            return note(self, cv, t, Color::SOFT);
        }
        for n in list {
            let busy = connecting.as_ref() == Some(&n.name);
            let state = match n {
                _ if busy => self.lang.connecting.clone(),
                n if n.connected => self.lang.connected.clone(),
                n if !n.secured => self.lang.no_password.clone(),
                _ => String::new(),
            };
            let end = if n.connected { Some(icons::CHECK) } else { (n.secured && !n.known).then_some(icons::LOCK) };
            self.line(cv, s, r, y, icons::WIFI[n.signal as usize], &n.name, &state, n.connected, end, Act::Join(n.clone()));
            y += 50.0 * s;
        }
    }

    fn sliders(&mut self, cv: &mut Canvas, s: f32, card: Rect, mut y: f32, light: bool) {
        let row = |y| Rect::new(card.x + 16.0 * s, y, card.w - 32.0 * s, 44.0 * s);
        if light {
            self.slider(cv, s, row(y), true);
            y += 52.0 * s;
        }
        self.slider(cv, s, row(y), false);
    }

    /// A thick line that is filled from the left: white up to 80%, orange above.
    fn slider(&mut self, cv: &mut Canvas, s: f32, r: Rect, light: bool) {
        // muted sound keeps showing how loud it will be again
        let muted = !light && self.muted;
        let v = if light { self.light_x.x } else if muted { self.volume as f32 / 100.0 } else { self.volume_x.x }.clamp(0.0, 1.0);
        let icon = if light {
            icons::SUN
        } else if self.muted || self.volume == 0 {
            icons::MUTED
        } else {
            icons::VOLUME
        };
        self.hit(r, cv.clip, if light { Act::Light } else { Act::Volume });
        if !light {
            self.hit(Rect { w: 46.0 * s, ..r }, cv.clip, Act::Mute);
        }
        cv.round(r, 22.0 * s, Color::PALE.alpha(0.5));
        // the round end needs its room, so the first steps only move under the icon
        let end = r.w.min(44.0 * s + (r.w - 44.0 * s) * v);
        let full = Rect { w: end, ..r };
        let clip = cv.clip;
        let white = 44.0 * s + (r.w - 44.0 * s) * 0.8;
        cv.clip = Rect { w: white, ..r }.cut(clip);
        cv.round(full, 22.0 * s, if muted { Color::PALE } else { Color::TEXT });
        cv.clip = Rect::new(r.x + white, r.y, r.w - white, r.h).cut(clip);
        cv.round(full, 22.0 * s, if muted { Color::PALE } else { Color::ACCENT });
        cv.clip = clip;
        self.ink.icon(cv, icon, 21.0 * s, r.x + 12.0 * s, r.y + 11.5 * s, if muted { Color::TEXT } else { Color::DARK });
        let t = self.lang.percent((v * 100.0).round() as u32);
        let tw = self.ink.width(&t, Weight::Semi, 14.0 * s);
        let tx = r.x + r.w - 16.0 * s - tw;
        self.ink.text(cv, &t, Weight::Semi, 14.0 * s, tx, r.y + r.h / 2.0, if muted || r.x + end < tx + tw / 2.0 { Color::SOFT } else { Color::DARK });
    }

    // ---- day panel ----

    /// The pill, grown. Returns its height.
    fn day(&mut self, cv: Option<&mut Canvas>, s: f32, r: Rect) -> f32 {
        let month = self.panel.as_ref().is_some_and(|p| p.month);
        let n = system::now();
        let (days, first) = system::month(n.year, n.month);
        let lead = (first + 6) % 7; // weeks start on Monday
        let weeks = if month { (lead + days as usize).div_ceil(7) } else { 1 };
        let top = 26.0 + 21.0 + weeks as f32 * 38.0;
        let music = self.track.clone();
        let todo = self.panel.as_ref().is_some_and(|p| p.todo);
        // a small screen has no room for everything at once
        let few = if month && music.is_some() { 2 } else { 4 };
        let notes: Vec<(String, Note)> = if todo { vec![] } else { self.past.iter().rev().take(few).cloned().collect() };
        let things = self.todo.len().min(few + 1);
        let mut h = top.max(120.0) + 16.0;
        let music_y = h;
        if music.is_some() {
            h += PLAYER + 14.0;
        }
        let timer_y = h;
        h += 48.0 + 14.0;
        let tabs_y = h;
        h += 38.0 + 14.0;
        let list_y = h;
        h += if todo { things as f32 * 44.0 + 48.0 } else if notes.is_empty() { 34.0 } else { notes.len() as f32 * 58.0 };
        let total = (h + 20.0) * s;
        let Some(cv) = cv else { return total };
        let (x, y) = (r.x + 30.0 * s, r.y);
        let hello = self.panel.as_ref().map(|p| {
            let t = p.words.t(match n.hour { 5..=11 => "Good morning", 12..=17 => "Good afternoon", 18..=22 => "Good evening", _ => "Good night" });
            if p.user.is_empty() || p.user == "yurt" { t.to_string() } else { format!("{t}, {}", p.user) }
        }).unwrap_or_default();
        let hello = self.ink.fit(&hello, Weight::Medium, 16.0 * s, 215.0 * s);
        self.ink.text(cv, &hello, Weight::Medium, 16.0 * s, x, y + 34.0 * s, Color::ACCENT);
        let day = self.lang.days[n.weekday].clone();
        let day = self.ink.fit(&day, Weight::Semi, 40.0 * s, 215.0 * s);
        self.ink.text(cv, &day, Weight::Semi, 40.0 * s, x, y + 70.0 * s, Color::TEXT);
        let date = self.lang.long_date(n.day, n.month, n.year);
        self.ink.text(cv, &date, Weight::Regular, 17.0 * s, x, y + 104.0 * s, Color::SOFT);
        let cal = Rect::new(r.x + r.w - (30.0 + 7.0 * 40.0 - 4.0) * s, y + 24.0 * s, 276.0 * s, (21.0 + weeks as f32 * 38.0) * s);
        if self.hit(cal, cv.clip, Act::Month) {
            cv.round(Rect::new(cal.x - 8.0 * s, cal.y - 8.0 * s, cal.w + 16.0 * s, cal.h + 12.0 * s), 24.0 * s, Color::PALE.alpha(0.3));
        }
        let today = lead + n.day as usize - 1;
        let start = if month { 0 } else { today / 7 * 7 };
        let (before, _) = system::month(if n.month == 0 { n.year - 1 } else { n.year }, (n.month + 11) % 12);
        for i in 0..weeks * 7 {
            let cx = cal.x + ((i % 7) as f32 * 40.0 + 18.0) * s;
            if i < 7 {
                let t = self.lang.short_days[(i + 1) % 7].clone();
                let w = self.ink.width(&t, Weight::Medium, 13.0 * s);
                self.ink.text(cv, &t, Weight::Medium, 13.0 * s, cx - w / 2.0, cal.y + 8.0 * s, Color::SOFT);
            }
            let cell = start + i;
            let d = cell as i32 - lead as i32 + 1;
            let out = d < 1 || d > days as i32;
            let t = if d < 1 { d + before as i32 } else if out { d - days as i32 } else { d }.to_string();
            let cy = cal.y + (21.0 + (i / 7) as f32 * 38.0 + 17.0) * s;
            let sel = cell == today;
            if sel {
                cv.round(Rect::new(cx - 17.0 * s, cy - 17.0 * s, 34.0 * s, 34.0 * s), 17.0 * s, Color::ACCENT);
            }
            let (weight, c) = if sel { (Weight::Semi, Color::DARK) } else { (Weight::Medium, if out { Color::SOFT.alpha(0.5) } else { Color::TEXT }) };
            let w = self.ink.width(&t, weight, 16.0 * s);
            self.ink.text(cv, &t, weight, 16.0 * s, cx - w / 2.0, cy, c);
        }
        if let Some(t) = music {
            let my = y + music_y * s;
            let card = Rect::new(r.x + 18.0 * s, my, r.w - 36.0 * s, PLAYER * s);
            cv.round(card, 26.0 * s, Color::PALE.alpha(0.22));
            self.player(cv, s, card, &t);
        }
        self.timer_row(cv, s, Rect::new(r.x + 18.0 * s, y + timer_y * s, r.w - 36.0 * s, 48.0 * s));
        let bar = Rect::new(r.x + 18.0 * s, y + tabs_y * s, r.w - 36.0 * s, 38.0 * s);
        cv.round(bar, 19.0 * s, Color::PALE.alpha(0.22));
        let names = self.panel.as_ref().map(|p| [(self.lang.notifications.clone(), self.past.len(), false), (p.words.t("To do").to_string(), self.todo.len(), true)]);
        for (i, (name, many, which)) in names.into_iter().flatten().enumerate() {
            let b = Rect::new(bar.x + (3.0 * s) + i as f32 * bar.w / 2.0, bar.y + 3.0 * s, bar.w / 2.0 - 6.0 * s, 32.0 * s);
            let over = self.hit(b, cv.clip, Act::Tab(which));
            if todo == which || over {
                cv.round(b, 16.0 * s, Color::PALE.alpha(if todo == which { 0.9 } else { 0.35 }));
            }
            let t = if many > 0 { format!("{name}  {many}") } else { name };
            let tw = self.ink.width(&t, Weight::Medium, 15.0 * s);
            self.ink.text(cv, &t, Weight::Medium, 15.0 * s, b.x + (b.w - tw) / 2.0, b.y + 16.0 * s, if todo == which { Color::TEXT } else { Color::SOFT });
        }
        let mut ny = y + list_y * s;
        if todo {
            self.things(cv, s, Rect::new(r.x + 18.0 * s, ny, r.w - 36.0 * s, 0.0), things);
            return total;
        }
        if notes.is_empty() {
            let t = self.lang.no_notes.clone();
            self.ink.text(cv, &t, Weight::Regular, 16.0 * s, x, ny + 14.0 * s, Color::SOFT);
        }
        for (i, (at, note)) in notes.iter().enumerate() {
            self.ink.text(cv, at, Weight::Medium, 15.0 * s, x, ny + 12.0 * s, if i == 0 { Color::TEXT } else { Color::SOFT });
            let lx = x + 64.0 * s;
            if i + 1 < notes.len() {
                cv.round(Rect::new(lx + 3.25 * s, ny + 22.0 * s, 1.5 * s, 42.0 * s), 0.0, Color::EDGE);
            }
            cv.round(Rect::new(lx, ny + 8.0 * s, 8.0 * s, 8.0 * s), 4.0 * s, if i == 0 { Color::ACCENT } else { Color::SOFT });
            let mut w = r.w - (30.0 + 64.0 + 24.0 + 30.0) * s;
            if i == 0 {
                let t = self.lang.clear.clone();
                let tw = self.ink.width(&t, Weight::Medium, 15.0 * s);
                let b = Rect::new(r.x + r.w - 30.0 * s - tw - 12.0 * s, ny - 4.0 * s, tw + 24.0 * s, 32.0 * s);
                if self.hit(b, cv.clip, Act::Clear) {
                    cv.round(b, 16.0 * s, Color::PALE.alpha(0.6));
                }
                self.ink.text(cv, &t, Weight::Medium, 15.0 * s, b.x + 12.0 * s, ny + 12.0 * s, Color::SOFT);
                w -= tw + 24.0 * s;
            }
            let title = self.ink.fit(&note.title, Weight::Semi, 17.0 * s, w);
            let body = self.ink.fit(&note.body, Weight::Regular, 15.0 * s, w);
            self.ink.text(cv, &title, Weight::Semi, 17.0 * s, lx + 24.0 * s, ny + 12.0 * s, Color::TEXT);
            self.ink.text(cv, &body, Weight::Regular, 15.0 * s, lx + 24.0 * s, ny + 34.0 * s, Color::SOFT);
            ny += 58.0 * s;
        }
        total
    }

    /// Minutes for a timer, or the one that runs.
    fn timer_row(&mut self, cv: &mut Canvas, s: f32, r: Rect) {
        let Some(p) = &self.panel else { return };
        let t = |t: &str| p.words.t(t).to_string();
        let mid = r.y + r.h / 2.0;
        let part = |a: f32, b: f32| Rect::new(r.x + r.w * a, r.y, r.w * (b - a) - 8.0 * s, r.h);
        if let Some(run) = &self.timer {
            let (left, focus, waits) = (run.left(), run.focus, run.waits.is_some());
            let (name, go, end) = (t(if focus { "Focus" } else { "Timer" }), t(if waits { "Go on" } else { "Pause" }), t("Stop"));
            let gone = 1.0 - left as f32 / run.total.max(1) as f32;
            let b = part(0.0, 0.46);
            cv.round(b, 24.0 * s, Color::PALE.alpha(0.3));
            let clip = cv.clip;
            cv.clip = Rect { w: b.w * gone, ..b }.cut(clip);
            cv.round(b, 24.0 * s, Color::ACCENT.alpha(0.3));
            cv.clip = clip;
            self.ink.icon(cv, if focus { icons::TARGET } else { icons::CLOCK }, 20.0 * s, b.x + 16.0 * s, mid - 10.0 * s, Color::ACCENT);
            let nw = self.ink.text(cv, &clock(left), Weight::Semi, 20.0 * s, b.x + 46.0 * s, mid, Color::TEXT);
            let name = self.ink.fit(&name, Weight::Regular, 14.0 * s, b.w - nw - 70.0 * s);
            self.ink.text(cv, &name, Weight::Regular, 14.0 * s, b.x + 56.0 * s + nw, mid, Color::SOFT);
            self.button(cv, s, part(0.46, 0.75), if waits { icons::PLAY } else { icons::PAUSE }, &go, false, Act::Wait);
            self.button(cv, s, Rect { w: r.w * 0.25, ..part(0.75, 1.0) }, icons::CROSS, &end, false, Act::End);
            return;
        }
        let (go, focus, many) = (t("Start"), format!("{} 25", t("Focus")), p.words.tn("{n} min", self.minutes));
        let b = part(0.0, 0.40);
        cv.round(b, 24.0 * s, Color::PALE.alpha(0.3));
        for (icon, at, by) in [(icons::MINUS, b.x + 4.0 * s, -1), (icons::PLUS, b.x + b.w - 44.0 * s, 1)] {
            let k = Rect::new(at, mid - 20.0 * s, 40.0 * s, 40.0 * s);
            if self.hit(k, cv.clip, Act::Minutes(by)) {
                cv.round(k, 20.0 * s, Color::PALE.alpha(0.7));
            }
            self.ink.icon(cv, icon, 16.0 * s, k.x + 12.0 * s, k.y + 12.0 * s, Color::TEXT);
        }
        let mw = self.ink.width(&many, Weight::Semi, 17.0 * s);
        self.ink.text(cv, &many, Weight::Semi, 17.0 * s, b.x + (b.w - mw) / 2.0, mid, Color::TEXT);
        self.button(cv, s, part(0.40, 0.70), icons::PLAY, &go, false, Act::Begin);
        self.button(cv, s, Rect { w: r.w * 0.30, ..part(0.70, 1.0) }, icons::TARGET, &focus, true, Act::Focus);
    }

    #[allow(clippy::too_many_arguments)]
    fn button(&mut self, cv: &mut Canvas, s: f32, r: Rect, icon: &'static str, text: &str, strong: bool, act: Act) {
        let over = self.hit(r, cv.clip, act);
        cv.round(r, r.h / 2.0, if strong { Color::ACCENT.alpha(if over { 0.88 } else { 1.0 }) } else { Color::PALE.alpha(if over { 0.9 } else { 0.5 }) });
        let c = if strong { Color::DARK } else { Color::TEXT };
        let t = self.ink.fit(text, Weight::Semi, 15.0 * s, r.w - 50.0 * s);
        let w = self.ink.width(&t, Weight::Semi, 15.0 * s) + 26.0 * s;
        let (x, mid) = (r.x + (r.w - w) / 2.0, r.y + r.h / 2.0);
        if icon == icons::PLAY || icon == icons::PAUSE { self.ink.solid(cv, icon, 18.0 * s, x, mid - 9.0 * s, c) } else { self.ink.icon(cv, icon, 18.0 * s, x, mid - 9.0 * s, c) }
        self.ink.text(cv, &t, Weight::Semi, 15.0 * s, x + 26.0 * s, mid, c);
    }

    /// The to-do list and the field for something new.
    fn things(&mut self, cv: &mut Canvas, s: f32, r: Rect, many: usize) {
        let now = system::now();
        let mut y = r.y;
        for i in 0..many {
            let Some(t) = self.todo.get(i).cloned() else { break };
            let (mid, late) = (y + 20.0 * s, t.at.is_some_and(|a| a <= system::time()));
            let row = Rect::new(r.x, y, r.w, 40.0 * s);
            let over = self.hit(row, cv.clip, Act::Done(i));
            if over {
                cv.round(row, 20.0 * s, Color::PALE.alpha(0.4));
            }
            // an empty ring; the mouse shows what a click does
            cv.round(Rect::new(r.x + 12.0 * s, mid - 9.0 * s, 18.0 * s, 18.0 * s), 9.0 * s, if over { Color::ACCENT } else { Color::PALE });
            if over {
                self.ink.icon(cv, icons::CHECK, 12.0 * s, r.x + 15.0 * s, mid - 6.0 * s, Color::DARK);
            }
            let mut w = r.w - 60.0 * s;
            if let Some(at) = t.at {
                let d = system::local(at);
                let time = format!("{:02}:{:02}", d.hour, d.minute);
                let time = if (d.day, d.month, d.year) == (now.day, now.month, now.year) { time } else { format!("{} {time}", self.lang.days[d.weekday]) };
                let tw = self.ink.width(&time, Weight::Medium, 15.0 * s);
                self.ink.text(cv, &time, Weight::Medium, 15.0 * s, r.x + r.w - 14.0 * s - tw, mid, if late { Color::ACCENT } else { Color::SOFT });
                w -= tw + 14.0 * s;
            }
            let what = self.ink.fit(&t.what, Weight::Medium, 16.0 * s, w);
            self.ink.text(cv, &what, Weight::Medium, 16.0 * s, r.x + 44.0 * s, mid, Color::TEXT);
            y += 44.0 * s;
        }
        let field = Rect::new(r.x, y, r.w, 44.0 * s);
        cv.round(field, 22.0 * s, Color::PALE.alpha(0.4));
        self.ink.icon(cv, icons::PLUS, 18.0 * s, r.x + 14.0 * s, y + 13.0 * s, Color::SOFT);
        let Some(p) = &self.panel else { return };
        let (tx, mid) = (r.x + 44.0 * s, y + 22.0 * s);
        if p.input.is_empty() {
            let t = p.words.t("Add something: call the bank 17:30").to_string();
            let t = self.ink.fit(&t, Weight::Regular, 15.0 * s, r.w - 60.0 * s);
            self.ink.text(cv, &t, Weight::Regular, 15.0 * s, tx, mid, Color::SOFT);
        } else {
            // the end of a long text is what is being written
            let mut t = p.input.clone();
            while self.ink.width(&t, Weight::Medium, 16.0 * s) > r.w - 64.0 * s {
                t.remove(0);
            }
            let end = self.ink.text(cv, &t, Weight::Medium, 16.0 * s, tx, mid, Color::TEXT);
            cv.round(Rect::new(tx + end + 2.0 * s, mid - 10.0 * s, 2.0 * s, 20.0 * s), s, Color::ACCENT);
        }
    }

    // ---- player ----

    /// The song, how far it is, and everything its player can do.
    fn player(&mut self, cv: &mut Canvas, s: f32, r: Rect, t: &Track) {
        let (x, y, w) = (r.x + 16.0 * s, r.y + 16.0 * s, r.w - 32.0 * s);
        self.cover(cv, 1.0, t, 76.0 * s, 22.0 * s, x, y);
        let mid = y + 38.0 * s;
        self.wave(cv, 1.0, t, s, x + w - 38.0 * s, mid, 30.0);
        let mut room = w - (92.0 + 38.0 + 16.0) * s;
        if let Some(on) = self.loved {
            let b = Rect::new(x + w - (38.0 + 12.0 + 44.0) * s, mid - 22.0 * s, 44.0 * s, 44.0 * s);
            let over = self.hit(b, cv.clip, Act::Heart);
            if over {
                cv.round(b, 22.0 * s, Color::PALE.alpha(0.6));
            }
            let c = if on { Color::ACCENT } else { Color::TEXT };
            if on {
                self.ink.solid(cv, icons::HEART, 24.0 * s, b.x + 10.0 * s, b.y + 10.0 * s, c);
            }
            self.ink.icon(cv, icons::HEART, 24.0 * s, b.x + 10.0 * s, b.y + 10.0 * s, c);
            room -= 52.0 * s;
        }
        let title = self.ink.fit(&t.title, Weight::Semi, 21.0 * s, room);
        let artist = self.ink.fit(&t.artist, Weight::Regular, 16.0 * s, room);
        let up = if artist.is_empty() { 0.0 } else { 13.0 * s };
        self.ink.text(cv, &title, Weight::Semi, 21.0 * s, x + 92.0 * s, mid - up, Color::TEXT);
        self.ink.text(cv, &artist, Weight::Regular, 16.0 * s, x + 92.0 * s, mid + 15.0 * s, Color::SOFT);
        let ty = y + 105.0 * s;
        if t.length > 1.0 {
            let gone = t.gone().min(t.length);
            let clock = |v: f32| if v >= 3600.0 { format!("{}:{:02}:{:02}", v as u32 / 3600, v as u32 / 60 % 60, v as u32 % 60) } else { format!("{}:{:02}", v as u32 / 60, v as u32 % 60) };
            let (a, b) = (clock(gone), clock(t.length));
            let end = self.ink.width(&b, Weight::Medium, 14.0 * s);
            let side = end.max(30.0 * s) + 12.0 * s;
            self.ink.text(cv, &a, Weight::Medium, 14.0 * s, x, ty, Color::SOFT);
            self.ink.text(cv, &b, Weight::Medium, 14.0 * s, x + w - end, ty, Color::SOFT);
            let line = Rect::new(x + side, ty - 2.0 * s, w - 2.0 * side, 4.0 * s);
            let over = t.seek && self.hit(Rect::new(line.x - 10.0 * s, ty - 14.0 * s, line.w + 20.0 * s, 28.0 * s), cv.clip, Act::Seek);
            cv.round(line, 2.0 * s, Color::PALE);
            let done = line.w * gone / t.length;
            cv.round(Rect { w: done, ..line }, 2.0 * s, Color::ACCENT);
            if over {
                cv.round(Rect::new(line.x + done - 7.0 * s, ty - 7.0 * s, 14.0 * s, 14.0 * s), 7.0 * s, Color::TEXT);
            }
        }
        // what the player does not offer is not shown; the middle stays in the middle
        let by = y + 157.0 * s;
        let play = if t.playing { icons::PAUSE } else { icons::PLAY };
        let all = [
            (t.shuffle.is_some(), icons::SHUFFLE, 24.0, Act::Shuffle, t.shuffle == Some(true), false),
            (true, icons::PREVIOUS, 28.0, Act::Previous, false, true),
            (true, play, 40.0, Act::PlayPause, false, true),
            (true, icons::NEXT, 28.0, Act::Next, false, true),
            (t.repeat.is_some(), icons::REPEAT, 24.0, Act::Repeat, t.repeat.is_some_and(|n| n > 0), false),
        ];
        for (i, (there, icon, size, act, on, solid)) in all.into_iter().enumerate().filter(|a| a.1.0) {
            let side = if i == 2 { 60.0 } else { 48.0 } * s;
            let cx = x + 24.0 * s + (w - 48.0 * s) * i as f32 / 4.0;
            let b = Rect::new(cx - side / 2.0, by - side / 2.0, side, side);
            // these two only turn pale, or the row would hang to one side
            let off = act == Act::Previous && !t.previous || act == Act::Next && !t.next;
            if there && !off && self.hit(b, cv.clip, act.clone()) {
                cv.round(b, side / 2.0, Color::PALE.alpha(0.6));
            }
            let (ix, iy) = (cx - size / 2.0 * s, by - size / 2.0 * s);
            let c = if on { Color::ACCENT } else if off { Color::PALE } else if solid { Color::TEXT } else { Color::SOFT };
            if solid { self.ink.solid(cv, icon, size * s, ix, iy, c) } else { self.ink.icon(cv, icon, size * s, ix, iy, c) }
            if act == Act::Repeat && t.repeat == Some(2) {
                let w = self.ink.width("1", Weight::Semi, 11.0 * s);
                self.ink.text(cv, "1", Weight::Semi, 11.0 * s, cx - w / 2.0, by, c);
            }
        }
    }

    // ---- input ----

    /// Mouse on the panel's surface. `true` when the bar below should handle it instead.
    pub(super) fn panel_mouse(&mut self, x: f32, y: f32, kind: &PointerEventKind) -> bool {
        let Some(p) = &mut self.panel else { return false };
        if p.closing {
            return true;
        }
        let act = p.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1.clone());
        // the gaps between the cards belong to the panel too
        let inside = p.cards.iter().fold(Rect::default(), |a, c| join(a, *c)).has(x, y);
        match kind {
            PointerEventKind::Leave { .. } => p.hover = None,
            PointerEventKind::Release { .. } => {
                p.drag = None;
                self.dirty = true;
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(a) = act {
                    if a == Act::Seek {
                        self.seek(x);
                    } else if matches!(a, Act::Volume | Act::Light) {
                        p.drag = Some(a);
                        self.slide(x);
                    } else {
                        self.act(a);
                    }
                } else if !inside {
                    let on_bar = self.over().is_some();
                    if !on_bar || self.panel.as_ref().is_some_and(|p| p.kind.pill()) {
                        self.close_panel();
                    }
                    return on_bar;
                }
                return false;
            }
            PointerEventKind::Axis { vertical, .. } if inside && p.kind == Kind::Menu => {
                let to = p.scroll.target + (if vertical.absolute != 0.0 { vertical.absolute as f32 * 5.0 } else { vertical.discrete as f32 * 60.0 }) * self.factor as f32;
                p.scroll.to(to);
                self.dirty = true;
                return false;
            }
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                if p.drag.is_some() {
                    self.slide(x);
                    return false;
                }
                if p.hover != act {
                    if let Some(Act::Choose(i)) = &act {
                        p.pick = *i;
                    }
                    p.hover = act;
                    self.dirty = true;
                }
            }
            _ => {}
        }
        !inside
    }

    fn seek(&mut self, x: f32) {
        let s = self.scale();
        let Some(r) = self.panel.as_ref().and_then(|p| p.hits.iter().find(|h| h.1 == Act::Seek)).map(|h| h.0) else { return };
        let to = ((x - r.x - 10.0 * s) / (r.w - 20.0 * s)).clamp(0.0, 1.0);
        if let (Some(t), Some(b)) = (&mut self.track, &mut self.bus) {
            (t.position, t.at) = (to * t.length, Instant::now());
            b.seek(t.position);
            self.dirty = true;
        }
    }

    fn slide(&mut self, x: f32) {
        let s = self.scale();
        let Some(p) = &self.panel else { return };
        let Some((r, a)) = p.hits.iter().find(|h| Some(&h.1) == p.drag.as_ref()) else { return };
        let v = ((x - r.x - 10.0 * s) / (r.w - 20.0 * s)).clamp(0.0, 1.0);
        let (n, light) = ((v * 100.0).round() as u32, *a == Act::Light);
        if light {
            self.light_x.jump(v.max(0.01));
        } else {
            self.volume_x.jump(v);
            (self.volume, self.muted) = (n, n == 0);
        }
        self.pending = Some((light, n));
        self.dirty = true;
    }

    fn sure(&mut self, a: Act) -> bool {
        let Some(p) = &mut self.panel else { return true };
        let now = Instant::now();
        if p.confirm.as_ref().is_some_and(|c| c.0 == a && c.1 > now) {
            return true;
        }
        p.confirm = Some((a, now + Duration::from_secs(4)));
        false
    }

    pub(super) fn act(&mut self, a: Act) {
        self.dirty = true;
        match a {
            Act::Choose(i) => self.choose(i),
            Act::Focus => {
                if self.timer.as_ref().is_some_and(|t| t.focus) { self.end_timer() } else { self.begin(25, true) }
            }
            Act::Shot => {
                // the panel has to be gone from the picture
                self.drop_panel();
                self.shoot = Some(Instant::now() + Duration::from_millis(250));
            }
            Act::Blue => {
                self.own(&["settings", "bluetooth"]);
                self.close_panel();
            }
            Act::Minutes(by) => {
                // small steps for short times, large ones for long times
                let step = match self.minutes as i32 + by.min(0) { 0..=9 => 1, 10..=59 => 5, _ => 15 };
                self.minutes = (self.minutes as i32 + by * step).clamp(1, 600) as u32;
            }
            Act::Begin => self.begin(self.minutes, false),
            Act::Wait => {
                if let Some(t) = &mut self.timer {
                    t.pause();
                }
            }
            Act::End => self.end_timer(),
            Act::Tab(todo) => {
                if let Some(p) = &mut self.panel {
                    p.todo = todo;
                    p.input.clear();
                }
            }
            Act::Done(i) => {
                if i < self.todo.len() {
                    self.todo.remove(i);
                    self.keep_todo();
                }
            }
            Act::PowerMenu => {
                let open = self.panel.as_ref().is_some_and(|p| p.power);
                if open && self.sure(Act::Off) {
                    self.own(&["power", "off"]);
                } else if let Some(p) = &mut self.panel {
                    p.power = true;
                    p.confirm = Some((Act::Off, Instant::now() + Duration::from_secs(4)));
                }
            }
            Act::Off if self.sure(Act::Off) => self.own(&["power", "off"]),
            Act::Restart if self.sure(Act::Restart) => self.own(&["power", "restart"]),
            Act::Off | Act::Restart => {}
            Act::Lock => {
                self.own(&["lock"]);
                self.close_panel();
            }
            Act::Sleep => {
                self.own(&["power", "sleep"]);
                self.close_panel();
            }
            Act::Settings => {
                self.own(&["settings"]);
                self.close_panel();
            }
            Act::Quiet => {
                self.quiet = !self.quiet;
                let _ = crate::config::save("notifications", if self.quiet { "silent" } else { "on" });
                if self.quiet {
                    self.notes.clear();
                }
            }
            Act::Night => {
                self.night(self.nights.is_empty());
                self.config.night = !self.nights.is_empty();
                let _ = crate::config::save("night", if self.nights.is_empty() { "off" } else { "on" });
            }
            Act::WifiPage => {
                if let Some(p) = &mut self.panel {
                    p.wifi_page = true;
                    p.wifi.iter_mut().for_each(|w| w.scan());
                }
            }
            Act::Main => {
                if let Some(p) = &mut self.panel {
                    p.input.clear();
                    if p.ask.take().is_none() {
                        p.wifi_page = false;
                    }
                }
            }
            Act::WifiPower => {
                if let Some(w) = self.panel.as_mut().and_then(|p| p.wifi.as_mut()) {
                    w.power(!w.on);
                }
            }
            Act::Join(n) => {
                let Some(p) = &mut self.panel else { return };
                let Some(w) = &mut p.wifi else { return };
                if n.connected {
                    w.leave();
                } else if n.secured && !n.known {
                    w.failed = false;
                    p.ask = Some(n);
                } else {
                    w.join(&n, "");
                }
            }
            Act::Mute => self.own(&["volume", "mute"]),
            Act::Month => {
                if let Some(p) = &mut self.panel {
                    p.month = !p.month;
                }
            }
            Act::Clear => self.past.clear(),
            Act::PlayPause | Act::Next | Act::Previous | Act::Shuffle | Act::Repeat => {
                let Some(b) = &mut self.bus else { return };
                match a {
                    Act::Shuffle => b.shuffle(),
                    Act::Repeat => b.repeat(),
                    Act::Next => b.control("Next"),
                    Act::Previous => b.control("Previous"),
                    _ => b.control("PlayPause"),
                }
            }
            Act::Heart => {
                if let (Some(t), Some(on)) = (&self.track, self.loved) {
                    self.loved = love(&t.url, !on).or(self.loved);
                }
            }
            Act::Volume | Act::Light | Act::Seek => {}
        }
    }

    pub(super) fn night(&mut self, on: bool) {
        if on != self.nights.is_empty() {
            return;
        }
        if !self.nights.is_empty() {
            self.nights.drain(..).for_each(|n| n.destroy());
        } else if let Some(m) = &self.gamma {
            self.nights = self.outputs.outputs().map(|o| night::start(m, &o, &self.qh)).collect();
        }
    }

    pub(super) fn wifi_news(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let Some(w) = &mut p.wifi else { return };
        if w.read().is_err() {
            p.wifi = None;
        } else if p.ask.as_ref().is_some_and(|a| w.list.iter().any(|n| n.connected && n.name == a.name)) {
            p.ask = None;
            p.input.clear();
        }
        self.dirty = true;
    }

    /// Things that happen by time while a panel is open. Returns when to look again.
    pub(super) fn panel_time(&mut self, now: Instant) -> Option<Instant> {
        if let Some((sym, text, at)) = self.held.clone()
            && now >= at
        {
            self.held = Some((sym, text.clone(), now + Duration::from_millis(33)));
            self.key(sym, &text);
        }
        let more = self.found_more().then(|| now + Duration::from_millis(120));
        let p = self.panel.as_mut()?;
        if p.confirm.as_ref().is_some_and(|c| now >= c.1) {
            p.confirm = None;
            self.dirty = true;
        }
        [more, p.confirm.as_ref().map(|c| c.1), self.held.as_ref().map(|h| h.2)].into_iter().flatten().min()
    }

    fn key(&mut self, sym: Keysym, text: &str) {
        self.dirty = true;
        let Some(p) = &mut self.panel else { return };
        // an empty field leaves these keys to the player
        if p.kind == Kind::Day && p.input.is_empty() {
            match sym {
                Keysym::space => return self.act(Act::PlayPause),
                Keysym::Left => return self.act(Act::Previous),
                Keysym::Right => return self.act(Act::Next),
                _ => {}
            }
        }
        let Some(p) = &mut self.panel else { return };
        let typing = p.kind == Kind::Menu || p.ask.is_some() || p.kind == Kind::Day && p.todo;
        let before = p.input.clone();
        match sym {
            Keysym::Escape => {
                if p.ask.is_some() || p.wifi_page {
                    return self.act(Act::Main);
                }
                if p.input.is_empty() || p.kind == Kind::Control {
                    return self.close_panel();
                }
                p.input.clear();
            }
            Keysym::Return | Keysym::KP_Enter => {
                if let Some(n) = p.ask.clone() {
                    // WPA passwords have 8 characters or more
                    if p.input.chars().count() >= 8
                        && let Some(w) = &mut p.wifi
                    {
                        w.join(&n, &p.input);
                    }
                } else if p.kind == Kind::Menu {
                    let i = p.pick;
                    self.choose(i);
                } else if p.kind == Kind::Day && self.todo.len() < 200
                    && let Some(t) = crate::todo::parse(&std::mem::take(&mut p.input), system::time(), &p.words)
                {
                    self.todo.push(t);
                    self.keep_todo();
                }
                return;
            }
            Keysym::BackSpace => drop(p.input.pop()),
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down if p.kind == Kind::Menu => return self.walk(sym),
            _ if typing => p.input.extend(text.chars().filter(|c| !c.is_control()).take(120usize.saturating_sub(p.input.chars().count()))),
            _ => {}
        }
        if p.kind == Kind::Menu && p.input != before {
            self.typed();
        }
    }

    pub(super) fn configure_panel(&mut self, c: &LayerSurfaceConfigure) {
        if let Some(p) = &mut self.panel {
            p.size = c.new_size;
            p.ready = true;
            p.fresh = true;
            self.dirty = true;
        }
    }
}

/// One of the large buttons of the control panel.
struct Tile {
    icon: &'static str,
    title: String,
    state: String,
    on: bool,
    /// Nothing for what only shows something
    act: Option<Act>,
}

/// "9:41" or "1:05:00"
pub fn clock(s: u32) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn join(a: Rect, b: Rect) -> Rect {
    if a.w <= 0.0 {
        return b;
    }
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, (a.x + a.w).max(b.x + b.w) - x, (a.y + a.h).max(b.y + b.h) - y)
}

/// The list of favourite songs, an ordinary playlist that every player opens.
fn favourites() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let dir = ["Music", "Müzik"].iter().map(|d| home.join(d)).find(|d| d.is_dir()).unwrap_or(home.join("Music"));
    Some(dir.join("Favourites.m3u"))
}

/// Is this song a favourite? Nothing for songs that are not files of this computer.
pub fn loved(url: &str) -> Option<bool> {
    let file = song(url)?;
    Some(std::fs::read_to_string(favourites()?).is_ok_and(|t| t.lines().any(|l| l == file)))
}

fn song(url: &str) -> Option<String> {
    let file = crate::files::ops::decode(url.strip_prefix("file://")?);
    let file = file.to_str().filter(|f| f.starts_with('/') && !f.contains('\n'))?;
    Some(file.to_string())
}

fn love(url: &str, on: bool) -> Option<bool> {
    let (file, list) = (song(url)?, favourites()?);
    let old = std::fs::read_to_string(&list).unwrap_or("#EXTM3U\n".into());
    let mut lines: Vec<&str> = old.lines().filter(|l| *l != file).collect();
    if on {
        lines.push(&file);
    }
    std::fs::create_dir_all(list.parent()?).ok()?;
    let new = list.with_extension("m3u.new");
    std::fs::write(&new, lines.join("\n") + "\n").ok()?;
    std::fs::rename(new, list).ok()?;
    Some(on)
}

impl KeyboardHandler for Shell {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.held = None;
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        let text = e.utf8.unwrap_or_default();
        self.held = Some((e.keysym, text.clone(), Instant::now() + Duration::from_millis(400)));
        self.key(e.keysym, &text);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {
        self.held = None;
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
}
