use crate::services::request;
use serde_json::Value;

const API: &str = "https://api.mdblist.com";

fn day(value: &Value) -> Option<&str> {
    value
        .as_str()?
        .get(..10)
        .filter(|day| !day.starts_with("0000"))
}

fn episode_of(video_id: &str) -> Option<(&str, i64, i64)> {
    let (rest, episode) = video_id.rsplit_once(':')?;
    let (show, season) = rest.rsplit_once(':')?;
    Some((show, season.parse().ok()?, episode.parse().ok()?))
}

fn numbers(video: &Value) -> Option<(i64, i64)> {
    Some((
        video.get("season")?.as_i64()?,
        video
            .get("episode")
            .or_else(|| video.get("number"))?
            .as_i64()?,
    ))
}

fn released_day<'a>(videos: &'a [Value], season: i64, episode: i64) -> Option<&'a str> {
    let video = videos
        .iter()
        .find(|video| numbers(video) == Some((season, episode)))?;
    day(video.get("released")?)
}

pub(crate) fn mdblist_show_request_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let show = args.get("showId")?.as_str()?;
    let path = match show.strip_prefix("tmdb:") {
        Some(tmdb) => format!("tmdb/show/{}", tmdb.parse::<u64>().ok()?),
        None => format!("imdb/show/{}", show.starts_with("tt").then_some(show)?),
    };
    let url = format!("{API}/{path}");
    serde_json::to_string(&request("mdblist", &args, "GET", url, Value::Null)).ok()
}

pub(crate) fn mdblist_season_requests_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let tmdb = args.pointer("/show/ids/tmdb")?.as_u64()?;
    let requests: Vec<Value> = args
        .pointer("/show/seasons")?
        .as_array()?
        .iter()
        .filter_map(|season| season.get("season_number")?.as_u64().filter(|n| *n > 0))
        .map(|number| {
            let url = format!("{API}/shows/{tmdb}/seasons/{number}/air-dates");
            request("mdblist", &args, "GET", url, Value::Null)
        })
        .collect();
    serde_json::to_string(&requests).ok()
}

pub(crate) fn mdblist_remap_video_ids_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let videos = args.get("videos")?.as_array()?;
    let mut listed: Vec<(i64, i64, &str)> = args
        .get("seasons")?
        .as_array()?
        .iter()
        .filter_map(|response| {
            let season = response.get("season")?.as_i64()?;
            Some(
                response
                    .get("episodes")?
                    .as_array()?
                    .iter()
                    .filter_map(move |entry| {
                        Some((
                            season,
                            entry.get("episode")?.as_i64()?,
                            day(entry.get("air_date")?)?,
                        ))
                    }),
            )
        })
        .flatten()
        .collect();
    listed.sort_by_key(|(season, episode, _)| (*season, *episode));
    let remapped: Vec<String> = args
        .get("videoIds")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|id| {
            let kept = id.to_owned();
            let Some((show, season, episode)) = episode_of(id) else {
                return kept;
            };
            let Some(aired) = released_day(videos, season, episode) else {
                return kept;
            };
            if listed.contains(&(season, episode, aired)) {
                return kept;
            }
            let mut siblings: Vec<(i64, i64)> = videos
                .iter()
                .filter(|video| video.get("released").and_then(day) == Some(aired))
                .filter_map(numbers)
                .filter(|(season, _)| *season > 0)
                .collect();
            siblings.sort();
            let targets: Vec<_> = listed.iter().filter(|entry| entry.2 == aired).collect();
            siblings
                .iter()
                .position(|sibling| *sibling == (season, episode))
                .filter(|_| siblings.len() == targets.len())
                .map_or(kept, |index| {
                    format!("{show}:{}:{}", targets[index].0, targets[index].1)
                })
        })
        .collect();
    serde_json::to_string(&remapped).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn episodes_sharing_an_air_date_keep_their_order() {
        let args = json!({
            "videoIds": ["tt1:5:2", "tt1:5:3"],
            "videos": [
                {"season": 5, "episode": 2, "released": "2001-03-21T14:15:00Z"},
                {"season": 5, "episode": 3, "released": "2001-03-21T14:45:00Z"}
            ],
            "seasons": [{"season": 2, "episodes": [
                {"episode": 63, "air_date": "2001-03-21T14:15:00Z"},
                {"episode": 62, "air_date": "2001-03-21T14:15:00Z"}
            ]}]
        });
        let out = mdblist_remap_video_ids_json(&args.to_string()).unwrap();
        assert_eq!(out, r#"["tt1:2:62","tt1:2:63"]"#);
    }
}
