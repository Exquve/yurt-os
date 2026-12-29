//! Finds installed apps, their names, icons and commands.
use std::{fs, path::PathBuf, process::Command};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    pub icon: String,
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut v = vec![PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")))];
    v.extend(std::env::var("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into()).split(':').map(PathBuf::from));
    v
}

/// Splits a command as the desktop entry rules say: quotes count, %u and similar places are left out.
fn split(exec: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '\\' if quoted => cur.extend(it.next()),
            '%' if !quoted => {
                if it.next() == Some('%') {
                    cur.push('%');
                }
            }
            ' ' if !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse(id: &str, text: &str, lang: &str) -> Option<App> {
    let main = text.split("\n[").find(|p| p.trim_start_matches('[').starts_with("Desktop Entry]"))?;
    let get = |k: &str| main.lines().find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('=')).map(str::trim);
    if get("Hidden") == Some("true") {
        return None;
    }
    let exec = split(get("Exec")?);
    (!exec.is_empty()).then(|| App {
        id: id.into(),
        name: get(&format!("Name[{lang}]")).or(get("Name")).unwrap_or(id).into(),
        exec,
        icon: get("Icon").unwrap_or(id).into(),
    })
}

/// `id` is a window's app id. Some apps use other capital letters or their window class.
pub fn find(id: &str, lang: &str) -> Option<App> {
    if id.is_empty() || id.contains('/') {
        return None;
    }
    for d in data_dirs() {
        let dir = d.join("applications");
        for n in [id.to_string(), id.to_lowercase()] {
            if let Some(a) = fs::read_to_string(dir.join(format!("{n}.desktop"))).ok().and_then(|t| parse(id, &t, lang)) {
                return Some(a);
            }
        }
    }
    None
}

pub fn icon_png(name: &str) -> Option<Vec<u8>> {
    if name.starts_with('/') {
        return fs::read(name).ok().filter(|_| name.ends_with(".png"));
    }
    if name.contains('/') {
        return None;
    }
    for d in data_dirs() {
        for s in [128, 96, 64, 256, 48] {
            if let Ok(b) = fs::read(d.join(format!("icons/hicolor/{s}x{s}/apps/{name}.png"))) {
                return Some(b);
            }
        }
        if let Ok(b) = fs::read(d.join(format!("pixmaps/{name}.png"))) {
            return Some(b);
        }
    }
    None
}

/// Starts a program that keeps running when the shell is restarted.
pub fn start(cmd: &[String]) {
    use std::os::unix::process::CommandExt;
    let Some((p, args)) = cmd.split_first() else { return };
    let mut c = Command::new(p);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // SAFETY: only calls that are safe between fork and exec.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            // leave a second time, so the shell never has to collect it
            match libc::fork() {
                0 => Ok(()),
                -1 => Err(std::io::Error::last_os_error()),
                _ => libc::_exit(0),
            }
        });
    }
    match c.spawn() {
        Ok(mut child) => drop(child.wait()),
        Err(e) => eprintln!("could not start {p}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_entry() {
        let t = "[Desktop Entry]\nName=Files\nName[tr]=Dosyalar\nExec=\"/opt/my app/run\" --new %U\nIcon=files\n[Desktop Action x]\nExec=other\n";
        let a = parse("files", t, "tr").unwrap();
        assert_eq!((a.name.as_str(), a.icon.as_str()), ("Dosyalar", "files"));
        assert_eq!(a.exec, ["/opt/my app/run", "--new"]);
        assert_eq!(parse("files", t, "en").unwrap().name, "Files");
        assert!(parse("x", "[Desktop Entry]\nHidden=true\nExec=a", "en").is_none());
        assert!(parse("x", "", "en").is_none());
        assert_eq!(split("a 100%% \"\""), ["a", "100%", ""]);
    }
    #[test]
    fn no_paths_as_ids() {
        assert!(find("../../etc/passwd", "en").is_none());
        assert!(icon_png("../x").is_none());
    }
}
