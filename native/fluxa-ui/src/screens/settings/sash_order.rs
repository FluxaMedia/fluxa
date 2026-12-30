use super::collections::{Group, Line};
use super::*;

pub(super) fn groups(settings: &SettingsModel, language: &str) -> Vec<Group> {
    let count = settings.sash_order.len();
    let mut lines = vec![Line::Note(localized("settings.sash_order_hint", language))];
    for (index, row) in settings.sash_order.iter().enumerate() {
        let sash = row.sash as u64;
        lines.push(Line::Section {
            label: localized(&row.sash.title_key(), language),
            node: NODE_SETTINGS_SASH_BASE + sash,
            on: Some(row.enabled),
            up: (index > 0).then_some(NODE_SETTINGS_SASH_UP_BASE + sash),
            down: (index + 1 < count).then_some(NODE_SETTINGS_SASH_DOWN_BASE + sash),
        });
    }
    vec![
        Group {
            title: localized("settings.logo_order", language),
            lines: logo_lines(settings, language),
        },
        Group {
            title: localized("settings.sash_order", language),
            lines,
        },
    ]
}

fn logo_lines(settings: &SettingsModel, language: &str) -> Vec<Line> {
    let count = settings.logo_order.len();
    let mut lines = vec![Line::Note(localized("settings.logo_order_hint", language))];
    for (index, (source, enabled)) in settings.logo_order.iter().enumerate() {
        let Some(id) = crate::RATING_LOGOS.iter().position(|known| known == source) else {
            continue;
        };
        let id = id as u64;
        lines.push(Line::Section {
            label: localized(&format!("settings.logo.{source}"), language),
            node: NODE_SETTINGS_LOGO_BASE + id,
            on: Some(*enabled),
            up: (index > 0).then_some(NODE_SETTINGS_LOGO_UP_BASE + id),
            down: (index + 1 < count).then_some(NODE_SETTINGS_LOGO_DOWN_BASE + id),
        });
    }
    lines
}
