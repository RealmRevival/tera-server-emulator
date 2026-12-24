// SPDX-License-Identifier: AGPL-3.0-only
//! Changes to who a character is: its name, and its body. A voucher pays for them in the same transaction.

use rusqlite::{OptionalExtension, Result, Transaction, params};

use crate::{
    Store,
    inventory::changes::{consume_inventory_item, free_slots},
    parcels::{NewParcel, mail_items},
};

/// The voucher that pays: its kind, and which one when the player chose it.
#[derive(Clone, Copy, Debug)]
pub struct Voucher {
    pub item: u32,
    pub instance: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameOutcome {
    Changed,
    /// Another character has the name, perhaps since a moment ago.
    Taken,
    NoVoucher,
}

/// Columns that hold the name of a character beside its number: table, name and number.
const NAMES: [(&str, &str, &str); 6] = [
    ("character_parcels", "recipient", "character_id"),
    ("broker_offers", "seller_name", "seller"),
    ("broker_history", "seller_name", "seller"),
    ("board_messages", "name", "author"),
    ("trades", "requester_name", "requester"),
    ("trades", "recipient_name", "recipient"),
];

/// Columns that know a character by nothing but its name.
const ONLY_NAMES: [(&str, &str); 6] = [
    ("character_friends", "friend_name"),
    ("character_blocked_users", "blocked_name"),
    ("guild_bank_log", "who"),
    ("guild_log", "who"),
    ("guild_log", "first"),
    ("guild_log", "second"),
];

/// Writes the name `new` of the character `id` wherever its `old` one stands as text. A new column
/// with names belongs into one of the lists above; the test below finds it.
fn rename(tx: &Transaction<'_>, id: i32, old: &str, new: &str) -> Result<()> {
    tx.execute(
        "UPDATE characters SET name=?2 WHERE id=?1",
        params![id, new],
    )?;
    for (table, column, number) in NAMES {
        tx.execute(
            &format!("UPDATE {table} SET {column}=?2 WHERE {number}=?1"),
            params![id, new],
        )?;
    }
    for (table, column) in ONLY_NAMES {
        // A friend or blocked player left over from a name that nobody had gives way.
        tx.execute(
            &format!("UPDATE OR REPLACE {table} SET {column}=?2 WHERE {column}=?1"),
            params![old, new],
        )?;
    }
    // Mail that brings the player's own things back names somebody else as its sender.
    tx.execute(
        "UPDATE character_parcels SET sender=?3 WHERE sender_id=?1 AND sender=?2",
        params![id, old, new],
    )?;
    Ok(())
}

impl Store {
    /// Gives the character `owner` the name `name`, everywhere it is written, for a voucher.
    pub fn change_character_name(
        &mut self,
        owner: i32,
        voucher: Voucher,
        name: &str,
    ) -> Result<NameOutcome> {
        let tx = self.connection.transaction()?;
        let old: Option<String> = tx
            .query_row("SELECT name FROM characters WHERE id=?1", [owner], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(old) = old else {
            return Ok(NameOutcome::NoVoucher);
        };
        let taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM characters WHERE name=?1)",
            [name],
            |row| row.get(0),
        )?;
        if taken {
            return Ok(NameOutcome::Taken);
        }
        if !consume_inventory_item(&tx, owner, voucher.item, voucher.instance)? {
            return Ok(NameOutcome::NoVoucher);
        }
        rename(&tx, owner, &old, name)?;
        tx.commit()?;
        Ok(NameOutcome::Changed)
    }

    /// The characters that have `name` among their friends or open requests, and those that
    /// blocked it.
    pub fn who_lists(&self, name: &str) -> Result<[Vec<i32>; 2]> {
        let ids = |query: &str| -> Result<Vec<i32>> {
            self.connection
                .prepare_cached(query)?
                .query_map([name], |row| row.get(0))?
                .collect()
        };
        Ok([
            ids("SELECT character_id FROM character_friends WHERE friend_name=?1")?,
            ids("SELECT character_id FROM character_blocked_users WHERE blocked_name=?1")?,
        ])
    }
}

/// A new appearance, and perhaps a new race and gender with it.
#[derive(Clone, Debug)]
pub struct NewLook {
    pub gender: i32,
    pub race: i32,
    pub appearance: [u8; 8],
    pub details: Vec<u8>,
    pub shape: Vec<u8>,
    pub appearance2: i32,
}

/// Another face for the same body. Without `details` its sliders stay.
#[derive(Clone, Debug)]
pub struct NewFace {
    pub appearance: [u8; 8],
    pub details: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyOutcome {
    Changed,
    /// Somebody plays the character, or it is gone.
    Busy,
    NoVoucher,
}

impl Store {
    /// Gives the character `owner` a new face, and uses up the coupon for it if there is one.
    pub fn change_face(
        &mut self,
        owner: i32,
        coupon: Option<Voucher>,
        face: &NewFace,
    ) -> Result<BodyOutcome> {
        let tx = self.connection.transaction()?;
        if let Some(coupon) = coupon
            && !consume_inventory_item(&tx, owner, coupon.item, coupon.instance)?
        {
            return Ok(BodyOutcome::NoVoucher);
        }
        tx.execute(
            "UPDATE characters SET appearance=?2,details=COALESCE(?3,details) WHERE id=?1",
            params![owner, face.appearance, face.details],
        )?;
        tx.commit()?;
        Ok(BodyOutcome::Changed)
    }

    /// Gives the character `owner`, whom nobody plays, a new body for a voucher. Gear that it does
    /// not `wears` any more goes into the bag, or into the mail when that is full, and skills it no
    /// longer `knows` are forgotten.
    pub fn change_character_look(
        &mut self,
        owner: i32,
        voucher: Voucher,
        look: &NewLook,
        wears: impl Fn(u32) -> bool,
        knows: impl Fn(u64) -> bool,
    ) -> Result<BodyOutcome> {
        if self.selected_ids.contains(&owner) {
            return Ok(BodyOutcome::Busy);
        }
        let tx = self.connection.transaction()?;
        if !consume_inventory_item(&tx, owner, voucher.item, voucher.instance)? {
            return Ok(BodyOutcome::NoVoucher);
        }
        let changed = tx.execute(
            "UPDATE characters SET gender=?2,race=?3,appearance=?4,details=?5,shape=?6,appearance2=?7
             WHERE id=?1",
            params![
                owner,
                look.gender,
                look.race,
                look.appearance,
                look.details,
                look.shape,
                look.appearance2
            ],
        )?;
        if changed != 1 {
            return Ok(BodyOutcome::Busy);
        }
        let of_owner = |query: &str| -> Result<Vec<(i64, i64)>> {
            let mut rows = tx.prepare_cached(query)?;
            rows.query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        };
        let worn = of_owner(
            "SELECT db_id,item_id FROM inventory_items
             WHERE character_id=?1 AND container=14 ORDER BY slot",
        )?;
        let worn = worn.into_iter().filter(|&(_, item)| !wears(item as u32));
        let worn: Vec<i64> = worn.map(|(instance, _)| instance).collect();
        let free = free_slots(&tx, owner, worn.len())?;
        for (instance, place) in worn.iter().zip(&free) {
            tx.execute(
                "UPDATE inventory_items SET container=?2,slot=?3 WHERE db_id=?1",
                params![instance, place.container as u32, place.slot],
            )?;
        }
        for instance in &worn {
            tx.execute(
                "DELETE FROM equipment_presets WHERE instance=?1",
                [instance],
            )?;
        }
        let letter = NewParcel {
            sender: "TERA System",
            title: "Returned items",
            body: "You cannot wear these items any more, and your bag was full.",
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        if worn.len() > free.len() {
            mail_items(&tx, owner, &worn[free.len()..], &letter, owner)?;
        }
        for (skill, _) in
            of_owner("SELECT skill_id,0 FROM character_learned_skills WHERE character_id=?1")?
        {
            if !knows(skill as u64) {
                tx.execute(
                    "DELETE FROM character_learned_skills WHERE character_id=?1 AND skill_id=?2",
                    params![owner, skill],
                )?;
            }
        }
        tx.commit()?;
        Ok(BodyOutcome::Changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const VOUCHER: Voucher = Voucher {
        item: 16,
        instance: None,
    };

    fn store() -> Store {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        for name in ["Alice", "Boris", "Clara"] {
            let character = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            db.create(name, &character).unwrap();
        }
        db
    }

    fn give_voucher(db: &mut Store, owner: i32) {
        db.exchange(owner, &[(VOUCHER.item, 1)], 0)
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_name_moves_with_every_list_and_costs_one_voucher() {
        let mut db = store();
        // Clara still blocks a name that nobody had, from before the server looked.
        db.connection
            .execute_batch(
                "INSERT INTO character_friends(character_id,friend_name) VALUES (2,'Alice');
                 INSERT INTO character_blocked_users(character_id,blocked_name)
                     VALUES (3,'alice'),(3,'Selene');",
            )
            .unwrap();
        let change = |db: &mut Store, name| db.change_character_name(1, VOUCHER, name).unwrap();
        assert_eq!(change(&mut db, "Selene"), NameOutcome::NoVoucher);
        give_voucher(&mut db, 1);
        assert_eq!(change(&mut db, "BORIS"), NameOutcome::Taken);
        assert_eq!(db.character_name(1).unwrap().unwrap(), "Alice");
        assert_eq!(change(&mut db, "Selene"), NameOutcome::Changed);
        assert_eq!(db.who_lists("Selene").unwrap(), [vec![2], vec![3]]);
        assert_eq!(db.who_lists("Alice").unwrap(), [vec![], vec![]]);
        assert_eq!(change(&mut db, "Luna"), NameOutcome::NoVoucher);
        // The old name is free, and whoever takes it is a stranger to all.
        give_voucher(&mut db, 2);
        let taken = db.change_character_name(2, VOUCHER, "Alice").unwrap();
        assert_eq!(taken, NameOutcome::Changed);
        assert!(!db.blocks(3, "Alice").unwrap());
        assert!(db.blocks(3, "Selene").unwrap());
    }

    /// Texts that are no names of characters: of accounts and other things, and what players wrote.
    const OTHER_TEXTS: [&str; 35] = [
        "account_card_book.account_name",
        "account_card_rewards.account_name",
        "account_card_sets.account_name",
        "account_cards.account_name",
        "account_client_options.account_name",
        "account_client_settings.account_name",
        "account_guardian_points.account_name",
        "account_login_rewards.account_name",
        "account_production.account_name",
        "account_visits.account_name",
        "battleground_meetings.opponent_account",
        "board_messages.text",
        "character_blocked_user_memos.memo",
        "character_descriptions.text",
        "character_friend_details.memo",
        "character_friend_groups.name",
        "character_introductions.text",
        "character_parcels.body",
        "character_parcels.title",
        "character_teleport_positions.name",
        "characters.account_name",
        "companion_abilities.list",
        "companion_gifts.list",
        "guild_adverts.message",
        "guild_applications.message",
        "guild_ranks.name",
        "guild_recruiting.introduction",
        "guilds.announcement",
        "guilds.name",
        "guilds.name_key",
        "item_fittings.numbers",
        "item_last_draws.new_options",
        "item_last_draws.old_options",
        "owned_companions.name",
        "pocket_names.name",
    ];

    /// Fills every table with a row about Alice, whose name stands in each text, and looks for what
    /// is left of it. A new column with a text fails here until it is renamed or listed above.
    #[test]
    fn no_table_keeps_the_old_name() {
        let mut db = store();
        let connection = &db.connection;
        connection
            .execute_batch(
                "PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON;
                 DELETE FROM characters WHERE id<>1;",
            )
            .unwrap();
        let list = |query: &str| -> Vec<(String, String)> {
            let mut rows = connection.prepare(query).unwrap();
            let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            rows.unwrap().map(Result::unwrap).collect()
        };
        let tables = list(
            "SELECT name,'' FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        );
        let mut texts = Vec::new();
        for (table, _) in &tables {
            let columns = list(&format!(
                "SELECT name,type FROM pragma_table_info('{table}')"
            ));
            let named = columns.iter().map(|(name, _)| name.as_str());
            let values = columns.iter().map(|(_, kind)| match kind.as_str() {
                "TEXT" => "'Alice'",
                "BLOB" => "x'00'",
                _ => "1",
            });
            let (named, values): (Vec<_>, Vec<_>) = (named.collect(), values.collect());
            let (named, values) = (named.join(","), values.join(","));
            if table != "characters" {
                let fill = format!("INSERT OR REPLACE INTO {table}({named}) VALUES ({values})");
                connection.execute(&fill, []).unwrap();
            }
            let texts_here = columns.into_iter().filter(|(_, kind)| kind == "TEXT");
            texts.extend(texts_here.map(|(column, _)| (table.clone(), column)));
        }
        let tx = db.connection.transaction().unwrap();
        rename(&tx, 1, "Alice", "Selene").unwrap();
        tx.commit().unwrap();
        let mut kept = Vec::new();
        for (table, column) in &texts {
            let query = format!("SELECT COUNT(*) FROM {table} WHERE {column}='Alice'");
            let left: u32 = db
                .connection
                .query_row(&query, [], |row| row.get(0))
                .unwrap();
            if left > 0 {
                kept.push(format!("{table}.{column}"));
            }
        }
        let is_known = |column: &&String| OTHER_TEXTS.contains(&column.as_str());
        let forgotten: Vec<_> = kept.iter().filter(|column| !is_known(column)).collect();
        assert!(forgotten.is_empty(), "the old name stays in {forgotten:?}");
        let gone = OTHER_TEXTS
            .iter()
            .filter(|other| !kept.iter().any(|it| it == *other));
        let gone: Vec<_> = gone.collect();
        assert!(gone.is_empty(), "no such texts any more: {gone:?}");
    }
}
