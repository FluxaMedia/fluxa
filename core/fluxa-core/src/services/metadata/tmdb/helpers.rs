use crate::runtime::constants::DEFAULT_LANGUAGE;
use fluxa_aggmeta::search::encode_component;

pub(crate) fn tmdb_content_type(content_type: &str) -> &str {
    if content_type == "series" {
        "tv"
    } else {
        "movie"
    }
}
pub(crate) fn tmdb_language(language: &str) -> String {
    match language {
        "" | DEFAULT_LANGUAGE | "english_us" => "en-US".to_string(),
        "tr" | "tr_tr" => "tr-TR".to_string(),
        "ar" => "ar-SA".to_string(),
        "he" | "iw" => "he-IL".to_string(),
        lang if lang.contains('-') => lang.to_string(),
        lang => format!("{}-{}", lang, lang.to_uppercase()),
    }
}
pub(crate) fn tmdb_image_url(path: Option<&str>, size: &str) -> Option<String> {
    let path = path?.trim();
    if path.is_empty() {
        return None;
    }
    if path.starts_with("https://") || path.starts_with("http://") {
        return Some(path.to_string());
    }
    if path.starts_with("//") {
        return Some(format!("https:{path}"));
    }
    Some(format!("https://image.tmdb.org/t/p/{size}{path}"))
}
/// Returns (numeric_tmdb_id, already_resolved) — if already_resolved is true
/// the caller can use the id directly without an extra API call.
pub(crate) fn tmdb_resolve_id_hint(content_id: &str) -> (String, bool) {
    let base = content_id.replace("tmdb:", "");
    let base = base.split(':').next().unwrap_or(&base);
    if base.chars().all(|c| c.is_ascii_digit()) && !base.is_empty() {
        return (base.to_string(), true);
    }
    let imdb_part = content_id.split(':').next().unwrap_or(content_id);
    (imdb_part.to_string(), false)
}
pub(crate) fn tmdb_api_url(
    path: &str,
    api_key: &str,
    language: &str,
    extra: &[(&str, &str)],
) -> String {
    let mut params = format!(
        "api_key={}&language={}",
        encode_component(api_key),
        encode_component(&tmdb_language(language))
    );
    for (key, value) in extra {
        params.push_str(&format!("&{key}={}", encode_component(value)));
    }
    format!("https://api.themoviedb.org/{path}?{params}")
}
pub(crate) fn is_imdb_id(id: &str) -> bool {
    id.len() > 2
        && id
            .get(..2)
            .is_some_and(|head| head.eq_ignore_ascii_case("tt"))
        && id.bytes().skip(2).all(|b| b.is_ascii_digit())
}
