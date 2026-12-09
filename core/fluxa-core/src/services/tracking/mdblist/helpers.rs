use crate::services::request;

pub(crate) use crate::services::request::{extract_query, plan};

const MDBLIST_API_BASE_URL: &str = "https://api.mdblist.com";

pub(crate) fn build_url(path: &str, params: &[(String, String)]) -> String {
    request::build_url(MDBLIST_API_BASE_URL, path, params)
}
