use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputKind {
    #[default]
    Text,
    Search,
    Password,
    Url,
    Number {
        secret: bool,
    },
    Multiline,
}

impl InputKind {
    pub fn secret(self) -> bool {
        matches!(self, Self::Password | Self::Number { secret: true })
    }
}

pub fn input_kind(node: u64) -> InputKind {
    if let Some(kind) = crate::skin::field_kind(node) {
        return kind;
    }
    match node {
        crate::NODE_LIBRARY_SEARCH | crate::NODE_DISCOVER_SEARCH | crate::NODE_SETTINGS_SEARCH => {
            InputKind::Search
        }
        crate::NODE_SETTINGS_SERVER_PASSWORD
        | crate::NODE_SETTINGS_USENET_PASSWORD
        | crate::NODE_SETTINGS_USENET_INDEXER_KEY => InputKind::Password,
        crate::NODE_SETTINGS_ADDON_URL
        | crate::NODE_SETTINGS_PLUGIN_URL
        | crate::NODE_SETTINGS_STREAMKIT_ADDON_URL
        | crate::NODE_SETTINGS_SERVER_ADDRESS
        | crate::NODE_SETTINGS_USENET_HOST
        | crate::NODE_SETTINGS_USENET_INDEXER_URL
        | crate::NODE_SETTINGS_POSTER_URL => InputKind::Url,
        crate::NODE_REPORT_BODY => InputKind::Multiline,
        _ => InputKind::Text,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FocusedField {
    pub id: u64,
    pub mounted_node: Option<u64>,
    pub kind: InputKind,
    pub size: f32,
    pub rect: Rect,
    pub text: String,
    pub hint: String,
    pub selection: [usize; 2],
    pub composing: Option<[usize; 2]>,
    pub toolbar: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingField {
    pub id: u64,
    pub text: String,
    pub selection: [usize; 2],
    pub composing: Option<[usize; 2]>,
}

const CARET_FOCUS: &str = "fluxa-input-caret";
const CARET_RECT: &str = "fluxa-caret-rect";
const FOCUSED_FIELD: &str = "fluxa-focused-field";
const PENDING_TEXT: &str = "fluxa-pending-field-text";

pub fn set_pending_field(context: &crate::gfx::Context, pending: Option<PendingField>) {
    context.data_mut(|data| {
        data.remove::<PendingField>(Id::new(PENDING_TEXT));
        if let Some(pending) = pending {
            data.insert_temp(Id::new(PENDING_TEXT), pending);
        }
    });
}

const CARET_BLINK_MILLIS: u128 = 530;

fn wall_millis(age: std::time::Duration) -> u128 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.saturating_sub(age).as_millis())
}

pub fn caret_flip_after(drawn_ago: std::time::Duration) -> std::time::Duration {
    let into = wall_millis(drawn_ago) % CARET_BLINK_MILLIS;
    std::time::Duration::from_millis((CARET_BLINK_MILLIS - into) as u64 + 1)
}

pub fn set_input_caret(context: &crate::gfx::Context, rect: Option<Rect>) {
    context.data_mut(|data| {
        data.insert_temp(Id::new(CARET_FOCUS), rect);
        data.remove::<Rect>(Id::new(CARET_RECT));
        data.remove::<FocusedField>(Id::new(FOCUSED_FIELD));
    });
    super::input_touch::clear_grips(context);
}

pub fn caret_rect(context: &crate::gfx::Context) -> Option<Rect> {
    context.data(|data| data.get_temp::<Rect>(Id::new(CARET_RECT)))
}

pub fn focused_field(context: &crate::gfx::Context) -> Option<FocusedField> {
    context.data(|data| data.get_temp::<FocusedField>(Id::new(FOCUSED_FIELD)))
}

const KEYBOARD_INSET: &str = "fluxa-keyboard-inset";

pub fn set_keyboard_inset(context: &crate::gfx::Context, inset: f32) {
    context.data_mut(|data| data.insert_temp(Id::new(KEYBOARD_INSET), inset));
}

pub fn keyboard_inset(context: &crate::gfx::Context) -> f32 {
    context.data(|data| data.get_temp::<f32>(Id::new(KEYBOARD_INSET)).unwrap_or(0.0))
}

const REQUESTED_FIELD: &str = "fluxa-requested-field";

pub fn request_field_focus(context: &crate::gfx::Context, field: &str) {
    context.data_mut(|data| data.insert_temp(Id::new(REQUESTED_FIELD), field.to_owned()));
    context.request_repaint();
}
