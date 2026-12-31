use super::{choice, flag};
use serde_json::Value;

pub fn landscape_posters(values: &Value) -> bool {
    flag(values, "posterLandscapeMode", false)
        || matches!(choice(values, "cardLayout"), Some("horizontal" | "episode"))
}

pub fn upright_continue_cards(values: &Value) -> bool {
    match choice(values, "continueWatchingLayout") {
        Some("vertical") => true,
        Some("inherit") => !landscape_posters(values),
        _ => false,
    }
}

pub fn detail_clearlogo(values: &Value) -> bool {
    flag(values, "detailPreferClearlogo", true)
}

pub fn detail_hero_trailer(values: &Value) -> bool {
    flag(values, "autoplayTrailer", false) || flag(values, "trailerOnHero", false)
}

pub fn style_flags(values: &Value) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if flag(values, "amoledMode", false) {
        flags.push("amoled");
    }
    flags.extend(match choice(values, "cardCornerPreset") {
        Some("sharp") => Some("corners-sharp"),
        Some("classic") => Some("corners-classic"),
        Some("rounded") => Some("corners-rounded"),
        Some("pill") => Some("corners-pill"),
        _ => None,
    });
    flags.extend(match choice(values, "interfaceDensity") {
        Some("small") => Some("density-small"),
        Some("large") => Some("density-large"),
        _ => None,
    });
    flags.extend(match choice(values, "posterWidthPreset") {
        Some("xsmall") => Some("posters-xsmall"),
        Some("small") => Some("posters-small"),
        Some("large") => Some("posters-large"),
        Some("xlarge") => Some("posters-xlarge"),
        _ => None,
    });
    if flag(values, "posterHideTitles", false) {
        flags.push("untitled-posters");
    }
    if flag(values, "continueWatchingHideTitles", false) {
        flags.push("untitled-continue");
    }
    if upright_continue_cards(values) {
        flags.push("upright-continue");
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inherited_continue_layout_follows_the_poster_shape() {
        assert!(upright_continue_cards(
            &json!({"continueWatchingLayout": "inherit"})
        ));
        assert!(!upright_continue_cards(
            &json!({"continueWatchingLayout": "inherit", "cardLayout": "horizontal"})
        ));
        assert!(!upright_continue_cards(&json!({})));
    }
}
