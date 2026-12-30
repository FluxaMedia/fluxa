use super::addons::{Card, note_json};
use super::*;

pub const USENET_INPUTS: [u64; 7] = [
    NODE_SETTINGS_USENET_HOST,
    NODE_SETTINGS_USENET_PORT,
    NODE_SETTINGS_USENET_USERNAME,
    NODE_SETTINGS_USENET_PASSWORD,
    NODE_SETTINGS_USENET_CONNECTIONS,
    NODE_SETTINGS_USENET_INDEXER_URL,
    NODE_SETTINGS_USENET_INDEXER_KEY,
];

const PROVIDER_FIELDS: usize = 5;

const FIELDS: [(&str, &str, &str); 7] = [
    ("usenetHost", "settings.usenet.host", "url"),
    ("usenetPort", "settings.usenet.port", "text"),
    ("usenetUsername", "settings.usenet.username", "text"),
    ("usenetPassword", "settings.usenet.password", "password"),
    ("usenetConnections", "settings.usenet.connections", "text"),
    ("usenetIndexerUrl", "settings.usenet.indexer_url", "url"),
    ("usenetIndexerKey", "settings.usenet.api_key", "password"),
];

#[derive(Clone, Debug, Default)]
pub struct UsenetProviderRow {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    pub connections: usize,
    pub status: Option<&'static str>,
    pub failed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UsenetIndexerRow {
    pub name: String,
    pub url: String,
    pub status: Option<&'static str>,
    pub failed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UsenetModel {
    pub providers: Vec<UsenetProviderRow>,
    pub indexers: Vec<UsenetIndexerRow>,
    pub fields: [String; 7],
    pub plain: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsenetProviderAction {
    Test,
    Raise,
    Remove,
}

fn indexer_node(index: usize, remove: bool) -> u64 {
    NODE_SETTINGS_USENET_INDEXER_BASE + index as u64 * 2 + u64::from(remove)
}

pub fn usenet_indexer_action(node: u64) -> Option<(usize, bool)> {
    let offset = node.checked_sub(NODE_SETTINGS_USENET_INDEXER_BASE)?;
    let index = (offset / 2) as usize;
    (index < USENET_INDEXER_LIMIT).then_some((index, offset % 2 == 1))
}

fn indexer_card<'a>(row: &'a UsenetIndexerRow, index: usize, language: &str) -> Card<'a> {
    let status = row.status.map(|key| localized(key, language));
    Card {
        title: &row.name,
        warning: status.clone().filter(|_| row.failed),
        version: None,
        subtitle: &row.url,
        description: None,
        logo: None,
        icon: Some("Search"),
        chips: status.filter(|_| !row.failed).into_iter().collect(),
        toggle: None,
        group: None,
        leading: Vec::new(),
        builtin: None,
        trailing: vec![
            (indexer_node(index, false), "Refresh", true),
            (indexer_node(index, true), "Delete", true),
        ],
    }
}

fn field_rows(
    usenet: &UsenetModel,
    range: std::ops::Range<usize>,
    language: &str,
) -> Vec<serde_json::Value> {
    range
        .map(|index| {
            let (key, label, kind) = FIELDS[index];
            serde_json::json!({
                "kind": "field",
                "title": localized(label, language),
                "key": key,
                "value": usenet.fields[index],
                "placeholder": localized(label, language),
                "inputKind": kind,
            })
        })
        .collect()
}

fn add_button(
    node: u64,
    label: &str,
    range: std::ops::Range<usize>,
    language: &str,
) -> serde_json::Value {
    serde_json::json!({
        "kind": "button",
        "button": localized(label, language),
        "node": node.to_string(),
        "fill": range
            .map(|index| format!("{}={}", USENET_INPUTS[index], FIELDS[index].0))
            .collect::<Vec<_>>()
            .join(";"),
    })
}

fn provider_node(index: usize, action: UsenetProviderAction) -> u64 {
    NODE_SETTINGS_USENET_PROVIDER_BASE + index as u64 * 4 + action as u64
}

pub fn usenet_provider_action(node: u64) -> Option<(usize, UsenetProviderAction)> {
    let offset = node.checked_sub(NODE_SETTINGS_USENET_PROVIDER_BASE)?;
    let action = match offset % 4 {
        0 => UsenetProviderAction::Test,
        1 => UsenetProviderAction::Raise,
        2 => UsenetProviderAction::Remove,
        _ => return None,
    };
    let index = (offset / 4) as usize;
    (index < USENET_PROVIDER_LIMIT).then_some((index, action))
}

pub fn usenet_input(node: u64) -> Option<usize> {
    USENET_INPUTS.iter().position(|input| *input == node)
}

pub fn usenet_field_key(index: usize) -> &'static str {
    FIELDS[index].0
}

pub fn usenet_field_label(index: usize) -> &'static str {
    FIELDS[index].1
}

fn card<'a>(row: &'a UsenetProviderRow, index: usize, language: &str) -> Card<'a> {
    let mut chips = vec![
        format!(
            "{} {}",
            localized("settings.usenet.port", language),
            row.port
        ),
        localized("settings.usenet.connections_count", language)
            .replace("%s", &row.connections.to_string()),
        localized(
            if row.tls {
                "settings.usenet.tls"
            } else {
                "settings.usenet.plain"
            },
            language,
        ),
    ];
    let status = row.status.map(|key| localized(key, language));
    if !row.failed {
        chips.extend(status.clone());
    }
    Card {
        title: &row.host,
        warning: status.filter(|_| row.failed),
        version: None,
        subtitle: &row.username,
        description: None,
        logo: None,
        icon: Some("Server"),
        chips,
        toggle: None,
        group: None,
        leading: Vec::new(),
        builtin: None,
        trailing: vec![
            (
                provider_node(index, UsenetProviderAction::Test),
                "Refresh",
                true,
            ),
            (
                provider_node(index, UsenetProviderAction::Raise),
                "ChevronUp",
                index > 0,
            ),
            (
                provider_node(index, UsenetProviderAction::Remove),
                "Delete",
                true,
            ),
        ],
    }
}

pub(super) fn usenet_blocks(settings: &SettingsModel, language: &str) -> Vec<serde_json::Value> {
    let usenet = &settings.usenet;
    let mut form = field_rows(usenet, 0..PROVIDER_FIELDS, language);
    let security = [
        (
            NODE_SETTINGS_USENET_TLS,
            "settings.usenet.tls",
            !usenet.plain,
        ),
        (
            NODE_SETTINGS_USENET_PLAIN,
            "settings.usenet.plain",
            usenet.plain,
        ),
    ];
    form.push(serde_json::json!({
        "kind": "tabs",
        "items": security
            .iter()
            .map(|(node, label, selected)| serde_json::json!({
                "label": localized(label, language),
                "node": node.to_string(),
                "selected": selected,
            }))
            .collect::<Vec<_>>(),
    }));
    form.push(add_button(
        NODE_SETTINGS_USENET_ADD,
        "settings.usenet.add_provider",
        0..PROVIDER_FIELDS,
        language,
    ));
    let mut cards: Vec<serde_json::Value> = usenet
        .providers
        .iter()
        .enumerate()
        .map(|(index, row)| card(row, index, language).json())
        .collect();
    if cards.is_empty() {
        cards.push(note_json(
            localized("settings.usenet.empty", language),
            false,
        ));
    }
    let mut indexer_form = field_rows(usenet, PROVIDER_FIELDS..FIELDS.len(), language);
    indexer_form.push(add_button(
        NODE_SETTINGS_USENET_INDEXER_ADD,
        "settings.usenet.add_indexer",
        PROVIDER_FIELDS..FIELDS.len(),
        language,
    ));
    let mut indexers: Vec<serde_json::Value> = usenet
        .indexers
        .iter()
        .enumerate()
        .map(|(index, row)| indexer_card(row, index, language).json())
        .collect();
    if indexers.is_empty() {
        indexers.push(note_json(
            localized("settings.usenet.no_indexers", language),
            false,
        ));
    }
    vec![
        serde_json::json!({"heading": localized("settings.usenet.add_provider", language), "rows": form}),
        serde_json::json!({
            "heading": localized("settings.usenet.providers", language),
            "rows": cards,
        }),
        serde_json::json!({"heading": localized("settings.usenet.add_indexer", language), "rows": indexer_form}),
        serde_json::json!({
            "heading": localized("settings.usenet.indexers", language),
            "rows": indexers,
        }),
    ]
}
