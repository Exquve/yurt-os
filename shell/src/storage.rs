//! Where the disk's space goes, and removing an app with everything it left in the home folder.
//! While the shell runs it notes which app made a new folder there, so nothing has to be guessed later.
use crate::{apps::{self, App}, config::{self, pairs}, flathub, modules::{self, State}};
use std::{collections::{HashMap, HashSet}, ffi::OsStr, fs, io, os::unix::{ffi::OsStrExt, fs::MetadataExt}, path::{Component, Path, PathBuf}, process::{Command, Stdio}};

/// Folders in which every app makes one of its own
const PARENTS: [&str; 6] = ["", ".config", ".cache", ".local", ".local/share", ".local/state"];
/// Shared by all, or needed by the desktop: never counted as a trace of one app
const SHARED: &[&str] = &[
    ".config", ".cache", ".local", ".var", ".ssh", ".gnupg", ".pki", ".profile", ".bashrc", ".bash_history", ".bash_logout", ".icons", ".themes", ".fonts", ".sudo_as_admin_successful",
    ".config/yurt", ".config/labwc", ".config/foot", ".config/mpv", ".config/dconf", ".config/gtk-3.0", ".config/gtk-4.0", ".config/fontconfig", ".config/mimeapps.list", ".config/user-dirs.dirs", ".config/user-dirs.locale",
    ".config/pulse", ".config/systemd", ".config/autostart", ".config/environment.d", ".config/xdg-desktop-portal", ".config/xdg-desktop-portal-wlr", ".config/QtProject.conf", ".config/kdeglobals",
    ".cache/yurt", ".cache/fontconfig", ".cache/mesa_shader_cache", ".cache/mesa_shader_cache_db", ".cache/thumbnails", ".cache/gstreamer-1.0", ".cache/flatpak",
    ".local/bin", ".local/lib", ".local/share", ".local/state", ".local/share/applications", ".local/share/icons", ".local/share/mime", ".local/share/fonts", ".local/share/themes", ".local/share/sounds",
    ".local/share/Trash", ".local/share/flatpak", ".local/share/keyrings", ".local/share/recently-used.xbel", ".local/share/desktop-directories", ".local/state/yurt", ".local/state/wireplumber",
];
/// Words that many apps could mean
const COMMON: [&str; 12] = ["data", "client", "desktop", "studio", "player", "google", "mozilla", "browser", "editor", "viewer", "launcher", "application"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    /// Settings, sign-ins, saves
    Data,
    /// The app can make it again
    Temporary,
    /// Appeared while the app was open, which is no proof
    Maybe,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    /// Inside the home folder
    pub path: PathBuf,
    pub size: u64,
    pub sort: Sort,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    /// From "Get apps", or a module
    Package(String),
    Flathub(String),
    /// A Debian package somebody installed in another way
    Extra(String),
    /// One file in the home folder
    Own(PathBuf),
    /// Removed; only its traces are left
    Gone,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub app: Option<App>,
    pub kind: Kind,
    pub module: bool,
    /// The program itself
    pub size: u64,
    pub places: Vec<Place>,
}

impl Entry {
    pub fn all(&self) -> u64 {
        self.size + self.places.iter().filter(|p| p.sort != Sort::Maybe).map(|p| p.size).sum::<u64>()
    }
    pub fn is(&self, id: &str) -> bool {
        self.id == id || matches!(&self.kind, Kind::Package(k) | Kind::Flathub(k) | Kind::Extra(k) if k == id)
    }
}

#[derive(Default)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
    pub apps: Vec<Entry>,
    pub left: Vec<Entry>,
    /// What the user sees in the home folder
    pub folders: Vec<(PathBuf, u64)>,
    /// Hidden folders nobody is known to own
    pub unknown: Vec<(PathBuf, u64)>,
    pub trash: u64,
    /// Parts several apps from Flathub use together
    pub shared: u64,
    pub settings: u64,
    pub linux: u64,
    pub reports: u64,
    pub lists: u64,
    pub swap: u64,
}

impl Disk {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
    pub fn programs(&self) -> u64 {
        self.shared + self.apps.iter().chain(&self.left).map(Entry::all).sum::<u64>()
    }
    pub fn mine(&self) -> u64 {
        self.folders.iter().chain(&self.unknown).map(|f| f.1).sum()
    }
    /// Everything that is neither an app, a file of the user nor trash
    pub fn system(&self) -> u64 {
        self.used().saturating_sub(self.programs() + self.mine() + self.trash)
    }
    /// The part of the system nobody without administrator rights can look into
    pub fn rest(&self) -> u64 {
        self.system().saturating_sub(self.linux + self.reports + self.lists + self.swap + self.settings)
    }
}

fn read(p: impl AsRef<Path>) -> String {
    fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Bytes on the disk. Links are not followed, other disks not entered, and a file with two names counts once.
fn weigh(p: &Path, seen: &mut HashSet<(u64, u64)>) -> u64 {
    fn go(p: &Path, dev: u64, seen: &mut HashSet<(u64, u64)>) -> u64 {
        let Ok(m) = p.symlink_metadata() else { return 0 };
        if m.dev() != dev || ((m.is_dir() || m.nlink() > 1) && !seen.insert((m.dev(), m.ino()))) {
            return 0;
        }
        let inside = if m.is_dir() { fs::read_dir(p).into_iter().flatten().flatten().map(|e| go(&e.path(), dev, seen)).sum() } else { 0 };
        m.blocks() * 512 + inside
    }
    p.symlink_metadata().map_or(0, |m| go(p, m.dev(), seen))
}

/// Paths in the home folder that a pattern such as ".local/share/applications/chrome-*" means.
fn matching(home: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for part in pattern.split('/') {
        let Some((a, b)) = part.split_once('*') else {
            found.iter_mut().for_each(|f| f.push(part));
            continue;
        };
        found = found.iter().flat_map(|f| fs::read_dir(home.join(f)).into_iter().flatten().flatten().filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            (n.len() >= a.len() + b.len() && n.starts_with(a) && n.ends_with(b)).then(|| f.join(n))
        }).collect::<Vec<_>>()).collect();
    }
    found.retain(|f| home.join(f).symlink_metadata().is_ok());
    found
}

fn plain(s: &str) -> String {
    apps::fold(s).chars().filter(char::is_ascii_alphanumeric).collect()
}

/// Names under which an app is likely to keep its things.
fn keys(id: &str, app: Option<&App>, package: Option<&str>) -> HashSet<String> {
    let id = id.trim_end_matches(".desktop");
    let mut all = vec![id.to_string(), id.rsplit('.').next().unwrap_or(id).to_string()];
    all.extend(package.map(String::from));
    if let Some(a) = app {
        all.push(a.name.clone());
        // what is started by another program has no name of its own there
        let first = a.exec.first().and_then(|e| e.rsplit('/').next()).unwrap_or_default();
        if !matches!(first, "flatpak" | "sh" | "bash" | "env" | "python3" | "foot" | "yurt-shell") {
            all.push(first.into());
        }
    }
    all.iter().map(|k| plain(k)).filter(|k| k.len() > 3 && !COMMON.contains(&k.as_str())).collect()
}

fn is_shared(rel: &Path) -> bool {
    SHARED.iter().any(|s| Path::new(s) == rel)
}

fn sort_of(rel: &Path) -> Sort {
    let p = rel.to_string_lossy();
    if p.starts_with(".cache/") || (p.starts_with(".var/app/") && p.ends_with("/cache")) { Sort::Temporary } else { Sort::Data }
}

// ---- the notes ----

#[derive(Clone, PartialEq, Debug)]
struct Note {
    id: String,
    name: String,
    sure: bool,
    path: PathBuf,
}

fn notes_file() -> PathBuf {
    home().join(".local/state/yurt/traces")
}

fn parse_notes(t: &str) -> Vec<Note> {
    t.lines().filter_map(|l| {
        let f: Vec<&str> = l.splitn(4, '\t').collect();
        let [id, name, sure, path] = f[..] else { return None };
        Some(Note { id: id.into(), name: name.into(), sure: sure == "sure", path: path.into() })
    }).collect()
}

fn write_notes(all: &[Note]) -> io::Result<()> {
    let (f, clean) = (notes_file(), |s: &str| s.replace(['\t', '\n'], " "));
    fs::create_dir_all(f.parent().unwrap_or(Path::new("/")))?;
    let text: String = all.iter().filter_map(|n| {
        let p = n.path.to_str().filter(|p| !p.contains(['\t', '\n']))?;
        Some(format!("{}\t{}\t{}\t{p}\n", clean(&n.id), clean(&n.name), if n.sure { "sure" } else { "maybe" }))
    }).collect();
    let new = f.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, f)
}

/// The app in the name of a scope: "app-yurt-org.x.Y-18f.scope", "app-flatpak-org.x.Y-12.scope" or "app-google\x2dchrome-12.scope".
fn of_scope(name: &str) -> Option<String> {
    let n = name.strip_suffix(".scope")?.strip_prefix("app-")?;
    let n = n.strip_prefix("yurt-").or(n.strip_prefix("flatpak-")).unwrap_or(n).rsplit_once('-')?.0;
    let (mut out, mut rest) = (String::new(), n);
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        out.push(u8::from_str_radix(rest.get(i + 2..i + 4)?, 16).ok()? as char);
        rest = &rest[i + 4..];
    }
    Some(out + rest)
}

/// Whose is it? The one that has it open, the one it is named after, or, unsure, the only app there is.
fn owner(home: &Path, rel: &Path) -> Option<(String, bool)> {
    let full = home.join(rel);
    let mut open: Vec<String> = vec![];
    for pid in crate::tasks::pids() {
        let group = read(format!("/proc/{pid}/cgroup"));
        let Some(id) = group.trim().rsplit('/').next().and_then(of_scope).filter(|i| !i.starts_with("yurt-") && !matches!(i.as_str(), "foot" | "org.codeberg.dnkl.foot")) else { continue };
        let holds = fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten().any(|f| fs::read_link(f.path()).is_ok_and(|t| t.starts_with(&full)));
        if holds {
            return Some((id, true));
        }
        if !open.contains(&id) {
            open.push(id);
        }
    }
    let name = plain(&rel.file_name()?.to_string_lossy());
    if let Some(id) = open.iter().find(|i| keys(i, apps::find(i, "en").as_ref(), None).contains(&name)) {
        return Some((id.clone(), true));
    }
    (open.len() == 1).then(|| (open.remove(0), false))
}

/// Notes who made these. Slow: not for the thread that draws.
pub fn note(new: Vec<PathBuf>) {
    let home = home();
    let mut all = parse_notes(&read(notes_file()));
    let before = all.len();
    for rel in new {
        if is_shared(&rel) || home.join(&rel).symlink_metadata().is_err() || all.iter().any(|n| n.path == rel) {
            continue;
        }
        if let Some((id, sure)) = owner(&home, &rel) {
            let name = apps::find(&id, "en").map_or(id.clone(), |a| a.name);
            all.push(Note { id, name, sure, path: rel });
        }
    }
    if all.len() != before
        && let Err(e) = write_notes(&all)
    {
        eprintln!("yurt-shell: {e}");
    }
}

/// Hears of new folders in the places where apps keep their things. The kernel wakes us only then.
pub struct Watch {
    fd: libc::c_int,
    dirs: HashMap<libc::c_int, PathBuf>,
}

impl Watch {
    pub fn new() -> Option<Watch> {
        // SAFETY: a plain system call; the descriptor is ours and closed in `drop`.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let mut w = Watch { fd, dirs: HashMap::new() };
        PARENTS.iter().for_each(|p| w.add(Path::new(p)));
        Some(w)
    }
    pub fn fd(&self) -> libc::c_int {
        self.fd
    }
    fn add(&mut self, rel: &Path) {
        let Ok(p) = std::ffi::CString::new(home().join(rel).as_os_str().as_bytes()) else { return };
        // SAFETY: `p` ends with a zero and lives until the call is over.
        let wd = unsafe { libc::inotify_add_watch(self.fd, p.as_ptr(), libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ONLYDIR) };
        if wd >= 0 {
            self.dirs.insert(wd, rel.into());
        }
    }
    /// What is new since the last time.
    pub fn read(&mut self) -> Vec<PathBuf> {
        let (mut out, mut b) = (vec![], [0u8; 4096]);
        loop {
            // SAFETY: the kernel writes at most the length of `b`.
            let n = unsafe { libc::read(self.fd, b.as_mut_ptr().cast(), b.len()) };
            if n <= 0 {
                break;
            }
            let mut at = 0;
            while at + 16 <= n as usize {
                let word = |i: usize| i32::from_ne_bytes([b[at + i], b[at + i + 1], b[at + i + 2], b[at + i + 3]]);
                let (wd, len) = (word(0), word(12) as usize);
                let end = (at + 16 + len).min(b.len());
                let name = b[at + 16..end].split(|c| *c == 0).next().unwrap_or_default().to_vec();
                at = end;
                let Some(dir) = self.dirs.get(&wd).filter(|_| !name.is_empty()) else { continue };
                // what shows up openly in the home folder is a file of the user
                if dir.as_os_str().is_empty() && name[0] != b'.' {
                    continue;
                }
                out.push(dir.join(OsStr::from_bytes(&name)));
            }
        }
        for p in out.clone() {
            if p.to_str().is_some_and(|p| PARENTS.contains(&p)) {
                self.add(&p);
                out.extend(fs::read_dir(home().join(&p)).into_iter().flatten().flatten().map(|e| p.join(e.file_name())));
            }
        }
        out.retain(|p| !is_shared(p));
        out
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the descriptor belongs to us alone.
        unsafe { libc::close(self.fd) };
    }
}

// ---- what is there ----

/// Name and size of every installed Debian package.
fn packages(status: &str) -> HashMap<&str, u64> {
    let mut all: HashMap<&str, u64> = HashMap::new();
    for p in status.split("\n\n") {
        let get = |k: &str| p.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        if let (Some(n), true) = (get("Package:"), get("Status:").is_some_and(|s| s.ends_with(" installed"))) {
            *all.entry(n).or_default() += get("Installed-Size:").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) * 1024;
        }
    }
    all
}

/// Packages that only came because another one needs them.
fn automatic(states: &str) -> HashSet<&str> {
    states.split("\n\n").filter(|p| p.contains("Auto-Installed: 1")).filter_map(|p| p.lines().find_map(|l| l.strip_prefix("Package:")).map(str::trim)).collect()
}

fn entry(id: &str, name: &str, kind: Kind, size: u64, lang: &str) -> Entry {
    let app = apps::find(id, lang);
    Entry { id: id.into(), name: app.as_ref().filter(|_| !matches!(kind, Kind::Package(_))).map_or(name.into(), |a| a.name.clone()), app, kind, module: false, size, places: vec![] }
}

/// What our list says an app keeps in the home folder.
fn known(id: &str) -> Vec<String> {
    let t = read(format!("/usr/share/yurt/apps/{id}.conf"));
    pairs(&t).find(|p| p.0 == "leaves").map(|p| p.1.split(' ').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default()
}

/// Everything somebody added to this computer.
fn added(lang: &str, sizes: &HashMap<&str, u64>, home: &Path) -> Vec<Entry> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut all = vec![];
    for (m, module) in modules::apps().into_iter().map(|m| (m, false)).chain(modules::all().into_iter().map(|m| (m, true))).filter(|m| m.0.here && m.0.flathub.is_none()) {
        let brought = read(format!("/var/lib/yurt/modules/.packages-{}", m.id));
        let text = read(format!("/usr/share/yurt/{}/{}.conf", if module { "modules" } else { "apps" }, m.id));
        let named = pairs(&text).find(|p| p.0 == "packages").map_or("", |p| p.1);
        // added in another way: only the program itself is known
        let own: Vec<&str> = if brought.is_empty() { named.split(' ').take(if module { 9 } else { 1 }).collect() } else { brought.lines().collect() };
        let size = own.iter().filter(|p| taken.insert(p.to_string())).filter_map(|p| sizes.get(p)).sum::<u64>();
        let id = m.opens.clone().unwrap_or(m.id.clone());
        // some fetch their files themselves
        let size = if size == 0 && module { m.disk as u64 * 1_000_000 } else { size };
        let mut e = entry(&id, &m.name, Kind::Package(m.id.clone()), size, lang);
        e.module = module;
        taken.extend(named.split(' ').map(|p| p.split(':').next().unwrap_or(p).to_string()));
        all.push(e);
    }
    for f in flathub::installed(lang) {
        all.push(entry(&f.id, &f.name, Kind::Flathub(f.id.clone()), 0, lang));
    }
    let base = read("/usr/share/yurt/base-packages");
    if !base.is_empty() {
        let (base, states) = (base.lines().collect::<HashSet<_>>(), read("/var/lib/apt/extended_states"));
        let auto = automatic(&states);
        for (p, size) in sizes.iter().filter(|(p, _)| !base.contains(*p) && !auto.contains(*p) && !taken.contains(**p) && !p.starts_with("yurt-")) {
            let list = read(format!("/var/lib/dpkg/info/{p}.list"));
            let id = list.lines().find_map(|l| l.strip_prefix("/usr/share/applications/")?.strip_suffix(".desktop")).unwrap_or(p).to_string();
            all.push(entry(&id, p, Kind::Extra(p.to_string()), *size, lang));
        }
    }
    // single files that are programs
    for d in ["Applications", "Downloads", "Desktop", "İndirilenler", "Masaüstü", ""] {
        for f in fs::read_dir(home.join(d)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("appimage"))) {
            let (name, size) = (f.file_stem().unwrap_or_default().to_string_lossy().into_owned(), weigh(&f, &mut HashSet::new()));
            all.push(entry(&name, &name, Kind::Own(f.strip_prefix(home).unwrap_or(&f).into()), size, lang));
        }
    }
    all
}

/// The things of one app, with who else claims them left out.
fn claim(e: &mut Entry, home: &Path, items: &[PathBuf], notes: &[Note], weights: &mut HashMap<PathBuf, u64>) {
    let mut add = |e: &mut Entry, path: PathBuf, sort: Sort| {
        if home.join(&path).symlink_metadata().is_ok() && !e.places.iter().any(|p| p.path == path) {
            let size = *weights.entry(path.clone()).or_insert_with(|| weigh(&home.join(&path), &mut HashSet::new()));
            e.places.push(Place { path, size, sort });
        }
    };
    let sandbox = match &e.kind {
        Kind::Flathub(id) => Some(id.clone()),
        Kind::Gone if flathub::valid(&e.id) => Some(e.id.clone()),
        _ => None,
    };
    if let Some(id) = sandbox {
        let dir = PathBuf::from(".var/app").join(id);
        for f in fs::read_dir(home.join(&dir)).into_iter().flatten().flatten() {
            let p = dir.join(f.file_name());
            add(e, p.clone(), sort_of(&p));
        }
    }
    if let Kind::Package(id) = &e.kind {
        for p in known(id).iter().flat_map(|k| matching(home, k)) {
            add(e, p.clone(), sort_of(&p));
        }
    }
    let id = e.id.clone();
    for n in notes.iter().filter(|n| n.id == id && !is_shared(&n.path)) {
        add(e, n.path.clone(), if n.sure { sort_of(&n.path) } else { Sort::Maybe });
    }
    // a module is a part of the system; what its name means elsewhere is not its own
    if !e.module && e.kind != Kind::Gone {
        let keys = keys(&e.id, e.app.as_ref(), match &e.kind { Kind::Extra(p) => Some(p), _ => None });
        for p in items.iter().filter(|p| p.file_name().is_some_and(|n| keys.contains(&plain(&n.to_string_lossy())))) {
            add(e, p.clone(), sort_of(p));
        }
    }
}

/// Hidden things in the home folder, each once.
fn hidden(home: &Path) -> Vec<PathBuf> {
    PARENTS.iter().flat_map(|d| {
        fs::read_dir(home.join(d)).into_iter().flatten().flatten().map(move |e| PathBuf::from(d).join(e.file_name())).filter(move |p| !d.is_empty() || p.as_os_str().as_bytes().starts_with(b"."))
    }).filter(|p| p.to_str().is_none_or(|p| !PARENTS.contains(&p) && p != ".var")).collect()
}

/// Adds everything up. Takes a while on an old disk.
pub fn scan(lang: &str) -> Disk {
    let home = home();
    let status = read("/var/lib/dpkg/status");
    let sizes = packages(&status);
    let (free, total) = crate::files::space(&home).unwrap_or((0, 0));
    let mut d = Disk { total, free, ..Default::default() };
    let notes = parse_notes(&read(notes_file()));
    let items: Vec<PathBuf> = hidden(&home).into_iter().collect();
    let own: Vec<PathBuf> = items.iter().filter(|p| !is_shared(p)).cloned().collect();
    let mut weights: HashMap<PathBuf, u64> = HashMap::new();

    d.apps = added(lang, &sizes, &home);
    for e in &mut d.apps {
        claim(e, &home, &own, &notes, &mut weights);
    }
    // two apps, one folder: it stays with both and goes with neither by itself
    let mut claims: HashMap<PathBuf, u32> = HashMap::new();
    d.apps.iter().flat_map(|e| &e.places).filter(|p| p.sort != Sort::Maybe).for_each(|p| *claims.entry(p.path.clone()).or_default() += 1);
    for p in d.apps.iter_mut().flat_map(|e| &mut e.places).filter(|p| claims.get(&p.path).is_some_and(|n| *n > 1)) {
        p.sort = Sort::Maybe;
    }

    // removed ones: from our list, from the notes, and what Flathub's apps left
    let mut gone: Vec<Entry> = vec![];
    let here = |id: &str| d.apps.iter().any(|e| e.is(id));
    for m in modules::apps().into_iter().filter(|m| !m.here && m.flathub.is_none() && !here(&m.id)) {
        let mut e = Entry { id: m.opens.clone().unwrap_or(m.id.clone()), name: m.name.clone(), app: None, kind: Kind::Package(m.id.clone()), module: false, size: 0, places: vec![] };
        claim(&mut e, &home, &[], &notes, &mut weights);
        e.kind = Kind::Gone;
        gone.push(e);
    }
    let sandboxes = fs::read_dir(home.join(".var/app")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|i| flathub::valid(i)).map(|i| (i.clone(), i));
    for (id, name) in sandboxes.chain(notes.iter().map(|n| (n.id.clone(), n.name.clone()))) {
        // a program that is still there without our knowing is not gone
        if !here(&id) && !gone.iter().any(|g| g.id == id) && apps::find(&id, lang).is_none() {
            let listed = || modules::apps().into_iter().find(|m| m.flathub.as_ref() == Some(&id)).map(|m| m.name);
            let name = notes.iter().find(|n| n.id == id).map(|n| n.name.clone()).or_else(listed).unwrap_or(name);
            let mut e = Entry { id, name, app: None, kind: Kind::Gone, module: false, size: 0, places: vec![] };
            claim(&mut e, &home, &[], &notes, &mut weights);
            gone.push(e);
        }
    }
    let used: HashSet<PathBuf> = d.apps.iter().flat_map(|e| &e.places).filter(|p| p.sort != Sort::Maybe).map(|p| p.path.clone()).collect();
    for e in &mut gone {
        // what an app that is there uses is not left over; the same thing is not offered twice
        e.places.retain(|p| !used.contains(&p.path));
    }
    gone.retain(|e| !e.places.is_empty());
    d.left = gone;

    // Flathub shares files between its folders: each counts for the first that has it.
    let flat = home.join(".local/share/flatpak");
    let mut seen = HashSet::new();
    for e in &mut d.apps {
        if let Kind::Flathub(id) = &e.kind {
            e.size = weigh(&flat.join("app").join(id), &mut seen);
        }
    }
    d.shared = weigh(&flat, &mut seen);

    d.trash = weigh(&home.join(".local/share/Trash"), &mut HashSet::new());
    let owned: HashSet<&PathBuf> = d.apps.iter().chain(&d.left).flat_map(|e| &e.places).filter(|p| p.sort != Sort::Maybe).map(|p| &p.path).collect();
    for p in items.iter().filter(|p| !owned.contains(p) && !matches!(p.to_str(), Some(".local/share/flatpak" | ".local/share/Trash"))) {
        let size = weights.get(p).copied().unwrap_or_else(|| weigh(&home.join(p), &mut HashSet::new()));
        if !is_shared(p) && size > 1_000_000 {
            d.unknown.push((p.clone(), size));
        } else {
            d.settings += size;
        }
    }
    let files: HashSet<PathBuf> = d.apps.iter().filter_map(|e| if let Kind::Own(p) = &e.kind { Some(p.clone()) } else { None }).collect();
    let mut loose = 0;
    for f in fs::read_dir(&home).into_iter().flatten().flatten().filter(|f| !f.file_name().as_bytes().starts_with(b".")) {
        let rel = PathBuf::from(f.file_name());
        let size = weigh(&f.path(), &mut HashSet::new()).saturating_sub(d.apps.iter().filter(|e| matches!(&e.kind, Kind::Own(p) if p.starts_with(&rel))).map(|e| e.size).sum());
        if f.file_type().is_ok_and(|t| t.is_dir()) {
            d.folders.push((rel, size));
        } else if !files.contains(&rel) {
            loose += size;
        }
    }
    if loose > 0 {
        d.folders.push((PathBuf::new(), loose));
    }

    let theirs: u64 = d.apps.iter().filter(|e| matches!(e.kind, Kind::Package(_) | Kind::Extra(_))).map(|e| e.size).sum();
    d.linux = sizes.values().sum::<u64>().saturating_sub(theirs);
    d.reports = weigh(Path::new("/var/log"), &mut HashSet::new());
    d.lists = ["/var/cache/apt", "/var/lib/apt"].iter().map(|p| weigh(Path::new(p), &mut HashSet::new())).sum();
    // a partition of its own takes nothing from this one
    d.swap = read("/proc/swaps").lines().skip(1).filter_map(|l| { let f: Vec<&str> = l.split_whitespace().collect(); (f.get(1) == Some(&"file")).then(|| f.get(2)?.parse::<u64>().ok())? }).sum::<u64>() * 1024;
    d.apps.sort_by_key(|e| std::cmp::Reverse(e.all()));
    d.left.sort_by_key(|e| std::cmp::Reverse(e.places.iter().map(|p| p.size).sum::<u64>()));
    d.folders.sort_by_key(|f| std::cmp::Reverse(f.1));
    d.unknown.sort_by_key(|f| std::cmp::Reverse(f.1));
    d
}

// ---- removing ----

/// May this be deleted? Only hidden things below the home folder that belong to nobody else, reached without any link.
fn allowed(home: &Path, rel: &Path) -> bool {
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    let hidden = rel.as_os_str().as_bytes().starts_with(b".");
    let full = home.join(rel);
    let real = |p: &Path| fs::canonicalize(p).ok();
    let straight = full.parent().and_then(real).zip(real(home)).is_some_and(|(p, h)| p == h.join(rel.parent().unwrap_or(Path::new(""))));
    let program = rel.extension().is_some_and(|x| x.eq_ignore_ascii_case("appimage")) && full.symlink_metadata().is_ok_and(|m| m.is_file());
    plain && (hidden || program) && !is_shared(rel) && rel != Path::new(".var/app") && straight
}

fn erase(home: &Path, rel: &Path) -> io::Result<()> {
    if !allowed(home, rel) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let p = home.join(rel);
    match p.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(m) if !m.is_dir() => return fs::remove_file(p),
        Ok(_) => {}
    }
    fs::remove_dir_all(&p).or_else(|_| {
        // folders that were made read-only
        let _ = Command::new("chmod").args(["-R", "u+rwX", "--"]).arg(&p).stderr(Stdio::null()).status();
        fs::remove_dir_all(&p)
    })
}

/// The text of mimeapps.list without one app.
fn without(text: &str, id: &str) -> String {
    let own = format!("{id}.desktop");
    text.lines().filter_map(|l| match l.split_once('=') {
        Some((k, v)) if v.split(';').any(|x| x == own) => {
            let rest: Vec<&str> = v.split(';').filter(|x| !x.is_empty() && *x != own).collect();
            (!rest.is_empty()).then(|| format!("{k}={};\n", rest.join(";")))
        }
        _ => Some(format!("{l}\n")),
    }).collect()
}

/// Our own settings and those of the desktop that name the app.
fn forget(home: &Path, id: &str) {
    let mime = home.join(".config/mimeapps.list");
    if let Ok(t) = fs::read_to_string(&mime) {
        let new = without(&t, id);
        if new != t {
            let _ = fs::write(&mime, new);
        }
    }
    let _ = fs::remove_file(home.join(format!(".config/autostart/{id}.desktop")));
    let c = config::Config::load();
    for (key, all) in [("pins", c.pins), ("awake", c.awake)] {
        if all.iter().any(|a| a == id) {
            let _ = config::save(key, &all.into_iter().filter(|a| a != id).collect::<Vec<_>>().join(","));
        }
    }
}

/// Removes the app, when `program`, and the chosen places. Returns when it is finished.
/// `shut` says that it has no window left: then what still runs of it is ended.
pub fn remove(e: &Entry, program: bool, places: &[PathBuf], shut: bool, tell: impl Fn(u32)) -> State {
    let home = home();
    if crate::sleep::running(&e.id) && !(shut && crate::sleep::stop(&e.id)) {
        return State::Failed("open".into());
    }
    if program {
        let s = match &e.kind {
            Kind::Package(id) => modules::change(id, false),
            Kind::Flathub(id) => flathub::change(id, false, tell),
            Kind::Extra(p) => modules::drop_package(p),
            Kind::Own(p) => erase(&home, p).map_or(State::Failed(String::new()), |_| State::Done),
            Kind::Gone => State::Done,
        };
        if s != State::Done {
            return s;
        }
        forget(&home, &e.id);
        crate::apps::remember(&e.id, false);
    }
    let mut ok = true;
    for p in places.iter().filter(|p| e.places.iter().any(|o| o.path == **p)) {
        if let Err(err) = erase(&home, p) {
            eprintln!("yurt-shell: {}: {err}", p.display());
            ok = false;
        }
    }
    if let Kind::Flathub(id) = &e.kind && program && flathub::valid(id) {
        let _ = fs::remove_dir(home.join(".var/app").join(id)); // only when nothing is left in it
        let _ = Command::new("flatpak").args(["permission-reset", id]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    // what stays is remembered by its app's name
    let mut notes = parse_notes(&read(notes_file()));
    let old = notes.clone();
    if program {
        for p in e.places.iter().filter(|p| p.sort != Sort::Maybe && !p.path.starts_with(".var")) {
            if !notes.iter().any(|n| n.path == p.path) {
                notes.push(Note { id: e.id.clone(), name: e.name.clone(), sure: true, path: p.path.clone() });
            }
        }
    }
    notes.retain(|n| home.join(&n.path).symlink_metadata().is_ok());
    if notes != old {
        let _ = write_notes(&notes);
    }
    if ok { State::Done } else { State::Failed("left".into()) }
}

/// `yurt-shell remove APP`: the app and all that is surely its own. With "stop" it may still run.
pub fn remove_all(id: &str, stop: bool) -> Result<(), String> {
    let d = scan("en");
    let e = d.apps.iter().chain(&d.left).find(|e| e.is(id)).ok_or(format!("nothing named {id} was added"))?;
    let places: Vec<PathBuf> = e.places.iter().filter(|p| p.sort != Sort::Maybe).map(|p| p.path.clone()).collect();
    match remove(e, true, &places, stop, |_| {}) {
        State::Done => {
            println!("{}: removed, with {}", e.name, places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
            Ok(())
        }
        State::Failed(why) if why == "open" => Err("close it first".into()),
        _ => Err("this could not be removed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn place(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yurt-storage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    #[test]
    fn names_of_scopes() {
        assert_eq!(of_scope("app-yurt-google\\x2dchrome-18f.scope").as_deref(), Some("google-chrome"));
        assert_eq!(of_scope("app-flatpak-com.spotify.Client-4242.scope").as_deref(), Some("com.spotify.Client"));
        assert_eq!(of_scope("app-google\\x2dchrome-77.scope").as_deref(), Some("google-chrome"));
        assert_eq!((of_scope("session-1.scope"), of_scope("app-x.scope"), of_scope("app-a\\x-1.scope")), (None, None, None));
    }
    #[test]
    fn likely_names() {
        let a = apps::parse("google-chrome", "[Desktop Entry]\nName=Google Chrome\nExec=/usr/bin/google-chrome-stable %U", "en").unwrap();
        let k = keys("google-chrome", Some(&a), None);
        assert!(k.contains(&plain(".google-chrome")) && !k.contains("google"));
        assert!(keys("com.example.Data", None, None).iter().all(|k| k != "data"));
        assert!(keys("vlc", None, None).is_empty(), "too short to be sure");
    }
    #[test]
    fn only_what_is_allowed_goes() {
        let h = place("safe");
        for d in [".config/app/x", ".config/yurt", "Documents", ".local/share/Trash", "elsewhere/app"] {
            fs::create_dir_all(h.join(d)).unwrap();
        }
        fs::write(h.join("Documents/a.txt"), "x").unwrap();
        fs::write(h.join("tool.AppImage"), "x").unwrap();
        std::os::unix::fs::symlink(h.join("elsewhere"), h.join(".cache")).unwrap();
        std::os::unix::fs::symlink(h.join("Documents"), h.join(".config/link")).unwrap();
        for bad in ["", ".config", ".config/yurt", "Documents", "Documents/a.txt", ".local/share/Trash", ".config/../Documents", "/etc", ".cache/app", ".var/app"] {
            assert!(erase(&h, Path::new(bad)).is_err(), "{bad}");
        }
        for good in [".config/app", ".config/link", "tool.AppImage", ".config/never-there"] {
            erase(&h, Path::new(good)).unwrap();
        }
        assert!(h.join("Documents/a.txt").exists() && h.join("elsewhere/app").exists() && !h.join(".config/app").exists() && !h.join("tool.AppImage").exists());
        fs::remove_dir_all(h).unwrap();
    }
    #[test]
    fn patterns_and_weights() {
        let h = place("find");
        for f in [".local/share/applications/chrome-a-Default.desktop", ".local/share/applications/other.desktop", ".config/x"] {
            fs::create_dir_all(h.join(f).parent().unwrap()).unwrap();
            fs::write(h.join(f), vec![1u8; 9000]).unwrap();
        }
        assert_eq!(matching(&h, ".local/share/applications/chrome-*"), [PathBuf::from(".local/share/applications/chrome-a-Default.desktop")]);
        assert_eq!((matching(&h, ".config/x").len(), matching(&h, ".config/y").len()), (1, 0));
        let one = weigh(&h.join(".config/x"), &mut HashSet::new());
        fs::hard_link(h.join(".config/x"), h.join(".config/y")).unwrap();
        assert!(one >= 9000 && weigh(&h.join(".config"), &mut HashSet::new()) < 2 * one + 5000);
        assert_eq!(hidden(&h).len(), 3, "{:?}", hidden(&h));
        fs::remove_dir_all(h).unwrap();
    }
    #[test]
    fn texts_of_debian() {
        let s = "Package: a\nStatus: install ok installed\nInstalled-Size: 10\n\nPackage: b\nStatus: deinstall ok config-files\nInstalled-Size: 9\n\nPackage: a\nStatus: install ok installed\nInstalled-Size: 1\n";
        assert_eq!(packages(s), HashMap::from([("a", 11 * 1024)]));
        assert_eq!(automatic("Package: x\nArchitecture: amd64\nAuto-Installed: 1\n\nPackage: y\nAuto-Installed: 0\n"), HashSet::from(["x"]));
        assert_eq!(without("[Default Applications]\na/b=x.desktop;y.desktop;\nc/d=x.desktop\ne/f=z.desktop\n", "x"), "[Default Applications]\na/b=y.desktop;\ne/f=z.desktop\n");
    }
    #[test]
    fn notes_stay_readable() {
        let n = parse_notes("a.b.C\tName\tsure\t.config/x y\nbroken\nd\tD\tmaybe\t.d\n");
        assert_eq!((n.len(), n[0].path.to_str(), n[0].sure, n[1].sure), (2, Some(".config/x y"), true, false));
    }
}
