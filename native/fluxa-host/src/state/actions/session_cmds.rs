use super::*;

pub(crate) fn session_commands(
    action: &NativeAction,
    profile: &Value,
    saved: &Value,
) -> Option<Vec<Value>> {
    let commands = match action {
        NativeAction::CoreCommand { command } => {
            if command["type"] == "clearPlaybackProgressRequested"
                && let Some(id) = command.pointer("/meta/id").and_then(Value::as_str)
            {
                fluxa_ui::crumble(id);
            }
            vec![command.clone()]
        }
        NativeAction::LoadMore { .. } => Vec::new(),
        NativeAction::Folder { .. }
        | NativeAction::DetailModal { .. }
        | NativeAction::Browse { .. }
        | NativeAction::OpenDetailPage => {
            return None;
        }
        NativeAction::Back => {
            crate::skins::close_page();
            vec![navigation(Route::Home)]
        }
        NativeAction::Navigate { destination } => match {
            crate::skins::close_page();
            destination
        } {
            Route::Home => vec![
                navigation(Route::Home),
                json!({
                    "type": "refreshContinueWatchingRequested",
                    "profile": profile,
                    "language": profile_language(saved),
                    "source": "navigation",
                }),
            ],
            Route::Library => vec![
                navigation(Route::Library),
                json!({"type": "libraryHydrateRequested", "profileId": profile.get("id")}),
            ],
            Route::Discover => vec![
                navigation(Route::Discover),
                discover_command(profile, "movie", "", "", "", true),
            ],
            Route::Calendar => {
                let (year, month) = current_year_month();
                vec![
                    navigation(Route::Calendar),
                    json!({"type": "calendarMonthRequested", "profile": profile, "year": year, "month": month, "plannedItems": []}),
                ]
            }
            Route::Settings => vec![navigation(Route::Settings)],
            Route::Live => vec![navigation(Route::Live)],
            _ => return None,
        },
        NativeAction::DiscoverType { content_type } => {
            vec![discover_command(profile, content_type, "", "", "", true)]
        }
        NativeAction::DiscoverCatalog {
            content_type,
            catalog_key,
            extra_name,
            extra_value,
            ..
        }
        | NativeAction::DiscoverFilters {
            content_type,
            catalog_key,
            extra_name,
            extra_value,
            ..
        } => vec![discover_command(
            profile,
            content_type,
            catalog_key,
            extra_name,
            extra_value,
            false,
        )],
        NativeAction::CalendarMonth { year, month } => vec![
            json!({"type": "calendarMonthRequested", "profile": profile, "year": year, "month": month, "plannedItems": []}),
        ],
        NativeAction::Detail { id, item_type, .. } | NativeAction::Play { id, item_type } => vec![
            navigation(Route::Detail),
            json!({
                "type": "detailLoadRequested",
                "id": id,
                "contentType": item_type,
                "language": profile_language(saved),
                "profile": profile,
                "preview": match action {
                    NativeAction::Detail { preview, .. } => preview.clone(),
                    _ => Value::Null,
                },
            }),
            json!({
                "type": "detailSecondaryRequested",
                "id": id,
                "contentType": item_type,
                "language": profile_language(saved),
                "profile": profile,
            }),
        ],
        NativeAction::ToggleWatchlist { item } => {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                fluxa_ui::crumble(id);
            }
            vec![json!({"type": "toggleWatchlistRequested", "item": item, "profile": profile})]
        }
        NativeAction::ToggleFavorite { item } => {
            vec![json!({"type": "toggleLibraryStatusRequested", "list": "liked", "item": item})]
        }
        NativeAction::ToggleStatus { list, item } => {
            vec![json!({"type": "toggleLibraryStatusRequested", "list": list, "item": item})]
        }
        NativeAction::SettingsChange { key, value } => {
            let mut commands = vec![json!({"type": "settingsChanged", "key": key, "value": value})];
            let exclusive = match (key.as_str(), value.as_bool()) {
                ("expandedPosters", Some(true)) => Some("posterHoverPreview"),
                ("posterHoverPreview", Some(true)) => Some("expandedPosters"),
                _ => None,
            };
            if let Some(other) = exclusive {
                commands.push(json!({"type": "settingsChanged", "key": other, "value": false}));
            }
            commands
        }
        NativeAction::StartPlayback { item } => {
            vec![crate::playback::player::direct_playback_command(
                item, profile, saved,
            )]
        }
        NativeAction::PlayTrailer { .. }
        | NativeAction::SettingsSection { .. }
        | NativeAction::AccountToggle { .. }
        | NativeAction::LogOut
        | NativeAction::MediaServer { .. }
        | NativeAction::Usenet { .. }
        | NativeAction::MediaCommand { .. }
        | NativeAction::OpenFile { .. }
        | NativeAction::OauthCallback { .. }
        | NativeAction::OpenLink { .. }
        | NativeAction::Search { .. } => return None,
    };
    Some(commands)
}
