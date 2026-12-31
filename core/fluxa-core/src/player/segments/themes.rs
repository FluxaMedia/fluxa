use super::chapters::{is_preview, snap, spans, time, well_placed};
use serde_json::{Value, json};

const SAME_EDGE_MS: i64 = 5_000;
const HEAD_MS: i64 = 330_000;
const TAIL_MS: i64 = 300_000;

fn alike(a: &Value, b: &Value) -> bool {
    ["startTime", "endTime"]
        .iter()
        .all(|key| (time(a, key) - time(b, key)).abs() <= SAME_EDGE_MS)
}

fn doubtful(
    kind: &str,
    merged: &[Value],
    online: &[Value],
    chapters: &[(i64, &str)],
    duration: i64,
) -> bool {
    let Some(known) = merged.iter().find(|segment| segment["type"] == kind) else {
        return true;
    };
    let mut rivals = online.iter().filter(|segment| {
        segment["type"] == kind && !(kind == "outro" && is_preview(segment, duration))
    });
    if known["provider"] == "Chapters" {
        return rivals.any(|rival| !alike(rival, known));
    }
    let on_chapter = spans(chapters, duration)
        .iter()
        .any(|span| span.start == time(known, "startTime") && span.end == time(known, "endTime"));
    !on_chapter && time(known, "agreed") < 2 || rivals.any(|rival| !alike(rival, known))
}

pub(crate) fn listening_plan(
    merged: &[Value],
    online: &[Value],
    chapters: &[(i64, &str)],
    duration: i64,
) -> Vec<Value> {
    let part = |kind: &str, start: i64, length: i64| {
        doubtful(kind, merged, online, chapters, duration)
            .then(|| json!({"type": kind, "startMs": start, "lengthMs": length}))
    };
    let tail = TAIL_MS.min(duration / 2);
    [
        part("intro", 0, HEAD_MS.min(duration / 2)),
        part("outro", duration - tail, tail),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(crate) fn settle_with_themes(
    mut merged: Vec<Value>,
    online: &[Value],
    themes: &[Value],
    chapters: &[(i64, &str)],
    duration: i64,
) -> Vec<Value> {
    for theme in themes {
        let Some(kind) = theme["type"].as_str() else {
            continue;
        };
        if !well_placed(kind, theme, duration)
            || !doubtful(kind, &merged, online, chapters, duration)
        {
            continue;
        }
        let part_of_known = merged
            .iter()
            .filter(|segment| segment["type"] == kind)
            .any(|known| {
                alike(theme, known)
                    || time(known, "startTime") - SAME_EDGE_MS <= time(theme, "startTime")
                        && time(known, "endTime") + SAME_EDGE_MS >= time(theme, "endTime")
                        && time(known, "agreed") >= 2
            });
        if part_of_known {
            continue;
        }
        let mut theme = theme.clone();
        theme["provider"] = json!("Audio");
        snap(&mut theme, &spans(chapters, duration));
        merged.retain(|segment| segment["type"] != kind);
        merged.push(theme);
    }
    merged.sort_by_key(|segment| time(segment, "startTime"));
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: i64 = 1_440_000;

    fn segment(kind: &str, start: i64, end: i64, agreed: i64) -> Value {
        json!({
            "type": kind, "startTime": start * 1000, "endTime": end * 1000,
            "provider": "IntroDB", "agreed": agreed
        })
    }

    fn kinds(merged: &[Value], online: &[Value], chapters: &[(i64, &str)]) -> Vec<String> {
        listening_plan(merged, online, chapters, LENGTH)
            .iter()
            .map(|part| part["type"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn only_unsettled_parts_are_listened_to() {
        let chapters = [(0, "Prologue"), (60_000, "OP"), (150_000, "Part A")];
        let intro = segment("intro", 60, 150, 0);
        let outro = segment("outro", 1300, 1390, 0);
        let online = [intro.clone(), outro.clone()];
        assert_eq!(kinds(&online, &online, &chapters), ["outro"]);
        assert_eq!(kinds(&[], &[], &[]), ["intro", "outro"]);
        let agreed = [
            segment("intro", 60, 150, 3),
            segment("outro", 1300, 1390, 2),
        ];
        assert!(kinds(&agreed, &agreed, &[]).is_empty());
    }

    #[test]
    fn song_replaces_a_lone_wrong_time_but_not_an_agreed_one() {
        let theme = segment("outro", 1301, 1389, 0);
        let settle = |known: Value| {
            let online = [known.clone()];
            settle_with_themes(
                vec![known],
                &online,
                std::slice::from_ref(&theme),
                &[],
                LENGTH,
            )
        };
        let fixed = settle(segment("outro", 1264, 1354, 0));
        assert_eq!(fixed.len(), 1);
        assert_eq!(fixed[0]["startTime"], 1_301_000);
        assert_eq!(fixed[0]["provider"], "Audio");
        let kept = settle(segment("outro", 1264, 1354, 2));
        assert_eq!(kept[0]["startTime"], 1_264_000);
    }

    #[test]
    fn song_decides_when_the_chapter_and_the_services_disagree() {
        let chapters = [(0, "Part A"), (1_288_700, "ED"), (1_391_000, "Preview")];
        let mut chapter = segment("outro", 1288, 1391, 0);
        chapter["provider"] = json!("Chapters");
        let online = [segment("outro", 1301, 1391, 1)];
        let theme = segment("outro", 1300, 1390, 0);
        let result = settle_with_themes(vec![chapter], &online, &[theme], &chapters, LENGTH);
        assert_eq!(result[0]["startTime"], 1_300_000);
    }
}
