// SPDX-License-Identifier: AGPL-3.0-only
//! Items that players link in the chat. Who was sent such a link may look at the item, although it
//! belongs to somebody else.

use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

/// The links that are kept of each player; the oldest go first, and nobody else's.
const KEPT: usize = 40;
/// The links that are kept in all: those of 250 players who link without end.
const KEPT_IN_ALL: usize = 10_000;
/// How many links of one message count.
const PER_MESSAGE: usize = 8;

#[derive(Default)]
pub struct ItemLinks {
    recent: VecDeque<Link>,
}

struct Link {
    item: i64,
    linker: Linker,
    /// The characters it was sent to.
    readers: HashSet<i32>,
}

/// Who linked an item: the character and its name.
pub(crate) type Linker = (i32, Arc<str>);

impl ItemLinks {
    /// Keeps the items that `message` of the character `owner` to `readers` links. Whether it
    /// really has them is asked when somebody looks.
    pub(crate) fn keep(&mut self, (owner, name): (i32, &str), message: &str, readers: &[i32]) {
        if readers.is_empty() || !message.contains(ITEM_LINK) {
            return;
        }
        let name: Arc<str> = name.into();
        for item in linked_items(message).take(PER_MESSAGE) {
            let known = |link: &Link| link.item == item && link.linker.0 == owner;
            let before = self.recent.iter().position(known);
            // Who read an earlier link to it still sees that one.
            let mut link = before
                .and_then(|place| self.recent.remove(place))
                .unwrap_or_else(|| Link {
                    item,
                    linker: (owner, name.clone()),
                    readers: HashSet::new(),
                });
            link.readers.extend(readers);
            let mut own = self.recent.iter().enumerate();
            let first = own.find(|(_, link)| link.linker.0 == owner);
            let first = first.map(|(place, _)| place);
            let count = self.recent.iter().filter(|link| link.linker.0 == owner);
            if count.count() >= KEPT
                && let Some(first) = first
            {
                self.recent.remove(first);
            } else if self.recent.len() >= KEPT_IN_ALL {
                self.recent.pop_front();
            }
            self.recent.push_back(link);
        }
    }

    /// Everybody who sent `reader` a link to `item`, the latest first. Only one of them can have it.
    pub(crate) fn linkers(&self, item: i64, reader: i32) -> Vec<Linker> {
        let sent = |link: &&Link| link.item == item && link.readers.contains(&reader);
        let recent = self.recent.iter().rev();
        recent
            .filter(sent)
            .map(|link| link.linker.clone())
            .collect()
    }

    /// The character logs out, and the chat it could look things up in is gone.
    pub(crate) fn forget_reader(&mut self, reader: i32) {
        self.recent.retain_mut(|link| {
            link.readers.remove(&reader);
            !link.readers.is_empty()
        });
    }
}

/// The start of the link to one item: `1#####<kind>@<instance>@<name>`.
const ITEM_LINK: &str = "1#####";

/// The instances of the items that `message` links.
fn linked_items(message: &str) -> impl Iterator<Item = i64> {
    message.split(ITEM_LINK).skip(1).filter_map(|link| {
        let mut parts = link.split('@');
        parts.next()?.parse::<u32>().ok()?;
        let instance = parts.next()?.parse().ok()?;
        (instance > 0).then_some(instance)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_from_messages_and_the_oldest_go() {
        let link = |item: i64| {
            format!(r#"<ChatLinkAction param="1#####299001@{item}@Alice">[Staff]</ChatLinkAction>"#)
        };
        let two = format!("<FONT>look: {} and {}</FONT>", link(7), link(8));
        assert_eq!(Vec::from_iter(linked_items(&two)), [7, 8]);
        for bad in [
            "",
            "1#####",
            "1#####299001",
            "1#####299001@@Alice",
            "1#####x@7@Alice",
            "1#####299001@-7@Alice",
            "2#####299001@",
        ] {
            assert_eq!(linked_items(bad).count(), 0, "{bad}");
        }
        let mut links = ItemLinks::default();
        links.keep((1, "Alice"), &two, &[2]);
        let many: String = (100..200).map(link).collect();
        links.keep((1, "Alice"), &many, &[2]);
        assert!(!links.linkers(107, 2).is_empty() && links.linkers(108, 2).is_empty());
        // Who links without end loses only their own.
        for item in 1_000..3_000 {
            links.keep((5, "Eve"), &link(item), &[2]);
        }
        assert_eq!(links.recent.len(), 10 + KEPT);
        assert!(links.linkers(1_000, 2).is_empty() && !links.linkers(2_999, 2).is_empty());
        assert!(!links.linkers(7, 2).is_empty());
        for owner in 0..300 {
            for item in 0..KEPT as i64 {
                links.keep((100 + owner, "Many"), &link(5_000 + item), &[2]);
            }
        }
        assert_eq!(links.recent.len(), KEPT_IN_ALL);
    }

    #[test]
    fn only_who_was_sent_a_link_may_follow_it() {
        let link = "1#####299001@7@Alice";
        let (alice, eve) = ((1, "Alice"), (5, "Eve"));
        let mut links = ItemLinks::default();
        let from = |links: &ItemLinks, reader: i32| {
            let linkers = links.linkers(7, reader).into_iter();
            Vec::from_iter(linkers.map(|(id, _)| id))
        };
        // Said where nobody else was.
        links.keep(alice, link, &[]);
        links.keep(alice, link, &[2]);
        assert_eq!((from(&links, 2), from(&links, 3)), (vec![1], vec![]));
        // A second audience does not take it from the first.
        links.keep(alice, link, &[3]);
        assert_eq!((from(&links, 2), from(&links, 3)), (vec![1], vec![1]));
        assert_eq!(links.recent.len(), 1);
        // Neither does somebody who links what is not theirs, and their link opens nothing for
        // themselves.
        links.keep(eve, link, &[2]);
        assert_eq!((from(&links, 2), from(&links, 5)), (vec![5, 1], vec![]));
        links.forget_reader(2);
        assert_eq!((from(&links, 2), from(&links, 3)), (vec![], vec![1]));
        links.forget_reader(3);
        assert!(links.recent.is_empty());
    }
}
