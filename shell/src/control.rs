//! `yurt-shell volume up` and similar commands, started by the keyboard's keys. The slow work
//! happens here, then the running shell is told the new value, so its motion never waits.
use std::{fs, os::unix::net::UnixDatagram, process::Command};

pub fn socket_path() -> String {
    format!("{}/yurt-shell.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()))
}

fn tell(msg: &str) {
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

fn volume(what: &str) -> Result<(), String> {
    let run = |a: &[&str]| Command::new("wpctl").args(a).stderr(std::process::Stdio::null()).output().map_err(|e| format!("wpctl: {e}"));
    match what {
        "up" | "down" => {
            run(&["set-mute", SINK, "0"])?;
            run(&["set-volume", "-l", "1.0", SINK, if what == "up" { "5%+" } else { "5%-" }])?;
        }
        "mute" => drop(run(&["set-mute", SINK, "toggle"])?),
        "read" => {}
        _ => return Err("volume up, down, mute or read".into()),
    }
    let out = run(&["get-volume", SINK])?;
    let (n, muted) = parse_volume(&String::from_utf8_lossy(&out.stdout)).ok_or("no sound output")?;
    tell(&format!("volume {n} {} {}", muted as u8, (what != "read") as u8));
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

fn light(what: &str) -> Result<(), String> {
    let up = match what {
        "up" => true,
        "down" => false,
        _ => return Err("light up or down".into()),
    };
    let dir = fs::read_dir("/sys/class/backlight").ok().and_then(|mut d| d.next()).and_then(|e| e.ok()).ok_or("no screen brightness control")?;
    let get = |f: &str| fs::read_to_string(dir.path().join(f)).ok().and_then(|s| s.trim().parse::<u32>().ok()).ok_or("cannot read brightness");
    let (percent, raw) = next_light(get("brightness")?, get("max_brightness")?, up);
    // the session service may do this without administrator rights
    let ok = Command::new("busctl")
        .args(["call", "org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", "SetBrightness", "ssu", "backlight"])
        .arg(dir.file_name())
        .arg(raw.to_string())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("could not change the brightness".into());
    }
    tell(&format!("light {percent}"));
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["volume", w] => volume(w),
        ["light", w] => light(w),
        _ => Err("Usage: yurt-shell [volume up|down|mute|read] [light up|down]".into()),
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
