//! Apps whose windows are all minimised sleep: the kernel stops them, and their memory is compressed when RAM is short.
//! Each app runs in its own systemd scope, so exactly its processes are stopped.
//! An app that might be doing something is left alone.
use crate::{apps::{self, App}, tasks};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex}, time::{Duration, Instant}};

/// How long an app must be minimised and quiet
const WAIT: Duration = Duration::from_secs(60);

fn read(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

/// Where systemd keeps this user's apps.
fn base() -> PathBuf {
    // SAFETY: a plain system call.
    let u = unsafe { libc::getuid() };
    format!("/sys/fs/cgroup/user.slice/user-{u}.slice/user@{u}.service/app.slice").into()
}

/// The start of the scope names of an app. A "-" in its name would end the name, so it is written as a code.
fn prefix(id: &str) -> String {
    let id: String = id.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' { (b as char).to_string() } else { format!("\\x{b:02x}") }).collect();
    format!("app-yurt-{id}-")
}

fn groups(base: &Path, start: &str) -> Vec<PathBuf> {
    fs::read_dir(base).into_iter().flatten().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(start) && n.ends_with(".scope"))).map(|e| e.path()).collect()
}

/// The programs that run in a scope, the oldest first.
fn programs(g: &Path) -> Vec<PathBuf> {
    let mut all: Vec<u32> = read(g.join("cgroup.procs")).lines().filter_map(|p| p.parse().ok()).collect();
    all.sort_unstable();
    all.iter().filter_map(|p| fs::read_link(format!("/proc/{p}/exe")).ok()).collect()
}

fn program(id: &str) -> Option<PathBuf> {
    apps::find(id, "en").and_then(|a| apps::program(a.exec.first()?))
}

/// Every scope of an app. Browsers such as Chrome leave the one we made and move to their own.
fn scopes(id: &str) -> Vec<PathBuf> {
    let (own, named) = (prefix(id), prefix(id).replacen("app-yurt-", "app-", 1).to_lowercase());
    // Flathub's apps get a scope from flatpak
    let sandboxed = format!("app-flatpak-{id}-");
    let program = program(id);
    let mut all = groups(&base(), "app-");
    all.retain(|g| {
        let name = g.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with(&own) || name.starts_with(&sandboxed)
            || !name.starts_with("app-yurt-")
                && (name.to_lowercase().starts_with(&named) || program.as_ref().is_some_and(|p| programs(g).first().is_some_and(|e| apps::in_folder_of(p, e))))
    });
    all
}

fn set(groups: &[PathBuf], stop: bool) {
    for g in groups {
        let _ = fs::write(g.join("cgroup.freeze"), if stop { "1" } else { "0" });
    }
}

/// Time since the computer started, in the unit of /proc: a hundredth of a second.
fn uptime() -> u64 {
    read("/proc/uptime").split(' ').next().and_then(|t| t.parse::<f64>().ok()).map_or(0, |t| (t * 100.0) as u64)
}

/// When a process started, from its `stat`. Its name can hold spaces and brackets.
fn started(stat: &str) -> Option<u64> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

/// Another program started a second copy, to open a link for example. That copy waits for the
/// sleeping one; Chrome closes the sleeping one, with all its pages, after 20 seconds.
fn called(id: &str, since: u64) -> bool {
    let (Some(p), own) = (program(id), scopes(id)) else { return false };
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        let d = e.path();
        fs::read_link(d.join("exe")).is_ok_and(|x| x == p || apps::in_folder_of(&p, &x)) && started(&read(d.join("stat"))).is_some_and(|t| t >= since) && {
            let group = read(d.join("cgroup"));
            // a crash helper left in the scope we made is no new copy
            group.trim().rsplit('/').next().is_some_and(|n| !own.iter().any(|g| g.ends_with(n)))
        }
    })
}

pub fn asleep(id: &str) -> bool {
    let g = scopes(id);
    !g.is_empty() && g.iter().all(|g| read(g.join("cgroup.freeze")).trim() == "1")
}

/// The app's own memory, with shared parts counted once.
pub fn memory(id: &str) -> Option<u64> {
    let g = scopes(id);
    (!g.is_empty()).then(|| g.iter().flat_map(|g| read(g.join("memory.stat")).lines().filter_map(|l| l.strip_prefix("anon ").or(l.strip_prefix("shmem "))?.parse::<u64>().ok()).collect::<Vec<_>>()).sum())
}

/// Does any program of the app run, with or without a window?
pub fn running(id: &str) -> bool {
    let own = program(id).filter(|p| !p.ends_with("flatpak"));
    scopes(id).iter().any(|g| !programs(g).is_empty())
        || own.is_some_and(|p| crate::tasks::pids().any(|n| fs::read_link(format!("/proc/{n}/exe")).is_ok_and(|x| x == p || apps::in_folder_of(&p, &x))))
}

/// Ends what an app left running after its last window. It is asked first; what does not listen for ten seconds is ended by force.
pub fn stop(id: &str) -> bool {
    wake(id);
    for (signal, seconds) in [(libc::SIGTERM, 10), (libc::SIGKILL, 3)] {
        let groups = scopes(id);
        let mut all: Vec<i32> = groups.iter().flat_map(|g| read(g.join("cgroup.procs")).lines().filter_map(|p| p.parse().ok()).collect::<Vec<i32>>()).collect();
        if let Some(p) = program(id).filter(|p| !p.ends_with("flatpak")) {
            all.extend(crate::tasks::pids().filter(|n| fs::read_link(format!("/proc/{n}/exe")).is_ok_and(|x| x == p || apps::in_folder_of(&p, &x))).map(|n| n as i32));
        }
        for p in all {
            // SAFETY: a plain system call; the kernel refuses other users' processes.
            unsafe { libc::kill(p, signal) };
        }
        for _ in 0..seconds * 5 {
            if !running(id) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    !running(id)
}

pub fn wake(id: &str) {
    set(&scopes(id), false);
}

/// Also runs when the shell stops: a stopped app could not answer the request to quit at shutdown.
pub fn wake_all() {
    set(&groups(&base(), "app-"), false);
}

/// Ends the helpers that only other people's programs use (file choosers, screen sharing, sound for older programs, reading aloud),
/// once the last of those programs is closed. They start by themselves when one asks again.
pub fn end_helpers() {
    // one may go on without a window
    if !base().is_dir() || groups(&base(), "app-").iter().any(|g| !g.file_name().unwrap_or_default().to_string_lossy().starts_with("app-yurt-yurt")) {
        return;
    }
    const HELPERS: [&str; 6] = ["xdg-desktop-portal", "xdg-desktop-portal-wlr", "xdg-document-portal", "xdg-permission-store", "at-spi-dbus-bus", "pipewire-pulse"];
    let mut cmd = ["systemctl", "--user", "--quiet", "--no-block", "stop"].map(String::from).to_vec();
    cmd.extend(HELPERS.map(|h| format!("{h}.service")));
    apps::start(&cmd);
}

/// Starts an app in its own scope, or plainly where systemd does not manage this session.
pub fn start(app: &App, file: Option<String>) {
    // a sleeping copy of it could not answer the new one
    wake(&app.id);
    apps::remember(&app.id, true);
    let mut cmd = vec![];
    if base().is_dir() && Path::new("/usr/bin/systemd-run").exists() {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        cmd.extend(["systemd-run", "--user", "--scope", "--quiet", "--collect", "--slice=app.slice"].map(String::from));
        cmd.push(format!("--unit={}{n:x}.scope", prefix(&app.id)));
        cmd.push("--".into());
    }
    cmd.extend(apps::with_file(app, file));
    apps::start(&cmd);
}

/// What an app has used so far.
#[derive(Clone, Copy, Default)]
struct Used {
    cpu: u64,
    written: u64,
    net: u64,
}

fn used(groups: &[PathBuf]) -> Used {
    let mut u = Used { net: tasks::net(&read("/proc/net/dev")), ..Default::default() };
    for g in groups {
        u.cpu += read(g.join("cpu.stat")).lines().find_map(|l| l.strip_prefix("usage_usec ")?.parse::<u64>().ok()).unwrap_or(0);
        // the group itself does not count this: systemd does not hand the counter to a user's apps
        for p in read(g.join("cgroup.procs")).lines() {
            u.written += read(format!("/proc/{p}/io")).lines().find_map(|l| l.strip_prefix("write_bytes: ")?.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    u
}

/// Was it doing nothing? The network counts for the whole computer: it could be this app's upload.
fn quiet(a: Used, b: Used, time: Duration) -> bool {
    let s = time.as_secs_f64().max(1.0);
    let rate = |a: u64, b: u64| b.saturating_sub(a) as f64 / s;
    rate(a.cpu, b.cpu) < 30_000.0 && rate(a.written, b.written) < 20_000.0 && rate(a.net, b.net) < 80_000.0
}

/// Processes with an open sound or microphone stream, from `pw-dump`.
fn sounding(dump: &str) -> HashSet<u32> {
    let field = |o: &str, k: &str| {
        let rest = &o[o.find(&format!("\"{k}\":"))? + k.len() + 3..];
        rest.trim_start_matches([' ', '"']).split(|c: char| !c.is_ascii_digit()).next()?.parse::<u32>().ok()
    };
    // one object ends where a line holds only its closing bracket
    let all: Vec<&str> = dump.split("\n  }").collect();
    let pid = |o: &str| field(o, "application.process.id").or_else(|| field(o, "pipewire.sec.pid"));
    let clients: HashMap<u32, u32> = all.iter().filter(|o| o.contains("PipeWire:Interface:Client")).filter_map(|o| Some((field(o, "id")?, pid(o)?))).collect();
    all.iter()
        .filter(|o| o.contains("\"media.class\": \"Stream/"))
        .flat_map(|o| [field(o, "application.process.id"), field(o, "client.id").and_then(|c| clients.get(&c).copied())])
        .flatten()
        .collect()
}

/// The numbers of the streams that these processes play, from `pw-dump`.
fn streams(dump: &str, of: &HashSet<u32>) -> Vec<u32> {
    let all: Vec<&str> = dump.split("\n  }").filter(|o| o.contains("\"media.class\": \"Stream/Output/Audio\"")).collect();
    let id = |o: &str| o.split_once("\"id\":")?.1.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
    // the clients of the whole list belong to the streams, so each stream is looked at together with them
    let clients = dump.split("\n  }").filter(|o| o.contains("PipeWire:Interface:Client")).collect::<Vec<_>>().join("\n  }");
    all.iter().filter(|o| sounding(&format!("{clients}\n  }}{o}")).iter().any(|p| of.contains(p))).filter_map(|o| id(o)).collect()
}

/// The streams of an app that is open.
pub fn sounds(id: &str) -> Vec<u32> {
    let groups: Vec<PathBuf> = [prefix(id), format!("app-flatpak-{id}-")].iter().flat_map(|p| groups(&base(), p)).collect();
    let of: HashSet<u32> = groups.iter().flat_map(|g| read(g.join("cgroup.procs")).lines().filter_map(|p| p.parse().ok()).collect::<Vec<u32>>()).collect();
    let Ok(o) = Command::new("pw-dump").stderr(Stdio::null()).output() else { return vec![] };
    streams(&String::from_utf8_lossy(&o.stdout), &of)
}

/// `None` when the sound system does not answer: then nothing is certain.
fn plays(groups: &[PathBuf]) -> Option<bool> {
    let o = Command::new("pw-dump").stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let loud = sounding(&String::from_utf8_lossy(&o.stdout));
    Some(groups.iter().any(|g| read(g.join("cgroup.procs")).lines().any(|p| p.parse().is_ok_and(|p| loud.contains(&p)))))
}

/// Moves the app's own memory to compressed RAM, in steps so that waking it never waits long.
fn compress(groups: &[PathBuf], still: impl Fn() -> bool) {
    if crate::system::memory_free("/proc").is_none_or(|f| f > 50) {
        return; // plenty of room, and an app wakes faster this way
    }
    for g in groups {
        let own = read(g.join("memory.stat")).lines().find_map(|l| l.strip_prefix("anon ")?.parse::<u64>().ok()).unwrap_or(0);
        for _ in 0..own / (16 << 20) {
            if !still() || fs::write(g.join("memory.reclaim"), "16M swappiness=200").is_err() {
                break;
            }
        }
    }
}

#[derive(Default)]
pub struct Sleep {
    /// Minimised apps and what they had used at that time
    watched: HashMap<String, (Instant, Used)>,
    /// Apps that sleep or are about to
    wanted: Arc<Mutex<HashSet<String>>>,
    /// When they fell asleep
    since: HashMap<String, u64>,
}

impl Sleep {
    /// Every ten seconds: `hidden` are the apps whose windows are all minimised.
    /// `visible` are the programs of all others: an app they were opened from shares its scope with them.
    pub fn check(&mut self, hidden: HashSet<String>, visible: &[PathBuf]) {
        self.wake_others(&hidden);
        self.watched.retain(|id, _| hidden.contains(id));
        for id in hidden {
            if self.wanted.lock().is_ok_and(|w| w.contains(&id)) {
                if asleep(&id) && !called(&id, self.since.get(&id).copied().unwrap_or(0)) {
                    continue;
                }
                // somebody else woke it, such as Files with something to open
                wake(&id);
                self.wanted.lock().iter_mut().for_each(|w| {
                    w.remove(&id);
                });
            }
            let g = scopes(&id);
            let own = program(&id);
            let shared = |e: &PathBuf| Some(e) != own.as_ref() && visible.iter().any(|v| v == e || apps::in_folder_of(v, e));
            if g.is_empty() || g.iter().flat_map(|g| programs(g)).any(|e| shared(&e)) {
                self.watched.remove(&id);
                continue;
            }
            let now = used(&g);
            let Some((since, old)) = self.watched.get(&id).copied() else {
                self.watched.insert(id, (Instant::now(), now));
                continue;
            };
            if since.elapsed() < WAIT {
                continue;
            }
            self.watched.insert(id.clone(), (Instant::now(), now));
            if quiet(old, now, since.elapsed()) {
                self.watched.remove(&id);
                self.put(id, g);
            }
        }
    }

    fn put(&mut self, id: String, g: Vec<PathBuf>) {
        self.since.insert(id.clone(), uptime());
        let wanted = self.wanted.clone();
        if let Ok(mut w) = wanted.lock() {
            w.insert(id.clone());
        }
        std::thread::spawn(move || {
            let loud = plays(&g) != Some(false);
            {
                // while the lock is held, nobody can wake it in between
                let Ok(mut w) = wanted.lock() else { return };
                if loud {
                    w.remove(&id);
                }
                if !w.contains(&id) {
                    return;
                }
                set(&g, true);
            }
            compress(&g, || wanted.lock().is_ok_and(|w| w.contains(&id)));
        });
    }

    /// Wakes every app that is not in the list, at once.
    pub fn wake_others(&mut self, hidden: &HashSet<String>) {
        if let Ok(mut w) = self.wanted.lock() {
            w.retain(|id| {
                let stay = hidden.contains(id);
                if !stay {
                    wake(id);
                }
                stay
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_names() {
        assert_eq!(prefix("google-chrome"), "app-yurt-google\\x2dchrome-");
        assert_eq!(prefix("org.x.Y_1"), "app-yurt-org.x.Y_1-");
        assert!(!prefix("a-b").starts_with(&prefix("a")), "one app must not match another");
    }
    #[test]
    fn busy_apps_stay_awake() {
        let (a, m) = (Used::default(), Duration::from_secs(60));
        let b = |cpu, written, net| Used { cpu, written, net };
        assert!(quiet(a, b(1_000_000, 500_000, 1_000_000), m));
        assert!(!quiet(a, b(5_000_000, 0, 0), m) && !quiet(a, b(0, 3_000_000, 0), m) && !quiet(a, b(0, 0, 9_000_000), m));
    }
    #[test]
    fn process_start() {
        let t = format!("7 (a) b) S {} 555 9", ["1"; 18].join(" "));
        assert_eq!(started(&t), Some(555));
        assert_eq!(started(""), None);
    }
    #[test]
    fn sound_streams() {
        let d = r#"[
  {
    "id": 40,
    "type": "PipeWire:Interface:Client",
    "info": { "props": { "pipewire.sec.pid": 700,
        "application.process.id": 1234 } }
  },
  {
    "id": 50,
    "type": "PipeWire:Interface:Node",
    "info": { "props": { "media.class": "Stream/Output/Audio", "client.id": 40 } }
  },
  {
    "id": 51,
    "type": "PipeWire:Interface:Node",
    "info": { "props": { "media.class": "Audio/Sink", "client.id": 41, "application.process.id": 9 } }
  },
  {
    "id": 52,
    "type": "PipeWire:Interface:Node",
    "info": { "props": { "media.class": "Stream/Input/Audio", "application.process.id": "77" } }
  }
]"#;
        assert_eq!(sounding(d), HashSet::from([1234, 77]));
        assert_eq!((streams(d, &HashSet::from([1234])), streams(d, &HashSet::from([77, 9]))), (vec![50], vec![]));
        assert!(sounding("").is_empty());
    }
}
