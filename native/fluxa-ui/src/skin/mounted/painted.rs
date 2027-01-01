use super::*;

pub(super) type PaintKey = (
    bool,
    u64,
    u32,
    Style,
    u8,
    Option<(u8, u64)>,
    u64,
    (u64, [Option<Color32>; 3], u64),
    u64,
);

pub(super) const OPEN: Rect = Rect {
    min: Pos2 { x: -1.0e6, y: -1.0e6 },
    max: Pos2 { x: 1.0e6, y: 1.0e6 },
};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Zoom {
    pub(super) scale: f32,
    pub(super) shift: Vec2,
}

impl Zoom {
    pub(super) const NONE: Self = Self {
        scale: 1.0,
        shift: Vec2::ZERO,
    };

    pub(super) fn is_none(self) -> bool {
        self == Self::NONE
    }

    pub(super) fn rect(self, rect: Rect) -> Rect {
        let at = |corner: Pos2| {
            Pos2::new(
                corner.x * self.scale + self.shift.x,
                corner.y * self.scale + self.shift.y,
            )
        };
        Rect::from_min_max(at(rect.min), at(rect.max))
    }

    pub(super) fn flight(from: Rect, to: Rect, progress: f32) -> Self {
        if progress >= 1.0 || to.width() <= 0.0 {
            return Self::NONE;
        }
        let start = from.width() / to.width();
        let scale = start + (1.0 - start) * progress;
        let corner = from.min + (to.min - from.min) * progress;
        Self {
            scale,
            shift: Vec2::new(corner.x - to.min.x * scale, corner.y - to.min.y * scale),
        }
    }

    pub(super) fn around(self, rect: Rect, scale: f32, [x, y, across, down]: [f32; 4]) -> Self {
        let center = rect.center();
        let slide = Vec2::new(x + across * rect.width(), y + down * rect.height());
        Self {
            scale: self.scale * scale,
            shift: Vec2::new(center.x, center.y) * ((1.0 - scale) * self.scale)
                + slide * self.scale
                + self.shift,
        }
    }

    pub(super) fn after(self, by: Vec2) -> Self {
        Self {
            scale: self.scale,
            shift: self.shift + by * self.scale,
        }
    }

    pub(super) fn primitive(self, primitive: &Primitive) -> Primitive {
        if self.is_none() {
            primitive.clone()
        } else {
            primitive.moved(self.scale, [self.shift.x, self.shift.y])
        }
    }

    pub(super) fn shapes(self, shapes: &[Rounded]) -> impl Iterator<Item = Rounded> {
        shapes.iter().map(move |shape| Rounded {
            rect: shape.rect.moved(self.scale, [self.shift.x, self.shift.y]),
            radii: shape.radii.map(|radius| radius * self.scale),
        })
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Pose {
    pub(super) rect: Rect,
    pub(super) zoom: Zoom,
    pub(super) fade: f32,
    pub(super) clip: Rect,
    pub(super) rounded: Option<Shared<[Rounded]>>,
}

pub(super) struct Painted {
    pub(super) key: PaintKey,
    pub(super) style: Style,
    pub(super) order: i32,
    pub(super) drawn_at: Rect,
    pub(super) pose: Pose,
    pub(super) parts: Vec<(u32, Node)>,
    pub(super) frame: u64,
}

impl Painted {
    pub(super) fn reposed(&mut self, pose: Pose, layer: i32, drawn: u64) -> Option<Vec<(u32, Node)>> {
        let untouched = self.pose == pose && self.order == layer && self.frame + 1 == drawn;
        self.pose = pose;
        self.relayered(layer);
        self.frame = drawn;
        (!untouched).then(|| self.posed())
    }

    fn relayered(&mut self, order: i32) {
        if self.order == order {
            return;
        }
        for (_, node) in &mut self.parts {
            node.layer += order - self.order;
        }
        self.order = order;
    }

    pub(super) fn fits(&self, rect: Rect) -> bool {
        let grown = rect.size() - self.drawn_at.size();
        grown.x.abs() <= 0.01 && grown.y.abs() <= 0.01
    }

    pub(super) fn posed(&self) -> Vec<(u32, Node)> {
        let pose = &self.pose;
        let zoom = pose.zoom.after(pose.rect.min - self.drawn_at.min);
        let open = scene_rect(OPEN);
        self.parts
            .iter()
            .map(|(slot, node)| {
                let clip = if node.clip == open {
                    pose.clip
                } else {
                    let own = Rect::from_min_size(
                        Pos2::new(node.clip.x, node.clip.y),
                        Vec2::new(node.clip.w, node.clip.h),
                    );
                    zoom.rect(own).intersect(pose.clip)
                };
                let rounded = match node.rounded.as_deref() {
                    None => pose.rounded.clone(),
                    Some(own) => {
                        let outer = pose.rounded.iter().flat_map(|shapes| shapes.iter().copied());
                        Some(outer.chain(zoom.shapes(own)).collect())
                    }
                };
                let node = Node {
                    layer: node.layer,
                    clip: scene_rect(clip),
                    rounded,
                    primitive: zoom.primitive(&node.primitive).faded(pose.fade),
                };
                (*slot, node)
            })
            .collect()
    }
}

pub(super) fn forget(widget: &Widget) {
    widget.painted.take();
    widget.kept.take();
    for child in &widget.children {
        forget(child);
    }
}
