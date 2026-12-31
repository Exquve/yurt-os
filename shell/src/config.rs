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
    /// Motion without a swing, and how fast: 0 slow, 1 normal, 2 fast
    pub calm: bool,
    pub speed: u8,
    pub language: String,
    pub pins: Vec<String>,
    pub volume: bool,
    pub wifi: bool,
    pub battery: bool,
    /// Notifications only go to the day panel
    pub quiet: bool,
    /// Size of texts and buttons, 1 is normal
    pub size: f32,
    /// A picture's path, or a colour such as #0f1e22
    pub wallpaper: String,
    pub night: bool,
    /// Minimised apps sleep, except those in `awake`
    pub sleep: bool,
    pub awake: Vec<String>,
    /// Game mode starts by itself, when its module is installed
    pub game: bool,
    /// Tasks opens with graphs
    pub advanced: bool,
    /// How Files shows a folder: large, small or list
    pub files: String,
    /// name, date, size or kind; a minus in front turns the order round
    pub order: String,
    /// Phones that were connected before, see `phone::Known`
    pub phones: String,
}

pub const WALLPAPER: &str = "/usr/share/yurt/wallpaper.png";

pub fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(_, v)| !v.is_empty())
}

/// A plain wallpaper: "#rrggbb".
pub fn colour(w: &str) -> Option<[u8; 3]> {
    let v = w.strip_prefix('#').filter(|v| v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(v, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

impl Config {
    pub fn parse(text: &str) -> Self {
        let mut c = Config {
            style: Style::Joined,
            reduced_motion: false,
            calm: false,
            speed: 1,
            language: "en".into(),
            pins: ["google-chrome", "yurt-files", "yurt-settings", "foot", "yurt-install"].map(String::from).into(),
            volume: true,
            wifi: true,
            battery: true,
            quiet: false,
            size: 1.0,
            wallpaper: WALLPAPER.into(),
            night: false,
            sleep: true,
            awake: vec![],
            game: true,
            advanced: false,
            files: "large".into(),
            order: "name".into(),
            phones: String::new(),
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
                "motion" => (c.reduced_motion, c.calm) = (v == "reduced", v == "calm"),
                "speed" => c.speed = match v { "slow" => 0, "fast" => 2, _ => 1 },
                "language" => c.language = v.into(),
                "pins" => c.pins = list(v),
                "awake" => c.awake = list(v),
                "game" => c.game = v != "off",
                "sleep" => c.sleep = v != "off",
                "indicators" => {
                    let on = |n| v.split(',').any(|x| x.trim() == n);
                    (c.volume, c.wifi, c.battery) = (on("volume"), on("wifi"), on("battery"));
                }
                "notifications" => c.quiet = v == "silent",
                "size" => {
                    c.size = match v {
                        "small" => 0.9,
                        "large" => 1.15,
                        _ => 1.0,
                    }
                }
                "night" => c.night = v == "on",
                "tasks" => c.advanced = v == "advanced",
                "files" => c.files = v.into(),
                "order" => c.order = v.into(),
                "phones" => c.phones = v.into(),
                "wallpaper" => c.wallpaper = v.into(),
                _ => {}
            }
        }
        c
    }

    pub fn load() -> Self {
        let c = Self::parse(&std::fs::read_to_string(path()).unwrap_or_default());
        crate::motion::choose(c.calm, c.speed);
        c
    }
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn path() -> String {
    let dir = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    format!("{dir}/yurt/shell.conf")
}

/// The text with one value changed; notes and unknown lines stay.
fn with(text: &str, key: &str, value: &str) -> String {
    let mine = |l: &str| l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
    let mut out: Vec<String> = text.lines().filter(|l| !mine(l)).map(String::from).collect();
    out.push(format!("{key} = {value}"));
    out.join("\n") + "\n"
}

/// Changes one setting in the file. A crash in between leaves the old file.
/// Keyboards by name, as the window manager calls them.
pub const KEYBOARDS: [(&str, &str); 7] = [("English (US)", "us"), ("Türkçe Q", "tr"), ("Türkçe F", "tr(f)"), ("Deutsch", "de"), ("Español", "es"), ("Français", "fr"), ("Italiano", "it")];

/// What usually goes with a language: its keyboard and time zone. English is spoken in too many places to guess.
pub fn usual(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "tr" => ("tr", "Europe/Istanbul"),
        "de" => ("de", "Europe/Berlin"),
        "es" => ("es", "Europe/Madrid"),
        "fr" => ("fr", "Europe/Paris"),
        "it" => ("it", "Europe/Rome"),
        _ => return None,
    })
}

/// The new first layout, and the English one or the one used before as the second.
fn layouts(first: &str, old: &str) -> String {
    let second = if first != "us" { "us" } else { old.split(',').find(|l| *l != "us" && !l.is_empty()).unwrap_or("tr") };
    format!("{first},{second}")
}

fn keyboard_file() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".config/labwc/environment"))
}

/// All layouts in use, the first one after a start first.
pub fn keyboard() -> String {
    let t = keyboard_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    t.lines().find_map(|l| l.strip_prefix("XKB_DEFAULT_LAYOUT=")).unwrap_or("us").to_string()
}

/// Makes this layout the first; Alt+Shift changes to the second. Works at once.
pub fn set_keyboard(first: &str) -> std::io::Result<()> {
    let f = keyboard_file().ok_or(std::io::ErrorKind::NotFound)?;
    let line = format!("XKB_DEFAULT_LAYOUT={}", layouts(first, &keyboard()));
    let old = std::fs::read_to_string(&f)?;
    let new: Vec<&str> = old.lines().filter(|l| !l.starts_with("XKB_DEFAULT_LAYOUT=")).chain([line.as_str()]).collect();
    std::fs::write(&f, new.join("\n") + "\n")?;
    std::process::Command::new("pkill").args(["-HUP", "-x", "labwc"]).status().map(drop)
}

pub fn save(key: &str, value: &str) -> std::io::Result<()> {
    let (path, value) = (path(), value.replace('\n', " "));
    if let Some(d) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = with(&std::fs::read_to_string(&path).unwrap_or_default(), key, &value);
    let part = format!("{path}.new");
    std::fs::write(&part, new)?;
    std::fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_layouts() {
        assert_eq!((layouts("de", "us,tr").as_str(), layouts("us", "de,us").as_str(), layouts("us", "us,fr").as_str(), layouts("us", "").as_str()), ("de,us", "us,de", "us,fr", "us,tr"));
    }

    #[test]
    fn one_value_changes() {
        assert_eq!(with("# note\nstyle = single\nx = 1\n", "style", "joined"), "# note\nx = 1\nstyle = joined\n");
        assert_eq!(with("", "size", "large"), "size = large\n");
    }
    #[test]
    fn defaults_and_values() {
        let c = Config::parse("");
        assert_eq!((c.style, c.reduced_motion, c.battery), (Style::Joined, false, true));
        let c = Config::parse("# note\nstyle = single\nmotion=reduced\nindicators = wifi\npins = foot, ,a\nlanguage=tr");
        assert_eq!((c.style, c.reduced_motion, c.volume, c.wifi, c.battery), (Style::Single, true, false, true, false));
        assert_eq!((c.pins, c.language.as_str()), (vec!["foot".to_string(), "a".into()], "tr"));
    }
}
