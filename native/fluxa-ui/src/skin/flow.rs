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

pub(super) fn flow_owner(key: &str) -> Option<(&str, usize)> {
    let (each, index) = key.rsplit_once('.')?;
    let (owner, _) = each.rsplit_once('.')?;
    Some((owner, index.parse().ok()?))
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
}
