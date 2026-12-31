//! "Text": a small editor. What was not saved yet is kept beside, so a power cut or a crash costs a few seconds at most.
use crate::{draw::{Color, Ink, Rect, Weight}, files::ops, icons, lang::Lang, window::{App, Cx, DARK, Keysym, Ui, Wake}};
use doc::{At, Doc, Form, LARGEST};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime}};
mod doc;

const TOP: f32 = 76.0;
const SIDE: f32 = 34.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Text,
    Do(Do),
    Nothing,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Save,
    Undo,
    Redo,
    Find,
    Cut,
    Copy,
    Paste,
    All,
    /// The answers to a question
    Drop,
    Over,
    Reload,
    Back,
}

#[derive(PartialEq)]
enum Ask {
    No,
    /// Close without saving?
    Close,
    /// A new text needs a name
    Name(String),
    /// Somebody else wrote to the file
    Changed,
    /// It cannot be shown, and why
    Broken(&'static str),
}

pub struct Text {
    path: Option<PathBuf>,
    doc: Doc,
    at: At,
    /// The other end of what is marked
    mark: Option<At>,
    /// The place in the row that up and down keep
    keep: Option<f32>,
    size: f32,
    font: Weight,
    /// For every line, where its next rows begin; made for this width and scale
    folds: Vec<Vec<u32>>,
    made: (f32, f32),
    room: f32,
    find: Option<String>,
    ask: Ask,
    menu: Option<(f32, f32)>,
    message: Option<String>,
    /// The file as it was read
    stamp: Option<(SystemTime, u64)>,
    draft: PathBuf,
    /// Changes since the draft
    fresh: bool,
    pulling: bool,
    pressed: Option<(Instant, At, u8)>,
    then_close: bool,
}

fn stamp(p: &Path) -> Option<(SystemTime, u64)> {
    fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

fn draft_of(p: Option<&Path>) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = PathBuf::from(std::env::var("XDG_STATE_HOME").unwrap_or(format!("{home}/.local/state"))).join("yurt/texts");
    // FNV: the same name for the same file, always
    let n = p.map_or(0, |p| p.as_os_str().as_encoded_bytes().iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)));
    dir.join(format!("{n:016x}"))
}

/// Program texts are easier to read when all letters are as wide.
fn font(p: Option<&Path>) -> Weight {
    match p.and_then(|p| p.extension()?.to_str()).map(str::to_lowercase).as_deref() {
        None | Some("txt" | "md" | "srt" | "vtt") => Weight::Regular,
        _ => Weight::Mono,
    }
}

fn width(ink: &mut Ink, font: Weight, size: f32, c: char) -> f32 {
    match c {
        '\t' => ink.advance(' ', font, size) * 4.0,
        c if c.is_control() => 0.0,
        c => ink.advance(c, font, size),
    }
}

impl Text {
    pub fn new(_: &Wake, lang: &Lang, path: Option<PathBuf>) -> Self {
        // the same file under another name has the same draft
        let path = path.map(|p| fs::canonicalize(&p).or_else(|_| std::path::absolute(&p)).unwrap_or(p));
        let mut t = Text {
            draft: draft_of(path.as_deref()), font: font(path.as_deref()), path, doc: Doc::new("", Form::default()), at: (0, 0), mark: None, keep: None, size: 17.0, folds: vec![], made: (0.0, 0.0), room: 600.0,
            find: None, ask: Ask::No, menu: None, message: None, stamp: None, fresh: false, pulling: false, pressed: None, then_close: false,
        };
        t.load();
        if t.ask == Ask::No
            && let Some(d) = fs::read(&t.draft).ok().and_then(Doc::from_bytes)
            && d.lines != t.doc.lines
        {
            let form = t.doc.form;
            t.doc = d;
            t.doc.form = form;
            t.doc.differs();
            t.message = Some(lang.t("Your text that was not saved is back").into());
        }
        t
    }

    fn load(&mut self) {
        let Some(p) = &self.path else { return };
        self.stamp = stamp(p);
        match (self.stamp, fs::metadata(p).is_ok_and(|m| !m.is_file())) {
            (_, true) => self.ask = Ask::Broken("This is not a text"),
            (Some((_, n)), _) if n > LARGEST => self.ask = Ask::Broken("This file is too large for the editor"),
            (None, _) => {}
            _ => match fs::read(p).map(Doc::from_bytes) {
                Ok(Some(d)) => self.doc = d,
                Ok(None) => self.ask = Ask::Broken("This is not a text"),
                Err(_) => self.ask = Ask::Broken("This file cannot be read"),
            },
        }
        self.folds.clear();
        (self.at, self.mark) = ((0, 0), None);
    }

    fn keep_draft(&mut self) {
        self.fresh = false;
        let ok = (|| {
            let dir = self.draft.parent()?;
            fs::create_dir_all(dir).ok()?;
            let new = dir.join(format!("new-{}", std::process::id()));
            // it may be a private text
            let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new).ok()?;
            f.write_all(self.doc.lines.join("\n").as_bytes()).ok()?;
            f.sync_all().ok()?;
            fs::rename(&new, &self.draft).ok()
        })();
        if ok.is_none() {
            eprintln!("yurt-shell: the unsaved text cannot be kept");
        }
    }
    fn drop_draft(&mut self) {
        self.fresh = false;
        let _ = fs::remove_file(&self.draft);
    }

    fn save(&mut self, over: bool, cx: &mut Cx) {
        let Some(p) = &self.path else {
            let first: String = self.doc.lines[0].chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(30).collect();
            self.ask = Ask::Name(if first.trim().is_empty() { cx.lang.t("New text").into() } else { first.trim().into() });
            return;
        };
        if !over && self.stamp.is_some() && stamp(p).is_some_and(|s| Some(s) != self.stamp) {
            self.ask = Ask::Changed;
            return;
        }
        match doc::save(p, &self.doc.bytes()) {
            Ok(()) => {
                self.stamp = stamp(p);
                self.doc.was_saved();
                self.drop_draft();
                (self.ask, self.message) = (Ask::No, None);
                cx.close = self.then_close;
            }
            Err(e) => {
                let why = if e.kind() == std::io::ErrorKind::PermissionDenied { cx.lang.t("This file may not be changed").into() } else { e.to_string() };
                (self.ask, self.then_close, self.message) = (Ask::No, false, Some(why));
            }
        }
    }
    fn name(&mut self, name: String, cx: &mut Cx) {
        let name = name.trim().replace('/', "-");
        if name.is_empty() || name.starts_with('.') {
            return;
        }
        let name = if name.contains('.') { name } else { name + ".txt" };
        let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Documents");
        let _ = fs::create_dir_all(&dir);
        self.drop_draft();
        let free = (1..1000).map(|n| dir.join(ops::numbered(name.as_ref(), n))).find(|p| !p.exists());
        self.path = free;
        (self.draft, self.font) = (draft_of(self.path.as_deref()), font(self.path.as_deref()));
        self.folds.clear();
        self.save(false, cx);
        if let (Some(p), true) = (&self.path, self.message.is_none()) {
            self.message = Some(cx.lang.tn("Saved in Documents as {n}", p.file_name().unwrap_or_default().to_string_lossy()));
        }
    }

    // ---- places on the screen ----

    fn fix(&mut self, ink: &mut Ink, s: f32) {
        let (font, size, room) = (self.font, self.size * s, self.room);
        let fold = |l: &String| doc::fold(l, room, |c| width(ink, font, size, c));
        if self.made != (room, size) || self.folds.is_empty() || self.doc.news.len() > 1 {
            self.made = (room, size);
            self.doc.news.clear();
            self.folds = self.doc.lines.iter().map(fold).collect();
            return;
        }
        if let Some((from, old, new)) = self.doc.news.pop() {
            let fresh: Vec<_> = self.doc.lines[from..=new].iter().map(fold).collect();
            self.folds.splice(from..=old, fresh);
        }
    }
    fn row_height(&self, s: f32) -> f32 {
        (self.size * 1.55 * s).round()
    }
    /// The row of a place in its line, and the bytes of that row
    fn row_of(&self, a: At) -> (usize, usize, usize) {
        let f = &self.folds[a.0];
        let r = f.partition_point(|b| *b as usize <= a.1);
        (r, if r == 0 { 0 } else { f[r - 1] as usize }, f.get(r).map_or(self.doc.lines[a.0].len(), |b| *b as usize))
    }
    fn rows_before(&self, line: usize) -> usize {
        self.folds[..line].iter().map(|f| f.len() + 1).sum()
    }
    fn x_of(&self, a: At, ink: &mut Ink, s: f32) -> f32 {
        let (_, from, _) = self.row_of(a);
        self.doc.lines[a.0][from..a.1].chars().map(|c| width(ink, self.font, self.size * s, c)).sum()
    }
    /// The place nearest to `x` in a row counted from the top of the text
    fn place(&self, row: usize, x: f32, ink: &mut Ink, s: f32) -> At {
        let mut left = row;
        for (i, f) in self.folds.iter().enumerate() {
            if left > f.len() {
                left -= f.len() + 1;
                continue;
            }
            let from = if left == 0 { 0 } else { f[left - 1] as usize };
            let to = f.get(left).map_or(self.doc.lines[i].len(), |b| *b as usize);
            let (mut at, mut last, mut pen) = (from, from, 0.0);
            for c in self.doc.lines[i][from..to].chars() {
                let w = width(ink, self.font, self.size * s, c);
                if pen + w / 2.0 > x {
                    break;
                }
                pen += w;
                last = at;
                at += c.len_utf8();
            }
            // the end of a folded row is the beginning of the next one
            return (i, if at == to && left < f.len() { last } else { at });
        }
        self.doc.end()
    }
    fn under(&self, cx: &mut Cx) -> At {
        let y = cx.mouse.1 - TOP * cx.scale + *cx.scroll;
        self.place((y.max(0.0) / self.row_height(cx.scale)) as usize, cx.mouse.0 - SIDE * cx.scale, cx.ink, cx.scale)
    }
    /// Scrolls so that the cursor can be seen.
    fn show(&mut self, cx: &mut Cx) {
        self.fix(cx.ink, cx.scale);
        let h = self.row_height(cx.scale);
        let y = (self.rows_before(self.at.0) + self.row_of(self.at).0) as f32 * h;
        let page = cx.height - (TOP + 20.0) * cx.scale;
        *cx.scroll = cx.scroll.clamp((y + 2.0 * h - page).max(0.0), y.max((y + 2.0 * h - page).max(0.0)));
    }

    // ---- changes ----

    fn marked(&self) -> Option<(At, At)> {
        self.mark.filter(|m| *m != self.at).map(|m| (m.min(self.at), m.max(self.at)))
    }
    fn put(&mut self, t: &str) {
        let (a, b) = self.marked().unwrap_or((self.at, self.at));
        self.set(a, b, t);
    }
    fn set(&mut self, a: At, b: At, t: &str) {
        self.at = self.doc.replace(a, b, t);
        (self.mark, self.keep, self.fresh, self.message) = (None, None, true, None);
    }
    fn go(&mut self, to: At, shift: bool) {
        self.mark = if shift { self.mark.or(Some(self.at)) } else { None };
        (self.at, self.keep) = (to, None);
        self.doc.moved();
    }
    fn up_down(&mut self, by: isize, cx: &mut Cx) {
        self.fix(cx.ink, cx.scale);
        let x = self.keep.unwrap_or_else(|| self.x_of(self.at, cx.ink, cx.scale));
        let row = self.rows_before(self.at.0) + self.row_of(self.at).0;
        let to = match row.checked_add_signed(by) {
            Some(r) => self.place(r, x, cx.ink, cx.scale),
            None => (0, 0),
        };
        self.go(to, cx.shift);
        self.keep = Some(x);
    }
    fn next(&mut self, forward: bool, again: bool) {
        let Some(f) = self.find.clone() else { return };
        let (a, b) = self.marked().unwrap_or((self.at, self.at));
        if let Some((a, b)) = self.doc.find(&f, if again && forward { b } else { a }, forward) {
            (self.mark, self.at) = (Some(a), b);
        } else {
            self.mark = None;
        }
    }
    fn run(&mut self, d: Do, cx: &mut Cx) {
        match d {
            Do::Save => self.save(false, cx),
            Do::Undo | Do::Redo => {
                if let Some(at) = if d == Do::Undo { self.doc.back() } else { self.doc.again() } {
                    (self.at, self.mark, self.keep, self.fresh) = (at, None, None, true);
                }
            }
            Do::Find => self.find = if self.find.is_some() { None } else { Some(self.marked().filter(|m| m.0.0 == m.1.0).map(|m| self.doc.part(m.0, m.1)).unwrap_or_default()) },
            Do::Cut | Do::Copy => {
                if let Some((a, b)) = self.marked() {
                    cx.copy = Some(self.doc.part(a, b));
                    if d == Do::Cut {
                        self.put("");
                    }
                }
            }
            Do::Paste => cx.paste = true,
            Do::All => (self.mark, self.at) = (Some((0, 0)), self.doc.end()),
            Do::Drop => {
                self.drop_draft();
                cx.close = true;
            }
            Do::Over => self.save(true, cx),
            Do::Reload => {
                self.ask = Ask::No;
                self.then_close = false;
                self.drop_draft();
                self.load();
            }
            Do::Back => (self.ask, self.then_close) = (Ask::No, false),
        }
    }

    fn draw_text(&mut self, ui: &mut Ui<Act>) {
        let s = ui.s;
        self.room = ((ui.w - SIDE * 2.0 - 8.0) * s).floor();
        self.fix(ui.ink, s);
        let (h, size, marked) = (self.row_height(s), self.size * s, self.marked());
        let (x, top, bottom) = (SIDE * s, TOP * s, ui.h * s - 14.0 * s);
        ui.cv.clip = Rect::new(0.0, top, ui.w * s, bottom - top);
        let rows = self.rows_before(self.folds.len());
        ui.deepest = (rows as f32 * h - (bottom - top) + h).max(0.0);
        let mut y = top - ui.scroll;
        'all: for (i, f) in self.folds.iter().enumerate() {
            let line = &self.doc.lines[i];
            if y + (f.len() + 1) as f32 * h < top {
                y += (f.len() + 1) as f32 * h;
                continue;
            }
            // a line can have more rows than the screen has many times over
            let skip = ((top - y) / h).floor().max(0.0) as usize;
            for r in skip..=f.len() {
                let ry = y + r as f32 * h;
                if ry > bottom {
                    break 'all;
                }
                let from = if r == 0 { 0 } else { f[r - 1] as usize };
                let to = f.get(r).map_or(line.len(), |b| *b as usize);
                let (mut pen, mut piece, mut start) = (x, from, x);
                let (mut light, mut cursor) = (None, None);
                for (b, c) in line[from..to].char_indices().map(|(b, c)| (b + from, c)).chain([(to, '\n')]) {
                    if (i, b) == self.at && (b < to || r == f.len()) {
                        cursor = Some(pen);
                    }
                    let inside = marked.is_some_and(|(m, n)| m <= (i, b) && (i, b) < n);
                    match (light, inside && (c != '\n' || r == f.len())) {
                        (None, true) => light = Some(pen),
                        (Some(l), false) => {
                            ui.cv.round(Rect::new(l, ry, pen - l, h), 4.0 * s, Color::ACCENT.alpha(0.35));
                            light = None;
                        }
                        _ => {}
                    }
                    if c == '\n' {
                        break;
                    }
                    pen += width(ui.ink, self.font, size, c);
                }
                if let Some(l) = light {
                    // the end of the line is marked too
                    ui.cv.round(Rect::new(l, ry, pen + 7.0 * s - l, h), 4.0 * s, Color::ACCENT.alpha(0.35));
                }
                pen = x;
                for (b, c) in line[from..to].char_indices().map(|(b, c)| (b + from, c)) {
                    let w = width(ui.ink, self.font, size, c);
                    if c.is_control() {
                        ui.ink.text(ui.cv, &line[piece..b], self.font, size, start, ry + h / 2.0, Color::TEXT);
                        (piece, start) = (b + c.len_utf8(), pen + w);
                    }
                    pen += w;
                }
                ui.ink.text(ui.cv, &line[piece..to], self.font, size, start, ry + h / 2.0, Color::TEXT);
                if let Some(c) = cursor.filter(|_| self.find.is_none() && self.ask == Ask::No) {
                    ui.cv.round(Rect::new(c - s, ry + h * 0.12, 2.0 * s, h * 0.76), s, Color::ACCENT);
                }
            }
            y += (f.len() + 1) as f32 * h;
        }
        ui.drag(Rect::new(0.0, TOP, ui.w, ui.h - TOP), Act::Text);
        if ui.deepest > 0.0 {
            // how far down this is
            let (all, seen) = (rows as f32 * h + h, bottom - top);
            let long = (seen * seen / all).max(30.0 * s);
            ui.cv.round(Rect::new(ui.w * s - 12.0 * s, top + (seen - long) * (ui.scroll / ui.deepest).min(1.0), 4.0 * s, long), 2.0 * s, Color::PALE);
        }
        ui.clip(None);
    }

    fn draw_menu(&self, ui: &mut Ui<Act>) {
        let Some((x, y)) = self.menu else { return };
        let l = ui.lang;
        let all: Vec<(Do, &str, &str)> = [(Do::Cut, "Cut", "Ctrl+X"), (Do::Copy, "Copy", "Ctrl+C"), (Do::Paste, "Paste", "Ctrl+V"), (Do::All, "Choose all", "Ctrl+A")].into_iter().filter(|d| self.marked().is_some() || !matches!(d.0, Do::Cut | Do::Copy)).collect();
        let h = all.len() as f32 * 40.0 + 16.0;
        let r = Rect::new((x / ui.s).min(ui.w - 242.0), (y / ui.s).min(ui.h - h - 10.0).max(10.0), 230.0, h);
        ui.hit(Rect::new(0.0, 0.0, ui.w, ui.h), Act::Nothing);
        ui.round(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 21.0, Color::EDGE);
        ui.round(r, 20.0, Color(24, 42, 47, 1.0));
        for (i, (d, t, keys)) in all.into_iter().enumerate() {
            let b = Rect::new(r.x + 8.0, r.y + 8.0 + i as f32 * 40.0, r.w - 16.0, 40.0);
            if ui.hit(b, Act::Do(d)) {
                ui.round(b, 14.0, Color::TEXT.alpha(0.1));
            }
            ui.text(l.t(t), Weight::Medium, 16.0, b.x + 14.0, b.y + 20.0, Color::TEXT);
            ui.right(keys, Weight::Regular, 13.0, b.x + b.w - 12.0, b.y + 20.0, Color::SOFT);
        }
    }

    fn draw_ask(&self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        let (title, more, all): (&str, &str, &[(Do, &str)]) = match &self.ask {
            Ask::No => return,
            Ask::Broken(why) => return ui.centre(l.t(why), Weight::Medium, 18.0, Rect::new(30.0, TOP, ui.w - 60.0, ui.h - TOP), Color::SOFT),
            Ask::Close => ("Save your changes?", "Without saving they are gone", &[(Do::Save, "Save"), (Do::Drop, "Do not save"), (Do::Back, "Cancel")]),
            Ask::Name(_) => ("What is the text called?", "", &[(Do::Save, "Save"), (Do::Back, "Cancel")]),
            Ask::Changed => ("Another program has changed this file", "Which text do you want to keep?", &[(Do::Over, "Mine"), (Do::Reload, "The other one"), (Do::Back, "Cancel")]),
        };
        ui.hit(Rect::new(0.0, 0.0, ui.w, ui.h), Act::Nothing);
        ui.round(Rect::new(0.0, 0.0, ui.w, ui.h), 28.0, Color(8, 20, 24, 0.55));
        let r = Rect::new((ui.w - 500.0) / 2.0, (ui.h - 190.0) / 2.0, 500.0, 190.0);
        ui.round(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 29.0, Color::EDGE);
        ui.round(r, 28.0, Color(24, 42, 47, 1.0));
        ui.text(l.t(title), Weight::Semi, 19.0, r.x + 28.0, r.y + 38.0, Color::TEXT);
        if let Ask::Name(n) = &self.ask {
            ui.field(Rect::new(r.x + 24.0, r.y + 64.0, r.w - 48.0, 42.0), None, n, "");
        } else {
            ui.text(l.t(more), Weight::Regular, 16.0, r.x + 28.0, r.y + 72.0, Color::SOFT);
        }
        let mut x = r.x + 24.0;
        for (i, (d, t)) in all.iter().enumerate() {
            let b = Rect::new(x, r.y + r.h - 62.0, ui.width(l.t(t), Weight::Semi, 15.0) + 48.0, 40.0);
            ui.button(l.t(t), b, Act::Do(*d));
            if i == 0 {
                ui.round(b, 20.0, Color::ACCENT);
                ui.centre(l.t(t), Weight::Semi, 15.0, b, DARK);
            }
            x += b.w + 10.0;
        }
    }
}

impl App for Text {
    type Act = Act;
    const ID: &'static str = "yurt-text";
    const SIZE: (f32, f32) = (940.0, 720.0);
    fn title(&self) -> &'static str {
        "Text"
    }

    fn draw(&mut self, ui: &mut Ui<Act>) {
        let l = ui.lang;
        if !matches!(self.ask, Ask::Broken(_)) {
            self.draw_text(ui);
        }
        ui.icon(icons::DOCUMENT, 22.0, 28.0, 25.0, Color::ACCENT);
        let mut x = ui.window_buttons(36.0) - 8.0;
        if !matches!(self.ask, Ask::Broken(_)) {
            let w = ui.width(l.t("Save"), Weight::Semi, 15.0) + 36.0;
            x -= w;
            let b = Rect::new(x, 18.0, w, 36.0);
            if self.doc.changed() {
                ui.hit(b, Act::Do(Do::Save));
                ui.round(b, 18.0, Color::ACCENT);
                ui.centre(l.t("Save"), Weight::Semi, 15.0, b, DARK);
            } else {
                ui.centre(l.t("Saved"), Weight::Medium, 15.0, b, Color::SOFT);
            }
            for (d, icon) in [(Do::Undo, icons::UNDO), (Do::Find, icons::SEARCH)] {
                x -= 44.0;
                let b = Rect::new(x, 18.0, 36.0, 36.0);
                if ui.hit(b, Act::Do(d)) {
                    ui.round(b, 18.0, Color::PALE);
                }
                ui.icon(icon, 18.0, b.x + 9.0, b.y + 9.0, if d == Do::Find && self.find.is_some() { Color::ACCENT } else { Color::TEXT });
            }
        }
        if let Some(f) = &self.find {
            ui.field(Rect::new(62.0, 16.0, x - 82.0, 40.0), None, f, l.t("Search in this text"));
        } else {
            let name = self.path.as_ref().and_then(|p| p.file_name()).map_or(l.t("New text").to_string(), |n| n.to_string_lossy().into_owned());
            let name = ui.fit(&name, Weight::Semi, 19.0, x - 82.0);
            let w = ui.text(&name, Weight::Semi, 19.0, 62.0, 36.0, Color::TEXT);
            if let Some(m) = &self.message {
                let m = ui.fit(m, Weight::Regular, 14.0, (x - 100.0 - w).max(0.0));
                ui.text(&m, Weight::Regular, 14.0, 78.0 + w, 37.0, Color::SOFT);
            }
        }
        self.draw_menu(ui);
        self.draw_ask(ui);
    }

    fn slide(&mut self, a: Act, _: f32, cx: &mut Cx) {
        if a != Act::Text || self.folds.len() != self.doc.lines.len() {
            return;
        }
        let to = self.under(cx);
        if self.pulling {
            self.mark = self.mark.or(Some(self.at));
            self.at = to;
            return self.show(cx);
        }
        self.pulling = true;
        let times = self.pressed.filter(|p| p.0.elapsed() < Duration::from_millis(400) && p.1 == to).map_or(1, |p| p.2 + 1);
        self.pressed = Some((Instant::now(), to, times));
        self.go(to, cx.shift);
        match times {
            2 => (self.mark, self.at) = { let w = self.doc.word(to); (Some(w.0), w.1) },
            3 => (self.mark, self.at) = (Some((to.0, 0)), (to.0, self.doc.lines[to.0].len())),
            _ => {}
        }
        // a small shake of the hand does not change the word
        self.pulling = times == 1;
    }
    fn dropped(&mut self) {
        self.pulling = false;
        if self.mark == Some(self.at) {
            self.mark = None;
        }
    }
    fn right(&mut self, _: Option<Act>, cx: &mut Cx) {
        if self.ask == Ask::No && cx.mouse.1 > TOP * cx.scale {
            let to = self.under(cx);
            if self.marked().is_none_or(|(a, b)| to < a || to > b) {
                self.go(to, false);
            }
            self.menu = Some(cx.mouse);
        }
    }

    fn act(&mut self, a: Act, cx: &mut Cx) {
        self.menu = None;
        match a {
            Act::Do(Do::Save) if matches!(self.ask, Ask::Name(_)) => self.key(Keysym::Return, "", false, cx),
            Act::Do(d) => {
                self.run(d, cx);
                if matches!(d, Do::Undo | Do::Redo | Do::Cut) {
                    self.show(cx);
                }
            }
            Act::Text | Act::Nothing => {}
        }
    }
    fn double(&mut self, a: Act, cx: &mut Cx) {
        self.act(a, cx);
    }

    fn key(&mut self, k: Keysym, text: &str, ctrl: bool, cx: &mut Cx) {
        if self.menu.take().is_some() && k == Keysym::Escape {
            return;
        }
        let typed: String = text.chars().filter(|c| !c.is_control()).collect();
        match &mut self.ask {
            Ask::Name(n) => {
                match k {
                    Keysym::Return | Keysym::KP_Enter => {
                        let n = n.clone();
                        self.name(n, cx);
                    }
                    Keysym::Escape => self.run(Do::Back, cx),
                    Keysym::BackSpace => drop(n.pop()),
                    _ if !ctrl => n.push_str(&typed),
                    _ => {}
                }
                return;
            }
            Ask::No => {}
            Ask::Broken(_) => return,
            Ask::Close | Ask::Changed => {
                if k == Keysym::Escape {
                    self.run(Do::Back, cx);
                }
                return;
            }
        }
        if let Some(f) = &mut self.find {
            match k {
                Keysym::Escape => self.find = None,
                Keysym::Return | Keysym::KP_Enter => self.next(!cx.shift, true),
                Keysym::BackSpace => {
                    f.pop();
                    self.next(true, false);
                }
                Keysym::f if ctrl => self.find = None,
                _ if !ctrl && !typed.is_empty() => {
                    f.push_str(&typed);
                    self.next(true, false);
                }
                _ if ctrl => {
                    self.find = None;
                    return self.key(k, text, ctrl, cx);
                }
                _ => return,
            }
            return self.show(cx);
        }
        let (shift, at) = (cx.shift, self.at);
        let page = ((cx.height - TOP * cx.scale) / self.row_height(cx.scale)) as isize - 2;
        self.fix(cx.ink, cx.scale);
        let row = self.row_of(at);
        match k {
            Keysym::Left if !shift && !ctrl && self.marked().is_some() => { let m = self.marked(); self.go(m.map_or(at, |m| m.0), false) }
            Keysym::Right if !shift && !ctrl && self.marked().is_some() => { let m = self.marked(); self.go(m.map_or(at, |m| m.1), false) }
            Keysym::Left => self.go(if ctrl { self.doc.word_left(at) } else { self.doc.left(at) }, shift),
            Keysym::Right => self.go(if ctrl { self.doc.word_right(at) } else { self.doc.right(at) }, shift),
            Keysym::Up => self.up_down(-1, cx),
            Keysym::Down => self.up_down(1, cx),
            Keysym::Page_Up => self.up_down(-page.max(1), cx),
            Keysym::Page_Down => self.up_down(page.max(1), cx),
            Keysym::Home => self.go(if ctrl { (0, 0) } else { (at.0, row.1) }, shift),
            Keysym::End if ctrl => self.go(self.doc.end(), shift),
            Keysym::End => {
                let last = row.0 == self.folds[at.0].len();
                self.go(if last { (at.0, row.2) } else { self.doc.left((at.0, row.2)) }, shift);
            }
            Keysym::BackSpace | Keysym::Delete if self.marked().is_some() => self.put(""),
            Keysym::BackSpace => self.set(if ctrl { self.doc.word_left(at) } else { self.doc.left(at) }, at, ""),
            Keysym::Delete => self.set(at, if ctrl { self.doc.word_right(at) } else { self.doc.right(at) }, ""),
            Keysym::Return | Keysym::KP_Enter => {
                // the next line begins below this one
                let l = &self.doc.lines[at.0][..at.1];
                let space: String = l.chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
                self.put(&format!("\n{space}"));
            }
            Keysym::Tab if !ctrl => self.put("\t"),
            _ if ctrl => {
                let d = match k {
                    Keysym::s | Keysym::S => Do::Save,
                    Keysym::Z => Do::Redo,
                    Keysym::z if shift => Do::Redo,
                    Keysym::z => Do::Undo,
                    Keysym::y | Keysym::Y => Do::Redo,
                    Keysym::f | Keysym::F => Do::Find,
                    Keysym::x | Keysym::X => Do::Cut,
                    Keysym::c | Keysym::C => Do::Copy,
                    Keysym::v | Keysym::V => Do::Paste,
                    Keysym::a | Keysym::A => {
                        // the page stays where it is
                        return self.run(Do::All, cx);
                    }
                    Keysym::plus | Keysym::equal | Keysym::KP_Add | Keysym::minus | Keysym::KP_Subtract => {
                        self.size = (self.size + if matches!(k, Keysym::minus | Keysym::KP_Subtract) { -1.0 } else { 1.0 }).clamp(11.0, 40.0);
                        return self.show(cx);
                    }
                    _ => return,
                };
                self.run(d, cx);
            }
            _ if !typed.is_empty() => self.put(&typed),
            _ => return,
        }
        self.show(cx);
    }

    fn pasted(&mut self, t: String, cx: &mut Cx) {
        let t = t.replace("\r\n", "\n").replace('\0', "");
        let line = t.lines().next().unwrap_or_default();
        match (&mut self.ask, &mut self.find) {
            (Ask::Name(n), _) => n.push_str(line),
            (Ask::No, Some(f)) => f.push_str(line),
            (Ask::No, None) => {
                self.doc.moved();
                self.put(&t);
                self.doc.moved();
                self.show(cx);
            }
            _ => {}
        }
    }

    fn every(&self) -> Option<Duration> {
        self.fresh.then_some(Duration::from_secs(4))
    }
    fn tick(&mut self, _: &mut Cx) -> bool {
        if self.fresh && self.doc.changed() {
            self.keep_draft();
        } else if self.fresh {
            self.drop_draft();
        }
        false
    }
    fn closing(&mut self) -> bool {
        if matches!(self.ask, Ask::Broken(_)) {
            return true;
        }
        // an empty new text is nothing to ask about
        if !self.doc.changed() || (self.path.is_none() && self.doc.end() == (0, 0)) {
            self.drop_draft();
            return true;
        }
        self.keep_draft();
        (self.ask, self.then_close, self.menu) = (Ask::Close, true, None);
        false
    }
}
