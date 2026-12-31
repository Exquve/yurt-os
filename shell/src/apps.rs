//! Finds installed apps, their names, icons and commands.
use std::{fs, path::{Path, PathBuf}, process::Command};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    pub icon: String,
    /// Shown in the menu
    pub listed: bool,
    /// Work in a terminal can wait silently for hours: it never sleeps
    pub terminal: bool,
    pub game: bool,
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut v = vec![PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")))];
    v.push(v[0].join("flatpak/exports/share"));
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
    let mut exec = split(get("Exec")?);
    // places for files in the commands of Flathub's apps, see `with_file`
    exec.retain(|a| !matches!(a.as_str(), "@@" | "@@u"));
    if get("Terminal") == Some("true") {
        exec.splice(0..0, ["foot".to_string(), "-e".to_string()]);
    }
    (!exec.is_empty()).then(|| App {
        id: id.into(),
        // "Foot" and "mpv" tell nobody what they are
        name: if matches!(id, "foot" | "org.codeberg.dnkl.foot") { "Terminal" } else if id == "mpv" { match lang { "tr" => "Oynatıcı", "es" => "Reproductor", "fr" => "Lecteur", "it" => "Lettore", _ => "Player" } } else { get(&format!("Name[{lang}]")).or(get("Name")).unwrap_or(id) }.into(),
        exec,
        icon: get("Icon").unwrap_or(id).into(),
        terminal: get("Terminal") == Some("true") || get("Categories").is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator")),
        game: get("Categories").is_some_and(|c| c.split(';').any(|c| c == "Game")),
        listed: get("NoDisplay") != Some("true") && get("OnlyShowIn").is_none_or(|o| o.split(';').any(|d| d == "Yurt")),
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

/// Lower case, without accents, so "muzik" finds "Müzik".
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            '\u{307}' => None,
            'ı' | 'í' | 'î' => Some('i'),
            'ş' => Some('s'),
            'ğ' => Some('g'),
            'ç' => Some('c'),
            'ö' | 'ó' | 'ô' => Some('o'),
            'ü' | 'ú' | 'û' => Some('u'),
            'á' | 'à' | 'â' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' => Some('e'),
            c => Some(c),
        })
        .collect()
}

/// Every app for the menu, by name. A file in the user's own folder replaces the system's.
pub fn all(lang: &str) -> Vec<App> {
    let mut found: Vec<App> = vec![];
    for d in data_dirs() {
        for e in fs::read_dir(d.join("applications")).into_iter().flatten().flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Some(id) = file.strip_suffix(".desktop") else { continue };
            if found.iter().any(|a| a.id == id) || id.ends_with("foot-server") || id.ends_with("footclient") {
                continue;
            }
            found.extend(fs::read_to_string(e.path()).ok().and_then(|t| parse(id, &t, lang)));
        }
    }
    found.retain(|a| a.listed);
    found.sort_by_cached_key(|a| fold(&a.name));
    found
}

/// Does this desktop entry start a program of that name? Some apps name their window after it.
fn starts(entry: &str, name: &str) -> bool {
    entry.lines().take_while(|l| !l.starts_with("[Desktop Action")).find_map(|l| l.strip_prefix("Exec=")).and_then(|e| split(e).into_iter().next()).is_some_and(|p| p.rsplit('/').next().is_some_and(|p| p.eq_ignore_ascii_case(name)))
}

/// The app a window belongs to: named like it, saying so with "StartupWMClass", or starting a program of that name.
pub fn of_window(id: &str) -> String {
    let dirs = data_dirs();
    if dirs.iter().any(|d| d.join(format!("applications/{id}.desktop")).is_file()) {
        return id.into();
    }
    let line = format!("startupwmclass={}", id.to_lowercase());
    let mut by_program = None;
    for e in dirs.iter().flat_map(|d| fs::read_dir(d.join("applications")).into_iter().flatten().flatten()) {
        let Some(name) = e.file_name().to_str().and_then(|n| n.strip_suffix(".desktop")).map(String::from) else { continue };
        let t = fs::read_to_string(e.path()).unwrap_or_default();
        if t.lines().any(|l| l.to_lowercase() == line) {
            return name;
        }
        if by_program.is_none() && starts(&t, id) {
            by_program = Some(name);
        }
    }
    by_program.unwrap_or(id.into())
}

/// Every app with the file types it opens, the user's choice first.
pub fn with_types(lang: &str) -> Vec<(App, String)> {
    let mut v: Vec<(App, String)> = all(lang)
        .into_iter()
        .filter_map(|a| {
            let t = data_dirs().iter().find_map(|d| fs::read_to_string(d.join(format!("applications/{}.desktop", a.id))).ok())?;
            let types = t.lines().find_map(|l| l.strip_prefix("MimeType="))?.to_string();
            Some((a, types))
        })
        .collect();
    // "image/png=viewer.desktop;" in our list comes before that, and one in the user's list before all
    let home = std::env::var("HOME").unwrap_or_default();
    let own = std::env::var("XDG_CONFIG_HOME").unwrap_or(format!("{home}/.config")) + "/mimeapps.list";
    let lists = ["/etc/xdg/mimeapps.list", &own].map(|f| fs::read_to_string(f).unwrap_or_default());
    for (kind, app) in lists.iter().flat_map(|l| crate::config::pairs(l)) {
        let id = app.split(';').next().unwrap_or_default().trim_end_matches(".desktop");
        if let Some(a) = v.iter().find(|a| a.0.id == id).map(|a| a.0.clone()) {
            v.insert(0, (a, kind.into()));
        }
    }
    v
}

/// Positions of the apps that fit the typed text, names that start with it first.
pub fn search(all: &[App], text: &str) -> Vec<usize> {
    let t = fold(text.trim());
    let mut hits: Vec<(usize, usize)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let n = fold(&a.name);
            let rank = if n.starts_with(&t) {
                0
            } else if n.split_whitespace().any(|w| w.starts_with(&t)) {
                1
            } else if n.contains(&t) || a.id.to_lowercase().contains(&t) {
                2
            } else {
                return None;
            };
            Some((rank, i))
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|h| h.1).collect()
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
        // apps from Flathub: often only a drawing outside, but always a picture inside
        if let Some(f) = d.to_str().and_then(|d| d.strip_suffix("/exports/share")) {
            for s in [128, 64] {
                if let Ok(b) = fs::read(format!("{f}/app/{name}/current/active/files/share/app-info/icons/flatpak/{s}x{s}/{name}.png")) {
                    return Some(b);
                }
            }
        }
    }
    None
}

/// The program file behind a command name.
pub fn program(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') {
        return fs::canonicalize(name).ok();
    }
    std::env::var("PATH").unwrap_or("/usr/local/bin:/usr/bin:/bin".into()).split(':').find_map(|d| fs::canonicalize(format!("{d}/{name}")).ok())
}

/// Large apps keep their programs in a folder of their own.
pub fn in_folder_of(program: &Path, exe: &Path) -> bool {
    let shared = |d: &Path| matches!(d.to_str(), Some("/usr/bin" | "/bin" | "/usr/local/bin" | "/usr/games" | "/usr/lib" | "/usr/sbin"));
    program.parent().is_some_and(|d| !shared(d) && exe.starts_with(d))
}

/// The command that opens a file or an address. An app from Flathub is only let near what is named this way.
pub fn with_file(a: &App, file: Option<String>) -> Vec<String> {
    let mut v = a.exec.clone();
    match file {
        Some(f) if a.exec[0].ends_with("/flatpak") => {
            // in its place before other arguments would be nicer, but these files end with it
            v.extend([if f.contains("://") { "@@u" } else { "@@" }.into(), f, "@@".into()]);
        }
        f => v.extend(f),
    }
    v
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
        let f = parse("a.b.c", "[Desktop Entry]\nExec=/usr/bin/flatpak run --file-forwarding a.b.c @@u %U @@", "en").unwrap();
        assert_eq!(f.exec, ["/usr/bin/flatpak", "run", "--file-forwarding", "a.b.c"]);
        assert_eq!(with_file(&f, Some("/x".into()))[4..], ["@@", "/x", "@@"]);
        assert_eq!(split("a 100%% \"\""), ["a", "100%", ""]);
    }
    #[test]
    fn window_of_a_program() {
        let t = "[Desktop Entry]\nName=Racer\nExec=/usr/games/etr %U\n[Desktop Action x]\nExec=other\n";
        assert!(starts(t, "etr") && starts(t, "ETR") && !starts(t, "other") && !starts(t, "racer"));
    }
    #[test]
    fn menu_search() {
        let app = |n: &str| parse(&n.to_lowercase(), &format!("[Desktop Entry]\nName={n}\nExec=a"), "en").unwrap();
        let all = [app("Müzik Çalar"), app("Google Chrome"), app("Çizim"), app("IRC")];
        assert_eq!(search(&all, "muz"), [0]);
        assert_eq!(search(&all, "chr"), [1]);
        assert_eq!(search(&all, "c"), [2, 0, 1, 3]);
        assert_eq!(search(&all, " "), [0, 1, 2, 3]);
        assert!(search(&all, "zzz").is_empty());
        assert!(!parse("a", "[Desktop Entry]\nExec=a\nNoDisplay=true", "en").unwrap().listed);
        assert_eq!(parse("a", "[Desktop Entry]\nExec=top\nTerminal=true", "en").unwrap().exec, ["foot", "-e", "top"]);
    }
    #[test]
    fn no_paths_as_ids() {
        assert!(find("../../etc/passwd", "en").is_none());
        assert!(icon_png("../x").is_none());
    }
}
