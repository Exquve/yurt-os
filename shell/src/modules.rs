//! Optional parts of the system. `yurt-module`, run by systemd as root, adds and removes their packages.
use crate::config::pairs;
use std::{collections::HashMap, fs, path::Path, process::{Command, Stdio}};

const LIST: &str = "/usr/share/yurt/modules";
const APPS: &str = "/usr/share/yurt/apps";
const HAVE: &str = "/var/lib/yurt/modules";

#[derive(Clone, PartialEq, Debug)]
pub struct Module {
    pub id: String,
    pub name: String,
    pub about: String,
    /// The module it belongs into
    pub inside: Option<String>,
    /// Apps only: what kind of app
    pub group: String,
    /// Download and disk, in MB
    pub disk: u32,
    pub here: bool,
    /// Apps only: its name on Flathub, when it comes from there
    pub flathub: Option<String>,
    /// Apps only: where Flathub keeps its logo and pictures, and what starts it
    pub looks: Option<String>,
    pub opens: Option<String>,
    /// Whose work it is, and the licence
    pub credits: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Working(u32),
    Done,
    Failed(String),
}

pub fn here(id: &str) -> bool {
    Path::new(HAVE).join(id).exists()
}

fn parse(id: &str, text: &str, here: bool) -> Option<Module> {
    let p: HashMap<&str, &str> = pairs(text).collect();
    Some(Module {
        id: id.into(),
        name: p.get("name")?.to_string(),
        about: p.get("about").unwrap_or(&"").to_string(),
        inside: p.get("inside").map(|s| s.to_string()),
        group: p.get("group").unwrap_or(&"").to_string(),
        disk: p.get("disk").and_then(|d| d.parse().ok()).unwrap_or(0),
        here,
        flathub: p.get("flathub").map(|s| s.to_string()),
        looks: p.get("looks").or(p.get("flathub")).map(|s| s.to_string()),
        credits: p.get("credits").unwrap_or(&"").to_string(),
        opens: p.get("opens").or(p.get("flathub")).map(|s| s.to_string()),
    })
}

/// Is there a graphics card of this maker?
fn has_card(maker: &str) -> bool {
    let read = |p: std::path::PathBuf| fs::read_to_string(p).unwrap_or_default();
    fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten()
        .any(|d| read(d.path().join("class")).starts_with("0x03") && read(d.path().join("vendor")).trim() == format!("0x{maker}"))
}

/// All modules by name, each followed by those inside it.
pub fn all() -> Vec<Module> {
    let found = fs::read_dir(LIST).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_str()?.strip_suffix(".conf")?.to_string();
        let text = fs::read_to_string(e.path()).ok()?;
        let card = pairs(&text).find(|p| p.0 == "card").map(|p| p.1.to_string());
        (here(&id) || card.is_none_or(|c| has_card(&c))).then_some(())?;
        parse(&id, &text, here(&id))
    });
    sorted(found.collect())
}

/// The programs of "Get apps" by kind. One that came in another way counts too.
pub fn apps() -> Vec<Module> {
    let mut all: Vec<Module> = fs::read_dir(APPS).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_str()?.strip_suffix(".conf")?.to_string();
        let text = fs::read_to_string(e.path()).ok()?;
        if let Some(f) = pairs(&text).find(|p| p.0 == "flathub") {
            return parse(&id, &text, crate::flathub::here(f.1));
        }
        let first = pairs(&text).find(|p| p.0 == "packages")?.1.split(' ').next()?;
        let there = here(&id) || Path::new("/var/lib/dpkg/info").join(format!("{first}.list")).exists();
        parse(&id, &text, there)
    }).collect();
    let place = |m: &Module| ["Internet", "Work", "Pictures", "Music and video", "Games", "Tools"].iter().position(|g| *g == m.group);
    all.sort_by_key(|m| (place(m), m.name.to_lowercase()));
    all
}

fn sorted(mut v: Vec<Module>) -> Vec<Module> {
    v.sort_by(|a, b| a.name.cmp(&b.name));
    let (inner, outer): (Vec<_>, Vec<_>) = v.into_iter().partition(|m| m.inside.is_some());
    outer.into_iter().flat_map(|o| {
        let own: Vec<Module> = inner.iter().filter(|i| i.inside.as_ref() == Some(&o.id)).cloned().collect();
        std::iter::once(o).chain(own)
    }).collect()
}

/// What the helper last said, and about which module.
pub fn state() -> Option<(String, State)> {
    said(&fs::read_to_string("/run/yurt/module").ok()?)
}

fn said(t: &str) -> Option<(String, State)> {
    let mut w = t.split_whitespace();
    let (id, s) = (w.next()?.to_string(), w.next()?);
    Some((id, match s {
        "done" => State::Done,
        "failed" => State::Failed(w.next().unwrap_or_default().into()),
        n => State::Working(n.parse().ok()?),
    }))
}

/// Returns when it is finished.
pub fn change(id: &str, add: bool) -> State {
    ask(id, if add { "add" } else { "remove" })
}

/// Removes a Debian package that is neither in our lists nor a part of the system.
pub fn drop_package(name: &str) -> State {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+-.".contains(&b)) {
        return State::Failed(String::new());
    }
    ask(name, "drop")
}

fn ask(id: &str, what: &str) -> State {
    let unit = format!("yurt-module@{what}-{}.service", id.replace('+', "\\x2b"));
    let ok = Command::new("systemctl").args(["start", "--no-ask-password", &unit]).stdin(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    match state() {
        _ if ok => State::Done,
        Some((i, State::Failed(why))) if i == id => State::Failed(why),
        _ => State::Failed(String::new()),
    }
}

/// `yurt-shell screenshot [area]`: into Pictures/Screenshots, and ready to paste.
pub fn screenshot(area: bool) -> Result<(), String> {
    let lang = crate::lang::Lang::load_apps(&crate::config::Config::load().language);
    if !here("screenshots") {
        note(lang.t("Screenshots"), lang.t("Turn this on in Settings > Modules"), "yurt-settings");
        return Err("the module is not installed".into());
    }
    let run = |c: &str, a: &[&str]| Command::new(c).args(a).stderr(Stdio::null()).output().map_err(|e| format!("{c}: {e}"));
    let mut args = vec![];
    if area {
        let o = run("slurp", &["-b", "0f1e2280", "-c", "f4a76a", "-w", "2"])?;
        let place = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !o.status.success() || place.is_empty() {
            return Ok(()); // Esc
        }
        args.extend(["-g".to_string(), place]);
    }
    let home = std::env::var("HOME").map_err(|e| e.to_string())?;
    let base = ["Pictures", "Resimler"].iter().map(|d| format!("{home}/{d}")).find(|d| Path::new(d).is_dir()).unwrap_or(format!("{home}/Pictures"));
    let (n, dir) = (crate::system::now(), format!("{base}/Screenshots"));
    fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
    let stem = format!("{dir}/{}-{:02}-{:02} {:02}.{:02}", n.year, n.month + 1, n.day, n.hour, n.minute);
    let file = (1..1000).map(|i| if i == 1 { format!("{stem}.png") } else { format!("{stem} ({i}).png") }).find(|f| !Path::new(f).exists()).ok_or("too many pictures")?;
    args.push(file.clone());
    if !run("grim", &args.iter().map(String::as_str).collect::<Vec<_>>())?.status.success() {
        note(lang.t("Screenshots"), lang.t("The picture could not be saved"), "yurt-files");
        return Err("grim failed".into());
    }
    if let Ok(f) = fs::File::open(&file) {
        let _ = Command::new("wl-copy").args(["-t", "image/png"]).stdin(f).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    note(lang.t("Screenshot taken"), lang.t("In Pictures > Screenshots, and ready to paste"), "yurt-files");
    Ok(())
}

fn note(title: &str, body: &str, icon: &str) {
    let to = ["--user", "call", "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify", "susssasa{sv}i", "", "0"];
    let _ = Command::new("busctl").args(to).args([icon, title, body, "0", "0", "4000"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Full speed while a game runs, then back to what it was. Does nothing without the module.
pub fn full_speed(on: bool) {
    let keep = format!("{}/yurt-power", std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()));
    if !here("game") || (!on && !Path::new(&keep).exists()) {
        return;
    }
    std::thread::spawn(move || {
        let ask = |a: &[&str]| Command::new("busctl").arg(a[0]).args(["net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles", "ActiveProfile"]).args(&a[1..]).stderr(Stdio::null()).output().ok().filter(|o| o.status.success());
        if on {
            let Some(o) = ask(&["get-property"]) else { return };
            let now = String::from_utf8_lossy(&o.stdout).trim().trim_start_matches("s ").trim_matches('"').to_string();
            if now != "performance" && fs::write(&keep, &now).is_ok() && ask(&["set-property", "s", "performance"]).is_none() {
                let _ = fs::remove_file(&keep); // this processor has no such setting
            }
        } else if let Ok(old) = fs::read_to_string(&keep) {
            ask(&["set-property", "s", &old]);
            let _ = fs::remove_file(&keep);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inner_modules_follow() {
        let m = |id: &str, t: &str| parse(id, t, false).unwrap();
        let v = sorted(vec![m("pad", "name = Controller\ninside = game"), m("shot", "name = Screenshots\ndisk = 1"), m("game", "name = Game mode")]);
        assert_eq!(v.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["game", "pad", "shot"]);
        assert_eq!(v[2].disk, 1);
        assert!(parse("x", "about = no name", false).is_none());
    }
    #[test]
    fn helper_messages() {
        assert_eq!(said("game 42\n"), Some(("game".into(), State::Working(42))));
        assert_eq!(said("game done"), Some(("game".into(), State::Done)));
        assert_eq!(said("game failed internet"), Some(("game".into(), State::Failed("internet".into()))));
        assert_eq!((said(""), said("game what")), (None, None));
    }
}
