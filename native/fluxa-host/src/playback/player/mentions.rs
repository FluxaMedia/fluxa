//! While paused: who the last lines name, with pictures. It asks the player for the lines
//! it has read already, and for the characters when the video begins: pausing loads nothing.
use super::*;
use crate::Snapshot;

const SETTLED: f64 = 0.5;
const PATIENCE: Duration = Duration::from_secs(3);
const FACE: f32 = 96.0;
/// How often the lines the player has read ahead are looked at, and how far.
const LOOK: Duration = Duration::from_secs(10);
const AHEAD: f64 = 40.0;

#[derive(Default)]
pub(super) struct Mentions {
    pub(super) shown: Vec<fluxa_ui::PlayerSpeaker>,
    lines: Option<Value>,
    /// Where the lines were read, and whether the characters were there by then.
    done: Option<(f64, bool)>,
    asked: Option<String>,
    paused_at: Option<Instant>,
    looked: Option<Instant>,
    /// Pictures of those the next lines name, until they are asked for.
    faces: Vec<String>,
    /// The ones asked for in this episode.
    pictured: Vec<String>,
}

impl PlayerSession {
    /// The answer of the player has no other way to wake the window while paused.
    pub(crate) fn mentions_due(&self) -> bool {
        self.mentions.done.is_none()
            && self.mentions.paused_at.is_some_and(|at| at.elapsed() < PATIENCE)
    }
}

/// Loads the pictures of who is named next while the video plays, in the size of the pause
/// screen.
pub(crate) fn fetch_faces(state: &mut RendererState) {
    let (Some(player), Some(gpu)) = (state.player.as_mut(), state.gpu.as_mut()) else {
        return;
    };
    let side = (FACE * gpu.ui.pixels_per_point() - 0.01).ceil() as u32;
    for face in std::mem::take(&mut player.mentions.faces) {
        gpu.artwork.texture_for_priority(
            Some(&face),
            [side; 2],
            fluxa_artwork::Priority::Prefetch,
        );
    }
}

pub(super) fn tick(
    player: &mut PlayerSession,
    session: &SessionHandle,
    snapshot: &Snapshot,
    video: &mut dyn VideoBackend,
    enabled: bool,
) {
    if !enabled || !player.status.has_frame {
        return;
    }
    // Without a title there are no characters, but the cast may still be known.
    // The episode's own id where there is one: a season has characters the first had not.
    let id = player
        .meta
        .get("lastVideoId")
        .and_then(Value::as_str)
        .filter(|id| id.contains(':'))
        .map(str::to_owned)
        .or_else(|| logos::title_id(&player.meta))
        .unwrap_or_default();
    if !id.is_empty() && player.mentions.asked.as_ref() != Some(&id) {
        player.mentions.asked = Some(id.clone());
        let _ = session.dispatch(json!({
            "type": "charactersRequested",
            "id": id,
            "search": anime_title(player, snapshot),
        }));
    }
    let characters = snapshot
        .pointer("/lookup/characters")
        .filter(|found| !id.is_empty() && found["id"] == id.as_str())
        .map(|found| &found["characters"]);
    let position = player.status.position;
    if !player.status.paused {
        if player.mentions.paused_at.take().is_some() {
            player.mentions.shown.clear();
            player.mentions.lines = None;
            player.mentions.done = None;
        }
        let due = player.mentions.looked.is_none_or(|at| at.elapsed() >= LOOK);
        if characters.is_none() || !due {
            return;
        }
        let lines = video.past_lines().and_then(|lines| serde_json::from_str(&lines).ok());
        if let Some(lines) = lines {
            player.mentions.looked = Some(Instant::now());
            for face in named(player, &lines, characters, position + AHEAD)
                .into_iter()
                .filter_map(|one| one.photo)
            {
                if !player.mentions.pictured.contains(&face) {
                    player.mentions.pictured.push(face.clone());
                    player.mentions.faces.push(face);
                }
            }
        }
        return;
    }
    player.mentions.paused_at.get_or_insert_with(Instant::now);
    if player.mentions.done.is_some_and(|(at, _)| (at - position).abs() > SETTLED) {
        player.mentions.done = None;
        player.mentions.lines = None;
    }
    if player.mentions.lines.is_none() {
        player.mentions.lines = video
            .past_lines()
            .and_then(|lines| serde_json::from_str(&lines).ok());
    }
    let known = characters.is_some();
    let Some(lines) = player.mentions.lines.take() else {
        return;
    };
    if player.mentions.done.is_none_or(|(_, before)| before != known) {
        player.mentions.shown = named(player, &lines, characters, position);
        player.mentions.done = Some((position, known));
        crate::host_log(format!(
            "paused scene: {} lines, characters {}, {} shown, {} ms after the pause",
            lines.as_array().map_or(0, Vec::len),
            characters.and_then(Value::as_array).map_or(0, Vec::len),
            player.mentions.shown.len(),
            player.mentions.paused_at.map_or(0, |at| at.elapsed().as_millis())
        ));
    }
    player.mentions.lines = Some(lines);
}

fn named(
    player: &PlayerSession,
    lines: &Value,
    characters: Option<&Value>,
    position: f64,
) -> Vec<fluxa_ui::PlayerSpeaker> {
    core_value(
        "playerMentions",
        json!({
            "position": position,
            "lines": lines,
            "characters": characters.cloned().unwrap_or_else(|| json!([])),
            "cast": player.people.iter().map(|member| json!({
                "name": member.name,
                "character": member.role,
                "photo": member.photo,
            })).collect::<Vec<_>>(),
        }),
    )
    .and_then(|mut plan| serde_json::from_value(plan["speakers"].take()).ok())
    .unwrap_or_default()
}

/// The title to look for by name, only for something animated.
fn anime_title(player: &PlayerSession, snapshot: &Snapshot) -> Option<String> {
    let meta = [Some(&player.meta), snapshot.pointer("/detail/meta")]
        .into_iter()
        .flatten()
        .filter(|meta| logos::title_id(meta) == logos::title_id(&player.meta))
        .find(|meta| {
            ["genres", "genre"].iter().any(|key| {
                meta[*key].as_array().into_iter().flatten().any(|genre| {
                    genre.as_str().is_some_and(|genre| {
                        ["animation", "anime"].contains(&genre.to_lowercase().as_str())
                    })
                })
            })
        })?;
    ["name", "title"]
        .iter()
        .find_map(|key| meta.get(*key)?.as_str())
        .map(str::to_owned)
}
