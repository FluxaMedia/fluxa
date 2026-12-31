use super::speakers::{
    Member, SCENE_SECONDS, Speaker, plain_dialogue, role_of, roles, speakers_in, words,
};
use serde::Deserialize;
use serde_json::json;

const SHOWN: usize = 6;
const AHEAD_SECONDS: f64 = 15.0;
const EVERYDAY: [&str; 46] = [
    "a", "an", "and", "art", "autumn", "boy", "captain", "chance", "dad", "doctor", "dr", "faith",
    "father", "girl", "god", "grace", "hope", "i", "joy", "king", "lady", "light", "lord", "man",
    "mark", "master", "may", "miss", "mom", "mother", "mr", "mrs", "ms", "of", "old", "prince",
    "princess", "queen", "rose", "sir", "summer", "the", "will", "winter", "woman", "young",
];

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Input {
    position: f64,
    lines: Vec<Line>,
    characters: Vec<Member>,
    cast: Vec<Member>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Line {
    start: f64,
    end: Option<f64>,
    text: String,
    #[serde(rename = "ass-full")]
    ass: Option<String>,
}

const TITLES: [&str; 34] = [
    "assistant",
    "auntie",
    "boss",
    "brother",
    "chief",
    "coach",
    "colonel",
    "commander",
    "demon",
    "detective",
    "devil",
    "general",
    "grandma",
    "grandpa",
    "hack",
    "hero",
    "kid",
    "leader",
    "monster",
    "narrator",
    "president",
    "prez",
    "prof",
    "professor",
    "rat",
    "secretary",
    "senpai",
    "sensei",
    "sister",
    "teacher",
    "treasurer",
    "uncle",
    "warrior",
    "witch",
];

struct Name {
    role: usize,
    words: Vec<String>,
    nick: bool,
}

struct Word {
    plain: String,
    capital: bool,
    opens: bool,
}

pub(crate) fn player_mentions_json(args_json: &str) -> Option<String> {
    let mut input: Input = serde_json::from_str(args_json).ok()?;
    let position = input.position;
    let near = |line: &Line, after: f64| {
        line.start <= position + after && line.end.unwrap_or(line.start) >= position - SCENE_SECONDS
    };
    let after = if input.lines.iter().any(|line| near(line, 0.05)) {
        0.05
    } else {
        AHEAD_SECONDS
    };
    input.lines.retain(|line| near(line, after));
    input.lines.sort_by(|a, b| b.start.total_cmp(&a.start));
    let ranked = !input.characters.is_empty();
    let people = people(input.characters, input.cast);
    let tagged: Vec<String> = input
        .lines
        .iter()
        .filter_map(|line| line.ass.clone())
        .collect();
    let mut found = speakers_in(&tagged, &people, position, ranked);
    let roles = roles(&people);
    let own = roles.iter().enumerate().map(|(role, one)| Name {
        role,
        words: one.words.clone(),
        nick: false,
    });
    let nicks = roles.iter().enumerate().flat_map(|(role, one)| {
        one.member.aliases.iter().map(move |alias| Name {
            role,
            words: words(alias),
            nick: true,
        })
    });
    let names: Vec<Name> = own
        .chain(nicks.filter(|name| usable(&name.words)))
        .collect();
    for line in &input.lines {
        if line.ass.as_deref().is_some_and(|raw| !plain_dialogue(raw)) {
            continue;
        }
        for role in named(&line.text, &names) {
            let role = &roles[role];
            if found.iter().any(|known| words(known.name) == role.words) {
                continue;
            }
            found.push(Speaker {
                name: role.character,
                actor: Some(role.member.name.as_str()).filter(|name| !name.is_empty()),
                photo: role.member.photo.as_deref(),
                speaking: false,
            });
        }
    }
    found.truncate(SHOWN);
    Some(json!({"speakers": found}).to_string())
}

fn people(characters: Vec<Member>, cast: Vec<Member>) -> Vec<Member> {
    if characters.is_empty() {
        return cast;
    }
    let played = roles(&cast);
    characters
        .into_iter()
        .map(|mut character| {
            let wanted = words(character.character.as_deref().unwrap_or_default());
            if let Some(role) = role_of(&played, &wanted).filter(|_| !wanted.is_empty()) {
                character.name.clone_from(&role.member.name);
            }
            character
        })
        .collect()
}

fn usable(nick: &[String]) -> bool {
    match nick {
        [] => false,
        [word] => {
            word.chars().count() > 3
                && word.chars().all(char::is_alphabetic)
                && !EVERYDAY.contains(&word.as_str())
                && !TITLES.contains(&word.as_str())
        }
        _ => true,
    }
}

fn named(text: &str, names: &[Name]) -> Vec<usize> {
    let text = split(text);
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let whole = names.iter().find(|name| {
            let own = &name.words;
            let Some(here) = text.get(at..at + own.len()).filter(|_| own.len() > 1) else {
                return false;
            };
            let same = here.iter().map(|word| &word.plain).eq(own.iter())
                || (!name.nick && here.iter().map(|word| &word.plain).eq(own.iter().rev()));
            same && if name.nick {
                here.iter().all(|word| word.capital)
            } else {
                here[0].capital
            }
        });
        let one = || {
            let word = &text[at];
            let everyday = EVERYDAY.contains(&word.plain.as_str());
            if !word.capital || word.plain.chars().count() < 2 {
                return None;
            }
            names.iter().find(|name| {
                let single = name.words.len() == 1;
                name.words.contains(&word.plain)
                    && (single || !name.nick)
                    && !(everyday && (!single || word.opens))
            })
        };
        let hit = whole.or_else(one);
        at += whole.map_or(1, |name| name.words.len());
        if let Some(name) = hit
            && !found.contains(&name.role)
        {
            found.push(name.role);
        }
    }
    found
}

fn split(text: &str) -> Vec<Word> {
    let mut found: Vec<Word> = Vec::new();
    let mut opens = true;
    let mut word = String::new();
    for letter in text.chars().chain([' ']) {
        if letter.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&letter) {
            word.push(letter);
            continue;
        }
        if !word.is_empty() {
            let capital = word.chars().next().is_some_and(char::is_uppercase);
            found.extend(words(&word).into_iter().map(|plain| Word {
                plain,
                capital,
                opens,
            }));
            opens = false;
            word.clear();
        }
        opens |= matches!(letter, '.' | '!' | '?' | '…' | '\n' | ':' | '"' | '“');
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn seen(position: f64, lines: Value, characters: Value) -> Vec<String> {
        let input = json!({
            "position": position, "lines": lines, "characters": characters,
            "cast": [{"name": "Aoi Koga", "character": "Kaguya Shinomiya (voice)", "photo": "actor"}],
        });
        let plan: Value =
            serde_json::from_str(&player_mentions_json(&input.to_string()).unwrap()).unwrap();
        plan["speakers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                format!(
                    "{}|{}",
                    one["name"].as_str().unwrap(),
                    one["photo"].as_str().unwrap_or("-")
                )
            })
            .collect()
    }

    fn students() -> Value {
        json!([
            {"character": "Kaguya Shinomiya", "photo": "k"},
            {"character": "Miyuki Shirogane", "photo": "m"},
            {"character": "Yuu Ishigami", "photo": "y"},
            {"character": "Oko Shinomiya", "photo": "o"},
            {"character": "Will Rose", "photo": "w"},
        ])
    }

    #[test]
    fn names_in_the_lines_bring_their_pictures() {
        let lines = json!([
            {"start": 10.0, "end": 12.0, "text": "Did you see Kaguya-sama's face?"},
            {"start": 13.0, "end": 15.0, "text": "Ishigami-kun, ask Shirogane."},
        ]);
        assert_eq!(
            seen(16.0, lines, students()),
            ["Yuu Ishigami|y", "Miyuki Shirogane|m", "Kaguya Shinomiya|k"]
        );
    }

    #[test]
    fn a_family_name_alone_is_the_main_character_and_a_full_name_its_own() {
        let one = |text: &str| {
            seen(
                1.0,
                json!([{"start": 0.0, "end": 2.0, "text": text}]),
                students(),
            )
        };
        assert_eq!(one("Shinomiya left."), ["Kaguya Shinomiya|k"]);
        assert_eq!(one("It was Shinomiya Oko."), ["Oko Shinomiya|o"]);
        assert_eq!(one("Yu is late."), ["Yuu Ishigami|y"]);
    }

    #[test]
    fn everyday_words_and_lines_not_yet_spoken_bring_nobody() {
        let lines = json!([
            {"start": 0.0, "end": 2.0, "text": "Will you bring a Rose? The kaguya tale."},
            {"start": 30.0, "end": 32.0, "text": "Kaguya!"},
        ]);
        assert!(seen(1.0, lines, students()).is_empty());
    }

    #[test]
    fn nicknames_find_the_character_but_everyday_words_do_not() {
        let lab = json!([
            {"character": "Rintarou Okabe", "photo": "o", "aliases": ["Okarin", "Mad Scientist", "M3"]},
            {"character": "Itaru Hashida", "photo": "d", "aliases": ["Daru", "Hack"]},
            {"character": "Kurisu Makise", "photo": "k", "aliases": ["Christina", "Assistant"]},
        ]);
        let one = |text: &str| {
            seen(
                1.0,
                json!([{"start": 0.0, "end": 2.0, "text": text}]),
                lab.clone(),
            )
        };
        assert_eq!(
            one("Okarin! Where is Daru?"),
            ["Rintarou Okabe|o", "Itaru Hashida|d"]
        );
        assert_eq!(
            one("I am a Mad Scientist, Christina."),
            ["Rintarou Okabe|o", "Kurisu Makise|k"]
        );
        assert!(one("Assistant, hack it. Some mad scientist did.").is_empty());
        let tag = json!([{"start": 0.0, "end": 2.0, "text": "Hey.",
            "ass-full": "Dialogue: 0,0:00:00.00,0:00:02.00,Main,Daru,0,0,0,,Hey."}]);
        assert_eq!(seen(1.0, tag, lab.clone()), ["Itaru Hashida|d"]);
    }

    #[test]
    fn a_tag_with_a_shared_family_name_has_a_picture() {
        let lines = json!([{"start": 0.0, "end": 2.0, "text": "Hey.",
            "ass-full": "Dialogue: 0,0:00:00.00,0:00:02.00,Main,Shinomiya,0,0,0,,Hey."}]);
        assert_eq!(seen(1.0, lines, students()), ["Kaguya Shinomiya|k"]);
    }

    #[test]
    fn tagged_speakers_come_first_and_signs_do_not_count() {
        let lines = json!([
            {"start": 0.0, "end": 2.0, "text": "Hey, Kaguya.",
             "ass-full": "Dialogue: 0,0:00:00.00,0:00:02.00,Main,Shirogane,0,0,0,,Hey, Kaguya."},
            {"start": 0.0, "end": 2.0, "text": "Ishigami",
             "ass-full": "Dialogue: 0,0:00:00.00,0:00:02.00,Sign,,0,0,0,,{\\pos(5,5)}Ishigami"},
        ]);
        assert_eq!(
            seen(1.0, lines, students()),
            ["Miyuki Shirogane|m", "Kaguya Shinomiya|k"]
        );
    }

    #[test]
    fn without_characters_the_cast_is_used() {
        let lines = json!([{"start": 0.0, "end": 2.0, "text": "Kaguya!"}]);
        assert_eq!(seen(1.0, lines, json!([])), ["Kaguya Shinomiya|actor"]);
    }
}
