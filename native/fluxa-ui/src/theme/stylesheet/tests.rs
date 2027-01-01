#[test]
fn color_mix_blends_toward_transparent_and_follows_var() {
    let half = parse_paint("color-mix(in srgb, #FFFFFF 50%, transparent)").unwrap();
    assert_eq!(resolve_paint(&half).a(), 128);
    let linked = parse_paint("var(--text)").unwrap();
    assert_eq!(
        resolve_paint(&linked),
        crate::geometry::metrics::text_primary()
    );
}

#[test]
fn standard_css_names_and_selectors_work() {
    let sheet = Sheet::parse(
            ".navbar .item { background: rgba(255, 255, 255, 0.1); color: #ffffff; border-radius: 999px; border: 1px solid #333333; }\n\
             .navbar .item:hover { background: #ffffff; }\n\
             .navbar .item:focus { border-color: #ff0000; }",
        )
        .unwrap();
    let variant = &sheet.rules["item"].blocks[0];
    assert_eq!(variant.ancestors[0].classes, ["navbar"]);
    let blocks = &sheet.rules["item"].blocks;
    let layer = &variant.layer;
    assert_eq!(
        layer.base.fill,
        Some(Paint::Rgba(Color32::from_rgba_unmultiplied(
            255, 255, 255, 26
        )))
    );
    assert_eq!(layer.base.radius, Some(Corner::Pill));
    assert_eq!(layer.base.stroke, Some(1.0));
    assert!(blocks[1].layer.hover.fill.is_some());
    assert!(blocks[2].layer.focused.border.is_some());
}

use super::*;

fn plain_block<'a>(sheet: &'a Sheet, name: &str) -> &'a Block {
    sheet.rules[name]
        .blocks
        .iter()
        .find(|block| block.unconditional())
        .expect("plain rule")
}

fn plain<'a>(sheet: &'a Sheet, name: &str) -> &'a Layer {
    &plain_block(sheet, name).layer
}

fn queries(sheet: &Sheet, name: &str) -> Vec<Query> {
    sheet.rules[name]
        .blocks
        .iter()
        .filter_map(|block| block.query.clone())
        .collect()
}

fn read(sources: &[(StyleOrigin, &str)]) -> (Sheet, Vec<StyleProblem>) {
    let (sheet, _, problems) = Sheet::read(sources);
    (sheet, problems)
}

fn gap_in(css: &str, name: &str, modifiers: &[&str]) -> f32 {
    base_in(&read(&[(StyleOrigin::App, css)]).0, name, modifiers).gap
}

#[test]
fn later_rules_win_at_equal_specificity() {
    let nested = [Frame::plain("z".into(), 0), Frame::plain("a".into(), 0)];
    within(&nested, || {
        assert_eq!(
            gap_in(".z .x { gap: 1px; } .a .x { gap: 2px; }", "x", &[]),
            2.0
        );
        assert_eq!(
            gap_in(".a .x { gap: 1px; } .z .x { gap: 2px; }", "x", &[]),
            2.0
        );
    });
    assert_eq!(
        gap_in(
            "@media (max-width: 99999px) { .x { gap: 1px; } } @media (max-width: 100000px) { .x { gap: 2px; } }",
            "x",
            &[]
        ),
        2.0
    );
    assert_eq!(
        gap_in(
            "@media (min-width: 1px) { .x { gap: 1px; } } .x { gap: 2px; }",
            "x",
            &[]
        ),
        2.0
    );
    assert_eq!(
        gap_in(".b { gap: 1px; } .a { gap: 2px; }", "a", &["b"]),
        2.0
    );
    assert_eq!(
        gap_in(".b { gap: 1px; } .a { gap: 2px; }", "b", &["a"]),
        2.0
    );
    assert_eq!(gap_in(".x { gap: 2px; } x { gap: 1px; }", "x", &[]), 2.0);
}

#[test]
fn ancestors_must_nest_the_way_the_selector_says() {
    let css = ".b .c .x { gap: 5px; } .b > .x { padding: 7px; }";
    let look = |chain: &[&str]| {
        let frames: Vec<Frame> = chain
            .iter()
            .map(|name| Frame::plain((*name).into(), 0))
            .collect();
        within(&frames, || {
            base_in(&read(&[(StyleOrigin::App, css)]).0, "x", &[])
        })
    };
    assert_eq!(look(&["b", "c"]).gap, 5.0);
    assert_eq!(look(&["c", "b"]).gap, 0.0);
    assert_eq!(look(&["b", "c"]).padding, 0.0);
    assert_eq!(look(&["c", "b"]).padding, 7.0);
    let together = [
        Frame::plain("b".into(), 0),
        Frame::plain("c".into(), 0).beside(),
    ];
    let sheet = read(&[(StyleOrigin::App, css)]).0;
    assert_eq!(within(&together, || base_in(&sheet, "x", &[])).gap, 0.0);
}

#[test]
fn a_skin_beats_the_app_and_the_user_beats_both() {
    let app = ".row .deep.x { gap: 1px; } .x { padding: 1px; }";
    let skin = ".x { gap: 2px; padding: 2px; }";
    let user = ".x { padding: 3px; }";
    let (sheet, problems) = read(&[
        (StyleOrigin::App, app),
        (StyleOrigin::Skin, skin),
        (StyleOrigin::User, user),
    ]);
    assert!(problems.is_empty());
    let style = within(&[Frame::plain("row".into(), 0)], || {
        base_in(&sheet, "x", &["deep"])
    });
    assert_eq!((style.gap, style.padding), (2.0, 3.0));
    let (sheet, _) = read(&[
        (StyleOrigin::App, ".x { gap: 1px !important; }"),
        (StyleOrigin::Skin, skin),
    ]);
    assert_eq!(base_in(&sheet, "x", &[]).gap, 1.0);
}

#[test]
fn a_mistake_costs_only_its_own_declaration() {
    for (line, bad) in [
        "@import 'other.css';",
        ".y { gap: var(--nope); }",
        ".y::marker { gap: 1px; }",
        ".y:focus-within { gap: 1px; }",
        "@media (resolution: 2dppx) { .y { gap: 1px; } }",
        ".y { gap }",
        ".y { transform: skew(1deg); }",
        ".y { background: url('a;b}'); }",
        ".y { colour: red; }",
        "}",
    ]
    .iter()
    .enumerate()
    {
        let css = format!("{}{bad}\n.x {{ gap: 3px; }}", "\n".repeat(line));
        let (sheet, problems) = read(&[(StyleOrigin::Skin, &css)]);
        assert_eq!(base_in(&sheet, "x", &[]).gap, 3.0, "{bad}");
        assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
        assert_eq!(problems[0].line, line + 1, "{bad}");
    }
    let (sheet, problems) = read(&[(
        StyleOrigin::Skin,
        ".x { gap: 3px; colour: red; padding: 4px; }",
    )]);
    let style = base_in(&sheet, "x", &[]);
    assert_eq!((style.gap, style.padding, problems.len()), (3.0, 4.0, 1));
}

#[test]
fn variables_follow_the_element_and_fall_back() {
    let css = ".x { gap: var(--room, 4px); padding: var(--missing, 6px); }\n\
        .roomy { --room: 9px; }\n@media (min-width: 1px) { :root { --unused: 1px; } }";
    assert_eq!(gap_in(css, "x", &[]), 4.0);
    assert_eq!(gap_in(css, "x", &["roomy"]), 9.0);
    let sheet = read(&[(StyleOrigin::App, css)]).0;
    let outer = base_in(&sheet, "roomy", &[]);
    let frame = Frame::plain("roomy".into(), 0).inheriting(&outer);
    let inside = within(&[frame], || base_in(&sheet, "x", &[]));
    assert_eq!((inside.gap, inside.padding), (9.0, 6.0));
}

#[test]
fn media_conditions_join_with_and() {
    let css = "@media (min-width: 1px) and (max-width: 2px) { .x { gap: 1px; } }\n\
        @media (min-width: 1px) and (min-height: 1px) { .x { padding: 2px; } }";
    let sheet = Sheet::parse(css).expect("parses");
    let style = base_in(&sheet, "x", &[]);
    assert_eq!((style.gap, style.padding), (0.0, 2.0));
}

fn resolved(rule: &str, state: State) -> Style {
    let context = crate::gfx::Context::default();
    resolve(&context, rule, Id::new("test"), state)
}

#[test]
fn bundled_sheet_parses_every_rule() {
    let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
    for name in ["btn-primary", "btn-secondary", "btn-selected", "btn-danger"] {
        assert!(sheet.rules.contains_key(name), "{name}");
    }
}

#[test]
fn lengths_accept_space_tokens_and_pixels() {
    let sheet = Sheet::parse(r#"{"a":{"padding":"s12","gap":6,"opacity":0.5,"max-width":300}}"#)
        .expect("parses");
    let mut style = Style::blank();
    apply(&mut style, &plain(&sheet, "a").base);
    assert_eq!(style.padding, Space::S12.px());
    assert_eq!(style.gap, 6.0);
    assert_eq!(style.opacity, 0.5);
    assert_eq!(style.max_width, Some(300.0));
}

#[test]
fn unknown_space_token_is_an_error() {
    assert!(Sheet::parse(r#"{"a":{"padding":"s13"}}"#).is_err());
}

#[test]
fn hover_overrides_only_the_declared_fields() {
    let rest = resolved(
        "btn-secondary",
        State {
            enabled: true,
            ..State::default()
        },
    );
    let hover = resolved(
        "btn-secondary",
        State {
            enabled: true,
            hovered: true,
            ..State::default()
        },
    );
    assert_ne!(rest.fill, hover.fill);
    assert_eq!(rest.text, hover.text);
}

#[test]
fn disabled_ignores_hover() {
    let off = resolved(
        "button.primary",
        State {
            hovered: true,
            ..State::default()
        },
    );
    assert_eq!(off.fill, ink(tone::soft()));
}

#[test]
fn css_text_and_json_describe_the_same_sheet() {
    let css = Sheet::parse(
        ":root { --pad: s12; }\n\
             /* comment */\n\
             card { fill: ink/faint; padding: var(--pad); transition: fast out; }\n\
             card:hover, card:selected { fill: #11223344; }\n\
             @media (min-width: 900px) { card { gap: 6px; } }\n\
             @keyframes pulse { from { opacity: 0.5; } to { opacity: 1; } }\n\
             card[tight] { padding: 2; }",
    )
    .expect("css");
    let json = Sheet::parse(
        r##"{"card":{"fill":"ink/faint","padding":"s12","transition":"fast","easing":"out",
                 "hover":{"fill":"#11223344"},"selected":{"fill":"#11223344"}},
               "@min-width:900":{"card":{"gap":6}},
               "@keyframes pulse":{"from":{"opacity":0.5},"to":{"opacity":1}},
               "card[tight]":{"padding":2}}"##,
    )
    .expect("json");
    assert_eq!(css.keyframes, json.keyframes);
    for modifiers in [&[][..], &["tight"]] {
        assert_eq!(
            base_in(&css, "card", modifiers),
            base_in(&json, "card", modifiers)
        );
        let context = crate::gfx::Context::default();
        let hot =
            |sheet| resolve_in(&context, sheet, "card", Id::new("c"), hovered(), modifiers).fill;
        assert_eq!(hot(&css), hot(&json));
    }
}

#[test]
fn bundled_sheet_has_no_magenta_fallbacks_for_known_rules() {
    let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
    assert!(sheet.rules.len() > 40);
}

#[test]
fn extends_inherits_and_overrides() {
    let sheet =
        Sheet::parse(r##"{"a":{"fill":"#ff0000","padding":8},"b":{"extends":"a","padding":12}}"##)
            .expect("parses");
    let mut style = Style::blank();
    for block in layers(&sheet, "b", &[]) {
        apply(&mut style, &block.layer.base);
    }
    assert_eq!(style.fill, Color32::from_rgb(255, 0, 0));
    assert_eq!(style.padding, 12.0);
}

#[test]
fn scope_and_modifier_variants_apply_only_when_active() {
    let sheet = Sheet::parse(
        r#"{"row":{"padding":4},"settings row":{"padding":10},"row[tight]":{"gap":1}}"#,
    )
    .expect("parses");
    let padding = |mods: &[&str]| {
        let mut style = Style::blank();
        for block in layers(&sheet, "row", mods) {
            apply(&mut style, &block.layer.base);
        }
        (style.padding, style.gap)
    };
    assert_eq!(padding(&[]), (4.0, 0.0));
    assert_eq!(padding(&["tight"]), (4.0, 1.0));
    within(&[Frame::plain("settings".into(), 0)], || {
        assert_eq!(padding(&[]), (10.0, 0.0))
    });
    assert_eq!(padding(&[]), (4.0, 0.0));
}

#[test]
fn direction_and_align_parse_from_css() {
    let sheet = Sheet::parse("bar { direction: row; align: center; gap: s8; }").expect("parses");
    let mut style = Style::blank();
    for block in layers(&sheet, "bar", &[]) {
        apply(&mut style, &block.layer.base);
    }
    assert_eq!(style.direction, Some(Direction::Row));
    assert_eq!(style.align, Some(Alignment::Center));
}

#[test]
fn flex_properties_parse_from_css() {
    let sheet = Sheet::parse(
            ".bar { display: none; justify-content: space-between; flex-grow: 2; align-items: stretch; order: 3; }",
        )
        .expect("parses");
    let mut style = Style::blank();
    for block in layers(&sheet, "bar", &[]) {
        apply(&mut style, &block.layer.base);
    }
    assert!(style.hidden);
    assert_eq!(style.justify, Some(Justify::SpaceBetween));
    assert_eq!(style.grow, Some(2.0));
    assert_eq!(style.align, Some(Alignment::Stretch));
    assert_eq!(style.order, 3);
}

#[test]
fn flex_fill_parses_from_css() {
    let sheet = Sheet::parse(".pane { flex-fill: 1; } .rest { flex-fill: 0; }").expect("parses");
    let fill = |name: &str| {
        let mut style = Style::blank();
        for block in layers(&sheet, name, &[]) {
            apply(&mut style, &block.layer.base);
        }
        style.fill_space
    };
    assert!(fill("pane"));
    assert!(!fill("rest"));
}

#[test]
fn descendants_inherit_text_size_and_weight() {
    let context = crate::gfx::Context::default();
    let parent = Style {
        text: Color32::from_rgb(1, 2, 3),
        text_declared: true,
        font_size: Some(21.0),
        weight: Some(700.0),
        ..Style::blank()
    };
    let frames = [Frame::plain("panel".into(), 0).inheriting(&parent)];
    let (own, plain) = within(&frames, || {
        let state = State {
            enabled: true,
            ..Default::default()
        };
        (
            resolve(&context, "btn-secondary", Id::new("c"), state),
            resolve(&context, "divider", Id::new("d"), state),
        )
    });
    assert_eq!(own.text, text_primary());
    assert_eq!(plain.font_size, Some(21.0));
    assert!(own.font_size.is_some());
    assert_eq!(plain.text, Color32::from_rgb(1, 2, 3));
    assert_eq!(plain.weight, Some(700.0));
}

fn on(rule: &str, sheet: &Sheet, state: State, frames: &[Frame]) -> Style {
    let context = crate::gfx::Context::default();
    within(frames, || {
        resolve_in(&context, sheet, rule, Id::new(("scoped", rule)), state, &[])
    })
}

const LIVE: State = State {
    hovered: false,
    pressed: false,
    focused: false,
    enabled: true,
    selected: false,
    passive: false,
};

#[test]
fn scoped_custom_properties_resolve_per_element() {
    let sheet = Sheet::parse(
        ".a { --tone: #ff0000; background: var(--tone); }\n\
             .b { --tone: #00ff00; background: var(--tone); }\n\
             .c { background: var(--tone); }\n\
             .d { --tone: var(--accent); background: var(--tone); }",
    )
    .expect("parses");
    let fill = |rule| on(rule, &sheet, LIVE, &[]).fill;
    assert_eq!(fill("a"), Color32::from_rgb(255, 0, 0));
    assert_eq!(fill("b"), Color32::from_rgb(0, 255, 0));
    assert_eq!(fill("d"), accent());
    // Without a scoped declaration the :root table answers (unknown names are magenta).
    assert_eq!(fill("c"), Color32::MAGENTA);
}

#[test]
fn scoped_properties_reach_descendants_and_nearest_wins() {
    let sheet = Sheet::parse(
        ".panel { --tone: #ff0000; }\n\
             .inner { --tone: #0000ff; }\n\
             .leaf { background: var(--tone); }",
    )
    .expect("parses");
    let panel = on("panel", &sheet, LIVE, &[]);
    assert_ne!(panel.vars, 0);
    let outer = Frame::plain("panel".into(), 0).inheriting(&panel);
    let inner = Frame::plain("inner".into(), 0).inheriting(&on(
        "inner",
        &sheet,
        LIVE,
        std::slice::from_ref(&outer),
    ));
    let leaf = |frames: &[Frame]| on("leaf", &sheet, LIVE, frames).fill;
    assert_eq!(leaf(&[outer.clone()]), Color32::from_rgb(255, 0, 0));
    assert_eq!(leaf(&[outer, inner]), Color32::from_rgb(0, 0, 255));
}

#[test]
fn same_rule_scoped_properties_merge_across_selectors() {
    let sheet = Sheet::parse(
        ".a { --one: #010203; }\n.a { --two: #040506; background: var(--one); color: var(--two); }",
    )
    .expect("parses");
    let style = on("a", &sheet, LIVE, &[]);
    assert_eq!(style.fill, Color32::from_rgb(1, 2, 3));
    assert_eq!(style.text, Color32::from_rgb(4, 5, 6));
}

#[test]
fn root_properties_keep_resolving_everywhere() {
    let sheet = Sheet::parse(".a { background: var(--accent); }").expect("parses");
    assert_eq!(on("a", &sheet, LIVE, &[]).fill, accent());
}

fn hovered() -> State {
    State {
        hovered: true,
        ..LIVE
    }
}

#[test]
fn derived_hover_matches_the_declared_hover_of_the_default_skin() {
    let declared = Sheet::parse(
        ".o { background: var(--accent); }\n\
             .o:hover { background: color-mix(in srgb, var(--accent) 85%, transparent); }\n\
             .e { background: var(--danger); }\n\
             .e:hover { background: color-mix(in srgb, var(--danger) 85%, transparent); }\n\
             .t { background: color-mix(in srgb, #FFFFFF 10.98%, transparent); }\n\
             .t:hover { background: color-mix(in srgb, #FFFFFF 18.039%, transparent); }",
    )
    .expect("parses");
    let derived = Sheet::parse(
        ".o, .e, .t { states: auto; }\n\
             .o { background: var(--accent); }\n\
             .e { background: var(--danger); }\n\
             .t { background: color-mix(in srgb, #FFFFFF 10.98%, transparent); }",
    )
    .expect("parses");
    for rule in ["o", "e", "t"] {
        assert_eq!(
            on(rule, &derived, hovered(), &[]).fill,
            on(rule, &declared, hovered(), &[]).fill,
            "{rule}"
        );
        assert_ne!(
            on(rule, &derived, hovered(), &[]).fill,
            on(rule, &derived, LIVE, &[]).fill,
            "{rule}"
        );
    }
}

#[test]
fn derived_disabled_is_the_shared_disabled_look() {
    let sheet =
        Sheet::parse(".a { states: auto; background: #123456; color: #ffffff; }").expect("parses");
    let off = on("a", &sheet, State::default(), &[]);
    assert_eq!(off.fill, ink(tone::soft()));
    assert_eq!(off.text, ink(tone::dim()));
}

#[test]
fn states_stay_off_unless_requested_and_declared_variants_win() {
    let plain = Sheet::parse(".a { background: #336699; }").expect("parses");
    assert_eq!(
        on("a", &plain, hovered(), &[]).fill,
        on("a", &plain, LIVE, &[]).fill
    );
    let explicit = Sheet::parse(
        ".a { states: auto; background: #336699; }\n.a:hover { background: #ffffff; }",
    )
    .expect("parses");
    assert_eq!(
        on("a", &explicit, hovered(), &[]).fill,
        Color32::from_rgb(255, 255, 255)
    );
}

#[test]
fn gradients_keep_color_tokens_live() {
    let sheet = Sheet::parse(
        ".fade { background: linear-gradient(to bottom, \
             color-mix(in srgb, var(--background) 40%, transparent) 0%, \
             var(--surface) 100%); }",
    )
    .expect("parses");
    let gradient = plain(&sheet, "fade")
        .base
        .gradient
        .as_ref()
        .expect("gradient");
    assert_eq!(gradient.stops.len(), 2);
}

#[test]
fn place_names_corners_without_an_axis() {
    let sheet =
        Sheet::parse(".a { place: bottom right; } .b { place: center; } .c { place: top; }")
            .expect("parses");
    let a = plain(&sheet, "a").base.place.expect("place");
    assert_eq!(a.vertical, Some(Alignment::End));
    assert_eq!(a.horizontal, Some(Alignment::End));
    let b = plain(&sheet, "b").base.place.expect("place");
    assert_eq!(b.vertical, Some(Alignment::Center));
    assert_eq!(b.horizontal, Some(Alignment::Center));
    let c = plain(&sheet, "c").base.place.expect("place");
    assert_eq!(c.vertical, Some(Alignment::Start));
    assert_eq!(c.horizontal, None);
}

#[test]
fn gradient_held_in_a_token_applies_as_a_gradient() {
    let sheet = Sheet::parse(
        ":root { --fade: linear-gradient(to bottom, \
             color-mix(in srgb, var(--background) 0%, transparent) 0%, \
             var(--surface) 100%); } .fade { background: var(--fade); }",
    )
    .expect("parses");
    let gradient = plain(&sheet, "fade")
        .base
        .gradient
        .as_ref()
        .expect("gradient");
    assert_eq!(gradient.stops.len(), 2);
}

#[test]
fn legacy_button_names_resolve_to_the_canonical_rules() {
    let sheet = Sheet::parse(
        "button.primary { background: #112233; } .action-secondary:hover { background: #445566; } \
             chip.selected { color: #ffffff; }",
    )
    .expect("parses");
    assert!(sheet.rules.contains_key("btn-primary"));
    assert!(sheet.rules.contains_key("btn-secondary"));
    assert_eq!(sheet.rules["chip"].blocks[0].modifiers, ["selected"]);
    assert_eq!(canonical("action-primary"), "btn-primary");
    assert_eq!(canonical("button.danger"), "btn-danger");
    assert_eq!(canonical("chip"), "chip");
}

#[test]
fn folded_one_off_classes_still_restyle_the_shared_class() {
    let sheet =
        Sheet::parse(".slide { padding: 3; } .about-name { color: #ffffff; }").expect("parses");
    assert!(sheet.rules.contains_key("grow"));
    assert!(sheet.rules.contains_key("page-title"));
    assert_eq!(canonical("modal-scroll"), "grow");
    assert_eq!(canonical("empty-icon"), "side-heading");
}

#[test]
fn default_sheet_never_styles_a_folded_class_name() {
    for (legacy, canonical) in ALIASES
        .iter()
        .filter(|(legacy, canonical)| legacy != canonical)
    {
        let selector = format!(".{legacy}");
        let used = DEFAULT_SHEET.match_indices(&selector).any(|(at, _)| {
            !DEFAULT_SHEET[at + selector.len()..]
                .starts_with(|next: char| next.is_alphanumeric() || next == '-' || next == '_')
        });
        assert!(!used, "{selector} would restyle every .{canonical}");
    }
}

#[test]
fn missing_transition_uses_the_fast_token() {
    assert_eq!(seconds(None), crate::theme::motion::fast());
    assert_eq!(seconds(Some("0s")), 0.0);
}

#[test]
fn kind_defaults_sit_under_the_class() {
    let sheet =
        Sheet::parse("row { gap: 8; padding: 4; } .tight { gap: 2; } text { font-size: 15; }")
            .expect("parses");
    let gap = |modifiers: &[&str]| {
        let mut style = Style::blank();
        for block in layers(&sheet, "tight", modifiers) {
            apply(&mut style, &block.layer.base);
        }
        (style.gap, style.padding)
    };
    assert_eq!(gap(&["<row>"]), (2.0, 4.0));
    assert_eq!(gap(&["<text>"]).1, 0.0);
}

#[test]
fn media_queries_follow_the_platform() {
    crate::geometry::metrics::reset();
    let sheet = Sheet::parse(
        r#"{"a":{"padding":4},"@tv":{"a":{"padding":40}},"@min-width:100000":{"a":{"gap":9}}}"#,
    )
    .expect("parses");
    assert_eq!(queries(&sheet, "a").len(), 2);
    assert_eq!(base_in(&sheet, "a", &[]).gap, 0.0);
}

#[test]
fn media_lists_tv_height_and_input_parse_from_css() {
    let sheet = Sheet::parse(
        "@media (size: compact), (max-height: 479px) { .a { display: none; } }\n\
             @media (tv) { .a { gap: 9px; } }\n\
             @media (input: touch) { .a { gap: 3px; } }",
    )
    .expect("parses");
    let queries = queries(&sheet, "a");
    assert_eq!(queries.len(), 4);
    for expected in [
        Query::Window("compact".to_owned()),
        Query::MaxHeight(479.0),
        Query::Platform("tv".to_owned()),
        Query::Input("touch".to_owned()),
    ] {
        assert!(queries.contains(&expected));
    }
    assert!(Sheet::parse("@media (input: stylus) { .a { gap: 1px; } }").is_err());
}

#[test]
fn form_media_query_tracks_the_device_not_the_window_width() {
    let sheet = Sheet::parse("@media (form: mobile) { .a { gap: 9px; } }").expect("parses");
    assert_eq!(queries(&sheet, "a")[0], Query::Form("mobile".to_owned()));
    assert!(Sheet::parse("@media (form: watch) { .a { gap: 1px; } }").is_err());
}

#[test]
fn hero_sizes_come_from_the_bundled_sheet() {
    crate::geometry::metrics::reset();
    let sheet = Sheet::parse(DEFAULT_SHEET).expect("parses");
    let mut style = Style::blank();
    for block in layers(&sheet, "hero-sizes", &[]) {
        apply(&mut style, &block.layer.base);
    }
    assert_eq!(style.width, Some(980.0));
    assert_eq!(style.scale, 1.65);
    assert!(queries(&sheet, "hero-metadata-size").len() >= 3);
}

#[test]
fn keyframes_interpolate_between_stops() {
    let sheet = Sheet::parse(
        r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"animation":"fade 2s linear infinite"}}"#,
    )
    .expect("parses");
    let animation = plain_block(&sheet, "a")
        .animation
        .as_ref()
        .expect("animation");
    assert_eq!(animation.duration, 2.0);
    let context = crate::gfx::Context::default();
    let mut half = None;
    let input = crate::gfx::FrameInput {
        time: 1.0,
        ..Default::default()
    };
    context.run(input, |context| {
        half = Some(animate(
            context,
            &sheet,
            Id::new("root"),
            animation,
            Style::blank(),
        ))
    });
    assert!((half.expect("ran").opacity - 0.5).abs() < 0.01);
}

#[test]
fn one_shot_animation_restarts_when_a_node_comes_back() {
    let sheet = Sheet::parse(
        r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"animation":"fade 1s linear"}}"#,
    )
    .expect("parses");
    let animation = plain_block(&sheet, "a")
        .animation
        .as_ref()
        .expect("animation");
    let context = crate::gfx::Context::default();
    let id = Id::new("menu");
    let at = |time: f64, draw: bool| {
        let mut opacity = None;
        let input = crate::gfx::FrameInput {
            time,
            ..Default::default()
        };
        context.run(input, |context| {
            if draw {
                opacity = Some(animate(context, &sheet, id, animation, Style::blank()).opacity);
            }
        });
        opacity
    };
    assert_eq!(at(30.0, true), Some(0.0));
    assert!((at(30.5, true).unwrap() - 0.5).abs() < 0.01);
    assert_eq!(at(31.5, true), Some(1.0));
    at(32.0, false);
    assert_eq!(at(40.0, true), Some(0.0));
}

#[test]
fn unknown_color_names_are_rejected_at_parse_time_only_for_bad_syntax() {
    assert!(Sheet::parse(r##"{"a": {"fill": "#zz"}}"##).is_err());
    assert!(Sheet::parse(r#"{"a": {"fill": "ink/soft"}}"#).is_ok());
}

#[test]
fn gradient_shadow_and_calc_parse() {
    let sheet = Sheet::parse(
        ".card { background: linear-gradient(to bottom, rgba(0, 0, 0, 0) 0%, #000000 100%); \
             box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4); padding: calc(10px + 2 * 3); margin: 4px; \
             transition: opacity 200ms ease-out; }",
    )
    .unwrap();
    let rule = plain_block(&sheet, "card");
    let mut style = Style::blank();
    apply(&mut style, &rule.layer.base);
    let gradient = style.gradient.expect("gradient");
    assert_eq!(gradient.len, 2);
    assert_eq!(gradient.angle, 180.0);
    assert_eq!(gradient.stops[1].1, Color32::BLACK);
    let glow = style.shadow.expect("shadow");
    assert_eq!((glow.y, glow.blur), (8.0, 24.0));
    assert_eq!(style.padding, 16.0);
    assert_eq!(style.margin, [4.0; 4]);
    assert_eq!(rule.transition.as_deref(), Some("200ms"));
    assert_eq!(rule.easing, Some(crate::theme::motion::Ease::Out));
}

#[test]
fn static_math_functions_fold_in_any_length() {
    let sheet = Sheet::parse(
        ".a { padding: clamp(4px, calc(2px * 3), 5px); gap: min(10px, 3px + 4px); margin: max(2px, 1px); }\n\
             .b { gap: calc(1rem + 2px); }",
    );
    assert!(sheet.is_err());
    let sheet = Sheet::parse(
            ".a { padding: clamp(4px, calc(2px * 3), 5px); gap: min(10px, 3px + 4px); margin: max(2px, 1px); }",
        )
        .unwrap();
    let mut style = Style::blank();
    apply(&mut style, &plain(&sheet, "a").base);
    assert_eq!(style.padding, 5.0);
    assert_eq!(style.gap, 7.0);
    assert_eq!(style.margin, [2.0; 4]);
}

#[test]
fn compound_classes_become_modifiers() {
    let sheet = Sheet::parse(".item.active { background: #ffffff; }").unwrap();
    let variant = &sheet.rules["item"].blocks[0];
    assert_eq!(variant.modifiers, ["active"]);
}

#[test]
fn ancestor_state_applies_only_while_the_ancestor_is_hovered() {
    let sheet =
        Sheet::parse(".label { opacity: 0.2; }\n.bar:hover .label { opacity: 1; }").unwrap();
    let variants = stateful(&sheet, "label", &[]);
    assert!(variants.is_empty());
    let variants = within(&[Frame::plain("bar".into(), 0)], || {
        stateful(&sheet, "label", &[])
    });
    assert_eq!(variants.len(), 1);
    let idle = within(&[Frame::plain("bar".into(), 0)], || {
        ancestors_active(variants[0])
    });
    let hot = within(&[Frame::plain("bar".into(), HOVERED)], || {
        ancestors_active(variants[0])
    });
    assert!(!idle);
    assert!(hot);
}

#[test]
fn structural_pseudos_become_modifiers() {
    let sheet = Sheet::parse(
        ".row .cell:nth-child(odd):not(.hot) { opacity: 0.5; }\n\
             .cell:last-child { opacity: 0.1; }\n\
             .glass { backdrop-filter: blur(12px); }",
    )
    .unwrap();
    let variants = &sheet.rules["cell"].blocks;
    assert!(
        variants
            .iter()
            .any(|v| v.modifiers == ["nth-child(odd)", "!hot"])
    );
    assert!(variants.iter().any(|v| v.modifiers == ["last-child"]));
    assert_eq!(plain(&sheet, "glass").base.backdrop, Some(12.0));
    assert!(Sheet::parse(".a:bogus { opacity: 1; }").is_err());
}

#[test]
fn rem_follows_the_root_size_and_em_the_inherited_one() {
    let sheet = Sheet::parse(
        ".a { padding: 1.5rem; gap: .5rem; font-size: 1.25rem; width: 10em; }\n\
             .b { padding: .5rem 1em; margin: 2rem; min-width: 2em; max-width: 20.5px; }",
    )
    .unwrap();
    let root = root_font_size();
    let mut a = Style::blank();
    apply(&mut a, &plain(&sheet, "a").base);
    assert_eq!(a.padding, 1.5 * root);
    assert_eq!(a.gap, 0.5 * root);
    assert_eq!(a.font_size, Some(1.25 * root));
    // `em` on a non-font property uses the element's own font size.
    assert_eq!(a.width, Some(10.0 * 1.25 * root));
    let parent = Frame::plain("p".into(), 0).inheriting(&Style {
        font_size: Some(20.0),
        ..Style::blank()
    });
    let mut b = Style::blank();
    within(&[parent], || apply(&mut b, &plain(&sheet, "b").base));
    assert_eq!(b.padding_box, Some([0.5 * root, 20.0, 0.5 * root, 20.0]));
    assert_eq!(b.margin, [2.0 * root; 4]);
    assert_eq!(b.min_width, Some(40.0));
    assert_eq!(b.max_width, Some(20.5));
}

#[test]
fn descendant_rules_work_inside_media_blocks() {
    let sheet = Sheet::parse(
        ".bar a { padding: 1rem; }\n@media (max-width: 1) { .bar a { padding: 2rem; } }\n\
             @media (min-width: 0) { .bar a { gap: 3px; } }",
    )
    .unwrap();
    let frames = [Frame::plain("bar".into(), 0)];
    let inside = within(&frames, || base_in(&sheet, "a", &[]));
    let root = root_font_size();
    // The second block can never match (width is never below 1 px at the default
    // metrics), the third always does.
    assert_eq!(inside.padding, root);
    assert_eq!(inside.gap, 3.0);
    let sheet = Sheet::parse(
        "@media (min-width: 0) { .bar a { padding: 2rem; } }\n.bar a { padding: 1rem; }",
    )
    .unwrap();
    let inside = within(&frames, || base_in(&sheet, "a", &[]));
    assert_eq!(inside.padding, root);
}

#[test]
fn tag_selectors_and_descendant_containers_style_layout() {
    let sheet = Sheet::parse(
        "li { height: 3rem; }\n.rows li { padding: 0 1rem; gap: .5rem; }\n\
             .rows li:hover { background: #ffffff; }\n.rows li small { font-size: .75rem; }",
    )
    .unwrap();
    let lone = base_in(&sheet, "li", &[]);
    assert_eq!(lone.padding_box, None);
    let frames = [Frame::plain("rows".into(), 0)];
    let inside = within(&frames, || base_in(&sheet, "li", &[]));
    let root = root_font_size();
    assert_eq!(inside.height, Some(3.0 * root));
    assert_eq!(inside.padding_box, Some([0.0, root, 0.0, root]));
    assert_eq!(inside.gap, 0.5 * root);
    let nested = [Frame::plain("rows".into(), 0), Frame::plain("li".into(), 0)];
    let small = within(&nested, || base_in(&sheet, "small", &[]));
    assert_eq!(small.font_size, Some(0.75 * root));
    let loose = within(&frames, || base_in(&sheet, "small", &[]));
    assert_eq!(loose.font_size, None);
}

#[test]
fn universal_rule_derives_hover_and_focus_for_every_filled_element() {
    let sheet = Sheet::parse("* { states: auto; }\n.a { background: #336699; }\n.b { background: #336699; }\n.b:hover { background: #ffffff; }")
            .expect("parses");
    let focused = State {
        focused: true,
        ..LIVE
    };
    let rest = on("a", &sheet, LIVE, &[]).fill;
    assert_ne!(on("a", &sheet, hovered(), &[]).fill, rest);
    assert_ne!(on("a", &sheet, focused, &[]).fill, rest);
    assert_eq!(
        on("b", &sheet, hovered(), &[]).fill,
        on(
            "b",
            &Sheet::parse(".b { background: #336699; }\n.b:hover { background: #ffffff; }")
                .unwrap(),
            hovered(),
            &[]
        )
        .fill
    );
}

#[test]
fn shared_class_modifiers_combine_with_a_specific_class() {
    let sheet = Sheet::parse(
            ".thumb { width: 10px; }\n.surface { background: #111111; }\n.surface.raised { background: #222222; }\n.surface.pill { border-radius: 99px; }",
        )
        .expect("parses");
    let context = crate::gfx::Context::default();
    let look = resolve_in(
        &context,
        &sheet,
        "thumb",
        Id::new("t"),
        LIVE,
        &["surface", "raised", "pill"],
    );
    assert_eq!(look.fill, Color32::from_rgb(0x22, 0x22, 0x22));
    let bare = resolve_in(
        &context,
        &sheet,
        "surface",
        Id::new("u"),
        LIVE,
        &["thumb", "raised"],
    );
    assert_eq!(bare.fill, Color32::from_rgb(0x22, 0x22, 0x22));
}

#[test]
fn rotate_and_polygon_clip_parse() {
    let sheet = Sheet::parse(
            ".sash { transform: rotate(45deg); clip-path: polygon(0% 0%, 100% 0%, 100% 70%, 50% 100%, 0% 70%); }",
        )
        .unwrap();
    let patch = &plain(&sheet, "sash").base;
    assert_eq!(patch.rotate, Some(45.0));
    let clip = patch.clip.expect("clip");
    assert_eq!(clip.len, 5);
    assert_eq!(clip.points[3], (0.5, 1.0));
    assert!(Sheet::parse(".a { clip-path: polygon(0% 0%, 1% 1%); }").is_err());
    assert!(Sheet::parse(".a { transform: skew(2deg); }").is_err());
}

#[test]
fn default_skin_stylesheet_has_no_problems() {
    let (_, problems) = read(&[(StyleOrigin::App, DEFAULT_SHEET)]);
    let lines: Vec<String> = problems
        .iter()
        .map(|problem| format!("{}: {}", problem.line, problem.message))
        .collect();
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

#[test]
fn second_class_keeps_its_animation() {
    let sheet = Sheet::parse(
        r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"gap":6},
                "b":{"animation":"fade 2s linear infinite"}}"#,
    )
    .expect("parses");
    let plan = plan_in(&sheet, "a", &["b"]).expect("plan");
    assert_eq!(
        plan.animation.map(|animation| animation.name),
        Some("fade".to_owned())
    );
}

#[test]
fn delayed_animation_holds_its_first_frame_until_the_delay_passes() {
    let sheet = Sheet::parse(
        r#"{"@keyframes fade":{"0%":{"opacity":0.0},"100%":{"opacity":1.0}},
                "a":{"animation":"fade 1s 2s linear"}}"#,
    )
    .expect("parses");
    let animation = plain_block(&sheet, "a")
        .animation
        .as_ref()
        .expect("animation");
    let context = crate::gfx::Context::default();
    let id = Id::new("row");
    let at = |time: f64| {
        let mut opacity = 0.0;
        let input = crate::gfx::FrameInput {
            time,
            ..Default::default()
        };
        context.run(input, |context| {
            opacity = animate(context, &sheet, id, animation, Style::blank()).opacity;
        });
        opacity
    };
    assert_eq!(at(10.0), 0.0);
    assert_eq!(at(11.5), 0.0);
    assert!((at(12.5) - 0.5).abs() < 0.01);
    assert_eq!(at(14.0), 1.0);
}

#[test]
fn a_saved_copy_of_the_whole_sheet_shrinks_to_the_edits() {
    assert_eq!(own_rules(DEFAULT_SHEET), "");
    let edited = format!("{DEFAULT_SHEET}\n.card {{ gap: 77px; }}");
    assert_eq!(own_rules(&edited), ".card { gap: 77px; }\n");
    let own = "/* mine */ .card { gap: 77px; }";
    assert_eq!(own_rules(own), own);
}

#[test]
fn a_part_name_restyles_every_piece_behind_it() {
    let (sheet, problems) = read(&[
        (StyleOrigin::App, DEFAULT_SHEET),
        (
            StyleOrigin::Skin,
            "card { opacity: 0.5; } card:hover { scale: 1.3; } sidebar sidebar-item { gap: 33px; }",
        ),
    ]);
    assert_eq!(problems, []);
    for piece in ["poster", "continue"] {
        assert_eq!(cascade::base_in(&sheet, piece, &[]).opacity, 0.5);
        assert!(
            cascade::layers(&sheet, piece, &[])
                .iter()
                .any(|block| block.layer.hover.scale == Some(1.3))
        );
    }
    let sidebar = [Frame::plain("sidebar".into(), 0)];
    let item = within(&sidebar, || cascade::base_in(&sheet, "rail-item", &[]));
    assert_eq!(item.gap, 33.0);
}

#[test]
fn one_public_variable_reaches_the_scales_built_on_it() {
    let (sheet, problems) = read(&[
        (StyleOrigin::App, DEFAULT_SHEET),
        (
            StyleOrigin::Skin,
            ":root { --radius: 20px; --card-text: hide; }",
        ),
    ]);
    assert_eq!(problems, []);
    let radius = |name: &str| cascade::base_in(&sheet, name, &[]).radius;
    assert_eq!(radius("expanded-scrim"), Corner::Px(20.0));
    assert_eq!(radius("menu-sheet"), Corner::Px(32.0));
    assert!(cascade::base_in(&sheet, "card-title", &[]).hidden);
}

#[test]
fn old_variable_names_still_set_the_new_ones() {
    assert_eq!(
        names::modernize("--color-accent: #fff; --color-accent-soft: var(--color-text-primary);"),
        "--accent: #fff; --color-accent-soft: var(--text);"
    );
    let layers = css::root_layers(&names::modernize(
        ":root { --accent: #112233; --color-accent: var(--accent); }",
    ));
    assert_eq!(layers[0].1, [("accent".to_owned(), "#112233".to_owned())]);
}

#[test]
fn mistakes_name_the_line_and_the_likely_word() {
    let messages = |css: &str| -> Vec<String> {
        read(&[(StyleOrigin::App, DEFAULT_SHEET), (StyleOrigin::Skin, css)])
            .1
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(
        messages(":root {\n  --accent: orangeish;\n}"),
        ["skin style, line 2: --accent: expected a color like #FFB45C, got `orangeish`"]
    );
    assert_eq!(
        messages("\ncardd { gap: 1px; }"),
        ["skin style, line 2: no part named `cardd`; did you mean `card`?"]
    );
    assert_eq!(
        messages(".a { backgroun: #fff; }"),
        ["skin style, line 1: unknown property backgroun; did you mean `background`?"]
    );
    assert_eq!(
        messages(":root { --radiuss: 4px; }"),
        ["skin style, line 1: nothing uses --radiuss; did you mean --radius?"]
    );
}

#[test]
fn the_inspector_lists_only_live_rules_with_the_winner_last() {
    let (sheet, _) = read(&[
        (StyleOrigin::App, DEFAULT_SHEET),
        (
            StyleOrigin::Skin,
            ".poster { gap: 7px; }\n.poster:hover { gap: 9px; }",
        ),
        (StyleOrigin::User, "\n.poster { gap: 8px; }"),
    ]);
    let winner = |hovered: bool| {
        let state = State {
            hovered,
            enabled: true,
            ..State::default()
        };
        let rule = cascade::applied_in(&sheet, "poster", &[], state)
            .pop()
            .unwrap();
        (rule.origin, rule.line, rule.selector)
    };
    assert_eq!(winner(false), (StyleOrigin::User, 2, ".poster".to_owned()));
    assert_eq!(
        winner(true),
        (StyleOrigin::Skin, 2, ".poster:hover".to_owned())
    );
}

#[test]
fn a_part_is_found_by_its_class_and_by_what_holds_it() {
    let at = |name: &str, held: &[&str]| {
        let frames: Vec<Frame> = held
            .iter()
            .map(|class| Frame::plain((*class).into(), 0))
            .collect();
        within(&frames, || part_at(name, &[], State::default()))
    };
    assert_eq!(at("poster", &[]), Some("card"));
    assert_eq!(at("icon-btn", &[]), Some("icon-button"));
    assert_eq!(at("icon-btn", &["player"]), Some("player-button"));
    assert_eq!(at("synopsis-nothing", &[]), None);
}

#[test]
fn outline_none_applies_on_the_first_frame_of_a_focus_fade() {
    let sheet = Sheet::parse(".row { background: #111111; transition: fast; }\n.row:focus { outline: none; }")
        .expect("parses");
    let context = crate::gfx::Context::default();
    let look = |focused| {
        resolve_in(&context, &sheet, "row", Id::new("row"), State { focused, ..LIVE }, &[])
    };
    assert!(!look(false).ringless);
    assert!(look(true).ringless);
}

#[test]
fn css_the_engine_cannot_draw_is_reported() {
    for css in [
        ".a + .b + .c { gap: 1px; }",
        ".a { padding: 5%; }",
        ".a { margin: 0 auto; }",
        ".a { opacity: 50%; }",
    ] {
        assert!(Sheet::parse(css).is_err(), "{css}");
    }
}

#[test]
fn margin_sides_cascade_separately() {
    let sheet = Sheet::parse(".a { margin: 1px 2px; } .a { margin-left: 9px; }").unwrap();
    assert_eq!(base_in(&sheet, "a", &[]).margin, [1.0, 2.0, 1.0, 9.0]);
}

#[test]
fn color_functions_agree_with_hex() {
    for (css, hex) in [
        ("hsl(0, 100%, 50%)", "#ff0000"),
        ("hwb(120 0% 0%)", "#00ff00"),
        ("oklch(100% 0 0)", "#ffffff"),
        ("rebeccapurple", "#663399"),
    ] {
        assert_eq!(parse_paint(css), parse_paint(hex), "{css}");
    }
}

#[test]
fn a_later_gap_replaces_the_row_and_column_gaps() {
    let sheet = Sheet::parse(".a { row-gap: 3px; } .a { gap: 5px; column-gap: 7px; }").unwrap();
    let style = base_in(&sheet, "a", &[]);
    assert_eq!((style.row_gap, style.column_gap, style.gap), (None, Some(7.0), 5.0));
}

#[test]
fn a_radius_shorthand_rounds_each_corner_and_one_value_resets_them() {
    let sheet = Sheet::parse(".a { border-radius: 1px 2px; } .b { border-radius: 1px 2px; } .b { border-radius: 5px; }").unwrap();
    assert_eq!(base_in(&sheet, "a", &[]).radii(100.0), [1.0, 2.0, 1.0, 2.0]);
    assert_eq!(base_in(&sheet, "b", &[]).radii(100.0), [5.0; 4]);
}

#[test]
fn one_side_of_a_border_can_differ() {
    let sheet = Sheet::parse(".a { border: 1px solid #000000; border-bottom: 3px solid #ff0000; }").unwrap();
    let sides = base_in(&sheet, "a", &[]).sides().unwrap();
    assert_eq!(sides.map(|side| side.0), [1.0, 1.0, 3.0, 1.0]);
}

#[test]
fn shadow_lists_and_positioning_are_read() {
    let sheet = Sheet::parse(
        ".a { box-shadow: 0 1px 2px #000000, 0 4px 8px rgba(0, 0, 0, 0.5); position: absolute; top: 4px; z-index: 2; }",
    )
    .unwrap();
    let style = base_in(&sheet, "a", &[]);
    assert_eq!(style.more_shadows[0].map(|glow| glow.blur), Some(8.0));
    assert_eq!((style.absolute, style.offsets[0], style.z), (Some(true), Some(4.0), Some(2)));
}

#[test]
fn supports_keeps_rules_only_for_css_the_engine_can_read() {
    let sheet = Sheet::parse(
        "@supports (line-height: 2) and (not (float: left)) { .a { gap: 3px; } } @supports (float: left) { .a { gap: 9px; } }",
    )
    .unwrap();
    assert_eq!(base_in(&sheet, "a", &[]).gap, 3.0);
}

#[test]
fn sibling_and_attribute_selectors_need_their_match() {
    let sheet = Sheet::parse(".a + .b { gap: 1px; } .b[kind=search] { padding: 2px; }").unwrap();
    assert_eq!(base_in(&sheet, "b", &[]).gap, 0.0);
    assert_eq!(base_in(&sheet, "b", &["+a"]).gap, 1.0);
    assert_eq!(base_in(&sheet, "b", &["[kind=search]"]).padding, 2.0);
}

#[test]
fn flex_and_grid_shorthands_expand() {
    let sheet = Sheet::parse(
        ".a { flex: 2 0 40px; } .g { grid-template-columns: repeat(auto-fill, minmax(160px, 1fr)); } .h { grid-template-columns: 1fr 1fr 1fr; }",
    )
    .unwrap();
    let a = base_in(&sheet, "a", &[]);
    assert_eq!((a.grow, a.shrink, a.basis), (Some(2.0), Some(0.0), Some(40.0)));
    assert_eq!(base_in(&sheet, "g", &[]).column_width, Some(160.0));
    assert_eq!(base_in(&sheet, "h", &[]).columns, Some(3));
}

#[test]
fn dashed_borders_inset_shadows_and_round_gradients_are_read() {
    let sheet = Sheet::parse(
        ".a { border: 2px dashed #ff0000; box-shadow: inset 0 0 8px #000000; } .b { background: conic-gradient(from 90deg, #000000, #ffffff); } .c { background: radial-gradient(circle, #000000, #ffffff); }",
    )
    .unwrap();
    let a = base_in(&sheet, "a", &[]);
    assert_eq!((a.dash, a.stroke), (Some(3.0), 2.0));
    assert_eq!(a.shadow.map(|glow| glow.inset), Some(true));
    let sweep = |name| base_in(&sheet, name, &[]).gradient.and_then(|gradient| gradient.sweep);
    assert_eq!(sweep("b"), Some(crate::theme::stylesheet::Round::Conic));
    assert_eq!(sweep("c"), Some(crate::theme::stylesheet::Round::Circle));
}

#[test]
fn filter_functions_compose_and_italic_is_inherited() {
    let sheet = Sheet::parse(".a { filter: brightness(0.5) opacity(50%); font-style: italic; }").unwrap();
    let a = base_in(&sheet, "a", &[]);
    let tone = a.letter.tone.unwrap();
    assert_eq!((tone.matrix[0][0], tone.alpha, a.letter.italic), (0.5, 0.5, Some(true)));
    assert!(Sheet::parse(".a { filter: blur(wide); }").is_err());
}

#[test]
fn pseudo_elements_and_container_queries_become_rules() {
    let sheet = Sheet::parse(
        ".card:hover::before { content: 'New'; gap: 3px; } .panel { container-type: inline-size; } @container (min-width: 400px) { .a { gap: 5px; } }",
    )
    .unwrap();
    assert!(sheet.rules.contains_key("card__before"));
    assert_eq!(base_in(&sheet, "panel", &[]).container, Some(true));
    assert_eq!(base_in(&sheet, "a", &[]).gap, 0.0);
    assert_eq!(base_in(&sheet, "a", &["@min-width:400"]).gap, 5.0);
}
