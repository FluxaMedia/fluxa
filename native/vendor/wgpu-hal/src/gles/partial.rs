use alloc::{collections::VecDeque, vec::Vec};
use core::sync::atomic::{AtomicU8, Ordering};

const BUFFER_AGE: khronos_egl::Int = 0x313D;
const DEPTH: usize = 4;

pub type Damage = Option<Vec<[u32; 4]>>;

type RectsFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    *mut core::ffi::c_void,
    *const khronos_egl::Int,
    khronos_egl::Int,
) -> khronos_egl::Boolean;

static SUPPORT: AtomicU8 = AtomicU8::new(0);

/// 0: changed areas only; 1: always the whole window; 2: changed areas are drawn, but the
/// system is not told which they are.
static MODE: AtomicU8 = AtomicU8::new(0);

pub fn set_mode(mode: u8) {
    MODE.store(mode, Ordering::Relaxed);
}

pub(super) fn whole_window() -> bool {
    MODE.load(Ordering::Relaxed) == 1
}

fn told() -> bool {
    MODE.load(Ordering::Relaxed) == 0
}

pub fn support() -> Option<bool> {
    match SUPPORT.load(Ordering::Relaxed) {
        0 => None,
        state => Some(state == 2),
    }
}

#[derive(Debug, Default)]
pub(super) struct History(VecDeque<Damage>);

impl History {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    fn repair(&mut self, age: i32, damage: Damage) -> Damage {
        let older = usize::try_from(age).ok().and_then(|age| age.checked_sub(1));
        let repair = older.filter(|older| *older <= self.0.len()).and_then(|older| {
            let mut rects = damage.clone()?;
            for past in self.0.iter().take(older) {
                rects.extend_from_slice(past.as_deref()?);
            }
            Some(rects).filter(|rects| !rects.is_empty())
        });
        self.0.push_front(damage);
        self.0.truncate(DEPTH);
        repair
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Extensions {
    age: bool,
    region: Option<RectsFn>,
    swap: Option<RectsFn>,
}

impl Extensions {
    pub(super) fn probe(egl: &super::egl::EglInstance, display: khronos_egl::Display) -> Self {
        let names = egl
            .query_string(Some(display), khronos_egl::EXTENSIONS)
            .map(|names| names.to_string_lossy().into_owned())
            .unwrap_or_default();
        let has = |wanted: &str| names.split_whitespace().any(|name| name == wanted);
        let load = |name: &str| {
            egl.get_proc_address(name).map(|address| unsafe {
                core::mem::transmute::<extern "system" fn(), RectsFn>(address)
            })
        };
        let partial = has("EGL_KHR_partial_update");
        let extensions = Self {
            age: partial || has("EGL_EXT_buffer_age"),
            region: partial.then(|| load("eglSetDamageRegionKHR")).flatten(),
            swap: if has("EGL_KHR_swap_buffers_with_damage") {
                load("eglSwapBuffersWithDamageKHR")
            } else if has("EGL_EXT_swap_buffers_with_damage") {
                load("eglSwapBuffersWithDamageEXT")
            } else {
                None
            },
        };
        SUPPORT.store(if extensions.age { 2 } else { 1 }, Ordering::Relaxed);
        extensions
    }

    pub(super) fn begin(
        &self,
        egl: &super::egl::EglInstance,
        display: khronos_egl::Display,
        surface: khronos_egl::Surface,
        history: &mut History,
        damage: Damage,
        height: u32,
    ) -> Damage {
        if !self.age {
            return None;
        }
        let age = egl
            .query_surface(display, surface, BUFFER_AGE)
            .unwrap_or(0);
        let repair = history.repair(age, damage)?;
        if let Some(region) = self.region.filter(|_| told()) {
            call(region, display, surface, &repair, height);
        }
        Some(repair)
    }

    pub(super) fn swap(
        &self,
        egl: &super::egl::EglInstance,
        display: khronos_egl::Display,
        surface: khronos_egl::Surface,
        repair: Option<&[[u32; 4]]>,
        height: u32,
    ) -> Result<(), khronos_egl::Error> {
        match (self.swap.filter(|_| told()), repair) {
            (Some(swap), Some(rects)) if call(swap, display, surface, rects, height) => Ok(()),
            _ => egl.swap_buffers(display, surface),
        }
    }
}

fn call(
    function: RectsFn,
    display: khronos_egl::Display,
    surface: khronos_egl::Surface,
    rects: &[[u32; 4]],
    height: u32,
) -> bool {
    let flipped: Vec<khronos_egl::Int> = rects
        .iter()
        .flat_map(|[x, y, w, h]| [*x, height.saturating_sub(y + h), *w, *h])
        .map(|value| value as khronos_egl::Int)
        .collect();
    let done = unsafe {
        function(
            display.as_ptr(),
            surface.as_ptr(),
            flipped.as_ptr(),
            rects.len() as khronos_egl::Int,
        )
    };
    done == khronos_egl::TRUE
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const A: [u32; 4] = [0, 0, 1, 1];
    const B: [u32; 4] = [2, 2, 1, 1];
    const C: [u32; 4] = [4, 4, 1, 1];

    #[test]
    fn older_buffers_repaint_what_they_missed() {
        let mut history = History::default();
        assert_eq!(history.repair(0, Some(vec![A])), None);
        assert_eq!(history.repair(1, Some(vec![B])), Some(vec![B]));
        assert_eq!(history.repair(3, Some(vec![C])), Some(vec![C, B, A]));
    }

    #[test]
    fn unknown_or_full_frames_repaint_everything() {
        let mut history = History::default();
        assert_eq!(history.repair(2, Some(vec![A])), None);
        history.repair(1, None);
        assert_eq!(history.repair(2, Some(vec![B])), None);
        assert_eq!(history.repair(2, Some(vec![C])), Some(vec![C, B]));
    }
}
