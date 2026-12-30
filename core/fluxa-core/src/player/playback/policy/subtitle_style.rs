use serde_json::{Value, json};

const BASE_COLOR_WHITE: u32 = 0xFFFFFF;
const SHADOW_COLOR: &str = "#C0000000";
const DEFAULT_FONT: &str = "sans-serif";
const GAP_ABOVE_SHEET: f64 = 0.03;

const COLOR_AND_BORDER_KEYS: [&str; 9] = [
    "subtitleFont",
    "subtitleColor",
    "subtitleTextOpacity",
    "subtitleOutlineColor",
    "subtitleOutlineSize",
    "subtitleOutlineOpacity",
    "subtitleBackgroundColor",
    "subtitleBackgroundOpacity",
    "subtitleShadow",
];

pub(crate) fn subtitle_style_plan_json(input: &str) -> Option<String> {
    let settings: Value = serde_json::from_str(input).ok()?;
    let text = rgb(&settings, "subtitleColor", BASE_COLOR_WHITE);
    let background = rgb(&settings, "subtitleBackgroundColor", 0);
    let outline = rgb(&settings, "subtitleOutlineColor", 0);
    let text_alpha = unit(&settings, "subtitleTextOpacity", 1.0);
    let background_alpha = unit(&settings, "subtitleBackgroundOpacity", 0.5);
    let outline_alpha = unit(&settings, "subtitleOutlineOpacity", 1.0);
    let size = number(&settings, "subtitleSize", 100.0).clamp(25.0, 300.0);
    let outline_size = number(&settings, "subtitleOutlineSize", 3.0).clamp(0.0, 10.0);
    let flag = |key: &str| settings.get(key).and_then(Value::as_bool).unwrap_or(false);
    let boxed = background_alpha > 0.0;
    let (style, back) = if boxed {
        ("background-box", argb(background, background_alpha))
    } else {
        ("outline-and-shadow", SHADOW_COLOR.to_owned())
    };
    let shadow = match (flag("subtitleShadow"), boxed) {
        (false, _) => "0",
        (true, true) => "1.5",
        (true, false) => "3",
    };
    let override_mode = if flag("subtitleForceStyle") {
        "force"
    } else {
        "scale"
    };
    let mut options = json!([
        ["sub-scale", format!("{:.2}", size / 100.0)],
        ["sub-color", argb(text, text_alpha)],
        ["sub-back-color", back],
        ["sub-border-color", argb(outline, outline_alpha)],
        ["sub-border-size", format!("{outline_size:.1}")],
        ["sub-border-style", style],
        ["sub-bold", yes_no(flag("subtitleBold"))],
        ["sub-shadow-offset", shadow],
        ["sub-ass-override", override_mode],
    ]);
    let text_of = |key: &str| settings[key].as_str().filter(|text| !text.is_empty());
    let font = match (text_of("subtitleFont"), text_of("subtitleFontDir")) {
        (Some(name), Some(folder)) => Some((folder, name)),
        _ if settings["subtitleFontApplied"] == true => Some(("", DEFAULT_FONT)),
        _ => None,
    };
    if let (Some((folder, name)), Some(options)) = (font, options.as_array_mut()) {
        options.push(json!(["sub-fonts-dir", folder]));
        options.push(json!(["sub-font", name]));
    }
    serde_json::to_string(&options).ok()
}

pub(crate) fn subtitle_style_controls_json(input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let settings = &input["settings"];
    let format = input["format"].as_str().map(str::to_ascii_lowercase);
    let forced = settings["subtitleForceStyle"].as_bool().unwrap_or(false);
    let selected = input["selected"].as_bool().unwrap_or(true);
    let mut keys = vec!["subtitleSize", "subtitlePosition"];
    let note = match format.as_deref().filter(|_| selected) {
        Some(
            "pgs" | "pgssub" | "hdmv_pgs_subtitle" | "vobsub" | "dvd_subtitle" | "dvb"
            | "dvb_subtitle" | "xsub",
        ) => Some("image"),
        Some("ass" | "ssa") => {
            keys.push("subtitleForceStyle");
            if forced {
                keys.extend(COLOR_AND_BORDER_KEYS);
            }
            (!forced).then_some("ass")
        }
        _ => {
            keys.extend(COLOR_AND_BORDER_KEYS);
            keys.push("subtitleBold");
            if !selected {
                keys.push("subtitleForceStyle");
            }
            (!selected).then_some("off")
        }
    };
    let boxed = unit(settings, "subtitleBackgroundOpacity", 0.5) > 0.0;
    serde_json::to_string(&json!({"keys": keys, "note": note, "shadowBlocked": boxed})).ok()
}

pub(crate) fn subtitle_lift_plan_json(input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let position = number(&input, "subtitlePosition", 100.0).clamp(0.0, 100.0);
    let height = number(&input, "height", 0.0);
    let lift = number(&input, "lift", 0.0).max(0.0);
    let raised = input
        .get("controlsVisible")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let covered_from = input["coveredFrom"].as_f64();
    let place = match covered_from {
        _ if height <= 0.0 => position,
        Some(top) => position * (top / height - GAP_ABOVE_SHEET).clamp(0.0, 1.0),
        None if raised => position - lift / height * 100.0,
        None => position,
    };
    serde_json::to_string(&json!([["sub-pos", format!("{:.1}", place.max(0.0))]])).ok()
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn number(settings: &Value, key: &str, fallback: f64) -> f64 {
    match settings.get(key) {
        Some(Value::Number(value)) => value.as_f64(),
        Some(Value::String(value)) => value.trim().parse().ok(),
        _ => None,
    }
    .unwrap_or(fallback)
}

fn unit(settings: &Value, key: &str, fallback: f64) -> f64 {
    number(settings, key, fallback).clamp(0.0, 1.0)
}

fn rgb(settings: &Value, key: &str, fallback: u32) -> u32 {
    match settings.get(key) {
        Some(Value::String(value)) => u32::from_str_radix(value.trim().trim_start_matches('#'), 16)
            .ok()
            .map(|color| color & 0xFFFFFF),
        Some(Value::Number(value)) => value.as_i64().map(|color| (color as u32) & 0xFFFFFF),
        _ => None,
    }
    .unwrap_or(fallback)
}

fn argb(color: u32, alpha: f64) -> String {
    format!("#{:02X}{color:06X}", (alpha * 255.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(settings: Value) -> Vec<(String, String)> {
        let plan = subtitle_style_plan_json(&settings.to_string()).unwrap();
        serde_json::from_str(&plan).unwrap()
    }

    fn get(options: &[(String, String)], name: &str) -> String {
        options
            .iter()
            .find(|(key, _)| key == name)
            .unwrap()
            .1
            .clone()
    }

    #[test]
    fn manifest_defaults_give_a_half_transparent_box() {
        let plan = options(json!({
            "subtitleColor": "#FFFFFF",
            "subtitleBackgroundColor": "#000000",
            "subtitleBackgroundOpacity": "0.5",
            "subtitleSize": "100",
            "subtitlePosition": "100",
        }));
        assert_eq!(get(&plan, "sub-color"), "#FFFFFFFF");
        assert_eq!(get(&plan, "sub-back-color"), "#80000000");
        assert_eq!(get(&plan, "sub-border-style"), "background-box");
        assert_eq!(get(&plan, "sub-scale"), "1.00");
    }

    #[test]
    fn zero_background_opacity_keeps_the_outline_style() {
        let plan = options(json!({"subtitleBackgroundOpacity": "0.0", "subtitleSize": "150"}));
        assert_eq!(get(&plan, "sub-border-style"), "outline-and-shadow");
        assert_eq!(get(&plan, "sub-scale"), "1.50");
    }

    #[test]
    fn shadow_stays_visible_without_a_background() {
        let plan = options(json!({"subtitleBackgroundOpacity": "0.0", "subtitleShadow": true}));
        assert_eq!(get(&plan, "sub-back-color"), "#C0000000");
        assert_eq!(get(&plan, "sub-shadow-offset"), "3");
    }

    #[test]
    fn a_font_missing_on_this_device_falls_back_to_the_default() {
        let used = options(json!({"subtitleFont": "Lora", "subtitleFontDir": "/fonts/1"}));
        assert_eq!(get(&used, "sub-font"), "Lora");
        let missing = options(json!({"subtitleFont": "Lora", "subtitleFontApplied": true}));
        assert_eq!(get(&missing, "sub-fonts-dir"), "");
        assert_eq!(get(&missing, "sub-font"), "sans-serif");
    }

    #[test]
    fn an_untouched_font_leaves_the_mpv_config_alone() {
        let plan = options(json!({"subtitleFont": "default"}));
        assert!(!plan.iter().any(|(name, _)| name.starts_with("sub-font")));
    }

    fn controls(input: Value) -> (Vec<String>, Value) {
        let plan = subtitle_style_controls_json(&input.to_string()).unwrap();
        let plan: Value = serde_json::from_str(&plan).unwrap();
        let keys = serde_json::from_value(plan["keys"].clone()).unwrap();
        (keys, plan["note"].clone())
    }

    #[test]
    fn ass_keeps_its_own_look_until_forced() {
        let (keys, note) = controls(json!({"format": "ASS", "settings": {}}));
        assert_eq!(
            keys,
            ["subtitleSize", "subtitlePosition", "subtitleForceStyle"]
        );
        assert_eq!(note, "ass");
        let forced = json!({"format": "ASS", "settings": {"subtitleForceStyle": true}});
        let (keys, note) = controls(forced);
        assert!(keys.iter().any(|key| key == "subtitleColor"));
        assert!(!keys.iter().any(|key| key == "subtitleBold"));
        assert!(note.is_null());
    }

    #[test]
    fn picture_subtitles_ignore_forced_styles() {
        let input =
            json!({"format": "hdmv_pgs_subtitle", "settings": {"subtitleForceStyle": true}});
        let (keys, note) = controls(input);
        assert_eq!(keys, ["subtitleSize", "subtitlePosition"]);
        assert_eq!(note, "image");
    }

    #[test]
    fn a_covering_sheet_scales_the_position_into_the_free_area() {
        let place = |position: &str| {
            lifted(json!({
                "subtitlePosition": position,
                "controlsVisible": true,
                "lift": 90.0,
                "height": 800.0,
                "coveredFrom": 400.0,
            }))
        };
        assert_eq!(place("100"), "47.0");
        assert_eq!(place("70"), "32.9");
    }

    fn lifted(input: Value) -> String {
        let plan = subtitle_lift_plan_json(&input.to_string()).unwrap();
        let options: Vec<(String, String)> = serde_json::from_str(&plan).unwrap();
        options[0].1.clone()
    }

    #[test]
    fn visible_controls_raise_subtitles_by_a_share_of_the_height() {
        let raised = lifted(json!({
            "subtitlePosition": "100",
            "controlsVisible": true,
            "lift": 90.0,
            "height": 900.0,
        }));
        assert_eq!(raised, "90.0");
    }

    #[test]
    fn hidden_controls_keep_the_saved_position() {
        let resting = lifted(json!({
            "subtitlePosition": "95",
            "controlsVisible": false,
            "lift": 90.0,
            "height": 900.0,
        }));
        assert_eq!(resting, "95.0");
    }

    #[test]
    fn lift_never_pushes_below_the_top() {
        let top = lifted(json!({
            "subtitlePosition": "5",
            "controlsVisible": true,
            "lift": 500.0,
            "height": 600.0,
        }));
        assert_eq!(top, "0.0");
    }
}
