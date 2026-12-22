use crate::model::HomeCard;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

static CARDS: RwLock<Option<Arc<HashMap<String, Arc<HomeCard>, crate::util::fast::Build>>>> =
    RwLock::new(None);

#[derive(Default)]
pub struct CardIndex(HashMap<String, Arc<HomeCard>, crate::util::fast::Build>);

pub fn index_cards<'a>(cards: impl IntoIterator<Item = &'a HomeCard>) -> CardIndex {
    CardIndex(
        cards
            .into_iter()
            .filter_map(|card| Some((card.id.clone()?, Arc::new(card.clone()))))
            .collect(),
    )
}

pub fn publish_cards(index: CardIndex) {
    if let Ok(mut slot) = CARDS.write() {
        *slot = Some(Arc::new(index.0));
    }
}

pub fn register_cards<'a>(cards: impl IntoIterator<Item = &'a HomeCard>) {
    publish_cards(index_cards(cards));
}

pub(crate) fn card(id: &str) -> Option<Arc<HomeCard>> {
    CARDS.read().ok()?.as_ref()?.get(id).cloned()
}

pub fn card_preview(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.preview())
}

pub fn card_raw(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.raw.cloned())
}
