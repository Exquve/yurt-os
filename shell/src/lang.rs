//! Texts. English is built in; other languages are files in LANG_DIR.
use std::collections::HashMap;

pub const LANG_DIR: &str = "/usr/share/yurt/lang";

pub struct Lang {
    pub days: Vec<String>,
    pub months: Vec<String>,
    pub date: String,
    percent: String,
    pub open: String,
    pub memory_title: String,
    memory_body: String,
    pub battery_title: String,
    battery_body: String,
    pub short_days: Vec<String>,
    long_date: String,
    pub search: String,
    pub nothing: String,
    pub notifications: String,
    pub on: String,
    pub off: String,
    pub silent: String,
    pub battery: String,
    pub charging: String,
    pub plugged: String,
    pub time_left: String,
    pub night: String,
    pub wifi: String,
    pub not_connected: String,
    pub connected: String,
    pub connecting: String,
    pub wrong: String,
    pub no_networks: String,
    pub password: String,
    pub no_password: String,
    pub again_off: String,
    pub again_restart: String,
    pub clear: String,
    pub no_notes: String,
    pub unlock: String,
    pub checking: String,
    pub bad_password: String,
    pub caps: String,
    pub settings: String,
    /// Texts of our own apps, by their English text
    apps: HashMap<String, String>,
}

fn list(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).collect()
}

impl Lang {
    pub fn english() -> Self {
        Lang {
            days: list("Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday"),
            months: list("January,February,March,April,May,June,July,August,September,October,November,December"),
            date: "{weekday}, {day} {month}".into(),
            percent: "{n}%".into(),
            open: "Open".into(),
            memory_title: "Memory is almost full".into(),
            memory_body: "Using the most: {app}".into(),
            battery_title: "Battery is low".into(),
            battery_body: "{n} left, plug in the charger".into(),
            short_days: list("Su,Mo,Tu,We,Th,Fr,Sa"),
            long_date: "{day} {month} {year}".into(),
            search: "Search apps".into(),
            nothing: "Nothing found".into(),
            notifications: "Notifications".into(),
            on: "On".into(),
            off: "Off".into(),
            silent: "Silent".into(),
            battery: "Battery".into(),
            charging: "Charging".into(),
            plugged: "Plugged in".into(),
            time_left: "{h} h {m} min left".into(),
            night: "Night light".into(),
            wifi: "Wi-Fi".into(),
            not_connected: "Not connected".into(),
            connected: "Connected".into(),
            connecting: "Connecting…".into(),
            wrong: "Could not connect, check the password".into(),
            no_networks: "Looking for networks…".into(),
            password: "Password".into(),
            no_password: "No password".into(),
            again_off: "Click again to shut down".into(),
            again_restart: "Click again to restart".into(),
            clear: "Clear".into(),
            no_notes: "No notifications".into(),
            unlock: "Type your password to unlock".into(),
            checking: "Checking…".into(),
            bad_password: "Wrong password".into(),
            caps: "Caps Lock is on".into(),
            settings: "Settings".into(),
            apps: HashMap::new(),
        }
    }

    /// Reads "key = value" lines. Missing or damaged entries stay English.
    pub fn parse(text: &str) -> Self {
        let mut l = Self::english();
        for (k, v) in crate::config::pairs(text) {
            let v = v.to_string();
            match k {
                "days" if list(&v).len() == 7 => l.days = list(&v),
                "months" if list(&v).len() == 12 => l.months = list(&v),
                "date" => l.date = v,
                "percent" => l.percent = v,
                "open" => l.open = v,
                "memory_title" => l.memory_title = v,
                "memory_body" => l.memory_body = v,
                "battery_title" => l.battery_title = v,
                "battery_body" => l.battery_body = v,
                "short_days" if list(&v).len() == 7 => l.short_days = list(&v),
                "long_date" => l.long_date = v,
                "search" => l.search = v,
                "nothing" => l.nothing = v,
                "notifications" => l.notifications = v,
                "on" => l.on = v,
                "off" => l.off = v,
                "silent" => l.silent = v,
                "battery" => l.battery = v,
                "charging" => l.charging = v,
                "plugged" => l.plugged = v,
                "time_left" => l.time_left = v,
                "night" => l.night = v,
                "wifi" => l.wifi = v,
                "not_connected" => l.not_connected = v,
                "connected" => l.connected = v,
                "connecting" => l.connecting = v,
                "wrong" => l.wrong = v,
                "no_networks" => l.no_networks = v,
                "password" => l.password = v,
                "no_password" => l.no_password = v,
                "again_off" => l.again_off = v,
                "again_restart" => l.again_restart = v,
                "clear" => l.clear = v,
                "no_notes" => l.no_notes = v,
                "unlock" => l.unlock = v,
                "checking" => l.checking = v,
                "bad_password" => l.bad_password = v,
                "caps" => l.caps = v,
                "settings" => l.settings = v,
                _ => {}
            }
        }
        l
    }

    pub fn load(code: &str) -> Self {
        let safe = code.len() <= 8 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        match std::fs::read_to_string(format!("{LANG_DIR}/{code}.conf")) {
            Ok(t) if safe => Self::parse(&t),
            _ => Self::english(),
        }
    }

    /// The language with the texts of our own apps too, which the bar does not need.
    pub fn load_apps(code: &str) -> Self {
        let mut l = Self::load(code);
        if code != "en" && !code.contains('/') {
            let t = std::fs::read_to_string(format!("{LANG_DIR}/{code}-apps.conf")).unwrap_or_default();
            l.apps = crate::config::pairs(&t).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        }
        l
    }
    /// The translation of an English text, or that text itself.
    pub fn t<'a>(&'a self, english: &'a str) -> &'a str {
        self.apps.get(english).map_or(english, |s| s)
    }
    /// The same with `{n}` filled in.
    pub fn tn(&self, english: &str, n: impl std::fmt::Display) -> String {
        self.t(english).replace("{n}", &n.to_string())
    }
    /// "1.5 GB", with the decimal mark of the language.
    pub fn size(&self, bytes: u64) -> String {
        let (mut v, mut u) = (bytes as f64, 0);
        while v >= 1000.0 && u < 4 {
            v /= 1024.0;
            u += 1;
        }
        let n = if u < 2 || v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}") };
        format!("{} {}", n.replace('.', self.t(".")), ["B", "KB", "MB", "GB", "TB"][u])
    }
    pub fn percent(&self, n: u32) -> String {
        self.percent.replace("{n}", &n.to_string())
    }
    pub fn memory_body(&self, app: &str) -> String {
        self.memory_body.replace("{app}", app)
    }
    pub fn battery_body(&self, n: u32) -> String {
        self.battery_body.replace("{n}", &self.percent(n))
    }
    pub fn long_date(&self, day: u32, month: usize, year: i32) -> String {
        self.long_date.replace("{day}", &day.to_string()).replace("{month}", &self.months[month % 12]).replace("{year}", &year.to_string())
    }
    pub fn time_left(&self, minutes: u32) -> String {
        self.time_left.replace("{h}", &(minutes / 60).to_string()).replace("{m}", &(minutes % 60).to_string())
    }
    pub fn date(&self, weekday: usize, day: u32, month: usize) -> String {
        self.date
            .replace("{weekday}", &self.days[weekday % 7])
            .replace("{day}", &day.to_string())
            .replace("{month}", &self.months[month % 12])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turkish_pack() {
        let l = Lang::parse(include_str!("../lang/tr.conf"));
        assert_eq!(l.date(2, 29, 11), "29 Aralık Salı");
        assert_eq!(l.percent(78), "%78");
        assert_eq!(l.battery_body(15), "%15 kaldı, şarja tak");
    }
    #[test]
    fn every_app_text_is_translated() {
        let pack = include_str!("../lang/tr-apps.conf");
        let all: HashMap<&str, &str> = crate::config::pairs(pack).collect();
        let mut missing = vec![];
        for src in [include_str!("tasks.rs"), include_str!("settings.rs"), include_str!("files/mod.rs")] {
            for (at, len) in src.match_indices(".t(\"").map(|m| (m.0, 4)).chain(src.match_indices(".tn(\"").map(|m| (m.0, 5))).chain(src.match_indices("tr!(\"").map(|m| (m.0, 5))) {
                let rest = &src[at + len..];
                let rest = rest.strip_prefix('"').unwrap_or(rest);
                let text = &rest[..rest.find('"').unwrap()];
                if !all.contains_key(text) {
                    missing.push(text);
                }
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }
    #[test]
    fn every_pack_is_whole() {
        let keys = |t: &str| crate::config::pairs(t).map(|p| p.0.to_string()).collect::<std::collections::BTreeSet<_>>();
        for code in ["de", "es", "fr", "it"] {
            for (file, turkish) in [(format!("{code}.conf"), include_str!("../lang/tr.conf")), (format!("{code}-apps.conf"), include_str!("../lang/tr-apps.conf"))] {
                let t = std::fs::read_to_string(format!("{}/lang/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
                assert_eq!(keys(turkish).symmetric_difference(&keys(&t)).collect::<Vec<_>>(), Vec::<&String>::new(), "{file}");
                assert!(crate::config::pairs(&t).all(|(k, v)| !v.is_empty() && (file.len() < 8 || k.contains("{n}") == v.contains("{n}"))), "{file}");
            }
        }
    }
    #[test]
    fn sizes() {
        let l = Lang::english();
        assert_eq!([0, 999, 1500, 2_202_009, 1_610_612_736].map(|n| l.size(n)), ["0 B", "999 B", "1 KB", "2.1 MB", "1.5 GB"]);
    }
    #[test]
    fn damaged_pack_stays_english() {
        let l = Lang::parse("days = a,b\nnonsense\nmonths=");
        assert_eq!(l.date(2, 29, 11), "Tuesday, 29 December");
    }
}
