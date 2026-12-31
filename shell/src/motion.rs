//! Spring motion and the volume and brightness line.
//!
//! `sample` and the strengths of the springs are adapted from Smooth (https://github.com/fursonek/smooth),
//! Copyright (C) Smooth contributors, GPL-3.0-only; changed for Yurt OS in 2026.
use std::{sync::atomic::{AtomicU8, Ordering::Relaxed}, time::Duration};

/// The user's choice, the same for every spring of this program: calm, and the speed.
static CALM: AtomicU8 = AtomicU8::new(0);
static SPEED: AtomicU8 = AtomicU8::new(1);

pub fn choose(calm: bool, speed: u8) {
    CALM.store(calm as u8, Relaxed);
    SPEED.store(speed.min(2), Relaxed);
}

/// Place and speed after `t` seconds, as seen from the target. `w` is how strong the spring is, `z` how much it is
/// damped: below 1 it swings a little beyond its target. Exact for any length of a frame.
fn sample(d: f32, v: f32, w: f32, z: f32, t: f32) -> (f32, f32) {
    let e = (-z * w * t).exp();
    if z >= 0.999 {
        let c = v + w * d;
        return ((d + c * t) * e, (c - w * (d + c * t)) * e);
    }
    let wd = w * (1.0 - z * z).sqrt();
    let b = (v + z * w * d) / wd;
    let (s, c) = (wd * t).sin_cos();
    let x = e * (d * c + b * s);
    (x, -z * w * x + e * wd * (b * c - d * s))
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    v: f32,
    pub target: f32,
    back: bool,
}

impl Spring {
    pub fn at(x: f32) -> Self {
        Spring { x, v: 0.0, target: x, back: false }
    }
    pub fn to(&mut self, target: f32) {
        if target != self.target {
            self.back = target.abs() < self.x.abs();
            self.target = target;
        }
    }
    pub fn jump(&mut self, x: f32) {
        *self = Self::at(x);
    }
    pub fn moving(&self) -> bool {
        self.x != self.target || self.v != 0.0
    }
    /// Growing swings a little too far. Shrinking never does: there it would look like a mistake.
    pub fn step(&mut self, dt: Duration, reduced: bool) {
        if reduced {
            return self.jump(self.target);
        }
        let (w, z) = if self.back { (21.0, 1.0) } else { (18.0, if CALM.load(Relaxed) == 1 { 1.0 } else { 0.78 }) };
        let k = [0.72, 1.0, 1.4][SPEED.load(Relaxed) as usize % 3];
        let (d, v) = sample(self.x - self.target, self.v, w * k, z, dt.as_secs_f32().min(1.0));
        (self.x, self.v) = (self.target + d, v);
        // small compared with one pixel, or with one step of an opacity
        let eps = if self.target.abs() > 2.0 { 0.1 } else { 0.002 };
        if d.abs() < eps && self.v.abs() < eps * 20.0 {
            self.jump(self.target);
        }
    }
}

pub const BARS: usize = 26;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    White,
    Orange,
    Pale,
}

/// Position of a bar on the line, 0 to 1.
pub fn bar_pos(i: usize) -> f32 {
    i as f32 / (BARS - 1) as f32
}
/// How much of bar `i` is filled at `value` (0 to 1). Bars fill one after another.
pub fn bar_fill(i: usize, value: f32) -> f32 {
    // the last part takes the whole line down to dots at zero
    ((value - bar_pos(i)) * (BARS - 1) as f32 + 1.0).min(value * (BARS - 1) as f32).clamp(0.0, 1.0)
}
/// White up to 80%, orange above it, pale grey where the line is not filled.
pub fn bar_tone(i: usize, value: f32) -> Tone {
    if value + 1e-4 < bar_pos(i) || value <= 0.0 {
        Tone::Pale
    } else if bar_pos(i) > 0.8001 {
        Tone::Orange
    } else {
        Tone::White
    }
}
/// Heights in design pixels.
pub fn wave_height(i: usize) -> f32 {
    let f = i as f32;
    6.0 + (0.35 + 0.65 * ((f * 1.05).sin() * (f * 0.37).cos()).abs()) * (8.0 + 20.0 * bar_pos(i))
}
pub fn light_height(i: usize) -> f32 {
    6.0 + 24.0 * bar_pos(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_colours() {
        let count = |v: f32, t| (0..BARS).filter(|&i| bar_tone(i, v) == t).count();
        assert_eq!((count(0.6, Tone::White), count(0.6, Tone::Orange), count(0.6, Tone::Pale)), (16, 0, 10));
        assert_eq!((count(0.8, Tone::White), count(0.8, Tone::Orange), count(0.8, Tone::Pale)), (21, 0, 5));
        assert_eq!((count(1.0, Tone::White), count(1.0, Tone::Orange), count(1.0, Tone::Pale)), (21, 5, 0));
        assert_eq!(count(0.0, Tone::Pale), BARS);
        assert!((0..BARS).all(|i| bar_fill(i, 0.0) == 0.0 && bar_fill(i, 1.0) == 1.0));
    }
    #[test]
    fn spring_arrives_after_a_small_overshoot() {
        let (mut s, mut top, mut steps) = (Spring::at(100.0), 0f32, 0);
        s.to(300.0);
        while s.moving() {
            s.step(Duration::from_millis(16), false);
            top = top.max(s.x);
            steps += 1;
            assert!(steps < 80, "takes too long");
        }
        assert!(top > 301.0 && top < 320.0, "overshoot {top}");
        assert_eq!(s.x, 300.0);
        // and never beyond on the way back
        s.to(100.0);
        while s.moving() {
            s.step(Duration::from_millis(16), false);
            assert!(s.x >= 99.9);
        }
        // many short frames lead to the same place as one long one
        let (mut a, mut b) = (Spring::at(0.0), Spring::at(0.0));
        (a.to(500.0), b.to(500.0));
        (0..10).for_each(|_| a.step(Duration::from_millis(10), false));
        b.step(Duration::from_millis(100), false);
        assert!((a.x - b.x).abs() < 0.1, "{} {}", a.x, b.x);
    }
    #[test]
    fn slow_frames_and_reduced_motion() {
        let mut s = Spring::at(0.0);
        s.to(500.0);
        for _ in 0..40 {
            s.step(Duration::from_secs(3), false);
            assert!(s.x < 600.0 && s.x > -1.0);
        }
        assert!(!s.moving());
        s.to(10.0);
        s.step(Duration::from_millis(1), true);
        assert_eq!(s.x, 10.0);
    }
}
