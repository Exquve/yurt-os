//! Texts. English is built in; other languages are files in LANG_DIR.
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

    pub fn percent(&self, n: u32) -> String {
        self.percent.replace("{n}", &n.to_string())
    }
    pub fn memory_body(&self, app: &str) -> String {
        self.memory_body.replace("{app}", app)
    }
    pub fn battery_body(&self, n: u32) -> String {
        self.battery_body.replace("{n}", &self.percent(n))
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
    fn damaged_pack_stays_english() {
        let l = Lang::parse("days = a,b\nnonsense\nmonths=");
        assert_eq!(l.date(2, 29, 11), "Tuesday, 29 December");
    }
}
