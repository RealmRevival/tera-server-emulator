// SPDX-License-Identifier: AGPL-3.0-only
//! What merchants pay for the items of players.

use super::*;

/// What keeps the prices of the client from turning into money for nothing.
#[derive(Default)]
pub(super) struct SaleLimits {
    /// Items that players get as often as they like without paying.
    refused: HashSet<u32>,
    /// The least that any merchant asks for an item.
    asks: HashMap<u32, i64>,
}

impl RuntimeCatalog {
    /// What a merchant pays for one `item`: `own_price`, which only merchants of the local rules
    /// have, or the client's price, but never more than any merchant asks for it. Zero is a price
    /// as well; `None` when the merchant does not take the item. The client ships which items can
    /// be sold. Not taken are, as an emulator rule, items that can be had again and again for
    /// nothing: what the native store gives away, and what quests hand out anew
    /// ([`Self::hands_out_anew`]).
    pub fn merchant_pays(&self, item: u32, own_price: Option<i64>) -> Option<i64> {
        let price = own_price.or_else(|| self.items.sell_price(item))?;
        let limits = self.sale_limits();
        (!limits.refused.contains(&item))
            .then(|| limits.asks.get(&item).map_or(price, |&ask| price.min(ask)))
    }

    fn sale_limits(&self) -> &SaleLimits {
        self.sale_limits.get_or_init(|| self.find_sale_limits())
    }

    /// Whether `item` serves a quest alone: a task wants it used, or crafts with it and the quest
    /// hands it out anew.
    pub fn is_used_by_quests(&self, item: u32) -> bool {
        let given = self.sale_limits().refused.contains(&item);
        let mut tasks = self.quests.values().flat_map(|quest| &quest.tasks);
        tasks.any(|task| {
            let uses = matches!(task.kind(), TaskKind::UseItem | TaskKind::ConditionUseItem);
            uses && task.objectives.iter().any(|goal| goal.item_id == item)
                || given && task.crafts.iter().any(|craft| craft.tool == item)
        })
    }

    /// Whether `quest` hands `item` out at its start as a present, which a character gets once.
    /// Anything else it lacks comes back whenever the quest begins anew.
    pub fn is_quest_present(&self, quest: &JournalQuest, item: u32) -> bool {
        self.items.is_tradable(item) && !quest.needs_item(item)
    }

    /// Items that `quest` hands out once more after it was abandoned, or on request. What a task
    /// only takes to give it back does not count.
    fn hands_out_anew<'a>(&'a self, quest: &'a JournalQuest) -> impl Iterator<Item = u32> + 'a {
        let at_start = quest.starting_items.iter().map(|given| given.item_id);
        let by_tasks = quest.tasks.iter().flat_map(|task| {
            let requested = tera_assets::quest_recovery_items(quest.quest_id, task.id);
            let given = task.granted_items.iter().filter(|given| {
                let same = |taken: &&QuestItemAmount| taken.item_id == given.item_id;
                let taken = task.consumed_items.iter().filter(same);
                taken.map(|taken| taken.amount).sum::<i32>() < given.amount
                    && !tera_assets::is_task_present(quest.quest_id, task.id, given.item_id)
            });
            let given = given.map(|given| given.item_id);
            given.chain(requested.iter().map(|&(item, _)| item))
        });
        at_start
            .filter(|&item| !self.is_quest_present(quest, item))
            .chain(by_tasks)
    }

    fn find_sale_limits(&self) -> SaleLimits {
        let quests = self.quests.values();
        let mut refused: HashSet<u32> = quests
            .flat_map(|quest| self.hands_out_anew(quest))
            .chain(self.shop_items.iter().map(|item| item.template_id))
            .collect();
        // What combining makes of such items alone comes as often, at a step of a quest or
        // outside. A start item that stays is needed only once.
        let uses = |start: u32| self.items.mix(start).is_none_or(|mix| mix.uses_start);
        let tasks = self.quests.values().flat_map(|quest| &quest.tasks);
        let at_steps = tasks.flat_map(|task| &task.crafts).map(|craft| {
            let takes = craft.materials.iter().map(|taken| taken.item_id);
            let tool = uses(craft.tool).then_some(craft.tool);
            (craft.result.item_id, takes.chain(tool).collect())
        });
        let outside = self.items.mixes.iter().map(|(&start, mix)| {
            let takes = mix.takes(start).into_iter().map(|(kind, _)| kind);
            (mix.result.0, takes.collect())
        });
        let made: Vec<(u32, Vec<u32>)> = at_steps.chain(outside).collect();
        loop {
            let before = refused.len();
            for (result, takes) in &made {
                if takes.iter().all(|kind| refused.contains(kind)) {
                    refused.insert(*result);
                }
            }
            if refused.len() == before {
                break;
            }
        }
        let mut asks = HashMap::new();
        let goods = tera_assets::all_merchant_items().map(|good| (good.item_id, good.buy_price));
        let configured = self.storefronts.iter().flat_map(Storefront::offers);
        for (item, price) in goods.chain(configured).filter(|&(_, price)| price > 0) {
            let ask = asks.entry(item).or_insert(price);
            *ask = price.min(*ask);
        }
        SaleLimits { refused, asks }
    }
}

#[cfg(test)]
mod tests;
