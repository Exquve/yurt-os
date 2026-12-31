//! Files: folders, pictures, copying, trash and USB drives.
use crate::{apps, config::Config, draw::{Color, Photo, Rect, Weight}, icons, lang::Lang, window::{App, CARD, Cx, DARK, Keysym, Ui, Wake}};
use drives::Drive;
use ops::Progress;
use std::{collections::{HashMap, HashSet, VecDeque}, fs, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex, atomic::Ordering::Relaxed, mpsc::{Receiver, Sender, channel}}, time::{Duration, SystemTime}};

mod drives;
pub mod ops;

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Go(PathBuf),
    Trash,
    Drive(Drive),
    Eject(Drive),
    Back,
    Forward,
    Find,
    NewFolder,
    Item(usize),
    Ground,
    Stop,
    Menu(Do),
    /// The button with the ways to show a folder
    Views,
    Sort(Sort),
}

/// What the menu of the right mouse button offers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    NewFolder,
    NewText,
    Hidden,
    Restore,
    Erase,
    Empty,
    Extract,
    Compress,
    Show(View),
    Order(Sort),
}

/// How a folder is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Large,
    Small,
    List,
}
const VIEWS: [(View, &str, &str, &str); 3] = [(View::Large, "large", "Large pictures", "Ctrl+1"), (View::Small, "small", "Small pictures", "Ctrl+2"), (View::List, "list", "List", "Ctrl+3")];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Name,
    Date,
    Size,
    Kind,
}
const SORTS: [(Sort, &str, &str); 4] = [(Sort::Name, "name", "Name"), (Sort::Date, "date", "Date"), (Sort::Size, "size", "Size"), (Sort::Kind, "kind", "Kind")];

/// The size of a tile and the way to the next one.
struct Grid {
    tile: (f32, f32),
    step: (f32, f32),
}
impl View {
    /// `wide` is all the room of a row.
    fn grid(self, wide: f32) -> Grid {
        match self {
            View::Large => Grid { tile: TILE, step: (226.0, 206.0) },
            View::Small => Grid { tile: (104.0, 67.0), step: (122.0, 120.0) },
            View::List => Grid { tile: (wide, 40.0), step: (wide, 42.0) },
        }
    }
}

#[derive(Clone)]
struct Item {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
    /// Last change, in seconds since 1970
    time: i64,
}

enum News {
    Photo(PathBuf, Option<Photo>),
    /// Problem, and what to select
    Done(Option<String>, Vec<PathBuf>),
    Mounted(Result<PathBuf, String>),
}

#[derive(PartialEq, Clone)]
enum Typing {
    No,
    Find,
    /// A new name for this file
    Name(PathBuf),
}

pub struct Files {
    home: PathBuf,
    at: PathBuf,
    trash: bool,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    items: Vec<Item>,
    seen_at: Option<SystemTime>,
    chosen: HashSet<PathBuf>,
    last: Option<PathBuf>,
    hidden: bool,
    typing: Typing,
    input: String,
    /// The ending of a name that is being changed
    tail: String,
    marked: bool,
    clip: Option<(bool, Vec<PathBuf>)>,
    /// Show the button for pasting
    offer: bool,
    menu: Option<((f32, f32), Vec<Do>)>,
    /// Erasing asks once more
    sure: bool,
    message: Option<String>,
    counts: HashMap<PathBuf, usize>,
    photos: HashMap<PathBuf, Option<Photo>>,
    want: Option<Arc<Wanted>>,
    drives: Vec<Drive>,
    work: Option<Arc<Progress>>,
    news: (Sender<News>, Receiver<News>),
    apps: Option<Vec<(apps::App, String)>>,
    cols: usize,
    view: View,
    sort: Sort,
    /// The other way round
    turned: bool,
}

/// Pictures that are on the screen and still missing. What was scrolled past is not in it any more.
#[derive(Default)]
struct Wanted {
    list: Mutex<(VecDeque<PathBuf>, HashSet<PathBuf>)>,
    news: Condvar,
}
impl Wanted {
    fn clear(&self) {
        self.list.lock().iter_mut().for_each(|l| l.0.clear());
    }
    fn add(&self, p: &Path) {
        if let Ok(mut l) = self.list.lock()
            && !l.1.contains(p)
        {
            l.0.push_back(p.into());
            self.news.notify_one();
        }
    }
    fn next(&self) -> Option<PathBuf> {
        let mut l = self.news.wait_while(self.list.lock().ok()?, |l| l.0.is_empty()).ok()?;
        let p = l.0.pop_front()?;
        l.1.insert(p.clone());
        Some(p)
    }
    fn done(&self, p: &Path) {
        self.list.lock().iter_mut().for_each(|l| {
            l.1.remove(p);
        });
    }
}

const TILE: (f32, f32) = (206.0, 132.0);

/// Free and full size of the drive a path is on.
pub fn space(p: &Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(p.to_str()?).ok()?;
    // SAFETY: a valid text and a structure on this stack that the call fills in.
    unsafe {
        let mut s = std::mem::zeroed::<libc::statvfs>();
        (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| (s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize))
    }
}

/// The app that opens a file, the user's choice first.
pub fn opener(p: &Path, all: &[(apps::App, String)]) -> Option<apps::App> {
    let kind = match mime(&ending(p)) {
        "application/octet-stream" if ops::is_text(p) => "text/plain",
        k => k,
    };
    let opens = |k: &str| all.iter().find(|a| a.1.split(';').any(|m| m == k)).map(|a| a.0.clone());
    opens(kind).or_else(|| kind.starts_with("text/").then(|| opens("text/plain")).flatten())
}

/// A sign for a file by its name alone.
pub fn sign(name: &str, folder: bool) -> &'static str {
    match mime(&ending(Path::new(name))) {
        _ if folder => icons::FOLDER,
        k if k.starts_with("image/") => icons::PICTURE,
        k if k.starts_with("audio/") => icons::MUSIC,
        k if k.starts_with("video/") => icons::VIDEO,
        _ => icons::DOCUMENT,
    }
}

fn ending(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// The standard name of a file type, for finding an app that opens it.
fn mime(end: &str) -> &'static str {
    match end {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "html" | "htm" => "text/html",
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ts" | "m2ts" | "mts" => "video/mp2t",
        "mpg" | "mpeg" => "video/mpeg",
        "3gp" => "video/3gpp",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "opus" => "audio/opus",
        "flac" => "audio/flac",
        "wav" => "audio/x-wav",
        "aac" => "audio/aac",
        "ogv" => "video/ogg",
        "m4a" => "audio/mp4",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "txt" | "md" | "log" | "conf" | "ini" | "csv" | "json" | "xml" | "sh" | "py" | "rs" | "c" | "js" | "css" | "h" | "cpp" | "cs" | "java" | "kt" | "go" | "php" | "rb" | "lua" | "luau" | "sql" | "toml" | "yaml" | "yml" | "cfg" | "properties" | "bat" | "ps1" | "srt" | "vtt" | "desktop" | "service" | "diff" | "patch" | "tex" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn look(i: &Item) -> (&'static str, Color) {
    match mime(&ending(&i.path)).split('/').next() {
        _ if i.dir => (icons::FOLDER, Color::ACCENT),
        _ if ops::is_archive(&i.name) => (icons::MODULES, Color(196, 164, 118, 1.0)),
        Some("image") => (icons::PICTURE, Color(143, 167, 217, 1.0)),
        Some("audio") => (icons::MUSIC, Color(95, 190, 140, 1.0)),
        Some("video") => (icons::VIDEO, Color(217, 125, 165, 1.0)),
        _ => (icons::DOCUMENT, Color::SOFT),
    }
}

/// What kind of thing it is, in words.
fn kind(i: &Item) -> &'static str {
    match mime(&ending(&i.path)).split('/').next() {
        _ if i.dir => "Folder",
        _ if ops::is_archive(&i.name) => "Archive",
        Some("image") => "Picture",
        Some("audio") => "Song",
        Some("video") => "Video",
        Some("text") => "Text file",
        _ if ending(&i.path) == "pdf" => "PDF",
        _ if mime(&ending(&i.path)) != "application/octet-stream" => "Document",
        _ => "File",
    }
}

/// Folders stay first. Equal ones keep the order of their names.
fn sort(v: &mut [Item], by: Sort, turned: bool) {
    v.sort_by_cached_key(|i| natural(&apps::fold(&i.name)));
    match by {
        Sort::Name => {}
        Sort::Date => v.sort_by_key(|i| std::cmp::Reverse(i.time)),
        Sort::Size => v.sort_by_key(|i| std::cmp::Reverse(if i.dir { 0 } else { i.size })),
        Sort::Kind => v.sort_by_cached_key(|i| (kind(i), ending(&i.path))),
    }
    if turned {
        v.reverse();
    }
    v.sort_by_key(|i| !i.dir);
}

fn list(dir: &Path, hidden: bool) -> std::io::Result<Vec<Item>> {
    use std::os::unix::fs::MetadataExt;
    let mut v: Vec<Item> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !hidden {
                return None;
            }
            // a link shows what it leads to
            let m = fs::metadata(e.path()).or_else(|_| e.metadata()).ok()?;
            Some(Item { path: e.path(), name, dir: m.is_dir(), size: m.len(), time: m.mtime() })
        })
        .collect();
    sort(&mut v, Sort::Name, false);
    Ok(v)
}

fn is_picture(p: &Path) -> bool {
    matches!(ending(p).as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif")
}

/// The pictures of a folder, by name.
pub fn pictures(dir: &Path) -> Vec<PathBuf> {
    list(dir, false).unwrap_or_default().into_iter().filter(|i| !i.dir && is_picture(&i.path)).map(|i| i.path).collect()
}

/// "2" comes before "10".
fn natural(t: &str) -> String {
    let (mut out, mut digits) = (String::new(), String::new());
    for c in t.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out += &format!("{digits:0>12}");
            digits.clear();
        }
        out.push(c);
    }
    out
}

impl Files {
    pub fn new(wake: &Wake, _: &Lang, to: Option<PathBuf>) -> Self {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or("/".into()));
        let news = channel();
        let c = Config::load();
        let order = c.order.trim_start_matches('-');
        let mut f = Files {
            at: home.clone(), home, trash: false, back: vec![], forward: vec![], items: vec![], seen_at: None, chosen: HashSet::new(), last: None, hidden: false,
            typing: Typing::No, input: String::new(), tail: String::new(), marked: false, offer: false, clip: None, menu: None, sure: false, message: None, counts: HashMap::new(), photos: HashMap::new(), want: None,
            drives: drives::list(), work: None, news, apps: None, cols: 4,
            view: VIEWS.iter().find(|v| v.1 == c.files).map_or(View::Large, |v| v.0),
            sort: SORTS.iter().find(|s| s.1 == order).map_or(Sort::Name, |s| s.0),
            turned: c.order.starts_with('-'),
        };
        f.want = f.painter(wake);
        f.trash = to.as_deref() == Some(Path::new("trash"));
        // a file opens its folder and is chosen
        let to = to.and_then(|t| fs::canonicalize(t.to_str().and_then(|t| t.strip_prefix("file://")).map_or(t.clone(), PathBuf::from)).ok());
        match to {
            Some(t) if t.is_dir() => f.at = t,
            Some(t) => {
                f.at = t.parent().map_or(f.home.clone(), Path::to_path_buf);
                f.chosen.insert(t);
            }
            None => {}
        }
        f.read();
        f
    }

    /// One worker makes the small pictures, so a folder full of photos never blocks the window.
    fn painter(&self, wake: &Wake) -> Option<Arc<Wanted>> {
        let (news, wake) = (self.news.0.clone(), wake.copy()?);
        let want = Arc::new(Wanted::default());
        let mine = want.clone();
        std::thread::spawn(move || {
            while let Some(p) = mine.next() {
                let photo = Photo::load(&p, TILE.0 as i32, TILE.1 as i32);
                // the full picture was large; give that memory back
                // SAFETY: a plain library call.
                unsafe { libc::malloc_trim(0) };
                if news.send(News::Photo(p, photo)).is_err() {
                    return;
                }
                wake.now();
            }
        });
        Some(want)
    }

    fn read(&mut self) {
        if self.trash {
            self.items = self.trash_dirs().iter().flat_map(|d| list(d, true).unwrap_or_default()).collect();
            self.seen_at = None;
        } else {
            self.seen_at = fs::metadata(&self.at).and_then(|m| m.modified()).ok();
            match list(&self.at, self.hidden) {
                Ok(v) => self.items = v,
                Err(e) => {
                    self.items.clear();
                    self.message = Some(e.to_string());
                }
            }
        }
        sort(&mut self.items, self.sort, self.turned);
        self.counts.clear();
        let there: HashSet<&PathBuf> = self.items.iter().map(|i| &i.path).collect();
        self.chosen.retain(|c| there.contains(c));
        if self.photos.len() > 400 {
            self.photos.clear();
        }
    }

    fn trash_dirs(&self) -> Vec<PathBuf> {
        // SAFETY: a plain system call.
        let own = format!(".Trash-{}", unsafe { libc::getuid() });
        std::iter::once(ops::home_trash()).chain(self.drives.iter().filter_map(|d| Some(d.at.as_ref()?.join(&own)))).map(|t| t.join("files")).collect()
    }

    fn go(&mut self, to: PathBuf, cx: &mut Cx) {
        if !self.trash {
            self.back.push(self.at.clone());
        }
        self.forward.clear();
        self.enter(to, cx);
    }

    fn enter(&mut self, to: PathBuf, cx: &mut Cx) {
        // the usual folders appear when they are first needed
        if to.parent() == Some(&self.home) && !to.exists() && PLACES.iter().any(|p| to.ends_with(p.0)) {
            let _ = fs::create_dir(&to);
        }
        self.at = to;
        self.trash = false;
        self.settle(cx);
    }

    fn settle(&mut self, cx: &mut Cx) {
        *cx.scroll = 0.0;
        self.typing = Typing::No;
        self.input.clear();
        self.chosen.clear();
        self.last = None;
        self.read();
    }

    /// What is shown: everything, or what fits the typed text.
    fn shown(&self) -> Vec<usize> {
        let t = if self.typing == Typing::Find { apps::fold(self.input.trim()) } else { String::new() };
        (0..self.items.len()).filter(|i| t.is_empty() || apps::fold(&self.items[*i].name).contains(&t)).collect()
    }

    fn open(&mut self, i: usize, cx: &mut Cx) {
        let Some(it) = self.items.get(i).cloned() else { return };
        if self.trash {
            return;
        }
        if it.dir {
            return self.go(it.path, cx);
        }
        if ops::is_archive(&it.name) {
            return self.run(Do::Extract, cx);
        }
        let all = self.apps.get_or_insert_with(|| apps::with_types(&Config::load().language));
        match opener(&it.path, all) {
            Some(a) => crate::sleep::start(&a, Some(it.path.to_string_lossy().into_owned())),
            None => self.message = Some(cx.lang.t("No installed app opens this file").into()),
        }
    }

    /// Runs file work beside the window, one after another.
    fn work(&mut self, cx: &Cx, f: impl FnOnce(&Progress) -> (Vec<PathBuf>, Option<std::io::Error>) + Send + 'static) {
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        let p = Arc::new(Progress::default());
        self.work = Some(p.clone());
        let secret = cx.lang.t("This archive is locked with a password").to_string();
        let (full, busy) = (cx.lang.t("The drive is full").to_string(), cx.lang.t("That did not work: {n}").to_string());
        std::thread::spawn(move || {
            let (made, e) = f(&p);
            let e = e.filter(|e| e.kind() != std::io::ErrorKind::Interrupted);
            let _ = tx.send(News::Done(e.map(|e| if e.kind() == std::io::ErrorKind::StorageFull { full } else if e.to_string() == "password" { secret } else { busy.replace("{n}", &e.to_string()) }), made));
            wake.now();
        });
    }

    /// One after another; the first problem ends it, and what is done stays.
    fn each(list: Vec<PathBuf>, mut f: impl FnMut(&Path) -> std::io::Result<Option<PathBuf>>) -> (Vec<PathBuf>, Option<std::io::Error>) {
        let mut made = vec![];
        for p in list {
            match f(&p) {
                Ok(m) => made.extend(m),
                Err(e) => return (made, Some(e)),
            }
        }
        (made, None)
    }

    fn chosen(&self) -> Vec<PathBuf> {
        self.items.iter().filter(|i| self.chosen.contains(&i.path)).map(|i| i.path.clone()).collect()
    }

    fn run(&mut self, d: Do, cx: &mut Cx) {
        let mine = self.chosen();
        let free = self.work.is_none();
        match d {
            Do::Open => {
                if let Some(i) = self.items.iter().position(|i| self.chosen.contains(&i.path)) {
                    self.open(i, cx);
                }
            }
            Do::Cut | Do::Copy if !mine.is_empty() && !self.trash => (self.clip, self.offer) = (Some((d == Do::Cut, mine)), true),
            Do::Paste if free && !self.trash => {
                let Some((cut, list)) = self.clip.clone() else { return };
                self.offer = false;
                if cut {
                    self.clip = None;
                }
                let to = self.at.clone();
                self.work(cx, move |p| {
                    p.all.store(list.iter().map(|l| ops::weigh(l, &p.stop)).sum(), Relaxed);
                    Self::each(list, |f| ops::bring(f, &to, cut, p).map(Some))
                });
            }
            Do::Rename => {
                if let [one] = &mine[..] {
                    self.input = one.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    // the ending stays unless the user goes there
                    let dot = self.input.rfind('.').filter(|d| *d > 0 && !one.is_dir()).unwrap_or(self.input.len());
                    self.tail = self.input.split_off(dot);
                    self.marked = true;
                    self.typing = Typing::Name(one.clone());
                }
            }
            Do::NewFolder if !self.trash => match ops::new_folder(&self.at, cx.lang.t("New folder")) {
                Ok(p) => {
                    self.read();
                    self.chosen = HashSet::from([p]);
                    self.run(Do::Rename, cx);
                }
                Err(e) => self.message = Some(e.to_string()),
            },
            Do::NewText if !self.trash => match ops::new_text(&self.at, &format!("{}.txt", cx.lang.t("New text"))) {
                Ok(p) => {
                    self.read();
                    self.chosen = HashSet::from([p]);
                    self.run(Do::Rename, cx);
                }
                Err(e) => self.message = Some(e.to_string()),
            },
            Do::Trash if free && !mine.is_empty() && !self.trash => self.work(cx, move |_| Self::each(mine, |f| ops::trash(f).map(|_| None))),
            Do::Extract if free && !self.trash => {
                let to = self.at.clone();
                let all: Vec<PathBuf> = mine.into_iter().filter(|p| ops::is_archive(&p.to_string_lossy())).collect();
                if !all.is_empty() {
                    self.work(cx, move |p| Self::each(all, |f| ops::extract(f, &to, p).map(Some)));
                }
            }
            Do::Compress if free && !self.trash && !mine.is_empty() => {
                let (to, name) = (self.at.clone(), cx.lang.t("Archive").to_string());
                self.work(cx, move |p| match ops::compress(&mine, &to, &name, p) {
                    Ok(f) => (vec![f], None),
                    Err(e) => (vec![], Some(e)),
                });
            }
            Do::Restore if free && self.trash => self.work(cx, move |_| Self::each(mine, |f| ops::restore(f).map(|_| None))),
            Do::Erase | Do::Empty if free && self.trash => {
                if !self.sure {
                    self.sure = true;
                    self.message = Some(cx.lang.t("This cannot be undone. Choose it again to delete for good").into());
                    return;
                }
                (self.sure, self.message) = (false, None);
                let list = if d == Do::Empty { self.items.iter().map(|i| i.path.clone()).collect() } else { mine };
                self.work(cx, move |_| Self::each(list, |f| ops::erase(f).map(|_| None)));
            }
            Do::Show(v) => {
                self.view = v;
                *cx.scroll = 0.0;
                let _ = crate::config::save("files", VIEWS.iter().find(|x| x.0 == v).map_or("large", |x| x.1));
            }
            Do::Order(s) => {
                // the same once more turns it round
                self.turned = self.sort == s && !self.turned;
                self.sort = s;
                sort(&mut self.items, s, self.turned);
                *cx.scroll = 0.0;
                let name = SORTS.iter().find(|x| x.0 == s).map_or("name", |x| x.1);
                let _ = crate::config::save("order", &format!("{}{name}", if self.turned { "-" } else { "" }));
            }
            Do::Hidden => {
                self.hidden = !self.hidden;
                self.read();
            }
            _ => {}
        }
        if !matches!(d, Do::Erase | Do::Empty) {
            self.sure = false;
        }
    }

    fn choose(&mut self, i: usize, cx: &Cx) {
        let Some(p) = self.items.get(i).map(|i| i.path.clone()) else { return };
        if cx.shift
            && let Some(from) = self.last.as_ref().and_then(|l| self.items.iter().position(|x| x.path == *l))
        {
            let range = from.min(i)..=from.max(i);
            self.chosen = self.shown().into_iter().filter(|x| range.contains(x)).map(|x| self.items[x].path.clone()).collect();
            return;
        }
        if cx.ctrl {
            if !self.chosen.remove(&p) {
                self.chosen.insert(p.clone());
            }
        } else {
            self.chosen = HashSet::from([p.clone()]);
        }
        self.last = Some(p);
    }

    /// Ends typing a name and gives it to the file.
    fn named(&mut self, cx: &Cx) {
        let Typing::Name(p) = std::mem::replace(&mut self.typing, Typing::No) else { return };
        match ops::rename(&p, &(std::mem::take(&mut self.input) + &std::mem::take(&mut self.tail))) {
            Ok(new) => {
                self.read();
                self.chosen = HashSet::from([new.clone()]);
                self.last = Some(new);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => self.message = Some(cx.lang.t("Something here already has this name").into()),
            Err(e) => self.message = Some(cx.lang.tn("That did not work: {n}", e)),
        }
        self.input.clear();
    }

    fn side(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        let mut y = 24.0;
        let mut row = |ui: &mut Ui<Act>, icon, name: &str, on: bool, a: Act, eject: Option<Act>| {
            let r = Rect::new(14.0, y, 202.0, 44.0);
            let over = ui.hit(r, a);
            if on || over {
                ui.round(r, 22.0, Color::TEXT.alpha(if on { 0.13 } else { 0.06 }));
            }
            ui.icon(icon, 20.0, 28.0, y + 12.0, if on { Color::ACCENT } else { Color::SOFT });
            let name = ui.fit(name, Weight::Semi, 16.0, if eject.is_some() { 112.0 } else { 140.0 });
            ui.text(&name, if on { Weight::Semi } else { Weight::Medium }, 16.0, 60.0, y + 22.0, Color::TEXT);
            if let Some(e) = eject {
                let b = Rect::new(178.0, y + 6.0, 32.0, 32.0);
                if ui.hit(b, e) {
                    ui.round(b, 16.0, Color::PALE);
                }
                ui.icon(icons::EJECT, 16.0, b.x + 8.0, b.y + 8.0, Color::SOFT);
            }
            y += 46.0;
        };
        let at = |p: &Path| !self.trash && self.at == p;
        row(ui, icons::HOME, l.t("Home"), at(&self.home), Act::Go(self.home.clone()), None);
        for (dir, icon) in PLACES {
            let p = self.home.join(dir);
            row(ui, icon, l.t(dir), at(&p), Act::Go(p.clone()), None);
        }
        row(ui, icons::TRASH, l.t("Trash"), self.trash, Act::Trash, None);
        for d in &self.drives {
            let on = !self.trash && d.at.as_ref().is_some_and(|p| self.at.starts_with(p));
            row(ui, icons::USB, &d.name, on, Act::Drive(d.clone()), d.at.is_some().then(|| Act::Eject(d.clone())));
        }
    }

    fn note(&mut self, i: usize, l: &Lang) -> String {
        let it = &self.items[i];
        if !it.dir {
            return l.size(it.size);
        }
        let n = *self.counts.entry(it.path.clone()).or_insert_with(|| fs::read_dir(&it.path).map_or(0, |d| d.flatten().filter(|e| !e.file_name().as_encoded_bytes().starts_with(b".")).count()));
        match n {
            0 => l.t("Empty").to_string(),
            1 => l.t("1 file").to_string(),
            n => l.tn("{n} files", n),
        }
    }

    /// The picture or the sign of a file.
    fn face(&self, ui: &mut Ui<Act>, i: usize, r: Rect, radius: f32, sign: f32) {
        let it = &self.items[i];
        if is_picture(&it.path)
            && !it.dir
            && !self.photos.contains_key(&it.path)
            && let Some(w) = &self.want
        {
            w.add(&it.path);
        }
        if let Some(Some(p)) = self.photos.get(&it.path) {
            return ui.photo(p, r, radius);
        }
        let (icon, c) = look(it);
        if self.view != View::List {
            ui.round(r, radius, CARD);
        }
        ui.icon(icon, sign, r.x + (r.w - sign) / 2.0, r.y + (r.h - sign) / 2.0, c);
    }

    /// Where the columns of the list end: size, date, kind. What has no room is left out.
    fn columns(r: Rect) -> [Option<f32>; 3] {
        let end = r.x + r.w - 16.0;
        [Some(end), (r.w > 520.0).then_some(end - 110.0), (r.w > 700.0).then_some(end - 330.0)]
    }

    fn row(&mut self, ui: &mut Ui<Act>, i: usize, r: Rect, now: &crate::system::Now) {
        let l = ui.lang;
        let (on, naming) = (self.chosen.contains(&self.items[i].path), self.typing == Typing::Name(self.items[i].path.clone()));
        let cut = self.clip.as_ref().is_some_and(|c| c.0 && c.1.contains(&self.items[i].path));
        let over = ui.hit(r, Act::Item(i));
        if on || over {
            ui.round(r, 14.0, if on { Color::ACCENT.alpha(0.28) } else { Color::TEXT.alpha(0.06) });
        }
        ui.cv.alpha = if cut { 0.45 } else { 1.0 };
        let mid = r.y + r.h / 2.0;
        self.face(ui, i, Rect::new(r.x + 10.0, mid - 13.0, 40.0, 26.0), 7.0, 24.0);
        let [_, date, what] = Self::columns(r);
        let start = r.x + 62.0;
        let room = what.map_or(date.map_or(r.x + r.w - 130.0, |d| d - 150.0), |w| w - 120.0) - start - 16.0;
        if naming {
            ui.field_with(Rect::new(start - 14.0, r.y + 1.0, room, r.h - 2.0), None, &self.input, "", &self.tail, self.marked);
        } else {
            let name = ui.fit(&self.items[i].name, Weight::Medium, 16.0, room);
            ui.text(&name, Weight::Medium, 16.0, start, mid, Color::TEXT);
        }
        let note = self.note(i, l);
        ui.right(&note, Weight::Regular, 14.0, r.x + r.w - 16.0, mid, Color::SOFT);
        let it = &self.items[i];
        if let Some(end) = date {
            let t = crate::system::local(it.time);
            let when = if (t.year, t.month, t.day) == (now.year, now.month, now.day) { format!("{} {:02}:{:02}", l.t("Today"), t.hour, t.minute) } else { l.long_date(t.day, t.month, t.year) };
            ui.text(&when, Weight::Regular, 14.0, end - 150.0, mid, Color::SOFT);
        }
        if let Some(at) = what {
            let t = ui.fit(l.t(kind(it)), Weight::Regular, 14.0, 110.0);
            ui.text(&t, Weight::Regular, 14.0, at - 60.0, mid, Color::SOFT);
        }
        ui.cv.alpha = 1.0;
    }

    /// The names of the columns; a click sorts.
    fn titles(&self, ui: &mut Ui<Act>, r: Rect) {
        let l = ui.lang;
        let [size, date, what] = Self::columns(r);
        let all = [(Sort::Name, Some(r.x + 62.0), false), (Sort::Kind, what.map(|x| x - 60.0), false), (Sort::Date, date.map(|x| x - 150.0), false), (Sort::Size, size, true)];
        for (s, x, right) in all {
            let (Some(x), Some(name)) = (x, SORTS.iter().find(|a| a.0 == s).map(|a| l.t(a.2))) else { continue };
            let on = self.sort == s;
            let w = ui.width(name, Weight::Semi, 13.0);
            let x = if right { x - w } else { x };
            let b = Rect::new(x - 10.0, r.y, w + 20.0 + if on { 16.0 } else { 0.0 }, r.h);
            let b = if on && right { Rect { x: b.x - 16.0, ..b } } else { b };
            if ui.hit(b, Act::Sort(s)) {
                ui.round(b, r.h / 2.0, Color::TEXT.alpha(0.06));
            }
            ui.text(name, Weight::Semi, 13.0, x, r.y + r.h / 2.0, if on { Color::TEXT } else { Color::SOFT });
            if on {
                // the arrow points to where the larger ones are
                let up = self.turned == matches!(s, Sort::Name | Sort::Kind);
                ui.icon(if up { icons::UP } else { icons::DOWN }, 13.0, if right { x - 17.0 } else { x + w + 4.0 }, r.y + r.h / 2.0 - 6.5, Color::ACCENT);
            }
        }
    }

    fn small(&mut self, ui: &mut Ui<Act>, i: usize, r: Rect) {
        let it = &self.items[i];
        let (on, naming) = (self.chosen.contains(&it.path), self.typing == Typing::Name(it.path.clone()));
        let cut = self.clip.as_ref().is_some_and(|c| c.0 && c.1.contains(&it.path));
        let over = ui.hit(Rect { h: 104.0, ..r }, Act::Item(i));
        if on || over {
            ui.round(Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, 114.0), 18.0, if on { Color::ACCENT.alpha(0.28) } else { Color::TEXT.alpha(0.06) });
        }
        ui.cv.alpha = if cut { 0.45 } else { 1.0 };
        self.face(ui, i, r, 14.0, 30.0);
        if naming {
            ui.field_with(Rect::new(r.x - 4.0, r.y + 70.0, r.w + 8.0, 34.0), None, &self.input, "", &self.tail, self.marked);
        } else {
            ui.centre(&self.items[i].name, Weight::Medium, 14.0, Rect::new(r.x, r.y + 74.0, r.w, 26.0), Color::TEXT);
        }
        ui.cv.alpha = 1.0;
    }

    fn large(&mut self, ui: &mut Ui<Act>, i: usize, r: Rect) {
        let (x, y) = (r.x, r.y);
        let it = &self.items[i];
        let on = self.chosen.contains(&it.path);
        let cut = self.clip.as_ref().is_some_and(|c| c.0 && c.1.contains(&it.path));
        let over = ui.hit(Rect { h: 192.0, ..r }, Act::Item(i));
        if on || over {
            ui.round(Rect::new(x - 6.0, y - 6.0, TILE.0 + 12.0, 204.0), 24.0, if on { Color::ACCENT.alpha(0.28) } else { Color::TEXT.alpha(0.06) });
        }
        ui.cv.alpha = if cut { 0.45 } else { 1.0 };
        self.face(ui, i, r, 20.0, 46.0);
        let l = ui.lang;
        if self.typing == Typing::Name(it.path.clone()) {
            ui.field_with(Rect::new(x - 4.0, y + 138.0, TILE.0 + 8.0, 40.0), None, &self.input, "", &self.tail, self.marked);
        } else {
            let name = ui.fit(&it.name, Weight::Semi, 16.0, TILE.0 - 12.0);
            ui.text(&name, Weight::Semi, 16.0, x + 6.0, y + 152.0, Color::TEXT);
            let note = self.note(i, l);
            ui.text(&note, Weight::Regular, 14.0, x + 6.0, y + 174.0, Color::SOFT);
        }
        ui.cv.alpha = 1.0;
    }

    fn menu(&self, ui: &mut Ui<Act>) {
        let Some(((x, y), all)) = &self.menu else { return };
        let l = ui.lang;
        let h = all.len() as f32 * 40.0 + 16.0;
        let r = Rect::new((x / ui.s).min(ui.w - 262.0), (y / ui.s).min(ui.h - h - 10.0).max(10.0), 250.0, h);
        // a click beside the menu only closes it
        ui.hit(Rect::new(0.0, 0.0, ui.w, ui.h), Act::Ground);
        ui.round(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 21.0, Color::EDGE);
        ui.round(r, 20.0, Color(24, 42, 47, 1.0));
        for (i, d) in all.iter().enumerate() {
            let b = Rect::new(r.x + 8.0, r.y + 8.0 + i as f32 * 40.0, r.w - 16.0, 40.0);
            if ui.hit(b, Act::Menu(*d)) {
                ui.round(b, 14.0, Color::TEXT.alpha(0.1));
            }
            let (t, keys) = match d {
                Do::Open => (l.t("Open"), "Enter"),
                Do::Cut => (l.t("Cut"), "Ctrl+X"),
                Do::Copy => (l.t("Copy"), "Ctrl+C"),
                Do::Paste => (l.t("Paste"), "Ctrl+V"),
                Do::Rename => (l.t("Rename"), "F2"),
                Do::Trash => (l.t("Move to trash"), "Del"),
                Do::Extract => (l.t("Extract here"), ""),
                Do::Compress => (l.t("Compress"), ""),
                Do::NewFolder => (l.t("New folder"), ""),
                Do::NewText => (l.t("New text"), ""),
                Do::Hidden if self.hidden => (l.t("Leave out hidden files"), "Ctrl+H"),
                Do::Hidden => (l.t("Show hidden files"), "Ctrl+H"),
                Do::Restore => (l.t("Put back"), ""),
                Do::Erase => (l.t("Delete for good"), ""),
                Do::Empty => (l.t("Empty the trash"), ""),
                Do::Show(v) => VIEWS.iter().find(|x| x.0 == *v).map_or(("", ""), |x| (l.t(x.2), x.3)),
                Do::Order(s) => SORTS.iter().find(|x| x.0 == *s).map_or(("", ""), |x| (l.t(x.2), "")),
            };
            let c = if matches!(d, Do::Erase | Do::Empty) { Color::ACCENT } else { Color::TEXT };
            let sign = match d {
                Do::Show(View::Large) => Some((icons::TILES, *d == Do::Show(self.view))),
                Do::Show(View::Small) => Some((icons::GRID, *d == Do::Show(self.view))),
                Do::Show(View::List) => Some((icons::LIST, *d == Do::Show(self.view))),
                Do::Order(s) if self.sort == *s => Some((if self.turned == matches!(s, Sort::Name | Sort::Kind) { icons::UP } else { icons::DOWN }, true)),
                Do::Order(_) => Some(("", false)),
                _ => None,
            };
            if let Some((icon, on)) = sign {
                ui.icon(icon, 18.0, b.x + 14.0, b.y + 11.0, if on { Color::ACCENT } else { Color::SOFT });
            }
            if *d == Do::Order(Sort::Name) {
                ui.round(Rect::new(b.x + 14.0, b.y - 0.5, b.w - 28.0, 1.0), 0.0, Color::PALE);
            }
            ui.text(t, Weight::Medium, 16.0, b.x + if sign.is_some() { 44.0 } else { 14.0 }, b.y + 20.0, c);
            ui.right(keys, Weight::Regular, 13.0, b.x + b.w - 12.0, b.y + 20.0, Color::SOFT);
        }
    }
}

const PLACES: [(&str, &str); 5] = [("Downloads", icons::DOWNLOAD), ("Documents", icons::DOCUMENT), ("Pictures", icons::PICTURE), ("Music", icons::MUSIC), ("Videos", icons::VIDEO)];

impl App for Files {
    type Act = Act;
    const ID: &'static str = "yurt-files";
    const SIZE: (f32, f32) = (1180.0, 720.0);
    fn title(&self) -> &'static str {
        "Files"
    }
    fn every(&self) -> Option<Duration> {
        Some(Duration::from_millis(if self.work.is_some() { 200 } else { 2000 }))
    }
    fn tick(&mut self, _: &mut Cx) -> bool {
        let now = drives::list();
        let mut news = self.work.is_some() || now != self.drives;
        self.drives = now;
        // a drive that was pulled out, or a folder another program deleted
        while !self.trash && !self.at.is_dir() && self.at.pop() {
            news = true;
        }
        let changed = if self.trash { self.trash_dirs().iter().map(|d| fs::read_dir(d).map_or(0, Iterator::count)).sum::<usize>() != self.items.len() } else { fs::metadata(&self.at).and_then(|m| m.modified()).ok() != self.seen_at };
        if changed && !matches!(self.typing, Typing::Name(_)) {
            self.read();
            news = true;
        }
        news
    }
    fn woke(&mut self, cx: &mut Cx) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Photo(p, photo) => {
                    if let Some(w) = &self.want {
                        w.done(&p);
                    }
                    self.photos.insert(p, photo);
                }
                News::Done(e, made) => {
                    self.work = None;
                    self.message = e;
                    self.read();
                    if !made.is_empty() {
                        self.chosen = made.into_iter().collect();
                    }
                }
                News::Mounted(Ok(p)) => {
                    self.drives = drives::list();
                    if p != Path::new("") {
                        self.go(p, cx);
                    }
                }
                News::Mounted(Err(e)) => {
                    eprintln!("yurt-shell: {e}");
                    self.message = Some(cx.lang.t("The drive is still in use or cannot be opened").into());
                }
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        if let Some(w) = &self.want {
            w.clear();
        }
        let l = ui.lang;
        ui.clip(Some(Rect::new(0.0, 0.0, 230.0, ui.h)));
        ui.round(Rect::new(1.0, 1.0, 270.0, ui.h - 2.0), 27.0, Color::TEXT.alpha(0.04));
        self.side(ui);
        ui.clip(None);
        let (x, mid) = (258.0, 40.0);
        let right = ui.window_buttons(mid);
        for (i, (icon, a, on)) in [(icons::BACK, Act::Back, !self.back.is_empty() || self.trash), (icons::FORWARD, Act::Forward, !self.forward.is_empty())].into_iter().enumerate() {
            let b = Rect::new(x - 8.0 + i as f32 * 38.0, mid - 18.0, 36.0, 36.0);
            if on && ui.hit(b, a) {
                ui.round(b, 18.0, Color::PALE);
            }
            ui.icon(icon, 20.0, b.x + 8.0, b.y + 8.0, if on { Color::TEXT } else { Color::PALE });
        }
        let find = Rect::new(right - 36.0, mid - 18.0, 36.0, 36.0);
        let views = Rect::new(right - 78.0, mid - 18.0, 36.0, 36.0);
        let add = Rect::new(right - 120.0, mid - 18.0, 36.0, 36.0);
        if ui.hit(find, Act::Find) {
            ui.round(find, 18.0, Color::PALE);
        }
        ui.icon(icons::SEARCH, 18.0, find.x + 9.0, find.y + 9.0, if self.typing == Typing::Find { Color::ACCENT } else { Color::TEXT });
        if ui.hit(views, Act::Views) {
            ui.round(views, 18.0, Color::PALE);
        }
        let sign = match self.view {
            View::Large => icons::TILES,
            View::Small => icons::GRID,
            View::List => icons::LIST,
        };
        ui.icon(sign, 18.0, views.x + 9.0, views.y + 9.0, Color::TEXT);
        if !self.trash {
            if ui.hit(add, Act::NewFolder) {
                ui.round(add, 18.0, Color::PALE);
            }
            ui.icon(icons::PLUS, 18.0, add.x + 9.0, add.y + 9.0, Color::TEXT);
        }
        let room = add.x - x - 96.0;
        if self.typing == Typing::Find {
            ui.field(Rect::new(x + 78.0, mid - 20.0, room, 40.0), Some(icons::SEARCH), &self.input, l.t("Search in this folder"));
        } else {
            let place = PLACES.iter().find(|p| self.at == self.home.join(p.0));
            let own = self.at.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
            let title = match place {
                _ if self.trash => l.t("Trash"),
                Some(p) => l.t(p.0),
                None if self.at == self.home => l.t("Home"),
                None => &own,
            };
            let t = ui.fit(title, Weight::Semi, 21.0, room);
            ui.text(&t, Weight::Semi, 21.0, x + 80.0, mid, Color::TEXT);
        }

        let head = self.head();
        let wide = ui.w - x - 20.0;
        if head > 0.0 {
            self.titles(ui, Rect::new(x - 8.0, 74.0, wide + 8.0, 28.0));
        }
        let (top, low) = (80.0 + head, if self.message.is_some() || self.work.is_some() { 64.0 } else { 0.0 });
        let view = Rect::new(236.0, top, ui.w - 240.0, ui.h - top - 14.0 - low);
        ui.clip(Some(view));
        ui.hit(view, Act::Ground);
        let shown = self.shown();
        let g = self.view.grid(wide + 8.0);
        self.cols = (((wide + 8.5 + g.step.0 - g.tile.0) / g.step.0).floor() as usize).max(1);
        let now = crate::system::now();
        let from = top + if head > 0.0 { 2.0 } else { 10.0 } - ui.scroll / ui.s;
        for (n, i) in shown.iter().enumerate() {
            let y = from + (n / self.cols) as f32 * g.step.1;
            if y + g.step.1 > top && y < top + view.h {
                let r = Rect::new(x + (n % self.cols) as f32 * g.step.0, y, g.tile.0, g.tile.1);
                match self.view {
                    View::Large => self.large(ui, *i, r),
                    View::Small => self.small(ui, *i, r),
                    View::List => self.row(ui, *i, Rect { x: x - 8.0, ..r }, &now),
                }
            }
        }
        if shown.is_empty() {
            let t = if self.trash { l.t("The trash is empty") } else if self.input.is_empty() { l.t("This folder is empty") } else { l.t("Nothing found") };
            ui.centre(t, Weight::Medium, 18.0, view, Color::SOFT);
        }
        ui.clip(None);
        ui.deepest = (shown.len().div_ceil(self.cols) as f32 * g.step.1 + 14.0 - view.h) * ui.s;

        if low > 0.0 {
            let r = Rect::new(x, ui.h - 62.0, ui.w - x - 24.0, 48.0);
            ui.round(r, 24.0, CARD);
            let m = r.y + 24.0;
            if let Some(p) = &self.work {
                let (done, all) = (p.done.load(Relaxed), p.all.load(Relaxed));
                let t = if all == 0 { l.t("Working…").to_string() } else { format!("{} / {}", l.size(done.min(all)), l.size(all)) };
                let w = ui.text(&t, Weight::Medium, 15.0, r.x + 20.0, m, Color::TEXT);
                let bar = Rect::new(r.x + w + 40.0, m - 4.0, r.w - w - 170.0, 8.0);
                ui.round(bar, 4.0, Color::PALE);
                if all > 0 {
                    ui.round(Rect { w: (bar.w * (done as f32 / all as f32).min(1.0)).max(8.0), ..bar }, 4.0, Color::ACCENT);
                }
                ui.button(l.t("Stop"), Rect::new(r.x + r.w - 108.0, m - 17.0, 100.0, 34.0), Act::Stop);
            } else if let Some(t) = &self.message {
                let t = ui.fit(t, Weight::Medium, 15.0, r.w - 40.0);
                ui.text(&t, Weight::Medium, 15.0, r.x + 20.0, m, Color::ACCENT);
            }
        }
        if let (true, Some(c)) = (low == 0.0 && self.offer && !self.trash, &self.clip) {
            // what is held for pasting
            let t = l.tn("Paste {n}", c.1.len());
            let w = ui.width(&t, Weight::Semi, 15.0) + 40.0;
            let r = Rect::new(ui.w - w - 24.0, ui.h - 58.0, w, 40.0);
            ui.hit(r, Act::Menu(Do::Paste));
            ui.round(r, 20.0, Color::ACCENT);
            ui.centre(&t, Weight::Semi, 15.0, r, DARK);
        }
        self.menu(ui);
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        if matches!(self.typing, Typing::Name(_)) {
            self.named(cx);
        } else if !matches!(a, Act::Menu(_)) {
            self.message = None;
            self.sure = false;
        }
        let menu = self.menu.take().is_some();
        match a {
            Act::Go(p) => self.go(p, cx),
            Act::Trash => {
                if !self.trash {
                    self.back.push(self.at.clone());
                }
                self.trash = true;
                self.settle(cx);
            }
            Act::Drive(d) => match d.at {
                Some(p) => self.go(p, cx),
                None => self.beside(cx, move || News::Mounted(drives::open(&d.dev))),
            },
            Act::Eject(d) => {
                if d.at.as_ref().is_some_and(|p| self.at.starts_with(p)) {
                    self.go(self.home.clone(), cx);
                }
                self.beside(cx, move || News::Mounted(drives::eject(&d).map(|_| PathBuf::new())));
            }
            Act::Back => {
                if let Some(p) = self.back.pop() {
                    if !self.trash {
                        self.forward.push(self.at.clone());
                    }
                    self.enter(p, cx);
                }
            }
            Act::Forward => {
                if let Some(p) = self.forward.pop() {
                    self.back.push(self.at.clone());
                    self.enter(p, cx);
                }
            }
            Act::Find => {
                self.typing = if self.typing == Typing::Find { Typing::No } else { Typing::Find };
                self.input.clear();
                *cx.scroll = 0.0;
            }
            Act::NewFolder => self.run(Do::NewFolder, cx),
            Act::Item(i) => self.choose(i, cx),
            Act::Ground if menu => {}
            Act::Ground => self.chosen.clear(),
            Act::Stop => {
                if let Some(p) = &self.work {
                    p.stop.store(true, Relaxed);
                }
            }
            Act::Menu(d) => self.run(d, cx),
            Act::Sort(s) => self.run(Do::Order(s), cx),
            Act::Views if menu => {}
            Act::Views => {
                let all = VIEWS.iter().map(|v| Do::Show(v.0)).chain(SORTS.iter().map(|s| Do::Order(s.0))).collect();
                self.menu = Some(((cx.mouse.0 - 210.0 * cx.scale, 66.0 * cx.scale), all));
            }
        }
    }

    fn double(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Item(i) if !cx.ctrl && !cx.shift => self.open(i, cx),
            // two quick clicks on the same button are two clicks
            Act::Menu(Do::Erase | Do::Empty) => {}
            a => self.act(a, cx),
        }
    }

    fn right(&mut self, a: Option<Act>, cx: &mut Cx) {
        self.menu = None;
        self.sure = false;
        if let Some(Act::Item(i)) = a
            && let Some(it) = self.items.get(i)
            && !self.chosen.contains(&it.path)
        {
            self.chosen = HashSet::from([it.path.clone()]);
        }
        let on_item = matches!(a, Some(Act::Item(_)));
        let mut v = match (self.trash, on_item) {
            (true, true) => vec![Do::Restore, Do::Erase],
            (true, false) if !self.items.is_empty() => vec![Do::Empty],
            (true, false) => return,
            (false, true) => vec![Do::Open, Do::Extract, Do::Cut, Do::Copy, Do::Rename, Do::Compress, Do::Trash],
            (false, false) => vec![Do::NewFolder, Do::NewText, Do::Paste, Do::Hidden],
        };
        let archives = !self.chosen.is_empty() && self.chosen.iter().all(|p| ops::is_archive(&p.to_string_lossy()));
        v.retain(|d| match d {
            Do::Paste => self.clip.is_some(),
            Do::Extract => archives,
            Do::Open => self.chosen.len() == 1 && !archives,
            Do::Compress => !archives,
            Do::Rename => self.chosen.len() == 1,
            _ => true,
        });
        self.menu = Some((cx.mouse, v));
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        if self.menu.take().is_some() && k == Keysym::Escape {
            return;
        }
        if self.typing != Typing::No && !ctrl {
            let marked = std::mem::take(&mut self.marked);
            match k {
                Keysym::Escape => (self.typing, self.input) = (Typing::No, String::new()),
                Keysym::Return | Keysym::KP_Enter if self.typing != Typing::Find => self.named(cx),
                Keysym::Return | Keysym::KP_Enter => {
                    if let Some(i) = self.shown().first() {
                        self.open(*i, cx);
                    }
                }
                Keysym::BackSpace if marked => self.input.clear(),
                Keysym::BackSpace => drop(self.input.pop()),
                Keysym::Right | Keysym::End => self.input += &std::mem::take(&mut self.tail),
                _ => {
                    if marked && text.chars().any(|c| !c.is_control()) {
                        self.input.clear();
                    }
                    // the kernel allows 255 bytes in a name
                    for c in text.chars().filter(|c| !c.is_control()) {
                        if self.input.len() + self.tail.len() + c.len_utf8() <= 255 {
                            self.input.push(c);
                        }
                    }
                }
            }
            return;
        }
        self.message = None;
        match k {
            Keysym::x if ctrl => self.run(Do::Cut, cx),
            Keysym::c if ctrl => self.run(Do::Copy, cx),
            Keysym::v if ctrl => self.run(Do::Paste, cx),
            Keysym::_1 if ctrl => self.run(Do::Show(View::Large), cx),
            Keysym::_2 if ctrl => self.run(Do::Show(View::Small), cx),
            Keysym::_3 if ctrl => self.run(Do::Show(View::List), cx),
            Keysym::h if ctrl => self.run(Do::Hidden, cx),
            Keysym::f if ctrl => self.act(Act::Find, cx),
            Keysym::a if ctrl => self.chosen = self.shown().into_iter().map(|i| self.items[i].path.clone()).collect(),
            Keysym::F2 => self.run(Do::Rename, cx),
            Keysym::Delete if !self.trash => self.run(Do::Trash, cx),
            Keysym::Return | Keysym::KP_Enter => self.run(Do::Open, cx),
            Keysym::Escape => {
                self.chosen.clear();
                (self.clip, self.offer) = (None, false);
            }
            Keysym::BackSpace if !self.trash => {
                if let Some(p) = self.at.parent().map(Path::to_path_buf) {
                    self.go(p, cx);
                }
            }
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {
                let shown = self.shown();
                let now = self.last.as_ref().and_then(|l| shown.iter().position(|i| self.items[*i].path == *l));
                let to = match (now, k) {
                    (None, _) => 0,
                    (Some(n), Keysym::Left) => n.saturating_sub(1),
                    (Some(n), Keysym::Right) => n + 1,
                    (Some(n), Keysym::Up) => n.checked_sub(self.cols).unwrap_or(n),
                    (Some(n), _) => n + self.cols,
                }
                .min(shown.len().saturating_sub(1));
                if let Some(i) = shown.get(to) {
                    self.last = Some(self.items[*i].path.clone());
                    self.chosen = self.last.iter().cloned().collect();
                    let step = self.view.grid(1.0).step.1;
                    let row = (to / self.cols) as f32 * step * cx.scale;
                    *cx.scroll = cx.scroll.clamp((row + (step + 14.0 + 94.0 + self.head()) * cx.scale - cx.height).max(0.0).min(row), row);
                }
            }
            // typing searches, as in the menu
            _ if !ctrl && text.chars().any(|c| !c.is_control()) => {
                self.typing = Typing::Find;
                self.input = text.into();
                *cx.scroll = 0.0;
            }
            _ => {}
        }
    }
}

impl Files {
    /// The room for the names of the columns.
    fn head(&self) -> f32 {
        if self.view == View::List { 26.0 } else { 0.0 }
    }

    fn beside(&self, cx: &Cx, f: impl FnOnce() -> News + Send + 'static) {
        let (tx, Some(wake)) = (self.news.0.clone(), cx.wake.copy()) else { return };
        std::thread::spawn(move || {
            let _ = tx.send(f());
            wake.now();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_pictures_first() {
        let w = Wanted::default();
        ["a", "b"].map(|p| w.add(Path::new(p)));
        assert_eq!(w.next().unwrap(), Path::new("a"));
        w.clear(); // scrolled on
        ["a", "c"].map(|p| w.add(Path::new(p)));
        assert_eq!(w.next().unwrap(), Path::new("c"), "a is being made, b is out of sight");
        w.done(Path::new("a"));
        w.add(Path::new("a"));
        assert_eq!(w.next().unwrap(), Path::new("a"));
    }
    #[test]
    fn sorting() {
        let it = |n: &str, dir, size, time| Item { path: format!("/{n}").into(), name: n.into(), dir, size, time };
        let mut v = vec![it("b.txt", false, 5, 1), it("a.mp3", false, 9, 2), it("z", true, 4096, 0), it("c.txt", false, 1, 3)];
        let mut names = |by, turned| {
            sort(&mut v, by, turned);
            v.iter().map(|i| &i.name[..1]).collect::<String>()
        };
        assert_eq!((names(Sort::Name, false), names(Sort::Name, true)), ("zabc".into(), "zcba".into()));
        assert_eq!((names(Sort::Date, false), names(Sort::Size, false), names(Sort::Size, true), names(Sort::Kind, false)), ("zcab".into(), "zabc".into(), "zcba".into(), "zabc".into()));
    }
    #[test]
    fn order_and_types() {
        let mut v = ["b10", "a", "b2", "Çay", "d"].map(|n| natural(&apps::fold(n)));
        v.sort();
        assert_eq!(v.iter().map(|x| x.trim_end_matches('\0').chars().next().unwrap()).collect::<String>(), "abbcd");
        assert!(natural("b2") < natural("b10"));
        assert_eq!((mime(&ending(Path::new("/x/A.JPG"))), mime(&ending(Path::new("/x/none")))), ("image/jpeg", "application/octet-stream"));
        let (free, all) = space(Path::new("/")).unwrap();
        assert!(free <= all && all > 0);
    }
}
