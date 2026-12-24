use super::*;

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
    let mut rows = vec![section(text("player.style_text"))];
    rows.extend(numeric(text("player.style_size"), "subtitleSize"));
    rows.extend(swatches(text("player.style_color"), "subtitleColor"));
    rows.extend(numeric(text("player.style_opacity"), "subtitleTextOpacity"));
    rows.push(switch(text("player.style_bold"), "subtitleBold"));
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
    rows.push(section(text("player.style_background")));
    rows.extend(swatches(
        text("player.style_color"),
        "subtitleBackgroundColor",
    ));
    rows.extend(numeric(
        text("player.style_opacity"),
        "subtitleBackgroundOpacity",
    ));
    rows.push(section(text("player.style_shadow")));
    rows.push(switch(text("player.style_shadow"), "subtitleShadow"));
    rows.push(section(text("player.style_position")));
    rows.extend(choices("subtitlePosition"));
    rows.push(section(text("player.style_sync")));
    rows.extend(stepper(
        text("player.style_delay"),
        format!("{:+.1}s", player.subtitle_delay),
        Item::SubtitleDelay(-DELAY_STEP),
        Item::SubtitleDelay(DELAY_STEP),
    ));
    rows
}

pub(super) fn style_options(key: &str) -> &'static [&'static str] {
    fluxa_ui::subtitle_style_rows("en")
        .into_iter()
        .find_map(|(name, _, options)| (name == key).then_some(options))
        .unwrap_or_default()
}

pub(super) fn step_style(state: &mut RendererState, key: &'static str) {
    let options = style_options(key);
    let current = state.settings.values.get(key).cloned();
    let value = if options.is_empty() {
        json!(!current.and_then(|value| value.as_bool()).unwrap_or(false))
    } else {
        let at = current
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|current| options.iter().position(|option| *option == current))
            .map_or(0, |at| (at + 1) % options.len());
        json!(options[at])
    };
    set_style(state, key, value);
}

pub(super) fn shift_style(state: &mut RendererState, key: &'static str, direction: i32) {
    let options = style_options(key);
    let at = state
        .settings
        .values
        .get(key)
        .and_then(Value::as_str)
        .and_then(|current| options.iter().position(|option| *option == current))
        .unwrap_or(0) as i32;
    let next = (at + direction).clamp(0, options.len() as i32 - 1);
    if let Some(option) = options.get(next as usize) {
        set_style(state, key, json!(option));
    }
}

pub(super) fn set_style(state: &mut RendererState, key: &'static str, value: Value) {
    if let Some(values) = state.settings.values.as_object_mut() {
        values.insert(key.to_owned(), value.clone());
    }
    state
        .pending_native_actions
        .push(NativeAction::SettingsChange {
            key: key.to_owned(),
            value,
        });
    let style = (*state.settings.values).clone();
    if let Some(video) = state.video.as_mut() {
        super::super::apply_subtitle_style(video.as_mut(), &style);
    }
    if let Some(player) = state.player.as_mut() {
        player.style = style;
    }
}

pub(in super::super) fn tick_style(state: &mut RendererState) {
    let Some(player) = state.player.as_mut() else {
        return;
    };
    let open = matches!(player.panel, Some(Panel::Menu(Menu::Style)));
    if open && !player.style_hidden && player.tracks.iter().any(|t| t.subtitle && t.selected) {
        player.style_hidden = true;
        mpv(state, "sub-visibility", "no");
    } else if !open && player.style_hidden {
        player.style_hidden = false;
        mpv(state, "sub-visibility", "yes");
    }
}

pub(in super::super) fn tick_subtitle_lift(state: &mut RendererState) {
    let viewport = crate::controls::input::logical_viewport(state);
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
            "controlsVisible": player.controls_visible(),
            "lift": fluxa_ui::subtitle_lift(viewport.form_factor),
            "height": viewport.height,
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
