// SPDX-License-Identifier: AGPL-3.0-only
use tera_database::QuestItemChange;
use tera_datacenter::JournalTask;
pub(crate) fn task_item_changes(task: &JournalTask) -> Vec<QuestItemChange> {
    let mut changes = Vec::new();
    for (items, sign) in [(&task.consumed_items, -1), (&task.granted_items, 1)] {
        for item in items {
            if item.item_id != 0 && item.amount > 0 {
                changes.push(QuestItemChange {
                    item: item.item_id,
                    amount: sign * item.amount,
                    restore_missing: false,
                });
            }
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::RuntimeCatalog;

    #[test]
    fn orders_consumption_before_grants_and_skips_invalid_entries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quests.json"),
            r#"[{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":1,
            "ConsumedItems":[{"ItemId":1,"Amount":2},{"ItemId":0,"Amount":4}],
            "GrantedItems":[{"ItemId":2,"Amount":3},{"ItemId":4,"Amount":0}]}]}]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
        let changes = task_item_changes(catalog.quest(1).unwrap().final_task().unwrap());
        assert_eq!(
            changes
                .iter()
                .map(|x| (x.item, x.amount, x.restore_missing))
                .collect::<Vec<_>>(),
            [(1, -2, false), (2, 3, false)]
        );
    }
}
