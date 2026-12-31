//! The bar: three parts at the bottom of the screen. The one in the middle, the pill, grows to
//! show what is happening. Nothing is drawn while nothing changes.
use crate::{
    apps, bus::{Bus, Event, Note, Track}, config::{Config, Style}, control, draw::{Photo, Canvas, Color, Image, Ink, Rect, Weight},
    icons, lang::Lang, motion::{self, Spring, Tone}, night::Night, clip::Clip, sleep::{self, Sleep}, todo::Todo, system::{self, Net}, windows::{HasWindows, Window, Windows},
};
use panel::{Act, Kind, Panel};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        Connection, QueueHandle,
        globals::registry_queue_init,
        protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState, keyboard::Keysym, pointer::{PointerEvent, PointerEventKind, PointerHandler}},
    shell::{WaylandSurface, wlr_layer::{Anchor, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{os::{fd::{AsFd, AsRawFd}, unix::net::UnixDatagram}, time::{Duration, Instant}};
use wayland_protocols_wlr::data_control::v1::client::{zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, zwlr_data_control_manager_v1::ZwlrDataControlManagerV1};
use wayland_protocols_wlr::gamma_control::v1::client::{zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1, zwlr_gamma_control_v1::ZwlrGammaControlV1};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::ZwlrForeignToplevelManagerV1;

mod menu;
mod panel;

// design sizes, for a screen 1080 pixels high
const BAR: f32 = 64.0;
const EDGE: f32 = 24.0;
const ROOM: f32 = 30.0; // above the bar, for a taller pill and the shadow
const GAP: f32 = 8.0;

#[derive(Clone, PartialEq, Debug)]
enum View {
    Clock,
    Music,
    MusicOpen,
    Volume,
    Light,
    /// How loud one app is, by its name
    AppSound(String),
    Note { note: Note, icon: Option<&'static str> },
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Menu,
    App(usize),
    Pill,
    /// The clock that moved to the right while music plays
    Clock,
    PlayPause,
    Next,
    Sound,
    Right,
    /// 0 lock, 1 restart, 2 shut down, 3 settings
    Act(u8),
}

struct Item {
    id: String,
    app: Option<apps::App>,
    pinned: bool,
    open: usize,
    active: bool,
    icon: Option<Image>,
    lift: Spring,
    show: Spring,
}

/// A timer that counts down, plain or with silence around it.
pub struct Timer {
    ends: Instant,
    total: u32,
    /// What was left when it was paused
    waits: Option<Duration>,
    focus: bool,
    /// Whether notifications were silent before
    quiet: bool,
}
impl Timer {
    fn rest(&self) -> Duration {
        self.waits.unwrap_or_else(|| self.ends.saturating_duration_since(Instant::now()))
    }
    fn left(&self) -> u32 {
        self.rest().as_secs_f32().ceil() as u32
    }
    fn pause(&mut self) {
        match self.waits.take() {
            Some(d) => self.ends = Instant::now() + d,
            None => self.waits = Some(self.rest()),
        }
    }
}

pub struct Shell {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    layers: LayerShell,
    shm: Shm,
    pool: Option<SlotPool>,
    layer: Option<LayerSurface>,
    pointer: Option<wl_pointer::WlPointer>,
    seat: Option<wl_seat::WlSeat>,
    pub windows: Vec<Window>,

    config: Config,
    lang: Lang,
    ink: Ink,
    bus: Option<Bus>,
    width: u32,
    output_height: i32,
    factor: i32,
    ready: bool,
    waiting_frame: bool,
    dirty: bool,
    last: Instant,

    items: Vec<Item>,
    hits: Vec<(Rect, Hit)>,
    mouse: Option<(f32, f32)>,
    left_w: Spring,
    pill_w: Spring,
    pill_h: Spring,
    right_w: Spring,
    fade: Spring,
    view: View,
    old_view: View,
    first: bool,

    volume: u32,
    muted: bool,
    volume_x: Spring,
    light_x: Spring,
    show_until: Option<(View, Instant)>,
    notes: Vec<(View, Option<Instant>)>,
    track: Option<Track>,
    paused_at: Option<Instant>,
    art: Option<Photo>,
    /// Where the picture of the song is, once it is on this computer
    art_file: Option<std::path::PathBuf>,
    /// Among the favourites; nothing when that cannot be said
    loved: Option<bool>,
    net: Net,
    battery: Option<system::Battery>,
    memory_warned: bool,
    battery_warned: u32,
    minute: u32,
    next_status: Instant,

    qh: QueueHandle<Shell>,
    output: Option<wl_output::WlOutput>,
    panel: Option<Panel>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// The key that is down, what it types, and when it repeats
    held: Option<(Keysym, String, Instant)>,
    /// Where the three parts of the bar are
    rects: [Rect; 3],
    /// Notifications go to the day panel only
    quiet: bool,
    past: Vec<(String, Note)>,
    gamma: Option<ZwlrGammaControlManagerV1>,
    nights: Vec<ZwlrGammaControlV1>,
    sleep: Sleep,
    /// The game that fills the screen
    gaming: Option<String>,
    /// The app that holds the copied text
    pub copied: Option<String>,
    clips: Option<ZwlrDataControlManagerV1>,
    clip: Option<ZwlrDataControlDeviceV1>,
    /// A slider was moved: brightness or volume, and the new value
    pending: Option<(bool, u32)>,
    next_set: Instant,
    /// Whether a program that is not ours is open, and when its helpers end after the last one
    others: bool,
    end_helpers: Option<Instant>,
    /// New hidden folders in the home folder, and when to look whose they are
    traces: Option<crate::storage::Watch>,
    fresh: Vec<std::path::PathBuf>,
    look: Option<Instant>,
    timer: Option<Timer>,
    /// What the timer is set to
    minutes: u32,
    todo: Vec<Todo>,
    /// Until when the to-do list was looked at
    told: i64,
    /// When to take a picture of the screen
    shoot: Option<Instant>,
    second: u32,
    app_x: Spring,
}

pub fn run() -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no desktop: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<Shell>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let _windows = globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, Windows).ok();

    let path = control::socket_path();
    let _ = std::fs::remove_file(&path);
    let socket = UnixDatagram::bind(&path).map_err(|e| format!("{path}: {e}"))?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;

    let config = Config::load();
    crate::ground::load(&config.wallpaper);
    let now = Instant::now();
    let mut s = Shell {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        layers: LayerShell::bind(&globals, &qh).map_err(|e| e.to_string())?,
        pool: Some(SlotPool::new(4096, &shm).map_err(|e| e.to_string())?),
        shm,
        layer: None,
        pointer: None,
        seat: None,
        windows: vec![],
        lang: Lang::load(&config.language),
        config,
        ink: Ink::new(),
        bus: Bus::connect().map_err(|e| eprintln!("yurt-shell: no notifications or music: {e:?}")).ok(),
        width: 0,
        output_height: 1080,
        factor: 1,
        ready: false,
        waiting_frame: false,
        dirty: true,
        last: now,
        items: vec![],
        hits: vec![],
        mouse: None,
        left_w: Spring::at(0.0),
        pill_w: Spring::at(0.0),
        pill_h: Spring::at(BAR),
        right_w: Spring::at(0.0),
        fade: Spring::at(1.0),
        view: View::Clock,
        old_view: View::Clock,
        first: true,
        volume: 0,
        muted: false,
        volume_x: Spring::at(0.0),
        light_x: Spring::at(0.0),
        show_until: None,
        notes: vec![],
        track: None,
        paused_at: None,
        art: None,
        art_file: None,
        loved: None,
        net: Net::None,
        battery: None,
        memory_warned: false,
        battery_warned: 100,
        minute: 99,
        next_status: now,
        qh: qh.clone(),
        output: None,
        panel: None,
        keyboard: None,
        held: None,
        rects: [Rect::default(); 3],
        quiet: false, // set below from the settings
        past: vec![],
        gamma: globals.bind(&qh, 1..=1, Night).ok(),
        nights: vec![],
        sleep: Sleep::default(),
        gaming: None,
        copied: None,
        clips: globals.bind(&qh, 1..=2, Clip).ok(),
        clip: None,
        pending: None,
        next_set: now,
        others: false,
        end_helpers: None,
        traces: crate::storage::Watch::new(),
        fresh: vec![],
        look: None,
        timer: None,
        minutes: 10,
        todo: crate::todo::load(),
        told: system::time(),
        shoot: None,
        second: 0,
        app_x: Spring::at(0.0),
    };
    s.quiet = s.config.quiet;
    crate::modules::full_speed(false);
    sleep::wake_all(); // left over from a crash
    s.pin_apps();
    s.open_layer(&qh);
    s.own(&["volume", "read"]);

    loop {
        queue.dispatch_pending(&mut s).map_err(|e| e.to_string())?;
        let wait = s.update(&qh);
        conn.flush().map_err(|e| e.to_string())?;
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [guard.connection_fd().as_fd().as_raw_fd(), socket.as_raw_fd(), s.bus.as_ref().map_or(-1, |b| b.fd()), s.panel.as_ref().and_then(|p| p.wifi.as_ref()).map_or(-1, |w| w.fd()), s.traces.as_ref().map_or(-1, |t| t.fd())]
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: `fds` is an array of five valid entries; negative numbers are skipped.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 5, wait.as_millis().min(60_000) as i32 + 1) };
        if n <= 0 {
            continue;
        }
        if fds[0].revents != 0 {
            if let Err(e) = guard.read() {
                use smithay_client_toolkit::reexports::client::backend::WaylandError;
                if !matches!(&e, WaylandError::Io(i) if i.kind() == std::io::ErrorKind::WouldBlock) {
                    return Err(e.to_string());
                }
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            let mut b = [0u8; 256];
            while let Ok(n) = socket.recv(&mut b) {
                s.command(&String::from_utf8_lossy(&b[..n]));
            }
        }
        if fds[2].revents != 0 {
            match s.bus.as_mut().map(Bus::read) {
                Some(Ok(events)) => events.into_iter().for_each(|e| s.bus_event(e)),
                _ => s.bus = None,
            }
        }
        if fds[3].revents != 0 {
            s.wifi_news();
        }
        if fds[4].revents != 0 {
            let new = s.traces.as_mut().map(|t| t.read()).unwrap_or_default();
            if !new.is_empty() {
                // by then the app has opened something in it
                s.look.get_or_insert(Instant::now() + Duration::from_secs(2));
                s.fresh.extend(new);
            }
        }
    }
}

impl Shell {
    /// Design pixels to screen pixels. Text stays readable on small screens.
    fn scale(&self) -> f32 {
        crate::draw::scale(self.output_height, self.config.size) * self.factor as f32
    }
    fn surface_height(&self) -> u32 {
        ((BAR + EDGE + ROOM) * self.scale() / self.factor as f32).ceil() as u32
    }

    fn open_layer(&mut self, qh: &QueueHandle<Self>) {
        let surface = self.compositor.create_surface(qh);
        let l = self.layers.create_layer_surface(qh, surface, Layer::Top, Some("yurt-bar"), None);
        l.set_anchor(Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        self.layer = Some(l);
        self.ready = false;
        self.waiting_frame = false;
        self.resize();
    }

    fn resize(&mut self) {
        let k = self.scale() / self.factor as f32;
        let Some(l) = &self.layer else { return };
        l.set_size(0, self.surface_height());
        l.set_exclusive_zone(((BAR + EDGE + GAP) * k).round() as i32);
        l.commit();
        for i in &mut self.items {
            i.icon = None;
        }
        self.art = None;
        self.first = true;
        self.dirty = true;
    }

    fn screen_changed(&mut self, o: &wl_output::WlOutput) {
        let Some(i) = self.outputs.info(o) else { return };
        let h = i.logical_size.map(|s| s.1).filter(|h| *h > 0).unwrap_or(1080);
        if (h, i.scale_factor) != (self.output_height, self.factor) {
            (self.output_height, self.factor) = (h, i.scale_factor.max(1));
            if let Some(l) = &self.layer {
                l.wl_surface().set_buffer_scale(self.factor);
            }
            self.resize();
        }
    }

    // ---- apps ----

    fn item(&self, id: &str, app: Option<apps::App>, pinned: bool) -> Item {
        Item { id: id.into(), app, pinned, open: 0, active: false, icon: None, lift: Spring::at(0.0), show: Spring::at(if pinned { 1.0 } else { 0.0 }) }
    }

    /// A pinned app that is not installed is left out.
    fn pin_apps(&mut self) {
        for id in self.config.pins.clone() {
            if let Some(a) = apps::find(&id, &self.config.language) {
                let it = self.item(&id, Some(a), true);
                self.items.push(it);
            }
        }
    }

    /// Apps that may sleep: every window is minimised, and nothing speaks against it.
    fn hidden(&self) -> std::collections::HashSet<String> {
        if !self.config.sleep {
            return Default::default();
        }
        let awake = |id: &str| id.starts_with("yurt-") || self.copied.as_deref() == Some(id) || self.config.awake.iter().any(|a| a == id);
        // with one screen, a game hides everything else
        let alone = self.gaming.as_ref().filter(|_| self.outputs.outputs().count() == 1);
        self.windows
            .iter()
            .map(|w| &w.app)
            .filter(|id| !awake(id) && (alone.is_some_and(|g| g != *id) || self.windows.iter().all(|w| w.app != **id || w.minimised)))
            .filter(|id| self.items.iter().any(|i| i.id.eq_ignore_ascii_case(id) && i.app.as_ref().is_some_and(|a| !a.terminal)))
            .cloned()
            .collect()
    }
    /// Game mode: only for a program that is known to be a game, a film in full screen is none.
    fn look_for_game(&mut self) {
        let is_game = |id: &str| id.starts_with("steam_app_") || id == "gamescope" || self.items.iter().any(|i| i.id.eq_ignore_ascii_case(id) && i.app.as_ref().is_some_and(|a| a.game));
        let now = self.windows.iter().find(|w| w.active && w.full && self.config.game && is_game(&w.app)).map(|w| w.app.clone()).filter(|_| crate::modules::here("game"));
        if now.is_some() != self.gaming.is_some() {
            crate::modules::full_speed(now.is_some());
        }
        // updates wait for the end of the game
        if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR") {
            let f = std::path::Path::new(&d).join("yurt-gaming");
            let _ = if now.is_some() { std::fs::write(f, "") } else { std::fs::remove_file(f) };
        }
        self.gaming = now;
    }
    fn count_windows(&mut self) {
        for i in &mut self.items {
            (i.open, i.active) = (0, false);
        }
        for n in 0..self.windows.len() {
            let (id, active) = (self.windows[n].app.clone(), self.windows[n].active);
            if id.is_empty() {
                continue;
            }
            let at = self.items.iter().position(|i| i.id.eq_ignore_ascii_case(&id)).unwrap_or_else(|| {
                let it = self.item(&id, apps::find(&id, &self.config.language), false);
                self.items.push(it);
                self.items.len() - 1
            });
            self.items[at].open += 1;
            self.items[at].active |= active;
        }
        self.items.retain(|i| i.pinned || i.open > 0);
        for i in &mut self.items {
            i.show.to(1.0);
        }
        self.look_for_game();
        let others = self.windows.iter().any(|w| !w.app.is_empty() && !w.app.starts_with("yurt-"));
        if others {
            self.end_helpers = None;
        } else if self.others {
            // a program may only be starting again
            self.end_helpers = Some(Instant::now() + Duration::from_secs(8));
        }
        self.others = others;
        let hidden = self.hidden();
        self.sleep.wake_others(&hidden);
        self.dirty = true;
    }

    fn click_app(&mut self, n: usize, new_window: bool) {
        let Some(it) = self.items.get_mut(n) else { return };
        if new_window || it.open == 0 {
            it.lift.jump(-6.0);
            it.lift.to(0.0);
            if let Some(a) = &it.app {
                sleep::start(a, None);
            }
            return;
        }
        let id = it.id.clone();
        let mine: Vec<&Window> = self.windows.iter().filter(|w| w.app.eq_ignore_ascii_case(&id)).collect();
        match (mine.iter().position(|w| w.active), &self.seat) {
            (Some(_), _) if mine.len() == 1 => mine[0].handle.set_minimized(),
            (at, Some(seat)) => {
                let w = mine[at.map_or(0, |a| (a + 1) % mine.len())];
                w.handle.unset_minimized();
                w.handle.activate(seat);
            }
            _ => {}
        }
    }

    // ---- news ----

    fn command(&mut self, m: &str) {
        let p: Vec<&str> = m.split_whitespace().collect();
        let n = |i: usize| p.get(i).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0).min(100);
        match p.first() {
            // our own slider: the hand is ahead of the answers
            Some(&"volume" | &"light") if n(if p[0] == "light" { 2 } else { 3 }) == 0 && self.panel.as_ref().is_some_and(|p| p.drag.is_some()) => {}
            Some(&"volume") => {
                (self.volume, self.muted) = (n(1), n(2) == 1);
                let v = if self.muted { 0.0 } else { self.volume as f32 / 100.0 };
                if n(3) == 1 {
                    self.volume_x.to(v);
                    self.show(View::Volume);
                } else {
                    self.volume_x.jump(v);
                }
            }
            Some(&"light") => {
                self.light_x.to(n(1) as f32 / 100.0);
                if n(2) == 1 {
                    self.show(View::Light);
                }
            }
            Some(&"app-volume") => {
                let id = p.get(2).copied().unwrap_or_default();
                let name = self.items.iter().find(|i| i.id == id).and_then(|i| i.app.as_ref()).map_or(id.to_string(), |a| a.name.clone());
                if !matches!(&self.show_until, Some((View::AppSound(n), _)) if *n == name) {
                    self.app_x.jump(n(1) as f32 / 100.0);
                }
                self.app_x.to(n(1) as f32 / 100.0);
                self.show(View::AppSound(name));
            }
            Some(&"reload") => self.reload(),
            // the picture of the song has arrived
            Some(&"art") => self.art = None,
            Some(&"open") => match p.get(1) {
                // the list of networks, from Settings
                Some(&"wifi") => {
                    if !self.is_open(Kind::Control) {
                        self.toggle_panel(Kind::Control);
                    }
                    self.act(Act::WifiPage);
                }
                Some(&"menu") => self.toggle_panel(Kind::Menu),
                Some(&"control") => self.toggle_panel(Kind::Control),
                Some(&"day") => self.toggle_panel(Kind::Day),
                _ => {}
            },
            _ => {}
        }
        self.dirty = true;
    }

    /// The settings file changed.
    fn reload(&mut self) {
        let new = Config::load();
        self.quiet = new.quiet || self.timer.as_ref().is_some_and(|t| t.focus);
        self.night(new.night);
        if new.language != self.config.language {
            self.lang = Lang::load(&new.language);
        }
        let pins = new.pins != self.config.pins || new.language != self.config.language;
        if new.wallpaper != self.config.wallpaper {
            crate::ground::load(&new.wallpaper);
        }
        self.config = new;
        if pins {
            self.items.clear();
            self.pin_apps();
            self.count_windows();
        }
        self.resize();
    }

    /// Runs one of our own commands.
    fn own(&self, args: &[&str]) {
        if let Ok(me) = std::env::current_exe() {
            let all: Vec<String> = std::iter::once(me.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect();
            apps::start(&all);
        }
    }

    fn show(&mut self, v: View) {
        self.show_until = Some((v, Instant::now() + Duration::from_millis(1500)));
    }

    fn bus_event(&mut self, e: Event) {
        self.dirty = true;
        match e {
            Event::Note(note) => {
                let old = self.notes.iter().position(|n| matches!(&n.0, View::Note { note: o, .. } if o.id == note.id));
                self.past.retain(|p| p.1.id != note.id);
                if self.past.len() >= 20 {
                    self.past.remove(0);
                }
                let n = system::now();
                self.past.push((format!("{:02}:{:02}", n.hour, n.minute), note.clone()));
                if self.quiet || self.gaming.is_some() {
                    return;
                }
                let v = (View::Note { note, icon: None }, None);
                match old {
                    Some(i) => self.notes[i] = v,
                    None if self.notes.len() < 20 => self.notes.push(v),
                    None => {}
                }
            }
            Event::Close(id) => self.notes.retain(|n| !matches!(&n.0, View::Note { note, .. } if note.id == id)),
            Event::Music => {
                let t = self.bus.as_ref().and_then(|b| b.track()).cloned();
                if t.as_ref().map(|t| &t.art) != self.track.as_ref().map(|t| &t.art) {
                    self.art = None;
                    self.art_file = t.as_ref().and_then(|t| art(&t.art));
                }
                if t.as_ref().map(|t| &t.url) != self.track.as_ref().map(|t| &t.url) {
                    self.loved = t.as_ref().and_then(|t| panel::loved(&t.url));
                }
                self.paused_at = match &t {
                    Some(t) if !t.playing => self.paused_at.or(self.track.is_some().then(Instant::now)),
                    _ => None,
                };
                // a player that was already paused when we first saw it stays hidden
                self.track = t.filter(|t| t.playing || self.paused_at.is_some());
            }
        }
    }

    /// Our own notice: it has no app behind it.
    fn notice(&mut self, title: String, body: String, icon: &'static str) {
        let note = Note { id: 0, title, body, opens: false, time: Some(Duration::from_secs(8)) };
        self.notes.retain(|n| !matches!(&n.0, View::Note { note, .. } if note.id == 0));
        self.notes.insert(0, (View::Note { note, icon: Some(icon) }, None));
        self.dirty = true;
    }

    // ---- timer and to-do list ----

    fn begin(&mut self, minutes: u32, focus: bool) {
        self.end_timer();
        let all = Duration::from_secs(minutes as u64 * 60);
        self.timer = Some(Timer { ends: Instant::now() + all, total: minutes * 60, waits: None, focus, quiet: self.quiet });
        self.quiet |= focus;
        self.dirty = true;
    }
    fn end_timer(&mut self) {
        if let Some(t) = self.timer.take().filter(|t| t.focus) {
            self.quiet = t.quiet;
        }
        self.dirty = true;
    }
    fn keep_todo(&mut self) {
        if let Err(e) = crate::todo::save(&mut self.todo) {
            eprintln!("yurt-shell: the to-do list: {e}");
        }
    }
    /// What has become due since the last look.
    fn remind(&mut self) {
        let now = system::time();
        let due: Vec<Todo> = self.todo.iter().filter(|t| t.at.is_some_and(|a| a > self.told && a <= now)).cloned().collect();
        self.told = now;
        for t in due {
            let d = system::local(t.at.unwrap_or(now));
            self.stay(t.what, format!("{:02}:{:02}", d.hour, d.minute), icons::CLOCK);
        }
    }
    /// A notice that waits for a click.
    fn stay(&mut self, title: String, body: String, icon: &'static str) {
        self.notes.push((View::Note { note: Note { id: 0, title, body, opens: false, time: None }, icon: Some(icon) }, None));
        self.dirty = true;
    }

    fn read_status(&mut self) {
        let hidden = self.hidden();
        let visible: Vec<_> = self.items.iter().filter(|i| !hidden.is_empty() && i.open > 0 && !hidden.iter().any(|h| h.eq_ignore_ascii_case(&i.id))).filter_map(|i| apps::program(i.app.as_ref()?.exec.first()?)).collect();
        // also with none hidden, so that the time of an app that is back starts again
        self.sleep.check(hidden, &visible);
        let (net, battery) = (system::net("/sys", "/proc"), system::battery("/sys"));
        if (net, battery) != (self.net, self.battery) {
            (self.net, self.battery) = (net, battery);
            self.dirty = true;
        }
        match system::memory_free("/proc") {
            Some(f) if f < 8 && !self.memory_warned => {
                self.memory_warned = true;
                let app = system::biggest_program("/proc").unwrap_or_default();
                self.notice(self.lang.memory_title.clone(), self.lang.memory_body(&app), icons::CHIP);
            }
            Some(f) if f > 15 => self.memory_warned = false,
            _ => {}
        }
        match battery {
            Some(b) if !b.charging => {
                if let Some(step) = [5, 15].into_iter().find(|s| b.percent <= *s && self.battery_warned > *s) {
                    self.battery_warned = step;
                    self.notice(self.lang.battery_title.clone(), self.lang.battery_body(b.percent), icons::BOLT);
                }
            }
            _ => self.battery_warned = 100,
        }
    }

    // ---- time ----

    /// Moves everything forward, draws if needed, and says how long nothing will happen.
    fn update(&mut self, qh: &QueueHandle<Self>) -> Duration {
        let now = Instant::now();
        let clock = system::now();
        if clock.minute != self.minute {
            self.minute = clock.minute;
            self.dirty = true;
            self.remind();
        }
        if now >= self.next_status {
            self.next_status = now + Duration::from_secs(10);
            self.read_status();
        }
        let mut wake = self.next_status.min(now + Duration::from_secs(60 - clock.second.min(59) as u64));

        if let Some((rest, waits)) = self.timer.as_ref().map(|t| (t.rest(), t.waits.is_some())) {
            if rest.is_zero() {
                let l = Lang::load_apps(&self.config.language);
                let focus = self.timer.as_ref().is_some_and(|t| t.focus);
                self.end_timer();
                self.stay(l.t("Time is up").into(), l.t(if focus { "Take a short break" } else { "Your timer has ended" }).into(), icons::CLOCK);
            } else if !waits {
                // the number changes once a second
                let next = Duration::from_nanos(rest.subsec_nanos() as u64) + Duration::from_millis(5);
                wake = wake.min(now + next);
                let left = rest.as_secs() as u32;
                if left != self.second {
                    self.second = left;
                    self.dirty |= self.view == View::Clock || self.is_open(Kind::Day);
                }
            }
        }
        if let Some(t) = self.shoot {
            if now >= t {
                self.shoot = None;
                self.own(&["screenshot"]);
            } else {
                wake = wake.min(t);
            }
        }
        if self.show_until.as_ref().is_some_and(|s| now >= s.1) {
            self.show_until = None;
            self.dirty = true;
        }
        // the player stays as long as it is open
        if self.is_open(Kind::Day) && self.paused_at.is_some() {
            self.paused_at = Some(now);
        }
        if self.paused_at.is_some_and(|p| now >= p + Duration::from_secs(10)) {
            (self.paused_at, self.track, self.art) = (None, None, None);
            self.art_file = None;
            self.dirty = true;
        }
        let over_pill = self.mouse.is_some_and(|(x, y)| self.hits.iter().any(|h| matches!(h.1, Hit::Pill | Hit::PlayPause | Hit::Next) && h.0.has(x, y)));
        if self.show_until.is_none()
            && let Some((View::Note { note, .. }, until)) = self.notes.first_mut()
        {
            // the time starts when it becomes visible and waits while the mouse is on it
            if until.is_none() || over_pill {
                *until = note.time.map(|t| now + t);
            }
            if until.is_some_and(|u| now >= u) {
                let id = note.id;
                self.notes.remove(0);
                self.dirty = true;
                if let (Some(b), true) = (&mut self.bus, id > 0) {
                    b.closed(id, 1);
                }
            }
        }
        for t in [self.show_until.as_ref().map(|s| s.1), self.paused_at.map(|p| p + Duration::from_secs(10)), self.notes.first().and_then(|n| n.1)].into_iter().flatten() {
            wake = wake.min(t);
        }

        if let Some(t) = self.panel_time(now) {
            wake = wake.min(t);
        }
        if let Some(t) = self.look {
            if now >= t {
                self.look = None;
                let new = std::mem::take(&mut self.fresh);
                std::thread::spawn(move || crate::storage::note(new));
            } else {
                wake = wake.min(t);
            }
        }
        if let Some(t) = self.end_helpers {
            if now >= t {
                self.end_helpers = None;
                sleep::end_helpers();
            } else {
                wake = wake.min(t);
            }
        }
        if let Some((light, n)) = self.pending {
            // a slider moves faster than the sound system answers
            if now >= self.next_set {
                self.own(&[if light { "light" } else { "volume" }, "set", &n.to_string()]);
                self.pending = None;
                self.next_set = now + Duration::from_millis(100);
            } else {
                wake = wake.min(self.next_set);
            }
        }
        let day = self.is_open(Kind::Day);
        let view = match (&self.show_until, self.notes.first(), &self.track) {
            (Some(s), ..) => s.0.clone(),
            (_, Some(n), _) => n.0.clone(),
            (_, _, Some(_)) if over_pill => View::MusicOpen,
            (_, _, Some(_)) => View::Music,
            _ => View::Clock,
        };
        if view != self.view {
            self.old_view = std::mem::replace(&mut self.view, view);
            self.fade.jump(0.0);
            self.fade.to(1.0);
            self.dirty = true;
        }
        // the sound wave of a playing song moves calmly, 12 times a second
        let playing = (day || self.view == View::Music) && self.track.as_ref().is_some_and(|t| t.playing) && !self.config.reduced_motion;
        if playing || ((self.view == View::MusicOpen || (day && self.track.as_ref().is_some_and(|t| t.playing))) && now > self.last + Duration::from_millis(500)) {
            let next = self.last + Duration::from_millis(if playing { 83 } else { 500 });
            self.dirty |= now >= next;
            wake = wake.min(next.max(now));
        }

        if self.ready && !self.waiting_frame && (self.dirty || self.moving()) {
            self.draw(qh, now);
        }
        if self.waiting_frame {
            // the window manager says when to go on; when the bar is hidden it says nothing
            let other = [self.held.as_ref().map(|h| h.2), self.pending.map(|_| self.next_set), self.shoot, self.end_helpers, self.look].into_iter().flatten().min();
            return other.map_or(self.next_status, |o| o.min(self.next_status)).saturating_duration_since(now);
        }
        wake.saturating_duration_since(now)
    }

    fn moving(&self) -> bool {
        [&self.left_w, &self.pill_w, &self.pill_h, &self.right_w, &self.fade, &self.volume_x, &self.light_x, &self.app_x].iter().any(|s| s.moving())
            || self.items.iter().any(|i| i.lift.moving() || i.show.moving())
            || self.panel_moving()
    }

    // ---- drawing ----

    /// The screen as seen from the bar's surface, which is `h` high and lies at the bottom.
    fn screen(&self, h: f32) -> Rect {
        let high = (self.output_height * self.factor) as f32;
        Rect::new(0.0, h - high, (self.width as i32 * self.factor) as f32, high)
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, now: Instant) {
        let s = self.scale();
        let (w, h) = ((self.width as i32) * self.factor, self.surface_height() as i32 * self.factor);
        // sizes everything wants to have
        let (pw, ph) = match self.grown_pill(s) {
            Some(size) => size,
            None => self.pill(&self.view.clone(), None, s, 0.0, 0.0),
        };
        let lw = self.left(None, s, 0.0, 0.0);
        let rw = if self.is_open(Kind::Control) { panel::CONTROL_W * s } else { self.right(None, s, 0.0, 0.0) };
        let dt = now.saturating_duration_since(self.last).min(Duration::from_millis(33));
        self.last = now;
        for (spring, target) in [(&mut self.left_w, lw), (&mut self.pill_w, pw), (&mut self.pill_h, ph), (&mut self.right_w, rw)] {
            if self.first {
                spring.jump(target);
            }
            spring.to(target);
        }
        self.first = false;
        let r = self.config.reduced_motion;
        for sp in [&mut self.left_w, &mut self.pill_w, &mut self.pill_h, &mut self.right_w, &mut self.fade, &mut self.volume_x, &mut self.light_x, &mut self.app_x] {
            sp.step(dt, r);
        }
        for i in &mut self.items {
            i.lift.step(dt, r);
            i.show.step(dt, r);
        }
        self.dirty = false;
        self.step_panel(dt, r);

        let Some(mut pool) = self.pool.take() else { return };
        if let Ok((buffer, px)) = pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888) {
            px.fill(0);
            let mut cv = Canvas::new(px, w, h, self.screen(h as f32));
            let parts = self.paint(&mut cv, s);
            if let Some(l) = &self.layer {
                let surface = l.wl_surface();
                if let Ok(region) = Region::new(&self.compositor) {
                    let k = self.factor as f32;
                    for p in &parts {
                        region.add((p.x / k) as i32, (p.y / k) as i32, (p.w / k).ceil() as i32, (p.h / k).ceil() as i32);
                    }
                    surface.set_input_region(Some(region.wl_region()));
                }
                surface.damage_buffer(0, 0, w, h);
                surface.frame(qh, FrameCallbackData(surface.clone()));
                if buffer.attach_to(surface).is_ok() {
                    self.waiting_frame = true;
                }
                l.commit();
            }
        }
        self.pool = Some(pool);
        self.draw_panel(s);
    }

    /// Draws the three parts and returns where they are.
    fn paint(&mut self, cv: &mut Canvas, s: f32) -> Vec<Rect> {
        self.hits.clear();
        let (w, bottom, bar) = (cv.w as f32, cv.h as f32 - EDGE * s, BAR * s);
        let (lw, pw, rw, ph) = (self.left_w.x, self.pill_w.x, self.right_w.x, self.pill_h.x);
        let style = self.config.style;
        let gap = if style == Style::Single { 0.0 } else { GAP * s };
        let around = |x: f32| if x > 1.0 { x + gap } else { 0.0 };
        let start = (w - around(lw) - pw - around(rw)) / 2.0;
        let (lx, px, rx) = match style {
            Style::Separate => (EDGE * s, (w - pw) / 2.0, w - EDGE * s - rw),
            _ => (start, start + around(lw), start + around(lw) + pw + if rw > 1.0 { gap } else { 0.0 }),
        };
        let left = Rect::new(lx, bottom - bar, lw, bar);
        let pill = Rect::new(px, bottom - ph, pw, ph);
        let right = Rect::new(rx, bottom - bar, rw, bar);
        self.rects = [left, pill, right];
        // the day panel is the pill itself, drawn on the panel's own surface
        let day = self.panel.as_ref().is_some_and(|p| p.kind.pill() && p.ready);
        let mut parts = vec![];
        if style == Style::Single {
            let top = if day { bar } else { ph.max(bar) };
            let one = Rect::new(lx, bottom - top, lw + pw + rw, top);
            cv.glass(one, bar / 2.0, s);
            for x in [px, rx] {
                cv.round(Rect::new(x.round(), bottom - bar / 2.0 - 14.0 * s, s.max(1.0), 28.0 * s), 0.0, Color::PALE);
            }
            parts.push(one);
        } else {
            let pill = if day { Rect::default() } else { pill };
            for r in [left, pill, right].into_iter().filter(|r| r.w > 1.0) {
                cv.glass(r, r.h / 2.0, s);
                parts.push(r);
            }
        }
        let all = cv.clip;
        cv.clip = left;
        self.left(Some(cv), s, left.x, left.y);
        cv.clip = right;
        self.hits.push((right, Hit::Right));
        let foot = self.panel.as_ref().filter(|p| p.kind == Kind::Control).map_or(0.0, |p| p.show.x.clamp(0.0, 1.0));
        if foot < 0.4 {
            cv.alpha = 1.0 - foot * 2.5;
            self.right(Some(cv), s, right.x, right.y);
        }
        if foot > 0.375 {
            cv.alpha = foot * 1.6 - 0.6;
            self.foot(cv, s, right.x + right.w - panel::CONTROL_W * s, right.y);
        }
        cv.alpha = 1.0;
        cv.clip = pill;
        self.hits.push((Rect { y: pill.y.max(bottom - bar - 10.0 * s), h: pill.h.min(bar + 10.0 * s), ..pill }, Hit::Pill));
        if day {
            cv.clip = all;
            return parts;
        }
        // the old content leaves quickly, the new one follows; both stay centred while the pill grows
        let f = self.fade.x.clamp(0.0, 1.0);
        for (v, a) in [(self.old_view.clone(), 1.0 - f * 2.5), (self.view.clone(), f * 1.6 - 0.6)] {
            if a > 0.0 {
                let (vw, vh) = self.pill(&v, None, s, 0.0, 0.0);
                let at = Rect::new(pill.x + (pill.w - vw) / 2.0, pill.y + (pill.h - vh) / 2.0, vw, vh);
                self.pill(&v, Some((cv, a.min(1.0))), s, at.x, at.y);
            }
        }
        cv.clip = all;
        parts
    }

    /// Menu button and apps. Without a canvas it only measures.
    fn left(&mut self, cv: Option<&mut Canvas>, s: f32, x: f32, y: f32) -> f32 {
        let mut pen = 12.0 * s;
        let button = Rect::new(x + pen, y + 10.0 * s, 44.0 * s, 44.0 * s);
        pen += 44.0 * s;
        let size = (40.0 * s).round();
        let Some(cv) = cv else {
            return pen + self.items.len() as f32 * (10.0 * s + size) + 12.0 * s;
        };
        self.hits.push((button, Hit::Menu));
        let over = self.mouse.is_some_and(|(mx, my)| button.has(mx, my));
        cv.round(button, 22.0 * s, Color::PALE.alpha(if over { 1.1 } else { 0.62 }));
        self.ink.icon(cv, icons::GRID, 24.0 * s, button.x + 10.0 * s, button.y + 10.0 * s, Color::TEXT);
        for n in 0..self.items.len() {
            pen += 10.0 * s;
            let it = &mut self.items[n];
            let a = it.show.x.clamp(0.0, 1.0);
            let tile = Rect::new(x + pen, y + (12.0 + it.lift.x) * s, size, size);
            if it.icon.is_none()
                && let Some(png) = it.app.as_ref().and_then(|a| apps::icon_png(&a.icon)).filter(|_| icons::own(&it.id).is_none())
            {
                it.icon = Image::from_png(&png, size as i32, false);
            }
            if let Some(i) = &it.icon {
                cv.image(i, tile.x, tile.y, a);
            } else {
                let own = icons::own(&it.id);
                cv.round(tile, 11.0 * s, own.map_or(Color(52, 73, 79, 1.0), |o| o.1).alpha(a));
                if let Some((icon, _)) = own {
                    self.ink.icon(cv, icon, 21.0 * s, tile.x + 9.5 * s, tile.y + 9.5 * s, Color::TEXT.alpha(a));
                } else {
                    let name = it.app.as_ref().map_or(&it.id, |a| &a.name);
                    let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                    let lw = self.ink.width(&letter, Weight::Semi, 20.0 * s);
                    self.ink.text(cv, &letter, Weight::Semi, 20.0 * s, tile.x + (size - lw) / 2.0, tile.y + size / 2.0, Color::TEXT.alpha(a));
                }
            }
            let it = &self.items[n];
            if it.open > 0 {
                let dw = if it.active { 16.0 } else { 6.0 } * s;
                cv.round(Rect::new(tile.x + (size - dw) / 2.0, y + 56.0 * s, dw, 4.0 * s), 2.0 * s, Color::ACCENT.alpha(a));
            }
            self.hits.push((Rect::new(tile.x - 5.0 * s, y, size + 10.0 * s, BAR * s), Hit::App(n)));
            pen += size;
        }
        0.0
    }

    /// Sound, network and battery. Without a canvas it only measures.
    fn right(&mut self, mut cv: Option<&mut Canvas>, s: f32, x: f32, y: f32) -> f32 {
        let (mut pen, mid, mut any) = (24.0 * s, y + BAR * s / 2.0, false);
        let mut icons_ = vec![];
        if self.config.volume {
            icons_.push((if self.muted || self.volume == 0 { icons::MUTED } else { icons::VOLUME }, Color::TEXT, Some(Hit::Sound)));
        }
        if self.config.wifi {
            match self.net {
                Net::None => {}
                Net::Cable => icons_.push((icons::CABLE, Color::TEXT, None)),
                Net::Wifi(_) => icons_.push((icons::WIFI[3], Color::TEXT, None)),
                Net::WifiOff => icons_.push((icons::WIFI[3], Color::PALE, None)),
            }
        }
        for (i, c, hit) in icons_ {
            pen += if any { 20.0 * s } else { 0.0 };
            any = true;
            if let Some(cv) = cv.as_deref_mut() {
                let (ix, iy) = (x + pen, mid - 12.0 * s);
                match self.net {
                    // weak signal: the missing arcs stay visible, but pale
                    Net::Wifi(n) if i == icons::WIFI[3] && n < 3 => {
                        self.ink.icon(cv, i, 24.0 * s, ix, iy, Color::PALE);
                        self.ink.icon(cv, icons::WIFI[n as usize], 24.0 * s, ix, iy, c);
                    }
                    _ => self.ink.icon(cv, i, 24.0 * s, ix, iy, c),
                }
                if let Some(h) = hit {
                    self.hits.push((Rect::new(ix - 10.0 * s, y, 44.0 * s, BAR * s), h));
                }
            }
            pen += 24.0 * s;
        }
        if let (true, Some(b)) = (self.config.battery, self.battery) {
            pen += if any { 20.0 * s } else { 0.0 };
            any = true;
            let t = self.lang.percent(b.percent);
            let c = if b.percent <= 15 && !b.charging { Color::ACCENT } else { Color::TEXT };
            if let Some(cv) = cv.as_deref_mut() {
                let (ix, line) = (x + pen, (1.8 * s).max(1.0));
                let body = Rect::new(ix + 2.0 * s, mid - 6.5 * s, 22.0 * s, 13.0 * s);
                self.ink.icon(cv, "M6 5.500h12a4 4 0 0 1 4 4v5a4 4 0 0 1-4 4h-12a4 4 0 0 1-4-4v-5a4 4 0 0 1 4-4z", 24.0 * s, ix, mid - 12.0 * s, c);
                cv.round(Rect::new(body.x + body.w + 1.6 * s, mid - 2.5 * s, line, 5.0 * s), line / 2.0, c);
                cv.round(Rect::new(ix + 5.0 * s, mid - 3.2 * s, (14.0 * b.percent as f32 / 100.0).max(1.5) * s, 6.4 * s), 1.8 * s, if b.charging && b.percent < 95 { Color::ACCENT } else { c });
                self.ink.text(cv, &t, Weight::Medium, 17.0 * s, x + pen + 37.0 * s, mid, c);
            }
            pen += 37.0 * s + self.ink.width(&t, Weight::Medium, 17.0 * s);
        }
        // the clock moves here while the pill shows music
        if matches!(self.view, View::Music | View::MusicOpen) {
            pen += if any { 20.0 * s } else { 0.0 };
            any = true;
            let n = system::now();
            let t = format!("{:02}:{:02}", n.hour, n.minute);
            let tw = self.ink.width(&t, Weight::Semi, 18.0 * s);
            if let Some(cv) = cv {
                let b = Rect::new(x + pen - 10.0 * s, y + 10.0 * s, tw + 24.0 * s, 44.0 * s);
                if self.mouse.is_some_and(|(x, y)| b.has(x, y)) {
                    cv.round(Rect { w: tw + 20.0 * s, ..b }, 22.0 * s, Color::PALE.alpha(0.6));
                }
                self.ink.text(cv, &t, Weight::Semi, 18.0 * s, x + pen, mid, Color::TEXT);
                self.hits.push((b, Hit::Clock));
            }
            pen += tw;
        }
        if any { pen + 24.0 * s } else { 0.0 }
    }

    /// The content of the pill. Returns its size; draws only when a canvas and an opacity are given.
    fn pill(&mut self, v: &View, mut cv: Option<(&mut Canvas, f32)>, s: f32, x: f32, y: f32) -> (f32, f32) {
        let mid = y + BAR * s / 2.0;
        match v {
            View::Clock => {
                let n = system::now();
                let (t, d) = (format!("{:02}:{:02}", n.hour, n.minute), self.lang.date(n.weekday, n.day, n.month));
                let tw = self.ink.width(&t, Weight::Semi, 24.0 * s);
                let end = 68.0 * s + tw + self.ink.width(&d, Weight::Medium, 17.0 * s);
                // a timer stands beside the date; its place does not change with every number
                let timer = self.timer.as_ref().map(|t| (panel::clock(t.left()), t.focus, t.waits.is_some()));
                let more = timer.as_ref().map_or(0.0, |t| 42.0 * s + self.ink.width(&t.0.replace(|c: char| c.is_ascii_digit(), "0"), Weight::Semi, 18.0 * s));
                if let Some((cv, a)) = cv {
                    if let Some((t, focus, waits)) = timer {
                        let c = if waits { Color::SOFT } else { Color::ACCENT }.alpha(a);
                        self.ink.icon(cv, if focus { icons::TARGET } else { icons::CLOCK }, 18.0 * s, x + end - 12.0 * s, mid - 9.0 * s, c);
                        self.ink.text(cv, &t, Weight::Semi, 18.0 * s, x + end + 14.0 * s, mid, c);
                    }
                    self.ink.text(cv, &t, Weight::Semi, 24.0 * s, x + 28.0 * s, mid, Color::TEXT.alpha(a));
                    self.ink.text(cv, &d, Weight::Medium, 17.0 * s, x + 40.0 * s + tw, mid + s, Color::SOFT.alpha(a));
                }
                (end + more, BAR * s)
            }
            View::Volume | View::Light | View::AppSound(_) => {
                let light = *v == View::Light;
                let value = match v { View::Light => self.light_x, View::Volume => self.volume_x, _ => self.app_x };
                let (number, size) = match v {
                    View::AppSound(name) => (self.ink.fit(name, Weight::Semi, 18.0 * s, 200.0 * s), 18.0),
                    _ => (((value.target * 100.0).round() as u32).to_string(), 26.0),
                };
                let nw = self.ink.width(&number, Weight::Semi, size * s);
                let mut pen = 26.0 * s;
                if light {
                    if let Some((cv, a)) = &mut cv {
                        self.ink.icon(cv, icons::SUN, 24.0 * s, x + pen, mid - 12.0 * s, Color::ACCENT.alpha(*a));
                    }
                    pen += 42.0 * s;
                }
                if let Some((cv, a)) = cv {
                    self.ink.text(cv, &number, Weight::Semi, size * s, x + pen, mid, Color::TEXT.alpha(a));
                    let muted = !light && value.target <= 0.0;
                    for i in 0..motion::BARS {
                        let full = motion::bar_fill(i, value.x);
                        let high = if light { motion::light_height(i) } else { motion::wave_height(i) };
                        let bh = (4.0 + (high - 4.0) * full) * s;
                        let bar = Rect::new(x + pen + nw + (18.0 + i as f32 * 9.0) * s, mid - bh / 2.0, 4.0 * s, bh);
                        let c = match motion::bar_tone(i, value.x) {
                            _ if muted && full <= 0.0 => Color::SOFT,
                            Tone::White => Color::TEXT,
                            Tone::Orange => Color::ACCENT,
                            Tone::Pale => Color::PALE,
                        };
                        cv.round(bar, 2.0 * s, c.alpha(a));
                    }
                }
                (pen + nw + (18.0 + motion::BARS as f32 * 9.0 - 5.0 + 26.0) * s, BAR * s)
            }
            View::Note { note, icon } => {
                let title = self.ink.fit(&note.title, Weight::Semi, 17.0 * s, 420.0 * s);
                let body = self.ink.fit(&note.body, Weight::Regular, 14.0 * s, 420.0 * s);
                let tw = self.ink.width(&title, Weight::Semi, 17.0 * s).max(self.ink.width(&body, Weight::Regular, 14.0 * s));
                let mut pen = 24.0 * s;
                if let Some(i) = icon {
                    if let Some((cv, a)) = &mut cv {
                        self.ink.icon(cv, i, 22.0 * s, x + pen, mid - 11.0 * s, Color::ACCENT.alpha(*a));
                    }
                    pen += 38.0 * s;
                }
                if let Some((cv, a)) = &mut cv {
                    self.two_lines(cv, &title, &body, s, x + pen, mid, *a);
                }
                pen += tw;
                if note.opens {
                    pen += 40.0 * s;
                    let t = self.lang.open.clone();
                    if let Some((cv, a)) = cv {
                        self.ink.text(cv, &t, Weight::Semi, 16.0 * s, x + pen, mid, Color::ACCENT.alpha(a));
                    }
                    pen += self.ink.width(&t, Weight::Semi, 16.0 * s);
                }
                (pen + 24.0 * s, BAR * s)
            }
            View::Music | View::MusicOpen => {
                let Some(t) = self.track.clone() else { return (BAR * s, BAR * s) };
                if *v == View::MusicOpen {
                    let (w, h) = (430.0 * s, 72.0 * s);
                    if let Some((cv, a)) = cv {
                        self.music_open(cv, a, &t, s, Rect::new(x, y, w, h));
                    }
                    return (w, h);
                }
                let title = self.ink.fit(&t.title, Weight::Semi, 17.0 * s, 260.0 * s);
                let artist = self.ink.fit(&t.artist, Weight::Regular, 14.0 * s, 260.0 * s);
                let tw = self.ink.width(&title, Weight::Semi, 17.0 * s).max(self.ink.width(&artist, Weight::Regular, 14.0 * s));
                if let Some((cv, a)) = cv {
                    self.cover(cv, a, &t, 44.0 * s, 22.0 * s, x + 10.0 * s, y + 10.0 * s);
                    self.two_lines(cv, &title, &artist, s, x + 68.0 * s, mid, a);
                    self.wave(cv, a, &t, s, x + 96.0 * s + tw, mid, 26.0);
                }
                ((96.0 + 36.0 + 22.0) * s + tw, BAR * s)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn two_lines(&mut self, cv: &mut Canvas, a: &str, b: &str, s: f32, x: f32, mid: f32, alpha: f32) {
        if b.is_empty() {
            self.ink.text(cv, a, Weight::Semi, 17.0 * s, x, mid, Color::TEXT.alpha(alpha));
        } else {
            self.ink.text(cv, a, Weight::Semi, 17.0 * s, x, mid - 9.0 * s, Color::TEXT.alpha(alpha));
            self.ink.text(cv, b, Weight::Regular, 14.0 * s, x, mid + 11.0 * s, Color::SOFT.alpha(alpha));
        }
    }

    /// Bars that move with a playing song
    #[allow(clippy::too_many_arguments)]
    fn wave(&self, cv: &mut Canvas, a: f32, t: &Track, s: f32, x: f32, mid: f32, high: f32) {
        let time = if t.playing { t.at.elapsed().as_secs_f32() } else { 0.0 };
        for (i, base) in [0.4f32, 0.85, 0.55, 1.0, 0.35].into_iter().enumerate() {
            let k = if t.playing { 0.65 + 0.35 * (time * (5.0 + i as f32 * 0.9) + i as f32 * 1.7).sin() } else { 0.25 };
            let bh = (high * base * k).max(4.0) * s;
            cv.round(Rect::new(x + i as f32 * 8.0 * s, mid - bh / 2.0, 4.0 * s, bh), 2.0 * s, Color::ACCENT.alpha(a));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cover(&mut self, cv: &mut Canvas, a: f32, t: &Track, size: f32, radius: f32, x: f32, y: f32) {
        if self.art.is_none()
            && let Some(f) = &self.art_file
        {
            // one copy, as large as the player needs it
            let px = (76.0 * self.scale()).round() as i32;
            match std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() < 8_000_000).then(|| Photo::load(f, px, px)).flatten() {
                Some(p) => self.art = Some(p),
                // still on its way, or not a picture
                None if t.art.starts_with("https:") => {}
                None => self.art_file = None,
            }
        }
        let old = cv.alpha;
        cv.alpha *= a;
        match &self.art {
            Some(p) => cv.photo(p, Rect::new(x.round(), y.round(), size.round(), size.round()), radius),
            None => {
                let clip = cv.clip;
                for n in 0..size.round() as i32 {
                    let k = n as f32 / size;
                    let mix = |a: f32, b: f32| (a + (b - a) * k) as u8;
                    cv.clip = Rect::new(clip.x.max(x), (y + n as f32).round(), size.min(clip.x + clip.w - x), 1.0).cut(clip);
                    cv.round(Rect::new(x, y.round(), size, size), radius, Color(mix(242.0, 89.0), mix(140.0, 64.0), 127, 1.0));
                }
                cv.clip = clip;
            }
        }
        cv.alpha = old;
    }

    fn music_open(&mut self, cv: &mut Canvas, a: f32, t: &Track, s: f32, r: Rect) {
        self.cover(cv, a, t, 48.0 * s, 24.0 * s, r.x + 14.0 * s, r.y + 12.0 * s);
        let (x, w) = (r.x + 78.0 * s, r.w - (78.0 + 18.0 + 90.0 + 16.0) * s);
        let title = self.ink.fit(&t.title, Weight::Semi, 17.0 * s, w);
        let tw = self.ink.text(cv, &title, Weight::Semi, 17.0 * s, x, r.y + 27.0 * s, Color::TEXT.alpha(a));
        if w - tw > 50.0 * s {
            let artist = self.ink.fit(&t.artist, Weight::Regular, 15.0 * s, w - tw - 8.0 * s);
            self.ink.text(cv, &artist, Weight::Regular, 15.0 * s, x + tw + 8.0 * s, r.y + 27.0 * s, Color::SOFT.alpha(a));
        }
        self.progress(cv, a, t, s, Rect::new(x, r.y + 48.0 * s, w, 3.0 * s));
        for (i, (icon, hit, size)) in [(if t.playing { icons::PAUSE } else { icons::PLAY }, Hit::PlayPause, 28.0), (icons::NEXT, Hit::Next, 24.0)].into_iter().enumerate() {
            let b = Rect::new(r.x + r.w - (18.0 + 90.0 - i as f32 * 46.0) * s, r.y + 14.0 * s, 44.0 * s, 44.0 * s);
            if self.mouse.is_some_and(|(x, y)| b.has(x, y)) {
                cv.round(b, 22.0 * s, Color::PALE.alpha(0.6 * a));
            }
            self.ink.solid(cv, icon, size * s, b.x + (22.0 - size / 2.0) * s, b.y + (22.0 - size / 2.0) * s, Color::TEXT.alpha(a));
            self.hits.push((b, hit));
        }
    }

    fn progress(&self, cv: &mut Canvas, a: f32, t: &Track, s: f32, line: Rect) {
        if t.length > 1.0 {
            let gone = t.gone();
            cv.round(line, 1.5 * s, Color::PALE.alpha(a));
            cv.round(Rect { w: line.w * (gone / t.length).clamp(0.0, 1.0), ..line }, 1.5 * s, Color::ACCENT.alpha(a));
        }
    }

    // ---- mouse ----

    fn over(&self) -> Option<Hit> {
        let (x, y) = self.mouse?;
        self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1)
    }

    fn click(&mut self, button: u32) {
        match self.over() {
            Some(Hit::App(n)) => {
                self.click_app(n, button == 0x112);
                self.close_panel();
            }
            Some(Hit::Menu) => self.toggle_panel(Kind::Menu),
            Some(Hit::Clock) => self.toggle_panel(Kind::Day),
            Some(Hit::Right | Hit::Sound) => self.toggle_panel(Kind::Control),
            Some(Hit::Act(n)) => self.act([Act::Lock, Act::Restart, Act::Off, Act::Settings, Act::Sleep][n.min(4) as usize].clone()),
            Some(h @ (Hit::PlayPause | Hit::Next)) => {
                if let Some(b) = &mut self.bus {
                    b.control(if h == Hit::Next { "Next" } else { "PlayPause" });
                }
            }
            Some(Hit::Pill) => {
                if let View::Note { note, .. } = self.view.clone() {
                    self.notes.retain(|n| !matches!(&n.0, View::Note { note: o, .. } if o.id == note.id));
                    if let (Some(b), true) = (&mut self.bus, note.id > 0) {
                        if note.opens { b.open(note.id) } else { b.closed(note.id, 2) }
                    }
                } else {
                    self.toggle_panel(Kind::Day);
                }
            }
            _ => {}
        }
        self.dirty = true;
    }
}

/// The file with the picture of a song. One from the internet is fetched beside us, over a safe connection only.
fn art(url: &str) -> Option<std::path::PathBuf> {
    if let Some(f) = url.strip_prefix("file://") {
        return Some(crate::files::ops::decode(f));
    }
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return None;
    }
    let file = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("yurt-song-picture");
    let (to, url) = (file.clone(), url.to_string());
    let _ = std::fs::remove_file(&file);
    std::thread::spawn(move || {
        let new = to.with_extension(format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_digit(), ""));
        let ok = std::process::Command::new("curl").args(["-sfg", "-m", "15", "--proto", "=https", "--max-filesize", "4000000", "-o"]).arg(&new).arg(&url).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        if ok && std::fs::rename(&new, &to).is_ok() {
            crate::control::tell("art");
        } else {
            let _ = std::fs::remove_file(&new);
        }
    });
    Some(file)
}

impl HasWindows for Shell {
    fn windows(&mut self) -> &mut Vec<Window> {
        &mut self.windows
    }
    fn windows_changed(&mut self) {
        self.count_windows();
    }
}

impl PointerHandler for Shell {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            let on_panel = self.panel.as_ref().is_some_and(|p| p.layer.wl_surface() == &e.surface);
            if !on_panel && self.layer.as_ref().is_none_or(|l| l.wl_surface() != &e.surface) {
                continue; // a panel that is already gone
            }
            let before = self.over();
            match e.kind {
                PointerEventKind::Leave { .. } => self.mouse = None,
                _ => self.mouse = Some((e.position.0 as f32 * self.factor as f32, e.position.1 as f32 * self.factor as f32)),
            }
            if on_panel {
                let (x, y) = (e.position.0 as f32 * self.factor as f32, e.position.1 as f32 * self.factor as f32);
                self.mouse = self.mouse.map(|m| (m.0, m.1 - self.panel_above()));
                if !self.panel_mouse(x, y, &e.kind) {
                    self.mouse = None;
                }
            }
            let after = self.over();
            if before != after {
                self.dirty = true;
                for (n, i) in self.items.iter_mut().enumerate() {
                    i.lift.to(if after == Some(Hit::App(n)) { -3.0 } else { 0.0 });
                }
            }
            match e.kind {
                PointerEventKind::Press { button, .. } if self.mouse.is_some() => self.click(button),
                PointerEventKind::Axis { vertical, .. } if matches!(after, Some(Hit::Right | Hit::Sound)) => {
                    let d = if vertical.absolute != 0.0 { vertical.absolute } else { vertical.discrete as f64 };
                    if d != 0.0 {
                        self.own(&["volume", if d < 0.0 { "up" } else { "down" }]);
                    }
                }
                // the wheel over an app changes only that app
                PointerEventKind::Axis { vertical, .. } if self.mouse.is_some() && let Some(Hit::App(n)) = after => {
                    let d = if vertical.absolute != 0.0 { vertical.absolute } else { vertical.discrete as f64 };
                    let now = Instant::now();
                    if d != 0.0 && now >= self.next_set && self.items.get(n).is_some_and(|i| i.open > 0) {
                        self.next_set = now + Duration::from_millis(120);
                        self.own(&["volume", "app", &self.items[n].id, if d < 0.0 { "up" } else { "down" }]);
                    }
                }
                _ => {}
            }
        }
    }
}

impl CompositorHandler for Shell {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.waiting_frame = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, o: &wl_output::WlOutput) {
        self.output = Some(o.clone());
        self.screen_changed(o);
    }
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, o: wl_output::WlOutput) {
        if self.layer.is_none() {
            self.open_layer(qh);
        }
        if let (true, Some(m)) = (self.config.night, &self.gamma) {
            self.nights.push(crate::night::start(m, &o, qh));
        }
        if self.outputs.outputs().count() == 1 {
            self.screen_changed(&o);
        }
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        if self.outputs.outputs().count() == 1 {
            self.screen_changed(&o);
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, qh: &QueueHandle<Self>, l: &LayerSurface) {
        if self.layer.as_ref().is_none_or(|b| b.wl_surface() != l.wl_surface()) {
            return self.drop_panel();
        }
        self.drop_panel();
        self.output = None;
        // the screen was unplugged; move to another one, or wait for one
        self.layer = None;
        self.ready = false;
        if self.outputs.outputs().count() > 0 {
            self.open_layer(qh);
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if self.layer.as_ref().is_none_or(|b| b.wl_surface() != l.wl_surface()) {
            return self.configure_panel(&c);
        }
        self.width = c.new_size.0.max(1);
        self.ready = true;
        self.dirty = true;
        self.waiting_frame = false;
    }
}

impl SeatHandler for Shell {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
        if c == Capability::Keyboard && self.panel.as_ref().is_some_and(|p| !p.closing) && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
        }
        if let (None, Some(m)) = (&self.clip, &self.clips) {
            self.clip = Some(m.get_data_device(&seat, qh, Clip));
        }
        self.seat = Some(seat);
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
            self.mouse = None;
        }
        if c == Capability::Keyboard {
            self.drop_keyboard();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {
        self.seat = None;
    }
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_registry!(Shell);
smithay_client_toolkit::delegate_dispatch2!(Shell);
