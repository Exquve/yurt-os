//! The calculator inside search: `2*(3+4)`, `sqrt(2)`, `15% of 80`.
// Adapted from Smooth (https://github.com/fursonek/smooth), Copyright (C) Smooth contributors.
// SPDX-License-Identifier: GPL-3.0-only
// Changed for Yurt OS in 2026: `3x4`, and results with a decimal comma.

/// `comma`: the user writes decimals with one, so `1,500` is one and a half. Everybody else means fifteen hundred.
pub fn eval(src: &str, comma: bool) -> Option<f64> {
    let s = src.trim().trim_end_matches('=');
    let s = if comma { s.to_string() } else { ungroup(s) };
    let s = s.replace(',', ".").replace('×', "*").replace('÷', "/").replace(" of ", "*");
    let s = times(&s);
    if !s.chars().any(|c| c.is_ascii_digit()) && !s.contains("pi") {
        return None;
    }
    let whole: String = s.split_whitespace().collect();
    // A bare number is not a calculation.
    if whole.parse::<f64>().is_ok() || !spaced(&s) {
        return None;
    }
    let mut p = P { c: whole.chars().collect(), i: 0, depth: 0 };
    let v = p.sum()?;
    (p.i == p.c.len() && v.is_finite()).then_some(v)
}

/// `3x4` and `3 x 4` mean `3*4`.
fn times(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let beside = |mut it: Box<dyn Iterator<Item = &char> + '_>| it.find(|c| !c.is_whitespace()).is_some_and(|c| c.is_ascii_digit() || matches!(c, '(' | ')' | '.'));
    (0..c.len()).map(|i| if matches!(c[i], 'x' | 'X') && beside(Box::new(c[..i].iter().rev())) && beside(Box::new(c[i + 1..].iter())) { '*' } else { c[i] }).collect()
}

/// `5,000` → `5000`. What is not grouped in thousands stays as it is: `1,5`, `0,500`.
fn ungroup(s: &str) -> String {
    let number = |c: char| c.is_ascii_digit() || matches!(c, ',' | '.');
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(number) {
        let (before, from) = rest.split_at(at);
        let (n, after) = from.split_at(from.find(|c| !number(c)).unwrap_or(from.len()));
        let whole = n.split('.').next().unwrap_or("");
        let groups: Vec<&str> = whole.split(',').collect();
        let grouped = match groups[..] {
            [first, ref more @ ..] => !more.is_empty() && (1..=3).contains(&first.len()) && !first.starts_with('0') && more.iter().all(|g| g.len() == 3),
            _ => false,
        };
        out += before;
        out += &if grouped { whole.replace(',', "") + &n[whole.len()..] } else { n.to_string() };
        rest = after;
    }
    out + rest
}

/// Between two digits a space can only part thousands: `10 000`, but not `2 3`.
fn spaced(s: &str) -> bool {
    let other = |c: char| !c.is_ascii_digit() && c != '.';
    let words: Vec<&str> = s.split_whitespace().collect();
    words.windows(2).all(|w| {
        let (a, b) = (w[0].rsplit(other).next().unwrap_or(""), w[1].split(other).next().unwrap_or(""));
        a.is_empty() || b.is_empty() || a.len() <= 3 && !a.contains('.') && b.split('.').next().is_some_and(|b| b.len() == 3)
    })
}

/// The result, with a decimal comma where the user writes one.
pub fn show(v: f64, comma: bool) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    // What rounds away to nothing has no sign either: `1-0.9-0.1` is a hair below zero.
    if s == "-0" { "0".into() } else if comma { s.replace('.', ",") } else { s.to_string() }
}

struct P {
    c: Vec<char>,
    i: usize,
    depth: u32,
}

impl P {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        let ok = self.peek() == Some(c);
        self.i += ok as usize;
        ok
    }
    fn sum(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?
            } else if self.eat('-') {
                v -= self.product()?
            } else {
                self.depth -= 1;
                return Some(v);
            }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v *= self.unary()?
            } else if self.eat('/') {
                v /= self.unary()?
            } else if self.peek() == Some('(') {
                v *= self.unary()?
            } else {
                return Some(v);
            }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        let mut neg = false;
        while let Some(c @ ('-' | '+')) = self.peek() {
            neg ^= c == '-';
            self.i += 1;
        }
        let v = self.power()?;
        Some(if neg { -v } else { v })
    }
    fn power(&mut self) -> Option<f64> {
        let mut b = self.atom()?;
        while self.eat('%') {
            b /= 100.0;
        }
        if self.eat('^') {
            self.depth += 1;
            if self.depth > 64 {
                return None;
            }
            b = b.powf(self.unary()?);
            self.depth -= 1;
        }
        Some(b)
    }
    fn atom(&mut self) -> Option<f64> {
        if self.eat('(') {
            let v = self.sum()?;
            return self.eat(')').then_some(v);
        }
        let s = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.i += 1;
        }
        if self.i > s {
            return self.c[s..self.i].iter().collect::<String>().parse().ok();
        }
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        let name: String = self.c[s..self.i].iter().collect();
        match name.as_str() {
            "pi" => return Some(std::f64::consts::PI),
            "e" => return Some(std::f64::consts::E),
            _ => {}
        }
        if !self.eat('(') {
            return None;
        }
        let v = self.sum()?;
        if !self.eat(')') {
            return None;
        }
        Some(match name.as_str() {
            "sqrt" => v.sqrt(),
            "sin" => v.sin(),
            "cos" => v.cos(),
            "tan" => v.tan(),
            "ln" => v.ln(),
            "log" => v.log10(),
            "abs" => v.abs(),
            "round" => v.round(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums() {
        let e = |s: &str| eval(s, false).map(|v| show(v, false));
        for (s, v) in [("2*(3+4)", "14"), ("15% of 80", "12"), ("1,500*2", "3000"), ("0.1+0.2", "0.3"), ("3x4", "12"), ("3 x (2+2)", "12"), ("2^10", "1024"), ("sqrt(16)=", "4"), ("10/4", "2.5"), ("-3+1", "-2")] {
            assert_eq!(e(s).as_deref(), Some(v), "{s}");
        }
        for s in ["12", "firefox", "2 3", "1/0", "3+", "max", "(", ""] {
            assert_eq!(e(s), None, "{s}");
        }
        assert_eq!(eval("1,5*2", true).map(|v| show(v / 2.0, true)).as_deref(), Some("1,5"));
        assert_eq!(eval(&"(".repeat(500), false), None);
    }
}
