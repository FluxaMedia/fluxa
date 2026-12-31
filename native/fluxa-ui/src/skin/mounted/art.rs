use super::*;

pub(super) fn episode_still_id() -> Id {
    Id::new("episode-still-size")
}

pub fn episode_still_size(context: &crate::gfx::Context) -> Option<[u32; 2]> {
    context.data(|data| data.get_temp(episode_still_id()))
}

pub(super) fn backdrop_id() -> Id {
    Id::new("backdrop-size")
}

pub fn backdrop_size(context: &crate::gfx::Context) -> Option<[u32; 2]> {
    context.data(|data| data.get_temp(backdrop_id()))
}

pub(super) fn art_request(node: &Resolved, size: Vec2, width: f32, scale: f32) -> ([u32; 2], ArtworkPriority) {
    if prop(node, "fit") == "cover" && size.x >= width * 0.5 {
        (crate::backdrop_target_size(width, scale), ArtworkPriority::Hero)
    } else {
        (crate::artwork_target_size(size, scale), ArtworkPriority::Visible)
    }
}

pub(super) fn warm_pages(
    pager: &Widget,
    size: Vec2,
    width: f32,
    scale: f32,
    context: &crate::gfx::Context,
    assets: &mut impl HomeAssets,
) {
    let count = pager.children.len();
    let shown = pager.page.get().min(count - 1);
    for page in [(shown + 1) % count, (shown + count - 1) % count] {
        warm(&pager.children[page].skin, size, width, scale, context, assets);
    }
}

fn warm(
    node: &Resolved,
    size: Vec2,
    width: f32,
    scale: f32,
    context: &crate::gfx::Context,
    assets: &mut impl HomeAssets,
) {
    if node.kind == "image" {
        let target = if node.class.as_deref().is_some_and(|class| class.split_whitespace().any(|name| name == "title-logo")) {
            logo_lane(context)
        } else {
            (prop(node, "fit") == "cover").then(|| art_request(node, size, width, scale).0)
        };
        if let Some(target) = target {
            let source = card_art(context, node).or_else(|| node.src.clone());
            assets.prefetch_for(source.as_deref(), target, ArtworkPriority::Prefetch);
        }
    }
    for child in node.children.iter() {
        warm(child, size, width, scale, context, assets);
    }
}

pub(super) fn card_art(context: &crate::gfx::Context, node: &Resolved) -> Option<String> {
    let logo_of = prop(node, "logoOf");
    if !logo_of.is_empty() {
        let card = crate::widgets::card_registry::card(&logo_of)?;
        crate::widgets::card_logos::want(&card);
        return crate::widgets::card_logos::logo_of(&card);
    }
    let card = crate::widgets::card_registry::card(&prop(node, "overlayCard"))?;
    crate::widgets::poster_overlay::custom_url(context, &card).or_else(|| {
        card.is_landscape()
            .then(|| card.poster_art().map(str::to_owned))
            .flatten()
    })
}

fn logo_lane_id() -> Id {
    Id::new("title-logo-target")
}

pub(super) fn logo_lane(context: &crate::gfx::Context) -> Option<[u32; 2]> {
    context.data(|data| data.get_temp(logo_lane_id()))
}

pub(super) fn ready_logo(
    context: &crate::gfx::Context,
    node: &Resolved,
    target: [u32; 2],
    assets: &mut impl HomeAssets,
) {
    if node.class.as_deref().is_some_and(|class| class.split_whitespace().any(|name| name == "title-logo")) {
        context.data_mut(|data| data.insert_temp(logo_lane_id(), target));
        return;
    }
    let card = prop(node, "overlayCard");
    if card.is_empty() {
        return;
    }
    let Some(target) = logo_lane(context) else {
        return;
    };
    let Some(card) = crate::widgets::card_registry::card(&card) else {
        return;
    };
    crate::widgets::card_logos::want(&card);
    if let Some(url) = crate::widgets::card_logos::logo_of(&card) {
        assets.prefetch_for(Some(&url), target, ArtworkPriority::Prefetch);
    }
}

pub(super) fn video_texture(node: &Resolved, context: &crate::gfx::Context) -> Option<TextureId> {
    match prop(node, "source").as_ref() {
        "player" => player_video(context),
        "expanded" => expanded_trailer(context)
            .and(playing_video(context))
            .map(|playing| playing.texture),
        _ => {
            let item = prop(node, "item");
            if item.is_empty() {
                return None;
            }
            let urls = node
                .props
                .get("urls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|url| url.as_str().map(str::to_owned))
                .collect();
            let delay = node
                .props
                .get("delay")
                .and_then(Value::as_f64)
                .unwrap_or(2.0)
                .max(0.0);
            request_video(
                context,
                VideoRequest {
                    item: item.to_string(),
                    urls,
                    delay,
                    hero: node.props.get("subtitles").is_some_and(truthy),
                    kind: prop(node, "type").to_string(),
                },
            );
            playing_video(context)
                .filter(|playing| playing.item == item)
                .map(|playing| playing.texture)
        }
    }
}

pub(super) fn expanded_target(context: &crate::gfx::Context, rect: Rect) -> Rect {
    let progress = expanded_trailer(context)
        .and_then(|state| state["progress"].as_f64())
        .unwrap_or(1.0) as f32;
    let origin = context
        .data(|data| data.get_temp::<Rect>(Id::new("skin-video-origin")))
        .map_or(rect, |part| {
            let at = |x: f32, y: f32| rect.min + Vec2::new(x * rect.width(), y * rect.height());
            Rect::from_min_max(at(part.min.x, part.min.y), at(part.max.x, part.max.y))
        });
    let scale = (rect.width() / 16.0).min(rect.height() / 9.0);
    let full = Rect::from_center_size(rect.center(), Vec2::new(16.0, 9.0) * scale);
    Rect::from_min_max(
        origin.min + (full.min - origin.min) * progress,
        origin.max + (full.max - origin.max) * progress,
    )
}
