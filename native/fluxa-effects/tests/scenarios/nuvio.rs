use super::support::{App, Reply, Scenario, World, addon_manifest};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const HOST: &str = "api.nuvio.tv";

struct FakeNuvio {
    library: Arc<Mutex<Vec<Value>>>,
}

fn rpc(name: &str) -> String {
    format!("/rest/v1/rpc/{name}")
}

fn serve(world: &World) -> FakeNuvio {
    let library = Arc::new(Mutex::new(Vec::<Value>::new()));
    let progress = Arc::new(Mutex::new(Vec::<Value>::new()));
    let rows = library.clone();
    world.on(HOST, "POST", &rpc("sync_pull_library"), move |_| {
        Reply::json(200, json!(rows.lock().unwrap().clone()))
    });
    let rows = progress.clone();
    world.on(HOST, "POST", &rpc("sync_pull_watch_progress"), move |_| {
        Reply::json(200, json!(rows.lock().unwrap().clone()))
    });
    for name in ["library", "watch_progress", "watched_items"] {
        world.respond(
            HOST,
            "POST",
            &rpc(&format!("sync_get_{name}_delta_cursor")),
            200,
            json!(0),
        );
        world.respond(
            HOST,
            "POST",
            &rpc(&format!("sync_pull_{name}_delta")),
            200,
            json!([]),
        );
    }
    world.respond(
        HOST,
        "POST",
        &rpc("sync_pull_watched_items"),
        200,
        json!([]),
    );
    let rows = library.clone();
    world.on(
        HOST,
        "POST",
        &rpc("sync_push_library_items"),
        move |request| {
            for item in request.json()["p_items"].as_array().into_iter().flatten() {
                rows.lock().unwrap().push(item.clone());
            }
            Reply::json(200, json!(null))
        },
    );
    world.respond(
        HOST,
        "POST",
        &rpc("sync_push_watch_progress"),
        200,
        json!(null),
    );
    world.respond(
        HOST,
        "POST",
        &rpc("sync_push_watched_items"),
        200,
        json!(null),
    );
    world.respond(
        HOST,
        "POST",
        &rpc("sync_delete_watched_items"),
        200,
        json!(null),
    );
    FakeNuvio { library }
}

fn profile(expires_at: i64) -> Value {
    json!({
        "id": "p1", "name": "Me", "nuvioAccessToken": "access-1", "nuvioRefreshToken": "refresh-1",
        "nuvioTokenExpiresAt": expires_at, "nuvioUserId": "user-1", "nuvioProfileIndex": 1,
        "integrationLibrarySource": "nuvio"
    })
}

fn fresh_profile() -> Value {
    profile(4_000_000_000)
}

fn library_row(id: &str, name: &str) -> Value {
    json!({"content_id": id, "content_type": "movie", "name": name, "poster": "https://cdn.example/p.jpg"})
}

fn hydrate(app: &App) {
    app.dispatch(json!({"type": "libraryHydrateRequested"}));
}

#[test]
fn library_is_pulled_from_the_account() {
    let scenario = Scenario::start();
    let nuvio = serve(&scenario.world);
    nuvio
        .library
        .lock()
        .unwrap()
        .push(library_row("tt1", "Movie One"));
    let app = scenario.app_with_profile(fresh_profile());

    hydrate(&app);

    assert_eq!(app.at("/library/error"), Value::Null);
    let watchlist = app.at("/library/watchlist");
    assert_eq!(watchlist.as_array().map(Vec::len), Some(1), "{watchlist}");
    assert_eq!(watchlist[0]["id"], "tt1");
    let pull = &scenario
        .world
        .calls(HOST, "POST", &rpc("sync_pull_library"))[0];
    assert_eq!(pull.json()["p_profile_id"], 1);
    assert_eq!(pull.header("apikey"), Some("test-key"));
    assert_eq!(pull.header("authorization"), Some("Bearer access-1"));
}

#[test]
fn second_hydrate_within_the_check_window_does_not_hit_the_server() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    let app = scenario.app_with_profile(fresh_profile());

    hydrate(&app);
    hydrate(&app);

    assert_eq!(
        scenario
            .world
            .calls(HOST, "POST", &rpc("sync_pull_library"))
            .len(),
        1
    );
}

#[test]
fn progress_snapshot_is_not_capped() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    let app = scenario.app_with_profile(fresh_profile());

    hydrate(&app);

    let pull = &scenario
        .world
        .calls(HOST, "POST", &rpc("sync_pull_watch_progress"))[0];
    assert!(pull.json().get("p_limit").is_none());
}

#[test]
fn watchlist_toggle_is_pushed_to_the_account() {
    let scenario = Scenario::start();
    let nuvio = serve(&scenario.world);
    let app = scenario.app_with_profile(fresh_profile());

    app.dispatch(json!({
        "type": "toggleWatchlistRequested",
        "item": {"id": "tt9", "type": "movie", "name": "Nine"}, "profile": null
    }));

    let pushes = scenario
        .world
        .calls(HOST, "POST", &rpc("sync_push_library_items"));
    assert_eq!(pushes.len(), 1, "{:?}", scenario.world.unmatched());
    assert_eq!(pushes[0].json()["p_items"][0]["content_id"], "tt9");
    assert_eq!(nuvio.library.lock().unwrap().len(), 1);
}

#[test]
fn removed_title_leaves_the_open_library_at_once() {
    let scenario = Scenario::start();
    let nuvio = serve(&scenario.world);
    nuvio
        .library
        .lock()
        .unwrap()
        .push(library_row("tt1", "One"));
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_delete_library_items"),
        200,
        json!(null),
    );
    let app = scenario.app_with_profile(fresh_profile());
    hydrate(&app);

    app.dispatch(json!({
        "type": "toggleWatchlistRequested",
        "item": app.at("/library/watchlist/0"), "profile": null
    }));

    let deletes = scenario
        .world
        .calls(HOST, "POST", &rpc("sync_delete_library_items"));
    assert_eq!(deletes.len(), 1, "{:?}", scenario.world.unmatched());
    assert_eq!(deletes[0].json()["p_keys"][0]["content_id"], "tt1");
    assert_eq!(app.at("/library/watchlist"), json!([]));
}

#[test]
fn write_made_while_the_server_is_down_is_replayed_later() {
    let scenario = Scenario::start();
    let nuvio = serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_push_library_items"),
        503,
        json!({}),
    );
    let app = scenario.app_with_profile(fresh_profile());

    app.dispatch(json!({
        "type": "toggleWatchlistRequested",
        "item": {"id": "tt9", "type": "movie", "name": "Nine"}, "profile": null
    }));
    assert!(nuvio.library.lock().unwrap().is_empty());

    scenario
        .world
        .on(HOST, "POST", &rpc("sync_push_library_items"), {
            let rows = nuvio.library.clone();
            move |request| {
                for item in request.json()["p_items"].as_array().into_iter().flatten() {
                    rows.lock().unwrap().push(item.clone());
                }
                Reply::json(200, json!(null))
            }
        });
    app.dispatch(json!({
        "type": "toggleWatchlistRequested",
        "item": {"id": "tt8", "type": "movie", "name": "Eight"}, "profile": null
    }));

    let ids: Vec<Value> = nuvio
        .library
        .lock()
        .unwrap()
        .iter()
        .map(|item| item["content_id"].clone())
        .collect();
    assert_eq!(ids, vec![json!("tt9"), json!("tt8")]);
}

#[test]
fn saved_progress_is_pushed_to_the_account() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    let app = scenario.app_with_profile(fresh_profile());

    app.dispatch(json!({
        "type": "savePlaybackProgressRequested", "profile": null,
        "meta": {"id": "tt1", "type": "movie", "name": "Movie One"},
        "timeOffset": 120, "duration": 600, "lastVideoId": "tt1"
    }));

    let pushes = scenario
        .world
        .calls(HOST, "POST", &rpc("sync_push_watch_progress"));
    assert_eq!(pushes.len(), 1, "{:?}", scenario.world.unmatched());
    assert_eq!(pushes[0].json()["p_entries"][0]["content_id"], "tt1");
}

#[test]
fn mark_watched_is_pushed_to_the_account() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    let app = scenario.app_with_profile(fresh_profile());

    app.dispatch(json!({
        "type": "markWatchedRequested", "seriesId": "tt1", "videoIds": ["tt1"], "watched": true,
        "meta": {"id": "tt1", "type": "movie", "name": "Movie One"}, "profile": null
    }));

    assert_eq!(
        scenario
            .world
            .calls(HOST, "POST", &rpc("sync_push_watched_items"))
            .len(),
        1,
        "{:?}",
        scenario.world.unmatched()
    );
}

#[test]
fn expired_token_is_refreshed_and_stored_before_syncing() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        "/auth/v1/token",
        200,
        json!({
            "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 3600
        }),
    );
    let app = scenario.app_with_profile(profile(1));

    hydrate(&app);

    let refresh = &scenario.world.calls(HOST, "POST", "/auth/v1/token")[0];
    assert_eq!(
        refresh.query_param("grant_type").as_deref(),
        Some("refresh_token")
    );
    assert_eq!(refresh.json()["refresh_token"], "refresh-1");
    let pull = &scenario
        .world
        .calls(HOST, "POST", &rpc("sync_pull_library"))[0];
    assert_eq!(pull.header("authorization"), Some("Bearer access-2"));
}

#[test]
fn token_expiry_stored_in_milliseconds_still_triggers_refresh() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        "/auth/v1/token",
        200,
        json!({
            "access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 3600
        }),
    );
    let app = scenario.app_with_profile(profile(1_790_796_893_306));

    hydrate(&app);

    assert_eq!(
        scenario.world.calls(HOST, "POST", "/auth/v1/token").len(),
        1
    );
}

#[test]
fn failed_refresh_surfaces_an_error_instead_of_an_empty_library() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        "/auth/v1/token",
        400,
        json!({"error": "invalid_grant"}),
    );
    let app = scenario.app_with_profile(profile(1));

    hydrate(&app);

    assert_ne!(app.at("/library/error"), Value::Null);
    assert!(
        scenario
            .world
            .calls(HOST, "POST", &rpc("sync_pull_library"))
            .is_empty()
    );
}

#[test]
fn server_failure_after_a_good_sync_keeps_the_cached_library() {
    let scenario = Scenario::start();
    let nuvio = serve(&scenario.world);
    nuvio
        .library
        .lock()
        .unwrap()
        .push(library_row("tt1", "Movie One"));
    let app = scenario.app_with_profile(fresh_profile());
    hydrate(&app);
    scenario
        .world
        .respond(HOST, "POST", &rpc("sync_pull_library"), 500, json!({}));

    let app = app.restart();
    hydrate(&app);

    assert_eq!(
        app.at("/library/watchlist").as_array().map(Vec::len),
        Some(1)
    );
}

fn wait_for_plugin_pull(scenario: &Scenario) {
    for _ in 0..200 {
        if !scenario
            .world
            .calls(HOST, "GET", "/rest/v1/plugins")
            .is_empty()
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("plugin list was never pulled");
}

fn plugin_manifest(name: &str) -> Value {
    json!({"name": name, "version": "1.0.0", "scrapers": [{"id": name, "name": name, "filename": "s.js"}]})
}

#[test]
fn account_plugin_list_replaces_the_local_one() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "GET",
        "/rest/v1/plugins",
        200,
        json!([{"url": "https://addon.test/a/manifest.json", "enabled": true, "sort_order": 0}]),
    );
    scenario.world.respond(
        "addon.test",
        "GET",
        "/a/manifest.json",
        200,
        plugin_manifest("a"),
    );
    let app = scenario.app_with_profile(fresh_profile());
    wait_for_plugin_pull(&scenario);
    app.settle();

    let repositories = app.at("/plugins/repositories");
    assert_eq!(
        repositories.as_array().map(Vec::len),
        Some(1),
        "{repositories}"
    );
    assert_eq!(
        repositories[0]["manifestUrl"],
        "https://addon.test/a/manifest.json"
    );
}

#[test]
fn plugin_repository_changes_are_pushed_to_the_account() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario
        .world
        .respond(HOST, "GET", "/rest/v1/plugins", 200, json!([]));
    scenario
        .world
        .respond(HOST, "POST", &rpc("sync_push_plugins"), 200, json!(null));
    scenario.world.respond(
        "addon.test",
        "GET",
        "/b/manifest.json",
        200,
        plugin_manifest("b"),
    );
    let app = scenario.app_with_profile(fresh_profile());
    wait_for_plugin_pull(&scenario);

    app.dispatch(json!({"type": "pluginRepositoryAddRequested", "manifestUrl": "https://addon.test/b/manifest.json"}));
    app.dispatch(json!({"type": "pluginRepositoryRemoveRequested", "manifestUrl": "https://addon.test/b/manifest.json"}));
    std::thread::sleep(std::time::Duration::from_millis(500));

    let pushes = scenario
        .world
        .calls(HOST, "POST", &rpc("sync_push_plugins"));
    assert_eq!(pushes.len(), 2, "{:?}", scenario.world.unmatched());
    assert_eq!(
        pushes[0].json()["p_plugins"][0]["url"],
        "https://addon.test/b/manifest.json"
    );
    assert_eq!(pushes[1].json()["p_plugins"], json!([]));
}

#[test]
fn repository_missing_from_the_account_is_removed_locally() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario
        .world
        .respond(HOST, "GET", "/rest/v1/plugins", 200, json!([]));
    scenario
        .world
        .respond(HOST, "POST", &rpc("sync_push_plugins"), 200, json!(null));
    for name in ["a", "b"] {
        scenario.world.respond(
            "addon.test",
            "GET",
            &format!("/{name}/manifest.json"),
            200,
            plugin_manifest(name),
        );
    }
    let app = scenario.app_with_profile(fresh_profile());
    wait_for_plugin_pull(&scenario);
    app.dispatch(json!({"type": "pluginRepositoryAddRequested", "manifestUrl": "https://addon.test/b/manifest.json"}));
    std::thread::sleep(std::time::Duration::from_millis(500));
    scenario.world.respond(
        HOST,
        "GET",
        "/rest/v1/plugins",
        200,
        json!([{"url": "https://addon.test/a/manifest.json", "enabled": true, "sort_order": 0}]),
    );

    let app = app.restart();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    app.settle();

    let repositories = app.at("/plugins/repositories");
    assert_eq!(
        repositories.as_array().map(Vec::len),
        Some(1),
        "{repositories}"
    );
    assert_eq!(
        repositories[0]["manifestUrl"],
        "https://addon.test/a/manifest.json"
    );
}

fn wait_for(scenario: &Scenario, method: &str, path: &str) {
    for _ in 0..200 {
        if !scenario.world.calls(HOST, method, path).is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(150));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{path} was never called");
}

#[test]
fn account_credentials_fill_empty_settings() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_pull_profile_settings_blob"),
        200,
        json!([]),
    );
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_push_profile_settings_blob"),
        200,
        json!(null),
    );
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_pull_provider_credentials"),
        200,
        json!([{"provider": "mdblist", "credential_json": {"api_key": "abc"}}]),
    );
    let app = scenario.app_with_profile(fresh_profile());

    wait_for(&scenario, "POST", &rpc("sync_pull_provider_credentials"));
    app.settle();

    assert_eq!(app.at("/settings/values/mdblistApiKey"), "abc");
}

#[test]
fn changed_setting_is_pushed_to_the_account() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_pull_profile_settings_blob"),
        200,
        json!([{"profile_id": 1, "settings_json": {"version": 1, "prefs": {}}}]),
    );
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_pull_provider_credentials"),
        200,
        json!([]),
    );
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_push_profile_settings_blob"),
        200,
        json!(null),
    );
    scenario.world.respond(
        HOST,
        "POST",
        &rpc("sync_push_provider_credentials"),
        200,
        json!(null),
    );
    let app = scenario.app_with_profile(fresh_profile());
    wait_for(&scenario, "POST", &rpc("sync_pull_provider_credentials"));

    app.dispatch(json!({"type": "settingsChanged", "key": "accentColorArgb", "value": "#123456"}));
    wait_for(&scenario, "POST", &rpc("sync_push_profile_settings_blob"));

    let pushes = scenario
        .world
        .calls(HOST, "POST", &rpc("sync_push_profile_settings_blob"));
    assert_eq!(pushes.len(), 1, "{:?}", scenario.world.unmatched());
    assert_eq!(pushes[0].json()["p_platform"], "fluxa");
    assert_eq!(
        pushes[0].json()["p_settings_json"]["prefs"]["accentColorArgb"],
        "#123456"
    );
}

#[test]
fn addon_added_while_signed_in_shows_on_home_and_stays() {
    let scenario = Scenario::start();
    serve(&scenario.world);
    let rows = Arc::new(Mutex::new(vec![json!({
        "url": "https://addon.test/manifest.json", "name": "Old", "enabled": true, "sort_order": 0
    })]));
    let pulled = rows.clone();
    scenario
        .world
        .on(HOST, "GET", "/rest/v1/addons", move |_| {
            Reply::json(200, json!(pulled.lock().unwrap().clone()))
        });
    let pushed = rows.clone();
    scenario
        .world
        .on(HOST, "POST", &rpc("sync_push_addons"), move |request| {
            *pushed.lock().unwrap() = request.json()["p_addons"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            Reply::json(200, json!(null))
        });
    for host in ["addon.test", "addon2.test"] {
        let manifest = addon_manifest(
            host,
            json!(["catalog", "meta", "stream"]),
            json!(["movie"]),
            json!([{"type": "movie", "id": "top", "name": host}]),
        );
        scenario
            .world
            .respond(host, "GET", "/manifest.json", 200, manifest);
        scenario.world.respond(
            host,
            "GET",
            "/catalog/movie/top.json",
            200,
            json!({"metas": [{"id": "tt1", "type": "movie", "name": "Movie One"}]}),
        );
    }
    let app = scenario.app_with_profile(fresh_profile());
    app.dispatch(json!({"type": "addonsRefreshRequested", "profile": fresh_profile(), "forceRefresh": true}));
    app.dispatch(json!({"type": "homeLoadRequested", "profile": fresh_profile(), "language": "en", "force": true}));
    let shown = |app: &App| {
        app.at("/home/categories")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|category| category["transportUrl"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&app), [json!("https://addon.test/manifest.json")]);

    app.dispatch(json!({"type": "addonInstallRequested", "transportUrl": "https://addon2.test/manifest.json"}));

    assert_eq!(rows.lock().unwrap().len(), 2);
    assert_eq!(shown(&app).len(), 2, "{:?}", shown(&app));
}
