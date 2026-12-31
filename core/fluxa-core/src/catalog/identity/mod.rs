mod cache_keys;
mod discover_filters;
mod episode_matching;
mod feed_selection;
mod helpers;
mod id;
mod merge_keys;
mod playback_plan;
mod rating_link;
mod text;

pub(crate) use cache_keys::parse_extra_args_json;
pub(crate) use episode_matching::stream_matches_episode;
#[cfg(any(test, feature = "fuzzing"))]
pub use episode_matching::{contains_compact_episode, contains_spaced_episode};
pub(crate) use feed_selection::{
    cs3_metadata_feed_options_json, effective_metadata_feed_selection_json,
    ordered_metadata_feed_keys,
};
pub(crate) use helpers::imdb_regex;
pub(crate) use id::{
    anime_episode, anime_part_episode, base_content_id, imdb_id, parse_video_id_json,
    repair_episode_ref,
};
pub use id::{first_episode_id, parse_episode_locator};
pub(crate) use playback_plan::{split_channel_schedule, stream_request_ids};
pub(crate) use rating_link::rating_page_url_json;
#[cfg(any(test, feature = "fuzzing"))]
pub use text::percent_decode_component;
pub(crate) use text::{
    cs3_catalog_feed_key, cs3_plugin_feed_key, normalize_content_type, shorten_synopsis,
    stable_feed_part,
};

#[cfg(test)]
mod tests;
