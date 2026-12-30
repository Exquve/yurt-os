//! The lock screen, a process of its own: the window manager keeps everything hidden until it says
//! "unlock", even when it crashes. The password goes to PAM, the system's own login check.
use crate::{config::Config, draw::{Canvas, Color, Ink, Rect, Weight}, icons, lang::Lang, motion::Spring, system};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        Connection, QueueHandle,
        globals::registry_queue_init,
        protocol::{wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState, keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers}},
    session_lock::{SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{ffi::{CStr, CString, c_char, c_int, c_void}, io::{Read, Write}, os::{fd::{AsFd, AsRawFd}, unix::net::UnixStream}, process::Command, time::{Duration, Instant}};

/// Starts the lock screen and, if it crashes, starts it again: otherwise nobody could unlock.
pub fn run() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    for _ in 0..20 {
        let end = Command::new(&me).arg("lock-screen").status().map_err(|e| e.to_string())?;
        match end.code() {
            Some(0) => return Ok(()),
            Some(3) => return Err("the screen is already locked, or cannot be locked".into()),
            _ => std::thread::sleep(Duration::from_millis(300)),
        }
    }
    Err("the lock screen keeps failing".into())
}

// ---- password ----

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}
#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}
type Talk = extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;
#[repr(C)]
struct Conversation {
    talk: Talk,
    data: *mut c_void,
}

/// PAM asks, we answer every question for hidden text with the password.
extern "C" fn talk(n: c_int, ask: *const *const Message, out: *mut *mut Response, data: *mut c_void) -> c_int {
    const FAILED: c_int = 19;
    if !(1..=32).contains(&n) {
        return FAILED;
    }
    // SAFETY: PAM passes `n` valid questions and frees the answers, which come from calloc and
    // strdup as it requires. `data` is the CString that `check` keeps alive during the call.
    unsafe {
        let all = libc::calloc(n as usize, size_of::<Response>()) as *mut Response;
        if all.is_null() {
            return FAILED;
        }
        for i in 0..n as usize {
            if (**ask.add(i)).style == 1 {
                (*all.add(i)).text = libc::strdup(data as *const c_char);
            }
        }
        *out = all;
    }
    0
}

fn wipe(b: &mut [u8]) {
    for x in b {
        // SAFETY: a plain write to a valid byte that the compiler may not leave out.
        unsafe { std::ptr::write_volatile(x, 0) };
    }
}

/// Asks PAM whether the password is right. Slow after a wrong one, so it runs on its own thread.
fn check(user: &str, password: &str) -> bool {
    let (Ok(user), Ok(pass)) = (CString::new(user), CString::new(password)) else { return false };
    let conv = Conversation { talk, data: pass.as_ptr() as *mut c_void };
    // SAFETY: the types below are those in security/pam_appl.h; every pointer outlives the calls.
    let ok = unsafe {
        let lib = libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW);
        let find = |n: &CStr| if lib.is_null() { std::ptr::null_mut() } else { libc::dlsym(lib, n.as_ptr()) };
        let all = [c"pam_start", c"pam_authenticate", c"pam_acct_mgmt", c"pam_end"].map(find);
        if all.iter().any(|f| f.is_null()) {
            eprintln!("yurt-shell: PAM is missing");
            false
        } else {
            type Step = extern "C" fn(*mut c_void, c_int) -> c_int;
            let start: extern "C" fn(*const c_char, *const c_char, *const Conversation, *mut *mut c_void) -> c_int = std::mem::transmute(all[0]);
            let [auth, account, end]: [Step; 3] = [all[1], all[2], all[3]].map(|f| std::mem::transmute::<*mut c_void, Step>(f));
            let mut pam = std::ptr::null_mut();
            if start(c"yurt-lock".as_ptr(), user.as_ptr(), &conv, &mut pam) != 0 {
                false
            } else {
                let mut r = auth(pam, 0);
                if r == 0 {
                    r = account(pam, 0);
                }
                end(pam, r);
                r == 0
            }
        }
    };
    wipe(&mut pass.into_bytes());
    ok
}

/// Login name and the name to show.
fn person() -> (String, String) {
    // SAFETY: getpwuid returns null or a record that stays valid, nothing else here calls it.
    unsafe {
        let p = libc::getpwuid(libc::getuid());
        if p.is_null() {
            return Default::default();
        }
        let text = |c: *const c_char| if c.is_null() { String::new() } else { CStr::from_ptr(c).to_string_lossy().into_owned() };
        let (login, full) = (text((*p).pw_name), text((*p).pw_gecos));
        let full = full.split(',').next().unwrap_or_default().trim().to_string();
        (login.clone(), if full.is_empty() { login } else { full })
    }
}

// ---- screen ----

struct Screen {
    output: wl_output::WlOutput,
    lock: SessionLockSurface,
    size: (u32, u32),
    factor: i32,
    pool: SlotPool,
    /// Sky, clock and hills; drawn again when the minute or the clock's strength changes
    back: Vec<u8>,
    back_for: (u32, bool, i32, i32),
}

#[derive(PartialEq, Clone, Copy)]
enum State {
    Ready,
    Checking,
    Wrong,
}

struct Lock {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    lock: Option<SessionLock>,
    screens: Vec<Screen>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    ink: Ink,
    lang: Lang,
    login: String,
    name: String,
    reduced: bool,
    input: String,
    caps: bool,
    state: State,
    result: Option<UnixStream>,
    held: Option<Instant>,
    pill: Spring,
    tall: Spring,
    dirty: bool,
    end: Option<i32>,
}

pub fn screen() -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no desktop: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<Lock>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let config = Config::load();
    crate::ground::load(crate::config::WALLPAPER);
    let (login, name) = person();
    let mut s = Lock {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        lock: None,
        screens: vec![],
        keyboard: None,
        ink: Ink::new(),
        lang: Lang::load(&config.language),
        login,
        name,
        reduced: config.reduced_motion,
        // never grows, so no copy of the password stays behind in memory
        input: String::with_capacity(1024),
        caps: false,
        state: State::Ready,
        result: None,
        held: None,
        pill: Spring::at(0.0),
        tall: Spring::at(64.0),
        dirty: true,
        end: None,
    };
    queue.roundtrip(&mut s).map_err(|e| e.to_string())?;
    match SessionLockState::new(&globals, &qh).lock(&qh) {
        Ok(l) => s.lock = Some(l),
        Err(e) => {
            eprintln!("yurt-shell: {e}");
            std::process::exit(3)
        }
    }
    for o in s.outputs.outputs().collect::<Vec<_>>() {
        s.cover(&qh, o);
    }

    let (mut last, mut minute) = (Instant::now(), 99);
    loop {
        queue.dispatch_pending(&mut s).map_err(|e| e.to_string())?;
        if let Some(code) = s.end {
            if code == 0
                && let Some(l) = s.lock.take()
            {
                l.unlock();
                queue.roundtrip(&mut s).map_err(|e| e.to_string())?;
            }
            std::process::exit(code);
        }
        let (now, clock) = (Instant::now(), system::now());
        s.dirty |= clock.minute != minute;
        minute = clock.minute;
        if s.held.is_some_and(|h| now >= h) {
            s.held = Some(now + Duration::from_millis(33));
            s.erase();
        }
        let moving = s.pill.moving() || s.tall.moving();
        if s.dirty || moving {
            s.draw(now - last);
        }
        last = now;
        conn.flush().map_err(|e| e.to_string())?;
        let mut wait = (60 - clock.second.min(59)) as i32 * 1000;
        if s.pill.moving() || s.tall.moving() {
            wait = 14;
        } else if let Some(h) = s.held {
            wait = h.saturating_duration_since(now).as_millis() as i32 + 1;
        }
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [guard.connection_fd().as_fd().as_raw_fd(), s.result.as_ref().map_or(-1, |r| r.as_raw_fd())].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: `fds` is an array of two valid entries; negative numbers are skipped.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) } <= 0 {
            continue;
        }
        if fds[0].revents != 0 {
            use smithay_client_toolkit::reexports::client::backend::WaylandError;
            if let Err(e) = guard.read()
                && !matches!(&e, WaylandError::Io(i) if i.kind() == std::io::ErrorKind::WouldBlock)
            {
                return Err(e.to_string());
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0
            && let Some(mut r) = s.result.take()
        {
            let mut b = [0u8];
            if r.read(&mut b).is_ok_and(|n| n == 1) && b[0] == 1 {
                s.end = Some(0);
            }
            s.state = State::Wrong;
            s.dirty = true;
        }
    }
}

/// The desktop's picture, drawn from shapes: the clock stands between the sun and the hills.
fn landscape(px: &mut [u8], w: i32, h: i32, clock: impl FnOnce(&mut Canvas, f32)) {
    let k = (w as f32 / 1920.0).max(h as f32 / 1080.0);
    let (ox, oy) = ((w as f32 - 1920.0 * k) / 2.0, (h as f32 - 1080.0 * k) / 2.0);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let (top, middle, low, glow, sun) = ([10., 26., 32.], [29., 70., 80.], [138., 106., 98.], [244., 178., 122.], [255., 227., 188.]);
    let put = |p: &mut [u8], c: [f32; 3], x: i32, y: i32| {
        // neighbours round differently, so that no steps are seen in the soft colours
        let g = [0.1, 0.6, 0.85, 0.35][((x & 1) + (y & 1) * 2) as usize];
        p.copy_from_slice(&[(c[2] + g) as u8, (c[1] + g) as u8, (c[0] + g) as u8, 255]);
    };
    for y in 0..h {
        let dy = (y as f32 + 0.5 - oy) / k;
        let t = dy / 1080.0;
        let sky = if t < 0.45 { mix(top, middle, t / 0.45) } else { mix(middle, low, (t - 0.45) / 0.17) };
        for x in 0..w {
            let dx = (x as f32 + 0.5 - ox) / k;
            let near = (1.0 - ((dx - 1365.0) / 660.0).hypot((dy - 650.0) / 480.0)).max(0.0);
            let near = near * near * (3.0 - 2.0 * near);
            let disc = (75.0 - (dx - 1365.0).hypot(dy - 635.0)) * k + 0.5;
            put(&mut px[((y * w + x) * 4) as usize..][..4], mix(mix(sky, glow, near * 1.15), sun, disc), x, y);
        }
    }
    let mut cv = Canvas::new(px, w, h, Rect::new(0.0, 0.0, w as f32, h as f32));
    clock(&mut cv, k);
    // each hill is lit at its top and dark at its foot, `deep` further down
    for (cx, cy, rx, ry, c, foot, deep) in [
        (1650.0, 1140.0, 950.0, 500.0, [122., 114., 108.], [44., 74., 79.], 450.0), (340.0, 1050.0, 950.0, 450.0, [66., 108., 112.], [23., 50., 57.], 450.0),
        (1470.0, 1240.0, 1050.0, 450.0, [40., 80., 85.], [12., 31., 37.], 300.0), (450.0, 1270.0, 950.0, 400.0, [21.0f32, 50., 58.], [8.0f32, 21., 25.], 220.0),
    ] {
        for x in 0..w {
            let dx = ((x as f32 + 0.5 - ox) / k - cx) / rx;
            if dx.abs() >= 1.0 {
                continue;
            }
            // the hill's edge in this column; only the pixel on the edge is mixed
            let edge = (cy - ry * (1.0f32 - dx * dx).sqrt()) * k + oy;
            for y in (edge.floor() as i32).clamp(0, h)..h {
                let p = &mut cv.px[((y * w + x) * 4) as usize..][..4];
                let old = [p[2] as f32, p[1] as f32, p[0] as f32];
                let down = ((y as f32 + 0.5 - oy) / k - (cy - ry)) / deep;
                put(p, mix(old, mix(c, foot, down), y as f32 + 1.0 - edge), x, y);
            }
        }
    }
}

impl Lock {
    fn cover(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let (Some(l), Ok(pool)) = (&self.lock, SlotPool::new(4096, &self.shm)) else { return };
        if self.screens.iter().any(|s| s.output == output) {
            return;
        }
        let factor = self.outputs.info(&output).map_or(1, |i| i.scale_factor.max(1));
        let surface = self.compositor.create_surface(qh);
        surface.set_buffer_scale(factor);
        let lock = l.create_lock_surface(surface, &output, qh);
        self.screens.push(Screen { output, lock, size: (0, 0), factor, pool, back: vec![], back_for: (99, false, 0, 0) });
    }

    fn draw(&mut self, dt: Duration) {
        self.dirty = false;
        let typing = !self.input.is_empty() || self.state != State::Ready;
        self.pill.to(typing as u8 as f32);
        self.tall.to(if typing { 88.0 } else { 64.0 });
        self.pill.step(dt, self.reduced);
        self.tall.step(dt, self.reduced);
        let n = system::now();
        let time = format!("{:02}:{:02}", n.hour, n.minute);
        let date = self.lang.date(n.weekday, n.day, n.month);
        for i in 0..self.screens.len() {
            let sc = &mut self.screens[i];
            let (w, h) = (sc.size.0 as i32 * sc.factor, sc.size.1 as i32 * sc.factor);
            if w == 0 || h == 0 {
                continue;
            }
            let want = (n.minute, typing, w, h);
            if sc.back_for != want {
                sc.back_for = want;
                sc.back.resize((w * h * 4) as usize, 0);
                let (ink, a) = (&mut self.ink, if typing { 0.55 } else { 1.0 });
                landscape(&mut sc.back, w, h, |cv, _| {
                    let s = (h as f32 / 1080.0).min(w as f32 / 1920.0);
                    let size = 560.0 * s;
                    // the numbers stand a little closer than in normal text
                    let near = size * 0.03;
                    let full: f32 = time.chars().map(|c| ink.width(c.encode_utf8(&mut [0; 4]), Weight::Semi, size) - near).sum::<f32>() + near;
                    let mid = (225.0 + 280.0) * s;
                    let band = (6.0 * s).max(2.0).round();
                    let mut y = (mid - size * 0.45).floor();
                    while y < mid + size * 0.45 {
                        let t = ((y - mid) / size + 0.36).clamp(0.0, 0.72) / 0.72;
                        let c = Color(255, (247.0 - 43.0 * t) as u8, (235.0 - 82.0 * t) as u8, (1.0 - 0.25 * t) * a);
                        cv.clip = Rect::new(0.0, y, w as f32, band);
                        let mut x = (w as f32 - full) / 2.0;
                        for ch in time.chars() {
                            x += ink.text(cv, ch.encode_utf8(&mut [0; 4]), Weight::Semi, size, x.round(), mid.round(), c) - near;
                        }
                        y += band;
                    }
                    cv.clip = Rect::new(0.0, 0.0, w as f32, h as f32);
                    let dw = ink.width(&date, Weight::Medium, 34.0 * s);
                    ink.text(cv, &date, Weight::Medium, 34.0 * s, (w as f32 - dw) / 2.0, 190.0 * s, Color::TEXT.alpha(a));
                });
            }
            let s = (h as f32 / 1080.0).clamp(0.75, 2.0 * sc.factor as f32);
            let Ok((buffer, px)) = sc.pool.create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888) else { continue };
            px.copy_from_slice(&sc.back);
            let mut cv = Canvas::new(px, w, h, Rect::new(0.0, 0.0, w as f32, h as f32));
            let ink = &mut self.ink;
            let p = self.pill.x.clamp(0.0, 1.2);

            // what to type, or what went wrong
            let hint = match self.state {
                State::Checking => &self.lang.checking,
                State::Wrong => &self.lang.bad_password,
                _ if self.caps => &self.lang.caps,
                State::Ready => &self.lang.unlock,
            };
            let name = ink.fit(&self.name, Weight::Semi, 17.0 * s, 260.0 * s);
            let rest = 74.0 * s + ink.width(&name, Weight::Semi, 17.0 * s).max(ink.width(hint, Weight::Regular, 14.0 * s)) + 28.0 * s;
            let pw = rest + (460.0 * s - rest) * p;
            let ph = self.tall.x * s;
            let r = Rect::new((w as f32 - pw) / 2.0, h as f32 - 40.0 * s - ph, pw, ph);
            cv.glass(r, 44.0 * s, s);
            let mid = r.y + ph / 2.0;
            let face = (44.0 + 12.0 * p) * s;
            let fx = r.x + (10.0 + 6.0 * p) * s;
            cv.round(Rect::new(fx, mid - face / 2.0, face, face), face / 2.0, Color::ACCENT);
            let first: String = self.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            let fw = ink.width(&first, Weight::Semi, 20.0 * s);
            ink.text(&mut cv, &first, Weight::Semi, 20.0 * s, fx + (face - fw) / 2.0, mid, Color(30, 19, 11, 1.0));
            let all = cv.clip;
            cv.clip = r;
            let tx = fx + face + 20.0 * s;
            let warn = self.state == State::Wrong || self.caps;
            if typing && !self.input.is_empty() {
                cv.alpha = (p * 2.0 - 1.0).clamp(0.0, 1.0);
                let n = self.input.chars().count().min(14);
                for i in 0..n {
                    cv.round(Rect::new(tx + i as f32 * 22.0 * s, mid - 6.5 * s, 13.0 * s, 13.0 * s), 6.5 * s, if self.state == State::Checking { Color::SOFT } else { Color::TEXT });
                }
            } else {
                ink.text(&mut cv, &name, Weight::Semi, 17.0 * s, tx - 8.0 * s, mid - 9.0 * s, Color::TEXT);
                ink.text(&mut cv, hint, Weight::Regular, 14.0 * s, tx - 8.0 * s, mid + 11.0 * s, if warn { Color::ACCENT } else { Color::SOFT });
            }
            if p > 0.5 {
                cv.alpha = (p * 2.0 - 1.0).clamp(0.0, 1.0);
                let b = Rect::new(r.x + r.w - 72.0 * s, mid - 28.0 * s, 56.0 * s, 56.0 * s);
                cv.round(b, 28.0 * s, Color::ACCENT);
                ink.icon(&mut cv, icons::ARROW, 24.0 * s, b.x + 16.0 * s, b.y + 16.0 * s, Color(30, 19, 11, 1.0));
                cv.alpha = 1.0;
            }
            cv.clip = all;
            if typing && self.caps && !self.input.is_empty() {
                let t = &self.lang.caps;
                let tw = ink.width(t, Weight::Medium, 15.0 * s);
                ink.text(&mut cv, t, Weight::Medium, 15.0 * s, (w as f32 - tw) / 2.0, r.y - 24.0 * s, Color::ACCENT);
            }

            // battery, at the right
            if let Some(b) = system::battery("/sys") {
                let t = self.lang.percent(b.percent);
                let bw = 62.0 * s + ink.width(&t, Weight::Medium, 17.0 * s) + 22.0 * s;
                let r = Rect::new(w as f32 - 40.0 * s - bw, h as f32 - 104.0 * s, bw, 64.0 * s);
                cv.glass(r, 32.0 * s, s);
                ink.icon(&mut cv, icons::BOLT, 22.0 * s, r.x + 24.0 * s, r.y + 21.0 * s, if b.charging { Color::ACCENT } else { Color::SOFT });
                ink.text(&mut cv, &t, Weight::Medium, 17.0 * s, r.x + 58.0 * s, r.y + 32.0 * s, Color::TEXT);
            }
            let surface = sc.lock.wl_surface();
            surface.damage_buffer(0, 0, w, h);
            if buffer.attach_to(surface).is_ok() {
                surface.commit();
            }
        }
    }

    fn erase(&mut self) {
        self.input.pop();
        self.dirty = true;
    }

    fn try_password(&mut self) {
        let Ok((mine, mut theirs)) = UnixStream::pair() else { return };
        let (login, mut pass) = (self.login.clone(), self.input.clone());
        self.state = State::Checking;
        self.result = Some(mine);
        std::thread::spawn(move || {
            let ok = check(&login, &pass);
            // SAFETY: only zeros are written, which is valid text.
            wipe(unsafe { pass.as_bytes_mut() });
            let _ = theirs.write_all(&[ok as u8]);
        });
        self.clear();
    }

    fn clear(&mut self) {
        // SAFETY: only zeros are written, which is valid text.
        wipe(unsafe { self.input.as_bytes_mut() });
        self.input.clear();
        self.dirty = true;
    }
}

impl KeyboardHandler for Lock {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.held = None;
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        if self.state == State::Checking {
            return;
        }
        self.held = None;
        match e.keysym {
            Keysym::Return | Keysym::KP_Enter => return self.try_password(),
            Keysym::Escape => {
                self.state = State::Ready;
                return self.clear();
            }
            Keysym::BackSpace => {
                self.held = Some(Instant::now() + Duration::from_millis(400));
                return self.erase();
            }
            _ => {}
        }
        let Some(t) = e.utf8.filter(|t| !t.chars().any(char::is_control)) else { return };
        if !t.is_empty() && self.input.len() + t.len() <= 1000 {
            self.state = State::Ready;
            self.input.push_str(&t);
            self.dirty = true;
        }
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {
        self.held = None;
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        if m.caps_lock != self.caps {
            self.caps = m.caps_lock;
            self.dirty = true;
        }
    }
}

impl SessionLockHandler for Lock {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {}
    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.end = Some(3);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: SessionLockSurface, c: SessionLockSurfaceConfigure, _: u32) {
        if let Some(s) = self.screens.iter_mut().find(|s| s.lock.wl_surface() == surface.wl_surface()) {
            s.size = c.new_size;
            self.dirty = true;
        }
    }
}

impl CompositorHandler for Lock {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}
impl OutputHandler for Lock {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, o: wl_output::WlOutput) {
        self.cover(qh, o);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        self.screens.retain(|s| s.output != o);
    }
}
impl SeatHandler for Lock {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}
impl ShmHandler for Lock {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for Lock {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_registry!(Lock);
smithay_client_toolkit::delegate_dispatch2!(Lock);

#[cfg(test)]
mod tests {
    #[test]
    fn a_wrong_password_stays_out() {
        assert!(!super::check("no-such-user-here", "x"));
        assert!(!super::check("root\0", ""));
    }
}

#[cfg(test)]
mod picture {
    /// Paints the wallpaper file: PICTURE=file cargo test paint -- --ignored
    #[test]
    #[ignore]
    fn paint() {
        let mut m = tiny_skia::Pixmap::new(1920, 1080).unwrap();
        super::landscape(m.data_mut(), 1920, 1080, |_, _| {});
        m.data_mut().as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        std::fs::write(std::env::var("PICTURE").unwrap(), m.encode_png().unwrap()).unwrap();
    }
}
