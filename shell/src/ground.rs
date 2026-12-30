//! The colours behind glass: a tiny blurred copy of the wallpaper, made once and kept in a file.
//! Real blur of everything behind a panel needs the graphics card all the time; this costs 15 KB.
use crate::{config::{self, WALLPAPER}, draw::Photo};
use std::{fs, path::Path, sync::{Arc, RwLock}, time::UNIX_EPOCH};

pub const W: usize = 96;
pub const H: usize = 54;
pub type Ground = Vec<[f32; 3]>;

static NOW: RwLock<Option<Arc<Ground>>> = RwLock::new(None);

pub fn now() -> Option<Arc<Ground>> {
    NOW.read().ok()?.clone()
}

/// Takes the colours of this wallpaper, a picture or "#rrggbb", from now on.
pub fn load(wallpaper: &str) {
    let g = match config::colour(wallpaper) {
        Some(c) => vec![c.map(f32::from); W * H],
        None => match picture(if Path::new(wallpaper).is_file() { wallpaper } else { WALLPAPER }) {
            Some(px) => px.as_chunks::<3>().0.iter().map(|p| lively(p.map(f32::from))).collect(),
            None => return,
        },
    };
    if let Ok(mut n) = NOW.write() {
        *n = Some(Arc::new(g));
    }
}

fn picture(path: &str) -> Option<Vec<u8>> {
    let m = fs::metadata(path).ok()?;
    let key = format!("2 {path} {} {}\n", m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs());
    let dir = std::env::var("XDG_CACHE_HOME").unwrap_or(format!("{}/.cache", std::env::var("HOME").unwrap_or_default())) + "/yurt";
    // the lock screen always has our own picture, so that one has its own file
    let file = dir.clone() + if path == WALLPAPER { "/ground" } else { "/ground-own" };
    if let Some(px) = fs::read(&file).ok().and_then(|d| d.strip_prefix(key.as_bytes()).map(<[u8]>::to_vec)).filter(|p| p.len() == W * H * 3) {
        return Some(px);
    }
    let mut px = Photo::load(Path::new(path), W as i32, H as i32)?.px;
    for _ in 0..20 {
        px = soften(&px);
    }
    let _ = fs::create_dir_all(dir).and_then(|()| fs::write(file, [key.as_bytes(), &px].concat()));
    Some(px)
}

/// Dark glass takes the life out of colours, so they start with more of it.
fn lively(c: [f32; 3]) -> [f32; 3] {
    let grey = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    c.map(|v| (grey + (v - grey) * 1.45).clamp(0.0, 255.0))
}

/// Every point becomes the middle of the nine around it.
fn soften(px: &[u8]) -> Vec<u8> {
    let at = |x: i32, y: i32, k: usize| px[(y.clamp(0, H as i32 - 1) as usize * W + x.clamp(0, W as i32 - 1) as usize) * 3 + k] as u32;
    let mut out = Vec::with_capacity(px.len());
    for (y, x) in (0..H as i32).flat_map(|y| (0..W as i32).map(move |x| (y, x))) {
        out.extend([0, 1, 2].map(|k| (((-1..=1).flat_map(|j| (-1..=1).map(move |i| (i, j))).map(|(i, j)| at(x + i, y + j, k)).sum::<u32>() + 4) / 9) as u8));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soft() {
        let mut px = vec![0; W * H * 3];
        px[(10 * W + 10) * 3] = 90;
        let s = soften(&px);
        assert_eq!((s[(10 * W + 10) * 3], s[(9 * W + 11) * 3], s[(10 * W + 12) * 3], s[(10 * W + 10) * 3 + 1]), (10, 10, 0, 0));
    }
}
