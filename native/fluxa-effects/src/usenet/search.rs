use std::time::Duration;

use reqwest::{Client, Url};
use serde_json::{Value, json};

use super::{Fault, Indexer};
use crate::executor::BundledRoots;

const KEY_PLACEHOLDER: &str = "__apikey__";
const MAX_FEED_BYTES: usize = 8 << 20;
const MAX_RESULTS: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Query {
    pub imdb: Option<String>,
    pub title: Option<String>,
    pub series: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

impl Query {
    pub(crate) fn from_ids<'a>(content_type: &str, ids: impl Iterator<Item = &'a str>) -> Self {
        let mut query = Query {
            series: content_type != "movie",
            ..Default::default()
        };
        for id in ids {
            let mut parts = id.split(':');
            let first = parts.next().unwrap_or_default();
            let imdb = first
                .strip_prefix("tt")
                .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
            let numbers: Vec<u32> = id.split(':').filter_map(|part| part.parse().ok()).collect();
            if query.series && query.episode.is_none() && numbers.len() >= 2 {
                query.season = Some(numbers[numbers.len() - 2]);
                query.episode = Some(numbers[numbers.len() - 1]);
            }
            if let Some(digits) = imdb {
                query.imdb = Some(digits.to_owned());
                break;
            }
        }
        query
    }

    fn params(&self) -> Option<Vec<(&'static str, String)>> {
        let mut params = match (&self.imdb, &self.title) {
            (Some(imdb), _) => vec![
                (
                    "t",
                    if self.series { "tvsearch" } else { "movie" }.to_owned(),
                ),
                ("imdbid", imdb.clone()),
            ],
            (None, Some(title)) => vec![
                (
                    "t",
                    if self.series { "tvsearch" } else { "search" }.to_owned(),
                ),
                ("q", title.clone()),
            ],
            (None, None) => return None,
        };
        if self.series {
            params.push(("season", self.season?.to_string()));
            params.push(("ep", self.episode?.to_string()));
        }
        Some(params)
    }
}

fn endpoint(indexer: &Indexer) -> Option<Url> {
    let mut url = Url::parse(indexer.url.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if matches!(url.path(), "" | "/") {
        url.set_path("api");
    }
    Some(url)
}

pub(crate) fn name(indexer: &Indexer) -> String {
    endpoint(indexer)
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| indexer.url.clone())
}

fn without_key(indexer: &Indexer, link: &str) -> String {
    match indexer.api_key.is_empty() {
        true => link.to_owned(),
        false => link.replace(&indexer.api_key, KEY_PLACEHOLDER),
    }
}

pub(crate) fn with_key(indexers: &[Indexer], link: &str) -> String {
    if !link.contains(KEY_PLACEHOLDER) {
        return link.to_owned();
    }
    let origin = Url::parse(link).ok().map(|url| url.origin());
    indexers
        .iter()
        .find(|indexer| endpoint(indexer).map(|url| url.origin()) == origin)
        .map_or_else(
            || link.to_owned(),
            |indexer| link.replace(KEY_PLACEHOLDER, &indexer.api_key),
        )
}

pub(crate) async fn fetch(url: &str, cap: usize, timeout: Duration) -> Result<Vec<u8>, String> {
    let client = Client::builder()
        .bundled_roots()
        .user_agent("Fluxa/1.0")
        .timeout(timeout)
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url().to_string())?
    {
        if body.len() + chunk.len() > cap {
            return Err(format!("the response is larger than {cap} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn request(indexer: &Indexer, params: &[(&str, String)]) -> Result<String, Fault> {
    let mut url = endpoint(indexer).ok_or(Fault::Unreachable)?;
    url.query_pairs_mut().extend_pairs(params);
    if !indexer.api_key.is_empty() {
        url.query_pairs_mut()
            .append_pair("apikey", &indexer.api_key);
    }
    let body = fetch(url.as_str(), MAX_FEED_BYTES, TIMEOUT)
        .await
        .map_err(|error| {
            crate::log!("[fluxa-native] indexer {} failed: {error}", name(indexer));
            match error.contains("401") || error.contains("403") {
                true => Fault::Login,
                false => Fault::Unreachable,
            }
        })?;
    String::from_utf8(body).map_err(|_| Fault::Refused)
}

fn refusal(document: &roxmltree::Document) -> Option<Fault> {
    let root = document.root_element();
    root.has_tag_name("error").then(|| {
        match root.attribute("code").and_then(|code| code.parse().ok()) {
            Some(100..=199) => Fault::Login,
            _ => Fault::Refused,
        }
    })
}

pub(crate) async fn check(indexer: &Indexer) -> Result<(), Fault> {
    let body = request(
        indexer,
        &[("t", "search".to_owned()), ("limit", "1".to_owned())],
    )
    .await?;
    let document = roxmltree::Document::parse(&body).map_err(|_| Fault::Refused)?;
    refusal(&document).map_or(Ok(()), Err)
}

fn size_label(bytes: u64) -> String {
    match bytes {
        0 => String::new(),
        bytes if bytes >= 1 << 30 => format!("{:.2} GB", bytes as f64 / (1u64 << 30) as f64),
        bytes => format!("{:.0} MB", bytes as f64 / (1u64 << 20) as f64),
    }
}

fn parse(indexer: &Indexer, feed: &str) -> Vec<Value> {
    let Ok(document) = roxmltree::Document::parse(feed) else {
        return Vec::new();
    };
    let source = name(indexer);
    document
        .descendants()
        .filter(|node| node.has_tag_name("item"))
        .filter_map(|item| {
            let child = |tag| item.children().find(|node| node.has_tag_name(tag));
            let title = child("title")?.text()?.trim();
            let enclosure = child("enclosure");
            let link = enclosure
                .and_then(|node| node.attribute("url"))
                .or_else(|| child("link")?.text())?
                .trim();
            if !link.starts_with("http://") && !link.starts_with("https://") {
                return None;
            }
            let size = item
                .children()
                .find(|node| {
                    node.tag_name().name() == "attr" && node.attribute("name") == Some("size")
                })
                .and_then(|node| node.attribute("value"))
                .or_else(|| enclosure?.attribute("length"))
                .and_then(|size| size.parse::<u64>().ok())
                .unwrap_or(0);
            let mut stream = json!({
                "name": source,
                "addonName": source,
                "title": title,
                "description": format!("{title}\n{}", size_label(size)).trim_end(),
                "nzbUrl": without_key(indexer, link),
                "behaviorHints": {"filename": title},
            });
            if size > 0 {
                stream["videoSize"] = json!(size);
            }
            Some(stream)
        })
        .take(MAX_RESULTS)
        .collect()
}

pub(crate) async fn search(indexer: &Indexer, query: &Query) -> Vec<Value> {
    let Some(params) = query.params() else {
        return Vec::new();
    };
    match request(indexer, &params).await {
        Ok(feed) => parse(indexer, &feed),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn indexer() -> Indexer {
        Indexer {
            url: "https://indexer.test".to_owned(),
            api_key: "s3cret".to_owned(),
        }
    }

    #[test]
    fn the_api_key_is_kept_out_of_stream_links_and_only_returns_to_its_indexer() {
        let feed = r#"<rss xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><item>
            <title>Some Movie 1080p</title>
            <enclosure url="https://indexer.test/api?t=get&amp;id=1&amp;apikey=s3cret" length="5"/>
            <newznab:attr name="size" value="2147483648"/>
        </item></channel></rss>"#;
        let streams = parse(&indexer(), feed);
        let link = streams[0]["nzbUrl"].as_str().unwrap();
        assert!(!link.contains("s3cret"));
        assert_eq!(streams[0]["videoSize"], 2147483648u64);
        assert!(with_key(&[indexer()], link).ends_with("apikey=s3cret"));
        let elsewhere = link.replace("indexer.test", "attacker.test");
        assert!(!with_key(&[indexer()], &elsewhere).contains("s3cret"));
    }

    #[test]
    fn episode_ids_become_a_tv_search_and_missing_episodes_search_nothing() {
        let query = Query::from_ids("series", ["tt0903747:2:5"].into_iter());
        assert_eq!(
            query.params().unwrap(),
            [
                ("t", "tvsearch".to_owned()),
                ("imdbid", "0903747".to_owned()),
                ("season", "2".to_owned()),
                ("ep", "5".to_owned()),
            ]
        );
        assert!(
            Query::from_ids("series", ["tt0903747"].into_iter())
                .params()
                .is_none()
        );
    }
}
