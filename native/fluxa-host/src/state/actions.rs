use crate::*;

mod playback_items;
mod remember;
mod routing;
mod session_cmds;
mod settings_actions;
mod snapshot;
mod text_edit;
pub(crate) use playback_items::*;
pub(crate) use remember::*;
pub(crate) use routing::*;
pub(crate) use session_cmds::*;
pub(crate) use settings_actions::*;
pub(crate) use snapshot::*;
pub(crate) use text_edit::*;

fn hero_or_card_playback(action: &fluxa_skin::ResolvedAction, home: &HomeModel) -> Option<Value> {
    if action.name != "play" {
        return None;
    }
    let id = action.args.get("id")?.as_str()?;
    let item_type = action.args.get("type")?.as_str()?;
    let resume = home.resume_for(id);
    if resume.is_some_and(|card| card.upcoming) {
        return None;
    }
    let raw = home
        .hero_slides
        .iter()
        .find(|slide| slide.item_id.as_deref() == Some(id))
        .map(|slide| slide.raw.clone())
        .or_else(|| fluxa_ui::card_raw(id))?;
    Some(playback_target(&raw, resume, None, series_start(id, item_type)))
}

fn lacks_episode(item: &Value) -> bool {
    let series = item
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| matches!(kind, "series" | "tv" | "show"));
    series
        && item
            .get("lastVideoId")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
}

pub(crate) fn native_action_for_node(
    node: u64,
    home: &HomeModel,
    library: &LibraryModel,
    library_tab: LibraryTab,
    discover: &DiscoverModel,
    folder: &FolderModel,
    folder_tab: usize,
    calendar: &CalendarModel,
    detail: &DetailModel,
    settings: &SettingsModel,
    route: Route,
    hero: Option<&HomeHero>,
) -> Option<NativeAction> {
    if let Some(item) = crate::skins::skin_action(node).and_then(|action| hero_or_card_playback(&action, home)) {
        return Some(NativeAction::StartPlayback { item });
    }
    if let Some(action) = crate::skins::action_for_node(node) {
        return Some(action);
    }
    if let Some(action) = crate::skins::skin_action(node).filter(|action| action.name == "resume") {
        let card = home.resume_for(action.args.get("id")?.as_str()?)?;
        if card.upcoming {
            return Some(NativeAction::Play {
                id: card.id.clone()?,
                item_type: card.item_type.clone()?,
            });
        }
        let item = playback_target(&card.raw, Some(card), None, None);
        if lacks_episode(&item) {
            return Some(NativeAction::Play {
                id: card.id.clone()?,
                item_type: card.item_type.clone()?,
            });
        }
        return Some(NativeAction::StartPlayback { item });
    }
    let destination = match node {
        NODE_HOME => Some(Route::Home),
        NODE_LIBRARY => Some(Route::Library),
        NODE_DISCOVER => Some(Route::Discover),
        NODE_CALENDAR => Some(Route::Calendar),
        fluxa_ui::NODE_LIVE_TV => Some(Route::Live),
        NODE_PROFILE => Some(Route::Settings),
        fluxa_ui::NODE_SIDEBAR_SEARCH => Some(Route::Discover),
        fluxa_ui::NODE_SIDEBAR_DOWNLOADS => Some(Route::Library),
        _ => None,
    };
    if let Some(destination) = destination {
        return Some(NativeAction::Navigate { destination });
    }
    if route == Route::Discover {
        if let Some(entry) =
            fluxa_ui::discover_recent(node).and_then(|index| discover.recent_searches.get(index))
        {
            return Some(NativeAction::Search {
                query: entry.clone(),
            });
        }
        if node == fluxa_ui::NODE_DISCOVER_TYPE_BASE {
            return Some(NativeAction::DiscoverType {
                content_type: if node == fluxa_ui::NODE_DISCOVER_TYPE_BASE {
                    "movie".to_owned()
                } else {
                    "series".to_owned()
                },
            });
        }
        if node == fluxa_ui::NODE_DISCOVER_CATALOG_BASE {
            let index = (node - fluxa_ui::NODE_DISCOVER_CATALOG_BASE) as usize;
            if let Some(catalog) = discover
                .catalogs
                .iter()
                .filter(|catalog| catalog.content_type == discover.content_type)
                .nth(index)
            {
                return Some(NativeAction::DiscoverCatalog {
                    content_type: discover.content_type.clone(),
                    catalog_key: catalog.key.clone(),
                    extra_name: discover.selected_extra_name.clone(),
                    extra_value: discover.selected_extra_value.clone(),
                    query: discover.query.clone(),
                });
            }
        }
    }
    if route == Route::Calendar {
        if (fluxa_ui::NODE_CALENDAR_EVENT_BASE..fluxa_ui::NODE_CALENDAR_EVENT_BASE + 10)
            .contains(&node)
        {
            let day = calendar.selected_day?;
            let entry = calendar
                .entries_for_day(day)
                .nth((node - fluxa_ui::NODE_CALENDAR_EVENT_BASE) as usize)?;
            return Some(NativeAction::Detail {
                id: entry.card.id.clone()?,
                item_type: entry.card.item_type.clone()?,
                preview: entry.card.preview(),
            });
        }
        if node == fluxa_ui::NODE_CALENDAR_PREV || node == fluxa_ui::NODE_CALENDAR_NEXT {
            let delta = if node == fluxa_ui::NODE_CALENDAR_PREV {
                -1
            } else {
                1
            };
            let mut year = calendar.year;
            let mut month = calendar.month + delta;
            if month < 1 {
                year -= 1;
                month = 12;
            } else if month > 12 {
                year += 1;
                month = 1;
            }
            return Some(NativeAction::CalendarMonth { year, month });
        }
    }
    if route == Route::Settings {
        if node == fluxa_ui::NODE_SETTINGS_BACK {
            return Some(NativeAction::Navigate {
                destination: Route::Home,
            });
        }
        if node == fluxa_ui::NODE_SETTINGS_SWITCH_PROFILE {
            return Some(NativeAction::Navigate {
                destination: Route::Profiles,
            });
        }
        if node == fluxa_ui::NODE_SETTINGS_LOG_OUT {
            return Some(NativeAction::LogOut);
        }
        if let Some(provider) = node
            .checked_sub(fluxa_ui::NODE_SETTINGS_ACCOUNT_BASE)
            .and_then(|slot| fluxa_ui::ACCOUNT_PROVIDERS.get(slot as usize))
        {
            return Some(NativeAction::AccountToggle {
                provider: (*provider).to_owned(),
            });
        }
        if matches!(
            node,
            fluxa_ui::NODE_SETTINGS_SERVER_JELLYFIN
                | fluxa_ui::NODE_SETTINGS_SERVER_EMBY
                | fluxa_ui::NODE_SETTINGS_SERVER_PLEX
                | fluxa_ui::NODE_SETTINGS_SERVER_CONNECT
        ) || fluxa_ui::server_index(node).is_some()
        {
            return Some(NativeAction::MediaServer { node });
        }
        if crate::screens::usenet::is_node(node) {
            return Some(NativeAction::Usenet { node });
        }
        if let Some(index) = fluxa_ui::settings_page_for_node(node) {
            return Some(NativeAction::SettingsSection { index });
        }
        if (fluxa_ui::NODE_SETTINGS_ROW_BASE
            ..fluxa_ui::NODE_SETTINGS_ROW_BASE
                + fluxa_ui::SETTINGS_SECTIONS
                    .iter()
                    .map(|section| section.rows.len())
                    .sum::<usize>() as u64)
            .contains(&node)
        {
            let index = (node - fluxa_ui::NODE_SETTINGS_ROW_BASE) as usize;
            let setting = fluxa_ui::settings_row_by_index(index)?;
            return Some(NativeAction::SettingsChange {
                key: setting.key.to_owned(),
                value: settings.next_value_for(setting, home.form_factor.into()),
            });
        }
    }
    if route == Route::Detail {
        if node == fluxa_ui::NODE_DETAIL_BACK {
            return Some(NativeAction::Back);
        }
        if node == fluxa_ui::NODE_DETAIL_WATCHLIST {
            return Some(NativeAction::ToggleWatchlist {
                item: detail.item.clone(),
            });
        }
        if node == fluxa_ui::NODE_DETAIL_COMPLETED {
            return Some(NativeAction::ToggleStatus {
                list: "completed".to_owned(),
                item: detail.item.clone(),
            });
        }
        if node == fluxa_ui::NODE_DETAIL_DROPPED {
            return Some(NativeAction::ToggleStatus {
                list: "dropped".to_owned(),
                item: detail.item.clone(),
            });
        }
        if node == fluxa_ui::NODE_DETAIL_FAVORITE {
            return Some(NativeAction::ToggleFavorite {
                item: detail.item.clone(),
            });
        }
        if let Some(index) = node
            .checked_sub(fluxa_ui::NODE_DETAIL_TRAILER_BASE)
            .map(|offset| offset as usize)
            .filter(|index| *index < detail.shown_trailers().len())
        {
            let shown = detail.shown_trailers();
            let mut urls = vec![shown[index].url.clone()];
            urls.extend(
                shown
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .map(|(_, card)| card.url.clone()),
            );
            return Some(NativeAction::PlayTrailer {
                item: detail.item.clone(),
                urls,
            });
        }
        if node == fluxa_ui::NODE_DETAIL_PLAY {
            if !detail.id.is_empty() {
                return Some(NativeAction::StartPlayback {
                    item: playback_target(
                        &detail.item,
                        detail.resume.as_ref(),
                        None,
                        first_playable_episode(detail),
                    ),
                });
            }
        }
        if node >= fluxa_ui::NODE_DETAIL_EPISODE_BASE {
            let episode = detail
                .episodes
                .get((node - fluxa_ui::NODE_DETAIL_EPISODE_BASE) as usize)?;
            return Some(NativeAction::StartPlayback {
                item: episode_target(detail, episode),
            });
        }
        if node >= fluxa_ui::NODE_DETAIL_SEASON_BASE {
            return None;
        }
        if (fluxa_ui::NODE_DETAIL_CAST_BASE..fluxa_ui::NODE_DETAIL_TRAILER_BASE).contains(&node) {
            let index = (node - fluxa_ui::NODE_DETAIL_CAST_BASE) as usize;
            let member = detail.cast.iter().chain(&detail.crew).nth(index)?;
            return Some(NativeAction::Search {
                query: member.name.clone(),
            });
        }
        if (fluxa_ui::NODE_DETAIL_SIMILAR_BASE..fluxa_ui::NODE_DETAIL_CAST_BASE).contains(&node) {
            let card = detail.linked_card(node)?;
            return Some(NativeAction::Detail {
                id: card.id.as_ref()?.clone(),
                item_type: card.item_type.as_ref()?.clone(),
                preview: card.preview(),
            });
        }
    }
    if matches!(route, Route::Home | Route::Discover) && node >= fluxa_ui::NODE_PREVIEW_BASE {
        let slot = node - fluxa_ui::NODE_PREVIEW_BASE;
        let index = (slot / fluxa_ui::PREVIEW_ACTIONS) as usize;
        let card = if route == Route::Home {
            home.card_at(index)?
        } else {
            discover.results.get(index)?
        };
        let id = card.id.as_ref()?.clone();
        let item_type = card.item_type.as_ref()?.clone();
        return Some(match slot % fluxa_ui::PREVIEW_ACTIONS {
            0 => NativeAction::StartPlayback {
                item: playback_target(
                    &card.raw,
                    home.resume_for(&id),
                    None,
                    series_start(&id, &item_type),
                ),
            },
            1 => NativeAction::ToggleWatchlist {
                item: card.raw.cloned(),
            },
            2 => NativeAction::Detail {
                id,
                item_type,
                preview: card.preview(),
            },
            3 => {
                let watched = library
                    .personal
                    .get(&id)
                    .is_some_and(|personal| personal.watched);
                NativeAction::CoreCommand {
                    command: json!({
                        "type": "markWatchedRequested",
                        "seriesId": id,
                        "videoIds": [id],
                        "watched": !watched,
                        "meta": card.raw,
                    }),
                }
            }
            _ => NativeAction::CoreCommand {
                command: json!({
                    "type": "clearPlaybackProgressRequested",
                    "meta": card.raw,
                }),
            },
        });
    }
    let (id, item_type, preview) = if route == Route::Library && node >= NODE_CARD_BASE {
        let card = library
            .cards(library_tab)
            .get((node - NODE_CARD_BASE) as usize)?;
        (card.id.as_ref()?, card.item_type.as_ref()?, card.preview())
    } else if route == Route::Discover && node >= NODE_CARD_BASE {
        let card = discover.results.get((node - NODE_CARD_BASE) as usize)?;
        (card.id.as_ref()?, card.item_type.as_ref()?, card.preview())
    } else if route == Route::Folder {
        if node == fluxa_ui::NODE_FOLDER_BACK {
            return Some(NativeAction::Back);
        }
        let card = folder.card_at(folder_tab, node.checked_sub(NODE_CARD_BASE)? as usize)?;
        (card.id.as_ref()?, card.item_type.as_ref()?, card.preview())
    } else if node == fluxa_ui::NODE_HERO_WATCHLIST {
        return Some(NativeAction::ToggleWatchlist {
            item: hero?.raw.clone(),
        });
    } else if node == NODE_PLAY || node == NODE_MORE_INFO {
        if let Some(hero) = hero
            && let (Some(id), Some(item_type)) = (hero.item_id.as_ref(), hero.item_type.as_ref())
        {
            if node == NODE_MORE_INFO {
                return Some(NativeAction::Detail {
                    id: id.clone(),
                    item_type: item_type.clone(),
                    preview: hero.raw.clone(),
                });
            }
            return Some(NativeAction::StartPlayback {
                item: playback_target(
                    &hero.raw,
                    home.resume_for(id),
                    None,
                    series_start(id, item_type),
                ),
            });
        }
        (
            home.item_id.as_ref()?,
            home.item_type.as_ref()?,
            Value::Null,
        )
    } else if route == Route::Home && node >= NODE_CARD_BASE {
        let card = home.card_at((node - NODE_CARD_BASE) as usize)?;
        if card.row_kind == fluxa_ui::HomeRowKind::Collection {
            return Some(NativeAction::Folder {
                id: card.id.as_ref()?.clone(),
            });
        }
        if card.row_kind == fluxa_ui::HomeRowKind::Continue && !card.upcoming {
            let item = playback_target(&card.raw, Some(card), None, None);
            return Some(match (lacks_episode(&item), &card.id, &card.item_type) {
                (true, Some(id), Some(item_type)) => NativeAction::Play {
                    id: id.clone(),
                    item_type: item_type.clone(),
                },
                _ => NativeAction::StartPlayback { item },
            });
        }
        (card.id.as_ref()?, card.item_type.as_ref()?, card.preview())
    } else {
        return None;
    };
    if node == NODE_PLAY {
        Some(NativeAction::Play {
            id: id.clone(),
            item_type: item_type.clone(),
        })
    } else {
        Some(NativeAction::Detail {
            id: id.clone(),
            item_type: item_type.clone(),
            preview,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailer_resolution_does_not_reproject() {
        let old = Snapshot::from_value(
            json!({"home": {"categories": [1, 2]}, "trailer": {"resolutions": {}}}),
        );
        let new = Snapshot::from_value(
            json!({"home": {"categories": [1, 2]}, "trailer": {"resolutions": {"a": 1}}}),
        );
        assert!(!projection_inputs_changed(&old, &new));
    }

    #[test]
    fn new_catalog_page_reprojects() {
        let old = Snapshot::from_value(json!({"home": {"categories": [1]}, "trailer": {}}));
        let new = Snapshot::from_value(json!({"home": {"categories": [1, 2]}, "trailer": {}}));
        assert!(projection_inputs_changed(&old, &new));
        assert!(projection_inputs_changed(
            &old,
            &Snapshot::from_value(json!({"trailer": {}}))
        ));
    }

    #[test]
    fn episodes_numbered_by_another_service_keep_their_id() {
        let show = json!({"id": "tt1655610", "type": "series", "videos": [
            {"id": "kitsu:6165:2", "season": 2, "episode": 2},
            {"id": "kitsu:6165:3", "season": 2, "episode": 3},
        ]});
        let video = |item: &Value| item["lastVideoId"].as_str().map(ToOwned::to_owned);
        let picked = playback_target(&show, None, Some("kitsu:6165:3"), None);
        assert_eq!(video(&picked).as_deref(), Some("kitsu:6165:3"));

        let card = json!({"id": "tt1655610", "type": "series"});
        let picked = playback_target(&card, None, Some("kitsu:6165:3"), None);
        assert_eq!(video(&picked).as_deref(), Some("kitsu:6165:3"));

        let mut resumed = show.clone();
        resumed["lastVideoId"] = "kitsu:6165:2".into();
        assert_eq!(
            video(&playback_item(&resumed, None, None)).as_deref(),
            Some("kitsu:6165:2")
        );
    }

    #[test]
    fn a_picked_episode_goes_on_at_its_own_position() {
        let position = |library: &Value, id: &str| {
            let detail = DetailModel {
                item: json!({"id": "tt1", "type": "series"}),
                resume: Some(HomeCard {
                    raw: json!({"lastVideoId": "tt1:1:3", "timeOffset": 23, "duration": 694}).into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let episode = fluxa_ui::DetailEpisode {
                id: id.to_owned(),
                resume: fluxa_ui::saved_position(library, id),
                ..Default::default()
            };
            episode_target(&detail, &episode)["timeOffset"].as_i64()
        };
        let library = json!({"progress": {
            "tt1:1:1": {"timeOffset": 682, "duration": 700},
            "tt1:1:2": {"timeOffset": 412, "duration": 709},
            "tt1:1:3": {"timeOffset": 20, "duration": 694},
        }});
        assert_eq!(position(&library, "tt1:1:1"), None);
        assert_eq!(position(&library, "tt1:1:2"), Some(412));
        assert_eq!(position(&library, "tt1:1:3"), Some(23));
        assert_eq!(position(&library, "tt1:1:4"), None);
    }

    #[test]
    fn hero_play_starts_playback_instead_of_opening_detail() {
        let mut home = HomeModel::default();
        home.hero_slides = vec![HomeHero {
            item_id: Some("tt1655610".to_owned()),
            raw: json!({"id": "tt1655610", "type": "series", "name": "Harbor Lights"}),
            ..HomeHero::default()
        }]
        .into();
        let action = fluxa_skin::ResolvedAction {
            name: "play".to_owned(),
            args: [("id", "tt1655610"), ("type", "series")]
                .map(|(name, value)| (name.to_owned(), json!(value)))
                .into(),
        };
        let item = hero_or_card_playback(&action, &home).unwrap();
        assert_eq!(item["name"], "Harbor Lights");
        assert_eq!(item["lastVideoId"], "tt1655610:1:1");
    }

    #[test]
    fn anime_ids_start_without_a_season() {
        assert_eq!(series_start("kitsu:45951", "series").as_deref(), Some("kitsu:45951:1"));
        assert_eq!(series_start("tmdb:42", "series").as_deref(), Some("tmdb:42:1:1"));
    }

    #[test]
    fn a_card_without_episodes_resumes_an_anime_service_episode() {
        let card = json!({"id": "tt7263328", "type": "series", "timeOffset": 90,
            "lastVideoId": "kitsu:49194:4", "lastEpisodeNumber": 4});
        let item = playback_item(&card, None, None);
        assert_eq!(item["lastVideoId"], "kitsu:49194:4");
        assert_eq!(item["timeOffset"], 90);

        let card = json!({"id": "kitsu:1", "type": "series", "lastVideoId": "kitsu:49194:4"});
        assert!(playback_item(&card, None, None).get("lastVideoId").is_none());
    }

    #[test]
    fn progress_from_another_title_is_still_dropped() {
        let item = json!({"id": "tt1655610", "type": "series", "timeOffset": 90,
            "lastVideoId": "tt9522300:1:4", "videos": [{"id": "tt1655610:1:1"}]});
        let item = playback_item(&item, None, None);
        assert!(item.get("lastVideoId").is_none());
        assert!(item.get("timeOffset").is_none());
    }
}
