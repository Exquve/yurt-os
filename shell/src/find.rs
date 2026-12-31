//! Search in the menu: how well a name fits, limits such as `app:` and `.pdf:`, web addresses, and the user's own files.
// Adapted from Smooth (https://github.com/fursonek/smooth), Copyright (C) Smooth contributors.
// SPDX-License-Identifier: GPL-3.0-only
// Changed for Yurt OS in 2026: more letters, our own languages, and the walk through the home folder.
use crate::lang::Lang;
use std::{path::{Path, PathBuf}, sync::mpsc::{Receiver, channel}};

fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'ą' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ă' => 'a',
        'ć' | 'ç' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'ę' | 'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ı' => 'i',
        'ğ' => 'g',
        'ł' | 'ľ' | 'ĺ' => 'l',
        'ń' | 'ñ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ő' => 'o',
        'ř' | 'ŕ' => 'r',
        'ś' | 'š' | 'ß' | 'ș' | 'ş' => 's',
        'ť' | 'ț' | 'ţ' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' => 'u',
        'ź' | 'ż' | 'ž' => 'z',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Higher is better; `None` when `query` does not match. Every query word must match somewhere.
pub fn score(query: &str, name: &str) -> Option<i32> {
    let name: Vec<char> = name.chars().collect();
    let low: Vec<char> = name.iter().map(|&c| fold(c)).collect();
    let start = |i: usize| i == 0 || !low[i - 1].is_alphanumeric() || (name[i].is_uppercase() && name[i - 1].is_lowercase()) || (low[i].is_ascii_digit() && !low[i - 1].is_ascii_digit());
    let mut total = 0;
    let mut any = false;
    for word in query.split_whitespace() {
        any = true;
        let q: Vec<char> = word.chars().map(fold).collect();
        total += word_score(&q, &low, &start)?;
    }
    any.then_some(total - (low.len() as i32) / 4)
}

fn word_score(q: &[char], low: &[char], start: &dyn Fn(usize) -> bool) -> Option<i32> {
    let n = q.len();
    if n > low.len() {
        return None;
    }
    let mut best: Option<i32> = None;
    for i in 0..=low.len() - n {
        if low[i..i + n] == *q {
            let s = if i == 0 && n == low.len() {
                1000
            } else if i == 0 {
                800
            } else if start(i) {
                600
            } else {
                300 - i.min(40) as i32
            };
            best = best.max(Some(s + n as i32 * 4));
        }
    }
    if best.is_some() {
        return best;
    }
    // Initials: "vsc" finds Visual Studio Code.
    let initials: Vec<char> = (0..low.len()).filter(|&i| low[i].is_alphanumeric() && start(i)).map(|i| low[i]).collect();
    if n >= 2 && initials.starts_with(q) {
        return Some(500 + n as i32 * 4);
    }
    // Letters in order, starting at a word, without big holes.
    if n < 3 {
        return None;
    }
    (0..low.len())
        .filter(|&i| low[i] == q[0] && start(i))
        .filter_map(|s| {
            let (mut at, mut gaps) = (s, 0i32);
            for &c in &q[1..] {
                let next = low[at + 1..].iter().position(|&x| x == c)?;
                gaps += next as i32;
                at += next + 1;
            }
            (gaps <= n as i32).then_some(200 - gaps * 15)
        })
        .max()
}

/// What a search is limited to, by what is written before a colon: `app:chrome`, `folder:music`, `.pdf:bill`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Only {
    All,
    Apps,
    Files,
    Folders,
    /// Files whose name ends in this, in small letters and without the first dot.
    Ending(String),
}
/// That, and what is looked for in it. The words are understood in English and in the language in use.
pub fn only<'a>(query: &'a str, l: &Lang) -> (Only, &'a str) {
    let q = query.trim();
    let Some((key, rest)) = q.split_once(':') else { return (Only::All, q) };
    if let Some(end) = key.strip_prefix('.') {
        let whole = !end.is_empty() && end.chars().count() <= 12 && end.chars().all(|c| c.is_alphanumeric() || "._-+".contains(c));
        return if whole { (Only::Ending(end.to_lowercase()), rest.trim()) } else { (Only::All, q) };
    }
    // `file:///C:/a.txt` is an address.
    if rest.starts_with("//") {
        return (Only::All, q);
    }
    let plain = |t: &str| t.chars().map(fold).collect::<String>();
    let key = plain(key);
    let is = |words: &[&'static str]| words.iter().any(|w| key == plain(w) || key == plain(l.t(w)));
    match () {
        _ if is(&["App", "Apps"]) => (Only::Apps, rest.trim()),
        _ if is(&["File", "Files"]) => (Only::Files, rest.trim()),
        _ if is(&["Folder", "Folders"]) => (Only::Folders, rest.trim()),
        _ => (Only::All, q),
    }
}
impl Only {
    /// Whether something on a disk may be shown. `name` in small letters.
    pub fn fits(&self, name: &str, folder: bool) -> bool {
        match self {
            Only::All => true,
            Only::Apps => false,
            Only::Files => !folder,
            Only::Folders => folder,
            Only::Ending(e) => !folder && name.strip_suffix(e.as_str()).is_some_and(|n| n.ends_with('.')),
        }
    }
}

/// `yt lofi` and friends. Returns the label and the address.
pub fn shortcut(query: &str) -> Option<(&'static str, String)> {
    let (key, rest) = query.trim().split_once(' ')?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let (name, base) = match key.to_lowercase().as_str() {
        "yt" => ("YouTube", "https://www.youtube.com/results?search_query="),
        "gh" => ("GitHub", "https://github.com/search?q="),
        "wiki" | "w" => ("Wikipedia", "https://en.wikipedia.org/w/index.php?search="),
        "maps" => ("Google Maps", "https://www.google.com/maps/search/"),
        "so" => ("Stack Overflow", "https://stackoverflow.com/search?q="),
        "crates" => ("crates.io", "https://crates.io/search?q="),
        _ => return None,
    };
    Some((name, format!("{base}{}", encode(rest))))
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `example.com/x` typed into search is an address, `file.txt` is not.
pub fn as_url(q: &str) -> Option<String> {
    let q = q.trim();
    if q.contains(char::is_whitespace) {
        return None;
    }
    if ["https://", "http://"].iter().any(|s| q.get(..s.len()).is_some_and(|b| b.eq_ignore_ascii_case(s))) {
        return (q.len() > 10).then(|| q.to_string());
    }
    let host = q.split(['/', '?', '#']).next()?;
    let (host, port) = host.split_once(':').unwrap_or((host, "443"));
    let tld = host.rsplit('.').next()?.to_ascii_lowercase();
    let known = ["com", "org", "net", "io", "dev", "pl", "eu", "de", "uk", "app", "ai", "tr", "es", "fr", "it", "gg", "tv", "me", "co", "gov", "edu", "xyz", "rs"];
    (host.contains('.') && !host.starts_with('.') && !host.contains('@') && port.parse::<u16>().is_ok() && known.contains(&tld.as_str())).then(|| format!("https://{q}"))
}

/// Something in the home folder. The path is kept below the home folder, there can be many.
#[derive(Clone, PartialEq, Debug)]
pub struct Thing {
    pub path: Box<str>,
    pub folder: bool,
}
impl Thing {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

const MOST: usize = 40_000;
/// Folders full of things nobody looks for by name.
const SKIP: [&str; 4] = ["node_modules", "target", "__pycache__", "venv"];

/// Walks through the home folder beside us, near folders first. Ends when nobody listens any more.
pub fn things(home: PathBuf) -> Receiver<Vec<Thing>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (mut wait, mut out, mut n) = (std::collections::VecDeque::from([(home.clone(), 0)]), vec![], 0);
        while let Some((dir, deep)) = wait.pop_front() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = e.file_name();
                let (Some(name), Ok(kind)) = (name.to_str(), e.file_type()) else { continue };
                if name.starts_with('.') {
                    continue;
                }
                let path = e.path();
                let Some(short) = path.strip_prefix(&home).ok().and_then(Path::to_str) else { continue };
                out.push(Thing { path: short.into(), folder: kind.is_dir() });
                // links are not followed: they could lead round in a circle
                if kind.is_dir() && deep < 9 && !SKIP.contains(&name) {
                    wait.push_back((path, deep + 1));
                }
                n += 1;
            }
            if (out.len() >= 400 || wait.is_empty()) && tx.send(std::mem::take(&mut out)).is_err() || n >= MOST {
                break;
            }
        }
        let _ = tx.send(out);
    });
    rx
}

/// The best of them, at most `n`: places in the list.
pub fn best(all: &[Thing], query: &str, only: &Only, n: usize) -> Vec<usize> {
    let mut hits: Vec<(i32, usize)> = all
        .iter()
        .enumerate()
        .filter(|(_, t)| only.fits(&t.name().to_lowercase(), t.folder))
        .filter_map(|(i, t)| {
            let s = if query.is_empty() && *only != Only::All { 0 } else { score(query, t.name())? };
            // deep in the folders is rarely meant
            Some((s - t.path.matches('/').count() as i32 * 12, i))
        })
        .collect();
    hits.sort_by_key(|h| (-h.0, h.1));
    hits.into_iter().take(n).map(|h| h.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let s = |q, n| score(q, n).unwrap_or(-1);
        assert!(s("fire", "Firefox") > s("fire", "Campfire"));
        assert!(s("muzik", "Müzik") > 800 && s("ayar", "Ayarlar") > 700 && s("vsc", "Visual Studio Code") > 400);
        assert_eq!((score("xyz", "Firefox"), score("", "a")), (None, None));
    }
    #[test]
    fn limits_and_addresses() {
        let l = Lang::english();
        assert_eq!(only("app: chrome", &l), (Only::Apps, "chrome"));
        assert_eq!(only(".pdf:bill", &l), (Only::Ending("pdf".into()), "bill"));
        assert_eq!(only("what: this", &l), (Only::All, "what: this"));
        assert!(Only::Ending("pdf".into()).fits("a.pdf", false) && !Only::Ending("pdf".into()).fits("a.pdf", true));
        assert_eq!(shortcut("yt lo-fi & jazz").unwrap().1, "https://www.youtube.com/results?search_query=lo-fi%20%26%20jazz");
        assert_eq!((as_url("example.com/x").as_deref(), as_url("file.txt"), as_url("a b.com")), (Some("https://example.com/x"), None, None));
    }
    #[test]
    fn own_files() {
        let d = std::env::temp_dir().join(format!("yurt-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for p in ["Documents/deep", ".secret", "node_modules/x"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in ["Documents/bill.pdf", "Documents/deep/bill.txt", ".secret/bill", "node_modules/x/bill"] {
            std::fs::write(d.join(p), "").unwrap();
        }
        let all: Vec<Thing> = things(d.clone()).into_iter().flatten().collect();
        let names = |q, o| best(&all, q, &o, 9).into_iter().map(|i| all[i].path.to_string()).collect::<Vec<_>>();
        assert_eq!(names("bill", Only::All), ["Documents/bill.pdf", "Documents/deep/bill.txt"]);
        assert_eq!(names("", Only::Ending("pdf".into())), ["Documents/bill.pdf"]);
        assert_eq!(names("doc", Only::Folders), ["Documents"]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
