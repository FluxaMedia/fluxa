use crate::runtime::constants::DEFAULT_LANGUAGE;
use crate::services::tmdb::helpers::{is_imdb_id, tmdb_api_url, tmdb_image_url, tmdb_language};
use fluxa_aggmeta::tmdb::{format_runtime, season_append_batches};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const CAST_LIMIT: usize = 40;
const TRAILER_SEASONS: u64 = 20;

struct Groups {
    trailers: bool,
    artwork: bool,
    basic_info: bool,
    details: bool,
    credits: bool,
    productions: bool,
    networks: bool,
    episodes: bool,
    season_posters: bool,
}

impl Groups {
    fn new(prefs: &Value) -> Self {
        let on = |key: &str| tmdb_group_enabled(prefs, key);
        Self {
            trailers: on("tmdbTrailersEnabled"),
            artwork: on("tmdbEnrichArtworkEnabled"),
            basic_info: on("tmdbBasicInfoEnabled"),
            details: on("tmdbDetailsEnabled"),
            credits: on("tmdbEnrichCastCrewEnabled"),
            productions: on("tmdbProductionsEnabled"),
            networks: on("tmdbEnrichNetworkEnabled"),
            episodes: on("tmdbEpisodesEnabled"),
            season_posters: on("tmdbSeasonPostersEnabled"),
        }
    }

    fn standalone() -> Self {
        Self {
            trailers: true,
            artwork: true,
            basic_info: true,
            details: true,
            credits: true,
            productions: true,
            networks: true,
            episodes: true,
            season_posters: true,
        }
    }
}

pub(crate) fn tmdb_group_enabled(prefs: &Value, key: &str) -> bool {
    let on = |key: &str| prefs.get(key).and_then(Value::as_bool).unwrap_or(true);
    on("tmdbEnrichmentEnabled") && on(key)
}

pub(crate) fn tmdb_metadata_language(prefs: &Value, app_language: &str) -> String {
    let chosen = text(prefs, "tmdbLanguage").filter(|language| *language != "auto");
    tmdb_language(chosen.unwrap_or(app_language))
}

pub(crate) fn tmdb_enrichment_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let out = match args.get("step")?.as_str()? {
        "groups" => groups(&args)?,
        "plan" => plan(&args)?,
        "followUp" => follow_up(&args)?,
        "apply" => apply(&args)?,
        "continueCard" => continue_card(&args)?,
        _ => return None,
    };
    serde_json::to_string(&out).ok()
}

fn groups(args: &Value) -> Option<Value> {
    let prefs = args.get("prefs")?;
    Some(json!({
        "language": tmdb_metadata_language(prefs, text(args, "language").unwrap_or(DEFAULT_LANGUAGE)),
        "trailers": tmdb_group_enabled(prefs, "tmdbTrailersEnabled"),
        "moreLikeThis": tmdb_group_enabled(prefs, "tmdbRecommendationsEnabled"),
        "collections": tmdb_group_enabled(prefs, "tmdbCollectionInfoEnabled"),
    }))
}

fn continue_card(args: &Value) -> Option<Value> {
    let mut item = args.get("item")?.as_object()?.clone();
    let meta = args.get("meta")?.as_object()?;
    for key in [
        "name",
        "poster",
        "background",
        "logo",
        "description",
        "releaseInfo",
        "genres",
        "imdbRating",
        "runtime",
    ] {
        if let Some(value) = meta.get(key).filter(|value| !value.is_null()) {
            put(&mut item, key, value.clone());
        }
    }
    if let Some(logo) = meta.get("logo") {
        put(&mut item, "titleLogo", logo.clone());
    }
    let video_id = item.get("lastVideoId").and_then(Value::as_str);
    let season = item.get("lastEpisodeSeason").and_then(Value::as_u64);
    let episode = item.get("lastEpisodeNumber").and_then(Value::as_u64);
    let videos = || {
        meta.get("videos")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let video = videos()
        .find(|video| video_id.is_some() && video.get("id").and_then(Value::as_str) == video_id)
        .or_else(|| {
            let (season, episode) = (season?, episode?);
            videos().find(|video| {
                let number = |key: &str| video.get(key).and_then(Value::as_u64);
                number("season") == Some(season)
                    && number("episode").or_else(|| number("number")) == Some(episode)
            })
        });
    if let Some(video) = video {
        for (key, sources) in [
            ("lastEpisodeThumbnail", ["thumbnail", "thumbnail"]),
            ("lastEpisodeName", ["title", "name"]),
            ("lastEpisodeOverview", ["overview", "description"]),
        ] {
            if let Some(value) = sources.iter().find_map(|source| text(video, source)) {
                put(&mut item, key, value);
            }
        }
    }
    Some(Value::Object(item))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn list<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn is_movie(args: &Value) -> bool {
    args.get("meta")
        .and_then(|meta| text(meta, "type"))
        .or_else(|| text(args, "contentType"))
        == Some("movie")
}

fn known_tmdb_id(args: &Value) -> Option<u64> {
    let meta = args.get("meta").unwrap_or(&Value::Null);
    let prefixed = [text(meta, "id"), text(args, "id")]
        .into_iter()
        .flatten()
        .find_map(|id| id.strip_prefix("tmdb:")?.split(':').next()?.parse().ok());
    prefixed.or_else(|| {
        ["moviedb_id", "tmdb_id", "tmdbId", "_tmdbId"]
            .iter()
            .find_map(|key| {
                let id = meta.get(*key)?;
                id.as_u64().or_else(|| id.as_str()?.trim().parse().ok())
            })
    })
}

fn known_imdb_id(args: &Value) -> Option<String> {
    let meta = args.get("meta").unwrap_or(&Value::Null);
    [
        text(meta, "imdb_id"),
        text(meta, "imdbId"),
        text(meta, "id"),
        text(args, "id"),
    ]
    .into_iter()
    .flatten()
    .filter_map(|id| id.split(':').next())
    .find(|id| is_imdb_id(id))
    .map(ToOwned::to_owned)
}

fn season_numbers(meta: &Value) -> Vec<u32> {
    let mut seasons: Vec<u32> = list(meta, "/videos")
        .filter_map(|video| u32::try_from(video.get("season")?.as_u64()?).ok())
        .collect();
    seasons.sort_unstable();
    seasons.dedup();
    seasons
}

fn plan(args: &Value) -> Option<Value> {
    let prefs = args.get("prefs")?;
    let api_key = text(args, "apiKey")?;
    if !tmdb_group_enabled(prefs, "tmdbEnrichmentEnabled") {
        return None;
    }
    let groups = Groups::new(prefs);
    let language =
        tmdb_metadata_language(prefs, text(args, "language").unwrap_or(DEFAULT_LANGUAGE));
    let movie = is_movie(args);
    let kind = if movie { "movie" } else { "tv" };
    let found = args.get("find").and_then(|find| {
        let results = if movie {
            "/movie_results"
        } else {
            "/tv_results"
        };
        list(find, results).next()?.get("id")?.as_u64()
    });
    let Some(tmdb_id) = known_tmdb_id(args).or(found) else {
        if args.get("find").is_some() {
            return None;
        }
        let imdb = known_imdb_id(args)?;
        return Some(json!({
            "findUrl": tmdb_api_url(
                &format!("3/find/{imdb}"),
                api_key,
                &language,
                &[("external_source", "imdb_id")],
            )
        }));
    };
    let short = language.split('-').next().unwrap_or(&language).to_owned();
    let append = if movie {
        "credits,images,release_dates,videos"
    } else {
        "aggregate_credits,images,content_ratings,videos"
    };
    let image_languages = format!("{short},{language},en,null");
    let video_languages = format!("{short},en,null");
    let detail_url = tmdb_api_url(
        &format!("3/{kind}/{tmdb_id}"),
        api_key,
        &language,
        &[
            ("append_to_response", append),
            ("include_image_language", &image_languages),
            ("include_video_language", &video_languages),
        ],
    );
    let seasons = if !movie && (groups.episodes || groups.season_posters) {
        season_numbers(args.get("meta").unwrap_or(&Value::Null))
    } else {
        Vec::new()
    };
    let season_urls: Vec<String> = season_append_batches(&seasons)
        .iter()
        .map(|batch| {
            tmdb_api_url(
                &format!("3/tv/{tmdb_id}"),
                api_key,
                &language,
                &[("append_to_response", batch)],
            )
        })
        .collect();
    Some(json!({
        "language": language,
        "detailUrl": detail_url,
        "seasonUrls": season_urls,
    }))
}

fn is_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c,
            '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}')
    })
}

fn reads_cjk(language: &str) -> bool {
    ["ja", "ko", "zh"]
        .iter()
        .any(|code| language.starts_with(code))
}

fn credited(detail: &Value) -> impl Iterator<Item = &Value> {
    list(detail, "/created_by")
        .chain(list(detail, "/credits/cast"))
        .chain(list(detail, "/credits/crew"))
        .chain(list(detail, "/aggregate_credits/cast"))
        .chain(list(detail, "/aggregate_credits/crew"))
}

fn latin_name(person: &Value) -> Option<&str> {
    ["name", "original_name"]
        .iter()
        .find_map(|key| text(person, key).filter(|name| !is_cjk(name)))
}

fn follow_up(args: &Value) -> Option<Value> {
    let detail = args.get("detail")?;
    let api_key = text(args, "apiKey")?;
    let language = text(args, "language")?;
    let tmdb_id = detail.get("id")?.as_u64()?;
    let movie = is_movie(args);
    let unreadable = !language.starts_with("en")
        && !reads_cjk(language)
        && credited(detail)
            .any(|person| text(person, "name").is_some() && latin_name(person).is_none());
    let names_url = unreadable.then(|| {
        let (kind, append) = if movie {
            ("movie", "credits")
        } else {
            ("tv", "aggregate_credits")
        };
        tmdb_api_url(
            &format!("3/{kind}/{tmdb_id}"),
            api_key,
            "en-US",
            &[("append_to_response", append)],
        )
    });
    let seasons = detail
        .get("number_of_seasons")
        .and_then(Value::as_u64)
        .filter(|_| !movie && Groups::new(args.get("prefs").unwrap_or(&Value::Null)).trailers)
        .unwrap_or(0);
    let short = language.split('-').next().unwrap_or(language);
    let video_languages = format!("{short},en,null");
    let season_videos: Vec<Value> = (seasons.saturating_sub(TRAILER_SEASONS) + 1..=seasons)
        .map(|season| {
            json!({
                "season": season,
                "url": tmdb_api_url(
                    &format!("3/tv/{tmdb_id}/season/{season}/videos"),
                    api_key,
                    language,
                    &[("include_video_language", &video_languages)],
                ),
            })
        })
        .collect();
    Some(json!({"namesUrl": names_url, "seasonVideos": season_videos}))
}

fn localized_image<'a>(images: impl Iterator<Item = &'a Value>, language: &str) -> Option<&'a str> {
    let (code, region) = language.split_once('-').unwrap_or((language, ""));
    images
        .filter_map(|image| {
            let path = text(image, "file_path")?;
            let own = text(image, "iso_639_1");
            let country = text(image, "iso_3166_1");
            let rank = match own {
                Some(own) if own == code && country == Some(region) => 0,
                Some(own) if own == code && country.is_none() => 1,
                Some(own) if own == code => 2,
                Some("en") => 3,
                None => 4,
                Some(_) => 5,
            };
            Some((rank, path))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, path)| path)
}

fn age_rating(detail: &Value, language: &str, movie: bool) -> Option<String> {
    let pointer = if movie {
        "/release_dates/results"
    } else {
        "/content_ratings/results"
    };
    let rating = |entry: &Value| -> Option<String> {
        if movie {
            list(entry, "/release_dates").find_map(|release| text(release, "certification"))
        } else {
            text(entry, "rating")
        }
        .map(ToOwned::to_owned)
    };
    let region = language.split('-').nth(1).unwrap_or("US");
    [region, "US", "GB"]
        .iter()
        .find_map(|region| {
            list(detail, pointer)
                .filter(|entry| text(entry, "iso_3166_1") == Some(region))
                .find_map(rating)
        })
        .or_else(|| list(detail, pointer).find_map(rating))
}

struct People {
    names: HashMap<u64, String>,
    reads_cjk: bool,
}

impl People {
    fn new(english: &Value, language: &str) -> Self {
        Self {
            names: credited(english)
                .filter_map(|person| {
                    Some((person.get("id")?.as_u64()?, latin_name(person)?.to_owned()))
                })
                .collect(),
            reads_cjk: reads_cjk(language),
        }
    }

    fn person(&self, person: &Value, character: Option<&str>) -> Option<Value> {
        let shown = text(person, "name").or_else(|| text(person, "original_name"))?;
        let name = if self.reads_cjk {
            shown
        } else {
            latin_name(person)
                .or_else(|| {
                    self.names
                        .get(&person.get("id")?.as_u64()?)
                        .map(String::as_str)
                })
                .unwrap_or(shown)
        };
        Some(json!({
            "name": name,
            "character": character,
            "photo": tmdb_image_url(text(person, "profile_path"), "w500"),
            "tmdbId": person.get("id"),
        }))
    }

    fn cast(&self, detail: &Value) -> Vec<Value> {
        list(detail, "/credits/cast")
            .chain(list(detail, "/aggregate_credits/cast"))
            .filter_map(|person| {
                let character = text(person, "character")
                    .or_else(|| list(person, "/roles").find_map(|role| text(role, "character")));
                self.person(person, character)
            })
            .take(CAST_LIMIT)
            .collect()
    }

    fn crew(&self, detail: &Value, wanted: fn(&str) -> bool) -> Vec<Value> {
        let mut found: Vec<Value> = Vec::new();
        for person in list(detail, "/credits/crew").chain(list(detail, "/aggregate_credits/crew")) {
            let job = text(person, "job").is_some_and(wanted)
                || list(person, "/jobs").any(|job| text(job, "job").is_some_and(wanted));
            if job
                && let Some(person) = self.person(person, None)
                && !found.iter().any(|known| known["name"] == person["name"])
            {
                found.push(person);
            }
        }
        found
    }
}

fn wrote(job: &str) -> bool {
    let job = job.to_lowercase();
    job.contains("writer") || job.contains("screenplay")
}

fn companies(detail: &Value, pointer: &str) -> Vec<Value> {
    list(detail, pointer)
        .filter_map(|company| {
            Some(json!({
                "name": text(company, "name")?,
                "logo": tmdb_image_url(text(company, "logo_path"), "w300"),
                "tmdbId": company.get("id"),
            }))
        })
        .collect()
}

fn trailers(detail: &Value, season_videos: &Value, language: &str) -> Vec<Value> {
    let code = language.split('-').next().unwrap_or(language);
    let series = list(detail, "/videos/results").map(|video| (0, video));
    let seasons = list(season_videos, "").flat_map(|season| {
        let number = season.get("season").and_then(Value::as_u64).unwrap_or(0);
        list(season, "/response/results").map(move |video| (number, video))
    });
    let mut videos: Vec<(u64, &Value)> = Vec::new();
    for (season, video) in series.chain(seasons) {
        let known = videos
            .iter()
            .any(|(_, known)| text(known, "key") == text(video, "key"));
        if text(video, "site") == Some("YouTube") && text(video, "key").is_some() && !known {
            videos.push((season, video));
        }
    }
    let kind = |video: &Value| text(video, "type").unwrap_or("Trailer").to_owned();
    let official = |video: &Value| video.get("official").and_then(Value::as_bool) == Some(true);
    let official_kinds: Vec<String> = videos
        .iter()
        .filter(|(_, video)| official(video))
        .map(|(_, video)| kind(video))
        .collect();
    videos.sort_by_cached_key(|(season, video)| {
        let kind = kind(video);
        let group = match kind.as_str() {
            "Trailer" => 0,
            _ if official_kinds.contains(&kind) => 1,
            _ => 2,
        };
        let spoken = match text(video, "iso_639_1") {
            Some(own) if own == code => 0,
            Some("en") => 1,
            _ => 2,
        };
        (
            group,
            kind,
            std::cmp::Reverse(*season),
            spoken,
            !official(video),
            std::cmp::Reverse(text(video, "published_at").unwrap_or_default().to_owned()),
        )
    });
    videos
        .into_iter()
        .map(|(season, video)| {
            let name = text(video, "name").unwrap_or("Trailer");
            json!({
                "source": video["key"],
                "type": kind(video),
                "name": if season > 0 { format!("S{season} · {name}") } else { name.to_owned() },
            })
        })
        .collect()
}

fn put(meta: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    let value = value.into();
    let empty = match &value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    if !empty {
        meta.insert(key.to_owned(), value);
    }
}

fn extras(meta: &mut Map<String, Value>) -> Option<&mut Map<String, Value>> {
    let key = if meta.contains_key("appExtras") && !meta.contains_key("app_extras") {
        "appExtras"
    } else {
        "app_extras"
    };
    let extras = meta.entry(key).or_insert_with(|| json!({}));
    if !extras.is_object() {
        *extras = json!({});
    }
    extras.as_object_mut()
}

fn names(people: &[Value]) -> Vec<Value> {
    people.iter().map(|person| person["name"].clone()).collect()
}

fn apply(args: &Value) -> Option<Value> {
    let detail = args.get("detail")?;
    let language = text(args, "language")?;
    let movie = is_movie(args);
    let null = Value::Null;
    let standalone = args.get("meta").is_none_or(Value::is_null);
    let groups = if standalone {
        Groups::standalone()
    } else {
        Groups::new(args.get("prefs").unwrap_or(&null))
    };
    let mut meta = match args.get("meta") {
        Some(Value::Object(meta)) => meta.clone(),
        _ => {
            let mut meta = Map::new();
            put(&mut meta, "id", text(args, "id")?);
            put(&mut meta, "type", if movie { "movie" } else { "series" });
            let released = text(detail, "release_date").or_else(|| text(detail, "first_air_date"));
            put(&mut meta, "released", released);
            put(
                &mut meta,
                "releaseInfo",
                released.and_then(|date| date.get(..4)),
            );
            meta
        }
    };

    if groups.artwork {
        let background = tmdb_image_url(text(detail, "backdrop_path"), "w1280");
        if background.is_some() {
            for key in ["backdrop", "backdropUrl", "backgroundUrl"] {
                meta.remove(key);
            }
        }
        put(&mut meta, "background", background);
        put(
            &mut meta,
            "poster",
            tmdb_image_url(text(detail, "poster_path"), "w500"),
        );
        let logo = localized_image(list(detail, "/images/logos"), language);
        put(&mut meta, "logo", tmdb_image_url(logo, "w500"));
    }
    if groups.basic_info {
        put(
            &mut meta,
            "name",
            text(detail, "title").or_else(|| text(detail, "name")),
        );
        put(&mut meta, "description", text(detail, "overview"));
        let genres: Vec<&str> = list(detail, "/genres")
            .filter_map(|genre| text(genre, "name"))
            .collect();
        put(&mut meta, "genres", genres);
        let rated = match meta.get("imdbRating") {
            Some(Value::String(rating)) => rating.trim().parse::<f64>().is_ok(),
            Some(Value::Number(_)) => true,
            _ => false,
        };
        let average = detail
            .get("vote_average")
            .and_then(Value::as_f64)
            .filter(|average| *average > 0.0 && !rated);
        put(
            &mut meta,
            "imdbRating",
            average.map(|average| format!("{average:.1}")),
        );
    }
    if groups.details {
        put(&mut meta, "status", text(detail, "status"));
        let minutes = detail
            .get("runtime")
            .and_then(Value::as_u64)
            .or_else(|| list(detail, "/episode_run_time").next()?.as_u64())
            .filter(|minutes| *minutes > 0);
        put(
            &mut meta,
            "runtime",
            minutes.map(|minutes| format_runtime(minutes as u32)),
        );
        let mut countries: Vec<&str> = list(detail, "/production_countries")
            .filter_map(|country| text(country, "name"))
            .collect();
        if countries.is_empty() {
            countries = list(detail, "/origin_country")
                .filter_map(Value::as_str)
                .collect();
        }
        put(&mut meta, "country", countries.join(", "));
        let original = text(detail, "original_language");
        let spoken = list(detail, "/spoken_languages")
            .find(|spoken| text(spoken, "iso_639_1") == original)
            .and_then(|spoken| text(spoken, "name"));
        put(&mut meta, "language", spoken.or(original));
        if let Some(rating) = age_rating(detail, language, movie)
            && let Some(extras) = extras(&mut meta)
        {
            extras.insert("certificationLocal".to_owned(), rating.into());
        }
    }
    if groups.credits {
        let people = People::new(args.get("names").unwrap_or(&null), language);
        let cast = people.cast(detail);
        let directors = people.crew(detail, |job| job.eq_ignore_ascii_case("director"));
        let writers = people.crew(detail, wrote);
        let creators: Vec<Value> = list(detail, "/created_by")
            .filter_map(|creator| people.person(creator, None))
            .collect();
        if !creators.is_empty() {
            for key in ["director", "directors"] {
                meta.remove(key);
            }
            put(&mut meta, "creator", names(&creators));
        } else if !directors.is_empty() {
            put(&mut meta, "director", names(&directors));
        }
        put(&mut meta, "writer", names(&writers));
        put(&mut meta, "cast", cast.clone());
        if let Some(extras) = extras(&mut meta) {
            if !creators.is_empty() {
                extras.remove("directors");
                extras.remove("director");
            } else {
                put(extras, "directors", directors);
            }
            put(extras, "creators", creators);
            put(extras, "writers", writers);
            put(extras, "cast", cast);
        }
    }
    if groups.productions {
        put(
            &mut meta,
            "productionCompanies",
            companies(detail, "/production_companies"),
        );
    }
    if groups.networks {
        put(&mut meta, "networks", companies(detail, "/networks"));
    }
    apply_seasons(&mut meta, args.get("seasons").unwrap_or(&null), &groups);
    if groups.trailers {
        let mut found = trailers(detail, args.get("seasonVideos").unwrap_or(&null), language);
        found.extend(
            meta.get("trailers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        put(&mut meta, "trailers", found);
    }
    Some(Value::Object(meta))
}

fn apply_seasons(meta: &mut Map<String, Value>, responses: &Value, groups: &Groups) {
    let seasons: HashMap<u64, &Value> = list(responses, "")
        .filter_map(Value::as_object)
        .flatten()
        .filter_map(|(key, season)| Some((key.strip_prefix("season/")?.parse().ok()?, season)))
        .collect();
    if seasons.is_empty() {
        return;
    }
    if groups.season_posters {
        let posters: Vec<(String, Value)> = seasons
            .iter()
            .filter_map(|(number, season)| {
                let poster = tmdb_image_url(text(season, "poster_path"), "w500")?;
                Some((number.to_string(), poster.into()))
            })
            .collect();
        if let Some(extras) = extras(meta) {
            let known = extras.entry("seasonPosters").or_insert_with(|| json!({}));
            if !known.is_object() {
                *known = json!({});
            }
            if let Some(known) = known.as_object_mut() {
                known.extend(posters);
            }
        }
    }
    if !groups.episodes {
        return;
    }
    let videos = meta.get_mut("videos").and_then(Value::as_array_mut);
    for video in videos
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        let number = |key: &str| video.get(key).and_then(Value::as_u64);
        let (Some(season), Some(episode)) = (
            number("season"),
            number("episode").or_else(|| number("number")),
        ) else {
            continue;
        };
        let Some(found) = seasons.get(&season).and_then(|season| {
            list(season, "/episodes")
                .find(|found| found.get("episode_number").and_then(Value::as_u64) == Some(episode))
        }) else {
            continue;
        };
        put(video, "title", text(found, "name"));
        put(video, "overview", text(found, "overview"));
        put(
            video,
            "thumbnail",
            tmdb_image_url(text(found, "still_path"), "w500"),
        );
        let minutes = found.get("runtime").and_then(Value::as_u64);
        put(video, "runtime", minutes.filter(|minutes| *minutes > 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continue_card_takes_the_enriched_episode_over_the_synced_one() {
        let item = continue_card(&json!({
            "item": {"id": "tt1", "lastVideoId": "tt1:3:2", "lastEpisodeThumbnail": "addon.jpg"},
            "meta": {"videos": [
                {"id": "tt1:3:1", "thumbnail": "one.jpg"},
                {"id": "tt1:3:2", "title": "Two", "thumbnail": "tmdb.jpg"}
            ]}
        }))
        .expect("card");
        assert_eq!(item["lastEpisodeThumbnail"], "tmdb.jpg");
        assert_eq!(item["lastEpisodeName"], "Two");
    }

    fn step(args: Value) -> Value {
        tmdb_enrichment_json(&args.to_string())
            .and_then(|out| serde_json::from_str(&out).ok())
            .unwrap_or(Value::Null)
    }

    fn show() -> Value {
        json!({
            "id": "tt1", "type": "series", "name": "Addon Show", "description": "Addon text",
            "imdbRating": "8.1", "director": ["Addon Director"],
            "videos": [
                {"id": "tt1:1:1", "season": 1, "episode": 1, "title": "Addon One", "released": "2020-01-01"},
                {"id": "tt1:1:2", "season": 1, "episode": 2, "title": "Addon Two"}
            ]
        })
    }

    fn detail() -> Value {
        json!({
            "id": 7, "name": "TMDB Show", "overview": "", "vote_average": 6.0, "status": "Ended",
            "number_of_seasons": 2,
            "poster_path": "/p.jpg",
            "created_by": [{"id": 1, "name": "Ada Maker"}],
            "networks": [{"id": 3, "name": "Example Network"}],
            "aggregate_credits": {"cast": [
                {"id": 9, "name": "山田", "original_name": "山田", "roles": [{"character": "Hero"}]}
            ]},
            "images": {"logos": [
                {"file_path": "/en.png", "iso_639_1": "en"},
                {"file_path": "/tr.png", "iso_639_1": "tr"}
            ]},
            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-14"}]},
            "videos": {"results": [
                {"site": "YouTube", "key": "aaaaaaaaaaa", "type": "Teaser", "name": "Teaser"},
                {"site": "YouTube", "key": "bbbbbbbbbbb", "type": "Trailer", "name": "Main"}
            ]}
        })
    }

    #[test]
    fn tmdb_values_win_and_missing_ones_keep_the_addon_value() {
        let meta = step(json!({
            "step": "apply", "meta": show(), "detail": detail(), "language": "tr-TR", "prefs": {},
            "names": {"aggregate_credits": {"cast": [{"id": 9, "name": "Yamada"}]}},
            "seasons": [{"season/1": {"poster_path": "/s1.jpg", "episodes": [
                {"episode_number": 1, "name": "TMDB One", "still_path": "/e1.jpg", "runtime": 24}
            ]}}],
            "seasonVideos": [{"season": 2, "response": {"results": [
                {"site": "YouTube", "key": "ccccccccccc", "type": "Trailer", "name": "Return"}
            ]}}]
        }));
        assert_eq!(meta["name"], "TMDB Show");
        assert_eq!(meta["description"], "Addon text");
        assert_eq!(meta["imdbRating"], "8.1");
        assert_eq!(meta["logo"], "https://image.tmdb.org/t/p/w500/tr.png");
        assert_eq!(meta["creator"][0], "Ada Maker");
        assert!(meta.get("director").is_none());
        assert_eq!(meta["cast"][0]["name"], "Yamada");
        assert_eq!(meta["cast"][0]["character"], "Hero");
        assert_eq!(meta["app_extras"]["certificationLocal"], "TV-14");
        assert_eq!(
            meta["app_extras"]["seasonPosters"]["1"],
            "https://image.tmdb.org/t/p/w500/s1.jpg"
        );
        assert_eq!(meta["videos"][0]["title"], "TMDB One");
        assert_eq!(meta["videos"][0]["released"], "2020-01-01");
        assert_eq!(meta["videos"][1]["title"], "Addon Two");
        let order: Vec<&str> = list(&meta, "/trailers")
            .filter_map(|trailer| text(trailer, "name"))
            .collect();
        assert_eq!(order, ["S2 · Return", "Main", "Teaser"]);
    }

    #[test]
    fn a_group_that_is_off_leaves_the_addon_fields_alone() {
        let meta = step(json!({
            "step": "apply", "meta": show(), "detail": detail(), "language": "en-US",
            "prefs": {"tmdbBasicInfoEnabled": false, "tmdbEnrichCastCrewEnabled": false}
        }));
        assert_eq!(meta["name"], "Addon Show");
        assert_eq!(meta["director"][0], "Addon Director");
        assert_eq!(meta["poster"], "https://image.tmdb.org/t/p/w500/p.jpg");
    }

    #[test]
    fn imdb_titles_are_looked_up_before_the_detail_request() {
        let request = |find: Value| {
            let mut args = json!({
                "step": "plan", "meta": show(), "contentType": "series", "id": "tt1",
                "apiKey": "KEY", "language": "tr", "prefs": {"tmdbLanguage": "de-DE"}
            });
            if !find.is_null() {
                args["find"] = find;
            }
            step(args)
        };
        assert!(
            request(Value::Null)["findUrl"]
                .as_str()
                .unwrap()
                .contains("3/find/tt1")
        );
        let plan = request(json!({"tv_results": [{"id": 7}]}));
        let url = plan["detailUrl"].as_str().unwrap();
        assert!(url.contains("3/tv/7?") && url.contains("language=de-DE"));
        assert_eq!(plan["seasonUrls"].as_array().unwrap().len(), 1);
        assert!(request(json!({"tv_results": []})).is_null());
    }

    #[test]
    fn switching_enrichment_off_stops_every_request() {
        let plan = step(json!({
            "step": "plan", "id": "tmdb:7", "contentType": "movie", "apiKey": "KEY",
            "language": "en", "prefs": {"tmdbEnrichmentEnabled": false}
        }));
        assert!(plan.is_null());
    }

    #[test]
    fn a_tmdb_title_without_addon_meta_is_built_from_tmdb() {
        let meta = step(json!({
            "step": "apply", "id": "tmdb:7", "contentType": "movie", "language": "en-US",
            "prefs": {"tmdbBasicInfoEnabled": false},
            "detail": {"id": 7, "title": "Example Film", "release_date": "2021-05-01", "runtime": 95}
        }));
        assert_eq!(meta["id"], "tmdb:7");
        assert_eq!(meta["name"], "Example Film");
        assert_eq!(meta["releaseInfo"], "2021");
        assert_eq!(meta["runtime"], "1h 35min");
    }
}
