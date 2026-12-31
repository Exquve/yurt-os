//! Pictures from the phone: H.264 is unpacked by libavcodec, which mpv brings along, and made to fit the window here.
//! The library is opened only while a phone is shown.
use crate::draw::Photo;
use std::ffi::{CStr, c_char, c_int, c_void};

type P = *mut c_void;

struct Codec {
    send: unsafe extern "C" fn(P, P) -> c_int,
    receive: unsafe extern "C" fn(P, P) -> c_int,
    new_packet: unsafe extern "C" fn(P, c_int) -> c_int,
    unref: unsafe extern "C" fn(P),
    free: unsafe extern "C" fn(*mut P),
    free_packet: unsafe extern "C" fn(*mut P),
    free_frame: unsafe extern "C" fn(*mut P),
}

/// The start of AVPacket and AVFrame. These parts have been the same in every version since 2016.
#[repr(C)]
struct Packet {
    buf: P,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
}
#[repr(C)]
struct Frame {
    data: [*const u8; 8],
    line: [c_int; 8],
    extended: P,
    w: c_int,
    h: c_int,
    samples: c_int,
    format: c_int,
}

pub struct Decoder {
    f: Codec,
    context: P,
    packet: P,
    frame: P,
    scale: Option<Scale>,
}
// SAFETY: the library allows use from any one thread at a time, and `Decoder` is not shared.
unsafe impl Send for Decoder {}

const H264: c_int = 27;

fn open(name: &str, versions: &[u32]) -> Option<P> {
    versions.iter().find_map(|v| {
        let n = format!("lib{name}.so.{v}\0");
        // SAFETY: the name ends with a zero.
        let l = unsafe { libc::dlopen(n.as_ptr().cast(), libc::RTLD_NOW) };
        (!l.is_null()).then_some(l)
    })
}

/// SAFETY: `T` must be the function type of `name`.
unsafe fn get<T: Copy>(lib: P, name: &CStr) -> Option<T> {
    // SAFETY: a function pointer has the size of a data pointer here.
    unsafe {
        let p = libc::dlsym(lib, name.as_ptr());
        (!p.is_null()).then(|| std::mem::transmute_copy::<P, T>(&p))
    }
}

impl Decoder {
    pub fn new() -> Option<Self> {
        let codec = open("avcodec", &[61, 62, 60, 59])?;
        let util = open("avutil", &[59, 60, 58, 57])?;
        // SAFETY: names and types are those of the library's documentation; every result is checked.
        unsafe {
            let find: unsafe extern "C" fn(c_int) -> P = get(codec, c"avcodec_find_decoder")?;
            let context: unsafe extern "C" fn(P) -> P = get(codec, c"avcodec_alloc_context3")?;
            let start: unsafe extern "C" fn(P, P, *mut P) -> c_int = get(codec, c"avcodec_open2")?;
            let packet: unsafe extern "C" fn() -> P = get(codec, c"av_packet_alloc")?;
            let frame: unsafe extern "C" fn() -> P = get(util, c"av_frame_alloc")?;
            let option: unsafe extern "C" fn(*mut P, *const c_char, *const c_char, c_int) -> c_int = get(util, c"av_dict_set")?;
            let free_options: unsafe extern "C" fn(*mut P) = get(util, c"av_dict_free")?;
            let quiet: unsafe extern "C" fn(c_int) = get(util, c"av_log_set_level")?;
            quiet(-8);
            let f = Codec {
                send: get(codec, c"avcodec_send_packet")?, receive: get(codec, c"avcodec_receive_frame")?, new_packet: get(codec, c"av_new_packet")?,
                unref: get(codec, c"av_packet_unref")?, free: get(codec, c"avcodec_free_context")?, free_packet: get(codec, c"av_packet_free")?, free_frame: get(util, c"av_frame_free")?,
            };
            let c = find(H264);
            if c.is_null() {
                return None;
            }
            let d = Decoder { f, context: context(c), packet: packet(), frame: frame(), scale: None };
            if d.context.is_null() || d.packet.is_null() || d.frame.is_null() {
                return None;
            }
            // each picture at once, none held back
            let mut o: P = std::ptr::null_mut();
            option(&mut o, c"flags".as_ptr(), c"low_delay".as_ptr(), 0);
            option(&mut o, c"threads".as_ptr(), c"1".as_ptr(), 0);
            let r = start(d.context, c, &mut o);
            free_options(&mut o);
            (r >= 0).then_some(d)
        }
    }

    /// Takes one packet. Says whether there is a new picture; a damaged packet is passed over.
    pub fn feed(&mut self, b: &[u8]) -> bool {
        let Ok(n) = c_int::try_from(b.len()) else { return false };
        // SAFETY: `av_new_packet` makes room for `n` bytes at `data`.
        unsafe {
            if (self.f.new_packet)(self.packet, n) < 0 {
                return false;
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), (*self.packet.cast::<Packet>()).data, b.len());
            let sent = (self.f.send)(self.context, self.packet) >= 0;
            (self.f.unref)(self.packet);
            sent && (self.f.receive)(self.context, self.frame) >= 0
        }
    }

    /// The last picture in this size. Call only after `feed` said yes.
    pub fn picture(&mut self, w: usize, h: usize) -> Option<Photo> {
        // SAFETY: the frame is filled; its planes are `line` times height large.
        let (planes, line, fw, fh, format) = unsafe {
            let f = &*self.frame.cast::<Frame>();
            let (fw, fh) = (f.w.max(0) as usize, f.h.max(0) as usize);
            // 4:2:0 in three planes, with the normal or the full range of brightness
            if !matches!(f.format, 0 | 12) || fw < 2 || fh < 2 || w < 1 || h < 1 || f.line[..3].iter().any(|l| *l <= 0) || f.data[..3].iter().any(|d| d.is_null()) {
                return None;
            }
            let line = [f.line[0] as usize, f.line[1] as usize, f.line[2] as usize];
            let ch = fh.div_ceil(2);
            ([std::slice::from_raw_parts(f.data[0], line[0] * (fh - 1) + fw), std::slice::from_raw_parts(f.data[1], line[1] * (ch - 1) + fw.div_ceil(2)), std::slice::from_raw_parts(f.data[2], line[2] * (ch - 1) + fw.div_ceil(2))], line, fw, fh, f.format)
        };
        if self.scale.as_ref().is_none_or(|s| s.key != [fw, fh, w, h]) {
            self.scale = Some(Scale::new(fw, fh, w, h));
        }
        Some(self.scale.as_mut()?.run(planes, line, format == 12))
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: each was made by the library, is freed once, and may be null.
        unsafe {
            (self.f.free)(&mut self.context);
            (self.f.free_packet)(&mut self.packet);
            (self.f.free_frame)(&mut self.frame);
        }
    }
}

/// For every point of the new row: where it starts in the old one, and how much of each point it takes, of 256.
struct Weights {
    each: usize,
    from: Vec<usize>,
    part: Vec<u16>,
}
impl Weights {
    fn new(old: usize, new: usize) -> Self {
        let ratio = old as f32 / new as f32;
        let reach = ratio.max(1.0);
        let each = ((2.0 * reach).ceil() as usize + 1).min(old);
        let (mut from, mut part) = (vec![], vec![]);
        for i in 0..new {
            let mid = (i as f32 + 0.5) * ratio - 0.5;
            let first = ((mid - reach).floor() as i64 + 1).clamp(0, (old - each) as i64) as usize;
            let w: Vec<f32> = (0..each).map(|k| (1.0 - ((first + k) as f32 - mid).abs() / reach).max(0.0)).collect();
            let sum: f32 = w.iter().sum::<f32>().max(1e-6);
            let mut w: Vec<u16> = w.iter().map(|v| (v / sum * 256.0).round() as u16).collect();
            // exactly 256, so that white stays white
            let off = 256 - w.iter().map(|v| *v as i32).sum::<i32>();
            if let Some(m) = w.iter_mut().max() {
                *m = (*m as i32 + off) as u16;
            }
            from.push(first);
            part.extend(w);
        }
        Weights { each, from, part }
    }
}

struct Scale {
    key: [usize; 4],
    /// Brightness and colour have their own size
    across: [Weights; 2],
    down: [Weights; 2],
    sum: Vec<u16>,
    row: [Vec<u8>; 3],
}
impl Scale {
    fn new(fw: usize, fh: usize, w: usize, h: usize) -> Self {
        let (cw, ch) = (fw.div_ceil(2), fh.div_ceil(2));
        Scale { key: [fw, fh, w, h], across: [Weights::new(fw, w), Weights::new(cw, w)], down: [Weights::new(fh, h), Weights::new(ch, h)], sum: vec![0; fw], row: [vec![0; w], vec![0; w], vec![0; w]] }
    }
    fn run(&mut self, planes: [&[u8]; 3], line: [usize; 3], full: bool) -> Photo {
        let [fw, _, w, h] = self.key;
        let mut px = vec![0u8; w * h * 3];
        // BT.709, times 1024
        let (low, y1, rv, gu, gv, bu) = if full { (0, 1024, 1613, 192, 479, 1900) } else { (16, 1192, 1836, 218, 546, 2163) };
        for (y, out) in px.chunks_exact_mut(w * 3).enumerate() {
            for p in 0..3 {
                let k = (p > 0) as usize;
                let wide = if k == 0 { fw } else { fw.div_ceil(2) };
                let sum = &mut self.sum[..wide];
                sum.fill(0);
                let d = &self.down[k];
                for n in 0..d.each {
                    let part = d.part[y * d.each + n];
                    if part > 0 {
                        let at = (d.from[y] + n) * line[p];
                        for (s, v) in sum.iter_mut().zip(&planes[p][at..at + wide]) {
                            *s += *v as u16 * part;
                        }
                    }
                }
                let a = &self.across[k];
                for ((o, from), part) in self.row[p].iter_mut().zip(&a.from).zip(a.part.chunks_exact(a.each)) {
                    *o = (sum[*from..from + a.each].iter().zip(part).map(|(s, q)| *s as u32 * *q as u32).sum::<u32>() >> 16) as u8;
                }
            }
            let [r0, r1, r2] = &self.row;
            for (((o, y), u), v) in out.as_chunks_mut::<3>().0.iter_mut().zip(r0).zip(r1).zip(r2) {
                let (y, u, v) = ((*y as i32 - low) * y1 + 512, *u as i32 - 128, *v as i32 - 128);
                *o = [(y + rv * v) >> 10, (y - gu * u - gv * v) >> 10, (y + bu * u) >> 10].map(|c| c.clamp(0, 255) as u8);
            }
        }
        Photo { w: w as i32, h: h as i32, px }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaling_keeps_colours() {
        for (w, h) in [(590, 1280), (270, 586), (737, 1600), (1, 1)] {
            let mut s = Scale::new(590, 1280, w, h);
            // white and red, as a camera would write them
            let p = s.run([&[235; 590 * 1280], &[128; 295 * 640], &[128; 295 * 640]], [590, 295, 295], false);
            assert!(p.px.iter().all(|v| *v >= 253), "{w}x{h}");
            let p = s.run([&[63; 590 * 1280], &[102; 295 * 640], &[240; 295 * 640]], [590, 295, 295], false);
            assert!(p.px.chunks(3).all(|c| c[0] > 250 && c[1] < 5 && c[2] < 5), "{:?}", &p.px[..3]);
        }
    }
    #[test]
    fn scaling_keeps_places() {
        let y: Vec<u8> = (0..64 * 64).map(|i| if i % 64 < 32 { 16 } else { 235 }).collect();
        let p = Scale::new(64, 64, 20, 20).run([&y, &[128; 32 * 32], &[128; 32 * 32]], [64, 32, 32], false);
        assert!(p.px[3 * 8] < 4 && p.px[3 * 12] > 250);
    }
    /// With a real library: `VIDEO=one-picture.h264 cargo test decodes -- --ignored`
    #[test]
    #[ignore]
    fn decodes() {
        let b = std::fs::read(std::env::var("VIDEO").unwrap()).unwrap();
        let mut d = Decoder::new().expect("libavcodec");
        assert!(d.feed(&b) || d.feed(&b));
        let p = d.picture(100, 200).expect("a picture");
        assert_eq!((p.w, p.h, p.px.len()), (100, 200, 60_000));
        assert!(p.px.iter().any(|v| *v > 150));
    }
}
