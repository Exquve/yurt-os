//! Printers, through CUPS. Network printers and newer USB ones appear by themselves; the module brings drivers for older ones.
use std::process::{Command, Stdio};

#[derive(Clone, PartialEq, Debug)]
pub struct Printer {
    pub name: String,
    /// The one that is used when nobody chooses
    pub first: bool,
}

fn run(c: &str, a: &[&str]) -> Option<String> {
    let o = Command::new(c).args(a).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Takes a second or two: it also listens for printers in the network.
pub fn all() -> Vec<Printer> {
    list(&run("lpstat", &["-e"]).unwrap_or_default(), &run("lpstat", &["-d"]).unwrap_or_default())
}

fn list(names: &str, first: &str) -> Vec<Printer> {
    let first = first.trim().strip_prefix("system default destination: ");
    let mut v: Vec<Printer> = names.lines().map(str::trim).filter(|n| !n.is_empty() && !n.contains(' ') && !n.starts_with('-')).map(|n| Printer { name: n.into(), first: Some(n) == first }).collect();
    if !v.iter().any(|p| p.first) && let Some(p) = v.first_mut() {
        p.first = true;
    }
    v
}

pub fn choose(name: &str) {
    run("lpoptions", &["-d", name]);
}

/// The name of the printer that got the file.
pub fn print(file: &str) -> Option<String> {
    let to = all().into_iter().find(|p| p.first)?.name;
    run("lp", &["-d", &to, "--", file]).map(|_| to)
}

pub fn stop() {
    run("cancel", &["-a"]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let p = |n: &str, first| Printer { name: n.into(), first };
        assert_eq!(list("HP_2700\nBrother\n", "system default destination: Brother\n"), [p("HP_2700", false), p("Brother", true)]);
        assert_eq!(list("A\nB\n", "no system default destination\n"), [p("A", true), p("B", false)]);
        assert!(list("", "").is_empty());
    }
}
