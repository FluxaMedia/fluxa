use super::*;

pub(super) static LIQUID_GLASS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_liquid_glass(enabled: bool) {
    LIQUID_GLASS.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageFit {
    Cover,
    Contain,
}

#[derive(Clone, Debug)]
pub struct ImageHole {
    pub url: String,
    pub radius: f32,
    pub fit: ImageFit,
    pub anchor: [f32; 2],
}

pub const DOM_TRAILER: crate::gfx::TextureId = crate::gfx::TextureId::User(u64::MAX);

#[derive(Clone, Debug)]
pub struct VideoHole;

#[derive(Clone, Copy, Debug)]
pub struct Glass {
    pub radius: f32,
    pub tint: Color32,
    pub refraction: f32,
    pub bevel: f32,
    pub rim: f32,
    pub frost: f32,
}
