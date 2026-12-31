//! The videos inside a source's torrent, sorted into episodes, specials and extras.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Episode,
    Special,
    Extra,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceFile {
    /// With its folders, as the service names it.
    pub path: String,
    pub size: u64,
    pub kind: Kind,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

impl SourceFile {
    /// What to call it while it plays: without the group, the tags and the show's name.
    pub fn label(&self) -> String {
        let mut depth = 0_u32;
        let mut plain = String::new();
        for letter in self.name().chars() {
            match letter {
                '[' | '(' | '{' => depth += 1,
                ']' | ')' | '}' => depth = depth.saturating_sub(1),
                _ if depth == 0 => plain.push(if letter == '_' { ' ' } else { letter }),
                _ => {}
            }
        }
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        let own = plain.split_once(" - ").map_or(plain.as_str(), |(_, own)| own);
        let own = own.trim_matches([' ', '-']);
        if own.is_empty() { self.name().to_owned() } else { own.to_owned() }
    }

    /// The name without folders and ending.
    pub fn name(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        name.rsplit_once('.').map_or(name, |(name, _)| name)
    }
}

const EXTRA: [&str; 21] = [
    "sample", "trailer", "ncop", "nced", "creditless", "menu", "extras", "bonus", "featurette",
    "featurettes", "preview", "teaser", "promo", "interview", "making", "behind the scenes",
    "deleted scene", "special features", "cm", "pv", "spot",
];
const SPECIAL: [&str; 12] = [
    "ova", "ovas", "oad", "oads", "ona", "sp", "sps", "special", "specials", "movie", "recap",
    "picture drama",
];
/// What is never a special, whatever folder it lies in.
const CLIP: [&str; 6] = ["ncop", "nced", "creditless", "trailer", "teaser", "menu"];
/// What is a special however short it is.
const OWN_SPECIAL: [&str; 5] = ["ova", "ovas", "oad", "oads", "ona"];

/// `word` in `text`, with no letter on either side: "NCED01" holds "nced".
fn has_word(text: &str, word: &str) -> bool {
    let letter = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_alphabetic);
    let bytes = text.as_bytes();
    text.match_indices(word).any(|(at, _)| {
        !letter(at.checked_sub(1).and_then(|at| bytes.get(at))) && !letter(bytes.get(at + word.len()))
    })
}

/// The number `text` starts with, and how many of its (up to four) digits were read.
fn number(text: &[u8]) -> (u32, usize) {
    let digits = text.iter().take(4).take_while(|byte| byte.is_ascii_digit()).count();
    let value = text[..digits].iter().fold(0, |value, byte| value * 10 + u32::from(byte - b'0'));
    (value, digits)
}

fn after_gap(text: &[u8]) -> &[u8] {
    let gap = text.iter().take_while(|byte| b" ._-".contains(byte)).count();
    &text[gap..]
}

fn digit(text: &[u8], at: usize) -> bool {
    text.get(at).is_some_and(u8::is_ascii_digit)
}

/// "S00E03", "Season 0".
fn season_zero(path: &str) -> bool {
    let path = path.as_bytes();
    (0..path.len()).any(|at| {
        let rest = &path[at..];
        let begins = at == 0 || !path[at - 1].is_ascii_alphanumeric();
        let zeros = rest[1..].iter().take_while(|byte| **byte == b'0').count();
        let coded = begins
            && rest[0] == b's'
            && zeros > 0
            && rest.get(1 + zeros) == Some(&b'e')
            && digit(rest, 2 + zeros);
        let named = rest.strip_prefix(b"season").map(after_gap);
        coded || named.is_some_and(|rest| rest.first() == Some(&b'0') && !digit(rest, 1))
    })
}

/// "S01E05", "1x05", "Season 2/...", "2nd Season", " S2 ", "E05", "Episode 5", " - 05".
fn season_episode(path: &str) -> (Option<u32>, Option<u32>) {
    let text = path.as_bytes();
    let fresh = |text: &[u8], at: usize| at == 0 || !text[at - 1].is_ascii_alphanumeric();
    let some = |value: u32| Some(value).filter(|value| *value > 0);
    let mut season = 0;
    for at in (0..text.len()).filter(|at| fresh(text, *at)) {
        let rest = &text[at..];
        if rest[0] == b's' && digit(rest, 1) {
            let (value, used) = number(&rest[1..]);
            let after = &rest[1 + used..];
            if used <= 2 && after.first() == Some(&b'e') && digit(after, 1) {
                let (episode, used) = number(&after[1..]);
                if used <= 3 && episode > 0 {
                    return (some(value), Some(episode));
                }
            }
            if used <= 2 && season == 0 && !after.first().is_some_and(u8::is_ascii_alphanumeric) {
                season = value;
            }
        }
        if digit(rest, 0) {
            let (value, used) = number(rest);
            let after = &rest[used..];
            if used <= 2 && value > 0 {
                if after.first() == Some(&b'x') && digit(after, 1) {
                    let (episode, used) = number(&after[1..]);
                    if (2..=3).contains(&used) && episode > 0 && !digit(after, 1 + used) {
                        return (Some(value), Some(episode));
                    }
                }
                let ordinal = [b"st", b"nd", b"rd", b"th"].iter().any(|end| after.starts_with(*end));
                if ordinal && season == 0 && after_gap(&after[2..]).starts_with(b"season") {
                    season = value;
                }
            }
        }
        if let Some(rest) = rest.strip_prefix(b"season") {
            let (value, used) = number(after_gap(rest));
            if used <= 2 && season == 0 {
                season = value;
            }
        }
    }
    let name = path.rsplit('/').next().unwrap_or(path).as_bytes();
    let episode = (0..name.len()).find_map(|at| {
        let rest = &name[at..];
        let begins = fresh(name, at);
        let short = |text: &[u8]| {
            let (value, used) = number(text);
            (used <= 3 && value > 0).then_some((value, used))
        };
        if begins && let Some(rest) = rest.strip_prefix(b"episode") {
            return short(after_gap(rest)).map(|(value, _)| value);
        }
        let spaced = matches!(rest.get(2), Some(b' ' | b'.')) && digit(rest, 3);
        if begins && rest.starts_with(b"ep") && (digit(rest, 2) || spaced) {
            return short(&rest[if spaced { 3 } else { 2 }..]).map(|(value, _)| value);
        }
        if begins && rest[0] == b'e' && digit(rest, 1) {
            return short(&rest[1..])
                .filter(|(_, used)| !rest.get(1 + used).is_some_and(u8::is_ascii_alphanumeric))
                .map(|(value, _)| value);
        }
        if rest.starts_with(b" - ") && digit(rest, 3) {
            return short(&rest[3..])
                .filter(|(_, used)| match rest.get(3 + used) {
                    Some(b'.') => !digit(rest, 4 + used),
                    after => !after.is_some_and(u8::is_ascii_alphanumeric),
                })
                .map(|(value, _)| value);
        }
        None
    });
    (some(season), episode)
}

fn sorted(path: &str, size: u64) -> SourceFile {
    // The torrent's own folder says what the whole pack holds, not this file.
    let inside = path
        .split_once('/')
        .map_or(path, |(_, inside)| if inside.is_empty() { path } else { inside })
        .to_ascii_lowercase();
    let any = |list: &[&str]| list.iter().any(|word| has_word(&inside, word));
    let zero = season_zero(&inside);
    let (season, episode) = season_episode(&inside);
    SourceFile {
        path: path.to_owned(),
        size,
        kind: if zero || any(&SPECIAL) {
            Kind::Special
        } else if any(&EXTRA) {
            Kind::Extra
        } else {
            Kind::Episode
        },
        season: season.or(zero.then_some(0)),
        episode,
    }
}

/// Text with every number padded, so that "10" comes after "9".
fn natural(text: &str) -> String {
    let mut key = String::new();
    let mut digits = String::new();
    for letter in text.to_lowercase().chars().chain(['\0']) {
        if letter.is_ascii_digit() {
            digits.push(letter);
            continue;
        }
        if !digits.is_empty() {
            key.push_str(&format!("{digits:0>12}"));
            digits.clear();
        }
        key.push(letter);
    }
    key
}

/// Whether two names differ in one short number only, as the parts of a film do.
fn same_mould(a: &str, b: &str) -> bool {
    let split = |name: &str| {
        let mut parts: Vec<(bool, String)> = Vec::new();
        for letter in name.to_lowercase().chars() {
            let digit = letter.is_ascii_digit();
            match parts.last_mut() {
                Some((kind, text)) if *kind == digit => text.push(letter),
                _ => parts.push((digit, letter.to_string())),
            }
        }
        parts
    };
    let (a, b) = (split(a), split(b));
    if a.len() != b.len() {
        return false;
    }
    let mut other = a.iter().zip(&b).filter(|(a, b)| a != b);
    let one = other.next();
    other.next().is_none()
        && one.is_some_and(|(a, b)| a.0 && b.0 && a.1.len() <= 2 && b.1.len() <= 2)
}

pub fn arrange(files: Vec<(String, u64)>) -> Vec<SourceFile> {
    let mut files: Vec<_> = files
        .iter()
        .map(|(path, size)| sorted(path, *size))
        .collect();
    let largest = files.iter().map(|file| file.size).max().unwrap_or(0);
    let mut full: Vec<u64> = files
        .iter()
        .filter(|file| file.kind == Kind::Episode && file.size > 0)
        .map(|file| file.size)
        .collect();
    full.sort_unstable();
    let full = full.get(full.len() / 2).copied().unwrap_or(largest);
    for at in 0..files.len() {
        let size = files[at].size;
        // Packs keep credit-free openings and short clips beside the real specials.
        if files[at].kind == Kind::Special && files[at].season != Some(0) {
            let name = files[at].name().to_lowercase();
            let any = |list: &[&str]| list.iter().any(|word| has_word(&name, word));
            let short = size > 0 && size.saturating_mul(2) < full;
            if any(&CLIP) || short && !any(&OWN_SPECIAL) {
                files[at].kind = Kind::Extra;
                continue;
            }
        }
        // "The Menu.mkv" is the film: no extra is half as large as the largest file.
        if files[at].kind == Kind::Extra && largest > 0 && size.saturating_mul(2) >= largest {
            files[at].kind = Kind::Episode;
        }
        let small = size > 0 && size.saturating_mul(5) < largest;
        if files[at].kind == Kind::Episode && small {
            let last_part = files.iter().any(|part| {
                part.kind == Kind::Episode
                    && part.size.saturating_mul(5) >= largest
                    && same_mould(part.name(), files[at].name())
            });
            if !last_part {
                files[at].kind = Kind::Extra;
            }
        }
    }
    // A pack of nothing but specials: they are what it is for.
    if files.iter().all(|file| file.kind != Kind::Episode) {
        for file in &mut files {
            if file.kind == Kind::Special {
                file.kind = Kind::Episode;
            }
        }
    }
    // The season comes first only where every episode tells its own.
    let by_season = files
        .iter()
        .all(|file| file.kind != Kind::Episode || file.season > Some(0));
    files.sort_by_cached_key(|file| {
        let season = file.season.filter(|_| by_season && file.kind == Kind::Episode);
        (file.kind, season, natural(&file.path))
    });
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(names: &[(&str, u64)]) -> Vec<(String, Kind, Option<u32>, Option<u32>)> {
        arrange(names.iter().map(|(name, size)| ((*name).to_owned(), *size)).collect())
            .into_iter()
            .map(|file| (file.name().to_owned(), file.kind, file.season, file.episode))
            .collect()
    }

    #[test]
    fn a_pack_is_sorted_into_episodes_specials_and_extras() {
        let pack = "[G] Baka S1+S2+OVAs+SP";
        let listed = kinds(&[
            (&format!("{pack}/Extras/NCOP01.mkv"), 80),
            (&format!("{pack}/Season 2/Baka S02E01.mkv"), 900),
            (&format!("{pack}/Season 1/Baka S01E10.mkv"), 900),
            (&format!("{pack}/Season 1/Baka S01E09.mkv"), 900),
            (&format!("{pack}/OVA/Baka OVA 1.mkv"), 900),
            (&format!("{pack}/Season 1/Baka S00E02.mkv"), 300),
            (&format!("{pack}/Season 1/short clip.mkv"), 50),
        ]);
        let of = |kind| {
            listed
                .iter()
                .filter(move |file| file.1 == kind)
                .map(|file| (file.2, file.3))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of(Kind::Episode),
            [(Some(1), Some(9)), (Some(1), Some(10)), (Some(2), Some(1))]
        );
        assert_eq!(of(Kind::Special).len(), 2);
        assert_eq!(of(Kind::Extra).len(), 2);
    }

    #[test]
    fn fansub_numbers_and_folders_name_the_episode() {
        let listed = kinds(&[
            ("Show/Season 2/[Grp] Show - 11 [1080p].mkv", 900),
            ("Show/Season 2/[Grp] Show - 2 [1080p].mkv", 900),
        ]);
        assert_eq!((listed[0].2, listed[0].3), (Some(2), Some(2)));
        assert_eq!((listed[1].2, listed[1].3), (Some(2), Some(11)));
    }

    #[test]
    fn a_pack_of_specials_shows_them_first() {
        let listed = kinds(&[("Show OVAs/Show OVA 2.mkv", 9), ("Show OVAs/Show OVA 1.mkv", 9)]);
        assert!(listed.iter().all(|file| file.1 == Kind::Episode));
    }

    #[test]
    fn words_are_whole_words() {
        assert!(has_word("nced01", "nced") && has_word("a - sp 1", "sp"));
        assert!(!has_word("spider", "sp") && !has_word("romance", "cm"));
    }

    #[test]
    fn season_zero_and_folders_of_specials() {
        let listed = kinds(&[
            ("P S1+OVAs+SP/Season 1/Show S01E10.mkv", 900),
            ("P S1+OVAs+SP/Season 1/Show S01E09.mkv", 900),
            ("P S1+OVAs+SP/Show S00E01.mkv", 90),
            ("P S1+OVAs+SP/OVA/Show - 2.mkv", 800),
            ("P S1+OVAs+SP/Extras/Show - NCED1.mkv", 60),
        ]);
        let of = |kind| listed.iter().filter(|file| file.1 == kind).count();
        assert_eq!((of(Kind::Episode), of(Kind::Special), of(Kind::Extra)), (2, 2, 1));
        assert_eq!(listed[0].0, "Show S01E09");
        assert_eq!(season_episode("show 2nd season/show - 07 [1080p].mkv"), (Some(2), Some(7)));
        assert_eq!(season_episode("a/show 3x05.mkv"), (Some(3), Some(5)));
        assert!(season_zero("a/s00e03.mkv") && !season_zero("a/s10e03.mkv"));
    }

    #[test]
    fn a_film_keeps_its_short_last_part_and_its_name() {
        let listed = kinds(&[("F/Film Part 1.mkv", 900), ("F/Film Part 2.mkv", 90)]);
        assert!(listed.iter().all(|file| file.1 == Kind::Episode));
        assert_eq!(kinds(&[("The Menu (2022).mkv", 900)])[0].1, Kind::Episode);
    }

    #[test]
    fn a_file_is_called_by_what_is_its_own() {
        let label = |path: &str| sorted(path, 1).label();
        assert_eq!(
            label("P/OVA/[KH] Baka and Test - OVA - 01 - Me, Maids, and a New Start [ABCD].mkv"),
            "OVA - 01 - Me, Maids, and a New Start"
        );
        assert_eq!(label("P/[G] Show - NCED (1080p).mkv"), "NCED");
        assert_eq!(label("P/[G].mkv"), "[G]");
    }

    #[test]
    fn clips_among_the_specials_are_extras() {
        let pack = "[KH] Baka and Test S1+S2+OVAs+SP";
        let listed = kinds(&[
            (&format!("{pack}/S1/[KH] Baka and Test - 01.mkv"), 1400),
            (&format!("{pack}/S2/[KH] Baka and Test S2 - 01.mkv"), 1500),
            (&format!("{pack}/OVAs/[KH] Baka and Test - OVA - 01 - Me.mkv"), 1400),
            (&format!("{pack}/OVAs/[KH] Baka and Test - OVA - 02 - Idiots.mkv"), 300),
            (&format!("{pack}/OVAs/NCED.mkv"), 90),
            (&format!("{pack}/SP/[KH] Baka and Test S2 - SP - 09.mkv"), 200),
            (&format!("{pack}/SP/[KH] Baka and Test Matsuri Special.mkv"), 250),
            (&format!("{pack}/SP/[KH] Baka and Test - Christmas Special.mkv"), 1300),
            (&format!("{pack}/SP/Baka and Test S00E07.mkv"), 90),
        ]);
        let of = |kind| listed.iter().filter(|file| file.1 == kind).count();
        assert_eq!((of(Kind::Episode), of(Kind::Special), of(Kind::Extra)), (2, 4, 3));
    }
}
