use super::*;

#[test]
fn missing_artwork_url_is_not_pending() {
    assert!(!artwork_expected(None));
    assert!(!artwork_expected(Some("  ")));
    assert!(artwork_expected(Some("https://example.com/poster.jpg")));
}

#[test]
fn clickable_widgets_become_click_targets() {
    let context = egui::Context::default();
    context.enable_accesskit();
    let mut output = context.run_ui(egui::RawInput::default(), |ui| {
        ui.allocate_exact_size(fluxa_geom::vec2(80.0, 40.0), egui::Sense::click());
        ui.allocate_exact_size(fluxa_geom::vec2(80.0, 40.0), egui::Sense::hover());
    });
    let targets = click_targets(output.platform_output.accesskit_update.as_ref(), &[]);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].rect[2], 80.0);
    output.textures_delta.clear();
}
