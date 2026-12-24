// SPDX-License-Identifier: AGPL-3.0-only
//! NPCs that give HP and MP back for money (`services/healers.tsv`).

use tera_assets::{Restored, healer, healer_fee};

use super::*;
use crate::social::system_message;

/// Adds what the NPC restores to its menu.
pub(super) fn push_entries(
    contact: QuestNpc,
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    let Some((restores, _)) = healer(contact.hunting_zone_id, contact.template_id) else {
        return;
    };
    for &restored in restores {
        if choices.len() >= 5 {
            return;
        }
        let label = match restored {
            Restored::Hp => labels::HEAL_HP,
            Restored::Mp => labels::HEAL_MP,
            Restored::Both => labels::HEAL_BOTH,
        };
        choices.push(Choice::Heal(restored));
        buttons.push(button(label, choices.len() as u32, OPTION_BUTTON));
    }
}

/// What the NPC takes from the player, in copper.
fn price(visit: &Visit, npc: QuestNpc, restored: Restored) -> i64 {
    match healer(npc.hunting_zone_id, npc.template_id) {
        Some((_, false)) => healer_fee(visit.character().Level, restored),
        _ => 0,
    }
}

/// An amount of copper as players count it.
fn in_words(copper: i64) -> String {
    let parts = [
        (copper / 10_000, "gold"),
        (copper / 100 % 100, "silver"),
        (copper % 100, "copper"),
    ];
    let named = parts.iter().filter(|(amount, _)| *amount > 0);
    let named: Vec<_> = named
        .map(|(amount, coin)| format!("{amount} {coin}"))
        .collect();
    if named.is_empty() {
        "Free of charge".into()
    } else {
        format!("Pay {}", named.join(" "))
    }
}

/// Turns the menu into the page that names the price.
pub(super) fn ask(
    visit: &mut Visit,
    dialog: Dialog,
    restored: Restored,
) -> io::Result<Vec<Vec<u8>>> {
    let label = in_words(price(visit, dialog.npc, restored));
    visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
    let id = visit.dialogs.next_id;
    let page = S_DIALOG {
        Buttons: vec![button(&label, 1, OPTION_BUTTON)],
        GameId: dialog.actor,
        Type: MENU_DIALOG,
        Key1: dialog.npc.template_id,
        Key2: u32::from(dialog.npc.hunting_zone_id),
        TextId: dialog.text_id,
        Id: id,
        ..Default::default()
    }
    .encode()?;
    visit.dialogs.active = Some(Dialog {
        id,
        choices: vec![Choice::PayHealer(restored)],
        ..dialog
    });
    Ok(vec![page])
}

/// Takes the price and restores the player. Nobody pays who lacks nothing.
pub(super) async fn pay(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    npc: QuestNpc,
    restored: Restored,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || visit.combat.active_skill_id().is_some() {
        return system_message("SMT_SKILL_CANNOT_USE_ONCOMBAT", &[]);
    }
    let now = visit.vitals();
    let (hp, mp) = (restored != Restored::Mp, restored != Restored::Hp);
    let lacks = (hp && now.hp < now.max_hp) || (mp && now.mp < now.max_mp);
    if now.hp <= 0 || !lacks {
        return Ok(Vec::new());
    }
    let (owner, price) = (visit.character().Id, price(visit, npc, restored));
    let paid = with_database(db.clone(), move |store| {
        store.take_money(owner, price).map_err(io::Error::other)
    });
    if !paid.await? {
        return system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]);
    }
    let healed = visit.change_vitals(|vitals| {
        if hp {
            vitals.hp = vitals.max_hp;
        }
        if mp {
            vitals.mp = vitals.max_mp;
        }
    })?;
    let mut frames = healed.unwrap_or_default();
    if price > 0 {
        frames.extend(inventory::initial(db, catalog, visit).await?);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    #[test]
    fn prices_read_as_coins() {
        assert_eq!(super::in_words(22_848), "Pay 2 gold 28 silver 48 copper");
        assert_eq!(super::in_words(20_005), "Pay 2 gold 5 copper");
        assert_eq!(super::in_words(0), "Free of charge");
    }
}
