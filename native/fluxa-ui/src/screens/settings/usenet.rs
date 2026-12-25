use super::addons::{Card, note_json};
use super::*;

pub const USENET_INPUTS: [u64; 5] = [
    NODE_SETTINGS_USENET_HOST,
    NODE_SETTINGS_USENET_PORT,
    NODE_SETTINGS_USENET_USERNAME,
    NODE_SETTINGS_USENET_PASSWORD,
    NODE_SETTINGS_USENET_CONNECTIONS,
];

const FIELDS: [(&str, &str, &str); 5] = [
    ("usenetHost", "settings.usenet.host", "url"),
    ("usenetPort", "settings.usenet.port", "text"),
    ("usenetUsername", "settings.usenet.username", "text"),
    ("usenetPassword", "settings.usenet.password", "password"),
    ("usenetConnections", "settings.usenet.connections", "text"),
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
pub struct UsenetModel {
    pub providers: Vec<UsenetProviderRow>,
    pub fields: [String; 5],
    pub plain: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsenetProviderAction {
    Test,
    Raise,
    Remove,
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
    let mut form: Vec<serde_json::Value> = FIELDS
        .iter()
        .enumerate()
        .map(|(index, (key, label, kind))| {
            serde_json::json!({
                "kind": "field",
                "title": localized(label, language),
                "key": key,
                "value": usenet.fields[index],
                "placeholder": localized(label, language),
                "inputKind": kind,
            })
        })
        .collect();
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
    form.push(serde_json::json!({
        "kind": "button",
        "button": localized("settings.usenet.add_provider", language),
        "node": NODE_SETTINGS_USENET_ADD.to_string(),
        "fill": USENET_INPUTS
            .iter()
            .zip(FIELDS)
            .map(|(node, (key, _, _))| format!("{node}={key}"))
            .collect::<Vec<_>>()
            .join(";"),
    }));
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
    vec![
        serde_json::json!({"heading": localized("settings.usenet.add_provider", language), "rows": form}),
        serde_json::json!({
            "heading": localized("settings.usenet.providers", language),
            "rows": cards,
        }),
    ]
}
