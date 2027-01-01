mod mentions;
mod speakers;
mod tick;
mod toast;
mod tracks;

pub(crate) use mentions::player_mentions_json;
pub(crate) use speakers::player_speakers_step_json;
pub(crate) use tick::player_tick_plan_json;
pub(crate) use toast::player_toast_plan_json;
pub(crate) use tracks::player_track_plan_json;

use crate::player::segments::{listening_plan, reconcile_with_chapters, settle_with_themes};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const CARD_KINDS: [&str; 3] = ["intro", "recap", "outro"];
const MIN_CHAPTER_FRACTION: f64 = 0.004;
const POST_CREDITS_MS: i64 = 45_000;
const NEXT_CARD_LEAD_MS: i64 = 50_000;
const SCENE_CARD_LEAD_MS: i64 = 10_000;
const SKIP_LEAD_MS: i64 = 400;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Chapter {
    title: String,
    start_ms: i64,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Segment {
    #[serde(rename = "type")]
    kind: String,
    start_time: i64,
    end_time: i64,
    #[serde(default)]
    scene_end: Option<i64>,
    #[serde(default)]
    provider: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct NextEpisode {
    title: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    thumbnail: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OverlayPrefs {
    auto_skip_intro: bool,
    auto_play_next_episode: bool,
    next_episode_threshold_percent: f64,
    auto_play_countdown_secs: i64,
    still_watching_episodes: i64,
    use_skip_segments: bool,
    use_chapter_skip: bool,
}

impl Default for OverlayPrefs {
    fn default() -> Self {
        Self {
            auto_skip_intro: false,
            auto_play_next_episode: true,
            next_episode_threshold_percent: 90.0,
            auto_play_countdown_secs: 7,
            still_watching_episodes: 0,
            use_skip_segments: true,
            use_chapter_skip: true,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OverlayInput {
    position_ms: i64,
    duration_ms: i64,
    chapters: Vec<Chapter>,
    segments: Vec<Value>,
    next_episode: Option<NextEpisode>,
    prefs: OverlayPrefs,
    dismissed: Vec<String>,
    next_dismissed: bool,
    autoplayed: i64,
    anime: bool,
    themes: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChapterSpan {
    start_ms: i64,
    start_fraction: f64,
    end_fraction: f64,
    title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SkipCard {
    kind: String,
    start_ms: i64,
    end_ms: i64,
    seek_to_ms: i64,
    auto: bool,
    provider: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentSpan {
    kind: String,
    start_fraction: f64,
    end_fraction: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NextCard {
    title: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    thumbnail: Option<String>,
    remaining_ms: i64,
    countdown_secs: i64,
    auto_play: bool,
    still_watching: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OverlayPlan {
    chapters: Vec<ChapterSpan>,
    segments: Vec<SegmentSpan>,
    skip: Option<SkipCard>,
    next: Option<NextCard>,
    listen: Vec<Value>,
}

pub(crate) fn player_overlay_plan_json(input: &str) -> Option<String> {
    let input: OverlayInput = serde_json::from_str(input).ok()?;
    let duration = input.duration_ms.max(0);
    let next = next_card(&input, duration);
    let skip = skip_card(&input, duration).filter(|skip| next.is_none() || skip.kind != "outro");
    let plan = OverlayPlan {
        chapters: chapter_spans(&input.chapters, duration),
        segments: segment_spans(&input, duration),
        skip,
        next,
        listen: listen(&input, duration),
    };
    serde_json::to_string(&plan).ok()
}

fn chapter_spans(chapters: &[Chapter], duration: i64) -> Vec<ChapterSpan> {
    if duration <= 0 {
        return Vec::new();
    }
    let mut starts: Vec<&Chapter> = chapters
        .iter()
        .filter(|chapter| chapter.start_ms >= 0 && chapter.start_ms < duration)
        .collect();
    starts.sort_by_key(|chapter| chapter.start_ms);
    starts.dedup_by_key(|chapter| chapter.start_ms);
    let fraction = |ms: i64| ms as f64 / duration as f64;
    let mut spans: Vec<ChapterSpan> = Vec::new();
    for (index, chapter) in starts.iter().enumerate() {
        let end = starts
            .get(index + 1)
            .map(|next| next.start_ms)
            .unwrap_or(duration);
        let (start_fraction, end_fraction) = (fraction(chapter.start_ms), fraction(end));
        if end_fraction - start_fraction < MIN_CHAPTER_FRACTION {
            if let Some(last) = spans.last_mut() {
                last.end_fraction = end_fraction;
            }
            continue;
        }
        spans.push(ChapterSpan {
            start_ms: chapter.start_ms,
            start_fraction,
            end_fraction,
            title: chapter.title.trim().to_string(),
        });
    }
    if let Some(first) = spans.first_mut() {
        first.start_fraction = 0.0;
    }
    spans
}

fn chapter_starts(input: &OverlayInput) -> Vec<(i64, &str)> {
    input
        .chapters
        .iter()
        .filter(|_| input.prefs.use_chapter_skip)
        .map(|chapter| (chapter.start_ms, chapter.title.as_str()))
        .collect()
}

fn settled(input: &OverlayInput, duration: i64) -> Vec<Value> {
    let chapters = chapter_starts(input);
    let merged = reconcile_with_chapters(input.segments.clone(), &chapters, duration, input.anime);
    settle_with_themes(merged, &input.segments, &input.themes, &chapters, duration)
}

fn merged_segments(input: &OverlayInput, duration: i64) -> Vec<Segment> {
    settled(input, duration)
        .into_iter()
        .filter_map(|value| serde_json::from_value::<Segment>(value).ok())
        .filter(|segment| segment.end_time > segment.start_time)
        .collect()
}

fn listen(input: &OverlayInput, duration: i64) -> Vec<Value> {
    if !input.anime || duration <= 0 || !input.prefs.use_skip_segments {
        return Vec::new();
    }
    let merged = settled(input, duration);
    listening_plan(&merged, &input.segments, &chapter_starts(input), duration)
}

fn card_segments(input: &OverlayInput, duration: i64) -> Vec<Segment> {
    let mut segments = merged_segments(input, duration);
    segments.retain(|segment| CARD_KINDS.contains(&segment.kind.as_str()));
    segments
}

fn segment_spans(input: &OverlayInput, duration: i64) -> Vec<SegmentSpan> {
    if duration <= 0 || !input.prefs.use_skip_segments {
        return Vec::new();
    }
    let fraction = |ms: i64| (ms as f64 / duration as f64).clamp(0.0, 1.0);
    card_segments(input, duration)
        .into_iter()
        .map(|segment| SegmentSpan {
            start_fraction: fraction(segment.start_time),
            end_fraction: fraction(segment.end_time),
            kind: segment.kind,
        })
        .collect()
}

fn skip_card(input: &OverlayInput, duration: i64) -> Option<SkipCard> {
    if !input.prefs.use_skip_segments {
        return None;
    }
    let position = input.position_ms;
    card_segments(input, duration)
        .into_iter()
        .filter(|segment| !input.dismissed.contains(&segment.kind))
        .find(|segment| {
            position >= segment.start_time && position < segment.end_time - SKIP_LEAD_MS
        })
        .map(|segment| SkipCard {
            auto: segment.kind == "intro" && input.prefs.auto_skip_intro,
            seek_to_ms: segment.end_time,
            start_ms: segment.start_time,
            end_ms: segment.end_time,
            provider: segment.provider,
            kind: segment.kind,
        })
}

fn next_card(input: &OverlayInput, duration: i64) -> Option<NextCard> {
    let next = input.next_episode.as_ref()?;
    if input.next_dismissed || duration <= 0 {
        return None;
    }
    let segments = merged_segments(input, duration);
    let outro = segments
        .iter()
        .filter(|segment| segment.kind == "outro" && segment.start_time > duration / 2)
        .min_by_key(|segment| segment.start_time);
    let threshold_ms =
        (duration as f64 * input.prefs.next_episode_threshold_percent / 100.0) as i64;
    let fallback = threshold_ms.max(duration - NEXT_CARD_LEAD_MS);
    let preview_ms: i64 = segments
        .iter()
        .filter(|segment| segment.kind == "preview")
        .map(|segment| segment.end_time - segment.start_time)
        .sum();
    let show_at = match outro {
        Some(Segment {
            scene_end: Some(end),
            ..
        }) => (*end).min(duration - SCENE_CARD_LEAD_MS),
        Some(outro) if duration - outro.end_time - preview_ms > POST_CREDITS_MS => {
            fallback.max(outro.end_time)
        }
        Some(outro) => outro.start_time,
        None => fallback,
    };
    let still_watching = asks_still_watching(input);
    (input.position_ms >= show_at).then(|| NextCard {
        title: next.title.clone(),
        season: next.season,
        episode: next.episode,
        thumbnail: next.thumbnail.clone(),
        remaining_ms: (duration - input.position_ms).max(0),
        countdown_secs: input.prefs.auto_play_countdown_secs.clamp(1, 60),
        auto_play: input.prefs.auto_play_next_episode && !still_watching,
        still_watching,
    })
}

fn asks_still_watching(input: &OverlayInput) -> bool {
    let limit = input.prefs.still_watching_episodes;
    input.prefs.auto_play_next_episode && limit > 0 && input.autoplayed >= limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan(input: Value) -> Value {
        serde_json::from_str(&player_overlay_plan_json(&input.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn chapters_cover_the_bar_and_tiny_ones_merge() {
        let result = plan(json!({
            "durationMs": 1000000,
            "chapters": [
                {"startMs": 0, "title": "Opening"},
                {"startMs": 100000, "title": "Part A"},
                {"startMs": 101000, "title": "Blip"},
                {"startMs": 600000, "title": "Part B"}
            ]
        }));
        let chapters = result["chapters"].as_array().unwrap();
        assert_eq!(chapters.len(), 3);
        assert_eq!(chapters[1]["endFraction"], 0.6);
        assert_eq!(chapters[0]["startFraction"], 0.0);
        assert_eq!(chapters[2]["endFraction"], 1.0);
    }

    #[test]
    fn skip_card_appears_inside_segment_only() {
        let segments = json!([{"type": "intro", "startTime": 30000, "endTime": 90000}]);
        let inside =
            plan(json!({"positionMs": 45000, "durationMs": 1500000, "segments": segments}));
        assert_eq!(inside["skip"]["kind"], "intro");
        assert_eq!(inside["skip"]["seekToMs"], 90000);
        let before =
            plan(json!({"positionMs": 10000, "durationMs": 1500000, "segments": segments}));
        assert!(before["skip"].is_null());
        let dismissed = plan(json!({
            "positionMs": 45000, "durationMs": 1500000,
            "segments": segments, "dismissed": ["intro"]
        }));
        assert!(dismissed["skip"].is_null());
    }

    #[test]
    fn skip_card_and_spans_carry_provider_and_fractions() {
        let segments = json!([{
            "type": "intro", "startTime": 100000, "endTime": 200000, "provider": "IntroDB"
        }]);
        let result =
            plan(json!({"positionMs": 150000, "durationMs": 1000000, "segments": segments}));
        assert_eq!(result["skip"]["provider"], "IntroDB");
        assert_eq!(result["segments"][0]["startFraction"], 0.1);
        assert_eq!(result["segments"][0]["endFraction"], 0.2);
    }

    #[test]
    fn chapters_offer_no_skip_once_chapter_skip_is_off() {
        let input = |enabled: bool| {
            json!({
                "positionMs": 10000, "durationMs": 1500000,
                "chapters": [
                    {"title": "Intro", "startMs": 0},
                    {"title": "Episode", "startMs": 90000}
                ],
                "prefs": {"useChapterSkip": enabled}
            })
        };
        assert_eq!(plan(input(true))["skip"]["kind"], "intro");
        let off = plan(input(false));
        assert!(off["skip"].is_null());
        assert_eq!(off["chapters"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn auto_skip_only_applies_to_intro() {
        let segments = json!([
            {"type": "intro", "startTime": 0, "endTime": 60000},
            {"type": "recap", "startTime": 60000, "endTime": 120000}
        ]);
        let intro = plan(json!({
            "positionMs": 1000, "durationMs": 1500000,
            "segments": segments, "prefs": {"autoSkipIntro": true}
        }));
        assert_eq!(intro["skip"]["auto"], true);
        let recap = plan(json!({
            "positionMs": 70000, "durationMs": 1500000,
            "segments": segments, "prefs": {"autoSkipIntro": true}
        }));
        assert_eq!(recap["skip"]["auto"], false);
    }

    #[test]
    fn next_card_replaces_outro_skip() {
        let result = plan(json!({
            "positionMs": 1400000, "durationMs": 1500000,
            "segments": [{"type": "outro", "startTime": 1380000, "endTime": 1500000}],
            "nextEpisode": {"title": "Pilot", "season": 1, "episode": 2}
        }));
        assert_eq!(result["next"]["episode"], 2);
        assert!(result["skip"].is_null());
    }

    #[test]
    fn next_card_waits_out_a_post_credits_scene() {
        let segments = json!([{"type": "outro", "startTime": 1300000, "endTime": 1400000}]);
        let during_credits = plan(json!({
            "positionMs": 1350000, "durationMs": 1500000,
            "segments": segments, "nextEpisode": {"title": "Pilot"}
        }));
        assert!(during_credits["next"].is_null());
        let after_scene_starts = plan(json!({
            "positionMs": 1460000, "durationMs": 1500000,
            "segments": segments, "nextEpisode": {"title": "Pilot"}
        }));
        assert_eq!(after_scene_starts["next"]["title"], "Pilot");
    }

    #[test]
    fn next_card_never_covers_the_story() {
        let shows_at = |seconds: i64, segments: Value| {
            let result = plan(json!({
                "positionMs": seconds * 1000, "durationMs": 1440000,
                "segments": segments, "nextEpisode": {"title": "Pilot"}
            }));
            !result["next"].is_null()
        };
        assert!(!shows_at(1385, json!([])));
        assert!(shows_at(1391, json!([])));
        let outro = json!([{"type": "outro", "startTime": 1330000, "endTime": 1420000}]);
        assert!(!shows_at(1325, outro.clone()));
        assert!(shows_at(1331, outro));
    }

    #[test]
    fn next_card_waits_for_a_named_epilogue() {
        let next_at = |seconds: i64| {
            plan(json!({
                "positionMs": seconds * 1000, "durationMs": 1435000,
                "chapters": [
                    {"title": "Part A", "startMs": 0},
                    {"title": "Ending", "startMs": 1274000},
                    {"title": "Epilogue", "startMs": 1364000},
                    {"title": "Preview", "startMs": 1424000}
                ],
                "nextEpisode": {"title": "Pilot"}
            }))["next"]
                .clone()
        };
        assert!(next_at(1400).is_null());
        assert_eq!(next_at(1425)["title"], "Pilot");
    }

    #[test]
    fn next_card_waits_for_threshold() {
        let early = plan(json!({
            "positionMs": 500000, "durationMs": 1500000,
            "nextEpisode": {"title": "Pilot"}
        }));
        assert!(early["next"].is_null());
        let late = plan(json!({
            "positionMs": 1460000, "durationMs": 1500000,
            "nextEpisode": {"title": "Pilot"}
        }));
        assert_eq!(late["next"]["countdownSecs"], 7);
    }

    #[test]
    fn next_card_asks_after_enough_untouched_episodes() {
        let next = |autoplayed: i64, prefs: Value| {
            plan(json!({
                "positionMs": 1460000, "durationMs": 1500000,
                "nextEpisode": {"title": "Pilot"},
                "autoplayed": autoplayed, "prefs": prefs
            }))["next"]
                .clone()
        };
        let asks = json!({"stillWatchingEpisodes": 3});
        assert_eq!(next(2, asks.clone())["autoPlay"], true);
        assert_eq!(next(2, asks.clone())["stillWatching"], false);
        assert_eq!(next(3, asks.clone())["autoPlay"], false);
        assert_eq!(next(3, asks)["stillWatching"], true);
        assert_eq!(next(50, json!({}))["autoPlay"], true);
        let manual = json!({"stillWatchingEpisodes": 3, "autoPlayNextEpisode": false});
        assert_eq!(next(3, manual)["stillWatching"], false);
    }
}
