use super::*;
use futures::stream::{FuturesUnordered, StreamExt};
use std::sync::atomic::{AtomicBool, Ordering};
use web_time::Instant;

const FIRST_PAINT_DEADLINE: Duration = Duration::from_secs(5);
const HERO_RATINGS_DEADLINE: Duration = Duration::from_millis(1500);
const PLAN_LAYOUT_DEADLINE: Duration = Duration::from_secs(2);

fn home_cache_key(profile_id: &str, language: &str) -> String {
    format!(
        "home_bootstrap_v1_{}_{}",
        Storage::library_key(profile_id),
        sanitize_key(language)
    )
}

pub(super) fn home_client() -> Result<Client, String> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = Client::builder()
        .bundled_roots()
        .user_agent("Fluxa/1.0")
        .native_timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

async fn within<T>(limit: Duration, work: impl std::future::Future<Output = T>) -> Option<T> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::time::timeout(limit, work).await.ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = limit;
        Some(work.await)
    }
}

impl EffectExecutor {
    pub(super) async fn read_home_bootstrap(&self, payload: &Value) -> Result<Value, String> {
        let language = payload
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("en");
        let profile_id = &payload
            .get("profileId")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or(self.current_profile_id()?)
            .unwrap_or_else(|| "guest".to_owned());
        let cache_key = home_cache_key(profile_id, language);
        if payload.get("force").and_then(Value::as_bool) != Some(true) {
            if let Some(Value::Object(mut cached)) = self.storage.read_json(&cache_key)? {
                cached.insert("stale".to_owned(), Value::Bool(true));
                return Ok(Value::Object(cached));
            }
        }

        let profiles = self
            .storage
            .read_json("profiles")?
            .unwrap_or_else(|| json!([]));
        let active_id = profile_id.clone();
        let profile = profiles
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(active_id.as_str()))
            })
            .cloned()
            .unwrap_or_else(|| json!({}));
        let prefs = self.profile_prefs(&active_id)?.unwrap_or_else(|| json!({}));
        let mut addons = self
            .addons_for_profile(&profiles, &active_id, &profile)
            .await?;
        if let Some(api_key) = prefs
            .get("tmdbApiKey")
            .and_then(Value::as_str)
            .filter(|key| !key.trim().is_empty())
        {
            if let Some(manifest) = core_value("tmdbBuiltinManifest", json!({})).and_then(|value| {
                value
                    .as_str()
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            }) {
                if let Some(items) = addons.as_array_mut() {
                    let descriptor = json!({"transportUrl": "tmdb://builtin", "manifest": manifest, "apiKey": api_key});
                    items.insert(0, descriptor);
                }
            }
        }

        let addon_json = addons.to_string();
        let feeds =
            core_value("buildMetadataFeedOptions", addons.clone()).unwrap_or_else(|| json!([]));
        let feed_count = feeds.as_array().map_or(0, Vec::len);
        let visible_feeds = core_value(
            "homeMetadataFeedPlan",
            json!({
                "feeds": feeds,
                "selectedKeys": prefs.get("homeFeedToggles").unwrap_or(&Value::Null),
                "order": prefs.get("homeFeedOrder").unwrap_or(&Value::Null),
            }),
        )
        .and_then(|value| value.as_array().cloned())
        .ok_or_else(|| "Something went wrong. Please try again.".to_owned())?;
        let metadata_feeds = visible_feeds.clone();
        crate::log!(
            "[fluxa-native] home bootstrap: addons={} feeds={} visible_feeds={}",
            addons.as_array().map_or(0, Vec::len),
            feed_count,
            visible_feeds.len()
        );

        if payload.get("progressive").and_then(Value::as_bool) == Some(true) {
            let nuvio_items = within(PLAN_LAYOUT_DEADLINE, self.nuvio_home_layout(&profile))
                .await
                .flatten();
            let shelves = self.home_shelves(&profile, &prefs, &addon_json).await;
            return Ok(json!({
                "plan": {
                    "feeds": metadata_feeds,
                    "pinnedShelves": shelves.get("pinnedShelves"),
                    "regularShelves": shelves.get("regularShelves"),
                    "hiddenFolderCategories": shelves.get("hiddenFolderCategories"),
                    "nuvioItems": nuvio_items,
                    "addons": addons,
                }
            }));
        }

        let client = home_client()?;
        let fetches = visible_feeds
            .iter()
            .map(|feed| home_feed_row(&self.storage, &client, &prefs, language, feed));
        let late = AtomicBool::new(false);
        let deadline = Instant::now() + FIRST_PAINT_DEADLINE;
        let left = || deadline.saturating_duration_since(Instant::now());
        let catalogs = async {
            let mut pending: FuturesUnordered<_> = fetches
                .enumerate()
                .map(|(index, fetch)| async move { (index, fetch.await) })
                .collect();
            let mut done = Vec::new();
            loop {
                match within(left(), pending.next()).await {
                    Some(Some(item)) => done.push(item),
                    Some(None) => break,
                    None => {
                        late.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            done.sort_by_key(|(index, _)| *index);
            done.into_iter()
                .map(|(_, result)| result)
                .collect::<Vec<_>>()
        };
        let nuvio_items = async {
            let work = async {
                let session = self.nuvio_session(&profile).await.ok().flatten()?;
                self.nuvio_home_catalog_items(&session, &profile).await
            };
            within(left(), work).await.unwrap_or_else(|| {
                late.store(true, Ordering::Relaxed);
                None
            })
        };
        let continue_watching = async {
            within(
                left(),
                self.continue_watching_for_source(&active_id, &profile, &prefs, None),
            )
            .await
            .unwrap_or_else(|| {
                late.store(true, Ordering::Relaxed);
                Ok(json!([]))
            })
        };
        let (categories, nuvio_items, continue_watching) =
            futures::join!(catalogs, nuvio_items, continue_watching);
        let categories: Vec<Value> = categories
            .into_iter()
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .flatten()
            .collect();
        let continue_watching = continue_watching.unwrap_or_else(|error| {
            crate::report!("[fluxa-native] home continue watching failed: {error}");
            json!([])
        });
        crate::log!(
            "[fluxa-native] home bootstrap: populated_catalog_shelves={}",
            categories.len()
        );

        let shelves = self.home_shelves(&profile, &prefs, &addon_json).await;
        let mut all_categories = shelves
            .get("pinnedShelves")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        all_categories.extend(categories);
        all_categories.extend(
            shelves
                .get("regularShelves")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        all_categories.extend(
            shelves
                .get("hiddenFolderCategories")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        if let Some(items) = nuvio_items
            && let Some(Value::Array(ordered)) = core_value(
                "nuvioHomeLayout",
                json!({"categories": all_categories, "addons": addons, "items": items}),
            )
        {
            all_categories = ordered;
        }
        let billboard = all_categories
            .iter()
            .filter(|category| category.get("type").and_then(Value::as_str) != Some("collection"))
            .find_map(|category| {
                category
                    .get("items")
                    .and_then(Value::as_array)
                    .and_then(|items| items.first())
                    .cloned()
            });
        let mut billboard = billboard;
        if prefs.get("homeHeroRatings").and_then(Value::as_bool) != Some(false)
            && let Some(Value::Object(item)) = billboard.as_mut()
        {
            let content_type = item.get("type").and_then(Value::as_str).unwrap_or("movie");
            let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
            let ratings = within(
                HERO_RATINGS_DEADLINE,
                self.fetch_mdblist_ratings(&profile, content_type, id),
            )
            .await
            .unwrap_or(Value::Null);
            if !ratings.is_null() {
                item.insert("mdblistRatings".to_owned(), ratings);
            }
        }
        if all_categories.is_empty() && !metadata_feeds.is_empty() {
            if let Some(Value::Object(mut cached)) = self.storage.read_json(&cache_key)? {
                cached.insert("stale".to_owned(), Value::Bool(false));
                return Ok(Value::Object(cached));
            }
        }
        let bootstrap = json!({
            "categories": all_categories,
            "continueWatching": continue_watching,
            "metadataFeeds": metadata_feeds,
            "billboard": billboard
        });
        if (all_categories.is_empty() && !metadata_feeds.is_empty()) || late.load(Ordering::Relaxed)
        {
            return Ok(bootstrap);
        }
        self.storage.write_json(&cache_key, &bootstrap)?;
        Ok(bootstrap)
    }
}

impl EffectExecutor {
    async fn home_shelves(&self, profile: &Value, prefs: &Value, addon_json: &str) -> Value {
        let mut collection_profile = profile.clone();
        if let Some(collections) = self.effective_collections(profile, prefs).await
            && let Some(fields) = collection_profile.as_object_mut()
        {
            fields.insert("libraryCollections".to_owned(), collections);
        }
        core_value(
            "buildHomeCollectionShelves",
            json!({"profileJson": collection_profile.to_string(), "addonsJson": addon_json}),
        )
        .unwrap_or_else(
            || json!({"pinnedShelves": [], "regularShelves": [], "hiddenFolderCategories": []}),
        )
    }

    pub(super) async fn fetch_home_feed(&self, payload: &Value) -> Result<Value, String> {
        let language = payload
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("en");
        let profile_id = payload
            .get("profileId")
            .and_then(Value::as_str)
            .unwrap_or("guest");
        let feed = payload
            .get("feed")
            .ok_or_else(|| "home feed payload is missing the feed".to_owned())?;
        let prefs = self.profile_prefs(profile_id)?.unwrap_or_else(|| json!({}));
        let row = home_feed_row(&self.storage, &home_client()?, &prefs, language, feed).await?;
        Ok(json!({ "row": row }))
    }

    pub(super) async fn write_home_cache(&self, payload: &Value) -> Result<Value, String> {
        let language = payload
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("en");
        let profile_id = payload
            .get("profileId")
            .and_then(Value::as_str)
            .unwrap_or("guest");
        if let Some(bootstrap) = payload.get("bootstrap") {
            self.storage
                .write_json(&home_cache_key(profile_id, language), bootstrap)?;
        }
        Ok(json!({}))
    }

    pub(super) async fn fetch_home_hero_ratings(&self, payload: &Value) -> Result<Value, String> {
        let profile_id = payload
            .get("profileId")
            .and_then(Value::as_str)
            .unwrap_or("guest");
        let prefs = self.profile_prefs(profile_id)?.unwrap_or_else(|| json!({}));
        if prefs.get("homeHeroRatings").and_then(Value::as_bool) == Some(false) {
            return Ok(json!({ "ratings": null }));
        }
        let profile = self
            .storage
            .read_json("profiles")?
            .and_then(|profiles| {
                profiles
                    .as_array()?
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(profile_id))
                    .cloned()
            })
            .unwrap_or_else(|| json!({}));
        let content_type = payload
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("movie");
        let id = payload
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ratings = within(
            HERO_RATINGS_DEADLINE,
            self.fetch_mdblist_ratings(&profile, content_type, id),
        )
        .await
        .unwrap_or(Value::Null);
        Ok(json!({ "ratings": ratings }))
    }
}

impl EffectExecutor {
    pub(super) async fn push_nuvio_collections(&self, profile_id: &str, collections: &Value) {
        let profiles = self
            .storage
            .read_json("profiles")
            .ok()
            .flatten()
            .unwrap_or_else(|| json!([]));
        let Some(profile) = profiles
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(profile_id))
            })
            .cloned()
        else {
            return;
        };
        let Some(exported) = core_value("exportCollections", collections.clone()) else {
            return;
        };
        let source = account::account_source(&profile, "collections");
        if let Some(key) = source.get("snapshotKey").and_then(Value::as_str)
            && let Err(error) = self.storage.write_json(
                key,
                &json!({"checkedAt": unix_seconds(), "rows": [{"collections_json": exported}]}),
            )
        {
            crate::report!("[fluxa-native] Nuvio collections cache write failed: {error}");
        }
        let result = self
            .push_nuvio_replacement(
                &profile,
                "sync_push_collections",
                json!({
                    "p_profile_id": account::nuvio_profile_index(&profile),
                    "p_collections_json": exported,
                }),
            )
            .await;
        if let Err(error) = result {
            crate::report!("[fluxa-native] Nuvio collections push failed: {error}");
        }
    }
}

impl EffectExecutor {
    async fn effective_collections(&self, profile: &Value, prefs: &Value) -> Option<Value> {
        let local = prefs
            .get("libraryCollections")
            .filter(|value| value.is_array())
            .or_else(|| profile.get("libraryCollections"))
            .cloned();
        if account::account_source(profile, "collections")["backend"] != "nuvio" {
            return local;
        }
        if let Some(cached) = self.cached_collections(profile) {
            return Some(cached);
        }
        if self
            .settle_nuvio_writes(profile, "sync_push_collections")
            .await
            && let Ok(Some(session)) = self.nuvio_session(profile).await
            && let Ok(rows) = self
                .nuvio_rows(
                    &session,
                    profile,
                    "collections",
                    "sync_pull_collections",
                    json!({"p_profile_id": session.profile_index}),
                )
                .await
            && let Some(collections) = rows
                .as_array()
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("collections_json"))
                .and_then(Value::as_array)
            && let Some(mapped) = core_value(
                "nuvioMapCollections",
                json!({"collections": collections, "profileIndex": session.profile_index}),
            )
        {
            return Some(mapped);
        }
        local
    }

    pub fn read_collections(&self) -> std::sync::mpsc::Receiver<Value> {
        let executor = self.clone();
        super::detached(async move {
            let Ok((active_id, profile, _)) = executor.active_profile() else {
                return json!([]);
            };
            let prefs = executor
                .storage
                .read_json(&Storage::prefs_key(&active_id))
                .ok()
                .flatten()
                .unwrap_or_else(|| json!({}));
            executor
                .effective_collections(&profile, &prefs)
                .await
                .filter(Value::is_array)
                .unwrap_or_else(|| json!([]))
        })
    }

    pub fn save_collections(&self, collections: Value) -> std::sync::mpsc::Receiver<bool> {
        let executor = self.clone();
        super::detached(async move {
            executor
                .write_settings(&json!({"key": "libraryCollections", "value": collections}))
                .await
                .is_ok()
        })
    }
}

async fn fetch_catalog_text(
    storage: &Storage,
    client: &Client,
    url: &str,
) -> Result<(i32, Option<String>), String> {
    let first = fetch_text(storage, client, url).await;
    if matches!(&first, Ok((status, _)) if *status < 500) {
        return first;
    }
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(Duration::from_millis(700)).await;
    fetch_text(storage, client, url).await
}

async fn home_feed_row(
    storage: &Storage,
    client: &Client,
    prefs: &Value,
    language: &str,
    feed: &Value,
) -> Result<Option<Value>, String> {
    let content_type = feed.get("type").and_then(Value::as_str).unwrap_or("movie");
    let catalog_id = feed.get("id").and_then(Value::as_str).unwrap_or_default();
    let transport_url = feed
        .get("transportUrl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let extra = json!({});
    let data = if transport_url == "tmdb://builtin" {
        let Some(api_key) = prefs.get("tmdbApiKey").and_then(Value::as_str) else {
            return Ok(None);
        };
        let url = core_value(
            "tmdbBuiltinCatalogUrl",
            json!({"contentType": content_type, "extra": extra, "apiKey": api_key, "language": language}),
        )
        .and_then(|value| value.as_str().map(ToOwned::to_owned));
        let Some(url) = url else { return Ok(None) };
        let response = match fetch_json(&client, &url).await {
            Ok(response) => response,
            Err(error) => {
                crate::log!(
                    "[fluxa-native] TMDB catalog request failed for {}: {error}",
                    url_without_query(&url)
                );
                return Ok(None);
            }
        };
        let results = response
            .get("results")
            .cloned()
            .unwrap_or_else(|| json!([]));
        core_value(
            "tmdbBulkMetas",
            json!({"itemsJson": results.to_string(), "requestedType": content_type, "language": language}),
        )
        .unwrap_or_else(|| json!([]))
    } else {
        let Some(url) = core_value(
            "buildResourceUrl",
            json!({
                "transportUrl": transport_url,
                "resource": "catalog",
                "contentType": content_type,
                "id": catalog_id,
                "extraJson": extra.to_string()
            }),
        )
        .and_then(|value| value.as_str().map(ToOwned::to_owned)) else {
            return Ok(None);
        };
        let (status_code, body) = match fetch_catalog_text(storage, client, &url).await {
            Ok(response) => response,
            Err(error) => {
                crate::log!(
                    "[fluxa-native] catalog request failed for {}: {error}",
                    url_without_query(&url)
                );
                return Ok(None);
            }
        };
        match parse_catalog_items(&url, status_code, body.as_deref(), "discover") {
            Ok(items) => Value::Array(items),
            Err(error) => {
                crate::report!("[fluxa-native] catalog response rejected by Core: {error}");
                return Ok(None);
            }
        }
    };
    let items = annotate_catalog_items(
        data.as_array().map(Vec::as_slice).unwrap_or_default(),
        transport_url,
        content_type,
    )?;
    if items.is_empty() {
        return Ok(None);
    }
    let label = feed
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("Catalog");
    let home_title = feed
        .get("homeTitle")
        .and_then(Value::as_str)
        .unwrap_or(label);
    Ok(Some(json!({
        "id": feed.get("key"),
        "name": home_title,
        "semanticName": home_title,
        "type": content_type,
        "items": items,
        "addonName": label.split(" - ").next().unwrap_or(label),
        "transportUrl": transport_url,
        "catalogId": catalog_id,
        "canLoadMore": feed.get("supportsSkip").and_then(Value::as_bool).unwrap_or(true)
    })))
}
