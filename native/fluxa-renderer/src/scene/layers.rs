use super::backdrop::{Blur, shape};
use fluxa_scene::{Batch, Effect, Filter, joined};

pub(super) const DEEPEST: usize = 4;

pub(super) enum Step {
    Draw(usize),
    Frost(usize),
    Open(usize),
    Close(usize),
}

pub(super) struct Group {
    pub blur: Blur,
    pub shadow: bool,
    pub depth: usize,
    pub region: [u32; 4],
    bounds: [f32; 4],
    effect: Effect,
}

pub(super) struct Plan {
    pub steps: Vec<Step>,
    pub groups: Vec<Group>,
    pub frosts: Vec<Blur>,
}

impl Plan {
    pub fn depth(&self) -> usize {
        self.groups
            .iter()
            .map(|group| group.depth + 1)
            .max()
            .unwrap_or(0)
    }

    pub fn of(batches: &[Batch], size: [u32; 2], srgb: bool) -> Self {
        let mut plan = Self {
            steps: Vec::new(),
            groups: Vec::new(),
            frosts: Vec::new(),
        };
        let mut open: Vec<usize> = Vec::new();
        for (index, batch) in batches.iter().enumerate() {
            let path = batch.layers.as_deref().unwrap_or_default();
            let path = &path[..path.len().min(DEEPEST)];
            let shared = open
                .iter()
                .zip(path)
                .take_while(|(group, effect)| plan.groups[**group].effect == **effect)
                .count();
            plan.close(&mut open, shared, size);
            for &effect in &path[shared..] {
                let group = Group::new(effect, open.len(), srgb);
                open.push(plan.groups.len());
                plan.steps.push(Step::Open(plan.groups.len()));
                plan.groups.push(group);
            }
            if let Some(&inner) = open.last() {
                let group = &mut plan.groups[inner];
                group.bounds = joined(group.bounds, batch.bounds);
            }
            if let Some(backdrop) = batch.backdrop {
                plan.steps.push(Step::Frost(plan.frosts.len()));
                plan.frosts.push(Blur {
                    region: backdrop.region,
                    radius: backdrop.radius,
                    shift: [0.0; 2],
                    color: [0.0; 4],
                });
            }
            plan.steps.push(Step::Draw(index));
        }
        plan.close(&mut open, 0, size);
        plan
    }

    fn close(&mut self, open: &mut Vec<usize>, keep: usize, size: [u32; 2]) {
        while open.len() > keep {
            let Some(index) = open.pop() else {
                return;
            };
            self.steps.push(Step::Close(index));
            let group = &mut self.groups[index];
            let drawn = group.settle(size);
            if let Some(&outer) = open.last() {
                let outer = &mut self.groups[outer];
                outer.bounds = joined(outer.bounds, drawn);
            }
        }
    }
}

impl Group {
    fn new(effect: Effect, depth: usize, srgb: bool) -> Self {
        let (radius, shift, color, shadow) = match effect.filter {
            Filter::Blur(blur) => (blur, [0.0; 2], [0.0; 4], false),
            Filter::Shadow {
                offset,
                blur,
                color,
            } => (blur * 0.5, offset, premultiplied(color.0, srgb), true),
        };
        Self {
            blur: Blur {
                region: [0.0; 4],
                radius,
                shift,
                color,
            },
            shadow,
            depth,
            region: [0, 0, 1, 1],
            bounds: [0.0; 4],
            effect,
        }
    }

    fn settle(&mut self, size: [u32; 2]) -> [f32; 4] {
        let [x0, y0, x1, y1] = self.bounds;
        let [dx, dy] = self.blur.shift;
        let cast = joined(self.bounds, [x0 + dx, y0 + dy, x1 + dx, y1 + dy]);
        self.blur.region = cast;
        let reach = if self.blur.radius > 0.0 {
            shape(self.blur.radius).2
        } else {
            1.0
        };
        let out = [
            (cast[0] - reach).max(0.0),
            (cast[1] - reach).max(0.0),
            (cast[2] + reach).min(size[0] as f32),
            (cast[3] + reach).min(size[1] as f32),
        ];
        let left = (out[0] as u32).min(size[0].saturating_sub(1));
        let top = (out[1] as u32).min(size[1].saturating_sub(1));
        self.region = [
            left,
            top,
            (out[2].ceil() as u32).saturating_sub(left).max(1),
            (out[3].ceil() as u32).saturating_sub(top).max(1),
        ];
        out
    }
}

fn premultiplied(color: [u8; 4], srgb: bool) -> [f32; 4] {
    let [r, g, b, a] = color.map(|channel| f32::from(channel) / 255.0);
    let linear = |channel: f32| {
        if !srgb {
            channel
        } else if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    [linear(r) * a, linear(g) * a, linear(b) * a, a]
}
