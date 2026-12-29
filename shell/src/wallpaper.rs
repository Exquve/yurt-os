//! Starts swaybg with the picture or colour from the settings. One program shows it until the next change.
use crate::config::{Config, WALLPAPER};
use std::{os::unix::process::CommandExt, process::Command};

/// Never returns when it works: this process becomes the wallpaper.
pub fn show() -> Result<(), String> {
    let w = Config::load().wallpaper;
    let colour = w.len() == 7 && w.starts_with('#') && w[1..].chars().all(|c| c.is_ascii_hexdigit());
    let old = running();
    let mut c = Command::new("swaybg");
    if colour {
        c.args(["-c", &w]);
    } else {
        c.args(["-i", if std::path::Path::new(&w).is_file() { &w } else { WALLPAPER }, "-m", "fill"]);
    }
    // the old one leaves a little later, so the screen is never empty
    if !old.is_empty() {
        let list = old.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
        crate::apps::start(&["sh".into(), "-c".into(), format!("sleep 1; kill {list}")]);
    }
    Err(format!("swaybg: {}", c.exec()))
}

/// This user's swaybg processes on this desktop.
fn running() -> Vec<u32> {
    let mine = ["WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"].map(|k| format!("{k}={}", std::env::var(k).unwrap_or_default()));
    crate::tasks::pids()
        .filter(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.trim() == "swaybg"))
        .filter(|p| std::fs::read(format!("/proc/{p}/environ")).is_ok_and(|e| mine.iter().all(|m| e.split(|b| *b == 0).any(|v| v == m.as_bytes()))))
        .collect()
}
