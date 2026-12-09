use std::cell::RefCell;
use std::collections::HashMap;

use crate::input::nodes::{MENU_RESERVED, NODE_SKIN_COUNT};

#[derive(Default)]
struct Range {
    taken: HashMap<String, (u64, u64), crate::util::fast::Build>,
    free: Vec<u64>,
    issued: u64,
}

thread_local! {
    static RANGES: RefCell<HashMap<u64, Range, crate::util::fast::Build>> =
        RefCell::new(HashMap::default());
}

pub(super) fn known(first: u64, key: &str) -> Option<u64> {
    RANGES.with(|ranges| Some(ranges.borrow().get(&first)?.taken.get(key)?.0))
}

pub(super) fn slot(first: u64, key: &str, frame: u64) -> Option<u64> {
    let end = if first == 0 {
        NODE_SKIN_COUNT - MENU_RESERVED
    } else {
        NODE_SKIN_COUNT
    };
    RANGES.with(|ranges| {
        let mut ranges = ranges.borrow_mut();
        let range = ranges.entry(first).or_default();
        if let Some((slot, used)) = range.taken.get_mut(key) {
            *used = frame;
            return Some(*slot);
        }
        if range.free.is_empty() && first + range.issued >= end {
            let Range { taken, free, .. } = range;
            taken.retain(|_, (slot, used)| {
                let live = *used + 1 >= frame;
                if !live {
                    free.push(*slot);
                }
                live
            });
            free.sort_unstable_by(|a, b| b.cmp(a));
            crate::util::capture::bump_epoch();
        }
        let slot = match range.free.pop() {
            Some(slot) => slot,
            None if first + range.issued < end => {
                range.issued += 1;
                first + range.issued - 1
            }
            None => return None,
        };
        range.taken.insert(key.to_owned(), (slot, frame));
        Some(slot)
    })
}

#[cfg(test)]
mod tests {
    use super::slot;

    #[test]
    fn card_keeps_its_node_after_earlier_rows_stop_being_built() {
        let above = slot(0, "row0.card0", 1);
        let focused = slot(0, "row1.card0", 1);
        assert_eq!(slot(0, "row1.card0", 2), focused);
        assert_ne!(above, focused);
    }
}
