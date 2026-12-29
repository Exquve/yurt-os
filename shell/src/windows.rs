//! The list of open windows, from the window manager.
use crate::shell::Shell;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::client::{Connection, Proxy, QueueHandle, backend::ObjectData, event_created_child},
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
}

pub struct Windows;

impl Dispatch2<ZwlrForeignToplevelManagerV1, Shell> for Windows {
    fn event(&self, s: &mut Shell, _: &ZwlrForeignToplevelManagerV1, e: manager::Event, _: &Connection, _: &QueueHandle<Shell>) {
        if let manager::Event::Toplevel { toplevel } = e {
            s.windows.push(Window { handle: toplevel, app: String::new(), active: false });
        }
    }
    fn event_created_child(opcode: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        struct Child;
        impl Child {
            event_created_child!(Shell, ZwlrForeignToplevelManagerV1, [manager::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, Windows)]);
        }
        Child::event_created_child(opcode, qh)
    }
}

impl Dispatch2<ZwlrForeignToplevelHandleV1, Shell> for Windows {
    fn event(&self, s: &mut Shell, h: &ZwlrForeignToplevelHandleV1, e: handle::Event, _: &Connection, _: &QueueHandle<Shell>) {
        let Some(i) = s.windows.iter().position(|w| w.handle.id() == h.id()) else { return };
        match e {
            handle::Event::AppId { app_id } => s.windows[i].app = app_id,
            handle::Event::State { state } => {
                let on = |v: handle::State| state.as_chunks::<4>().0.iter().any(|c| u32::from_ne_bytes(*c) == v as u32);
                s.windows[i].active = on(handle::State::Activated) && !on(handle::State::Minimized);
            }
            handle::Event::Done => s.windows_changed(),
            handle::Event::Closed => {
                s.windows.remove(i);
                h.destroy();
                s.windows_changed();
            }
            _ => {}
        }
    }
}
