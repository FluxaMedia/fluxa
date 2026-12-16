use serde::Deserialize;
use serde_json::{Value, json};

use super::input::{id_targets, search_input_action};

const ID_PREFIXES: [&str; 6] = ["tmdb:", "tvdb:", "kitsu:", "mal:", "anilist:", "anidb:"];

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Request {
    query: String,
    entries: Vec<Entry>,
    per_group: usize,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    key: usize,
    group: String,
    title: String,
    terms: Vec<String>,
}

pub(crate) fn unified_search_json(request_json: &str) -> Option<String> {
    let request = serde_json::from_str::<Request>(request_json).ok()?;
    let query = fold(request.query.trim());
    let mut groups: Vec<(&str, Vec<(u8, usize)>)> = Vec::new();
    for entry in &request.entries {
        let Some(score) = score(&query, entry) else {
            continue;
        };
        match groups.iter_mut().find(|(group, _)| *group == entry.group) {
            Some((_, hits)) => hits.push((score, entry.key)),
            None => groups.push((&entry.group, vec![(score, entry.key)])),
        }
    }
    let limit = request.per_group.max(1);
    let keys: Vec<usize> = groups
        .into_iter()
        .flat_map(|(_, mut hits)| {
            hits.sort_by_key(|(score, _)| *score);
            hits.into_iter().take(limit).map(|(_, key)| key)
        })
        .collect();
    Some(json!({ "keys": keys, "open": open_targets(request.query.trim()) }).to_string())
}

fn open_targets(query: &str) -> Vec<Value> {
    if let Some(targets) = prefixed_id(query) {
        return targets;
    }
    let Some(action) = search_input_action(query) else {
        return Vec::new();
    };
    match action["id"].as_str() {
        Some(id) if id.starts_with("tt") => id_targets(id),
        _ => vec![action],
    }
}

fn prefixed_id(query: &str) -> Option<Vec<Value>> {
    let lower = query.to_ascii_lowercase();
    let digits = ID_PREFIXES
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| id_targets(&lower))
}

fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'İ' | 'I' | 'ı' => 'i',
            'Ç' | 'ç' => 'c',
            'Ğ' | 'ğ' => 'g',
            'Ö' | 'ö' => 'o',
            'Ş' | 'ş' => 's',
            'Ü' | 'ü' => 'u',
            other => other.to_lowercase().next().unwrap_or(other),
        })
        .collect()
}

fn score(query: &str, entry: &Entry) -> Option<u8> {
    let title = fold(&entry.title);
    if query.is_empty() {
        return Some(0);
    }
    if title.starts_with(query) {
        return Some(u8::from(title != query));
    }
    if title.split_whitespace().any(|word| word.starts_with(query)) {
        return Some(2);
    }
    if title.contains(query) {
        return Some(3);
    }
    let haystack = entry
        .terms
        .iter()
        .fold(title, |all, term| all + " " + &fold(term));
    query
        .split_whitespace()
        .all(|token| haystack.contains(token))
        .then_some(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(query: &str, entries: Value) -> Value {
        let request = json!({"query": query, "entries": entries, "perGroup": 2});
        serde_json::from_str(&unified_search_json(&request.to_string()).unwrap()).unwrap()
    }

    #[test]
    fn closest_titles_lead_their_group() {
        let out = run(
            "play",
            json!([
                {"key": 0, "group": "settings", "title": "Autoplay"},
                {"key": 1, "group": "settings", "title": "Playback"},
                {"key": 2, "group": "settings", "title": "Player"},
                {"key": 3, "group": "library", "title": "Play"}
            ]),
        );
        assert_eq!(out["keys"], json!([1, 2, 3]));
    }

    #[test]
    fn turkish_letters_match_their_plain_forms() {
        let out = run(
            "gorunum",
            json!([{"key": 7, "group": "settings", "title": "Görünüm"}]),
        );
        assert_eq!(out["keys"], json!([7]));
    }

    #[test]
    fn words_may_come_from_title_and_terms() {
        let out = run(
            "subtitle playback",
            json!([{"key": 1, "group": "s", "title": "Subtitle size", "terms": ["Playback"]}]),
        );
        assert_eq!(out["keys"], json!([1]));
    }

    #[test]
    fn ids_offer_both_types() {
        for query in ["tt0133093", "TMDB:603", "kitsu:1"] {
            let out = run(query, json!([]));
            assert_eq!(out["open"].as_array().unwrap().len(), 2, "{query}");
        }
        assert_eq!(run("tmdb:abc", json!([]))["open"], json!([]));
        assert_eq!(run("matrix", json!([]))["open"], json!([]));
    }
}
