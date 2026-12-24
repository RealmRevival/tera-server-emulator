// SPDX-License-Identifier: AGPL-3.0-only
//! Inventory synchronization (`S_INVEN`), item equip/unequip, slot moves, sorting, discard,
//! and sub-handlers for personal warehouse and gear workshop operations.

mod binding;
pub(crate) mod crystals;
pub(crate) mod details;
mod guild_bank;
pub(crate) mod lifetimes;
pub(crate) mod warehouse;
pub use warehouse::{open_guild_bank, open_warehouse_dialog};

use std::{io, sync::Arc};
use tera_database::{Container, Item, ItemSlot, MoveItem, Store};
use tera_datacenter::{RuntimeCatalog, Wearers};
use tera_protocol::{opcode, packets::*, wire::Packet};

pub(crate) use self::binding::{Consent, bind, may_bind};
use self::{crystals::Gear, details::ItemDetails};
use crate::handlers::text::plain_line;
use crate::{
    online::{Linker, game_id},
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

#[derive(Default)]
pub struct Update {
    pub frames: Vec<Vec<u8>>,
    pub appearance: Option<S_USER_EXTERNAL_CHANGE>,
    /// The effects of the worn items changed without their look.
    pub stats: bool,
}

impl Update {
    /// Shows the new look and counts the stats again, as far as they changed; returns all frames
    /// for the player.
    pub(crate) async fn apply(mut self, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
        let stats = self.stats || self.appearance.is_some();
        if let Some(appearance) = self.appearance {
            let emotes =
                crate::handlers::emotes::sync(visit, [appearance.StyleBody, appearance.StyleBack])?;
            self.frames.extend(emotes);
            self.frames.push(visit.publish_equipment(appearance)?);
        }
        if stats {
            visit.refresh_stat_inputs().await?;
            self.frames.push(visit.build_stat_update().encode()?);
        }
        Ok(self.frames)
    }
}

/// What decides whether a character may wear an item.
#[derive(Clone, Copy, Default)]
struct Wearer {
    class: i32,
    race: i32,
    gender: i32,
    level: i32,
    /// Dead or on a Pegasus.
    away: bool,
    gathering: bool,
    fighting: bool,
}

impl Wearer {
    fn new(visit: &Visit) -> Self {
        let character = visit.character();
        Self {
            class: character.Class,
            race: character.Race,
            gender: character.Gender,
            // Reapers are made for level 50 and get their first gear for it.
            level: character
                .Level
                .max(if character.Class == 8 { 50 } else { 1 }),
            away: visit.vitals().hp <= 0 || visit.airborne(),
            gathering: visit.gathering.in_progress(),
            fighting: visit.combat.in_combat(),
        }
    }

    /// The message that keeps the character from ever wearing an item, if any.
    fn unfit(&self, item: Wearers) -> Option<&'static str> {
        let missing = |set: u32, index: i32| {
            let bit = u32::try_from(index)
                .ok()
                .and_then(|bit| 1_u32.checked_shl(bit));
            set != 0 && set & bit.unwrap_or(0) == 0
        };
        if missing(item.races, self.race) {
            Some("SMT_BATTLE_USE_ITEM_DISABLE_RACE")
        } else if missing(item.classes, self.class) {
            Some("SMT_BATTLE_USE_ITEM_DISABLE_CLASS")
        } else if missing(item.genders, self.gender) {
            Some("SMT_CANNOT_USE_CHANGE_GENDER_ITEM")
        } else {
            None
        }
    }

    /// The message that keeps the character from wearing an item now, if any.
    fn refusal(&self, item: Wearers) -> Option<&'static str> {
        self.unfit(item).or_else(|| {
            (self.level < item.level as i32).then_some("SMT_BATTLE_WEAR_ITEM_DISABLE_LEVEL")
        })
    }
}

/// Why the class, race or gender of the character can never wear `template`, if so.
pub(crate) fn not_for(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    template: u32,
) -> Option<&'static str> {
    Wearer::new(visit).unfit(catalog.items.wearers(template))
}

/// The message that keeps the character from using an item that is for others, if any.
pub(crate) fn use_refusal(visit: &Visit, item: Wearers) -> Option<&'static str> {
    Some(match Wearer::new(visit).refusal(item)? {
        "SMT_BATTLE_WEAR_ITEM_DISABLE_LEVEL" => "SMT_BATTLE_USE_ITEM_DISABLE_LEVEL",
        refusal => refusal,
    })
}

struct Inventory<'a> {
    db: &'a mut Store,
    catalog: Arc<RuntimeCatalog>,
    owner: i32,
    game_id: u64,
    owner_name: String,
    wearer: Wearer,
}

impl Inventory<'_> {
    fn pack_items(&self, container: Container, money: i64) -> io::Result<S_ITEMLIST> {
        let items = self
            .db
            .items(self.owner, container)
            .map_err(io::Error::other)?;
        let number = container.bag_number();
        let pockets = if number.is_some() {
            self.db.pockets(self.owner).map_err(io::Error::other)?
        } else {
            Vec::new()
        };
        let own = pockets.iter().find(|pocket| Some(pocket.0) == number);
        let now = self.db.clock().now();
        Ok(S_ITEMLIST {
            Items: items
                .into_iter()
                .map(|item| InventoryItemEntry {
                    Crystals: ItemDetails(&item).crystals(),
                    MergedPassivities: ItemDetails(&item).merged(),
                    PassivitySets: ItemDetails(&item).option_sets(&self.catalog),
                    PassivitySet: ItemDetails(&item).active_set(),
                    ExtraPassivitySets: ItemDetails(&item).extra_sets(),
                    BoundToItem: ItemDetails(&item).bound_to(),
                    Enigma: ItemDetails(&item).unidentified(),
                    HasEtching: item.state.etching.is_some(),
                    Dye: ItemDetails(&item).dye(now).0,
                    DyeSecRemaining: ItemDetails(&item).dye(now).1,
                    DyeDate: ItemDetails(&item).dye(now).2,
                    DyeExpiryDate: ItemDetails(&item).dye(now).3,
                    Id: item.template as i32,
                    DbId: item.db_id as u64,
                    OwnerId: self.owner as u64,
                    Slot: item.position.slot,
                    Amount: item.amount as i32,
                    Enchant: item.enchant as i32,
                    Durability: self.durability(&item),
                    Damaged: item.damaged,
                    SoulboundStatus: i32::from(item.soulbound),
                    BoundToPlayer: if item.soulbound { self.owner as u64 } else { 0 },
                    AvailableUntil: ItemDetails(&item).ends_at(),
                    ..Default::default()
                })
                .collect(),
            GameId: self.game_id,
            Container: if number.is_some() {
                0
            } else {
                container as i32
            },
            Pocket: number.unwrap_or(0),
            NumPockets: 1 + pockets.len() as i32,
            Filter: own.map_or(0, |pocket| pocket.1 as i32),
            Size: self
                .db
                .container_slots(self.owner, container)
                .map_err(io::Error::other)? as i32,
            Money: money,
            ..Default::default()
        })
    }

    fn durability(&self, item: &Item) -> i32 {
        if item.wear > 0
            || (self.catalog.workshop.revive_wear > 0
                && self.catalog.items.slot(item.template).is_some())
        {
            100 - item.wear as i32
        } else {
            0
        }
    }

    fn equipment(&self) -> io::Result<Vec<Item>> {
        self.db
            .items(self.owner, Container::Equipment)
            .map_err(io::Error::other)
    }

    fn item_level(&self, equipped: &[Item]) -> f32 {
        crate::stats::item_level(&self.catalog, equipped)
    }

    fn item_level_frame(&self, item_level: f32) -> io::Result<Vec<u8>> {
        S_USER_ITEMLEVEL_INFO {
            ItemLevelInventory: item_level,
            ItemLevel: item_level,
        }
        .encode()
    }

    fn userdata(&self, item_level: f32) -> io::Result<Vec<u8>> {
        let bought = self
            .db
            .gold_expansions(self.owner)
            .map_err(io::Error::other)?;
        S_INVEN_USERDATA {
            GameId: self.game_id,
            InventoryItemLevel: item_level,
            ItemLevel: item_level,
            BoughtInventoryExpansions: bought as i32,
            ..Default::default()
        }
        .encode()
    }

    fn full_refresh(&self, item_level: f32) -> io::Result<Vec<Vec<u8>>> {
        let money = self.db.money(self.owner).map_err(io::Error::other)?;
        let mut frames = vec![self.userdata(item_level)?];
        for mut bag in self.bags(money)? {
            bag.LastInBatch = false;
            frames.push(bag.encode()?);
        }
        frames.push(self.pack_items(Container::Equipment, money)?.encode()?);
        Ok(frames)
    }

    /// The bag and the extra pockets the character has.
    fn bags(&self, money: i64) -> io::Result<Vec<S_ITEMLIST>> {
        let bag = self.pack_items(Container::Inventory, money)?;
        let pockets = 1..bag.NumPockets;
        let pockets = pockets.filter_map(Container::bag);
        let pockets = pockets.map(|pocket| self.pack_items(pocket, money));
        std::iter::once(Ok(bag)).chain(pockets).collect()
    }

    fn bag_frames(&self) -> io::Result<Vec<Vec<u8>>> {
        let money = self.db.money(self.owner).map_err(io::Error::other)?;
        let mut bags = self.bags(money)?;
        let last = bags.len() - 1;
        for bag in &mut bags[..last] {
            bag.LastInBatch = false;
        }
        bags.iter().map(S_ITEMLIST::encode).collect()
    }

    fn gear_refresh(&self, ack: Option<Vec<u8>>) -> io::Result<Update> {
        let equipment = self.equipment()?;
        let item_level = self.item_level(&equipment);
        let mut frames: Vec<_> = ack.into_iter().collect();
        frames.extend(self.full_refresh(item_level)?);
        frames.push(self.item_level_frame(item_level)?);
        let appearance = appearance(&equipment, self.game_id);
        Ok(Update {
            frames,
            appearance: Some(appearance),
            ..Default::default()
        })
    }

    /// Describes an own item, or one that `offered` names: its owner and the offered amount; or
    /// one that somebody of `linked` sent the player in the chat, as long as it is still theirs.
    fn tooltip(
        &self,
        request: C_SHOW_ITEM_TOOLTIP_EX,
        offered: Option<(i32, u32)>,
        linked: Vec<Linker>,
    ) -> io::Result<Option<Vec<u8>>> {
        let owner = offered.map_or(self.owner, |(owner, _)| owner);
        let id = request.DbId as i64;
        let own = self.db.item(owner, id).map_err(io::Error::other)?;
        // Or somebody offers it at the trade broker.
        let found = match own {
            None => self.db.offered_item(self.owner, id),
            own => Ok(own),
        };
        let mut shown = found.map_err(io::Error::other)?;
        let (mut owner, mut owner_name) = (owner, self.owner_name.clone());
        for (linker, name) in linked {
            if shown.is_some() {
                break;
            }
            shown = self.db.item(linker, id).map_err(io::Error::other)?;
            (owner, owner_name) = (linker, name.to_string());
        }
        let Some(mut item) = shown else {
            return Ok(None);
        };
        if let Some((_, amount)) = offered {
            item.amount = amount;
        }
        let now = self.db.clock().now();
        let etching = ItemDetails(&item).etching(now);
        S_SHOW_ITEM_TOOLTIP {
            Crystals: ItemDetails(&item).crystals(),
            MergedPassivities: ItemDetails(&item).merged(),
            PassivitySets: ItemDetails(&item).option_sets(&self.catalog),
            PassivitySet: ItemDetails(&item).active_set(),
            ExtraPassivitySets: ItemDetails(&item).extra_sets(),
            BoundToItem: ItemDetails(&item).bound_to(),
            Enigma: ItemDetails(&item).unidentified(),
            Type: request.Type as i32,
            DbId: request.DbId,
            DbId2: request.DbId,
            Id: item.template,
            OwnerId: game_id(owner),
            Slot: item.position.slot,
            Container: match item.position.container {
                Container::Broker | Container::Companion => 0,
                container if container.is_bag() => 0,
                container => container as i32,
            },
            Pocket: item.position.container.bag_number().unwrap_or(0),
            Durability: self.durability(&item),
            AmountTotal: item.amount as i32,
            Amount: item.amount as i32,
            Enchant: item.enchant as i32,
            Damaged: item.damaged,
            Soulbound: item.soulbound,
            SoulboundName: if item.soulbound {
                owner_name
            } else {
                String::new()
            },
            SecRemaining: ItemDetails(&item).seconds_left(now),
            Etching1: etching[0].0,
            Etching2: etching[1].0,
            Etching3: etching[2].0,
            Etching4: etching[3].0,
            EtchingSecRemaining1: etching[0].1,
            EtchingSecRemaining2: etching[1].1,
            EtchingSecRemaining3: etching[2].1,
            EtchingSecRemaining4: etching[3].1,
            Dye: ItemDetails(&item).dye(now).0,
            DyeSecRemaining: ItemDetails(&item).dye(now).1,
            DyeDate: ItemDetails(&item).dye(now).2,
            DyeExpiryDate: ItemDetails(&item).dye(now).3,
            ..Default::default()
        }
        .encode()
        .map(Some)
    }

    fn use_equipment(&mut self, request: C_USE_ITEM) -> io::Result<Update> {
        if !matches!(request.OwnerId, 0)
            && request.OwnerId != self.game_id
            && request.OwnerId != self.owner as u64
        {
            return Ok(Update::default());
        }
        let item = if request.DbId == 0 {
            self.db
                .bag_items(self.owner)
                .map_err(io::Error::other)?
                .into_iter()
                .find(|item| item.template == request.ItemId)
        } else {
            self.db
                .item(self.owner, request.DbId as i64)
                .map_err(io::Error::other)?
        };
        let Some(item) = item.filter(|item| {
            item.position.container.is_bag()
                && (request.ItemId == 0 || item.template == request.ItemId)
        }) else {
            return Ok(Update::default());
        };
        if self.catalog.items.slot(item.template).is_none() {
            // Nothing on the server has an answer to this item yet, and it stays.
            return notice("SMT_CANT_USE_ITEM_NOW", &[]);
        }
        self.wear(&item, 0, false)
    }

    /// The slot `item` goes to: the requested one of the two for earrings and rings, else a
    /// free one, else the one with the weaker item. Every other item has only one slot.
    fn worn_slot(&self, item: &Item, requested: u32) -> io::Result<Option<u32>> {
        let Some(first) = self.catalog.items.slot(item.template) else {
            return Ok(None);
        };
        let second = first + 1;
        if !matches!(first, 6 | 8) {
            return Ok(Some(first));
        }
        if requested == first || requested == second {
            return Ok(Some(requested));
        }
        let worn = self.equipment()?;
        let level = |slot| {
            worn.iter()
                .find(|item| item.position.slot == slot)
                .map(|item| {
                    tera_assets::equipment_item_level(item.template, item.enchant as i32)
                        .unwrap_or(0.0)
                })
        };
        Ok(Some(match (level(first), level(second)) {
            (Some(_), None) => second,
            (Some(one), Some(other)) if other < one => second,
            _ => first,
        }))
    }

    /// The answer to a character that cannot change its gear now. The dead and riders of a
    /// Pegasus get no message.
    fn hindered(&self) -> io::Result<Option<Update>> {
        if self.wearer.away {
            return Ok(Some(Update::default()));
        }
        self.wearer
            .gathering
            .then(|| notice("SMT_COLLECTION_CANT_THIS_ACTION", &[]))
            .transpose()
    }

    /// The message that keeps the character from wearing `item`, if any.
    fn refusal(&self, item: &Item) -> io::Result<Option<&'static str>> {
        let items = &self.catalog.items;
        if item.state.traits.unidentified > 0 {
            return Ok(Some("SMT_CANT_EQUIP_UNIDENTIFIED_ITEM"));
        }
        let refusal = self.wearer.refusal(items.wearers(item.template));
        if refusal.is_some()
            || !items.is_unique(item.template)
            // Between its own two slots.
            || item.position.container == Container::Equipment
        {
            return Ok(refusal);
        }
        let twin = self
            .equipment()?
            .iter()
            .any(|worn| worn.template == item.template);
        Ok(twin.then_some("SMT_ALREADY_EQUIP_UNIQUE_ITEM"))
    }

    /// Puts a carried or worn `item` on, in exchange for what is in its slot. An item that is
    /// not worn at all changes nothing. Gear that binds when it is worn needs the player's
    /// consent (`confirmed`, contract 32); it and what should have been bound on pickup is
    /// bound in the same step.
    fn wear(&mut self, item: &Item, requested: u32, confirmed: bool) -> io::Result<Update> {
        if let Err(refused) = self.put_on(item, requested, confirmed)? {
            return Ok(refused);
        }
        self.gear_refresh(Some(
            S_EQUIP_ITEM {
                GameId: self.game_id,
                ItemDbId: item.db_id as u64,
            }
            .encode()?,
        ))
    }

    /// [`Self::wear`] without showing the gear; `Err` has what to tell when it is not worn.
    fn put_on(
        &mut self,
        item: &Item,
        requested: u32,
        confirmed: bool,
    ) -> io::Result<Result<(), Update>> {
        let Some(slot) = self
            .worn_slot(item, requested)?
            .filter(|_| item.amount == 1)
        else {
            return Ok(Err(Update::default()));
        };
        if let Some(refused) = self.hindered()? {
            return Ok(Err(refused));
        }
        if let Some(refusal) = self.refusal(item)? {
            let name = format!("@item:{}", item.template);
            return notice(refusal, &[("ItemName", &name)]).map(Err);
        }
        let consent = self.needs_consent(item);
        if consent && !confirmed {
            return notice("SMT_CANT_UNBIND_NOT_BOUND", &[]).map(Err);
        }
        let bind = consent
            || (item.position.container != Container::Equipment
                && self.catalog.items.binds_on_pickup(item.template));
        let worn = self
            .db
            .wear_item(
                self.owner,
                MoveItem {
                    from: item.position,
                    to: Container::Equipment,
                    destination: Some(slot),
                    swap: true,
                    expected_id: Some(item.db_id),
                },
                bind,
            )
            .map_err(io::Error::other)?;
        Ok(if worn { Ok(()) } else { Err(Update::default()) })
    }

    /// Puts on a gear set. The client keeps the sets and names each slot with its item, or as
    /// empty; slots it does not name stay as they are. Every piece goes by the rules for a
    /// single one, and one that is refused leaves the others alone. What comes off goes into the
    /// bag last, when the pieces that were put on have left it.
    fn wear_set(&mut self, request: C_CHANGE_EQUIP_PRESET) -> io::Result<Update> {
        if !self.is_self(request.GameId) {
            return Ok(Update::default());
        }
        let mut told = Vec::new();
        let mut changed = false;
        let mut slots = std::collections::BTreeMap::new();
        for piece in &request.Items {
            let slot = u32::try_from(piece.Slot).unwrap_or(u32::MAX);
            if slot < Container::Equipment.capacity() {
                slots.entry(slot).or_insert(piece.DbId);
            }
        }
        for (&slot, &id) in slots.iter().filter(|&(_, &id)| id != 0) {
            let item = self.db.item(self.owner, id).map_err(io::Error::other)?;
            let item = item.filter(|item| item.position.container.is_carried());
            let Some(item) = item else {
                told.extend(system_message("SMT_NO_ITEM", &[])?);
                continue;
            };
            let at = item.position;
            let worn = at.container == Container::Equipment && at.slot == slot;
            if worn || self.worn_slot(&item, slot)? != Some(slot) {
                continue;
            }
            match self.put_on(&item, slot, false)? {
                Ok(()) => changed = true,
                Err(refused) => told.extend(refused.frames),
            }
        }
        for (&slot, _) in slots.iter().filter(|&(_, &id)| id == 0) {
            let worn = self.equipment()?;
            if worn.iter().any(|item| item.position.slot == slot) {
                match self.lay_down(slot, None)? {
                    Ok(_) => changed = true,
                    Err(refused) => told.extend(refused.frames),
                }
            }
        }
        let mut update = if changed {
            self.gear_refresh(None)?
        } else {
            Update::default()
        };
        told.append(&mut update.frames);
        update.frames = told;
        Ok(update)
    }

    /// Gives an extra pocket a name of its own.
    fn name_pocket(&mut self, request: &C_CHANGE_POCKET_NAME) -> io::Result<Update> {
        let name = plain_line(&request.Name);
        if !POCKET_NAME.contains(&name.encode_utf16().count()) {
            return Ok(Update::default());
        }
        let cost = tera_assets::constant("pocket_name_price") as i64;
        let named = self
            .db
            .name_pocket(self.owner, request.Pocket, &name, cost)
            .map_err(io::Error::other)?;
        match named {
            None => return Ok(Update::default()),
            Some(false) => return notice("SMT_INVEN_NOT_ENOUGH_MONEY", &[]),
            Some(true) => {}
        }
        let mut frames = self.full_refresh(self.item_level(&self.equipment()?))?;
        frames.extend(pocket_names(self.db, self.owner)?);
        Ok(Update {
            frames,
            ..Default::default()
        })
    }

    fn unequip(&mut self, request: C_UNEQUIP_ITEM) -> io::Result<Update> {
        let bag = i32::try_from(request.Pocket).ok().and_then(Container::bag);
        let Some(container) = bag.filter(|_| self.is_self(request.GameId)) else {
            return Ok(Update::default());
        };
        // The request names what comes off: the gear, or a crystal in it.
        let worn = self.equipment()?.iter().any(|item| {
            item.position.slot == request.ProfileSlot && item.template == request.ItemId
        });
        if request.ItemId == 0 || worn {
            let slot = request.InvenSlot;
            self.take_off(request.ProfileSlot, ItemSlot { container, slot })
        } else if self.catalog.items.crystal(request.ItemId).is_some() {
            self.detach(request.ProfileSlot, request.ItemId)
        } else {
            Ok(Update::default())
        }
    }

    /// Takes off what is worn in `worn` and puts it into the place `requested` in the bag or a
    /// pocket, or into the first free one when that is used. Only when everything is full does it
    /// change places with the item there, if the character can wear that one in its stead.
    fn take_off(&mut self, worn: u32, requested: ItemSlot) -> io::Result<Update> {
        let item = match self.lay_down(worn, Some(requested))? {
            Ok(item) => item,
            Err(refused) => return Ok(refused),
        };
        self.gear_refresh(Some(
            S_UNEQUIP_ITEM {
                GameId: self.game_id,
                ItemDbId: item as u64,
            }
            .encode()?,
        ))
    }

    /// [`Self::take_off`] without showing the gear; `Err` has the answer when the piece did not
    /// go into the bag.
    fn lay_down(
        &mut self,
        worn: u32,
        requested: Option<ItemSlot>,
    ) -> io::Result<Result<i64, Update>> {
        if let Some(refused) = self.hindered()? {
            return Ok(Err(refused));
        }
        let equipment = self.equipment()?;
        let Some(off) = equipment.iter().find(|item| item.position.slot == worn) else {
            return Ok(Err(Update::default()));
        };
        let free = self.db.free_bag_slot(self.owner, off.template);
        let mut bag = bag_snapshot(self.db, self.owner)?;
        let Some(free) = free.map_err(io::Error::other)? else {
            let there = |item: &Item| Some(item.position) == requested;
            if let Some(at) = bag.iter().position(there) {
                let other = bag.swap_remove(at);
                if self.worn_slot(&other, worn)? == Some(worn)
                    && other.amount == 1
                    && !self.needs_consent(&other)
                    && self.refusal(&other)?.is_none()
                {
                    return self.wear(&other, worn, false).map(Err);
                }
            }
            return notice("SMT_INVEN_FULL", &[]).map(Err);
        };
        let place = match requested {
            Some(place) if self.has_room_at(&bag, place)? => place,
            _ => free,
        };
        let result = self
            .db
            .move_item(
                self.owner,
                MoveItem {
                    from: ItemSlot {
                        container: Container::Equipment,
                        slot: worn,
                    },
                    to: place.container,
                    destination: Some(place.slot),
                    swap: false,
                    expected_id: None,
                },
            )
            .map_err(io::Error::other)?;
        Ok(result.ok_or_else(Update::default))
    }

    /// Whether `place` is an empty slot of the bag or of a pocket the character has, which holds
    /// what is in `bag`.
    fn has_room_at(&self, bag: &[Item], place: ItemSlot) -> io::Result<bool> {
        let pockets = self.db.pockets(self.owner).map_err(io::Error::other)?;
        let number = place.container.bag_number();
        let slots = self.db.container_slots(self.owner, place.container);
        Ok(
            number.is_some_and(|number| number as usize <= pockets.len())
                && place.slot < slots.map_err(io::Error::other)?
                && bag.iter().all(|item| item.position != place),
        )
    }

    fn move_or_swap(&mut self, request: C_MOVE_ITEM) -> io::Result<Update> {
        let allowed = |container, pocket| match (container, pocket) {
            (0, pocket) => i32::try_from(pocket).ok().and_then(Container::bag),
            (_, 0) => Container::from_wire(container).filter(|kind| *kind != Container::Vault),
            _ => None,
        };
        let (Some(from), Some(to)) = (
            allowed(request.FromContainer, request.FromPocket),
            allowed(request.ToContainer, request.ToPocket),
        ) else {
            return Ok(Update::default());
        };
        if request.GameId != self.game_id {
            return Ok(Update::default());
        }
        if to == Container::Equipment {
            let items = self.db.items(self.owner, from).map_err(io::Error::other)?;
            let item = items
                .iter()
                .find(|item| item.position.slot == request.FromSlot);
            return match item {
                Some(item) if self.is_crystal(item) => self.attach(item, request.ToSlot, None),
                Some(item) => self.wear(item, request.ToSlot, false),
                None => Ok(Update::default()),
            };
        }
        if from == Container::Equipment {
            let slot = request.ToSlot;
            return self.take_off(
                request.FromSlot,
                ItemSlot {
                    container: to,
                    slot,
                },
            );
        }
        let moved = self
            .db
            .move_item(
                self.owner,
                MoveItem {
                    from: ItemSlot {
                        container: from,
                        slot: request.FromSlot,
                    },
                    to,
                    destination: Some(request.ToSlot),
                    swap: true,
                    expected_id: None,
                },
            )
            .map_err(io::Error::other)?;
        if moved.is_none() {
            return Ok(Update::default());
        }
        Ok(Update {
            frames: self.bag_frames()?,
            ..Default::default()
        })
    }

    fn is_self(&self, game_id: u64) -> bool {
        game_id == 0 || game_id == self.game_id
    }

    fn dispatch(&mut self, code: u16, packet: &[u8]) -> io::Result<Update> {
        let frames = match code {
            opcode::C_SHOW_ITEMLIST => {
                let request = C_SHOW_ITEMLIST::decode(packet)?;
                let container = Container::from_wire(request.Container as u32)
                    .filter(|kind| *kind != Container::Vault);
                if !self.is_self(request.GameId) {
                    return Ok(Update::default());
                }
                let pockets = self.db.pockets(self.owner).map_err(io::Error::other)?;
                let known = 0..=pockets.len() as i32;
                let container = match (container, request.Pocket) {
                    (Some(Container::Inventory), pocket) if known.contains(&pocket) => {
                        Container::bag(pocket)
                    }
                    (kind, 0) => kind,
                    _ => None,
                };
                let Some(container) = container else {
                    return Ok(Update::default());
                };
                let money = self.db.money(self.owner).map_err(io::Error::other)?;
                let mut view = self.pack_items(container, money)?;
                view.Open = true;
                view.Requested = request.Requested;
                vec![
                    self.userdata(self.item_level(&self.equipment()?))?,
                    view.encode()?,
                ]
            }
            opcode::C_REQUEST_USER_ITEMLEVEL_INFO => {
                vec![self.item_level_frame(self.item_level(&self.equipment()?))?]
            }
            opcode::C_USE_ITEM => return self.use_equipment(C_USE_ITEM::decode(packet)?),
            opcode::C_UNEQUIP_ITEM => return self.unequip(C_UNEQUIP_ITEM::decode(packet)?),
            opcode::C_CHANGE_EQUIP_PRESET => {
                return self.wear_set(C_CHANGE_EQUIP_PRESET::decode(packet)?);
            }
            opcode::C_CHANGE_POCKET_NAME => {
                return self.name_pocket(&C_CHANGE_POCKET_NAME::decode(packet)?);
            }
            opcode::C_SET_INVEN_POCKET_GET_FILTER => {
                let request = C_SET_INVEN_POCKET_GET_FILTER::decode(packet)?;
                let filter = u32::try_from(request.Filter).ok();
                let filter = filter.filter(|&filter| tera_assets::is_pocket_filter(filter));
                let Some(filter) = filter else {
                    return Ok(Update::default());
                };
                if !self
                    .db
                    .set_pocket_filter(self.owner, request.Pocket, filter)
                    .map_err(io::Error::other)?
                {
                    return Ok(Update::default());
                }
                self.bag_frames()?
            }
            opcode::C_MOVE_ITEM if packet.len() == 44 => {
                return self.move_or_swap(C_MOVE_ITEM::decode(packet)?);
            }
            opcode::C_DEL_ITEM => {
                let request = C_DEL_ITEM::decode(packet)?;
                let bag = i32::try_from(request.Pocket).ok().and_then(Container::bag);
                let Some(container) = bag.filter(|_| self.is_self(request.GameId)) else {
                    return Ok(Update::default());
                };
                let slot = request.Slot;
                if !self
                    .db
                    .remove_bag_amount(self.owner, ItemSlot { container, slot }, request.Amount)
                    .map_err(io::Error::other)?
                {
                    return Ok(Update::default());
                }
                self.full_refresh(self.item_level(&self.equipment()?))?
            }
            opcode::C_APPLY_INVEN_POCKET_SORT => {
                let request = C_APPLY_INVEN_POCKET_SORT::decode(packet)?;
                let requested: Vec<_> = request
                    .Items
                    .into_iter()
                    .map(|item| (item.DbId, item.Slot))
                    .collect();
                let bag = i32::try_from(request.Pocket).ok().and_then(Container::bag);
                let Some(bag) = bag else {
                    return Ok(Update::default());
                };
                if !self
                    .db
                    .sort_bag(self.owner, bag, &requested)
                    .map_err(io::Error::other)?
                {
                    return Ok(Update::default());
                }
                self.bag_frames()?
            }
            _ => Vec::new(),
        };
        Ok(Update {
            frames,
            ..Default::default()
        })
    }
}

/// Letters of a pocket's name (GF `RESTRICTION_POCKET_NAME`).
const POCKET_NAME: std::ops::RangeInclusive<usize> = 1..=12;

/// The names that `owner` gave its extra pockets, if any. The client has its own for the others.
fn pocket_names(db: &Store, owner: i32) -> io::Result<Option<Vec<u8>>> {
    let names = db.pocket_names(owner).map_err(io::Error::other)?;
    if names.is_empty() {
        return Ok(None);
    }
    let names = names.into_iter();
    let names = names.map(|(pocket, name)| PocketName {
        Name: name,
        Pocket: pocket,
    });
    S_CHANGE_POCKET_NAME {
        Names: names.collect(),
    }
    .encode()
    .map(Some)
}

/// [`pocket_names`] for a character that logs in.
pub(crate) async fn known_pocket_names(db: Database, owner: i32) -> io::Result<Option<Vec<u8>>> {
    with_database(db, move |db| pocket_names(db, owner)).await
}

/// An update that only tells the player something.
fn notice(name: &str, parameters: &[(&str, &str)]) -> io::Result<Update> {
    Ok(Update {
        frames: system_message(name, parameters)?,
        ..Default::default()
    })
}

fn appearance(equipment: &[Item], game_id: u64) -> S_USER_EXTERNAL_CHANGE {
    let slot = |slot| equipment.iter().find(|item| item.position.slot == slot);
    let template = |position| slot(position).map_or(0, |item| item.template);
    let fitted = |position| {
        let fitting = slot(position).and_then(|item| item.state.fitting);
        super::looks::fitting::transform(fitting)
    };
    let dyed = |position| {
        let dye = slot(position).and_then(|item| item.state.dye);
        dye.map_or(0, |dye| dye.colour)
    };
    S_USER_EXTERNAL_CHANGE {
        GameId: game_id,
        Weapon: template(1),
        Body: template(3),
        Hand: template(4),
        Feet: template(5),
        Underwear: template(11),
        Head: template(12),
        Face: template(13),
        WeaponEnchant: slot(1).map_or(0, |weapon| weapon.enchant),
        StyleHead: template(14),
        StyleFace: template(15),
        StyleBack: template(18),
        StyleWeapon: template(16),
        StyleBody: template(17),
        StyleFootprint: template(21),
        WeaponDye: dyed(1),
        BodyDye: dyed(3),
        HandDye: dyed(4),
        FeetDye: dyed(5),
        UnderwearDye: dyed(11),
        StyleBackDye: dyed(18),
        StyleHeadDye: dyed(14),
        StyleFaceDye: dyed(15),
        StyleBodyDye: dyed(17),
        StyleHeadTransform: fitted(14),
        StyleFaceTransform: fitted(15),
        StyleBackTransform: fitted(18),
        UsedStyleHeadTransform: slot(14).is_some_and(|item| item.state.fitting.is_some()),
        ..Default::default()
    }
}

/// What lies in the bag and its extra pockets.
pub(crate) fn bag_snapshot(store: &Store, owner: i32) -> io::Result<Vec<Item>> {
    store.bag_items(owner).map_err(io::Error::other)
}

/// Slots of the bag, each with the number of its pocket.
pub(crate) type ChangedSlots = Vec<(i32, i32)>;

/// Slots whose item or amount differs between two snapshots
/// of the bag.
pub(crate) fn changed_slots(before: &[Item], after: &[Item]) -> ChangedSlots {
    let key = |item: &Item| (item.template, item.amount);
    let place = |item: &Item| {
        let slot = i32::try_from(item.position.slot).ok()?;
        Some((item.position.container.bag_number()?, slot))
    };
    let previous: std::collections::HashMap<_, _> = before
        .iter()
        .filter_map(|item| Some((place(item)?, key(item))))
        .collect();
    let mut slots: ChangedSlots = after
        .iter()
        .filter_map(|item| Some((place(item)?, key(item))))
        .filter(|(place, now)| previous.get(place) != Some(now))
        .map(|(place, _)| place)
        .collect();
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// Highlights the slots a pickup or reward changed ([`changed_slots`], `S_INVEN_CHANGEDSLOT`), the
/// bag and each pocket on its own.
pub(crate) fn changed_slot_frames(slots: ChangedSlots) -> io::Result<Vec<Vec<u8>>> {
    slots
        .chunk_by(|one, next| one.0 == next.0)
        .map(|slots| {
            S_INVEN_CHANGEDSLOT {
                Pocket: slots[0].0,
                Slots: slots
                    .iter()
                    .map(|&(_, slot)| ChangedSlot { Slot: slot })
                    .collect(),
            }
            .encode()
        })
        .collect()
}

pub async fn initial(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, game_id) = (visit.character().Id, visit.game_id());
    with_database(db, move |db| {
        let inventory = Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name: String::new(),
            wearer: Wearer::default(),
        };
        let level = inventory.item_level(&inventory.equipment()?);
        let mut frames = inventory.full_refresh(level)?;
        frames.push(inventory.item_level_frame(level)?);
        Ok(frames)
    })
    .await
}

pub async fn refresh_after_upgrade(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    equipped: bool,
) -> io::Result<Vec<Vec<u8>>> {
    if !equipped {
        return initial(db, catalog, visit).await;
    }
    let (owner, game_id) = (visit.character().Id, visit.game_id());
    let update = with_database(db, move |db| {
        Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name: String::new(),
            wearer: Wearer::default(),
        }
        .gear_refresh(None)
    })
    .await?;
    update.apply(visit).await
}

/// Works with the inventory of `visit`'s character on the store's thread.
async fn with_inventory<T: Send + 'static>(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    work: impl FnOnce(&mut Inventory<'_>) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (owner, game_id, owner_name) = (
        visit.character().Id,
        visit.game_id(),
        visit.character().Name.clone(),
    );
    let wearer = Wearer::new(visit);
    with_database(db, move |db| {
        work(&mut Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name,
            wearer,
        })
    })
    .await
}

/// Describes an item of the player, one the other side offers in an open trade, or one that
/// somebody linked for the player in the chat.
pub(crate) async fn tooltip(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    request: C_SHOW_ITEM_TOOLTIP_EX,
) -> io::Result<Option<Vec<u8>>> {
    let player = visit.character().Id;
    let (offered, linked) = {
        let (online, item) = (visit.online().lock(), request.DbId as i64);
        (
            online.offered_to(player, item),
            online.links.linkers(item, player),
        )
    };
    with_inventory(db, catalog, visit, move |inventory| {
        inventory.tooltip(request, offered, linked)
    })
    .await
}

/// Describes an item the player knows only by its kind. Kinds that do not exist get an answer
/// too, or the client would wait for it.
fn kind_tooltip(catalog: &RuntimeCatalog, visit: &Visit, template: u32) -> io::Result<Vec<u8>> {
    let now = visit.clock.now();
    let dropped = visit.party_rolls_for(template);
    let item = details::new_item(catalog, template, dropped, now);
    let details = ItemDetails(&item);
    S_REPLY_NONDB_ITEM_INFO {
        ItemId: template,
        Enchant: item.enchant as i32,
        Enigma: details.unidentified(),
        BoundToItem: details.bound_to(),
        SecRemaining: i32::try_from(details.seconds_left(now)).unwrap_or(i32::MAX),
        ..Default::default()
    }
    .encode()
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    code: u16,
    packet: Vec<u8>,
) -> io::Result<Update> {
    if code == opcode::C_REQUEST_NONDB_ITEM_INFO {
        let request = C_REQUEST_NONDB_ITEM_INFO::decode(&packet)?;
        return Ok(Update {
            frames: vec![kind_tooltip(&catalog, visit, request.ItemId)?],
            ..Default::default()
        });
    }
    if code == opcode::C_SHOW_ITEM_TOOLTIP_EX {
        let request = C_SHOW_ITEM_TOOLTIP_EX::decode(&packet)?;
        return Ok(Update {
            frames: Vec::from_iter(tooltip(db, catalog, visit, request).await?),
            ..Default::default()
        });
    }
    with_inventory(db, catalog, visit, move |inventory| {
        inventory.dispatch(code, &packet)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_races_and_genders_that_do_not_exist_wear_nothing_limited() {
        let warriors = Wearers {
            classes: 1,
            ..Default::default()
        };
        for class in [-1, 1, 31, 32, i32::MAX, i32::MIN] {
            let wearer = Wearer {
                class,
                ..Default::default()
            };
            assert!(wearer.refusal(warriors).is_some(), "{class}");
            assert!(wearer.refusal(Wearers::default()).is_none());
        }
        assert!(Wearer::default().refusal(warriors).is_none());
    }
}
