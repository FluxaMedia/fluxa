use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use std::collections::HashSet;

const DAY_MS: i64 = 86_400_000;
const LIMIT: usize = 50;

pub(crate) fn episode_release_notices_json(request_json: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request_json).ok()?;
    let now_ms = request.get("nowMs")?.as_i64()?;
    let mut upcoming: Vec<(i64, Value)> = request
        .get("items")?
        .as_array()?
        .iter()
        .filter_map(|item| notice(item, now_ms))
        .collect();
    upcoming.sort_by_key(|(at_ms, notice)| {
        (
            *at_ms,
            notice["season"].as_i64(),
            notice["episode"].as_i64(),
        )
    });
    let mut seen = HashSet::new();
    let notices: Vec<Value> = upcoming
        .into_iter()
        .filter(|(_, notice)| seen.insert(format!("{}|{}", notice["id"], notice["date"])))
        .map(|(_, notice)| notice)
        .take(LIMIT)
        .collect();
    serde_json::to_string(&notices).ok()
}

fn notice(item: &Value, now_ms: i64) -> Option<(i64, Value)> {
    if item.get("metaType").and_then(Value::as_str) != Some("series") {
        return None;
    }
    let id = item.get("contentId")?.as_str()?;
    let title = item
        .get("title")?
        .as_str()
        .filter(|title| !title.is_empty())?;
    let released = item.get("dateIso")?.as_str()?;
    let date = released.get(..10)?;
    let day_ms = TimeZone::UTC
        .to_timestamp(date.parse::<Date>().ok()?.at(0, 0, 0, 0))
        .ok()?
        .as_millisecond();
    let exact = released
        .parse::<Timestamp>()
        .ok()
        .map(Timestamp::as_millisecond)
        .filter(|at_ms| at_ms % DAY_MS != 0);
    if exact.unwrap_or(day_ms + DAY_MS) <= now_ms {
        return None;
    }
    Some((
        exact.unwrap_or(day_ms),
        json!({
            "id": id,
            "title": title,
            "season": item.get("seasonNumber"),
            "episode": item.get("episodeNumber"),
            "episodeTitle": item.get("episodeTitle"),
            "date": date,
            "atMs": exact,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON_NOV_4: i64 = 1_793_793_600_000;

    fn episode(id: &str, number: i64, released: &str) -> Value {
        json!({
            "metaType": "series", "contentId": id, "title": "Example Show",
            "seasonNumber": 1, "episodeNumber": number, "dateIso": released,
        })
    }

    fn notices(items: Value) -> Vec<Value> {
        let request = json!({"nowMs": NOON_NOV_4, "items": items}).to_string();
        serde_json::from_str(&episode_release_notices_json(&request).unwrap()).unwrap()
    }

    #[test]
    fn a_whole_season_on_one_day_is_announced_once() {
        let found = notices(json!([
            episode("ex:1", 2, "2026-11-06"),
            episode("ex:1", 1, "2026-11-06"),
            episode("ex:2", 5, "2026-11-05T01:30:00.000Z"),
        ]));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["id"], "ex:2");
        assert_eq!(found[1]["episode"], 1);
    }

    #[test]
    fn a_date_without_an_hour_still_counts_on_its_own_day() {
        let found = notices(json!([
            episode("ex:1", 1, "2026-11-04T00:00:00.000Z"),
            episode("ex:2", 1, "2026-11-04T09:00:00.000Z"),
            episode("ex:3", 1, "2026-11-03"),
        ]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["id"], "ex:1");
        assert_eq!(found[0]["atMs"], Value::Null);
    }
}
