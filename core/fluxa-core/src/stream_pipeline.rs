use crate::addons::sources::repository::{is_unsupported_source, normalize_stream};
use fluxa_aggmeta::types::Meta;
use fluxa_streamkit::format::{FormatInput, UserLists, format_stream};
use fluxa_streamkit::parse::{ParseEnv, ParseOutcome, parser_for};
use fluxa_streamkit::rules::config::{
    Criterion, DedupKey, Direction, FilterConfig, RankedExpression, SortKey,
};
use fluxa_streamkit::rules::{Pipeline, PipelineConfig, Reason};
use fluxa_streamkit::types::{
    AddonRef, EpisodeTitle, MediaType, ParsedStream, RawStream, RequestContext, SeasonInfo,
    TitleEntry,
};
use serde_json::{Value, json};

const RESOLUTIONS: [&str; 9] = [
    "2160p", "1440p", "1080p", "720p", "576p", "480p", "360p", "240p", "144p",
];
const QUALITIES: [&str; 13] = [
    "BluRay REMUX",
    "BluRay",
    "WEB-DL",
    "WEBRip",
    "HDRip",
    "HC HD-Rip",
    "DVD REMUX",
    "DVDRip",
    "HDTV",
    "CAM",
    "TS",
    "TC",
    "SCR",
];
const LOW_QUALITIES: [&str; 4] = ["CAM", "TS", "TC", "SCR"];
const NAME_TEMPLATE: &str = "{addon.name}\n{stream.resolution::default('')}";
const DESCRIPTION_TEMPLATE: &str = "{stream.filename::default('')}\n{stream.quality::default('')} {stream.size::bytes} {?👤 {stream.seeders} ?}{stream.visualTags::join(' | ')}";

fn flag(prefs: &Value, key: &str, default: bool) -> bool {
    prefs.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn text<'a>(prefs: &'a Value, key: &str) -> &'a str {
    prefs
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

pub fn enabled(prefs: &Value) -> bool {
    flag(prefs, "streamkitEnabled", false)
}

pub fn metadatakit_enabled(prefs: &Value) -> bool {
    flag(prefs, "metadatakitEnabled", false)
}

pub fn kit_addons(prefs: &Value) -> Vec<Value> {
    prefs
        .get("streamkitAddons")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn formatting(prefs: &Value) -> bool {
    flag(prefs, "streamPipelineFormat", false)
}

fn template<'a>(prefs: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    prefs
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(fallback)
}

fn csv(prefs: &Value, key: &str) -> Vec<String> {
    text(prefs, key)
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn gigabytes(prefs: &Value, key: &str) -> Option<f64> {
    text(prefs, key)
        .parse::<f64>()
        .ok()
        .filter(|value| *value > 0.0)
        .map(|value| value * 1_000_000_000.0)
}

pub fn config_from_prefs(prefs: &Value) -> PipelineConfig {
    let mut config: PipelineConfig =
        serde_json::from_str(text(prefs, "streamkitConfig")).unwrap_or_default();
    let filters = &mut config.filters;
    let floor = RESOLUTIONS
        .iter()
        .position(|name| *name == text(prefs, "streamMinResolution"));
    if let Some(floor) = floor {
        filters.resolutions.excluded = RESOLUTIONS
            .iter()
            .skip(floor + 1)
            .map(|name| (*name).to_owned())
            .collect();
    }
    if flag(prefs, "streamHideLowQuality", false) {
        filters.qualities.excluded = LOW_QUALITIES
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
    }
    if filters.resolutions.preferred.is_empty() {
        filters.resolutions.preferred = RESOLUTIONS.iter().map(|item| (*item).to_owned()).collect();
    }
    if filters.qualities.preferred.is_empty() {
        filters.qualities.preferred = QUALITIES.iter().map(|item| (*item).to_owned()).collect();
    }
    if flag(prefs, "streamHideUncached", false) {
        filters.exclude_uncached = true;
    }
    let (excluded, preferred) = (
        csv(prefs, "streamExcludedLanguages"),
        csv(prefs, "streamPreferredLanguages"),
    );
    if !excluded.is_empty() {
        filters.languages.excluded = excluded;
    }
    if !preferred.is_empty() {
        filters.languages.preferred = preferred;
    }
    let keywords = csv(prefs, "streamExcludedKeywords");
    if !keywords.is_empty() {
        filters.keywords.excluded = keywords;
    }
    if let Some(max) = gigabytes(prefs, "streamMaxSizeGb") {
        filters.size.global.global.max = Some(max);
    }
    if let Some(min) = gigabytes(prefs, "streamMinSizeGb") {
        filters.size.global.global.min = Some(min);
    }
    if let Some(min) = text(prefs, "streamMinSeeders")
        .parse::<f64>()
        .ok()
        .filter(|value| *value > 0.0)
    {
        filters.seeders.required.min = Some(min);
    }
    let expressions = &mut filters.expressions;
    let excluded = list_expressions(text(prefs, "streamExcludedExpression"));
    if !excluded.is_empty() {
        expressions.excluded = excluded;
    }
    let ranked = list_expressions(text(prefs, "streamPreferredExpression"));
    if !ranked.is_empty() {
        expressions.ranked = ranked
            .into_iter()
            .map(|expression| RankedExpression {
                expression,
                score: 100.0,
                enabled: true,
            })
            .collect();
    }

    if flag(prefs, "streamDedupe", false) {
        config.deduplicator.enabled = true;
    }
    let keys: Vec<DedupKey> = match text(prefs, "streamDedupeBy") {
        "hash" => vec![DedupKey::InfoHash],
        "filename" => vec![DedupKey::Filename],
        "similar" => vec![DedupKey::SmartDetect],
        "combined" => vec![DedupKey::Filename, DedupKey::InfoHash],
        _ => Vec::new(),
    };
    if !keys.is_empty() {
        config.deduplicator.keys = keys;
    }

    let keys: &[SortKey] = match text(prefs, "streamSortOrder") {
        "quality" => &[SortKey::Resolution, SortKey::Quality, SortKey::Size],
        "size" => &[SortKey::Size],
        "seeders" => &[SortKey::Seeders, SortKey::Resolution],
        "language" => &[SortKey::Language, SortKey::Resolution],
        "newest" => &[SortKey::Age],
        "bitrate" => &[SortKey::Bitrate, SortKey::Resolution],
        _ => &[],
    };
    let mut criteria = Vec::new();
    if flag(prefs, "streamPreferCached", false) {
        criteria.push(Criterion {
            key: SortKey::Cached,
            direction: Direction::Desc,
        });
    }
    if !config.filters.expressions.ranked.is_empty() {
        criteria.push(Criterion {
            key: SortKey::StreamExpressionScore,
            direction: Direction::Desc,
        });
    }
    criteria.extend(keys.iter().map(|key| Criterion {
        key: *key,
        direction: if *key == SortKey::Age {
            Direction::Asc
        } else {
            Direction::Desc
        },
    }));
    if !criteria.is_empty() {
        config.sort.global.global = criteria;
    }

    if let Some(limit) = text(prefs, "streamLimit").parse().ok().filter(|n| *n > 0) {
        config.limits.global = Some(limit);
    }
    config
}

fn list_expressions(source: &str) -> Vec<String> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn invalid_expressions(prefs: &Value) -> Vec<String> {
    Pipeline::new(config_from_prefs(prefs))
        .validate()
        .into_iter()
        .map(|(source, _)| source)
        .collect()
}

fn episode_ids(id: &str) -> (Option<u32>, Option<u32>) {
    if crate::catalog::identity::anime_episode(id).is_some() {
        return (None, None);
    }
    crate::parse_episode_locator(id).map_or((None, None), |(_, season, episode)| {
        (u32::try_from(season).ok(), u32::try_from(episode).ok())
    })
}

fn runtime_minutes(text: &str) -> Option<u32> {
    let mut total = 0u32;
    let mut number = 0u32;
    for c in text.chars() {
        if let Some(digit) = c.to_digit(10) {
            number = number.saturating_mul(10).saturating_add(digit);
        } else if c == 'h' {
            total = total.saturating_add(number.saturating_mul(60));
            number = 0;
        } else if c == 'm' {
            total = total.saturating_add(number);
            number = 0;
        }
    }
    Some(total.saturating_add(number)).filter(|minutes| *minutes > 0)
}

pub fn request_context(kind: &str, id: &str, meta: Option<&Meta>) -> RequestContext {
    let series = matches!(kind, "series" | "tv" | "show" | "anime");
    let mut context = RequestContext {
        media_type: if series {
            MediaType::Series
        } else {
            MediaType::Movie
        },
        ..RequestContext::default()
    };
    if series {
        (context.season, context.episode) = episode_ids(id);
    }
    let Some(meta) = meta else {
        return context;
    };
    context.is_anime = kind == "anime"
        || ["mal:", "kitsu:", "anilist:", "anidb:"]
            .iter()
            .any(|prefix| id.starts_with(prefix))
        || meta.p_mal.is_some()
        || meta.p_kitsu.is_some()
        || meta.p_anilist.is_some();
    if !meta.name.trim().is_empty() {
        context.titles.push(TitleEntry {
            title: meta.name.clone(),
            language: None,
        });
    }
    context.original_language = meta.original_language.clone();
    if let Some(original) = meta
        .original_name
        .as_ref()
        .filter(|name| **name != meta.name)
    {
        context.titles.push(TitleEntry {
            title: original.clone(),
            language: meta.original_language.clone(),
        });
    }
    context.runtime = runtime_minutes(&meta.runtime);
    context.year_end = meta
        .release_info
        .rsplit_once(['-', '–'])
        .and_then(|(_, year)| year.trim().parse().ok());
    context.year = meta
        .year
        .get(..4)
        .and_then(|year| year.parse().ok())
        .or_else(|| {
            meta.release_info
                .get(..4)
                .and_then(|year| year.parse().ok())
        });
    let today = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs() / 86_400).ok())
        .unwrap_or(0);
    let days_ago = |date: &str| {
        let day = jiff::civil::Date::strptime("%Y-%m-%d", date.get(..10)?).ok()?;
        let since_epoch = day.since(jiff::civil::date(1970, 1, 1)).ok()?;
        Some(today - i64::from(since_epoch.get_days()))
    };
    context.days_since_release = meta.released.as_deref().and_then(days_ago);
    context.digital_release_days = meta
        .app_extras
        .digital_releases
        .iter()
        .filter_map(|date| days_ago(date))
        .collect();
    context.genres = meta.genres.clone();
    context.country = Some(meta.country.clone()).filter(|country| !country.is_empty());
    if let (Some(videos), Some(season), Some(episode)) =
        (&meta.videos, context.season, context.episode)
    {
        let mut ordered: Vec<_> = videos.iter().filter(|video| video.season > 0).collect();
        ordered.sort_by_key(|video| (video.season, video.episode));
        let aired: Vec<Option<i64>> = ordered
            .iter()
            .map(|video| video.released.as_deref().and_then(days_ago))
            .collect();
        for video in &ordered {
            match context.seasons.last_mut() {
                Some(last) if last.season_number == video.season => last.episode_count += 1,
                _ => context.seasons.push(SeasonInfo {
                    season_number: video.season,
                    episode_count: 1,
                }),
            }
        }
        context.days_since_first_aired = aired.iter().flatten().copied().max();
        context.days_since_last_aired = aired
            .iter()
            .flatten()
            .copied()
            .filter(|days| *days >= 0)
            .min();
        let latest = context.seasons.last().map(|info| info.season_number);
        context.ongoing_season = ordered
            .iter()
            .zip(&aired)
            .any(|(video, days)| Some(video.season) == latest && days.is_some_and(|d| d < 0));
        context.season_year = ordered
            .iter()
            .find(|video| video.season == season)
            .and_then(|video| video.released.as_deref()?.get(..4)?.parse().ok());
        if let Some(index) = ordered
            .iter()
            .position(|video| video.season == season && video.episode == episode)
        {
            let current = ordered[index];
            context.absolute_episode = u32::try_from(index + 1).ok();
            context.tvdb_season = current.tvdb_season;
            context.days_since_episode = aired[index];
            context.has_next_episode = index + 1 < ordered.len();
            context.days_until_next_episode = aired
                .get(index + 1)
                .copied()
                .flatten()
                .filter(|days| *days <= 0)
                .map(|days| -days);
            if let Some(minutes) = current.runtime.as_deref().and_then(runtime_minutes) {
                context.runtime = Some(minutes);
            }
            if !current.title.is_empty() {
                context.episode_titles.push(EpisodeTitle {
                    title: current.title.clone(),
                    language: None,
                });
            }
            if let Some(date) = current.released.as_deref().and_then(|date| date.get(..10)) {
                context.episode_air_dates.push(date.to_owned());
            }
        }
    }
    context
}

pub struct Outcome {
    pub streams: Vec<Value>,
    pub removed: Vec<(Reason, Value)>,
}

pub fn hidden_group(reason: Reason) -> &'static str {
    match reason {
        Reason::Duplicate => "duplicate",
        Reason::Limit => "limit",
        Reason::Resolution
        | Reason::Quality
        | Reason::Encode
        | Reason::VisualTag
        | Reason::AudioTag
        | Reason::AudioChannel => "quality",
        Reason::Language | Reason::Subtitle => "language",
        Reason::Size | Reason::Bitrate => "size",
        Reason::Uncached | Reason::Cached => "cache",
        _ => "rules",
    }
}

pub fn parse_values(streams: Vec<Value>, addon: &str) -> Vec<ParsedStream> {
    let reference = AddonRef {
        instance_id: addon.to_owned(),
        name: addon.to_owned(),
        ..AddonRef::default()
    };
    let parser = parser_for("");
    let env = ParseEnv {
        now_ms: web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0)),
    };
    let mut sequence = 0;
    streams
        .into_iter()
        .filter_map(|value| {
            let name = value
                .get("addonName")
                .and_then(Value::as_str)
                .unwrap_or(addon)
                .to_owned();
            let mut owner = reference.clone();
            owner.instance_id = name.clone();
            owner.name = name;
            let raw: RawStream = serde_json::from_value(value).ok()?;
            match parser.parse(raw, &owner, &mut sequence, &env) {
                Ok(ParseOutcome::Stream(stream)) => Some(*stream),
                _ => None,
            }
        })
        .collect()
}

fn user_lists(prefs: &Value, filters: &FilterConfig) -> UserLists {
    let own: PipelineConfig =
        serde_json::from_str(text(prefs, "streamkitConfig")).unwrap_or_default();
    UserLists {
        languages: filters.languages.preferred.clone(),
        resolutions: own.filters.resolutions.preferred,
        qualities: own.filters.qualities.preferred,
        visual_tags: filters.visual_tags.preferred.clone(),
        audio_tags: filters.audio_tags.preferred.clone(),
        audio_channels: filters.audio_channels.preferred.clone(),
    }
}

pub fn run(prefs: &Value, context: &RequestContext, parsed: Vec<ParsedStream>) -> Outcome {
    let pipeline = Pipeline::new(config_from_prefs(prefs));
    let originals: std::collections::HashMap<String, ParsedStream> = parsed
        .iter()
        .map(|stream| (stream.id.clone(), stream.clone()))
        .collect();
    let output = pipeline.run(context, parsed);
    let format = formatting(prefs);
    let user = user_lists(prefs, &pipeline.config().filters);
    let usenet = prefs.get("usenetReady").and_then(Value::as_bool) == Some(true);
    let kit_name = prefs
        .get("streamkitName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let present = |stream: &ParsedStream| -> Option<Value> {
        let mut value = normalize_stream(stream.original.clone()?, &stream.addon.name);
        value[crate::debrid::FROM_STREAMKIT] = json!(true);
        if is_unsupported_source(&value, usenet) {
            return None;
        }
        if let Some(name) = kit_name {
            value["addonName"] = json!(name);
        }
        if format {
            let formatted = format_stream(
                template(prefs, "streamFormatName", NAME_TEMPLATE),
                template(prefs, "streamFormatDescription", DESCRIPTION_TEMPLATE),
                &FormatInput {
                    stream,
                    request: context,
                    addon_name: &stream.addon.name,
                    user: &user,
                },
            );
            value["name"] = json!(formatted.name.trim());
            value["description"] = json!(formatted.description.trim());
        }
        if stream.is_cached() == Some(true) {
            let name = value["name"].as_str().unwrap_or_default();
            value["name"] = json!(format!("⚡ {name}").trim().to_owned());
        }
        Some(value)
    };
    let streams = output.streams.iter().filter_map(&present).collect();
    let removed = output
        .removed
        .into_iter()
        .filter_map(|removal| {
            let value = present(originals.get(&removal.stream_id)?)?;
            Some((removal.reason, value))
        })
        .collect();
    Outcome { streams, removed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxa_streamkit::types::{AddonRef, StreamType};

    fn stream(id: &str, resolution: &str, filename: &str) -> ParsedStream {
        let addon = AddonRef {
            instance_id: "addon".into(),
            name: "Example".into(),
            ..AddonRef::default()
        };
        let mut stream = ParsedStream::blank(id, addon, StreamType::Http);
        stream.url = Some(format!("https://cdn.example/{id}.mkv"));
        stream.filename = Some(filename.into());
        stream.parsed.resolution = Some(resolution.into());
        stream.original = Some(json!({"url": stream.url, "name": id}));
        stream
    }

    #[test]
    fn streams_carry_the_kit_name_when_one_is_set() {
        let prefs = json!({"streamkitName": " My Streams "});
        let outcome = run(
            &prefs,
            &RequestContext::default(),
            vec![stream("a", "1080p", "A.1080p.mkv")],
        );
        assert_eq!(outcome.streams[0]["addonName"], "My Streams");
        assert!(crate::debrid::from_streamkit(&outcome.streams[0]));
    }

    #[test]
    fn excluded_resolution_is_removed_and_reported() {
        let prefs = json!({"streamMinResolution": "720p"});
        let outcome = run(
            &prefs,
            &RequestContext::default(),
            vec![
                stream("a", "1080p", "A.1080p.mkv"),
                stream("b", "480p", "B.480p.mkv"),
            ],
        );
        assert_eq!(outcome.streams.len(), 1);
        assert_eq!(outcome.removed.len(), 1);
        assert_eq!(outcome.removed[0].1["name"], "b");
        assert_eq!(hidden_group(outcome.removed[0].0), "quality");
    }

    #[test]
    fn default_prefs_keep_addon_order() {
        let outcome = run(
            &json!({}),
            &RequestContext::default(),
            vec![
                stream("a", "720p", "A.720p.mkv"),
                stream("b", "2160p", "B.2160p.mkv"),
            ],
        );
        assert_eq!(outcome.streams[0]["name"], "a");
    }

    #[test]
    fn quality_order_puts_highest_resolution_first() {
        let outcome = run(
            &json!({"streamSortOrder": "quality"}),
            &RequestContext::default(),
            vec![
                stream("a", "720p", "A.720p.mkv"),
                stream("b", "2160p", "B.2160p.mkv"),
            ],
        );
        assert_eq!(outcome.streams[0]["name"], "b");
    }

    #[test]
    fn limit_truncates_the_list() {
        let outcome = run(
            &json!({"streamLimit": "1"}),
            &RequestContext::default(),
            vec![
                stream("a", "720p", "A.720p.mkv"),
                stream("b", "2160p", "B.2160p.mkv"),
            ],
        );
        assert_eq!(outcome.streams.len(), 1);
    }

    #[test]
    fn uncached_sources_can_be_hidden() {
        let mut cold = stream("a", "1080p", "A.1080p.mkv");
        cold.service = Some(fluxa_streamkit::types::ServiceRef {
            id: "torbox".into(),
            cached: false,
        });
        let outcome = run(
            &json!({"streamHideUncached": true}),
            &RequestContext::default(),
            vec![cold, stream("b", "720p", "B.720p.mkv")],
        );
        assert_eq!(outcome.streams.len(), 1);
    }

    #[test]
    fn full_config_json_is_used_as_the_base() {
        let prefs = json!({"streamkitConfig": r#"{"limits":{"global":1}}"#});
        let outcome = run(
            &prefs,
            &RequestContext::default(),
            vec![
                stream("a", "720p", "A.720p.mkv"),
                stream("b", "2160p", "B.2160p.mkv"),
            ],
        );
        assert_eq!(outcome.streams.len(), 1);
    }

    #[test]
    fn custom_templates_replace_the_default_lines() {
        let prefs = json!({
            "streamPipelineFormat": true,
            "streamFormatName": "{stream.resolution}",
            "streamFormatDescription": "custom"
        });
        let outcome = run(
            &prefs,
            &RequestContext::default(),
            vec![stream("a", "1080p", "A.1080p.mkv")],
        );
        assert_eq!(outcome.streams[0]["name"], "1080p");
        assert_eq!(outcome.streams[0]["description"], "custom");
    }

    #[test]
    fn cached_sources_get_a_badge() {
        let mut hot = stream("a", "1080p", "A.1080p.mkv");
        hot.service = Some(fluxa_streamkit::types::ServiceRef {
            id: "torbox".into(),
            cached: true,
        });
        let outcome = run(&json!({}), &RequestContext::default(), vec![hot]);
        assert!(
            outcome.streams[0]["name"]
                .as_str()
                .unwrap()
                .starts_with('⚡')
        );
    }

    #[test]
    fn episode_comes_from_the_request_id() {
        let context = request_context("series", "tt0944947:2:5", None);
        assert_eq!((context.season, context.episode), (Some(2), Some(5)));
    }

    #[test]
    fn context_describes_the_episode_and_what_follows() {
        let meta: Meta = serde_json::from_value(json!({
            "name": "Example Show",
            "_originalName": "Ejemplo",
            "_originalLanguage": "es",
            "releaseInfo": "2001-2002",
            "runtime": "1h 2min",
            "videos": [
                {"season": 1, "episode": 1, "title": "Pilot", "released": "2001-01-01T00:00:00Z"},
                {"season": 1, "episode": 2, "title": "Second", "released": "2001-01-08T00:00:00Z"}
            ]
        }))
        .unwrap();
        let context = request_context("series", "tt0000001:1:1", Some(&meta));
        assert_eq!(context.runtime, Some(62));
        assert_eq!(context.original_language.as_deref(), Some("es"));
        assert_eq!(context.titles.len(), 2);
        assert_eq!(context.year_end, Some(2002));
        assert_eq!(context.episode_titles[0].title, "Pilot");
        assert!(context.has_next_episode);
        assert!(!context.ongoing_season);
    }

    #[test]
    fn formatted_lines_replace_name_and_description() {
        let outcome = run(
            &json!({"streamPipelineFormat": true}),
            &RequestContext::default(),
            vec![stream("a", "1080p", "A.1080p.mkv")],
        );
        assert!(
            outcome.streams[0]["name"]
                .as_str()
                .unwrap_or_default()
                .contains("1080p")
        );
    }

    #[test]
    fn parsed_addon_streams_sort_by_resolution() {
        let streams = vec![
            json!({"name": "A", "title": "Movie.1994.1080p.BluRay.x265-GRP.mkv\n1080p BluRay", "url": "https://cdn.example/b.mkv"}),
            json!({"name": "A", "title": "Movie.1994.2160p.REMUX.HDR-GRP.mkv\n2160p REMUX", "url": "https://cdn.example/c.mkv"}),
            json!({"name": "A", "title": "Movie.1994.720p.HDTV.x264-GRP.mkv\n720p HDTV", "url": "https://cdn.example/d.mkv"}),
        ];
        let outcome = run(
            &json!({"streamSortOrder": "quality"}),
            &RequestContext::default(),
            parse_values(streams, "A"),
        );
        let urls: Vec<_> = outcome
            .streams
            .iter()
            .map(|s| s["url"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(urls[0], "https://cdn.example/c.mkv", "{urls:?}");
    }
}
