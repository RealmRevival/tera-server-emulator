// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, Item, ItemSlot, MoveItem, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    world::Visit,
};

const WAREHOUSE_SLOTS: u32 = 72;
const WAREHOUSE_CONTRACT: i32 = 26;
static NEXT_WAREHOUSE_ID: AtomicI32 = AtomicI32::new(1);

#[derive(Default)]
pub struct Update {
    pub frames: Vec<Vec<u8>>,
    pub appearance: Option<S_USER_EXTERNAL_CHANGE>,
}

struct Inventory<'a> {
    db: &'a mut Store,
    catalog: Arc<RuntimeCatalog>,
    owner: i32,
    game_id: u64,
    owner_name: String,
}

impl Inventory<'_> {
    fn pack_items(&self, container: Container, money: i64) -> io::Result<S_ITEMLIST> {
        let items = self
            .db
            .items(self.owner, container)
            .map_err(io::Error::other)?;
        Ok(S_ITEMLIST {
            Items: items
                .into_iter()
                .map(|item| InventoryItemEntry {
                    Id: item.template as i32,
                    DbId: item.db_id as u64,
                    OwnerId: self.owner as u64,
                    Slot: item.position.slot,
                    Amount: item.amount as i32,
                    Enchant: item.enchant as i32,
                    SoulboundStatus: i32::from(item.soulbound),
                    BoundToPlayer: if item.soulbound { self.owner as u64 } else { 0 },
                    ..Default::default()
                })
                .collect(),
            GameId: self.game_id,
            Container: container as i32,
            Size: container.capacity() as i32,
            Money: money,
            ..Default::default()
        })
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
        S_INVEN_USERDATA {
            GameId: self.game_id,
            InventoryItemLevel: item_level,
            ItemLevel: item_level,
            ..Default::default()
        }
        .encode()
    }

    fn full_refresh(&self, item_level: f32) -> io::Result<Vec<Vec<u8>>> {
        let money = self.db.money(self.owner).map_err(io::Error::other)?;
        let mut inventory = self.pack_items(Container::Inventory, money)?;
        inventory.LastInBatch = false;
        Ok(vec![
            self.userdata(item_level)?,
            inventory.encode()?,
            self.pack_items(Container::Equipment, money)?.encode()?,
        ])
    }

    fn inventory_frame(&self) -> io::Result<Vec<u8>> {
        let money = self.db.money(self.owner).map_err(io::Error::other)?;
        self.pack_items(Container::Inventory, money)?.encode()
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
        })
    }

    fn warehouse_frame(&self, offset: i32) -> io::Result<Vec<u8>> {
        let items = self
            .db
            .items(self.owner, Container::Vault)
            .map_err(io::Error::other)?;
        S_VIEW_WARE_EX {
            GameId: self.game_id,
            Container: Container::Vault as i32,
            Offset: offset.max(0),
            Slots: WAREHOUSE_SLOTS as i16,
            Items: items
                .into_iter()
                .map(|item| WareItemEntry {
                    Id: item.template as i32,
                    DbId: item.db_id as u64,
                    OwnerId: self.owner as u64,
                    Slot: item.position.slot as i32,
                    Amount: item.amount as i32,
                    Enchant: item.enchant as i32,
                    SoulboundStatus: i32::from(item.soulbound),
                })
                .collect(),
            ..Default::default()
        }
        .encode()
    }

    fn tooltip(&self, request: C_SHOW_ITEM_TOOLTIP_EX) -> io::Result<Option<Vec<u8>>> {
        let Some(item) = self
            .db
            .item(self.owner, request.DbId as i64)
            .map_err(io::Error::other)?
        else {
            return Ok(None);
        };
        S_SHOW_ITEM_TOOLTIP {
            Type: request.Type as i32,
            DbId: request.DbId,
            DbId2: request.DbId,
            Id: item.template,
            OwnerId: self.game_id,
            Slot: item.position.slot,
            Container: item.position.container as i32,
            AmountTotal: item.amount as i32,
            Amount: item.amount as i32,
            Enchant: item.enchant as i32,
            Soulbound: item.soulbound,
            SoulboundName: if item.soulbound {
                self.owner_name.clone()
            } else {
                String::new()
            },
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
                .items(self.owner, Container::Inventory)
                .map_err(io::Error::other)?
                .into_iter()
                .find(|item| item.template == request.ItemId)
        } else {
            self.db
                .item(self.owner, request.DbId as i64)
                .map_err(io::Error::other)?
        };
        let Some(item) = item.filter(|item| {
            item.position.container == Container::Inventory
                && item.amount == 1
                && (request.ItemId == 0 || item.template == request.ItemId)
        }) else {
            return Ok(Update::default());
        };
        let Some(slot) = self
            .catalog
            .items
            .category(item.template)
            .and_then(equipment_slot)
        else {
            return Ok(Update::default());
        };
        let moved = self
            .db
            .move_item(
                self.owner,
                MoveItem {
                    from: item.position,
                    to: Container::Equipment,
                    destination: Some(slot),
                    swap: true,
                    expected_id: Some(item.db_id),
                },
            )
            .map_err(io::Error::other)?;
        if moved.is_none() {
            return Ok(Update::default());
        }
        self.gear_refresh(Some(
            S_EQUIP_ITEM {
                GameId: self.game_id,
                ItemDbId: item.db_id as u64,
            }
            .encode()?,
        ))
    }

    fn unequip(&mut self, request: C_UNEQUIP_ITEM) -> io::Result<Update> {
        if request.Pocket != 0 || !self.is_self(request.GameId) {
            return Ok(Update::default());
        }
        let destination =
            (request.InvenSlot < Container::Inventory.capacity()).then_some(request.InvenSlot);
        let result = self
            .db
            .move_item(
                self.owner,
                MoveItem {
                    from: ItemSlot {
                        container: Container::Equipment,
                        slot: request.ProfileSlot,
                    },
                    to: Container::Inventory,
                    destination,
                    swap: false,
                    expected_id: None,
                },
            )
            .map_err(io::Error::other)?;
        let Some(item) = result else {
            return Ok(Update::default());
        };
        self.gear_refresh(Some(
            S_UNEQUIP_ITEM {
                GameId: self.game_id,
                ItemDbId: item as u64,
            }
            .encode()?,
        ))
    }

    fn move_or_swap(&mut self, request: C_MOVE_ITEM) -> io::Result<Update> {
        let allowed =
            |container| Container::from_wire(container).filter(|kind| *kind != Container::Vault);
        let (Some(from), Some(to)) = (allowed(request.FromContainer), allowed(request.ToContainer))
        else {
            return Ok(Update::default());
        };
        if request.GameId != self.game_id || request.FromPocket != 0 || request.ToPocket != 0 {
            return Ok(Update::default());
        }
        let destination_slot = if to == Container::Equipment && request.ToSlot == 0 {
            let Some(item) = self
                .db
                .items(self.owner, from)
                .map_err(io::Error::other)?
                .into_iter()
                .find(|item| item.position.slot == request.FromSlot)
            else {
                return Ok(Update::default());
            };
            let Some(slot) = self
                .catalog
                .items
                .category(item.template)
                .and_then(equipment_slot)
            else {
                return Ok(Update::default());
            };
            slot
        } else {
            request.ToSlot
        };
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
                    destination: Some(destination_slot),
                    swap: true,
                    expected_id: None,
                },
            )
            .map_err(io::Error::other)?;
        if moved.is_none() {
            return Ok(Update::default());
        }
        if from == Container::Equipment || to == Container::Equipment {
            self.gear_refresh(None)
        } else {
            Ok(Update {
                frames: vec![self.inventory_frame()?],
                appearance: None,
            })
        }
    }

    fn move_warehouse(
        &mut self,
        from: ItemSlot,
        to: Container,
        target: i32,
        id: u64,
        offset: i32,
    ) -> io::Result<Vec<Vec<u8>>> {
        let destination = u32::try_from(target).ok();
        if destination.is_some_and(|slot| slot >= WAREHOUSE_SLOTS) {
            return Ok(Vec::new());
        }
        let result = self
            .db
            .move_item(
                self.owner,
                MoveItem {
                    from,
                    to,
                    destination,
                    swap: true,
                    expected_id: (id != 0).then_some(id as i64),
                },
            )
            .map_err(io::Error::other)?;
        if result.is_some() {
            Ok(vec![self.inventory_frame()?, self.warehouse_frame(offset)?])
        } else {
            Ok(Vec::new())
        }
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
                let Some(container) =
                    container.filter(|_| request.Pocket == 0 && self.is_self(request.GameId))
                else {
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
            opcode::C_SHOW_ITEM_TOOLTIP_EX => self
                .tooltip(C_SHOW_ITEM_TOOLTIP_EX::decode(packet)?)?
                .into_iter()
                .collect(),
            opcode::C_REQUEST_USER_ITEMLEVEL_INFO => {
                vec![self.item_level_frame(self.item_level(&self.equipment()?))?]
            }
            opcode::C_USE_ITEM => return self.use_equipment(C_USE_ITEM::decode(packet)?),
            opcode::C_UNEQUIP_ITEM => return self.unequip(C_UNEQUIP_ITEM::decode(packet)?),
            opcode::C_MOVE_ITEM if packet.len() == 44 => {
                return self.move_or_swap(C_MOVE_ITEM::decode(packet)?);
            }
            opcode::C_DEL_ITEM => {
                let request = C_DEL_ITEM::decode(packet)?;
                if request.Pocket != 0
                    || !self.is_self(request.GameId)
                    || !self
                        .db
                        .remove_inventory_amount(self.owner, request.Slot, request.Amount)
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
                if request.Pocket != 0
                    || !self
                        .db
                        .sort_inventory(self.owner, &requested)
                        .map_err(io::Error::other)?
                {
                    return Ok(Update::default());
                }
                vec![self.inventory_frame()?]
            }
            opcode::C_VIEW_WARE => {
                let request = C_VIEW_WARE::decode(packet)?;
                if !self.is_self(request.GameId) {
                    return Ok(Update::default());
                }
                vec![self.warehouse_frame(request.Offset)?]
            }
            opcode::C_PUT_WARE_ITEM => {
                let request = C_PUT_WARE_ITEM::decode(packet)?;
                if request.FromPocket != 0 || request.Money != 0 || !self.is_self(request.GameId) {
                    return Ok(Update::default());
                }
                self.move_warehouse(
                    ItemSlot {
                        container: Container::Inventory,
                        slot: request.FromSlot as u32,
                    },
                    Container::Vault,
                    request.ToSlot,
                    request.DbId,
                    request.Offset,
                )?
            }
            opcode::C_GET_WARE_ITEM => {
                let request = C_GET_WARE_ITEM::decode(packet)?;
                if request.ToPocket != 0 || request.Money != 0 || !self.is_self(request.GameId) {
                    return Ok(Update::default());
                }
                self.move_warehouse(
                    ItemSlot {
                        container: Container::Vault,
                        slot: request.FromSlot as u32,
                    },
                    Container::Inventory,
                    request.ToSlot,
                    request.DbId,
                    request.Offset,
                )?
            }
            _ => Vec::new(),
        };
        Ok(Update {
            frames,
            appearance: None,
        })
    }
}

fn equipment_slot(category: &str) -> Option<u32> {
    let category = category.to_ascii_lowercase();
    Some(match category.as_str() {
        "dual" | "lance" | "twohand" | "axe" | "circle" | "bow" | "staff" | "rod" | "chain"
        | "blaster" | "gauntlet" | "shuriken" | "glaive" => 1,
        "bodycloth" | "bodyleather" | "bodymail" | "bodyrobe" => 3,
        "handcloth" | "handleather" | "handmail" | "handrobe" => 4,
        "feetcloth" | "feetleather" | "feetmail" | "feetrobe" => 5,
        "earring" => 6,
        "ring" => 8,
        "necklace" => 10,
        "underwear" => 11,
        "circlet" | "head" => 12,
        "mask" | "face" => 13,
        "style_hair" => 14,
        "style_face" => 15,
        "style_body" => 17,
        "style_back" => 18,
        "brooch" => 19,
        "belt" => 20,
        "style_foot_print" => 21,
        _ if category.starts_with("style_") => 16,
        _ => return None,
    })
}

fn appearance(equipment: &[Item], game_id: u64) -> S_USER_EXTERNAL_CHANGE {
    let slot = |slot| equipment.iter().find(|item| item.position.slot == slot);
    let template = |position| slot(position).map_or(0, |item| item.template);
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
        ..Default::default()
    }
}

pub(crate) fn bag_snapshot(store: &Store, owner: i32) -> io::Result<Vec<Item>> {
    store
        .items(owner, Container::Inventory)
        .map_err(io::Error::other)
}

/// Bag slots whose item or amount differs between two snapshots of the inventory.
pub(crate) fn changed_slots(before: &[Item], after: &[Item]) -> Vec<i32> {
    let key = |item: &Item| (item.template, item.amount);
    let previous: std::collections::HashMap<u32, (u32, u32)> = before
        .iter()
        .map(|item| (item.position.slot, key(item)))
        .collect();
    let mut slots: Vec<i32> = after
        .iter()
        .filter(|item| previous.get(&item.position.slot) != Some(&key(item)))
        .filter_map(|item| i32::try_from(item.position.slot).ok())
        .collect();
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// Highlights the bag slots a pickup or reward changed (`S_INVEN_CHANGEDSLOT`, main pocket).
pub(crate) fn changed_slot_frame(slots: Vec<i32>) -> io::Result<Option<Vec<u8>>> {
    if slots.is_empty() {
        return Ok(None);
    }
    S_INVEN_CHANGEDSLOT {
        Pocket: 0,
        Slots: slots
            .into_iter()
            .map(|slot| ChangedSlot { Slot: slot })
            .collect(),
    }
    .encode()
    .map(Some)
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
    let mut update = with_database(db, move |db| {
        Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name: String::new(),
        }
        .gear_refresh(None)
    })
    .await?;
    if let Some(appearance) = update.appearance {
        update.frames.push(visit.publish_equipment(appearance)?);
        visit.refresh_stat_inputs().await?;
        update.frames.push(visit.build_stat_update().encode()?);
    }
    Ok(update.frames)
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    code: u16,
    packet: Vec<u8>,
) -> io::Result<Update> {
    let (owner, game_id, owner_name) = (
        visit.character().Id,
        visit.game_id(),
        visit.character().Name.clone(),
    );
    with_database(db, move |db| {
        Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name,
        }
        .dispatch(code, &packet)
    })
    .await
}

pub async fn open_warehouse(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if packet.len() < 34 || C_REQUEST_CONTRACT::decode(packet)?.Type != WAREHOUSE_CONTRACT {
        return Ok(None);
    }
    Ok(Some(open_warehouse_dialog(db, catalog, visit).await?))
}

pub async fn open_warehouse_dialog(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, game_id, owner_name) = (
        visit.character().Id,
        visit.game_id(),
        visit.character().Name.clone(),
    );
    let id = NEXT_WAREHOUSE_ID.fetch_add(1, Ordering::Relaxed);
    let request = S_REQUEST_CONTRACT {
        SenderName: owner_name.clone(),
        RecipientName: "Banker".into(),
        SenderId: game_id,
        Type: WAREHOUSE_CONTRACT,
        Id: id,
        ..Default::default()
    }
    .encode()?;
    let warehouse = with_database(db, move |db| {
        Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name,
        }
        .warehouse_frame(0)
    })
    .await?;
    Ok(vec![request, warehouse])
}
