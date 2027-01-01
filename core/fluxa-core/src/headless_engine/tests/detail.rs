use crate::headless_engine::HeadlessEngine;
use crate::runtime::EffectKind;
use serde_json::json;

#[test]
fn fetched_detail_keeps_the_artwork_already_on_screen() {
    let mut engine = HeadlessEngine::default();
    let action = json!({
        "type": "detailLoadRequested", "contentType": "movie", "id": "tt1", "language": "en",
        "preview": {"id": "tt1", "background": "https://example.com/home.jpg"},
    });
    let effects = engine.dispatch(serde_json::from_value(action).unwrap());
    let fetch = effects
        .iter()
        .find(|effect| effect.kind == EffectKind::FetchMetaDetail)
        .unwrap();
    let result = json!({"effectId": fetch.id, "status": "ok", "value": {"meta": {
        "id": "tt1", "type": "movie", "description": "Fetched",
        "background": "https://example.com/other.jpg", "logo": "https://example.com/logo.png",
    }}});
    engine.complete_effect(serde_json::from_value(result).unwrap());
    let detail = serde_json::to_value(&*engine.state.detail).unwrap();
    let meta = &detail["meta"];
    assert_eq!(meta["background"], "https://example.com/home.jpg");
    assert_eq!(meta["logo"], "https://example.com/logo.png");
    assert_eq!(meta["description"], "Fetched");
}

#[test]
fn a_lookup_without_an_answer_is_an_error_until_it_is_asked_again() {
    let mut engine = HeadlessEngine::default();
    let action = json!({
        "type": "metaDetailRequested", "contentType": "series", "id": "tt1", "language": "en",
    });
    let error = |engine: &HeadlessEngine| {
        serde_json::to_value(&*engine.state.lookup).unwrap()["error"].clone()
    };
    let effects = engine.dispatch(serde_json::from_value(action.clone()).unwrap());
    let result = json!({"effectId": effects[0].id, "status": "ok", "value": null});
    engine.complete_effect(serde_json::from_value(result).unwrap());
    assert!(!error(&engine).is_null());
    engine.dispatch(serde_json::from_value(action).unwrap());
    assert!(error(&engine).is_null());
}
