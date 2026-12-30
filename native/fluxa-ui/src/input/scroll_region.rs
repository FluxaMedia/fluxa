use crate::gfx::{Context, Id, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollId {
    Screen,
    Row(usize),
    Chips,
    Strip(&'static str),
    Pane(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollRegion {
    pub id: ScrollId,
    pub axis: ScrollAxis,
    pub rect: Rect,
    pub max: f32,
    pub lead: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Reveal {
    pub id: ScrollId,
    pub axis: ScrollAxis,
    pub view: Rect,
    pub target: Rect,
    pub max: f32,
    pub lead: Option<f32>,
}

impl Reveal {
    pub fn offset(&self, offset: f32, view: Rect, grow: f32) -> f32 {
        const PAD: f32 = 12.0;
        if let Some(lead) = self.lead {
            return (self.target.left() - self.view.left() - lead).clamp(0.0, self.max);
        }
        let (start, end, from, to) = match self.axis {
            ScrollAxis::Horizontal => (
                self.target.left(),
                self.target.right(),
                view.left(),
                view.right(),
            ),
            ScrollAxis::Vertical => (
                self.target.top(),
                self.target.bottom(),
                view.top(),
                view.bottom(),
            ),
        };
        let pad = PAD + grow;
        let shown = end + pad - to;
        if self.axis == ScrollAxis::Vertical && shown <= 0.0 {
            return 0.0;
        }
        let next = offset.max(shown).min(start - pad - from).clamp(0.0, self.max);
        if next <= pad { 0.0f32.max(shown).min(self.max) } else { next }
    }
}

const REGIONS: &str = "fluxa-scroll-regions";

pub fn report_scroll_region(context: &Context, region: ScrollRegion) {
    crate::util::capture::note_region(region);
    context.data_mut(|data| {
        let regions = data.get_temp_mut_or_default::<Vec<ScrollRegion>>(Id::new(REGIONS));
        regions.retain(|known| (known.id, known.axis) != (region.id, region.axis));
        regions.push(region);
    });
}

pub fn take_scroll_regions(context: &Context) -> Vec<ScrollRegion> {
    context.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<ScrollRegion>>(Id::new(REGIONS))
            .drain(..)
            .collect()
    })
}

const STRIP_OFFSETS: &str = "fluxa-scroll-strip-offsets";

pub fn set_strip_offset(context: &Context, name: &'static str, value: f32) {
    context.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(&'static str, f32)>>(Id::new(STRIP_OFFSETS))
            .retain(|(known, _)| *known != name);
        data.get_temp_mut_or_default::<Vec<(&'static str, f32)>>(Id::new(STRIP_OFFSETS))
            .push((name, value));
    });
}
