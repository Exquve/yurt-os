//! The parts that open from the bar: menu, control panel and day panel. A panel exists only while
//! it is open: its lists, pictures and connections are gone when it closes.
use super::*;
use crate::{night, wifi::{Network, Wifi}};
use smithay_client_toolkit::{seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers}, shell::wlr_layer::KeyboardInteractivity};
use smithay_client_toolkit::reexports::client::protocol::wl_keyboard;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Menu,
    Control,
    Day,
    Music,
}
impl Kind {
    /// Panels that are the pill itself, grown
    pub fn pill(self) -> bool {
        matches!(self, Kind::Day | Kind::Music)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Start(usize),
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
    /// From the day panel to the player
    Player,
}

pub struct Panel {
    pub kind: Kind,
    pub layer: LayerSurface,
    pool: SlotPool,
    pub ready: bool,
    size: (u32, u32),
    pub show: Spring,
    pub closing: bool,
    height: Spring,
    fresh: bool,
    hits: Vec<(Rect, Act)>,
    cards: Vec<Rect>,
    drawn: Rect,
    hover: Option<Act>,
    pub drag: Option<Act>,
    apps: Vec<(apps::App, Option<Option<Image>>)>,
    found: Vec<usize>,
    input: String,
    pick: usize,
    scroll: Spring,
    power: bool,
    pub confirm: Option<(Act, Instant)>,
    pub wifi: Option<Wifi>,
    wifi_page: bool,
    ask: Option<Network>,
    month: bool,
}

const MENU_W: f32 = 640.0;
pub const CONTROL_W: f32 = 400.0;
const DAY_W: f32 = 560.0;
const MUSIC_W: f32 = 440.0;
const CELL_H: f32 = 125.0;
const ROW: f32 = CELL_H + 12.0;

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
            hits: vec![], cards: vec![], drawn: Rect::default(), hover: None, drag: None, apps: vec![], found: vec![], input: String::new(), pick: 0,
            scroll: Spring::at(0.0), power: false, confirm: None, wifi: None, wifi_page: false, ask: None, month: false,
        };
        p.show.to(1.0);
        match kind {
            Kind::Menu => {
                p.apps = apps::all(&self.config.language).into_iter().map(|a| (a, None)).collect();
                p.found = (0..p.apps.len()).collect();
            }
            Kind::Control => {
                p.wifi = matches!(self.net, Net::Wifi(_) | Net::WifiOff | Net::Cable).then(Wifi::connect).flatten();
                if let Some((_, now, max)) = system::light("/sys") {
                    self.light_x.jump(now as f32 / max as f32);
                }
            }
            Kind::Music => {
                self.bus.iter_mut().for_each(|b| b.refresh());
                self.loved = self.track.as_ref().and_then(|t| loved(&t.url));
            }
            // everything is in the list now
            Kind::Day => {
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
            Kind::Music => Some((MUSIC_W * s, 226.0 * s)),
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
            Kind::Day | Kind::Music => {
                cv.glass(pill, (BAR / 2.0 + 12.0 * show) * s, s);
                cv.clip = pill;
                cv.alpha = (show * 1.6 - 0.6).max(0.0);
                let wide = if kind == Kind::Day { DAY_W } else { MUSIC_W } * s;
                let full = Rect::new(pill.x + (pill.w - wide) / 2.0, pill.y, wide, pill.h);
                if kind == Kind::Day {
                    self.day(Some(&mut cv), s, full);
                } else {
                    self.player(&mut cv, s, full);
                }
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

    fn hit(&mut self, r: Rect, clip: Rect, a: Act) -> bool {
        let r = r.cut(clip);
        let Some(p) = &mut self.panel else { return false };
        if r.w > 0.0 && r.h > 0.0 {
            p.hits.push((r, a.clone()));
        }
        p.hover == Some(a)
    }

    // ---- menu ----

    fn menu(&mut self, cv: &mut Canvas, s: f32, from: Rect, bottom: f32, show: f32) {
        let Some(p) = &mut self.panel else { return };
        let rows = p.found.len().div_ceil(4);
        let room = ((bottom / s - 24.0 - 24.0 - 56.0 - 24.0 - 24.0 - 40.0 - 24.0 + 12.0) / ROW).floor().clamp(1.0, 4.0);
        let grid = (rows as f32).clamp(1.0, room) * ROW - 12.0;
        let full = (24.0 + 56.0 + 24.0 + grid + 24.0 + 40.0 + 24.0) * s;
        if p.height.x == 0.0 {
            p.height.jump(full);
        }
        p.height.to(full);
        // keep the chosen app in sight
        let most = ((rows as f32 * ROW - 12.0 - grid) * s).max(0.0);
        p.scroll.target = p.scroll.target.clamp(0.0, most);
        let (scroll, tall, pick) = (p.scroll.x, p.height.x, p.pick);
        let grow = |a: f32, b: f32| a + (b - a) * show;
        let card = Rect::new(from.x, bottom - grow(BAR * s, tall), grow(from.w, MENU_W * s), grow(BAR * s, tall));
        p.cards.push(card);
        cv.alpha = (show * 2.0).min(1.0);
        cv.glass(card, 32.0 * s, s);
        cv.alpha = (show * 1.6 - 0.6).max(0.0);
        let whole = cv.clip;
        cv.clip = card.cut(whole);
        let (x, y, w) = (card.x + 24.0 * s, bottom - tall + 24.0 * s, (MENU_W - 48.0) * s);
        // search
        cv.round(Rect::new(x, y, w, 56.0 * s), 28.0 * s, Color::PALE.alpha(0.6));
        self.ink.icon(cv, icons::SEARCH, 22.0 * s, x + 20.0 * s, y + 17.0 * s, Color::SOFT);
        let text = self.panel.as_ref().map(|p| p.input.clone()).unwrap_or_default();
        let (tx, mid) = (x + 56.0 * s, y + 28.0 * s);
        if text.is_empty() {
            let t = self.lang.search.clone();
            self.ink.text(cv, &t, Weight::Regular, 18.0 * s, tx, mid, Color::SOFT);
        } else {
            let end = self.ink.text(cv, &text, Weight::Medium, 18.0 * s, tx, mid, Color::TEXT);
            cv.round(Rect::new(tx + end + 2.0 * s, mid - 11.0 * s, 2.0 * s, 22.0 * s), s, Color::ACCENT);
        }
        // apps
        let area = Rect::new(x, y + 80.0 * s, w, grid * s);
        let inner = cv.clip;
        cv.clip = area.cut(inner);
        let found = self.panel.as_ref().map(|p| p.found.clone()).unwrap_or_default();
        if found.is_empty() {
            let t = self.lang.nothing.clone();
            self.ink.text(cv, &t, Weight::Regular, 17.0 * s, x + 8.0 * s, area.y + 40.0 * s, Color::SOFT);
        }
        for (n, &i) in found.iter().enumerate() {
            let cell = Rect::new(x + (n % 4) as f32 * w / 4.0, area.y + (n / 4) as f32 * ROW * s - scroll, w / 4.0, CELL_H * s);
            if cell.y + cell.h < area.y || cell.y > area.y + area.h {
                continue;
            }
            let over = self.hit(cell, cv.clip, Act::Start(i));
            if over || n == pick {
                cv.round(cell, 20.0 * s, Color::PALE.alpha(if over { 0.8 } else { 0.55 }));
            }
            let side = (64.0 * s).round();
            let (ix, iy) = (cell.x + (cell.w - side) / 2.0, cell.y + 16.0 * s);
            self.app_tile(cv, s, i, Rect::new(ix, iy, side, side));
            let Some(name) = self.panel.as_ref().map(|p| p.apps[i].0.name.clone()) else { return };
            let name = self.ink.fit(&name, Weight::Medium, 16.0 * s, cell.w - 12.0 * s);
            let tw = self.ink.width(&name, Weight::Medium, 16.0 * s);
            self.ink.text(cv, &name, Weight::Medium, 16.0 * s, cell.x + (cell.w - tw) / 2.0, cell.y + 100.0 * s, Color::TEXT);
        }
        cv.clip = inner;
        // power
        let fy = bottom - 64.0 * s;
        let (r, open) = (Rect::new(x + w - 40.0 * s, fy, 40.0 * s, 40.0 * s), self.panel.as_ref().is_some_and(|p| p.power));
        let over = self.hit(r, cv.clip, Act::PowerMenu);
        cv.round(r, 20.0 * s, Color::PALE.alpha(if over || open { 1.1 } else { 0.66 }));
        self.ink.icon(cv, icons::POWER, 20.0 * s, r.x + 10.0 * s, r.y + 10.0 * s, if open { Color::ACCENT } else { Color::TEXT });
        if open {
            let mut pen = r.x - 10.0 * s;
            for (i, a) in [(icons::RESTART, Act::Restart), (icons::MOON, Act::Sleep), (icons::LOCK, Act::Lock)] {
                let r = Rect::new(pen - 40.0 * s, fy, 40.0 * s, 40.0 * s);
                let over = self.hit(r, cv.clip, a);
                cv.round(r, 20.0 * s, Color::PALE.alpha(if over { 1.1 } else { 0.66 }));
                self.ink.icon(cv, i, 20.0 * s, r.x + 10.0 * s, r.y + 10.0 * s, Color::TEXT);
                pen -= 50.0 * s;
            }
            let t = self.confirm_text().unwrap_or_default();
            self.ink.text(cv, &t, Weight::Medium, 16.0 * s, x + 4.0 * s, fy + 20.0 * s, Color::ACCENT);
        }
        cv.clip = whole;
    }

    fn app_tile(&mut self, cv: &mut Canvas, s: f32, i: usize, r: Rect) {
        let Some(p) = &mut self.panel else { return };
        let (app, icon) = &mut p.apps[i];
        let own = icons::own(&app.id);
        let icon = icon.get_or_insert_with(|| if own.is_some() { None } else { apps::icon_png(&app.icon).and_then(|b| Image::from_png(&b, r.w as i32, false)) });
        if let Some(i) = icon {
            return cv.image(i, r.x, r.y, 1.0);
        }
        cv.round(r, 18.0 * s, own.map_or(Color(52, 73, 79, 1.0), |o| o.1));
        if let Some((path, _)) = own {
            return self.ink.icon(cv, path, 34.0 * s, r.x + 15.0 * s, r.y + 15.0 * s, Color::TEXT);
        }
        let letter: String = app.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let w = self.ink.width(&letter, Weight::Semi, 30.0 * s);
        self.ink.text(cv, &letter, Weight::Semi, 30.0 * s, r.x + (r.w - w) / 2.0, r.y + r.h / 2.0, Color::TEXT);
    }

    fn confirm_text(&self) -> Option<String> {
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
        let r = card(self, cv, if light { 104.0 } else { 64.0 });
        self.slider(cv, s, r, 32.0, false);
        if light {
            self.slider(cv, s, r, 72.0, true);
        }
        cv.clip = whole;
        if wifi_page {
            let list = self.panel.as_ref().and_then(|p| p.wifi.as_ref()).map(|w| w.list.clone()).unwrap_or_default();
            let asking = self.panel.as_ref().is_some_and(|p| p.ask.is_some());
            let rows = if asking { 2 } else { list.len().clamp(1, 7) };
            let r = card(self, cv, 72.0 + rows as f32 * 50.0);
            self.networks(cv, s, r, &list[..list.len().min(7)]);
        } else {
            let wifi = self.panel.as_ref().is_some_and(|p| p.wifi.is_some());
            let night = self.gamma.is_some();
            let rows = wifi as u32 + night as u32;
            if rows > 0 {
                let r = card(self, cv, 20.0 + 44.0 * rows as f32);
                let mut mid = r.y + 32.0 * s;
                if wifi {
                    let (on, name) = self.panel.as_ref().and_then(|p| p.wifi.as_ref()).map(|w| (w.on, w.list.iter().find(|n| n.connected).map(|n| n.name.clone()))).unwrap_or_default();
                    let t = name.clone().unwrap_or(if on { self.lang.not_connected.clone() } else { self.lang.off.clone() });
                    let title = self.lang.wifi.clone();
                    self.line(cv, s, r, mid, icons::WIFI[3], &title, &t, name.is_some(), Some(icons::FORWARD), Act::WifiPage);
                    mid += 44.0 * s;
                }
                if night {
                    let on = !self.nights.is_empty();
                    let (title, t) = (self.lang.night.clone(), if on { self.lang.on.clone() } else { self.lang.off.clone() });
                    self.line(cv, s, r, mid, icons::MOON, &title, &t, on, None, Act::Night);
                }
                cv.clip = whole;
            }
            let r = card(self, cv, 64.0);
            // two halves on one line: notifications, and the battery when there is one
            let (title, t) = (self.lang.notifications.clone(), if self.quiet { self.lang.silent.clone() } else { self.lang.on.clone() });
            let half = Rect { w: r.w / 2.0, ..r };
            let over = self.hit(half, cv.clip, Act::Quiet);
            if over {
                cv.round(half, 32.0 * s, Color::PALE.alpha(0.4));
            }
            self.half(cv, s, half, icons::BELL, &title, &t, !self.quiet);
            if let Some(b) = self.battery {
                let left = if b.full { Some(self.lang.plugged.clone()) } else if b.charging { Some(self.lang.charging.clone()) } else { system::battery_minutes("/sys").map(|m| self.lang.time_left(m)) };
                let (t, big) = (left.unwrap_or(self.lang.battery.clone()), self.lang.percent(b.percent));
                self.half(cv, s, Rect { x: r.x + r.w / 2.0, ..half }, icons::BOLT, &t, &big, b.charging);
            }
        }
        cv.clip = whole;
        cv.alpha = 1.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn half(&mut self, cv: &mut Canvas, s: f32, r: Rect, icon: &'static str, small: &str, big: &str, on: bool) {
        let mid = r.y + r.h / 2.0;
        self.ink.icon(cv, icon, 20.0 * s, r.x + 20.0 * s, mid - 10.0 * s, if on { Color::ACCENT } else { Color::SOFT });
        let small = self.ink.fit(small, Weight::Regular, 13.0 * s, r.w - 64.0 * s);
        self.ink.text(cv, &small, Weight::Regular, 13.0 * s, r.x + 52.0 * s, mid - 10.0 * s, Color::SOFT);
        self.ink.text(cv, big, Weight::Semi, 16.0 * s, r.x + 52.0 * s, mid + 9.0 * s, Color::TEXT);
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

    fn slider(&mut self, cv: &mut Canvas, s: f32, card: Rect, at: f32, light: bool) {
        let mid = card.y + at * s;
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
        self.ink.icon(cv, icon, 22.0 * s, card.x + 22.0 * s, mid - 11.0 * s, Color::TEXT);
        let (x, w) = (card.x + 58.0 * s, 264.0 * s);
        self.hit(Rect::new(x - 10.0 * s, mid - 20.0 * s, w + 20.0 * s, 40.0 * s), cv.clip, if light { Act::Light } else { Act::Volume });
        if !light {
            self.hit(Rect::new(card.x + 8.0 * s, mid - 20.0 * s, 40.0 * s, 40.0 * s), cv.clip, Act::Mute);
        }
        let bar = |from: f32, to: f32| Rect::new(x + w * from, mid - 2.0 * s, (w * (to - from)).max(0.0), 4.0 * s);
        cv.round(bar(0.0, 1.0), 2.0 * s, Color::PALE);
        // white up to 80%, orange above
        cv.round(bar(0.0, v.min(0.8)), 2.0 * s, if muted { Color::SOFT } else { Color::TEXT });
        if v > 0.8 && !muted {
            cv.round(bar(0.8, v), 2.0 * s, Color::ACCENT);
        }
        cv.round(Rect::new(x + w * v - 8.0 * s, mid - 8.0 * s, 16.0 * s, 16.0 * s), 8.0 * s, if muted { Color::SOFT } else { Color::TEXT });
        let t = self.lang.percent((v * 100.0).round() as u32);
        let tw = self.ink.width(&t, Weight::Medium, 15.0 * s);
        self.ink.text(cv, &t, Weight::Medium, 15.0 * s, card.x + card.w - 18.0 * s - tw, mid, Color::SOFT);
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
        let notes: Vec<(String, Note)> = self.past.iter().rev().take(4).cloned().collect();
        let mut h = top.max(26.0 + 72.0) + 20.0;
        let music_y = h;
        if music.is_some() {
            h += 72.0;
        }
        let list_y = h;
        h += if notes.is_empty() { 34.0 } else { notes.len() as f32 * 58.0 };
        let total = (h + 20.0) * s;
        let Some(cv) = cv else { return total };
        let (x, y) = (r.x + 30.0 * s, r.y);
        let day = self.lang.days[n.weekday].clone();
        let day = self.ink.fit(&day, Weight::Semi, 40.0 * s, 215.0 * s);
        self.ink.text(cv, &day, Weight::Semi, 40.0 * s, x, y + 50.0 * s, Color::TEXT);
        let date = self.lang.long_date(n.day, n.month, n.year);
        self.ink.text(cv, &date, Weight::Regular, 17.0 * s, x, y + 84.0 * s, Color::SOFT);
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
            let (weight, c) = if sel { (Weight::Semi, Color(30, 19, 11, 1.0)) } else { (Weight::Medium, if out { Color::SOFT.alpha(0.5) } else { Color::TEXT }) };
            let w = self.ink.width(&t, weight, 16.0 * s);
            self.ink.text(cv, &t, weight, 16.0 * s, cx - w / 2.0, cy, c);
        }
        if let Some(t) = music {
            let my = y + music_y * s;
            let song = Rect::new(x - 8.0 * s, my - 6.0 * s, r.w - (44.0 + 100.0) * s, 64.0 * s);
            if self.hit(song, cv.clip, Act::Player) {
                cv.round(song, 32.0 * s, Color::PALE.alpha(0.3));
            }
            self.cover(cv, 1.0, &t, 52.0 * s, 26.0 * s, x, my);
            let (tx, w) = (x + 66.0 * s, r.w - (60.0 + 66.0 + 100.0) * s);
            let title = self.ink.fit(&t.title, Weight::Semi, 17.0 * s, w);
            let tw = self.ink.text(cv, &title, Weight::Semi, 17.0 * s, tx, my + 17.0 * s, Color::TEXT);
            let artist = self.ink.fit(&t.artist, Weight::Regular, 15.0 * s, (w - tw - 8.0 * s).max(1.0));
            if w - tw > 50.0 * s {
                self.ink.text(cv, &artist, Weight::Regular, 15.0 * s, tx + tw + 8.0 * s, my + 17.0 * s, Color::SOFT);
            }
            self.progress(cv, 1.0, &t, s, Rect::new(tx, my + 38.0 * s, w, 3.0 * s));
            for (i, icon, a, size) in [(1.0, if t.playing { icons::PAUSE } else { icons::PLAY }, Act::PlayPause, 28.0), (0.0, icons::NEXT, Act::Next, 24.0)] {
                let b = Rect::new(r.x + r.w - (30.0 + 40.0 + i * 46.0) * s, my + 4.0 * s, 44.0 * s, 44.0 * s);
                if self.hit(b, cv.clip, a) {
                    cv.round(b, 22.0 * s, Color::PALE.alpha(0.6));
                }
                self.ink.solid(cv, icon, size * s, b.x + (22.0 - size / 2.0) * s, b.y + (22.0 - size / 2.0) * s, Color::TEXT);
            }
        }
        let mut ny = y + list_y * s;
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

    // ---- player ----

    /// The song, how far it is, and everything its player can do.
    fn player(&mut self, cv: &mut Canvas, s: f32, r: Rect) {
        let Some(t) = self.track.clone() else { return };
        let (x, y, w) = (r.x + 20.0 * s, r.y + 20.0 * s, r.w - 40.0 * s);
        self.cover(cv, 1.0, &t, 76.0 * s, 22.0 * s, x, y);
        let mid = y + 38.0 * s;
        self.wave(cv, 1.0, &t, s, x + w - 38.0 * s, mid, 30.0);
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
                p.scroll.target += (if vertical.absolute != 0.0 { vertical.absolute as f32 * 5.0 } else { vertical.discrete as f32 * 60.0 }) * self.factor as f32;
                self.dirty = true;
                return false;
            }
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                if p.drag.is_some() {
                    self.slide(x);
                    return false;
                }
                if p.hover != act {
                    if let Some(Act::Start(i)) = &act {
                        p.pick = p.found.iter().position(|f| f == i).unwrap_or(p.pick);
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
            Act::Start(i) => {
                if let Some((app, _)) = self.panel.as_ref().and_then(|p| p.apps.get(i)) {
                    crate::sleep::start(app, None);
                }
                self.close_panel();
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
            Act::Player => self.toggle_panel(Kind::Music),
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
        let p = self.panel.as_mut()?;
        if p.confirm.as_ref().is_some_and(|c| now >= c.1) {
            p.confirm = None;
            self.dirty = true;
        }
        [p.confirm.as_ref().map(|c| c.1), self.held.as_ref().map(|h| h.2)].into_iter().flatten().min()
    }

    fn key(&mut self, sym: Keysym, text: &str) {
        self.dirty = true;
        let s = self.scale();
        let Some(p) = &mut self.panel else { return };
        if p.kind == Kind::Music {
            match sym {
                Keysym::space => return self.act(Act::PlayPause),
                Keysym::Left => return self.act(Act::Previous),
                Keysym::Right => return self.act(Act::Next),
                _ => {}
            }
        }
        let Some(p) = &mut self.panel else { return };
        let typing = p.kind == Kind::Menu || p.ask.is_some();
        let before = p.input.clone();
        match sym {
            Keysym::Escape => {
                if p.ask.is_some() || p.wifi_page {
                    return self.act(Act::Main);
                }
                if p.input.is_empty() || p.kind != Kind::Menu {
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
                } else if p.kind == Kind::Menu
                    && let Some(&i) = p.found.get(p.pick)
                {
                    self.act(Act::Start(i));
                }
                return;
            }
            Keysym::BackSpace => drop(p.input.pop()),
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down if p.kind == Kind::Menu => {
                let last = p.found.len().saturating_sub(1);
                p.pick = match sym {
                    Keysym::Left => p.pick.saturating_sub(1),
                    Keysym::Right => p.pick + 1,
                    Keysym::Up => p.pick.checked_sub(4).unwrap_or(p.pick),
                    _ if p.pick + 4 <= last || p.pick / 4 == last / 4 => p.pick + if p.pick / 4 == last / 4 { 0 } else { 4 },
                    _ => last,
                }
                .min(last);
                p.hover = None;
                let row = (p.pick / 4) as f32 * ROW * s;
                let seen = p.height.target - (192.0 - 12.0) * s;
                p.scroll.target = p.scroll.target.clamp((row + ROW * s - seen).max(0.0), row.max(0.0));
                return;
            }
            _ if typing => p.input.extend(text.chars().filter(|c| !c.is_control()).take(63usize.saturating_sub(p.input.chars().count()))),
            _ => {}
        }
        if p.kind == Kind::Menu && p.input != before {
            let list: Vec<apps::App> = p.apps.iter().map(|a| a.0.clone()).collect();
            p.found = apps::search(&list, &p.input);
            p.pick = 0;
            p.scroll.target = 0.0;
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
