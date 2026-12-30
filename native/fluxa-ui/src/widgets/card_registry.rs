use crate::model::HomeCard;
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

static HOME: RwLock<Option<CardIndex>> = RwLock::new(None);
static SCREENS: RwLock<Vec<(String, CardIndex)>> = RwLock::new(Vec::new());

static REVISION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

#[derive(Default)]
pub struct CardIndex {
    by_id: HashMap<String, SharedCard, crate::util::fast::Build>,
    lists: Vec<Arc<[HomeCard]>>,
}

#[derive(Clone)]
pub(crate) struct SharedCard {
    list: Arc<[HomeCard]>,
    at: usize,
}

impl Deref for SharedCard {
    type Target = HomeCard;

    fn deref(&self) -> &HomeCard {
        &self.list[self.at]
    }
}

pub fn index_cards<'a>(lists: impl IntoIterator<Item = &'a Arc<[HomeCard]>>) -> CardIndex {
    let lists: Vec<_> = lists.into_iter().cloned().collect();
    let by_id = lists
        .iter()
        .flat_map(|list| {
            list.iter().enumerate().filter_map(|(at, card)| {
                let list = list.clone();
                Some((card.id.clone()?, SharedCard { list, at }))
            })
        })
        .collect();
    CardIndex { by_id, lists }
}

pub fn publish_cards(index: CardIndex) -> Option<CardIndex> {
    let mut slot = HOME.write().ok()?;
    let old = slot.replace(index);
    REVISION.fetch_add(1, Ordering::Release);
    old
}

pub fn publish_screen_cards(screen: &str, lists: &[&[HomeCard]]) {
    let lists: Vec<Arc<[HomeCard]>> = lists.iter().map(|list| Arc::from(*list)).collect();
    let index = index_cards(&lists);
    if let Ok(mut screens) = SCREENS.write() {
        screens.retain(|(name, _)| name != screen);
        screens.push((screen.to_owned(), index));
        REVISION.fetch_add(1, Ordering::Release);
    }
}

pub fn register_cards<'a>(lists: impl IntoIterator<Item = &'a Arc<[HomeCard]>>) {
    publish_cards(index_cards(lists));
}

pub fn each_card(mut visit: impl FnMut(&HomeCard)) {
    if let Ok(screens) = SCREENS.read() {
        for (_, index) in screens.iter().rev() {
            index.lists.iter().flat_map(|list| list.iter()).for_each(&mut visit);
        }
    }
    if let Ok(home) = HOME.read()
        && let Some(index) = home.as_ref()
    {
        index.lists.iter().flat_map(|list| list.iter()).for_each(&mut visit);
    }
}

pub fn preview_cards(count: usize, landscape: bool) -> Vec<serde_json::Value> {
    let mut picked: Vec<(u8, serde_json::Value)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    each_card(|card| {
        let (Some(id), Some(art)) = (&card.id, &card.artwork_url) else {
            return;
        };
        if card.row_kind == crate::HomeRowKind::Collection || !seen.insert(id.clone()) {
            return;
        }
        let interest = u8::from(card.overlay.status.is_some()) * 2
            + u8::from(card.overlay.rating.is_some());
        let shape = if landscape { "landscape" } else { "vertical" };
        picked.push((
            interest,
            serde_json::json!({"id": id, "artworkUrl": art, "shape": shape}),
        ));
    });
    picked.sort_by_key(|(interest, _)| std::cmp::Reverse(*interest));
    let mut cards: Vec<_> = picked.into_iter().take(count).map(|(_, card)| card).collect();
    if let Some(first) = cards.first_mut() {
        first["rank"] = serde_json::json!(1);
    }
    cards
}

pub(crate) fn card(id: &str) -> Option<SharedCard> {
    let home = HOME.read().ok()?;
    if let Some(card) = home.as_ref().and_then(|index| index.by_id.get(id)) {
        return Some(card.clone());
    }
    SCREENS
        .read()
        .ok()?
        .iter()
        .rev()
        .find_map(|(_, index)| index.by_id.get(id).cloned())
}

pub fn card_preview(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.preview())
}

pub fn card_raw(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.raw.cloned())
}
