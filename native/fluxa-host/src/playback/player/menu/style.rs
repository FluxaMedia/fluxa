use super::super::{apply_subtitle_style, drop_loaded_font};
use super::*;
use fluxa_ui::{SUBTITLE_FONT_DEFAULT, SUBTITLE_FONT_KEY};

pub(super) fn stepper(
    label: String,
    value: String,
    minus: Item,
    plus: Item,
) -> Vec<(PanelRow, Item)> {
    let part = |label: String, step: PanelStep, item: Item| {
        (
            PanelRow {
                label,
                step: Some(step),
                ..Default::default()
            },
            item,
        )
    };
    vec![
        part(label, PanelStep::Value, Item::None).with_value(value),
        part(String::new(), PanelStep::Minus, minus),
        part(String::new(), PanelStep::Plus, plus),
    ]
}

pub(super) trait WithValue {
    fn with_value(self, value: String) -> Self;
}

impl WithValue for (PanelRow, Item) {
    fn with_value(mut self, value: String) -> Self {
        self.0.value = Some(value);
        self
    }
}

pub(super) fn style_rows(player: &PlayerSession) -> Vec<(PanelRow, Item)> {
    let controls = style_controls(player);
    let shows = |key: &str| {
        controls["keys"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|entry| entry == key))
    };
    let language = player.language.as_str();
    let text = |key: &str| localized(key, language);
    let lookup = |key: &str| {
        player
            .style
            .get(key)
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    };
    let value_of = |key: &'static str| {
        let options = style_options(key);
        let current =
            lookup(key).unwrap_or_else(|| options.first().copied().unwrap_or("").to_owned());
        fluxa_ui::option_label(key, &current, language)
    };
    let numeric = |label: String, key: &'static str| {
        stepper(
            label,
            value_of(key),
            Item::StyleStep(key, -1),
            Item::StyleStep(key, 1),
        )
    };
    let swatches = |label: String, key: &'static str| {
        let options = style_options(key);
        let current =
            lookup(key).unwrap_or_else(|| options.first().copied().unwrap_or("").to_owned());
        let mut rows = vec![(
            PanelRow {
                label,
                step: Some(PanelStep::Swatches(options.len())),
                ..Default::default()
            },
            Item::None,
        )];
        rows.extend(options.iter().map(|option| {
            (
                PanelRow {
                    value: Some((*option).to_owned()),
                    selected: *option == current,
                    step: Some(PanelStep::Swatch),
                    ..Default::default()
                },
                Item::StyleSet(key, option),
            )
        }));
        rows
    };
    let switch = |label: String, key: &'static str| {
        let mut entry = row(label, None, false, Item::Style(key));
        entry.0.switch = Some(
            player
                .style
                .get(key)
                .and_then(Value::as_bool)
                .unwrap_or(false),
        );
        entry
    };
    let choices = |key: &'static str| {
        let options = style_options(key);
        let current =
            lookup(key).unwrap_or_else(|| options.first().copied().unwrap_or("").to_owned());
        let mut rows = vec![(
            PanelRow {
                step: Some(PanelStep::Choices(options.len())),
                ..Default::default()
            },
            Item::None,
        )];
        rows.extend(options.iter().map(|option| {
            (
                PanelRow {
                    label: fluxa_ui::option_label(key, option, language),
                    selected: *option == current,
                    step: Some(PanelStep::Choice),
                    ..Default::default()
                },
                Item::StyleSet(key, option),
            )
        }));
        rows
    };
    let mut back = row(text("player.back"), None, false, Item::StyleBack);
    back.0.back = true;
    let mut rows = vec![back];
    if shows("subtitleForceStyle") {
        let mut force = switch(text("settings.subtitle_force_style"), "subtitleForceStyle");
        force.0.detail = Some(text("settings.row.subtitleForceStyle.description"));
        rows.push(force);
    }
    if shows(SUBTITLE_FONT_KEY) && fluxa_ui::subtitle_fonts_available() {
        rows.push(section(text("player.subtitle_font")));
        rows.extend(font_rows(player));
    }
    rows.push(section(text("player.style_text")));
    rows.extend(numeric(text("player.style_size"), "subtitleSize"));
    if shows("subtitleColor") {
        rows.extend(swatches(text("player.style_color"), "subtitleColor"));
        rows.extend(numeric(text("player.style_opacity"), "subtitleTextOpacity"));
    }
    if shows("subtitleBold") {
        rows.push(switch(text("player.style_bold"), "subtitleBold"));
    }
    if shows("subtitleOutlineColor") {
        rows.push(section(text("player.style_border")));
        rows.extend(swatches(text("player.style_color"), "subtitleOutlineColor"));
        rows.extend(numeric(
            text("player.style_thickness"),
            "subtitleOutlineSize",
        ));
        rows.extend(numeric(
            text("player.style_opacity"),
            "subtitleOutlineOpacity",
        ));
    }
    if shows("subtitleBackgroundColor") {
        rows.push(section(text("player.style_background")));
        rows.extend(swatches(
            text("player.style_color"),
            "subtitleBackgroundColor",
        ));
        rows.extend(numeric(
            text("player.style_opacity"),
            "subtitleBackgroundOpacity",
        ));
    }
    if shows("subtitleShadow") {
        rows.push(section(text("player.style_shadow")));
        rows.push(if controls["shadowBlocked"] == true {
            let mut blocked = row(text("player.style_shadow"), None, false, Item::None);
            blocked.0.detail = Some(text("player.style_shadow_hint"));
            blocked
        } else {
            switch(text("player.style_shadow"), "subtitleShadow")
        });
    }
    rows.push(section(text("player.style_position")));
    rows.extend(choices("subtitlePosition"));
    if player.compact {
        rows.push(section(text("player.style_sync")));
        rows.extend(stepper(
            text("player.style_delay"),
            format!("{:+.1}s", player.subtitle_delay),
            Item::SubtitleDelay(-DELAY_STEP),
            Item::SubtitleDelay(DELAY_STEP),
        ));
    }
    let changed = fluxa_ui::subtitle_style_defaults()
        .iter()
        .any(|(key, default)| player.style.get(key) != Some(*default));
    if changed {
        let mut reset = row(text("player.subtitle_reset"), None, false, Item::StyleReset);
        reset.0.reset = true;
        rows.push(reset);
    }
    rows
}

fn font_rows(player: &PlayerSession) -> Vec<(PanelRow, Item)> {
    let text = |key: &str| localized(key, &player.language);
    let names = fluxa_ui::subtitle_font_names();
    let used = player
        .style
        .get(SUBTITLE_FONT_KEY)
        .and_then(Value::as_str)
        .filter(|used| names.contains(used));
    let mut rows = vec![row(
        text("settings.subtitle_font_default"),
        None,
        used.is_none(),
        Item::Font(SUBTITLE_FONT_DEFAULT),
    )];
    for name in names {
        rows.push(row(
            (*name).to_owned(),
            None,
            used == Some(*name),
            Item::Font(name),
        ));
        rows.push((
            PanelRow {
                step: Some(PanelStep::Remove),
                ..Default::default()
            },
            Item::FontRemove(name),
        ));
    }
    if fluxa_ui::can_add_subtitle_font() {
        let mut add = row(
            text("settings.upload_custom_font"),
            None,
            false,
            Item::FontAdd,
        );
        add.0.icon = Some("Plus".to_owned());
        add.0.detail = Some(text("settings.upload_custom_font_desc"));
        rows.push(add);
    }
    rows
}

pub(in super::super) fn saved_style(settings: &fluxa_ui::SettingsModel) -> Value {
    fluxa_ui::subtitle_style_defaults()
        .into_iter()
        .map(|(key, default)| {
            let value = settings.value(key).unwrap_or(default);
            (key.to_owned(), value.clone())
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn style_controls(player: &PlayerSession) -> Value {
    let track = player
        .tracks
        .iter()
        .find(|track| track.subtitle && track.selected);
    core_value(
        "subtitleStyleControls",
        json!({
            "format": track.and_then(|track| track.format.as_deref()),
            "selected": track.is_some(),
            "settings": player.style,
        }),
    )
    .unwrap_or_default()
}

pub(super) fn style_message(player: &PlayerSession) -> Option<String> {
    if let Some(problem) = player.font_problem {
        return Some(localized(problem, &player.language));
    }
    let note = style_controls(player)["note"].as_str()?.to_owned();
    Some(localized(
        &format!("player.style_note_{note}"),
        &player.language,
    ))
}

pub(super) fn style_sample(player: &PlayerSession) -> Option<fluxa_ui::SubtitleLook> {
    let selected = player
        .tracks
        .iter()
        .any(|track| track.subtitle && track.selected);
    (!selected).then(|| fluxa_ui::SubtitleLook::from_values(&player.style))
}

pub(super) fn style_options(key: &str) -> &'static [&'static str] {
    fluxa_ui::subtitle_style_rows("en")
        .into_iter()
        .find_map(|(name, _, options)| (name == key).then_some(options))
        .unwrap_or_default()
}

pub(super) fn flip_style(state: &mut RendererState, key: &'static str) {
    let on = state.settings.bool_value(key);
    put_style(state, vec![(key, json!(!on))]);
}

pub(super) fn shift_style(state: &mut RendererState, key: &'static str, direction: i32) {
    let current = state
        .settings
        .str_value(key)
        .and_then(|value| value.parse().ok());
    if let Some(option) = neighbour(style_options(key), current, direction) {
        put_style(state, vec![(key, json!(option))]);
    }
}

fn neighbour(
    options: &'static [&'static str],
    current: Option<f64>,
    direction: i32,
) -> Option<&'static str> {
    let current = current?;
    let direction = f64::from(direction);
    options
        .iter()
        .filter_map(|option| Some((*option, option.parse::<f64>().ok()?)))
        .filter(|(_, value)| (value - current) * direction > 0.0)
        .min_by(|(_, a), (_, b)| (a - current).abs().total_cmp(&(b - current).abs()))
        .map(|(option, _)| option)
}

pub(super) fn reset_style(state: &mut RendererState) {
    let defaults = fluxa_ui::subtitle_style_defaults()
        .into_iter()
        .map(|(key, value)| (key, value.clone()))
        .collect();
    put_style(state, defaults);
}

pub(super) fn put_style(state: &mut RendererState, changes: Vec<(&'static str, Value)>) {
    for (key, value) in changes {
        if let Some(values) = state.settings.values.as_object_mut() {
            values.insert(key.to_owned(), value.clone());
        }
        state
            .pending_native_actions
            .push(NativeAction::SettingsChange {
                key: key.to_owned(),
                value,
            });
    }
    let style = saved_style(&state.settings);
    if let Some(video) = state.video.as_mut() {
        apply_subtitle_style(
            video.as_mut(),
            &style,
            &state.subtitle_fonts,
            &mut state.sent_style,
        );
    }
    if let Some(player) = state.player.as_mut() {
        player.style = style;
    }
}

pub(crate) fn set_subtitle_font(state: &mut RendererState, name: &str) {
    put_style(state, vec![(SUBTITLE_FONT_KEY, json!(name))]);
}

pub(crate) fn use_new_subtitle_font(state: &mut RendererState, name: &str) {
    if state.settings.str_value(SUBTITLE_FONT_KEY) == Some(name)
        && let Some(video) = state.video.as_mut()
    {
        drop_loaded_font(video.as_mut(), &mut state.sent_style);
    }
    set_subtitle_font(state, name);
}

pub(crate) fn show_font_problem(state: &mut RendererState, problem: &'static str) -> bool {
    let shown = tuning(state);
    if let Some(player) = state.player.as_mut().filter(|_| shown) {
        player.font_problem = Some(problem);
        player.touch();
    }
    shown
}

pub(crate) fn hold_for_picker(state: &mut RendererState) -> bool {
    let playing = state
        .player
        .as_ref()
        .is_some_and(|player| player.loaded_url.is_some() && !player.status.paused);
    if playing {
        mpv(state, "pause", "yes");
    }
    playing
}

pub(crate) fn resume_after_picker(state: &mut RendererState) {
    if state
        .player
        .as_ref()
        .is_some_and(|player| player.loaded_url.is_some())
    {
        mpv(state, "pause", "no");
    }
}

fn tuning(state: &RendererState) -> bool {
    state
        .player
        .as_ref()
        .is_some_and(|player| matches!(player.panel, Some(Panel::Menu(Menu::Style))))
}

fn sheet_top(state: &RendererState, width: f32, height: f32) -> Option<f32> {
    let sheet = state
        .ui
        .node(fluxa_ui::NODE_SURFACE)
        .filter(|_| tuning(state))?
        .bounds;
    let middle = width / 2.0;
    let below = height - sheet.y - sheet.height;
    (sheet.x < middle && sheet.x + sheet.width > middle && sheet.y > below).then_some(sheet.y)
}

pub(in super::super) fn tick_subtitle_lift(state: &mut RendererState) {
    let viewport = crate::controls::input::logical_viewport(state);
    let covered_from = sheet_top(state, viewport.width, viewport.height);
    let tuning = tuning(state);
    let Some(player) = state
        .player
        .as_mut()
        .filter(|player| player.loaded_url.is_some())
    else {
        return;
    };
    let plan = core_value(
        "subtitleLiftPlan",
        json!({
            "subtitlePosition": state.settings.values.get("subtitlePosition"),
            "controlsVisible": player.controls_visible() && !tuning,
            "lift": fluxa_ui::subtitle_lift(viewport.form_factor),
            "height": viewport.height,
            "coveredFrom": covered_from,
        }),
    );
    let Some(value) = plan
        .as_ref()
        .and_then(|plan| plan[0][1].as_str())
        .map(ToOwned::to_owned)
    else {
        return;
    };
    if player.sub_pos.as_deref() == Some(&value) {
        return;
    }
    player.sub_pos = Some(value.clone());
    if let Some(video) = state.video.as_mut() {
        video.command(VideoCommand::MpvLater(vec![
            "set".to_owned(),
            "sub-pos".to_owned(),
            value,
        ]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plus_raises_values_listed_from_high_to_low() {
        let opacity: &[&str] = &["1.0", "0.75", "0.5", "0.25", "0.0"];
        assert_eq!(neighbour(opacity, Some(0.5), 1), Some("0.75"));
        assert_eq!(neighbour(opacity, Some(1.0), 1), None);
    }

    #[test]
    fn a_slider_value_between_stops_moves_to_the_next_stop() {
        let sizes: &[&str] = &["50", "75", "100", "125"];
        assert_eq!(neighbour(sizes, Some(105.0), 1), Some("125"));
        assert_eq!(neighbour(sizes, Some(105.0), -1), Some("100"));
    }
}
