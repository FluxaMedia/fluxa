use crate::*;
use fluxa_ui::{Dir, HomeCard};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) row: usize,
    pub(crate) column: usize,
}

#[derive(Default)]
pub(crate) struct HomeFocus {
    remembered: HashMap<String, String>,
    selection: Option<Selection>,
    bound: Option<(Position, u64)>,
    last: Option<Selection>,
    away: bool,
}

#[derive(Clone)]
struct Selection {
    shelf: String,
    item: String,
    hint: Position,
}

impl Selection {
    fn new(home: &HomeModel, hint: Position) -> Option<Self> {
        let item = card_id(cards(home, hint.row)?.get(hint.column)?)?.to_owned();
        Some(Self {
            shelf: shelf_key(home, hint.row),
            item,
            hint,
        })
    }

    fn position(&self, home: &HomeModel) -> Option<Position> {
        let row =
            if self.hint.row <= home.rows.len() && shelf_key(home, self.hint.row) == self.shelf {
                self.hint.row
            } else {
                (0..=home.rows.len()).find(|row| shelf_key(home, *row) == self.shelf)?
            };
        let cards = cards(home, row)?;
        let matches = |card: &HomeCard| card_id(card) == Some(self.item.as_str());
        let column = if cards.get(self.hint.column).is_some_and(matches) {
            self.hint.column
        } else {
            cards.iter().position(matches)?
        };
        Some(Position { row, column })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Fallback,
    Stay,
    Move(Position),
}

fn cards(home: &HomeModel, row: usize) -> Option<&[HomeCard]> {
    if row == 0 {
        return Some(&home.cards[..home.cards.len().min(30)]);
    }
    Some(&home.rows.get(row - 1)?.cards)
}

fn shelf_key(home: &HomeModel, row: usize) -> String {
    if row == 0 {
        return "continue".to_owned();
    }
    let row = &home.rows[row - 1];
    format!("catalog:{}", row.id.as_deref().unwrap_or(&row.title))
}

fn card_id(card: &HomeCard) -> Option<&str> {
    card.id.as_deref().filter(|id| !id.is_empty())
}

impl HomeFocus {
    pub(crate) fn clear(&mut self) {
        self.selection = None;
        self.bound = None;
    }

    fn leave(&mut self) {
        self.away = true;
        self.bound = None;
    }

    fn resume(&mut self) {
        if std::mem::take(&mut self.away) && self.selection.is_none() {
            self.selection = self.last.clone();
        }
    }

    fn waiting(&self) -> bool {
        self.selection.is_some() && self.bound.is_none()
    }

    fn remember(&mut self, home: &HomeModel, position: Position) {
        if let Some(id) = cards(home, position.row)
            .and_then(|cards| cards.get(position.column))
            .and_then(card_id)
        {
            self.remembered
                .insert(shelf_key(home, position.row), id.to_owned());
        }
    }

    fn step(&mut self, home: &HomeModel, from: Position, direction: Dir) -> Step {
        let Some(row) = cards(home, from.row) else {
            return Step::Fallback;
        };
        self.remember(home, from);
        let target = match direction {
            Dir::Left => (0..from.column.min(row.len()))
                .rev()
                .find(|at| card_id(&row[*at]).is_some())
                .map(|column| Position { column, ..from }),
            Dir::Right => (from.column.saturating_add(1)..row.len())
                .find(|at| card_id(&row[*at]).is_some())
                .map(|column| Position { column, ..from }),
            Dir::Up => (0..from.row).rev().find_map(|row| self.entry(home, row)),
            Dir::Down => (from.row + 1..=home.rows.len()).find_map(|row| self.entry(home, row)),
        };
        match target {
            Some(position) => {
                self.remember(home, position);
                Step::Move(position)
            }
            None if matches!(direction, Dir::Up | Dir::Left) => Step::Fallback,
            None => Step::Stay,
        }
    }

    fn entry(&self, home: &HomeModel, row: usize) -> Option<Position> {
        let cards = cards(home, row)?;
        let remembered = self.remembered.get(&shelf_key(home, row));
        let column = remembered
            .and_then(|id| {
                cards
                    .iter()
                    .position(|card| card_id(card) == Some(id.as_str()))
            })
            .or_else(|| cards.iter().position(|card| card_id(card).is_some()))?;
        Some(Position { row, column })
    }

    fn below_hero(&self, home: &HomeModel) -> Option<Position> {
        (0..=home.rows.len()).find_map(|row| self.entry(home, row))
    }
}

fn on_hero(state: &RendererState) -> bool {
    state.home.hero_pinned()
        && state
            .ui
            .focused()
            .and_then(crate::skins::skin_action)
            .is_some_and(|action| crate::playback::trailer::opens_hero(&action))
}

fn on_trailing_card(state: &RendererState) -> bool {
    state.settings.bool_value("growHeroOnTrailer")
        && state.home.hero_pinned()
        && state
            .ui
            .focused()
            .and_then(crate::skins::home_card_position)
            .is_some()
        && state.home.trailing(state.home.focus_card.as_deref())
}

pub(crate) fn sync_hero(state: &mut RendererState) {
    state.home.hero_open = active(state)
        && !state.home_focus.waiting()
        && (on_hero(state) || on_trailing_card(state));
}

fn active(state: &RendererState) -> bool {
    active_route(state) == Route::Home
        && state.home.form_factor == UiFormFactorJson::Tv
        && state.card_menu.is_none()
        && !state.detail_modal
        && !crate::skins::page_open()
}

pub(crate) fn key(state: &mut RendererState, input: KeyInput) -> bool {
    if !active(state) {
        state.home_focus.leave();
        return false;
    }
    state.home_focus.resume();
    let direction = match input {
        KeyInput::Key(Key::Up) | KeyInput::Gamepad(GamepadButton::DPadUp) => Dir::Up,
        KeyInput::Key(Key::Down) | KeyInput::Gamepad(GamepadButton::DPadDown) => Dir::Down,
        KeyInput::Key(Key::Left) | KeyInput::Gamepad(GamepadButton::DPadLeft) => Dir::Left,
        KeyInput::Key(Key::Right) | KeyInput::Gamepad(GamepadButton::DPadRight) => Dir::Right,
        KeyInput::Key(Key::Enter) | KeyInput::Gamepad(GamepadButton::South) => {
            if let Some(position) = state
                .ui
                .focused()
                .and_then(crate::skins::home_card_position)
            {
                state.home_focus.last = Selection::new(&state.home, position);
            }
            if on_hero(state) {
                state.home_focus.last = None;
            }
            return state.home_focus.waiting();
        }
        _ => {
            state.home_focus.clear();
            return false;
        }
    };
    let Some(from) = state
        .home_focus
        .selection
        .as_ref()
        .and_then(|selection| selection.position(&state.home))
        .or_else(|| {
            state
                .ui
                .focused()
                .and_then(crate::skins::home_card_position)
        })
    else {
        if direction != Dir::Down || !on_hero(state) {
            return false;
        }
        let Some(position) = state.home_focus.below_hero(&state.home) else {
            return false;
        };
        state.home_focus.selection = Selection::new(&state.home, position);
        state.home_focus.last = state.home_focus.selection.clone();
        state.home_focus.bound = None;
        state.redraw_at = Some(Instant::now());
        return true;
    };
    match state.home_focus.step(&state.home, from, direction) {
        Step::Move(position) => {
            state.home_focus.selection = Selection::new(&state.home, position);
            state.home_focus.last = state.home_focus.selection.clone();
            state.home_focus.bound = None;
            if std::mem::take(&mut state.home.hero_open) {
                state.redraw_at = Some(Instant::now());
            } else {
                finish(state);
            }
            true
        }
        Step::Fallback if !state.home_focus.waiting() => {
            state.home_focus.clear();
            false
        }
        Step::Fallback => true,
        Step::Stay => true,
    }
}

pub(crate) fn prepare(state: &mut RendererState) {
    if !active(state) {
        state.home_focus.leave();
        return;
    }
    state.home_focus.resume();
    let Some(selection) = state.home_focus.selection.as_ref() else {
        return;
    };
    if state.home_focus.waiting()
        && let Some(position) = selection.position(&state.home)
    {
        fluxa_ui::reveal_shelf_card(position.row.checked_sub(1), position.column);
    }
}

pub(crate) fn finish(state: &mut RendererState) {
    if !active(state) {
        return;
    }
    let Some(selection) = state.home_focus.selection.as_ref() else {
        return;
    };
    let Some(position) = selection.position(&state.home) else {
        state.home_focus.clear();
        return;
    };
    if state.home_focus.bound == state.ui.focused().map(|node| (position, node))
        && state.home_focus.bound.is_some()
    {
        return;
    }
    let Some(node) = crate::skins::home_card_node(position, &selection.item)
        .filter(|id| state.ui.node(*id).is_some())
    else {
        if state.home_focus.bound.take().is_some() {
            state.redraw_at = Some(Instant::now());
        }
        return;
    };
    state.home_focus.bound = Some((position, node));
    if let Some(action) = state.ui.set_focus(Some(node)) {
        remember_actions(state, vec![action]);
        ensure_focused_visible(state);
        if let Some(row) = position.row.checked_sub(1) {
            let content_row = row + usize::from(state.home.has_continue_row());
            let viewport = crate::controls::input::logical_viewport(state);
            crate::controls::input::request_home_row_load_more_at(
                state,
                content_row,
                viewport,
                0.0,
            );
        }
        state.redraw_at = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf(id: &str, items: &[&str]) -> fluxa_ui::HomeRow {
        fluxa_ui::HomeRow {
            id: Some(id.into()),
            cards: items
                .iter()
                .map(|id| HomeCard {
                    id: Some((*id).into()),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn vertical_navigation_restores_the_item_remembered_in_each_shelf() {
        let mut home = HomeModel::default();
        home.rows = vec![
            shelf("movies", &["a", "b"]),
            shelf("empty", &[]),
            shelf("series", &["c", "d"]),
        ]
        .into();
        let mut focus = HomeFocus::default();
        let a = Position { row: 1, column: 0 };
        let b = Position { row: 1, column: 1 };
        let c = Position { row: 3, column: 0 };
        let d = Position { row: 3, column: 1 };
        assert_eq!(focus.step(&home, a, Dir::Right), Step::Move(b));
        assert_eq!(focus.step(&home, b, Dir::Down), Step::Move(c));
        assert_eq!(focus.step(&home, c, Dir::Right), Step::Move(d));
        let pending = Selection::new(&home, b).unwrap();
        home.rows = vec![
            shelf("movies", &["b", "a"]),
            shelf("empty", &[]),
            shelf("series", &["c", "d"]),
        ]
        .into();
        assert_eq!(pending.position(&home), Some(a));
        assert_eq!(focus.step(&home, d, Dir::Up), Step::Move(a));
        assert_eq!(focus.step(&home, a, Dir::Down), Step::Move(d));
        assert_eq!(focus.step(&home, d, Dir::Right), Step::Stay);
    }
}
