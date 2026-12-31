//! The window our own apps share. An app draws everything again when something changes and names
//! what can be clicked while it draws; between changes the window does nothing.
use crate::{apps, config::Config, control, draw::{Canvas, Color, Image, Ink, Rect, Weight}, icons, lang::Lang, windows::{HasWindows, Window as Open, Windows}};
use smithay_client_toolkit::{
    compositor::{Region, CompositorHandler, CompositorState, FrameCallbackData},
    data_device_manager::{DataDeviceManagerState, WritePipe, data_device::{DataDevice, DataDeviceHandler}, data_offer::{DataOfferHandler, DragOffer}, data_source::{CopyPasteSource, DataSourceHandler}},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        client::{Connection, QueueHandle, globals::registry_queue_init, protocol::{wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface}},
        protocols::{wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, xdg::shell::client::xdg_toplevel::ResizeEdge},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager},
    },
    shell::{WaylandSurface, xdg::{XdgShell, XdgSurface, window::{Window, WindowConfigure, WindowDecorations, WindowHandler}}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
pub use smithay_client_toolkit::seat::keyboard::Keysym;
use std::{io::{Read, Write}, os::{fd::{AsFd, AsRawFd}, unix::net::UnixStream}, sync::{Arc, mpsc::{Receiver, Sender, channel}}, time::{Duration, Instant}};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1;

pub trait App: Sized + 'static {
    /// What a click can do
    type Act: Clone + PartialEq + 'static;
    const ID: &'static str;
    /// Width and height in design pixels
    const SIZE: (f32, f32);
    fn title(&self) -> &'static str;
    fn draw(&mut self, ui: &mut Ui<Self::Act>);
    fn act(&mut self, a: Self::Act, cx: &mut Cx);
    fn key(&mut self, _: Keysym, _text: &str, _ctrl: bool, _: &mut Cx) {}
    /// Files or text brought by a second click, a scroll wheel and so on
    fn double(&mut self, _: Self::Act, _: &mut Cx) {}
    fn right(&mut self, _: Option<Self::Act>, _: &mut Cx) {}
    /// Where on a thing with `drag` the pointer is, 0 to 1
    fn slide(&mut self, _: Self::Act, _: f32, _: &mut Cx) {}
    /// The button was let go after `slide`
    fn dropped(&mut self) {}
    /// Says whether the wheel did something else than scroll.
    fn wheel(&mut self, _: f32, _: &mut Cx) -> bool {
        false
    }
    /// How often `tick` runs, never when nothing has to be looked up
    fn every(&self) -> Option<Duration> {
        None
    }
    /// Says whether something changed.
    fn tick(&mut self, _: &mut Cx) -> bool {
        false
    }
    /// The window is to be closed. Says whether it may.
    fn closing(&mut self) -> bool {
        true
    }
    /// What `Cx::paste` asked for
    fn pasted(&mut self, _: String, _: &mut Cx) {}
    /// A worker thread has news
    fn woke(&mut self, _: &mut Cx) {}
    /// Draws only what `Cx::part` was said for, over the last drawing of the whole window. Returns the place in screen pixels.
    fn draw_part(&mut self, _: &mut Canvas) -> Rect {
        Rect::new(0.0, 0.0, 0.0, 0.0)
    }
    /// Whether `Cx::part` may be said soon, so that the drawing must be kept
    fn parts(&self) -> bool {
        false
    }
}

/// What an app can use besides drawing.
pub struct Cx<'a> {
    pub windows: &'a [Open],
    pub ctrl: bool,
    pub shift: bool,
    pub wake: &'a Wake,
    pub lang: &'a Lang,
    pub scroll: &'a mut f32,
    pub close: bool,
    /// Text for the clipboard, or the wish to have what is in it
    pub copy: Option<String>,
    pub paste: bool,
    pub ink: &'a mut Ink,
    /// Pointer, scale and window height in screen pixels
    pub mouse: (f32, f32),
    pub scale: f32,
    pub height: f32,
    /// The size of texts from the settings
    pub size: f32,
    /// A language the window should speak from now on
    pub speak: Option<String>,
    /// Nothing in the window changed, so it need not be drawn again
    pub same: bool,
    /// Only that changed which `draw_part` draws
    pub part: bool,
}

/// Lets a worker thread wake the window.
pub struct Wake(UnixStream);
impl Wake {
    pub fn copy(&self) -> Option<Wake> {
        self.0.try_clone().ok().map(Wake)
    }
    pub fn now(&self) {
        let _ = (&self.0).write(&[1]);
    }
}

#[derive(Clone, PartialEq)]
pub enum Hit<A> {
    Close,
    Minimise,
    App(A),
    Drag(A),
}

pub struct Ui<'a, 'c, A> {
    pub cv: &'a mut Canvas<'c>,
    pub ink: &'a mut Ink,
    pub lang: &'a Lang,
    pub windows: &'a [Open],
    /// Screen pixels in one design pixel
    pub s: f32,
    /// Size in design pixels
    pub w: f32,
    pub h: f32,
    /// How far the content is scrolled, and how far it may be
    pub scroll: f32,
    pub deepest: f32,
    mouse: Option<(f32, f32)>,
    hits: &'a mut Vec<(Rect, Hit<A>)>,
}

/// Dark text on the accent colour
pub const DARK: Color = Color(30, 19, 11, 1.0);
pub const CARD: Color = Color(243, 241, 236, 0.09);

/// All sizes here are design pixels.
impl<A: Clone + PartialEq> Ui<'_, '_, A> {
    fn px(&self, r: Rect) -> Rect {
        Rect::new(r.x * self.s, r.y * self.s, r.w * self.s, r.h * self.s)
    }
    pub fn over(&self, r: Rect) -> bool {
        let seen = self.px(r).cut(self.cv.clip);
        self.mouse.is_some_and(|m| seen.has(m.0, m.1))
    }
    pub fn round(&mut self, r: Rect, radius: f32, c: Color) {
        let p = self.px(r);
        self.cv.round(p, radius * self.s, c);
    }
    /// Returns the width.
    pub fn text(&mut self, t: &str, w: Weight, size: f32, x: f32, mid: f32, c: Color) -> f32 {
        self.ink.text(self.cv, t, w, size * self.s, x * self.s, mid * self.s, c) / self.s
    }
    pub fn right(&mut self, t: &str, w: Weight, size: f32, x: f32, mid: f32, c: Color) {
        let width = self.width(t, w, size);
        self.text(t, w, size, x - width, mid, c);
    }
    pub fn centre(&mut self, t: &str, w: Weight, size: f32, r: Rect, c: Color) {
        let t = self.fit(t, w, size, r.w);
        let width = self.width(&t, w, size);
        self.text(&t, w, size, r.x + (r.w - width) / 2.0, r.y + r.h / 2.0, c);
    }
    pub fn width(&mut self, t: &str, w: Weight, size: f32) -> f32 {
        self.ink.width(t, w, size * self.s) / self.s
    }
    pub fn fit(&mut self, t: &str, w: Weight, size: f32, max: f32) -> String {
        self.ink.fit(t, w, size * self.s, max * self.s)
    }
    /// Breaks a text into lines.
    pub fn lines(&mut self, t: &str, size: f32, max: f32) -> Vec<String> {
        let (mut out, mut line) = (vec![], String::new());
        for w in t.split_whitespace() {
            let longer = if line.is_empty() { w.to_string() } else { format!("{line} {w}") };
            if line.is_empty() || self.width(&longer, Weight::Regular, size) <= max {
                line = longer;
            } else {
                out.push(std::mem::replace(&mut line, w.to_string()));
            }
        }
        out.push(line);
        out.into_iter().map(|l| self.fit(&l, Weight::Regular, size, max)).collect()
    }
    pub fn icon(&mut self, path: &'static str, size: f32, x: f32, y: f32, c: Color) {
        self.ink.icon(self.cv, path, size * self.s, x * self.s, y * self.s, c)
    }
    pub fn hit(&mut self, r: Rect, a: A) -> bool {
        self.place(r, Hit::App(a))
    }
    /// Something to pull with the pointer: `slide` tells where it is.
    pub fn drag(&mut self, r: Rect, a: A) {
        self.place(r, Hit::Drag(a));
    }
    fn place(&mut self, r: Rect, h: Hit<A>) -> bool {
        let seen = self.px(r).cut(self.cv.clip);
        if seen.w > 0.0 && seen.h > 0.0 {
            self.hits.push((seen, h));
        }
        self.over(r)
    }
    /// Everything until the next `clip` stays inside `r`.
    pub fn clip(&mut self, r: Option<Rect>) {
        self.cv.clip = r.map_or(Rect::new(0.0, 0.0, self.cv.w as f32, self.cv.h as f32), |r| self.px(r));
    }

    /// A coloured tile with one of our icons.
    pub fn tile(&mut self, icon: &'static str, r: Rect, c: Color) {
        self.round(r, r.w * 0.28, c);
        self.icon(icon, r.w * 0.55, r.x + r.w * 0.225, r.y + r.h * 0.225, Color::TEXT);
    }
    /// `kept` remembers the picture between draws.
    pub fn app_icon(&mut self, app: &apps::App, kept: &mut Option<Option<Image>>, r: Rect) {
        if let Some((icon, c)) = icons::own(&app.id) {
            return self.tile(icon, r, c);
        }
        let size = (r.w * self.s) as i32;
        if kept.as_ref().is_none_or(|k| k.as_ref().is_some_and(|i| i.size != size)) {
            *kept = Some(apps::icon_png(&app.icon).and_then(|b| Image::from_png(&b, size, false)));
        }
        if let Some(Some(i)) = kept {
            return self.cv.image(i, r.x * self.s, r.y * self.s, 1.0);
        }
        self.round(r, r.w * 0.28, Color(52, 73, 79, 1.0));
        let letter: String = app.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        self.centre(&letter, Weight::Semi, r.w * 0.45, r, Color::TEXT);
    }
    /// A line of values from 0 to 1, the newest at the right.
    pub fn graph(&mut self, r: Rect, v: &[f32], room: usize) {
        let p = self.px(r);
        self.cv.graph(p, v, room, self.s);
    }
    pub fn photo(&mut self, p: &crate::draw::Photo, r: Rect, radius: f32) {
        let to = self.px(r);
        self.cv.photo(p, to, radius * self.s);
    }
    /// A line to type in.
    pub fn field(&mut self, r: Rect, icon: Option<&'static str>, text: &str, empty: &str) {
        self.field_with(r, icon, text, empty, "", false);
    }
    /// `tail` stands after the cursor; a marked text goes away with the next letter.
    pub fn field_with(&mut self, r: Rect, icon: Option<&'static str>, text: &str, empty: &str, tail: &str, marked: bool) {
        self.round(r, r.h / 2.0, Color::TEXT.alpha(0.1));
        let mut x = r.x + 18.0;
        if let Some(i) = icon {
            self.icon(i, 18.0, x, r.y + r.h / 2.0 - 9.0, Color::SOFT);
            x += 28.0;
        }
        let (mid, room) = (r.y + r.h / 2.0, r.x + r.w - 18.0 - x - self.width(tail, Weight::Medium, 16.0));
        // the end of a long text stays in view
        let mut t = text;
        while self.width(t, Weight::Medium, 16.0) > room {
            let mut c = t.chars();
            c.next();
            t = c.as_str();
        }
        if marked {
            let w = self.width(t, Weight::Medium, 16.0);
            self.round(Rect::new(x - 3.0, mid - 12.0, w + 6.0, 24.0), 7.0, Color::ACCENT.alpha(0.45));
        }
        let w = if text.is_empty() { self.text(empty, Weight::Medium, 16.0, x, mid, Color::SOFT); 0.0 } else { self.text(t, Weight::Medium, 16.0, x, mid, Color::TEXT) };
        self.text(tail, Weight::Medium, 16.0, x + w + 2.0, mid, Color::SOFT);
        if !marked {
            self.round(Rect::new(x + w, mid - 10.0, 2.0, 20.0), 1.0, Color::ACCENT);
        }
    }

    pub fn button(&mut self, t: &str, r: Rect, a: A) {
        let over = self.hit(r, a);
        self.round(r, r.h / 2.0, Color::TEXT.alpha(if over { 0.22 } else { 0.12 }));
        self.centre(t, Weight::Semi, 15.0, r, Color::TEXT);
    }
    /// A few choices beside each other, ending at `x`. Returns the width.
    pub fn choice(&mut self, all: &[(&str, A)], on: usize, x: f32, mid: f32) -> f32 {
        let size: Vec<f32> = all.iter().map(|a| self.width(a.0, Weight::Semi, 15.0) + 34.0).collect();
        let full = size.iter().sum::<f32>() + 8.0;
        self.round(Rect::new(x - full, mid - 21.0, full, 42.0), 21.0, Color::TEXT.alpha(0.1));
        let mut at = x - full + 4.0;
        for (i, (t, a)) in all.iter().enumerate() {
            let r = Rect::new(at, mid - 17.0, size[i], 34.0);
            let over = self.hit(r, a.clone());
            if i == on {
                self.round(r, 17.0, Color::ACCENT);
            } else if over {
                self.round(r, 17.0, Color::TEXT.alpha(0.08));
            }
            self.centre(t, Weight::Semi, 15.0, r, if i == on { DARK } else { Color::SOFT });
            at += size[i];
        }
        full
    }
    /// The keyboards by name, in two rows that both end at `x`; the first row is centred on `mid`.
    pub fn keyboards(&mut self, now: &str, act: fn(&'static str) -> A, x: f32, mid: f32) {
        let now = now.split(',').next().unwrap_or("us");
        for (row, part) in [&crate::config::KEYBOARDS[..3], &crate::config::KEYBOARDS[3..]].into_iter().enumerate() {
            let all: Vec<(&str, A)> = part.iter().map(|k| (k.0, act(k.1))).collect();
            self.choice(&all, part.iter().position(|k| k.1 == now).unwrap_or(usize::MAX), x, mid + row as f32 * 48.0);
        }
    }
    pub fn switch(&mut self, on: bool, x: f32, mid: f32, a: A) {
        let r = Rect::new(x - 56.0, mid - 16.0, 56.0, 32.0);
        self.hit(r, a);
        self.round(r, 16.0, if on { Color::ACCENT } else { Color::TEXT.alpha(0.18) });
        self.round(Rect::new(if on { x - 28.0 } else { x - 52.0 }, mid - 12.0, 24.0, 24.0), 12.0, if on { DARK } else { Color::TEXT });
    }
    /// White up to 80 percent, orange above.
    pub fn slider(&mut self, v: f32, r: Rect, a: A) {
        let mid = r.y + r.h / 2.0;
        self.place(Rect::new(r.x, r.y, r.w, r.h), Hit::Drag(a));
        self.round(Rect::new(r.x, mid - 2.0, r.w, 4.0), 2.0, Color::PALE);
        self.round(Rect::new(r.x, mid - 2.0, r.w * v.min(0.8), 4.0), 2.0, Color::TEXT);
        if v > 0.8 {
            self.round(Rect::new(r.x + r.w * 0.8, mid - 2.0, r.w * (v - 0.8), 4.0), 2.0, Color::ACCENT);
        }
        self.round(Rect::new(r.x + r.w * v - 8.0, mid - 8.0, 16.0, 16.0), 8.0, Color::TEXT);
    }
    /// The buttons at the top right. Returns the place left of them.
    pub fn window_buttons(&mut self, mid: f32) -> f32 {
        for (i, (h, icon)) in [(Hit::Close, icons::CROSS), (Hit::Minimise, icons::MINUS)].into_iter().enumerate() {
            let r = Rect::new(self.w - 52.0 - i as f32 * 44.0, mid - 18.0, 36.0, 36.0);
            let over = self.place(r, h);
            self.round(r, 18.0, Color::TEXT.alpha(if over { 0.2 } else { 0.09 }));
            self.icon(icon, 16.0, r.x + 10.0, r.y + 10.0, Color::TEXT);
        }
        self.w - 112.0
    }
}

struct Host<A: App> {
    registry: RegistryState,
    compositor: CompositorState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    window: Window,
    pool: SlotPool,
    cursor: Option<CursorShapeManager>,
    shape: Option<(WpCursorShapeDeviceV1, Shape)>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    seat: Option<wl_seat::WlSeat>,
    serial: u32,
    windows: Vec<Open>,
    app: A,
    ink: Ink,
    lang: Lang,
    text_size: f32,
    wake: Wake,
    size: (u32, u32),
    /// Size before it was made as large as the screen
    normal: (u32, u32),
    max: bool,
    factor: i32,
    ready: bool,
    waiting: bool,
    dirty: bool,
    part: bool,
    /// The window as it was last drawn whole, for an app that changes a part of it often
    kept: Vec<u8>,
    end: bool,
    scroll: f32,
    /// Where the wheel wants to go; the content glides there
    goal: Option<f32>,
    moved: Instant,
    still: bool,
    deepest: f32,
    ctrl: bool,
    shift: bool,
    mouse: Option<(f32, f32)>,
    over: Option<Hit<A::Act>>,
    hits: Vec<(Rect, Hit<A::Act>)>,
    drag: Option<(Rect, A::Act)>,
    clicked: Option<(Instant, Option<Hit<A::Act>>)>,
    held: Option<(Keysym, String, Instant)>,
    data: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    /// What was copied here, while nobody else has copied something
    copied: Option<(CopyPasteSource, Arc<str>)>,
    pasted: (Sender<String>, Receiver<String>),
    /// The last key or click: only those may copy
    input: u32,
    to_copy: Option<String>,
}

/// Runs an app in a window until it is closed.
pub fn run<A: App>(make: impl FnOnce(&Wake, &Lang) -> A) -> Result<(), String> {
    let e = |e: &dyn std::fmt::Display| e.to_string();
    let conn = Connection::connect_to_env().map_err(|x| format!("no desktop: {x}"))?;
    let (globals, mut queue) = registry_queue_init::<Host<A>>(&conn).map_err(|x| e(&x))?;
    let qh = queue.handle();
    let config = Config::load();
    let lang = Lang::load_apps(&config.language);
    crate::ground::load(&config.wallpaper);
    let (compositor, shm, xdg) = (
        CompositorState::bind(&globals, &qh).map_err(|x| e(&x))?,
        Shm::bind(&globals, &qh).map_err(|x| e(&x))?,
        XdgShell::bind(&globals, &qh).map_err(|x| e(&x))?,
    );
    let _windows = globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, Windows).ok();
    let (mine, theirs) = UnixStream::pair().map_err(|x| e(&x))?;
    for s in [&mine, &theirs] {
        s.set_nonblocking(true).map_err(|x| e(&x))?;
    }
    let wake = Wake(theirs);
    let app = make(&wake, &lang);
    let window = xdg.create_window(compositor.create_surface(&qh), WindowDecorations::RequestClient, &qh);
    window.set_app_id(A::ID);
    window.set_title(lang.t(app.title()));
    let mut s = Host {
        registry: RegistryState::new(&globals),
        compositor,
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm).map_err(|x| e(&x))?,
        shm,
        window,
        cursor: CursorShapeManager::bind(&globals, &qh).ok(),
        shape: None,
        pointer: None,
        keyboard: None,
        seat: None,
        serial: 0,
        windows: vec![],
        app,
        ink: Ink::new(),
        lang,
        text_size: config.size,
        wake,
        size: (0, 0),
        normal: (0, 0),
        max: false,
        factor: 1,
        ready: false,
        waiting: false,
        dirty: true,
        part: false,
        kept: vec![],
        end: false,
        scroll: 0.0,
        goal: None,
        moved: Instant::now(),
        still: Config::load().reduced_motion,
        deepest: 0.0,
        ctrl: false,
        shift: false,
        mouse: None,
        over: None,
        hits: vec![],
        drag: None,
        clicked: None,
        held: None,
        data: DataDeviceManagerState::bind(&globals, &qh).ok(),
        device: None,
        copied: None,
        pasted: channel(),
        input: 0,
        to_copy: None,
    };
    queue.roundtrip(&mut s).map_err(|x| e(&x))?;
    // the screen is known now: the design is for one 1080 pixels high
    if let Some(i) = s.outputs.outputs().next().and_then(|o| s.outputs.info(&o)) {
        s.factor = i.scale_factor.max(1);
    }
    let (k, room) = (s.scale() / s.factor as f32, s.screen());
    s.normal = (((A::SIZE.0 * k) as u32).min(room.0), ((A::SIZE.1 * k) as u32).min(room.1));
    s.window.set_min_size(Some(((A::SIZE.0 * k * 0.6) as u32, (A::SIZE.1 * k * 0.5) as u32)));
    s.window.wl_surface().set_buffer_scale(s.factor);
    s.window.commit();

    let mut next = Instant::now();
    while !s.end {
        queue.dispatch_pending(&mut s).map_err(|x| e(&x))?;
        let now = Instant::now();
        // the app may be in more of a hurry than before
        if let Some(d) = s.app.every() {
            next = next.min(now + d);
        }
        if let Some((sym, text, at)) = s.held.clone()
            && now >= at
        {
            s.held = Some((sym, text.clone(), now + Duration::from_millis(33)));
            s.with(|a, c| a.key(sym, &text, c.ctrl, c));
        }
        if s.app.every().is_some_and(|d| {
            let due = now >= next;
            if due {
                next = now + d;
            }
            due
        }) {
            let (was, mut changed) = (s.dirty, false);
            s.with(|a, c| changed = a.tick(c));
            s.dirty = was || changed;
        }
        if (s.dirty || s.part || s.goal.is_some()) && s.ready && !s.waiting {
            s.glide();
            s.draw(&qh);
        }
        conn.flush().map_err(|x| e(&x))?;
        let mut wait = s.app.every().map(|_| next);
        if let Some(h) = &s.held {
            wait = Some(wait.map_or(h.2, |w| w.min(h.2)));
        }
        let wait = wait.map_or(-1, |w| w.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [guard.connection_fd().as_fd().as_raw_fd(), mine.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: `fds` is an array of two valid entries.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) } <= 0 {
            continue;
        }
        if fds[0].revents != 0 {
            use smithay_client_toolkit::reexports::client::backend::WaylandError;
            if let Err(x) = guard.read()
                && !matches!(&x, WaylandError::Io(i) if i.kind() == std::io::ErrorKind::WouldBlock)
            {
                return Err(x.to_string());
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            let mut b = [0u8; 64];
            while (&mine).read(&mut b).is_ok_and(|n| n > 0) {}
            s.with(|a, c| a.woke(c));
            while let Ok(t) = s.pasted.1.try_recv() {
                s.with(|a, c| a.pasted(t, c));
            }
        }
        if let Some(t) = s.to_copy.take()
            && let (Some(m), Some(d)) = (&s.data, &s.device)
        {
            let source = m.create_copy_paste_source(&qh, TEXTS);
            source.set_selection(d, s.input);
            s.copied = Some((source, t.into()));
        }
    }
    if s.copied.is_some() {
        // what was copied can still be pasted for a while, without the window and its memory
        s.pool = SlotPool::new(4096, &s.shm).map_err(|x| e(&x))?;
        s.ink = Ink::new();
        s.window.wl_surface().attach(None, 0, 0);
        s.window.commit();
        let end = Instant::now() + Duration::from_secs(180);
        while s.copied.is_some() && Instant::now() < end {
            conn.flush().map_err(|x| e(&x))?;
            if let Some(guard) = queue.prepare_read() {
                let mut fd = libc::pollfd { fd: guard.connection_fd().as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
                // SAFETY: `fd` is one valid entry.
                if unsafe { libc::poll(&mut fd, 1, 10_000) } > 0 {
                    let _ = guard.read();
                }
            }
            queue.dispatch_pending(&mut s).map_err(|x| e(&x))?;
        }
    }
    Ok(())
}

/// Tells the bar that the settings file changed.
pub fn reload() {
    control::tell("reload");
}

impl<A: App> Host<A> {
    /// Room for the shadow around the window, in the units of the desktop.
    fn margin(&self) -> i32 {
        if self.max { 0 } else { (36.0 * self.scale() / self.factor as f32) as i32 }
    }
    fn screen(&self) -> (u32, u32) {
        let size = self.outputs.outputs().filter_map(|o| self.outputs.info(&o)?.logical_size).next().unwrap_or((1920, 1080));
        ((size.0 as f32 * 0.96) as u32, (size.1 as f32 * 0.86) as u32)
    }
    fn scale(&self) -> f32 {
        let h = self.outputs.outputs().filter_map(|o| self.outputs.info(&o)?.logical_size).next().map_or(1080, |s| s.1);
        crate::draw::scale(h, self.text_size) * self.factor as f32
    }
    /// Runs one of the app's functions and draws again.
    fn with(&mut self, f: impl FnOnce(&mut A, &mut Cx)) {
        let (title, at) = (self.app.title(), self.scroll);
        let (scale, height) = (self.scale(), (self.size.1 as i32 * self.factor) as f32);
        let mut cx = Cx { size: self.text_size, mouse: self.mouse.unwrap_or_default(), scale, height, windows: &self.windows, ctrl: self.ctrl, shift: self.shift, wake: &self.wake, lang: &self.lang, scroll: &mut self.scroll, close: false, copy: None, paste: false, speak: None, same: false, part: false, ink: &mut self.ink };
        f(&mut self.app, &mut cx);
        let (size, paste, speak, same) = (cx.size, cx.paste, cx.speak.take(), cx.same || cx.part);
        self.part |= cx.part;
        // the app went somewhere itself
        if *cx.scroll != at {
            self.goal = None;
        }
        if cx.copy.is_some() {
            self.to_copy = cx.copy;
        }
        self.end |= cx.close;
        if let Some(code) = &speak {
            self.lang = Lang::load_apps(code);
        }
        if paste {
            self.paste();
        }
        if size != self.text_size {
            // the window grows with its texts
            let k = size / self.text_size;
            self.text_size = size;
            if !self.max {
                self.size = ((self.size.0 as f32 * k) as u32, (self.size.1 as f32 * k) as u32);
            }
        }
        if self.app.title() != title || speak.is_some() {
            self.window.set_title(self.lang.t(self.app.title()));
        }
        self.dirty |= !same;
    }

    /// The other program may be slow, so nobody waits for it here.
    fn paste(&mut self) {
        let Some(wake) = self.wake.copy() else { return };
        let tell = self.pasted.0.clone();
        if let Some((_, t)) = &self.copied {
            let _ = tell.send(t.to_string());
            return wake.now();
        }
        let Some(o) = self.device.as_ref().and_then(|d| d.data().selection_offer()) else { return };
        let Some(kind) = o.with_mime_types(|m| TEXTS.iter().find(|t| m.iter().any(|m| m == *t))) else { return };
        let Ok(pipe) = o.receive(kind.to_string()) else { return };
        std::thread::spawn(move || {
            let mut b = vec![];
            if pipe.take(16 << 20).read_to_end(&mut b).is_ok() {
                let _ = tell.send(String::from_utf8_lossy(&b).into_owned());
                wake.now();
            }
        });
    }
    fn close(&mut self) {
        let mut may = false;
        self.with(|a, _| may = a.closing());
        self.end |= may;
    }

    /// Moves the content a part of the way to where the wheel wants it.
    fn glide(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.moved).as_secs_f32().min(0.05);
        self.moved = now;
        if let Some(to) = self.goal {
            let left = to - self.scroll;
            self.scroll += left * (1.0 - (-dt * 16.0).exp());
            if left.abs() < 0.6 {
                (self.scroll, self.goal) = (to, None);
            }
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let part = !self.dirty && self.goal.is_none();
        (self.dirty, self.part) = (false, false);
        let (w, h) = (self.size.0 as i32 * self.factor, self.size.1 as i32 * self.factor);
        let s = self.scale();
        let margin = self.margin();
        let m = margin * self.factor;
        let (bw, bh) = (w + 2 * m, h + 2 * m);
        let Ok((buffer, px)) = self.pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) else { return };
        if part && self.kept.len() == px.len() {
            px.copy_from_slice(&self.kept);
            let mut cv = Canvas { row: bw, ..Canvas::new(&mut px[((m * bw + m) * 4) as usize..], w, h, Rect::new(0.0, 0.0, w as f32, h as f32)) };
            let r = self.app.draw_part(&mut cv).cut(Rect::new(0.0, 0.0, w as f32, h as f32));
            let surface = self.window.wl_surface();
            surface.damage_buffer(m + r.x as i32, m + r.y as i32, r.w.ceil() as i32 + 1, r.h.ceil() as i32 + 1);
            surface.frame(qh, FrameCallbackData(surface.clone()));
            if buffer.attach_to(surface).is_ok() {
                self.waiting = true;
                self.window.commit();
            }
            return;
        }
        px.fill(0);
        let all = Rect::new(0.0, 0.0, w as f32, h as f32);
        let radius = if self.max { 0.0 } else { 28.0 * s };
        if m > 0 {
            Canvas::new(px, bw, bh, all).shadow(Rect::new(m as f32, m as f32, w as f32, h as f32), radius, s);
        }
        // no window knows where it is: the colours are those of the middle, where windows open
        let full = self.outputs.outputs().filter_map(|o| self.outputs.info(&o)?.logical_size).next().unwrap_or((1920, 1080));
        let (sw, sh) = ((full.0 * self.factor) as f32, (full.1 * self.factor) as f32);
        let screen = Rect::new((w as f32 - sw) / 2.0, (h as f32 - sh) / 2.0, sw, sh);
        let mut cv = Canvas { row: bw, ..Canvas::new(&mut px[((m * bw + m) * 4) as usize..], w, h, screen) };
        cv.pane(all, radius, s);
        self.hits.clear();
        let mut ui = Ui {
            cv: &mut cv, ink: &mut self.ink, lang: &self.lang, windows: &self.windows, s, w: w as f32 / s, h: h as f32 / s,
            scroll: self.scroll, deepest: 0.0, mouse: self.mouse.filter(|_| self.drag.is_none()), hits: &mut self.hits,
        };
        self.app.draw(&mut ui);
        self.deepest = ui.deepest.max(0.0);
        self.kept.clear();
        if self.app.parts() {
            self.kept.extend_from_slice(px);
        } else {
            self.kept = vec![];
        }
        if self.scroll > self.deepest {
            (self.scroll, self.goal) = (self.deepest, None);
            self.dirty = true;
        }
        let surface = self.window.wl_surface();
        if let Ok(r) = Region::new(&self.compositor) {
            // the shadow lets clicks through, but for a small edge to change the size with
            let k = margin.min(6);
            r.add(margin - k, margin - k, self.size.0 as i32 + 2 * k, self.size.1 as i32 + 2 * k);
            surface.set_input_region(Some(r.wl_region()));
        }
        self.window.xdg_surface().set_window_geometry(margin, margin, self.size.0 as i32, self.size.1 as i32);
        surface.damage_buffer(0, 0, bw, bh);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        if buffer.attach_to(surface).is_ok() {
            self.waiting = true;
            self.window.commit();
        }
        self.over = self.find();
    }

    fn find(&self) -> Option<Hit<A::Act>> {
        let m = self.mouse?;
        self.hits.iter().rev().find(|h| h.0.has(m.0, m.1)).map(|h| h.1.clone())
    }

    /// The edge of the window under the pointer, for changing its size.
    fn edge(&self) -> Option<(ResizeEdge, Shape)> {
        let (m, k) = (self.mouse.filter(|_| !self.max)?, 6.0 * self.factor as f32);
        let (w, h) = ((self.size.0 as i32 * self.factor) as f32, (self.size.1 as i32 * self.factor) as f32);
        let wide = k * 2.5;
        let (l, r, t, b) = (m.0 < k, m.0 > w - k, m.1 < k, m.1 > h - k);
        let (nl, nr, nt, nb) = (m.0 < wide, m.0 > w - wide, m.1 < wide, m.1 > h - wide);
        Some(match () {
            _ if nl && nt && (l || t) => (ResizeEdge::TopLeft, Shape::NwResize),
            _ if nr && nt && (r || t) => (ResizeEdge::TopRight, Shape::NeResize),
            _ if nl && nb && (l || b) => (ResizeEdge::BottomLeft, Shape::SwResize),
            _ if nr && nb && (r || b) => (ResizeEdge::BottomRight, Shape::SeResize),
            _ if l => (ResizeEdge::Left, Shape::WResize),
            _ if r => (ResizeEdge::Right, Shape::EResize),
            _ if t => (ResizeEdge::Top, Shape::NResize),
            _ if b => (ResizeEdge::Bottom, Shape::SResize),
            _ => return None,
        })
    }

    fn slide(&mut self) {
        let (Some((r, a)), Some(m)) = (self.drag.clone(), self.mouse) else { return };
        let v = ((m.0 - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        self.with(|app, c| app.slide(a, v, c));
    }

    fn press(&mut self, button: u32) {
        let (hit, now) = (self.find(), Instant::now());
        if button == 0x111 {
            let a = match hit {
                Some(Hit::App(a)) => Some(a),
                _ => None,
            };
            return self.with(|app, c| app.right(a, c));
        }
        if button != 0x110 {
            return;
        }
        if let (Some((edge, _)), Some(seat)) = (self.edge(), &self.seat) {
            return self.window.resize(seat, self.serial, edge);
        }
        let twice = self.clicked.take().is_some_and(|c| now - c.0 < Duration::from_millis(400) && c.1 == hit);
        if !twice {
            self.clicked = Some((now, hit.clone()));
        }
        match hit {
            Some(Hit::Close) => self.close(),
            Some(Hit::Minimise) => self.window.set_minimized(),
            Some(Hit::App(a)) if twice => self.with(|app, c| app.double(a, c)),
            Some(Hit::App(a)) => self.with(|app, c| app.act(a, c)),
            Some(Hit::Drag(a)) => {
                let m = self.mouse.unwrap_or_default();
                self.drag = self.hits.iter().rev().find(|h| h.0.has(m.0, m.1)).map(|h| (h.0, a));
                self.slide();
            }
            None if self.mouse.is_some_and(|m| m.1 < 64.0 * self.scale()) => match (&self.seat, twice, self.max) {
                (_, true, true) => self.window.unset_maximized(),
                (_, true, false) => self.window.set_maximized(),
                (Some(seat), ..) => self.window.move_(seat, self.serial),
                _ => {}
            },
            None => {}
        }
    }
}

impl<A: App> HasWindows for Host<A> {
    fn windows(&mut self) -> &mut Vec<Open> {
        &mut self.windows
    }
    fn windows_changed(&mut self) {
        self.dirty = true;
    }
}

impl<A: App> WindowHandler for Host<A> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.close();
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        let max = c.is_maximized() || c.is_fullscreen();
        let new = (c.new_size.0.map_or(self.normal.0, |v| v.get()), c.new_size.1.map_or(self.normal.1, |v| v.get()));
        if !max && !c.is_tiled() {
            self.normal = new;
        }
        self.dirty |= (new, max) != (self.size, self.max);
        (self.size, self.max) = (new, max);
        if !self.ready {
            self.dirty = true;
        }
        self.ready = true;
        // the answer to a change must come even when a frame is still on its way
        if self.dirty {
            self.waiting = false;
        }
    }
}

impl<A: App> PointerHandler for Host<A> {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            let m = self.margin() as f32;
            let at = ((e.position.0 as f32 - m) * self.factor as f32, (e.position.1 as f32 - m) * self.factor as f32);
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    self.serial = serial;
                    self.mouse = Some(at);
                    if let Some((d, _)) = &self.shape {
                        d.set_shape(serial, Shape::Default);
                    }
                    self.shape.iter_mut().for_each(|s| s.1 = Shape::Default);
                    self.dirty = true;
                }
                PointerEventKind::Leave { .. } => {
                    self.mouse = None;
                    self.dirty = true;
                }
                PointerEventKind::Motion { .. } => {
                    self.mouse = Some(at);
                    if self.drag.is_some() {
                        self.slide();
                    }
                    let now = self.find();
                    self.dirty |= now != self.over;
                    let want = self.edge().map_or(Shape::Default, |x| x.1);
                    if let Some((d, old)) = &mut self.shape
                        && *old != want
                    {
                        *old = want;
                        d.set_shape(self.serial, want);
                    }
                }
                PointerEventKind::Press { button, serial, .. } => {
                    (self.serial, self.input) = (serial, serial);
                    self.mouse = Some(at);
                    self.press(button);
                }
                PointerEventKind::Release { .. } => {
                    self.drag = None;
                    self.app.dropped();
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let d = if vertical.absolute != 0.0 { vertical.absolute as f32 * 3.0 } else { vertical.discrete as f32 * 60.0 };
                    let (was, mut used) = (self.dirty, false);
                    self.with(|a, c| used = a.wheel(d, c));
                    if used {
                        continue;
                    }
                    self.dirty = was;
                    let to = (self.goal.unwrap_or(self.scroll) + d).clamp(0.0, self.deepest);
                    self.dirty |= to != self.scroll;
                    // fingers on a touchpad lead the content themselves, a wheel comes in steps
                    if (vertical.discrete != 0 || vertical.value120 != 0) && !self.still && to != self.scroll {
                        if self.goal.is_none() {
                            self.moved = Instant::now() - Duration::from_millis(12);
                        }
                        self.goal = Some(to);
                    } else {
                        (self.scroll, self.goal) = (to, None);
                    }
                }
            }
        }
    }
}

impl<A: App> KeyboardHandler for Host<A> {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.held = None;
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, e: KeyEvent) {
        self.input = serial;
        let text = e.utf8.unwrap_or_default();
        self.held = Some((e.keysym, text.clone(), Instant::now() + Duration::from_millis(400)));
        if self.ctrl && matches!(e.keysym, Keysym::q | Keysym::w) {
            return self.close();
        }
        self.with(|a, c| a.key(e.keysym, &text, c.ctrl, c));
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        if self.held.as_ref().is_some_and(|h| h.0 == e.keysym) {
            self.held = None;
        }
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        (self.ctrl, self.shift) = (m.ctrl, m.shift);
    }
}

/// Kinds of text in the clipboard, the best first
const TEXTS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

impl<A: App> DataDeviceHandler for Host<A> {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64, _: &wl_surface::WlSurface) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}
impl<A: App> DataOfferHandler for Host<A> {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}
impl<A: App> DataSourceHandler for Host<A> {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: String, mut to: WritePipe) {
        if let Some((_, t)) = &self.copied {
            let t = t.clone();
            std::thread::spawn(move || to.write_all(t.as_bytes()));
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &WlDataSource) {
        // somebody else copied; an older text of our own may also be meant
        if self.copied.as_ref().is_some_and(|c| c.0.inner() == s) {
            self.copied = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl<A: App> CompositorHandler for Host<A> {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, f: i32) {
        self.factor = f.max(1);
        s.set_buffer_scale(self.factor);
        self.dirty = true;
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.waiting = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}
impl<A: App> OutputHandler for Host<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}
impl<A: App> SeatHandler for Host<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
        }
        if c == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            self.shape = self.cursor.as_ref().zip(self.pointer.as_ref()).map(|(m, p)| (m.get_shape_device(p, qh), Shape::Default));
        }
        if self.device.is_none() {
            self.device = self.data.as_ref().map(|d| d.get_data_device(qh, &seat));
        }
        self.seat = Some(seat);
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if c == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            if let Some((d, _)) = self.shape.take() {
                d.destroy();
            }
            p.release();
            self.mouse = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}
impl<A: App> ShmHandler for Host<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl<A: App> ProvidesRegistryState for Host<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_registry!(@<A: App> Host<A>);
smithay_client_toolkit::delegate_dispatch2!(@<A: App> Host<A>);
