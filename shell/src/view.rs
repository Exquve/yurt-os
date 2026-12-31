//! Shows pictures and PDF files. A picture is in memory at its full size only while it is enlarged,
//! and only the PDF pages on the screen are kept. Poppler draws a page and is gone again.
use crate::{draw::{Color, Full, Moving, Photo, Rect, Weight}, files, icons, lang::Lang, modules, window::{App, Cx, Keysym, Ui, Wake}};
use std::{collections::HashMap, fs, io::{BufReader, Read, Seek}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel}, time::{Duration, Instant}};

#[derive(Clone, PartialEq)]
pub enum Act {
    Next(isize),
    Zoom(f32),
    Fit,
    Turn,
    Folder,
    Trash,
    Print,
    Pan,
}

/// Left, top, width and height, from 0 to 1
type Part = [f32; 4];

#[derive(Clone, PartialEq, Debug)]
enum Job {
    /// The whole picture for a room of this many points
    Whole(PathBuf, u8, i32, i32),
    Part(PathBuf, u8, Part, i32, i32),
    Count(PathBuf),
    Pages(PathBuf, Vec<(usize, i32, i32)>),
}

enum News {
    Whole(PathBuf, u8, (f32, f32), Photo),
    Part(PathBuf, u8, Part, Photo),
    Count(PathBuf, Vec<(f32, f32)>),
    Page(PathBuf, usize, Photo),
    Bad(PathBuf),
    Printed(Option<String>),
}

pub struct View {
    files: Vec<PathBuf>,
    at: usize,
    pdf: bool,
    zoom: f32,
    /// The point of the picture in the middle of the window
    centre: (f32, f32),
    turn: u8,
    /// Size of the picture in its own points
    size: Option<(f32, f32)>,
    whole: Option<Photo>,
    part: Option<(Part, Photo)>,
    pages: Vec<(f32, f32)>,
    drawn: HashMap<usize, Photo>,
    page: usize,
    /// Where the content goes, in points of the screen
    room: Rect,
    asked: Option<Job>,
    grab: Option<((f32, f32), (f32, f32), f32)>,
    bad: bool,
    message: Option<String>,
    jobs: Sender<Job>,
    news: Receiver<News>,
    tell: Sender<News>,
}

const MOST: f32 = 32.0;

/// The next position when the picture is turned to the right, as the photo's notes count them.
fn turned(t: u8) -> u8 {
    [6, 7, 8, 5, 2, 3, 4, 1][(t.clamp(1, 8) - 1) as usize]
}

fn is_pdf(p: &Path) -> bool {
    let mut b = vec![];
    fs::File::open(p).is_ok_and(|f| f.take(1024).read_to_end(&mut b).is_ok()) && b.windows(5).any(|w| w == b"%PDF-")
}

impl View {
    pub fn new(wake: &Wake, _: &Lang, file: Option<PathBuf>) -> Self {
        let ((jobs, work), (tell, news)) = (channel(), channel());
        if let Some(wake) = wake.copy() {
            let tell = tell.clone();
            std::thread::spawn(move || worker(work, tell, wake));
        }
        let mut v = View {
            files: vec![], at: 0, pdf: false, zoom: 1.0, centre: (0.5, 0.5), turn: 1, size: None, whole: None, part: None, pages: vec![], drawn: HashMap::new(), page: 0,
            room: Rect::new(0.0, 0.0, 0.0, 0.0), asked: None, grab: None, bad: false, message: None, jobs, news, tell,
        };
        let file = file.and_then(|t| fs::canonicalize(t.to_str().and_then(|t| t.strip_prefix("file://")).map_or(t.clone(), PathBuf::from)).ok());
        if let Some(f) = file {
            if !is_pdf(&f) {
                v.files = f.parent().map(files::pictures).unwrap_or_default();
            }
            v.at = v.files.iter().position(|p| *p == f).unwrap_or_else(|| {
                v.files.push(f);
                v.files.len() - 1
            });
        }
        v.open();
        v
    }

    fn file(&self) -> Option<&PathBuf> {
        self.files.get(self.at)
    }

    fn open(&mut self) {
        (self.zoom, self.centre, self.turn, self.page) = (1.0, (0.5, 0.5), 1, 0);
        (self.size, self.whole, self.part, self.asked, self.message) = (None, None, None, None, None);
        self.pages.clear();
        self.drawn.clear();
        self.bad = false;
        let Some(f) = self.file().cloned() else { return };
        self.pdf = is_pdf(&f);
        if self.pdf {
            let _ = self.jobs.send(Job::Count(f));
        }
    }

    fn ask(&mut self, j: Job) {
        if self.asked.as_ref() != Some(&j) {
            let _ = self.jobs.send(j.clone());
            self.asked = Some(j);
        }
    }

    /// How large one point of the picture is when all of it is seen. Small pictures are not enlarged.
    fn fitting(&self) -> f32 {
        self.size.map_or(1.0, |s| (self.room.w / s.0).min(self.room.h / s.1).min(1.0))
    }

    /// Size of the picture on the screen.
    fn shown(&self) -> (f32, f32) {
        let (s, k) = (self.size.unwrap_or((1.0, 1.0)), self.fitting() * self.zoom);
        ((s.0 * k).round().max(1.0), (s.1 * k).round().max(1.0))
    }

    /// Width of a PDF page, before it is enlarged.
    fn column(&self, s: f32) -> f32 {
        (self.room.w - 8.0 * s).min(860.0 * s)
    }

    fn zoom_by(&mut self, k: f32, cx: &mut Cx) {
        if self.pdf {
            let new = (self.zoom * k).clamp(0.4, 4.0);
            let (k, half) = (new / self.zoom, self.room.h / 2.0);
            *cx.scroll = ((*cx.scroll + half) * k - half).max(0.0);
            self.zoom = new;
            return;
        }
        // what is under the pointer stays there
        let m = (cx.mouse.0 - self.room.x - self.room.w / 2.0, cx.mouse.1 - self.room.y - self.room.h / 2.0);
        let m = if self.room.has(cx.mouse.0, cx.mouse.1) { m } else { (0.0, 0.0) };
        let old = self.shown();
        self.zoom = (self.zoom * k).clamp(1.0, (MOST / self.fitting()).max(1.0));
        if (self.zoom - 1.0).abs() < 0.02 {
            self.zoom = 1.0;
        }
        let new = self.shown();
        self.centre.0 += m.0 / old.0 - m.0 / new.0;
        self.centre.1 += m.1 / old.1 - m.1 / new.1;
        self.hold();
    }

    /// The picture never leaves the window.
    fn hold(&mut self) {
        let s = self.shown();
        let keep = |c: f32, room: f32, size: f32| if size <= room { 0.5 } else { c.clamp(room / 2.0 / size, 1.0 - room / 2.0 / size) };
        self.centre = (keep(self.centre.0, self.room.w, s.0), keep(self.centre.1, self.room.h, s.1));
    }

    fn picture(&mut self, ui: &mut Ui<Act>) {
        let Some(f) = self.file().cloned() else { return };
        let r = self.room;
        if self.size.is_none() || self.zoom == 1.0 {
            self.ask(Job::Whole(f.clone(), self.turn, r.w as i32, r.h as i32));
        }
        let Some(whole) = &self.whole else { return };
        let (w, h) = self.shown();
        let at = Rect::new((r.x + r.w / 2.0 - self.centre.0 * w).round(), (r.y + r.h / 2.0 - self.centre.1 * h).round(), w, h);
        let seen = at.cut(r);
        let radius = (14.0 * ui.s).round();
        if self.zoom == 1.0 {
            self.part = None;
            return ui.cv.photo(whole, at, radius);
        }
        let part = [(seen.x - at.x) / w, (seen.y - at.y) / h, seen.w / w, seen.h / h];
        match &self.part {
            Some((p, photo)) if *p == part => ui.cv.photo(photo, seen, radius),
            _ => ui.cv.photo(whole, at, 0.0),
        }
        self.ask(Job::Part(f, self.turn, part, seen.w as i32, seen.h as i32));
    }

    fn paper(&mut self, ui: &mut Ui<Act>) {
        let Some(f) = self.file().cloned() else { return };
        let (r, gap) = (self.room, (14.0 * ui.s).round());
        let full = self.column(ui.s) * self.zoom;
        let (mut y, mut want, mut near) = (r.y - ui.scroll, vec![], f32::MAX);
        for (i, p) in self.pages.iter().enumerate() {
            let (w, h) = (full.round(), (full * p.1 / p.0).round().max(1.0));
            // a page of the neighbour is ready before it is needed
            let close = y + h > r.y - r.h * 0.5 && y < r.y + r.h * 1.5;
            if close {
                let x = if w <= r.w { r.x + (r.w - w) / 2.0 } else { r.x + r.w / 2.0 - self.centre.0 * w };
                let to = Rect::new(x.round(), y.round(), w, h);
                match self.drawn.get(&i) {
                    Some(p) => ui.cv.photo(p, to, 0.0),
                    None => ui.cv.round(to, 0.0, Color(244, 243, 240, 1.0)),
                }
                if self.drawn.get(&i).is_none_or(|p| (p.w, p.h) != (w as i32, h as i32)) {
                    want.push((i, w as i32, h as i32));
                }
            } else {
                self.drawn.remove(&i);
            }
            let away = if y > r.y + r.h / 2.0 { y - r.y - r.h / 2.0 } else { (r.y + r.h / 2.0 - y - h).max(0.0) };
            if away < near {
                (near, self.page) = (away, i);
            }
            y += h + gap;
        }
        ui.deepest = y + ui.scroll - gap - r.y - r.h;
        if want.is_empty() {
            self.asked = None;
        } else {
            want.sort_by_key(|p| p.0.abs_diff(self.page));
            self.ask(Job::Pages(f, want));
        }
    }

    fn top_of(&self, page: usize, s: f32) -> f32 {
        let full = self.column(s) * self.zoom;
        self.pages.iter().take(page).map(|p| (full * p.1 / p.0).round().max(1.0) + (14.0 * s).round()).sum()
    }

    fn next(&mut self, by: isize, cx: &mut Cx) {
        if self.pdf {
            let to = self.page.saturating_add_signed(by).min(self.pages.len().saturating_sub(1));
            *cx.scroll = self.top_of(to, cx.scale);
        } else if !self.files.is_empty() {
            let to = (self.at as isize + by).rem_euclid(self.files.len() as isize) as usize;
            if to != self.at {
                self.at = to;
                self.open();
            }
        }
    }
}

impl App for View {
    type Act = Act;
    const ID: &'static str = "yurt-view";
    const SIZE: (f32, f32) = (1180.0, 800.0);
    fn title(&self) -> &'static str {
        "Viewer"
    }

    fn woke(&mut self, cx: &mut Cx) {
        while let Ok(n) = self.news.try_recv() {
            let now = self.file().cloned().unwrap_or_default();
            match n {
                News::Whole(f, t, size, p) if f == now && t == self.turn => {
                    (self.size, self.whole) = (Some(size), Some(p));
                    self.hold();
                }
                News::Part(f, t, part, p) if f == now && t == self.turn => self.part = Some((part, p)),
                News::Count(f, pages) if f == now => {
                    self.bad = pages.is_empty();
                    self.pages = pages;
                }
                News::Page(f, i, p) if f == now => drop(self.drawn.insert(i, p)),
                News::Printed(p) => self.message = Some(p.map_or(cx.lang.t("No printer was found").into(), |p| cx.lang.tn("Sent to {n}", p.replace('_', " ")))),
                News::Bad(f) if f == now => self.bad = true,
                _ => {}
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let (l, s) = (ui.lang, ui.s);
        let mid = 36.0;
        let mut x = 22.0;
        let has = self.file().is_some();
        let print = self.pdf && modules::here("printer");
        for (icon, a) in [(icons::FOLDER, Act::Folder), (icons::TRASH, Act::Trash), (icons::PRINTER, Act::Print)] {
            if !has || (a == Act::Print && !print) {
                continue;
            }
            let b = Rect::new(x, mid - 18.0, 36.0, 36.0);
            if ui.hit(b, a) {
                ui.round(b, 18.0, Color::PALE);
            }
            ui.icon(icon, 18.0, b.x + 9.0, b.y + 9.0, Color::TEXT);
            x += 42.0;
        }
        let end = ui.window_buttons(mid);
        let name = self.message.clone().unwrap_or_else(|| self.file().and_then(|f| f.file_name()).map_or(l.t("Viewer").into(), |n| n.to_string_lossy().into_owned()));
        let count = if self.pdf { (self.page + 1, self.pages.len()) } else { (self.at + 1, self.files.len()) };
        let count = if count.1 > 1 { format!("{} / {}", count.0, count.1) } else { String::new() };
        let t = ui.fit(&name, Weight::Semi, 17.0, end - x - 140.0);
        let w = ui.text(&t, Weight::Semi, 17.0, x + 10.0, mid, if self.message.is_some() { Color::ACCENT } else { Color::TEXT });
        ui.text(&count, Weight::Medium, 15.0, x + w + 26.0, mid, Color::SOFT);

        let px = |v: f32| (v * s).round();
        self.room = Rect::new(px(14.0), px(68.0), px(ui.w - 14.0) - px(14.0), px(ui.h - 14.0) - px(68.0));
        let room = Rect::new(self.room.x / s, self.room.y / s, self.room.w / s, self.room.h / s);
        ui.clip(Some(room));
        ui.drag(room, Act::Pan);
        if self.bad || !has {
            let t = if !has { "Open a picture or a PDF from Files" } else { "This file cannot be shown. It may be damaged or locked with a password" };
            ui.centre(l.t(t), Weight::Medium, 18.0, room, Color::SOFT);
        } else if self.pdf {
            self.paper(ui);
        } else {
            self.picture(ui);
        }
        if has && !self.bad && ui.over(room) {
            if !self.pdf && self.files.len() > 1 {
                for (x, icon, by) in [(room.x + 14.0, icons::BACK, -1), (room.x + room.w - 62.0, icons::FORWARD, 1)] {
                    let b = Rect::new(x, room.y + room.h / 2.0 - 24.0, 48.0, 48.0);
                    let over = ui.hit(b, Act::Next(by));
                    ui.round(b, 24.0, Color(15, 30, 34, if over { 0.85 } else { 0.55 }));
                    ui.icon(icon, 22.0, b.x + 13.0, b.y + 13.0, Color::TEXT);
                }
            }
            let turn = if self.pdf { 0.0 } else { 44.0 };
            let r = Rect::new(room.x + (room.w - 176.0 - turn) / 2.0, room.y + room.h - 62.0, 176.0 + turn, 48.0);
            ui.round(r, 24.0, Color(15, 30, 34, 0.82));
            let k = if self.pdf { self.zoom } else { self.zoom * self.fitting() };
            for (x, w, icon, a) in [(4.0, 40.0, icons::MINUS, Act::Zoom(1.0 / 1.25)), (132.0, 40.0, icons::PLUS, Act::Zoom(1.25)), (174.0, 40.0, icons::RESTART, Act::Turn)] {
                if a == Act::Turn && self.pdf {
                    continue;
                }
                let b = Rect::new(r.x + x, r.y + 4.0, w, 40.0);
                if ui.hit(b, a) {
                    ui.round(b, 20.0, Color::PALE);
                }
                ui.icon(icon, 18.0, b.x + 11.0, b.y + 11.0, Color::TEXT);
            }
            let b = Rect::new(r.x + 48.0, r.y + 4.0, 80.0, 40.0);
            if ui.hit(b, Act::Fit) {
                ui.round(b, 20.0, Color::PALE);
            }
            ui.centre(&l.percent((k * 100.0).round() as u32), Weight::Semi, 15.0, b, Color::TEXT);
        }
        ui.clip(None);
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        self.message = None;
        match a {
            Act::Next(by) => self.next(by, cx),
            Act::Zoom(k) => {
                // the pointer is on the button, not on the picture
                cx.mouse = (-1.0, -1.0);
                self.zoom_by(k, cx);
            }
            Act::Fit => {
                let k = 1.0 / self.zoom;
                cx.mouse = (-1.0, -1.0);
                self.zoom_by(k, cx);
            }
            Act::Turn => {
                self.turn = turned(self.turn);
                (self.size, self.whole, self.part, self.zoom, self.centre) = (None, None, None, 1.0, (0.5, 0.5));
            }
            Act::Folder => {
                if let (Some(f), Ok(me)) = (self.file(), std::env::current_exe()) {
                    crate::apps::start(&[me.to_string_lossy().into_owned(), "files".into(), f.to_string_lossy().into_owned()]);
                }
            }
            Act::Trash => {
                let Some(f) = self.file().cloned() else { return };
                match files::ops::trash(&f) {
                    Ok(_) => {
                        self.files.remove(self.at);
                        self.at = self.at.min(self.files.len().saturating_sub(1));
                        cx.close = self.files.is_empty();
                        self.open();
                    }
                    Err(e) => self.message = Some(cx.lang.tn("That did not work: {n}", e)),
                }
            }
            Act::Print => {
                // finding the printer takes a moment
                if let (Some(f), Some(wake)) = (self.file().cloned(), cx.wake.copy()) {
                    self.message = Some(cx.lang.t("Sending to the printer…").into());
                    let tell = self.tell.clone();
                    std::thread::spawn(move || {
                        let _ = tell.send(News::Printed(crate::printers::print(&f.to_string_lossy())));
                        wake.now();
                    });
                }
            }
            Act::Pan => {}
        }
    }

    fn double(&mut self, a: Act, cx: &mut Cx) {
        match a {
            Act::Pan => {}
            a => self.act(a, cx),
        }
    }

    fn slide(&mut self, a: Act, _: f32, cx: &mut Cx) {
        if a != Act::Pan {
            return;
        }
        let (from, was, scroll) = *self.grab.get_or_insert((cx.mouse, self.centre, *cx.scroll));
        let d = (cx.mouse.0 - from.0, cx.mouse.1 - from.1);
        if self.pdf {
            let w = self.column(cx.scale) * self.zoom;
            *cx.scroll = (scroll - d.1).max(0.0);
            self.centre.0 = if w > self.room.w { (was.0 - d.0 / w).clamp(self.room.w / 2.0 / w, 1.0 - self.room.w / 2.0 / w) } else { 0.5 };
        } else {
            let s = self.shown();
            self.centre = (was.0 - d.0 / s.0, was.1 - d.1 / s.1);
            self.hold();
        }
    }
    fn dropped(&mut self) {
        self.grab = None;
    }

    fn wheel(&mut self, d: f32, cx: &mut Cx) -> bool {
        if self.pdf && !cx.ctrl {
            return false;
        }
        self.zoom_by(1.2f32.powf(-d / 60.0), cx);
        true
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        let page = self.room.h * 0.9;
        match k {
            Keysym::Escape => cx.close = true,
            Keysym::Delete => self.act(Act::Trash, cx),
            Keysym::p if ctrl && self.pdf && modules::here("printer") => self.act(Act::Print, cx),
            Keysym::Up if self.pdf => *cx.scroll -= 60.0 * cx.scale,
            Keysym::Down if self.pdf => *cx.scroll += 60.0 * cx.scale,
            Keysym::Page_Up if self.pdf => *cx.scroll -= page,
            Keysym::Page_Down | Keysym::space if self.pdf => *cx.scroll += page,
            Keysym::Home if self.pdf => *cx.scroll = 0.0,
            Keysym::End if self.pdf => *cx.scroll = self.top_of(self.pages.len(), cx.scale),
            Keysym::Left | Keysym::Up | Keysym::Page_Up | Keysym::BackSpace => self.next(-1, cx),
            Keysym::Right | Keysym::Down | Keysym::Page_Down | Keysym::space => self.next(1, cx),
            _ => match text {
                "+" | "=" => self.act(Act::Zoom(1.25), cx),
                "-" => self.act(Act::Zoom(1.0 / 1.25), cx),
                "0" => self.act(Act::Fit, cx),
                "r" if !self.pdf && !ctrl => self.act(Act::Turn, cx),
                _ => {}
            },
        }
        *cx.scroll = cx.scroll.max(0.0);
    }
}

/// How often to turn, and the notes of the photo itself.
fn load(p: &Path, turn: u8) -> Option<Full> {
    let mut f = Full::load(p)?;
    f.turn = turned_from(f.turn, turn);
    Some(f)
}
fn turned_from(own: u8, turn: u8) -> u8 {
    let (mut t, mut o) = (1, own);
    while t != turn && matches!(turn, 1 | 3 | 6 | 8) {
        (t, o) = (turned(t), turned(o));
    }
    o
}

fn fitted(f: &Full, w: i32, h: i32) -> (Photo, (f32, f32)) {
    let (fw, fh) = f.size();
    let (fw, fh) = (fw as f32, fh as f32);
    let k = (w as f32 / fw).min(h as f32 / fh).min(1.0);
    (f.part([0.0, 0.0, 1.0, 1.0], (fw * k).round().max(1.0) as i32, (fh * k).round().max(1.0) as i32), (fw, fh))
}

/// Does the slow work, always the newest wish first.
fn worker(work: Receiver<Job>, tell: Sender<News>, wake: Wake) {
    let mut kept: Option<(PathBuf, u8, Full)> = None;
    let mut film: Option<(PathBuf, u8, Moving<BufReader<fs::File>>, Instant)> = None;
    // how the film is shown now
    let mut frame: Option<Job> = None;
    let say = |n: News| {
        // give the large pictures' memory back
        // SAFETY: a plain library call.
        unsafe { libc::malloc_trim(0) };
        let ok = tell.send(n).is_ok();
        wake.now();
        ok
    };
    loop {
        let got = match &film {
            Some(f) => work.recv_timeout(f.3.saturating_duration_since(Instant::now())),
            None => work.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut job = match got {
            Ok(j) => j,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                let Some((path, turn, m, due)) = &mut film else { continue };
                let time = m.next().or_else(|| {
                    // from the start again
                    let mut from = fs::File::open(&path).ok()?;
                    from.rewind().ok()?;
                    *m = Moving::new(BufReader::new(from))?;
                    m.next()
                });
                let Some(time) = time else {
                    film = None;
                    continue;
                };
                *due = Instant::now() + Duration::from_millis(time);
                m.full.turn = *turn;
                let n = match &frame {
                    Some(Job::Part(_, _, part, w, h)) => News::Part(path.clone(), *turn, *part, m.full.part(*part, *w, *h)),
                    Some(Job::Whole(_, _, w, h)) => {
                        let (p, size) = fitted(&m.full, *w, *h);
                        News::Whole(path.clone(), *turn, size, p)
                    }
                    _ => continue,
                };
                if !say(n) {
                    return;
                }
                continue;
            }
        };
        while let Ok(j) = work.try_recv() {
            job = j;
        }
        let ok = match job {
            Job::Whole(ref p, turn, w, h) => {
                frame = Some(job.clone());
                kept = None;
                if film.as_ref().is_none_or(|f| f.0 != *p || f.1 != turn) {
                    film = animated(p).map(|m| (p.clone(), turn, m, Instant::now()));
                }
                match film.is_none().then(|| load(p, turn)).flatten() {
                    _ if film.is_some() => true,
                    Some(f) => {
                        let (photo, size) = fitted(&f, w, h);
                        drop(f);
                        say(News::Whole(p.clone(), turn, size, photo))
                    }
                    None => say(News::Bad(p.clone())),
                }
            }
            Job::Part(ref p, turn, part, w, h) => {
                frame = Some(job.clone());
                if film.is_none() && kept.as_ref().is_none_or(|k| k.0 != *p || k.1 != turn) {
                    kept = load(p, turn).map(|f| (p.clone(), turn, f));
                }
                match &kept {
                    Some(k) if film.is_none() => say(News::Part(p.clone(), turn, part, k.2.part(part, w, h))),
                    _ => true,
                }
            }
            Job::Count(p) => {
                (kept, film) = (None, None);
                let n = pages(&p);
                say(News::Count(p, n))
            }
            Job::Pages(p, list) => {
                let mut ok = true;
                for (i, w, h) in list {
                    ok &= match page(&p, i, w, h) {
                        Some(photo) => say(News::Page(p.clone(), i, photo)),
                        None => true,
                    };
                }
                ok
            }
        };
        if !ok {
            return;
        }
    }
}

/// Only when there is more than one picture in the file.
fn animated(p: &Path) -> Option<Moving<BufReader<fs::File>>> {
    let mut b = [0; 4];
    fs::File::open(p).ok()?.read_exact(&mut b).ok()?;
    let open = || Moving::new(BufReader::new(fs::File::open(p).ok()?));
    let mut m = (b == *b"GIF8").then(open)??;
    m.next()?;
    m.next()?;
    open()
}

/// Poppler reads files from anywhere, so it gets little memory and time.
fn poppler(name: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(name);
    c.stdin(Stdio::null()).stderr(Stdio::null());
    // SAFETY: only calls that are safe between fork and exec.
    unsafe {
        c.pre_exec(|| {
            for (what, most) in [(libc::RLIMIT_AS, 1 << 30), (libc::RLIMIT_CPU, 30), (libc::RLIMIT_FSIZE, 0)] {
                libc::setrlimit(what, &libc::rlimit { rlim_cur: most, rlim_max: most });
            }
            Ok(())
        });
    }
    c
}

/// Width and height of every page.
fn pages(p: &Path) -> Vec<(f32, f32)> {
    let out = poppler("pdfinfo").args(["-f", "1", "-l", "-1"]).arg(p).output();
    out.map_or(vec![], |o| sizes(&String::from_utf8_lossy(&o.stdout)))
}
fn sizes(t: &str) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = vec![];
    for l in t.lines().filter(|l| l.starts_with("Page ")) {
        let Some((key, value)) = l.split_once(':') else { continue };
        let n: Vec<f32> = value.split_whitespace().filter_map(|w| w.parse().ok()).collect();
        if key.ends_with("size") && n.len() >= 2 {
            v.push((n[0].max(1.0), n[1].max(1.0)));
        } else if key.ends_with("rot") && n.first().is_some_and(|r| r % 180.0 != 0.0) && let Some(l) = v.last_mut() {
            *l = (l.1, l.0);
        }
    }
    v
}

fn page(p: &Path, i: usize, w: i32, h: i32) -> Option<Photo> {
    let n = (i + 1).to_string();
    let out = poppler("pdftoppm").args(["-cropbox", "-f", &n, "-l", &n, "-scale-to-x", &w.to_string(), "-scale-to-y", &h.to_string()]).arg(p).output().ok()?;
    ppm(out.stdout)
}
fn ppm(mut b: Vec<u8>) -> Option<Photo> {
    let mut at = 0;
    let mut word = || {
        let from = at + b.get(at..)?.iter().position(|c| !c.is_ascii_whitespace())?;
        let to = from + b[from..].iter().position(|c| c.is_ascii_whitespace())?;
        at = to + 1;
        std::str::from_utf8(&b[from..to]).ok().map(String::from)
    };
    if word()? != "P6" {
        return None;
    }
    let (w, h): (i32, i32) = (word()?.parse().ok()?, word()?.parse().ok()?);
    word()?;
    b.drain(..at);
    (w > 0 && h > 0 && b.len() >= w as usize * h as usize * 3).then_some(Photo { w, h, px: b })
}

pub fn show(file: Option<&String>) -> Result<(), String> {
    let file = file.map(PathBuf::from);
    crate::window::run(|w, l| View::new(w, l, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_sizes() {
        assert_eq!(sizes("Title: Page 1\nPages: 2\nPage    1 size:  595 x 842 pts (A4)\nPage    1 rot:   0\nPage    2 size: 595.2 x 842 pts\nPage    2 rot:   90\n"), [(595.0, 842.0), (842.0, 595.2)]);
        assert!(sizes("").is_empty());
    }
    #[test]
    fn page_picture() {
        let p = ppm(b"P6\n2 1\n255\n\x20\x0a\x03abc".to_vec()).unwrap();
        assert_eq!((p.w, p.h, &p.px[..3]), (2, 1, &[32, 10, 3][..]));
        assert!(ppm(b"P6\n2 9\n255\nabc".to_vec()).is_none() && ppm(vec![]).is_none());
    }
    #[test]
    fn turning() {
        for t in 1..=8 {
            assert_eq!(turned(turned(turned(turned(t)))), t);
        }
        assert_eq!((turned_from(1, 6), turned_from(6, 6), turned_from(8, 6), turned_from(3, 1)), (6, 3, 1, 3));
        // a turn to the right brings the left bottom corner to the left top
        let f = Full { w: 2, h: 2, step: 3, turn: turned(1), px: vec![1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4] };
        assert_eq!(f.part([0.0, 0.0, 1.0, 1.0], 2, 2).px.iter().step_by(3).copied().collect::<Vec<_>>(), [3, 1, 4, 2]);
    }
    #[test]
    fn moving_pictures() {
        let mut b = vec![];
        let mut e = gif::Encoder::new(&mut b, 2, 1, &[255, 0, 0, 0, 255, 0]).unwrap();
        for (left, c) in [(0u16, 0u8), (1, 1)] {
            e.write_frame(&gif::Frame { left, width: 1, height: 1, delay: 5, buffer: vec![c].into(), ..Default::default() }).unwrap();
        }
        drop(e);
        let mut m = Moving::new(&b[..]).unwrap();
        assert_eq!((m.next(), m.full.px[..4].to_vec()), (Some(50), vec![255, 0, 0, 255]));
        assert_eq!((m.next(), m.full.px.clone(), m.next()), (Some(50), vec![255, 0, 0, 255, 0, 255, 0, 255], None));
    }
}
