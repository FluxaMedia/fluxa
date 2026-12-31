use super::{choice, flag};
use serde_json::Value;

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub continuing: bool,
    pub this_week: bool,
    pub upcoming: bool,
}

pub fn shelf_enabled(values: &Value) -> bool {
    flag(values, "continueWatchingEnabled", true)
}

pub fn placement(
    values: &Value,
    upcoming: bool,
    airs_at_ms: Option<i64>,
    now_ms: i64,
) -> Placement {
    if !upcoming {
        return Placement {
            continuing: true,
            ..Default::default()
        };
    }
    let this_week = flag(values, "continueWatchingShowThisWeek", true)
        && airs_at_ms.is_some_and(|airs| airs <= now_ms + WEEK_MS);
    let later = !this_week && flag(values, "showUpcomingRow", false);
    Placement {
        continuing: (!this_week && !later) || flag(values, "continueWatchingKeepScheduled", false),
        this_week,
        upcoming: later,
    }
}

pub fn artwork_keys(values: &Value) -> &'static [&'static str] {
    match choice(values, "continueWatchingArtwork") {
        Some("poster") => &[
            "poster",
            "posterUrl",
            "continueWatchingPoster",
            "background",
            "backgroundUrl",
        ],
        Some("background") => &[
            "background",
            "backgroundUrl",
            "backdrop",
            "backdropUrl",
            "continueWatchingBackground",
            "poster",
            "posterUrl",
        ],
        _ => &[
            "continueWatchingBackground",
            "continueWatchingPoster",
            "lastEpisodeThumbnail",
            "background",
            "backgroundUrl",
            "poster",
            "posterUrl",
            "backdrop",
            "backdropUrl",
            "artworkUrl",
        ],
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressLabel {
    #[default]
    TimeLeft,
    TimeWatched,
    PercentLeft,
    PercentWatched,
}

pub fn progress_label(values: &Value) -> ProgressLabel {
    let percent = choice(values, "continueProgressLabel") == Some("percent");
    let watched = choice(values, "continueWatchingProgressDirection") == Some("watched");
    match (percent, watched) {
        (false, false) => ProgressLabel::TimeLeft,
        (false, true) => ProgressLabel::TimeWatched,
        (true, false) => ProgressLabel::PercentLeft,
        (true, true) => ProgressLabel::PercentWatched,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_episode_airing_this_week_leaves_continue_watching() {
        let placed = placement(&json!({}), true, Some(10), 0);
        assert!(placed.this_week && !placed.continuing && !placed.upcoming);
    }

    #[test]
    fn kept_scheduled_titles_stay_in_both_shelves() {
        let placed = placement(
            &json!({"continueWatchingKeepScheduled": true}),
            true,
            Some(10),
            0,
        );
        assert!(placed.this_week && placed.continuing);
    }

    #[test]
    fn a_later_episode_stays_unless_upcoming_has_its_own_row() {
        assert!(placement(&json!({}), true, Some(WEEK_MS + 1), 0).continuing);
        let placed = placement(
            &json!({"showUpcomingRow": true}),
            true,
            Some(WEEK_MS + 1),
            0,
        );
        assert!(placed.upcoming && !placed.continuing);
    }
}
