//! Copying, moving and the trash. Nothing is ever written over: a name that is taken gets a number.
use std::{ffi::{CString, OsStr, OsString}, fs, io::{self, Read, Write}, os::unix::{ffi::{OsStrExt, OsStringExt}, fs::{DirBuilderExt, MetadataExt, PermissionsExt}}, path::{Path, PathBuf}, sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}};

/// Shared with the window, which shows it and can stop the work.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub all: AtomicU64,
    pub stop: AtomicBool,
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "stopped")
}

/// "photo.jpg", then "photo (2).jpg", "photo (3).jpg"
pub fn numbered(name: &OsStr, n: u32) -> OsString {
    if n < 2 {
        return name.to_os_string();
    }
    let b = name.as_bytes();
    let dot = b.iter().rposition(|c| *c == b'.').filter(|d| *d > 0 && b.len() - d <= 8).unwrap_or(b.len());
    let mut out = b[..dot].to_vec();
    out.extend(format!(" ({n})").bytes());
    out.extend(&b[dot..]);
    OsString::from_vec(out)
}

fn c(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// Moves without ever replacing something, also when another program creates the name meanwhile.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (c(from)?, c(to)?);
    // SAFETY: two valid texts that live during the call.
    if unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // some file systems, such as older USB drives, do not know this call
    if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) && !from.starts_with(to) {
        if to.symlink_metadata().is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        return fs::rename(from, to);
    }
    Err(e)
}

/// Moves to the first free name in the folder.
fn into_free(from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
    for n in 1..10_000 {
        let to = dir.join(numbered(name, n));
        match rename_new(from, &to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            r => return r.map(|_| to),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Bytes in a file or folder, without following links.
pub fn weigh(p: &Path, stop: &AtomicBool) -> u64 {
    let Ok(m) = p.symlink_metadata() else { return 0 };
    if !m.is_dir() {
        return if m.is_file() { m.len() } else { 0 };
    }
    fs::read_dir(p).into_iter().flatten().flatten().take_while(|_| !stop.load(Relaxed)).map(|e| weigh(&e.path(), stop)).sum()
}

/// Copies to a name that must be free.
fn copy_to(from: &Path, to: &Path, p: &Progress) -> io::Result<()> {
    if p.stop.load(Relaxed) {
        return Err(stopped());
    }
    let m = from.symlink_metadata()?;
    if m.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if m.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_to(&e.path(), &to.join(e.file_name()), p)?;
        }
        // last, because a folder without write permission could not be filled
        let _ = fs::set_permissions(to, m.permissions());
        return Ok(());
    }
    if !m.is_file() {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "not a normal file"));
    }
    let (mut a, mut b) = (fs::File::open(from)?, fs::File::create_new(to)?);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if p.stop.load(Relaxed) {
            return Err(stopped());
        }
        let n = a.read(&mut buf)?;
        if n == 0 {
            break;
        }
        b.write_all(&buf[..n])?;
        p.done.fetch_add(n as u64, Relaxed);
    }
    let _ = b.set_permissions(m.permissions());
    if let Ok(t) = m.modified() {
        let _ = b.set_modified(t);
    }
    // a full or removed drive reports its error here, before a move deletes the original
    b.sync_all()
}

fn remove(p: &Path) -> io::Result<()> {
    if p.symlink_metadata()?.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }
}

/// A folder of our own next to the target, so a half copy never looks finished.
fn workshop(dir: &Path) -> io::Result<PathBuf> {
    let (mut part, mut n) = (dir.join(format!(".yurt-copy-{}", std::process::id())), 0);
    while let Err(e) = fs::create_dir(&part) {
        n += 1;
        if e.kind() != io::ErrorKind::AlreadyExists || n > 100 {
            return Err(e);
        }
        part = dir.join(format!(".yurt-copy-{}-{n}", std::process::id()));
    }
    Ok(part)
}

fn copy_in(from: &Path, dir: &Path, name: &OsStr, p: &Progress) -> io::Result<PathBuf> {
    let part = workshop(dir)?;
    let half = part.join(name);
    let r = copy_to(from, &half, p).and_then(|_| into_free(&half, dir, name));
    let _ = if r.is_ok() { fs::remove_dir(&part) } else { fs::remove_dir_all(&part) };
    r
}

const ARCHIVES: [&str; 15] = [".zip", ".7z", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tar.zst", ".tzst", ".tar.lzma", ".cab", ".cpio"];

/// The name without what makes it an archive.
fn stem(name: &str) -> Option<&str> {
    let low = name.to_ascii_lowercase();
    ARCHIVES.iter().filter(|e| low.ends_with(*e) && low.len() > e.len()).map(|e| &name[..name.len() - e.len()]).min_by_key(|s| s.len())
}
pub fn is_archive(name: &str) -> bool {
    stem(name).is_some()
}

/// `bsdtar` reads and writes all these kinds. It never leaves its folder.
fn bsdtar(args: &[&OsStr], names: Option<Vec<u8>>, p: &Progress) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut c = Command::new("bsdtar").args(args).env("LC_ALL", "C.UTF-8").stdin(if names.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let mut said = c.stderr.take();
    let words = std::thread::spawn(move || {
        let (mut t, mut b) = (vec![], [0; 4096]);
        // a damaged archive can complain about every file: the start is enough
        while let Some(n) = said.as_mut().and_then(|s| s.read(&mut b).ok()).filter(|n| *n > 0) {
            if t.len() < 4096 {
                t.extend(&b[..n]);
            }
        }
        String::from_utf8_lossy(&t).into_owned()
    });
    if let (Some(n), Some(mut to)) = (names, c.stdin.take()) {
        let _ = to.write_all(&n);
    }
    let done = loop {
        if p.stop.load(Relaxed) {
            let _ = c.kill();
            let _ = c.wait();
            return Err(stopped());
        }
        if let Some(s) = c.try_wait()? {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let t = words.join().unwrap_or_default();
    if done.success() {
        return Ok(());
    }
    let low = t.to_lowercase();
    Err(if low.contains("no space left") {
        io::ErrorKind::StorageFull.into()
    } else if low.contains("passphrase") || low.contains("encrypt") {
        io::Error::new(io::ErrorKind::PermissionDenied, "password")
    } else {
        io::Error::other(t.lines().next().unwrap_or("bsdtar").trim_start_matches("bsdtar: ").to_string())
    })
}

/// Everything in the archive goes to one place: the file or folder it holds, or a new folder named like it.
pub fn extract(from: &Path, dir: &Path, p: &Progress) -> io::Result<PathBuf> {
    let from = fs::canonicalize(from)?;
    let name = from.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    let name = stem(&name).unwrap_or(&name).to_string();
    let part = workshop(dir)?;
    let inner = part.join("all");
    let r = (|| {
        fs::create_dir(&inner)?;
        bsdtar(&["-x".as_ref(), "--no-same-owner".as_ref(), "--no-same-permissions".as_ref(), "-f".as_ref(), from.as_os_str(), "-C".as_ref(), inner.as_os_str()], None, p)?;
        let mut v = fs::read_dir(&inner)?.flatten();
        match (v.next(), v.next()) {
            (Some(one), None) => into_free(&one.path(), dir, &one.file_name()),
            _ => into_free(&inner, dir, name.as_ref()),
        }
    })();
    let _ = fs::remove_dir_all(&part);
    r
}

/// Packs things of one folder into a ZIP beside them.
pub fn compress(all: &[PathBuf], dir: &Path, many: &str, p: &Progress) -> io::Result<PathBuf> {
    let mut name = match all {
        [one] => one.file_stem().filter(|_| !one.is_dir()).or(one.file_name()).ok_or(io::ErrorKind::InvalidInput)?.to_os_string(),
        _ => many.into(),
    };
    name.push(".zip");
    let mut names = vec![];
    for f in all {
        names.extend(f.file_name().ok_or(io::ErrorKind::InvalidInput)?.as_bytes());
        names.push(0);
    }
    let part = workshop(dir)?;
    let half = part.join("new.zip");
    let r = bsdtar(&["-c".as_ref(), "--format".as_ref(), "zip".as_ref(), "-f".as_ref(), half.as_os_str(), "-C".as_ref(), dir.as_os_str(), "--null".as_ref(), "-T".as_ref(), "-".as_ref()], Some(names), p).and_then(|_| {
        fs::File::open(&half)?.sync_all()?;
        into_free(&half, dir, &name)
    });
    let _ = fs::remove_dir_all(&part);
    r
}

/// Copies or moves one thing into a folder.
pub fn bring(from: &Path, dir: &Path, cut: bool, p: &Progress) -> io::Result<PathBuf> {
    let name = from.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let (real, into) = (fs::canonicalize(from.parent().ok_or(io::ErrorKind::InvalidInput)?)?.join(name), fs::canonicalize(dir)?);
    if into.starts_with(&real) && real.symlink_metadata()?.is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "a folder cannot go into itself"));
    }
    if !cut {
        return copy_in(from, dir, name, p);
    }
    if real.parent() == Some(&into) {
        return Ok(from.into()); // already here
    }
    match into_free(from, dir, name) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let to = copy_in(from, dir, name, p)?;
            remove(from)?;
            Ok(to)
        }
        r => r,
    }
}

/// A new name in the same folder. Says no when it is taken.
pub fn rename(p: &Path, name: &str) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let to = p.with_file_name(name);
    if to != p {
        rename_new(p, &to)?;
    }
    Ok(to)
}

/// An empty text with a free name
pub fn new_text(dir: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let p = dir.join(numbered(name.as_ref(), n));
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            r => return r.map(|_| p),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Whether a file without a known ending can be read by people.
pub fn is_text(p: &Path) -> bool {
    let mut b = vec![];
    fs::File::open(p).and_then(|f| io::Read::read_to_end(&mut io::Read::take(f, 4096), &mut b)).is_ok()
        && !b.is_empty() && !b.contains(&0) && std::str::from_utf8(&b).map_or_else(|e| e.valid_up_to() + 4 > b.len(), |_| true)
}

pub fn new_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let p = dir.join(numbered(name.as_ref(), n));
        match fs::create_dir(&p) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            r => return r.map(|_| p),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

// ---- trash, as described by freedesktop.org ----

pub fn home_trash() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share"))).join("Trash")
}

fn encode(p: &Path) -> String {
    p.as_os_str().as_bytes().iter().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) { (*b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn decode(t: &str) -> PathBuf {
    let b = t.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| u8::from_str_radix(t.get(i + 1..i + 3)?, 16).ok()).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    OsString::from_vec(out).into()
}

/// The folder where this file's drive begins.
fn top(p: &Path) -> io::Result<PathBuf> {
    let mut at = fs::canonicalize(p.parent().unwrap_or(p))?;
    let dev = at.metadata()?.dev();
    while let Some(up) = at.parent() {
        if up.metadata()?.dev() != dev {
            break;
        }
        at = up.into();
    }
    Ok(at)
}

fn private_dirs(t: &Path) -> io::Result<()> {
    for d in ["files", "info"] {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(t.join(d))?;
    }
    Ok(())
}

pub fn trash(p: &Path) -> io::Result<()> {
    trash_in(p, &home_trash())
}

fn trash_in(p: &Path, home: &Path) -> io::Result<()> {
    let name = p.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let p = fs::canonicalize(p.parent().ok_or(io::ErrorKind::InvalidInput)?)?.join(name);
    private_dirs(home)?;
    if fs::canonicalize(home)?.starts_with(&p) {
        return Err(io::ErrorKind::InvalidInput.into()); // the trash itself is inside
    }
    let mut bin = home.to_path_buf();
    let mut noted = p.clone();
    // a mounted drive itself cannot be moved, and each drive keeps its own trash
    if p.symlink_metadata()?.dev() != home.metadata()?.dev() {
        let t = top(&p)?;
        // SAFETY: a plain system call.
        bin = t.join(format!(".Trash-{}", unsafe { libc::getuid() }));
        if bin.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        private_dirs(&bin)?;
        noted = p.strip_prefix(&t).unwrap_or(&p).into();
    }
    let n = crate::system::now();
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n", encode(&noted), n.year, n.month + 1, n.day, n.hour, n.minute, n.second);
    for i in 1..10_000 {
        let free = numbered(name, i);
        let mut info = free.clone();
        info.push(".trashinfo");
        let info = bin.join("info").join(info);
        // the note comes first and reserves the name
        let mut f = match fs::File::create_new(&info) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        };
        let r = f.write_all(text.as_bytes()).and_then(|_| rename_new(&p, &bin.join("files").join(&free)));
        if let Err(e) = r {
            let _ = fs::remove_file(&info);
            if e.kind() == io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(e);
        }
        return Ok(());
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn note(p: &Path) -> Option<PathBuf> {
    let mut n = p.file_name()?.to_os_string();
    n.push(".trashinfo");
    Some(p.parent()?.parent()?.join("info").join(n))
}

/// Where a thing in the trash came from.
pub fn origin(p: &Path) -> Option<PathBuf> {
    let t = fs::read_to_string(note(p)?).ok()?;
    let from = decode(t.lines().find_map(|l| l.strip_prefix("Path="))?);
    // a drive's trash notes paths from where the drive begins
    Some(if from.is_absolute() { from } else { p.parent()?.parent()?.parent()?.join(from) })
}

pub fn restore(p: &Path) -> io::Result<PathBuf> {
    let to = origin(p).ok_or(io::ErrorKind::NotFound)?;
    let (dir, name) = (to.parent().ok_or(io::ErrorKind::InvalidInput)?, to.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    fs::create_dir_all(dir)?;
    let there = into_free(p, dir, name)?;
    if let Some(n) = note(p) {
        let _ = fs::remove_file(n);
    }
    Ok(there)
}

/// Deletes for good. Only things that lie directly in a trash's "files" folder.
pub fn erase(p: &Path) -> io::Result<()> {
    let bin = p.parent().filter(|d| d.file_name() == Some(OsStr::new("files"))).and_then(Path::parent);
    let ours = bin.is_some_and(|b| *b == *home_trash() || b.file_name().is_some_and(|n| n.as_bytes().starts_with(b".Trash-")));
    if !ours || p.file_name().is_none() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    unlock(p);
    remove(p)?;
    if let Some(n) = note(p) {
        let _ = fs::remove_file(n);
    }
    Ok(())
}

/// Folders without write permission could not be emptied.
fn unlock(p: &Path) {
    if let Ok(m) = p.symlink_metadata()
        && m.is_dir()
    {
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(m.mode() | 0o700));
        fs::read_dir(p).into_iter().flatten().flatten().for_each(|e| unlock(&e.path()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("yurt-files-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn text(p: impl AsRef<Path>) -> String {
        fs::read_to_string(p).unwrap()
    }
    #[test]
    fn names_get_numbers() {
        let n = |a: &str, i| numbered(a.as_ref(), i).into_string().unwrap();
        assert_eq!([n("a.jpg", 1), n("a.jpg", 2), n(".conf", 3), n("folder", 2), n("a.b c d e f g h", 2)], ["a.jpg", "a (2).jpg", ".conf (3)", "folder (2)", "a.b c d e f g h (2)"]);
    }
    #[test]
    fn archives() {
        assert_eq!((stem("Photos.ZIP"), stem("a.b.tar.gz"), stem(".zip"), stem("a.txt")), (Some("Photos"), Some("a.b"), None, None));
        let (d, p) = (dir("zip"), Progress::default());
        let at = |n: &str| d.0.join(n);
        for (f, t) in [("@çalış ma.txt", "one"), ("-rf", "two"), ("in/x", "three")] {
            fs::create_dir_all(at(f).parent().unwrap()).unwrap();
            fs::write(at(f), t).unwrap();
        }
        let z = compress(&[at("@çalış ma.txt"), at("-rf"), at("in")], &d.0, "Archive", &p).unwrap();
        assert_eq!(z, at("Archive.zip"));
        let e = extract(&z, &d.0, &p).unwrap();
        assert_eq!((e.clone(), text(e.join("@çalış ma.txt")), text(e.join("-rf")), text(e.join("in/x"))), (at("Archive"), "one".into(), "two".into(), "three".into()));
        assert_eq!(extract(&z, &d.0, &p).unwrap(), at("Archive (2)"));
        // one folder inside comes out as itself, and never over the old one
        let z = compress(&[at("in")], &d.0, "", &p).unwrap();
        assert_eq!((z.clone(), extract(&z, &d.0, &p).unwrap()), (at("in.zip"), at("in (2)")));
        fs::write(at("bad.zip"), "no archive").unwrap();
        assert!(extract(&at("bad.zip"), &d.0, &p).is_err() && !at("bad").exists());
        // names that point outside stay inside or are refused
        fs::create_dir(at("deep")).unwrap();
        fs::write(at("evil.tar"), tar("../../outside", b"x")).unwrap();
        let _ = extract(&at("evil.tar"), &at("deep"), &p);
        assert!(!at("outside").exists() && !d.0.parent().unwrap().join("outside").exists());
        assert!(!fs::read_dir(&d.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".yurt")));
    }
    fn tar(name: &str, what: &[u8]) -> Vec<u8> {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[124..135].copy_from_slice(format!("{:011o}", what.len()).as_bytes());
        h[136..147].copy_from_slice(b"00000000000");
        h[148..156].fill(b' ');
        h[156] = b'0';
        h[257..262].copy_from_slice(b"ustar");
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        let mut v = h.to_vec();
        v.extend(what);
        v.resize(512 * 4, 0);
        v
    }
    #[test]
    fn nothing_is_replaced() {
        let d = dir("keep");
        let (a, b, p) = (d.0.join("a"), d.0.join("b"), Progress::default());
        fs::create_dir_all(a.join("in/deep")).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("x.txt"), "new").unwrap();
        fs::write(b.join("x.txt"), "old").unwrap();
        fs::write(a.join("in/deep/y"), "y").unwrap();
        std::os::unix::fs::symlink("/nowhere", a.join("in/link")).unwrap();
        assert_eq!(bring(&a.join("x.txt"), &b, false, &p).unwrap(), b.join("x (2).txt"));
        assert_eq!((text(b.join("x.txt")), text(b.join("x (2).txt")), text(a.join("x.txt"))), ("old".into(), "new".into(), "new".into()));
        bring(&a.join("x.txt"), &b, true, &p).unwrap();
        assert!(!a.join("x.txt").exists() && text(b.join("x (3).txt")) == "new" && text(b.join("x.txt")) == "old");
        bring(&a.join("in"), &b, false, &p).unwrap();
        assert_eq!(text(b.join("in/deep/y")), "y");
        assert_eq!(fs::read_link(b.join("in/link")).unwrap(), Path::new("/nowhere"));
        // a folder into itself, and names that are taken or make no sense
        assert!(bring(&a, &a.join("in"), false, &p).is_err() && bring(&a, &a.join("in"), true, &p).is_err());
        assert!(rename(&b.join("x (2).txt"), "x.txt").is_err() && rename(&b.join("x.txt"), "../z").is_err() && rename(&b.join("x.txt"), " ").is_err());
        assert_eq!(text(b.join("x.txt")), "old");
        // nothing half finished stays behind
        assert!(fs::read_dir(&b).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".yurt")));
    }
    #[test]
    fn stopping_leaves_no_half_copy() {
        let d = dir("stop");
        fs::write(d.0.join("big"), vec![1u8; 1 << 20]).unwrap();
        fs::create_dir(d.0.join("to")).unwrap();
        let p = Progress::default();
        p.stop.store(true, Relaxed);
        assert!(bring(&d.0.join("big"), &d.0.join("to"), false, &p).is_err());
        assert_eq!(fs::read_dir(d.0.join("to")).unwrap().count(), 0);
        assert!(d.0.join("big").exists());
    }
    #[test]
    fn trash_and_back() {
        let d = dir("trash");
        let (bin, f) = (d.0.join("Trash"), d.0.join("tatil %1 ğ.txt"));
        for t in ["one", "two"] {
            fs::write(&f, t).unwrap();
            trash_in(&f, &bin).unwrap();
            assert!(!f.exists());
        }
        let (a, b) = (bin.join("files/tatil %1 ğ.txt"), bin.join("files/tatil %1 ğ (2).txt"));
        assert_eq!(origin(&a).unwrap(), fs::canonicalize(&d.0).unwrap().join("tatil %1 ğ.txt"));
        restore(&b).unwrap();
        assert_eq!(text(&f), "two");
        // the place is taken now
        assert_eq!(text(restore(&a).unwrap()), "one");
        assert_eq!(text(&f), "two");
        assert_eq!(fs::read_dir(bin.join("info")).unwrap().count(), 0);
        assert!(trash_in(&d.0, &bin).is_err(), "the folder that holds the trash");
    }
    #[test]
    fn only_trash_is_erased() {
        let d = dir("erase");
        fs::create_dir_all(d.0.join("files")).unwrap();
        fs::write(d.0.join("files/x"), "x").unwrap();
        assert!(erase(&d.0.join("files/x")).is_err() && erase(&d.0).is_err() && erase(Path::new("/")).is_err());
        assert!(d.0.join("files/x").exists());
        let bin = d.0.join(".Trash-7");
        fs::create_dir_all(bin.join("files/locked/in")).unwrap();
        fs::create_dir_all(bin.join("info")).unwrap();
        fs::set_permissions(bin.join("files/locked"), fs::Permissions::from_mode(0o500)).unwrap();
        erase(&bin.join("files/locked")).unwrap();
        assert!(!bin.join("files/locked").exists());
    }
}
