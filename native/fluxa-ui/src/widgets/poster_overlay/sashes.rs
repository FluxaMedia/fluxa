use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Award {
    Oscar,
    Emmy,
    Globe,
    Festival,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SashKind {
    Award(Award, bool),
    Trending(u32),
    Status(PosterStatus),
    Foreign,
    MustSee,
    Watchlist,
    TrueStory,
    Cult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SashStyle {
    Diagonal,
    Notch,
    Chip,
    Edge,
}

impl SashStyle {
    pub(super) fn parse(value: Option<&str>) -> Self {
        match value {
            Some("notch") => SashStyle::Notch,
            Some("chip") => SashStyle::Chip,
            Some("edge") => SashStyle::Edge,
            _ => SashStyle::Diagonal,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SashSide {
    Auto,
    Left,
    Right,
}

impl SashSide {
    pub(super) fn parse(value: Option<&str>) -> Self {
        match value {
            Some("left") => SashSide::Left,
            Some("right") => SashSide::Right,
            _ => SashSide::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotchLook {
    Frosted,
    Black,
    Silver,
    Gold,
    Tinted,
}

impl NotchLook {
    pub(super) fn parse(value: Option<&str>) -> Self {
        match value {
            Some("black") => NotchLook::Black,
            Some("silver") => NotchLook::Silver,
            Some("gold") => NotchLook::Gold,
            Some("tinted") => NotchLook::Tinted,
            _ => NotchLook::Frosted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SashType {
    Status,
    Trending,
    Awards,
    Watchlist,
    MustSee,
    TrueStory,
    Cult,
    Foreign,
    Lifecycle,
}

impl SashType {
    pub const ALL: [SashType; 9] = [
        SashType::Status,
        SashType::Trending,
        SashType::Awards,
        SashType::Watchlist,
        SashType::MustSee,
        SashType::TrueStory,
        SashType::Cult,
        SashType::Foreign,
        SashType::Lifecycle,
    ];

    pub fn key(self) -> &'static str {
        match self {
            SashType::Status => "status",
            SashType::Trending => "trending",
            SashType::Awards => "awards",
            SashType::Watchlist => "watchlist",
            SashType::MustSee => "must_see",
            SashType::TrueStory => "true_story",
            SashType::Cult => "cult",
            SashType::Foreign => "foreign",
            SashType::Lifecycle => "lifecycle",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sash| sash.key() == key)
    }

    pub fn title_key(self) -> String {
        format!("settings.sash.{}", self.key())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SashRow {
    pub sash: SashType,
    pub enabled: bool,
}

pub(crate) fn label_keys() -> [(&'static str, &'static str); 36] {
    [
        ("upcoming", "poster.badge.upcoming"),
        ("in_cinemas", "poster.badge.in_cinemas"),
        ("new_season", "poster.badge.new_season"),
        ("new_episode", "poster.badge.new_episode"),
        ("new_release", "poster.badge.new_release"),
        ("premiere", "poster.badge.premiere"),
        ("finale", "poster.badge.finale"),
        ("ended", "poster.badge.ended"),
        ("cancelled", "poster.badge.cancelled"),
        ("mini_series", "poster.badge.mini_series"),
        ("oscar_winner", "poster.badge.oscar_winner"),
        ("oscar_nominee", "poster.badge.oscar_nominee"),
        ("emmy_winner", "poster.badge.emmy_winner"),
        ("emmy_nominee", "poster.badge.emmy_nominee"),
        ("globe_winner", "poster.badge.globe_winner"),
        ("globe_nominee", "poster.badge.globe_nominee"),
        ("festival_winner", "poster.badge.festival_winner"),
        ("festival_nominee", "poster.badge.festival_nominee"),
        ("trending", "poster.badge.trending"),
        ("foreign", "poster.badge.foreign"),
        ("must_see", "poster.badge.must_see"),
        ("watchlist", "poster.badge.watchlist"),
        ("true_story", "poster.badge.true_story"),
        ("cult", "poster.badge.cult"),
        ("month1", "poster.month.1"),
        ("month2", "poster.month.2"),
        ("month3", "poster.month.3"),
        ("month4", "poster.month.4"),
        ("month5", "poster.month.5"),
        ("month6", "poster.month.6"),
        ("month7", "poster.month.7"),
        ("month8", "poster.month.8"),
        ("month9", "poster.month.9"),
        ("month10", "poster.month.10"),
        ("month11", "poster.month.11"),
        ("month12", "poster.month.12"),
    ]
}

impl SashKind {
    fn label_key(self) -> &'static str {
        match self {
            SashKind::Award(Award::Oscar, true) => "oscar_winner",
            SashKind::Award(Award::Oscar, false) => "oscar_nominee",
            SashKind::Award(Award::Emmy, true) => "emmy_winner",
            SashKind::Award(Award::Emmy, false) => "emmy_nominee",
            SashKind::Award(Award::Globe, true) => "globe_winner",
            SashKind::Award(Award::Globe, false) => "globe_nominee",
            SashKind::Award(Award::Festival, true) => "festival_winner",
            SashKind::Award(Award::Festival, false) => "festival_nominee",
            SashKind::Trending(_) => "trending",
            SashKind::Status(status) => status.slug(),
            SashKind::Foreign => "foreign",
            SashKind::MustSee => "must_see",
            SashKind::Watchlist => "watchlist",
            SashKind::TrueStory => "true_story",
            SashKind::Cult => "cult",
        }
    }

    pub(super) fn label(self, overlays: &PosterOverlays) -> String {
        let text = overlays.label(self.label_key());
        match self {
            SashKind::Trending(rank) => format!("#{rank} {text}"),
            _ => text,
        }
    }

    pub(super) fn colors(self) -> (Color32, Color32) {
        match self {
            SashKind::Status(status) => sash_colors(status),
            SashKind::Trending(_) => trending_colors(),
            SashKind::Award(_, won) => award_colors(won),
            SashKind::Foreign => (
                crate::vars::paint("sash-foreign-fill"),
                crate::vars::paint("sash-foreign-text"),
            ),
            SashKind::Watchlist => (
                crate::vars::paint("sash-watchlist-fill"),
                crate::vars::paint("sash-watchlist-text"),
            ),
            SashKind::TrueStory => (
                crate::vars::paint("sash-true-story-fill"),
                crate::vars::paint("sash-true-story-text"),
            ),
            SashKind::Cult => (
                crate::vars::paint("sash-cult-fill"),
                crate::vars::paint("sash-cult-text"),
            ),
            SashKind::MustSee => (
                crate::vars::paint("sash-must-see-fill"),
                crate::vars::paint("sash-must-see-text"),
            ),
        }
    }
}

pub(super) fn pick(
    overlays: &PosterOverlays,
    facts: &PosterFacts,
    graded: Option<&Graded>,
    trending: Option<u32>,
    saved: bool,
) -> Option<SashKind> {
    overlays.sashes.iter().find_map(|sash| match sash {
        SashType::Status => status(overlays, facts, graded),
        SashType::Trending => trending.map(SashKind::Trending),
        SashType::Awards => best_award(graded?),
        SashType::Watchlist => saved.then_some(SashKind::Watchlist),
        SashType::MustSee => graded
            .and_then(|graded| graded.rating("metacritic"))
            .filter(|score| *score >= 81.0)
            .map(|_| SashKind::MustSee),
        SashType::TrueStory => graded?.true_story.then_some(SashKind::TrueStory),
        SashType::Cult => graded?.cult.then_some(SashKind::Cult),
        SashType::Foreign => graded?
            .is_foreign(&overlays.language)
            .then_some(SashKind::Foreign),
        SashType::Lifecycle => graded?.lifecycle(facts).map(SashKind::Status),
    })
}

fn status(
    overlays: &PosterOverlays,
    facts: &PosterFacts,
    graded: Option<&Graded>,
) -> Option<SashKind> {
    overlays
        .status
        .filter(|placement| *placement == Placement::Sash)?;
    Some(SashKind::Status(
        match (facts.status?, graded.is_some_and(Graded::is_ended)) {
            (PosterStatus::NewEpisode, true) => PosterStatus::Finale,
            (status, _) => status,
        },
    ))
}

fn best_award(graded: &Graded) -> Option<SashKind> {
    graded
        .oscar
        .map(|won| (Award::Oscar, won))
        .into_iter()
        .chain(graded.awards.iter().copied())
        .min_by_key(|(_, won)| !won)
        .map(|(award, won)| SashKind::Award(award, won))
}

impl Graded {
    pub(super) fn rating(&self, source: &str) -> Option<f32> {
        self.ratings
            .iter()
            .find(|(name, _)| *name == source)
            .map(|(_, score)| *score)
    }

    fn is_ended(&self) -> bool {
        self.status
            .as_deref()
            .is_some_and(|status| status.contains("ended") || status.contains("cancel"))
    }

    fn is_foreign(&self, language: &str) -> bool {
        let own = language.split(['-', '_']).next().unwrap_or(language);
        self.language
            .as_deref()
            .is_some_and(|original| !original.is_empty() && original != own)
    }

    fn lifecycle(&self, facts: &PosterFacts) -> Option<PosterStatus> {
        let status = self.status.as_deref()?;
        if status.contains("cancel") {
            Some(PosterStatus::Cancelled)
        } else if status.contains("ended") {
            let structure = facts.structure;
            let mini = facts.series
                && structure.seasons == 1
                && (1..=10).contains(&structure.episodes)
                && !structure.pending;
            Some(if mini {
                PosterStatus::MiniSeries
            } else {
                PosterStatus::Ended
            })
        } else {
            None
        }
    }
}

struct Look {
    frost: Option<TextureId>,
    fill: Color32,
    border: Option<Color32>,
    text: Color32,
}

fn look(kind: NotchLook, tint: Option<[u8; 3]>, accent: Color32) -> Look {
    let black = crate::vars::paint("sash-black");
    match kind {
        NotchLook::Frosted => Look {
            frost: None,
            fill: crate::vars::paint("sash-frosted-fill"),
            border: Some(crate::vars::paint("sash-frosted-border")),
            text: Color32::WHITE,
        },
        NotchLook::Black => Look {
            frost: None,
            fill: black,
            border: None,
            text: Color32::WHITE,
        },
        NotchLook::Silver => Look {
            frost: None,
            fill: black,
            border: Some(crate::vars::paint("sash-silver-border")),
            text: crate::vars::paint("sash-silver-text"),
        },
        NotchLook::Gold => Look {
            frost: None,
            fill: black,
            border: Some(crate::vars::paint("sash-gold-border")),
            text: crate::vars::paint("sash-gold-text"),
        },
        NotchLook::Tinted => {
            let [r, g, b] = tint.unwrap_or([accent.r(), accent.g(), accent.b()]);
            Look {
                frost: None,
                fill: Color32::from_rgb(r, g, b),
                border: None,
                text: crate::vars::paint("meta-light-ink"),
            }
        }
    }
}

impl SashSide {
    fn slide(self, body: Rect, within: Rect, inset: f32) -> Rect {
        let x = match self {
            SashSide::Auto => return body,
            SashSide::Left => within.left() + inset,
            SashSide::Right => within.right() - inset - body.width(),
        };
        body.translate(Vec2::new(x - body.left(), 0.0))
    }
}

pub(super) fn draw(
    canvas: &mut Canvas,
    rect: Rect,
    overlays: &PosterOverlays,
    kind: SashKind,
    tint: Option<[u8; 3]>,
    frost: Option<TextureId>,
) -> Option<Rect> {
    let label = kind.label(overlays);
    match overlays.sash_style {
        SashStyle::Diagonal => {
            let colors = match tint.filter(|_| overlays.notch_look == NotchLook::Tinted) {
                Some([r, g, b]) => {
                    let dim = |c: u8| (c as f32 * 0.45) as u8;
                    (
                        Color32::from_rgb(dim(r), dim(g), dim(b)),
                        Color32::from_rgb(r, g, b),
                    )
                }
                None => kind.colors(),
            };
            sash(
                canvas,
                rect,
                colors,
                &label,
                overlays.sash_side == SashSide::Left,
            );
            None
        }
        _ => {
            let mut look = look(overlays.notch_look, tint, kind.colors().1);
            if overlays.notch_look == NotchLook::Frosted && frost.is_some() {
                look.frost = frost;
                look.fill = crate::vars::paint("sash-frost-tint");
            }
            Some(tab(canvas, rect, &label, &look, overlays))
        }
    }
}

fn plate(canvas: &mut Canvas, art: Rect, body: Rect, radii: [f32; 4], look: &Look) {
    if let Some(texture) = look.frost {
        canvas.frosted(texture, art, body, radii);
    }
    canvas.fill_corners(body, radii, look.fill);
    if let Some(border) = look.border {
        canvas.stroke(body, radii, stroke::hairline().max(1.0), border);
    }
}

fn tab(
    canvas: &mut Canvas,
    rect: Rect,
    label: &str,
    look: &Look,
    overlays: &PosterOverlays,
) -> Rect {
    let (style, side) = (overlays.sash_style, overlays.sash_side);
    let size = crate::vars::scaled("poster-sizes-sash", rect.width()) * overlays.scale;
    let mut text = canvas.bold(label, size);
    let max = rect.width() * if style == SashStyle::Edge { 0.8 } else { 0.78 };
    let text_width = text.size().x.min(max - size * 1.6);
    let height = size * 2.1;
    let solid = overlays.notch_look == NotchLook::Tinted && style == SashStyle::Notch;
    let width = if solid {
        (text_width + size * 1.6).max(rect.width() * 0.5)
    } else {
        text_width + size * 1.6
    };
    if text.size().x > text_width {
        text = canvas.bold_within(label, size, text_width);
    }
    let round = height * 0.5;
    let shadow = |canvas: &mut Canvas, body: Rect| {
        canvas.fill(
            body.translate(Vec2::new(0.0, height * 0.12)),
            round,
            crate::vars::paint("sash-shadow"),
        );
    };
    match style {
        SashStyle::Notch => {
            let body = crate::geometry::flex::anchored(
                rect,
                crate::gfx::Align2::CENTER_TOP,
                Vec2::new(width, height),
                0.0,
            );
            let body = side.slide(body, rect, round);
            let corner = if solid { round * 0.5 } else { round };
            let radii = [0.0, 0.0, corner, corner];
            canvas.fill_corners(
                body.translate(Vec2::new(0.0, height * 0.12)),
                radii,
                crate::vars::paint("sash-shadow"),
            );
            plate(canvas, rect, body, radii, look);
            canvas.centered(&text, body.center(), look.text);
            body
        }
        SashStyle::Chip => {
            let inset = (rect.width() * 0.04).max(4.0);
            let body = crate::geometry::flex::anchored(
                rect,
                crate::gfx::Align2::CENTER_TOP,
                Vec2::new(width, height),
                inset,
            );
            let body = side.slide(body, rect, inset);
            shadow(canvas, body);
            plate(canvas, rect, body, [round; 4], look);
            canvas.centered(&text, body.center(), look.text);
            body
        }
        _ => {
            let right = side == SashSide::Right;
            let body = crate::geometry::flex::anchored(
                rect,
                if right {
                    crate::gfx::Align2::RIGHT_CENTER
                } else {
                    crate::gfx::Align2::LEFT_CENTER
                },
                Vec2::new(height, width),
                0.0,
            );
            let radii = if right {
                [round, 0.0, 0.0, round]
            } else {
                [0.0, round, round, 0.0]
            };
            plate(canvas, rect, body, radii, look);
            let turn = if right {
                std::f32::consts::FRAC_PI_2
            } else {
                -std::f32::consts::FRAC_PI_2
            };
            canvas.turned(body.center(), turn, |canvas| {
                canvas.centered(&text, body.center(), look.text);
            });
            body
        }
    }
}
