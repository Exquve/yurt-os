//! My phone: shows and uses an Android phone with scrcpy, and shows an iPhone with UxPlay. Both are other people's
//! work and come with the module "Phone"; this window only finds the phone, explains and starts them.
use crate::{draw::{Color, Rect, Weight}, icons, lang::Lang, modules, window::{App, CARD, Cx, DARK, Ui, Wake}};
use std::{process::{Child, Command, Stdio}, sync::mpsc::{Receiver, Sender, channel}, time::{Duration, Instant}};

const HOME: &str = "/opt/scrcpy";

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Show(String),
    Free(String),
    Dark,
    Air,
    Modules,
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Ready,
    /// The phone still asks its owner
    Asks,
    /// Not answering
    Away,
}

#[derive(Clone, PartialEq, Debug)]
struct Device {
    serial: String,
    name: String,
    state: State,
}
impl Device {
    fn wireless(&self) -> bool {
        self.serial.contains(':')
    }
}

enum News {
    List(Option<Vec<Device>>),
    /// The address for the next time, or nothing when it did not work
    Free(Option<String>),
}

pub struct Phone {
    android: bool,
    iphone: bool,
    /// Nothing until the first answer
    list: Option<Vec<Device>>,
    asking: bool,
    freeing: bool,
    /// Turn the phone's own screen off meanwhile
    dark: bool,
    shown: Vec<(String, Child, Instant)>,
    air: Option<Child>,
    message: Option<&'static str>,
    news: (Sender<News>, Receiver<News>),
}

fn adb(args: &[&str]) -> Option<String> {
    let o = Command::new("timeout").arg("8").arg(format!("{HOME}/adb")).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Reads `adb devices -l`. A phone that is there twice, by cable and without, is shown once.
fn parse(t: &str) -> Vec<Device> {
    let mut v: Vec<Device> = t.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        let (serial, state) = (w.next()?, w.next()?);
        let state = match state {
            "device" => State::Ready,
            "unauthorized" | "authorizing" => State::Asks,
            "offline" | "connecting" | "no" => State::Away,
            _ => return None,
        };
        let name = w.find_map(|x| x.strip_prefix("model:")).unwrap_or("").replace('_', " ");
        Some(Device { serial: serial.into(), name, state })
    }).collect();
    v.sort_by_key(|d| d.wireless());
    let mut out: Vec<Device> = vec![];
    for d in v {
        if d.name.is_empty() || !d.wireless() || !out.iter().any(|o| o.name == d.name) {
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

/// From the cable to Wi-Fi.
fn free(serial: &str) -> Option<String> {
    let to = address(&adb(&["-s", serial, "shell", "ip", "route"])?)?;
    adb(&["-s", serial, "tcpip", "5555"])?;
    (0..5).find_map(|_| {
        std::thread::sleep(Duration::from_secs(1));
        adb(&["connect", &to]).filter(|t| t.contains("connected to") && !t.contains("cannot"))
    })?;
    Some(to)
}

impl Phone {
    pub fn new(wake: &Wake, _: &Lang) -> Self {
        let c = crate::config::Config::load();
        let mut p = Phone {
            android: modules::here("phone"), iphone: modules::here("iphone"), list: None, asking: false, freeing: false, dark: false, shown: vec![], air: None, message: None, news: channel(),
        };
        if p.android {
            // a phone that was used without a cable before
            let last = c.phone;
            p.ask(wake, (!last.is_empty()).then_some(last));
        }
        p
    }

    fn ask(&mut self, wake: &Wake, first: Option<String>) {
        let (Some(wake), false) = (wake.copy(), self.asking) else { return };
        self.asking = true;
        let tx = self.news.0.clone();
        std::thread::spawn(move || {
            if let Some(a) = first {
                adb(&["connect", &a]);
            }
            let _ = tx.send(News::List(adb(&["devices", "-l"]).map(|t| parse(&t))));
            wake.now();
        });
    }

    fn show(&mut self, serial: &str, lang: &Lang) {
        let name = self.list.iter().flatten().find(|d| d.serial == serial).map(|d| d.name.clone()).filter(|n| !n.is_empty()).unwrap_or(lang.t("Android phone").into());
        let mut c = Command::new(format!("{HOME}/scrcpy"));
        // 30 pictures a second and a middling size: an old processor keeps up, and nobody sees more on a window this large
        c.args(["--serial", serial, "--max-size=1280", "--max-fps=30", "--kill-adb-on-close", "--stay-awake", "--no-terminal-title"]).arg(format!("--window-title={name}"));
        if self.dark {
            c.arg("--turn-screen-off");
        }
        c.env("ADB", format!("{HOME}/adb")).env("SCRCPY_SERVER_PATH", format!("{HOME}/scrcpy-server")).env("SCRCPY_ICON_PATH", format!("{HOME}/scrcpy.png")).env("SDL_APP_ID", "yurt-phone");
        match c.stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
            Ok(child) => self.shown.push((serial.into(), child, Instant::now())),
            Err(_) => self.message = Some("The phone could not be shown"),
        }
    }

    /// Notices windows that were closed. Says whether one was.
    fn ended(&mut self) -> bool {
        let before = (self.shown.len(), self.air.is_some());
        let mut bad = false;
        self.shown.retain_mut(|(_, c, since)| match c.try_wait() {
            Ok(None) => true,
            r => {
                bad |= since.elapsed() < Duration::from_secs(10) && !r.is_ok_and(|s| s.is_some_and(|s| s.success()));
                false
            }
        });
        if bad {
            self.message = Some("The phone could not be shown");
        }
        if self.air.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.air = None;
            self.message = Some("This stopped. Is the computer in a network?");
        }
        before != (self.shown.len(), self.air.is_some())
    }
}

/// Lines of at most `max`.
fn wrap(ui: &mut Ui<Act>, t: &str, size: f32, max: f32) -> Vec<String> {
    let (mut out, mut line) = (vec![], String::new());
    for w in t.split_whitespace() {
        let longer = if line.is_empty() { w.to_string() } else { format!("{line} {w}") };
        if line.is_empty() || ui.width(&longer, Weight::Regular, size) <= max {
            line = longer;
        } else {
            out.push(std::mem::replace(&mut line, w.to_string()));
        }
    }
    out.push(line);
    out
}

/// Numbered things to do. Returns where the next part starts.
fn steps(ui: &mut Ui<Act>, all: &[&str], x: f32, mut y: f32, max: f32) -> f32 {
    for (i, t) in all.iter().enumerate() {
        let b = Rect::new(x, y, 26.0, 26.0);
        ui.round(b, 13.0, Color::ACCENT.alpha(0.2));
        ui.centre(&(i + 1).to_string(), Weight::Semi, 14.0, b, Color::ACCENT);
        for (n, l) in wrap(ui, t, 15.0, max - 40.0).iter().enumerate() {
            y += if n > 0 { 21.0 } else { 0.0 };
            ui.text(l, Weight::Regular, 15.0, x + 40.0, y + 13.0, Color::TEXT);
        }
        y += 36.0;
    }
    y
}

fn main_button(ui: &mut Ui<Act>, t: &str, r: Rect, a: Act) {
    let over = ui.hit(r, a);
    ui.round(r, r.h / 2.0, if over { Color(250, 186, 134, 1.0) } else { Color::ACCENT });
    ui.centre(t, Weight::Semi, 16.0, r, DARK);
}

impl App for Phone {
    type Act = Act;
    const ID: &'static str = "yurt-phone";
    const SIZE: (f32, f32) = (820.0, 520.0);
    fn title(&self) -> &'static str {
        "My phone"
    }
    fn every(&self) -> Option<Duration> {
        self.android.then_some(Duration::from_secs(2))
    }
    fn tick(&mut self, cx: &mut Cx) -> bool {
        if !self.freeing {
            self.ask(cx.wake, None);
        }
        self.ended()
    }
    fn woke(&mut self, _: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::List(l) => {
                    self.asking = false;
                    self.list = Some(l.unwrap_or_default());
                }
                News::Free(Some(a)) => {
                    let _ = crate::config::save("phone", &a);
                    (self.freeing, self.message) = (false, Some("Done. You can take the cable out"));
                }
                News::Free(None) => (self.freeing, self.message) = (false, Some("That did not work. Both must be in the same Wi-Fi")),
            }
        }
    }
    fn closing(&mut self) -> bool {
        self.ended();
        if let Some(mut c) = self.air.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // nothing stays running for a phone nobody looks at; a phone that is shown ends this itself
        if self.android && self.shown.is_empty() {
            adb(&["kill-server"]);
        }
        true
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        ui.window_buttons(40.0);
        ui.text(l.t("My phone"), Weight::Semi, 24.0, 32.0, 40.0, Color::TEXT);
        if !self.android {
            let r = Rect::new(0.0, 80.0, ui.w, ui.h - 160.0);
            ui.centre(l.t("Turn this on in Settings > Modules"), Weight::Medium, 18.0, r, Color::SOFT);
            return main_button(ui, l.t("Modules"), Rect::new(ui.w / 2.0 - 80.0, ui.h / 2.0 + 30.0, 160.0, 44.0), Act::Modules);
        }
        let wide = (ui.w - 24.0 * 2.0 - 16.0) / 2.0;
        let (top, high) = (80.0, ui.h - 80.0 - 24.0 - if self.message.is_some() { 48.0 } else { 0.0 });
        let head = |ui: &mut Ui<Act>, x: f32, name: &str, what: &str, c: Color| {
            ui.round(Rect::new(x, top, wide, high), 24.0, CARD);
            ui.tile(icons::PHONE, Rect::new(x + 22.0, top + 22.0, 52.0, 52.0), c);
            let name = ui.fit(name, Weight::Semi, 19.0, wide - 110.0);
            ui.text(&name, Weight::Semi, 19.0, x + 88.0, top + 38.0, Color::TEXT);
            let what = ui.fit(what, Weight::Regular, 14.0, wide - 110.0);
            ui.text(&what, Weight::Regular, 14.0, x + 88.0, top + 60.0, Color::SOFT);
        };

        // Android
        let x = 24.0;
        let green = Color(76, 145, 96, 1.0);
        let d = self.list.iter().flatten().min_by_key(|d| d.state != State::Ready).cloned();
        let (ix, iy, room) = (x + 22.0, top + 100.0, wide - 44.0);
        match d {
            None => {
                head(ui, x, l.t("Android phone"), l.t(if self.list.is_none() { "Looking for a phone…" } else { "No phone is connected" }), green);
                if self.list.is_some() {
                    steps(ui, &[
                        l.t("On the phone, open Settings > About phone and tap Build number seven times"),
                        l.t("Then in Settings > System > Developer options, turn on USB debugging"),
                        l.t("Connect the phone with its cable and tap Allow on it"),
                    ], ix, iy, room);
                }
            }
            Some(d) if d.state != State::Ready => {
                head(ui, x, if d.name.is_empty() { l.t("Android phone") } else { &d.name }, l.t(if d.state == State::Asks { "It is waiting for you" } else { "It does not answer" }), green);
                let t = if d.state == State::Asks { l.t("Unlock the phone and tap Allow") } else { l.t("Take the cable out, put it in again and unlock the phone") };
                steps(ui, &[t], ix, iy, room);
            }
            Some(d) => {
                head(ui, x, if d.name.is_empty() { l.t("Android phone") } else { &d.name }, l.t(if d.wireless() { "Connected without a cable" } else { "Connected with a cable" }), green);
                let on = self.shown.iter().any(|s| s.0 == d.serial);
                if on {
                    ui.centre(l.t("It is on the screen"), Weight::Semi, 16.0, Rect::new(ix, iy, room, 48.0), Color::ACCENT);
                } else {
                    main_button(ui, l.t("Show on this screen"), Rect::new(ix, iy, room, 48.0), Act::Show(d.serial.clone()));
                }
                let y = iy + 84.0;
                ui.text(l.t("Keep the phone itself dark"), Weight::Medium, 16.0, ix, y, Color::TEXT);
                ui.switch(self.dark, ix + room, y, Act::Dark);
                if !d.wireless() {
                    let t = l.t(if self.freeing { "One moment…" } else { "Go on without the cable" });
                    let b = Rect::new(ix, y + 40.0, room, 44.0);
                    if self.freeing { ui.centre(t, Weight::Medium, 15.0, b, Color::SOFT) } else { ui.button(t, b, Act::Free(d.serial.clone())) }
                }
                let mut y = y + if d.wireless() { 52.0 } else { 112.0 };
                for t in wrap(ui, l.t("Mouse and keyboard work on it. Drop a file on it to send it; the right button goes back"), 14.0, room) {
                    ui.text(&t, Weight::Regular, 14.0, ix, y, Color::SOFT);
                    y += 20.0;
                }
            }
        }

        // iPhone
        let x = 24.0 + wide + 16.0;
        let ix = x + 22.0;
        head(ui, x, "iPhone", l.t("Its screen, over Wi-Fi"), Color(96, 116, 150, 1.0));
        if !self.iphone {
            let mut y = iy + 10.0;
            for t in wrap(ui, l.t("For an iPhone or iPad, add the iPhone module inside Phone"), 15.0, room) {
                ui.text(&t, Weight::Regular, 15.0, ix, y, Color::TEXT);
                y += 21.0;
            }
            ui.button(l.t("Modules"), Rect::new(ix, y + 8.0, room, 44.0), Act::Modules);
        } else {
            if self.air.is_some() {
                ui.button(l.t("Stop"), Rect::new(ix, iy, room, 48.0), Act::Air);
            } else {
                main_button(ui, l.t("Wait for the iPhone"), Rect::new(ix, iy, room, 48.0), Act::Air);
            }
            let mut y = iy + 72.0;
            if self.air.is_some() {
                y = steps(ui, &[
                    l.t("Connect the iPhone to the same Wi-Fi as this computer"),
                    l.t("Open its Control Centre and tap Screen Mirroring"),
                    l.t("Choose Yurt OS"),
                ], ix, y, room) + 4.0;
            }
            for t in wrap(ui, l.t("It can be seen here, but not used from here"), 14.0, room) {
                ui.text(&t, Weight::Regular, 14.0, ix, y + 8.0, Color::SOFT);
                y += 20.0;
            }
        }
        if let Some(m) = self.message {
            ui.text(l.t(m), Weight::Medium, 15.0, 34.0, ui.h - 40.0, Color::ACCENT);
        }
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        self.message = None;
        match a {
            Act::Show(s) => self.show(&s, cx.lang),
            Act::Dark => self.dark = !self.dark,
            Act::Free(s) => {
                let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
                self.freeing = true;
                std::thread::spawn(move || {
                    let _ = tx.send(News::Free(free(&s)));
                    wake.now();
                });
            }
            Act::Air => {
                if let Some(mut c) = self.air.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                    return;
                }
                let r = Command::new("uxplay").args(["-n", "Yurt OS", "-nh", "-fps", "30"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                match r {
                    Ok(c) => self.air = Some(c),
                    Err(_) => self.message = Some("The phone could not be shown"),
                }
            }
            Act::Modules => {
                let _ = Command::new("yurt-shell").args(["settings", "modules"]).stdin(Stdio::null()).spawn();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn devices() {
        let v = parse("List of devices attached\nR58M123 device usb:1-2 product:o1s model:SM_G991B device:o1s transport_id:1\n192.168.1.5:5555 device product:o1s model:SM_G991B device:o1s transport_id:2\nABC unauthorized usb:1-3 transport_id:3\n\n");
        assert_eq!(v.iter().map(|d| (d.serial.as_str(), d.name.as_str(), d.state.clone())).collect::<Vec<_>>(), [("R58M123", "SM G991B", State::Ready), ("ABC", "", State::Asks)]);
        assert!(parse("List of devices attached\n").is_empty());
    }
    #[test]
    fn wifi_address() {
        assert_eq!(address("10.0.0.0/8 dev rmnet0 src 10.1.1.1\n192.168.1.0/24 dev wlan0 proto kernel scope link src 192.168.1.5 \n").as_deref(), Some("192.168.1.5:5555"));
        assert_eq!(address("10.0.0.0/8 dev rmnet0 src 10.1.1.1"), None);
    }
}
