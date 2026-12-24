// SPDX-License-Identifier: AGPL-3.0-only
//! What sits on one item instance beside its kind, amount, level and binding: crystals, rolled
//! options and the flags that go with them. The rows hang on the instance, so moving an item
//! carries them and deleting it deletes them. Whatever recreates an item from its kind and
//! amount must take plain items only ([`Item::is_plain`], [`PLAIN`]).
use super::{Item, lifetimes::ENDS_AT};
use crate::Store;
use rusqlite::{
    Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params, types::Value,
};

/// Sockets an item can have at most.
pub const SOCKETS: usize = 5;

/// SQL condition on a row of `inventory_items`: the instance carries state of its own.
pub(crate) const STATEFUL: &str = "(EXISTS (SELECT 1 FROM equipment_wear WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_upgrades WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_crystals WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_options WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_etchings WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_dyes WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_fittings WHERE instance=db_id)
    OR EXISTS (SELECT 1 FROM item_traits WHERE instance=db_id))";

/// SQL condition on a row of `inventory_items`: its kind and amount say everything about it.
/// The same as [`Item::is_plain`].
pub(crate) fn plain() -> String {
    format!("enchant=0 AND soulbound=0 AND {ENDS_AT} IS NULL AND NOT {STATEFUL}")
}

/// SQL condition on a row of `inventory_items`: no crystal would be lost with the item.
pub(crate) const NO_CRYSTALS: &str =
    "NOT EXISTS (SELECT 1 FROM item_crystals WHERE instance=db_id)";

/// SQL condition on a row of `inventory_items`: nobody has improved the item and no options were
/// drawn for it, so it is worth no more than any other of its kind. The same as
/// [`Item::is_untouched`].
pub(crate) const UNTOUCHED: &str = "(enchant=0
    AND NOT EXISTS (SELECT 1 FROM item_crystals WHERE instance=db_id)
    AND NOT EXISTS (SELECT 1 FROM item_options WHERE instance=db_id)
    AND NOT EXISTS (SELECT 1 FROM item_etchings WHERE instance=db_id
                    AND (ends_at IS NULL OR ends_at>server_time()))
    AND NOT EXISTS (SELECT 1 FROM item_dyes WHERE instance=db_id
                    AND (ends_at IS NULL OR ends_at>server_time())))";

/// A crystal in a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crystal {
    /// Socket, from 0.
    pub socket: u32,
    pub item: u32,
    /// The crystal goes back to the bag bound to its gear.
    pub bound: bool,
}

/// Flags of an item instance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemTraits {
    /// The option set that works, 0 or 1.
    pub active_set: u32,
    /// Option sets opened beside the first.
    pub extra_sets: u32,
    /// Grade of an unidentified item; 0 is identified.
    pub unidentified: u32,
    /// Index into the bonus list of a masterwork item.
    pub masterwork: Option<u32>,
    /// Gear template a crystal is bound to; 0 for none.
    pub bound_to: u32,
}

/// An etching on a piece of gear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Etching {
    pub item: u32,
    /// In Unix seconds; `None` for good.
    pub ends_at: Option<i64>,
}

/// The colour of a dyed piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dye {
    /// As packets have it.
    pub colour: u32,
    /// In Unix seconds, and so is the end; `None` for good.
    pub began: i64,
    pub ends_at: Option<i64>,
}

/// How a costume piece was fitted to its wearer: scale, turns and shifts, as the bits of floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fitting(pub [u32; 7]);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemState {
    /// Filled sockets in their order.
    pub crystals: Vec<Crystal>,
    /// Passivities of both option sets: the options first, then the enchant effects.
    pub options: [Vec<i32>; 2],
    /// Passivities merged into the item from another one.
    pub merged: Vec<i32>,
    pub traits: ItemTraits,
    /// Its etching, unless that has ended.
    pub etching: Option<Etching>,
    /// Its dye, unless that has ended.
    pub dye: Option<Dye>,
    pub fitting: Option<Fitting>,
}

/// What a new item starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewOptions {
    /// Both option sets.
    Drawn([Vec<i32>; 2]),
    /// None yet: the item is unidentified, of this grade.
    Unidentified(u32),
}

/// Index of the merged lines in `item_options`, after the two sets.
pub(crate) const MERGED: usize = 2;

impl Item {
    /// A new item of a kind that nobody owns, to describe it. It is stored nowhere.
    pub fn sample(template: u32) -> Self {
        Self {
            db_id: 0,
            template,
            position: super::ItemSlot {
                container: super::Container::Inventory,
                slot: 0,
            },
            amount: 1,
            enchant: 0,
            soulbound: false,
            wear: 0,
            failure_bonus: 0,
            damaged: false,
            ends_at: None,
            state: ItemState::default(),
            stateful: false,
        }
    }

    /// Whether kind and amount say everything about the item. Only such items may join a stack
    /// or be made anew elsewhere.
    pub fn is_plain(&self) -> bool {
        self.is_common() && !self.soulbound && self.ends_at.is_none()
    }

    /// Whether it is neither enchanted nor etched, holds no crystal and has no options, so that
    /// nobody misses more than one of its kind when it is used up.
    pub fn is_untouched(&self) -> bool {
        let state = &self.state;
        self.enchant == 0
            && state.crystals.is_empty()
            && state
                .options
                .iter()
                .chain([&state.merged])
                .all(Vec::is_empty)
            && state.etching.is_none()
            && state.dye.is_none()
    }

    /// Whether every new character has this item. Such copies bring neither gold nor materials,
    /// or creating characters would.
    pub fn is_from_starting_kit(&self) -> bool {
        self.soulbound && tera_assets::is_starting_item(self.template)
    }

    /// Whether at most a binding and an end set the item apart from others of its kind.
    pub(super) fn is_common(&self) -> bool {
        self.enchant == 0 && !self.stateful
    }

    /// Whether a player may put this stack and `other` together. Bound ones and those that end at
    /// different times stay apart from the others.
    pub(super) fn stacks_with(&self, other: &Self) -> bool {
        self.template == other.template
            && self.is_common()
            && other.is_common()
            && self.soulbound == other.soulbound
            && self.ends_at == other.ends_at
    }
}

impl Store {
    /// Replaces the state of the single item `id`. `false` when the character has no such item.
    pub fn set_item_state(&mut self, owner: i32, id: i64, state: &ItemState) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owned: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inventory_items
             WHERE character_id=?1 AND db_id=?2 AND amount=1)",
            params![owner, id],
            |row| row.get(0),
        )?;
        if !owned {
            return Ok(false);
        }
        write(&tx, id, state)?;
        tx.commit()?;
        Ok(true)
    }
}

/// Draws the options of the new single item `id` of kind `item` and stores them
/// ([`Store::roll_options`]), or leaves it unidentified. Called once for each item, where its row
/// comes to be.
pub(crate) fn roll(tx: &Connection, id: i64, item: u32, dropped: bool) -> Result<()> {
    let made: Value = tx
        .prepare_cached("SELECT roll_options(?1,?2)")?
        .query_row(params![item, dropped], |row| row.get(0))?;
    let sets = match made {
        Value::Integer(grade) => {
            tx.prepare_cached("INSERT INTO item_traits(instance,unidentified) VALUES (?1,?2)")?
                .execute(params![id, grade])?;
            None
        }
        Value::Text(sets) => Some(sets),
        _ => None,
    };
    for (set, lines) in sets.iter().flat_map(|sets| sets.split(';')).enumerate() {
        let lines = lines.split(',').filter_map(|line| line.parse::<i32>().ok());
        for (line, passivity) in lines.enumerate() {
            insert_line(tx, id, set, line, passivity)?;
        }
    }
    Ok(())
}

fn insert_line(tx: &Connection, id: i64, set: usize, line: usize, passivity: i32) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO item_options(instance,set_index,line,passivity) VALUES (?1,?2,?3,?4)",
    )?
    .execute(params![id, set as u32, line as u32, passivity])?;
    Ok(())
}

pub(super) fn write(tx: &Transaction<'_>, id: i64, state: &ItemState) -> Result<()> {
    for table in [
        "item_crystals",
        "item_options",
        "item_traits",
        "item_etchings",
        "item_dyes",
        "item_fittings",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE instance=?1"), [id])?;
    }
    for crystal in &state.crystals {
        tx.execute(
            "INSERT INTO item_crystals(instance,socket,item_id,bound) VALUES (?1,?2,?3,?4)",
            params![id, crystal.socket, crystal.item, crystal.bound],
        )?;
    }
    for (set, lines) in state.options.iter().chain([&state.merged]).enumerate() {
        for (line, passivity) in lines.iter().enumerate() {
            insert_line(tx, id, set, line, *passivity)?;
        }
    }
    if let Some(etching) = state.etching {
        set_etching(tx, id, etching)?;
    }
    if let Some(dye) = state.dye {
        set_dye(tx, id, dye)?;
    }
    if let Some(fitting) = state.fitting {
        set_fitting(tx, id, fitting)?;
    }
    let traits = state.traits;
    if traits != ItemTraits::default() {
        tx.execute(
            "INSERT INTO item_traits(instance,active_set,extra_sets,unidentified,masterwork,bound_to)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                id,
                traits.active_set,
                traits.extra_sets,
                traits.unidentified,
                traits.masterwork,
                traits.bound_to
            ],
        )?;
    }
    Ok(())
}

/// Puts an etching on an instance, in place of an older one.
pub(super) fn set_etching(tx: &Connection, id: i64, etching: Etching) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO item_etchings(instance,item_id,ends_at) VALUES (?1,?2,?3)",
        params![id, etching.item, etching.ends_at],
    )?;
    Ok(())
}

/// Dyes an instance, over an older dye.
pub(super) fn set_dye(tx: &Connection, id: i64, dye: Dye) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO item_dyes(instance,colour,began,ends_at) VALUES (?1,?2,?3,?4)",
        params![id, dye.colour, dye.began, dye.ends_at],
    )?;
    Ok(())
}

fn set_fitting(tx: &Connection, id: i64, Fitting(numbers): Fitting) -> Result<()> {
    let numbers = numbers.map(|number| number.to_string()).join(",");
    tx.execute(
        "INSERT OR REPLACE INTO item_fittings(instance,numbers) VALUES (?1,?2)",
        params![id, numbers],
    )?;
    Ok(())
}

fn fitting(connection: &Connection, id: i64) -> Result<Option<Fitting>> {
    let numbers: Option<String> = connection
        .prepare_cached("SELECT numbers FROM item_fittings WHERE instance=?1")?
        .query_row([id], |row| row.get(0))
        .optional()?;
    Ok(numbers.and_then(|numbers| {
        let numbers: Vec<u32> = numbers
            .split(',')
            .filter_map(|it| it.parse().ok())
            .collect();
        numbers.try_into().ok().map(Fitting)
    }))
}

impl Store {
    /// Keeps how the costume piece `id` of `owner` sits.
    pub fn fit_accessory(&mut self, owner: i32, id: i64, fitting: Fitting) -> Result<bool> {
        let owned: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM inventory_items
             WHERE character_id=?1 AND db_id=?2 AND container=14 AND amount=1)",
            params![owner, id],
            |row| row.get(0),
        )?;
        if owned {
            set_fitting(&self.connection, id, fitting)?;
        }
        Ok(owned)
    }
}

/// Reads the state of an instance.
pub(crate) fn read(connection: &Connection, id: i64) -> Result<ItemState> {
    let mut state = ItemState {
        crystals: connection
            .prepare_cached(
                "SELECT socket,item_id,bound FROM item_crystals WHERE instance=?1 ORDER BY socket",
            )?
            .query_map([id], |row| {
                Ok(Crystal {
                    socket: row.get(0)?,
                    item: row.get(1)?,
                    bound: row.get(2)?,
                })
            })?
            .collect::<Result<_>>()?,
        etching: connection
            .prepare_cached(
                "SELECT item_id,ends_at FROM item_etchings
                 WHERE instance=?1 AND (ends_at IS NULL OR ends_at>server_time())",
            )?
            .query_row([id], |row| {
                Ok(Etching {
                    item: row.get(0)?,
                    ends_at: row.get(1)?,
                })
            })
            .optional()?,
        dye: connection
            .prepare_cached(
                "SELECT colour,began,ends_at FROM item_dyes
                 WHERE instance=?1 AND (ends_at IS NULL OR ends_at>server_time())",
            )?
            .query_row([id], |row| {
                Ok(Dye {
                    colour: row.get(0)?,
                    began: row.get(1)?,
                    ends_at: row.get(2)?,
                })
            })
            .optional()?,
        fitting: fitting(connection, id)?,
        ..Default::default()
    };
    let mut lines = connection.prepare_cached(
        "SELECT set_index,passivity FROM item_options WHERE instance=?1 ORDER BY set_index,line",
    )?;
    for line in lines.query_map([id], |row| {
        Ok((row.get::<_, u32>(0)? as usize, row.get(1)?))
    })? {
        let (set, passivity) = line?;
        if set == MERGED {
            state.merged.push(passivity);
        } else {
            state.options[set].push(passivity);
        }
    }
    let mut traits = connection.prepare_cached(
        "SELECT active_set,extra_sets,unidentified,masterwork,bound_to FROM item_traits
         WHERE instance=?1",
    )?;
    let mut rows = traits.query([id])?;
    if let Some(row) = rows.next()? {
        state.traits = ItemTraits {
            active_set: row.get(0)?,
            extra_sets: row.get(1)?,
            unidentified: row.get(2)?,
            masterwork: row.get(3)?,
            bound_to: row.get(4)?,
        };
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Attach, Attachment, Container, EvolveOutcome, ItemEvolution, ItemSlot, Letter, MailLimits,
        MoveItem, SaleStack, SendParcel, TakeParcel,
    };
    use tera_protocol::packets::C_CREATE_USER;

    const SWORD: u32 = 10;
    const RUNE: u32 = 20;

    /// Alice with two swords in the bag, the first of them with `state`; returns its instance.
    fn store(state: &ItemState) -> (Store, i64) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        for name in ["Alice", "Boris"] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(name, &user).unwrap());
        }
        db.connection
            .execute_batch(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (1,10,0,0,1),(1,10,0,1,1);",
            )
            .unwrap();
        let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
        assert!(db.set_item_state(1, id, state).unwrap());
        (db, id)
    }

    fn rolled() -> ItemState {
        ItemState {
            options: [vec![5, 0, 7], vec![8]],
            merged: vec![9],
            traits: ItemTraits {
                active_set: 1,
                extra_sets: 1,
                unidentified: 0,
                masterwork: Some(0),
                bound_to: 0,
            },
            etching: Some(Etching {
                item: 30,
                ends_at: None,
            }),
            ..Default::default()
        }
    }

    fn socketed() -> ItemState {
        let crystal = |socket, bound| Crystal {
            socket,
            item: RUNE,
            bound,
        };
        ItemState {
            crystals: vec![crystal(0, false), crystal(3, true)],
            ..Default::default()
        }
    }

    fn go(db: &mut Store, from: (Container, u32), to: (Container, u32), amount: u32) -> bool {
        let movement = MoveItem {
            from: ItemSlot {
                container: from.0,
                slot: from.1,
            },
            to: to.0,
            destination: Some(to.1),
            swap: true,
            expected_id: None,
        };
        let template = if amount > 0 { SWORD } else { 0 };
        matches!(
            db.move_quantity(1, movement, amount, template).unwrap(),
            crate::MoveOutcome::Moved(_)
        )
    }

    #[test]
    fn state_moves_with_its_item_and_dies_with_it() {
        use Container::{Equipment, Inventory, Vault};
        let mut state = rolled();
        state.crystals = socketed().crystals;
        let (mut db, id) = store(&state);
        let of = |db: &Store| db.item(1, id).unwrap().unwrap().state;
        assert_eq!(of(&db), state);
        for (from, to, amount) in [
            ((Inventory, 0), (Vault, 5), 1),
            ((Vault, 5), (Inventory, 7), 1),
            ((Inventory, 7), (Equipment, 1), 0),
            ((Equipment, 1), (Inventory, 0), 0),
        ] {
            assert!(go(&mut db, from, to, amount));
            assert_eq!(of(&db), state);
        }
        assert!(
            db.sort_bag(1, crate::Container::Inventory, &[(id, 9)])
                .unwrap()
        );
        db.sort_vault(1).unwrap();
        assert_eq!(of(&db), state);
        assert_eq!(db.items(1, Inventory).unwrap()[1].state, state, "in a list");
        assert!(!db.set_item_state(2, id, &rolled()).unwrap(), "not Boris's");

        assert!(
            db.remove_bag_amount(
                1,
                crate::ItemSlot {
                    container: crate::Container::Inventory,
                    slot: 9
                },
                1
            )
            .unwrap()
        );
        for table in [
            "item_crystals",
            "item_options",
            "item_traits",
            "item_etchings",
        ] {
            let left: i64 = db
                .connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[test]
    fn a_deleted_character_leaves_no_items() {
        let mut state = rolled();
        state.crystals = socketed().crystals;
        let (mut db, _) = store(&state);
        db.grant_loot(2, SWORD, 1, 0).unwrap().unwrap();
        assert!(!db.delete("Boris", 1).unwrap(), "Alice is not Boris's");
        assert_eq!(db.items(1, Container::Inventory).unwrap().len(), 2);
        assert!(db.delete("Alice", 1).unwrap());
        for table in [
            "item_crystals",
            "item_options",
            "item_traits",
            "item_etchings",
        ] {
            let left: i64 = db
                .connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(left, 0, "{table}");
        }
        assert!(db.items(1, Container::Inventory).unwrap().is_empty());
        assert_eq!(db.items(2, Container::Inventory).unwrap().len(), 1);
    }

    #[test]
    fn nothing_joins_or_copies_an_item_with_state() {
        for state in [rolled(), socketed()] {
            let (mut db, id) = store(&state);
            // The second, plain sword takes the new one.
            db.grant_loot(1, SWORD, 1, 0).unwrap().unwrap();
            let bag = db.items(1, Container::Inventory).unwrap();
            assert_eq!([bag[0].amount, bag[1].amount], [1, 2]);
            assert!(!bag[0].is_plain() && bag[1].is_plain());
            // Nor does a moved stack.
            assert!(go(
                &mut db,
                (Container::Inventory, 1),
                (Container::Vault, 0),
                2
            ));
            assert!(!go(
                &mut db,
                (Container::Vault, 0),
                (Container::Inventory, 0),
                1
            ));
            // Mail does not count it among the copies of a stackable item.
            assert_eq!(mail(&mut db, 0), SendParcel::BadItem);
            // A recipe would only carry its kind.
            let item = db.item(1, id).unwrap().unwrap();
            assert!(!db.convert_stack(1, &item, 1, 30, 1, 0).unwrap());
            assert_eq!(db.item(1, id).unwrap().unwrap().state, state);
        }
    }

    #[test]
    fn materials_are_taken_plain_first_and_enchanted_last() {
        let (mut db, drawn) = store(&rolled());
        let plain = db.items(1, Container::Inventory).unwrap()[1].db_id;
        // The enchanted copy lies in front of both.
        db.connection
            .execute_batch(
                "UPDATE inventory_items SET slot=slot+5;
                 INSERT INTO inventory_items(character_id,item_id,container,slot,amount,enchant)
                 VALUES (1,10,0,0,1,3);",
            )
            .unwrap();
        let enchanted = db.items(1, Container::Inventory).unwrap()[0].db_id;
        let mut left = vec![enchanted, drawn, plain];
        while left.pop().is_some() {
            let tx = db.connection.transaction().unwrap();
            assert!(crate::inventory::changes::remove_items(&tx, 1, SWORD, 1).unwrap());
            tx.commit().unwrap();
            let bag = db.items(1, Container::Inventory).unwrap();
            assert_eq!(Vec::from_iter(bag.iter().map(|item| item.db_id)), left);
        }
    }

    /// Alice mails one sword to Boris: `instance`, or a plain copy for 0.
    fn mail(db: &mut Store, instance: i64) -> SendParcel {
        let sword = Attachment {
            instance,
            item: SWORD,
            amount: 1,
        };
        let letter = Letter {
            recipient: "Boris",
            title: "",
            body: "",
            money: 0,
            fee: 0,
            attachments: &[sword],
        };
        let limits = MailLimits {
            mailbox: 10,
            account: 10,
        };
        db.send_parcel(1, &letter, limits).unwrap()
    }

    #[test]
    fn mail_carries_an_item_with_everything_on_it() {
        for state in [rolled(), socketed()] {
            let (mut db, id) = store(&state);
            db.connection
                .execute_batch(&format!(
                    "INSERT INTO item_upgrades(instance,failure_bonus,damaged) VALUES ({id},40,1);
                     INSERT INTO equipment_wear VALUES ({id},30);"
                ))
                .unwrap();
            db.grant_loot(2, SWORD, 1, 0).unwrap().unwrap();
            let wanted = |instance| Attachment {
                instance,
                item: SWORD,
                amount: 1,
            };
            // The item stacks here, so a plain one is mailed as a copy and this one is not.
            let other = db.items(1, Container::Inventory).unwrap()[1].db_id;
            for (letter, instance, answer) in [
                (vec![], id, Attach::Yes(wanted(id), 0, 0)),
                (vec![], other, Attach::Yes(wanted(0), 0, 0)),
                (vec![wanted(id)], id, Attach::Missing),
                (vec![wanted(id)], other, Attach::Yes(wanted(0), 0, 0)),
                (vec![wanted(0)], other, Attach::Missing),
            ] {
                let asked = wanted(instance);
                assert_eq!(db.may_attach(1, &letter, asked).unwrap(), answer);
            }

            let sent = db.item(1, id).unwrap().unwrap();
            assert_eq!(mail(&mut db, id), SendParcel::Sent(2));
            assert!(db.item(1, id).unwrap().is_none());
            let parcel = db.list_parcels(2).unwrap()[0].id;
            let taken = db.claim_parcel(2, parcel).unwrap();
            assert!(matches!(taken, TakeParcel::Taken { .. }));
            // It lies beside the plain sword of Boris instead of joining it.
            let bag = db.items(2, Container::Inventory).unwrap();
            assert_eq!(bag.len(), 2);
            assert!(bag[0].is_plain() && bag[0].amount == 1);
            assert_eq!(bag[1].db_id, id);
            assert_eq!(bag[1].state, state);
            assert_eq!(bag[1].condition(), sent.condition());
            assert!(bag[1].damaged && bag[1].failure_bonus == 40);
            let wear: i64 = db
                .connection
                .query_row("SELECT wear FROM equipment_wear", [], |row| row.get(0))
                .unwrap();
            assert_eq!(wear, 30);
        }
    }

    #[test]
    fn crystals_are_never_sold_or_used_up_with_their_gear() {
        let sale = |db: &mut Store, id| {
            let stack = SaleStack {
                container: Container::Inventory,
                db_id: id,
                slot: 0,
                item: SWORD,
                amount: 1,
            };
            db.commit_storefront(1, &[], &[stack], 5).unwrap()
        };
        let (mut db, id) = store(&socketed());
        assert!(!sale(&mut db, id));
        assert_eq!(db.money(1).unwrap(), 100_000);
        // A material or quest item: the plain sword goes, the one with crystals stays.
        assert_eq!(db.amount_in_bag(1, SWORD).unwrap(), 1);
        assert!(db.exchange(1, &[(SWORD, -2)], 0).unwrap().is_none());
        assert!(db.exchange(1, &[(SWORD, -1)], 0).unwrap().is_some());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].db_id, id);

        // Options end with their item, but a plain one is taken first.
        let (mut db, id) = store(&rolled());
        assert!(db.exchange(1, &[(SWORD, -1)], 0).unwrap().is_some());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].db_id, id);
        // A saved gear set forgets the sword once it is sold, not before.
        db.connection
            .execute("INSERT INTO equipment_presets VALUES (1,1,1,?1)", [id])
            .unwrap();
        let count = |db: &Store, table: &str| -> i64 {
            let count = format!("SELECT COUNT(*) FROM {table} WHERE instance=?1");
            let left = db.connection.query_row(&count, [id], |row| row.get(0));
            left.unwrap()
        };
        assert_eq!(count(&db, "equipment_presets"), 1);
        assert!(sale(&mut db, id));
        assert_eq!(db.money(1).unwrap(), 100_005);
        for table in [
            "equipment_presets",
            "item_options",
            "item_traits",
            "item_etchings",
        ] {
            assert_eq!(count(&db, table), 0, "{table}");
        }
    }

    #[test]
    fn evolution_keeps_both_sets_but_no_etching_and_waits_for_empty_sockets() {
        let evolution = ItemEvolution {
            item: SWORD,
            enchant: 0,
            result: 11,
            result_enchant: 0,
            price: 0,
            materials: &[],
        };
        let (mut db, id) = store(&socketed());
        let refused = db.evolve_item(1, id, &evolution).unwrap();
        assert_eq!(refused, EvolveOutcome::BadItem);
        let (mut db, id) = store(&rolled());
        let done = db.evolve_item(1, id, &evolution).unwrap();
        assert_eq!(done, EvolveOutcome::Evolved);
        let item = db.item(1, id).unwrap().unwrap();
        assert_eq!(item.template, 11);
        let kept = ItemState {
            merged: Vec::new(),
            etching: None,
            ..rolled()
        };
        assert_eq!(item.state, kept);
    }
}
