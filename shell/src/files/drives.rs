//! USB drives and other partitions: finding them, and asking udisks to open or remove them.
use std::{collections::HashMap, ffi::OsString, fs, os::unix::ffi::OsStringExt, path::PathBuf, process::{Command, Stdio}};

#[derive(Clone, PartialEq, Debug)]
pub struct Drive {
    /// Such as /dev/sdb1
    pub dev: String,
    pub name: String,
    pub at: Option<PathBuf>,
}

fn read(p: String) -> String {
    fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

/// "\040" and "\x20" stand for a space in the kernel's and udev's lists.
fn plain(t: &str) -> OsString {
    let b = t.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let code = (b[i] == b'\\').then(|| match b.get(i + 1)? {
            b'x' => u8::from_str_radix(t.get(i + 2..i + 4)?, 16).ok(),
            _ => u8::from_str_radix(t.get(i + 1..i + 4)?, 8).ok(),
        }).flatten();
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    OsString::from_vec(out)
}

fn mounts(text: &str) -> HashMap<String, PathBuf> {
    text.lines()
        .rev()
        .filter_map(|l| {
            let mut f = l.split(' ');
            Some((f.next().filter(|d| d.starts_with("/dev/"))?.to_string(), plain(f.next()?).into()))
        })
        .collect()
}

/// Partitions the user can plug in and out. Drives inside the computer are left alone.
pub fn list() -> Vec<Drive> {
    let at = mounts(&read("/proc/self/mounts".into()));
    let labels: HashMap<PathBuf, String> = fs::read_dir("/dev/disk/by-label").into_iter().flatten().flatten()
        .filter_map(|e| Some((fs::canonicalize(e.path()).ok()?, plain(e.file_name().to_str()?).to_string_lossy().into_owned())))
        .collect();
    let system = ["/", "/boot", "/boot/efi", "[SWAP]"];
    let root = at.iter().find(|m| m.1.to_str() == Some("/")).map(|m| m.0.clone()).unwrap_or_default();
    let mut out = vec![];
    for d in fs::read_dir("/sys/block").into_iter().flatten().flatten() {
        let name = d.file_name().to_string_lossy().into_owned();
        let usb = fs::read_link(d.path()).is_ok_and(|l| l.to_string_lossy().contains("/usb"));
        // the drive this system runs from is not one to pull out
        if !(usb || read(format!("/sys/block/{name}/removable")) == "1" && !name.starts_with("sr") && !name.starts_with("fd")) || root.starts_with(&format!("/dev/{name}")) || read(format!("/sys/block/{name}/size")) == "0" {
            continue;
        }
        let mut parts: Vec<String> = fs::read_dir(d.path()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|p| p.starts_with(&name)).collect();
        parts.sort();
        if parts.is_empty() {
            parts.push(name.clone());
        }
        let model = read(format!("/sys/block/{name}/device/model"));
        for p in parts {
            let dev = format!("/dev/{p}");
            let place = at.get(&dev).cloned();
            if place.as_ref().and_then(|p| p.to_str()).is_some_and(|p| system.contains(&p)) {
                continue;
            }
            let label = labels.get(&PathBuf::from(&dev)).cloned().filter(|l| !l.is_empty());
            out.push(Drive { name: label.unwrap_or(if model.is_empty() { p } else { model.clone() }), dev, at: place });
        }
    }
    out.sort_by(|a, b| a.dev.cmp(&b.dev));
    out
}

fn udisks(a: &[&str]) -> Result<String, String> {
    let o = Command::new("udisksctl").args(a).arg("--no-user-interaction").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let t = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if o.status.success() { Ok(t(&o.stdout)) } else { Err(t(&o.stderr)) }
}

/// Opens a drive and says where its files are.
pub fn open(dev: &str) -> Result<PathBuf, String> {
    let said = udisks(&["mount", "-b", dev])?;
    mounts(&read("/proc/self/mounts".into())).remove(dev).ok_or(said)
}

/// Writes everything and lets go of the drive. Fails when a program still uses it.
pub fn eject(d: &Drive) -> Result<(), String> {
    udisks(&["unmount", "-b", &d.dev])?;
    // the drive stays plugged in when another of its parts is still open: that is no error
    let _ = udisks(&["power-off", "-b", &d.dev]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mount_list() {
        let m = mounts("/dev/sda2 / ext4 rw 0 0\nproc /proc proc rw 0 0\n/dev/sdb1 /media/a/USB\\040bellek vfat rw 0 0\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m["/dev/sdb1"], PathBuf::from("/media/a/USB bellek"));
        assert_eq!(plain("a\\x20b\\"), "a b\\");
    }
}
