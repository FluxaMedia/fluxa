use fluxa_effects::core_value;
use serde_json::{Value, json};

#[cfg(any(target_os = "ios", target_os = "tvos"))]
fn device_memory_mb() -> Option<u64> {
    Some(2048)
}

#[cfg(not(any(target_os = "ios", target_os = "tvos")))]
fn device_memory_mb() -> Option<u64> {
    fluxa_artwork::total_memory_kb().map(|total| total / 1024)
}

pub fn video_plan(settings: &Value, output: &Value) -> Option<Value> {
    let mut settings = settings.clone();
    let fields = settings.as_object_mut()?;
    fields.insert("audioOutput".to_owned(), output.clone());
    fields.insert("deviceMemoryMb".to_owned(), json!(device_memory_mb()));
    core_value("videoConfigPlan", settings)
}

pub fn mpv_options(plan: &Value) -> Vec<(String, String)> {
    let buffer = plan["bufferOptions"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())));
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
    .chain(buffer)
    .collect()
}
