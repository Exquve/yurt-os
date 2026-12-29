//! The list of open windows, from the window manager.
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::client::{Connection, Dispatch, Proxy, QueueHandle, backend::ObjectData},
};
use std::sync::Arc;
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1},
};

pub struct Window {
    pub handle: ZwlrForeignToplevelHandleV1,
    pub app: String,
    pub active: bool,
    pub minimised: bool,
    pub full: bool,
}

pub struct Windows;

pub trait HasWindows: Sized + 'static {
    fn windows(&mut self) -> &mut Vec<Window>;
    fn windows_changed(&mut self);
}

impl<S: HasWindows> Dispatch2<ZwlrForeignToplevelManagerV1, S> for Windows
where
    S: Dispatch<ZwlrForeignToplevelHandleV1, Windows>,
{
    fn event(&self, s: &mut S, _: &ZwlrForeignToplevelManagerV1, e: manager::Event, _: &Connection, _: &QueueHandle<S>) {
        if let manager::Event::Toplevel { toplevel } = e {
            s.windows().push(Window { handle: toplevel, app: String::new(), active: false, minimised: false, full: false });
        }
    }
    fn event_created_child(opcode: u16, qh: &QueueHandle<S>) -> Arc<dyn ObjectData> {
        assert_eq!(opcode, manager::EVT_TOPLEVEL_OPCODE);
        qh.make_data::<ZwlrForeignToplevelHandleV1, _>(Windows)
    }
}

impl<S: HasWindows> Dispatch2<ZwlrForeignToplevelHandleV1, S> for Windows {
    fn event(&self, s: &mut S, h: &ZwlrForeignToplevelHandleV1, e: handle::Event, _: &Connection, _: &QueueHandle<S>) {
        let Some(i) = s.windows().iter().position(|w| w.handle.id() == h.id()) else { return };
        match e {
            handle::Event::AppId { app_id } => s.windows()[i].app = crate::apps::of_window(&app_id),
            handle::Event::State { state } => {
                let on = |v: handle::State| state.as_chunks::<4>().0.iter().any(|c| u32::from_ne_bytes(*c) == v as u32);
                s.windows()[i].full = on(handle::State::Fullscreen);
                s.windows()[i].minimised = on(handle::State::Minimized);
                s.windows()[i].active = on(handle::State::Activated) && !on(handle::State::Minimized);
            }
            handle::Event::Done => s.windows_changed(),
            handle::Event::Closed => {
                s.windows().remove(i);
                h.destroy();
                s.windows_changed();
            }
            _ => {}
        }
    }
}
