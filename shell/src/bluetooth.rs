//! Bluetooth through BlueZ, for the page in Settings. A thread holds the connection while the page is open; when it
//! goes, BlueZ stops searching and forgets our agent by itself.
use crate::window::Wake;
use rustbus::connection::{Error, Timeout, get_system_bus_path, ll_conn::DuplexConn};
use rustbus::message_builder::{MarshalledMessage, MessageBuilder, MessageType};
use rustbus::standard_messages as std_msg;
use rustbus::wire::{ObjectPath, unmarshal::traits::Variant};
use std::{collections::HashMap, sync::{Arc, Mutex, mpsc::{Receiver, Sender, TryRecvError, channel}}, time::{Duration, Instant}};

const BLUEZ: &str = "org.bluez";
const AGENT: &str = "/yurt/bluetooth";
type Path = ObjectPath<String>;
type Values<'a> = HashMap<String, Variant<'a, 'a>>;
type Objects<'a> = HashMap<Path, HashMap<String, Values<'a>>>;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub path: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
}

/// A number that belongs to pairing.
#[derive(Clone, Debug, PartialEq)]
pub enum Code {
    /// Is the same number on the other device?
    Same(String),
    /// To type on the other device, usually a keyboard
    Type(String),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct State {
    /// None: no Bluetooth hardware, or its service does not answer
    pub on: Option<bool>,
    pub list: Vec<Device>,
    pub busy: Option<String>,
    pub failed: Option<String>,
    pub code: Option<Code>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Power(bool),
    /// Pairs first when needed
    Connect(String),
    Disconnect(String),
    Forget(String),
    Answer(bool),
}

enum Ask {
    Objects,
    Pair(String),
    Connect(String),
}

pub struct Bluetooth {
    state: Arc<Mutex<State>>,
    to: Sender<Do>,
}

impl Bluetooth {
    pub fn open(wake: &Wake) -> Option<Bluetooth> {
        let (to, from) = channel();
        let (state, wake) = (Arc::new(Mutex::new(State::default())), wake.copy()?);
        let shared = state.clone();
        std::thread::spawn(move || {
            if let Some(mut c) = Conn::open() {
                c.run(&from, &shared, &wake);
            }
            if let Ok(mut s) = shared.lock() {
                *s = State::default();
            }
            wake.now();
        });
        Some(Bluetooth { state, to })
    }
    pub fn tell(&self, d: Do) {
        let _ = self.to.send(d);
    }
    pub fn read(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

struct Conn {
    conn: DuplexConn,
    waiting: HashMap<u32, Ask>,
    adapter: String,
    /// The pairing question that BlueZ waits for
    question: Option<MarshalledMessage>,
    searching: bool,
    stale: Option<Instant>,
    state: State,
}

fn path(p: &str) -> ObjectPath<&str> {
    ObjectPath::new(p).unwrap_or_else(|_| ObjectPath::new("/").expect("the root path is valid"))
}

fn call(object: &str, interface: &str, member: &str) -> MarshalledMessage {
    MessageBuilder::new().call(member).with_interface(interface).on(object).at(BLUEZ).build()
}

/// The device a question is about.
fn about(m: &MarshalledMessage) -> Option<String> {
    m.body.parser().get::<ObjectPath<&str>>().ok().map(|p| p.as_ref().to_string())
}

fn number(m: &MarshalledMessage) -> String {
    let mut p = m.body.parser();
    let _ = p.get::<ObjectPath<&str>>();
    format!("{:06}", p.get::<u32>().unwrap_or(0))
}

impl Conn {
    fn open() -> Option<Conn> {
        let mut conn = DuplexConn::connect_to_bus(get_system_bus_path().ok()?, false).ok()?;
        conn.send_hello(Timeout::Duration(Duration::from_secs(1))).ok()?;
        let mut c = Conn { conn, waiting: HashMap::new(), adapter: String::new(), question: None, searching: false, stale: None, state: State::default() };
        c.send(&std_msg::add_match(&format!("type='signal',sender='{BLUEZ}'")));
        let mut m = call("/org/bluez", "org.bluez.AgentManager1", "RegisterAgent");
        m.body.push_param2(path(AGENT), "KeyboardDisplay").ok()?;
        c.send(&m);
        let mut m = call("/org/bluez", "org.bluez.AgentManager1", "RequestDefaultAgent");
        m.body.push_param(path(AGENT)).ok()?;
        c.send(&m);
        c.look();
        Some(c)
    }

    fn send(&mut self, m: &MarshalledMessage) -> Option<u32> {
        crate::bus::send(&mut self.conn, m)
    }
    fn ask(&mut self, m: &MarshalledMessage, a: Ask) {
        if let Some(s) = self.send(m) {
            self.waiting.insert(s, a);
        }
    }
    fn look(&mut self) {
        self.stale = None;
        self.ask(&call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"), Ask::Objects);
    }
    fn set(&mut self, object: &str, interface: &str, name: &str, value: bool) {
        let mut m = call(object, "org.freedesktop.DBus.Properties", "Set");
        if m.body.push_param2(interface, name).is_ok() && m.body.push_variant(value).is_ok() {
            self.send(&m);
        }
    }

    fn run(&mut self, from: &Receiver<Do>, shared: &Mutex<State>, wake: &Wake) {
        loop {
            loop {
                match from.try_recv() {
                    Ok(d) => self.act(d),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            match self.conn.recv.get_next_message(Timeout::Duration(Duration::from_millis(150))) {
                Ok(m) => drop(self.handle(m)),
                Err(Error::TimedOut) => {}
                Err(_) => return,
            }
            // searching brings many signals: look at most twice a second
            if self.stale.is_some_and(|t| t.elapsed() > Duration::from_millis(500)) {
                self.look();
            }
            if let Ok(mut s) = shared.lock()
                && *s != self.state
            {
                *s = self.state.clone();
                wake.now();
            }
        }
    }

    fn act(&mut self, d: Do) {
        match d {
            Do::Power(on) => {
                self.set(&self.adapter.clone(), "org.bluez.Adapter1", "Powered", on);
                self.searching = false;
            }
            Do::Connect(p) => {
                self.state.failed = None;
                self.state.busy = Some(p.clone());
                let paired = self.state.list.iter().any(|d| d.path == p && d.paired);
                let m = call(&p, "org.bluez.Device1", if paired { "Connect" } else { "Pair" });
                self.ask(&m, if paired { Ask::Connect(p) } else { Ask::Pair(p) });
            }
            Do::Disconnect(p) => drop(self.send(&call(&p, "org.bluez.Device1", "Disconnect"))),
            Do::Forget(p) => {
                let mut m = call(&self.adapter, "org.bluez.Adapter1", "RemoveDevice");
                if m.body.push_param(path(&p)).is_ok() {
                    self.send(&m);
                }
            }
            Do::Answer(yes) => {
                self.state.code = None;
                if let Some(q) = self.question.take() {
                    let r = if yes { q.dynheader.make_response() } else { crate::bus::refuse(&q.dynheader, "org.bluez.Error.Rejected") };
                    self.send(&r);
                }
            }
        }
    }

    fn handle(&mut self, m: MarshalledMessage) -> Option<()> {
        match m.typ {
            MessageType::Signal => {
                self.stale.get_or_insert_with(Instant::now);
            }
            MessageType::Call => self.agent(m),
            MessageType::Reply | MessageType::Error => {
                let ok = m.typ == MessageType::Reply;
                match self.waiting.remove(&m.dynheader.response_serial?)? {
                    Ask::Objects if ok => self.objects(&m.body.parser().get::<Objects>().ok()?),
                    Ask::Objects => self.state = State::default(),
                    Ask::Pair(p) if ok => {
                        // so that it may come back by itself
                        self.set(&p, "org.bluez.Device1", "Trusted", true);
                        self.ask(&call(&p, "org.bluez.Device1", "Connect"), Ask::Connect(p));
                    }
                    Ask::Pair(p) | Ask::Connect(p) => {
                        self.state.failed = (!ok).then_some(p);
                        (self.state.busy, self.state.code, self.question) = (None, None, None);
                        self.look();
                    }
                }
            }
            MessageType::Invalid => {}
        }
        Some(())
    }

    fn objects(&mut self, o: &Objects) {
        let flag = |i: &Values, k: &str| i.get(k).and_then(|v| v.get::<bool>().ok()).unwrap_or(false);
        let text = |i: &Values, k: &str| i.get(k).and_then(|v| v.get::<String>().ok()).unwrap_or_default();
        // with two adapters always the same one is used
        let first = o.iter().filter_map(|(p, i)| Some((p.as_ref().to_string(), i.get("org.bluez.Adapter1")?))).min_by(|a, b| a.0.cmp(&b.0));
        let Some((p, a)) = first else {
            (self.adapter, self.state) = Default::default();
            return;
        };
        self.adapter = p;
        self.state.on = Some(flag(a, "Powered"));
        self.state.list = o.iter().filter_map(|(p, i)| {
            let (p, d) = (p.as_ref().to_string(), i.get("org.bluez.Device1")?);
            // one without a name is only an address: nobody could tell what it is
            let name = Some(text(d, "Name")).filter(|n| !n.is_empty() && p.starts_with(&self.adapter))?;
            let battery = i.get("org.bluez.Battery1").and_then(|b| b.get("Percentage")?.get::<u8>().ok());
            Some(Device { path: p, name: crate::bus::plain(&name), paired: flag(d, "Paired"), connected: flag(d, "Connected"), battery })
        }).collect();
        self.state.list.sort_by_key(|d| (!d.connected, !d.paired, d.name.to_lowercase(), d.path.clone()));
        if self.state.on == Some(true) && !self.searching {
            self.searching = true;
            self.send(&call(&self.adapter.clone(), "org.bluez.Adapter1", "StartDiscovery"));
        }
    }

    /// Only what the person has just clicked on may pair or ask anything.
    fn agent(&mut self, m: MarshalledMessage) {
        let device = about(&m);
        let ours = device.is_some() && device == self.state.busy;
        let known = ours || self.state.list.iter().any(|d| d.paired && Some(&d.path) == device.as_ref());
        let h = &m.dynheader;
        let r = match h.member.as_deref() {
            Some("RequestConfirmation") if ours => {
                self.state.code = Some(Code::Same(number(&m)));
                self.question = Some(m);
                return;
            }
            Some("DisplayPasskey") if ours => {
                self.state.code = Some(Code::Type(number(&m)));
                h.make_response()
            }
            Some("DisplayPinCode") if ours => {
                let mut p = m.body.parser();
                let _ = p.get::<ObjectPath<&str>>();
                self.state.code = p.get::<&str>().ok().map(|c| Code::Type(crate::bus::plain(c)));
                h.make_response()
            }
            // very old devices without a display use this one
            Some("RequestPinCode") if ours => {
                let mut r = h.make_response();
                let _ = r.body.push_param("0000");
                r
            }
            Some("RequestAuthorization") if ours => h.make_response(),
            Some("AuthorizeService") if known => h.make_response(),
            Some("Release") => h.make_response(),
            Some("Cancel") => {
                (self.state.code, self.question) = (None, None);
                h.make_response()
            }
            _ => crate::bus::refuse(h, "org.bluez.Error.Rejected"),
        };
        self.send(&r);
    }
}
