use fluxa_ui::localized;
use serde_json::{Value, json};
use std::sync::OnceLock;

static SHELL: OnceLock<fn(&Value)> = OnceLock::new();

pub(crate) fn connect(shell: fn(&Value), schedules_releases: bool) {
    let _ = SHELL.set(shell);
    fluxa_effects::set_notifier(relay, schedules_releases);
}

fn relay(notice: &Value) {
    let Some(shell) = SHELL.get() else {
        return;
    };
    let language = notice["language"].as_str().unwrap_or("en");
    match notice["type"].as_str() {
        Some("download") => shell(&download(&notice["item"], language)),
        Some("releases") => shell(&json!({
            "type": "releases",
            "channel": localized("notification.new_episode_released", language),
            "items": notice["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| release(item, language))
                .collect::<Vec<_>>(),
        })),
        _ => shell(notice),
    }
}

fn filled(key: &str, language: &str, values: &[&str]) -> String {
    values.iter().fold(localized(key, language), |text, value| {
        text.replacen("%s", value, 1)
    })
}

fn numbers(item: &Value) -> Option<[String; 2]> {
    Some([
        item["season"].as_i64()?.to_string(),
        item["episode"].as_i64()?.to_string(),
    ])
}

fn code(language: &str, season: &str, episode: &str) -> String {
    let special = episode
        .parse()
        .ok()
        .zip(season.parse().ok())
        .and_then(|(episode, season)| fluxa_ui::special_label(language, season, episode));
    special.unwrap_or_else(|| {
        filled(
            "player.next_episode_number_format",
            language,
            &[season, episode],
        )
    })
}

fn download(item: &Value, language: &str) -> Value {
    let title = if item["failed"] == true {
        "notifications.download_failed_title"
    } else {
        "notifications.download_complete_title"
    };
    let name = item["name"].as_str().unwrap_or_default();
    let body = match numbers(item) {
        Some([season, episode]) => format!("{name} · {}", code(language, &season, &episode)),
        None => name.to_owned(),
    };
    json!({
        "type": "show",
        "tag": item["id"],
        "channel": localized("downloads.notification_channel", language),
        "title": localized(title, language),
        "body": body,
    })
}

fn release(item: &Value, language: &str) -> Value {
    let show = item["title"].as_str().unwrap_or_default();
    let named = item["episodeTitle"]
        .as_str()
        .filter(|name| !name.is_empty());
    let body = match (numbers(item), named) {
        (Some([season, episode]), Some(name)) => filled(
            "notification.new_episode_body_titled",
            language,
            &[&season, &episode, name],
        ),
        (Some([season, episode]), None) => filled(
            "notification.new_episode_body",
            language,
            &[&season, &episode],
        ),
        (None, _) => named.unwrap_or_default().to_owned(),
    };
    json!({
        "id": item["id"],
        "title": filled("notifications.new_episode_title", language, &[show]),
        "body": body,
        "date": item["date"],
        "atMs": item["atMs"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_notice_names_the_show_and_the_episode() {
        let item = json!({
            "id": "ex:1", "title": "Example Show", "season": 2, "episode": 5,
            "episodeTitle": "The 100%s Plan", "date": "2026-11-05", "atMs": null,
        });
        let notice = release(&item, "en");
        assert_eq!(notice["title"], "New episode: Example Show");
        assert_eq!(notice["body"], "S2:E5 · The 100%s Plan is now available");
    }

    #[test]
    fn a_film_download_is_named_without_episode_numbers() {
        let notice = download(
            &json!({"id": "a", "name": "Example Film", "failed": true}),
            "en",
        );
        assert_eq!(notice["title"], "Download failed");
        assert_eq!(notice["body"], "Example Film");
    }
}
