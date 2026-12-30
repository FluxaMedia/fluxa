use super::str_field;
use serde_json::{Value, json};

const ENDPOINT: &str = "https://graphql.anilist.co";
/// A page has 25 at most.
const PAGES: usize = 4;
const PEOPLE: &str = "{nodes{name{full alternative}image{medium}}}";
/// Those of the other seasons come after the show's own.
const SEASONS: [&str; 3] = ["PREQUEL", "PARENT", "SEQUEL"];

/// A show's characters with their pictures: "request" makes the question, "read" the list.
pub(crate) fn anime_characters_json(args_json: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_json).ok()?;
    let out = match str_field(&args, "step") {
        "request" => request(&args)?,
        "read" => read(args.get("response")?),
        _ => return None,
    };
    Some(out.to_string())
}

fn request(args: &Value) -> Option<Value> {
    let (kind, wanted, value) = match args.get("id").and_then(Value::as_u64) {
        Some(id) => ("Int", "id", json!(id)),
        None => ("String", "search", json!(Some(str_field(args, "search")).filter(|text| !text.is_empty())?)),
    };
    Some(json!({
        "method": "POST",
        "url": ENDPOINT,
        "headers": {"Content-Type": "application/json", "Accept": "application/json"},
        "body": {
            "query": query(kind, wanted),
            "variables": {"of": value},
        },
    }))
}

fn query(kind: &str, wanted: &str) -> String {
    let pages: String = (1..=PAGES)
        .map(|page| format!("p{page}:characters(sort:[ROLE,RELEVANCE],page:{page},perPage:25){PEOPLE}"))
        .collect();
    let seasons = format!(
        "relations{{edges{{relationType node{{type characters(sort:[ROLE,RELEVANCE],perPage:25){PEOPLE}}}}}}}"
    );
    format!("query($of:{kind}){{Media({wanted}:$of,type:ANIME){{{pages}{seasons}}}}}")
}

fn read(response: &Value) -> Value {
    let Some(media) = response.pointer("/data/Media") else {
        return json!([]);
    };
    let pages = (1..=PAGES).filter_map(|page| media.pointer(&format!("/p{page}/nodes")));
    let seasons = media
        .pointer("/relations/edges")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|edge| SEASONS.contains(&str_field(edge, "relationType")))
        .filter(|edge| edge.pointer("/node/type").and_then(Value::as_str) == Some("ANIME"))
        .filter_map(|edge| edge.pointer("/node/characters/nodes"));
    let mut names = std::collections::HashSet::new();
    pages
        .chain(seasons)
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|one| {
            let name = one.pointer("/name/full")?.as_str()?;
            names
                .insert(name.to_owned())
                .then(|| json!({"character": name, "photo": one.pointer("/image/medium"), "aliases": aliases(one)}))
        })
        .collect()
}

/// Without what is in brackets, and only in Latin letters: the lines are.
fn aliases(one: &Value) -> Vec<String> {
    one.pointer("/name/alternative")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|alias| alias.as_str()?.split('(').next().map(str::trim))
        .filter(|alias| !alias.is_empty() && alias.chars().all(|c| c < '\u{250}' && !c.is_numeric()))
        .map(str::to_owned)
        .take(12)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_every_page_and_season_is_read_once() {
        let one = |name: &str| json!({"name": {"full": name}, "image": {"medium": name}});
        let edge = |kind: &str, media: &str, name: &str| {
            json!({"relationType": kind, "node": {"type": media, "characters": {"nodes": [one(name)]}}})
        };
        let found = read(&json!({"data": {"Media": {
            "p1": {"nodes": [one("A"), one("B")]},
            "p2": {"nodes": [one("C")]},
            "relations": {"edges": [
                edge("PREQUEL", "ANIME", "A"), edge("PREQUEL", "ANIME", "D"),
                edge("ADAPTATION", "MANGA", "E"), edge("OTHER", "ANIME", "F"),
            ]},
        }}}));
        let names: Vec<_> = found.as_array().unwrap().iter().map(|one| one["character"].clone()).collect();
        assert_eq!(names, ["A", "B", "C", "D"]);
    }
}
