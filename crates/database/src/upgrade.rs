// SPDX-License-Identifier: AGPL-3.0-only
//! Brings the database of an older release up to date. It takes two steps, since what an item is
//! only becomes known once the server has read its catalog:
//!
//! 1. [`set_aside`], when the file is opened: saves a copy of it beside it and renames the tables
//!    that have another form now.
//! 2. [`Store::finish_upgrade`], once the store knows stack sizes, lifetimes and the time: moves
//!    their content into the present tables, if there still is a place for it, and drops them.
//!
//! A server that stops between the two goes on with the second one at its next start.

use crate::{
    OpenError, Store,
    parcels::{NewParcel, insert_parcel, mail_copies, parcel_holds},
};
use rusqlite::{Connection, Result, Transaction, TransactionBehavior, params};
use std::path::{Path, PathBuf};

/// Tables of older releases, a column only they have, and what they are called while they wait for
/// the second step.
const FORMER: [(&str, &str, &str); 3] = [
    ("character_parcels", "claimed", "former_parcels"),
    ("character_companions", "item_id", "former_companions"),
    ("character_dungeon_run_kills", "kills", FORMER_KILLS),
];

/// Releases 0.5.0 and 0.5.1 counted the kills of a run. Nothing does any more, and the rows would
/// keep their run from going over to another copy.
const FORMER_KILLS: &str = "former_dungeon_run_kills";

fn has_column(db: &Connection, table: &str, column: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |row| row.get(0),
    )
}

/// Whether `table` has the form of an older release that can be brought up to date.
pub(crate) fn is_former(db: &Connection, table: &str) -> Result<bool> {
    let former = FORMER.iter().find(|(name, ..)| *name == table);
    former.map_or(Ok(false), |(name, column, _)| has_column(db, name, column))
}

/// Saves a copy of `path` and renames its former tables. Returns the copy, or `None` when there
/// is nothing to do.
pub(crate) fn set_aside(db: &mut Connection, path: &Path) -> Result<Option<PathBuf>, OpenError> {
    let mut found = Vec::new();
    for (table, _, aside) in FORMER {
        if is_former(db, table)? {
            found.push((table, aside));
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    let copy = free_name(path);
    db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (table, aside) in found {
        // An index keeps its name, which the new table needs.
        let indexes: Vec<String> = tx
            .prepare(
                "SELECT name FROM sqlite_schema
                 WHERE type='index' AND tbl_name=?1 AND sql IS NOT NULL",
            )?
            .query_map([table], |row| row.get(0))?
            .collect::<Result<_>>()?;
        for index in indexes {
            tx.execute_batch(&format!("DROP INDEX \"{index}\""))?;
        }
        tx.execute_batch(&format!("ALTER TABLE {table} RENAME TO {aside}"))?;
    }
    tx.commit()?;
    Ok(Some(copy))
}

/// A name beside `path` that no file has yet.
fn free_name(path: &Path) -> PathBuf {
    let name = |number: u32| {
        let mut name = path.as_os_str().to_owned();
        name.push(".before-upgrade");
        if number > 1 {
            name.push(format!("-{number}"));
        }
        PathBuf::from(name)
    };
    let mut number = 1;
    while name(number).exists() {
        number += 1;
    }
    name(number)
}

/// A mail of an older release. It held copies of one item, named by their kind.
struct FormerParcel {
    owner: i32,
    sender: String,
    title: String,
    body: String,
    money: i64,
    item: u32,
    amount: u32,
    read: bool,
    emptied: bool,
}

/// What [`Store::finish_upgrade`] moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Upgraded {
    pub mails: usize,
    pub companions: usize,
}

impl Store {
    /// The copy that was saved when this store was opened, if it came from an older release.
    pub fn saved_copy(&self) -> Option<&Path> {
        self.saved_copy.as_deref()
    }

    /// Moves what an older release left into the present tables, all of it or nothing. The store
    /// must know stack sizes, lifetimes and the time by now. `None` when nothing was left.
    pub fn finish_upgrade(&mut self) -> Result<Option<Upgraded>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mails = has_column(&tx, "former_parcels", "claimed")?;
        let companions = has_column(&tx, "former_companions", "item_id")?;
        tx.execute_batch(&format!("DROP TABLE IF EXISTS {FORMER_KILLS}"))?;
        if !mails && !companions {
            tx.commit()?;
            return Ok(None);
        }
        let mut done = Upgraded::default();
        if mails {
            done.mails = move_mails(&tx)?;
            tx.execute_batch("DROP TABLE former_parcels")?;
        }
        if companions {
            done.companions = return_companions(&tx)?;
            tx.execute_batch("DROP TABLE former_companions")?;
        }
        tx.commit()?;
        Ok(Some(done))
    }
}

/// Delivers the former mails anew, the oldest first. Their time begins now, so that none expires
/// before its owner has seen it.
fn move_mails(tx: &Transaction<'_>) -> Result<usize> {
    let mails: Vec<FormerParcel> = tx
        .prepare(
            "SELECT character_id,sender,title,body,money,item_id,item_amount,status<>0,claimed
             FROM former_parcels WHERE character_id IN (SELECT id FROM characters) ORDER BY id",
        )?
        .query_map([], |row| {
            Ok(FormerParcel {
                owner: row.get(0)?,
                sender: row.get(1)?,
                title: row.get(2)?,
                body: row.get(3)?,
                money: row.get(4)?,
                item: row.get(5)?,
                amount: row.get(6)?,
                read: row.get(7)?,
                emptied: row.get(8)?,
            })
        })?
        .collect::<Result<_>>()?;
    for mail in &mails {
        let left = !mail.emptied;
        let (item, amount) = match (mail.item, mail.amount) {
            (item @ 1.., amount @ 1..) if left => (item, amount),
            _ => (0, 0),
        };
        // More than a mail holds now follows in mails of its own.
        let fits = item == 0 || amount <= parcel_holds(tx, item)?;
        let letter = NewParcel {
            sender: &mail.sender,
            title: &mail.title,
            body: &mail.body,
            money: if left { mail.money } else { 0 },
            item_id: if fits { item } else { 0 },
            item_amount: if fits { amount } else { 0 },
        };
        let id = insert_parcel(tx, mail.owner, &letter)?;
        if mail.read {
            let waits = letter.money > 0 || letter.item_id != 0;
            tx.execute(
                "UPDATE character_parcels SET was_read=1,status=?2 WHERE id=?1",
                params![id, if waits { 1 } else { 2 }],
            )?;
        }
        if !fits {
            let rest = NewParcel { money: 0, ..letter };
            mail_copies(tx, mail.owner, &rest, &[(item, amount)])?;
        }
    }
    Ok(mails.len())
}

/// Older releases used up the item of a companion and only remembered its kind. The item goes
/// back by mail, and gives the companion when it is used again.
fn return_companions(tx: &Transaction<'_>) -> Result<usize> {
    let kept: Vec<(i32, u32)> = tx
        .prepare(
            "SELECT character_id,item_id FROM former_companions
             WHERE item_id>0 AND character_id IN (SELECT id FROM characters)
             ORDER BY character_id,item_id",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    let letter = NewParcel {
        sender: "TERA System",
        title: "Your companions",
        body: "Companions are kept in a new way. Use these items to get yours back.",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    for own in kept.chunk_by(|one, next| one.0 == next.0) {
        let items: Vec<(u32, u32)> = own.iter().map(|&(_, item)| (item, 1)).collect();
        mail_copies(tx, own[0].0, &letter, &items)?;
    }
    Ok(kept.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Container, Mailbox, ParcelStatus, TakeParcel};
    use tera_protocol::packets::C_CREATE_USER;

    const POTION: u32 = 20;
    const PET: u32 = 30;

    /// The tables that changed, as release 0.4.0 made them.
    const RELEASE_0_4: &str = "
        DROP TABLE parcel_items;
        DROP TABLE character_parcels;
        DROP TABLE owned_companions;
        CREATE TABLE character_companions (
            character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
            item_id INTEGER NOT NULL,
            PRIMARY KEY (character_id, item_id)
        );
        CREATE TABLE character_parcels (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            character_id INTEGER NOT NULL,
            sender TEXT NOT NULL,
            title TEXT NOT NULL,
            body TEXT NOT NULL,
            money INTEGER NOT NULL DEFAULT 0,
            item_id INTEGER NOT NULL DEFAULT 0,
            item_amount INTEGER NOT NULL DEFAULT 0,
            status INTEGER NOT NULL DEFAULT 0,
            claimed INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX idx_parcels_char ON character_parcels(character_id);";

    /// A file of release 0.4.0 with Alice, who has `rows`.
    fn old_file(directory: &Path, rows: &str) -> PathBuf {
        let path = directory.join("tera.db");
        let store = Store::open(&path).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(store.create("Alice", &user).unwrap());
        store.connection.execute_batch(RELEASE_0_4).unwrap();
        store.connection.execute_batch(rows).unwrap();
        path
    }

    fn open(path: &Path) -> Store {
        let store = Store::open(path).unwrap();
        store
            .limit_stacks(|item| if item == POTION { 10 } else { 1 })
            .unwrap();
        store
    }

    fn mail(money: i64, item: (u32, u32), status: i32, claimed: bool) -> String {
        format!(
            "INSERT INTO character_parcels
             (character_id,sender,title,body,money,item_id,item_amount,status,claimed,created_at)
             VALUES (1,'Boris','Hello','Text',{money},{},{},{status},{claimed},5);",
            item.0, item.1
        )
    }

    #[test]
    fn a_database_of_an_older_release_keeps_all_it_holds() {
        let directory = tempfile::tempdir().unwrap();
        let rows = [
            mail(0, (0, 0), 0, false),
            mail(700, (POTION, 25), 1, false),
            mail(0, (0, 0), 2, true),
            // More than one mail holds now.
            mail(9, (POTION, 60), 0, false),
            "INSERT INTO character_parcels (character_id,sender,title,body) VALUES (99,'','','');"
                .into(),
            format!("INSERT INTO character_companions VALUES (1,{PET});"),
        ];
        let path = old_file(directory.path(), &rows.concat());

        let mut store = open(&path);
        let copy = store.saved_copy().unwrap().to_owned();
        assert_eq!(
            store.finish_upgrade().unwrap(),
            Some(Upgraded {
                mails: 4,
                companions: 1
            })
        );
        assert_eq!(store.finish_upgrade().unwrap(), None);
        let page = store.mail_page(1, Mailbox::Received, 0, false).unwrap();
        let mut parcels = page.parcels;
        parcels.reverse();
        let seen: Vec<_> = parcels
            .iter()
            .map(|it| {
                let amounts: Vec<_> = it.items.iter().map(|item| item.amount).collect();
                (it.status, it.money, amounts)
            })
            .collect();
        assert_eq!(
            seen,
            [
                (ParcelStatus::Unread, 0, vec![]),
                (ParcelStatus::Opened, 700, vec![10, 10, 5]),
                (ParcelStatus::Finished, 0, vec![]),
                (ParcelStatus::Unread, 9, vec![]),
                (ParcelStatus::Unread, 0, vec![10; 5]),
                (ParcelStatus::Unread, 0, vec![10]),
                (ParcelStatus::Unread, 0, vec![1]),
            ]
        );
        assert_eq!(
            (&*parcels[1].sender, &*parcels[1].recipient),
            ("Boris", "Alice")
        );
        assert!(parcels[0].sent_at > 1_000_000, "its time begins now");
        let taken = store.claim_parcel(1, parcels[1].id).unwrap();
        assert!(matches!(taken, TakeParcel::Taken { money: 700, .. }));
        let bag = store.items(1, Container::Inventory).unwrap();
        let potions = bag.iter().filter(|item| item.template == POTION);
        assert_eq!(potions.map(|item| item.amount).sum::<u32>(), 25);
        assert_eq!(parcels[6].items[0].item, PET);
        drop(store);

        // The copy is the file as it was, and a current file is neither copied nor changed.
        let before = Connection::open(copy).unwrap();
        let mails: i32 = before
            .query_row("SELECT COUNT(*) FROM character_parcels", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(mails, 5);
        assert!(is_former(&before, "character_parcels").unwrap());
        let store = open(&path);
        assert!(store.saved_copy().is_none());
    }

    #[test]
    fn an_upgrade_that_was_cut_goes_on_at_the_next_start() {
        let directory = tempfile::tempdir().unwrap();
        let path = old_file(directory.path(), &mail(5, (0, 0), 0, false));
        // An older copy is never overwritten.
        let taken = directory.path().join("tera.db.before-upgrade");
        std::fs::write(&taken, "mine").unwrap();
        let first = open(&path);
        let copy = first.saved_copy().unwrap();
        assert_eq!(copy.file_name().unwrap(), "tera.db.before-upgrade-2");
        drop(first);
        let mut second = open(&path);
        assert!(second.saved_copy().is_none());
        assert_eq!(second.finish_upgrade().unwrap().unwrap().mails, 1);
        assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
    }
}
