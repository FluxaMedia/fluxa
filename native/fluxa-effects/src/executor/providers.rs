mod auth;
pub(super) use auth::{client_id, random_hex, token_field};
mod account;
mod anime;
use anime::*;
mod simkl;
use simkl::*;
mod removal;
mod rewatch;
use rewatch::*;
pub use rewatch::{set_simkl_rewatch_intent, simkl_plan_lacks_rewatch};
mod library;
mod scrobble;
mod trakt;

use super::home::home_client as http_client;
use super::{BundledRoots, EffectExecutor, NativeTimeout, core_value, unix_seconds};
use crate::storage::{Storage, sanitize_key};
use reqwest::{Client, Method};
use serde_json::{Map, Value, json};
use std::time::Duration;

mod characters;
mod similar;

static PROFILE_SAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static TOKEN_REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn registry_entry(provider: &str) -> Option<Value> {
    core_value("providerRegistry", json!({}))?
        .as_array()?
        .iter()
        .find(|entry| str_field(entry, "id") == provider)
        .cloned()
}

pub(super) fn is_provider(source: &str) -> bool {
    registry_entry(source).is_some()
}

pub(super) fn has_capability(provider: &str, capability: &str) -> bool {
    registry_entry(provider).is_some_and(|entry| {
        entry["capabilities"]
            .as_array()
            .is_some_and(|all| all.iter().any(|item| item == capability))
    })
}

fn connected_with(profile: &Value, capability: &str) -> Vec<String> {
    core_value(
        "connectedProviders",
        json!({"profile": profile, "capability": capability}),
    )
    .and_then(|ids| serde_json::from_value(ids).ok())
    .unwrap_or_default()
}

fn str_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|inner| find_key(inner, key))),
        Value::Array(items) => items.iter().find_map(|inner| find_key(inner, key)),
        _ => None,
    }
}

pub(super) async fn send(client: &Client, plan: &Value) -> Result<(u16, Value), String> {
    let (status, body, _) = send_paged(client, plan).await?;
    Ok((status, body))
}

#[derive(Default)]
struct PageHeaders {
    page_count: Option<u64>,
    next_cursor: Option<String>,
}

async fn send_paged(client: &Client, plan: &Value) -> Result<(u16, Value, PageHeaders), String> {
    let method = Method::from_bytes(str_field(plan, "method").as_bytes())
        .map_err(|error| error.to_string())?;
    let mut request = client.request(method, str_field(plan, "url"));
    for (name, value) in plan
        .get("headers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some(value) = value.as_str().filter(|value| !value.is_empty()) {
            request = request.header(name, value);
        }
    }
    if let Some(body) = plan.get("body").filter(|body| !body.is_null()) {
        let form = plan["headers"]["Content-Type"]
            .as_str()
            .is_some_and(|kind| kind.contains("x-www-form-urlencoded"));
        request = match body.as_object().filter(|_| form) {
            Some(fields) => request.form(
                &fields
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str().unwrap_or_default()))
                    .collect::<Vec<_>>(),
            ),
            None => request.body(body.to_string()),
        };
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let header = |name: &str| response.headers().get(name)?.to_str().ok();
    let headers = PageHeaders {
        page_count: header("x-pagination-page-count").and_then(|count| count.parse().ok()),
        next_cursor: header("x-next-cursor").map(str::to_owned),
    };
    let text = response.text().await.unwrap_or_default();
    Ok((
        status,
        serde_json::from_str(&text).unwrap_or(Value::Null),
        headers,
    ))
}

impl EffectExecutor {
    pub(super) fn provider_pref(&self, profile: &Value, key: &str) -> String {
        let profile_id = str_field(profile, "id");
        [
            Some(profile.clone()),
            self.storage
                .read_json(&Storage::prefs_key(profile_id))
                .ok()
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .find_map(|source| {
            source
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_default()
    }

    fn provider_api_key(&self, profile: &Value) -> String {
        self.provider_pref(profile, "mdblistApiKey")
    }
}

#[cfg(test)]
mod tests;
