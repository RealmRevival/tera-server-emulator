// SPDX-License-Identifier: AGPL-3.0-only
//! The guild bank, in the window of the personal one. Every member looks into it and stores;
//! taking out and moving needs a right. A tab has 72 slots, and `Offset` is its first one.

use tera_database::{BANK_TAB, BankAnswer, BankMove, BankRefusal};
use tera_datacenter::GuildEffect;

use super::warehouse::ware_entry;
use super::*;

/// The wire container of the guild bank.
pub(super) const BANK: i32 = 3;
/// `S_VIEW_WARE_EX@Action` that closes the window.
const CLOSE: i32 = 1;

impl Inventory<'_> {
    /// The slots of the bank of a guild that learned `perks`.
    fn bank_slots(catalog: &RuntimeCatalog, perks: &[i32]) -> u32 {
        catalog.guild_effect(GuildEffect::BankTabs, perks) * BANK_TAB
    }

    /// The tab with slot `offset`, or the end of the window for who has no guild any more.
    pub(super) fn guild_bank_frame(&self, offset: i32) -> io::Result<Vec<u8>> {
        let guild = self.db.guild_of(self.owner).map_err(io::Error::other)?;
        let Some(guild) = guild else {
            return S_VIEW_WARE_EX {
                GameId: self.game_id,
                Container: BANK,
                Action: CLOSE,
                ..Default::default()
            }
            .encode();
        };
        let perks = self.db.guild_perks(guild).map_err(io::Error::other)?;
        let slots = Self::bank_slots(&self.catalog, &perks);
        let first = tab(offset).min(slots.saturating_sub(BANK_TAB));
        let items = self.db.guild_bank(guild, first).map_err(io::Error::other)?;
        let state = self.db.guild_bank_state(guild).map_err(io::Error::other)?;
        let (highest, used, money) = state;
        S_VIEW_WARE_EX {
            GameId: self.game_id,
            Container: BANK,
            Offset: first as i32,
            MaxUsedSlot: highest as i32,
            NumUsedSlots: used as i32,
            Slots: slots as i16,
            Money: money,
            Items: items
                .iter()
                .map(|item| ware_entry(item, BANK, self.owner))
                .collect(),
            ..Default::default()
        }
        .encode()
    }

    /// What the player sees after a change: its bag and the tab as they are now, and why nothing
    /// happened.
    fn bank_changed(&self, answer: BankAnswer, offset: i32) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = match answer {
            Ok(()) => vec![self.inventory_frame()?],
            Err(refusal) => match refusal {
                BankRefusal::NoAuthority => {
                    system_message("SMT_CANNOT_COLLECT_GUILDWAREHOUSE", &[])?
                }
                BankRefusal::NotStorable => system_message("SMT_CANNOT_STORE_GUILDWAREHOUSE", &[])?,
                BankRefusal::BankFull => system_message("SMT_WAREHOUSE_FULL", &[])?,
                BankRefusal::BagFull => system_message("SMT_INVEN_FULL", &[])?,
                BankRefusal::NoMoney => system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[])?,
                BankRefusal::NoGuild | BankRefusal::Changed => Vec::new(),
            },
        };
        frames.push(self.guild_bank_frame(offset)?);
        Ok(frames)
    }

    pub(super) fn guild_bank_request(
        &mut self,
        code: u16,
        packet: &[u8],
    ) -> io::Result<Vec<Vec<u8>>> {
        let now = self.db.clock().now();
        let catalog = self.catalog.clone();
        let slots = |perks: &[i32]| Self::bank_slots(&catalog, perks);
        let (answer, offset) = match code {
            opcode::C_VIEW_WARE => {
                let request = C_VIEW_WARE::decode(packet)?;
                return Ok(vec![self.guild_bank_frame(request.Offset)?]);
            }
            opcode::C_PUT_WARE_ITEM => {
                let request = C_PUT_WARE_ITEM::decode(packet)?;
                if !self.is_self(request.GameId) || request.Money < 0 {
                    return Ok(Vec::new());
                }
                let answer = if request.Money > 0 {
                    self.db
                        .move_guild_bank_money(self.owner, request.Money, now)
                } else {
                    // The first slot of the bank also stands for any slot of the open tab.
                    let to = request.ToSlot.max(tab(request.Offset) as i32);
                    let Some(wanted) = wanted(
                        (request.FromPocket, request.FromSlot),
                        (request.DbId, request.ItemId),
                        request.Amount,
                        u32::try_from(to).ok(),
                    ) else {
                        return Ok(Vec::new());
                    };
                    let storable = |item| catalog.items.is_guild_storable(item);
                    self.db
                        .store_in_guild_bank(self.owner, wanted, slots, storable, now)
                };
                (answer, request.Offset)
            }
            opcode::C_GET_WARE_ITEM => {
                let request = C_GET_WARE_ITEM::decode(packet)?;
                if !self.is_self(request.GameId) || request.Money < 0 {
                    return Ok(Vec::new());
                }
                let answer = if request.Money > 0 {
                    self.db
                        .move_guild_bank_money(self.owner, -request.Money, now)
                } else {
                    let Some(wanted) = wanted(
                        (0, request.FromSlot),
                        (request.DbId, request.ItemId),
                        request.Amount,
                        None,
                    ) else {
                        return Ok(Vec::new());
                    };
                    self.db.take_from_guild_bank(self.owner, wanted, now)
                };
                (answer, request.Offset)
            }
            opcode::C_MOVE_WARE_POS => {
                let request = C_MOVE_WARE_POS::decode(packet)?;
                let Ok(instance) = i64::try_from(request.DbId) else {
                    return Ok(Vec::new());
                };
                if !self.is_self(request.GameId) {
                    return Ok(Vec::new());
                }
                let from = (request.FromSlot, instance);
                let to = request.ToSlot;
                let answer = self.db.move_in_guild_bank(self.owner, from, to, slots);
                (answer, i32::try_from(request.FromSlot).unwrap_or(0))
            }
            opcode::C_WAREHOUSE_AUTO_SORT => {
                let first = C_WAREHOUSE_AUTO_SORT::decode(packet)?.Unk1;
                (self.db.sort_guild_bank(self.owner, tab(first)), first)
            }
            _ => return Ok(Vec::new()),
        };
        self.bank_changed(answer.map_err(io::Error::other)?, offset)
    }
}

/// The first slot of the tab with slot `offset`.
fn tab(offset: i32) -> u32 {
    let offset = u32::try_from(offset).unwrap_or(0);
    offset - offset % BANK_TAB
}

/// What a request means, or `None` when no client sends it. Zeros leave instance, item and
/// amount open.
fn wanted(
    (pocket, slot): (i32, i32),
    (instance, item): (u64, u32),
    amount: i32,
    to: Option<u32>,
) -> Option<BankMove> {
    (pocket == 0).then_some(())?;
    Some(BankMove {
        slot: u32::try_from(slot).ok()?,
        instance: Some(i64::try_from(instance).ok()?).filter(|&id| id != 0),
        item: Some(item).filter(|&item| item != 0),
        amount: u32::try_from(amount).ok()?,
        to,
    })
}
