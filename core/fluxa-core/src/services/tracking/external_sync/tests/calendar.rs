use super::super::*;
use serde_json::{Value, json};

#[test]
fn trakt_calendar_items_include_episode_identity() {
    let request = json!({
        "provider": "trakt",
        "shows": [{
            "first_aired": "2026-07-27T03:00:00Z",
            "show": {
                "title": "Rick and Morty",
                "ids": {"imdb": "tt2861424"},
                "images": {"poster": ["walter-r2.trakt.tv/images/shows/poster.webp"]}
            },
            "episode": {
                "season": 9,
                "number": 10,
                "title": "Episode Title",
                "images": {"screenshot": ["walter-r2.trakt.tv/images/episodes/screenshot.webp"]}
            }
        }],
        "movies": []
    });
    let result: Value =
        serde_json::from_str(&provider_calendar_items_json(&request.to_string()).unwrap()).unwrap();
    assert_eq!(result[0]["seasonNumber"], 9);
    assert_eq!(result[0]["episodeNumber"], 10);
    assert_eq!(result[0]["metaType"], "series");
    assert_eq!(
        result[0]["episodePoster"],
        "https://walter-r2.trakt.tv/images/episodes/screenshot.webp"
    );
}

#[test]
fn simkl_calendar_items_accept_number_field_variants() {
    let request = json!({
        "provider": "simkl",
        "shows": [{
            "date": "2026-07-27T03:00:00Z",
            "show": {
                "title": "Rick and Morty",
                "ids": {"imdb": "tt2861424"}
            },
            "episode": {
                "season_number": 9,
                "episode_number": 10,
                "title": "Episode Title"
            }
        }],
        "movies": []
    });
    let result: Value =
        serde_json::from_str(&provider_calendar_items_json(&request.to_string()).unwrap()).unwrap();
    assert_eq!(result[0]["seasonNumber"], 9);
    assert_eq!(result[0]["episodeNumber"], 10);
}

#[test]
fn simkl_calendar_items_accept_v2_cdn_payloads() {
    let request = json!({
        "provider": "simkl",
        "shows": {
            "calendar": [{"simkl_id": 3437, "date": "2026-07-27T04:00:00Z", "episode": {"season": 15, "episode": 10, "title": "Propane Recall"}}],
            "metadata": {"3437": {"title": "King of the Hill", "poster": "https://example.test/poster.jpg", "ids": {"imdb": "tt0118375"}}}
        },
        "movies": {"calendar": [], "metadata": {}},
        "allowedContentIds": ["tt0118375"]
    });
    let result: Value =
        serde_json::from_str(&provider_calendar_items_json(&request.to_string()).unwrap()).unwrap();
    assert_eq!(result[0]["contentId"], "tt0118375");
    assert_eq!(result[0]["seasonNumber"], 15);
    assert_eq!(result[0]["episodeNumber"], 10);
    assert_eq!(result[0]["poster"], "https://example.test/poster.jpg");
}

#[test]
fn simkl_calendar_keeps_only_library_titles_and_uses_anime_ids() {
    let request = json!({
        "provider": "simkl",
        "shows": {"calendar": [], "metadata": {}},
        "anime": {
            "calendar": [
                {"simkl_id": 7, "date": "2026-10-03T15:30:00Z", "episode": {"episode": 6, "title": "Episode 6"}},
                {"simkl_id": 8, "date": "2026-10-03T16:00:00Z", "episode": {"episode": 1}}
            ],
            "metadata": {
                "7": {"title": "Frieren", "poster": "ab/abcdef", "ids": {"simkl_id": 7, "mal": "52991", "imdb": "tt22248376"}},
                "8": {"title": "Other", "ids": {"simkl_id": 8, "mal": "1"}}
            }
        },
        "movies": {"calendar": [], "metadata": {}},
        "allowedContentIds": ["mal:52991"]
    });
    let result: Value =
        serde_json::from_str(&provider_calendar_items_json(&request.to_string()).unwrap()).unwrap();
    assert_eq!(result.as_array().unwrap().len(), 1);
    assert_eq!(result[0]["contentId"], "mal:52991");
    assert_eq!(result[0]["id"], "mal:52991:1:6");
    assert_eq!(
        result[0]["poster"],
        "https://simkl.in/posters/ab/abcdef_m.jpg"
    );
}

#[test]
fn mdblist_events_become_episode_items() {
    let items: serde_json::Value = serde_json::from_str(
        &provider_calendar_items_json(
            r#"{"provider":"mdblist","events":[{"type":"episode","start":"2026-10-01","title":"South Park","episode_title":"Episode 2","show_tmdb":2190,"season_number":29,"episode_number":2,"poster":"https://image.tmdb.org/t/p/w200/a.jpg","image":"/b.jpg","is_season_finale":false}]}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(items[0]["contentId"], "tmdb:2190");
    assert_eq!(items[0]["id"], "tmdb:2190:29:2");
    assert_eq!(
        items[0]["episodePoster"],
        "https://image.tmdb.org/t/p/w500/b.jpg"
    );
}

#[test]
fn mdblist_movie_releases_keep_their_own_event_id() {
    let items: serde_json::Value = serde_json::from_str(
        &provider_calendar_items_json(
            r#"{"provider":"mdblist","events":[{"id":"movie-969681-digital-2026-10-06","type":"movie","release_type":"digital","start":"2026-10-06","title":"Spider-Man: Brand New Day","tmdb":969681,"show_tmdb":null,"poster":"https://image.tmdb.org/t/p/w200/a.jpg"}]}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(items[0]["contentId"], "tmdb:969681");
    assert_eq!(items[0]["id"], "movie-969681-digital-2026-10-06");
    assert_eq!(items[0]["metaType"], "movie");
}

#[test]
fn anilist_airings_outside_the_month_are_skipped_and_keep_a_numeric_offset() {
    let nodes = json!([
        {"episode": 1, "airingAt": 1_796_083_199, "media": {"id": 5}},
        {"episode": 2, "airingAt": 1_796_083_200, "media": {"id": 5}},
        {"episode": 3, "airingAt": 1_798_761_599, "media": {"id": 5}},
        {"episode": 4, "airingAt": 1_798_761_600, "media": {"id": 5}},
    ]);
    let items: Value = serde_json::from_str(
        &provider_calendar_items_json(
            &json!({"provider": "anilist", "year": 2026, "month": 12, "anilist": {"airing":
            {"data": {"Page": {"airingSchedules": nodes}}}}})
            .to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    let dates: Vec<&str> = items
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["dateIso"].as_str())
        .collect();
    assert_eq!(
        dates,
        ["2026-12-01T00:00:00+00:00", "2026-12-31T23:59:59+00:00"]
    );
}
