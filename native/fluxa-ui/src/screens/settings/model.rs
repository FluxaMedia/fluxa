use super::*;

pub const APP_ICON_KEY: &str = "appIcon";

#[derive(Clone, Debug, Default)]
pub struct SettingsModel {
    pub values: crate::Memo<serde_json::Value>,
    pub last_write_error: Option<String>,
    pub active_section: usize,
    pub profile: serde_json::Value,
    pub addons: Vec<serde_json::Value>,
    pub addon_error: Option<String>,
    pub addon_rejected: bool,
    pub unreachable_addon_hosts: Vec<(String, String)>,
    pub plugins: serde_json::Value,
    pub addon_url: String,
    pub plugin_url: String,
    pub streamkit_addon_url: String,
    pub plugin_config: Option<usize>,
    pub plugin_config_fields: [String; PLUGIN_CONFIG_FIELDS],
    pub poster_fields: PosterValues,
    pub search: String,
    pub section_open: bool,
    pub page_open: bool,
    pub account_auth: Option<AccountPrompt>,
    pub mdblist_lists: Vec<(String, String)>,
    pub tracker_names: Vec<(String, String)>,
    pub media_servers: Vec<serde_json::Value>,
    pub server_fields: [String; 3],
    pub usenet: super::usenet::UsenetModel,
    pub server_kind: usize,
    pub shortcuts: Vec<ShortcutRow>,
    pub gamepad_active: bool,
    pub playback_summary: Vec<crate::StatsSection>,
    pub shortcut_recording: Option<String>,
    pub badge_fields: [String; BADGE_INPUT_COUNT],
    pub badge_outline: bool,
    pub badge_preview: crate::SourceBadge,
    pub badge_packs: Vec<BadgePackRow>,
    pub player_badge_choices: Vec<PlayerBadgeChoice>,
    pub badge_custom: Vec<BadgeCustomRow>,
    pub formatter_rules: Vec<FormatterRow>,
    pub formatter_presets: Vec<FormatterPresetRow>,
    pub layout_preview: Vec<String>,
    pub badge_status: Option<String>,
    pub formatter_status: Option<String>,
    pub collection_fields: [String; COLLECTION_INPUT_COUNT],
    pub collections: Vec<CollectionListRow>,
    pub collection_edit: Option<CollectionEdit>,
    pub collection_status: Option<String>,
    pub update: UpdateView,
    pub speed: SpeedView,
    pub watch_room: Option<String>,
    pub watch_code: String,
    pub report_open: bool,
    pub report_title: String,
    pub report_body: String,
    pub addon_edit: Option<usize>,
    pub addon_edit_name: String,
    pub watch_ticket: crate::WatchTicket,
    pub ambient_catalogs: Vec<AmbientCatalogRow>,
    pub hero_catalogs: Vec<AmbientCatalogRow>,
    pub ambient_minutes: u32,
    pub ambient_limit: usize,
    pub detail_sections: Vec<DetailSectionRow>,
    pub sash_order: Vec<crate::SashRow>,
    pub logo_order: Vec<(&'static str, bool)>,
    pub style_code: String,
}

#[derive(Clone, Copy, Debug)]
pub struct DetailSectionRow {
    pub section: DetailSection,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct AmbientCatalogRow {
    pub name: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CollectionListRow {
    pub title: String,
    pub folders: usize,
}

#[derive(Clone, Debug, Default)]
pub struct CollectionEdit {
    pub view_mode: String,
    pub show_all_tab: bool,
    pub pin_to_top: bool,
    pub focus_glow: bool,
    pub show_on_home: bool,
    pub folders: Vec<CollectionListRow>,
    pub folder: Option<FolderEdit>,
}

#[derive(Clone, Debug, Default)]
pub struct FolderEdit {
    pub shape: String,
    pub hide_title: bool,
    pub provider: String,
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BadgePackRow {
    pub name: String,
    pub count: usize,
    pub active: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlayerBadgeChoice {
    pub name: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BadgeCustomRow {
    pub badge: crate::SourceBadge,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FormatterPresetRow {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FormatterRow {
    pub pattern: String,
    pub replacement: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(String),
    Downloading(u8),
    Ready(String),
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SpeedState {
    #[default]
    Idle,
    Running(f64),
    Done {
        mbps: f64,
        first_byte_ms: u64,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct SpeedView {
    pub internet: SpeedState,
    pub source: SpeedState,
    pub source_title: Option<String>,
    pub source_direct: bool,
    pub need_mbps: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct UpdateView {
    pub supported: bool,
    pub managed: bool,
    pub current: String,
    pub state: UpdateState,
    pub popup: bool,
    pub whats_new: serde_json::Value,
}

#[derive(Clone, Debug, Default)]
pub struct ShortcutRow {
    pub id: String,
    pub player: bool,
    pub label: String,
    pub custom: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AccountPrompt {
    pub provider: String,
    pub code: String,
    pub url: String,
    pub failed: bool,
}

impl SettingsModel {
    pub fn language(&self) -> &str {
        self.values
            .get("language")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("en")
    }
    pub fn value(&self, key: &str) -> Option<&serde_json::Value> {
        self.values
            .get(key)
            .filter(|value| !value.is_null())
            .or_else(|| setting_default(key))
            .or_else(|| crate::widgets::poster_overlay::setting_default(key))
    }

    pub fn apply_form_defaults(&mut self, form_factor: crate::UiFormFactorJson) {
        let variant = match form_factor {
            crate::UiFormFactorJson::Tv => "tvDefault",
            crate::UiFormFactorJson::Mobile => "mobileDefault",
            crate::UiFormFactorJson::Desktop => return,
        };
        let unset = crate::form_defaults(variant)
            .filter(|(key, _)| self.values.get(*key).is_none_or(serde_json::Value::is_null))
            .collect::<Vec<_>>();
        if unset.is_empty() {
            return;
        }
        let mut values = (*self.values).clone();
        for (key, value) in unset {
            values[key] = value.clone();
        }
        self.values = values.into();
    }

    pub fn app_icon(&self) -> Option<&str> {
        self.value(APP_ICON_KEY).and_then(|value| value.as_str())
    }

    pub fn number_value(&self, key: &str) -> Option<f64> {
        self.value(key).and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
    }

    pub fn str_value(&self, key: &str) -> Option<&str> {
        self.value(key).and_then(serde_json::Value::as_str)
    }

    pub fn streamkit_addons(&self) -> &[serde_json::Value] {
        self.value("streamkitAddons")
            .and_then(serde_json::Value::as_array)
            .map_or(&[], |items| {
                &items[..items.len().min(STREAMKIT_ADDON_LIMIT)]
            })
    }

    pub fn streamkit_addon_rejected(&self) -> bool {
        self.addon_rejected
    }

    pub fn bool_value(&self, key: &str) -> bool {
        self.value(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn display_value(&self, row: &SettingsRow) -> String {
        if row.choices().is_empty() {
            if self.bool_value(row.key) {
                "On"
            } else {
                "Off"
            }
            .to_owned()
        } else {
            self.value(row.key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or(row.choices()[0])
                .replace('_', " ")
        }
    }

    pub fn next_value(&self, row: &SettingsRow) -> serde_json::Value {
        self.next_value_for(row, UiFormFactor::Mobile)
    }

    pub fn next_value_for(
        &self,
        row: &SettingsRow,
        _form_factor: UiFormFactor,
    ) -> serde_json::Value {
        if row.choices().is_empty() {
            serde_json::Value::Bool(!self.bool_value(row.key))
        } else {
            let options = row.choices();
            let current = self.value(row.key).and_then(serde_json::Value::as_str);
            let next = current
                .and_then(|value| options.iter().position(|option| *option == value))
                .map(|index| (index + 1) % options.len())
                .unwrap_or(1 % options.len());
            serde_json::Value::String(options[next].to_owned())
        }
    }
}

pub fn settings_model_from_core_snapshot(snapshot: &impl crate::Root) -> SettingsModel {
    let settings = snapshot.get("settings").unwrap_or(&serde_json::Value::Null);
    let addon_state = snapshot.get("addons").unwrap_or(&serde_json::Value::Null);
    SettingsModel {
        values: settings
            .get("values")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}))
            .into(),
        last_write_error: settings
            .get("lastWriteError")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned),
        active_section: 0,
        section_open: false,
        page_open: false,
        profile: snapshot
            .pointer("/profile/active")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        addons: addon_state
            .get("installed")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default(),
        unreachable_addon_hosts: Vec::new(),
        addon_rejected: addon_state
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str)
            == Some("notStreamAddon"),
        addon_error: addon_state
            .get("error")
            .and_then(|v| v.get("message"))
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned),
        plugins: snapshot
            .get("plugins")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        addon_url: String::new(),
        plugin_url: String::new(),
        streamkit_addon_url: String::new(),
        plugin_config: None,
        plugin_config_fields: Default::default(),
        poster_fields: PosterValues(POSTER_FIELDS.map(|field| {
            if field.kind == FieldKind::Setup {
                return setup_export(
                    field.key,
                    settings
                        .pointer("/values")
                        .unwrap_or(&serde_json::Value::Null),
                );
            }
            settings
                .pointer(&format!("/values/{}", field.key))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })),
        search: String::new(),
        account_auth: None,
        ambient_catalogs: Vec::new(),
        hero_catalogs: Vec::new(),
        ambient_minutes: 5,
        ambient_limit: 3,
        detail_sections: Vec::new(),
        sash_order: Vec::new(),
        logo_order: Vec::new(),
        style_code: String::new(),
        mdblist_lists: Vec::new(),
        tracker_names: Vec::new(),
        media_servers: Vec::new(),
        server_fields: Default::default(),
        usenet: Default::default(),
        server_kind: 0,
        shortcuts: Vec::new(),
        gamepad_active: false,
        playback_summary: Vec::new(),
        shortcut_recording: None,
        badge_fields: Default::default(),
        badge_outline: false,
        badge_preview: Default::default(),
        badge_packs: Vec::new(),
        player_badge_choices: Vec::new(),
        badge_custom: Vec::new(),
        formatter_rules: Vec::new(),
        formatter_presets: Vec::new(),
        layout_preview: Vec::new(),
        badge_status: None,
        formatter_status: None,
        collection_fields: Default::default(),
        collections: Vec::new(),
        collection_edit: None,
        collection_status: None,
        update: UpdateView::default(),
        speed: SpeedView::default(),
        watch_room: None,
        watch_code: String::new(),
        report_open: false,
        report_title: String::new(),
        report_body: String::new(),
        addon_edit: None,
        addon_edit_name: String::new(),
        watch_ticket: Default::default(),
    }
}

#[derive(Clone, Debug)]
pub struct PosterValues(pub [String; POSTER_FIELD_COUNT]);

impl Default for PosterValues {
    fn default() -> Self {
        Self(std::array::from_fn(|_| String::new()))
    }
}

impl std::ops::Deref for PosterValues {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.0
    }
}

impl std::ops::DerefMut for PosterValues {
    fn deref_mut(&mut self) -> &mut [String] {
        &mut self.0
    }
}

impl IntoIterator for PosterValues {
    type Item = String;
    type IntoIter = std::array::IntoIter<String, POSTER_FIELD_COUNT>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
