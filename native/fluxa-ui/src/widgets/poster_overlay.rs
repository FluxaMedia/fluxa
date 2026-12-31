use crate::gfx::{Align2, Color32, Id, Pos2, Rect, TextureId, Vec2};
use crate::screens::home::HomeAssets;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::{HomeCard, HomeRowKind, localized, stroke, text_primary};

mod canvas;
mod enrichment;
mod landscape;
mod meta;
mod personal;
mod sashes;
mod scores;
mod template;
mod top_numbers;
pub(crate) use canvas::Canvas;
pub use enrichment::*;
pub(crate) use landscape::*;
pub use meta::*;
pub use personal::*;
pub use sashes::*;
use scores::*;
pub(crate) use template::*;
pub use top_numbers::*;

const NEW_EPISODE_DAYS: i64 = 7;
const NEW_RELEASE_DAYS: i64 = 30;
const NEW_PREMIERE_DAYS: i64 = 14;
const CINEMA_CANDIDATE_DAYS: i64 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosterStatus {
    Upcoming,
    InCinemas,
    NewSeason,
    NewEpisode,
    NewRelease,
    Premiere,
    Finale,
    Ended,
    Cancelled,
    MiniSeries,
}

impl PosterStatus {
    fn slug(self) -> &'static str {
        match self {
            PosterStatus::Upcoming => "upcoming",
            PosterStatus::InCinemas => "in_cinemas",
            PosterStatus::NewSeason => "new_season",
            PosterStatus::NewEpisode => "new_episode",
            PosterStatus::NewRelease => "new_release",
            PosterStatus::Premiere => "premiere",
            PosterStatus::Finale => "finale",
            PosterStatus::Ended => "ended",
            PosterStatus::Cancelled => "cancelled",
            PosterStatus::MiniSeries => "mini_series",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    pub seasons: u32,
    pub episodes: u32,
    pub pending: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PosterFacts {
    pub rating: Option<f32>,
    pub status: Option<PosterStatus>,
    pub caption: String,
    pub genre: String,
    pub year: String,
    pub imdb: Option<String>,
    pub tmdb: Option<u64>,
    pub title_key: String,
    pub series: bool,
    pub structure: Structure,
    pub release: Option<(u8, u8)>,
    pub cinema_candidate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Banner,
    Bar,
    Number,
    Minimal,
    Frosted,
    Sash,
    Band,
    Clean,
    Divider,
}

impl Placement {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("top_right") => Placement::TopRight,
            Some("bottom_left") => Placement::BottomLeft,
            Some("bottom_right") => Placement::BottomRight,
            Some("banner") => Placement::Banner,
            Some("bar") => Placement::Bar,
            Some("number") => Placement::Number,
            Some("minimal") => Placement::Minimal,
            Some("frosted") => Placement::Frosted,
            Some("sash") => Placement::Sash,
            Some("band") => Placement::Band,
            Some("clean") => Placement::Clean,
            Some("divider") => Placement::Divider,
            _ => Placement::TopLeft,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PosterOverlays {
    pub rating: Option<Placement>,
    pub status: Option<Placement>,
    pub scale: f32,
    pub labels: Vec<(&'static str, String)>,
    pub language: String,
    pub sashes: Vec<SashType>,
    pub sash_style: SashStyle,
    pub notch_look: NotchLook,
    pub meta_order: MetaOrder,
    pub score_scale: ScoreScale,
    pub top_fade: f32,
    pub mute_unreleased: bool,
    pub release_disc: bool,
    pub band_light: bool,
    pub watched: bool,
    pub progress: bool,
    pub saved: bool,
    pub fade: Fade,
    pub textless: bool,
    pub age_country: Option<String>,
    pub quality: bool,
    pub age: bool,
    pub rating_source: RatingSource,
    pub weights: Weights,
    pub logos: Vec<&'static str>,
    pub sash_side: SashSide,
    pub badge_count: usize,
    pub template: Option<String>,
}

impl PosterOverlays {
    pub(crate) fn label(&self, slug: &str) -> String {
        self.labels
            .iter()
            .find(|(key, _)| *key == slug)
            .map(|(_, text)| text.clone())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub tint: bool,
    pub reach: f32,
    pub alpha: f32,
}

pub(crate) fn setting_default(key: &str) -> Option<&'static serde_json::Value> {
    static DEFAULTS: OnceLock<serde_json::Value> = OnceLock::new();
    DEFAULTS
        .get_or_init(|| {
            serde_json::json!({
                "posterOverlaysEnabled": false,
                "posterPreset": "custom",
                "posterRatingBadge": true,
                "posterRatingPosition": "bar",
                "posterStatusBadge": true,
                "posterStatusPosition": "sash",
                "posterBadgeSize": "default",
                "posterWatchedBadge": true,
                "posterProgressBar": true,
                "posterSavedBadge": false,
                "posterFadeTint": false,
                "posterFadeStrength": "high",
                "posterSashStyle": "diagonal",
                "posterNotchStyle": "frosted",
                "posterTextless": false,
                "posterAgeCountry": "auto",
                "posterTrendingSource": "week",
                "posterWeights": "balanced",
                "posterSashSide": "auto",
                "posterWeightImdb": "30",
                "posterWeightTomatoes": "10",
                "posterWeightLetterboxd": "20",
                "posterWeightMetacritic": "10",
                "posterWeightTrakt": "10",
                "posterWeightPopcorn": "0",
                "posterWeightTmdb": "0",
                "posterWeightRogerebert": "0",
                "posterWeightMyanimelist": "0",
                "posterRatingBadges": "0",
                "posterMetaOrder": "year_genre_score",
                "posterScoreScale": "ten",
                "posterTopGradient": "off",
                "posterMuteUnreleased": false,
                "posterReleaseDisc": false,
                "posterBandStyle": "light",
                "posterQualityBadges": true,
                "posterAgeRating": true,
                "posterRatingSource": "imdb",
                "posterTopNumbers": false,
                "posterTopNumbersRows": "trending",
                "posterTopNumbersCount": "10",
                "posterTopNumbersStyle": "outline",
                "posterTopNumbersColor": "white",
                "posterTopNumbersSize": "default",
                "posterTopNumbersPosition": "beside",
            })
        })
        .get(key)
}

pub use meta::RATING_LOGOS;

impl crate::SettingsModel {
    fn weights(&self) -> Weights {
        match Weights::parse(self.str_value("posterWeights")) {
            Weights::Custom(_) => Weights::Custom(meta::WEIGHT_KEYS.map(|(_, key)| {
                self.str_value(key)
                    .and_then(|weight| weight.parse().ok())
                    .unwrap_or(0)
            })),
            preset => preset,
        }
    }

    fn logo_sources(&self) -> Vec<&'static str> {
        if self.logo_order.is_empty() {
            return RATING_LOGOS[..5].to_vec();
        }
        self.logo_order
            .iter()
            .filter_map(|(source, on)| on.then_some(*source))
            .collect()
    }

    fn sash_rows(&self) -> Vec<SashRow> {
        if !self.sash_order.is_empty() {
            return self.sash_order.clone();
        }
        [SashType::Status, SashType::Trending, SashType::Awards]
            .map(|sash| SashRow {
                sash,
                enabled: true,
            })
            .to_vec()
    }

    pub fn poster_landscape(&self) -> bool {
        fluxa_core::preferences::look::landscape_posters(&self.values)
    }

    pub fn poster_overlays(&self) -> Option<PosterOverlays> {
        let template = self
            .str_value("posterUrlTemplate")
            .map(str::trim)
            .filter(|template| !template.is_empty())
            .map(str::to_owned);
        let overlays_on = self.bool_value("posterOverlaysEnabled");
        let enabled = template.is_none() && overlays_on;
        let textless = template.is_none() && self.bool_value("posterTextless");
        if !overlays_on && !textless && template.is_none() {
            return None;
        }
        let placement = |toggle: &str, position: &str| {
            (enabled && self.bool_value(toggle)).then(|| Placement::parse(self.str_value(position)))
        };
        Some(PosterOverlays {
            rating: placement("posterRatingBadge", "posterRatingPosition"),
            status: placement("posterStatusBadge", "posterStatusPosition"),
            scale: match self.str_value("posterBadgeSize") {
                Some("small") => 0.8,
                Some("large") => 1.3,
                _ => 1.0,
            },
            labels: {
                let language = self.str_value("language").unwrap_or("en");
                sashes::label_keys()
                    .map(|(slug, key)| (slug, localized(key, language)))
                    .to_vec()
            },
            language: self.str_value("language").unwrap_or("en").to_owned(),
            sashes: if enabled {
                self.sash_rows()
                    .into_iter()
                    .filter(|row| row.enabled)
                    .map(|row| row.sash)
                    .collect()
            } else {
                Vec::new()
            },
            sash_style: SashStyle::parse(self.str_value("posterSashStyle")),
            notch_look: NotchLook::parse(self.str_value("posterNotchStyle")),
            meta_order: MetaOrder::parse(self.str_value("posterMetaOrder")),
            score_scale: ScoreScale::parse(self.str_value("posterScoreScale")),
            top_fade: match self.str_value("posterTopGradient") {
                Some("low") => 0.4,
                Some("medium") => 0.7,
                Some("high") => 1.0,
                _ => 0.0,
            },
            mute_unreleased: enabled && self.bool_value("posterMuteUnreleased"),
            release_disc: enabled && self.bool_value("posterReleaseDisc"),
            band_light: self.str_value("posterBandStyle") != Some("dark"),
            watched: overlays_on && self.bool_value("posterWatchedBadge"),
            progress: overlays_on && self.bool_value("posterProgressBar"),
            saved: overlays_on && self.bool_value("posterSavedBadge"),
            textless,
            age_country: self
                .str_value("posterAgeCountry")
                .filter(|country| *country != "auto")
                .map(str::to_owned),
            quality: overlays_on && self.bool_value("posterQualityBadges"),
            age: enabled && self.bool_value("posterAgeRating"),
            rating_source: RatingSource::parse(self.str_value("posterRatingSource")),
            weights: self.weights(),
            logos: self.logo_sources(),
            sash_side: SashSide::parse(self.str_value("posterSashSide")),
            badge_count: self
                .str_value("posterRatingBadges")
                .and_then(|count| count.parse().ok())
                .unwrap_or(0),
            fade: Fade {
                tint: self.bool_value("posterFadeTint"),
                reach: match self.str_value("posterFadeStrength") {
                    Some("low") => 0.3,
                    Some("medium") => 0.4,
                    _ => 0.5,
                },
                alpha: match self.str_value("posterFadeStrength") {
                    Some("low") => 180.0,
                    Some("medium") => 210.0,
                    _ => 225.0,
                },
            },
            template,
        })
    }
}

static LANDSCAPE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_poster_landscape(on: bool) {
    LANDSCAPE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn landscape() -> bool {
    LANDSCAPE.load(std::sync::atomic::Ordering::Relaxed)
}

fn logos_id() -> Id {
    Id::new("fluxa-poster-logos")
}

pub fn set_rating_logos(
    context: &crate::gfx::Context,
    logos: Vec<(&'static str, TextureId, Vec2)>,
) {
    context.data_mut(|data| data.insert_temp(logos_id(), Arc::new(logos)));
}

fn rating_logo(context: &crate::gfx::Context, name: &str) -> Option<(TextureId, Vec2)> {
    context
        .data(|data| data.get_temp::<Arc<Vec<(&'static str, TextureId, Vec2)>>>(logos_id()))?
        .iter()
        .find(|(key, ..)| *key == name)
        .map(|(_, texture, aspect)| (*texture, *aspect))
}

fn draw_logo(
    canvas: &mut Canvas,
    logo: Option<(TextureId, Vec2)>,
    left_center: Pos2,
    height: f32,
) -> f32 {
    let Some((texture, aspect)) = logo else {
        return 0.0;
    };
    let size = aspect * height;
    canvas.image(
        texture,
        crate::gfx::rect_at(left_center - Vec2::new(0.0, height * 0.5), size),
        Color32::WHITE,
    );
    size.x
}

fn overlays_id() -> Id {
    Id::new("fluxa-poster-overlays")
}

pub fn set_poster_overlays(context: &crate::gfx::Context, overlays: Option<PosterOverlays>) {
    context.data_mut(|data| match overlays {
        Some(overlays) => {
            let current = data.get_temp::<Arc<PosterOverlays>>(overlays_id());
            if current.as_deref() != Some(&overlays) {
                data.insert_temp(overlays_id(), Arc::new(overlays));
            }
        }
        None => data.remove::<Arc<PosterOverlays>>(overlays_id()),
    });
}

fn title_logo(card: &HomeCard, overlay_textless: Option<Textless>) -> Option<String> {
    if card.is_landscape() {
        crate::widgets::card_logos::want(card);
        crate::widgets::card_logos::logo_of(card)
    } else {
        overlay_textless.and_then(|art| art.logo)
    }
}

pub(crate) fn ambience(context: &crate::gfx::Context) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = crate::FastHasher::default();
    landscape().hash(&mut hasher);
    top_numbers_revision(&mut hasher);
    context.data(|data| {
        data.get_temp::<Arc<PosterOverlays>>(overlays_id())
            .map(|held| Arc::as_ptr(&held) as usize)
            .hash(&mut hasher);
        data.get_temp::<Arc<Enrichment>>(enrichment_id())
            .map(|held| Arc::as_ptr(&held) as usize)
            .hash(&mut hasher);
        data.get_temp::<Arc<PersonalIndex>>(personal_id())
            .map(|held| Arc::as_ptr(&held) as usize)
            .hash(&mut hasher);
        data.get_temp::<Arc<Vec<(&'static str, TextureId, Vec2)>>>(logos_id())
            .map(|held| Arc::as_ptr(&held) as usize)
            .hash(&mut hasher);
    });
    hasher.finish()
}

pub(crate) fn logo_art(
    context: &crate::gfx::Context,
    card: &HomeCard,
    size: Vec2,
    scale: f32,
) -> Option<(String, [u32; 2])> {
    let url = title_logo(card, textless_art(context, card))?;
    Some((url, crate::artwork_target_size(size, scale)))
}

pub(crate) fn revision(
    context: &crate::gfx::Context,
    assets: &mut impl HomeAssets,
    rect: Rect,
    scale: f32,
    card: Option<&HomeCard>,
    rank: Option<usize>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = crate::FastHasher::default();
    rank.hash(&mut hasher);
    ambience(context).hash(&mut hasher);
    if let Some(card) = card {
        std::ptr::from_ref(card).hash(&mut hasher);
        if let Some((url, target)) = logo_art(context, card, rect.size(), scale) {
            assets
                .texture_for(
                    Some(&url),
                    target,
                    crate::screens::home::ArtworkPriority::Visible,
                )
                .hash(&mut hasher);
        }
        assets
            .artwork_tones(card.artwork_url.as_deref())
            .hash(&mut hasher);
    }
    hasher.finish()
}

pub(crate) fn dress(
    canvas: &mut Canvas,
    assets: &mut impl HomeAssets,
    rect: Rect,
    card: &HomeCard,
) {
    if card.row_kind == HomeRowKind::Collection {
        return;
    }
    let logo = title_logo(card, textless_art(canvas.context, card));
    if card.is_landscape() {
        let custom = current(canvas.context).is_some_and(|overlays| overlays.template.is_some());
        if let Some(url) = logo.filter(|_| !custom) {
            let bounds = Vec2::new(
                rect.width() * crate::vars::px("surface-card-landscape-logo-width-share"),
                rect.height() * crate::vars::px("surface-card-landscape-logo-height-share"),
            );
            canvas.artwork(assets, &url, bounds, rect.center());
        }
        landscape_band(canvas, assets, rect, card);
        return;
    }
    if let Some(url) = logo {
        let scrim = crate::geometry::flex::anchored(
            rect,
            Align2::CENTER_BOTTOM,
            Vec2::new(
                rect.width(),
                rect.height() * crate::vars::px("surface-card-logo-scrim-share"),
            ),
            0.0,
        );
        let ink = Color32::from_rgba_unmultiplied(0, 0, 0, crate::vars::byte("card-logo-scrim"));
        canvas.gradient(
            scrim,
            0.0,
            180.0,
            &[(0.0, Color32::TRANSPARENT), (1.0, ink)],
        );
        let bounds = Vec2::new(
            rect.width() * crate::vars::px("surface-card-textless-logo-width-share"),
            rect.height() * crate::vars::px("surface-card-textless-logo-height-share"),
        );
        let center = Pos2::new(
            rect.center().x,
            rect.bottom() - rect.height() * crate::vars::px("surface-card-textless-logo-center"),
        );
        canvas.artwork(assets, &url, bounds, center);
    }
    let tones = assets.artwork_tones(card.artwork_url.as_deref());
    let frost = assets.frosted_texture(card.artwork_url.as_deref());
    paint(canvas, assets, rect, card, tones, frost);
}

pub(crate) fn paint(
    canvas: &mut Canvas,
    assets: &impl HomeAssets,
    rect: Rect,
    card: &HomeCard,
    tones: Option<[[u8; 3]; 2]>,
    frost: Option<TextureId>,
) {
    if card.row_kind == HomeRowKind::Collection {
        return;
    }
    let Some(overlays) = current(canvas.context) else {
        return;
    };
    let enrichment = canvas
        .context
        .data(|data| data.get_temp::<Arc<Enrichment>>(enrichment_id()));
    let mut facts = std::borrow::Cow::Borrowed(&card.overlay);
    if let Some(status) = enrichment.as_deref().and_then(|data| data.status(&facts))
        && facts.status != Some(status)
    {
        facts.to_mut().status = Some(status);
    }
    let facts = facts.as_ref();
    let graded = enrichment
        .as_deref()
        .and_then(|enrichment| enrichment.graded(facts));
    let (rating, rating_logo_name) = meta::resolve_rating(&overlays, facts, graded);
    let shade = match tones.filter(|_| overlays.fade.tint) {
        Some([_, [r, g, b]]) => {
            let dim = |c: u8| (c as f32 * 0.3) as u8;
            [dim(r), dim(g), dim(b)]
        }
        None => [0, 0, 0],
    };
    let vignette = |canvas: &mut Canvas| bottom_vignette(canvas, rect, overlays.fade, shade);
    let band_tint = tones
        .filter(|_| overlays.fade.tint || overlays.band_light)
        .map(|[accent, bottom]| if overlays.band_light { accent } else { bottom });
    if overlays.mute_unreleased && !facts.series && facts.status == Some(PosterStatus::Upcoming) {
        canvas.fill(rect, 0.0, crate::vars::paint("placeholder-fill"));
    }
    if overlays.top_fade > 0.0 {
        meta::top_vignette(canvas, rect, overlays.top_fade);
    }
    let mut stacks = [0.0f32; 4];
    let personal = card
        .id
        .as_deref()
        .zip(
            canvas
                .context
                .data(|data| data.get_temp::<Arc<PersonalIndex>>(personal_id())),
        )
        .and_then(|(id, index)| index.0.get(id).copied())
        .unwrap_or_default();
    if overlays.progress
        && card.progress <= 0.0
        && !personal.watched
        && (0.02..0.95).contains(&personal.progress)
    {
        let height = (rect.height() * 0.018).max(3.0);
        let track = crate::geometry::flex::anchored(
            rect,
            Align2::LEFT_BOTTOM,
            Vec2::new(rect.width(), height),
            0.0,
        );
        canvas.fill(track, 0.0, crate::shade(crate::Shade::Scrim));
        canvas.fill(
            crate::geometry::flex::anchored(
                track,
                Align2::LEFT_CENTER,
                Vec2::new(track.width() * personal.progress, height),
                0.0,
            ),
            0.0,
            crate::accent(),
        );
    }
    let trending = enrichment
        .as_deref()
        .and_then(|enrichment| enrichment.trending(facts));
    let mut drop = 0.0;
    if let Some(kind) = sashes::pick(&overlays, facts, graded, trending, personal.saved) {
        let tab = sashes::draw(
            canvas,
            rect,
            &overlays,
            kind,
            tones.map(|[accent, _]| accent),
            frost,
        );
        match (overlays.sash_style, tab) {
            (SashStyle::Diagonal, _) if overlays.sash_side == SashSide::Left => {
                drop = rect.width() * 0.34;
            }
            (SashStyle::Diagonal, _) => stacks[Placement::TopRight as usize] = rect.width() * 0.34,
            (SashStyle::Notch | SashStyle::Chip, Some(tab))
                if tab.left() - rect.left() < rect.width() * 0.42 =>
            {
                drop = tab.bottom() - rect.top();
            }
            _ => {}
        }
        if let Some(tab) = tab.filter(|tab| tab.right() > rect.right() - rect.width() * 0.34) {
            let inset = (rect.width() * 0.04).max(4.0);
            let below = tab.bottom() - rect.top() - inset + 4.0;
            let stack = &mut stacks[Placement::TopRight as usize];
            *stack = stack.max(below);
        }
    }
    let mark = crate::vars::scaled("poster-sizes-mark", rect.width()) * overlays.scale;
    let inset = (rect.width() * 0.04).max(4.0);
    let certification = facts
        .art_key()
        .filter(|_| overlays.age_country.is_some())
        .and_then(|key| enrichment.as_deref()?.certifications.get(&key).cloned())
        .or_else(|| {
            graded
                .and_then(|graded| graded.certification.clone())
                .filter(|_| overlays.age_country.is_none())
        });
    let certification = certification.filter(|_| overlays.age).map(|certification| {
        let size = mark * 0.5;
        let label = canvas.bold(&certification, size);
        let badge_size = Vec2::new(label.size().x + size * 0.7, size * 1.6);
        (label, badge_size)
    });
    let show_watched = overlays.watched && personal.watched;
    let show_saved = overlays.saved && personal.saved;
    let mut cells = Vec::new();
    if show_watched {
        cells.push(crate::geometry::flex::leaf(Vec2::splat(mark)).id(0));
    }
    if show_saved {
        cells.push(crate::geometry::flex::leaf(Vec2::splat(mark)).id(1));
    }
    if let Some((_, badge_size)) = &certification {
        cells.push(crate::geometry::flex::leaf(*badge_size).id(2));
    }
    let any_mark = !cells.is_empty();
    let strip = crate::geometry::flex::row(cells)
        .gap(3.0)
        .height(mark)
        .align(crate::geometry::flex::Align::Center);
    let placed = strip.solve(crate::gfx::rect_at(
        Pos2::new(rect.left() + inset, rect.top() + inset + drop),
        strip.outer_size(),
    ));
    if let Some(slot) = placed.find(0) {
        watched_mark(canvas, assets, slot);
    }
    if let Some(slot) = placed.find(1) {
        saved_mark(canvas, assets, slot);
    }
    if let (Some((label, _)), Some(badge)) = (certification, placed.find(2)) {
        chip(
            canvas,
            badge,
            crate::theme::stylesheet::color("text.subtle"),
        );
        canvas.centered(&label, badge.center(), text_primary());
    }
    if any_mark {
        stacks[Placement::TopLeft as usize] = mark + 3.0;
    }
    stacks[Placement::TopLeft as usize] += drop;

    if rating.is_some() || !facts.caption.is_empty() {
        let reserved = match overlays.rating {
            Some(Placement::Bar) => {
                vignette(canvas);
                score_bar(canvas, rect, rating, &facts.caption, overlays.scale);
                0.2
            }
            Some(Placement::Number) => {
                vignette(canvas);
                score_number(canvas, rect, rating, &facts.caption, overlays.scale)
            }
            Some(Placement::Minimal) => {
                vignette(canvas);
                let meta = meta::meta(facts, rating, &overlays, graded);
                score_minimal(canvas, assets, rect, meta, overlays.scale)
            }
            Some(Placement::Frosted) => score_frosted(
                canvas,
                assets,
                rect,
                rating,
                &facts.caption,
                overlays.scale,
                frost,
            ),
            Some(Placement::Band) => {
                let meta = meta::meta(facts, rating, &overlays, graded);
                meta::score_band(canvas, assets, rect, meta, rating, &overlays, band_tint)
            }
            Some(Placement::Clean) => {
                vignette(canvas);
                let meta = meta::meta(facts, rating, &overlays, graded);
                meta::score_clean(canvas, assets, rect, meta, &overlays)
            }
            Some(Placement::Divider) => {
                vignette(canvas);
                score_divider(canvas, rect, rating, facts, &overlays)
            }
            _ => 0.0,
        };
        stacks[Placement::BottomLeft as usize] = rect.height() * reserved;
        stacks[Placement::BottomRight as usize] = rect.height() * reserved;
    }
    if overlays.release_disc
        && !facts.series
        && facts.status == Some(PosterStatus::Upcoming)
        && let Some((month, day)) = facts.release
    {
        let size = crate::vars::scaled("poster-sizes-badge", rect.width()) * overlays.scale;
        let top = rect.top() + inset + stacks[Placement::TopRight as usize];
        let disc = crate::geometry::flex::anchored(
            Rect::from_min_max(
                Pos2::new(rect.left(), top),
                Pos2::new(rect.right() - inset, rect.bottom()),
            ),
            crate::gfx::Align2::RIGHT_TOP,
            Vec2::splat(size),
            0.0,
        );
        release_disc(canvas, disc, &overlays.label(&format!("month{month}")), day);
        stacks[Placement::TopRight as usize] = disc.bottom() - rect.top() - inset + 3.0;
    }
    if overlays.quality && personal.quality.contains(&true) {
        let size = crate::vars::scaled("poster-sizes-tag", rect.width()) * overlays.scale;
        let top = rect.top() + inset + stacks[Placement::TopLeft as usize];
        let bottom = quality_badges(canvas, rect.left() + inset, top, size, personal.quality);
        stacks[Placement::TopLeft as usize] = bottom - rect.top() - inset;
    }

    let mut badges = Vec::with_capacity(2);
    if let (Some(placement), Some(value)) = (overlays.rating, rating) {
        let logo = rating_logo(canvas.context, rating_logo_name);
        let text = match (logo, rating_logo_name) {
            (None, "imdb") => format!("IMDb {value:.1}"),
            _ => format!("{value:.1}"),
        };
        badges.push((placement, text, logo));
    }
    if let (Some(placement), Some(status)) = (overlays.status, facts.status) {
        badges.push((placement, overlays.label(status.slug()), None));
    }
    badges.retain(|(placement, ..)| {
        !matches!(
            placement,
            Placement::Bar
                | Placement::Number
                | Placement::Minimal
                | Placement::Frosted
                | Placement::Band
                | Placement::Clean
                | Placement::Divider
                | Placement::Sash
        )
    });
    badges.sort_by_key(|(placement, ..)| *placement != Placement::Banner);

    let font_size = crate::vars::scaled("poster-sizes-caption", rect.width()) * overlays.scale;
    let pad = Vec2::new(font_size * 0.45, font_size * 0.2);
    let inset = (rect.width() * 0.04).max(4.0);
    for (placement, text, logo) in badges {
        let label = canvas.bold(&text, font_size);
        let logo_width = logo.map_or(0.0, |(_, aspect)| aspect.x * label.size().y + pad.x * 0.8);
        if placement == Placement::Banner {
            let height = label.size().y + pad.y * 4.0;
            let top = rect.bottom() - height - stacks[Placement::BottomLeft as usize];
            let banner = Rect::from_min_max(
                Pos2::new(rect.left(), top),
                Pos2::new(rect.right(), top + height),
            );
            canvas.fill(banner, 0.0, crate::shade(crate::Shade::Scrim));
            canvas.centered(&label, banner.center(), text_primary());
            stacks[Placement::BottomLeft as usize] += height;
            stacks[Placement::BottomRight as usize] += height;
            continue;
        }
        let size = label.size() + pad * 2.0 + Vec2::new(logo_width, 0.0);
        let slot = placement as usize;
        let offset = stacks[slot];
        stacks[slot] += size.y + 3.0;
        let (x, y, anchor) = match placement {
            Placement::TopLeft => (
                rect.left() + inset,
                rect.top() + inset + offset,
                Align2::LEFT_TOP,
            ),
            Placement::TopRight => (
                rect.right() - inset,
                rect.top() + inset + offset,
                Align2::RIGHT_TOP,
            ),
            Placement::BottomLeft => (
                rect.left() + inset,
                rect.bottom() - inset - offset,
                Align2::LEFT_BOTTOM,
            ),
            _ => (
                rect.right() - inset,
                rect.bottom() - inset - offset,
                Align2::RIGHT_BOTTOM,
            ),
        };
        let badge = anchor.anchor_size(Pos2::new(x, y), size);
        chip(canvas, badge, crate::theme::stylesheet::color("raised"));
        let height = label.size().y;
        draw_logo(
            canvas,
            logo,
            Pos2::new(badge.left() + pad.x, badge.center().y),
            height,
        );
        canvas.text(
            &label,
            badge.min + pad + Vec2::new(logo_width, 0.0),
            text_primary(),
        );
    }
}

fn chip(canvas: &mut Canvas, rect: Rect, outline: Color32) {
    let radius = crate::theme::style::radius::chip();
    canvas.fill(rect, radius, crate::badge_fill());
    canvas.stroke(rect, [radius; 4], stroke::hairline(), outline);
}

fn release_disc(canvas: &mut Canvas, disc: Rect, month: &str, day: u8) {
    let size = disc.width();
    canvas.circle(
        disc.center(),
        size * 0.5,
        crate::vars::paint("date-disc-fill"),
    );
    canvas.ring(
        disc.center(),
        size * 0.5,
        stroke::hairline(),
        crate::vars::paint("date-disc-edge"),
    );
    let month = canvas.bold(&month.to_uppercase(), size * 0.22);
    let day = canvas.bold(&day.to_string(), size * 0.42);
    let height = month.size().y + day.size().y * 0.9;
    let top = disc.center().y - height * 0.5;
    canvas.text(
        &month,
        Pos2::new(disc.center().x - month.size().x * 0.5, top),
        crate::vars::paint("date-disc-month"),
    );
    canvas.text(
        &day,
        Pos2::new(
            disc.center().x - day.size().x * 0.5,
            top + month.size().y * 0.9,
        ),
        Color32::WHITE,
    );
}

fn quality_badges(canvas: &mut Canvas, left: f32, y: f32, size: f32, quality: [bool; 4]) -> f32 {
    let labels: Vec<_> = QUALITY_LABELS
        .iter()
        .zip(quality)
        .filter(|(_, on)| *on)
        .map(|(label, _)| canvas.bold(label, size))
        .collect();
    let gap = size * 0.9;
    let height = labels.first().map_or(0.0, |label| label.size().y);
    let mut x = left;
    for (index, label) in labels.into_iter().enumerate() {
        if index > 0 {
            let line = x - gap * 0.5;
            let width = (size * 0.14).max(1.0);
            canvas.fill(
                Rect::from_min_max(
                    Pos2::new(line - width * 0.5, y + height * 0.12),
                    Pos2::new(line + width * 0.5, y + height * 0.88),
                ),
                0.0,
                crate::vars::paint("rating-star"),
            );
        }
        let at = Pos2::new(x, y);
        canvas.text(
            &label,
            at + Vec2::splat(size * 0.07),
            crate::vars::paint("rating-text-shadow"),
        );
        canvas.text(&label, at, Color32::WHITE);
        x += label.size().x + gap;
    }
    y + height + 3.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awards_read_from_mdblist_text() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[
            json!({"ids": {"imdb": "tt1"}, "awards": "Won: Best Picture (Oscars, 1994). Plus 5 more Oscars, 3 Oscar nominations, 8 wins & 5 nominations."}),
            json!({"ids": {"imdb": "tt2"}, "awards": "Won: Best Series (Emmys, 2026). Plus 11 more wins & 48 nominations."}),
            json!({"ids": {"imdb": "tt3"}, "awards": "Won: Best Editing (BAFTA, 2002). Plus 1 more win & 4 nominations."}),
            json!({"ids": {"imdb": "tt4"}, "awards": "Nominated for 2 Oscars. 3 wins & 4 nominations total"}),
        ]);
        let facts = |imdb: &str| PosterFacts {
            imdb: Some(imdb.into()),
            ..Default::default()
        };
        assert_eq!(enrichment.graded(&facts("tt1")).unwrap().oscar, Some(true));
        assert_eq!(
            enrichment.graded(&facts("tt2")).unwrap().awards,
            vec![(Award::Emmy, true)]
        );
        assert!(enrichment.graded(&facts("tt3")).unwrap().awards.is_empty());
        assert_eq!(enrichment.graded(&facts("tt4")).unwrap().oscar, Some(false));
    }

    use serde_json::json;

    #[test]
    fn cinema_release_replaces_new_for_films_only() {
        let mut enrichment = Enrichment::default();
        enrichment.add_cinema_releases(&[serde_json::json!({"key": "tt1"})]);
        let film = PosterFacts {
            imdb: Some("tt1".into()),
            status: Some(PosterStatus::NewRelease),
            ..Default::default()
        };
        assert_eq!(enrichment.status(&film), Some(PosterStatus::InCinemas));
        let series = PosterFacts {
            series: true,
            ..film
        };
        assert_eq!(enrichment.status(&series), Some(PosterStatus::NewRelease));
    }

    #[test]
    fn day_number_matches_unix_epoch() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2024-03-01T00:00:00.000Z"), Some(19_783));
    }

    #[test]
    fn second_season_premiere_within_a_month_is_new_season() {
        let today = day_number("2026-09-26").unwrap();
        let videos = json!([
            {"season": 1, "episode": 1, "released": "2024-01-01"},
            {"season": 2, "episode": 1, "released": "2026-09-10"},
            {"season": 2, "episode": 2, "released": "2026-10-01"},
        ]);
        let item = json!({ "videos": videos });
        assert_eq!(status(&item, today), Some(PosterStatus::NewSeason));
    }

    #[test]
    fn weekly_episode_on_old_season_is_new_episode() {
        let today = day_number("2026-09-26").unwrap();
        let item = json!({ "videos": [
            {"season": 1, "released": "2026-08-01"},
            {"season": 1, "released": "2026-09-24"},
        ]});
        assert_eq!(status(&item, today), Some(PosterStatus::NewEpisode));
    }

    #[test]
    fn future_movie_is_upcoming_and_string_rating_parses() {
        let today = day_number("2026-09-26").unwrap();
        let item = json!({ "released": "2026-12-18T00:00:00.000Z", "imdbRating": "7.4" });
        assert_eq!(status(&item, today), Some(PosterStatus::Upcoming));
        assert_eq!(rating(&item), Some(7.4));
    }

    #[test]
    fn progress_follows_continue_watching_and_watched_follows_library() {
        let index = personal_index(&serde_json::json!({
            "completed": [{"id": "tt1"}],
            "watched": {"tt3": true},
            "watchlist": [{"id": "tt2"}],
            "continueWatching": [{"id": "tt2", "resumeProgressPercent": 25.0}],
            "progress": {"movie:tt4": {"timeOffset": 30, "duration": 120, "meta": {"id": "tt4"}}},
        }));
        assert!(index.0["tt1"].watched);
        assert!(index.0["tt3"].watched);
        assert!(index.0["tt2"].saved);
        assert_eq!(index.0["tt2"].progress, 0.25);
        assert_eq!(index.0["tt4"].progress, 0.0);
    }

    #[test]
    fn best_picture_keywords_mark_oscar_win_over_nomination() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[
            serde_json::json!({"ids": {"imdb": "tt1"}, "keywords": [{"name": "best-picture-nominated"}, {"name": "best-picture-winner"}]}),
            serde_json::json!({"ids": {"imdb": "tt2"}, "keywords": [{"name": "best-picture-nominated"}]}),
        ]);
        assert_eq!(enrichment.graded["tt1"].oscar, Some(true));
        assert_eq!(enrichment.graded["tt2"].oscar, Some(false));
    }

    #[test]
    fn imdb_only_card_matches_trending_by_title_and_year() {
        let facts = poster_facts(&serde_json::json!({
            "id": "tt0903747",
            "name": "Breaking Bad!",
            "releaseInfo": "2008–2013",
        }));
        let mut enrichment = Enrichment::default();
        enrichment.set_trending(&[
            serde_json::json!({"id": 1, "title": "Other", "release_date": "2024-01-01"}),
            serde_json::json!({"id": 1396, "name": "Breaking Bad", "first_air_date": "2008-01-20"}),
        ]);
        enrichment.add_mdblist(&[serde_json::json!({
            "ids": {"imdb": "tt0903747"}, "score": 95, "certification": "TV-MA",
        })]);
        assert_eq!(enrichment.trending(&facts), Some(2));
        let graded = enrichment.graded(&facts).unwrap();
        assert_eq!(graded.score, Some(9.5));
        assert_eq!(graded.certification.as_deref(), Some("TV-MA"));
    }

    #[test]
    fn dolby_vision_release_is_not_also_tagged_hdr() {
        assert_eq!(
            stream_quality("Movie.2023.2160p.DV.HEVC.REMUX.mkv"),
            [true, true, false, true]
        );
        assert_eq!(
            stream_quality("Show S01E01 1080p HDR10"),
            [false, false, true, false]
        );
    }

    #[test]
    fn awards_first_priority_beats_a_new_episode_status() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[serde_json::json!({
            "ids": {"imdb": "tt9"},
            "keywords": [{"name": "emmy-winner"}, {"name": "golden-globe-nominee"}],
        })]);
        let facts = PosterFacts {
            imdb: Some("tt9".into()),
            status: Some(PosterStatus::NewEpisode),
            ..Default::default()
        };
        let graded = enrichment.graded(&facts);
        let mut overlays = test_overlays();
        assert_eq!(
            sashes::pick(&overlays, &facts, graded, None, false),
            Some(sashes::SashKind::Status(PosterStatus::NewEpisode))
        );
        overlays.sashes = vec![SashType::Awards, SashType::Status];
        assert_eq!(
            sashes::pick(&overlays, &facts, graded, None, false),
            Some(sashes::SashKind::Award(Award::Emmy, true))
        );
    }

    #[test]
    fn ended_status_turns_the_last_new_episode_into_a_finale() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[serde_json::json!({"ids": {"imdb": "tt8"}, "status": "Ended"})]);
        let facts = PosterFacts {
            imdb: Some("tt8".into()),
            status: Some(PosterStatus::NewEpisode),
            ..Default::default()
        };
        let overlays = test_overlays();
        assert_eq!(
            sashes::pick(&overlays, &facts, enrichment.graded(&facts), None, false),
            Some(sashes::SashKind::Status(PosterStatus::Finale))
        );
    }

    #[test]
    fn first_season_started_within_two_weeks_is_a_premiere() {
        let today = day_number("2026-09-26").unwrap();
        let item = json!({ "videos": [
            {"season": 1, "released": "2026-09-20"},
            {"season": 1, "released": "2026-09-27"},
        ]});
        assert_eq!(status(&item, today), Some(PosterStatus::Premiere));
    }

    fn test_overlays() -> PosterOverlays {
        PosterOverlays {
            rating: None,
            status: Some(Placement::Sash),
            scale: 1.0,
            labels: Vec::new(),
            language: "en".into(),
            sashes: vec![SashType::Status, SashType::Trending, SashType::Awards],
            sash_style: SashStyle::Diagonal,
            notch_look: NotchLook::Frosted,
            meta_order: MetaOrder::YearGenreScore,
            score_scale: ScoreScale::Ten,
            top_fade: 0.0,
            mute_unreleased: false,
            release_disc: false,
            band_light: false,
            watched: false,
            progress: false,
            saved: false,
            fade: Fade {
                tint: false,
                reach: 0.5,
                alpha: 225.0,
            },
            textless: false,
            age_country: None,
            quality: false,
            age: false,
            rating_source: RatingSource::Imdb,
            weights: Weights::Balanced,
            logos: RATING_LOGOS.to_vec(),
            sash_side: SashSide::Auto,
            badge_count: 0,
            template: None,
        }
    }

    #[test]
    fn meta_follows_order_and_scale() {
        let facts = poster_facts(&serde_json::json!({
            "id": "tt1", "genres": ["Sci-Fi"], "releaseInfo": "2025", "imdbRating": "6.6",
        }));
        let mut overlays = test_overlays();
        let line = meta::meta(&facts, facts.rating, &overlays, None);
        assert_eq!(
            (line.prefix.as_str(), line.score.as_deref()),
            ("2025 · Sci-Fi", Some("6.6"))
        );
        overlays.meta_order = MetaOrder::GenreYearScore;
        overlays.score_scale = ScoreScale::Hundred;
        let line = meta::meta(&facts, facts.rating, &overlays, None);
        assert_eq!(
            (line.prefix.as_str(), line.score.as_deref()),
            ("Sci-Fi · 2025", Some("66"))
        );
    }

    #[test]
    fn weighted_score_renormalizes_over_present_sources() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[serde_json::json!({
            "ids": {"imdb": "tt7"},
            "ratings": [
                {"source": "imdb", "value": 8.0, "score": 80},
                {"source": "letterboxd", "value": 4.0, "score": 90},
                {"source": "tmdb", "value": 70, "score": 70},
            ],
        })]);
        let facts = PosterFacts {
            imdb: Some("tt7".into()),
            ..Default::default()
        };
        let graded = enrichment.graded(&facts).unwrap();
        let weighted = graded.weighted(Weights::Balanced).unwrap();
        assert!((weighted - 8.4545).abs() < 0.001);
        assert_eq!(graded.weighted(Weights::Critics), Some(9.0));
    }

    #[test]
    fn rating_badges_follow_logo_order_and_native_scale() {
        let mut enrichment = Enrichment::default();
        enrichment.add_mdblist(&[serde_json::json!({
            "ids": {"imdb": "tt7"},
            "ratings": [
                {"source": "trakt", "score": 87},
                {"source": "letterboxd", "score": 78},
                {"source": "tomatoes", "score": 55},
                {"source": "imdb", "score": 74},
            ],
        })]);
        let facts = PosterFacts {
            imdb: Some("tt7".into()),
            ..Default::default()
        };
        let mut overlays = test_overlays();
        overlays.badge_count = 3;
        let line = meta::meta(&facts, None, &overlays, enrichment.graded(&facts));
        let shown: Vec<_> = line
            .badges
            .iter()
            .map(|badge| (badge.logo, badge.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("imdb", "7.4"),
                ("rt-tomato-rotten", "55%"),
                ("letterboxd", "3.9")
            ]
        );
    }
}
