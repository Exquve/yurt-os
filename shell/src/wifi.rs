//! Wi-Fi through iwd. Connected only while the control panel is open; nothing here waits for an answer.
use rustbus::connection::{Timeout, get_system_bus_path, ll_conn::DuplexConn};
use rustbus::message_builder::{DynamicHeader, MarshalledMessage, MessageBuilder, MessageType};
use rustbus::standard_messages as std_msg;
use rustbus::wire::{ObjectPath, unmarshal::traits::Variant};
use std::{collections::HashMap, os::fd::AsRawFd, time::Duration};

const IWD: &str = "net.connman.iwd";
const AGENT: &str = "/yurt/agent";
type Path = ObjectPath<String>;
type Objects<'a> = HashMap<Path, HashMap<String, HashMap<String, Variant<'a, 'a>>>>;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Network {
    path: String,
    pub name: String,
    pub secured: bool,
    pub known: bool,
    pub connected: bool,
    /// 0 to 3 arcs
    pub signal: u8,
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Objects,
    Order,
    Connect,
}

pub struct Wifi {
    conn: DuplexConn,
    waiting: HashMap<u32, Ask>,
    stale: bool,
    station: String,
    device: String,
    pub on: bool,
    pub list: Vec<Network>,
    all: Vec<Network>,
    password: String,
    pub connecting: Option<String>,
    pub failed: bool,
}

fn path(p: &str) -> ObjectPath<&str> {
    ObjectPath::new(p).unwrap_or_else(|_| ObjectPath::new("/").expect("the root path is valid"))
}

fn arcs(dbm100: i16) -> u8 {
    match dbm100 / 100 {
        d if d < -80 => 0,
        d if d < -70 => 1,
        d if d < -60 => 2,
        _ => 3,
    }
}

impl Wifi {
    pub fn connect() -> Option<Wifi> {
        let mut conn = DuplexConn::connect_to_bus(get_system_bus_path().ok()?, false).ok()?;
        conn.send_hello(Timeout::Duration(Duration::from_secs(1))).ok()?;
        let mut w = Wifi {
            conn, waiting: HashMap::new(), stale: false, station: String::new(), device: String::new(), on: false,
            list: vec![], all: vec![], password: String::new(), connecting: None, failed: false,
        };
        w.send(&std_msg::add_match(&format!("type='signal',sender='{IWD}'")));
        let mut m = Self::call("/net/connman/iwd", "AgentManager", "RegisterAgent");
        m.body.push_param(path(AGENT)).ok()?;
        w.send(&m);
        w.refresh();
        Some(w)
    }

    pub fn fd(&self) -> i32 {
        self.conn.recv.as_raw_fd()
    }

    fn call(object: &str, interface: &str, member: &str) -> MarshalledMessage {
        MessageBuilder::new().call(member).with_interface(format!("{IWD}.{interface}")).on(object).at(IWD).build()
    }
    fn send(&mut self, m: &MarshalledMessage) -> Option<u32> {
        crate::bus::send(&mut self.conn, m)
    }
    fn ask(&mut self, m: &MarshalledMessage, a: Ask) {
        if let Some(s) = self.send(m) {
            self.waiting.insert(s, a);
        }
    }

    fn refresh(&mut self) {
        if self.waiting.values().any(|a| matches!(a, Ask::Objects | Ask::Order)) {
            self.stale = true;
            return;
        }
        self.stale = false;
        self.ask(&MessageBuilder::new().call("GetManagedObjects").with_interface("org.freedesktop.DBus.ObjectManager").on("/").at(IWD).build(), Ask::Objects);
    }

    pub fn scan(&mut self) {
        if !self.station.is_empty() {
            self.send(&Self::call(&self.station.clone(), "Station", "Scan"));
        }
    }

    pub fn power(&mut self, on: bool) {
        let mut m = MessageBuilder::new().call("Set").with_interface("org.freedesktop.DBus.Properties").on(self.device.clone()).at(IWD).build();
        if !self.device.is_empty() && m.body.push_param2(format!("{IWD}.Device"), "Powered").is_ok() && m.body.push_variant(on).is_ok() {
            self.send(&m);
            self.on = on;
        }
    }

    pub fn join(&mut self, n: &Network, password: &str) {
        self.password = password.into();
        (self.connecting, self.failed) = (Some(n.name.clone()), false);
        self.ask(&Self::call(&n.path, "Network", "Connect"), Ask::Connect);
    }
    pub fn leave(&mut self) {
        self.send(&Self::call(&self.station.clone(), "Station", "Disconnect"));
    }

    /// Reads what has arrived. An error means the connection is gone.
    pub fn read(&mut self) -> Result<(), ()> {
        loop {
            match self.conn.recv.get_next_message(Timeout::Nonblock) {
                Ok(m) => drop(self.handle(m)),
                Err(rustbus::connection::Error::TimedOut) => return Ok(()),
                Err(_) => return Err(()),
            }
        }
    }

    fn handle(&mut self, m: MarshalledMessage) -> Option<()> {
        match m.typ {
            MessageType::Signal => self.refresh(),
            MessageType::Call => {
                let r = self.agent(&m.dynheader);
                self.send(&r);
            }
            MessageType::Reply | MessageType::Error => {
                let ask = self.waiting.remove(&m.dynheader.response_serial?)?;
                let ok = m.typ == MessageType::Reply;
                match ask {
                    Ask::Connect => {
                        (self.connecting, self.failed) = (None, !ok);
                        self.password.clear();
                        self.refresh();
                    }
                    Ask::Objects if ok => {
                        self.objects(&m.body.parser().get::<Objects>().ok()?);
                        if !self.station.is_empty() {
                            self.ask(&Self::call(&self.station.clone(), "Station", "GetOrderedNetworks"), Ask::Order);
                        } else {
                            self.list.clear();
                        }
                    }
                    Ask::Order if ok => self.order(m.body.parser().get::<Vec<(Path, i16)>>().ok()?),
                    _ => {}
                }
                if self.stale {
                    self.refresh();
                }
            }
            MessageType::Invalid => {}
        }
        Some(())
    }

    fn objects(&mut self, o: &Objects) {
        (self.station, self.device) = Default::default();
        self.all.clear();
        for (p, i) in o {
            let p = p.as_ref().to_string();
            if let Some(d) = i.get("net.connman.iwd.Device") {
                self.on = d.get("Powered").and_then(|v| v.get::<bool>().ok()).unwrap_or(false);
                self.device = p.clone();
            }
            if i.contains_key("net.connman.iwd.Station") {
                self.station = p.clone();
            }
            if let Some(n) = i.get("net.connman.iwd.Network") {
                let text = |k: &str| n.get(k).and_then(|v| v.get::<String>().ok()).unwrap_or_default();
                let connected = n.get("Connected").and_then(|v| v.get::<bool>().ok()).unwrap_or(false);
                self.all.push(Network { path: p, name: text("Name"), secured: text("Type") != "open", known: n.contains_key("KnownNetwork"), connected, signal: 0 });
            }
        }
    }

    fn order(&mut self, order: Vec<(Path, i16)>) {
        let found = order.into_iter().filter_map(|(p, s)| self.all.iter().find(|n| n.path == p.as_ref()).map(|n| Network { signal: arcs(s), ..n.clone() }));
        self.list = found.collect();
        self.list.sort_by_key(|n| !n.connected);
    }

    fn agent(&mut self, h: &DynamicHeader) -> MarshalledMessage {
        match h.member.as_deref() {
            Some("RequestPassphrase") if !self.password.is_empty() => {
                let mut r = h.make_response();
                let _ = r.body.push_param(std::mem::take(&mut self.password));
                r
            }
            Some("RequestPassphrase") => crate::bus::refuse(h, "net.connman.iwd.Agent.Error.Canceled"),
            Some("Release" | "Cancel") => h.make_response(),
            _ => crate::bus::refuse(h, "org.freedesktop.DBus.Error.UnknownMethod"),
        }
    }
}
