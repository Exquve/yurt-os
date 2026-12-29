//! Drawing on the CPU into a Wayland buffer: glass shapes, text and icons.
use ab_glyph::{Font, FontArc, FontRef, Glyph, PxScale, ScaleFont, point};
use std::collections::HashMap;
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, PathBuilder, PixmapRef, Stroke, Transform};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub u8, pub u8, pub u8, pub f32);
impl Color {
    pub const TEXT: Color = Color(243, 241, 236, 1.0);
    pub const SOFT: Color = Color(180, 194, 193, 1.0);
    pub const ACCENT: Color = Color(244, 167, 106, 1.0);
    pub const PALE: Color = Color(243, 241, 236, 0.18);
    pub const GLASS: Color = Color(15, 30, 34, 0.78);
    pub const EDGE: Color = Color(255, 255, 255, 0.14);
    pub fn alpha(self, a: f32) -> Color {
        Color(self.0, self.1, self.2, self.3 * a)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    /// The part both have, empty when they do not touch.
    pub fn cut(&self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect::new(x, y, ((self.x + self.w).min(o.x + o.w) - x).max(0.0), ((self.y + self.h).min(o.y + o.h) - y).max(0.0))
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Distance from a point to the edge of a rounded rectangle, negative inside.
fn distance(px: f32, py: f32, r: &Rect, radius: f32) -> f32 {
    let qx = (px - r.x - r.w / 2.0).abs() - r.w / 2.0 + radius;
    let qy = (py - r.y - r.h / 2.0).abs() - r.h / 2.0 + radius;
    let outside = if qx > 0.0 && qy > 0.0 { qx.hypot(qy) } else { qx.max(qy).max(0.0) };
    outside + qx.max(qy).min(0.0) - radius
}

/// Pixels are blue, green, red, alpha with the colour already multiplied by alpha.
pub struct Canvas<'a> {
    pub px: &'a mut [u8],
    pub w: i32,
    pub h: i32,
    pub clip: Rect,
    /// Opacity of everything drawn
    pub alpha: f32,
}

impl Canvas<'_> {
    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: Color, cover: f32) {
        let a = (c.3 * cover * self.alpha * 256.0) as u32;
        if a == 0 {
            return;
        }
        let i = ((y * self.w + x) * 4) as usize;
        let p = &mut self.px[i..i + 4];
        for (d, s) in p.iter_mut().zip([c.2, c.1, c.0, 255]) {
            *d = ((s as u32 * a + *d as u32 * (256 - a) + 128) >> 8).min(255) as u8;
        }
    }

    fn bounds(&self, r: Rect) -> (i32, i32, i32, i32) {
        let c = self.clip;
        let x0 = r.x.max(c.x).max(0.0).floor() as i32;
        let y0 = r.y.max(c.y).max(0.0).floor() as i32;
        (x0, y0, ((r.x + r.w).min(c.x + c.w).ceil() as i32).min(self.w), ((r.y + r.h).min(c.y + c.h).ceil() as i32).min(self.h))
    }

    pub fn shadow(&mut self, r: Rect, radius: f32, s: f32) {
        let (soft, base) = (26.0 * s, Rect { y: r.y + 8.0 * s, ..r });
        let (x0, y0, x1, y1) = self.bounds(Rect::new(base.x - soft, base.y - soft, base.w + 2.0 * soft, base.h + 2.0 * soft));
        for y in y0..y1 {
            for x in x0..x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                if distance(fx, fy, &r, radius) < -1.0 {
                    continue; // hidden below the glass, which stays as clear as designed
                }
                let t = (1.0 - (distance(fx, fy, &base, radius) + soft * 0.4) / (soft * 1.4)).clamp(0.0, 1.0);
                self.blend(x, y, Color(0, 8, 10, 0.34), t * t);
            }
        }
    }

    pub fn round(&mut self, r: Rect, radius: f32, c: Color) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        let (x0, y0, x1, y1) = self.bounds(r);
        for y in y0..y1 {
            for x in x0..x1 {
                let d = distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius);
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    pub fn glass(&mut self, r: Rect, radius: f32, s: f32) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        self.shadow(r, radius, s);
        self.round(r, radius, Color::GLASS);
        let line = s.max(1.0);
        let (x0, y0, x1, y1) = self.bounds(r);
        for y in y0..y1 {
            for x in x0..x1 {
                let d = distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius);
                if d > -line - 1.0 {
                    self.blend(x, y, Color::EDGE, (0.5 - d).clamp(0.0, 1.0) * (d + line + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }

    fn stamp(&mut self, m: &Stamp, x: i32, y: i32, c: Color) {
        let r = Rect::new(x as f32, y as f32, m.w as f32, m.h as f32);
        let (x0, y0, x1, y1) = self.bounds(r);
        for py in y0..y1 {
            for px in x0..x1 {
                let v = m.px[((py - y) * m.w + px - x) as usize];
                if v > 0 {
                    self.blend(px, py, c, v as f32 / 255.0);
                }
            }
        }
    }

    pub fn image(&mut self, img: &Image, x: f32, y: f32, alpha: f32) {
        let alpha = alpha * self.alpha;
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        let (x0, y0, x1, y1) = self.bounds(Rect::new(ox as f32, oy as f32, img.size as f32, img.size as f32));
        for py in y0..y1 {
            for px in x0..x1 {
                let s = &img.px[(((py - oy) * img.size + px - ox) * 4) as usize..][..4];
                let i = ((py * self.w + px) * 4) as usize;
                let keep = 1.0 - s[3] as f32 / 255.0 * alpha;
                for (d, v) in self.px[i..i + 4].iter_mut().zip([s[2], s[1], s[0], s[3]]) {
                    *d = (v as f32 * alpha + *d as f32 * keep + 0.5).min(255.0) as u8;
                }
            }
        }
    }
}

/// A square picture, colour multiplied by alpha, red first.
#[derive(Clone)]
pub struct Image {
    pub size: i32,
    px: Vec<u8>,
}
impl Image {
    /// Shrinks or grows by averaging, which keeps small icons clean. `round` cuts it into a circle.
    pub fn from_png(data: &[u8], size: i32, round: bool) -> Option<Image> {
        // the size is in the header, so a huge picture is refused before it takes memory
        let dim = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
        if dim(16)? > 2048 || dim(20)? > 2048 || size < 1 {
            return None;
        }
        let map = tiny_skia::Pixmap::decode_png(data).ok()?;
        Some(Self::scale(map.as_ref(), size, round))
    }
    fn scale(src: PixmapRef, size: i32, round: bool) -> Image {
        let side = src.width().min(src.height()) as f32;
        let (dx, dy) = ((src.width() as f32 - side) / 2.0, (src.height() as f32 - side) / 2.0);
        let step = side / size as f32;
        let mut px = vec![0u8; (size * size * 4) as usize];
        let circle = Rect::new(0.0, 0.0, size as f32, size as f32);
        for y in 0..size {
            for x in 0..size {
                let (x0, y0) = ((dx + x as f32 * step) as u32, (dy + y as f32 * step) as u32);
                let (x1, y1) = (((dx + (x + 1) as f32 * step) as u32).clamp(x0 + 1, src.width().max(x0 + 1)), ((dy + (y + 1) as f32 * step) as u32).clamp(y0 + 1, src.height().max(y0 + 1)));
                let (mut sum, mut n) = ([0u32; 4], 0);
                for p in (y0..y1).flat_map(|sy| (x0..x1).filter_map(move |sx| src.pixel(sx, sy))) {
                    for (s, v) in sum.iter_mut().zip([p.red(), p.green(), p.blue(), p.alpha()]) {
                        *s += v as u32;
                    }
                    n += 1;
                }
                let cut = if round { (0.5 - distance(x as f32 + 0.5, y as f32 + 0.5, &circle, size as f32 / 2.0)).clamp(0.0, 1.0) } else { 1.0 };
                for k in 0..4 {
                    px[((y * size + x) * 4) as usize + k] = (sum[k] as f32 / n.max(1) as f32 * cut) as u8;
                }
            }
        }
        Image { size, px }
    }
}

struct Stamp {
    w: i32,
    h: i32,
    dx: i32,
    dy: i32,
    px: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semi,
}

/// Fonts and icons, with ready-made stamps so a moving pill does not draw outlines again.
pub struct Ink {
    fonts: [FontRef<'static>; 3],
    fallback: Option<Option<FontArc>>,
    glyphs: HashMap<(char, Weight, u32, u8), Stamp>,
    icons: HashMap<(&'static str, u32), Stamp>,
}

const FALLBACK: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

impl Ink {
    pub fn new() -> Self {
        let f = |d: &'static [u8]| FontRef::try_from_slice(d).expect("built-in font");
        Ink {
            fonts: [
                f(include_bytes!("../fonts/Figtree_400Regular.ttf")),
                f(include_bytes!("../fonts/Figtree_500Medium.ttf")),
                f(include_bytes!("../fonts/Figtree_600SemiBold.ttf")),
            ],
            fallback: None,
            glyphs: HashMap::new(),
            icons: HashMap::new(),
        }
    }

    fn with_font<R>(&mut self, c: char, w: Weight, f: impl Fn(&dyn FontDyn) -> R) -> R {
        let own = &self.fonts[w as usize];
        if own.glyph_id(c).0 == 0 && !c.is_whitespace() {
            // letters Figtree does not have, read only when one is needed
            let other = self.fallback.get_or_insert_with(|| FontArc::try_from_vec(std::fs::read(FALLBACK).ok()?).ok());
            if let Some(o) = other {
                return f(o);
            }
        }
        f(own)
    }

    fn advance(&mut self, c: char, w: Weight, size: f32) -> f32 {
        self.with_font(c, w, |f| f.advance(c, size))
    }

    pub fn width(&mut self, t: &str, w: Weight, size: f32) -> f32 {
        t.chars().map(|c| self.advance(c, w, size)).sum()
    }

    /// Shortens a text with "…" so that it fits.
    pub fn fit(&mut self, t: &str, w: Weight, size: f32, max: f32) -> String {
        if self.width(t, w, size) <= max {
            return t.to_string();
        }
        let mut left = max - self.advance('…', w, size);
        let mut out = String::new();
        for c in t.chars() {
            left -= self.advance(c, w, size);
            if left < 0.0 {
                break;
            }
            out.push(c);
        }
        out.truncate(out.trim_end().len());
        out + "…"
    }

    /// `mid` is the middle of the line. Returns the width.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, cv: &mut Canvas, t: &str, w: Weight, size: f32, x: f32, mid: f32, c: Color) -> f32 {
        let (mut pen, base) = (x, (mid + size * 0.35).round() as i32);
        if self.glyphs.len() > 600 {
            self.glyphs.clear();
        }
        for ch in t.chars() {
            if !ch.is_whitespace() {
                // four positions per pixel, so moving text glides
                let q = (pen * 4.0).round() as i32;
                let (whole, part) = (q.div_euclid(4), q.rem_euclid(4) as u8);
                let key = (ch, w, (size * 8.0) as u32, part);
                if !self.glyphs.contains_key(&key) {
                    let m = self.with_font(ch, w, |f| f.stamp(ch, size, part as f32 / 4.0));
                    self.glyphs.insert(key, m);
                }
                let m = &self.glyphs[&key];
                cv.stamp(m, whole + m.dx, base + m.dy, c);
            }
            pen += self.advance(ch, w, size);
        }
        pen - x
    }

    /// Draws a 24 by 24 line icon in a square of `size` pixels.
    pub fn icon(&mut self, cv: &mut Canvas, path: &'static str, size: f32, x: f32, y: f32, c: Color) {
        self.path(cv, path, size, x, y, c, true)
    }
    pub fn solid(&mut self, cv: &mut Canvas, path: &'static str, size: f32, x: f32, y: f32, c: Color) {
        self.path(cv, path, size, x, y, c, false)
    }
    #[allow(clippy::too_many_arguments)]
    fn path(&mut self, cv: &mut Canvas, path: &'static str, size: f32, x: f32, y: f32, c: Color, line: bool) {
        if self.icons.len() > 80 {
            self.icons.clear();
        }
        let m = self.icons.entry((path, (size * 8.0) as u32 * 2 + line as u32)).or_insert_with(|| render(path, size, line));
        cv.stamp(m, x.round() as i32, y.round() as i32, c);
    }
}

trait FontDyn {
    fn advance(&self, c: char, size: f32) -> f32;
    fn stamp(&self, c: char, size: f32, dx: f32) -> Stamp;
}
impl<F: Font> FontDyn for F {
    fn advance(&self, c: char, size: f32) -> f32 {
        self.as_scaled(px(self, size)).h_advance(self.glyph_id(c))
    }
    fn stamp(&self, c: char, size: f32, dx: f32) -> Stamp {
        let g = Glyph { id: self.glyph_id(c), scale: px(self, size), position: point(dx, 0.0) };
        let Some(o) = self.outline_glyph(g) else { return Stamp { w: 0, h: 0, dx: 0, dy: 0, px: vec![] } };
        let b = o.px_bounds();
        let (w, h) = (b.width() as i32, b.height() as i32);
        let mut px = vec![0u8; (w * h) as usize];
        o.draw(|x, y, v| {
            if let Some(p) = px.get_mut((y as i32 * w + x as i32) as usize) {
                *p = (v * 255.0).min(255.0) as u8;
            }
        });
        Stamp { w, h, dx: b.min.x as i32, dy: b.min.y as i32, px }
    }
}
/// Design sizes are per em; the library counts from ascender to descender.
fn px(f: &impl Font, size: f32) -> PxScale {
    PxScale::from(size * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0))
}

fn render(d: &str, size: f32, line: bool) -> Stamp {
    use svgtypes::SimplePathSegment as S;
    let side = size.ceil().max(1.0) as i32;
    let mut b = PathBuilder::new();
    for seg in svgtypes::SimplifyingPathParser::from(d).flatten() {
        match seg {
            S::MoveTo { x, y } => b.move_to(x as f32, y as f32),
            S::LineTo { x, y } => b.line_to(x as f32, y as f32),
            S::CurveTo { x1, y1, x2, y2, x, y } => b.cubic_to(x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32),
            S::Quadratic { x1, y1, x, y } => b.quad_to(x1 as f32, y1 as f32, x as f32, y as f32),
            S::ClosePath => b.close(),
        }
    }
    let k = size / 24.0;
    let mut out = Stamp { w: side, h: side, dx: 0, dy: 0, px: vec![0; (side * side) as usize] };
    let (Some(p), Some(mut m)) = (b.finish(), Mask::new(side as u32, side as u32)) else { return out };
    let stroke = Stroke { width: 1.8, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    if let Some(p) = if line { p.stroke(&stroke, k) } else { Some(p) } {
        m.fill_path(&p, FillRule::Winding, true, Transform::from_scale(k, k));
    }
    out.px.copy_from_slice(m.data());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_is_measured_and_shortened() {
        let mut i = Ink::new();
        let w = i.width("tatil-fotograflari.zip", Weight::Regular, 14.0);
        assert!((120.0..170.0).contains(&w), "{w}");
        let t = i.fit("A very long file name that does not fit", Weight::Regular, 14.0, 90.0);
        assert!(t.ends_with('…') && i.width(&t, Weight::Regular, 14.0) <= 90.0, "{t}");
        for c in "ğĞşŞıİçÇöÖüÜ…%’·".chars() {
            assert_ne!(i.fonts[0].glyph_id(c).0, 0, "{c}");
        }
    }
    #[test]
    fn drawing_outside_the_canvas_is_cut_off() {
        let mut px = vec![0u8; 40 * 20 * 4];
        let mut cv = Canvas { px: &mut px, w: 40, h: 20, clip: Rect::new(0.0, 0.0, 1e4, 1e4), alpha: 1.0 };
        cv.glass(Rect::new(-30.0, -10.0, 200.0, 50.0), 16.0, 1.0);
        let mut i = Ink::new();
        i.text(&mut cv, "Outside", Weight::Semi, 30.0, -20.0, 18.0, Color::TEXT);
        i.icon(&mut cv, crate::icons::WIFI[3], 24.0, 30.0, 10.0, Color::TEXT);
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "colour above alpha");
    }
    #[test]
    fn huge_pictures_are_refused() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(Image::from_png(&png, 40, true).is_none());
        assert!(Image::from_png(b"short", 40, true).is_none());
    }
}
