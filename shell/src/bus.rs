//! D-Bus: receives notifications from apps and follows the playing music.
use rustbus::connection::{Timeout, get_session_bus_path, ll_conn::DuplexConn};
use rustbus::message_builder::{DynamicHeader, MarshalledMessage, MessageBuilder, MessageType};
use rustbus::standard_messages as std_msg;
use rustbus::wire::unmarshal::traits::Variant;
use std::{collections::HashMap, os::fd::AsRawFd, time::{Duration, Instant}};

const NOTE: &str = "org.freedesktop.Notifications";
const NOTE_PATH: &str = "/org/freedesktop/Notifications";
const PLAYER: &str = "org.mpris.MediaPlayer2";
const PLAYER_IF: &str = "org.mpris.MediaPlayer2.Player";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PROPS: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub title: String,
    pub body: String,
    pub opens: bool,
    /// None: until it is clicked
    pub time: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub art: String,
    pub playing: bool,
    pub length: f32,
    pub position: f32,
    pub at: Instant,
    /// The file, when it is one of this computer
    pub url: String,
    id: String,
    pub previous: bool,
    pub next: bool,
    pub seek: bool,
    /// Nothing where the player does not offer it
    pub shuffle: Option<bool>,
    /// 0 no, 1 the list, 2 this song
    pub repeat: Option<u8>,
}

impl Track {
    /// Seconds that have been played
    pub fn gone(&self) -> f32 {
        self.position + if self.playing { self.at.elapsed().as_secs_f32() } else { 0.0 }
    }
}

pub enum Event {
    Note(Note),
    Close(u32),
    Music,
}

pub struct Bus {
    conn: DuplexConn,
    players: Vec<(String, Track)>,
    /// Requests we wait for: serial, and whether it asks for the list of names
    waiting: HashMap<u32, bool>,
    next_id: u32,
}

/// Keeps the words of a notification: tags out, entities back, one line.
pub fn plain(s: &str) -> String {
    let (mut out, mut tag) = (String::new(), false);
    for c in s.chars().take(2000) {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if tag => {}
            c if c.is_whitespace() || c.is_control() => {
                if !out.ends_with(' ') {
                    out.push(' ')
                }
            }
            c => out.push(c),
        }
    }
    for (a, b) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(a, b);
    }
    out.trim().chars().take(300).collect()
}

/// An answer that refuses a call; to be sent with `send`.
pub fn refuse(h: &DynamicHeader, name: &str) -> MarshalledMessage {
    let mut m = h.make_error_response(name, None);
    m.typ = MessageType::Error;
    m
}

/// rustbus sends its error answers as ordinary ones and leaves the name out, which the caller takes for a yes.
/// So those are written here.
pub fn send(conn: &mut DuplexConn, m: &MarshalledMessage) -> Option<u32> {
    if m.typ != MessageType::Error {
        return conn.send.send_message_write_all(m).ok();
    }
    let bytes = error(m.dynheader.response_serial?, m.dynheader.destination.as_deref()?, m.dynheader.error_name.as_deref()?);
    let fd = conn.recv.as_raw_fd();
    let mut left = &bytes[..];
    while !left.is_empty() {
        // SAFETY: the pointer and length are those of a living slice
        let n = unsafe { libc::send(fd, left.as_ptr().cast(), left.len(), libc::MSG_NOSIGNAL) };
        left = left.get(usize::try_from(n).ok()?..)?;
    }
    Some(0)
}

/// The bytes of an error message without a body.
fn error(to: u32, whom: &str, name: &str) -> Vec<u8> {
    fn field(b: &mut Vec<u8>, code: u8, kind: u8) {
        b.resize(b.len().next_multiple_of(8), 0);
        b.extend([code, 1, kind, 0]);
    }
    // little endian, error, no answer wanted, version 1; no body; any serial but 0
    let mut b = vec![b'l', 3, 1, 1, 0, 0, 0, 0];
    b.extend(u32::MAX.to_le_bytes());
    b.extend([0; 4]);
    field(&mut b, 5, b'u');
    b.extend(to.to_le_bytes());
    for (code, t) in [(4, name), (6, whom)] {
        field(&mut b, code, b's');
        b.extend((t.len() as u32).to_le_bytes());
        b.extend(t.as_bytes());
        b.push(0);
    }
    let len = (b.len() - 16) as u32;
    b[12..16].copy_from_slice(&len.to_le_bytes());
    b.resize(b.len().next_multiple_of(8), 0);
    b
}

impl Bus {
    pub fn connect() -> Result<Bus, rustbus::connection::Error> {
        let mut conn = DuplexConn::connect_to_bus(get_session_bus_path()?, false)?;
        conn.send_hello(Timeout::Duration(Duration::from_secs(3)))?;
        let mut b = Bus { conn, players: vec![], waiting: HashMap::new(), next_id: 1 };
        b.send(std_msg::request_name(NOTE, 4)); // 4: do not wait in line if another program has it
        b.send(std_msg::add_match(&format!("type='signal',interface='{PROPS}',member='PropertiesChanged',path='{PLAYER_PATH}'")));
        b.send(std_msg::add_match(&format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0namespace='{PLAYER}'")));
        b.send(std_msg::add_match(&format!("type='signal',interface='{PLAYER_IF}',member='Seeked',path='{PLAYER_PATH}'")));
        if let Some(s) = b.send(std_msg::list_names()) {
            b.waiting.insert(s, true);
        }
        Ok(b)
    }

    pub fn fd(&self) -> i32 {
        self.conn.recv.as_raw_fd()
    }

    fn send(&mut self, m: MarshalledMessage) -> Option<u32> {
        send(&mut self.conn, &m)
    }

    fn ask(&mut self, player: &str) {
        let mut m = MessageBuilder::new().call("GetAll").with_interface(PROPS).on(PLAYER_PATH).at(player).build();
        if m.body.push_param(PLAYER_IF).is_ok()
            && let Some(s) = self.send(m)
        {
            self.waiting.insert(s, false);
        }
    }

    /// Reads everything that has arrived. An error means the bus is gone.
    pub fn read(&mut self) -> Result<Vec<Event>, ()> {
        let mut out = vec![];
        loop {
            match self.conn.recv.get_next_message(Timeout::Nonblock) {
                Ok(m) => out.extend(self.handle(m)),
                Err(rustbus::connection::Error::TimedOut) => return Ok(out),
                Err(_) => return Err(()),
            }
        }
    }

    fn handle(&mut self, m: MarshalledMessage) -> Option<Event> {
        let h = &m.dynheader;
        match m.typ {
            MessageType::Call => {
                let (event, reply) = self.call(&m);
                if m.flags & 1 == 0 {
                    self.send(reply);
                }
                event
            }
            MessageType::Signal if matches!(h.member.as_deref(), Some("PropertiesChanged" | "Seeked")) => {
                let from = h.sender.clone()?;
                self.ask(&from);
                None
            }
            MessageType::Signal if h.member.as_deref() == Some("NameOwnerChanged") => {
                let (_, old, new) = m.body.parser().get3::<&str, &str, &str>().ok()?;
                if new.is_empty() {
                    self.players.retain(|p| p.0 != old);
                    return Some(Event::Music);
                }
                let new = new.to_string();
                self.ask(&new);
                None
            }
            MessageType::Reply | MessageType::Error => {
                let names = self.waiting.remove(&h.response_serial?)?;
                if m.typ == MessageType::Error {
                    return None;
                }
                if names {
                    for n in m.body.parser().get::<Vec<String>>().ok()?.iter().filter(|n| n.starts_with(PLAYER)) {
                        self.ask(n);
                    }
                    return None;
                }
                let from = h.sender.clone()?;
                let t = track(&m)?;
                self.players.retain(|p| p.0 != from);
                self.players.push((from, t));
                Some(Event::Music)
            }
            _ => None,
        }
    }

    fn call(&mut self, m: &MarshalledMessage) -> (Option<Event>, MarshalledMessage) {
        let mut r = m.dynheader.make_response();
        if m.dynheader.interface.as_deref().is_some_and(|i| i != NOTE) {
            return (None, refuse(&m.dynheader, "org.freedesktop.DBus.Error.UnknownMethod"));
        }
        match m.dynheader.member.as_deref() {
            Some("Notify") => match self.notify(m) {
                Some(n) => {
                    let _ = r.body.push_param(n.id);
                    (Some(Event::Note(n)), r)
                }
                None => (None, refuse(&m.dynheader, "org.freedesktop.DBus.Error.InvalidArgs")),
            },
            Some("CloseNotification") => {
                let id = m.body.parser().get::<u32>().unwrap_or(0);
                self.closed(id, 3);
                (Some(Event::Close(id)), r)
            }
            Some("GetCapabilities") => {
                let _ = r.body.push_param(&["body", "actions"][..]);
                (None, r)
            }
            Some("GetServerInformation") => {
                let _ = r.body.push_param4("Yurt OS", "Yurt OS", env!("CARGO_PKG_VERSION"), "1.2");
                (None, r)
            }
            _ => (None, refuse(&m.dynheader, "org.freedesktop.DBus.Error.UnknownMethod")),
        }
    }

    fn notify(&mut self, m: &MarshalledMessage) -> Option<Note> {
        let mut p = m.body.parser();
        let (app, replaces, _icon) = p.get3::<&str, u32, &str>().ok()?;
        let (title, body, actions) = p.get3::<&str, &str, Vec<&str>>().ok()?;
        let hints = p.get::<HashMap<&str, Variant>>().ok()?;
        let ms = p.get::<i32>().ok()?;
        let urgent = hints.get("urgency").and_then(|v| v.get::<u8>().ok()) == Some(2);
        let id = if replaces > 0 { replaces } else { self.next_id };
        self.next_id = self.next_id.max(id).wrapping_add(1).max(1);
        let title = plain(title);
        Some(Note {
            id,
            title: if title.is_empty() { plain(app) } else { title },
            body: plain(body),
            opens: actions.iter().step_by(2).any(|a| *a == "default"),
            time: match ms {
                _ if urgent => None,
                0 => None,
                ms if ms > 0 => Some(Duration::from_millis(ms.clamp(1500, 15000) as u64)),
                _ => Some(Duration::from_secs(5)),
            },
        })
    }

    /// Reason: 1 time is up, 2 closed by the person, 3 closed by the app
    pub fn closed(&mut self, id: u32, reason: u32) {
        let mut s = MessageBuilder::new().signal(NOTE, "NotificationClosed", NOTE_PATH).build();
        if s.body.push_param2(id, reason).is_ok() {
            self.send(s);
        }
    }

    pub fn open(&mut self, id: u32) {
        let mut s = MessageBuilder::new().signal(NOTE, "ActionInvoked", NOTE_PATH).build();
        if s.body.push_param2(id, "default").is_ok() {
            self.send(s);
        }
        self.closed(id, 2);
    }

    /// The newest playing track, otherwise the newest one.
    pub fn track(&self) -> Option<&Track> {
        let mut all = self.players.iter().rev().map(|p| &p.1).filter(|t| !t.title.is_empty());
        all.clone().find(|t| t.playing).or(all.next())
    }

    fn player(&self) -> Option<&(String, Track)> {
        let shown = self.track()?;
        self.players.iter().find(|p| std::ptr::eq(&p.1, shown))
    }

    /// `command` is PlayPause, Next or Previous.
    pub fn control(&mut self, command: &str) {
        if let Some(name) = self.player().map(|p| p.0.clone()) {
            self.send(MessageBuilder::new().call(command).with_interface(PLAYER_IF).on(PLAYER_PATH).at(name).build());
        }
    }

    /// Asks again: not every player tells how far it is.
    pub fn refresh(&mut self) {
        if let Some(name) = self.player().map(|p| p.0.clone()) {
            self.ask(&name);
        }
    }

    pub fn shuffle(&mut self) {
        if let Some((name, on)) = self.player().and_then(|p| Some((p.0.clone(), !p.1.shuffle?))) {
            self.set(&name, "Shuffle", on);
        }
    }

    /// Off, the whole list, this song, off
    pub fn repeat(&mut self) {
        if let Some((name, n)) = self.player().and_then(|p| Some((p.0.clone(), p.1.repeat?))) {
            self.set(&name, "LoopStatus", REPEAT[(n as usize + 1) % 3]);
        }
    }

    fn set(&mut self, player: &str, what: &str, value: impl rustbus::Marshal) {
        let mut m = MessageBuilder::new().call("Set").with_interface(PROPS).on(PLAYER_PATH).at(player).build();
        if m.body.push_param2(PLAYER_IF, what).is_ok() && m.body.push_variant(value).is_ok() {
            self.send(m);
            self.ask(player);
        }
    }

    /// Goes to this second of the song.
    pub fn seek(&mut self, second: f32) {
        let Some((name, id)) = self.player().filter(|p| p.1.seek).map(|p| (p.0.clone(), p.1.id.clone())) else { return };
        let mut m = MessageBuilder::new().call("SetPosition").with_interface(PLAYER_IF).on(PLAYER_PATH).at(&name).build();
        if let Ok(id) = rustbus::wire::ObjectPath::new(id.as_str())
            && m.body.push_param2(id, (second as f64 * 1e6) as i64).is_ok()
        {
            self.send(m);
            self.ask(&name);
        }
    }
}

const REPEAT: [&str; 3] = ["None", "Playlist", "Track"];

fn track(m: &MarshalledMessage) -> Option<Track> {
    let all = m.body.parser().get::<HashMap<&str, Variant>>().ok()?;
    let meta = all.get("Metadata").and_then(|v| v.get::<HashMap<&str, Variant>>().ok()).unwrap_or_default();
    let text = |k: &str| meta.get(k).and_then(|v| v.get::<&str>().ok()).unwrap_or_default();
    // some players send whole numbers without a sign
    let micro = |v: Option<&Variant>| v.and_then(|v| v.get::<i64>().ok().or(v.get::<u64>().ok().map(|x| x as i64))).unwrap_or(0).max(0) as f32 / 1e6;
    let yes = |k: &str| all.get(k).and_then(|v| v.get::<bool>().ok()).unwrap_or(true);
    Some(Track {
        title: plain(text("xesam:title")),
        artist: plain(&meta.get("xesam:artist").and_then(|v| v.get::<Vec<&str>>().ok()).unwrap_or_default().join(", ")),
        art: picture(text("mpris:artUrl")),
        playing: all.get("PlaybackStatus").and_then(|v| v.get::<&str>().ok()) == Some("Playing"),
        length: micro(meta.get("mpris:length")),
        position: micro(all.get("Position")),
        at: Instant::now(),
        url: text("xesam:url").chars().take(4096).collect(),
        id: meta.get("mpris:trackid").and_then(|v| v.get::<rustbus::wire::ObjectPath<&str>>().ok().map(|p| p.as_ref().to_string()).or(v.get::<&str>().ok().map(str::to_string))).unwrap_or_default(),
        previous: yes("CanGoPrevious"),
        next: yes("CanGoNext"),
        seek: yes("CanSeek"),
        shuffle: all.get("Shuffle").and_then(|v| v.get::<bool>().ok()),
        repeat: all.get("LoopStatus").and_then(|v| v.get::<&str>().ok()).and_then(|v| REPEAT.iter().position(|r| *r == v)).map(|n| n as u8),
    })
}

/// Some players send the picture itself: it becomes a file, and only its place is remembered.
fn picture(url: &str) -> String {
    let Some((kind, data)) = url.strip_prefix("data:").and_then(|u| u.split_once(',')) else { return url.chars().take(2000).collect() };
    let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") else { return String::new() };
    if !kind.ends_with(";base64") || data.len() > 8_000_000 {
        return String::new();
    }
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let file = format!("{dir}/yurt-art-{:x}", h.finish());
    if !std::path::Path::new(&file).exists() {
        for old in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("yurt-art-")) {
            let _ = std::fs::remove_file(old.path());
        }
        let _ = std::fs::write(&file, base64(data));
    }
    format!("file://{file}")
}

fn base64(t: &str) -> Vec<u8> {
    let (mut out, mut keep, mut bits) = (Vec::with_capacity(t.len() * 3 / 4), 0u32, 0);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        keep = keep << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((keep >> bits) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{base64, error, plain};
    #[test]
    fn pictures_as_text() {
        assert_eq!((base64("WXVydA=="), base64("WXVydCBPUw==")), (b"Yurt".to_vec(), b"Yurt OS".to_vec()));
    }
    #[test]
    fn refusal() {
        let b = error(7, ":1.5", "org.x.No");
        assert_eq!((b.len() % 8, b[1], &b[24..28]), (0, 3, &[4, 1, b's', 0][..]));
        assert_eq!(b[12..16], 45u32.to_le_bytes()); // up to the end of ":1.5", without the filling
    }
    #[test]
    fn notification_text() {
        assert_eq!(plain("<b>Done</b>:\n a &amp;lt; b  "), "Done: a &lt; b");
        assert_eq!(plain(&"x".repeat(5000)).len(), 300);
    }
}
