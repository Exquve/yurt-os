//! Night light: the window manager is asked to show less blue.
use crate::shell::Shell;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::client::{Connection, QueueHandle, protocol::wl_output::WlOutput},
};
use std::{fs::File, io::Write, os::fd::{AsFd, FromRawFd}};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::{self as manager, ZwlrGammaControlManagerV1},
    zwlr_gamma_control_v1::{self as control, ZwlrGammaControlV1},
};

pub struct Night;

/// Three curves, red, green and blue, that keep black black.
pub fn curves(size: u32) -> Vec<u8> {
    let last = size.max(2) - 1;
    [1.0f32, 0.80, 0.56].iter().flat_map(|k| (0..size).flat_map(move |i| ((i as f32 / last as f32 * k * 65535.0) as u16).to_ne_bytes())).collect()
}

/// Colours return to normal when the control is destroyed.
pub fn start(m: &ZwlrGammaControlManagerV1, o: &WlOutput, qh: &QueueHandle<Shell>) -> ZwlrGammaControlV1 {
    m.get_gamma_control(o, qh, Night)
}

impl Dispatch2<ZwlrGammaControlManagerV1, Shell> for Night {
    fn event(&self, _: &mut Shell, _: &ZwlrGammaControlManagerV1, _: manager::Event, _: &Connection, _: &QueueHandle<Shell>) {}
}
impl Dispatch2<ZwlrGammaControlV1, Shell> for Night {
    fn event(&self, _: &mut Shell, c: &ZwlrGammaControlV1, e: control::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let control::Event::GammaSize { size } = e {
            // SAFETY: the name is a constant string; the number returned is a new file that only we own.
            let fd = unsafe { libc::memfd_create(c"yurt-night".as_ptr(), libc::MFD_CLOEXEC) };
            if fd >= 0 {
                let mut f = unsafe { File::from_raw_fd(fd) };
                use std::io::Seek;
                if f.write_all(&curves(size.min(65536))).is_ok() && f.rewind().is_ok() {
                    c.set_gamma(f.as_fd());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn warm_curves() {
        let c = super::curves(256);
        let at = |i: usize| u16::from_ne_bytes([c[i * 2], c[i * 2 + 1]]);
        assert_eq!((c.len(), at(0), at(255), at(256)), (1536, 0, 65535, 0));
        assert!(at(511) > at(767) && at(767) > 30000);
    }
}
