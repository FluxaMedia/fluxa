use super::*;
use std::sync::mpsc::TryRecvError;

const STEP: Duration = Duration::from_millis(250);
const SETTLED: Duration = Duration::from_millis(800);
const JUMP: f64 = 3.0;

#[derive(Default)]
pub(super) struct Speakers {
    pub(super) shown: Vec<fluxa_ui::PlayerSpeaker>,
    url: Option<String>,
    hidden: Option<String>,
    selected: Option<String>,
    state: Value,
    heard: Vec<String>,
    reading: Vec<Receiver<Option<ExtractedSubtitle>>>,
    stepped: Option<(Instant, f64)>,
    jumped: Option<Instant>,
}

pub(super) fn tick(player: &mut PlayerSession, video: &mut dyn VideoBackend, enabled: bool) {
    if !enabled || !player.status.has_frame {
        if player.speakers.hidden.is_some() {
            decode_hidden(video, None);
        }
        player.speakers = Speakers::default();
        return;
    }
    player.speakers.heard.extend(video.dialogue());
    let position = player.status.position;
    if let Some((at, before)) = player.speakers.stepped {
        if (position - before).abs() > JUMP {
            player.speakers.jumped = Some(Instant::now());
        }
        if at.elapsed() < STEP {
            return;
        }
    }
    player.speakers.stepped = Some((Instant::now(), position));
    if player.speakers.url != player.loaded_url {
        player.speakers = Speakers {
            url: player.loaded_url.clone(),
            hidden: player.speakers.hidden.take(),
            stepped: player.speakers.stepped,
            ..Speakers::default()
        };
    }
    let tracks: Vec<VideoTrack> = video
        .tracks()
        .into_iter()
        .filter(|track| track.subtitle)
        .collect();
    let settled = player
        .speakers
        .jumped
        .is_none_or(|at| at.elapsed() >= SETTLED);
    let can_read_ahead = settled
        && player.torrent_link.is_none()
        && player.panel.is_none()
        && player.controls_visible();
    let speakers = &mut player.speakers;
    speakers
        .reading
        .retain(|receiver| match receiver.try_recv() {
            Ok(found) => {
                speakers
                    .heard
                    .extend(found.into_iter().flat_map(|found| found.dialogue));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
    let plan = core_value(
        "playerSpeakersStep",
        json!({
            "state": without_null(speakers.state.take()),
            "position": position,
            "heard": std::mem::take(&mut speakers.heard),
            "cast": player.people.iter().map(|member| json!({
                "name": member.name,
                "character": member.role,
                "photo": member.photo,
            })).collect::<Vec<_>>(),
            "canReadAhead": can_read_ahead,
            "tracks": tracks.iter().map(|track| json!({
                "id": track.id,
                "title": track.title,
                "format": track.format,
                "selected": track.selected,
                "external": track.external,
                "forced": track.forced,
            })).collect::<Vec<_>>(),
        }),
    );
    let Some(mut plan) = plan else {
        return;
    };
    speakers.state = plan["state"].take();
    speakers.shown = serde_json::from_value(plan["speakers"].take()).unwrap_or_default();
    let track = plan["track"].as_str().map(str::to_owned);
    let hidden = track.clone().filter(|_| plan["hidden"] == true);
    let selected = tracks
        .iter()
        .find(|track| track.selected)
        .map(|track| track.id.clone());
    if speakers.hidden != hidden || speakers.selected != selected {
        if hidden.is_some() || speakers.hidden.is_some() {
            decode_hidden(video, hidden.as_deref());
        }
        speakers.hidden = hidden;
        speakers.selected = selected;
    }
    let (Some(track), Some(url)) = (track, speakers.url.clone()) else {
        return;
    };
    for piece in plan["pieces"].as_array().into_iter().flatten() {
        let (Some(start), Some(length)) = (piece["start"].as_f64(), piece["length"].as_f64())
        else {
            continue;
        };
        speakers
            .reading
            .extend(video.extract_subtitle(&url, &track, start, length));
    }
}

fn decode_hidden(video: &mut dyn VideoBackend, track: Option<&str>) {
    let mut set = |name: &str, value: &str| {
        video.command(VideoCommand::Mpv(
            ["set", name, value].map(str::to_owned).to_vec(),
        ));
    };
    set("secondary-sub-visibility", "no");
    set("secondary-sid", track.unwrap_or("no"));
}

fn without_null(state: Value) -> Value {
    if state.is_null() { json!({}) } else { state }
}
