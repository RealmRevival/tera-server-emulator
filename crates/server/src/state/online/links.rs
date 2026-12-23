// SPDX-License-Identifier: AGPL-3.0-only
//! Items that players link in the chat. Who reads such a link may look at the item, although it
//! belongs to somebody else.

use std::{collections::VecDeque, sync::Arc};

/// The links that are kept; the oldest go first.
const KEPT: usize = 1_000;
/// How many links of one message count.
const PER_MESSAGE: usize = 8;

#[derive(Default)]
pub struct ItemLinks {
    /// Instance and who linked it.
    recent: VecDeque<(i64, Linker)>,
}

/// Who linked an item: the character and its name.
pub(crate) type Linker = (i32, Arc<str>);

impl ItemLinks {
    /// Keeps the items that `message` of the character `owner` links. Whether it really has them
    /// is asked when somebody looks.
    pub(crate) fn keep(&mut self, (owner, name): (i32, &str), message: &str) {
        if !message.contains(ITEM_LINK) {
            return;
        }
        let name: Arc<str> = name.into();
        for item in linked_items(message).take(PER_MESSAGE) {
            self.recent.retain(|(kept, _)| *kept != item);
            if self.recent.len() >= KEPT {
                self.recent.pop_front();
            }
            self.recent.push_back((item, (owner, name.clone())));
        }
    }

    pub(crate) fn linker(&self, item: i64) -> Option<Linker> {
        let mut recent = self.recent.iter().rev();
        recent
            .find(|(kept, _)| *kept == item)
            .map(|(_, linker)| linker.clone())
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
        links.keep((1, "Alice"), &two);
        assert_eq!(links.linker(7).unwrap().0, 1);
        // Somebody else has it now.
        links.keep((2, "Boris"), &link(7));
        assert_eq!(links.linker(7).unwrap(), (2, "Boris".into()));
        let many: String = (100..200).map(link).collect();
        links.keep((1, "Alice"), &many);
        assert!(links.linker(107).is_some() && links.linker(108).is_none());
        for item in 1_000..3_000 {
            links.keep((1, "Alice"), &link(item));
        }
        assert_eq!(links.recent.len(), KEPT);
        assert!(links.linker(7).is_none() && links.linker(2_999).is_some());
    }
}
