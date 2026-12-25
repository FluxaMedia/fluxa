use super::*;

pub(super) type PaintKey = (
    bool,
    u64,
    u32,
    Style,
    u8,
    Option<(u8, u64)>,
    u32,
    u64,
    (u64, [Option<Color32>; 3], u64),
);

pub(super) struct Painted {
    pub(super) key: PaintKey,
    pub(super) order: i32,
    pub(super) rect: Rect,
    pub(super) clip: Rect,
    pub(super) rounded: Option<Shared<[Rounded]>>,
    pub(super) parts: Vec<(u32, Node)>,
    pub(super) frame: u64,
}

impl Painted {
    pub(super) fn relayered(&mut self, order: i32) {
        for (_, node) in &mut self.parts {
            node.layer += order - self.order;
        }
        self.order = order;
    }

    pub(super) fn moved(&self, rect: Rect, clip: Rect, rounded: Option<&Shared<[Rounded]>>) -> Option<Vec<(u32, Node)>> {
        let grown = rect.size() - self.rect.size();
        if grown.x.abs() > 0.01 || grown.y.abs() > 0.01 {
            return None;
        }
        let by = rect.min - self.rect.min;
        let was_clip = scene_rect(self.clip);
        let was_inside = scene_rect(self.clip.intersect(self.rect));
        let own = |shape: &Rounded| {
            shape.rect == scene_rect(self.rect)
        };
        self.parts
            .iter()
            .map(|(slot, node)| {
                let clip = if node.clip == was_clip {
                    scene_rect(clip)
                } else if node.clip == was_inside {
                    scene_rect(clip.intersect(rect))
                } else {
                    return None;
                };
                let rounded = match node.rounded.as_deref() {
                    shapes if shapes == self.rounded.as_deref() => rounded.cloned(),
                    Some([outer @ .., last])
                        if own(last) && outer == self.rounded.as_deref().unwrap_or_default() =>
                    {
                        let mut shapes = rounded.map_or_else(Vec::new, |shapes| shapes.to_vec());
                        shapes.push(Rounded {
                            rect: scene_rect(rect),
                            radii: last.radii,
                        });
                        Some(Shared::from(shapes))
                    }
                    _ => return None,
                };
                Some((
                    *slot,
                    Node {
                        layer: node.layer,
                        clip,
                        rounded,
                        primitive: translated(&node.primitive, by),
                    },
                ))
            })
            .collect()
    }
}

fn translated(primitive: &Primitive, by: Vec2) -> Primitive {
    let mut moved = primitive.clone();
    match &mut moved {
        Primitive::Quad { rect, .. } | Primitive::Shadow { rect, .. } | Primitive::Hole { rect, .. } => {
            rect.x += by.x;
            rect.y += by.y;
        }
        Primitive::Text { origin, .. } => {
            origin[0] += by.x;
            origin[1] += by.y;
        }
        Primitive::Turned { pivot, inner, .. } => {
            pivot[0] += by.x;
            pivot[1] += by.y;
            **inner = translated(inner, by);
        }
    }
    moved
}

pub(super) fn forget(widget: &Widget) {
    widget.painted.take();
    for child in &widget.children {
        forget(child);
    }
}
