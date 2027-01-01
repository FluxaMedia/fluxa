use std::sync::Arc;

use fluxa_scene::{Border, Fill, Picture, Primitive, Rgba};
use fluxa_text::{Align, Shaped, Style as TextStyle};

use crate::gfx::{Color32, Pos2, Rect, TextureId, Vec2};
use crate::screens::home::{ArtworkPriority, HomeAssets};
use crate::skin::{SharedShaper, rgba, scene_rect, texture_key};

pub(crate) struct Label(Arc<Shaped>);

impl Label {
    pub(crate) fn size(&self) -> Vec2 {
        Vec2::new(self.0.width, self.0.height)
    }
}

pub(crate) struct Canvas<'a> {
    pub(crate) context: &'a crate::gfx::Context,
    shaper: &'a SharedShaper,
    scale: f32,
    pub(crate) parts: Vec<Primitive>,
}

impl<'a> Canvas<'a> {
    pub(crate) fn new(context: &'a crate::gfx::Context, shaper: &'a SharedShaper, scale: f32) -> Self {
        Self {
            context,
            shaper,
            scale,
            parts: Vec::new(),
        }
    }

    fn quad(&mut self, rect: Rect, radii: [f32; 4], fill: Fill, border: Option<Border>, picture: Option<Picture>) {
        self.parts.push(Primitive::Quad {
            rect: scene_rect(rect),
            radii,
            fill,
            border,
            picture,
            backdrop: 0.0,
        });
    }

    pub(crate) fn fill(&mut self, rect: Rect, radius: f32, color: Color32) {
        self.quad(rect, [radius; 4], Fill::Solid(rgba(color)), None, None);
    }

    pub(crate) fn fill_corners(&mut self, rect: Rect, radii: [f32; 4], color: Color32) {
        self.quad(rect, radii, Fill::Solid(rgba(color)), None, None);
    }

    pub(crate) fn stroke(&mut self, rect: Rect, radii: [f32; 4], width: f32, color: Color32) {
        let border = Border {
            width,
            color: rgba(color),
        };
        self.quad(rect, radii, Fill::NONE, Some(border), None);
    }

    pub(crate) fn circle(&mut self, center: Pos2, radius: f32, color: Color32) {
        let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
        self.fill(rect, radius, color);
    }

    pub(crate) fn ring(&mut self, center: Pos2, radius: f32, width: f32, color: Color32) {
        let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
        self.stroke(rect, [radius; 4], width, color);
    }

    pub(crate) fn gradient(&mut self, rect: Rect, radius: f32, angle: f32, stops: &[(f32, Color32)]) {
        let stops: Vec<(f32, Rgba)> = stops.iter().map(|(at, color)| (*at, rgba(*color))).collect();
        self.quad(rect, [radius; 4], Fill::linear(&stops, angle), None, None);
    }

    pub(crate) fn image(&mut self, texture: TextureId, rect: Rect, tint: Color32) {
        let picture = Picture {
            texture: texture_key(texture),
            uv: fluxa_scene::Rect::new(0.0, 0.0, 1.0, 1.0),
        };
        self.quad(rect, [0.0; 4], Fill::Solid(rgba(tint)), None, Some(picture));
    }

    pub(crate) fn frosted(&mut self, texture: TextureId, art: Rect, body: Rect, radii: [f32; 4]) {
        let picture = Picture {
            texture: texture_key(texture),
            uv: fluxa_scene::Rect::new(
                (body.left() - art.left()) / art.width(),
                (body.top() - art.top()) / art.height(),
                body.width() / art.width(),
                body.height() / art.height(),
            ),
        };
        self.quad(body, radii, Fill::Solid(rgba(Color32::WHITE)), None, Some(picture));
    }

    pub(crate) fn icon(&mut self, assets: &impl HomeAssets, name: &str, rect: Rect, tint: Color32) {
        if let Some(texture) = assets.icon(name) {
            self.image(texture, rect, tint);
        }
    }

    pub(crate) fn artwork(
        &mut self,
        assets: &mut impl HomeAssets,
        url: &str,
        bounds: Vec2,
        center: Pos2,
    ) -> bool {
        let target = crate::artwork_target_size(bounds, self.scale);
        let Some(texture) = assets.texture_for(Some(url), target, ArtworkPriority::Visible) else {
            return false;
        };
        let size = assets.texture_size(Some(url)).unwrap_or(target);
        let dest = crate::widgets::kit::fit_inside(Rect::from_center_size(center, bounds), size);
        self.image(texture, dest, Color32::WHITE);
        true
    }

    fn shape(&self, text: &str, size: f32, weight: f32, max_width: Option<f32>) -> Label {
        let style = TextStyle {
            size,
            weight,
            line_height: None,
            italic: false,
            tracking: 0.0,
            family: None,
            align: Align::Start,
            lines: 1,
        };
        let shaped = self
            .shaper
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .shape(text, style, max_width);
        Label(shaped)
    }

    pub(crate) fn bold(&self, text: &str, size: f32) -> Label {
        self.shape(text, size, 700.0, None)
    }

    pub(crate) fn bold_within(&self, text: &str, size: f32, width: f32) -> Label {
        self.shape(text, size, 700.0, Some(width))
    }

    pub(crate) fn regular(&self, text: &str, size: f32) -> Label {
        self.shape(text, size, 400.0, None)
    }

    pub(crate) fn text(&mut self, label: &Label, pos: Pos2, color: Color32) {
        self.parts.push(Primitive::Text {
            origin: [pos.x, pos.y],
            shaped: label.0.clone(),
            color: rgba(color),
            scale: 1.0,
        });
    }

    pub(crate) fn centered(&mut self, label: &Label, center: Pos2, color: Color32) {
        self.text(label, center - label.size() * 0.5, color);
    }

    pub(crate) fn turned(&mut self, pivot: Pos2, angle: f32, draw: impl FnOnce(&mut Self)) {
        let start = self.parts.len();
        draw(self);
        let turned: Vec<_> = self
            .parts
            .drain(start..)
            .map(|part| part.turned([pivot.x, pivot.y], angle))
            .collect();
        self.parts.extend(turned);
    }
}
