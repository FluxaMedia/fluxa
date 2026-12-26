use crate::*;
use fluxa_effects::usenet::{self, Config, Indexer, Provider};
use fluxa_ui::{
    NODE_SETTINGS_USENET_ADD, NODE_SETTINGS_USENET_INDEXER_ADD, NODE_SETTINGS_USENET_PLAIN,
    NODE_SETTINGS_USENET_TLS, USENET_INDEXER_LIMIT, USENET_PROVIDER_LIMIT, UsenetIndexerRow,
    UsenetProviderAction, UsenetProviderRow,
};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub(crate) struct State {
    profile: Option<String>,
    searchable: bool,
    status: std::collections::HashMap<String, (&'static str, bool)>,
    #[cfg(not(target_arch = "wasm32"))]
    tests: Vec<(String, Receiver<Result<(), usenet::Fault>>)>,
}

pub(crate) fn is_node(node: u64) -> bool {
    matches!(
        node,
        NODE_SETTINGS_USENET_ADD
            | NODE_SETTINGS_USENET_INDEXER_ADD
            | NODE_SETTINGS_USENET_TLS
            | NODE_SETTINGS_USENET_PLAIN
    ) || fluxa_ui::usenet_provider_action(node).is_some()
        || fluxa_ui::usenet_indexer_action(node).is_some()
}

fn profile_id(state: &RendererState) -> Option<String> {
    let profile = state.session.as_ref()?.active_profile();
    profile
        .get("id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn config(state: &RendererState) -> Option<(String, Config)> {
    let id = profile_id(state)?;
    let config = usenet::load(state.session.as_ref()?.storage(), &id);
    Some((id, config))
}

fn show(state: &mut RendererState, config: &Config) {
    state.usenet.searchable = !config.providers.is_empty() && !config.indexers.is_empty();
    state.settings.usenet.providers = config
        .providers
        .iter()
        .map(|provider| {
            let status = state.usenet.status.get(&provider.id);
            UsenetProviderRow {
                host: provider.host.clone(),
                port: provider.port,
                tls: provider.tls,
                username: provider.username.clone(),
                connections: provider.connections,
                status: status.map(|status| status.0),
                failed: status.is_some_and(|status| status.1),
            }
        })
        .collect();
    state.settings.usenet.indexers = config
        .indexers
        .iter()
        .map(|indexer| {
            let status = state.usenet.status.get(&indexer.url);
            UsenetIndexerRow {
                name: indexer_name(&indexer.url),
                url: indexer.url.clone(),
                status: status.map(|status| status.0),
                failed: status.is_some_and(|status| status.1),
            }
        })
        .collect();
}

pub(crate) fn can_search(state: &RendererState) -> bool {
    state.usenet.searchable
}

fn indexer_name(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?']).next().unwrap_or(rest).to_owned()
}

pub(crate) fn refresh(state: &mut RendererState) {
    state.usenet.profile = profile_id(state);
    let config = config(state).map(|(_, config)| config).unwrap_or_default();
    show(state, &config);
}

pub(crate) fn refresh_if_stale(state: &mut RendererState) {
    if state.route == crate::Route::Settings || profile_id(state) != state.usenet.profile {
        refresh(state);
    }
}

fn typed_indexer(fields: &[String; 7]) -> Option<Indexer> {
    let [.., url, key] = fields;
    let url = url.trim();
    let url = match url.split_once("://") {
        Some(_) => url.to_owned(),
        None if url.is_empty() => return None,
        None => format!("https://{url}"),
    };
    Some(Indexer {
        url,
        api_key: key.trim().to_owned(),
    })
}

fn typed_provider(fields: &[String; 7], plain: bool) -> Option<Provider> {
    let [host, port, username, password, connections, ..] = fields;
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    let port = port
        .trim()
        .parse()
        .ok()
        .filter(|port| *port != 0)
        .unwrap_or(if plain { 119 } else { 563 });
    let connections = connections
        .trim()
        .parse()
        .unwrap_or(usenet::DEFAULT_CONNECTIONS)
        .clamp(1, 100);
    Some(Provider {
        id: format!("{host}:{port}:{}", username.trim()),
        host: host.to_owned(),
        port,
        tls: !plain,
        username: username.trim().to_owned(),
        password: password.clone(),
        connections,
    })
}

fn store(state: &mut RendererState, profile: &str, config: &Config) {
    let Some(session) = state.session.as_ref() else {
        return;
    };
    if let Err(error) = usenet::save(session.storage(), profile, config) {
        host_log(format!("Usenet settings could not be saved: {error}"));
    }
    show(state, config);
}

fn clear(state: &mut RendererState, fields: std::ops::Range<usize>) {
    for index in fields {
        state.settings.usenet.fields[index].clear();
        crate::skins::take_field(fluxa_ui::usenet_field_key(index));
    }
}

pub(crate) fn activate(state: &mut RendererState, node: u64) {
    if node == NODE_SETTINGS_USENET_TLS || node == NODE_SETTINGS_USENET_PLAIN {
        state.settings.usenet.plain = node == NODE_SETTINGS_USENET_PLAIN;
        return;
    }
    let Some((profile, mut config)) = config(state) else {
        return;
    };
    if node == NODE_SETTINGS_USENET_ADD {
        let Some(provider) =
            typed_provider(&state.settings.usenet.fields, state.settings.usenet.plain)
        else {
            return;
        };
        config
            .providers
            .retain(|existing| existing.id != provider.id);
        if config.providers.len() >= USENET_PROVIDER_LIMIT {
            return;
        }
        config.providers.push(provider.clone());
        clear(state, 0..5);
        store(state, &profile, &config);
        test(state, provider);
        return;
    }
    if node == NODE_SETTINGS_USENET_INDEXER_ADD {
        let Some(indexer) = typed_indexer(&state.settings.usenet.fields) else {
            return;
        };
        config
            .indexers
            .retain(|existing| existing.url != indexer.url);
        if config.indexers.len() >= USENET_INDEXER_LIMIT {
            return;
        }
        config.indexers.push(indexer.clone());
        clear(state, 5..7);
        store(state, &profile, &config);
        test_indexer(state, indexer);
        return;
    }
    if let Some((index, remove)) = fluxa_ui::usenet_indexer_action(node) {
        if index >= config.indexers.len() {
            return;
        }
        if remove {
            config.indexers.remove(index);
            store(state, &profile, &config);
        } else {
            test_indexer(state, config.indexers[index].clone());
        }
        return;
    }
    let Some((index, action)) = fluxa_ui::usenet_provider_action(node) else {
        return;
    };
    let Some(provider) = config.providers.get(index).cloned() else {
        return;
    };
    match action {
        UsenetProviderAction::Test => {
            test(state, provider);
            return;
        }
        UsenetProviderAction::Raise if index > 0 => config.providers.swap(index, index - 1),
        UsenetProviderAction::Raise => return,
        UsenetProviderAction::Remove => {
            config.providers.remove(index);
        }
    }
    store(state, &profile, &config);
}

#[cfg(not(target_arch = "wasm32"))]
fn track(state: &mut RendererState, id: String, receiver: Receiver<Result<(), usenet::Fault>>) {
    state
        .usenet
        .status
        .insert(id.clone(), ("settings.usenet.testing", false));
    state.usenet.tests.push((id, receiver));
    refresh(state);
}

#[cfg(not(target_arch = "wasm32"))]
fn test(state: &mut RendererState, provider: Provider) {
    let id = provider.id.clone();
    track(state, id, usenet::test_provider(provider));
}

#[cfg(not(target_arch = "wasm32"))]
fn test_indexer(state: &mut RendererState, indexer: Indexer) {
    let id = indexer.url.clone();
    track(state, id, usenet::test_indexer(indexer));
}

#[cfg(target_arch = "wasm32")]
fn test(_state: &mut RendererState, _provider: Provider) {}

#[cfg(target_arch = "wasm32")]
fn test_indexer(_state: &mut RendererState, _indexer: Indexer) {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn busy(state: &RendererState) -> bool {
    !state.usenet.tests.is_empty()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn busy(_state: &RendererState) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn poll(state: &mut RendererState) {
    let mut finished = Vec::new();
    state
        .usenet
        .tests
        .retain(|(id, receiver)| match receiver.try_recv() {
            Ok(outcome) => {
                finished.push((id.clone(), outcome));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
    if finished.is_empty() {
        return;
    }
    for (id, outcome) in finished {
        let status = match outcome {
            Ok(()) => ("settings.usenet.connected", false),
            Err(usenet::Fault::Unreachable) => ("settings.usenet.unreachable", true),
            Err(usenet::Fault::Tls) => ("settings.usenet.tls_failed", true),
            Err(usenet::Fault::Login) => ("settings.usenet.login_failed", true),
            Err(usenet::Fault::Refused) => ("settings.usenet.refused", true),
        };
        state.usenet.status.insert(id, status);
    }
    refresh(state);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn poll(_state: &mut RendererState) {}
