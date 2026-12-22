// SPDX-License-Identifier: AGPL-3.0-only
//! Crystals: into and out of the sockets of worn gear, and lost when their owner dies.
//!
//! The client attaches one by moving it from the bag onto the paperdoll and takes one out with
//! the unequip request, which then names the crystal instead of the gear. Nothing is swapped: a
//! socket has to be empty first, and taking a crystal out is free and never destroys it.

use super::*;
use tera_database::Detached;

use crate::damage::{Roll, SplitMix};

/// A worn item: its profile slot and instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gear {
    pub slot: u32,
    pub id: i64,
}

impl Inventory<'_> {
    /// Whether `item` is a crystal by its category, also one without any effect data.
    pub(super) fn is_crystal(&self, item: &Item) -> bool {
        self.catalog
            .items
            .category(item.template)
            .is_some_and(|category| category.to_ascii_lowercase().starts_with("customize_"))
    }

    /// The crystal `id` in the bag.
    pub(super) fn bag_crystal(&self, id: i64) -> io::Result<Option<Item>> {
        let item = self.db.item(self.owner, id).map_err(io::Error::other)?;
        Ok(item.filter(|item| {
            item.position.container == Container::Inventory && self.is_crystal(item)
        }))
    }

    /// The worn item a crystal for `part` goes into: that in the requested slot if the crystal
    /// fits there, else the first with a free socket. `Err` when there is gear but no room.
    fn socketed_gear(
        &self,
        part: tera_datacenter::CrystalPart,
        requested: u32,
    ) -> io::Result<Result<Option<Item>, &'static str>> {
        let mut worn: Vec<_> = self
            .equipment()?
            .into_iter()
            .filter(|gear| part.slots().contains(&gear.position.slot))
            .filter(|gear| {
                self.catalog
                    .items
                    .belongs_in(gear.template, gear.position.slot)
            })
            .collect();
        if part.slots().count() == 1 {
            return Ok(Ok(worn.pop()));
        }
        if part.slots().contains(&requested) {
            return Ok(Ok(worn
                .into_iter()
                .find(|gear| gear.position.slot == requested)));
        }
        Ok(worn
            .into_iter()
            .find(|gear| {
                gear.state.crystals.len() < self.catalog.items.sockets(gear.template) as usize
            })
            .map(Some)
            .ok_or("SMT_CUSTOMIZING_NOT_ENOUGH_CUSTOMIZING_SLOT"))
    }

    /// Checks what the client shows a question about before it binds `crystal` to gear, and
    /// returns that gear.
    pub(super) fn may_bind(
        &self,
        crystal: &Item,
        requested: u32,
    ) -> io::Result<Result<Gear, &'static str>> {
        let Some(kind) = self.catalog.items.crystal(crystal.template) else {
            return Ok(Err("SMT_CUSTOMIZING_INVALID_CUSTOMIZING_ITEM"));
        };
        let gear = match self.socketed_gear(kind.part, requested)? {
            Ok(Some(gear)) => gear,
            Ok(None) => return Ok(Err("SMT_SEAL_PROGRESS_CANCEL_MESSAGE")),
            Err(refusal) => return Ok(Err(refusal)),
        };
        let bound_to = crystal.state.traits.bound_to;
        let level = |template| self.catalog.items.wearers(template).level;
        Ok(if bound_to != 0 && bound_to != gear.template {
            Err("SMT_BOUND_ITEM")
        } else if level(gear.template) < level(crystal.template) {
            Err("SMT_CANNOT_USE_ENCHANTSCROLL_EQUIP_LEVEL")
        } else {
            Ok(Gear {
                slot: gear.position.slot,
                id: gear.db_id,
            })
        })
    }

    /// Puts one of the crystals `item` into worn gear. One that binds needs the player's
    /// consent (contract 32) unless it is bound already; `confirmed` is the gear the player was
    /// asked about, and it goes into no other.
    pub(super) fn attach(
        &mut self,
        item: &Item,
        requested: u32,
        confirmed: Option<Gear>,
    ) -> io::Result<Update> {
        if item.position.container != Container::Inventory {
            return Ok(Update::default());
        }
        if let Some(refused) = self.hindered()? {
            return Ok(refused);
        }
        if self.wearer.fighting {
            return notice("SMT_BATTLE_CANNOT_CUSTOMIZING_ITEM_USE", &[]);
        }
        let catalog = self.catalog.clone();
        let Some(crystal) = catalog.items.crystal(item.template) else {
            return notice("SMT_CUSTOMIZING_INVALID_CUSTOMIZING_ITEM", &[]);
        };
        if let Some(refusal) = self.wearer.refusal(catalog.items.wearers(item.template)) {
            // Things to wear have a message of their own.
            let refusal = match refusal {
                "SMT_BATTLE_WEAR_ITEM_DISABLE_LEVEL" => "SMT_BATTLE_USE_ITEM_DISABLE_LEVEL",
                other => other,
            };
            let name = format!("@item:{}", item.template);
            return notice(refusal, &[("ItemName", &name)]);
        }
        let gear = match self.socketed_gear(crystal.part, requested)? {
            Ok(gear)
                if confirmed
                    .is_some_and(|asked| gear.as_ref().map(|g| g.db_id) != Some(asked.id)) =>
            {
                return notice("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
            }
            Ok(Some(gear)) => gear,
            Ok(None) => return Ok(Update::default()),
            Err(refusal) => return notice(refusal, &[]),
        };
        let bound_to = item.state.traits.bound_to;
        if bound_to != 0 && bound_to != gear.template {
            return notice("SMT_BOUND_ITEM", &[]);
        }
        if crystal.binds && bound_to == 0 && confirmed.is_none() {
            return notice("SMT_CANT_UNBIND_NOT_BOUND", &[]);
        }
        let level = |template| catalog.items.wearers(template).level;
        if level(gear.template) < level(item.template) {
            return notice("SMT_CUSTOMIZING_NOT_THIS_ITEM", &[]);
        }
        let sockets = catalog.items.sockets(gear.template);
        if !self
            .db
            .attach_crystal(self.owner, item, &gear, sockets, crystal.binds)
            .map_err(io::Error::other)?
        {
            return notice("SMT_CUSTOMIZING_NOT_ENOUGH_CUSTOMIZING_SLOT", &[]);
        }
        self.effects_changed()
    }

    /// Takes crystal `template` out of the gear worn in `slot`.
    pub(super) fn detach(&mut self, slot: u32, template: u32) -> io::Result<Update> {
        if let Some(refused) = self.hindered()? {
            return Ok(refused);
        }
        if self.wearer.fighting {
            return notice("SMT_BATTLE_CANNOT_CUSTOMIZING_ITEM_CANCEL", &[]);
        }
        let crystal = self.catalog.items.crystal(template);
        let binds = crystal.is_some_and(|crystal| crystal.binds);
        match self
            .db
            .detach_crystal(self.owner, slot, template, binds)
            .map_err(io::Error::other)?
        {
            Detached::Done => self.effects_changed(),
            Detached::Missing => notice("SMT_CUSTOMIZING_NOT_EXIST_DETACH_ITEM", &[]),
            Detached::BagFull => notice("SMT_INVEN_FULL", &[]),
        }
    }

    /// The items after a crystal came or went: the look stays, the effects do not.
    fn effects_changed(&self) -> io::Result<Update> {
        Ok(Update {
            frames: self.full_refresh(self.item_level(&self.equipment()?))?,
            stats: true,
            ..Default::default()
        })
    }
}

/// What keeps the crystals of a character whole when it dies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ward {
    None,
    /// An abnormality that saves one crystal per stack.
    Stack(u32),
    /// Nothing breaks, and nothing is used up.
    All,
}

/// What a death did to the crystals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loss {
    Nothing,
    /// This abnormality took the loss.
    Warded(u32),
    /// The crystal that broke.
    Broken(u32),
}

/// The crystal in `worn` that breaks, with the item it sits in. One number decides for all of
/// them: every crystal with a higher chance is a candidate, and one of these is picked evenly.
fn breaking(
    catalog: &RuntimeCatalog,
    worn: &[Item],
    rng: &mut impl Roll,
) -> Option<(i64, tera_database::Crystal)> {
    let draw = rng.unit();
    let candidates: Vec<_> = worn
        .iter()
        .flat_map(|gear| gear.state.crystals.iter().map(|one| (gear.db_id, *one)))
        .filter(|(_, one)| {
            catalog
                .items
                .crystal(one.item)
                .is_some_and(|crystal| f64::from(crystal.death_chance) > draw)
        })
        .collect();
    let last = i32::try_from(candidates.len()).ok()?.checked_sub(1)?;
    (last >= 0).then(|| candidates[rng.between(0, last) as usize])
}

/// Breaks a crystal of the dead character `owner`, unless `ward` prevents it.
pub(crate) fn lose_on_death(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    ward: Ward,
) -> io::Result<Loss> {
    let worn = store
        .items(owner, Container::Equipment)
        .map_err(io::Error::other)?;
    // From the operating system, so nothing the player sees tells anything about it.
    let seed = getrandom::u64().map_err(|error| io::Error::other(error.to_string()))?;
    let Some((gear, crystal)) = breaking(catalog, &worn, &mut SplitMix(seed)) else {
        return Ok(Loss::Nothing);
    };
    match ward {
        Ward::All => Ok(Loss::Nothing),
        Ward::Stack(id) => Ok(Loss::Warded(id)),
        Ward::None => {
            let broken = store
                .break_crystal(owner, gear, &crystal)
                .map_err(io::Error::other)?;
            Ok(if broken {
                Loss::Broken(crystal.item)
            } else {
                Loss::Nothing
            })
        }
    }
}

/// Settles the crystals of a character that has just died, once per death.
pub(crate) async fn settle_death(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !visit.settle_death() {
        return Ok(Vec::new());
    }
    let (owner, ward) = (visit.character().Id, visit.crystal_ward());
    let rules = catalog.clone();
    let loss = with_database(db.clone(), move |store| {
        lose_on_death(store, &rules, owner, ward)
    })
    .await?;
    match loss {
        Loss::Nothing => Ok(Vec::new()),
        Loss::Warded(id) => {
            let last = visit.abnormality_stacks(id) <= 1;
            let mut frames = system_message(
                if last {
                    "SMT_DISAPPEAR_CRYSTAL_PROTECTION"
                } else {
                    "SMT_SUBTRACTION_CRYSTAL_PROTECTION"
                },
                &[],
            )?;
            frames.extend(visit.spend_stack(id)?);
            Ok(frames)
        }
        Loss::Broken(template) => {
            let mut frames = initial(db, catalog, visit).await?;
            let name = format!("@item:{template}");
            frames.extend(system_message(
                "SMT_CUSTOMIZING_ONDEAD_DESTROYED",
                &[("ItemName", &name)],
            )?);
            visit.refresh_stat_inputs().await?;
            frames.push(visit.build_stat_update().encode()?);
            Ok(frames)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_database::{Crystal, ItemState};

    /// Draws the listed values, and no more than those.
    struct Fixed<'a>(&'a [f64]);

    impl Roll for Fixed<'_> {
        fn unit(&mut self) -> f64 {
            let (&next, rest) = self.0.split_first().expect("no further draw");
            self.0 = rest;
            next
        }
    }

    /// A sword with a crystal that never breaks (31), and two rings with one of 36% (32) and one
    /// that always breaks (33).
    fn worn() -> (tempfile::TempDir, RuntimeCatalog, Vec<Item>) {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("item_metadata.json"),
            r#"{"equipment":{},"cooldowns":{},"categories":{"10":"dual","11":"ring"},
                "crystals":{"31":{"Part":"Weapon","Passivities":[1]},
                    "32":{"Part":"Accessory","Passivities":[1],"DeathChance":0.36},
                    "33":{"Part":"Accessory","Passivities":[1],"DeathChance":1.0}}}"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let mut store = Store::open(&temp.path().join("test.db")).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(store.create("first", &user).unwrap());
        rusqlite::Connection::open(temp.path().join("test.db"))
            .unwrap()
            .execute_batch(
                "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
                 VALUES (1,1,10,14,1,1),(2,1,11,14,8,1),(3,1,11,14,9,1);",
            )
            .unwrap();
        for (gear, crystal) in [(1, 31), (2, 32), (3, 33)] {
            let state = ItemState {
                crystals: vec![Crystal {
                    socket: 0,
                    item: crystal,
                    bound: false,
                }],
                ..Default::default()
            };
            assert!(store.set_item_state(1, gear, &state).unwrap());
        }
        let items = store.items(1, Container::Equipment).unwrap();
        (temp, catalog, items)
    }

    #[test]
    fn one_draw_decides_and_one_candidate_breaks() {
        let (_temp, catalog, worn) = worn();
        let breaks = |draws: &[f64]| {
            breaking(&catalog, &worn, &mut Fixed(draws)).map(|(gear, one)| (gear, one.item))
        };
        // Below 0.36 both rings are at risk, and the second draw picks one of them.
        assert_eq!(breaks(&[0.3599, 0.49]), Some((2, 32)));
        assert_eq!(breaks(&[0.0, 0.51]), Some((3, 33)));
        // Above only the certain one, whatever the pick.
        assert_eq!(breaks(&[0.3601, 0.99]), Some((3, 33)));
        assert_eq!(breaks(&[0.9999, 0.0]), Some((3, 33)));
        // Without it nothing breaks, and nothing more is drawn. The weapon's never does.
        let safe = &worn[..2];
        assert!(breaking(&catalog, safe, &mut Fixed(&[0.3601])).is_none());
        assert!(breaking(&catalog, &worn[..1], &mut Fixed(&[0.0])).is_none());
        assert!(breaking(&catalog, &[], &mut Fixed(&[0.0])).is_none());
    }
}
