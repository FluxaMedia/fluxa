use std::ffi::c_void;
use std::ptr::NonNull;

use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
    wp_color_manager_v1::{self, TransferFunction, WpColorManagerV1},
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};

#[derive(Default)]
struct Preferred {
    ready: Option<bool>,
    described: bool,
    transfer: Option<TransferFunction>,
    peak: u32,
    reference: u32,
}

impl Preferred {
    fn is_hdr(&self) -> bool {
        matches!(
            self.transfer,
            Some(TransferFunction::St2084Pq | TransferFunction::Hlg)
        ) || self.peak > self.reference
    }
}

pub fn watch(display: NonNull<c_void>, surface: NonNull<c_void>) {
    let display = display.as_ptr() as usize;
    let surface = surface.as_ptr() as usize;
    fluxa_host::hdr::set_display_probe(move || {
        // Both pointers belong to the winit window, which outlives the host that probes it.
        let hdr = unsafe { query(display as *mut _, surface as *mut _) };
        eprintln!("[fluxa-desktop] compositor reports HDR screen: {hdr:?}");
        hdr
    });
}

unsafe fn query(display: *mut c_void, surface: *mut c_void) -> Option<bool> {
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
    let surface = WlSurface::from_id(&connection, id).ok()?;
    let (globals, mut queue) = registry_queue_init::<Preferred>(&connection).ok()?;
    let handle = queue.handle();
    let manager: WpColorManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let feedback = manager.get_surface_feedback(&surface, &handle, ());
    let description = feedback.get_preferred(&handle, ());
    let preferred = describe(&mut queue, &description);
    description.destroy();
    feedback.destroy();
    manager.destroy();
    let _ = connection.flush();
    preferred.map(|preferred| preferred.is_hdr())
}

fn describe(
    queue: &mut EventQueue<Preferred>,
    description: &WpImageDescriptionV1,
) -> Option<Preferred> {
    let mut preferred = Preferred::default();
    queue.roundtrip(&mut preferred).ok()?;
    if preferred.ready != Some(true) {
        return None;
    }
    description.get_information(&queue.handle(), ());
    queue.roundtrip(&mut preferred).ok()?;
    preferred.described.then_some(preferred)
}

impl Dispatch<WpImageDescriptionV1, ()> for Preferred {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_v1::Event::Ready { .. } => state.ready = Some(true),
            wp_image_description_v1::Event::Failed { .. } => state.ready = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Preferred {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_info_v1::Event::TfNamed {
                tf: WEnum::Value(tf),
            } => state.transfer = Some(tf),
            wp_image_description_info_v1::Event::Luminances {
                max_lum,
                reference_lum,
                ..
            } => {
                state.peak = max_lum;
                state.reference = reference_lum;
            }
            wp_image_description_info_v1::Event::Done => state.described = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Preferred {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Preferred: ignore WpColorManagerV1);
delegate_noop!(Preferred: ignore WpColorManagementSurfaceFeedbackV1);

#[cfg(test)]
mod tests {
    use super::*;

    fn preferred(transfer: TransferFunction, peak: u32, reference: u32) -> Preferred {
        Preferred {
            transfer: Some(transfer),
            peak,
            reference,
            ..Preferred::default()
        }
    }

    #[test]
    fn sdr_screen_is_not_hdr() {
        assert!(!preferred(TransferFunction::Gamma22, 80, 80).is_hdr());
    }

    #[test]
    fn headroom_above_reference_white_is_hdr() {
        assert!(preferred(TransferFunction::Gamma22, 1000, 203).is_hdr());
    }

    #[test]
    fn pq_screen_is_hdr() {
        assert!(preferred(TransferFunction::St2084Pq, 10000, 203).is_hdr());
    }
}
