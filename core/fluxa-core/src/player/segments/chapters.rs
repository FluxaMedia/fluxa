use serde_json::{Value, json};

const MIN_CHAPTER_MS: i64 = 1_500;
const MIN_SCENE_MS: i64 = 5_000;
const MAX_PREVIEW_MS: i64 = 45_000;
const MAX_RECAP_MS: i64 = 300_000;
const SNAP_LENGTH_MS: i64 = 5_000;
const SNAP_START_MS: i64 = 30_000;
const SHARED_EDGE_MS: i64 = 5_000;
const SHORTEST_CREDITS_MS: i64 = 40_000;
const FILE_TAIL_MS: i64 = 15_000;
const AFTER_SHORT_CREDITS_MS: i64 = 60_000;

const OPENING: &[&str] = &[
    "op",
    "ncop",
    "opening",
    "openings",
    "opening credits",
    "opening theme",
    "opening song",
    "opening sequence",
    "theme song",
    "main title",
    "main titles",
    "title sequence",
    "abertura",
    "apertura",
    "générique",
    "générique de début",
    "vorspann",
    "sigla",
    "sigla iniziale",
    "опенинг",
    "опенінг",
    "опэнинг",
    "شارة البداية",
    "オープニング",
    "片头",
    "片頭",
    "오프닝",
];
const ENDING: &[&str] = &[
    "ed",
    "nced",
    "ending",
    "endings",
    "ending credits",
    "ending theme",
    "ending song",
    "end credits",
    "closing",
    "closing credits",
    "closing theme",
    "closing song",
    "credits start",
    "staff roll",
    "encerramento",
    "cierre",
    "générique de fin",
    "abspann",
    "sigla finale",
    "эндинг",
    "ендінг",
    "شارة النهاية",
    "エンディング",
    "片尾",
    "엔딩",
];
const RECAP: &[&str] = &[
    "recap",
    "episode recap",
    "previous",
    "previously",
    "previously on",
    "previous episode",
    "last time",
    "last episode",
    "story so far",
    "the story so far",
    "resumen",
    "en episodios anteriores",
    "resumo",
    "résumé",
    "riassunto",
    "rückblick",
    "рекап",
    "あらすじ",
    "前回",
    "前回のあらすじ",
    "前回までのあらすじ",
    "前情提要",
];
const PREVIEW: &[&str] = &[
    "pv",
    "preview",
    "preview start",
    "next",
    "next time",
    "next episode",
    "next episode preview",
    "next preview",
    "episode preview",
    "trailer",
    "teaser",
    "adelanto",
    "avance",
    "prévia",
    "aperçu",
    "anteprima",
    "anticipazioni",
    "vorschau",
    "превью",
    "анонс",
    "في الحلقة القادمة",
    "予告",
    "次回予告",
    "预告",
    "預告",
];
const NUMBERED: &[&str] = &[
    "chapter",
    "chapitre",
    "capítulo",
    "capitulo",
    "kapitel",
    "глава",
    "scene",
    "第",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Role {
    Opening,
    Ending,
    Recap,
    Preview,
    Intro,
    Outro,
    Credits,
    Unnamed,
    Story,
}

pub(super) struct Span {
    pub(super) start: i64,
    pub(super) end: i64,
    role: Role,
    guessed: bool,
}

impl Span {
    fn length(&self) -> i64 {
        self.end - self.start
    }

    fn kind(&self) -> Option<&'static str> {
        match self.role {
            Role::Opening => Some("intro"),
            Role::Ending => Some("outro"),
            Role::Recap => Some("recap"),
            Role::Preview => Some("preview"),
            _ => None,
        }
    }
}

fn is_unnamed(title: &str) -> bool {
    let rest = NUMBERED
        .iter()
        .find_map(|word| title.strip_prefix(word))
        .unwrap_or(title)
        .trim();
    let rest = rest.strip_suffix('章').unwrap_or(rest).trim_end();
    title.is_empty()
        || (!rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | ',')))
}

fn strip_list_number(title: &str) -> &str {
    let rest = title.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() == title.len() {
        return title;
    }
    rest.trim_start()
        .strip_prefix(['.', ')'])
        .map_or(title, str::trim_start)
}

fn role(title: &str) -> Role {
    let title = title.trim_matches('\0').trim().to_lowercase();
    if is_unnamed(&title) {
        return Role::Unnamed;
    }
    let name = strip_list_number(&title)
        .split(|c: char| c.is_ascii_digit() || "-–—:：~([「『\"“|_/".contains(c))
        .next()
        .unwrap_or_default()
        .trim_matches([' ', '.']);
    let named = |names: &[&str]| names.contains(&name);
    match name {
        "intro" | "introduction" => Role::Intro,
        "outro" | "outtro" => Role::Outro,
        "credits" => Role::Credits,
        _ if named(OPENING) => Role::Opening,
        _ if named(ENDING) => Role::Ending,
        _ if named(RECAP) => Role::Recap,
        _ if named(PREVIEW) => Role::Preview,
        _ => Role::Story,
    }
}

pub(super) fn spans(chapters: &[(i64, &str)], duration: i64) -> Vec<Span> {
    let mut rows: Vec<_> = chapters
        .iter()
        .filter(|(start, _)| (0..duration).contains(start))
        .collect();
    rows.sort_by_key(|(start, _)| *start);
    rows.iter()
        .enumerate()
        .map(|(index, (start, title))| Span {
            start: *start,
            end: rows.get(index + 1).map_or(duration, |next| next.0),
            role: role(title),
            guessed: false,
        })
        .filter(|span| span.length() >= MIN_CHAPTER_MS)
        .collect()
}

fn settle_names(spans: &mut [Span], duration: i64) {
    let has_opening = spans.iter().any(|span| span.role == Role::Opening);
    let has_ending = spans.iter().any(|span| span.role == Role::Ending);
    for span in spans {
        let length = span.length();
        let theme_length = (60_000..=150_000).contains(&length);
        span.role = match span.role {
            Role::Intro if !has_opening && theme_length && span.start < duration * 2 / 5 => {
                Role::Opening
            }
            Role::Outro | Role::Credits
                if !has_ending && theme_length && span.start > duration / 2 =>
            {
                Role::Ending
            }
            Role::Intro | Role::Outro | Role::Credits => Role::Story,
            Role::Opening if !(15_000..=150_000).contains(&length) => Role::Story,
            Role::Ending if !(15_000..=240_000).contains(&length) => Role::Story,
            Role::Recap if length > MAX_RECAP_MS => Role::Story,
            role => role,
        };
    }
}

fn guess_themes(spans: &mut [Span], duration: i64, named: [bool; 2]) {
    let fits = |span: &Span, index: usize, close: bool| {
        let length = span.length();
        span.role == Role::Unnamed
            && match (close, index) {
                (true, 0) => (88_000..=92_500).contains(&length),
                (true, _) => (78_000..=93_000).contains(&length),
                (false, 0) => (88_000..=105_000).contains(&length),
                (false, _) => (75_000..=105_000).contains(&length),
            }
    };
    if !named[0] {
        let early = |close: bool| -> Vec<usize> {
            let latest = if close {
                (duration * 2 / 5).min(600_000)
            } else {
                duration * 2 / 5
            };
            (0..spans.len())
                .filter(|&i| spans[i].start < latest && fits(&spans[i], i, close))
                .filter(|&i| close || i < 3)
                .collect()
        };
        let close = early(true);
        let pick = match close.as_slice() {
            [0, second, ..] => Some(*second),
            [first, ..] => Some(*first),
            [] => early(false).first().copied(),
        };
        if let Some(index) = pick {
            spans[index].role = Role::Opening;
            spans[index].guessed = true;
        }
    }
    if !named[1] {
        let late = |close: bool| {
            (0..spans.len())
                .filter(|&i| close || i + 3 >= spans.len())
                .find(|&i| spans[i].start > duration * 13 / 20 && fits(&spans[i], i, close))
        };
        let short = || {
            (spans.len().saturating_sub(3)..spans.len()).find(|&i| {
                let after = duration - spans[i].end;
                spans[i].role == Role::Unnamed
                    && spans[i].start > duration * 4 / 5
                    && (SHORTEST_CREDITS_MS..75_000).contains(&spans[i].length())
                    && (MIN_CHAPTER_MS..=AFTER_SHORT_CREDITS_MS).contains(&after)
            })
        };
        if let Some(index) = late(true).or_else(|| late(false)).or_else(short) {
            spans[index].role = Role::Ending;
            spans[index].guessed = true;
        }
    }
}

fn detect(chapters: &[(i64, &str)], duration: i64, anime: bool) -> Vec<Span> {
    let mut spans = spans(chapters, duration);
    let named = [Role::Opening, Role::Ending].map(|role| spans.iter().any(|s| s.role == role));
    settle_names(&mut spans, duration);
    if anime {
        let settled =
            [Role::Opening, Role::Ending].map(|role| spans.iter().any(|s| s.role == role));
        guess_themes(
            &mut spans,
            duration,
            [named[0] || settled[0], named[1] || settled[1]],
        );
    }
    if let [.., ending, last] = spans.as_mut_slice()
        && ending.role == Role::Ending
        && last.role == Role::Unnamed
        && last.length() <= MAX_PREVIEW_MS
    {
        last.role = Role::Preview;
        last.guessed = true;
    }
    spans
}

fn marks(spans: &[Span]) -> Vec<(&'static str, bool, Value)> {
    let last_ending = spans.iter().rposition(|span| span.role == Role::Ending);
    let scene_end = last_ending.and_then(|ending| {
        spans[ending + 1..]
            .iter()
            .rfind(|span| span.role == Role::Story && span.length() >= MIN_SCENE_MS)
            .map(|span| span.end)
    });
    spans
        .iter()
        .enumerate()
        .filter_map(|(index, span)| {
            let kind = span.kind()?;
            let mut mark = json!({
                "type": kind,
                "startTime": span.start,
                "endTime": span.end,
                "provider": "Chapters",
            });
            if let Some(end) = scene_end.filter(|_| last_ending == Some(index)) {
                mark["sceneEnd"] = json!(end);
            }
            Some((kind, span.guessed, mark))
        })
        .collect()
}

pub(super) fn time(segment: &Value, key: &str) -> i64 {
    segment.get(key).and_then(Value::as_i64).unwrap_or(0)
}

pub(super) fn snap(segment: &mut Value, spans: &[Span]) -> bool {
    let start = time(segment, "startTime");
    let length = time(segment, "endTime") - start;
    let Some(span) = spans
        .iter()
        .filter(|span| (span.length() - length).abs() <= SNAP_LENGTH_MS)
        .filter(|span| (span.start - start).abs() <= SNAP_START_MS)
        .min_by_key(|span| (span.start - start).abs())
    else {
        return false;
    };
    segment["startTime"] = json!(span.start);
    segment["endTime"] = json!(span.end);
    true
}

fn corrects(segment: &Value, mark: &Value) -> bool {
    let shift = |key: &str| time(segment, key) - time(mark, key);
    let (start, end) = (shift("startTime"), shift("endTime"));
    time(segment, "agreed") >= 2
        && (end - start).abs() > SNAP_LENGTH_MS
        && start.abs().min(end.abs()) <= SHARED_EDGE_MS
}

pub(crate) fn is_preview(outro: &Value, duration: i64) -> bool {
    let (start, end) = (time(outro, "startTime"), time(outro, "endTime"));
    duration > 0 && end - start < SHORTEST_CREDITS_MS && duration - end < FILE_TAIL_MS
}

fn covers_preview(outro: &Value, spans: &[Span]) -> bool {
    let (start, end) = (time(outro, "startTime"), time(outro, "endTime"));
    spans
        .iter()
        .filter(|span| span.role == Role::Preview)
        .any(|span| (end.min(span.end) - start.max(span.start)) * 2 > end - start)
}

pub(super) fn well_placed(kind: &str, segment: &Value, duration: i64) -> bool {
    match kind {
        "intro" | "recap" => time(segment, "startTime") < duration / 2,
        "outro" => {
            let tail = (duration * 3 / 20).clamp(120_000, 900_000);
            time(segment, "startTime") > duration / 2 && duration - time(segment, "endTime") <= tail
        }
        _ => true,
    }
}

pub(crate) fn reconcile_with_chapters(
    online: Vec<Value>,
    chapters: &[(i64, &str)],
    duration: i64,
    anime: bool,
) -> Vec<Value> {
    if duration <= 0 {
        return online;
    }
    let spans = detect(chapters, duration, anime);
    let marks = marks(&spans);
    let has = |kind: &str, guessed: bool| marks.iter().any(|m| m.0 == kind && m.1 == guessed);
    let mut result: Vec<Value> = online
        .into_iter()
        .filter_map(|mut segment| {
            let kind = segment.get("type")?.as_str()?.to_owned();
            if kind == "outro"
                && (covers_preview(&segment, &spans) || anime && is_preview(&segment, duration))
            {
                return None;
            }
            if matches!(kind.as_str(), "intro" | "outro")
                && well_placed(&kind, &segment, duration)
                && marks
                    .iter()
                    .any(|m| m.0 == kind && corrects(&segment, &m.2))
            {
                return Some(segment);
            }
            if has(&kind, false) {
                return None;
            }
            if matches!(kind.as_str(), "intro" | "outro") && snap(&mut segment, &spans) {
                return Some(segment);
            }
            (!has(&kind, true) && well_placed(&kind, &segment, duration)).then_some(segment)
        })
        .collect();
    for (kind, _, mark) in marks {
        let covered = result
            .iter()
            .any(|known| known["type"] == kind && known["provider"] != "Chapters");
        if !covered {
            result.push(mark);
        }
    }
    result.sort_by_key(|segment| time(segment, "startTime"));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn found(chapters: &[(i64, &str)], duration: i64, anime: bool) -> Vec<(String, i64, i64)> {
        reconcile_with_chapters(Vec::new(), chapters, duration, anime)
            .iter()
            .map(|s| {
                let kind = s["type"].as_str().unwrap().to_owned();
                (kind, time(s, "startTime") / 1000, time(s, "endTime") / 1000)
            })
            .collect()
    }

    fn at(kind: &str, start: i64, end: i64) -> (String, i64, i64) {
        (kind.to_owned(), start, end)
    }

    #[test]
    fn intro_before_an_opening_is_the_cold_open() {
        let chapters = [
            (0, "Intro"),
            (78_000, "OP 2 - \"Song\""),
            (168_000, "Part A"),
            (1_350_000, "ED"),
            (1_440_000, "PV"),
        ];
        assert_eq!(
            found(&chapters, 1_451_000, true),
            [
                at("intro", 78, 168),
                at("outro", 1350, 1440),
                at("preview", 1440, 1451)
            ]
        );
    }

    #[test]
    fn intro_alone_is_the_theme() {
        let chapters = [(0, "Scene 01"), (30_000, "Intro"), (120_000, "Scene 02")];
        assert_eq!(found(&chapters, 24 * MIN, false), [at("intro", 30, 120)]);
    }

    #[test]
    fn numbered_anime_chapters_are_told_apart_by_length() {
        let chapters = [
            (0, "Chapter 01"),
            (34_000, "Chapter 02"),
            (124_000, "Chapter 03"),
            (830_000, "Chapter 04"),
            (1_338_000, "Chapter 05"),
            (1_428_000, "Chapter 06"),
        ];
        assert_eq!(
            found(&chapters, 1_449_000, true),
            [
                at("intro", 34, 124),
                at("outro", 1338, 1428),
                at("preview", 1428, 1449)
            ]
        );
        assert!(found(&chapters, 1_449_000, false).is_empty());
    }

    #[test]
    fn opening_that_swallowed_the_cold_open_is_left_alone() {
        let chapters = [(0, "Opening"), (193_000, "Chapter 2")];
        assert!(found(&chapters, 1_435_000, true).is_empty());
    }

    #[test]
    fn online_times_move_onto_the_matching_chapter() {
        let online = vec![json!({
            "type": "intro", "startTime": 162_000, "endTime": 252_000, "provider": "AniSkip"
        })];
        let chapters = [(0, "Part 1"), (153_000, "Part 2"), (242_000, "Part 3")];
        let result = reconcile_with_chapters(online, &chapters, 1_471_000, false);
        assert_eq!(result[0]["startTime"], 153_000);
        assert_eq!(result[0]["endTime"], 242_000);
        assert_eq!(result[0]["provider"], "AniSkip");
    }

    #[test]
    fn named_chapter_overrules_online_times() {
        let online = vec![json!({
            "type": "outro", "startTime": 1_443_000, "endTime": 1_471_000, "provider": "AniSkip"
        })];
        let chapters = [(0, "Part A"), (1_350_000, "Ending"), (1_440_000, "Preview")];
        let result = reconcile_with_chapters(online, &chapters, 1_471_000, false);
        assert_eq!(result[0]["type"], "outro");
        assert_eq!(result[0]["startTime"], 1_350_000);
    }

    #[test]
    fn agreeing_services_fix_a_sloppy_chapter() {
        let chapters = [(69_000, "Intro"), (144_000, "Episode")];
        let intro = |agreed: i64, start: i64| {
            let online = vec![json!({
                "type": "intro", "startTime": start, "endTime": start + 90_000,
                "provider": "IntroDB", "agreed": agreed
            })];
            let result = reconcile_with_chapters(online, &chapters, 1_462_000, false);
            assert_eq!(result.len(), 1);
            time(&result[0], "endTime")
        };
        assert_eq!(intro(3, 70_300), 160_300);
        assert_eq!(intro(1, 70_300), 144_000);
        assert_eq!(intro(3, 110_000), 144_000);
    }

    #[test]
    fn next_episode_preview_is_not_the_credits() {
        let online = || {
            vec![json!({
                "type": "outro", "startTime": 1_431_000, "endTime": 1_451_000,
                "provider": "IntroDB", "agreed": 2
            })]
        };
        let named = [(0, "Part A"), (795_000, "Part B"), (1_435_000, "Preview")];
        let result = reconcile_with_chapters(online(), &named, 1_452_000, false);
        assert!(result.iter().all(|s| s["type"] != "outro"));
        assert!(reconcile_with_chapters(online(), &[], 1_452_000, true).is_empty());

        let numbered = [
            (793_000, "Chapter 04"),
            (1_368_700, "Chapter 05"),
            (1_418_100, "Chapter 06"),
            (1_436_100, "Chapter 07"),
        ];
        let result = reconcile_with_chapters(online(), &numbered, 1_452_000, true);
        assert_eq!(result[0]["type"], "outro");
        assert_eq!(result[0]["startTime"], 1_368_700);
    }

    #[test]
    fn epilogue_after_the_credits_is_reported() {
        let chapters = [
            (0, "Part A"),
            (1_274_000, "Ending"),
            (1_364_000, "Epilogue"),
            (1_424_000, "Preview"),
        ];
        let result = reconcile_with_chapters(Vec::new(), &chapters, 1_435_000, true);
        assert_eq!(result[0]["sceneEnd"], 1_424_000);
    }

    #[test]
    fn online_credits_from_another_cut_are_dropped() {
        let online = vec![json!({"type": "outro", "startTime": 800_000, "endTime": 890_000})];
        assert!(reconcile_with_chapters(online, &[], 24 * MIN, true).is_empty());
    }
}
