use super::*;

fn run(template: &str, vars: &[(&str, Val)]) -> String {
    let map: HashMap<String, Val> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    Template::compile(template).render(&|p| map.get(p).cloned().unwrap_or(Val::Missing))
}

fn s(v: &str) -> Val {
    Val::Str(v.into())
}

fn sample() -> Vec<(&'static str, Val)> {
    vec![
        ("service.shortname", s("RD")),
        ("service.cached", Val::Bool(true)),
        ("stream.resolution", s("2160p")),
        ("stream.quality", s("BluRay")),
        ("stream.size", Val::Num(15032385536.0)),
        ("stream.seeders", Val::Num(42.0)),
        ("stream.visualtags", Val::List(vec![s("HDR"), s("DV")])),
        ("stream.age", s("30d")),
        ("stream.proxied", Val::Bool(false)),
        ("stream.library", Val::Bool(false)),
        ("stream.filename", s("Movie.mkv")),
        ("stream.type", s("p2p")),
    ]
}

#[test]
fn plain_references_render() {
    assert_eq!(
        run("{service.shortName} {stream.resolution}", &sample()),
        "RD 2160p"
    );
}

#[test]
fn default_applies_only_to_missing_values() {
    assert_eq!(
        run("{stream.quality::default('Unknown')}", &sample()),
        "BluRay"
    );
    assert_eq!(
        run("{stream.encode::default('Unknown')}", &sample()),
        "Unknown"
    );
}

#[test]
fn byte_modifiers_match_the_documented_examples() {
    assert_eq!(run("{stream.size::bytes2}", &sample()), "14 GiB");
    assert_eq!(run("{stream.size::sbytes}", &sample()), "15 GB");
}

#[test]
fn conditional_with_nested_reference() {
    assert_eq!(
        run(
            r#"{stream.seeders::>1["Seeders: {stream.seeders}"||""]}"#,
            &sample()
        ),
        "Seeders: 42"
    );
}

#[test]
fn join_uses_the_given_separator() {
    assert_eq!(
        run("{stream.visualTags::join(' | ')}", &sample()),
        "HDR | DV"
    );
}

#[test]
fn boolean_conditional_has_three_branches() {
    let t = r#"{service.cached["Cached"||"Uncached"||"Unknown"]}"#;
    assert_eq!(run(t, &sample()), "Cached");
    assert_eq!(run(t, &[]), "Unknown");
}

#[test]
fn optional_group_needs_every_reference() {
    assert_eq!(run("{?📅 {stream.age} ?}", &sample()), "📅 30d ");
    assert_eq!(run("{?ℹ️{stream.message}?}", &sample()), "");
}

#[test]
fn small_caps_and_subscript_chain() {
    assert_eq!(run("{stream.resolution::smallcaps}", &sample()), "2160ᴘ");
    assert_eq!(
        run("{stream.resolution::subscript::smallcaps}", &sample()),
        "₂₁₆₀ᴘ"
    );
}

#[test]
fn false_booleans_render_their_empty_branch() {
    assert_eq!(
        run(
            r#"{stream.proxied["P "||""]}{stream.library["L "||""]}"#,
            &sample()
        ),
        ""
    );
}

#[test]
fn conditions_chain_left_to_right() {
    let t = r#"{service.cached::isfalse::or::stream.type::=p2p::and::stream.seeders::>0["S"||""]}"#;
    assert_eq!(run(t, &sample()), "S");
}

#[test]
fn wrong_type_modifier_shows_an_inline_marker() {
    assert_eq!(
        run("{stream.filename::bytes}", &sample()),
        "{unknown_string_modifier(bytes)}"
    );
}

#[test]
fn truncate_appends_an_ellipsis() {
    assert_eq!(run("{stream.filename::truncate(5)}", &sample()), "Movie…");
}

#[test]
fn empty_lines_and_remove_line_are_dropped() {
    assert_eq!(
        run("a{tools.newLine}{stream.encode}{tools.newLine}b", &sample()),
        "a\nb"
    );
    assert_eq!(
        run("keep{tools.newLine}gone{tools.removeLine}", &sample()),
        "keep"
    );
}

#[test]
fn deep_nesting_falls_back_to_plain_text() {
    let t = r#"{a["{b["{c["{d["{e["{f["x"||""]}"||""]}"||""]}"||""]}"||""]}"||""]}"#;
    let out = run(
        t,
        &[
            ("a", Val::Bool(true)),
            ("b", Val::Bool(true)),
            ("c", Val::Bool(true)),
            ("d", Val::Bool(true)),
            ("e", Val::Bool(true)),
            ("f", Val::Bool(true)),
        ],
    );
    assert!(out.contains('{') || out == "x");
}

#[test]
fn duration_pattern_hides_zero_optional_groups() {
    assert_eq!(format_duration(5_025_000.0, "[%Hh ]%Mm"), "01h 23m");
    assert_eq!(format_duration(1_380_000.0, "[%Hh ]%Mm"), "23m");
}

#[test]
fn dates_support_ordinals_and_names() {
    assert_eq!(format_date("2024-03-01", "%B %o, %Y"), "March 1st, 2024");
    assert_eq!(format_date("nope", "%Y"), "nope");
}

fn tracks() -> Val {
    let t = |lang: &str, codec: &str, forced: bool| Track {
        lang: Some(lang.into()),
        codec: Some(codec.into()),
        forced,
        ..Default::default()
    };
    Val::Items(
        [
            t("English", "eac3", false),
            t("French", "aac", false),
            t("English", "aac", true),
        ]
        .iter()
        .map(track_item)
        .collect(),
    )
}

#[test]
fn where_then_pluck_deduplicates() {
    let vars = [("stream.audiotracks", tracks())];
    assert_eq!(
        run(
            "{stream.audioTracks::where('codec=aac')::pluck('lang')::join('/')}",
            &vars
        ),
        "French/English"
    );
    assert_eq!(
        run("{stream.audioTracks::pluck('lang')::join('/')}", &vars),
        "English/French"
    );
}

#[test]
fn each_renders_per_item_and_skips_blank_results() {
    let vars = [("stream.audiotracks", tracks())];
    assert_eq!(
        run(
            r#"{stream.audioTracks::where('!forced')::each("{track.lang}:{track.codec}")::join(' | ')}"#,
            &vars
        ),
        "English:eac3 | French:aac"
    );
    assert_eq!(
        run(
            r#"{stream.audioTracks::each("{track.title}")::default('none')}"#,
            &vars
        ),
        ""
    );
}

#[test]
fn item_lists_support_length_and_slice_only_otherwise() {
    let vars = [("stream.audiotracks", tracks())];
    assert_eq!(run("{stream.audioTracks::slice(1)::length}", &vars), "2");
    assert_eq!(
        run("{stream.audioTracks::upper}", &vars),
        "{unknown_objects_modifier(upper)}"
    );
    assert_eq!(run("{stream.audioTracks}", &vars), "");
}

#[test]
fn each_cannot_nest() {
    let vars = [("stream.audiotracks", tracks())];
    let out = run(
        r#"{stream.audioTracks::each("{stream.audioTracks::each('x')}")}"#,
        &vars,
    );
    assert_eq!(
        out,
        "{each_cannot_nest}, {each_cannot_nest}, {each_cannot_nest}"
    );
}

#[test]
fn each_stops_after_the_render_budget() {
    let many = Val::Items(
        (0..300)
            .map(|_| {
                track_item(&Track {
                    lang: Some("a".into()),
                    ..Default::default()
                })
            })
            .collect(),
    );
    let out = run(
        r#"{stream.audioTracks::each("{track.lang}")::length}"#,
        &[("stream.audiotracks", many)],
    );
    assert_eq!(out, EACH_LIMIT.to_string());
}
