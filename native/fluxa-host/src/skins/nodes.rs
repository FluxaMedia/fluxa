use super::*;

pub(crate) fn remember(frame: SkinFrame) -> HomeLayout {
    if let Ok(mut slot) = TARGETS.lock() {
        *slot = frame.targets;
        slot.sort_by_key(|(id, _)| *id);
    }
    frame.layout
}

pub(crate) fn remember_more(frame: SkinFrame) -> HomeLayout {
    if let Ok(mut slot) = TARGETS.lock() {
        slot.extend(frame.targets);
        slot.sort_by_key(|(id, _)| *id);
    }
    frame.layout
}

fn find(targets: &[(u64, SkinTarget)], node: u64) -> Option<&SkinTarget> {
    let at = targets.partition_point(|(id, _)| *id < node);
    targets
        .get(at)
        .filter(|(id, _)| *id == node)
        .map(|(_, target)| target)
}

pub(crate) fn skin_action(node: u64) -> Option<fluxa_skin::ResolvedAction> {
    let targets = TARGETS.lock().ok()?;
    match find(&targets, node)? {
        SkinTarget::Action(action) => Some((**action).clone()),
        SkinTarget::Field(..) | SkinTarget::Control => None,
    }
}

pub(crate) fn action_for_node(node: u64) -> Option<NativeAction> {
    let targets = TARGETS.lock().ok()?;
    let target = find(&targets, node)?;
    match target {
        SkinTarget::Action(action) => native_action(action),
        SkinTarget::Field(..) | SkinTarget::Control => None,
    }
}

pub(crate) enum Local {
    SearchPick(usize),
    SearchDismiss,
    TvKey(String, String),
    Choose(String, String),
    CalendarDay(u32),
    CalendarMonth(i32),
    Downloads(String, String),
    Detail(String, usize),
    Profiles(String, usize),
    Player(String),
    PlayerRow(usize),
    Update(String),
    Window(String),
    Modal(String, usize),
    Folder(String, usize),
    Guide(u64),
    Welcome(String),
    Watch(String, usize),
    Skins(String, String, String),
    Script(String, String, Value),
    Page(String),
    Node(u64, String),
    MenuPick(usize),
    CardMenu,
    SettingMenu(String),
    FilterMenu(String, String, Vec<(String, String)>),
    MenuDismiss,
}

pub(crate) fn local_for_node(node: u64) -> Option<Local> {
    let targets = TARGETS.lock().ok()?;
    let target = find(&targets, node)?;
    let SkinTarget::Action(action) = target else {
        return None;
    };
    local(action)
}

pub(crate) fn menu_dismissers() -> Vec<u64> {
    let Ok(targets) = TARGETS.lock() else {
        return Vec::new();
    };
    targets
        .iter()
        .filter(|(_, target)| matches!(target, SkinTarget::Action(action) if action.name == "menu_dismiss"))
        .map(|(id, _)| *id)
        .collect()
}

pub(crate) fn submit_for_node(node: u64) -> Option<Local> {
    let targets = TARGETS.lock().ok()?;
    match find(&targets, node)? {
        SkinTarget::Field(_, submit) => local(submit.as_ref()?),
        SkinTarget::Action(_) | SkinTarget::Control => None,
    }
}

fn local(action: &fluxa_skin::ResolvedAction) -> Option<Local> {
    if let Some(rest) = action.name.strip_prefix("ext.")
        && let Some((id, method)) = rest.split_once('.')
    {
        return Some(Local::Script(
            id.to_owned(),
            method.to_owned(),
            json!(action.args),
        ));
    }
    match action.name.as_str() {
        "ext_setting" => Some(Local::Script(
            text(action, "id")?,
            "setting".to_owned(),
            json!({"key": text(action, "key")?, "value": action.args.get("value")?}),
        )),
        "ext_tracker" => Some(Local::Script(
            text(action, "id")?,
            format!("tracker.{}", text(action, "op")?),
            json!({}),
        )),
        "page" => Some(Local::Page(text(action, "name")?)),
        "navigate" if text(action, "screen").as_deref() == Some("downloads") => {
            Some(Local::Node(fluxa_ui::NODE_SIDEBAR_DOWNLOADS, String::new()))
        }
        "navigate" if text(action, "screen").as_deref() == Some("library") => {
            Some(Local::Node(fluxa_ui::NODE_LIBRARY, String::new()))
        }
        "node" => Some(Local::Node(
            text(action, "id")?.parse().ok()?,
            text(action, "fill").unwrap_or_default(),
        )),
        "menu_pick" => Some(Local::MenuPick(text(action, "index")?.parse().ok()?)),
        "menu_dismiss" => Some(Local::MenuDismiss),
        "card_menu" => Some(Local::CardMenu),
        "setting_menu" => Some(Local::SettingMenu(text(action, "key")?)),
        "filter_menu" => {
            let options = action
                .args
                .get("options")?
                .as_array()?
                .iter()
                .filter_map(|option| {
                    Some((
                        option.get("value")?.as_str()?.to_owned(),
                        option.get("label")?.as_str()?.to_owned(),
                    ))
                })
                .collect();
            Some(Local::FilterMenu(
                text(action, "key")?,
                text(action, "value")?,
                options,
            ))
        }
        "choose" => Some(Local::Choose(text(action, "key")?, text(action, "value")?)),
        "calendar_day" => Some(Local::CalendarDay(text(action, "day")?.parse().ok()?)),
        "calendar_month" => Some(Local::CalendarMonth(text(action, "delta")?.parse().ok()?)),
        "downloads" => Some(Local::Downloads(text(action, "op")?, text(action, "id")?)),
        "folder" => Some(Local::Folder(
            text(action, "op")?,
            text(action, "index")
                .and_then(|index| index.parse().ok())
                .unwrap_or(0),
        )),
        "welcome" => Some(Local::Welcome(text(action, "op")?)),
        "watch" => Some(Local::Watch(
            text(action, "op")?,
            text(action, "index")
                .and_then(|index| index.parse().ok())
                .unwrap_or(0),
        )),
        "skins" => Some(Local::Skins(
            text(action, "op")?,
            text(action, "id").unwrap_or_default(),
            text(action, "value").unwrap_or_default(),
        )),
        "search_pick" => Some(Local::SearchPick(text(action, "index")?.parse().ok()?)),
        "search_dismiss" => Some(Local::SearchDismiss),
        "tv_key" => Some(Local::TvKey(
            text(action, "op")?,
            text(action, "value").unwrap_or_default(),
        )),
        "guide" => Some(Local::Guide(text(action, "node")?.parse().ok()?)),
        "player" => Some(Local::Player(text(action, "op")?)),
        "update" => Some(Local::Update(text(action, "op")?)),
        "window" => Some(Local::Window(text(action, "op")?)),
        "modal" => Some(Local::Modal(
            text(action, "op")?,
            text(action, "index")
                .and_then(|index| index.parse().ok())
                .unwrap_or(0),
        )),
        "player_row" => Some(Local::PlayerRow(text(action, "index")?.parse().ok()?)),
        "profiles" => Some(Local::Profiles(
            text(action, "op")?,
            text(action, "index")
                .and_then(|index| index.parse().ok())
                .unwrap_or(0),
        )),
        "detail" => Some(Local::Detail(
            text(action, "op")?,
            text(action, "index")
                .and_then(|index| index.parse().ok())
                .unwrap_or(0),
        )),
        _ => None,
    }
}

pub(crate) fn fill_for_node(node: u64) -> Vec<(u64, String)> {
    let Some(Local::Node(_, fill)) = local_for_node(node) else {
        return Vec::new();
    };
    fill.split(';')
        .filter_map(|pair| {
            let (target, field) = pair.split_once('=')?;
            Some((target.parse().ok()?, field_value(field).unwrap_or_default()))
        })
        .collect()
}

pub(crate) fn canonical(node: u64) -> u64 {
    detail_node(node).unwrap_or(node)
}

pub(crate) fn detail_node(node: u64) -> Option<u64> {
    use fluxa_ui::*;
    let local = local_for_node(node)?;
    if let Local::Profiles(op, index) = &local {
        let index = *index as u64;
        return match op.as_str() {
            "select" | "edit" | "add" => Some(NODE_PROFILES_CELL_BASE + index),
            "manage" => Some(NODE_PROFILES_MANAGE),
            "gear" => Some(NODE_PROFILES_GEAR),
            _ => None,
        };
    }
    if let Local::Guide(node) | Local::Node(node, _) = &local {
        return Some(*node);
    }
    if let Local::Folder(op, index) = &local {
        return match op.as_str() {
            "back" => Some(NODE_FOLDER_BACK),
            "tab" => Some(NODE_FOLDER_TAB_BASE + *index as u64),
            _ => None,
        };
    }
    if let Local::Update(op) = &local {
        return match op.as_str() {
            "later" => Some(NODE_UPDATE_LATER),
            "download" => Some(NODE_UPDATE_DOWNLOAD),
            "install" => Some(NODE_UPDATE_INSTALL),
            "now" => Some(fluxa_ui::NODE_UPDATE_OPEN),
            "close" => Some(fluxa_ui::NODE_WHATS_NEW_CLOSE),
            "changelog" => Some(fluxa_ui::NODE_WHATS_NEW_LOG),
            _ => None,
        };
    }
    if let Local::Window(op) = &local {
        return (op == "fullscreen").then_some(NODE_WINDOW_FULLSCREEN);
    }
    if let Local::PlayerRow(index) = &local {
        return Some(NODE_PLAYER_PANEL_ROW_BASE + *index as u64);
    }
    if let Local::Player(op) = &local {
        return Some(match op.as_str() {
            "close" => NODE_PLAYER_CLOSE,
            "toggle" => NODE_PLAYER_TOGGLE,
            "lock" => NODE_PLAYER_LOCK,
            "rewind" => NODE_PLAYER_REWIND,
            "forward" => NODE_PLAYER_FORWARD,
            "seek" => NODE_PLAYER_SEEK,
            "mute" => NODE_PLAYER_MUTE,
            "volume" => NODE_PLAYER_VOLUME,
            "fullscreen" => NODE_PLAYER_FULLSCREEN,
            "previous" => NODE_PLAYER_PREVIOUS,
            "next" => NODE_PLAYER_NEXT,
            "tracks" => NODE_PLAYER_TRACKS,
            "speed" => NODE_PLAYER_SPEED,
            "episodes" => NODE_PLAYER_EPISODES,
            "settings" => NODE_PLAYER_SETTINGS,
            "info" => NODE_PLAYER_INFO,
            "cast" => NODE_PLAYER_CAST,
            "change_source" => NODE_PLAYER_CHANGE_SOURCE,
            "external" => NODE_PLAYER_EXTERNAL,
            "watch" => NODE_PLAYER_WATCH,
            "minimize" => NODE_PLAYER_MINIMIZE,
            "show" => NODE_PLAYER_CONTROLS,
            "hide" => NODE_PLAYER_HIDE_CONTROLS,
            "panel_close" => NODE_PLAYER_PANEL_CLOSE,
            "panel_dismiss" => NODE_PLAYER_PANEL_DISMISS,
            "expand" => NODE_PLAYER_EXPAND,
            "skip" => NODE_PLAYER_SKIP,
            "next_play" => NODE_PLAYER_NEXT_PLAY,
            "next_dismiss" => NODE_PLAYER_NEXT_DISMISS,
            _ => return None,
        });
    }
    let Local::Detail(op, index) = local else {
        return None;
    };
    let index = index as u64;
    Some(match op.as_str() {
        "back" => NODE_DETAIL_BACK,
        "play" => NODE_DETAIL_PLAY,
        "watchlist" => NODE_DETAIL_WATCHLIST,
        "completed" => NODE_DETAIL_COMPLETED,
        "dropped" => NODE_DETAIL_DROPPED,
        "favorite" => NODE_DETAIL_FAVORITE,
        "shuffle" => NODE_DETAIL_SHUFFLE,
        "episode" => NODE_DETAIL_EPISODE_BASE + index,
        "cast" => NODE_DETAIL_CAST_BASE + index,
        "trailer" => NODE_DETAIL_TRAILER_BASE + index,
        "rating" => NODE_DETAIL_RATING_BASE + index,
        _ => return None,
    })
}

pub(crate) fn item_for_node(node: u64) -> Option<String> {
    let targets = TARGETS.lock().ok()?;
    let target = find(&targets, node)?;
    match target {
        SkinTarget::Action(action)
            if matches!(
                action.name.as_str(),
                "open_detail" | "play" | "resume" | "card_menu"
            ) =>
        {
            text(action, "id")
        }
        _ => None,
    }
}

pub(crate) fn home_card_position(node: u64) -> Option<crate::controls::home_focus::Position> {
    let targets = TARGETS.lock().ok()?;
    let target = find(&targets, node)?;
    home_card_target(target)
}

pub(crate) fn home_card_node(
    position: crate::controls::home_focus::Position,
    item: &str,
) -> Option<u64> {
    let targets = TARGETS.lock().ok()?;
    targets.iter().find_map(|(id, target)| {
        let SkinTarget::Action(action) = target else {
            return None;
        };
        (action.args.get("id").and_then(Value::as_str) == Some(item)
            && home_card_target(target) == Some(position))
        .then_some(*id)
    })
}

fn home_card_target(target: &SkinTarget) -> Option<crate::controls::home_focus::Position> {
    let SkinTarget::Action(action) = target else {
        return None;
    };
    let number = |key| match action.args.get(key)? {
        Value::String(value) => value.parse().ok(),
        Value::Number(value) => usize::try_from(value.as_u64()?).ok(),
        _ => None,
    };
    Some(crate::controls::home_focus::Position {
        row: number("homeRow")?,
        column: number("homeColumn")?,
    })
}

pub(crate) fn field_name(node: u64) -> Option<String> {
    let targets = TARGETS.lock().ok()?;
    let from = targets.partition_point(|(id, _)| *id < node);
    targets[from..]
        .iter()
        .take_while(|(id, _)| *id == node)
        .find_map(|(_, target)| match target {
            SkinTarget::Field(name, _) => Some(name.clone()),
            _ => None,
        })
}

pub(crate) fn field_value(name: &str) -> Option<String> {
    let fields = FIELDS.lock().ok()?;
    fields.values.get(name).cloned()
}

pub(crate) fn is_field(node: u64) -> bool {
    field_name(node).is_some()
}

pub(crate) fn field_text(node: u64) -> Option<String> {
    let name = field_name(node)?;
    let fields = FIELDS.lock().ok()?;
    Some(fields.values.get(&name).cloned().unwrap_or_default())
}

pub(crate) fn set_field(name: &str, value: String) {
    if let Ok(mut fields) = FIELDS.lock() {
        fields.edit().insert(name.to_owned(), value);
    }
}

pub(crate) fn take_field(name: &str) -> String {
    FIELDS
        .lock()
        .ok()
        .and_then(|mut fields| fields.edit().remove(name))
        .unwrap_or_default()
}

pub(crate) fn edit_field(node: u64, edit: impl FnOnce(&mut String)) -> bool {
    touch();
    let Some(name) = field_name(node) else {
        return false;
    };
    let Ok(mut fields) = FIELDS.lock() else {
        return false;
    };
    let value = fields.edit().entry(name.clone()).or_default();
    edit(value);
    if name == "customCss" {
        let css = value.clone();
        drop(fields);
        if let Some(path) = custom_css_path() {
            let _ = std::fs::write(path, &css);
        }
        apply_custom_css(css);
    } else if name.starts_with(super::editor::FIELD) {
        let typed = value.clone();
        drop(fields);
        super::editor::typed(&name, &typed);
    }
    true
}

pub(super) fn text(action: &ResolvedAction, key: &str) -> Option<String> {
    match action.args.get(key)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
