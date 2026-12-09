use super::*;

#[test]
fn anchored_pins_to_the_requested_corner_inside_the_inset() {
    let area = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 80.0));
    let rect = anchored(area, Align2::LEFT_BOTTOM, Vec2::new(30.0, 10.0), 4.0);
    assert_eq!(rect.min, Pos2::new(14.0, 86.0));
    assert_eq!(rect.size(), Vec2::new(30.0, 10.0));
}

fn bounds(width: f32, height: f32) -> Rect {
    Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height))
}

fn boxed(width: f32, height: f32) -> Node {
    leaf(Vec2::new(width, height))
}

fn rects(node: Node, bounds: Rect) -> Vec<Rect> {
    node.solve(bounds).children.iter().map(|c| c.rect).collect()
}

fn wrapping_text(natural: f32, line: f32) -> Node {
    measured(move |width| match width {
        None => Vec2::new(natural, line),
        Some(width) => {
            let lines = (natural / width.max(1.0)).ceil().max(1.0);
            Vec2::new(width.min(natural), lines * line)
        }
    })
    .min_width(0.0)
}

#[test]
fn cards_grow_when_text_inside_wraps_after_shrinking() {
    let card = |id| {
        row([
            column([wrapping_text(200.0, 10.0)]).id(id),
            boxed(100.0, 10.0).shrink(0.0),
        ])
        .id(id + 10)
    };
    let placed = column([card(1), card(2)])
        .gap(4.0)
        .solve(bounds(220.0, 200.0));
    assert_eq!(placed.find(11).unwrap().height(), 20.0);
    assert_eq!(placed.find(12).unwrap().top(), 24.0);
    assert_eq!(placed.find(1).unwrap().width(), 120.0);
}

#[test]
fn grow_splits_leftover_by_weight() {
    let out = rects(
        row([boxed(50.0, 20.0), fill(), fill().grow(2.0)]).gap(10.0),
        bounds(260.0, 20.0),
    );
    assert!((out[1].width() - 190.0 / 3.0).abs() < 0.01);
    assert!((out[2].width() - 380.0 / 3.0).abs() < 0.01);
    assert_eq!(out[2].right(), 260.0);
}

#[test]
fn overflow_shrinks_down_to_min_width() {
    let out = rects(
        row([
            boxed(100.0, 10.0).min_width(95.0),
            boxed(100.0, 10.0).min_width(0.0),
        ]),
        bounds(120.0, 10.0),
    );
    assert!(out[0].width() >= 95.0);
    assert!((out[0].width() + out[1].width() - 120.0).abs() < 0.01);
}

#[test]
fn nested_column_of_rows_places_every_leaf() {
    let tree = column([
        row([boxed(20.0, 10.0).id(0), boxed(30.0, 10.0).id(1)]).gap(5.0),
        row([boxed(40.0, 12.0).id(2)]),
    ])
    .gap(8.0)
    .padding(Insets::all(10.0));
    let placed = tree.solve(bounds(200.0, 200.0));
    assert_eq!(placed.find(0).unwrap().min, Pos2::new(10.0, 10.0));
    assert_eq!(placed.find(1).unwrap().min, Pos2::new(35.0, 10.0));
    assert_eq!(placed.find(2).unwrap().min, Pos2::new(10.0, 28.0));
}

#[test]
fn container_hugs_its_content() {
    let tree = row([boxed(40.0, 20.0), boxed(60.0, 30.0)])
        .gap(6.0)
        .padding(Insets::xy(10.0, 4.0));
    assert_eq!(tree.outer_size(), Vec2::new(126.0, 38.0));
    let centered = stack(Align2::CENTER_CENTER, [tree.id(7)]).solve(bounds(300.0, 100.0));
    assert_eq!(centered.find(7).unwrap().center(), Pos2::new(150.0, 50.0));
}

#[test]
fn wrap_breaks_to_the_next_line_when_full() {
    let chips = (0..5).map(|i| boxed(40.0, 20.0).id(i));
    let placed = row(chips).wrap().gap(10.0).solve(bounds(140.0, 200.0));
    assert_eq!(placed.find(2).unwrap().min, Pos2::new(100.0, 0.0));
    assert_eq!(placed.find(3).unwrap().min, Pos2::new(0.0, 30.0));
    assert_eq!(placed.find(4).unwrap().min, Pos2::new(50.0, 30.0));
}

#[test]
fn fixed_width_wrap_reports_every_line() {
    let chips = (0..5).map(|_| boxed(40.0, 20.0));
    let tree = row(chips).wrap().gap(10.0).line_gap(8.0).width(140.0);
    assert_eq!(tree.outer_size(), Vec2::new(140.0, 20.0 * 2.0 + 8.0));
}

#[test]
fn stretch_skips_children_with_a_fixed_cross_size() {
    let out = rects(
        column([boxed(10.0, 10.0), boxed(10.0, 10.0).width(30.0)]).align(Align::Stretch),
        bounds(100.0, 100.0),
    );
    assert_eq!(out[0].width(), 100.0);
    assert_eq!(out[1].width(), 30.0);
}

#[test]
fn lint_flags_children_that_overflow_or_overlap() {
    let overflowing = row([
        boxed(80.0, 10.0).min_width(80.0),
        boxed(80.0, 10.0).min_width(80.0),
    ])
    .solve(bounds(100.0, 10.0));
    assert!(!overflowing.lint().is_empty());
    let layered = stack(
        Align2::CENTER_CENTER,
        [boxed(20.0, 20.0), boxed(10.0, 10.0)],
    )
    .solve(bounds(100.0, 100.0));
    assert!(layered.lint().is_empty());
}

#[test]
fn lint_is_clean_for_a_well_formed_tree() {
    let tree = column([
        row([boxed(20.0, 10.0), fill(), boxed(30.0, 10.0)]).gap(5.0),
        row([boxed(40.0, 12.0)]),
    ])
    .gap(8.0)
    .padding(Insets::all(10.0));
    assert!(tree.solve(bounds(200.0, 200.0)).lint().is_empty());
}

#[test]
fn space_between_pins_children_to_both_edges() {
    let out = rects(
        row([boxed(20.0, 10.0), boxed(20.0, 10.0), boxed(20.0, 10.0)])
            .justify(Justify::SpaceBetween),
        bounds(100.0, 10.0),
    );
    assert_eq!(out[0].left(), 0.0);
    assert_eq!(out[1].left(), 40.0);
    assert_eq!(out[2].right(), 100.0);
}

#[test]
fn space_around_gives_edges_half_a_share() {
    let out = rects(
        row([boxed(20.0, 10.0), boxed(20.0, 10.0)]).justify(Justify::SpaceAround),
        bounds(100.0, 10.0),
    );
    assert_eq!(out[0].left(), 15.0);
    assert_eq!(out[1].left(), 65.0);
}

#[test]
fn items_do_not_shrink_below_content_without_an_explicit_min() {
    let out = rects(
        row([boxed(100.0, 10.0), boxed(100.0, 10.0)]),
        bounds(120.0, 10.0),
    );
    assert_eq!(out[0].width(), 100.0);
}

#[test]
fn shrink_zero_keeps_the_item_and_margins_offset_it() {
    let out = rects(
        row([
            boxed(50.0, 10.0).shrink(0.0).margin(Insets::xy(5.0, 0.0)),
            boxed(80.0, 10.0).min_width(0.0),
        ]),
        bounds(100.0, 10.0),
    );
    assert_eq!(out[0].left(), 5.0);
    assert_eq!(out[0].width(), 50.0);
}

#[test]
fn align_self_and_max_width_apply_per_item() {
    let out = rects(
        row([
            boxed(10.0, 10.0).align_self(Align::End),
            boxed(10.0, 10.0).max_width(5.0),
        ]),
        bounds(100.0, 40.0),
    );
    assert_eq!(out[0].top(), 30.0);
    assert_eq!(out[1].width(), 5.0);
}

#[test]
fn auto_height_column_keeps_rows_when_bounds_are_shorter() {
    let rows = column((0..3).map(|index| {
        row([
            slot(100.0).height(20.0).id(index * 2),
            fill().height(20.0).id(index * 2 + 1),
        ])
        .gap(8.0)
    }));
    let bounds = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(300.0, 0.0));
    let placed = rows.solve(bounds);
    for index in 0..3 {
        let label = placed.find(index * 2).unwrap();
        let value = placed.find(index * 2 + 1).unwrap();
        assert_eq!(label.height(), 20.0);
        assert_eq!(label.top(), 10.0 + 20.0 * index as f32);
        assert_eq!(value.height(), 20.0);
        assert_eq!(value.left(), 118.0);
        assert_eq!(value.width(), 192.0);
    }
}

#[test]
fn fill_slot_in_a_start_aligned_row_spans_the_row_height_for_centered_text() {
    let placed = row([fill().id(0)])
        .padding(Insets {
            left: 40.0,
            right: 12.0,
            ..Default::default()
        })
        .align(Align::Start)
        .solve(Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 60.0)));
    let slot = placed.find(0).unwrap();
    assert_eq!(slot.top(), 0.0);
    assert_eq!(slot.height(), 60.0);
    assert_eq!(slot.center().y, 30.0);
}

#[test]
fn text_leaf_in_a_centered_row_is_vertically_centered() {
    let placed = row([leaf(Vec2::new(50.0, 10.0)).id(0)])
        .align(Align::Center)
        .solve(Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 60.0)));
    assert_eq!(placed.find(0).unwrap().center().y, 30.0);
}

#[test]
fn grow_stops_at_max_width_and_hands_the_rest_to_siblings() {
    let out = rects(row([fill().max_width(50.0), fill()]), bounds(200.0, 10.0));
    assert_eq!(out[0].width(), 50.0);
    assert_eq!(out[1].width(), 150.0);
}

#[test]
fn wrapping_row_without_a_width_pushes_the_next_sibling_below_every_line() {
    let chips = (0..5).map(|i| boxed(40.0, 20.0).id(i));
    let tree = column([row(chips).wrap().gap(10.0), boxed(10.0, 10.0).id(9)]);
    let placed = tree.solve(bounds(140.0, 200.0));
    let last_line = placed.find(3).unwrap();
    let below = placed.find(9).unwrap();
    assert!(below.top() >= last_line.bottom());
}

#[test]
fn aspect_derives_height_from_width() {
    let tree = boxed(0.0, 0.0).width(160.0).aspect(16.0 / 9.0);
    assert_eq!(tree.outer_size(), Vec2::new(160.0, 90.0));
}

#[test]
fn aspect_derives_width_from_height() {
    let tree = boxed(0.0, 0.0).height(210.0).aspect(2.0 / 3.0);
    assert_eq!(tree.outer_size(), Vec2::new(140.0, 210.0));
}

#[test]
fn aspect_follows_the_max_width_clamp() {
    let tree = boxed(0.0, 0.0)
        .width(900.0)
        .max_width(400.0)
        .aspect(16.0 / 9.0);
    assert_eq!(tree.outer_size(), Vec2::new(400.0, 225.0));
}

#[test]
fn explicit_width_and_height_beat_the_ratio() {
    let tree = boxed(0.0, 0.0).width(100.0).height(10.0).aspect(2.0);
    assert_eq!(tree.outer_size(), Vec2::new(100.0, 10.0));
}

#[test]
fn aspect_item_that_grows_in_a_row_takes_its_height_from_the_final_width() {
    let out = rects(
        row([boxed(0.0, 0.0).grow(1.0).aspect(2.0)]).align(Align::Start),
        bounds(200.0, 400.0),
    );
    assert_eq!(out[0].size(), Vec2::new(200.0, 100.0));
}

#[test]
fn aspect_item_in_a_stretching_column_is_not_stretched_taller_than_its_ratio() {
    let out = rects(
        column([boxed(0.0, 0.0).width(100.0).aspect(2.0)]).align(Align::Stretch),
        bounds(300.0, 400.0),
    );
    assert_eq!(out[0].size(), Vec2::new(100.0, 50.0));
}

#[test]
fn percent_width_fills_the_content_box_of_a_stack() {
    let placed = stack(Align2::LEFT_TOP, [boxed(10.0, 10.0).width_pct(1.0).id(0)])
        .padding(Insets::all(10.0))
        .solve(bounds(200.0, 100.0));
    let rect = placed.find(0).unwrap();
    assert_eq!(rect.min, Pos2::new(10.0, 10.0));
    assert_eq!(rect.width(), 180.0);
    assert_eq!(rect.height(), 10.0);
}

#[test]
fn percent_height_fills_the_content_box_of_a_stack() {
    let placed = stack(Align2::LEFT_TOP, [boxed(10.0, 10.0).height_pct(1.0).id(0)])
        .padding(Insets::all(10.0))
        .solve(bounds(200.0, 100.0));
    assert_eq!(placed.find(0).unwrap().height(), 80.0);
}

#[test]
fn percent_width_in_a_column_beats_start_alignment() {
    let out = rects(
        column([boxed(10.0, 10.0).width_pct(0.5)]).align(Align::Start),
        bounds(200.0, 100.0),
    );
    assert_eq!(out[0].width(), 100.0);
}

#[test]
fn percent_height_in_a_column_is_a_share_of_the_main_axis() {
    let out = rects(
        column([boxed(10.0, 10.0).height_pct(0.25), boxed(10.0, 10.0)]).gap(0.0),
        bounds(100.0, 200.0),
    );
    assert_eq!(out[0].height(), 50.0);
    assert_eq!(out[1].top(), 50.0);
}

#[test]
fn percent_width_in_a_row_is_a_share_of_the_main_axis() {
    let out = rects(
        row([boxed(10.0, 10.0).width_pct(1.0)]).padding(Insets::xy(20.0, 0.0)),
        bounds(200.0, 10.0),
    );
    assert_eq!(out[0].left(), 20.0);
    assert_eq!(out[0].width(), 160.0);
}

#[test]
fn percent_height_in_a_row_is_a_share_of_the_cross_axis() {
    let out = rects(
        row([boxed(10.0, 10.0).height_pct(1.0)]).align(Align::Start),
        bounds(100.0, 60.0),
    );
    assert_eq!(out[0].height(), 60.0);
}

#[test]
fn percent_size_leaves_room_for_the_childs_margin() {
    let out = rects(
        column([boxed(10.0, 10.0)
            .width_pct(1.0)
            .margin(Insets::xy(5.0, 0.0))]),
        bounds(100.0, 50.0),
    );
    assert_eq!(out[0].left(), 5.0);
    assert_eq!(out[0].width(), 90.0);
}

fn calc(text: &str) -> Rel {
    Rel::Calc(
        std::sync::Arc::new(crate::theme::stylesheet::math::Expr::parse(text).unwrap()),
        crate::theme::stylesheet::math::Env::default(),
    )
}

#[test]
fn calc_width_is_measured_from_the_padded_content_box() {
    let placed = stack(
        Align2::LEFT_TOP,
        [boxed(10.0, 10.0).width_rel(calc("calc(100% - 20px)")).id(0)],
    )
    .padding(Insets::all(10.0))
    .solve(bounds(200.0, 100.0));
    assert_eq!(placed.find(0).unwrap().width(), 160.0);
}

#[test]
fn calc_height_in_a_column_resolves_against_the_main_axis() {
    let out = rects(
        column([
            boxed(10.0, 10.0).height_rel(calc("min(50%, 70px)")),
            boxed(10.0, 10.0),
        ])
        .gap(0.0),
        bounds(100.0, 200.0),
    );
    assert_eq!(out[0].height(), 70.0);
    assert_eq!(out[1].top(), 70.0);
}

#[test]
fn calc_sizes_are_recomputed_for_every_solve() {
    let tree =
        column([boxed(10.0, 10.0).width_rel(calc("calc(50% + 10px)")).id(0)]).align(Align::Start);
    let narrow = tree.solve(bounds(100.0, 50.0));
    assert_eq!(narrow.find(0).unwrap().width(), 60.0);
    let wide = tree.solve(bounds(300.0, 50.0));
    assert_eq!(wide.find(0).unwrap().width(), 160.0);
}

#[test]
fn calc_child_does_not_inflate_a_hugging_parent() {
    let tree = row([boxed(30.0, 10.0).width_rel(calc("calc(100% - 4px)")).id(0)]);
    assert_eq!(tree.outer_size(), Vec2::new(30.0, 10.0));
    let placed = tree.solve(bounds(100.0, 10.0));
    assert_eq!(placed.find(0).unwrap().width(), 96.0);
    assert_eq!(tree.outer_size(), Vec2::new(30.0, 10.0));
}

#[test]
fn explicit_percent_basis_ignores_what_the_hugging_parent_contains() {
    let tree = column([])
        .padding(Insets::all(10.0))
        .gap(0.0)
        .percent_of(Vec2::new(180.0, 80.0))
        .with_children([boxed(10.0, 10.0).height_pct(0.5).id(0), boxed(10.0, 20.0)]);
    assert_eq!(tree.outer_size(), Vec2::new(30.0, 80.0));
    let placed = tree.solve(bounds(200.0, 100.0));
    assert_eq!(placed.find(0).unwrap().height(), 40.0);
}

#[test]
fn stack_keeps_children_top_left_by_default() {
    let placed = stack(Align2::LEFT_TOP, [boxed(20.0, 10.0).id(0)]).solve(bounds(100.0, 50.0));
    assert_eq!(placed.find(0).unwrap().min, Pos2::ZERO);
}

#[test]
fn stack_align_and_justify_place_every_child() {
    let placed = stack(Align2::LEFT_TOP, [boxed(20.0, 10.0).id(0)])
        .align(Align::End)
        .justify(Justify::Center)
        .solve(bounds(100.0, 50.0));
    assert_eq!(placed.find(0).unwrap().min, Pos2::new(80.0, 20.0));
}

#[test]
fn stack_align_stretch_widens_children_without_a_width() {
    let placed = stack(
        Align2::LEFT_TOP,
        [boxed(20.0, 10.0).id(0), boxed(20.0, 10.0).width(30.0).id(1)],
    )
    .align(Align::Stretch)
    .solve(bounds(100.0, 50.0));
    assert_eq!(placed.find(0).unwrap().width(), 100.0);
    assert_eq!(placed.find(0).unwrap().height(), 10.0);
    assert_eq!(placed.find(1).unwrap().width(), 30.0);
}

#[test]
fn stack_child_placed_at_a_corner_sits_there() {
    let placed = stack(
        Align2::LEFT_TOP,
        [
            boxed(20.0, 10.0)
                .placed(Some(Align::End), Some(Align::End))
                .id(0),
            boxed(20.0, 10.0).id(1),
        ],
    )
    .solve(bounds(100.0, 50.0));
    assert_eq!(placed.find(0).unwrap().max, Pos2::new(100.0, 50.0));
    assert_eq!(placed.find(1).unwrap().min, Pos2::ZERO);
}

#[test]
fn stack_child_placement_beats_the_stack_alignment() {
    let placed = stack(
        Align2::LEFT_TOP,
        [boxed(20.0, 10.0).placed(Some(Align::Start), None).id(0)],
    )
    .align(Align::End)
    .justify(Justify::End)
    .solve(bounds(100.0, 50.0));
    let rect = placed.find(0).unwrap();
    assert_eq!(rect.left(), 0.0);
    assert_eq!(rect.bottom(), 50.0);
}

#[test]
fn wrapping_row_squeezed_inside_a_row_grows_as_tall_as_its_lines() {
    let chips = (0..5).map(|i| boxed(40.0, 20.0).id(i));
    let placed = row([row(chips).wrap().gap(10.0).grow(1.0).id(9)])
        .align(Align::Start)
        .solve(bounds(140.0, 200.0));
    let inner = placed.find(9).unwrap();
    assert_eq!(inner.width(), 140.0);
    assert_eq!(inner.height(), 50.0);
}

#[test]
fn wrapping_row_inside_a_wrapping_row_pushes_the_next_line_down() {
    let chips = (0..5).map(|i| boxed(40.0, 20.0).id(i));
    let outer = row([row(chips).wrap().gap(10.0).id(9), boxed(40.0, 20.0).id(10)])
        .wrap()
        .gap(10.0)
        .align(Align::Start);
    let placed = outer.solve(bounds(140.0, 300.0));
    let inner = placed.find(9).unwrap();
    let after = placed.find(10).unwrap();
    assert!(after.top() >= inner.bottom());
}

#[test]
fn grow_leftover_after_a_max_width_still_honours_justify() {
    let out = rects(
        row([
            fill().max_width(50.0),
            boxed(20.0, 10.0).grow(1.0).max_width(30.0),
        ])
        .justify(Justify::End),
        bounds(200.0, 10.0),
    );
    assert_eq!(out[1].right(), 200.0);
}

#[test]
fn items_shrink_in_proportion_to_their_size_and_stop_at_their_minimum() {
    let out = rects(
        row([
            boxed(300.0, 10.0).min_width(250.0),
            boxed(100.0, 10.0).min_width(0.0),
        ]),
        bounds(300.0, 10.0),
    );
    assert_eq!(out[0].width(), 250.0);
    assert_eq!(out[1].width(), 50.0);
}

fn nested(depth: usize, fan: usize) -> Node {
    if depth == 0 {
        return boxed(40.0, 20.0);
    }
    let children = (0..fan).map(|_| nested(depth - 1, fan));
    let node = if depth % 2 == 0 {
        row(children)
    } else {
        column(children)
    };
    node.gap(4.0).padding(Insets::all(2.0))
}

#[test]
fn nested_solve_measures_each_text_once() {
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = calls.clone();
    let probe = Node::new(Kind::Text(Measure(std::rc::Rc::new(move |width| {
        if width.is_none() {
            counter.set(counter.get() + 1);
        }
        Vec2::new(40.0, 12.0)
    }))));
    let mut tree = probe;
    for depth in 0..8 {
        tree = if depth % 2 == 0 {
            row([tree, boxed(10.0, 10.0)])
        } else {
            column([tree, boxed(10.0, 10.0)])
        }
        .gap(4.0)
        .padding(Insets::all(2.0));
    }
    tree.solve(bounds(1280.0, 800.0));
    assert_eq!(calls.get(), 1);
}

fn count(node: &Node) -> usize {
    1 + node.children.iter().map(count).sum::<usize>()
}

#[test]
#[ignore]
fn solve_cost_by_depth() {
    for depth in 2..=9 {
        let tree = nested(depth, 2);
        crate::util::stats::take();
        let started = std::time::Instant::now();
        let runs = 20;
        for _ in 0..runs {
            tree.solve(bounds(1280.0, 800.0));
        }
        let micros = started.elapsed().as_micros() as f64 / runs as f64;
        let [_, _, _, _, _, _, spans, outers] = crate::util::stats::take();
        println!(
            "depth={depth} nodes={} solve={micros:.0}us spans={} outers={}",
            count(&tree),
            spans / runs,
            outers / runs
        );
    }
}
