// SPDX-License-Identifier: AGPL-3.0-only
//! The guild bank. Its items lie in [`Container::GuildBank`] under the negative number of the
//! guild, where nothing that a character asks for finds them. Every change checks the member's
//! guild and rank in its own transaction, and writes the log there too.

use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};

use super::changes::{self, Arrival, change_balance, max_stack, move_copies, put_in_bag};
use super::lifetimes::ENDS_AT;
use super::state::STATEFUL;
use super::{Container, Item, Store};
use crate::guilds::{Seat, seat};

/// Rank authority to take things out of the guild bank and to move them there.
pub const AUTHORITY_BANK: i32 = 2;
/// The slots of a tab.
pub const BANK_TAB: u32 = 72;
/// Log entries kept for each guild (an emulator choice).
const LOGGED: i64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankRefusal {
    NoGuild,
    /// The rank may not take anything out.
    NoAuthority,
    /// The guild bank does not take this item.
    NotStorable,
    /// The bank is not as the request says.
    Changed,
    BankFull,
    BagFull,
    NoMoney,
}

pub type BankAnswer = std::result::Result<(), BankRefusal>;

/// What a member takes from or puts into a slot.
#[derive(Clone, Copy, Debug)]
pub struct BankMove {
    pub slot: u32,
    /// The instance and item the client saw there, if it says so.
    pub instance: Option<i64>,
    pub item: Option<u32>,
    /// 0 for all.
    pub amount: u32,
    /// Where it should go, if the slot is free or takes it in.
    pub to: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum BankAction {
    ItemTaken = 1,
    MoneyTaken = 2,
    ItemStored = 3,
    MoneyStored = 4,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankEntry {
    pub id: i64,
    /// Unix time.
    pub at: i64,
    pub action: i32,
    pub who: String,
    pub item: i32,
    pub amount: i32,
    pub money: i64,
}

/// A stack as the bank and the bag look at it.
struct Stack {
    item: u32,
    amount: u32,
    bound: bool,
    /// Nothing is stored for this instance, so copies of it are all alike.
    plain: bool,
    lasting: bool,
}

/// The owner of the items of `guild`.
fn holder(guild: i32) -> i32 {
    -guild
}

fn stack(
    db: &Connection,
    owner: i32,
    container: Container,
    slot: u32,
) -> Result<Option<(i64, Stack)>> {
    db.prepare_cached(&format!(
        "SELECT db_id, item_id, amount, soulbound, enchant = 0 AND NOT {STATEFUL}, {ENDS_AT} IS NULL
         FROM inventory_items WHERE character_id = ?1 AND container = ?2 AND slot = ?3"
    ))?
    .query_row(params![owner, container as u32, slot], |row| {
        Ok((
            row.get(0)?,
            Stack {
                item: row.get(1)?,
                amount: row.get(2)?,
                bound: row.get(3)?,
                plain: row.get(4)?,
                lasting: row.get(5)?,
            },
        ))
    })
    .optional()
}

/// The stack that `wanted` means, and how much of it, if it still lies there.
fn meant(
    db: &Connection,
    owner: i32,
    container: Container,
    wanted: BankMove,
) -> Result<Option<(i64, Stack, u32)>> {
    let found = stack(db, owner, container, wanted.slot)?;
    Ok(found.and_then(|(id, stack)| {
        let amount = match wanted.amount {
            0 => stack.amount,
            amount => amount,
        };
        let same = wanted.instance.is_none_or(|wanted| wanted == id)
            && wanted.item.is_none_or(|wanted| wanted == stack.item)
            && amount <= stack.amount;
        // A part of a stack is a new instance, which state cannot follow.
        (same && (amount == stack.amount || stack.plain)).then_some((id, stack, amount))
    }))
}

/// Takes `amount` copies off a stack; it is gone with the last of them.
fn reduce(tx: &Transaction<'_>, id: i64, stack: &Stack, amount: u32) -> Result<()> {
    if amount == stack.amount {
        tx.execute("DELETE FROM inventory_items WHERE db_id = ?1", [id])?;
    } else {
        tx.execute(
            "UPDATE inventory_items SET amount = amount - ?2 WHERE db_id = ?1",
            params![id, amount],
        )?;
    }
    Ok(())
}

fn free_slot(tx: &Transaction<'_>, guild: i32, from: u32, slots: u32) -> Result<Option<u32>> {
    let taken: std::collections::HashSet<u32> = tx
        .prepare_cached(
            "SELECT slot FROM inventory_items WHERE character_id = ?1 AND container = ?2",
        )?
        .query_map(params![holder(guild), Container::GuildBank as u32], |row| {
            row.get(0)
        })?
        .collect::<Result<_>>()?;
    // The tab the player looks at comes first.
    let from = from - from % BANK_TAB;
    Ok((from..slots)
        .chain(0..from.min(slots))
        .find(|slot| !taken.contains(slot)))
}

fn log(
    tx: &Transaction<'_>,
    guild: i32,
    who: i32,
    now: i64,
    action: BankAction,
    (item, amount, money): (u32, u32, i64),
) -> Result<()> {
    tx.execute(
        "INSERT INTO guild_bank_log(guild_id, at, action, who, item_id, amount, money)
         SELECT ?1, ?2, ?3, name, ?5, ?6, ?7 FROM characters WHERE id = ?4",
        params![guild, now, action as i32, who, item, amount, money],
    )?;
    tx.execute(
        "DELETE FROM guild_bank_log WHERE guild_id = ?1 AND id <=
             (SELECT id FROM guild_bank_log WHERE guild_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        params![guild, LOGGED],
    )?;
    Ok(())
}

impl Store {
    /// The items in a tab of the bank of `guild`; `first` is the first slot of the tab.
    pub fn guild_bank(&self, guild: i32, first: u32) -> Result<Vec<Item>> {
        let mut items = self.items(holder(guild), Container::GuildBank)?;
        items.retain(|item| (first..first + BANK_TAB).contains(&item.position.slot));
        Ok(items)
    }

    /// The highest used slot of the bank, how many are used, and the money.
    pub fn guild_bank_state(&self, guild: i32) -> Result<(u32, u32, i64)> {
        let (highest, used) = self.connection.query_row(
            "SELECT COALESCE(MAX(slot), 0), COUNT(*) FROM inventory_items
             WHERE character_id = ?1 AND container = ?2",
            params![holder(guild), Container::GuildBank as u32],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let money = self
            .connection
            .query_row(
                "SELECT money FROM guild_banks WHERE guild_id = ?1",
                [guild],
                |row| row.get(0),
            )
            .optional()?;
        Ok((highest, used, money.unwrap_or(0)))
    }

    /// Whether `character` may take things out of the bank of its guild.
    pub fn may_use_bank(&self, character: i32) -> Result<bool> {
        Ok(seat(&self.connection, character)?.is_some_and(|seat| seat.may(AUTHORITY_BANK)))
    }

    /// `character` puts something from `bag`, its bag or an extra pocket, into the bank of its
    /// guild. `slots_of` tells the slots of a guild that learned these skills, `storable` what a
    /// guild bank takes.
    pub fn store_in_guild_bank(
        &mut self,
        character: i32,
        (bag, wanted): (Container, BankMove),
        slots_of: impl Fn(&[i32]) -> u32,
        storable: impl Fn(u32) -> bool,
        now: i64,
    ) -> Result<BankAnswer> {
        let Some(own) = self.guild_of(character)? else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        let slots = slots_of(&self.guild_perks(own)?);
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(Seat { guild, .. }) = seat(&tx, character)?.filter(|seat| seat.guild == own)
        else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        let Some((id, stack_in_bag, amount)) = meant(&tx, character, bag, wanted)? else {
            return Ok(Err(BankRefusal::Changed));
        };
        if stack_in_bag.bound || !stack_in_bag.lasting || !storable(stack_in_bag.item) {
            return Ok(Err(BankRefusal::NotStorable));
        }
        let to = wanted.to.filter(|&to| to < slots);
        let there = match to {
            Some(to) => stack(&tx, holder(guild), Container::GuildBank, to)?,
            None => None,
        };
        let joins = there.as_ref().filter(|(_, there)| {
            there.item == stack_in_bag.item && there.plain && stack_in_bag.plain
        });
        if let Some((target, there)) = joins
            && there.amount.saturating_add(amount) <= max_stack(&tx, there.item)?
        {
            reduce(&tx, id, &stack_in_bag, amount)?;
            tx.execute(
                "UPDATE inventory_items SET amount = amount + ?2 WHERE db_id = ?1",
                params![target, amount],
            )?;
        } else {
            let slot = match (to, &there) {
                (Some(to), None) => Some(to),
                _ => free_slot(&tx, guild, to.unwrap_or(0), slots)?,
            };
            let Some(slot) = slot else {
                return Ok(Err(BankRefusal::BankFull));
            };
            if amount == stack_in_bag.amount {
                changes::take_out(&tx, id, Container::GuildBank)?;
                tx.execute(
                    "UPDATE inventory_items SET character_id = ?2, slot = ?3 WHERE db_id = ?1",
                    params![id, holder(guild), slot],
                )?;
            } else {
                reduce(&tx, id, &stack_in_bag, amount)?;
                tx.execute(
                    "INSERT INTO inventory_items(character_id, item_id, container, slot, amount)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        holder(guild),
                        stack_in_bag.item,
                        Container::GuildBank as u32,
                        slot,
                        amount
                    ],
                )?;
            }
        }
        let what = (stack_in_bag.item, amount, 0);
        log(&tx, guild, character, now, BankAction::ItemStored, what)?;
        tx.commit()?;
        Ok(Ok(()))
    }

    /// `character` takes something out of the bank of its guild. It goes where there is room in
    /// the bag.
    pub fn take_from_guild_bank(
        &mut self,
        character: i32,
        wanted: BankMove,
        now: i64,
    ) -> Result<BankAnswer> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, character)? else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        if !seat.may(AUTHORITY_BANK) {
            return Ok(Err(BankRefusal::NoAuthority));
        }
        let bank = (holder(seat.guild), Container::GuildBank);
        let Some((id, stack, amount)) = meant(&tx, bank.0, bank.1, wanted)? else {
            return Ok(Err(BankRefusal::Changed));
        };
        let taken = if amount == stack.amount {
            put_in_bag(&tx, character, id, bank, Arrival::Back)?.unwrap_or(false)
        } else {
            reduce(&tx, id, &stack, amount)?;
            move_copies(&tx, character, stack.item, amount, false)?
        };
        if !taken {
            return Ok(Err(BankRefusal::BagFull));
        }
        let what = (stack.item, amount, 0);
        log(&tx, seat.guild, character, now, BankAction::ItemTaken, what)?;
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Moves something within the bank, and what lies there already to the slot it leaves.
    pub fn move_in_guild_bank(
        &mut self,
        character: i32,
        (from, instance): (u32, i64),
        to: u32,
        slots_of: impl Fn(&[i32]) -> u32,
    ) -> Result<BankAnswer> {
        let Some(own) = self.guild_of(character)? else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        if to >= slots_of(&self.guild_perks(own)?) {
            return Ok(Err(BankRefusal::Changed));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, character)?.filter(|seat| seat.guild == own) else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        if !seat.may(AUTHORITY_BANK) {
            return Ok(Err(BankRefusal::NoAuthority));
        }
        let bank = (holder(own), Container::GuildBank);
        let found = stack(&tx, bank.0, bank.1, from)?.map(|(id, _)| id);
        if found != Some(instance) {
            return Ok(Err(BankRefusal::Changed));
        }
        let there = stack(&tx, bank.0, bank.1, to)?.map(|(id, _)| id);
        for (id, slot) in [(Some(instance), to), (there, from)] {
            tx.execute(
                "UPDATE inventory_items SET slot = ?2 WHERE db_id = ?1",
                params![id, slot],
            )?;
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Brings the items of a tab together at its start, by item and enchantment.
    pub fn sort_guild_bank(&mut self, character: i32, first: u32) -> Result<BankAnswer> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, character)? else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        if !seat.may(AUTHORITY_BANK) {
            return Ok(Err(BankRefusal::NoAuthority));
        }
        let first = first - first % BANK_TAB;
        let ids: Vec<i64> = tx
            .prepare_cached(
                "SELECT db_id FROM inventory_items
                 WHERE character_id = ?1 AND container = ?2 AND slot >= ?3 AND slot < ?4
                 ORDER BY item_id, enchant DESC, db_id",
            )?
            .query_map(
                params![
                    holder(seat.guild),
                    Container::GuildBank as u32,
                    first,
                    first + BANK_TAB
                ],
                |row| row.get(0),
            )?
            .collect::<Result<_>>()?;
        for (slot, id) in (first..).zip(ids) {
            tx.execute(
                "UPDATE inventory_items SET slot = ?2 WHERE db_id = ?1",
                params![id, slot],
            )?;
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Money from the purse into the bank, or out of it with a negative `delta`.
    pub fn move_guild_bank_money(
        &mut self,
        character: i32,
        delta: i64,
        now: i64,
    ) -> Result<BankAnswer> {
        let Some(purse) = delta.checked_neg().filter(|&purse| purse != 0) else {
            return Ok(Err(BankRefusal::Changed));
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, character)? else {
            return Ok(Err(BankRefusal::NoGuild));
        };
        if delta < 0 && !seat.may(AUTHORITY_BANK) {
            return Ok(Err(BankRefusal::NoAuthority));
        }
        tx.execute(
            "INSERT OR IGNORE INTO guild_banks(guild_id, money) VALUES (?1, 0)",
            [seat.guild],
        )?;
        let moved = tx.execute(
            "UPDATE guild_banks SET money = money + ?2
             WHERE guild_id = ?1 AND money BETWEEN ?3 AND ?4",
            params![seat.guild, delta, purse.max(0), i64::MAX - delta.max(0)],
        )?;
        if moved == 0 || change_balance(&tx, character, purse)?.is_none() {
            return Ok(Err(BankRefusal::NoMoney));
        }
        let action = if delta > 0 {
            BankAction::MoneyStored
        } else {
            BankAction::MoneyTaken
        };
        log(&tx, seat.guild, character, now, action, (0, 0, delta.abs()))?;
        tx.commit()?;
        Ok(Ok(()))
    }

    /// A page of the log of the bank, the newest first, and the number of pages.
    pub fn guild_bank_log(
        &self,
        guild: i32,
        page: i32,
        per_page: usize,
    ) -> Result<(Vec<BankEntry>, usize, usize)> {
        let entries: usize = self.connection.query_row(
            "SELECT COUNT(*) FROM guild_bank_log WHERE guild_id = ?1",
            [guild],
            |row| row.get(0),
        )?;
        let pages = entries.div_ceil(per_page).max(1);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages);
        let shown = self
            .connection
            .prepare_cached(
                "SELECT id, at, action, who, item_id, amount, money FROM guild_bank_log
                 WHERE guild_id = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
            )?
            .query_map(params![guild, per_page, (page - 1) * per_page], |row| {
                Ok(BankEntry {
                    id: row.get(0)?,
                    at: row.get(1)?,
                    action: row.get(2)?,
                    who: row.get(3)?,
                    item: row.get(4)?,
                    amount: row.get(5)?,
                    money: row.get(6)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok((shown, page, pages))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guilds::tests::{NOW, founded, store};

    const ORE: u32 = 900;

    fn slots(_: &[i32]) -> u32 {
        BANK_TAB
    }

    fn any(_: u32) -> bool {
        true
    }

    fn give(db: &Store, owner: i32, id: i64, slot: u32, amount: u32) {
        db.connection
            .execute(
                "INSERT INTO inventory_items(db_id, character_id, item_id, amount, container, slot)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                params![id, owner, ORE, amount, slot],
            )
            .unwrap();
    }

    fn from(slot: u32, instance: i64, amount: u32) -> BankMove {
        BankMove {
            slot,
            instance: Some(instance),
            item: Some(ORE),
            amount,
            to: None,
        }
    }

    fn bank(db: &Store, guild: i32) -> Vec<(i64, u32, u32)> {
        let items = db.guild_bank(guild, 0).unwrap();
        let shown = items.iter();
        shown
            .map(|item| (item.db_id, item.position.slot, item.amount))
            .collect()
    }

    /// All copies in the world, wherever they are.
    fn copies(db: &Store) -> u32 {
        db.connection
            .query_row(
                "SELECT COALESCE(SUM(amount), 0) FROM inventory_items WHERE item_id = ?1",
                [ORE],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn stacking() -> Store {
        let db = store();
        db.limit_stacks(|_| 50).unwrap();
        db
    }

    #[test]
    fn everybody_stores_and_only_who_has_the_right_takes_out() {
        let mut db = stacking();
        let guild = founded(&mut db);
        give(&db, 2, 100, 0, 40);
        let put = |db: &mut Store, who, wanted| {
            db.store_in_guild_bank(who, (Container::Inventory, wanted), slots, any, NOW)
                .unwrap()
        };
        assert_eq!(put(&mut db, 3, from(0, 100, 5)), Err(BankRefusal::NoGuild));
        // Neither more than there is, nor another instance, nor what the bank refuses.
        for wrong in [from(0, 100, 41), from(0, 101, 1), from(1, 100, 1)] {
            assert_eq!(put(&mut db, 2, wrong), Err(BankRefusal::Changed));
        }
        let refused = db.store_in_guild_bank(
            2,
            (Container::Inventory, from(0, 100, 0)),
            slots,
            |_| false,
            NOW,
        );
        assert_eq!(refused.unwrap(), Err(BankRefusal::NotStorable));
        assert_eq!(put(&mut db, 2, from(0, 100, 15)), Ok(()));
        // The rest joins the stack it is dropped on.
        let onto = BankMove {
            to: Some(0),
            ..from(0, 100, 0)
        };
        assert_eq!(put(&mut db, 2, onto), Ok(()));
        let held = bank(&db, guild);
        assert_eq!((held.len(), held[0].1, held[0].2), (1, 0, 40));
        assert!(db.items(2, Container::Inventory).unwrap().is_empty());

        let id = held[0].0;
        let refused = db.take_from_guild_bank(2, from(0, id, 1), NOW).unwrap();
        assert_eq!(refused, Err(BankRefusal::NoAuthority));
        let stranger = db.take_from_guild_bank(3, from(0, id, 1), NOW).unwrap();
        assert_eq!(stranger, Err(BankRefusal::NoGuild));
        assert_eq!(
            db.take_from_guild_bank(1, from(0, id, 10), NOW).unwrap(),
            Ok(())
        );
        // The same request again, from a second session: 30 are left, and it takes 10 of them.
        assert_eq!(
            db.take_from_guild_bank(1, from(0, id, 0), NOW).unwrap(),
            Ok(())
        );
        let gone = db.take_from_guild_bank(1, from(0, id, 0), NOW).unwrap();
        assert_eq!(gone, Err(BankRefusal::Changed));
        assert_eq!(copies(&db), 40);
        assert!(bank(&db, guild).is_empty());

        let (log, page, pages) = db.guild_bank_log(guild, 9, 3).unwrap();
        assert_eq!((page, pages, log.len()), (2, 2, 1));
        let (log, ..) = db.guild_bank_log(guild, 1, 9).unwrap();
        let told: Vec<_> = log
            .iter()
            .map(|entry| (entry.who.as_str(), entry.action, entry.amount))
            .collect();
        assert_eq!(
            told,
            [
                ("Hero1", 1, 30),
                ("Hero1", 1, 10),
                ("Hero2", 3, 25),
                ("Hero2", 3, 15)
            ]
        );
    }

    #[test]
    fn nothing_of_the_bank_is_in_reach_of_a_character_with_the_number_of_the_guild() {
        let mut db = stacking();
        let guild = founded(&mut db);
        give(&db, guild, 100, 0, 5);
        db.connection
            .execute("UPDATE inventory_items SET character_id = 2", [])
            .unwrap();
        db.store_in_guild_bank(2, (Container::Inventory, from(0, 100, 0)), slots, any, NOW)
            .unwrap()
            .unwrap();
        assert!((1..=6).all(|who| db.item(who, 100).unwrap().is_none()));
        // It stays when the character who stored it is deleted.
        db.leave_guild(2, NOW).unwrap().unwrap();
        assert!(db.delete("b", 2).unwrap());
        assert_eq!(copies(&db), 5);
    }

    #[test]
    fn a_full_bank_a_full_bag_and_bound_things_change_nothing() {
        let mut db = stacking();
        let guild = founded(&mut db);
        give(&db, 1, 100, 0, 50);
        let two = |_: &[i32]| 2;
        for slot in [1, 2] {
            give(&db, 1, 100 + i64::from(slot), slot, 50);
        }
        for (slot, id) in [(0, 100), (1, 101)] {
            let stored =
                db.store_in_guild_bank(1, (Container::Inventory, from(slot, id, 0)), two, any, NOW);
            assert_eq!(stored.unwrap(), Ok(()));
        }
        let full = db
            .store_in_guild_bank(1, (Container::Inventory, from(2, 102, 0)), two, any, NOW)
            .unwrap();
        assert_eq!(full, Err(BankRefusal::BankFull));
        // Without a tab there is no room at all.
        let none = db
            .store_in_guild_bank(1, (Container::Inventory, from(2, 102, 0)), |_| 0, any, NOW)
            .unwrap();
        assert_eq!(none, Err(BankRefusal::BankFull));
        db.connection
            .execute(
                "UPDATE inventory_items SET soulbound = 1 WHERE db_id = 102",
                [],
            )
            .unwrap();
        let bound = db
            .store_in_guild_bank(1, (Container::Inventory, from(2, 102, 0)), slots, any, NOW)
            .unwrap();
        assert_eq!(bound, Err(BankRefusal::NotStorable));

        db.connection
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 3 UNION ALL SELECT i + 1 FROM n WHERE i < 199)
                 INSERT INTO inventory_items(character_id, item_id, amount, container, slot)
                 SELECT 1, 1, 1, 0, i FROM n UNION ALL SELECT 1, 1, 1, 0, 0
                 UNION ALL SELECT 1, 1, 1, 0, 1",
                [],
            )
            .unwrap();
        for amount in [0, 7] {
            let taken = db
                .take_from_guild_bank(1, from(0, 100, amount), NOW)
                .unwrap();
            assert_eq!(taken, Err(BankRefusal::BagFull));
        }
        assert_eq!(bank(&db, guild), [(100, 0, 50), (101, 1, 50)]);
        assert_eq!(copies(&db), 150);
        // A slot beyond the bank does not exist.
        let beyond = db.move_in_guild_bank(1, (0, 100), 2, two).unwrap();
        assert_eq!(beyond, Err(BankRefusal::Changed));
        assert_eq!(db.move_in_guild_bank(1, (0, 100), 1, two).unwrap(), Ok(()));
        assert_eq!(bank(&db, guild), [(101, 0, 50), (100, 1, 50)]);
        let refused = db.move_in_guild_bank(2, (0, 101), 1, two).unwrap();
        assert_eq!(refused, Err(BankRefusal::NoAuthority));
        assert_eq!(
            db.sort_guild_bank(2, 0).unwrap(),
            Err(BankRefusal::NoAuthority)
        );
        assert_eq!(db.sort_guild_bank(1, 0).unwrap(), Ok(()));
        assert_eq!(bank(&db, guild), [(100, 0, 50), (101, 1, 50)]);
    }

    #[test]
    fn money_neither_appears_nor_vanishes() {
        let mut db = store();
        let guild = founded(&mut db);
        let state = |db: &Store| {
            let bank = db.guild_bank_state(guild).unwrap().2;
            (db.money(1).unwrap(), db.money(2).unwrap(), bank)
        };
        assert_eq!(state(&db), (500, 1_500, 0));
        let go = |db: &mut Store, who, delta| db.move_guild_bank_money(who, delta, NOW).unwrap();
        assert_eq!(go(&mut db, 2, 1_501), Err(BankRefusal::NoMoney));
        assert_eq!(go(&mut db, 2, 1_000), Ok(()));
        assert_eq!(go(&mut db, 2, -1), Err(BankRefusal::NoAuthority));
        assert_eq!(go(&mut db, 1, -1_001), Err(BankRefusal::NoMoney));
        for forged in [0, i64::MIN, i64::MAX] {
            assert!(go(&mut db, 1, forged).is_err());
        }
        assert_eq!(go(&mut db, 3, 1), Err(BankRefusal::NoGuild));
        assert_eq!(state(&db), (500, 500, 1_000));
        assert_eq!(go(&mut db, 1, -1_000), Ok(()));
        assert_eq!(state(&db), (1_500, 500, 0));
    }
}
