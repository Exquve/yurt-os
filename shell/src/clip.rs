//! Tells which app holds the copied text: it must stay awake, or pasting would wait for it.
use crate::shell::Shell;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::client::{Connection, QueueHandle, backend::ObjectData},
};
use std::sync::Arc;
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::{self as manager, ZwlrDataControlManagerV1},
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1},
};

pub struct Clip;

impl Dispatch2<ZwlrDataControlManagerV1, Shell> for Clip {
    fn event(&self, _: &mut Shell, _: &ZwlrDataControlManagerV1, _: manager::Event, _: &Connection, _: &QueueHandle<Shell>) {}
}
impl Dispatch2<ZwlrDataControlDeviceV1, Shell> for Clip {
    fn event(&self, s: &mut Shell, _: &ZwlrDataControlDeviceV1, e: device::Event, _: &Connection, _: &QueueHandle<Shell>) {
        match e {
            device::Event::Selection { id } => {
                // only the app in front can copy
                s.copied = id.as_ref().and_then(|_| s.windows.iter().find(|w| w.active)).map(|w| w.app.clone());
                id.iter().for_each(|o| o.destroy());
            }
            device::Event::PrimarySelection { id } => id.iter().for_each(|o| o.destroy()),
            _ => {}
        }
    }
    fn event_created_child(opcode: u16, qh: &QueueHandle<Shell>) -> Arc<dyn ObjectData> {
        assert_eq!(opcode, device::EVT_DATA_OFFER_OPCODE);
        qh.make_data::<ZwlrDataControlOfferV1, _>(Clip)
    }
}
impl Dispatch2<ZwlrDataControlOfferV1, Shell> for Clip {
    fn event(&self, _: &mut Shell, _: &ZwlrDataControlOfferV1, _: offer::Event, _: &Connection, _: &QueueHandle<Shell>) {}
}
