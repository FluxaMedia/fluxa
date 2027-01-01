use crate::*;

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|_| cfg!(debug_assertions))
}

pub fn size() -> Option<(f64, f64)> {
    let size = setting("FLUXA_PREVIEW_SIZE")?;
    let (width, height) = size.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

pub(crate) fn form_factor(requested: &str) -> String {
    setting("FLUXA_PREVIEW_FORM").unwrap_or_else(|| requested.to_owned())
}

pub(crate) fn platform() -> Option<fluxa_ui::UiPlatform> {
    fluxa_ui::UiPlatform::parse(&setting("FLUXA_PREVIEW_PLATFORM")?)
}

pub(crate) fn fixture_snapshot(live: &crate::Snapshot) -> Option<crate::Snapshot> {
    static SNAPSHOT: std::sync::OnceLock<Option<serde_json::Value>> = std::sync::OnceLock::new();
    let fixture = SNAPSHOT
        .get_or_init(|| {
            setting("FLUXA_PREVIEW_FIXTURE")?;
            let seed = match setting("FLUXA_PREVIEW_FIXTURE_FILE") {
                Some(path) => serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?,
                None => {
                    serde_json::from_str(include_str!("../../../fixtures/native-ui-fixture.json"))
                        .ok()?
                }
            };
            Some(fluxa_core::Engine::new(seed).ok()?.snapshot())
        })
        .as_ref()?;
    let mut merged = fixture.clone();
    if let Some(navigation) = live.get("navigation") {
        merged["navigation"] = navigation.clone();
    }
    fixture_overlay(&mut merged);
    Some(crate::Snapshot::from_value(merged))
}

fn fixture_overlay(snapshot: &mut serde_json::Value) {
    let Some(target) = setting("FLUXA_PREVIEW") else {
        return;
    };
    let mut parts = target.split('/');
    match parts.next() {
        Some("calendar") => snapshot["calendar"] = calendar_fixture(),
        Some("library") if parts.next() == Some("downloads") => {
            snapshot["offline"] = downloads_fixture();
        }
        _ => {}
    }
}

fn calendar_fixture() -> serde_json::Value {
    let item = |id: &str, title: &str, episode: &str, date: &str| {
        serde_json::json!({
            "id": id,
            "type": "series",
            "title": title,
            "subtitle": episode,
            "dateIso": date,
        })
    };
    serde_json::json!({
        "year": 2026,
        "month": 11,
        "items": [
            item("fixture-show-a", "Fixture Show", "Pilot", "2026-11-03"),
            item("fixture-show-b", "Second Fixture", "Cold Open", "2026-11-12"),
            item("fixture-show-c", "Third Fixture", "The Long Night", "2026-11-12"),
            item("fixture-show-d", "Fixture Show", "Ledger", "2026-11-18"),
            item("fixture-show-e", "Fourth Fixture", "Harbor", "2026-11-24"),
            item("fixture-show-f", "Fixture Show", "Finale", "2026-11-27"),
        ],
    })
}

pub(crate) fn calendar(mut model: fluxa_ui::CalendarModel) -> fluxa_ui::CalendarModel {
    let Some(target) = setting("FLUXA_PREVIEW") else {
        return model;
    };
    let mut parts = target.split('/');
    if parts.next() != Some("calendar") {
        return model;
    }
    model.today = Some("2026-11-09".to_owned());
    model.selected_day = parts.next().and_then(|day| day.parse().ok());
    model
}

fn downloads_fixture() -> serde_json::Value {
    let row = |id: &str,
               meta: &str,
               name: &str,
               season: Option<u32>,
               episode: Option<u32>,
               title: &str,
               status: &str,
               done: u64,
               total: Option<u64>| {
        serde_json::json!({
            "id": id,
            "metaId": meta,
            "name": name,
            "season": season,
            "episode": episode,
            "episodeTitle": title,
            "status": status,
            "bytesDone": done,
            "bytesTotal": total,
            "percent": total.map_or(0.0, |total| done as f64 * 100.0 / total as f64),
            "speedBps": if status == "downloading" { 2_621_440.0 } else { 0.0 },
            "etaMs": if status == "downloading" { Some(160_000) } else { None },
            "elapsedMs": 90_000,
        })
    };
    let location = serde_json::json!({
        "path": "/home/fluxa/Downloads/Fluxa",
        "label": "Default",
        "freeBytes": 182_000_000_000_u64,
        "totalBytes": 500_000_000_000_u64,
    });
    serde_json::json!({
        "totalSpeedBps": 2_621_440.0,
        "history": [0.0, 900_000.0, 1_800_000.0, 2_400_000.0, 2_621_440.0, 2_100_000.0, 2_621_440.0],
        "location": location,
        "volumes": [location],
        "items": [
            row("dl-1", "fixture-show", "Fixture Show", Some(1), Some(1), "Pilot", "completed", 734_003_200, Some(734_003_200)),
            row("dl-2", "fixture-show", "Fixture Show", Some(1), Some(2), "Cold Open", "downloading", 300_000_000, Some(734_003_200)),
            row("dl-3", "fixture-show", "Fixture Show", Some(1), Some(3), "The Long Night", "queued", 0, None),
            row("dl-4", "fixture-film", "Fixture Film", None, None, "", "paused", 1_200_000_000, Some(2_400_000_000)),
            row("dl-5", "fixture-film-two", "Failed Fixture", None, None, "", "failed", 0, Some(2_400_000_000)),
        ],
    })
}

pub(crate) fn update() -> Option<(fluxa_ui::UpdateState, bool)> {
    let version = "1.8.0".to_owned();
    Some(match setting("FLUXA_PREVIEW_UPDATE")?.as_str() {
        "available" => (fluxa_ui::UpdateState::Available(version), false),
        "popup" => (fluxa_ui::UpdateState::Available(version), true),
        "downloading" => (fluxa_ui::UpdateState::Downloading(49), false),
        "ready" => (fluxa_ui::UpdateState::Ready(version), false),
        _ => return None,
    })
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android"
))]
pub(crate) fn whats_new() -> Option<fluxa_updater::WhatsNew> {
    (setting("FLUXA_PREVIEW_UPDATE")? == "whatsnew").then(|| {
        fluxa_updater::summarize(
            "1.8.0",
            "- feat: show what changed after an update\n- fix(tv): keep focus on the sources screen\n- fix(sync): remove entries from Continue Watching\n- perf: open the home screen sooner",
        )
    })
}

pub(crate) fn guide_fixture() -> Option<(i64, serde_json::Value)> {
    if setting("FLUXA_PREVIEW").as_deref() != Some("live") {
        return None;
    }
    const NOW: i64 = 1_768_508_400_000;
    const HOUR: i64 = 3_600_000;
    let first = NOW.div_euclid(HOUR) * HOUR - 2 * HOUR;
    let names = [
        "Example News",
        "Example Sports",
        "Example Movies",
        "Example Kids",
        "Example Music",
        "Example Nature",
        "Example Cooking",
        "Example Docs",
    ];
    let shows = [
        [
            "Morning Briefing",
            "World Report",
            "The Evening Edition",
            "Late Night Update",
        ],
        [
            "Match of the Day",
            "Studio Hour",
            "Live Football",
            "Highlights",
        ],
        [
            "The Long Voyage",
            "Midnight Express",
            "Harbor Lights",
            "Silent Hills",
        ],
        [
            "Cartoon Block",
            "Puzzle Time",
            "Story Hour",
            "Animal Friends",
        ],
        [
            "Top Twenty",
            "Acoustic Session",
            "Live From The Studio",
            "Night Mix",
        ],
        [
            "Ocean Giants",
            "Forest Life",
            "Desert Wonders",
            "Arctic Nights",
        ],
        [
            "Kitchen Basics",
            "Weekend Bake",
            "Street Food Tour",
            "Dinner In 20",
        ],
        [
            "Hidden Cities",
            "Machines At Work",
            "The Last Frontier",
            "Deep Time",
        ],
    ];
    let iso = |ms: i64| {
        jiff::Timestamp::from_millisecond(ms)
            .map(|time| format!("{time:.0}"))
            .unwrap_or_default()
    };
    let channels = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut cursor = first;
            let mut videos = Vec::new();
            let mut step = 0;
            while cursor < first + 26 * HOUR {
                let length = [HOUR, HOUR / 2, 3 * HOUR / 2, 2 * HOUR][(index + step) % 4];
                let title = shows[index][step % 4];
                videos.push(serde_json::json!({
                    "id": format!("example-tv:{index}:{step}"),
                    "title": title,
                    "startTime": iso(cursor),
                    "endTime": iso(cursor + length),
                }));
                cursor += length;
                step += 1;
            }
            serde_json::json!({
                "id": format!("example-tv:{index}"),
                "type": "tv",
                "name": name,
                "videos": videos,
            })
        })
        .collect::<Vec<_>>();
    let pages = [serde_json::json!({"metasDetailed": channels})];
    let guide = fluxa_effects::core_value(
        "epgBuildGuide",
        serde_json::json!({"pages": pages, "fromMs": first, "toMs": first + 26 * HOUR, "nowMs": NOW}),
    )?;
    Some((NOW, guide))
}

pub(crate) fn seed_profiles(storage: &fluxa_effects::Storage) {
    let Some(target) = setting("FLUXA_PREVIEW") else {
        return;
    };
    let many = target == "profiles";
    if !many && !crate::screens::profiles::stored_profiles(storage).is_empty() {
        return;
    }
    let names: &[&str] = if many {
        &["Anna", "Mike", "Kids", "Guest", "Daniel"]
    } else {
        &["Anna"]
    };
    let profiles = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            serde_json::json!({
                "id": format!("preview-{index}"),
                "name": name,
                "pinHash": if index == 1 { "x" } else { "" },
            })
        })
        .collect::<Vec<_>>();
    crate::screens::profiles::write(storage, "profiles", &serde_json::Value::Array(profiles));
    crate::screens::profiles::write(storage, "active_profile_id", &serde_json::json!(""));
    crate::screens::profiles::write(storage, "welcome_offline", &serde_json::json!(true));
}

pub(crate) fn player_scene() -> Option<String> {
    let target = setting("FLUXA_PREVIEW")?;
    let scene = target.strip_prefix("player")?;
    Some(scene.trim_start_matches('/').to_owned())
}

pub(crate) fn player_demo(state: &mut RendererState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(scene) = player_scene() else {
        return;
    };
    if state.session.is_none() || DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    enter_offline_profile(state);
    crate::playback::player::open_file(state, "about:blank", "Demo");
    crate::playback::player::preview_scene(state, &scene);
}

pub(crate) fn play_demo(state: &mut RendererState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(file) = setting("FLUXA_PREVIEW_PLAY") else {
        return;
    };
    if state.session.is_none() || DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    crate::screens::welcome::handle(state, fluxa_ui::WelcomeRequest::Offline);
    let Some(storage) = state
        .session
        .as_ref()
        .map(|session| session.storage().clone())
    else {
        return;
    };
    let first = crate::screens::profiles::stored_profiles(&storage)
        .first()
        .and_then(|profile| profile.get("id")?.as_str().map(str::to_owned));
    if let Some(id) = first {
        crate::screens::profiles::activate(state, &storage, &id);
    }
    let command = crate::playback::player::open_file(state, &file, "HDR test");
    if let Some(session) = state.session.as_ref() {
        let _ = session.dispatch(command);
    }
}

const PEOPLE: [(&str, &str); 6] = [
    ("Mira Vale", "First Actor"),
    ("Tomas Reed", "Second Actor"),
    ("Captain Anouk", "Third Actor"),
    ("Lena Hart", "Fourth Actor"),
    ("Oskar Finn", "Fifth Actor"),
    ("The Archivist", "Sixth Actor"),
];

pub(crate) fn decorate_player(model: &mut fluxa_ui::PlayerModel) {
    let Some(scene) = player_scene() else {
        return;
    };
    model.passthrough = true;
    model.controls_visible = true;
    model.paused = true;
    model.duration = 2712.0;
    model.position = 754.0;
    model.chapter_spans = [
        (0.0, 0.12, "Opening"),
        (0.12, 0.5, "Act one"),
        (0.5, 0.85, "Act two"),
        (0.85, 1.0, "Credits"),
    ]
    .into_iter()
    .map(
        |(start_fraction, end_fraction, title)| fluxa_ui::ChapterSpan {
            start_fraction,
            end_fraction,
            title: title.to_owned(),
        },
    )
    .collect();
    model.segment_spans = vec![fluxa_ui::SegmentSpan {
        start_fraction: 0.02,
        end_fraction: 0.08,
        kind: fluxa_ui::SkipKind::Intro,
    }];
    model.title = "Beyond the Lighthouse".to_owned();
    model.background =
        Some("https://image.tmdb.org/t/p/w1280/tsRy63Mu5cu8etL1X7ZLyf7UP1M.jpg".to_owned());
    model.season_episode = Some((1, 3));
    model.episode_title = Some("Low Pressure".to_owned());
    model.synopsis = Some("The crew follows a faint signal across the ridge, and every answer they find raises a harder question about who sent it and why they were meant to listen.".to_owned());
    model.chapters = vec![
        (0.0, "Opening".to_owned()),
        (95.0, "The Keeper".to_owned()),
        (610.0, "The Storm".to_owned()),
    ];
    model.has_next = true;
    model.has_previous = true;
    model.has_episodes = true;
    match scene.as_str() {
        "external" => {
            model.external = true;
            model.status = None;
        }
        "sources" => {
            model.passthrough = false;
            model.sources = Some(std::sync::Arc::new(sample_sources()));
            model.sources_hidden = vec![("quality", 9), ("duplicate", 5)];
            model.sources_failed = vec!["ExampleAddon".to_owned()];
        }
        "episodes" => {
            let rows = (1..=6)
                .map(|n| fluxa_ui::PanelRow {
                    label: format!("{n}. Example Episode {n}"),
                    detail: Some("This episode introduces us to the complex life of a consultant with a keen eye for detail, and a long overview that has to wrap.".to_owned()),
                    selected: n == 2,
                    thumbnail: Some("https://image.tmdb.org/t/p/w300/xvQCkzo4m6qWfdlxlwiKyNB2Wn2.jpg".to_owned()),
                    ..Default::default()
                })
                .collect();
            model.panel = Some(fluxa_ui::PlayerPanel {
                title: "Episodes".to_owned(),
                rows,
                ..Default::default()
            });
        }
        "subs" => {
            let rows = [
                "Example.Show.S01E01.HDTV.XviD-GROUP",
                "Example.Show.S01E01.720p.HDTV.x264-GROUP",
                "Example Show - 1x01.srt",
            ]
            .into_iter()
            .map(|name| fluxa_ui::PanelRow {
                label: "Turkish".to_owned(),
                detail: Some(name.to_owned()),
                chips: vec!["ExampleSubs v3".to_owned()],
                ..Default::default()
            })
            .collect();
            model.panel = Some(fluxa_ui::PlayerPanel {
                title: "Subtitles".to_owned(),
                rows,
                ..Default::default()
            });
        }
        "tracks" => {
            let row = |label: &str, value: Option<&str>, selected: bool| fluxa_ui::PanelRow {
                label: label.to_owned(),
                value: value.map(str::to_owned),
                selected,
                ..Default::default()
            };
            let heading = |label: &str| fluxa_ui::PanelRow {
                label: label.to_owned(),
                heading: true,
                ..Default::default()
            };
            let mut rows = vec![heading("Audio"), row("Audio 1", None, true)];
            rows.push(heading("Subtitles"));
            rows.push(row("Off", None, true));
            for (name, count) in [
                ("English", "5"),
                ("Portuguese", "15"),
                ("Turkish", "6"),
                ("Spanish", "8"),
                ("French", "5"),
                ("Italian", "1"),
                ("Arabic", "5"),
                ("Russian", "2"),
                ("Japanese", "1"),
                ("German", "4"),
                ("Korean", "2"),
            ] {
                rows.push(row(name, Some(count), false));
            }
            let split = setting("FLUXA_PREVIEW_FORM").as_deref() == Some("mobile");
            if split {
                for label in ["Subtitle sync", "Subtitle style"] {
                    let mut link = row(label, None, false);
                    link.chevron = true;
                    rows.push(link);
                }
            }
            model.panel = Some(fluxa_ui::PlayerPanel {
                title: if split {
                    String::new()
                } else {
                    "Audio and subtitles".to_owned()
                },
                rows,
                split,
                ..Default::default()
            });
        }
        "loading" => {
            model.passthrough = false;
            model.load_progress = Some(0.42);
            model.paused = false;
        }
        "recommendations" => {
            model.recommendations = [
                serde_json::json!({
                    "id": "fixture-featured",
                    "type": "movie",
                    "name": "Fixture Featured",
                    "year": 2026,
                    "runtime": "1h12min",
                    "genres": ["Family", "Action"],
                    "description": "Fixture recommendation description for visual testing.",
                }),
                serde_json::json!({
                    "id": "fixture-second",
                    "type": "series",
                    "name": "Second Fixture",
                    "year": 2025,
                    "description": "Second fixture recommendation for visual testing.",
                }),
            ]
            .iter()
            .map(|item| fluxa_ui::hero_from_meta(item, "en"))
            .collect();
        }
        "sync" | "chips" => {
            let row = |label: &str, sync: Option<fluxa_ui::SyncRole>| fluxa_ui::PanelRow {
                label: label.to_owned(),
                sync,
                ..Default::default()
            };
            let chips = scene == "chips";
            model.panel = Some(fluxa_ui::PlayerPanel {
                title: "Subtitle sync".to_owned(),
                chips,
                rows: if chips {
                    ["Off", "English", "Turkish", "Arabic", "Hebrew", "Forced"]
                        .iter()
                        .map(|label| row(label, None))
                        .collect()
                } else {
                    vec![
                        row("Back", Some(fluxa_ui::SyncRole::Back)),
                        row("Reset", Some(fluxa_ui::SyncRole::Reset)),
                        fluxa_ui::PanelRow {
                            value: Some("Subtitles appear later".to_owned()),
                            ..row("+0.5s", Some(fluxa_ui::SyncRole::Reading))
                        },
                        row("-", Some(fluxa_ui::SyncRole::Minus)),
                        row("+", Some(fluxa_ui::SyncRole::Plus)),
                        fluxa_ui::PanelRow {
                            detail: Some("Match the audio automatically".to_owned()),
                            ..row("Auto sync", Some(fluxa_ui::SyncRole::Auto))
                        },
                    ]
                },
                ..Default::default()
            });
        }
        "trailer" => {
            model.trailer = true;
            model.paused = false;
        }
        "pause" => {
            model.controls_visible = false;
            model.show_pause_info = true;
            model.description =
                Some("Fixture description for the pause overlay used in visual tests.".to_owned());
            model.people = PEOPLE
                .iter()
                .map(|(role, name)| fluxa_ui::DetailCastMember {
                    name: (*name).to_owned(),
                    role: Some((*role).to_owned()),
                    photo: None,
                })
                .collect();
        }
        "speakers" => {
            model.speakers = PEOPLE
                .iter()
                .take(4)
                .enumerate()
                .map(|(index, (name, actor))| fluxa_ui::PlayerSpeaker {
                    name: (*name).to_owned(),
                    actor: Some((*actor).to_owned()),
                    photo: None,
                    speaking: index == 0,
                })
                .collect();
        }
        "stats" => {
            let rows = |items: &[(&str, &str)]| {
                items
                    .iter()
                    .map(|(label, value)| ((*label).to_owned(), (*value).to_owned()))
                    .collect::<Vec<_>>()
            };
            model.stats = vec![
                fluxa_ui::StatsSection {
                    title: "Video".to_owned(),
                    rows: rows(&[("Codec", "h264"), ("Resolution", "1920x1080 → 1280x720")]),
                },
                fluxa_ui::StatsSection {
                    title: "Audio".to_owned(),
                    rows: rows(&[("Codec", "aac"), ("Channels", "5.1")]),
                },
            ];
        }
        "next" | "still-watching" => {
            model.next_episode = Some(fluxa_ui::NextEpisodeCard {
                label: "S1:E4".to_owned(),
                title: "Fixture Episode Four".to_owned(),
                thumbnail: None,
                countdown: (scene == "next").then_some(7),
                still_watching: scene == "still-watching",
            });
        }
        _ => {}
    }
}

fn sample_sources() -> Vec<fluxa_ui::PlayerSource> {
    let badge = |label: &str| fluxa_ui::SourceBadge {
        label: label.to_owned(),
        ..Default::default()
    };
    let source = |addon: &str, name: &str, detail: &str, badges: Vec<fluxa_ui::SourceBadge>| {
        fluxa_ui::PlayerSource {
            addon: addon.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            badges,
            badges_top: false,
        }
    };
    vec![
        source(
            "ExampleAddon",
            "Fixture 1080p WEB",
            "2.1 GB · English, Turkish",
            vec![badge("1080p"), badge("HDR")],
        ),
        source(
            "ExampleAddon",
            "Fixture 720p HDTV",
            "1.1 GB · English",
            vec![badge("720p")],
        ),
        source(
            "ExampleIndexer",
            "Fixture 2160p Remux",
            "38.4 GB · Japanese, English",
            vec![badge("4K"), badge("Dolby Vision")],
        ),
        source(
            "ExampleSource",
            "Fixture 480p",
            "640 MB · Turkish",
            vec![badge("480p")],
        ),
        source(
            "ExampleHub",
            "Example Hub 4K",
            "[ExampleHost] [5.68 GB] Example.Show.S01E02.Sample.Title.2160p.WEB-DL.DDP5.1.Atmos.HDR10.H.265-GROUP\nHDR DV\nExampleHost | ExampleHub",
            Vec::new(),
        ),
        source(
            "ExampleHub",
            "Example.Show.S01E02.Sample.Title.2160p.WEB-DL.DDP5.1.Atmos.HDR10.H.265-GROUP.mkv",
            "",
            vec![badge("4K")],
        ),
    ]
}

pub(crate) fn watch_demo() -> bool {
    setting("FLUXA_PREVIEW_WATCH").is_some()
}

static NEXT_CHECK: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

pub(crate) fn next_check() -> Option<Instant> {
    *NEXT_CHECK.lock().ok()?
}

fn changed_file(
    variable: &str,
    seen: &std::sync::Mutex<Option<std::time::SystemTime>>,
) -> Option<String> {
    let path = setting(variable)?;
    if let Ok(mut next) = NEXT_CHECK.lock() {
        *next = Some(Instant::now() + Duration::from_millis(300));
    }
    let modified = std::fs::metadata(&path)
        .and_then(|file| file.modified())
        .ok()?;
    let mut seen = seen.lock().ok()?;
    if *seen == Some(modified) {
        return None;
    }
    *seen = Some(modified);
    Some(path)
}

pub(crate) fn reload_tokens() {
    static STYLES: std::sync::Mutex<Option<std::time::SystemTime>> = std::sync::Mutex::new(None);
    if let Some(path) = changed_file("FLUXA_PREVIEW_STYLES", &STYLES) {
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                for problem in fluxa_ui::reload_styles(&text) {
                    host_log(format!("{problem}"));
                }
            }
            Err(error) => host_log(format!("styles not reloaded: {error}")),
        }
    }
}

pub(crate) fn enter_offline_profile(state: &mut RendererState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(target) = setting("FLUXA_PREVIEW") else {
        return;
    };
    if target == "profiles"
        || state.session.is_none()
        || (state.welcome.is_none() && state.profiles.is_none())
        || DONE.swap(true, Ordering::Relaxed)
    {
        return;
    }
    crate::screens::welcome::handle(state, fluxa_ui::WelcomeRequest::Offline);
    let Some(storage) = state
        .session
        .as_ref()
        .map(|session| session.storage().clone())
    else {
        return;
    };
    let first = crate::screens::profiles::stored_profiles(&storage)
        .first()
        .and_then(|profile| profile.get("id")?.as_str().map(str::to_owned));
    if let Some(id) = first {
        crate::screens::profiles::activate(state, &storage, &id);
        queue_route(state);
    }
    install_addon(state);
    apply_settings(state);
}

fn apply_settings(state: &mut RendererState) {
    if let Some(values) = setting("FLUXA_PREVIEW_SETTINGS").and_then(|raw| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok()
    }) {
        for (key, value) in values {
            crate::menus::stream_badges::set_setting(state, &key, value);
        }
    }
}

fn install_addon(state: &mut RendererState) {
    if let Some(url) = setting("FLUXA_PREVIEW_ADDON") {
        state
            .pending_native_actions
            .push(NativeAction::CoreCommand {
                command: serde_json::json!({
                    "type": "addonInstallRequested",
                    "transportUrl": url,
                    "forceRefresh": false,
                }),
            });
    }
}

pub(crate) fn start(state: &mut RendererState) {
    if setting("FLUXA_PREVIEW_REPORT").is_some() {
        state.settings.report_open = true;
        state.settings.report_title = "Playback stalls".to_owned();
    }
    if setting("FLUXA_PREVIEW_WATCH").as_deref() == Some("ticket") {
        state.settings.watch_ticket = fluxa_ui::WatchTicket {
            room: Some("K7M2QX".to_owned()),
            title: Some("Breaking Bad".to_owned()),
            backdrop: Some(
                "https://image.tmdb.org/t/p/w1280/tsRy63Mu5cu8etL1X7ZLyf7UP1M.jpg".to_owned(),
            ),
            episode: Some("S1 · E2 · Cat's in the Bag...".to_owned()),
            host: Some(fluxa_ui::WatchMemberView {
                name: "Anna".to_owned(),
                host: true,
                ..Default::default()
            }),
            members: vec![
                fluxa_ui::WatchMemberView {
                    name: "Anna".to_owned(),
                    host: true,
                    ..Default::default()
                },
                fluxa_ui::WatchMemberView {
                    name: "Marcus".to_owned(),
                    ..Default::default()
                },
            ],
            max_members: 4,
            ..Default::default()
        };
        state.settings.watch_room = Some("K7M2QX".to_owned());
    }
    if watch_demo() && setting("FLUXA_PREVIEW_WATCH").as_deref() != Some("ticket") {
        let member = |name: &str, status: &str, host: bool, you: bool| fluxa_ui::WatchMemberView {
            id: name.to_owned(),
            name: name.to_owned(),
            avatar: None,
            ready: status != "picking",
            buffering: status == "buffering",
            status: status.to_owned(),
            host,
            you,
        };
        state.watch_view = Some(fluxa_ui::WatchTogetherModel {
            language: state.settings.language().to_owned(),
            room_code: Some("K7M2QX".to_owned()),
            max_members: 6,
            host: true,
            members: vec![
                member("Anna", "watching", true, true),
                member("Marcus", "paused", false, false),
                member("Daniel", "buffering", false, false),
                member("Can", "picking", false, false),
            ],
            chat: [
                ("Marcus", "This scene is legendary 🔥🔥", false),
                ("Marcus", "Look at Jesse's face 😂", false),
                (
                    "Anna",
                    "Wait for the buffer to finish, Daniel is lagging",
                    true,
                ),
                ("Daniel", "Tamam geldim 👍 🇹🇷 👨‍👩‍👧", false),
            ]
            .into_iter()
            .enumerate()
            .map(|(id, (name, text, you))| fluxa_ui::WatchChatView {
                id: id as u64,
                by: name.to_owned(),
                avatar: None,
                name: name.to_owned(),
                text: text.to_owned(),
                you,
            })
            .collect(),
            ..Default::default()
        });
    }
    queue_route(state);
}

pub(crate) fn queue_route(state: &mut RendererState) {
    let inset = |name| setting(name).and_then(|value| value.parse::<f32>().ok()).unwrap_or(0.0);
    state.safe_bottom = inset("FLUXA_PREVIEW_SAFE_BOTTOM");
    state.keyboard_inset = inset("FLUXA_PREVIEW_KEYBOARD");
    let Some(target) = setting("FLUXA_PREVIEW") else {
        return;
    };
    let mut parts = target.split('/');
    let destination = Route::parse(parts.next().unwrap_or_default());
    let first = parts.next().unwrap_or_default();
    if let Some(modal) = setting("FLUXA_PREVIEW_MODAL") {
        let (item_type, id) = modal.split_once('/').unwrap_or(("movie", "tt0111161"));
        let (item_type, id, preview) = (item_type.to_owned(), id.to_owned(), Value::Null);
        let action = if state.home.form_factor == fluxa_ui::UiFormFactorJson::Desktop {
            NativeAction::DetailModal {
                item_type,
                id,
                preview,
            }
        } else {
            NativeAction::Detail {
                item_type,
                id,
                preview,
            }
        };
        state.pending_native_actions.push(action);
    }
    if destination == Route::Folder {
        state.pending_native_actions.push(NativeAction::Folder {
            id: first.to_owned(),
        });
    } else if destination == Route::Detail {
        state.pending_native_actions.push(NativeAction::Detail {
            item_type: first.to_owned(),
            id: parts.next().unwrap_or_default().to_owned(),
            preview: Value::Null,
        });
    } else if destination != Route::Home {
        state
            .pending_native_actions
            .push(NativeAction::Navigate { destination });
    }
    if let Some(scroll) = setting("FLUXA_PREVIEW_SCROLL").and_then(|value| value.parse().ok()) {
        state.scroll_set(ScrollKey::Screen(destination), scroll);
    }
    if let Ok(page) = first.parse() {
        state.settings.active_section = page;
        state.settings.section_open = true;
        state.settings.page_open =
            setting("FLUXA_PREVIEW_HUB").is_none() && parts.next() != Some("hub");
    }
    if destination == Route::Settings && first == "hub" {
        state.settings.section_open = false;
    }
    if destination == Route::Library && first == "downloads" {
        state.library_downloads = true;
    }
    if let Some(key) = setting("FLUXA_PREVIEW_MENU")
        && let Some(row) = (0..)
            .map_while(fluxa_ui::settings_row_by_index)
            .find(|row| row.key == key)
    {
        crate::menus::card_menu::open_setting(state, row);
    }
}

pub(crate) fn watch_panel_demo(state: &mut RendererState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if setting("FLUXA_PREVIEW_WATCH").as_deref() != Some("panel")
        || state.session.is_none()
        || DONE.swap(true, Ordering::Relaxed)
    {
        return;
    }
    enter_offline_profile(state);
    crate::playback::player::open_file(state, "about:blank", "Demo");
    state.watch_panel = true;
}

pub(crate) fn profiles_demo(state: &mut RendererState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(scene) = setting("FLUXA_PREVIEW_PROFILES") else {
        return;
    };
    let Some(model) = state.profiles.as_mut() else {
        return;
    };
    if model.profiles.len() < 2 || DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let first = model.profiles[0].clone();
    let locked = model.profiles[1].clone();
    match scene.as_str() {
        "form" => model.open_form(Some(&first)),
        "new" => model.open_form(None),
        "avatars" => model.mode = fluxa_ui::ProfilesMode::Avatars,
        "pin" => {
            model.pin_prompt = Some(fluxa_ui::PinPrompt {
                profile_id: locked.id,
                purpose: fluxa_ui::PinPurpose::Enter,
                pin: String::new(),
                error: Some(fluxa_ui::PinFailure::Incorrect),
            })
        }
        "confirm" => model.confirm_delete = Some(first.id),
        _ => {}
    }
}
