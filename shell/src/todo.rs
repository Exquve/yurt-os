//! The to-do list of the day panel: one line for each thing in ~/.local/share/yurt/todo, with or without a time.
use crate::{apps::fold, lang::Lang, system};
use std::{fs, path::PathBuf};

#[derive(Clone, PartialEq, Debug)]
pub struct Todo {
    /// Seconds since 1970; none for something without a time
    pub at: Option<i64>,
    pub what: String,
}

fn file() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("yurt/todo"))
}

fn read(text: &str) -> Vec<Todo> {
    let one = |l: &str| {
        let (at, what) = l.split_once('\t')?;
        (!what.is_empty()).then(|| Todo { at: at.parse().ok(), what: what.into() })
    };
    text.lines().filter_map(one).take(200).collect()
}

pub fn load() -> Vec<Todo> {
    file().and_then(|f| fs::read_to_string(f).ok()).map(|t| read(&t)).unwrap_or_default()
}

/// What has a time comes first, in its order. A crash in between leaves the old list.
pub fn save(all: &mut [Todo]) -> std::io::Result<()> {
    all.sort_by_key(|t| t.at.unwrap_or(i64::MAX));
    let f = file().ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(d) = f.parent() {
        fs::create_dir_all(d)?;
    }
    let text: String = all.iter().map(|t| format!("{}\t{}\n", t.at.map_or("-".into(), |a| a.to_string()), t.what)).collect();
    let new = f.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, f)
}

/// "15:30", also with an ending behind it as in "15:30'da".
fn clock(word: &str) -> Option<(u32, u32)> {
    let w = word.split(['\'', '’']).next()?.trim_end_matches([',', ';', '.']);
    let (h, m) = w.split_once(':')?;
    let digits = |s: &str, n: std::ops::RangeInclusive<usize>| n.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let (h, m) = (h.parse().ok().filter(|_| digits(h, 1..=2))?, m.parse().ok().filter(|_| digits(m, 2..=2))?);
    (h < 24 && m < 60).then_some((h, m))
}

/// "Dentist tomorrow 15:30": what, and when. A time without a day is the next time the clock shows it; a day without
/// a time stays a part of the text.
pub fn parse(text: &str, now: i64, l: &Lang) -> Option<Todo> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let today = system::local(now);
    let day = |w: &str| {
        let w = fold(w.trim_end_matches([',', ';']));
        let is = |t: &str| !t.is_empty() && w == fold(t);
        match () {
            _ if is("today") || is(l.t("today")) => Some(0),
            _ if is("tomorrow") || is(l.t("tomorrow")) => Some(1),
            _ => l.days.iter().position(|d| is(d)).map(|d| match (d + 7 - today.weekday) % 7 { 0 => 7, n => n }),
        }
    };
    let time = words.iter().enumerate().find_map(|(i, w)| Some((i, clock(w)?)));
    let named = words.iter().enumerate().find_map(|(i, w)| Some((i, day(w)?)));
    let Some((i, (h, m))) = time else {
        return (!words.is_empty()).then(|| Todo { at: None, what: words.join(" ") });
    };
    let what = words.iter().enumerate().filter(|(n, _)| *n != i && named.is_none_or(|d| d.0 != *n)).map(|w| *w.1).collect::<Vec<_>>().join(" ");
    let mut at = system::seconds(&today, named.map_or(0, |d| d.1), h, m);
    if named.is_none() && at <= now {
        at = system::seconds(&today, 1, h, m);
    }
    Some(Todo { at: Some(at), what: if what.is_empty() { words[i].into() } else { what } })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        let l = Lang::english();
        let noon = system::seconds(&system::local(1_800_000_000), 0, 12, 0);
        let when = |s: &str| {
            let t = parse(s, noon, &l).unwrap();
            let n = t.at.map(|a| (system::local(a), a));
            (t.what, n.map(|(n, a)| (n.hour, n.minute, (a - noon + 43_200).div_euclid(86_400))))
        };
        assert_eq!(when("Call the bank"), ("Call the bank".into(), None));
        assert_eq!(when("Call the bank 17:30"), ("Call the bank".into(), Some((17, 30, 0))));
        assert_eq!(when("Breakfast 8:05"), ("Breakfast".into(), Some((8, 5, 1))));
        assert_eq!(when("tomorrow 15:30'da Dentist"), ("Dentist".into(), Some((15, 30, 1))));
        assert_eq!(when("Score 25:99"), ("Score 25:99".into(), None));
        assert_eq!(when("Read tomorrow's paper"), ("Read tomorrow's paper".into(), None));
        assert!(parse("  ", noon, &l).is_none());
        let named = &l.days[system::local(noon).weekday].clone();
        assert_eq!(when(&format!("Rent {named} 9:00")).1, Some((9, 0, 7)));
    }
    #[test]
    fn lines() {
        assert_eq!(read("-\tMilk\n1800000000\tBank\nbroken\n5\t\n"), [Todo { at: None, what: "Milk".into() }, Todo { at: Some(1_800_000_000), what: "Bank".into() }]);
    }
}
