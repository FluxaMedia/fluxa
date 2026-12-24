use super::*;
use serde_json::{Value, json};

#[test]
fn simkl_library_items_share_watchlist_metadata_mapping() {
    let items = simkl_library_to_items_json(
        r#"[{"show":{"title":"Example","poster":"poster","fanart":"fanart","ids":{"imdb":"tt42"}}}]"#,
        r#"[{"movie":{"title":"Film","ids":{"tmdb":7}}}]"#,
    )
    .expect("items");
    let items: Value = serde_json::from_str(&items).unwrap();
    assert_eq!(items[0]["id"], "tt42");
    assert_eq!(items[0]["type"], "series");
    assert_eq!(items[0]["poster"], "https://simkl.in/posters/poster_m.webp");
    assert_eq!(items[1]["id"], "tmdb:7");
    assert_eq!(items[1]["type"], "movie");
}

#[test]
fn simkl_library_items_preserve_string_and_fallback_ids() {
    let items = simkl_library_to_items_json(
        r#"[{"show":{"title":"Slug show","ids":{"simkl":5,"slug":"slug-show"}}}]"#,
        r#"[{"movie":{"title":"String movie","ids":{"tmdb":"7"}}}]"#,
    )
    .expect("items");
    let items: Value = serde_json::from_str(&items).unwrap();
    assert_eq!(items[0]["id"], "simkl:5");
    assert_eq!(items[1]["id"], "tmdb:7");
}

#[test]
fn simkl_anime_seasons_get_distinct_anime_ids() {
    let items: Value = serde_json::from_str(
        &simkl_library_to_items_json(
            r#"{"shows":[
                {"anime_type":"tv","show":{"title":"Jujutsu Kaisen","ids":{"simkl":1,"slug":"jjk","mal":40748,"anilist":113415,"imdb":"tt12343534"}}},
                {"anime_type":"tv","show":{"title":"Jujutsu Kaisen S2","ids":{"simkl":2,"slug":"jjk-2","mal":51009,"imdb":"tt12343534"}}},
                {"show":{"title":"Plain","ids":{"simkl":3,"imdb":"tt1"}}}
            ]}"#,
            "[]",
        )
        .unwrap(),
    )
    .unwrap();

    assert_eq!(items[0]["id"], "mal:40748");
    assert_eq!(items[1]["id"], "mal:51009");
    assert_eq!(items[0]["type"], "series");
    assert_eq!(items[0]["isAnime"], true);
    assert_eq!(items[2]["id"], "tt1");
    assert_eq!(items[2]["type"], "series");
    assert_eq!(items[2]["isAnime"], false);
}

#[test]
fn simkl_writes_accept_native_anime_ids() {
    let watchlist: Value = serde_json::from_str(
        &simkl_watchlist_body_json(
            &json!({"id": "mal:52991", "contentType": "series", "command": "add"}).to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(watchlist["shows"][0]["ids"], json!({"mal": 52991}));
    assert_eq!(watchlist["shows"][0]["to"], "plantowatch");

    let by_simkl_id: Value = serde_json::from_str(
        &simkl_watchlist_body_json(
            &json!({"id": "simkl:11121", "contentType": "series", "command": "remove"}).to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(by_simkl_id["shows"][0]["ids"], json!({"simkl": 11121}));

    let watched: Value = serde_json::from_str(
        &simkl_mark_watched_body_json(
            &json!({"videoIds": ["kitsu:46474:5"], "meta": {"type": "series"}}).to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(watched["shows"][0]["ids"], json!({"kitsu": 46474}));
    assert_eq!(watched["shows"][0]["use_tvdb_anime_seasons"], false);
    assert_eq!(
        watched["shows"][0]["seasons"][0]["episodes"][0]["number"],
        5
    );
}

#[test]
fn simkl_anime_playback_lines_up_with_the_anime_library_id() {
    let watching = r#"{"shows":[{"anime":true,"show":{"title":"Frieren","ids":{"simkl":7,"mal":52991,"imdb":"tt22248376"}},"last_watched":"S01E04","next_to_watch":"S01E05"}]}"#;
    let items = simkl_watching_to_items_json(watching, "[]").unwrap();
    let merged: Value = serde_json::from_str(
        &simkl_merge_playback_progress_json(
            &items,
            r#"[{"id":9,"progress":30,"type":"episode","episode":{"season":1,"number":5},"anime":{"title":"Frieren","ids":{"simkl":7,"mal":52991,"imdb":"tt22248376"}}}]"#,
        )
        .unwrap(),
    )
    .unwrap();

    assert_eq!(merged[0]["id"], "mal:52991");
    assert_eq!(merged[0]["simklId"], 7);
}

#[test]
fn simkl_writes_carry_every_id_key_simkl_documents() {
    for (id, expected) in [
        ("simkl:49108", json!({"simkl": 49108})),
        ("tvdb:153021", json!({"tvdb": 153021})),
        ("tvdb:the-walking-dead", json!({"tvdb": "the-walking-dead"})),
        ("anisearch:2227", json!({"anisearch": 2227})),
        ("livechart:321", json!({"livechart": 321})),
        ("animeplanet:one-piece", json!({"animeplanet": "one-piece"})),
        (
            "letterboxd:the-truman-show",
            json!({"letterboxd": "the-truman-show"}),
        ),
        ("netflix:70210890", json!({"netflix": 70210890})),
        (
            "traktslug:john-wick-chapter-4-2023",
            json!({"traktslug": "john-wick-chapter-4-2023"}),
        ),
    ] {
        let body: Value = serde_json::from_str(
            &simkl_watchlist_body_json(&json!({"id": id, "contentType": "movie"}).to_string())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["movies"][0]["ids"], expected, "{id}");
    }
}

#[test]
fn simkl_library_id_falls_back_to_tvdb_then_simkl_number() {
    let items: Value = serde_json::from_str(
        &simkl_library_to_items_json(
            r#"{"shows":[
                {"show":{"title":"A","ids":{"simkl":1,"slug":"a","tvdb":99}}},
                {"show":{"title":"B","ids":{"simkl":2,"slug":"b"}}}
            ]}"#,
            "[]",
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(items[0]["id"], "tvdb:99");
    assert_eq!(items[1]["id"], "simkl:2");
}

#[test]
fn simkl_writes_prefer_the_items_full_id_set() {
    let watchlist: Value = serde_json::from_str(
        &simkl_watchlist_body_json(
            &json!({
                "id": "tt1",
                "contentType": "series",
                "command": "add",
                "providerIds": {"simkl": 5, "imdb": "tt1", "slug": "x", "mal": 9, "empty": ""}
            })
            .to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        watchlist["shows"][0]["ids"],
        json!({"simkl": 5, "imdb": "tt1", "mal": 9})
    );
}

#[test]
fn anime_video_ids_with_season_and_episode_parse_the_episode() {
    let target = simkl_target("mal:52991:1:5").unwrap();
    assert_eq!((target.season, target.episode), (1, Some(5)));
    let target = simkl_target("kitsu:46474:5").unwrap();
    assert_eq!((target.season, target.episode), (1, Some(5)));
}

#[test]
fn rewatch_marks_the_item_and_pins_the_session() {
    let body: Value = serde_json::from_str(
        &simkl_mark_watched_body_json(
            &json!({
                "videoIds": ["tt1"],
                "meta": {"type": "movie"},
                "rewatch": true,
                "rewatchId": 77
            })
            .to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(body["movies"][0]["is_rewatch"], true);
    assert_eq!(body["movies"][0]["rewatch_id"], 77);

    let plain: Value = serde_json::from_str(
        &simkl_mark_watched_body_json(
            &json!({"videoIds": ["tt1"], "meta": {"type": "movie"}}).to_string(),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(plain["movies"][0].get("is_rewatch").is_none());
}

#[test]
fn watched_map_answers_to_every_id_scheme_an_addon_may_use() {
    let shows = r#"{"shows":[
        {"show":{"title":"Plain","ids":{"simkl":1,"imdb":"tt1","tmdb":11,"tvdb":111}}},
        {"anime_type":"tv","show":{"title":"Frieren","ids":{"simkl":7,"mal":52991,"kitsu":46474,"tvdb":424536,"imdb":"tt22248376"}}}
    ]}"#;
    let watched: Value =
        serde_json::from_str(&simkl_watched_to_ids_json(shows, "[]").unwrap()).unwrap();
    for id in ["tt1", "tmdb:11", "tvdb:111", "mal:52991", "kitsu:46474"] {
        assert_eq!(watched[id], true, "{id}");
    }
    for id in ["tt22248376", "tvdb:424536"] {
        assert!(watched.get(id).is_none(), "{id} is shared by every season");
    }
}

#[test]
fn tvdb_season_flag_follows_the_video_id_not_the_merged_provider_ids() {
    let flag = |video_id: &str| {
        let body: Value = serde_json::from_str(
            &simkl_mark_watched_body_json(
                &json!({
                    "videoIds": [video_id],
                    "meta": {"type": "series"},
                    "providerIds": {"simkl": 7, "imdb": "tt22248376", "kitsu": 46474}
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        body["shows"][0]["use_tvdb_anime_seasons"].clone()
    };
    assert_eq!(flag("kitsu:46474:5"), false);
    assert_eq!(flag("tt22248376:2:5"), true);
}

#[test]
fn provider_ids_from_another_family_never_ride_along_with_a_video_id() {
    let ids = |video_id: &str| {
        let body: Value = serde_json::from_str(
            &simkl_mark_watched_body_json(
                &json!({
                    "videoIds": [video_id],
                    "meta": {"type": "series"},
                    "providerIds": {"simkl": 7, "imdb": "tt22248376", "tvdb": 424536, "mal": 52991, "kitsu": 46474}
                })
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
        body["shows"][0]["ids"].clone()
    };
    assert_eq!(ids("kitsu:46474:5"), json!({"mal": 52991, "kitsu": 46474}));
    assert_eq!(
        ids("tt22248376:2:5"),
        json!({"imdb": "tt22248376", "tvdb": 424536})
    );
}

#[test]
fn only_a_flagged_stop_allows_rewatch() {
    let url = |action: &str, rewatch: bool| {
        simkl_scrobble(
            &json!({"clientId": "c", "token": "t", "itemId": "simkl:5", "metaType": "movie", "rewatch": rewatch}),
            action,
            90.0,
        )
        .unwrap()["url"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(url("stop", true).contains("allow_rewatch=yes"));
    assert!(!url("stop", false).contains("allow_rewatch"));
    assert!(!url("start", true).contains("allow_rewatch"));
}

#[test]
fn min_progress_rides_start_and_stop_but_not_pause() {
    let url = |action: &str, rewatch: bool| {
        simkl_scrobble(
            &json!({"clientId": "c", "token": "t", "itemId": "simkl:5", "metaType": "movie", "minProgress": 90, "rewatch": rewatch}),
            action,
            50.0,
        )
        .unwrap()["url"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(url("start", false).contains("scrobble/start?min_progress=90&"));
    assert!(!url("pause", false).contains("min_progress"));
    assert!(url("stop", true).contains("scrobble/stop?allow_rewatch=yes&min_progress=90&"));
}

#[test]
fn watching_show_with_nothing_left_to_watch_is_not_offered_again() {
    let watching = r#"[
        {"show":{"title":"Caught up","ids":{"imdb":"tt1"}},"last_watched":"S01E02"},
        {"show":{"title":"Mid series","ids":{"imdb":"tt2"}},"last_watched":"S01E02","next_to_watch":"S01E03"}
    ]"#;
    let items = simkl_watching_to_items_json(watching, "[]").unwrap();
    let items: Value = serde_json::from_str(&items).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["lastVideoId"], "tt2:1:3");
}

#[test]
fn watching_anime_without_a_season_still_gets_its_next_episode() {
    let watching = r#"{"shows":[{"anime":true,"show":{"title":"Example Anime","poster":"p","fanart":"f","ids":{"simkl":9,"mal":1}},"last_watched":"E04","next_to_watch":"E05","next_to_watch_info":{"title":"The Fifth","episode":5}}]}"#;
    let items: Value =
        serde_json::from_str(&simkl_watching_to_items_json(watching, "[]").unwrap()).unwrap();
    assert_eq!(items[0]["lastEpisodeSeason"], 1);
    assert_eq!(items[0]["lastEpisodeNumber"], 5);
    assert_eq!(items[0]["continueWatchingBadge"], "upNext");
    assert_eq!(items[0]["lastEpisodeName"], "The Fifth");
    assert_eq!(
        items[0]["background"],
        "https://simkl.in/fanart/f_mobile.webp"
    );
}

#[test]
fn enrichment_fills_background_name_and_episode_art_from_simkl() {
    let items = json!([
        {"id":"tt1","name":"Ore dake Level Up na Ken","simklId":9,"isAnime":true,"lastEpisodeSeason":1,"lastEpisodeNumber":2},
        {"id":"tt2","name":"Ben 10","simklId":7,"isAnime":false,"lastEpisodeSeason":1,"lastEpisodeNumber":3,"lastEpisodeName":"The Krakken"}
    ]);
    let anime = simkl_slim_item_meta_json(
        &json!({
            "detail": {"fanart": "12/abc", "en_title": "Solo Leveling"},
            "episodes": [{"episode": 2, "title": "If I Had One More Chance", "description": "d", "img": "15/xyz", "type": "episode"}],
        })
        .to_string(),
    )
    .unwrap();
    let tv = simkl_slim_item_meta_json(
        &json!({
            "detail": {"fanart": "66/def"},
            "episodes": [
                {"season": 1, "episode": 3, "title": "Other", "img": "1/s1", "type": "episode"},
                {"season": 2, "episode": 3, "title": "Wrong season", "img": "2/s2", "type": "episode"}
            ],
        })
        .to_string(),
    )
    .unwrap();
    let metas = json!({"9": serde_json::from_str::<Value>(&anime).unwrap(), "7": serde_json::from_str::<Value>(&tv).unwrap()});
    let out: Value = serde_json::from_str(
        &simkl_enrich_items_json(&json!({"items": items, "metas": metas}).to_string()).unwrap(),
    )
    .unwrap();
    assert_eq!(out[0]["name"], "Solo Leveling");
    assert_eq!(
        out[0]["background"],
        "https://simkl.in/fanart/12/abc_mobile.webp"
    );
    assert_eq!(out[0]["lastEpisodeName"], "If I Had One More Chance");
    assert_eq!(
        out[0]["lastEpisodeThumbnail"],
        "https://simkl.in/episodes/15/xyz_w.webp"
    );
    assert_eq!(out[1]["lastEpisodeName"], "The Krakken");
    assert_eq!(
        out[1]["lastEpisodeThumbnail"],
        "https://simkl.in/episodes/1/s1_w.webp"
    );
}

#[test]
fn watching_items_are_ordered_by_last_watched_across_shows_and_anime() {
    let shows = r#"[
        {"show":{"title":"Old Show","ids":{"imdb":"tt1"}},"last_watched_at":"2026-05-01T00:00:00Z","next_to_watch":"S01E02"},
        {"show":{"title":"Recent Show","ids":{"imdb":"tt2"}},"last_watched_at":"2026-08-01T00:00:00Z","next_to_watch":"S01E02"},
        {"anime":true,"show":{"title":"Middle Anime","ids":{"simkl":3}},"last_watched_at":"2026-07-01T00:00:00Z","next_to_watch":"E2"}
    ]"#;
    let items: Value =
        serde_json::from_str(&simkl_watching_to_items_json(shows, "[]").unwrap()).unwrap();
    let names: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Recent Show", "Middle Anime", "Old Show"]);
}

#[test]
fn paused_titles_outside_the_watching_list_reach_continue_watching() {
    let playback = json!([
        {"progress": 30, "paused_at": "2026-02-02T00:00:00Z", "movie": {"title": "Interstellar", "ids": {"imdb": "tt0816692"}}},
        {"progress": 40, "paused_at": "2026-02-03T00:00:00Z", "show": {"title": "The Sopranos", "ids": {"imdb": "tt0141842"}}, "episode": {"season": 1, "number": 2}}
    ]);
    let items: Value = serde_json::from_str(
        &simkl_merge_playback_progress_json("[]", &playback.to_string()).unwrap(),
    )
    .unwrap();
    assert_eq!(items[0]["lastVideoId"], "tt0141842:1:2");
    assert_eq!(items[1]["id"], "tt0816692");
    assert_eq!(items[1]["resumeProgressPercent"], 30.0);
}

#[test]
fn episodes_of_an_unfinished_show_count_as_watched() {
    let shows = json!({"shows": [{"show": {"ids": {"imdb": "tt0944947"}}, "seasons": [{"number": 1, "episodes": [{"number": 1}]}]}]});
    let watched = simkl_watched_episodes(&shows.to_string());
    assert_eq!(watched["tt0944947:1:1"], true);
    assert!(watched.get("tt0944947").is_none());
}

#[test]
fn anime_episodes_are_also_watched_under_their_tvdb_numbering() {
    let shows = json!({"shows": [{"anime_type": "tv", "show": {"ids": {"imdb": "tt0388629", "kitsu": "12"}},
        "seasons": [{"number": 1, "episodes": [{"number": 62, "tvdb": {"season": 2, "episode": 1}}]}]}]});
    let watched = simkl_watched_episodes(&shows.to_string());
    assert_eq!(watched["kitsu:12:1:62"], true);
    assert_eq!(watched["tt0388629:2:1"], true);
}

#[test]
fn leaving_the_watchlist_keeps_watch_history() {
    let planned = |lookup: Value| -> Vec<String> {
        let args = json!({"provider": "simkl", "token": "t", "item": {"id": "tt1", "type": "movie"}, "lookup": lookup});
        let requests: Value =
            serde_json::from_str(&simkl_watchlist_removal_json(&args.to_string()).unwrap())
                .unwrap();
        requests
            .as_array()
            .unwrap()
            .iter()
            .map(|request| request["url"].as_str().unwrap().to_owned())
            .collect()
    };
    let never = planned(json!([{"list": "plantowatch", "last_watched_at": null}]));
    assert!(never[0].contains("/sync/history/remove"));
    let seen = planned(json!([{"list": "plantowatch", "last_watched_at": "2026-01-01T00:00:00Z"}]));
    assert!(seen[0].contains("/sync/add-to-list"));
    assert!(
        planned(json!([{"list": "completed", "last_watched_at": "2026-01-01T00:00:00Z"}]))
            .is_empty()
    );
}
