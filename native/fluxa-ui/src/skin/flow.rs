use super::*;

pub(super) static GRID_WINDOWS: Mutex<fluxa_skin::Windows> = Mutex::new(fluxa_skin::Windows::new());

pub(super) static STRIP_NAMES: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
pub(super) static FLOW_KEYS: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

fn shelf_row(index: usize) -> Option<(String, &'static str)> {
    let flow = FLOW_KEYS.lock().ok()?;
    let names = STRIP_NAMES.lock().ok()?;
    let names = names.as_ref()?;
    flow.iter()
        .filter(|(row, _)| *row == index)
        .find_map(|(_, key)| {
            let prefix = format!("{key}.");
            names
                .iter()
                .find(|(strip, _)| strip.starts_with(&prefix))
                .map(|(_, name)| (key.clone(), *name))
        })
}

pub fn row_strip(index: usize) -> Option<&'static str> {
    shelf_row(index).map(|(_, name)| name)
}

pub(super) fn strip_name(key: &str) -> &'static str {
    let mut names = STRIP_NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let names = names.get_or_insert_with(HashMap::new);
    if let Some(name) = names.get(key) {
        return name;
    }
    let name: &'static str = Box::leak(format!("fluxa-skin-strip:{key}").into_boxed_str());
    names.insert(key.to_owned(), name);
    name
}

thread_local! {
    static FLOW_NEAR: RefCell<Positions> = RefCell::new(Positions::default());
    static FLOW_HEIGHTS: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
    static FLOW_SUMS: RefCell<HashMap<String, (f32, usize)>> = RefCell::new(HashMap::new());
    static FLOW_ORIGINS: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
}

pub(super) fn flow_origin(owner: &str) -> Option<f32> {
    FLOW_ORIGINS.with(|origins| origins.borrow().get(owner).copied())
}

pub(super) fn flow_height(ctx: &crate::gfx::Context, key: &str) -> f32 {
    ctx.data(|data| data.get_temp::<f32>(Id::new(("skin-flow-height", key))))
        .or_else(|| flow_estimate(key))
        .unwrap_or(240.0)
}

fn flow_estimate(key: &str) -> Option<f32> {
    let (each, _) = key.rsplit_once('.')?;
    FLOW_SUMS.with(|sums| {
        let sums = sums.borrow();
        let (sum, count) = *sums.get(each)?;
        (count > 0).then(|| sum / count as f32)
    })
}

pub(super) fn flow_owner(key: &str) -> Option<(&str, usize)> {
    let (each, index) = key.rsplit_once('.')?;
    let (owner, _) = each.rsplit_once('.')?;
    Some((owner, index.parse().ok()?))
}

pub(super) fn flow_report(ctx: &crate::gfx::Context, key: &str, rect: Rect, clip: Rect) {
    let id = Id::new(("skin-flow-height", key));
    if rect.height() > 0.0 {
        ctx.data_mut(|data| {
            data.insert_temp(id, rect.height());
        });
        let before =
            FLOW_HEIGHTS.with(|heights| heights.borrow_mut().insert(key.to_owned(), rect.height()));
        if let Some((each, _)) = key.rsplit_once('.') {
            FLOW_SUMS.with(|sums| {
                let mut sums = sums.borrow_mut();
                let entry = sums.entry(each.to_owned()).or_insert((0.0, 0));
                entry.0 += rect.height() - before.unwrap_or(0.0);
                if before.is_none() {
                    entry.1 += 1;
                }
            });
        }
    }
    let near =
        rect.bottom() > clip.top() - clip.height() && rect.top() < clip.bottom() + clip.height();
    if !near {
        return;
    }
    if let Some((owner, index)) = flow_owner(key) {
        if let Some((offset, _)) = kit::scroll_state(ctx, "fluxa-skin")
            && let Some((each, _)) = key.rsplit_once('.')
        {
            let before: f32 = (0..index)
                .map(|row| flow_height(ctx, &format!("{each}.{row}")))
                .sum();
            FLOW_ORIGINS.with(|origins| {
                origins
                    .borrow_mut()
                    .insert(owner.to_owned(), rect.top() + offset - before)
            });
        }
        if let Ok(mut keys) = FLOW_KEYS.lock() {
            match keys.iter_mut().find(|(row, known)| {
                *row == index && flow_owner(known).map(|(o, _)| o) == Some(owner)
            }) {
                Some(entry) => entry.1 = key.to_owned(),
                None => keys.push((index, key.to_owned())),
            }
        }
        FLOW_NEAR.with(|near| {
            let mut near = near.borrow_mut();
            let range = near.entry(owner.to_owned()).or_insert((index, index));
            range.0 = range.0.min(index);
            range.1 = range.1.max(index);
        });
    }
}

pub(super) fn flow_publish(ctx: &crate::gfx::Context) {
    let near = FLOW_NEAR.with(|near| std::mem::take(&mut *near.borrow_mut()));
    let Ok(mut windows) = GRID_WINDOWS.lock() else {
        return;
    };
    for (owner, (first, last)) in near {
        let start = first.saturating_sub(1) / 2 * 2;
        let end = (last + 2).div_ceil(2) * 2;
        if windows.get(&owner) != Some(&(start, end)) {
            windows.insert(owner, (start, end));
            ctx.request_repaint();
        }
    }
}

pub(super) fn flow_far<'a>(ui: &Ui, node: &Resolved) -> kit::Item<'a> {
    let ctx = ui.ctx().clone();
    let height = ctx
        .data(|data| data.get_temp::<f32>(Id::new(("skin-flow-height", prop(node, "windowed")))))
        .or_else(|| flow_estimate(&prop(node, "windowed")))
        .unwrap_or(240.0);
    let key = prop(node, "windowed").into_owned();
    kit::shared(Vec2::new(0.0, height), move |ui, rect| {
        let clip = ui.clip_rect();
        flow_report(&ctx, &key, rect, clip);
    })
}

pub fn grid_windows() -> fluxa_skin::Windows {
    GRID_WINDOWS
        .lock()
        .map(|windows| windows.clone())
        .unwrap_or_default()
}

pub fn reveal_shelf_card(row: Option<usize>, column: usize) {
    let Some(row) = row else { return };
    let Some((key, name)) = shelf_row(row) else {
        return;
    };
    let Some((owner, _)) = flow_owner(&key) else {
        return;
    };
    let owner = owner.to_owned();
    let strip = name.strip_prefix("fluxa-skin-strip:");
    if let Ok(mut windows) = GRID_WINDOWS.lock() {
        reveal(&mut windows, &owner, row, 2);
        if let Some(strip) = strip {
            reveal(&mut windows, strip, column, 4);
        }
    }
}

fn reveal(windows: &mut fluxa_skin::Windows, owner: &str, at: usize, margin: usize) {
    if windows
        .get(owner)
        .is_none_or(|&(start, end)| !(start..end).contains(&at))
    {
        windows.insert(
            owner.to_owned(),
            (at.saturating_sub(margin), at + margin + 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_does_not_follow_the_last_reported_row() {
        let ctx = crate::gfx::Context::default();
        let clip = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 800.0));
        let report = |key: &str, height: f32| {
            flow_report(
                &ctx,
                key,
                Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, height)),
                clip,
            )
        };
        report("home.rows.0", 800.0);
        report("home.rows.1", 300.0);
        let first = flow_estimate("home.rows.0");
        report("home.rows.0", 800.0);
        assert_eq!(first, flow_estimate("home.rows.0"));
        report("home.rows.1", 300.0);
        assert_eq!(first, flow_estimate("home.rows.0"));
        assert_eq!(first, Some(550.0));
    }
}
