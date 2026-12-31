use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) const SCENE_SECONDS: f64 = 45.0;
const KEPT_SECONDS: f64 = 90.0;
const JUMP_SECONDS: f64 = 5.0;
const NAMELESS_LIMIT: usize = 12;
const SHOWN: usize = 4;
const SIGN_NAMES: [&str; 17] = [
    "caption",
    "chptr",
    "ed",
    "karaoke",
    "lyrics",
    "note",
    "op",
    "screen",
    "sign",
    "signs",
    "song",
    "songs",
    "text",
    "title",
    "titolo",
    "type",
    "надпись",
];
const SONG_AND_SIGN_STYLES: [&str; 11] = [
    "ed", "ending", "karaoke", "lyrics", "op", "opening", "sign", "signs", "song", "songs", "title",
];

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Input {
    state: State,
    position: f64,
    heard: Vec<String>,
    cast: Vec<Member>,
    can_read_ahead: bool,
    tracks: Vec<Track>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Track {
    id: String,
    title: Option<String>,
    format: Option<String>,
    selected: bool,
    external: bool,
    forced: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct State {
    lines: Vec<String>,
    from: Option<f64>,
    to: f64,
    named: bool,
    nameless: usize,
    track: Option<String>,
    without_names: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Member {
    pub(super) name: String,
    pub(super) character: Option<String>,
    pub(super) photo: Option<String>,
    pub(super) aliases: Vec<String>,
}

struct Line<'a> {
    start: f64,
    end: f64,
    name: &'a str,
}

pub(super) struct Role<'a> {
    pub(super) character: &'a str,
    pub(super) words: Vec<String>,
    pub(super) member: &'a Member,
}

#[derive(Serialize)]
pub(super) struct Speaker<'a> {
    pub(super) name: &'a str,
    pub(super) actor: Option<&'a str>,
    pub(super) photo: Option<&'a str>,
    pub(super) speaking: bool,
}

#[derive(Serialize)]
struct Piece {
    start: f64,
    length: f64,
}

pub(crate) fn player_speakers_step_json(args_json: &str) -> Option<String> {
    let input: Input = serde_json::from_str(args_json).ok()?;
    let Input {
        mut state,
        position,
        heard,
        cast,
        can_read_ahead,
        tracks,
    } = input;
    let track = state.choose(&tracks);
    state.follow(position);
    state.hear(&heard, position);
    let pieces = if can_read_ahead && track.is_some_and(|track| !track.external) {
        state.missing(position)
    } else {
        Vec::new()
    };
    let speakers = in_scene(&state.lines, &cast, position);
    let plan = json!({
        "track": track.map(|track| &track.id),
        "hidden": track.is_some_and(|track| !track.selected),
        "speakers": speakers,
        "pieces": pieces,
        "state": state,
    });
    Some(plan.to_string())
}

impl Track {
    fn may_name_speakers(&self) -> bool {
        let format = self.format.as_deref().unwrap_or_default().to_lowercase();
        ["ass", "ssa"].contains(&format.as_str()) && (self.selected || !self.external)
    }

    fn only_signs(&self) -> bool {
        let title = self.title.as_deref().unwrap_or_default().to_lowercase();
        self.forced || title.contains("sign") || title.contains("song")
    }
}

impl State {
    fn choose<'a>(&mut self, tracks: &'a [Track]) -> Option<&'a Track> {
        if !self.named
            && self.nameless >= NAMELESS_LIMIT
            && let Some(track) = self.track.take()
        {
            self.without_names.push(track);
        }
        let usable = || {
            tracks.iter().filter(|track| {
                track.may_name_speakers() && !self.without_names.contains(&track.id)
            })
        };
        let chosen = usable()
            .find(|track| self.track.as_ref() == Some(&track.id))
            .or_else(|| usable().min_by_key(|track| (track.only_signs(), !track.selected)));
        let id = chosen.map(|track| track.id.clone());
        if self.track != id {
            self.track = id;
            self.from = None;
            self.named = false;
            self.nameless = 0;
        }
        chosen
    }

    fn follow(&mut self, position: f64) {
        let from = self
            .from
            .filter(|from| (*from..=self.to + JUMP_SECONDS).contains(&position));
        self.to = match from {
            Some(_) => self.to.max(position),
            None => position,
        };
        self.from = Some(from.unwrap_or(position).max(position - KEPT_SECONDS));
    }

    fn hear(&mut self, heard: &[String], position: f64) {
        for raw in heard.iter().flat_map(|text| text.lines()) {
            let Some(line) = dialogue(raw) else {
                continue;
            };
            if line.name.is_empty() {
                self.nameless += 1;
                continue;
            }
            self.named = true;
            if !self.lines.iter().any(|known| known == raw) {
                self.lines.push(raw.to_owned());
            }
        }
        self.lines.retain(|raw| {
            dialogue(raw).is_some_and(|line| {
                line.end >= position - KEPT_SECONDS && line.start <= position + KEPT_SECONDS
            })
        });
    }

    fn missing(&mut self, position: f64) -> Vec<Piece> {
        let start = (position - SCENE_SECONDS).max(0.0);
        let from = self.from.unwrap_or(position);
        if from - start < 1.0 {
            return Vec::new();
        }
        self.from = Some(start);
        vec![Piece {
            start,
            length: from - start,
        }]
    }
}

pub(super) fn plain_dialogue(raw: &str) -> bool {
    dialogue(raw).is_some()
}

fn dialogue(raw: &str) -> Option<Line<'_>> {
    let fields: Vec<&str> = raw.strip_prefix("Dialogue:")?.splitn(10, ',').collect();
    let [_, start, end, style, name, _, _, _, _, text] = fields[..] else {
        return None;
    };
    let name = name.split('(').next().unwrap_or_default().trim();
    let name = if name.eq_ignore_ascii_case("ntp") {
        ""
    } else {
        name
    };
    if typeset(text)
        || !visible(text)
        || song_or_sign(style)
        || name
            .to_lowercase()
            .split(" - ")
            .next()
            .is_some_and(|name| SIGN_NAMES.contains(&name))
    {
        return None;
    }
    Some(Line {
        start: seconds(start)?,
        end: seconds(end)?,
        name,
    })
}

fn visible(text: &str) -> bool {
    let mut hidden = false;
    text.replace("\\N", " ")
        .replace("\\n", " ")
        .replace("\\h", " ")
        .chars()
        .any(|c| {
            match c {
                '{' => hidden = true,
                '}' if hidden => {
                    hidden = false;
                    return false;
                }
                _ => {}
            }
            !hidden && !c.is_whitespace()
        })
}

fn song_or_sign(style: &str) -> bool {
    style
        .to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .any(|word| SONG_AND_SIGN_STYLES.contains(&word) || word.ends_with("signs"))
}

fn typeset(text: &str) -> bool {
    text.split('\\').skip(1).any(|tag| {
        let drawing = tag
            .strip_prefix('p')
            .is_some_and(|scale| scale.starts_with(|c: char| ('1'..='9').contains(&c)));
        let karaoke = tag.strip_prefix(['k', 'K']).is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_ascii_digit() || c == 'f' || c == 'o')
        });
        drawing || karaoke || tag.starts_with("pos(") || tag.starts_with("move(")
    })
}

fn seconds(stamp: &str) -> Option<f64> {
    stamp.trim().split(':').try_fold(0.0, |total, part| {
        Some(total * 60.0 + part.parse::<f64>().ok()?)
    })
}

pub(super) fn in_scene<'a>(
    lines: &'a [String],
    cast: &'a [Member],
    position: f64,
) -> Vec<Speaker<'a>> {
    speakers_in(lines, cast, position, false)
}

pub(super) fn speakers_in<'a>(
    lines: &'a [String],
    cast: &'a [Member],
    position: f64,
    ranked: bool,
) -> Vec<Speaker<'a>> {
    let roles = roles(cast);
    let mut said: Vec<Line> = lines
        .iter()
        .filter_map(|raw| dialogue(raw))
        .filter(|line| line.start <= position + 0.05 && line.end >= position - SCENE_SECONDS)
        .collect();
    said.sort_by(|a, b| b.start.total_cmp(&a.start));
    let mut speakers: Vec<Speaker> = Vec::new();
    for line in said {
        let speaking = line.end > position;
        for name in line.name.split(['/', '&']).map(str::trim) {
            let wanted = words(name);
            if wanted.is_empty() {
                continue;
            }
            let role = role_of(&roles, &wanted).or_else(|| {
                roles
                    .iter()
                    .find(|role| ranked && wanted.iter().all(|word| role.words.contains(word)))
                    .or_else(|| {
                        roles.iter().find(|role| {
                            role.member
                                .aliases
                                .iter()
                                .any(|alias| words(alias) == wanted)
                        })
                    })
            });
            let shown = role.map_or(name, |role| role.character);
            if let Some(known) = speakers
                .iter_mut()
                .find(|known| words(known.name) == words(shown))
            {
                known.speaking |= speaking;
                continue;
            }
            speakers.push(Speaker {
                name: shown,
                actor: role
                    .map(|role| role.member.name.as_str())
                    .filter(|name| !name.is_empty()),
                photo: role.and_then(|role| role.member.photo.as_deref()),
                speaking,
            });
        }
    }
    speakers.truncate(SHOWN);
    speakers
}

pub(super) fn roles(cast: &[Member]) -> Vec<Role<'_>> {
    cast.iter()
        .flat_map(|member| {
            let characters = member.character.as_deref().unwrap_or_default();
            characters.split('/').map(move |character| {
                let character = character.split('(').next().unwrap_or_default().trim();
                Role {
                    character,
                    words: words(character),
                    member,
                }
            })
        })
        .filter(|role| !role.words.is_empty())
        .collect()
}

pub(super) fn role_of<'a, 'b>(roles: &'b [Role<'a>], wanted: &[String]) -> Option<&'b Role<'a>> {
    let only = |fits: &dyn Fn(&Role) -> bool| {
        let mut found = roles.iter().filter(|role| fits(role));
        found.next().filter(|_| found.next().is_none())
    };
    roles
        .iter()
        .find(|role| role.words == wanted)
        .or_else(|| only(&|role| wanted.iter().all(|word| role.words.contains(word))))
        .or_else(|| {
            only(&|role| {
                wanted.iter().all(|word| {
                    word.chars().count() > 2 && role.words.iter().any(|own| own.starts_with(word))
                })
            })
        })
}

pub(super) fn words(name: &str) -> Vec<String> {
    let plain: String = name.to_lowercase().chars().filter_map(unaccented).collect();
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            word.replace("ou", "o")
                .replace("oo", "o")
                .replace("uu", "u")
        })
        .collect()
}

fn unaccented(letter: char) -> Option<char> {
    Some(match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'ş' | 'š' => 's',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
        '\u{300}'..='\u{36f}' | '\'' | '’' => return None,
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn line(start: u32, name: &str, text: &str) -> String {
        let stamp = |at: u32| format!("0:{:02}:{:02}.00", at / 60, at % 60);
        format!(
            "Dialogue: 0,{},{},Main,{name},0000,0000,0000,,{text}",
            stamp(start),
            stamp(start + 2)
        )
    }

    fn step(state: &Value, position: f64, heard: &[String]) -> Value {
        let cast = json!([
            {"name": "First Actor", "character": "Mira Gojō", "photo": "https://example.com/mira.jpg"},
            {"name": "Second Actor", "character": "Aquamarine Hoshi (voice)"},
            {"name": "Third Actor", "character": "Tomas Vale"},
            {"name": "Fourth Actor", "character": "Lena Vale"},
        ]);
        let input = json!({
            "state": state, "position": position, "heard": heard, "cast": cast, "canReadAhead": true,
            "tracks": [
                {"id": "1", "title": "Signs & Songs", "format": "ass"},
                {"id": "2", "title": "Full", "format": "ass"},
                {"id": "3", "title": "Other", "format": "ass"},
                {"id": "4", "format": "subrip", "selected": true},
            ],
        });
        serde_json::from_str(&player_speakers_step_json(&input.to_string()).unwrap()).unwrap()
    }

    fn shown(plan: &Value) -> Vec<(&str, Option<&str>)> {
        plan["speakers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|speaker| (speaker["name"].as_str().unwrap(), speaker["actor"].as_str()))
            .collect()
    }

    #[test]
    fn placeholder_names_move_on_to_the_next_track() {
        let heard: Vec<String> = (0..12).map(|at| line(at, "NTP", "Hi")).collect();
        let first = step(&json!({}), 12.0, &heard);
        assert!(shown(&first).is_empty());
        assert_eq!(step(&first["state"], 12.0, &[])["track"], "3");
    }

    #[test]
    fn spelling_variants_and_short_names_find_the_role() {
        let heard = [line(1, "Gojou", "Hi"), line(4, "AQUA", "Hey, you")];
        let plan = step(&json!({}), 5.0, &heard);
        assert_eq!(
            shown(&plan),
            [
                ("Aquamarine Hoshi", Some("Second Actor")),
                ("Mira Gojō", Some("First Actor"))
            ]
        );
        assert_eq!(plan["speakers"][0]["speaking"], true);
        assert_eq!(plan["speakers"][1]["speaking"], false);
    }

    #[test]
    fn shared_family_name_is_not_guessed() {
        let plan = step(&json!({}), 2.0, &[line(1, "Vale", "Hi")]);
        assert_eq!(shown(&plan), [("Vale", None)]);
    }

    #[test]
    fn two_people_on_one_line_are_listed_separately() {
        let plan = step(&json!({}), 2.0, &[line(1, "Tomas/Mira", "What?")]);
        assert_eq!(shown(&plan).len(), 2);
    }

    #[test]
    fn typesetting_and_signs_are_not_people() {
        let heard = [
            line(1, "lead-in", "{\\pos(10,10)}Shop"),
            line(1, "Sign", "Open"),
            line(1, "shape", "{\\p1}m 0 0"),
            line(1, "romaji", "{\\k20}la"),
            line(1, "marker", "{Episode}"),
            line(1, "marker", "{\\an8}\\N"),
            line(1, "glow", "La la").replace(",Main,", ",OP1-Light_main,"),
            line(1, "door", "Closed").replace(",Main,", ",MarySigns,"),
        ];
        assert!(shown(&step(&json!({}), 2.0, &heard)).is_empty());
    }

    #[test]
    fn a_skip_reads_the_scene_before_the_new_position() {
        let first = step(&json!({}), 0.0, &[]);
        assert_eq!(first["pieces"], json!([]));
        let skipped = step(&first["state"], 300.0, &[]);
        assert_eq!(skipped["pieces"], json!([{"start": 255.0, "length": 45.0}]));
        assert_eq!(step(&skipped["state"], 300.5, &[])["pieces"], json!([]));
    }

    #[test]
    fn stepping_back_inside_the_known_part_keeps_its_lines() {
        let plan = step(
            &json!({"from": 0.0, "to": 58.0, "track": "2"}),
            60.0,
            &[line(20, "Mira", "Hi")],
        );
        let back = step(&plan["state"], 50.0, &[]);
        assert_eq!(shown(&back).len(), 1);
        assert_eq!(back["pieces"], json!([]));
    }

    #[test]
    fn unpicked_full_track_is_read_and_a_nameless_one_is_passed_over() {
        let first = step(&json!({}), 0.0, &[]);
        assert_eq!(
            (&first["track"], &first["hidden"]),
            (&json!("2"), &json!(true))
        );
        let heard: Vec<String> = (0..12).map(|at| line(at, "", "Hi")).collect();
        let nameless = step(&first["state"], 12.0, &heard);
        assert_eq!(step(&nameless["state"], 12.5, &[])["track"], "3");
    }
}
