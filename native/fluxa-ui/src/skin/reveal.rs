use super::*;

static ASKED: Mutex<Option<Vec<(String, usize)>>> = Mutex::new(None);

pub fn reveal_shelf_card(row: Option<usize>, column: usize) {
    let path = match row {
        Some(row) => vec![
            ("home.rows".to_owned(), row),
            ("row.cards".to_owned(), column),
        ],
        None => vec![("home.cards".to_owned(), column)],
    };
    if let Ok(mut asked) = ASKED.lock() {
        *asked = Some(path);
    }
}

pub(super) fn take() -> Option<Vec<(String, usize)>> {
    ASKED.lock().ok()?.take()
}

pub fn grid_windows() -> fluxa_skin::Windows {
    fluxa_skin::Windows::new()
}
