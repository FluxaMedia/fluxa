use crate::model::HomeCard;
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, RwLock};

static CARDS: RwLock<Option<CardIndex>> = RwLock::new(None);

#[derive(Default)]
pub struct CardIndex(HashMap<String, SharedCard, crate::util::fast::Build>);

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
    CardIndex(
        lists
            .into_iter()
            .flat_map(|list| {
                list.iter().enumerate().filter_map(|(at, card)| {
                    let list = list.clone();
                    Some((card.id.clone()?, SharedCard { list, at }))
                })
            })
            .collect(),
    )
}

pub fn publish_cards(index: CardIndex) {
    if let Ok(mut slot) = CARDS.write() {
        *slot = Some(index);
    }
}

pub fn register_cards<'a>(lists: impl IntoIterator<Item = &'a Arc<[HomeCard]>>) {
    publish_cards(index_cards(lists));
}

pub(crate) fn card(id: &str) -> Option<SharedCard> {
    CARDS.read().ok()?.as_ref()?.0.get(id).cloned()
}

pub fn card_preview(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.preview())
}

pub fn card_raw(id: &str) -> Option<serde_json::Value> {
    card(id).map(|card| card.raw.cloned())
}
