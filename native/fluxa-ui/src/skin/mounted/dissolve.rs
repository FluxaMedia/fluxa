use super::*;
use web_time::Instant;

const PATIENCE: f32 = 0.6;

#[derive(Clone)]
struct Still {
    texture: TextureId,
    source: Option<String>,
}

#[derive(Clone, Default)]
struct State {
    shown: Option<Still>,
    last: Option<Still>,
    start: Option<Instant>,
    waiting: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Dissolve {
    pub(super) layers: Vec<(TextureId, Option<String>, f32)>,
}

impl Dissolve {
    pub(super) fn key(&self) -> u64 {
        crate::util::fast::hash(
            self.layers
                .iter()
                .map(|(texture, _, alpha)| (texture_key(*texture), alpha.to_bits()))
                .collect::<Vec<_>>(),
        )
    }
}

pub(super) fn seconds() -> f32 {
    if crate::theme::motion::reduced() {
        0.0
    } else {
        crate::vars::px("hero-dissolve")
    }
}

pub(super) fn dissolve(
    context: &crate::gfx::Context,
    widget: usize,
    art: (Option<TextureId>, Option<&str>, [u32; 2]),
    assets: &mut impl HomeAssets,
) -> Dissolve {
    let id = Id::new(("dissolve", widget));
    let mut state = context
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_default();
    let (texture, source, target) = art;
    let source = source.filter(|url| !url.trim().is_empty());
    let seconds = seconds();
    let progress = |start: Option<Instant>| match start {
        Some(start) if seconds > 0.0 => (start.elapsed().as_secs_f32() / seconds).min(1.0),
        _ => 1.0,
    };
    let loading =
        texture.is_none() && source.is_some_and(|url| !assets.artwork_failed(Some(url), target));
    let since = loading.then(|| state.waiting.unwrap_or_else(Instant::now));
    state.waiting = since;
    let patient = since.is_some_and(|since| since.elapsed().as_secs_f32() < PATIENCE);
    let mut t = progress(state.start);
    if t >= 1.0 {
        state.last = None;
        state.start = None;
        let next = texture.map(|texture| Still {
            texture,
            source: source.map(str::to_owned),
        });
        let same = state.shown.as_ref().map(|still| &still.source)
            == next.as_ref().map(|still| &still.source);
        if same {
            state.shown = next;
        } else if !patient {
            state.last = state.shown.take();
            state.shown = next;
            state.start = Some(Instant::now());
            t = progress(state.start);
        }
    }
    let eased = t * t * (3.0 - 2.0 * t);
    let under = if state.shown.is_some() {
        1.0
    } else {
        1.0 - eased
    };
    let layers = [(&state.last, under), (&state.shown, eased)]
        .into_iter()
        .filter_map(|(still, alpha)| {
            let still = still.as_ref().filter(|_| alpha > 0.0)?;
            let texture = if still.source.as_deref() == source {
                still.texture
            } else {
                assets.texture_for(still.source.as_deref(), target, ArtworkPriority::Visible)?
            };
            Some((texture, still.source.clone(), alpha))
        })
        .collect();
    if t < 1.0 || patient {
        crate::theme::motion::moving();
        context.request_repaint();
    }
    context.data_mut(|data| data.insert_temp(id, state));
    Dissolve { layers }
}
