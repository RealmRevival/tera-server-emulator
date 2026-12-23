// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn read_reward(compensation: Node<'_>) -> io::Result<Option<QuestReward>> {
    for reward in compensation.named_children("CompensationType")? {
        if reward.value("type")? != "normal" {
            continue;
        }
        let mut items = Vec::new();
        let selectable = reward.value("itemBag")?.eq_ignore_ascii_case("selectable");
        for node in reward.named_children("Item")? {
            let Some(item) = item_amount(node, "templateId", "quantity")? else {
                continue;
            };
            let class = node.value("class")?;
            let class = class.trim();
            if class.is_empty()
                || class.eq_ignore_ascii_case("all")
                || class.eq_ignore_ascii_case("common")
            {
                items.push(QuestRewardItem {
                    item_id: item.item_id,
                    amount: item.amount as u32,
                    character_class: None,
                });
                if selectable {
                    break;
                }
            } else if let Some(class) = super::super::class_index(class) {
                items.push(QuestRewardItem {
                    item_id: item.item_id,
                    amount: item.amount as u32,
                    character_class: Some(class),
                });
            }
        }
        return Ok(Some(QuestReward {
            exp: reward.number::<i64>("exp")?.unwrap_or(0).max(0),
            money: reward.number::<i64>("gold")?.unwrap_or(0).max(0),
            skill_polishing_exp: reward
                .number::<i64>("skillPolishingExp")?
                .unwrap_or(0)
                .max(0),
            items,
        }));
    }
    Ok(None)
}
