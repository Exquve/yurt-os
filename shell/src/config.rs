//! Settings in ~/.config/yurt/shell.conf, as "key = value" lines.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    Joined,
    Separate,
    Single,
}

#[derive(Debug)]
pub struct Config {
    pub style: Style,
    pub reduced_motion: bool,
    pub language: String,
    pub pins: Vec<String>,
    pub volume: bool,
    pub wifi: bool,
    pub battery: bool,
}

pub fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(_, v)| !v.is_empty())
}

impl Config {
    pub fn parse(text: &str) -> Self {
        let mut c = Config {
            style: Style::Joined,
            reduced_motion: false,
            language: "en".into(),
            pins: vec!["google-chrome".into(), "foot".into()],
            volume: true,
            wifi: true,
            battery: true,
        };
        for (k, v) in pairs(text) {
            match k {
                "style" => {
                    c.style = match v {
                        "separate" => Style::Separate,
                        "single" => Style::Single,
                        _ => Style::Joined,
                    }
                }
                "motion" => c.reduced_motion = v == "reduced",
                "language" => c.language = v.into(),
                "pins" => c.pins = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                "indicators" => {
                    let on = |n| v.split(',').any(|x| x.trim() == n);
                    (c.volume, c.wifi, c.battery) = (on("volume"), on("wifi"), on("battery"));
                }
                _ => {}
            }
        }
        c
    }

    pub fn load() -> Self {
        let dir = std::env::var("XDG_CONFIG_HOME")
            .unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
        Self::parse(&std::fs::read_to_string(format!("{dir}/yurt/shell.conf")).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_values() {
        let c = Config::parse("");
        assert_eq!((c.style, c.reduced_motion, c.battery), (Style::Joined, false, true));
        let c = Config::parse("# note\nstyle = single\nmotion=reduced\nindicators = wifi\npins = foot, ,a\nlanguage=tr");
        assert_eq!((c.style, c.reduced_motion, c.volume, c.wifi, c.battery), (Style::Single, true, false, true, false));
        assert_eq!((c.pins, c.language.as_str()), (vec!["foot".to_string(), "a".into()], "tr"));
    }
}
