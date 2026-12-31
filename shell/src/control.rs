//! `yurt-shell volume up` and similar commands, started by the keyboard's keys. The slow work
//! happens here, then the running shell is told the new value, so its motion never waits.
use std::{os::unix::net::UnixDatagram, process::Command};

pub fn socket_path() -> String {
    format!("{}/yurt-shell.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()))
}

pub fn tell(msg: &str) {
    if let Ok(s) = UnixDatagram::unbound() {
        let _ = s.set_nonblocking(true);
        let _ = s.send_to(msg.as_bytes(), socket_path());
    }
}

const SINK: &str = "@DEFAULT_AUDIO_SINK@";

/// "Volume: 0.40 [MUTED]" to 40 and true
pub fn parse_volume(s: &str) -> Option<(u32, bool)> {
    let v: f32 = s.trim().strip_prefix("Volume:")?.split_whitespace().next()?.parse().ok()?;
    Some(((v * 100.0).round().clamp(0.0, 100.0) as u32, s.contains("[MUTED]")))
}

fn volume(what: &str, value: Option<u32>) -> Result<(), String> {
    let run = |a: &[&str]| Command::new("wpctl").args(a).stderr(std::process::Stdio::null()).output().map_err(|e| format!("wpctl: {e}"));
    match what {
        "up" | "down" => {
            run(&["set-mute", SINK, "0"])?;
            run(&["set-volume", "-l", "1.0", SINK, if what == "up" { "5%+" } else { "5%-" }])?;
        }
        "set" => {
            run(&["set-volume", SINK, &format!("{}%", value.ok_or("volume set 0-100")?.min(100))])?;
            run(&["set-mute", SINK, if value == Some(0) { "1" } else { "0" }])?;
        }
        "mute" => drop(run(&["set-mute", SINK, "toggle"])?),
        "read" => {}
        _ => return Err("volume up, down, mute, read or set".into()),
    }
    let out = run(&["get-volume", SINK])?;
    let (n, muted) = parse_volume(&String::from_utf8_lossy(&out.stdout)).ok_or("no sound output")?;
    tell(&format!("volume {n} {} {}", muted as u8, !matches!(what, "read" | "set") as u8));
    Ok(())
}

/// How loud one app is, for all it plays.
fn app_volume(id: &str, what: &str) -> Result<(), String> {
    let step = match what { "up" => "5%+", "down" => "5%-", _ => return Err("volume app APP up or down".into()) };
    let mut now = None;
    for n in crate::sleep::sounds(id).iter().map(u32::to_string) {
        let _ = Command::new("wpctl").args(["set-volume", "-l", "1.0", &n, step]).status();
        let o = Command::new("wpctl").args(["get-volume", &n]).output().map_err(|e| format!("wpctl: {e}"))?;
        now = now.max(parse_volume(&String::from_utf8_lossy(&o.stdout)));
    }
    let (n, _) = now.ok_or("this app plays nothing")?;
    tell(&format!("app-volume {n} {id}"));
    Ok(())
}

/// The next step on a scale of 5, never fully dark: percent and the screen's own value.
/// Always moves by at least one of the screen's steps, some screens have only a few.
pub fn next_light(now: u32, max: u32, up: bool) -> (u32, u32) {
    let max = max.max(1);
    let p = (now as f32 * 100.0 / max as f32).round() as i32;
    let want = if up { (p / 5 + 1) * 5 } else { ((p + 4) / 5 - 1) * 5 }.clamp(1, 100) as f32;
    let raw = (want * max as f32 / 100.0).round() as u32;
    let raw = if up { raw.max(now + 1) } else { raw.min(now.saturating_sub(1)) }.clamp(1, max);
    ((raw as f32 * 100.0 / max as f32).round() as u32, raw)
}

/// The system asks for administrator rights when polkit is not installed.
fn power(what: &str) -> Result<(), String> {
    let run = |c: &str, a: &[&str]| Command::new(c).args(a).status().is_ok_and(|s| s.success());
    (run("systemctl", &[what]) || run("sudo", &["-n", "systemctl", what])).then_some(()).ok_or("not allowed".into())
}

fn light(what: &str, value: Option<u32>) -> Result<(), String> {
    let (name, now, max) = crate::system::light("/sys").ok_or("no screen brightness control")?;
    let (percent, raw) = match (what, value) {
        ("up", _) => next_light(now, max, true),
        ("down", _) => next_light(now, max, false),
        ("set", Some(v)) => (v, (v as f32 * max as f32 / 100.0).round().clamp(1.0, max as f32) as u32),
        _ => return Err("light up, down or set 1-100".into()),
    };
    // the session service may do this without administrator rights
    let ok = Command::new("busctl")
        .args(["call", "org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", "SetBrightness", "ssu", "backlight"])
        .args([name, raw.to_string()])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("could not change the brightness".into());
    }
    tell(&format!("light {percent} {}", (what != "set") as u8));
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["volume", "app", id, w] => app_volume(id, w),
        ["volume", w] => volume(w, None),
        ["light", w] => light(w, None),
        ["volume", w, n] => volume(w, n.parse().ok()),
        ["light", w, n] => light(w, n.parse().ok()),
        ["open", w] => {
            tell(&format!("open {w}"));
            Ok(())
        }
        ["tasks"] => crate::window::run(crate::tasks::Tasks::new),
        ["install"] => crate::window::run(crate::install::Install::new),
        ["store"] => crate::window::run(crate::store::Store::new),
        ["settings", ref page @ ..] => {
            let (at, app) = (page.first().copied().unwrap_or_default().to_string(), page.get(1).map(|a| a.to_string()));
            crate::window::run(|w, l| crate::settings::Settings::new(w, l, &at, app))
        }
        ["files", ref to @ ..] => {
            let to = to.first().map(std::path::PathBuf::from);
            crate::window::run(|w, l| crate::files::Files::new(w, l, to))
        }
        ["phone"] => crate::window::run(crate::phone::Phone::new),
        ["share"] => crate::share::ask(),
        ["text", ..] => {
            let file = args.get(1).map(std::path::PathBuf::from);
            crate::window::run(|w, l| crate::text::Text::new(w, l, file))
        }
        ["view", ..] => crate::view::show(args.get(1)),
        ["wallpaper"] => crate::wallpaper::show(),
        ["start", id] => {
            crate::sleep::start(&crate::apps::find(id, "en").ok_or(format!("no app named {id}"))?, None);
            Ok(())
        }
        ["remove", id] => crate::storage::remove_all(id, false),
        ["remove", id, "stop"] => crate::storage::remove_all(id, true),
        ["screenshot"] => crate::modules::screenshot(false),
        ["screenshot", "area"] => crate::modules::screenshot(true),
        ["wake"] => {
            crate::sleep::wake_all();
            Ok(())
        }
        ["awake"] => {
            crate::modules::full_speed(false);
            crate::sleep::wake_all();
            Ok(())
        }
        ["lock"] => crate::lock::run(),
        ["lock-screen"] => crate::lock::screen(),
        ["power", "off"] => power("poweroff"),
        // the screen is locked before the computer sleeps, see yurt-lock
        ["power", "sleep"] => power("suspend"),
        ["power", "restart"] => power("reboot"),
        _ => Err("Usage: yurt-shell [volume up|down|mute|read|set N|app APP up|down] [light up|down|set N] [open menu|control|day] [power off|restart|sleep] [lock] [tasks|settings [PAGE|storage [APP]]|phone|install|store|files [folder]|view FILE|text [FILE]] [wallpaper] [screenshot [area]] [start APP] [remove APP [stop]] [awake]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volume_text() {
        assert_eq!(parse_volume("Volume: 0.40 [MUTED]\n"), Some((40, true)));
        assert_eq!(parse_volume("Volume: 1.00\n"), Some((100, false)));
        assert_eq!(parse_volume(""), None);
    }
    #[test]
    fn light_steps() {
        assert_eq!(next_light(4882, 4882, true).0, 100);
        assert_eq!(next_light(2441, 4882, true).0, 55);
        assert_eq!(next_light(2441, 4882, false).0, 45);
        assert_eq!(next_light(100, 4882, false).0, 1);
        assert_eq!((next_light(7, 7, false).1, next_light(6, 7, true).1, next_light(1, 7, false).1), (6, 7, 1));
    }
}
