use super::*;

const FLIGHT_SECONDS: f64 = 0.32;
const SPOTS_KEPT: usize = 512;

#[derive(Default)]
pub(super) struct Travel {
    flights: IdMap<Flight>,
    spots: IdMap<Spot>,
    slides: IdMap<Slide>,
    pub(super) departed: HashMap<String, Departure>,
    pub(super) touched: Option<usize>,
    screen: [u32; 3],
}

#[derive(Clone, Copy)]
pub(super) struct Departure {
    rect: Rect,
    radius: f32,
    rank: u8,
    drawn: u64,
}

struct Flight {
    start: f64,
    seen: u64,
    from: Rect,
    radius: f32,
}

#[derive(Clone, Copy)]
struct Spot {
    at: Vec2,
    from: Vec2,
    start: f64,
    seen: u64,
}

struct Slide {
    member: usize,
    left: Option<usize>,
    fill: Color32,
    at: Rect,
    from: Rect,
    start: f64,
    seen: u64,
}

pub(super) struct Pill {
    pub(super) rect: Rect,
    pub(super) fill: Color32,
}

pub(super) fn between(from: Rect, to: Rect, t: f32) -> Rect {
    Rect::from_min_max(from.min + (to.min - from.min) * t, from.max + (to.max - from.max) * t)
}

fn first_shown(widget: &Widget, drawn: u64) -> Option<(Rect, f32)> {
    let own = (widget.skin.kind == "image")
        .then(|| {
            let painted = widget.painted.borrow();
            let painted = painted.as_ref().filter(|painted| painted.frame == drawn)?;
            let rect = painted.pose.zoom.rect(painted.pose.rect);
            Some((rect, painted.style.radius.of(rect.height())))
        })
        .flatten();
    own.or_else(|| widget.children.iter().find_map(|child| first_shown(child, drawn)))
}

pub(super) fn depart(widget: &Widget, drawn: u64, touched: Option<usize>, into: &mut HashMap<String, Departure>) {
    if widget.within & TRAVELS == 0 {
        return;
    }
    let name = prop(&widget.skin, "flight");
    if !name.is_empty()
        && let Some((rect, radius)) = first_shown(widget, drawn)
    {
        let flags = widget.painted.borrow().as_ref().map_or(0, |painted| painted.key.4);
        let rank = if flags & (stylesheet::HOVERED | stylesheet::FOCUSED | stylesheet::PRESSED) != 0 {
            2
        } else {
            u8::from(touched == Some(widget.id))
        };
        if into.get(name.as_ref()).is_none_or(|known| known.rank < rank) {
            into.insert(name.into_owned(), Departure { rect, radius, rank, drawn });
        }
    }
    for child in &widget.children {
        depart(child, drawn, touched, into);
    }
}

pub(super) fn chosen(widget: &Widget) -> Option<&Widget> {
    widget
        .children
        .iter()
        .filter(|child| child.within & u32::from(CHOSEN) != 0)
        .find_map(|child| if child.role & CHOSEN != 0 { Some(child) } else { chosen(child) })
}

impl Travel {
    pub(super) fn resized(&mut self, viewport: Viewport, scale: f32) {
        let screen = [viewport.width, viewport.height, scale].map(f32::to_bits);
        if std::mem::replace(&mut self.screen, screen) != screen {
            self.spots.clear();
            self.slides.clear();
        }
        if self.spots.len() > SPOTS_KEPT {
            let latest = self.spots.values().map(|spot| spot.seen).max().unwrap_or(0);
            self.spots.retain(|_, spot| spot.seen == latest);
        }
    }

    pub(super) fn flown(
        &mut self,
        widget: &Widget,
        fresh: bool,
        now: f64,
        drawn: u64,
    ) -> Option<(Rect, f32, f32)> {
        let source = prop(&widget.skin, "flyFrom");
        if source.is_empty() {
            return None;
        }
        let numbers: Vec<f32> = source.split_whitespace().filter_map(|part| part.parse().ok()).collect();
        let flight = if let [x, y, width, height] = numbers[..] {
            let from = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + width, y + height));
            let flight = self
                .flights
                .entry(widget.id)
                .or_insert(Flight { start: now, seen: drawn, from, radius: 0.0 });
            if drawn - flight.seen > 1 {
                flight.start = now;
            }
            flight.from = from;
            flight
        } else {
            if fresh {
                self.flights.remove(&widget.id);
                let departure = self
                    .departed
                    .get(source.as_ref())
                    .filter(|departure| drawn <= departure.drawn + 3)?;
                self.flights.insert(
                    widget.id,
                    Flight { start: now, seen: drawn, from: departure.rect, radius: departure.radius },
                );
            }
            self.flights.get_mut(&widget.id)?
        };
        flight.seen = drawn;
        let progress = if crate::theme::motion::reduced() {
            1.0
        } else {
            ((now - flight.start) / FLIGHT_SECONDS).clamp(0.0, 1.0) as f32
        };
        Some((flight.from, flight.radius, crate::theme::motion::cubic_out(progress)))
    }

    pub(super) fn drifted(
        &mut self,
        widget: &Widget,
        (parent, at): (usize, Vec2),
        still: bool,
        hold: f64,
        now: f64,
        drawn: u64,
    ) -> Vec2 {
        let key = widget
            .flight
            .map_or(widget.id, |name| crate::util::fast::hash((parent, name)) as usize);
        let secs = f64::from(widget.style.reflow);
        let known = self.spots.get(&key).copied().filter(|spot| spot.seen + 1 >= drawn);
        let Some(mut spot) = known else {
            self.spots.insert(key, Spot { at, from: Vec2::ZERO, start: now, seen: drawn });
            return Vec2::ZERO;
        };
        if spot.seen == drawn {
            return Vec2::ZERO;
        }
        let left = |spot: &Spot| {
            let t = ((now - spot.start) / secs).clamp(0.0, 1.0) as f32;
            spot.from * (1.0 - widget.style.easing.at(t))
        };
        if spot.at != at {
            let held = hold > now;
            spot.from = if (still && !held) || crate::theme::motion::reduced() {
                Vec2::ZERO
            } else {
                left(&spot) + (spot.at - at)
            };
            spot.start = hold.max(now);
            spot.at = at;
        }
        spot.seen = drawn;
        let drift = left(&spot);
        self.spots.insert(key, spot);
        drift
    }

    pub(super) fn slide(&mut self, group: usize, member: usize, at: Rect, pace: &Style, now: f64, drawn: u64) {
        let slide = self.slides.entry(group).or_insert(Slide {
            member,
            left: None,
            fill: Color32::TRANSPARENT,
            at,
            from: at,
            start: f64::NEG_INFINITY,
            seen: drawn,
        });
        if slide.seen + 1 < drawn {
            slide.start = f64::NEG_INFINITY;
        } else if slide.member != member {
            slide.from = slide.shown(pace, now);
            slide.start = now;
            slide.left = Some(slide.member);
        }
        slide.member = member;
        slide.at = at;
        slide.seen = drawn;
        if slide.progress(pace, now) >= 1.0 {
            slide.left = None;
        }
    }

    pub(super) fn vacated(&self, group: usize, widget: usize) -> bool {
        self.slides.get(&group).is_some_and(|slide| slide.left == Some(widget))
    }

    pub(super) fn pill(&mut self, group: usize, widget: usize, rect: Rect, fill: Color32, pace: &Style, now: f64) -> Option<Pill> {
        let slide = self.slides.get_mut(&group).filter(|slide| slide.member == widget)?;
        if slide.progress(pace, now) >= 1.0 || slide.fill.a() == 0 {
            slide.fill = fill;
            return None;
        }
        let shown = slide.shown(pace, now);
        let corner = rect.min + (shown.min - slide.at.min);
        Some(Pill {
            rect: Rect::from_min_max(corner, corner + shown.size()),
            fill: if pace.fill.a() > 0 { pace.fill } else { slide.fill },
        })
    }
}

impl Slide {
    fn progress(&self, pace: &Style, now: f64) -> f32 {
        if pace.transition <= 0.0 || crate::theme::motion::reduced() {
            1.0
        } else {
            ((now - self.start) as f32 / pace.transition).clamp(0.0, 1.0)
        }
    }

    fn shown(&self, pace: &Style, now: f64) -> Rect {
        between(self.from, self.at, pace.easing.at(self.progress(pace, now)))
    }
}
