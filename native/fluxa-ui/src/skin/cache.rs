use super::*;

pub(super) struct CardEntry {
    pub(super) node: Resolved,
    pub(super) sig: CardSig,
    pub(super) origin: Pos2,
    pub(super) clip: Rect,
    pub(super) shapes: Vec<crate::gfx::ClippedShape>,
    pub(super) registers: Vec<(u64, Rect)>,
    pub(super) states: Vec<(Arc<str>, Rect, u8)>,
    pub(super) claims: Vec<(Arc<str>, SkinTarget)>,
    pub(super) touches: Vec<crate::util::capture::Touch>,
}

#[derive(Clone, PartialEq)]
pub(super) struct CardSig {
    pub(super) size: [u32; 2],
    pub(super) ppp: u32,
    pub(super) metrics: Option<crate::geometry::metrics::MetricsKey>,
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) opacity: u32,
}

pub(super) const CARD_CACHE_LIMIT: usize = 512;

thread_local! {
    static CARDS: RefCell<HashMap<u64, std::rc::Rc<CardEntry>, crate::util::fast::Build>> =
        RefCell::new(HashMap::default());
}

pub(super) fn card_sig(ui: &Ui, size: Vec2) -> CardSig {
    CardSig {
        size: [size.x.to_bits(), size.y.to_bits()],
        ppp: ui.ctx().pixels_per_point().to_bits(),
        metrics: crate::geometry::metrics::active_key(),
        generation: crate::theme::stylesheet::generation(),
        epoch: crate::util::capture::epoch(),
        opacity: ui.opacity().to_bits(),
    }
}

pub(super) fn key_hash(key: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = crate::FastHasher::default();
    key.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn fully_in_view(clip: Rect, top: f32, height: f32) -> bool {
    top >= clip.top() - SNAP && top + height <= clip.bottom() + SNAP
}

const SNAP: f32 = 1.0;

fn unclipped(clip: Rect, screen: Rect, card: Rect) -> Option<Rect> {
    let hidden_above = card.top() < clip.top() - SNAP && clip.top() > screen.top() + SNAP;
    let hidden_below =
        card.bottom() > clip.bottom() + SNAP && clip.bottom() < screen.bottom() - SNAP;
    (!hidden_above && !hidden_below).then(|| {
        let mut wide = clip;
        wide.min.y = wide.min.y.min(card.top());
        wide.max.y = wide.max.y.max(card.bottom());
        if clip.right() >= screen.right() {
            wide.max.x = wide.max.x.max(card.right());
        }
        if clip.left() <= screen.left() {
            wide.min.x = wide.min.x.min(card.left());
        }
        wide
    })
}

pub(super) fn card_busy(
    ctx: &crate::gfx::Context,
    states: &[(Arc<str>, Rect, u8)],
    registers: &[(u64, Rect)],
) -> bool {
    if !registers.is_empty()
        && let Some(focused) = crate::input::interact::focused_node(ctx)
        && registers.iter().any(|(node, _)| *node == focused)
    {
        return true;
    }
    if states.is_empty() {
        return false;
    }
    let pointer = hover_pos(ctx);
    ctx.data(|data| {
        states.iter().any(|(key, _, _)| {
            data.get_temp::<(Rect, u8)>(Id::new(("skin-state", key)))
                .is_some_and(|(rect, flags)| {
                    flags & (crate::theme::stylesheet::FOCUSED | crate::theme::stylesheet::PRESSED)
                        != 0
                        || pointer.is_some_and(|pos| rect.contains(pos))
                })
        })
    })
}

pub(super) fn unbuilt_card(ui: &Ui, node: &Resolved, rect: Rect) -> bool {
    if unclipped(ui.clip_rect(), ui.ctx().content_rect(), rect).is_none() {
        return false;
    }
    let sig = card_sig(ui, rect.size());
    CARDS.with(|cards| {
        cards
            .borrow()
            .get(&key_hash(&node.key))
            .is_none_or(|entry| entry.sig != sig || entry.node != *node)
    })
}

pub(super) fn textures_match(
    touches: &[crate::util::capture::Touch],
    assets: &mut impl HomeAssets,
) -> bool {
    touches.iter().all(|touch| {
        let url = touch.url.as_deref();
        let current = match touch.request {
            Some((size, priority)) => assets.texture_for(url, size, priority),
            None => assets.cached_texture(url),
        };
        current == touch.id
    })
}

pub(super) fn cached_card<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    size: Vec2,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    let slot = key_hash(&node.key);
    let opacity = ui.opacity();
    let mut sig = card_sig(ui, size);
    sig.opacity = 1f32.to_bits();
    let found = CARDS.with(|cards| cards.borrow().get(&slot).cloned());
    if let Some(entry) = found
        && entry.sig == sig
        && entry.node == *node
        && !card_busy(ui.ctx(), &entry.states, &entry.registers)
        && textures_match(&entry.touches, &mut **env.assets.borrow_mut())
    {
        for (key, target) in &entry.claims {
            env.claim_target(key, target.clone());
        }
        CARD_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return kit::shared(size, move |ui, rect| replay_card(ui, rect, &entry, opacity));
    }
    CARD_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    crate::util::capture::begin();
    let item = build(ui, node, env);
    let built = crate::util::capture::end();
    let node = node.clone();
    kit::shared(size, move |ui, rect| {
        let ctx = ui.ctx().clone();
        let layer = ui.layer_id();
        let start = ctx.layer_cursor(layer);
        let visible = ui.clip_rect();
        let clip = unclipped(visible, ctx.content_rect(), rect);
        ui.set_clip_rect(clip.unwrap_or(visible));
        ui.set_opacity(1.0);
        crate::util::capture::begin();
        kit::lay_in(ui, rect, item);
        let painted = crate::util::capture::end();
        ui.set_opacity(opacity);
        ui.set_clip_rect(visible);
        let recorded = clip.map(|_| ctx.layer_shapes_since(layer, start));
        if opacity < 1.0 {
            ctx.layer_fade_since(layer, start, opacity);
        }
        let Some(clip) = clip else {
            return;
        };
        if built.dirty || painted.dirty || card_busy(&ctx, &painted.states, &painted.registers) {
            return;
        }
        let mut touches = built.touches;
        touches.extend(painted.touches);
        let entry = CardEntry {
            node,
            sig,
            origin: rect.min,
            clip,
            shapes: recorded.unwrap_or_default(),
            registers: painted.registers,
            states: painted.states,
            claims: built.claims,
            touches,
        };
        CARDS.with(|cards| {
            let mut cards = cards.borrow_mut();
            if cards.len() >= CARD_CACHE_LIMIT {
                cards.clear();
            }
            cards.insert(slot, std::rc::Rc::new(entry));
        });
    })
}

pub(super) fn replay_shapes(
    ui: &mut Ui,
    at: Pos2,
    origin: Pos2,
    clip: Rect,
    shapes: &[crate::gfx::ClippedShape],
    fade: f32,
) -> Vec2 {
    let delta = at - origin;
    let transform = crate::gfx::TSTransform::from_translation(delta);
    let current = ui.clip_rect();
    let moved = shapes.iter().map(|shape| {
        let outer = shape.clip_rect == clip;
        let mut shape = shape.clone();
        shape.transform(transform);
        if fade < 1.0 {
            crate::gfx::fade_shape(&mut shape.shape, fade);
        }
        if outer {
            shape.clip_rect = current;
        } else {
            shape.clip_rect = shape.clip_rect.intersect(current);
        }
        shape
    });
    ui.ctx().layer_add_shapes(ui.layer_id(), moved);
    delta
}

pub(super) fn replay_card(ui: &mut Ui, rect: Rect, entry: &CardEntry, fade: f32) {
    let ctx = ui.ctx().clone();
    let delta = replay_shapes(ui, rect.min, entry.origin, entry.clip, &entry.shapes, fade);
    for (key, state, flags) in &entry.states {
        let state = state.translate(delta);
        ctx.data_mut(|data| data.insert_temp(Id::new(("skin-state", key)), (state, *flags)));
        crate::util::capture::note_state(key, state, *flags);
    }
    for (node, at) in &entry.registers {
        activate(ui, at.translate(delta), Some(*node));
    }
}

pub(super) struct StripEntry {
    pub(super) parent: Arc<Vec<Resolved>>,
    pub(super) sig: StripSig,
    pub(super) origin: Pos2,
    pub(super) clip: Rect,
    pub(super) used: Vec2,
    pub(super) shapes: Vec<crate::gfx::ClippedShape>,
    pub(super) registers: Vec<(u64, Rect)>,
    pub(super) states: Vec<(Arc<str>, Rect, u8)>,
    pub(super) claims: Vec<(Arc<str>, SkinTarget)>,
    pub(super) touches: Vec<crate::util::capture::Touch>,
    pub(super) regions: Vec<crate::ScrollRegion>,
}

#[derive(Clone, PartialEq)]
pub(super) struct StripSig {
    pub(super) card: CardSig,
    pub(super) off_screen: bool,
    pub(super) shown: u32,
    pub(super) reach: u32,
}

thread_local! {
    pub(super) static STRIPS: RefCell<HashMap<(usize, bool), std::rc::Rc<StripEntry>, crate::util::fast::Build>> =
        RefCell::new(HashMap::default());
}

pub(super) fn cached_strip<A: HomeAssets>(
    ui: &mut Ui,
    parent: &Arc<Vec<Resolved>>,
    sig: &StripSig,
    env: &Env<'_, A>,
) -> bool {
    let slot = (Arc::as_ptr(parent) as usize, sig.off_screen);
    let Some(entry) = STRIPS.with(|strips| strips.borrow().get(&slot).cloned()) else {
        return false;
    };
    if entry.sig != *sig
        || !Arc::ptr_eq(&entry.parent, parent)
        || card_busy(ui.ctx(), &entry.states, &entry.registers)
        || !textures_match(&entry.touches, &mut **env.assets.borrow_mut())
    {
        return false;
    }
    let ctx = ui.ctx().clone();
    let rect = ui.max_rect();
    for (key, target) in &entry.claims {
        env.claim_target(key, target.clone());
    }
    let delta = replay_shapes(ui, rect.min, entry.origin, entry.clip, &entry.shapes, 1.0);
    for (key, state, flags) in &entry.states {
        let state = state.translate(delta);
        ctx.data_mut(|data| data.insert_temp(Id::new(("skin-state", key)), (state, *flags)));
        crate::util::capture::note_state(key, state, *flags);
    }
    for (node, at) in &entry.registers {
        activate(ui, at.translate(delta), Some(*node));
    }
    for region in &entry.regions {
        crate::report_scroll_region(
            &ctx,
            crate::ScrollRegion {
                rect: region.rect.translate(delta),
                ..*region
            },
        );
    }
    ui.allocate_exact_size(entry.used, Sense::hover());
    CARD_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
}
