// SPDX-License-Identifier: AGPL-3.0-only
//! Personal storage. A contract belongs to the current map and character.

use super::*;
use std::sync::atomic::{AtomicI32, Ordering};
use tera_database::MoveOutcome;

pub(in crate::handlers) const WAREHOUSE_CONTRACT: i32 = 26;
/// Wire container of the personal bank (`S_VIEW_WARE_EX`, `C_VIEW_WARE`, `C_PUT_WARE_ITEM`).
const BANK: i32 = 1;
static NEXT_WAREHOUSE_ID: AtomicI32 = AtomicI32::new(1);

fn personal(kind: i32) -> bool {
    kind == BANK
}

/// An item in the window of a bank.
pub(super) fn ware_entry(item: &Item, bank: i32, reader: i32) -> WareItemEntry {
    WareItemEntry {
        Crystals: ItemDetails(item).crystals(),
        Enigma: ItemDetails(item).unidentified(),
        Id: item.template as i32,
        DbId: item.db_id as u64,
        OwnerId: reader as u64,
        Container: bank,
        Slot: item.position.slot,
        AmountTotal: item.amount as i32,
        Amount: item.amount as i32,
        Enchant: item.enchant as i32,
        Soulbound: item.soulbound,
        AvailableUntil: ItemDetails(item).ends_at(),
        ..Default::default()
    }
}

/// The bank a request is about.
fn asked_for(code: u16, packet: &[u8]) -> io::Result<i32> {
    Ok(match code {
        opcode::C_VIEW_WARE => C_VIEW_WARE::decode(packet)?.Type,
        opcode::C_PUT_WARE_ITEM => C_PUT_WARE_ITEM::decode(packet)?.Container,
        opcode::C_GET_WARE_ITEM => C_GET_WARE_ITEM::decode(packet)?.Container,
        opcode::C_MOVE_WARE_POS => C_MOVE_WARE_POS::decode(packet)?.Container,
        opcode::C_WAREHOUSE_AUTO_SORT => C_WAREHOUSE_AUTO_SORT::decode(packet)?.Container,
        _ => BANK,
    })
}

struct Transfer {
    from: Container,
    pocket: i32,
    slot: i32,
    destination: i32,
    template: u32,
    id: u64,
    amount: i32,
    money: i64,
    offset: i32,
}

impl Inventory<'_> {
    fn warehouse_frame(&self, offset: i32) -> io::Result<Vec<u8>> {
        let items: Vec<_> = self
            .db
            .items(self.owner, Container::Vault)
            .map_err(io::Error::other)?
            .into_iter()
            .filter(|item| item.position.slot < Container::Vault.destination_capacity())
            .collect();
        S_VIEW_WARE_EX {
            GameId: self.game_id,
            Container: BANK,
            Offset: offset.max(0),
            MaxUsedSlot: items
                .iter()
                .map(|item| item.position.slot as i32)
                .max()
                .unwrap_or(0),
            NumUsedSlots: items.len() as i32,
            Slots: Container::Vault.destination_capacity() as i16,
            Money: self.db.vault_money(self.owner).map_err(io::Error::other)?,
            Items: items
                .into_iter()
                .map(|item| ware_entry(&item, BANK, self.owner))
                .collect(),
            ..Default::default()
        }
        .encode()
    }

    fn transfer(&mut self, request: Transfer) -> io::Result<Vec<Vec<u8>>> {
        let deposit = request.from != Container::Vault;
        if request.money < 0 {
            return Ok(Vec::new());
        }
        let changed = if request.money > 0 {
            // GF uses different unused item fields for Deposit and Withdraw.
            let currency = match request.from {
                Container::Inventory => {
                    request.pocket == -1
                        && request.template == u32::MAX
                        && request.id == 0
                        && request.amount == 0
                }
                Container::Vault => {
                    request.pocket == 0
                        && request.template == 0
                        && request.id == u64::MAX
                        && request.amount == -1
                }
                _ => false,
            };
            if !currency || request.slot != -1 || request.destination != -1 {
                return Ok(Vec::new());
            }
            let delta = if deposit {
                request.money
            } else {
                -request.money
            };
            self.db
                .transfer_vault_money(self.owner, delta)
                .map_err(io::Error::other)?
        } else {
            let auto_place = !deposit && request.pocket == -1 && request.destination == -1;
            let bag = if auto_place {
                Some(Container::Inventory)
            } else {
                Container::bag(request.pocket)
            };
            let Some(bag) = bag else {
                return Ok(Vec::new());
            };
            let from = if deposit { bag } else { Container::Vault };
            if request.amount < 0
                || request.slot < 0
                || request.slot as u32 >= from.destination_capacity()
                || request.destination < -1
                || request.id > i64::MAX as u64
            {
                return Ok(Vec::new());
            }
            let to = if deposit { Container::Vault } else { bag };
            let movement = MoveItem {
                from: ItemSlot {
                    container: from,
                    slot: request.slot as u32,
                },
                to,
                destination: u32::try_from(request.destination).ok(),
                swap: true,
                expected_id: (request.id != 0).then_some(request.id as i64),
            };
            match self
                .db
                .move_quantity(
                    self.owner,
                    movement,
                    request.amount as u32,
                    request.template,
                )
                .map_err(io::Error::other)?
            {
                MoveOutcome::Moved(_) => true,
                MoveOutcome::Full if !deposit => {
                    return crate::social::system_message("SMT_INVEN_FULL", &[]);
                }
                MoveOutcome::Full => {
                    return crate::social::system_message("SMT_WAREHOUSE_FULL", &[]);
                }
                MoveOutcome::Rejected => false,
            }
        };
        if !changed {
            return Ok(Vec::new());
        }
        let mut frames = self.bag_frames()?;
        frames.push(self.warehouse_frame(request.offset)?);
        Ok(frames)
    }

    fn warehouse_request(&mut self, code: u16, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        match code {
            opcode::C_VIEW_WARE => {
                let r = C_VIEW_WARE::decode(packet)?;
                if !self.is_self(r.GameId) || !personal(r.Type) {
                    return Ok(Vec::new());
                }
                Ok(vec![self.warehouse_frame(r.Offset)?])
            }
            opcode::C_PUT_WARE_ITEM => {
                let r = C_PUT_WARE_ITEM::decode(packet)?;
                if !self.is_self(r.GameId) || !personal(r.Container) {
                    return Ok(Vec::new());
                }
                self.transfer(Transfer {
                    from: Container::Inventory,
                    pocket: r.FromPocket,
                    slot: r.FromSlot,
                    destination: r.ToSlot,
                    template: r.ItemId,
                    id: r.DbId,
                    amount: r.Amount,
                    money: r.Money,
                    offset: r.Offset,
                })
            }
            opcode::C_GET_WARE_ITEM => {
                let r = C_GET_WARE_ITEM::decode(packet)?;
                if !self.is_self(r.GameId) || !personal(r.Container) {
                    return Ok(Vec::new());
                }
                self.transfer(Transfer {
                    from: Container::Vault,
                    pocket: r.ToPocket,
                    slot: r.FromSlot,
                    destination: r.ToSlot,
                    template: r.ItemId,
                    id: r.DbId,
                    amount: r.Amount,
                    money: r.Money,
                    offset: r.Offset,
                })
            }
            opcode::C_MOVE_WARE_POS => {
                let r = C_MOVE_WARE_POS::decode(packet)?;
                if !self.is_self(r.GameId)
                    || !personal(r.Container)
                    || r.DbId == 0
                    || r.DbId > i64::MAX as u64
                    || r.Unk3 != 0
                    || r.FromSlot >= Container::Vault.destination_capacity()
                {
                    return Ok(Vec::new());
                }
                let movement = MoveItem {
                    from: ItemSlot {
                        container: Container::Vault,
                        slot: r.FromSlot,
                    },
                    to: Container::Vault,
                    destination: Some(r.ToSlot),
                    swap: true,
                    expected_id: Some(r.DbId as i64),
                };
                if self
                    .db
                    .move_item(self.owner, movement)
                    .map_err(io::Error::other)?
                    .is_none()
                {
                    return Ok(Vec::new());
                }
                Ok(vec![self.warehouse_frame(0)?])
            }
            opcode::C_WAREHOUSE_AUTO_SORT => {
                let r = C_WAREHOUSE_AUTO_SORT::decode(packet)?;
                // Only the default personal page is modeled.
                if !personal(r.Container)
                    || r.Unk1 != 0
                    || r.PageSize != Container::Vault.destination_capacity() as i32
                {
                    return Ok(Vec::new());
                }
                self.db.sort_vault(self.owner).map_err(io::Error::other)?;
                Ok(vec![self.warehouse_frame(0)?])
            }
            _ => Ok(Vec::new()),
        }
    }
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if code == opcode::C_REQUEST_CONTRACT {
        if packet.len() < 34 || C_REQUEST_CONTRACT::decode(packet)?.Type != WAREHOUSE_CONTRACT {
            return Ok(None);
        }
        return open_warehouse_dialog(db, catalog, visit).await.map(Some);
    }
    if code == opcode::C_CANCEL_CONTRACT {
        let request = C_CANCEL_CONTRACT::decode(packet)?;
        if request.Type != WAREHOUSE_CONTRACT {
            return Ok(None);
        }
        if visit.contracts.warehouse != Some(request.Id) {
            return Ok(Some(Vec::new()));
        }
        visit.contracts.warehouse = None;
        return Ok(Some(vec![
            S_CANCEL_CONTRACT {
                SenderId: visit.game_id(),
                Type: WAREHOUSE_CONTRACT,
                Id: request.Id,
                ..Default::default()
            }
            .encode()?,
        ]));
    }
    if visit.contracts.warehouse.is_none() {
        return Ok(Some(Vec::new()));
    }
    let guild_bank = asked_for(code, packet)? == guild_bank::BANK;
    let owner = visit.character().Id;
    let game_id = visit.game_id();
    let packet = packet.to_vec();
    with_database(db, move |db| {
        let mut inventory = Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name: String::new(),
            wearer: Default::default(),
        };
        if guild_bank {
            inventory.guild_bank_request(code, &packet)
        } else {
            inventory.warehouse_request(code, &packet)
        }
    })
    .await
    .map(Some)
}

pub async fn open_warehouse_dialog(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    open(db, catalog, visit, false).await
}

/// The bank of the character's guild, in the same window.
pub async fn open_guild_bank(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    open(db, catalog, visit, true).await
}

async fn open(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    guild_bank: bool,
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
        let inventory = Inventory {
            db,
            catalog,
            owner,
            game_id,
            owner_name,
            wearer: Default::default(),
        };
        if guild_bank {
            inventory.guild_bank_frame(0)
        } else {
            inventory.warehouse_frame(0)
        }
    })
    .await?;
    visit.contracts.warehouse = Some(id);
    Ok(vec![request, warehouse])
}
