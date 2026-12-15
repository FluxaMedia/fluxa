use super::*;

const BUILD_AHEAD: usize = 4;

pub(super) fn grid<'a, A: HomeAssets>(
    ui: &mut Ui,
    node: &Resolved,
    env: &'a Env<'a, A>,
) -> kit::Item<'a> {
    let own = node
        .width
        .or(node.width_vw.map(|share| share * env.view.get().x));
    let margin = if own.is_some() {
        0.0
    } else {
        crate::vars::px("gutter")
    };
    let inner = own.unwrap_or(
        env.view.get().x - env.safe.left - env.safe.right - crate::vars::px("gutter") * 2.0,
    );
    let columns = node
        .props
        .get("columns")
        .and_then(|value| match value {
            Value::String(text) => text.trim().parse::<u64>().ok(),
            other => other.as_u64(),
        })
        .filter(|columns| *columns > 0);
    let style = sheet_style(node, env);
    let column_width = style.as_ref().and_then(|style| style.column_width);
    let columns = columns.or(style
        .as_ref()
        .and_then(|style| style.columns.map(u64::from)));
    let (cell, gap) = match (columns, column_width) {
        (None, Some(target)) => {
            let gap = gap_of(node, env).unwrap_or(crate::vars::px("control-gap"));
            let count = (((inner + gap) / (target + gap)).floor() as u64).max(1);
            let cell = ((inner - gap * (count - 1) as f32) / count as f32)
                .floor()
                .max(1.0);
            (cell, gap)
        }
        (Some(columns), _) => {
            let gap = gap_of(node, env).unwrap_or(crate::vars::px("control-gap"));
            let cell = ((inner - gap * (columns - 1) as f32) / columns as f32)
                .floor()
                .max(1.0);
            (cell, gap)
        }
        (None, None) => (inner.floor().max(1.0), crate::vars::px("control-gap")),
    };
    let columns = (((inner + gap) / (cell + gap)).floor() as usize).max(1);
    let ctx = ui.ctx().clone();
    let top_id = Id::new(("skin-grid-top", &node.key));
    let row_id = Id::new((
        "skin-grid-row",
        &node.key,
        cell.to_bits(),
        ctx.pixels_per_point().to_bits(),
        crate::theme::stylesheet::generation(),
    ));
    let top = ctx.data(|data| data.get_temp::<f32>(top_id));
    let clip = ui.clip_rect();
    let seen = ctx.data(|data| data.get_temp::<f32>(row_id));
    let node = &lazy::expand_with(node, |_, count| match top.zip(seen) {
        Some((top, row)) => {
            let pitch = (row + gap).max(1.0);
            let screens = (clip.height() / pitch).ceil() as usize + 1;
            let first = ((clip.top() - top) / pitch).floor().max(0.0) as usize;
            let last = ((clip.bottom() - top) / pitch).floor().max(0.0) as usize;
            let chunk = columns * 4;
            let start = first.saturating_sub(screens * 2) * columns / chunk * chunk;
            let end = ((last + screens * 2 + 1) * columns).div_ceil(chunk) * chunk;
            start.min(count)..end.min(count)
        }
        None => 0..(columns * 8).min(count),
    });
    request_more(ui.ctx(), node, row_hint(&node.children, ui.ctx()), env);
    let row = seen.or_else(|| resting_height(&ctx, &node.children));
    if let Some(row) = row {
        ctx.data_mut(|data| data.insert_temp(row_id, row));
    }
    let known = top.zip(row);
    if let Some((top, row)) = known {
        let pitch = (row + gap).max(1.0);
        let screens = (clip.height() / pitch).ceil() as usize + 1;
        let first = ((clip.top() - top) / pitch).floor().max(0.0) as usize;
        let last = ((clip.bottom() - top) / pitch).floor().max(0.0) as usize;
        let chunk = columns * 4;
        let start = first.saturating_sub(screens * 2) * columns / chunk * chunk;
        let end = ((last + screens * 2 + 1) * columns).div_ceil(chunk) * chunk;
        if let Ok(mut windows) = GRID_WINDOWS.lock()
            && windows.get(&node.key) != Some(&(start, end))
        {
            windows.insert(node.key.clone(), (start, end));
            ctx.request_repaint();
        }
    }
    let near = known.map(|(top, row)| {
        let pitch = (row + gap).max(1.0);
        let first = ((clip.top() - clip.height() * 0.5 - top - row) / pitch)
            .ceil()
            .max(0.0) as usize;
        let last = ((clip.bottom() + clip.height() * 0.5 - top) / pitch)
            .floor()
            .max(0.0) as usize;
        (first, last)
    });
    let total = node.children.iter().map(Resolved::run).sum::<usize>();
    let rows = total.div_ceil(columns);
    let (lead, trail) = match near {
        Some((first, last)) => {
            let lead = first.min(rows);
            (lead, (last + 1).min(rows).max(lead))
        }
        None => (0, rows),
    };
    let row = known.map(|(_, row)| row);
    let far_run = Far {
        columns,
        cell,
        row,
        gap,
        width: (inner - 0.5).max(1.0),
    };
    let mut items = Vec::new();
    let mut pending: Option<usize> = None;
    let mut at = 0;
    let mut ahead = BUILD_AHEAD;
    for child in node.children.iter() {
        let count = child.run();
        let far = child.kind == "far" || row.is_some() && !(lead..trail).contains(&(at / columns));
        if far {
            pending.get_or_insert(at);
            at += count;
            continue;
        }
        if let Some(from) = pending.take() {
            far_run.emit(&mut items, from, at);
        }
        let y = known.map(|(top, row)| top + (at / columns) as f32 * (row + gap));
        let hidden = known
            .zip(y)
            .is_some_and(|((_, row), y)| y + row < clip.top() || y > clip.bottom());
        let mut sized = child.clone();
        if sized.width.is_none() {
            sized.width = Some(cell);
        }
        let width = sized.width.unwrap_or(cell);
        let early = hidden
            && ahead > 0
            && row.zip(y).is_some_and(|(row, y)| {
                let x = clip.left() + margin + (at % columns) as f32 * (cell + gap);
                let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, row));
                !expanding_card(ui, &sized) && unbuilt_card(ui, &sized, rect)
            });
        if early {
            ahead -= 1;
        }
        items.push(match row {
            Some(row) if hidden && !early => far_card(child, width, Some(row), env),
            Some(row) if !expanding_card(ui, &sized) => {
                cached_card(ui, &sized, Vec2::new(width, row), env)
            }
            _ => build(ui, &sized, env),
        });
        at += 1;
    }
    if let Some(from) = pending {
        far_run.emit(&mut items, from, total);
    }
    layout_items::row(items)
        .wrap()
        .gap(gap)
        .padding(Insets::xy(margin, 0.0))
        .align_self(FlexAlign::Stretch)
        .painted(move |ui, rect| {
            if !kit::probing() {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(top_id, rect.top()));
            }
        })
}

struct Far {
    columns: usize,
    cell: f32,
    row: Option<f32>,
    gap: f32,
    width: f32,
}

impl Far {
    fn emit<'a>(&self, items: &mut Vec<kit::Item<'a>>, from: usize, to: usize) {
        let Some(row) = self.row else {
            items.extend((from..to).map(|_| kit::shared(Vec2::new(self.cell, 0.0), |_, _| {})));
            return;
        };
        let one = || kit::shared(Vec2::new(self.cell, row), |_, _| {});
        let head = if from % self.columns == 0 {
            from
        } else {
            to.min(from.next_multiple_of(self.columns))
        };
        items.extend((from..head).map(|_| one()));
        let rows = (to - head) / self.columns;
        if rows > 0 {
            let height = rows as f32 * row + (rows - 1) as f32 * self.gap;
            items.push(kit::shared(Vec2::new(self.width, height), |_, _| {}));
        }
        items.extend((head + rows * self.columns..to).map(|_| one()));
    }
}

fn resting_height(ctx: &crate::gfx::Context, cards: &[Resolved]) -> Option<f32> {
    const ACTIVE: u8 = crate::theme::stylesheet::FOCUSED | crate::theme::stylesheet::PRESSED;
    cards
        .iter()
        .filter(|child| child.kind != "far")
        .filter_map(|child| {
            ctx.data(|data| data.get_temp::<(Rect, u8)>(Id::new(("skin-state", &child.key))))
        })
        .find(|(rect, flags)| flags & ACTIVE == 0 && rect.height() > 1.0)
        .map(|(rect, _)| rect.height())
}

pub(super) fn row_hint(cards: &[Resolved], ctx: &crate::gfx::Context) -> f32 {
    cards
        .iter()
        .filter(|child| child.kind != "far")
        .find_map(|child| {
            ctx.data(|data| data.get_temp::<(Rect, u8)>(Id::new(("skin-state", &child.key))))
        })
        .map_or(300.0, |(rect, _)| rect.height())
}

pub(super) fn request_more<A: HomeAssets>(
    ctx: &crate::gfx::Context,
    node: &Resolved,
    row: f32,
    env: &Env<'_, A>,
) {
    let Some(request) = node.props.get("more").filter(|more| more.is_object()) else {
        return;
    };
    let Some(skip) = request.get("skip").and_then(Value::as_i64) else {
        return;
    };
    let Some((offset, max)) = kit::scroll_state(ctx, "fluxa-skin") else {
        return;
    };
    if offset < (max - env.view.get().y * 8.0 - row * 12.0).max(0.0) {
        return;
    }
    let id = Id::new(("skin-grid-more", &node.key));
    let now = ctx.input(|input| input.time());
    let count = node.children.iter().map(Resolved::run).sum::<usize>();
    let retry = std::time::Duration::from_secs(2);
    let due = ctx.data_mut(|data| {
        let last = data.get_temp::<(i64, usize, f64)>(id);
        let fresh = last.is_none_or(|(prev, prev_count, at)| {
            prev != skip || prev_count != count || now - at >= retry.as_secs_f64()
        });
        if fresh {
            data.insert_temp(id, (skip, count, now));
        }
        fresh
    });
    if due {
        env.layout.borrow_mut().load_more.push(request.clone());
    }
    ctx.request_repaint_after(retry);
}
