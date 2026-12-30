use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::{TextureKey, external};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureId {
    Managed(u64),
    User(u64),
}

impl TextureId {
    pub fn key(self) -> TextureKey {
        match self {
            Self::Managed(id) => external(true, id),
            Self::User(id) => external(false, id),
        }
    }

    pub fn from_key(key: TextureKey) -> Self {
        let id = key & !crate::EXTERNAL;
        if id & 1 == 0 {
            Self::Managed(id >> 1)
        } else {
            Self::User(id >> 1)
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ColorImage {
    pub size: [usize; 2],
    pub pixels: Vec<[u8; 4]>,
}

impl std::fmt::Debug for ColorImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColorImage").field("size", &self.size).finish()
    }
}

impl ColorImage {
    pub fn new(size: [usize; 2], pixels: Vec<[u8; 4]>) -> Self {
        assert_eq!(size[0] * size[1], pixels.len());
        Self { size, pixels }
    }

    pub fn from_rgba_premultiplied(size: [usize; 2], rgba: &[u8]) -> Self {
        Self::new(size, rgba.as_chunks::<4>().0.to_vec())
    }

    pub fn from_rgba_unmultiplied(size: [usize; 2], rgba: &[u8]) -> Self {
        let scale = |channel: u8, alpha: u8| ((channel as u16 * alpha as u16 + 127) / 255) as u8;
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, a]| [scale(r, a), scale(g, a), scale(b, a), a])
            .collect();
        Self::new(size, pixels)
    }

    pub fn from_rgb(size: [usize; 2], rgb: &[u8]) -> Self {
        let pixels = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| [r, g, b, 255])
            .collect();
        Self::new(size, pixels)
    }

    pub fn width(&self) -> usize {
        self.size[0]
    }

    pub fn height(&self) -> usize {
        self.size[1]
    }

    pub fn as_raw(&self) -> &[u8] {
        self.pixels.as_flattened()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureOptions {
    pub mipmaps: bool,
}

impl TextureOptions {
    pub const LINEAR: Self = Self { mipmaps: false };
    pub const MIPMAPPED: Self = Self { mipmaps: true };
}

#[derive(Debug)]
pub struct Upload {
    pub image: Arc<ColorImage>,
    pub options: TextureOptions,
}

#[derive(Debug, Default)]
pub struct TexturesDelta {
    pub set: Vec<(TextureId, Upload)>,
    pub free: Vec<TextureId>,
}

#[derive(Default)]
struct State {
    next: u64,
    live: HashMap<u64, (usize, [usize; 2])>,
    delta: TexturesDelta,
}

#[derive(Clone, Default)]
pub struct TextureManager(Arc<Mutex<State>>);

impl TextureManager {
    pub fn load(&self, image: impl Into<Arc<ColorImage>>, options: TextureOptions) -> TextureHandle {
        let image = image.into();
        let mut state = self.0.lock().unwrap();
        let id = state.next;
        state.next += 1;
        state.live.insert(id, (1, image.size));
        state
            .delta
            .set
            .push((TextureId::Managed(id), Upload { image, options }));
        drop(state);
        TextureHandle {
            manager: self.clone(),
            id,
        }
    }

    pub fn size(&self, id: TextureId) -> Option<[usize; 2]> {
        let TextureId::Managed(id) = id else {
            return None;
        };
        self.0.lock().unwrap().live.get(&id).map(|(_, size)| *size)
    }

    pub fn take_delta(&self) -> TexturesDelta {
        std::mem::take(&mut self.0.lock().unwrap().delta)
    }
}

pub struct TextureHandle {
    manager: TextureManager,
    id: u64,
}

impl TextureHandle {
    pub fn id(&self) -> TextureId {
        TextureId::Managed(self.id)
    }

    pub fn size(&self) -> [usize; 2] {
        self.manager.size(self.id()).unwrap_or_default()
    }

    pub fn set(&mut self, image: impl Into<Arc<ColorImage>>, options: TextureOptions) {
        let image = image.into();
        let mut state = self.manager.0.lock().unwrap();
        if let Some(entry) = state.live.get_mut(&self.id) {
            entry.1 = image.size;
        }
        let id = self.id();
        state.delta.set.retain(|(queued, _)| *queued != id);
        state.delta.set.push((id, Upload { image, options }));
    }
}

impl Clone for TextureHandle {
    fn clone(&self) -> Self {
        if let Some(entry) = self.manager.0.lock().unwrap().live.get_mut(&self.id) {
            entry.0 += 1;
        }
        Self {
            manager: self.manager.clone(),
            id: self.id,
        }
    }
}

impl Drop for TextureHandle {
    fn drop(&mut self) {
        let id = self.id();
        let Ok(mut state) = self.manager.0.lock() else {
            return;
        };
        let Some(entry) = state.live.get_mut(&self.id) else {
            return;
        };
        entry.0 -= 1;
        if entry.0 == 0 {
            state.live.remove(&self.id);
            state.delta.set.retain(|(queued, _)| *queued != id);
            state.delta.free.push(id);
        }
    }
}
