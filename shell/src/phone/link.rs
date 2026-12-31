//! The connection to an Android phone. scrcpy's own part runs on the phone and sends video and sound; this is the
//! other end of it, written after scrcpy's description of what goes over the wire (doc/develop.md).
use super::{HOME, adb, video::Decoder};
use crate::{draw::Photo, window::Wake};
use std::{
    io::{Read, Write}, net::{Shutdown, TcpStream}, os::fd::AsRawFd, process::{Child, Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc::Sender}, time::{Duration, Instant},
};

pub enum Event {
    /// What was copied on the phone
    Copied(String),
    /// Over; says whether there ever was a picture
    Ended(bool),
}

/// What the window and the threads of one connection share.
#[derive(Default)]
pub struct Link {
    end: AtomicBool,
    seen: AtomicBool,
    /// Size of the phone's picture, and the size it is wanted in
    pub video: Mutex<(u32, u32)>,
    want: Mutex<(usize, usize)>,
    pub picture: Mutex<Option<Photo>>,
    decoder: Mutex<Option<Decoder>>,
    control: Mutex<Option<TcpStream>>,
    all: Mutex<Vec<TcpStream>>,
}

pub mod keys {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const RECENT: u32 = 187;
}

impl Link {
    pub fn open(serial: String, dark: bool, wake: Wake, tell: Sender<Event>) -> Arc<Link> {
        let l = Arc::new(Link::default());
        let me = l.clone();
        std::thread::spawn(move || {
            me.run(&serial, dark, &wake, &tell);
            me.close();
            let _ = tell.send(Event::Ended(me.seen.load(Relaxed)));
            wake.now();
        });
        l
    }
    /// Ends the connection. The part on the phone notices and tidies up after itself.
    pub fn close(&self) {
        self.end.store(true, Relaxed);
        for s in self.all.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn run(self: &Arc<Self>, serial: &str, dark: bool, wake: &Wake, tell: &Sender<Event>) -> Option<()> {
        *self.decoder.lock().unwrap() = Some(Decoder::new()?);
        let (mut server, mut video, audio, control) = self.connect(serial)?;
        let copy = |s: &TcpStream| s.try_clone().ok();
        *self.all.lock().unwrap() = vec![copy(&video)?, copy(&audio)?, copy(&control)?];
        let _ = control.set_nodelay(true);
        let _ = control.set_write_timeout(Some(Duration::from_millis(500)));
        *self.control.lock().unwrap() = Some(copy(&control)?);
        if self.end.load(Relaxed) {
            self.close();
        }
        std::thread::spawn(move || sound(audio));
        if let Some(wake) = wake.copy() {
            let tell = tell.clone();
            std::thread::spawn(move || listen(control, &tell, &wake));
        }
        if dark {
            self.screen(false);
        }
        self.watch(&mut video, wake);
        *self.decoder.lock().unwrap() = None;
        self.close();
        let _ = server.kill();
        let _ = server.wait();
        Some(())
    }

    fn connect(&self, serial: &str) -> Option<(Child, TcpStream, TcpStream, TcpStream)> {
        const JAR: &str = "/data/local/tmp/yurt-scrcpy-server.jar";
        let version = std::fs::read_to_string(format!("{HOME}/version")).unwrap_or("5.2".into());
        let mut r = [0u8; 4];
        std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut r).ok()?;
        let id = format!("{:08x}", u32::from_be_bytes(r) >> 1);
        adb(&["-s", serial, "push", &format!("{HOME}/scrcpy-server"), JAR])?;
        let port: u16 = adb(&["-s", serial, "forward", "tcp:0", &format!("localabstract:scrcpy_{id}")])?.trim().parse().ok()?;
        let mut server = Command::new(format!("{HOME}/adb"))
            .args(["-s", serial, "shell", &format!("CLASSPATH={JAR}"), "app_process", "/", "com.genymobile.scrcpy.Server", version.trim(), &format!("scid={id}")])
            // 30 pictures a second and a middling size: an old processor keeps up, and nobody sees more in a window this large
            .args(["log_level=warn", "tunnel_forward=true", "max_size=1280", "max_fps=30", "video_codec=h264", "audio_codec=raw", "stay_awake=true"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
        let join = || TcpStream::connect(("127.0.0.1", port)).ok();
        let end = Instant::now() + Duration::from_secs(15);
        let all = loop {
            // adb takes the connection at once; one byte comes when the phone's part is really there
            let mut b = [0u8; 1];
            if let Some(mut v) = join()
                && v.set_read_timeout(Some(Duration::from_secs(5))).is_ok() && v.read_exact(&mut b).is_ok()
            {
                let _ = v.set_read_timeout(None);
                break join().zip(join()).map(|(a, c)| (v, a, c));
            }
            if Instant::now() > end || self.end.load(Relaxed) || !matches!(server.try_wait(), Ok(None)) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        adb(&["-s", serial, "forward", "--remove", &format!("tcp:{port}")]);
        match all {
            Some((v, a, c)) => Some((server, v, a, c)),
            None => {
                let _ = server.kill();
                let _ = server.wait();
                None
            }
        }
    }

    fn watch(&self, video: &mut TcpStream, wake: &Wake) -> Option<()> {
        // the phone's name, then the kind of video
        video.read_exact(&mut [0u8; 64]).ok()?;
        if &number::<4>(video)? != b"h264" {
            return None;
        }
        // how to read what follows comes on its own and belongs to the next picture
        let mut b = vec![];
        loop {
            let h = number::<12>(video)?;
            let (a, w, n) = (word(&h[..4]), word(&h[4..8]), word(&h[8..]));
            if a >> 31 == 1 {
                *self.video.lock().unwrap() = (w, n);
                continue;
            }
            if n > 32 << 20 {
                return None;
            }
            let at = b.len();
            b.resize(at + n as usize, 0);
            video.read_exact(&mut b[at..]).ok()?;
            if a >> 30 & 1 == 1 {
                continue;
            }
            let mut d = self.decoder.lock().unwrap();
            let decoder = d.as_mut()?;
            let new = decoder.feed(&b);
            b.clear();
            let first = !self.seen.load(Relaxed);
            // when pictures come faster than they are drawn, only the newest counts
            if !new || !first && waiting(video) > 12 {
                continue;
            }
            let (w, h) = *self.want.lock().unwrap();
            let (w, h) = if w > 0 { (w, h) } else { let v = *self.video.lock().unwrap(); ((v.0 / 2) as usize, (v.1 / 2) as usize) };
            if let Some(p) = decoder.picture(w, h) {
                *self.picture.lock().unwrap() = Some(p);
                self.seen.store(true, Relaxed);
                wake.now();
            }
        }
    }

    /// The size the picture is shown in from now on. A phone where nothing moves sends nothing, so the last picture is made again.
    pub fn fit(&self, w: usize, h: usize) {
        *self.want.lock().unwrap() = (w, h);
        let other = self.picture.lock().unwrap().as_ref().is_some_and(|p| (p.w as usize, p.h as usize) != (w, h));
        if other
            && let Some(p) = self.decoder.lock().unwrap().as_mut().and_then(|d| d.picture(w, h))
        {
            *self.picture.lock().unwrap() = Some(p);
        }
    }

    fn tell(&self, m: &[u8]) {
        if let Some(s) = &mut *self.control.lock().unwrap() {
            let _ = s.write_all(m);
        }
    }
    /// `how`: 0 down, 1 up, 2 moved. The place is in points of the phone's picture.
    pub fn touch(&self, how: u8, at: (u32, u32)) {
        self.tell(&touch(how, at, *self.video.lock().unwrap()));
    }
    pub fn wheel(&self, at: (u32, u32), steps: f32) {
        let mut m = vec![3];
        place(&mut m, at, *self.video.lock().unwrap());
        m.extend([0, 0]);
        m.extend((((steps / 16.0).clamp(-1.0, 1.0) * 32767.0) as i16).to_be_bytes());
        m.extend([0; 4]);
        self.tell(&m);
    }
    pub fn key(&self, code: u32, meta: u32) {
        for up in [0u8, 1] {
            let mut m = vec![0, up];
            for n in [code, 0, meta] {
                m.extend(n.to_be_bytes());
            }
            self.tell(&m);
        }
    }
    pub fn text(&self, t: &str) {
        // the phone can only press keys it knows; other letters are pasted
        if t.is_ascii() {
            let mut m = vec![1];
            m.extend((t.len() as u32).to_be_bytes());
            m.extend(t.as_bytes());
            self.tell(&m);
        } else {
            self.paste(t);
        }
    }
    pub fn paste(&self, t: &str) {
        let mut end = t.len().min(200_000);
        while !t.is_char_boundary(end) {
            end -= 1;
        }
        let mut m = vec![9];
        m.extend([0; 8]);
        m.push(1);
        m.extend((end as u32).to_be_bytes());
        m.extend(&t.as_bytes()[..end]);
        self.tell(&m);
    }
    /// 1 copies, 2 cuts. The answer comes as `Copied`.
    pub fn copy(&self, how: u8) {
        self.tell(&[8, how]);
    }
    /// Goes back, or turns a dark screen on.
    pub fn back(&self) {
        self.tell(&[4, 0]);
        self.tell(&[4, 1]);
    }
    pub fn screen(&self, on: bool) {
        self.tell(&[10, on as u8]);
    }
}

fn place(m: &mut Vec<u8>, at: (u32, u32), of: (u32, u32)) {
    m.extend(at.0.to_be_bytes());
    m.extend(at.1.to_be_bytes());
    m.extend((of.0 as u16).to_be_bytes());
    m.extend((of.1 as u16).to_be_bytes());
}
fn touch(how: u8, at: (u32, u32), of: (u32, u32)) -> Vec<u8> {
    // a finger, not a mouse
    let mut m = vec![2, how];
    m.extend((-2i64).to_be_bytes());
    place(&mut m, at, of);
    m.extend(if how == 1 { [0, 0] } else { [255, 255] });
    m.extend([0; 8]);
    m
}

fn number<const N: usize>(s: &mut TcpStream) -> Option<[u8; N]> {
    let mut b = [0; N];
    s.read_exact(&mut b).ok()?;
    Some(b)
}
fn word(b: &[u8]) -> u32 {
    b.iter().fold(0, |a, b| a << 8 | *b as u32)
}
fn waiting(s: &TcpStream) -> i32 {
    let mut n = 0;
    // SAFETY: FIONREAD writes one int.
    unsafe { libc::ioctl(s.as_raw_fd(), libc::FIONREAD, &mut n) };
    n
}

/// Gives the phone's sound to PipeWire. Phones before Android 11 send none.
fn sound(mut s: TcpStream) -> Option<()> {
    if &number::<4>(&mut s)? != b"\0raw" {
        return None;
    }
    let mut p = Command::new("pw-cat").args(["--playback", "--raw", "--rate=48000", "--channels=2", "--format=s16", "--latency=50ms", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let pipe = p.as_mut().ok().and_then(|p| p.stdin.take());
    if let Some(p) = &pipe {
        // little is kept waiting, and what does not fit is left out: sound must not fall behind the picture
        // SAFETY: plain calls on an open pipe.
        unsafe {
            libc::fcntl(p.as_raw_fd(), libc::F_SETPIPE_SZ, 16384);
            libc::fcntl(p.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK);
        }
    }
    let mut b = vec![];
    while let Some(h) = number::<12>(&mut s) {
        let n = word(&h[8..]) as usize;
        if n > 1 << 20 {
            break;
        }
        b.resize(n, 0);
        if s.read_exact(&mut b).is_err() {
            break;
        }
        if let Some(mut p) = pipe.as_ref()
            && h[0] >> 6 & 1 == 0
        {
            // parts this small are written whole or not at all
            for c in b.chunks(3840) {
                let _ = p.write(c);
            }
        }
    }
    drop(pipe);
    if let Ok(p) = &mut p {
        let _ = p.kill();
        let _ = p.wait();
    }
    Some(())
}

/// What the phone tells besides pictures and sound
fn listen(mut s: TcpStream, tell: &Sender<Event>, wake: &Wake) -> Option<()> {
    loop {
        match number::<1>(&mut s)?[0] {
            0 => {
                let n = word(&number::<4>(&mut s)?) as usize;
                if n > 1 << 20 {
                    return None;
                }
                let mut b = vec![0; n];
                s.read_exact(&mut b).ok()?;
                let _ = tell.send(Event::Copied(String::from_utf8_lossy(&b).into_owned()));
                wake.now();
            }
            1 => drop(number::<8>(&mut s)?),
            2 => {
                number::<2>(&mut s)?;
                let n = word(&number::<2>(&mut s)?) as usize;
                s.read_exact(&mut vec![0; n]).ok()?;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages() {
        // as in scrcpy's own test of a touch
        let m = touch(0, (100, 200), (1080, 1920));
        assert_eq!(m, [2, 0, 255, 255, 255, 255, 255, 255, 255, 254, 0, 0, 0, 100, 0, 0, 0, 200, 4, 56, 7, 128, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(touch(1, (1, 1), (2, 2)).len(), 32);
    }
}
