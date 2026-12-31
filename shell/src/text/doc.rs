//! The text itself: lines, changes that can be taken back, and files that never end up half written.
use std::{fs, io::{self, Write}, os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt}, path::Path};

/// Line, and byte in it
pub type At = (usize, usize);

struct Change {
    at: At,
    old: String,
    new: String,
}

/// How the file was written, so that it is written the same way again
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Form {
    /// Lines end as on Windows
    pub windows: bool,
    /// Not UTF-8 but the older Turkish letters of Windows
    pub old: bool,
}

#[derive(Default)]
pub struct Doc {
    pub lines: Vec<String>,
    pub form: Form,
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// How many changes the file on the disk has; nothing when that state is gone
    saved: Option<usize>,
    /// The next letter starts a new step
    apart: bool,
    /// Lines that changed since somebody looked: from, old last, new last
    pub news: Vec<(usize, usize, usize)>,
}

pub const LARGEST: u64 = 16 << 20;
const STEPS: usize = 5000;
const TURKISH: [(u8, char); 6] = [(0xD0, 'Ğ'), (0xDD, 'İ'), (0xDE, 'Ş'), (0xF0, 'ğ'), (0xFD, 'ı'), (0xFE, 'ş')];

/// Nothing when this is not a text.
fn decode(b: Vec<u8>) -> Option<(String, bool)> {
    if b.contains(&0) {
        return None;
    }
    Some(match String::from_utf8(b) {
        Ok(t) => (t, false),
        Err(e) => (e.as_bytes().iter().map(|b| TURKISH.iter().find(|t| t.0 == *b).map_or(*b as char, |t| t.1)).collect(), true),
    })
}
/// Nothing when a letter is not among the old ones.
fn encode(t: &str) -> Option<Vec<u8>> {
    t.chars().map(|c| TURKISH.iter().find(|t| t.1 == c).map(|t| t.0).or(u8::try_from(c).ok().filter(|b| !TURKISH.iter().any(|t| t.0 == *b)))).collect()
}

impl Doc {
    pub fn new(text: &str, form: Form) -> Doc {
        Doc { lines: text.split('\n').map(String::from).collect(), form, saved: Some(0), apart: true, ..Default::default() }
    }

    pub fn from_bytes(b: Vec<u8>) -> Option<Doc> {
        let (mut t, old) = decode(b)?;
        // only when every line does; a mixed file stays as it is
        let windows = t.contains('\n') && t.matches('\n').count() == t.matches("\r\n").count();
        if windows {
            t = t.replace("\r\n", "\n");
        }
        Some(Doc::new(&t, Form { windows, old }))
    }

    pub fn bytes(&self) -> Vec<u8> {
        let t = self.lines.join(if self.form.windows { "\r\n" } else { "\n" });
        if self.form.old && let Some(b) = encode(&t) { b } else { t.into_bytes() }
    }

    pub fn changed(&self) -> bool {
        self.saved != Some(self.undo.len())
    }
    pub fn was_saved(&mut self) {
        (self.saved, self.apart) = (Some(self.undo.len()), true);
    }
    /// The text is not what the disk has, whatever is taken back.
    pub fn differs(&mut self) {
        self.saved = None;
    }

    pub fn end(&self) -> At {
        (self.lines.len() - 1, self.lines.last().map_or(0, |l| l.len()))
    }
    pub fn part(&self, a: At, b: At) -> String {
        if a.0 == b.0 {
            return self.lines[a.0][a.1..b.1].to_string();
        }
        let mut t = self.lines[a.0][a.1..].to_string();
        for l in &self.lines[a.0 + 1..b.0] {
            t.push('\n');
            t += l;
        }
        t + "\n" + &self.lines[b.0][..b.1]
    }

    /// Returns where the new text ends.
    fn put(&mut self, a: At, b: At, new: &str) -> At {
        let tail = self.lines[b.0][b.1..].to_string();
        let mut parts = new.split('\n');
        self.lines[a.0].truncate(a.1);
        self.lines[a.0] += parts.next().unwrap_or_default();
        let more: Vec<String> = parts.map(String::from).collect();
        let last = a.0 + more.len();
        self.lines.splice(a.0 + 1..b.0 + 1, more);
        let end = (last, self.lines[last].len());
        self.lines[last] += &tail;
        self.news.push((a.0, b.0, last));
        end
    }
    fn after(at: At, t: &str) -> At {
        match t.rfind('\n') {
            Some(i) => (at.0 + t.matches('\n').count(), t.len() - i - 1),
            None => (at.0, at.1 + t.len()),
        }
    }

    /// Everything that changes the text goes through here.
    pub fn replace(&mut self, a: At, b: At, new: &str) -> At {
        let old = self.part(a, b);
        if old.is_empty() && new.is_empty() {
            return a;
        }
        self.redo.clear();
        if self.saved.is_some_and(|s| s > self.undo.len()) {
            self.saved = None;
        }
        // letters typed one after another are one step, up to the end of a word
        let joins = !self.apart && old.is_empty() && !new.contains('\n') && new.chars().count() == 1 && self.saved != Some(self.undo.len());
        match self.undo.last_mut().filter(|l| joins && l.old.is_empty() && !l.new.contains('\n') && Self::after(l.at, &l.new) == a && !(l.new.ends_with(' ') && new != " ")) {
            Some(l) => l.new += new,
            None => self.undo.push(Change { at: a, old, new: new.into() }),
        }
        self.apart = false;
        if self.undo.len() > STEPS {
            self.undo.remove(0);
            self.saved = self.saved.and_then(|s| s.checked_sub(1));
        }
        self.put(a, b, new)
    }
    /// Takes the last step back. Returns the place for the cursor.
    pub fn back(&mut self) -> Option<At> {
        let c = self.undo.pop()?;
        self.apart = true;
        let to = self.put(c.at, Self::after(c.at, &c.new), &c.old);
        self.redo.push(c);
        Some(to)
    }
    pub fn again(&mut self) -> Option<At> {
        let c = self.redo.pop()?;
        self.apart = true;
        let to = self.put(c.at, Self::after(c.at, &c.old), &c.new);
        self.undo.push(c);
        Some(to)
    }
    /// The cursor was moved.
    pub fn moved(&mut self) {
        self.apart = true;
    }

    pub fn left(&self, a: At) -> At {
        match self.lines[a.0][..a.1].chars().next_back() {
            Some(c) => (a.0, a.1 - c.len_utf8()),
            None if a.0 > 0 => (a.0 - 1, self.lines[a.0 - 1].len()),
            None => a,
        }
    }
    pub fn right(&self, a: At) -> At {
        match self.lines[a.0][a.1..].chars().next() {
            Some(c) => (a.0, a.1 + c.len_utf8()),
            None if a.0 + 1 < self.lines.len() => (a.0 + 1, 0),
            None => a,
        }
    }
    fn letter(&self, a: At) -> Option<bool> {
        self.lines[a.0][a.1..].chars().next().map(|c| c.is_alphanumeric() || c == '_')
    }
    pub fn word_left(&self, mut a: At) -> At {
        let start = a;
        while a != (0, 0) && (a == start || self.letter(a) != Some(true) || (a.1 > 0 && self.letter(self.left(a)) == Some(true))) {
            a = self.left(a);
        }
        a
    }
    pub fn word_right(&self, mut a: At) -> At {
        let end = self.end();
        while a != end && self.letter(a) != Some(true) {
            a = self.right(a);
        }
        while a != end && self.letter(a) == Some(true) {
            a = self.right(a);
        }
        a
    }
    /// The word around a place
    pub fn word(&self, a: At) -> (At, At) {
        let (mut from, mut to) = (a, a);
        while from.1 > 0 && self.letter(self.left(from)) == Some(true) {
            from = self.left(from);
        }
        while self.letter(to) == Some(true) {
            to = self.right(to);
        }
        if from == to && to.1 < self.lines[to.0].len() { (from, self.right(to)) } else { (from, to) }
    }

    /// The next place of `what`, large or small letters, around the end of the text.
    pub fn find(&self, what: &str, from: At, forward: bool) -> Option<(At, At)> {
        let what: Vec<char> = what.chars().map(small).collect();
        if what.is_empty() {
            return None;
        }
        let n = self.lines.len();
        let places = |i: usize| {
            let l: Vec<(usize, char)> = self.lines[i].char_indices().map(|(b, c)| (b, small(c))).collect();
            (0..(l.len() + 1).saturating_sub(what.len())).filter(|s| l[*s..].iter().map(|x| x.1).take(what.len()).eq(what.iter().copied()))
                .map(|s| ((i, l[s].0), (i, l.get(s + what.len()).map_or(self.lines[i].len(), |x| x.0)))).collect::<Vec<_>>()
        };
        (0..=n).find_map(|k| {
            let i = if forward { (from.0 + k) % n } else { (from.0 + n - k % n) % n };
            let mut p = places(i).into_iter();
            match (k, forward) {
                (0, true) => p.find(|x| x.0 >= from),
                (0, false) => p.rfind(|x| x.0 < from),
                (_, true) => p.next(),
                (_, false) => p.next_back(),
            }
        })
    }
}

fn small(c: char) -> char {
    match c {
        // the same letters for whoever searches in Turkish
        'İ' | 'I' | 'ı' => 'i',
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

/// Where a line is folded so that it is no wider than `max`: the bytes at which a new row begins.
pub fn fold(line: &str, max: f32, mut width: impl FnMut(char) -> f32) -> Vec<u32> {
    let (mut rows, mut x, mut start, mut space) = (vec![], 0.0, 0, None);
    for (i, c) in line.char_indices() {
        let w = width(c);
        if x + w > max && i > start && c != ' ' {
            // after the last space, or in the middle of a word that is longer than the row
            let (cut, left) = space.take().filter(|s: &(usize, f32)| s.0 > start).unwrap_or((i, x));
            rows.push(cut as u32);
            (start, x) = (cut, x - left);
        }
        x += w;
        if c == ' ' || c == '\t' {
            space = Some((i + 1, x));
        }
    }
    rows
}

/// Writes beside the file first and then takes its place, so a power cut leaves the old or the new one.
pub fn save(to: &Path, data: &[u8]) -> io::Result<()> {
    // a link stays a link
    let to = fs::canonicalize(to).unwrap_or(to.to_path_buf());
    let was = fs::metadata(&to).ok();
    if was.as_ref().is_some_and(|m| m.permissions().readonly() || m.mode() & 0o222 == 0) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let name = to.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    let beside = to.with_file_name(format!(".{}.{}.yurt", name.chars().take(60).collect::<String>(), std::process::id()));
    let mode = was.as_ref().map_or(0o644, |m| m.mode() & 0o7777);
    let made = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&beside);
    let whole = |mut f: fs::File| -> io::Result<()> {
        f.write_all(data)?;
        f.set_permissions(fs::Permissions::from_mode(mode))?;
        f.sync_all()
    };
    match made {
        // a file of somebody else, or one with a second name, must keep its place on the disk
        Ok(f) if was.as_ref().is_none_or(|m| m.nlink() == 1 && f.metadata().is_ok_and(|n| (n.uid(), n.gid()) == (m.uid(), m.gid()))) => {
            let r = whole(f).and_then(|_| fs::rename(&beside, &to));
            if r.is_err() {
                let _ = fs::remove_file(&beside);
            }
            r
        }
        other => {
            if other.is_ok() {
                let _ = fs::remove_file(&beside);
            }
            let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&to)?;
            f.write_all(data)?;
            f.sync_all()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps() {
        let mut d = Doc::from_bytes(b"one\ntwo\nthree".to_vec()).unwrap();
        assert!(!d.changed());
        let mut at = (1, 3);
        for c in " and more".chars() {
            at = d.replace(at, at, &c.to_string());
        }
        assert_eq!((d.lines[1].as_str(), d.changed()), ("two and more", true));
        d.back();
        assert_eq!(d.lines[1], "two and ");
        d.back();
        assert_eq!((d.back(), d.back()), (Some((1, 3)), None));
        assert!(!d.changed());
        while d.again().is_some() {}
        assert_eq!(d.lines[1], "two and more");
        assert_eq!(d.replace((0, 1), (2, 2), "X\nY"), (1, 1));
        assert_eq!(d.lines, ["oX", "Yree"]);
        d.was_saved();
        d.back();
        assert_eq!((d.lines.join("|").as_str(), d.changed()), ("one|two and more|three", true));
        // the saved state cannot come back after this
        d.replace((0, 0), (0, 0), "z");
        d.back();
        assert!(d.changed());
    }
    #[test]
    fn long_history() {
        let mut d = Doc::new("", Form::default());
        for _ in 0..STEPS + 10 {
            d.moved();
            d.replace((0, 0), (0, 0), "a");
        }
        while d.back().is_some() {}
        assert!(d.lines[0].len() == 10 && d.changed());
    }
    #[test]
    fn files() {
        for b in [&b""[..], b"a", b"a\n", b"a\r\nb\r\n", b"a\r\nb\n", b"\xef\xbb\xbfx\n", "ağ\n".as_bytes(), b"\xfe\xfd\xe7\x80 \xd0\n"] {
            assert_eq!(Doc::from_bytes(b.to_vec()).unwrap().bytes(), b);
        }
        assert!(Doc::from_bytes(b"a\0b".to_vec()).is_none());
        let d = Doc::from_bytes(b"\xfe\xfd\xe7".to_vec()).unwrap();
        assert_eq!(d.lines[0], "şıç");
        let mut d = Doc::from_bytes(b"\xfe".to_vec()).unwrap();
        d.replace((0, 0), (0, 0), "€");
        assert_eq!(d.bytes(), "€ş".as_bytes());
    }
    #[test]
    fn moves() {
        let d = Doc::new("şu ev_1, bu\n\nx", Form::default());
        assert_eq!((d.right((0, 0)), d.left((1, 0)), d.right((2, 1))), ((0, 2), (0, d.lines[0].len()), (2, 1)));
        assert_eq!((d.word_right((0, 0)), d.word_left((2, 0)), d.word_left((0, 2))), ((0, 3), (0, 11 - 1), (0, 0)));
        assert_eq!(d.word((0, 5)), ((0, 4), (0, 8)));
        assert_eq!(d.part((0, 10), (2, 1)), "bu\n\nx");
    }
    #[test]
    fn finds() {
        let d = Doc::new("Işık ışık\niş\nx", Form::default());
        assert_eq!(d.find("IŞ", (0, 0), true), Some(((0, 0), (0, 3))));
        assert_eq!(d.find("iş", (0, 1), true).unwrap().0, (0, 7));
        assert_eq!(d.find("iş", (2, 0), true).unwrap().0, (0, 0));
        assert_eq!(d.find("iş", (0, 0), false).unwrap().0, (1, 0));
        assert_eq!((d.find("", (0, 0), true), d.find("yok", (1, 0), false)), (None, None));
    }
    #[test]
    fn folds() {
        assert_eq!(fold("aaa bbb ccc", 7.0, |_| 1.0), [8]);
        assert_eq!(fold("aaaaaaaaaa", 4.0, |_| 1.0), [4, 8]);
        assert_eq!(fold("aa bbbbbbbb", 4.0, |_| 1.0), [3, 7]);
        assert!(fold("", 4.0, |_| 1.0).is_empty() && fold("aaaa    ", 4.0, |_| 1.0).is_empty());
        assert_eq!(fold("şş", 0.5, |_| 1.0), [2]);
    }
    #[test]
    fn saves() {
        let d = std::env::temp_dir().join(format!("yurt-text-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let (f, link) = (d.join("ş.txt"), d.join("link"));
        save(&f, b"1").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink(&f, &link).unwrap();
        save(&link, b"2").unwrap();
        assert_eq!((fs::read(&f).unwrap(), fs::metadata(&f).unwrap().mode() & 0o777, fs::symlink_metadata(&link).unwrap().is_symlink()), (b"2".to_vec(), 0o750, true));
        // a second name still shows the same file
        fs::hard_link(&f, d.join("two")).unwrap();
        save(&f, b"33").unwrap();
        assert_eq!(fs::read(d.join("two")).unwrap(), b"33");
        fs::set_permissions(&f, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(save(&f, b"4").is_err() && save(&d.join("no/x"), b"4").is_err());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 3);
        fs::remove_dir_all(&d).unwrap();
    }
}
