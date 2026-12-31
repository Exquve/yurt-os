//! My phone: the phones that belong here, and the screen of one of them to look at and to use. The part that runs on
//! an Android phone is scrcpy's, an iPhone is shown by UxPlay; both come with the module "Phone".
mod link;
mod video;

use crate::{config, draw::{Canvas, Color, Photo, Rect, Weight}, icons, lang::Lang, modules, motion::Spring, window::{App, CARD, Cx, DARK, Ui, Wake}};
use link::{Event, Link, keys};
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::{collections::HashMap, process::{Child, Command, Stdio}, sync::{Arc, mpsc::{Receiver, Sender, channel}}, time::{Duration, Instant}};

const HOME: &str = "/opt/scrcpy";
const CABLE: &str = "Connected with a cable";
const LOST: &str = "The connection ended";
const FAILED: &str = "The phone could not be shown";

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Open(String),
    Forget(String),
    Free(String),
    New,
    List,
    /// The page of the iPhone, and starting or stopping there
    Apple,
    Air,
    Modules,
    /// From the phone back to the list
    Leave,
    Touch,
    Back,
    Key(u32),
    Dark,
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Ready,
    /// The phone still asks its owner
    Asks,
    /// Not answering
    Away,
}

/// One line of `adb devices`
#[derive(Clone, PartialEq, Debug)]
struct Device {
    /// How adb calls it: the serial number, or an address
    serial: String,
    /// The serial number, also when it is connected without a cable
    id: String,
    name: String,
    state: State,
}
impl Device {
    fn wireless(&self) -> bool {
        self.serial.contains(':') || self.serial.contains("._adb")
    }
}

/// A phone that was connected before. In the settings: `serial,address,name;…`
#[derive(Clone, PartialEq, Debug)]
struct Known {
    id: String,
    /// Where it was last without a cable, empty when it always had one
    address: String,
    name: String,
}

fn known(t: &str) -> Vec<Known> {
    t.split(';').filter_map(|p| {
        let mut w = p.splitn(3, ',').map(|x| x.trim().to_string());
        Some(Known { id: w.next().filter(|i| !i.is_empty())?, address: w.next()?, name: w.next()? })
    }).collect()
}
fn line(v: &[Known]) -> String {
    let clean = |t: &str| t.replace([',', ';', '\n'], " ");
    v.iter().map(|k| format!("{},{},{}", clean(&k.id), clean(&k.address), clean(&k.name))).collect::<Vec<_>>().join(";")
}

enum News {
    List(Vec<Device>, HashMap<String, (String, String)>),
    /// Looked for known phones without a cable
    Looked,
    /// Which phone goes on without a cable, and its address when that worked
    Free(String, Option<String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    List,
    New,
    Apple,
}

/// The phone that is shown
struct View {
    id: String,
    name: String,
    link: Arc<Link>,
    news: Receiver<Event>,
    /// Where it grew from, in design pixels
    from: Rect,
    /// Where the picture is, in screen pixels
    at: Rect,
    /// How much of the picture is seen: it comes softly
    clear: Spring,
    /// The name of a button lies over the picture
    covered: bool,
    down: bool,
    last: (u32, u32),
    since: Instant,
}
impl View {
    /// A place in the window as a place in the phone's picture
    fn point(&self, m: (f32, f32)) -> (u32, u32) {
        let of = *self.link.video.lock().unwrap();
        let on = |v: f32, from: f32, long: f32, of: u32| (((v - from) / long.max(1.0)).clamp(0.0, 1.0) * of as f32).min(of.saturating_sub(1) as f32) as u32;
        (on(m.0, self.at.x, self.at.w, of.0), on(m.1, self.at.y, self.at.h, of.1))
    }
}

pub struct Phone {
    android: bool,
    iphone: bool,
    known: Vec<Known>,
    now: Vec<Device>,
    /// What each connected phone says about itself: serial number and name
    about: HashMap<String, (String, String)>,
    /// Whether the first answer is there
    looked: bool,
    asking: bool,
    asked: Instant,
    reaching: bool,
    reached: Option<Instant>,
    freeing: Option<String>,
    /// Told by themselves to go on without the cable, once while they are here
    told: Vec<String>,
    /// Keep the phone's own screen off meanwhile
    dark: bool,
    page: Page,
    /// 0 when a page comes, 1 when it is there
    turn: Spring,
    view: Option<View>,
    /// 0 in the list, 1 when the phone is as large as it gets
    grown: Spring,
    /// The last pictures, for the list
    last: HashMap<String, Photo>,
    moved: Instant,
    /// Of the window, in design pixels
    wide: f32,
    still: bool,
    air: Option<Child>,
    message: Option<&'static str>,
    news: (Sender<News>, Receiver<News>),
}

fn adb(args: &[&str]) -> Option<String> {
    let o = Command::new("timeout").arg("8").arg(format!("{HOME}/adb")).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Reads `adb devices -l`.
fn parse(t: &str) -> Vec<Device> {
    t.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        let (serial, state) = (w.next()?, w.next()?);
        let state = match state {
            "device" => State::Ready,
            "unauthorized" | "authorizing" => State::Asks,
            "offline" | "connecting" | "no" => State::Away,
            _ => return None,
        };
        let name = w.find_map(|x| x.strip_prefix("model:")).unwrap_or("").replace('_', " ");
        Some(Device { serial: serial.into(), id: serial.into(), name, state })
    }).collect()
}

/// Puts what the phones say about themselves into the list. One that is there twice, by cable and without, stays once.
fn once(mut v: Vec<Device>, about: &HashMap<String, (String, String)>) -> Vec<Device> {
    for d in &mut v {
        if let Some((id, name)) = about.get(&d.serial) {
            d.id = id.clone();
            if !name.is_empty() {
                d.name = name.clone();
            }
        }
    }
    v.sort_by_key(|d| (d.state != State::Ready, d.wireless()));
    let mut out: Vec<Device> = vec![];
    for d in v {
        if !out.iter().any(|o| o.id == d.id) {
            out.push(d);
        }
    }
    out
}

/// The phone's address in the Wi-Fi, from `ip route`.
fn address(t: &str) -> Option<String> {
    let l = t.lines().find(|l| l.contains(" wlan"))?;
    let mut w = l.split_whitespace();
    w.find(|x| *x == "src")?;
    w.next().filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok()).map(|a| format!("{a}:5555"))
}
/// The address under which a phone announces itself in the network, from `adb mdns services`.
fn announced(t: &str, id: &str) -> Option<String> {
    let l = t.lines().find(|l| l.starts_with(&format!("adb-{id}")) && l.contains("_adb._tcp"))?;
    l.split_whitespace().last().filter(|a| a.parse::<std::net::SocketAddr>().is_ok()).map(Into::into)
}

fn join(to: &str) -> bool {
    adb(&["connect", to]).is_some_and(|t| t.contains("connected to") && !t.contains("cannot"))
}
/// From the cable to Wi-Fi.
fn free(serial: &str) -> Option<String> {
    let to = address(&adb(&["-s", serial, "shell", "ip", "route"])?)?;
    adb(&["-s", serial, "tcpip", "5555"])?;
    (0..5).find(|_| {
        std::thread::sleep(Duration::from_secs(1));
        join(&to)
    })?;
    Some(to)
}

impl Phone {
    pub fn new(wake: &Wake, _: &Lang) -> Self {
        let c = config::Config::load();
        let mut p = Phone {
            android: modules::here("phone"), iphone: modules::here("iphone"), known: known(&c.phones), now: vec![], about: HashMap::new(), looked: false, asking: false,
            asked: Instant::now(), reaching: false, reached: None, freeing: None, told: vec![], dark: false, page: Page::List, turn: Spring::at(1.0), view: None, grown: Spring::at(0.0),
            last: HashMap::new(), moved: Instant::now(), wide: 940.0, still: c.reduced_motion, air: None, message: None, news: channel(),
        };
        if p.android {
            p.ask(wake);
        }
        p
    }

    fn ask(&mut self, wake: &Wake) {
        let (Some(wake), false) = (wake.copy(), self.asking) else { return };
        (self.asking, self.asked) = (true, Instant::now());
        let (tx, mut about) = (self.news.0.clone(), self.about.clone());
        std::thread::spawn(move || {
            let v = adb(&["devices", "-l"]).map(|t| parse(&t)).unwrap_or_default();
            about.retain(|s, _| v.iter().any(|d| d.serial == *s));
            for d in v.iter().filter(|d| d.state == State::Ready) {
                if !about.contains_key(&d.serial)
                    && let Some(id) = adb(&["-s", &d.serial, "shell", "getprop", "ro.serialno"])
                {
                    // the name its owner gave it
                    let name = adb(&["-s", &d.serial, "shell", "settings", "get", "global", "device_name"]).unwrap_or_default();
                    let (id, name) = (id.trim(), name.trim());
                    about.insert(d.serial.clone(), (if id.is_empty() { d.serial.clone() } else { id.into() }, if name == "null" { String::new() } else { name.into() }));
                }
            }
            let _ = tx.send(News::List(v, about));
            wake.now();
        });
    }

    /// Looks for the phones that were used without a cable before.
    fn reach(&mut self, wake: &Wake) {
        let here = |k: &Known, wireless: bool| self.about.iter().find(|a| a.1.0 == k.id && a.0.contains(':') == wireless).map(|a| a.0.clone());
        self.told.retain(|id| self.now.iter().any(|d| d.id == *id));
        // one that lies there with its cable is told once to go on without it, the others are looked for in the network
        let away: Vec<(Known, Option<String>)> = self.known.iter().filter(|k| !k.address.is_empty() && here(k, true).is_none() && !self.told.contains(&k.id))
            .map(|k| (k.clone(), here(k, false))).collect();
        let (Some(wake), false, false) = (wake.copy(), self.reaching, away.is_empty()) else { return };
        (self.reaching, self.reached) = (true, Some(Instant::now()));
        if let Some((k, _)) = away.iter().find(|a| a.1.is_some()) {
            self.told.push(k.id.clone());
            self.freeing = Some(k.id.clone());
        }
        let tx = self.news.0.clone();
        std::thread::spawn(move || {
            for (k, cable) in away {
                if join(&k.address) {
                    continue;
                }
                // the network may have given it another address; after it was switched off, it must be told again
                let new = adb(&["mdns", "services"]).and_then(|t| announced(&t, &k.id)).filter(|a| join(a)).or_else(|| free(&cable?));
                if new.is_some() {
                    let _ = tx.send(News::Free(k.id, new));
                }
            }
            let _ = tx.send(News::Looked);
            wake.now();
        });
    }

    fn keep(&mut self) {
        let _ = config::save("phones", &line(&self.known));
    }
    fn go(&mut self, p: Page) {
        if self.page != p {
            self.page = p;
            self.turn = Spring::at(0.0);
            self.turn.to(1.0);
        }
    }

    /// Everything for the list: known phones, then new ones. The last value is the connection, if there is one.
    fn all(&self) -> Vec<(String, String, Option<Device>)> {
        let mut v: Vec<_> = self.known.iter().map(|k| (k.id.clone(), k.name.clone(), self.now.iter().find(|d| d.id == k.id).cloned())).collect();
        v.extend(self.now.iter().filter(|d| !self.known.iter().any(|k| k.id == d.id)).map(|d| (d.id.clone(), d.name.clone(), Some(d.clone()))));
        v
    }

    fn leave(&mut self) {
        if let Some(v) = &self.view {
            v.link.close();
            self.grown.to(0.0);
        }
    }
    /// The phone is small again; its last picture stays in the list.
    fn left(&mut self) {
        if let Some(v) = self.view.take()
            && let Some(p) = v.link.picture.lock().unwrap().take()
        {
            self.last.insert(v.id, p);
        }
    }
    fn on(&self) -> Option<&View> {
        self.view.as_ref().filter(|_| self.grown.target > 0.0)
    }
}

/// Numbered things to do. Returns where the next part starts.
fn steps(ui: &mut Ui<Act>, all: &[&str], x: f32, mut y: f32, max: f32) -> f32 {
    for (i, t) in all.iter().enumerate() {
        let b = Rect::new(x, y, 26.0, 26.0);
        ui.round(b, 13.0, Color::ACCENT.alpha(0.2));
        ui.centre(&(i + 1).to_string(), Weight::Semi, 14.0, b, Color::ACCENT);
        y = words(ui, t, 15.0, Color::TEXT, x + 40.0, y + 13.0, max - 40.0) + 15.0;
    }
    y
}
/// A text in lines. Returns the middle of the line after it.
fn words(ui: &mut Ui<Act>, t: &str, size: f32, c: Color, x: f32, mut y: f32, max: f32) -> f32 {
    for l in ui.lines(t, size, max) {
        ui.text(&l, Weight::Regular, size, x, y, c);
        y += size * 1.4;
    }
    y
}

fn main_button(ui: &mut Ui<Act>, t: &str, r: Rect, a: Act) {
    let over = ui.hit(r, a);
    ui.round(r, r.h / 2.0, if over { Color(250, 186, 134, 1.0) } else { Color::ACCENT });
    ui.centre(t, Weight::Semi, 16.0, r, DARK);
}

/// A phone: a dark frame and what is on it.
fn device(ui: &mut Ui<Act>, r: Rect, picture: Option<&Photo>, light: f32) {
    let edge = (r.w.min(r.h) * 0.035).clamp(4.0, 8.0);
    let radius = r.w.min(r.h) * ROUND;
    ui.round(Rect::new(r.x - edge, r.y - edge, r.w + 2.0 * edge, r.h + 2.0 * edge), radius + edge, Color(74, 76, 84, 1.0));
    ui.round(Rect::new(r.x - edge + 1.2, r.y - edge + 1.2, r.w + 2.0 * edge - 2.4, r.h + 2.0 * edge - 2.4), radius + edge - 1.2, Color(13, 13, 16, 1.0));
    match picture {
        Some(p) => {
            // whole points, so that a picture of this size is copied and not made again
            let q = Rect::new((r.x * ui.s).round(), (r.y * ui.s).round(), (r.w * ui.s).round(), (r.h * ui.s).round());
            let was = ui.cv.alpha;
            if light < 1.0 {
                ui.cv.alpha *= light;
            }
            ui.cv.photo(p, q, radius * ui.s);
            ui.cv.alpha = was;
        }
        None => {
            ui.round(r, radius, Color(120, 132, 158, 0.10 + 0.14 * light));
            let k = r.w.min(r.h) * 0.3;
            ui.icon(icons::PHONE, k, r.x + (r.w - k) / 2.0, r.y + (r.h - k) / 2.0, Color::TEXT.alpha(0.25 + 0.4 * light));
        }
    }
}

/// The corners of a phone, as a part of its width
const ROUND: f32 = 0.085;
const SIDE: f32 = 24.0;
const GAP: f32 = 16.0;
const TOP: f32 = 80.0;
const HIGH: f32 = 372.0;

/// The place of card `i`, and of the phone on it
fn card(w: f32, i: usize) -> (Rect, Rect) {
    let row = (((w - 2.0 * SIDE + GAP) / (200.0 + GAP)) as usize).max(1);
    let wide = (w - 2.0 * SIDE + GAP) / row as f32 - GAP;
    let c = Rect::new(SIDE + (i % row) as f32 * (wide + GAP), TOP + (i / row) as f32 * (HIGH + GAP), wide, HIGH);
    (c, Rect::new(c.x + (wide - 102.0) / 2.0, c.y + 30.0, 102.0, 218.0))
}

/// The largest place for a picture of this shape beside the buttons
fn large(w: f32, h: f32, of: (u32, u32)) -> Rect {
    let shape = if of.0 > 0 && of.1 > 0 { of.0 as f32 / of.1 as f32 } else { 9.0 / 19.5 };
    let fit = |top: f32| {
        let (rw, rh) = (w - 2.0 * 92.0, h - top - 28.0);
        let (pw, ph) = if rw / rh > shape { (rh * shape, rh) } else { (rw, rw / shape) };
        Rect::new((w - pw) / 2.0, top + (rh - ph) / 2.0, pw, ph)
    };
    let r = fit(28.0);
    // not under the buttons of the window
    if r.x + r.w > w - 124.0 && r.y < 76.0 { fit(76.0) } else { r }
}

impl Phone {
    fn draw_list(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        let all = self.all();
        let green = Color(120, 200, 140, 1.0);
        let up = ui.scroll / ui.s;
        ui.clip(Some(Rect::new(0.0, 66.0, ui.w, ui.h - 66.0)));
        let mut i = 0;
        for (id, name, d) in &all {
            let (mut c, mut p) = card(ui.w, i);
            (c.y, p.y) = (c.y - up, p.y - up);
            i += 1;
            let state = d.as_ref().map_or(State::Away, |d| d.state.clone());
            let busy = self.freeing.as_ref() == Some(id);
            let over = ui.over(c);
            if state == State::Ready && !busy {
                ui.hit(c, Act::Open(id.clone()));
            }
            ui.round(c, 24.0, if over && state == State::Ready { Color(243, 241, 236, 0.14) } else { CARD });
            // while it is shown large, its place stays empty
            if self.view.as_ref().is_none_or(|v| v.id != *id) {
                // one that was held sideways would be squeezed here
                device(ui, p, self.last.get(id).filter(|p| p.h > p.w), if state == State::Ready { 1.0 } else { 0.35 });
            }
            let name = if name.is_empty() { l.t("Android phone") } else { name };
            ui.centre(name, Weight::Semi, 17.0, Rect::new(c.x + 12.0, c.y + 264.0, c.w - 24.0, 24.0), Color::TEXT);
            let (what, dot) = match (&state, d) {
                _ if busy => ("One moment…", Color::ACCENT),
                (State::Ready, Some(d)) if d.wireless() => ("Connected without a cable", green),
                (State::Ready, _) => (CABLE, green),
                (State::Asks, _) => ("Tap Allow on the phone", Color::ACCENT),
                _ if !self.looked || self.reaching => ("Looking for a phone…", Color::PALE),
                _ => ("Not connected", Color::PALE),
            };
            let what = ui.fit(l.t(what), Weight::Regular, 13.5, c.w - 40.0);
            let wide = ui.width(&what, Weight::Regular, 13.5) + 14.0;
            let x = c.x + (c.w - wide) / 2.0;
            ui.round(Rect::new(x, c.y + 298.0, 8.0, 8.0), 4.0, dot);
            ui.text(&what, Weight::Regular, 13.5, x + 14.0, c.y + 302.0, Color::SOFT);
            let b = Rect::new(c.x + 14.0, c.y + 322.0, c.w - 28.0, 36.0);
            let free = self.known.iter().find(|k| k.id == *id).is_some_and(|k| k.address.is_empty());
            match state {
                State::Ready if what == l.t(CABLE) && free => ui.button(l.t("Go on without the cable"), b, Act::Free(id.clone())),
                State::Away if d.is_none() => {
                    ui.centre(l.t(if free { "Connect its cable" } else { "Same Wi-Fi, or its cable once" }), Weight::Regular, 13.0, b, Color::SOFT);
                    let x = Rect::new(c.x + c.w - 42.0, c.y + 10.0, 32.0, 32.0);
                    if over {
                        let on = ui.hit(x, Act::Forget(id.clone()));
                        ui.round(x, 16.0, Color::TEXT.alpha(if on { 0.22 } else { 0.1 }));
                        ui.icon(icons::CROSS, 13.0, x.x + 9.5, x.y + 9.5, Color::TEXT);
                    }
                }
                _ => {}
            }
        }
        if self.iphone {
            let (mut c, mut p) = card(ui.w, i);
            (c.y, p.y) = (c.y - up, p.y - up);
            i += 1;
            let over = ui.hit(c, Act::Apple);
            ui.round(c, 24.0, if over { Color(243, 241, 236, 0.14) } else { CARD });
            device(ui, p, None, if self.air.is_some() { 1.0 } else { 0.35 });
            ui.centre("iPhone", Weight::Semi, 17.0, Rect::new(c.x + 12.0, c.y + 264.0, c.w - 24.0, 24.0), Color::TEXT);
            ui.centre(l.t(if self.air.is_some() { "Waiting for the iPhone" } else { "Its screen, over Wi-Fi" }), Weight::Regular, 13.5, Rect::new(c.x + 12.0, c.y + 290.0, c.w - 24.0, 24.0), Color::SOFT);
        }
        let (mut c, _) = card(ui.w, i);
        c.y -= up;
        let over = ui.hit(c, Act::New);
        ui.round(c, 24.0, Color(243, 241, 236, if over { 0.10 } else { 0.045 }));
        let b = Rect::new(c.x + c.w / 2.0 - 34.0, c.y + 105.0, 68.0, 68.0);
        ui.round(b, 34.0, if over { Color::ACCENT } else { Color::TEXT.alpha(0.12) });
        ui.icon(icons::PLUS, 28.0, b.x + 20.0, b.y + 20.0, if over { DARK } else { Color::TEXT });
        ui.centre(l.t("Add a new phone"), Weight::Semi, 17.0, Rect::new(c.x + 12.0, c.y + 264.0, c.w - 24.0, 24.0), Color::TEXT);
        ui.deepest = (c.y + up + HIGH + SIDE + if self.message.is_some() { 40.0 } else { 0.0 } - ui.h) * ui.s;
        ui.clip(None);
    }

    fn draw_new(&self, ui: &mut Ui<Act>, down: f32) {
        let l = ui.lang;
        let wide = (ui.w - 2.0 * SIDE - GAP) / 2.0;
        let high = (ui.h - TOP - 70.0).min(430.0);
        for (n, c) in [Color(76, 145, 96, 1.0), Color(96, 116, 150, 1.0)].into_iter().enumerate() {
            let x = SIDE + n as f32 * (wide + GAP);
            let top = TOP + down;
            ui.round(Rect::new(x, top, wide, high), 24.0, CARD);
            ui.tile(icons::PHONE, Rect::new(x + 22.0, top + 22.0, 48.0, 48.0), c);
            ui.text(if n == 0 { l.t("Android phone") } else { "iPhone" }, Weight::Semi, 19.0, x + 86.0, top + 46.0, Color::TEXT);
            let (x, y, room) = (x + 22.0, top + 96.0, wide - 44.0);
            match n {
                0 => {
                    let asks = self.now.iter().any(|d| d.state == State::Asks);
                    let stuck = self.now.iter().any(|d| d.state == State::Away && !d.wireless());
                    let y = steps(ui, &[
                        l.t("On the phone, open Settings > About phone and tap Build number seven times"),
                        l.t("Then in Settings > System > Developer options, turn on USB debugging"),
                        l.t("Connect the phone with its cable and tap Allow on it"),
                    ], x, y, room);
                    let t = if asks { "Unlock the phone and tap Allow" } else if stuck { "Take the cable out, put it in again and unlock the phone" } else { "It appears here by itself, and only has to be added once" };
                    words(ui, l.t(t), 14.0, if asks || stuck { Color::ACCENT } else { Color::SOFT }, x, y + 14.0, room);
                }
                _ if self.iphone => {
                    let y = words(ui, l.t("It can be seen here, but not used from here"), 15.0, Color::TEXT, x, y + 10.0, room);
                    ui.button(l.t("Open"), Rect::new(x, y + 12.0, room, 44.0), Act::Apple);
                }
                _ => {
                    let y = words(ui, l.t("For an iPhone or iPad, add the iPhone module inside Phone"), 15.0, Color::TEXT, x, y + 10.0, room);
                    ui.button(l.t("Modules"), Rect::new(x, y + 12.0, room, 44.0), Act::Modules);
                }
            }
        }
    }

    fn draw_apple(&self, ui: &mut Ui<Act>, down: f32) {
        let l = ui.lang;
        let wide = 460.0f32.min(ui.w - 2.0 * SIDE);
        let c = Rect::new((ui.w - wide) / 2.0, TOP + 40.0 + down, wide, 330.0);
        ui.round(c, 24.0, CARD);
        let (x, room) = (c.x + 28.0, wide - 56.0);
        let y = steps(ui, &[
            l.t("Connect the iPhone to the same Wi-Fi as this computer"),
            l.t("Open its Control Centre and tap Screen Mirroring"),
            l.t("Choose Yurt OS"),
        ], x, c.y + 30.0, room);
        words(ui, l.t("It can be seen here, but not used from here"), 14.0, Color::SOFT, x, y + 10.0, room);
        let b = Rect::new(x, c.y + c.h - 76.0, room, 48.0);
        if self.air.is_some() { ui.button(l.t("Stop"), b, Act::Air) } else { main_button(ui, l.t("Wait for the iPhone"), b, Act::Air) }
    }

    fn draw_phone(&mut self, ui: &mut Ui<Act>) {
        let (l, t, dark) = (ui.lang, self.grown.x, self.dark);
        let Some(v) = &mut self.view else { return };
        let to = large(ui.w, ui.h, *v.link.video.lock().unwrap());
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let r = Rect::new(mix(v.from.x, to.x), mix(v.from.y, to.y), mix(v.from.w, to.w), mix(v.from.h, to.h));
        let on = self.grown.target > 0.0;
        if on {
            v.link.fit((to.w * ui.s).round() as usize, (to.h * ui.s).round() as usize);
        }
        v.at = Rect::new((r.x * ui.s).round(), (r.y * ui.s).round(), (r.w * ui.s).round(), (r.h * ui.s).round());
        let seen = {
            let (new, old) = (v.link.picture.lock().unwrap(), self.last.get(&v.id));
            if new.is_some() {
                v.clear.to(1.0);
            }
            let clear = v.clear.x.clamp(0.0, 1.0);
            if clear < 1.0 {
                device(ui, r, old, 1.0);
            }
            if clear > 0.0 {
                device(ui, r, new.as_ref(), clear);
            }
            old.is_some()
        };
        if !on {
            return;
        }
        ui.cv.alpha = (t * 2.0 - 1.0).clamp(0.0, 1.0);
        if v.link.picture.lock().unwrap().is_some() {
            ui.drag(r, Act::Touch);
        } else {
            let b = Rect::new(r.x, r.y + r.h * 0.62, r.w, 30.0);
            if seen {
                let wide = ui.width(l.t("Connecting…"), Weight::Semi, 16.0) + 40.0;
                ui.round(Rect::new(b.x + (b.w - wide) / 2.0, b.y - 6.0, wide, 42.0), 21.0, Color(20, 20, 24, 0.85));
            }
            ui.centre(l.t("Connecting…"), Weight::Semi, 16.0, b, Color::TEXT.alpha(if self.still { 1.0 } else { 0.7 + 0.3 * (v.since.elapsed().as_secs_f32() * 4.0).sin() }));
        }
        v.covered = false;
        let x = 24.0;
        let mut tools = vec![(icons::BACK, "My phones", Act::Leave, 20.0, false)];
        let mid = ui.h / 2.0 - 108.0;
        for (i, (icon, t, a, on)) in [
            (icons::UNDO, "Back", Act::Back, false), (icons::HOME, "Home screen", Act::Key(keys::HOME), false),
            (icons::TILES, "Open apps", Act::Key(keys::RECENT), false), (icons::MOON, "Keep the phone itself dark", Act::Dark, dark),
        ].into_iter().enumerate() {
            tools.push((icon, t, a, mid + i as f32 * 56.0, on));
        }
        for (icon, t, a, y, on) in tools {
            let b = Rect::new(x, y, 44.0, 44.0);
            let over = ui.hit(b, a);
            ui.round(b, 22.0, if on { Color::ACCENT } else { Color::TEXT.alpha(if over { 0.22 } else { 0.1 }) });
            ui.icon(icon, 20.0, b.x + 12.0, b.y + 12.0, if on { DARK } else { Color::TEXT });
            if over {
                let wide = ui.width(l.t(t), Weight::Medium, 14.0) + 28.0;
                let p = Rect::new(b.x + 54.0, y + 5.0, wide, 34.0);
                v.covered |= p.x + p.w > r.x;
                ui.round(p, 17.0, Color(28, 28, 33, 0.96));
                ui.text(l.t(t), Weight::Medium, 14.0, p.x + 14.0, p.y + 17.0, Color::TEXT);
            } else if y == 20.0 {
                let name = if v.name.is_empty() { l.t("Android phone") } else { &v.name };
                let room = if r.y > 70.0 { ui.w - 240.0 } else { r.x - 100.0 };
                if room > 60.0 {
                    let name = ui.fit(name, Weight::Semi, 17.0, room);
                    ui.text(&name, Weight::Semi, 17.0, 82.0, 42.0, Color::TEXT);
                }
            }
        }
        ui.cv.alpha = 1.0;
    }
}

/// Keys that mean something else than a letter, as Android calls them
fn code(k: Keysym) -> Option<u32> {
    Some(match k {
        Keysym::Escape => keys::BACK,
        Keysym::Return | Keysym::KP_Enter => 66,
        Keysym::BackSpace => 67,
        Keysym::Delete => 112,
        Keysym::Tab | Keysym::ISO_Left_Tab => 61,
        Keysym::Up => 19,
        Keysym::Down => 20,
        Keysym::Left => 21,
        Keysym::Right => 22,
        Keysym::Page_Up => 92,
        Keysym::Page_Down => 93,
        Keysym::Home => 122,
        Keysym::End => 123,
        _ => return None,
    })
}

impl App for Phone {
    type Act = Act;
    const ID: &'static str = "yurt-phone";
    const SIZE: (f32, f32) = (940.0, 900.0);
    fn title(&self) -> &'static str {
        "My phone"
    }
    fn every(&self) -> Option<Duration> {
        let connecting = !self.still && self.on().is_some_and(|v| v.link.picture.lock().unwrap().is_none());
        Some(Duration::from_millis(match () {
            _ if self.grown.moving() || self.turn.moving() || self.view.as_ref().is_some_and(|v| v.clear.moving()) => 8,
            _ if connecting => 40,
            _ if self.android || self.air.is_some() => 2000,
            _ => return None,
        }))
    }
    fn tick(&mut self, cx: &mut Cx) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.moved).min(Duration::from_millis(40));
        self.moved = now;
        let mut changed = self.grown.moving() || self.turn.moving() || self.on().is_some_and(|v| v.link.picture.lock().unwrap().is_none());
        self.grown.step(dt, self.still);
        self.turn.step(dt, self.still);
        if let Some(v) = &mut self.view {
            changed |= v.clear.moving();
            v.clear.step(dt, self.still);
        }
        if self.view.is_some() && self.grown.target == 0.0 && !self.grown.moving() {
            self.left();
        }
        // adb is left alone while a phone is shown
        if self.android && self.view.is_none() && self.freeing.is_none() {
            if self.asked.elapsed() > Duration::from_millis(1900) {
                self.ask(cx.wake);
            }
            if self.looked && self.reached.is_none_or(|t| t.elapsed() > Duration::from_secs(12)) {
                self.reach(cx.wake);
            }
        }
        if self.air.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.air = None;
            self.message = Some("This stopped. Is the computer in a network?");
            changed = true;
        }
        changed
    }
    fn parts(&self) -> bool {
        self.on().is_some_and(|v| !v.covered && !v.clear.moving() && v.clear.x == 1.0) && !self.grown.moving()
    }
    fn draw_part(&mut self, cv: &mut Canvas) -> Rect {
        let Some(v) = &self.view else { return Rect::new(0.0, 0.0, 0.0, 0.0) };
        if let Some(p) = &*v.link.picture.lock().unwrap() {
            cv.photo(p, v.at, v.at.w.min(v.at.h) * ROUND);
        }
        v.at
    }
    fn woke(&mut self, cx: &mut Cx) {
        let mut other = false;
        while let Ok(n) = self.news.1.try_recv() {
            other = true;
            match n {
                News::List(v, about) => {
                    self.about = about;
                    let v = once(v, &self.about);
                    let (mut new, mut fresh) = (false, false);
                    for d in v.iter().filter(|d| d.state == State::Ready && self.about.contains_key(&d.serial)) {
                        let address = if d.serial.contains(':') { d.serial.clone() } else { String::new() };
                        match self.known.iter_mut().find(|k| k.id == d.id) {
                            None => {
                                fresh = true;
                                self.known.push(Known { id: d.id.clone(), address, name: d.name.clone() });
                                new = true;
                            }
                            Some(k) if k.name != d.name && !d.name.is_empty() => {
                                k.name = d.name.clone();
                                new = true;
                            }
                            _ => {}
                        }
                    }
                    if new {
                        self.keep();
                    }
                    if fresh && self.page == Page::New {
                        self.go(Page::List);
                    }
                    let first = !self.looked;
                    cx.same = !new && !first && self.now == v;
                    (self.asking, self.looked, self.now) = (false, true, v);
                    // nothing here yet: what to do comes first
                    if first && self.known.is_empty() && self.air.is_none() {
                        self.go(Page::New);
                    }
                    if first {
                        self.reach(cx.wake);
                    }
                }
                News::Looked => {
                    self.reaching = false;
                    self.freeing.take_if(|f| self.told.contains(f));
                    if self.view.is_none() {
                        self.ask(cx.wake);
                    }
                }
                News::Free(id, to) => {
                    let asked = self.freeing.take_if(|f| *f == id).is_some() && !self.told.contains(&id);
                    if asked {
                        self.message = Some(if to.is_some() { "Done. You can take the cable out" } else { "That did not work. Both must be in the same Wi-Fi" });
                    }
                    if let (Some(k), Some(to)) = (self.known.iter_mut().find(|k| k.id == id), to) {
                        k.address = to;
                        self.keep();
                    }
                }
            }
        }
        let mut over = None;
        if let Some(v) = &self.view {
            while let Ok(e) = v.news.try_recv() {
                match e {
                    Event::Copied(t) => cx.copy = Some(t),
                    Event::Ended(seen) => over = Some(seen),
                }
            }
        }
        // the phone was turned when its picture has another shape
        let turned = self.view.as_ref().is_some_and(|v| {
            let (of, at) = (*v.link.video.lock().unwrap(), v.at);
            (of.0 as f32 / of.1.max(1) as f32 - at.w / at.h.max(1.0)).abs() > 0.02
        });
        cx.part = !other && over.is_none() && !turned && self.parts();
        if let (Some(seen), true) = (over, self.on().is_some()) {
            self.message = Some(if seen { LOST } else { FAILED });
            self.leave();
        }
    }
    fn closing(&mut self) -> bool {
        self.leave();
        if let Some(mut c) = self.air.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // nothing stays running for a phone nobody looks at
        if self.android {
            adb(&["kill-server"]);
        }
        true
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        self.wide = ui.w;
        let small = 1.0 - (self.grown.x * 1.7).clamp(0.0, 1.0);
        if !self.android {
            ui.text(l.t("My phone"), Weight::Semi, 24.0, 32.0, 40.0, Color::TEXT);
            let r = Rect::new(0.0, 80.0, ui.w, ui.h - 160.0);
            ui.centre(l.t("Turn this on in Settings > Modules"), Weight::Medium, 18.0, r, Color::SOFT);
            main_button(ui, l.t("Modules"), Rect::new(ui.w / 2.0 - 80.0, ui.h / 2.0 + 30.0, 160.0, 44.0), Act::Modules);
        } else if small > 0.0 {
            let turn = self.turn.x.clamp(0.0, 1.0);
            let down = (1.0 - turn) * 18.0;
            ui.cv.alpha = small;
            let title = match self.page {
                Page::List => "My phones",
                Page::New => "Add a new phone",
                Page::Apple => "iPhone",
            };
            let mut x = 32.0;
            if self.page != Page::List {
                let b = Rect::new(24.0, 20.0, 40.0, 40.0);
                let over = ui.hit(b, Act::List);
                ui.round(b, 20.0, Color::TEXT.alpha(if over { 0.2 } else { 0.09 }));
                ui.icon(icons::BACK, 18.0, 34.0, 31.0, Color::TEXT);
                x = 80.0;
            }
            ui.text(l.t(title), Weight::Semi, 24.0, x, 40.0, Color::TEXT);
            ui.cv.alpha = small * turn;
            match self.page {
                Page::List => self.draw_list(ui),
                Page::New => self.draw_new(ui, down),
                Page::Apple => self.draw_apple(ui, down),
            }
            ui.cv.alpha = small;
            if let Some(m) = self.message {
                let wide = ui.width(l.t(m), Weight::Medium, 15.0) + 44.0;
                let r = Rect::new((ui.w - wide) / 2.0, ui.h - 62.0, wide, 42.0);
                ui.round(r, 21.0, Color(28, 28, 33, 0.96));
                ui.centre(l.t(m), Weight::Medium, 15.0, r, Color::ACCENT);
            }
            ui.cv.alpha = 1.0;
        }
        self.draw_phone(ui);
        ui.window_buttons(40.0);
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        if self.on().is_none() {
            self.message = None;
        }
        match a {
            Act::Open(id) => {
                if self.view.is_some() {
                    return;
                }
                let Some(i) = self.all().iter().position(|a| a.0 == id) else { return };
                let (Some((_, name, Some(d))), Some(wake)) = (self.all().into_iter().nth(i), cx.wake.copy()) else { return };
                let (tx, news) = channel();
                let mut from = card(self.wide, i).1;
                from.y -= *cx.scroll / cx.scale;
                self.view = Some(View { id, name, link: Link::open(d.serial, self.dark, wake, tx), news, from, at: from, clear: Spring::at(0.0), covered: false, down: false, last: (0, 0), since: Instant::now() });
                self.moved = Instant::now();
                self.grown.to(1.0);
            }
            Act::Leave => {
                self.moved = Instant::now();
                self.leave();
            }
            Act::Forget(id) => {
                self.known.retain(|k| k.id != id);
                self.last.remove(&id);
                self.keep();
            }
            Act::Free(id) => {
                self.told.retain(|t| *t != id);
                let Some(d) = self.now.iter().find(|d| d.id == id && !d.wireless()) else { return };
                let (tx, serial, Some(wake)) = (self.news.0.clone(), d.serial.clone(), cx.wake.copy()) else { return };
                self.freeing = Some(id.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(News::Free(id, free(&serial)));
                    wake.now();
                });
            }
            Act::New => self.go(Page::New),
            Act::List => self.go(Page::List),
            Act::Apple => self.go(Page::Apple),
            Act::Dark => {
                self.dark = !self.dark;
                if let Some(v) = self.on() {
                    v.link.screen(!self.dark);
                }
            }
            Act::Back => self.on().iter().for_each(|v| v.link.back()),
            Act::Key(k) => self.on().iter().for_each(|v| v.link.key(k, 0)),
            Act::Touch => {}
            Act::Air => {
                if let Some(mut c) = self.air.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                    return;
                }
                let r = Command::new("uxplay").args(["-n", "Yurt OS", "-nh", "-fps", "30"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                match r {
                    Ok(c) => self.air = Some(c),
                    Err(_) => self.message = Some(FAILED),
                }
            }
            Act::Modules => {
                let _ = Command::new("yurt-shell").args(["settings", "modules"]).stdin(Stdio::null()).spawn();
            }
        }
        self.moved = Instant::now();
    }

    fn slide(&mut self, a: Act, _: f32, cx: &mut Cx) {
        cx.same = true;
        if let (Act::Touch, true, Some(v)) = (a, self.grown.target > 0.0, &mut self.view) {
            v.link.touch(if v.down { 2 } else { 0 }, v.point(cx.mouse));
            v.down = true;
            v.last = v.point(cx.mouse);
        }
    }
    fn dropped(&mut self) {
        if let Some(v) = &mut self.view
            && std::mem::take(&mut v.down)
        {
            v.link.touch(1, v.last);
        }
    }
    fn right(&mut self, _: Option<Act>, cx: &mut Cx) {
        cx.same = true;
        if let Some(v) = self.on() {
            v.link.back();
        }
    }
    fn wheel(&mut self, d: f32, cx: &mut Cx) -> bool {
        let Some(v) = self.on() else { return false };
        cx.same = true;
        if d == 0.0 {
            return true;
        }
        v.link.wheel(v.point(cx.mouse), -d / 60.0);
        true
    }
    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        let Some(v) = self.on() else {
            match k {
                Keysym::Escape => self.go(Page::List),
                _ => cx.same = true,
            }
            return;
        };
        cx.same = true;
        let meta = cx.shift as u32 | if ctrl { 0x1000 } else { 0 };
        if let Some(c) = code(k) {
            return v.link.key(c, meta);
        }
        match k.key_char().filter(|_| ctrl).map(|c| c.to_ascii_lowercase()) {
            Some('v') => cx.paste = true,
            Some('c') => v.link.copy(1),
            Some('x') => v.link.copy(2),
            Some(c @ 'a'..='z') => v.link.key(29 + c as u32 - 'a' as u32, meta),
            Some(_) => {}
            None if !text.is_empty() && !text.chars().any(char::is_control) => v.link.text(text),
            None => {}
        }
    }
    fn pasted(&mut self, t: String, cx: &mut Cx) {
        cx.same = true;
        if let Some(v) = self.on() {
            v.link.paste(&t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn devices() {
        let v = parse("List of devices attached\nR58M123 device usb:1-2 product:o1s model:SM_G991B device:o1s transport_id:1\n192.168.1.5:5555 device product:o1s model:SM_G991B device:o1s transport_id:2\nABC unauthorized usb:1-3 transport_id:3\n\n");
        let about = HashMap::from([("R58M123".into(), ("R58M123".into(), "My S21".into())), ("192.168.1.5:5555".into(), ("R58M123".into(), "My S21".into()))]);
        let v = once(v, &about);
        assert_eq!(v.iter().map(|d| (d.serial.as_str(), d.name.as_str(), d.state.clone())).collect::<Vec<_>>(), [("R58M123", "My S21", State::Ready), ("ABC", "", State::Asks)]);
        assert!(parse("List of devices attached\n").is_empty());
    }
    #[test]
    fn remembered() {
        let v = vec![Known { id: "R5".into(), address: "192.168.1.5:5555".into(), name: "Ayşe's, phone; new".into() }, Known { id: "X".into(), address: String::new(), name: String::new() }];
        let back = known(&line(&v));
        assert_eq!((back.len(), back[0].name.as_str(), back[0].address.as_str(), &back[1]), (2, "Ayşe's  phone  new", "192.168.1.5:5555", &v[1]));
        assert!(known("").is_empty() && known(";,,").is_empty());
    }
    #[test]
    fn wifi_address() {
        assert_eq!(address("10.0.0.0/8 dev rmnet0 src 10.1.1.1\n192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.5 \n").as_deref(), Some("192.168.1.5:5555"));
        assert_eq!(address("10.0.0.0/8 dev rmnet0 src 10.1.1.1"), None);
        assert_eq!(announced("List of discovered mdns services\nadb-R5\t_adb._tcp\t192.168.1.9:5555\n", "R5").as_deref(), Some("192.168.1.9:5555"));
    }
    #[test]
    fn places() {
        for of in [(590, 1280), (1280, 590), (1280, 800), (0, 0), (1280, 1280)] {
            for (w, h) in [(940.0, 900.0), (560.0, 450.0), (1900.0, 1000.0)] {
                let r = large(w, h, of);
                assert!(r.x >= 91.0 && r.y >= 27.0 && r.x + r.w <= w - 91.0 && r.y + r.h <= h - 27.0, "{of:?} {r:?}");
                assert!(r.x + r.w <= w - 124.0 || r.y >= 76.0);
            }
        }
    }
}
