use fluxa_core::poster_sashes as sashes;
use fluxa_ui::{
    NODE_SETTINGS_SASH_BASE, NODE_SETTINGS_SASH_DOWN_BASE, NODE_SETTINGS_SASH_UP_BASE, SashRow,
    SashType,
};
use serde_json::{Value, json};

use crate::*;

pub(crate) fn sync_settings(state: &mut RendererState) {
    let rows: Vec<_> = sashes::rows(&state.settings.values)
        .into_iter()
        .filter_map(|(key, enabled)| {
            Some(SashRow {
                sash: SashType::from_key(key)?,
                enabled,
            })
        })
        .collect();
    if state.settings.sash_order != rows {
        state.settings.sash_order = rows;
    }
}

fn sash_at(base: u64, node: u64) -> Option<&'static str> {
    let index = usize::try_from(node.checked_sub(base)?).ok()?;
    SashType::ALL.get(index).map(|sash| sash.key())
}

pub(crate) fn activate_node(state: &mut RendererState, node: u64) -> bool {
    if let Some(sash) = sash_at(NODE_SETTINGS_SASH_BASE, node) {
        let Some(key) = sashes::toggle_key(sash) else {
            return true;
        };
        let on = sashes::enabled(&state.settings.values, sash);
        crate::menus::stream_badges::set_setting(state, key, json!(!on));
    } else if let Some(sash) = sash_at(NODE_SETTINGS_SASH_UP_BASE, node) {
        move_sash(state, sash, -1);
    } else if let Some(sash) = sash_at(NODE_SETTINGS_SASH_DOWN_BASE, node) {
        move_sash(state, sash, 1);
    } else {
        return false;
    }
    sync_settings(state);
    true
}

fn move_sash(state: &mut RendererState, sash: &str, delta: isize) {
    if let Some(order) = sashes::moved(&state.settings.values, sash, delta) {
        crate::menus::stream_badges::set_setting(state, sashes::ORDER_KEY, Value::String(order));
    }
}
