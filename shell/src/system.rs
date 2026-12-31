//! Reads battery, Wi-Fi, memory and time from the kernel. The root folder can be changed for tests.
use std::{collections::HashMap, fs, path::Path};

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Battery {
    pub percent: u32,
    /// Plugged in
    pub charging: bool,
    /// Plugged in, and nothing left to charge
    pub full: bool,
}

pub fn battery(sys: &str) -> Option<Battery> {
    let dir = fs::read_dir(format!("{sys}/class/power_supply")).ok()?;
    // a mouse or controller also appears here, with the scope "Device"
    let mut found: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| read(p.join("type")).as_deref() == Some("Battery") && read(p.join("scope")).as_deref() != Some("Device"))
        .collect();
    found.sort();
    let p = found.first()?;
    let percent = read(p.join("capacity"))?.parse::<u32>().ok()?.min(100);
    let status = read(p.join("status")).unwrap_or_default();
    let full = matches!(status.as_str(), "Full" | "Not charging");
    Some(Battery { percent, charging: full || status == "Charging", full })
}

/// Minutes until the battery is empty, when the hardware tells its use.
/// Whether Bluetooth is on; nothing without it.
pub fn bluetooth(sys: &str) -> Option<bool> {
    let all = std::fs::read_dir(format!("{sys}/class/rfkill")).ok()?;
    let read = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default().trim().to_string();
    all.flatten().map(|e| e.path()).find(|p| read(p, "type") == "bluetooth").map(|p| read(&p, "state") == "1")
}

pub fn battery_minutes(sys: &str) -> Option<u32> {
    fs::read_dir(format!("{sys}/class/power_supply")).ok()?.flatten().map(|e| e.path()).find_map(|p| {
        let n = |f: &str| read(p.join(f))?.parse::<f64>().ok();
        let (left, rate) = n("energy_now").zip(n("power_now")).or(n("charge_now").zip(n("current_now")))?;
        let m = left / rate.abs() * 60.0;
        (rate.abs() > 1.0 && m < 6000.0 && read(p.join("status")).as_deref() == Some("Discharging")).then_some(m as u32)
    })
}

/// The screen's brightness control: name, value now, highest value.
pub fn light(sys: &str) -> Option<(String, u32, u32)> {
    // a PC can offer several; the kernel's documentation says which one to prefer
    let e = fs::read_dir(format!("{sys}/class/backlight")).ok()?.flatten().min_by_key(|e| {
        let kind = fs::read_to_string(e.path().join("type")).unwrap_or_default();
        (["firmware", "platform", "raw"].iter().position(|k| *k == kind.trim()).unwrap_or(3), e.file_name())
    })?;
    let n = |f: &str| read(e.path().join(f))?.parse::<u32>().ok();
    Some((e.file_name().to_string_lossy().into_owned(), n("brightness")?, n("max_brightness")?.max(1)))
}

/// Days in a month, and the weekday (0 is Sunday) of its first day. `month` counts from 0.
pub fn month(year: i32, month: usize) -> (u32, usize) {
    let leap = year % 4 == 0 && year % 100 != 0 || year % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month % 12];
    let y = if month < 2 { year - 1 } else { year };
    let first = (y + y / 4 - y / 100 + y / 400 + [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][month % 12] + 1) % 7;
    (days, first as usize)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Net {
    None,
    Cable,
    /// Signal, 0 to 3 arcs
    Wifi(u8),
    WifiOff,
}

pub fn net(sys: &str, proc: &str) -> Net {
    let (mut wifi, mut cable) = (None, false);
    for e in fs::read_dir(format!("{sys}/class/net")).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let up = read(p.join("operstate")).as_deref() == Some("up");
        if p.join("wireless").exists() {
            wifi = Some(wifi.unwrap_or(None).or(up.then_some(name)));
        } else if p.join("device").exists() {
            cable |= up;
        }
    }
    match wifi {
        Some(Some(name)) => {
            let text = read(format!("{proc}/net/wireless")).unwrap_or_default();
            let dbm = text
                .lines()
                .find_map(|l| l.trim().strip_prefix(&format!("{name}:")).map(str::to_string))
                .and_then(|l| l.split_whitespace().nth(2)?.trim_end_matches('.').parse::<f32>().ok());
            Net::Wifi(match dbm {
                Some(d) if d < -80.0 => 0,
                Some(d) if d < -70.0 => 1,
                Some(d) if d < -60.0 => 2,
                _ => 3,
            })
        }
        _ if cable => Net::Cable,
        Some(None) => Net::WifiOff,
        None => Net::None,
    }
}

/// Memory that can still be used, in percent.
pub fn memory_free(proc: &str) -> Option<u32> {
    let t = read(format!("{proc}/meminfo"))?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse::<u64>().ok());
    Some((get("MemAvailable:")? * 100 / get("MemTotal:")?.max(1)) as u32)
}

/// Name of the program whose processes together hold the most private memory.
pub fn biggest_program(proc: &str) -> Option<String> {
    let mut sum: HashMap<String, u64> = HashMap::new();
    for e in fs::read_dir(proc).ok()?.flatten() {
        if !e.file_name().to_string_lossy().starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Some(t) = read(e.path().join("status")) else { continue };
        let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        if let (Some(n), Some(m)) = (get("Name:"), get("RssAnon:").and_then(|m| m.split(' ').next()?.parse::<u64>().ok())) {
            *sum.entry(n.to_string()).or_default() += m;
        }
    }
    let name = sum.into_iter().max_by_key(|x| x.1)?.0;
    let mut c = name.chars();
    Some(c.next()?.to_uppercase().chain(c).collect())
}

pub struct Now {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub day: u32,
    pub month: usize,
    pub weekday: usize,
    pub year: i32,
}

pub fn now() -> Now {
    local(time())
}

pub fn time() -> i64 {
    // SAFETY: a plain system call that returns the time.
    unsafe { libc::time(std::ptr::null_mut()) }
}

/// The other way round: a time of the day, some days after `day`.
pub fn seconds(day: &Now, after: usize, hour: u32, minute: u32) -> i64 {
    // SAFETY: the structure lives on this stack; mktime puts a day beyond the end of the month right.
    unsafe {
        let mut tm = std::mem::zeroed::<libc::tm>();
        (tm.tm_year, tm.tm_mon, tm.tm_mday) = (day.year - 1900, day.month as i32, day.day as i32 + after as i32);
        (tm.tm_hour, tm.tm_min, tm.tm_isdst) = (hour as i32, minute as i32, -1);
        libc::mktime(&mut tm)
    }
}

/// Seconds since 1970 as a date and time here.
pub fn local(t: i64) -> Now {
    // SAFETY: both structures live on this stack and localtime_r only fills in `tm`.
    let tm = unsafe {
        let mut tm = std::mem::zeroed::<libc::tm>();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    Now {
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        second: tm.tm_sec as u32,
        day: tm.tm_mday as u32,
        month: tm.tm_mon as usize,
        weekday: tm.tm_wday as usize,
        year: tm.tm_year + 1900,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Dir(String);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str, files: &[(&str, &str)]) -> Dir {
        let d = format!("{}/yurt-test-{}-{name}", std::env::temp_dir().display(), std::process::id());
        for (f, t) in files {
            let p = format!("{d}/{f}");
            fs::create_dir_all(Path::new(&p).parent().unwrap()).unwrap();
            fs::write(p, t).unwrap();
        }
        Dir(d)
    }
    #[test]
    fn battery_ignores_a_mouse() {
        let d = dir("bat", &[
            ("class/power_supply/AAA/type", "Battery\n"), ("class/power_supply/AAA/scope", "Device\n"), ("class/power_supply/AAA/capacity", "3\n"),
            ("class/power_supply/BAT0/type", "Battery\n"), ("class/power_supply/BAT0/capacity", "78\n"), ("class/power_supply/BAT0/status", "Discharging\n"),
        ]);
        assert_eq!(battery(&d.0), Some(Battery { percent: 78, charging: false, full: false }));
        assert_eq!(battery("/nonexistent"), None);
    }
    #[test]
    fn battery_time_and_light() {
        let d = dir("time", &[
            ("class/power_supply/BAT0/energy_now", "30000000\n"), ("class/power_supply/BAT0/power_now", "15000000\n"), ("class/power_supply/BAT0/status", "Discharging\n"),
            ("class/backlight/x/brightness", "7\n"), ("class/backlight/x/max_brightness", "7\n"),
        ]);
        assert_eq!(battery_minutes(&d.0), Some(120));
        assert_eq!(light(&d.0), Some(("x".into(), 7, 7)));
        assert_eq!(light("/nonexistent"), None);
    }
    #[test]
    fn calendar() {
        assert_eq!(month(2026, 11), (31, 2)); // 1 December 2026 is a Tuesday
        assert_eq!(month(2028, 1), (29, 2));
        assert_eq!(month(2027, 0), (31, 5));
    }
    #[test]
    fn network_states() {
        let d = dir("net", &[
            ("class/net/wlan0/operstate", "up\n"), ("class/net/wlan0/wireless/x", ""), ("class/net/lo/operstate", "unknown\n"),
            ("net/wireless", "Inter-| sta-|   Quality\n face | tus | link level noise\n wlan0: 0000   45.  -65.  -256        0\n"),
        ]);
        assert_eq!(net(&d.0, &d.0), Net::Wifi(2));
        fs::write(format!("{}/class/net/wlan0/operstate", d.0), "down").unwrap();
        assert_eq!(net(&d.0, &d.0), Net::WifiOff);
        assert_eq!(net("/nonexistent", ""), Net::None);
    }
    #[test]
    fn memory() {
        let d = dir("mem", &[
            ("meminfo", "MemTotal:  4000 kB\nMemFree: 1 kB\nMemAvailable:  300 kB\n"),
            ("1/status", "Name:\tchrome\nRssAnon:\t   60 kB\n"), ("2/status", "Name:\tchrome\nRssAnon:\t   60 kB\n"), ("3/status", "Name:\tfoot\nRssAnon:\t 100 kB\n"), ("4/status", "Name:\tkthreadd\n"),
        ]);
        assert_eq!(memory_free(&d.0), Some(7));
        assert_eq!(biggest_program(&d.0).as_deref(), Some("Chrome"));
    }
}
