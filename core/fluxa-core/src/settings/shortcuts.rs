use serde::Deserialize;
use serde_json::{Map, Value, json};

struct Action {
    id: &'static str,
    player: bool,
    defaults: &'static [&'static str],
}

const ACTIONS: &[Action] = &[
    Action {
        id: "nav_home",
        player: false,
        defaults: &["1"],
    },
    Action {
        id: "nav_library",
        player: false,
        defaults: &["2"],
    },
    Action {
        id: "nav_discover",
        player: false,
        defaults: &["3"],
    },
    Action {
        id: "nav_calendar",
        player: false,
        defaults: &["4"],
    },
    Action {
        id: "nav_settings",
        player: false,
        defaults: &["5", "ctrl+comma", "meta+comma"],
    },
    Action {
        id: "focus_search",
        player: false,
        defaults: &["ctrl+f", "/"],
    },
    Action {
        id: "open_search",
        player: false,
        defaults: &["ctrl+k", "meta+k"],
    },
    Action {
        id: "go_back",
        player: false,
        defaults: &["alt+left"],
    },
    Action {
        id: "toggle_window_fullscreen",
        player: false,
        defaults: &["f11"],
    },
    Action {
        id: "player_play_pause",
        player: true,
        defaults: &["k", "space", "pad:south"],
    },
    Action {
        id: "player_seek_back",
        player: true,
        defaults: &["left", "j", "pad:left"],
    },
    Action {
        id: "player_seek_forward",
        player: true,
        defaults: &["right", "l", "pad:right"],
    },
    Action {
        id: "player_seek_big_back",
        player: true,
        defaults: &["shift+left"],
    },
    Action {
        id: "player_seek_big_forward",
        player: true,
        defaults: &["shift+right"],
    },
    Action {
        id: "player_seek_start",
        player: true,
        defaults: &["home"],
    },
    Action {
        id: "player_seek_end",
        player: true,
        defaults: &["end"],
    },
    Action {
        id: "player_seek_percent_0",
        player: true,
        defaults: &["0"],
    },
    Action {
        id: "player_seek_percent_1",
        player: true,
        defaults: &["1"],
    },
    Action {
        id: "player_seek_percent_2",
        player: true,
        defaults: &["2"],
    },
    Action {
        id: "player_seek_percent_3",
        player: true,
        defaults: &["3"],
    },
    Action {
        id: "player_seek_percent_4",
        player: true,
        defaults: &["4"],
    },
    Action {
        id: "player_seek_percent_5",
        player: true,
        defaults: &["5"],
    },
    Action {
        id: "player_seek_percent_6",
        player: true,
        defaults: &["6"],
    },
    Action {
        id: "player_seek_percent_7",
        player: true,
        defaults: &["7"],
    },
    Action {
        id: "player_seek_percent_8",
        player: true,
        defaults: &["8"],
    },
    Action {
        id: "player_seek_percent_9",
        player: true,
        defaults: &["9"],
    },
    Action {
        id: "player_frame_step",
        player: true,
        defaults: &["."],
    },
    Action {
        id: "player_frame_back",
        player: true,
        defaults: &["comma"],
    },
    Action {
        id: "player_cycle_audio",
        player: true,
        defaults: &["a", "pad:north"],
    },
    Action {
        id: "player_cycle_subtitles",
        player: true,
        defaults: &["c", "pad:west"],
    },
    Action {
        id: "player_subtitle_delay_decrease",
        player: true,
        defaults: &["z"],
    },
    Action {
        id: "player_subtitle_delay_increase",
        player: true,
        defaults: &["x"],
    },
    Action {
        id: "player_volume_up",
        player: true,
        defaults: &["up", "pad:up"],
    },
    Action {
        id: "player_volume_down",
        player: true,
        defaults: &["down", "pad:down"],
    },
    Action {
        id: "player_mute",
        player: true,
        defaults: &["m"],
    },
    Action {
        id: "player_speed_decrease",
        player: true,
        defaults: &["["],
    },
    Action {
        id: "player_speed_increase",
        player: true,
        defaults: &["]"],
    },
    Action {
        id: "player_skip_active",
        player: true,
        defaults: &["s"],
    },
    Action {
        id: "player_next_episode",
        player: true,
        defaults: &["n", "pad:start"],
    },
    Action {
        id: "player_fullscreen",
        player: true,
        defaults: &["f"],
    },
    Action {
        id: "player_anime4k_toggle",
        player: true,
        defaults: &["u"],
    },
    Action {
        id: "player_anime4k_mode_next",
        player: true,
        defaults: &["shift+u"],
    },
    Action {
        id: "player_anime4k_mode_prev",
        player: true,
        defaults: &[],
    },
    Action {
        id: "player_boost_toggle",
        player: true,
        defaults: &["b"],
    },
    Action {
        id: "player_previous_episode",
        player: true,
        defaults: &["p"],
    },
    Action {
        id: "player_mark_segment",
        player: true,
        defaults: &["shift+i"],
    },
    Action {
        id: "player_toggle_stats",
        player: true,
        defaults: &["i"],
    },
];

const NAMED_KEYS: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "space",
    "enter",
    "escape",
    "tab",
    "backspace",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
    "insert",
    "comma",
    "plus",
    "minus",
];

const PAD_KEYS: &[&str] = &[
    "south", "east", "north", "west", "up", "down", "left", "right", "start",
];
const ALWAYS_RESERVED: &[&str] = &["escape", "tab", "shift+tab", "enter", "backspace"];
const BARE_NAVIGATION: &[&str] = &["left", "right", "up", "down", "space"];

#[derive(Default)]
struct Chord {
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    key: String,
}

impl Chord {
    fn parse(raw: &str) -> Option<Self> {
        let mut chord = Self::default();
        let lowered = raw.trim().to_lowercase();
        let (modifiers, key) = match lowered.rsplit_once('+') {
            Some((head, "")) => (head.strip_suffix('+').unwrap_or(head), "plus"),
            Some((head, tail)) => (head, tail),
            None => ("", lowered.as_str()),
        };
        for part in modifiers.split('+').filter(|part| !part.is_empty()) {
            match part {
                "ctrl" | "control" => chord.ctrl = true,
                "alt" | "option" => chord.alt = true,
                "shift" => chord.shift = true,
                "meta" | "cmd" | "super" | "win" => chord.meta = true,
                _ => return None,
            }
        }
        let is_function = key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number));
        let is_char = key.chars().count() == 1 && key != "+";
        let is_pad = modifiers.is_empty()
            && key
                .strip_prefix("pad:")
                .is_some_and(|button| PAD_KEYS.contains(&button));
        if !(is_function || is_char || is_pad || NAMED_KEYS.contains(&key)) {
            return None;
        }
        chord.key = key.to_owned();
        Some(chord)
    }

    fn is_pad(&self) -> bool {
        self.key.starts_with("pad:")
    }

    fn has_command_modifier(&self) -> bool {
        self.ctrl || self.alt || self.meta || self.is_pad()
    }

    fn is_function(&self) -> bool {
        self.key.len() > 1 && self.key.starts_with('f') && self.key[1..].parse::<u8>().is_ok()
    }

    fn id(&self) -> String {
        let mut parts = Vec::new();
        for (on, name) in [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.meta, "meta"),
        ] {
            if on {
                parts.push(name);
            }
        }
        parts.push(&self.key);
        parts.join("+")
    }

    fn label(&self) -> String {
        if let Some(button) = self.key.strip_prefix("pad:") {
            let name = match button {
                "south" => "A",
                "east" => "B",
                "west" => "X",
                "north" => "Y",
                "up" => "D-pad Up",
                "down" => "D-pad Down",
                "left" => "D-pad Left",
                "right" => "D-pad Right",
                _ => "Start",
            };
            return format!("Select + {name}");
        }
        let mut parts = Vec::new();
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.meta, "Meta"),
        ] {
            if on {
                parts.push(name.to_owned());
            }
        }
        parts.push(match self.key.as_str() {
            "left" => "Left".to_owned(),
            "right" => "Right".to_owned(),
            "up" => "Up".to_owned(),
            "down" => "Down".to_owned(),
            "comma" => ",".to_owned(),
            "plus" => "+".to_owned(),
            "minus" => "-".to_owned(),
            "escape" => "Esc".to_owned(),
            "pageup" => "Page Up".to_owned(),
            "pagedown" => "Page Down".to_owned(),
            key => {
                let mut chars = key.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            }
        });
        parts.join(" + ")
    }
}

fn normalize(raw: &str) -> Option<String> {
    Chord::parse(raw).map(|chord| chord.id())
}

fn effective(overrides: &Value, action: &Action) -> Vec<String> {
    match overrides.get(action.id).and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(|chord| normalize(chord.as_str()?))
            .collect(),
        None => action
            .defaults
            .iter()
            .map(|chord| (*chord).to_owned())
            .collect(),
    }
}

fn overrides_object(overrides: &Value) -> Map<String, Value> {
    overrides.as_object().cloned().unwrap_or_default()
}

pub(crate) fn bindings_json(args_json: &str) -> Option<String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Args {
        overrides: Value,
    }
    let args: Args = serde_json::from_str(args_json).ok()?;
    let actions = ACTIONS
        .iter()
        .map(|action| {
            let chords = effective(&args.overrides, action);
            let label = chords
                .iter()
                .filter_map(|chord| Chord::parse(chord))
                .map(|chord| chord.label())
                .collect::<Vec<_>>()
                .join(" / ");
            json!({
                "id": action.id,
                "scope": if action.player { "player" } else { "app" },
                "chords": chords,
                "label": label,
                "custom": args.overrides.get(action.id).is_some(),
            })
        })
        .collect::<Vec<_>>();
    Some(json!({ "actions": actions }).to_string())
}

pub(crate) fn resolve_json(args_json: &str) -> Option<String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Args {
        chord: String,
        overrides: Value,
        player: bool,
        typing: bool,
    }
    let args: Args = serde_json::from_str(args_json).ok()?;
    let chord = Chord::parse(&args.chord)?;
    if args.typing && !chord.has_command_modifier() && !chord.is_function() {
        return Some(json!({ "action": null }).to_string());
    }
    let id = chord.id();
    let action = ACTIONS
        .iter()
        .filter(|action| {
            if args.player {
                action.player || matches!(action.id, "go_back" | "toggle_window_fullscreen")
            } else {
                !action.player
            }
        })
        .find(|action| effective(&args.overrides, action).contains(&id))
        .map(|action| action.id);
    Some(json!({ "action": action }).to_string())
}

pub(crate) fn assign_json(args_json: &str) -> Option<String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Args {
        overrides: Value,
        action: String,
        chord: Option<String>,
        reset: bool,
    }
    let args: Args = serde_json::from_str(args_json).ok()?;
    let target = ACTIONS.iter().find(|action| action.id == args.action)?;
    let mut overrides = overrides_object(&args.overrides);
    if args.reset {
        overrides.remove(target.id);
        return Some(json!({ "ok": true, "overrides": overrides, "displaced": [] }).to_string());
    }
    let Some(raw) = args.chord else {
        overrides.insert(target.id.to_owned(), json!([]));
        return Some(json!({ "ok": true, "overrides": overrides, "displaced": [] }).to_string());
    };
    let Some(chord) = Chord::parse(&raw) else {
        return Some(json!({ "ok": false, "error": "invalid" }).to_string());
    };
    let id = chord.id();
    let reserved = ALWAYS_RESERVED.contains(&id.as_str())
        || (!target.player && BARE_NAVIGATION.contains(&id.as_str()));
    if reserved {
        return Some(json!({ "ok": false, "error": "reserved" }).to_string());
    }
    let mut displaced = Vec::new();
    for other in ACTIONS.iter().filter(|other| other.id != target.id) {
        let chords = effective(&args.overrides, other);
        if chords.contains(&id) {
            let kept = chords
                .into_iter()
                .filter(|chord| *chord != id)
                .collect::<Vec<_>>();
            overrides.insert(other.id.to_owned(), json!(kept));
            displaced.push(other.id);
        }
    }
    let pad = chord.is_pad();
    let mut kept = effective(&args.overrides, target)
        .into_iter()
        .filter(|existing| existing.starts_with("pad:") != pad)
        .collect::<Vec<_>>();
    kept.push(id);
    overrides.insert(target.id.to_owned(), json!(kept));
    Some(json!({ "ok": true, "overrides": overrides, "displaced": displaced }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(function: fn(&str) -> Option<String>, args: Value) -> Value {
        serde_json::from_str(&function(&args.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn modifier_order_and_case_are_normalized() {
        assert_eq!(normalize("Shift+CTRL+K").as_deref(), Some("ctrl+shift+k"));
        assert_eq!(normalize("ctrl++").as_deref(), Some("ctrl+plus"));
        assert!(normalize("hyper+k").is_none());
    }

    #[test]
    fn typing_blocks_bare_keys_but_not_commands() {
        let resolve = |chord: &str| {
            call(resolve_json, json!({ "chord": chord, "typing": true }))["action"].clone()
        };
        assert_eq!(resolve("1"), Value::Null);
        assert_eq!(resolve("ctrl+f"), json!("focus_search"));
        assert_eq!(resolve("f11"), json!("toggle_window_fullscreen"));
    }

    #[test]
    fn search_chord_works_from_a_text_field_but_not_the_player() {
        let resolve = |chord: &str, player: bool| {
            call(
                resolve_json,
                json!({ "chord": chord, "player": player, "typing": true }),
            )["action"]
                .clone()
        };
        assert_eq!(resolve("ctrl+k", false), json!("open_search"));
        assert_eq!(resolve("meta+k", false), json!("open_search"));
        assert_eq!(resolve("ctrl+k", true), Value::Null);
    }

    #[test]
    fn player_actions_only_resolve_while_playing() {
        let resolve = |player: bool| {
            call(resolve_json, json!({ "chord": "k", "player": player }))["action"].clone()
        };
        assert_eq!(resolve(true), json!("player_play_pause"));
        assert_eq!(resolve(false), Value::Null);
    }

    #[test]
    fn assigning_a_taken_chord_displaces_the_old_holder() {
        let out = call(
            assign_json,
            json!({ "action": "nav_library", "chord": "m", "overrides": {} }),
        );
        assert_eq!(out["displaced"], json!(["player_mute"]));
        assert_eq!(out["overrides"]["player_mute"], json!([]));
        assert_eq!(out["overrides"]["nav_library"], json!(["m"]));
    }

    #[test]
    fn navigation_keys_cannot_be_bound_to_app_actions() {
        let out = call(
            assign_json,
            json!({ "action": "nav_home", "chord": "escape", "overrides": {} }),
        );
        assert_eq!(out["error"], "reserved");
        let out = call(
            assign_json,
            json!({ "action": "nav_home", "chord": "left", "overrides": {} }),
        );
        assert_eq!(out["error"], "reserved");
        let out = call(
            assign_json,
            json!({ "action": "player_mute", "chord": "left", "overrides": {} }),
        );
        assert_eq!(out["ok"], true);
    }

    #[test]
    fn reset_restores_defaults() {
        let out = call(
            assign_json,
            json!({ "action": "player_mute", "reset": true, "overrides": {"player_mute": ["x"]} }),
        );
        let bindings = call(bindings_json, json!({ "overrides": out["overrides"] }));
        let mute = bindings["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["id"] == "player_mute")
            .unwrap();
        assert_eq!(mute["chords"], json!(["m"]));
        assert_eq!(mute["custom"], false);
    }

    #[test]
    fn pad_chord_keeps_keyboard_binding() {
        let out = call(
            assign_json,
            json!({ "action": "player_mute", "chord": "pad:north", "overrides": {} }),
        );
        let mute = &out["overrides"]["player_mute"];
        assert_eq!(mute, &json!(["m", "pad:north"]));
        assert_eq!(out["displaced"], json!(["player_cycle_audio"]));
    }

    #[test]
    fn pad_chord_resolves_while_typing() {
        let out = call(
            resolve_json,
            json!({ "chord": "pad:south", "player": true, "typing": true }),
        );
        assert_eq!(out["action"], "player_play_pause");
    }
}
