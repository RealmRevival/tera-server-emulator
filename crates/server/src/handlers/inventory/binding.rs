// SPDX-License-Identifier: AGPL-3.0-only
//! What the contract that binds items (`handlers/binding.rs`) does to the inventory: gear is put
//! on, a crystal goes into worn gear, and either is bound by it.

use super::*;

/// What the player was asked to agree to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Consent {
    /// Wear the item in this slot, or in any that fits it when the slot is another.
    Wear(u32),
    /// Put the crystal into this gear.
    Attach(Gear),
}

impl Inventory<'_> {
    /// The item `id` in the bag, not in its extra pocket.
    fn in_bag(&self, id: i64) -> io::Result<Option<Item>> {
        let item = self.db.item(self.owner, id).map_err(io::Error::other)?;
        Ok(item.filter(|item| item.position.container == Container::Inventory))
    }

    /// Whether wearing `item` binds it, so that the player has to agree first. What the
    /// character already wears stays as it is, bound or not.
    pub(super) fn needs_consent(&self, item: &Item) -> bool {
        !item.soulbound
            && item.position.container != Container::Equipment
            && self.catalog.items.binds_when_worn(item.template)
    }

    /// Everything that can refuse the item, before the client asks its question.
    fn ask(&self, id: i64, slot: u32) -> io::Result<Option<Result<Consent, Update>>> {
        let item = self.db.item(self.owner, id).map_err(io::Error::other)?;
        let Some(item) = item else {
            return Ok(None);
        };
        let pocket = item.position.container == Container::Pocket;
        if !pocket && item.position.container != Container::Inventory {
            return Ok(None);
        }
        let crystal = self.is_crystal(&item);
        if !crystal && (item.amount != 1 || !self.needs_consent(&item)) {
            return Ok(None);
        }
        // Nothing is worn straight from the extra pocket.
        if pocket {
            return Ok(Some(Err(notice("SMT_CANNOT_CONTINUE_CONTRACT", &[])?)));
        }
        if let Some(refused) = self.hindered()? {
            return Ok(Some(Err(refused)));
        }
        if crystal {
            return Ok(Some(match self.may_attach(&item, slot)? {
                Ok(gear) => Ok(Consent::Attach(gear)),
                Err(refusal) => Err(notice(refusal, &[])?),
            }));
        }
        if self.worn_slot(&item, slot)?.is_none() {
            return Ok(None);
        }
        Ok(Some(match self.refusal(&item)? {
            None => Ok(Consent::Wear(slot)),
            Some(refusal) => {
                let name = format!("@item:{}", item.template);
                Err(notice(refusal, &[("ItemName", &name)])?)
            }
        }))
    }
}

/// Whether the item `id` in the bag can be bound now, by wearing it or by putting it into the
/// gear in `slot`. `None` for items that are not bound this way.
pub(crate) async fn may_bind(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    id: i64,
    slot: u32,
) -> io::Result<Option<Result<Consent, Update>>> {
    with_inventory(db, catalog, visit, move |inventory| inventory.ask(id, slot)).await
}

/// Binds the item `id` as the player agreed, if it is still in the bag and what it goes into is
/// still worn. All checks are made again.
pub(crate) async fn bind(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i64,
    consent: Consent,
) -> io::Result<Vec<Vec<u8>>> {
    let update = with_inventory(db, catalog, visit, move |inventory| {
        let Some(item) = inventory.in_bag(id)? else {
            return notice("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
        };
        match consent {
            Consent::Wear(slot) => inventory.wear(&item, slot, true),
            Consent::Attach(gear) => inventory.attach(&item, gear.slot, Some(gear)),
        }
    })
    .await?;
    update.apply(visit).await
}
