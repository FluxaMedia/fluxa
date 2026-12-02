use super::stream_policy::resumes_saved_stream;
use serde_json::{Value, json};

pub fn marker(
    profile_id: &str,
    meta: &Value,
    video_id: Option<&str>,
    stream: Option<&Value>,
) -> Option<Value> {
    let id = meta.get("id")?.as_str().filter(|id| !id.is_empty())?;
    Some(json!({
        "profileId": profile_id,
        "id": id,
        "videoId": video_id,
        "stream": stream,
        "savedAt": jiff::Timestamp::now().to_string(),
    }))
}

fn with_marker_stream(item: &mut Value, marker: &Value) {
    let Some(stream) = marker.get("stream").filter(|stream| stream.is_object()) else {
        return;
    };
    let pick = |keys: &[&str]| keys.iter().find_map(|key| stream.get(*key)).cloned();
    item["lastStream"] = stream.clone();
    item["lastStreamUrl"] = pick(&["playableUrl", "url"]).unwrap_or_default();
    item["lastStreamTitle"] = pick(&["title", "name"]).unwrap_or_default();
    item["savedAt"] = marker.get("savedAt").cloned().unwrap_or_default();
}

#[derive(Debug, PartialEq)]
pub enum Resume {
    Restore(Value),
    Drop,
    Keep,
}

pub fn resume(marker: &Value, continue_watching: &[Value], profile: &Value) -> Resume {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    if text(marker, "profileId") != text(profile, "id") {
        return Resume::Keep;
    }
    let Some(id) = text(marker, "id") else {
        return Resume::Drop;
    };
    let Some(item) = continue_watching
        .iter()
        .find(|item| text(item, "id").as_deref() == Some(id.as_str()))
    else {
        return Resume::Drop;
    };
    if let Some(video) = text(marker, "videoId").filter(|video| *video != id) {
        let current = text(item, "lastVideoId").or_else(|| text(item, "videoId"));
        if current.as_deref() != Some(video.as_str()) {
            return Resume::Drop;
        }
    }
    let offset = item
        .get("timeOffset")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if offset <= 0.0 {
        return Resume::Drop;
    }
    let mut item = item.clone();
    if !resumes_saved_stream(&item, Some(profile)) {
        with_marker_stream(&mut item, marker);
        if !resumes_saved_stream(&item, Some(profile)) {
            return Resume::Drop;
        }
    }
    item["startPaused"] = json!(true);
    item["startMinimized"] = json!(true);
    Resume::Restore(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Value {
        json!({"id": "p1"})
    }

    fn episode(video: &str, offset: i64) -> Value {
        json!({
            "id": "tt1", "type": "series", "lastVideoId": video, "timeOffset": offset,
            "lastStreamUrl": "https://example.com/video.mkv"
        })
    }

    #[test]
    fn restores_the_synced_position_of_the_same_episode() {
        let marker = marker("p1", &json!({"id": "tt1"}), Some("tt1:1:2"), None).unwrap();
        let Resume::Restore(item) = resume(&marker, &[episode("tt1:1:2", 900)], &profile()) else {
            panic!("expected a restore");
        };
        assert_eq!(item["timeOffset"], 900);
        assert_eq!(item["startPaused"], true);
    }

    #[test]
    fn plays_the_local_stream_when_the_synced_row_has_none() {
        let stream = json!({"url": "https://example.com/local.mkv", "title": "ExampleSource"});
        let marker = marker("p1", &json!({"id": "tt1"}), Some("tt1:1:2"), Some(&stream)).unwrap();
        let synced = json!({"id": "tt1", "lastVideoId": "tt1:1:2", "timeOffset": 1200});
        let Resume::Restore(item) = resume(&marker, std::slice::from_ref(&synced), &profile())
        else {
            panic!("expected a restore");
        };
        assert_eq!(item["lastStreamUrl"], "https://example.com/local.mkv");
        assert_eq!(item["timeOffset"], 1200);
        let bare = marker_without_stream();
        assert_eq!(resume(&bare, &[synced], &profile()), Resume::Drop);
    }

    fn marker_without_stream() -> Value {
        marker("p1", &json!({"id": "tt1"}), Some("tt1:1:2"), None).unwrap()
    }

    #[test]
    fn skips_an_episode_finished_on_another_device() {
        let marker = marker("p1", &json!({"id": "tt1"}), Some("tt1:1:2"), None).unwrap();
        assert_eq!(
            resume(&marker, &[episode("tt1:1:3", 0)], &profile()),
            Resume::Drop
        );
        assert_eq!(resume(&marker, &[], &profile()), Resume::Drop);
    }

    #[test]
    fn keeps_another_profiles_session_for_later() {
        let marker = marker("p2", &json!({"id": "tt1"}), Some("tt1:1:2"), None).unwrap();
        assert_eq!(
            resume(&marker, &[episode("tt1:1:2", 900)], &profile()),
            Resume::Keep
        );
    }
}
