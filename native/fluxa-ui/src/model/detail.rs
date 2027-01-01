use super::*;

#[derive(Clone, Debug, Default)]
pub struct DetailModel {
    pub item: serde_json::Value,
    pub id: String,
    pub content_type: String,
    pub is_loading: bool,
    pub is_loading_streams: bool,
    pub title: String,
    pub meta_line: String,
    pub description: String,
    pub poster_url: Option<String>,
    pub background_url: Option<String>,
    pub in_watchlist: bool,
    pub completed: bool,
    pub dropped: bool,
    pub favorite: bool,
    pub language: String,
    pub ratings: Vec<(String, String)>,
    pub genres: Vec<String>,
    pub trailers: Vec<String>,
    pub trailer_cards: Vec<DetailTrailer>,
    pub show_info: Vec<(String, String)>,
    pub favorites_enabled: bool,
    pub sections: Option<Vec<DetailSection>>,
    pub trailer: Option<crate::gfx::TextureId>,
    pub trailer_subtitle: Option<String>,
    pub preview_trailer: Option<crate::HeroTrailer>,
    pub error: Option<String>,
    pub streams_error: Option<String>,
    pub similar: Vec<HomeCard>,
    pub franchise: Vec<HomeCard>,
    pub logo_url: Option<String>,
    pub text_title: bool,
    pub hero_trailer: bool,
    pub facts: Vec<String>,
    pub episodes: Vec<DetailEpisode>,
    pub cast: Vec<DetailCastMember>,
    pub crew: Vec<DetailCastMember>,
    pub season_posters: Vec<(i64, String)>,
    pub season_selector: SeasonSelector,
    pub episode_layout: Option<EpisodeLayout>,
    pub show_episode_titles: bool,
    pub show_episode_descriptions: bool,
    pub blur_unwatched: bool,
    pub hide_spoilers: bool,
    pub info_lines: Vec<String>,
    pub resume: Option<HomeCard>,
    pub watched: bool,
    pub row_scroll_offsets: [f32; 6],
    pub selected_season: Option<i64>,
    pub selected_trailer_kind: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeasonSelector {
    #[default]
    Posters,
    Chips,
    Dropdown,
}

impl SeasonSelector {
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("chips") => Self::Chips,
            Some("dropdown" | "compact") => Self::Dropdown,
            _ => Self::Posters,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpisodeLayout {
    Cards,
    List,
    Grid,
}

impl EpisodeLayout {
    pub fn from_setting(value: Option<&str>) -> Option<Self> {
        match value {
            Some("cards") => Some(Self::Cards),
            Some("list") => Some(Self::List),
            Some("grid") => Some(Self::Grid),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetailEpisode {
    pub id: String,
    pub season: i64,
    pub number: i64,
    pub title: String,
    pub overview: String,
    pub thumbnail: Option<String>,
    pub watched: bool,
    pub progress: f32,
    /// Seconds reached and length of an episode that was left unfinished.
    pub resume: Option<(i64, i64)>,
    pub runtime: String,
}

pub struct EpisodeView<'a> {
    pub title: &'a str,
    pub overview: Option<&'a str>,
    pub hide_still: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DetailTrailer {
    pub title: String,
    pub kind: String,
    pub thumbnail: Option<String>,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailSection {
    Episodes,
    Trailers,
    ShowInfo,
    Cast,
    Recommendations,
    Franchise,
}

impl DetailSection {
    pub const ALL: [Self; 6] = [
        Self::Cast,
        Self::Episodes,
        Self::Trailers,
        Self::Franchise,
        Self::Recommendations,
        Self::ShowInfo,
    ];

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "episodes" => Some(Self::Episodes),
            "trailers" => Some(Self::Trailers),
            "show_info" => Some(Self::ShowInfo),
            "cast" => Some(Self::Cast),
            "recommendations" => Some(Self::Recommendations),
            "franchise" => Some(Self::Franchise),
            _ => None,
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Episodes => "auto.episodes",
            Self::Trailers => "detail.trailers",
            Self::ShowInfo => "detail.show_info",
            Self::Cast => "detail.cast_crew",
            Self::Recommendations => "player.recommendations",
            Self::Franchise => "detail.franchise",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetailCastMember {
    pub name: String,
    pub role: Option<String>,
    pub photo: Option<String>,
}

impl DetailModel {
    pub fn section_order(&self) -> Vec<DetailSection> {
        self.sections
            .clone()
            .unwrap_or_else(|| DetailSection::ALL.to_vec())
    }

    pub fn has_content(&self, section: DetailSection) -> bool {
        match section {
            DetailSection::Episodes => !self.episodes.is_empty(),
            DetailSection::Cast => !self.cast.is_empty() || !self.crew.is_empty(),
            DetailSection::Trailers => !self.trailer_cards.is_empty(),
            DetailSection::Franchise => !self.franchise.is_empty(),
            DetailSection::Recommendations => !self.similar.is_empty(),
            DetailSection::ShowInfo => !self.show_info.is_empty(),
        }
    }

    pub fn shows(&self, section: DetailSection) -> bool {
        self.sections
            .as_ref()
            .is_none_or(|sections| sections.contains(&section))
    }

    pub fn linked_card(&self, node: u64) -> Option<&HomeCard> {
        if (NODE_DETAIL_FRANCHISE_BASE..NODE_DETAIL_CAST_BASE).contains(&node) {
            self.franchise
                .get((node - NODE_DETAIL_FRANCHISE_BASE) as usize)
        } else if (NODE_DETAIL_SIMILAR_BASE..NODE_DETAIL_FRANCHISE_BASE).contains(&node) {
            self.similar.get((node - NODE_DETAIL_SIMILAR_BASE) as usize)
        } else {
            None
        }
    }

    pub fn season_selector_mode(&self) -> SeasonSelector {
        match self.season_selector {
            SeasonSelector::Posters if self.season_posters.is_empty() => SeasonSelector::Chips,
            mode => mode,
        }
    }

    pub fn is_series(&self) -> bool {
        matches!(self.content_type.as_str(), "series" | "tv" | "show") || !self.episodes.is_empty()
    }

    pub fn trailer_kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = Vec::new();
        for trailer in &self.trailer_cards {
            if !kinds.contains(&trailer.kind) {
                kinds.push(trailer.kind.clone());
            }
        }
        kinds
    }

    pub fn current_trailer_kind(&self) -> Option<String> {
        let kinds = self.trailer_kinds();
        self.selected_trailer_kind
            .clone()
            .filter(|kind| kinds.contains(kind))
            .or_else(|| kinds.into_iter().next())
    }

    pub fn shown_trailers(&self) -> Vec<&DetailTrailer> {
        let kind = self.current_trailer_kind();
        self.trailer_cards
            .iter()
            .filter(|trailer| Some(&trailer.kind) == kind.as_ref())
            .collect()
    }

    pub fn current_season(&self) -> i64 {
        let seasons = self.seasons();
        self.selected_season
            .filter(|season| seasons.contains(season))
            .or_else(|| {
                let (season, _) = crate::resume_episode(self.resume.as_ref()?)?;
                seasons.contains(&season).then_some(season)
            })
            .or_else(|| seasons.iter().copied().find(|season| *season > 0))
            .or_else(|| seasons.first().copied())
            .unwrap_or(1)
    }

    pub fn episode_view<'a>(&self, episode: &'a DetailEpisode) -> EpisodeView<'a> {
        let unwatched = !episode.watched;
        let hide_info = self.hide_spoilers && unwatched;
        EpisodeView {
            title: if hide_info || !self.show_episode_titles {
                ""
            } else {
                &episode.title
            },
            overview: (self.show_episode_descriptions && !hide_info)
                .then_some(episode.overview.as_str()),
            hide_still: (self.blur_unwatched || self.hide_spoilers) && unwatched,
        }
    }

    pub fn episode_layout_for(&self, compact: bool) -> EpisodeLayout {
        match self.episode_layout {
            Some(EpisodeLayout::Grid) if compact => EpisodeLayout::List,
            Some(layout) => layout,
            None if compact => EpisodeLayout::List,
            None => EpisodeLayout::Cards,
        }
    }

    pub fn seasons(&self) -> Vec<i64> {
        let mut seasons = self
            .episodes
            .iter()
            .map(|episode| episode.season)
            .collect::<Vec<_>>();
        seasons.sort_unstable_by_key(|season| if *season == 0 { i64::MAX } else { *season });
        seasons.dedup();
        seasons
    }
}

pub(crate) fn detail_episodes(
    meta: &serde_json::Value,
    library: &serde_json::Value,
) -> Vec<DetailEpisode> {
    let mut episodes = meta
        .get("videos")
        .and_then(serde_json::Value::as_array)
        .map(|videos| {
            videos
                .iter()
                .filter_map(|video| {
                    let id = value_string(video, "id")?;
                    let number = |key: &str| video.get(key).and_then(serde_json::Value::as_i64);
                    let season = number("season").unwrap_or(1);
                    let episode = number("episode").or_else(|| number("number")).unwrap_or(0);
                    Some(DetailEpisode {
                        id: id.clone(),
                        season,
                        number: episode,
                        title: first_value_string(video, &["title", "name"]).unwrap_or_default(),
                        overview: first_value_string(video, &["overview", "description"])
                            .unwrap_or_default(),
                        thumbnail: first_value_string(video, &["thumbnail", "still", "image"]),
                        watched: library
                            .pointer(&format!(
                                "/watched/{}",
                                id.replace('~', "~0").replace('/', "~1")
                            ))
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        progress: episode_progress(library, &id),
                        resume: saved_position(library, &id),
                        runtime: episode_runtime(video),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    episodes.sort_by_key(|episode| (episode.season, episode.number));
    episodes
}

fn episode_runtime(video: &serde_json::Value) -> String {
    match video.get("runtime") {
        Some(serde_json::Value::Number(minutes)) => format!("{minutes}min"),
        Some(serde_json::Value::String(text)) => text.trim().to_owned(),
        _ => String::new(),
    }
}

const MIN_RESUME_SECONDS: f64 = 5.0;
const FINISHED_RATIO: f64 = 0.95;

fn episode_progress(library: &serde_json::Value, id: &str) -> f32 {
    position(library, id).map_or(0.0, |(offset, duration)| {
        (offset / duration).clamp(0.0, 1.0) as f32
    })
}

/// Where an episode goes on, or `None` when it was barely started or finished.
pub fn saved_position(library: &serde_json::Value, id: &str) -> Option<(i64, i64)> {
    position(library, id)
        .filter(|(offset, duration)| {
            *offset > MIN_RESUME_SECONDS && offset / duration < FINISHED_RATIO
        })
        .map(|(offset, duration)| (offset as i64, duration as i64))
}

fn position(library: &serde_json::Value, id: &str) -> Option<(f64, f64)> {
    let entry = library.get("progress").and_then(|progress| {
        progress.get(id).or_else(|| {
            progress
                .as_object()?
                .values()
                .find(|entry| entry["lastVideoId"] == id)
        })
    })?;
    let number = |key: &str| entry.get(key)?.as_f64();
    Some((number("timeOffset")?, number("duration")?)).filter(|(_, duration)| *duration > 0.0)
}

fn cast_member(item: &serde_json::Value) -> DetailCastMember {
    match item {
        serde_json::Value::String(name) => DetailCastMember {
            name: name.trim().to_owned(),
            ..DetailCastMember::default()
        },
        _ => DetailCastMember {
            name: first_value_string(item, &["name", "fullName", "actor"]).unwrap_or_default(),
            role: first_value_string(item, &["character", "role", "as"]),
            photo: first_value_string(
                item,
                &[
                    "profilePath",
                    "profile_path",
                    "photo",
                    "profile",
                    "image",
                    "img",
                ],
            )
            .map(|photo| {
                if photo.starts_with('/') {
                    format!("https://image.tmdb.org/t/p/w185{photo}")
                } else {
                    photo
                }
            }),
        },
    }
}

fn app_extras(meta: &serde_json::Value) -> Option<&serde_json::Value> {
    meta.get("app_extras").or_else(|| meta.get("appExtras"))
}

pub(crate) fn detail_crew(meta: &serde_json::Value, language: &str) -> Vec<DetailCastMember> {
    let Some(extras) = app_extras(meta) else {
        return Vec::new();
    };
    let groups = [
        (["creators", "creator"], "detail.creator"),
        (["directors", "director"], "detail.director"),
        (["writers", "writer"], "detail.writer"),
        (["producers", "producer"], "detail.producer"),
    ];
    let mut crew = Vec::<DetailCastMember>::new();
    for (keys, label) in groups {
        let people = keys
            .iter()
            .filter_map(|key| extras.get(*key))
            .filter_map(serde_json::Value::as_array)
            .flatten();
        for item in people {
            let mut member = cast_member(item);
            member.role = Some(localized(label, language));
            if !member.name.is_empty()
                && !crew.iter().any(|known| {
                    known.name.eq_ignore_ascii_case(&member.name) && known.role == member.role
                })
            {
                crew.push(member);
            }
        }
    }
    crew.truncate(12);
    crew
}

pub(crate) fn detail_season_posters(meta: &serde_json::Value) -> Vec<(i64, String)> {
    let mut posters = app_extras(meta)
        .and_then(|extras| extras.get("seasonPosters"))
        .and_then(serde_json::Value::as_object)
        .map(|posters| {
            posters
                .iter()
                .filter_map(|(season, url)| {
                    let url = url.as_str().filter(|url| !url.is_empty())?;
                    Some((season.parse::<i64>().ok()?, url.to_owned()))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    posters.sort_by_key(|(season, _)| if *season == 0 { i64::MAX } else { *season });
    posters
}

pub(crate) fn detail_certification(meta: &serde_json::Value) -> Option<String> {
    let extras = app_extras(meta)?;
    first_value_string(extras, &["certificationLocal", "certification"])
        .filter(|value| !value.trim().is_empty())
}

fn release_date_lines(meta: &serde_json::Value, language: &str) -> Vec<String> {
    let Some(raw) = app_extras(meta).and_then(|extras| extras.get("releaseDates")) else {
        return Vec::new();
    };
    let results = raw
        .get("results")
        .unwrap_or(raw)
        .as_array()
        .cloned()
        .unwrap_or_default();
    let region = language
        .split(['-', '_'])
        .nth(1)
        .map(str::to_uppercase)
        .unwrap_or_else(|| "US".to_owned());
    let in_region = |code: &str| {
        results.iter().find(|entry| {
            value_string(entry, "iso_3166_1").is_some_and(|value| value.eq_ignore_ascii_case(code))
        })
    };
    let Some(entry) = in_region(&region).or_else(|| in_region("US")) else {
        return Vec::new();
    };
    let dates = entry
        .get("release_dates")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    [
        (3, "detail.release_theatrical"),
        (4, "detail.release_digital"),
        (5, "detail.release_physical"),
    ]
    .into_iter()
    .filter_map(|(kind, label)| {
        let date = dates
            .iter()
            .filter(|item| item.get("type").and_then(serde_json::Value::as_i64) == Some(kind))
            .filter_map(|item| value_string(item, "release_date"))
            .filter(|date| date.len() >= 10)
            .map(|date| date[..10].to_owned())
            .min()?;
        Some(format!("{} {date}", localized(label, language)))
    })
    .collect()
}

fn streaming_line(meta: &serde_json::Value, language: &str) -> Option<String> {
    let providers = app_extras(meta)?
        .get("watchProviders")?
        .as_array()?
        .iter()
        .filter_map(|item| {
            item.as_str()
                .map(ToOwned::to_owned)
                .or_else(|| first_value_string(item, &["name", "title"]))
        })
        .fold(Vec::<String>::new(), |mut names, name| {
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
            names
        });
    (!providers.is_empty()).then(|| {
        format!(
            "{}: {}",
            localized("detail.watch_on", language),
            providers.join(", ")
        )
    })
}

pub(crate) fn detail_info_lines(meta: &serde_json::Value, language: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let releases = release_date_lines(meta, language);
    if !releases.is_empty() {
        lines.push(releases.join("  ·  "));
    }
    lines.extend(streaming_line(meta, language));
    lines
}

pub(crate) fn detail_trailer_cards(detail: &serde_json::Value) -> Vec<DetailTrailer> {
    detail
        .get("trailers")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let url = first_value_string(item, &["url", "link"])?;
                    Some(DetailTrailer {
                        title: first_value_string(item, &["title", "name"]).unwrap_or_default(),
                        kind: first_value_string(item, &["type"])
                            .unwrap_or_else(|| "Trailer".to_owned()),
                        thumbnail: first_value_string(item, &["thumbnail"]),
                        url,
                    })
                })
                .take(24)
                .collect()
        })
        .unwrap_or_default()
}

fn info_names(meta: &serde_json::Value, keys: &[&str]) -> Option<String> {
    let extras = app_extras(meta);
    let value = keys
        .iter()
        .find_map(|key| meta.get(*key).or_else(|| extras?.get(*key)))?;
    let names = match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(|name| name.trim().to_owned())
                    .or_else(|| first_value_string(item, &["name"]))
            })
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>(),
        serde_json::Value::String(name) => vec![name.trim().to_owned()],
        _ => Vec::new(),
    };
    (!names.is_empty()).then(|| names.join(", "))
}

pub(crate) fn detail_show_info(meta: &serde_json::Value, language: &str) -> Vec<(String, String)> {
    let year = first_value_string(meta, &["year", "releaseInfo"]).or_else(|| {
        meta.get("year")
            .and_then(serde_json::Value::as_i64)
            .map(|year| year.to_string())
    });
    let released = first_value_string(meta, &["released"])
        .map(|date| date.chars().take(10).collect::<String>());
    [
        (
            "detail.director",
            info_names(meta, &["director", "directors"]),
        ),
        ("detail.creator", info_names(meta, &["creator"])),
        ("detail.writer", info_names(meta, &["writer", "writers"])),
        (
            "detail.status",
            value_string(meta, "status").map(|status| {
                let key = status.to_lowercase().replace([' ', '-'], "_");
                localized_or(&format!("detail.status.{key}"), &status, language)
            }),
        ),
        ("detail.year", year),
        ("detail.released", released),
        ("detail.runtime", first_value_string(meta, &["runtime"])),
        ("detail.country", info_names(meta, &["country"])),
        ("detail.original_language", value_string(meta, "language")),
        ("detail.network", info_names(meta, &["networks"])),
        (
            "detail.production",
            info_names(meta, &["productionCompanies"]),
        ),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        let value = value.filter(|value| !value.trim().is_empty())?;
        Some((localized(label, language), value))
    })
    .collect()
}

pub fn detail_cast(meta: &serde_json::Value) -> Vec<DetailCastMember> {
    let mut cast = Vec::<DetailCastMember>::new();
    let sources = [
        meta.get("cast"),
        meta.pointer("/app_extras/cast"),
        meta.pointer("/appExtras/cast"),
    ];
    for item in sources
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_array)
        .flatten()
    {
        let member = cast_member(item);
        if !member.name.is_empty()
            && !cast
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&member.name))
        {
            cast.push(member);
        }
    }
    cast.truncate(20);
    cast
}

pub(crate) fn detail_facts(
    meta: &serde_json::Value,
    episodes: &[DetailEpisode],
    language: &str,
) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(release) = first_value_string(meta, &["releaseInfo", "year"]).or_else(|| {
        meta.get("year")
            .and_then(serde_json::Value::as_i64)
            .map(|year| year.to_string())
    }) {
        facts.push(release);
    }
    let mut seasons = episodes
        .iter()
        .map(|episode| episode.season)
        .filter(|season| *season > 0)
        .collect::<Vec<_>>();
    seasons.dedup();
    if !seasons.is_empty() {
        facts.push(format!(
            "{} {}",
            seasons.len(),
            localized("auto.seasons", language)
        ));
    }
    if let Some(runtime) = value_string(meta, "runtime") {
        facts.push(runtime);
    }
    facts
}

pub fn detail_model_from_core_snapshot(snapshot: &impl crate::Root) -> DetailModel {
    let settings = snapshot
        .pointer("/settings/values")
        .unwrap_or(&serde_json::Value::Null);
    let detail = snapshot.get("detail").unwrap_or(&serde_json::Value::Null);
    let meta = detail.get("meta").unwrap_or(&serde_json::Value::Null);
    let id = value_string(detail, "id").unwrap_or_default();
    let library = snapshot.get("library").unwrap_or(&serde_json::Value::Null);
    let library_has_item = |key: &str| {
        library
            .get(key)
            .and_then(serde_json::Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    first_value_string(item, &["id", "contentId", "metaId"]).as_deref()
                        == Some(id.as_str())
                })
            })
    };
    let mut ratings = super::cards::mdblist_ratings(detail);
    if ratings.is_empty() {
        if let Some(value) = meta
            .get("imdbRating")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| value.parse::<f64>().ok())
        {
            ratings.push(("IMDb".to_owned(), format!("{value:.1}")));
        }
        if let Some(value) = detail
            .pointer("/omdbRatings/rottenTomatoes")
            .and_then(serde_json::Value::as_str)
        {
            ratings.push(("Rotten Tomatoes".to_owned(), value.to_owned()));
        }
        if let Some(value) = detail
            .pointer("/omdbRatings/metascore")
            .and_then(serde_json::Value::as_str)
        {
            ratings.push(("Metacritic".to_owned(), value.to_owned()));
        }
    }
    let episodes = detail_episodes(meta, library);
    let language = snapshot_language(snapshot);
    let mut facts = detail_facts(meta, &episodes, &language);
    if let Some(certification) = detail_certification(meta) {
        facts.insert(facts.len().min(1), certification);
    }
    DetailModel {
        item: meta.clone(),
        id: id.clone(),
        content_type: value_string(detail, "contentType").unwrap_or_else(|| "movie".to_owned()),
        language: snapshot_language(snapshot),
        is_loading: detail
            .get("isLoading")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        is_loading_streams: detail
            .get("isLoadingStreams")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        title: first_value_string(meta, &["name", "title"])
            .unwrap_or_else(|| "Title details".to_owned()),
        meta_line: hero_meta_line(meta, &snapshot_language(snapshot)),
        description: first_value_string(meta, &["description", "overview", "plot"])
            .unwrap_or_else(|| "No description available.".to_owned()),
        poster_url: first_value_string(
            meta,
            &["poster", "posterUrl", "resolvedPosterUrl", "background"],
        ),
        background_url: first_value_string(
            meta,
            &[
                "background",
                "backgroundUrl",
                "backdrop",
                "backdropUrl",
                "fanart",
            ],
        ),
        in_watchlist: detail
            .get("isInWatchlist")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or_else(|| library_has_item("watchlist")),
        completed: library_has_item("completed"),
        dropped: library_has_item("dropped"),
        favorite: library_has_item("liked"),
        ratings,
        genres: meta
            .get("genres")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        item.as_str()
                            .map(ToOwned::to_owned)
                            .or_else(|| first_value_string(item, &["name", "title"]))
                    })
                    .take(6)
                    .collect()
            })
            .unwrap_or_default(),
        trailers: trailer_urls(detail),
        trailer_cards: detail_trailer_cards(detail),
        show_info: detail_show_info(meta, &language),
        favorites_enabled: snapshot
            .pointer("/settings/values/integrationLibrarySource")
            .and_then(serde_json::Value::as_str)
            == Some("trakt"),
        sections: None,
        trailer: None,
        trailer_subtitle: None,
        preview_trailer: None,
        error: detail
            .get("error")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned),
        streams_error: detail
            .get("streamsError")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned),
        similar: detail
            .get("similarItems")
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().take(16).map(core_home_card).collect())
            .unwrap_or_default(),
        franchise: detail
            .get("franchiseItems")
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().take(24).map(core_home_card).collect())
            .unwrap_or_default(),
        logo_url: first_value_string(meta, &["logo", "logoUrl", "clearLogo"]).or_else(|| {
            detail
                .pointer("/fanartArtwork/hdLogo")
                .and_then(serde_json::Value::as_str)
                .filter(|url| !url.is_empty())
                .map(ToOwned::to_owned)
        }),
        facts,
        cast: detail_cast(meta),
        crew: detail_crew(meta, &language),
        season_posters: detail_season_posters(meta),
        text_title: !fluxa_core::preferences::look::detail_clearlogo(settings),
        hero_trailer: fluxa_core::preferences::look::detail_hero_trailer(settings),
        season_selector: SeasonSelector::from_setting(
            snapshot
                .pointer("/settings/values/detailSeasonSelectorMode")
                .and_then(serde_json::Value::as_str),
        ),
        episode_layout: EpisodeLayout::from_setting(
            snapshot
                .pointer("/settings/values/episodeCardsLayout")
                .and_then(serde_json::Value::as_str),
        ),
        show_episode_titles: snapshot
            .pointer("/settings/values/detailShowEpisodeTitles")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        show_episode_descriptions: snapshot
            .pointer("/settings/values/detailShowEpisodeDescriptions")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        blur_unwatched: snapshot
            .pointer("/settings/values/blurUnwatchedEpisodes")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        hide_spoilers: snapshot
            .pointer("/settings/values/spoilerHideEpisodeInfo")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        info_lines: detail_info_lines(meta, &language),
        resume: None,
        watched: library["watched"][id.as_str()] == true,
        episodes,
        row_scroll_offsets: [0.0; 6],
        selected_season: None,
        selected_trailer_kind: None,
    }
}
