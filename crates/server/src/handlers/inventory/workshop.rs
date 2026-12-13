// SPDX-License-Identifier: AGPL-3.0-only
//! Local controls for inventory operations without a verified desktop request.
use super::*;

pub(crate) async fn handle(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    args: &str,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let fields: Vec<_> = args.split_whitespace().collect();
    let (operation, value) = match fields.as_slice() {
        [op @ ("expand" | "collect")] => (*op, 0),
        [
            op @ ("save" | "apply" | "filter" | "bind" | "unbind" | "repair" | "combine"
            | "dismantle"),
            value,
        ] if let Ok(number) = value.parse::<u32>() => (*op, number),
        _ => {
            return crate::social::system_chat(
                "Use !gear with expand, collect, filter <item>, save/apply <preset> or bind/unbind/repair/combine/dismantle <bag slot>.",
            );
        }
    };
    if visit.vitals().hp <= 0 {
        return crate::social::system_chat("Revive before using the workshop.");
    }
    let equipped = operation == "apply";
    let operation = operation.to_owned();
    let cat = catalog.clone();
    let changed = with_database(db.clone(), move |store| {
        execute(store, &cat, owner, &operation, value).map_err(io::Error::other)
    })
    .await?;
    if !changed {
        return crate::social::system_chat(
            "Workshop request rejected. Check the slot, rule, balance and available space.",
        );
    }
    let mut frames = refresh_after_upgrade(db, catalog, visit, equipped).await?;
    frames.extend(crate::social::system_chat("Workshop updated.")?);
    Ok(frames)
}

fn execute(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    op: &str,
    value: u32,
) -> tera_database::StoreResult<bool> {
    let rules = &catalog.workshop;
    match op {
        "expand" => return store.unlock_pocket(owner, rules.pocket_cost),
        "filter" => return store.set_pocket_filter(owner, value),
        "collect" => return store.collect_pocket(owner),
        "save" => return store.save_preset(owner, value),
        "apply" => return store.apply_preset(owner, value),
        _ => {}
    }
    let Some(item) = store
        .items(owner, Container::Inventory)?
        .into_iter()
        .find(|item| item.position.slot == value)
    else {
        return Ok(false);
    };
    if matches!(op, "combine" | "dismantle") {
        let Some(rule) = rules
            .recipes
            .iter()
            .find(|r| r.operation == op && r.input == item.template)
        else {
            return Ok(false);
        };
        return store.convert_stack(
            owner,
            &item,
            rule.required,
            rule.output,
            rule.amount,
            rule.cost,
        );
    }
    if catalog
        .items
        .category(item.template)
        .and_then(equipment_slot)
        .is_none()
    {
        return Ok(false);
    }
    match op {
        "bind" => store.set_binding(owner, &item, true, 0),
        "unbind" => store.set_binding(owner, &item, false, rules.unbind_cost),
        "repair" => store.repair_item(owner, &item, rules.repair_per_point),
        _ => Ok(false),
    }
}
