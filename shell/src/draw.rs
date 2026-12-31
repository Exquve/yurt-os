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
    /// On the accent colour and on white
    pub const DARK: Color = Color(30, 19, 11, 1.0);
    pub const PALE: Color = Color(243, 241, 236, 0.18);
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

/// Screen pixels in one design pixel. Text stays readable on small screens.
pub fn scale(height: i32, size: f32) -> f32 {
    (height as f32 / 1080.0).clamp(0.75, 2.0) * size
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
    /// Pixels from one row to the next in `px`: more than `w` when this is a part of a larger buffer
    pub row: i32,
    /// The whole screen, seen from this buffer: its left top corner is negative when the buffer starts further in
    pub screen: Rect,
    pub clip: Rect,
    /// Opacity of everything drawn
    pub alpha: f32,
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u8], w: i32, h: i32, screen: Rect) -> Self {
        Canvas { px, w, h, row: w, screen, clip: Rect::new(0.0, 0.0, w as f32, h as f32), alpha: 1.0 }
    }
    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: Color, cover: f32) {
        let a = (c.3 * cover * self.alpha * 256.0) as u32;
        if a == 0 {
            return;
        }
        let i = ((y * self.row + x) * 4) as usize;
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
        // what the glass surely covers
        let (in0, in1) = ((r.x + radius) as i32 + 1, (r.x + r.w - radius) as i32 - 1);
        for y in y0..y1 {
            let covered = y as f32 >= r.y + 2.0 && y as f32 + 3.0 <= r.y + r.h && in1 > in0;
            for x in (x0..if covered { in0.min(x1) } else { x1 }).chain(if covered { in1.max(x0)..x1 } else { 0..0 }) {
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
        // columns that are inside in every row between the first and last pixel row
        let (in0, in1) = ((r.x + radius.max(1.0)).ceil() as i32, (r.x + r.w - radius.max(1.0)).floor() as i32);
        let (in0, in1) = (in0.clamp(x0, x1.max(x0)), in1.clamp(x0, x1.max(x0)));
        for y in y0..y1 {
            let whole = in1 > in0 && y as f32 >= r.y + 1.0 && y as f32 + 1.0 <= r.y + r.h - 1.0;
            if whole {
                self.fill(in0, in1, y, c);
            }
            for x in (x0..if whole { in0 } else { x1 }).chain(if whole { in1..x1 } else { 0..0 }) {
                let d = distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius);
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    /// One colour over a piece of a row.
    fn fill(&mut self, x0: i32, x1: i32, y: i32, c: Color) {
        let a = (c.3 * self.alpha * 256.0) as u32;
        if a == 0 {
            return;
        }
        let i = ((y * self.row + x0) * 4) as usize;
        let add = [c.2, c.1, c.0, 255].map(|v| v as u32 * a + 128);
        for p in self.px[i..i + (x1 - x0) as usize * 4].as_chunks_mut::<4>().0 {
            for k in 0..4 {
                p[k] = ((add[k] + p[k] as u32 * (256 - a)) >> 8) as u8;
            }
        }
    }

    /// The ground of a window. Not see-through: other windows behind it would make text hard to read.
    pub fn pane(&mut self, r: Rect, radius: f32, s: f32) {
        self.frost(r, radius, 0.76);
        if radius > 0.0 {
            self.edge(r, radius, s);
        }
    }

    pub fn glass(&mut self, r: Rect, radius: f32, s: f32) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        self.shadow(r, radius, s);
        self.frost(r, radius, 0.7);
        self.edge(r, radius, s);
    }

    /// Dark glass: the blurred wallpaper shines through a dark layer that is `dark` strong.
    fn frost(&mut self, r: Rect, radius: f32, dark: f32) {
        use crate::ground::{H, W, now};
        const GLASS: [f32; 3] = [15.0, 30.0, 34.0];
        let Some(g) = now() else { return self.round(r, radius, Color(15, 30, 34, 1.0)) };
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        let (x0, y0, x1, y1) = self.bounds(r);
        let (in0, in1) = ((r.x + radius.max(1.0)).ceil() as i32, (r.x + r.w - radius.max(1.0)).floor() as i32);
        let place = |v: f32, from: f32, size: f32, n: usize| ((v + 0.5 - from) / size.max(1.0) * n as f32 - 0.5).clamp(0.0, n as f32 - 1.001);
        let mut line = [[0.0f32; 3]; W];
        let (in0, in1) = (in0.clamp(x0, x1.max(x0)), in1.clamp(x0, x1.max(x0)));
        // where each column lies in the small picture, and how far to the next point
        let across: Vec<(usize, f32)> = (x0..x1).map(|x| place(x as f32, self.screen.x, self.screen.w, W)).map(|u| (u as usize, u.fract())).collect();
        for y in y0..y1 {
            let v = place(y as f32, self.screen.y, self.screen.h, H);
            let (j, f) = (v as usize, v.fract());
            for (i, l) in line.iter_mut().enumerate() {
                for k in 0..3 {
                    let c = g[j * W + i][k] * (1.0 - f) + g[(j + 1) * W + i][k] * f;
                    l[k] = c * (1.0 - dark) + GLASS[k] * dark;
                }
            }
            let whole = in1 > in0 && y as f32 >= r.y + 1.0 && y as f32 + 1.0 <= r.y + r.h - 1.0;
            // neighbours round differently, so that no steps are seen in the soft colours
            let grain = if y & 1 == 0 { [0.1, 0.6] } else { [0.85, 0.35] };
            let plain = whole && self.alpha == 1.0;
            if plain {
                let at = ((y * self.row + in0) * 4) as usize;
                let row = self.px[at..at + (in1 - in0) as usize * 4].as_chunks_mut::<4>().0;
                for (n, (p, (i, f))) in row.iter_mut().zip(&across[(in0 - x0) as usize..]).enumerate() {
                    let (a, b, g) = (line[*i], line[*i + 1], grain[(in0 as usize + n) & 1]);
                    let c = |k: usize| (a[k] + (b[k] - a[k]) * f + g) as i32 as u8;
                    *p = [c(2), c(1), c(0), 255];
                }
            }
            for x in (x0..if plain { in0 } else { x1 }).chain(if plain { in1..x1 } else { 0..0 }) {
                let cover = if whole && x >= in0 && x < in1 { 1.0 } else { (0.5 - distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius)).clamp(0.0, 1.0) };
                let (i, f) = across[(x - x0) as usize];
                let grain = grain[(x & 1) as usize];
                let c = [0, 1, 2].map(|k| (line[i][k] * (1.0 - f) + line[i + 1][k] * f + grain) as u8);
                self.blend(x, y, Color(c[0], c[1], c[2], 1.0), cover);
            }
        }
    }

    fn edge(&mut self, r: Rect, radius: f32, s: f32) {
        let line = s.max(1.0);
        let (x0, y0, x1, y1) = self.bounds(r);
        // the middle has no edge
        let far = radius + line + 2.0;
        let (in0, in1) = (((r.x + far) as i32).clamp(x0, x1.max(x0)), ((r.x + r.w - far) as i32).clamp(x0, x1.max(x0)));
        for y in y0..y1 {
            let middle = in1 > in0 && y as f32 > r.y + line + 2.0 && (y as f32) < r.y + r.h - line - 3.0;
            for x in (x0..if middle { in0 } else { x1 }).chain(if middle { in1..x1 } else { 0..0 }) {
                let d = distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius);
                if d > -line - 1.0 {
                    // light falls from above
                    self.blend(x, y, Color::EDGE.alpha(1.4 - (y as f32 - r.y) / r.h.max(1.0)), (0.5 - d).clamp(0.0, 1.0) * (d + line + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }

    /// A line of values from 0 to 1 with a light area below, the newest at the right.
    pub fn graph(&mut self, r: Rect, v: &[f32], room: usize, s: f32) {
        if v.len() < 2 {
            return;
        }
        let step = r.w / (room - 1) as f32;
        let y = |i: usize| r.y + r.h - v[i].clamp(0.0, 1.0) * (r.h - 3.0 * s) - 1.5 * s;
        let from = r.x + r.w - step * (v.len() - 1) as f32;
        let (x0, _, x1, _) = self.bounds(r);
        for x in x0..x1 {
            let t = (x as f32 + 0.5 - from) / step;
            if t < 0.0 {
                continue;
            }
            let i = (t as usize).min(v.len() - 2);
            let (a, b) = (y(i), y(i + 1));
            let at = a + (b - a) * (t - i as f32).min(1.0);
            // a steep line needs more height to look equally thick
            let half = 1.1 * s * ((b - a) / step).hypot(1.0);
            let (_, y0, _, y1) = self.bounds(Rect::new(x as f32, at - half - 1.0, 1.0, r.y + r.h - at + half + 1.0));
            for py in y0..y1.min((r.y + r.h) as i32) {
                let d = py as f32 + 0.5 - at;
                let line = (half + 0.5 - d.abs()).clamp(0.0, 1.0);
                self.blend(x, py, Color::ACCENT, line.max(if d > 0.0 { 0.16 } else { 0.0 }));
            }
        }
    }

    /// A photo with round corners.
    pub fn photo(&mut self, p: &Photo, r: Rect, radius: f32) {
        if p.w < 1 || p.h < 1 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(r);
        // the photo was made for exactly this place
        let same = self.alpha == 1.0 && r.x.fract() == 0.0 && r.y.fract() == 0.0 && (r.w, r.h) == (p.w as f32, p.h as f32);
        for y in y0..y1 {
            if same && x0 < x1 && y as f32 >= r.y + radius && (y as f32) < r.y + r.h - radius {
                let from = ((y - r.y as i32) * p.w + x0 - r.x as i32) as usize * 3;
                let to = ((y * self.row + x0) * 4) as usize;
                let n = (x1 - x0) as usize;
                for (d, s) in self.px[to..to + n * 4].as_chunks_mut::<4>().0.iter_mut().zip(p.px[from..from + n * 3].as_chunks::<3>().0) {
                    *d = [s[2], s[1], s[0], 255];
                }
                continue;
            }
            for x in x0..x1 {
                let cover = (0.5 - distance(x as f32 + 0.5, y as f32 + 0.5, &r, radius)).clamp(0.0, 1.0);
                // between the four nearest points
                let u = ((x as f32 + 0.5 - r.x) / r.w * p.w as f32 - 0.5).clamp(0.0, (p.w - 1) as f32);
                let v = ((y as f32 + 0.5 - r.y) / r.h * p.h as f32 - 0.5).clamp(0.0, (p.h - 1) as f32);
                let (i, j) = (u as i32, v as i32);
                let at = |i: i32, j: i32, k: usize| p.px[((j.min(p.h - 1) * p.w + i.min(p.w - 1)) * 3) as usize + k] as f32;
                let q = [0, 1, 2].map(|k| {
                    let (a, b) = (at(i, j, k) + (at(i + 1, j, k) - at(i, j, k)) * u.fract(), at(i, j + 1, k) + (at(i + 1, j + 1, k) - at(i, j + 1, k)) * u.fract());
                    (a + (b - a) * v.fract() + 0.5) as u8
                });
                self.blend(x, y, Color(q[0], q[1], q[2], 1.0), cover);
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
                let i = ((py * self.row + px) * 4) as usize;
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

/// A small copy of a picture file, cut to its place: red, green, blue.
pub struct Photo {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}
impl Photo {
    /// A small copy that fills the size; what does not fit is cut off. Damaged or giant files give nothing.
    pub fn load(path: &std::path::Path, w: i32, h: i32) -> Option<Photo> {
        if w < 1 || h < 1 {
            return None;
        }
        let full = Full::load(path)?;
        let (tw, th) = full.size();
        let k = (tw as f32 / w as f32).min(th as f32 / h as f32);
        let (pw, ph) = (w as f32 * k / tw as f32, h as f32 * k / th as f32);
        Some(full.part([(1.0 - pw) / 2.0, (1.0 - ph) / 2.0, pw, ph], w, h))
    }
}

/// A picture at its own size, as it came out of the file.
pub struct Full {
    pub w: usize,
    pub h: usize,
    /// Bytes for one point, the first three are red, green and blue
    pub step: usize,
    pub turn: u8,
    pub px: Vec<u8>,
}
impl Full {
    /// Reads PNG, JPEG, WebP and the first picture of a GIF.
    pub fn load(path: &std::path::Path) -> Option<Full> {
        const MOST: usize = 50_000_000;
        if std::fs::metadata(path).ok()?.len() > 60_000_000 {
            return None;
        }
        let data = std::fs::read(path).ok()?;
        let f = if data.starts_with(b"\x89PNG") {
            let dim = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
            if dim(16)?.checked_mul(dim(20)?)? > MOST {
                return None;
            }
            let m = tiny_skia::Pixmap::decode_png(&data).ok()?;
            Full { w: m.width() as usize, h: m.height() as usize, px: m.take(), step: 4, turn: 1 }
        } else if data.starts_with(&[0xff, 0xd8]) {
            use zune_jpeg::{JpegDecoder, zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions}};
            let mut d = JpegDecoder::new_with_options(ZCursor::new(&data[..]), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB));
            d.decode_headers().ok()?;
            let (w, h) = d.dimensions()?;
            if w * h > MOST {
                return None;
            }
            let turn = d.exif().and_then(|e| orientation(e)).unwrap_or(1);
            Full { w, h, px: d.decode().ok()?, step: 3, turn }
        } else if data.starts_with(b"RIFF") {
            let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(&data[..])).ok()?;
            let ((w, h), step) = (d.dimensions(), if d.has_alpha() { 4 } else { 3 });
            if w as usize * h as usize > MOST {
                return None;
            }
            d.set_memory_limit(MOST * 4);
            let mut px = vec![0; d.output_buffer_size()?];
            d.read_image(&mut px).ok()?;
            let turn = d.exif_metadata().ok().flatten().and_then(|e| orientation(&e)).unwrap_or(1);
            let mut f = Full { w: w as usize, h: h as usize, px, step, turn };
            f.on_black();
            f
        } else if data.starts_with(b"GIF8") {
            let mut m = Moving::new(&data[..])?;
            m.next()?;
            m.full
        } else {
            return None;
        };
        (f.w > 0 && f.h > 0 && f.px.len() >= f.w * f.h * f.step).then_some(f)
    }

    /// See-through points show the colour `c`. Only for PNG, whose colours are already multiplied.
    pub fn on(mut self, c: Color) -> Full {
        if self.step == 4 {
            self.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| {
                let rest = 255 - p[3] as u16;
                for (v, c) in p.iter_mut().zip([c.0, c.1, c.2]) {
                    *v = (*v as u16 + c as u16 * rest / 255).min(255) as u8;
                }
            });
        }
        self
    }

    /// See-through points become darker, as on a black ground.
    fn on_black(&mut self) {
        if self.step == 4 {
            self.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| (0..3).for_each(|i| p[i] = (p[i] as u16 * p[3] as u16 / 255) as u8));
        }
    }

    /// Phones store the picture as the sensor saw it and note how it was held.
    pub fn size(&self) -> (usize, usize) {
        if self.turn >= 5 { (self.h, self.w) } else { (self.w, self.h) }
    }

    /// A part, given as left, top, width and height from 0 to 1, drawn to a new size.
    pub fn part(&self, r: [f32; 4], w: i32, h: i32) -> Photo {
        let (sw, sh) = (self.w, self.h);
        let (tw, th) = self.size();
        let (ox, oy) = (r[0] * tw as f32, r[1] * th as f32);
        let (kx, ky) = (r[2] * tw as f32 / w as f32, r[3] * th as f32 / h as f32);
        // up to 4 by 4 samples are plenty for a small copy
        let many = (kx.max(ky).ceil() as i32).clamp(1, 4);
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let (mut sum, mut n) = ([0u32; 3], 0);
                for (i, j) in (0..many * many).map(|q| (q % many, q / many)) {
                    let tx = ((ox + (x as f32 + (i as f32 + 0.5) / many as f32) * kx) as usize).min(tw - 1);
                    let ty = ((oy + (y as f32 + (j as f32 + 0.5) / many as f32) * ky) as usize).min(th - 1);
                    let (sx, sy) = match self.turn {
                        2 => (sw - 1 - tx, ty),
                        3 => (sw - 1 - tx, sh - 1 - ty),
                        4 => (tx, sh - 1 - ty),
                        5 => (ty, tx),
                        6 => (ty, sh - 1 - tx),
                        7 => (sw - 1 - ty, sh - 1 - tx),
                        8 => (sw - 1 - ty, tx),
                        _ => (tx, ty),
                    };
                    let p = &self.px[(sy * sw + sx) * self.step..][..3];
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += *v as u32;
                    }
                    n += 1;
                }
                out.extend(sum.map(|s| (s / n) as u8));
            }
        }
        Photo { w, h, px: out }
    }
}

/// A GIF, one picture after the other. Only the picture that is shown is in memory.
pub struct Moving<R: std::io::Read> {
    from: gif::Decoder<R>,
    pub full: Full,
    /// What the last picture leaves behind: its place, and what was there before it
    after: Option<([usize; 4], Option<Vec<u8>>)>,
}
impl<R: std::io::Read> Moving<R> {
    pub fn new(r: R) -> Option<Self> {
        let mut o = gif::DecodeOptions::new();
        o.set_color_output(gif::ColorOutput::RGBA);
        o.set_memory_limit(gif::MemoryLimit::Bytes(std::num::NonZeroU64::new(100_000_000)?));
        let from = o.read_info(r).ok()?;
        let (w, h) = (from.width() as usize, from.height() as usize);
        if w * h == 0 || w * h > 16_000_000 {
            return None;
        }
        Some(Moving { from, full: Full { w, h, step: 4, turn: 1, px: vec![0; w * h * 4] }, after: None })
    }
    /// Draws the next picture and says how long it stays, in milliseconds.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<u64> {
        let (w, h, px) = (self.full.w, self.full.h, &mut self.full.px);
        if let Some(([x, y, fw, fh], old)) = self.after.take() {
            match old {
                Some(old) => *px = old,
                None => (y..y + fh).for_each(|y| px[(y * w + x) * 4..(y * w + x + fw) * 4].fill(0)),
            }
        }
        let f = self.from.read_next_frame().ok()??;
        let (x, y) = ((f.left as usize).min(w), (f.top as usize).min(h));
        let (fw, fh) = ((f.width as usize).min(w - x), (f.height as usize).min(h - y));
        self.after = match f.dispose {
            gif::DisposalMethod::Background => Some(([x, y, fw, fh], None)),
            gif::DisposalMethod::Previous => Some(([x, y, fw, fh], Some(px.clone()))),
            _ => None,
        };
        for r in 0..fh {
            let from = f.buffer.get(r * f.width as usize * 4..)?.as_chunks::<4>().0;
            let to = px[((y + r) * w + x) * 4..].as_chunks_mut::<4>().0;
            for (t, s) in to.iter_mut().zip(from).take(fw).filter(|p| p.1[3] > 0) {
                *t = *s;
            }
        }
        // browsers read "as fast as possible" as ten in a second
        Some(if f.delay < 2 { 100 } else { f.delay as u64 * 10 })
    }
}

/// How the camera was held, 1 to 8, from the photo's notes.
fn orientation(e: &[u8]) -> Option<u8> {
    let e = e.strip_prefix(b"Exif\0\0").unwrap_or(e);
    let little = e.starts_with(b"II");
    let n = |at: usize, len: usize| {
        let b = e.get(at..at.checked_add(len)?)?;
        let f = |v: usize, x: &u8| v << 8 | *x as usize;
        Some(if little { b.iter().rev().fold(0, f) } else { b.iter().fold(0, f) })
    };
    let first = n(4, 4)?;
    let v = (0..n(first, 2)?).map(|i| first + 2 + i * 12).find(|at| n(*at, 2) == Some(0x112)).and_then(|at| n(at + 8, 2))?;
    (1..=8).contains(&v).then_some(v as u8)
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
    /// Every letter as wide as the others; read from the disk when a program text is opened
    Mono,
}

/// Fonts and icons, with ready-made stamps so a moving pill does not draw outlines again.
pub struct Ink {
    fonts: [FontRef<'static>; 3],
    fallback: Option<Option<FontArc>>,
    mono: Option<Option<FontArc>>,
    glyphs: HashMap<(char, Weight, u32, u8), Stamp>,
    icons: HashMap<(&'static str, u32), Stamp>,
}

const FALLBACK: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const MONO: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf";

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
            mono: None,
            glyphs: HashMap::new(),
            icons: HashMap::new(),
        }
    }

    fn with_font<R>(&mut self, c: char, w: Weight, f: impl Fn(&dyn FontDyn) -> R) -> R {
        if w == Weight::Mono && let Some(m) = self.mono.get_or_insert_with(|| FontArc::try_from_vec(std::fs::read(MONO).ok()?).ok()) {
            return f(m);
        }
        let own = &self.fonts[w as usize % 3];
        if own.glyph_id(c).0 == 0 && !c.is_whitespace() {
            // letters Figtree does not have, read only when one is needed
            let other = self.fallback.get_or_insert_with(|| FontArc::try_from_vec(std::fs::read(FALLBACK).ok()?).ok());
            if let Some(o) = other {
                return f(o);
            }
        }
        f(own)
    }

    pub fn advance(&mut self, c: char, w: Weight, size: f32) -> f32 {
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
    /// cargo test --release -- --ignored --nocapture window_time
    #[test]
    #[ignore]
    fn window_time() {
        let (w, h) = (1000, 720);
        crate::ground::load(crate::config::WALLPAPER);
        let (mut px, mut ink) = (vec![0u8; (w * h * 4) as usize], Ink::new());
        let mut t = [std::time::Duration::ZERO; 4];
        for _ in 0..50 {
            let mut cv = Canvas::new(&mut px, w, h, Rect::new(-183.0, -24.0, 1366.0, 768.0));
            let all = Rect::new(0.0, 0.0, w as f32, h as f32);
            let mut step = |n: usize, f: &mut dyn FnMut()| {
                let a = std::time::Instant::now();
                f();
                t[n] += a.elapsed();
            };
            step(0, &mut || cv.frost(all, 20.0, 0.76));
            step(1, &mut || cv.edge(all, 20.0, 1.0));
            step(2, &mut || (0..18).for_each(|i| cv.round(Rect::new(20.0 + (i % 3) as f32 * 320.0, 60.0 + (i / 3) as f32 * 96.0, 310.0, 84.0), 22.0, Color::PALE)));
            step(3, &mut || (0..36).for_each(|i| drop(ink.text(&mut cv, "The quick brown fox jumps over", Weight::Regular, 14.0, 20.0, 20.0 * i as f32, Color::TEXT))));
        }
        println!("ground, edge, cards, texts: {:?}", t.map(|t| t / 50));
    }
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
        let mut cv = Canvas { clip: Rect::new(0.0, 0.0, 1e4, 1e4), ..Canvas::new(&mut px, 40, 20, Rect::default()) };
        cv.glass(Rect::new(-30.0, -10.0, 200.0, 50.0), 16.0, 1.0);
        let mut i = Ink::new();
        i.text(&mut cv, "Outside", Weight::Semi, 30.0, -20.0, 18.0, Color::TEXT);
        i.icon(&mut cv, crate::icons::WIFI[3], 24.0, 30.0, 10.0, Color::TEXT);
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "colour above alpha");
    }
    #[test]
    fn photo_notes() {
        let mut e = b"II*\0\x08\0\0\0\x01\0".to_vec();
        e.extend([0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        assert_eq!(orientation(&e), Some(6));
        assert_eq!(orientation(&e[..14]), None);
        assert_eq!(orientation(b"II*\0\xff\xff\xff\xff"), None);
    }
    #[test]
    fn huge_pictures_are_refused() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 1, 0, 0, 0, 1, 0, 0]);
        assert!(Image::from_png(&png, 40, true).is_none());
        assert!(Image::from_png(b"short", 40, true).is_none());
    }
}
