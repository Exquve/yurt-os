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

/// What the page of an app shows.
#[derive(Default, PartialEq, Debug)]
pub struct Page {
    pub maker: String,
    pub version: String,
    /// Its code is open to everyone
    pub free: bool,
    /// Paragraphs; true for a point of a list
    pub about: Vec<(bool, String)>,
    /// Each picture in several sizes: width, height, address
    pub shots: Vec<Vec<(u32, u32, String)>>,
}

const LOOKS: &str = "https://dl.flathub.org/";
const FACTS: &str = "https://flathub.org/api/v2/";

/// Where a copy of something from Flathub is kept.
fn copy(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix(LOOKS).or(url.strip_prefix(FACTS))?;
    let name: String = rest.chars().map(|c| if c.is_ascii_alphanumeric() || "._-@".contains(c) { c } else { '_' }).collect();
    let name = &name[name.len().saturating_sub(200)..];
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(std::env::var("XDG_CACHE_HOME").unwrap_or(format!("{home}/.cache"))).join("yurt/store").join(format!("_{name}")))
}

fn young(p: &Path, days: u64) -> bool {
    std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < days * 86400))
}

/// Fetches what is missing or older than `days`, side by side. Old copies stay when Flathub cannot be reached.
fn fetch(urls: &[String], days: u64) {
    let want: Vec<(&String, PathBuf)> = urls.iter().filter_map(|u| Some((u, copy(u)?))).filter(|(_, p)| !young(p, days)).collect();
    let Some(dir) = want.first().and_then(|w| w.1.parent()) else { return };
    let _ = std::fs::create_dir_all(dir);
    let mine = std::process::id();
    let part = |p: &Path| p.with_file_name(format!("{}.{mine}.part", p.file_name().unwrap_or_default().to_string_lossy()));
    let mut c = Command::new("curl");
    c.args(["-sfZg", "--parallel-max", "6", "--proto", "=https", "--remove-on-error"]);
    for (i, (u, p)) in want.iter().enumerate() {
        if i > 0 {
            c.arg("--next").args(["-sfg", "--proto", "=https", "--remove-on-error"]);
        }
        c.args(["-m", "25", "--max-filesize", "12000000", "-o"]).arg(part(p)).arg(u);
    }
    let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    for (_, p) in &want {
        let _ = std::fs::rename(part(p), p);
    }
}

/// Copies nobody looked at for a month go.
pub fn tidy() {
    let Some(dir) = copy(LOOKS).and_then(|p| p.parent().map(Path::to_path_buf)) else { return };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| !young(&e.path(), 30)) {
        let _ = std::fs::remove_file(e.path());
    }
}

fn icon_url(id: &str) -> Option<String> {
    valid(id).then(|| format!("{LOOKS}media/icons/128x128/{id}.png"))
}
pub fn icons(ids: &[String]) {
    fetch(&ids.iter().filter_map(|i| icon_url(i)).collect::<Vec<_>>(), 21);
}
pub fn icon(id: &str) -> Option<Vec<u8>> {
    std::fs::read(copy(&icon_url(id)?)?).ok()
}

fn facts(path: &str, days: u64) -> Option<JsonValue> {
    let url = format!("{FACTS}{path}");
    fetch(std::slice::from_ref(&url), days);
    let file = copy(&url)?;
    std::fs::metadata(&file).ok().filter(|m| m.len() < 8_000_000)?;
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// What most people installed last month.
pub fn popular() -> Option<Vec<Found>> {
    Some(read(&facts("collection/popular?page=1&per_page=30", 1)?))
}

pub fn page(id: &str, lang: &str) -> Option<Page> {
    let lang = lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_').then_some(lang)?;
    Some(read_page(&facts(&format!("appstream/{}?locale={lang}", Some(id).filter(|i| valid(i))?), 3)?))
}

fn read_page(v: &JsonValue) -> Page {
    type Map = std::collections::HashMap<String, JsonValue>;
    let Some(m) = v.get::<Map>() else { return Page::default() };
    let list = |v: Option<&JsonValue>| v.and_then(|v| v.get::<Vec<JsonValue>>()).cloned().unwrap_or_default();
    let shots = list(m.get("screenshots")).iter().take(8).filter_map(|s| {
        let sizes: Vec<_> = list(s.get::<Map>()?.get("sizes")).iter().filter_map(|z| {
            let (w, h, src) = (text(z, "width")?.parse().ok()?, text(z, "height")?.parse().ok()?, z.get::<Map>()?.get("src")?.get::<String>()?.clone());
            (src.starts_with(LOOKS) && (1..10_000).contains(&w) && (1..10_000).contains(&h)).then_some((w, h, src))
        }).collect();
        (!sizes.is_empty()).then_some(sizes)
    }).collect();
    Page {
        maker: text(v, "developer_name").unwrap_or_default(),
        version: list(m.get("releases")).first().and_then(|r| text(r, "version")).unwrap_or_default(),
        free: m.get("is_free_license").and_then(|f| f.get::<bool>().copied()).unwrap_or(false),
        about: m.get("description").and_then(|d| d.get::<String>()).map(|d| plain(d)).unwrap_or_default(),
        shots,
    }
}

/// Paragraphs and list points of a description, without its marks.
fn plain(html: &str) -> Vec<(bool, String)> {
    let (mut out, mut cur, mut point) = (vec![], String::new(), false);
    let mut end = |cur: &mut String, point: bool| {
        let t = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        cur.clear();
        if !t.is_empty() && out.len() < 60 {
            out.push((point, t));
        }
    };
    let mut rest: String = html.chars().take(12_000).collect();
    while let Some(i) = rest.find(['<', '&']) {
        cur.push_str(&rest[..i]);
        let tail = rest[i..].to_string();
        let close = tail.find(if tail.starts_with('<') { '>' } else { ';' });
        let Some(n) = close.filter(|n| tail.starts_with('<') || *n < 9) else {
            cur.push_str(&tail[..1]);
            rest = tail[1..].into();
            continue;
        };
        let word = &tail[1..n];
        if tail.starts_with('<') {
            let name = word.trim_start_matches('/').split([' ', '/']).next().unwrap_or_default();
            if ["p", "ul", "ol", "li", "br"].contains(&name) {
                end(&mut cur, point);
                point = word == "li" || word.starts_with("li ");
            }
        } else {
            cur.push(match word {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                w => w.strip_prefix('#').and_then(|w| w.strip_prefix('x').map_or(w.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32).filter(|c| !c.is_control()).unwrap_or(' '),
            });
        }
        rest = tail[n + 1..].into();
    }
    cur.push_str(&rest);
    end(&mut cur, point);
    out
}

/// A picture of the page, fetched and made to fill or fit the size. See-through parts show `ground`.
pub fn shot(sizes: &[(u32, u32, String)], (w, h): (i32, i32), fill: bool, ground: crate::draw::Color) -> Option<crate::draw::Photo> {
    let need = |s: &(u32, u32, String)| {
        let (kw, kh) = (w as f32 / s.0 as f32, h as f32 / s.1 as f32);
        if fill { kw.max(kh) } else { kw.min(kh) }
    };
    // the smallest that need not grow by much, or the largest there is
    let best = sizes.iter().filter(|s| need(s) <= 1.15).min_by_key(|s| s.0 * s.1).or(sizes.iter().max_by_key(|s| s.0 * s.1))?;
    fetch(std::slice::from_ref(&best.2), 30);
    let full = crate::draw::Full::load(&copy(&best.2)?)?.on(ground);
    let (fw, fh) = full.size();
    let k = (w as f32 / fw as f32, h as f32 / fh as f32);
    if fill {
        let k = k.0.max(k.1);
        let (pw, ph) = (w as f32 / k / fw as f32, h as f32 / k / fh as f32);
        return Some(full.part([(1.0 - pw) / 2.0, 0.0, pw, ph], w, h));
    }
    let k = k.0.min(k.1);
    Some(full.part([0.0, 0.0, 1.0, 1.0], ((fw as f32 * k) as i32).max(1), ((fh as f32 * k) as i32).max(1)))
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
    #[test]
    fn descriptions() {
        let t = "<p>Fast &amp; <em>small</em>\n  app</p><ul><li>one</li><li>it&#39;s &#x15f;</li></ul>a < b & c";
        let want = [(false, "Fast & small app"), (true, "one"), (true, "it's ş"), (false, "a < b & c")];
        assert_eq!(plain(t), want.map(|(p, t)| (p, t.to_string())));
        assert!(plain("").is_empty() && plain("<p").len() == 1 && plain("x&ş;").len() == 1);
    }
    #[test]
    fn pages() {
        let t = r#"{"developer_name":"Me","is_free_license":true,"releases":[{"version":"1.2"}],"description":"<p>x</p>","screenshots":[
            {"sizes":[{"width":"224","height":"100","src":"https://dl.flathub.org/a.png"},{"width":"9","height":"9","src":"https://elsewhere.org/a.png"}]},{"sizes":[]},3]}"#;
        let p = read_page(&t.parse().unwrap());
        assert_eq!((p.maker.as_str(), p.version.as_str(), p.free, p.shots), ("Me", "1.2", true, vec![vec![(224, 100, "https://dl.flathub.org/a.png".to_string())]]));
        assert_eq!(read_page(&"[]".parse().unwrap()), Page::default());
        assert!(copy("https://elsewhere.org/x").is_none());
        let c = copy("https://dl.flathub.org/../../x/y").unwrap();
        assert_eq!(c.file_name().unwrap(), "_.._.._x_y");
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
