use super::*;

pub(super) fn build_items(player: &PlayerSession, menu: Menu) -> (String, Vec<(PanelRow, Item)>) {
    let language = player.language.as_str();
    let tracks = menu_tracks(player);
    let text = |key: &str| localized(key, language);
    match menu {
        Menu::Tracks if player.track_lang.is_some() => {
            let (subtitles, name) = player.track_lang.clone().unwrap_or_default();
            let mut back = row(text("player.back"), None, false, Item::LanguageBack);
            back.0.back = true;
            let mut rows = vec![back];
            let members = tracks
                .iter()
                .filter(|track| track.subtitle == subtitles && group_label(track, language) == name)
                .enumerate()
                .map(|(index, track)| track_row(track, index, language, subtitles));
            rows.extend(members);
            (String::new(), rows)
        }
        Menu::Tracks if player.compact => {
            let mut rows = vec![heading(text("player.audio"))];
            flat_tracks(
                &mut rows,
                tracks.iter().filter(|t| !t.subtitle).collect(),
                language,
                false,
            );
            rows.extend(stepper(
                text("player.audio_delay"),
                format!("{:.1}s", player.audio_delay),
                Item::AudioDelay(-DELAY_STEP),
                Item::AudioDelay(DELAY_STEP),
            ));
            rows.extend(external_audio_row(player, language));
            rows.push(heading(text("player.subtitles")));
            let subtitles: Vec<&VideoTrack> = tracks.iter().filter(|t| t.subtitle).collect();
            let mut off = row(
                text("player.off"),
                None,
                !subtitles.iter().any(|track| track.selected),
                Item::Subtitle(None),
            );
            off.0.badge = Some("–".to_owned());
            rows.push(off);
            flat_tracks(&mut rows, subtitles, language, true);
            let mut style = row(text("player.subtitle_style"), None, false, Item::OpenStyle);
            style.0.icon = Some("Settings".to_owned());
            style.0.chevron = true;
            rows.push(style);
            (String::new(), rows)
        }
        Menu::Tracks => {
            let mut rows = vec![heading(text("player.audio"))];
            grouped(
                &mut rows,
                tracks.iter().filter(|t| !t.subtitle).collect(),
                language,
                false,
            );
            rows.extend(stepper(
                text("player.audio_delay"),
                format!("{:.1}s", player.audio_delay),
                Item::AudioDelay(-DELAY_STEP),
                Item::AudioDelay(DELAY_STEP),
            ));
            rows.extend(external_audio_row(player, language));
            rows.push(heading(text("player.subtitles")));
            let subtitles: Vec<&VideoTrack> = tracks.iter().filter(|t| t.subtitle).collect();
            rows.push(row(
                text("player.off"),
                None,
                !subtitles.iter().any(|track| track.selected),
                Item::Subtitle(None),
            ));
            grouped(&mut rows, subtitles, language, true);
            let mut style = row(text("player.subtitle_style"), None, false, Item::OpenStyle);
            style.0.chevron = true;
            style.0.separated = true;
            rows.push(style);
            let delay = (player.subtitle_delay.abs() > 0.05)
                .then(|| format!("{:+.1}s", player.subtitle_delay).replace('-', "−"));
            let mut sync = row(text("player.subtitle_sync"), delay, false, Item::OpenSync);
            sync.0.chevron = true;
            rows.push(sync);
            (String::new(), rows)
        }
        Menu::Speed => {
            let rows = SPEEDS
                .iter()
                .map(|speed| {
                    let label = if *speed == 1.0 && !player.compact {
                        text("player.speed_standard")
                    } else {
                        format!("{speed}x")
                    };
                    let value =
                        (*speed == 1.0 && player.compact).then(|| text("player.speed_standard"));
                    row(
                        label,
                        value,
                        (player.speed - speed).abs() < 0.01,
                        Item::Speed(*speed),
                    )
                })
                .collect();
            let title = if player.compact {
                "player.speed_title"
            } else {
                "player.speed"
            };
            (text(title), rows)
        }
        Menu::Chapters => {
            let chapters = &player.status.chapters;
            let position = player.status.position;
            let duration = player.status.duration;
            let current = chapters.iter().rposition(|(start, _)| *start <= position);
            let mut back = row(text("player.back"), None, false, Item::CloseMenu);
            back.0.back = true;
            let rows = std::iter::once(back)
                .chain(chapters.iter().enumerate().map(|(index, (start, name))| {
                    let end = chapters.get(index + 1).map_or(duration, |next| next.0);
                    let (mut panel, item) = row(
                        name.clone(),
                        None,
                        current == Some(index),
                        Item::Seek(*start),
                    );
                    panel.detail = Some(format!(
                        "{} – {}",
                        fluxa_ui::format_time(*start),
                        fluxa_ui::format_time(end)
                    ));
                    panel.frame = Some(*start);
                    (panel, item)
                }))
                .collect();
            (text("player.chapters"), rows)
        }
        Menu::Episodes => {
            let rows = episodes(player)
                .into_iter()
                .filter_map(|video| {
                    let id = video.get("id").and_then(Value::as_str)?;
                    let number = |key: &str| video.get(key).and_then(Value::as_i64).unwrap_or(0);
                    let episode = video
                        .get("episode")
                        .and_then(Value::as_i64)
                        .unwrap_or_else(|| number("number"));
                    let name = video
                        .get("name")
                        .or_else(|| video.get("title"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let mut entry = row(
                        format!("{}. {}", episode, name),
                        None,
                        player.overlay.current_id() == Some(id),
                        Item::Episode(id.to_owned()),
                    );
                    entry.0.thumbnail = video
                        .get("thumbnail")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    entry.0.detail = ["overview", "description"]
                        .iter()
                        .find_map(|key| video.get(*key).and_then(Value::as_str))
                        .filter(|detail| !detail.is_empty())
                        .map(str::to_owned);
                    Some(entry)
                })
                .collect();
            (text("player.episodes"), rows)
        }
        Menu::Settings => {
            let aspect = match ASPECTS[player.aspect] {
                "-1" => text("player.aspect_auto"),
                other => other.to_owned(),
            };
            let sleep = match SLEEP_MINUTES[player.sleep] {
                0 => text("player.off"),
                minutes => text("player.minutes_format").replace("%s", &minutes.to_string()),
            };
            let mut anime4k = row(text("player.anime4k"), None, false, Item::Upscaling);
            anime4k.0.switch = Some(player.anime4k);
            let mode = text(&format!("player.anime4k_mode_{}", player.upscaling));
            let mut stats = row(text("player.playback_summary"), None, false, Item::Stats);
            stats.0.switch = Some(player.stats_visible);
            let mut rows = vec![anime4k];
            if player.anime4k {
                rows.push(row(
                    text("player.anime4k_mode"),
                    Some(mode),
                    false,
                    Item::UpscalingMode,
                ));
            }
            rows.extend([
                row(
                    text("player.video_fit"),
                    Some(text(&format!("player.fit_{}", player.fit))),
                    false,
                    Item::Fit,
                ),
                row(
                    text("player.aspect_ratio"),
                    Some(aspect),
                    false,
                    Item::Aspect,
                ),
                row(text("player.sleep_timer"), Some(sleep), false, Item::Sleep),
                stats,
            ]);
            (text("player.settings"), rows)
        }
        Menu::UpscalingModes => {
            let rows = super::super::UPSCALING_MODES
                .iter()
                .map(|mode| {
                    row(
                        text(&format!("player.anime4k_mode_{mode}")),
                        None,
                        player.upscaling == *mode,
                        Item::UpscalingPreset(mode),
                    )
                })
                .collect();
            (text("player.anime4k_mode"), rows)
        }
        Menu::Style if player.compact => (text("player.subtitle_style"), style_rows(player)),
        Menu::Style => {
            let mut back = row(text("player.back"), None, false, Item::StyleBack);
            back.0.back = true;
            let rows = std::iter::once(back)
                .chain(fluxa_ui::subtitle_style_rows(language).into_iter().map(
                    |(key, label, options)| {
                        let current = player.style.get(key);
                        if options.is_empty() {
                            let mut entry = row(label, None, false, Item::Style(key));
                            entry.0.switch =
                                Some(current.and_then(Value::as_bool).unwrap_or(false));
                            entry
                        } else {
                            let value = current.and_then(Value::as_str).unwrap_or(options[0]);
                            row(
                                label,
                                Some(fluxa_ui::option_label(key, value, language)),
                                false,
                                Item::Style(key),
                            )
                        }
                    },
                ))
                .collect();
            (text("player.subtitle_style"), rows)
        }
        Menu::Sync => {
            let mut rows = Vec::new();
            let role = |role: fluxa_ui::SyncRole, mut entry: (PanelRow, Item)| {
                entry.0.sync = Some(role);
                entry
            };
            rows.push(role(
                fluxa_ui::SyncRole::Back,
                row(text("player.subtitle_sync"), None, false, Item::SyncBack),
            ));
            if player.subtitle_delay.abs() > 0.05 {
                rows.push(role(
                    fluxa_ui::SyncRole::Reset,
                    row(text("player.sync_reset"), None, false, Item::SyncReset),
                ));
            }
            let syncable = subtitle_sync::active_url(player).is_some();
            let status = if syncable {
                player.sync.message.as_ref().map(|(key, arg)| match arg {
                    Some(arg) => text(key).replace("%s", arg),
                    None => text(key),
                })
            } else {
                Some(text("player.sync_unavailable"))
            };
            rows.push(role(
                fluxa_ui::SyncRole::Reading,
                row(
                    format!("{:+.1}s", player.subtitle_delay).replace('-', "−"),
                    status,
                    false,
                    Item::None,
                ),
            ));
            rows.push(role(
                fluxa_ui::SyncRole::Minus,
                row(
                    format!("−{DELAY_STEP:.1}"),
                    None,
                    false,
                    Item::SubtitleDelay(-DELAY_STEP),
                ),
            ));
            rows.push(role(
                fluxa_ui::SyncRole::Plus,
                row(
                    format!("+{DELAY_STEP:.1}"),
                    None,
                    false,
                    Item::SubtitleDelay(DELAY_STEP),
                ),
            ));
            if !syncable {
                return (text("player.subtitle_sync"), rows);
            }
            let mut auto = row(
                text("player.sync_audio"),
                None,
                false,
                Item::Sync(subtitle_sync::Kind::Audio),
            );
            auto.0.icon = Some("AudioLines".to_owned());
            auto.0.detail = Some(text("player.sync_audio_hint"));
            rows.push(role(fluxa_ui::SyncRole::Auto, auto));
            let references = subtitle_sync::references(player, language);
            if !references.is_empty() {
                let mut entry = row(
                    text("player.sync_match"),
                    None,
                    player.sync.matches_open,
                    Item::SyncMatches,
                );
                entry.0.icon = Some("Captions".to_owned());
                entry.0.detail = Some(text("player.sync_match_hint"));
                rows.push(role(fluxa_ui::SyncRole::Method, entry));
                if player.sync.matches_open {
                    rows.extend(references.into_iter().map(|(index, label)| {
                        role(
                            fluxa_ui::SyncRole::Choice,
                            row(
                                label,
                                None,
                                false,
                                Item::Sync(subtitle_sync::Kind::Reference(index)),
                            ),
                        )
                    }));
                }
            }
            let mut pick = row(
                text("player.sync_manual"),
                None,
                false,
                Item::Sync(subtitle_sync::Kind::Manual),
            );
            pick.0.icon = Some("MessageSquare".to_owned());
            pick.0.detail = Some(text("player.sync_manual_hint"));
            pick.0.chevron = true;
            rows.push(role(fluxa_ui::SyncRole::Method, pick));
            (text("player.subtitle_sync"), rows)
        }
        Menu::SyncCues => {
            let mut rows = vec![heading(text("player.sync_pick"))];
            rows.extend(
                player
                    .sync
                    .cues
                    .iter()
                    .enumerate()
                    .map(|(index, (start, line))| {
                        let current = *start <= player.status.position
                            && player
                                .sync
                                .cues
                                .get(index + 1)
                                .is_none_or(|(next, _)| *next > player.status.position);
                        let seconds = *start as u32;
                        let stamp = match seconds / 3600 {
                            0 => format!("{}:{:02}", seconds / 60, seconds % 60),
                            hours => {
                                format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60)
                            }
                        };
                        row(
                            line.replace('\n', " "),
                            Some(stamp),
                            current,
                            Item::SyncCue(index),
                        )
                    }),
            );
            (text("player.subtitle_sync"), rows)
        }
    }
}
