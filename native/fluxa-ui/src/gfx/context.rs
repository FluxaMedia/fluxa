use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use fluxa_input::{Event, Modifiers};
use fluxa_scene::{ColorImage, TextureHandle, TextureId, TextureManager, TextureOptions, TexturesDelta};

use super::{Id, Pos2, Rect, Vec2};

const IDLE_STEP: f32 = 1.0 / 60.0;
const MAX_STEP: f32 = 0.1;

type Value = Box<dyn Any + Send + Sync>;

#[derive(Default)]
pub struct Data(HashMap<(Id, TypeId), Value>);

impl Data {
    pub fn get_temp<T: 'static + Clone>(&self, id: Id) -> Option<T> {
        self.0
            .get(&(id, TypeId::of::<T>()))
            .and_then(|value| value.downcast_ref::<T>())
            .cloned()
    }

    pub fn insert_temp<T: 'static + Any + Clone + Send + Sync>(&mut self, id: Id, value: T) {
        self.0.insert((id, TypeId::of::<T>()), Box::new(value));
    }

    pub fn remove<T: 'static>(&mut self, id: Id) {
        self.0.remove(&(id, TypeId::of::<T>()));
    }

    pub fn remove_temp<T: 'static>(&mut self, id: Id) -> Option<T> {
        self.0
            .remove(&(id, TypeId::of::<T>()))
            .and_then(|value| value.downcast::<T>().ok())
            .map(|value| *value)
    }

    pub fn get_temp_mut_or_default<T: 'static + Any + Clone + Send + Sync + Default>(
        &mut self,
        id: Id,
    ) -> &mut T {
        self.0
            .entry((id, TypeId::of::<T>()))
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut::<T>()
            .expect("entry is keyed by its type")
    }
}

pub struct FrameInput {
    pub time: f64,
    pub screen: Vec2,
    pub pixels_per_point: f32,
    pub max_texture_side: usize,
    pub modifiers: Modifiers,
    pub events: Vec<Event>,
}

impl Default for FrameInput {
    fn default() -> Self {
        Self {
            time: 0.0,
            screen: Vec2::new(10_000.0, 10_000.0),
            pixels_per_point: 1.0,
            max_texture_side: 2048,
            modifiers: Modifiers::NONE,
            events: Vec::new(),
        }
    }
}

pub struct FrameEnd {
    pub repaint_after: Duration,
    pub textures: TexturesDelta,
}

#[derive(Clone, Copy)]
pub struct InputState {
    time: f64,
    stable_dt: f32,
    moved_at: f64,
    screen: Vec2,
    pixels_per_point: f32,
    pub max_texture_side: usize,
    modifiers: Modifiers,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            time: 0.0,
            stable_dt: IDLE_STEP,
            moved_at: f64::NEG_INFINITY,
            screen: Vec2::new(10_000.0, 10_000.0),
            pixels_per_point: 1.0,
            max_texture_side: 2048,
            modifiers: Modifiers::NONE,
        }
    }
}

impl InputState {
    pub fn time(&self) -> f64 {
        self.time
    }

    pub fn stable_dt(&self) -> f32 {
        self.stable_dt
    }

    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    pub fn time_since_pointer_moved(&self) -> f32 {
        (self.time - self.moved_at) as f32
    }
}

#[derive(Default)]
struct Inner {
    data: Data,
    input: InputState,
    repaint: Option<Duration>,
    continuous: bool,
    frame: u64,
}

#[derive(Clone, Default)]
pub struct Context {
    inner: Arc<Mutex<Inner>>,
    textures: TextureManager,
}

impl Context {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn begin_frame(&self, frame: FrameInput) {
        let mut inner = self.lock();
        inner.frame += 1;
        let continuous = inner.continuous;
        let input = &mut inner.input;
        input.stable_dt = if continuous {
            ((frame.time - input.time) as f32).clamp(0.0, MAX_STEP)
        } else {
            IDLE_STEP
        };
        input.time = frame.time;
        input.screen = frame.screen;
        input.pixels_per_point = frame.pixels_per_point;
        input.max_texture_side = frame.max_texture_side;
        input.modifiers = frame.modifiers;
        if frame.events.iter().any(|event| {
            matches!(
                event,
                Event::PointerMoved(_) | Event::PointerButton { .. } | Event::Wheel { .. }
            )
        }) {
            input.moved_at = frame.time;
        }
        if !frame.events.is_empty() {
            inner.repaint = Some(Duration::ZERO);
        }
    }

    pub fn end_frame(&self) -> FrameEnd {
        let mut inner = self.lock();
        let repaint_after = inner.repaint.take().unwrap_or(Duration::MAX);
        inner.continuous = repaint_after.is_zero();
        FrameEnd {
            repaint_after,
            textures: self.textures.take_delta(),
        }
    }

    pub fn run<R>(&self, frame: FrameInput, run: impl FnOnce(&Context) -> R) -> (R, FrameEnd) {
        self.begin_frame(frame);
        let result = run(self);
        (result, self.end_frame())
    }

    pub fn data<R>(&self, reader: impl FnOnce(&Data) -> R) -> R {
        reader(&self.lock().data)
    }

    pub fn data_mut<R>(&self, writer: impl FnOnce(&mut Data) -> R) -> R {
        writer(&mut self.lock().data)
    }

    pub fn input<R>(&self, reader: impl FnOnce(&InputState) -> R) -> R {
        let input = self.lock().input;
        reader(&input)
    }

    pub fn pixels_per_point(&self) -> f32 {
        self.lock().input.pixels_per_point
    }

    pub fn content_rect(&self) -> Rect {
        super::rect_at(Pos2::ZERO, self.lock().input.screen)
    }

    pub fn request_repaint(&self) {
        self.request_repaint_after(Duration::ZERO);
    }

    pub fn request_repaint_after(&self, duration: Duration) {
        crate::util::capture::mark_strict();
        let mut inner = self.lock();
        inner.repaint = Some(inner.repaint.map_or(duration, |due| due.min(duration)));
    }

    pub fn cumulative_frame_nr(&self) -> u64 {
        self.lock().frame
    }

    pub fn load_texture(
        &self,
        image: impl Into<Arc<ColorImage>>,
        options: TextureOptions,
    ) -> TextureHandle {
        self.textures.load(image, options)
    }

    pub fn texture_size(&self, texture: TextureId) -> Option<[usize; 2]> {
        self.textures.size(texture)
    }
}
