use serde::Deserialize;
use serde_json::json;

const DROPS_TO_NOTICE: u64 = 5;
const DRIFT_TO_NOTICE: f64 = 0.1;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Playback {
    paused: bool,
    buffering: bool,
    dropped_frames: u64,
    avsync_seconds: Option<f64>,
}

pub(crate) fn playback_health_json(input: &str) -> Option<String> {
    let playback: Playback = serde_json::from_str(input).ok()?;
    let health = if playback.buffering {
        "buffering"
    } else if playback.paused {
        "paused"
    } else if playback.dropped_frames >= DROPS_TO_NOTICE {
        "dropping"
    } else if playback
        .avsync_seconds
        .is_some_and(|drift| drift.abs() >= DRIFT_TO_NOTICE)
    {
        "out_of_sync"
    } else {
        "smooth"
    };
    Some(json!(health).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_dropped_frames_still_count_as_smooth() {
        let health = |input: serde_json::Value| playback_health_json(&input.to_string()).unwrap();
        assert_eq!(
            health(json!({"droppedFrames": 2, "avsyncSeconds": 0.02})),
            "\"smooth\""
        );
        assert_eq!(health(json!({"droppedFrames": 9})), "\"dropping\"");
        assert_eq!(health(json!({"avsyncSeconds": -0.4})), "\"out_of_sync\"");
        assert_eq!(
            health(json!({"droppedFrames": 9, "buffering": true})),
            "\"buffering\""
        );
    }
}
