//! Programs from Flathub, where many makers put their own apps. They are installed for this user only and need no
//! administrator rights. Flatpak itself is a module of ours that arrives with the first of them.
use crate::modules::{self, State};
use std::{io::Read, path::{Path, PathBuf}, process::{Command, Stdio}};
use tinyjson::JsonValue;

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub about: String,
    /// Flathub has checked that it comes from its maker
    pub checked: bool,
}

/// What `flatpak` allows as the name of an app. It goes into commands and addresses.
pub fn valid(id: &str) -> bool {
    id.len() < 256 && id.split('.').count() > 2 && id.split('.').all(|p| !p.is_empty() && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

fn folder() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share"))).join("flatpak")
}

pub fn here(id: &str) -> bool {
    valid(id) && folder().join("app").join(id).join("current").exists()
}

/// Everything that was installed, by name.
pub fn installed(lang: &str) -> Vec<Found> {
    let mut v: Vec<Found> = std::fs::read_dir(folder().join("app")).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().into_string().ok().filter(|i| here(i))?;
        let name = crate::apps::find(&id, lang).map_or(id.clone(), |a| a.name);
        Some(Found { id, name, about: String::new(), checked: false })
    }).collect();
    v.sort_by_key(|f| f.name.to_lowercase());
    v
}

fn curl(args: &[&str]) -> Option<JsonValue> {
    let o = Command::new("curl").args(["-sf", "--proto", "=https", "-m", "15", "--max-filesize", "8000000"]).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then_some(())?;
    String::from_utf8(o.stdout).ok()?.parse().ok()
}

fn text(v: &JsonValue, key: &str) -> Option<String> {
    let t: &String = v.get::<std::collections::HashMap<String, JsonValue>>()?.get(key)?.get()?;
    // names come from everywhere: one line, and not endless
    Some(t.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect::<String>().trim().to_string())
}

/// Nothing when Flathub cannot be reached. Only the typed words are sent.
pub fn search(words: &str) -> Option<Vec<Found>> {
    let ask = JsonValue::from(std::collections::HashMap::from([("query".to_string(), JsonValue::from(words.to_string()))])).stringify().ok()?;
    Some(read(&curl(&["-H", "Content-Type: application/json", "--data-raw", &ask, "https://flathub.org/api/v2/search"])?))
}

fn read(v: &JsonValue) -> Vec<Found> {
    let Some(JsonValue::Array(hits)) = v.get::<std::collections::HashMap<String, JsonValue>>().and_then(|m| m.get("hits")) else { return vec![] };
    let mut all: Vec<Found> = vec![];
    for h in hits.iter().take(60) {
        let (Some(id), Some(name)) = (text(h, "app_id"), text(h, "name")) else { continue };
        let program = text(h, "type").is_none_or(|t| t.starts_with("desktop") || t == "console-application");
        if program && valid(&id) && !name.is_empty() && !all.iter().any(|a| a.id == id) {
            let checked = h.get::<std::collections::HashMap<String, JsonValue>>().and_then(|m| m.get("verification_verified")?.get::<bool>().copied()).unwrap_or(false);
            all.push(Found { id, name, about: text(h, "summary").unwrap_or_default(), checked });
        }
        if all.len() == 24 {
            break;
        }
    }
    all
}

/// MB on the disk, with the shared parts that are still missing.
pub fn size(id: &str) -> Option<u32> {
    let v = curl(&[&format!("https://flathub.org/api/v2/summary/{}", Some(id).filter(|i| valid(i))?)])?;
    let map = v.get::<std::collections::HashMap<String, JsonValue>>()?;
    let mut bytes = *map.get("installed_size")?.get::<f64>()?;
    if let Some(m) = map.get("metadata") {
        let runtime = text(m, "runtime").unwrap_or_default();
        if !runtime.is_empty() && !folder().join("runtime").join(&runtime).exists() {
            bytes += m.get::<std::collections::HashMap<String, JsonValue>>().and_then(|m| m.get("runtimeInstalledSize")?.get::<f64>().copied()).unwrap_or(0.0);
        }
    }
    Some((bytes / 1e6).ceil() as u32)
}

/// How far `flatpak` is: "Installing 2/5… ███ 40%" is 28 of 100.
fn percent(line: &str) -> Option<u32> {
    let l = line.strip_prefix("Installing ").or(line.strip_prefix("Updating "))?;
    let (n, rest) = l.split_once('/')?;
    let all: u32 = rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()?;
    let part: u32 = l.split_whitespace().filter_map(|w| w.strip_suffix('%')).next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let n: u32 = n.parse().ok()?;
    (n > 0 && all >= n).then(|| ((n - 1) * 100 + part.min(100)) / all)
}

fn flatpak(args: &[&str]) -> Command {
    let mut c = Command::new("flatpak");
    c.args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// Returns when it is finished; `tell` hears the percent.
pub fn change(id: &str, add: bool, tell: impl Fn(u32)) -> State {
    if !valid(id) {
        return State::Failed(String::new());
    }
    let failed = || State::Failed(if curl(&["https://flathub.org/api/v2/summary/org.gnome.Calculator"]).is_none() { "internet".into() } else { String::new() });
    if !add {
        let ok = flatpak(&["uninstall", "--user", "-y", "--noninteractive", id]).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
        // shared parts nothing needs any more
        let _ = flatpak(&["uninstall", "--user", "-y", "--noninteractive", "--unused"]).stdout(Stdio::null()).status();
        return if ok { State::Done } else { State::Failed(String::new()) };
    }
    if !Path::new("/usr/bin/flatpak").exists() {
        match modules::change("flathub", true) {
            State::Done => {}
            s => return s,
        }
    }
    tell(5);
    let lang = crate::config::Config::load().language;
    let _ = flatpak(&["config", "--user", "--set", "languages", &if lang == "en" { lang } else { format!("en;{lang}") }]).stdout(Stdio::null()).status();
    if !flatpak(&["remote-add", "--user", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"]).stdout(Stdio::null()).status().is_ok_and(|s| s.success()) {
        return failed();
    }
    let Ok(mut c) = flatpak(&["install", "--user", "-y", "flathub", id]).stdout(Stdio::piped()).spawn() else { return State::Failed(String::new()) };
    if let Some(mut out) = c.stdout.take() {
        let (mut line, mut b) = (vec![], [0u8; 512]);
        while let Some(n) = out.read(&mut b).ok().filter(|n| *n > 0) {
            for c in &b[..n] {
                if matches!(c, b'\r' | b'\n') {
                    if let Some(p) = percent(&String::from_utf8_lossy(&line)) {
                        tell(5 + p * 95 / 100);
                    }
                    line.clear();
                } else if line.len() < 4096 {
                    line.push(*c);
                }
            }
        }
    }
    if c.wait().is_ok_and(|s| s.success()) && here(id) { State::Done } else { failed() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_of_apps() {
        assert!(valid("com.spotify.Client") && valid("io.github.a_b.C-d"));
        for bad in ["", "a.b", "com..x", "com.x.--y", "com.x/y.z", "a.b.c;d", "a.b.c d", "../../a.b.c"] {
            assert!(!valid(bad), "{bad}");
        }
    }
    #[test]
    fn how_far() {
        assert_eq!(percent("Installing 2/5… ████  40%  3.1 MB/s"), Some(28));
        assert_eq!((percent("Installing 1/1…"), percent("Installing 1/1… █ 100%")), (Some(0), Some(100)));
        assert_eq!((percent("Installation complete."), percent("Installing 3/2 50%"), percent("")), (None, None, None));
    }
    #[test]
    fn answers() {
        let t = r#"{"hits":[{"name":"Spotify","summary":"Music\nonline","app_id":"com.spotify.Client","type":"desktop-application","verification_verified":false},
            {"name":"Bad","app_id":"--user"},{"name":"Add-on","app_id":"a.b.c","type":"addon"},{"name":3}]}"#;
        assert_eq!(read(&t.parse().unwrap()), [Found { id: "com.spotify.Client".into(), name: "Spotify".into(), about: "Music online".into(), checked: false }]);
        assert!(read(&"[]".parse().unwrap()).is_empty());
    }
    /// Needs flatpak and the internet: HOME=FOLDER cargo test -- --ignored flathub
    #[test]
    #[ignore]
    fn comes_and_goes() {
        let id = "org.gnome.Mahjongg";
        assert!(search("mahjongg").unwrap().iter().any(|f| f.id == id) && size(id).unwrap() > 1);
        change(id, false, |_| {});
        let last = std::cell::Cell::new(0);
        assert_eq!(change(id, true, |p| { assert!(p >= last.get() && p <= 100, "{p}"); last.set(p) }), State::Done);
        assert!(last.get() == 100 && here(id) && installed("en").iter().any(|f| f.name == "Mahjongg"), "{:?}", installed("en"));
        let a = crate::apps::find(id, "en").unwrap();
        assert!(a.exec.iter().all(|x| !x.starts_with('@')) && crate::apps::icon_png(&a.icon).is_some(), "{a:?}");
        assert_eq!(change(id, false, |_| {}), State::Done);
        assert!(!here(id));
        assert!(matches!(change("com.example.Nothing", true, |_| {}), State::Failed(_)));
    }
}
