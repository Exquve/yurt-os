//! Game controllers: which ones are connected, their battery, and a look at the buttons that are pressed.
//! The kernel's own drivers run them; nothing of this is loaded while the page is closed.
use std::{collections::BTreeSet, fs, io::Read, os::unix::fs::OpenOptionsExt};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Controller {
    pub name: String,
    /// "js0"
    pub js: String,
    pub wireless: bool,
    pub battery: Option<u8>,
}

fn known(vendor: &str, product: &str) -> Option<&'static str> {
    Some(match (vendor, product) {
        ("054c", "0ce6") => "PS5 DualSense",
        ("054c", "0df2") => "PS5 DualSense Edge",
        ("054c", "05c4" | "09cc" | "0ba0") => "PS4 DualShock 4",
        ("054c", "0268") => "PS3 DualShock 3",
        ("045e", "028e" | "028f" | "0291" | "0719") => "Xbox 360",
        ("045e", "02d1" | "02dd" | "02e0" | "02ea" | "02fd" | "0b20") => "Xbox One",
        ("045e", "02e3" | "0b00" | "0b05" | "0b22") => "Xbox Elite",
        ("045e", "0b12" | "0b13") => "Xbox Series X|S",
        _ => return None,
    })
}

/// From /proc/bus/input/devices. A PlayStation controller is several devices; its motion sensor is not a controller.
fn parse(text: &str, battery: impl Fn(&str) -> Option<u8>) -> Vec<Controller> {
    text.split("\n\n").filter_map(|b| {
        let line = |k: &str| b.lines().find_map(|l| l.strip_prefix(k));
        let js = line("H: Handlers=")?.split_whitespace().find(|h| h.strip_prefix("js").is_some_and(|n| n.parse::<u32>().is_ok()))?;
        let name = line("N: Name=")?.trim_matches('"');
        if name.ends_with("Motion Sensors") || name.ends_with("Touchpad") {
            return None;
        }
        let id = |k: &str| line("I: ").and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix(k))).unwrap_or_default();
        Some(Controller {
            name: known(id("Vendor="), id("Product=")).unwrap_or(name).to_string(),
            js: js.into(),
            wireless: id("Bus=") == "0005",
            battery: line("U: Uniq=").filter(|u| !u.is_empty()).and_then(&battery),
        })
    }).collect()
}

pub fn all() -> Vec<Controller> {
    parse(&fs::read_to_string("/proc/bus/input/devices").unwrap_or_default(), |mac| {
        // the battery's name holds the address: ps-controller-battery-aa:bb:… or hid-aa:bb:…-battery
        let mac = mac.to_lowercase();
        let p = fs::read_dir("/sys/class/power_supply").ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase().contains(&mac))?.path();
        fs::read_to_string(p.join("capacity")).ok()?.trim().parse().ok()
    })
}

/// Follows the buttons of one controller while its page is open.
pub struct Test {
    pub js: String,
    file: Option<fs::File>,
    pub buttons: usize,
    pub down: BTreeSet<usize>,
    /// Left stick, right stick and the rest, from -1 to 1
    pub axes: Vec<f32>,
}

impl Test {
    pub fn new(js: &str) -> Test {
        let file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(format!("/dev/input/{js}")).ok();
        Test { js: js.into(), file, buttons: 0, down: BTreeSet::new(), axes: vec![] }
    }
    /// Reads what has arrived; true when something changed.
    pub fn read(&mut self) -> bool {
        let (mut b, mut new) = ([0u8; 8 * 64], false);
        while let Some(n) = self.file.as_mut().and_then(|f| f.read(&mut b).ok()).filter(|n| *n >= 8) {
            for e in b[..n].chunks_exact(8) {
                self.event(e);
                new = true;
            }
        }
        new
    }
    /// struct js_event: time, value, type (1 button, 2 axis, 0x80 the state at the start), number
    fn event(&mut self, e: &[u8]) {
        let (value, n) = (i16::from_le_bytes([e[4], e[5]]), e[7] as usize);
        match e[6] & 0x7f {
            1 => {
                self.buttons = self.buttons.max(n + 1);
                if value != 0 { self.down.insert(n) } else { self.down.remove(&n) };
            }
            2 => {
                if self.axes.len() <= n {
                    self.axes.resize(n + 1, 0.0);
                }
                self.axes[n] = value as f32 / 32767.0;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list() {
        let t = "I: Bus=0005 Vendor=054c Product=0ce6 Version=8100\nN: Name=\"DualSense Wireless Controller\"\nU: Uniq=a0:ab:51:00:00:01\nH: Handlers=event20 js0 \n\n\
                 I: Bus=0005 Vendor=054c Product=0ce6 Version=8100\nN: Name=\"DualSense Wireless Controller Motion Sensors\"\nU: Uniq=a0:ab:51:00:00:01\nH: Handlers=event21 js1 \n\n\
                 I: Bus=0003 Vendor=045e Product=0b12 Version=0101\nN: Name=\"Generic X-Box pad\"\nU: Uniq=\nH: Handlers=event22 js2 \n\n\
                 I: Bus=0011 Vendor=0001 Product=0001 Version=ab41\nN: Name=\"AT keyboard\"\nU: Uniq=\nH: Handlers=sysrq kbd leds event0 \n";
        let all = parse(t, |m| (m == "a0:ab:51:00:00:01").then_some(70));
        assert_eq!(all, [
            Controller { name: "PS5 DualSense".into(), js: "js0".into(), wireless: true, battery: Some(70) },
            Controller { name: "Xbox Series X|S".into(), js: "js2".into(), wireless: false, battery: None },
        ]);
    }
    #[test]
    fn buttons() {
        let mut t = Test { js: String::new(), file: None, buttons: 0, down: BTreeSet::new(), axes: vec![] };
        t.event(&[0, 0, 0, 0, 0, 0, 0x81, 12]);
        t.event(&[0, 0, 0, 0, 1, 0, 1, 3]);
        t.event(&[0, 0, 0, 0, 0x01, 0x80, 2, 1]);
        assert_eq!((t.buttons, t.down.contains(&3), t.axes[1]), (13, true, -1.0));
        t.event(&[0, 0, 0, 0, 0, 0, 1, 3]);
        assert!(t.down.is_empty());
    }
}
