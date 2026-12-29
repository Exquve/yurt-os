//! What `yurt-update` knows, for Settings. Only an installed system has updates.
use std::{fs, path::Path, process::{Command, Stdio}};

const KNOWN: &str = "/var/lib/yurt/update";

#[derive(Clone, Default, PartialEq)]
pub struct Updates {
    pub automatic: bool,
    /// Percent, while it works
    pub busy: Option<u32>,
    pub waiting: usize,
    pub checked: bool,
    pub restart: bool,
    /// The last update did not start and was taken back
    pub back: bool,
    pub failed: Option<String>,
}

pub fn here() -> bool {
    Path::new("/etc/systemd/system/timers.target.wants/yurt-update.timer").exists()
}

pub fn read() -> Updates {
    let (at, text) = (|n: &str| Path::new(KNOWN).join(n), |n: &str| fs::read_to_string(Path::new(KNOWN).join(n)).ok());
    Updates {
        automatic: !at("off").exists(),
        busy: fs::read_to_string("/run/yurt/update").ok().map(|t| t.trim().parse().unwrap_or(1)),
        waiting: text("waiting").map_or(0, |t| t.lines().count()),
        checked: at("checked").exists(),
        restart: at("restart").exists(),
        back: at("back").exists(),
        failed: text("failed").map(|t| t.trim().to_string()),
    }
}

/// `check`, `run`, `auto-on` or `auto-off`; returns when it is finished.
pub fn ask(what: &str) -> bool {
    Command::new("systemctl").args(["start", "--no-ask-password", &format!("yurt-update@{what}.service")]).stdin(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
