use fluxa_core::{poster_ratings as logos, poster_sashes as sashes};
use fluxa_ui::{
    NODE_SETTINGS_LOGO_BASE, NODE_SETTINGS_LOGO_DOWN_BASE, NODE_SETTINGS_LOGO_UP_BASE,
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
    let rows: Vec<_> = logos::rows(&state.settings.values);
    if state.settings.logo_order != rows {
        state.settings.logo_order = rows;
    }
    if state.route == Route::Settings {
        sync_style_code(state);
    }
}

fn sync_style_code(state: &mut RendererState) {
    let Some(mut values) = state.settings.values.as_object().cloned() else {
        return;
    };
    let settings = &state.settings.values;
    for sash in sashes::SASHES {
        if let Some(key) = sashes::toggle_key(sash) {
            values.insert(key.to_owned(), sashes::enabled(settings, sash).into());
        }
    }
    for (source, on) in logos::rows(settings) {
        if let Some(key) = logos::toggle_key(source) {
            values.insert(key.to_owned(), on.into());
        }
    }
    let order: Vec<_> = logos::rows(settings).into_iter().map(|row| row.0).collect();
    values.insert(logos::ORDER_KEY.to_owned(), order.join(",").into());
    values.insert(
        sashes::ORDER_KEY.to_owned(),
        sashes::order(settings).join(",").into(),
    );
    let code = fluxa_ui::setup_export(fluxa_ui::STYLE_CODE, &Value::Object(values));
    if state.settings.style_code == code {
        return;
    }
    if let Some(index) = fluxa_ui::poster_field(fluxa_ui::NODE_SETTINGS_POSTER_STYLE) {
        state.settings.poster_fields[index].clone_from(&code);
    }
    state.settings.style_code = code;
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
    } else if let Some(source) = logo_at(NODE_SETTINGS_LOGO_BASE, node) {
        let Some(key) = logos::toggle_key(source) else {
            return true;
        };
        let on = logos::enabled(&state.settings.values, source);
        crate::menus::stream_badges::set_setting(state, key, json!(!on));
    } else if let Some(source) = logo_at(NODE_SETTINGS_LOGO_UP_BASE, node) {
        move_logo(state, source, -1);
    } else if let Some(source) = logo_at(NODE_SETTINGS_LOGO_DOWN_BASE, node) {
        move_logo(state, source, 1);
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

fn logo_at(base: u64, node: u64) -> Option<&'static str> {
    let index = usize::try_from(node.checked_sub(base)?).ok()?;
    fluxa_ui::RATING_LOGOS.get(index).copied()
}

fn move_logo(state: &mut RendererState, source: &str, delta: isize) {
    if let Some(order) = logos::moved(&state.settings.values, source, delta) {
        crate::menus::stream_badges::set_setting(state, logos::ORDER_KEY, Value::String(order));
    }
}
