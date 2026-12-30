use serde_json::{Value, json};

fn is_anime_id(id: &str) -> bool {
    ["kitsu:", "mal:", "anilist:", "anidb:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

pub(crate) fn anime_imdb_ids_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let meta = args.get("meta")?;
    let videos = meta.get("videos").and_then(Value::as_array);
    let show = meta
        .get("imdb_id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("tt"));
    let numbered = |video: &Value| {
        let imdb = video.get("imdb_id").and_then(Value::as_str).or(show)?;
        let season = video.get("imdbSeason").and_then(Value::as_i64)?;
        let episode = video.get("imdbEpisode").and_then(Value::as_i64)?;
        let mut video = video.clone();
        video["id"] = json!(format!("{imdb}:{season}:{episode}"));
        video["season"] = json!(season);
        video["episode"] = json!(episode);
        Some(video)
    };
    let convert = |id: &str| {
        if !is_anime_id(id) {
            return Some(id.to_owned());
        }
        match videos.and_then(|videos| videos.iter().find(|video| video["id"] == id)) {
            Some(video) if meta.get("type").and_then(Value::as_str) != Some("movie") => {
                Some(numbered(video)?["id"].as_str()?.to_owned())
            }
            _ => show.map(str::to_owned),
        }
    };
    let ids: Vec<String> = args
        .get("ids")?
        .as_array()?
        .iter()
        .map(|id| convert(id.as_str()?))
        .collect::<Option<_>>()?;
    let renumbered: Vec<Value> = videos.into_iter().flatten().filter_map(numbered).collect();
    serde_json::to_string(&json!({"ids": ids, "videos": renumbered})).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(ids: Value) -> Option<Value> {
        let meta = json!({"type": "series", "imdb_id": "tt0388629", "videos": [
            {"id": "kitsu:12:62", "imdbSeason": 5, "imdbEpisode": 2},
            {"id": "kitsu:12:63"}
        ]});
        anime_imdb_ids_json(&json!({"ids": ids, "meta": meta}).to_string())
            .map(|out| serde_json::from_str::<Value>(&out).unwrap()["ids"].take())
    }

    #[test]
    fn kitsu_episodes_take_the_imdb_season_numbering() {
        assert_eq!(
            converted(json!(["kitsu:12", "kitsu:12:62"])),
            Some(json!(["tt0388629", "tt0388629:5:2"]))
        );
    }

    #[test]
    fn an_episode_without_a_mapping_is_not_guessed() {
        assert_eq!(converted(json!(["kitsu:12:63"])), None);
    }
}
