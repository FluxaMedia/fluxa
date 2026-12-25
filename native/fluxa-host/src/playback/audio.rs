use fluxa_effects::core_value;
use serde_json::Value;

pub fn audio_plan(settings: &Value, output: &Value) -> Option<Value> {
    let mut settings = settings.clone();
    settings
        .as_object_mut()?
        .insert("audioOutput".to_owned(), output.clone());
    core_value("videoConfigPlan", settings)
}

pub fn audio_options(plan: &Value) -> Vec<(String, String)> {
    [
        ("audio-spdif", "audioSpdif"),
        ("audio-channels", "audioChannels"),
        ("af", "audioFilter"),
    ]
    .into_iter()
    .filter_map(|(option, key)| {
        let value = plan[key].as_str()?;
        (!value.is_empty() && value != "auto-safe").then(|| (option.to_owned(), value.to_owned()))
    })
    .collect()
}
