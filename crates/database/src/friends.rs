// SPDX-License-Identifier: AGPL-3.0-only
//! Friend requests and friendships. Each side has its own entry with its own note; both change
//! in one transaction. An entry without a detail row is an accepted friendship without a note,
//! so friends saved before requests existed stay as they are.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::Store;

/// What an entry of the friend list stands for (`S_FRIEND_LIST` type).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendKind {
    Friends = 0,
    /// The owner asked and waits for an answer.
    Asked = 1,
    /// The other player asked the owner.
    WasAsked = 2,
}

impl FriendKind {
    fn from_column(value: i32) -> Self {
        match value {
            1 => Self::Asked,
            2 => Self::WasAsked,
            _ => Self::Friends,
        }
    }
}

pub struct Friend {
    pub id: u32,
    pub name: String,
    pub kind: FriendKind,
    /// The owner's note about the friend.
    pub memo: String,
    /// Whether the owner sees who the friend is and whether they are online: not before the
    /// request is accepted, and not when the friend blocks the owner.
    pub shown: bool,
    /// What the friend writes about themselves.
    pub introduction: String,
}

/// The other side of a friendship.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub character: i32,
    pub name: String,
}

pub struct FriendLimits {
    /// Entries a list holds, requests included.
    pub entries: u32,
    /// Requests to the same player per day.
    pub asks: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AskFriend {
    /// The other player has to answer.
    Asked(Peer),
    /// The other player already had the asker as a friend, so both are friends now.
    Friends(Peer),
    NoSuchPlayer,
    /// The asker or another character of the same account.
    InvalidTarget,
    ListFull,
    TheirListFull,
    AlreadyListed,
    TooOften,
    BlockedByYou(String),
    BlockedByThem(String),
}

/// A friendship or request that ended.
#[derive(Debug, PartialEq, Eq)]
pub struct EndedFriend {
    /// The entry its owner lost; `None` when only the other side had one.
    pub id: Option<u32>,
    pub name: String,
    pub kind: FriendKind,
    /// The other player and the entry they lost, when they had one.
    pub peer: Option<(Peer, u32)>,
}

impl Store {
    pub fn friends(&self, owner: i32) -> Result<Vec<Friend>> {
        self.connection
            .prepare_cached(
                "SELECT f.id, f.friend_name, COALESCE(d.kind, 0), COALESCE(d.memo, ''),
                        NOT EXISTS(SELECT 1 FROM character_blocked_users b
                                   JOIN characters friend ON friend.id = b.character_id
                                   JOIN characters me ON me.name = b.blocked_name
                                   WHERE friend.name = f.friend_name AND me.id = f.character_id),
                        COALESCE((SELECT i.text FROM character_introductions i
                                  JOIN characters c ON c.id = i.character_id
                                  WHERE c.name = f.friend_name), '')
                 FROM character_friends f LEFT JOIN character_friend_details d ON d.friend_id = f.id
                 WHERE f.character_id = ?1 ORDER BY f.id",
            )?
            .query_map([owner], |row| {
                let kind = FriendKind::from_column(row.get(2)?);
                Ok(Friend {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    kind,
                    memo: row.get(3)?,
                    shown: kind == FriendKind::Friends && row.get(4)?,
                    introduction: row.get(5)?,
                })
            })?
            .collect()
    }

    /// The friends who see what `owner` writes about themselves: their name, and the entry of
    /// `owner` in their list.
    pub fn shown_to(&self, owner: i32) -> Result<Vec<(String, u32)>> {
        self.connection
            .prepare_cached(
                "SELECT peer.name, theirs.id FROM characters me
                 JOIN character_friends mine ON mine.character_id = me.id
                 JOIN characters peer ON peer.name = mine.friend_name
                 JOIN character_friends theirs
                      ON theirs.character_id = peer.id AND theirs.friend_name = me.name
                 LEFT JOIN character_friend_details own ON own.friend_id = mine.id
                 LEFT JOIN character_friend_details d ON d.friend_id = theirs.id
                 WHERE me.id = ?1 AND COALESCE(own.kind, 0) = 0 AND COALESCE(d.kind, 0) = 0
                   AND NOT EXISTS(SELECT 1 FROM character_blocked_users b
                                  WHERE b.character_id = me.id AND b.blocked_name = peer.name)",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// `owner` asks the character called `name` to be friends. `memo` becomes the first note on
    /// both sides; `day` counts days for the limit of requests to one player.
    pub fn ask_friend(
        &mut self,
        owner: i32,
        name: &str,
        memo: &str,
        limits: &FriendLimits,
        day: i64,
    ) -> Result<AskFriend> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (Some((me, my_account)), Some((peer, account))) = (
            character(&tx, "id = ?1", owner)?,
            character(&tx, "name = ?1 COLLATE NOCASE", name.trim())?,
        ) else {
            return Ok(AskFriend::NoSuchPlayer);
        };
        if blocks(&tx, owner, &peer.name)? {
            return Ok(AskFriend::BlockedByYou(peer.name));
        }
        if peer.character == owner || account == my_account {
            return Ok(AskFriend::InvalidTarget);
        }
        let theirs = entry(&tx, peer.character, &me.name)?;
        if entries(&tx, owner)? >= limits.entries {
            return Ok(AskFriend::ListFull);
        }
        if theirs.is_none() && entries(&tx, peer.character)? >= limits.entries {
            return Ok(AskFriend::TheirListFull);
        }
        if entry(&tx, owner, &peer.name)?.is_some() {
            return Ok(AskFriend::AlreadyListed);
        }
        let asks: u32 = tx.query_row(
            "INSERT INTO character_friend_asks(character_id, target_id, day, count)
             VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(character_id, target_id) DO UPDATE SET
                 count = CASE WHEN day = excluded.day THEN count + 1 ELSE 1 END,
                 day = excluded.day
             RETURNING count",
            params![owner, peer.character, day],
            |row| row.get(0),
        )?;
        let outcome = if asks > limits.asks {
            AskFriend::TooOften
        } else if blocks(&tx, peer.character, &me.name)? {
            AskFriend::BlockedByThem(peer.name)
        } else if matches!(theirs, Some((_, FriendKind::Friends))) {
            put(&tx, owner, &peer.name, FriendKind::Friends, memo)?;
            AskFriend::Friends(peer)
        } else {
            put(&tx, owner, &peer.name, FriendKind::Asked, memo)?;
            put(&tx, peer.character, &me.name, FriendKind::WasAsked, memo)?;
            AskFriend::Asked(peer)
        };
        // A refused request counts too.
        tx.commit()?;
        Ok(outcome)
    }

    /// `owner` accepts the request of the character called `name`; `None` without one.
    pub fn accept_friend(&mut self, owner: i32, name: &str) -> Result<Option<Peer>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (Some((me, _)), Some((peer, _))) = (
            character(&tx, "id = ?1", owner)?,
            character(&tx, "name = ?1 COLLATE NOCASE", name.trim())?,
        ) else {
            return Ok(None);
        };
        if !matches!(
            entry(&tx, owner, &peer.name)?,
            Some((_, FriendKind::WasAsked))
        ) || blocks(&tx, owner, &peer.name)?
            || blocks(&tx, peer.character, &me.name)?
        {
            return Ok(None);
        }
        put(&tx, owner, &peer.name, FriendKind::Friends, "")?;
        put(&tx, peer.character, &me.name, FriendKind::Friends, "")?;
        tx.commit()?;
        Ok(Some(peer))
    }

    /// Ends entry `id` of `owner` and the entry of the other side: a friendship, a request the
    /// owner withdraws or one they refuse.
    pub fn end_friend(&mut self, owner: i32, id: u32) -> Result<Option<EndedFriend>> {
        let tx = self.connection.transaction()?;
        let ended = end(&tx, owner, id)?;
        tx.commit()?;
        Ok(ended)
    }

    /// Blocks `name` and ends any friendship or request between the two, also one that only
    /// the other side has.
    pub fn block_user(&mut self, owner: i32, name: &str) -> Result<Option<EndedFriend>> {
        let tx = self.connection.transaction()?;
        let name = name.trim();
        tx.execute(
            "INSERT INTO character_blocked_users(character_id, blocked_name) VALUES (?1, ?2)
             ON CONFLICT(character_id, blocked_name) DO NOTHING",
            params![owner, name],
        )?;
        let ended = match entry(&tx, owner, name)? {
            Some((id, _)) => end(&tx, owner, id)?,
            None => take_peer_entry(&tx, owner, name)?.map(|(peer, id, kind)| EndedFriend {
                id: None,
                name: peer.name.clone(),
                kind,
                peer: Some((peer, id)),
            }),
        };
        tx.commit()?;
        Ok(ended)
    }

    /// Changes the note of `owner` about friend `id`; `false` when they have no such entry.
    pub fn set_friend_memo(&self, owner: i32, id: u32, memo: &str) -> Result<bool> {
        Ok(self.connection.execute(
            "INSERT INTO character_friend_details(friend_id, memo)
             SELECT id, ?3 FROM character_friends WHERE id = ?2 AND character_id = ?1
             ON CONFLICT(friend_id) DO UPDATE SET memo = excluded.memo",
            params![owner, id, memo],
        )? != 0)
    }
}

/// The character a `filter` with one parameter finds, with its account.
fn character(
    connection: &Connection,
    filter: &str,
    value: impl rusqlite::ToSql,
) -> Result<Option<(Peer, String)>> {
    connection
        .query_row(
            &format!("SELECT id, name, account_name FROM characters WHERE {filter}"),
            [value],
            |row| {
                Ok((
                    Peer {
                        character: row.get(0)?,
                        name: row.get(1)?,
                    },
                    row.get(2)?,
                ))
            },
        )
        .optional()
}

fn blocks(connection: &Connection, owner: i32, name: &str) -> Result<bool> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM character_blocked_users
                       WHERE character_id = ?1 AND blocked_name = ?2)",
        params![owner, name],
        |row| row.get(0),
    )
}

fn entries(connection: &Connection, owner: i32) -> Result<u32> {
    connection.query_row(
        "SELECT COUNT(*) FROM character_friends WHERE character_id = ?1",
        [owner],
        |row| row.get(0),
    )
}

/// The entry of `owner` for `name`.
fn entry(connection: &Connection, owner: i32, name: &str) -> Result<Option<(u32, FriendKind)>> {
    connection
        .query_row(
            "SELECT f.id, COALESCE(d.kind, 0)
             FROM character_friends f LEFT JOIN character_friend_details d ON d.friend_id = f.id
             WHERE f.character_id = ?1 AND f.friend_name = ?2",
            params![owner, name],
            |row| Ok((row.get(0)?, FriendKind::from_column(row.get(1)?))),
        )
        .optional()
}

/// Sets the entry of `owner` for `name`; an existing one keeps its note.
fn put(
    connection: &Connection,
    owner: i32,
    name: &str,
    kind: FriendKind,
    memo: &str,
) -> Result<()> {
    connection.execute(
        "INSERT INTO character_friends(character_id, friend_name) VALUES (?1, ?2)
         ON CONFLICT(character_id, friend_name) DO NOTHING",
        params![owner, name],
    )?;
    connection.execute(
        "INSERT INTO character_friend_details(friend_id, kind, memo)
         SELECT id, ?3, ?4 FROM character_friends WHERE character_id = ?1 AND friend_name = ?2
         ON CONFLICT(friend_id) DO UPDATE SET kind = excluded.kind",
        params![owner, name, kind as i32, memo],
    )?;
    Ok(())
}

fn end(connection: &Connection, owner: i32, id: u32) -> Result<Option<EndedFriend>> {
    let Some((name, kind)) = connection
        .query_row(
            "SELECT f.friend_name, COALESCE(d.kind, 0)
             FROM character_friends f LEFT JOIN character_friend_details d ON d.friend_id = f.id
             WHERE f.id = ?1 AND f.character_id = ?2",
            params![id, owner],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    FriendKind::from_column(row.get(1)?),
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let peer = take_peer_entry(connection, owner, &name)?.map(|(peer, id, _)| (peer, id));
    connection.execute("DELETE FROM character_friends WHERE id = ?1", [id])?;
    Ok(Some(EndedFriend {
        id: Some(id),
        name,
        kind,
        peer,
    }))
}

/// Deletes the entry the character called `name` has for `owner`.
fn take_peer_entry(
    connection: &Connection,
    owner: i32,
    name: &str,
) -> Result<Option<(Peer, u32, FriendKind)>> {
    if let (Some((me, _)), Some((peer, _))) = (
        character(connection, "id = ?1", owner)?,
        character(connection, "name = ?1 COLLATE NOCASE", name)?,
    ) && let Some((id, kind)) = entry(connection, peer.character, &me.name)?
    {
        connection.execute("DELETE FROM character_friends WHERE id = ?1", [id])?;
        return Ok(Some((peer, id, kind)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tera_protocol::packets::C_CREATE_USER;

    use super::*;

    const LIMITS: FriendLimits = FriendLimits {
        entries: 3,
        asks: 3,
    };

    /// Characters 1 to 4 on their own accounts, and 5 on the account of 1.
    fn store() -> Store {
        let db = Store::open(Path::new(":memory:")).unwrap();
        for (account, name) in [
            ("a", "Alice"),
            ("b", "Boris"),
            ("c", "Clara"),
            ("d", "Doris"),
            ("a", "Alt"),
        ] {
            let request = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(account, &request).unwrap());
        }
        db
    }

    fn kinds(db: &Store, owner: i32) -> Vec<(String, FriendKind)> {
        let friends = db.friends(owner).unwrap();
        friends.into_iter().map(|f| (f.name, f.kind)).collect()
    }

    fn peer(character: i32, name: &str) -> Peer {
        Peer {
            character,
            name: name.into(),
        }
    }

    #[test]
    fn a_request_needs_the_other_players_consent() {
        let mut db = store();
        assert_eq!(
            db.ask_friend(1, "boris", "Friend me?", &LIMITS, 0).unwrap(),
            AskFriend::Asked(peer(2, "Boris"))
        );
        assert_eq!(kinds(&db, 1), [("Boris".into(), FriendKind::Asked)]);
        assert_eq!(kinds(&db, 2), [("Alice".into(), FriendKind::WasAsked)]);
        assert_eq!((db.friend_count(1), db.friend_count(2)), (Ok(0), Ok(0)));
        // The asker cannot answer for the other, and a crossing request changes nothing.
        assert_eq!(db.accept_friend(1, "Boris").unwrap(), None);
        assert_eq!(
            db.ask_friend(2, "Alice", "", &LIMITS, 0).unwrap(),
            AskFriend::AlreadyListed
        );
        assert_eq!(
            db.accept_friend(2, "Alice").unwrap(),
            Some(peer(1, "Alice"))
        );
        assert_eq!(db.accept_friend(2, "Alice").unwrap(), None);
        assert_eq!(kinds(&db, 1), [("Boris".into(), FriendKind::Friends)]);
        assert_eq!((db.friend_count(1), db.friend_count(2)), (Ok(1), Ok(1)));

        // Notes belong to one side.
        let id = db.friends(1).unwrap()[0].id;
        assert!(db.set_friend_memo(1, id, "Healer").unwrap());
        assert!(!db.set_friend_memo(2, id, "No").unwrap());
        assert_eq!(db.friends(1).unwrap()[0].memo, "Healer");
        assert_eq!(db.friends(2).unwrap()[0].memo, "Friend me?");

        let ended = db.end_friend(1, id).unwrap().unwrap();
        assert_eq!(ended.kind, FriendKind::Friends);
        assert_eq!(ended.peer.unwrap().0, peer(1 + 1, "Boris"));
        assert!(kinds(&db, 1).is_empty() && kinds(&db, 2).is_empty());
        assert_eq!(db.end_friend(1, id).unwrap(), None);
    }

    #[test]
    fn requests_are_refused_and_limited() {
        let mut db = store();
        let ask =
            |db: &mut Store, from, name, day| db.ask_friend(from, name, "", &LIMITS, day).unwrap();
        assert_eq!(ask(&mut db, 1, "Nobody", 0), AskFriend::NoSuchPlayer);
        assert_eq!(ask(&mut db, 1, "Alice", 0), AskFriend::InvalidTarget);
        assert_eq!(ask(&mut db, 1, "Alt", 0), AskFriend::InvalidTarget);
        // Three requests to the same player per day.
        for _ in 0..3 {
            assert!(matches!(ask(&mut db, 1, "Boris", 0), AskFriend::Asked(_)));
            let id = db.friends(1).unwrap()[0].id;
            assert_eq!(
                db.end_friend(1, id).unwrap().unwrap().kind,
                FriendKind::Asked
            );
        }
        assert_eq!(ask(&mut db, 1, "Boris", 0), AskFriend::TooOften);
        assert!(matches!(ask(&mut db, 1, "Boris", 1), AskFriend::Asked(_)));
        // Requests fill the list on both sides.
        db.connection
            .execute_batch(
                "INSERT INTO character_friends(character_id, friend_name)
                 VALUES (1,'X'),(1,'Y'),(3,'X'),(3,'Y'),(3,'Z');",
            )
            .unwrap();
        assert_eq!(ask(&mut db, 1, "Doris", 0), AskFriend::ListFull);
        assert_eq!(ask(&mut db, 4, "Clara", 0), AskFriend::TheirListFull);
    }

    #[test]
    fn a_block_ends_requests_and_refuses_new_ones() {
        let mut db = store();
        db.ask_friend(1, "Boris", "", &LIMITS, 0).unwrap();
        let ended = db.block_user(2, "alice").unwrap().unwrap();
        assert_eq!(ended.kind, FriendKind::WasAsked);
        assert!(kinds(&db, 1).is_empty() && kinds(&db, 2).is_empty());
        assert_eq!(db.accept_friend(2, "Alice").unwrap(), None);
        assert_eq!(
            db.ask_friend(1, "Boris", "", &LIMITS, 0).unwrap(),
            AskFriend::BlockedByThem("Boris".into())
        );
        assert_eq!(
            db.ask_friend(2, "Alice", "", &LIMITS, 0).unwrap(),
            AskFriend::BlockedByYou("Alice".into())
        );
    }

    #[test]
    fn a_block_ends_a_friendship_only_the_other_side_has() {
        let mut db = store();
        let legacy = "INSERT INTO character_friends(character_id, friend_name) VALUES (1, 'Boris')";
        db.connection.execute(legacy, []).unwrap();
        assert!(db.friends(1).unwrap()[0].shown);
        let id = db.friends(1).unwrap()[0].id;
        let ended = db.block_user(2, "alice").unwrap().unwrap();
        assert_eq!((ended.id, ended.name.as_str()), (None, "Alice"));
        assert_eq!(ended.peer, Some((peer(1, "Alice"), id)));
        assert!(kinds(&db, 1).is_empty());
        // One saved next to an older block tells nothing about the friend.
        db.connection.execute(legacy, []).unwrap();
        assert!(!db.friends(1).unwrap()[0].shown);
    }

    #[test]
    fn an_introduction_is_shown_to_friends_but_not_to_whom_its_writer_blocks() {
        let mut db = store();
        for (owner, name) in [(1, "Boris"), (1, "Clara"), (1, "Doris")] {
            db.ask_friend(owner, name, "", &LIMITS, 0).unwrap();
        }
        assert!(db.shown_to(1).unwrap().is_empty());
        for friend in [2, 3] {
            db.accept_friend(friend, "Alice").unwrap().unwrap();
        }
        let entry = db.friends(2).unwrap()[0].id;
        let names = |db: &Store| {
            let shown = db.shown_to(1).unwrap().into_iter();
            Vec::from_iter(shown.map(|(name, _)| name))
        };
        assert_eq!(names(&db), ["Boris", "Clara"]);
        assert!(db.shown_to(1).unwrap().contains(&("Boris".into(), entry)));
        db.connection
            .execute(
                "INSERT INTO character_blocked_users(character_id, blocked_name)
                 VALUES (1, 'clara')",
                [],
            )
            .unwrap();
        assert_eq!(names(&db), ["Boris"]);
    }

    #[test]
    fn nobody_inherits_a_block_from_a_deleted_character() {
        let mut db = store();
        db.block_user(1, "Boris").unwrap();
        db.block_user(2, "Clara").unwrap();
        let block = db.blocked_users(2).unwrap()[0].id;
        db.set_block_memo(2, block, "sells rocks").unwrap();
        assert!(db.delete("b", 2).unwrap());
        assert!(db.blocked_users(1).unwrap().is_empty());
        let left: u32 = db
            .connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM character_blocked_users)
                      + (SELECT COUNT(*) FROM character_blocked_user_memos)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn friends_guild_mates_and_blocked_players_are_known() {
        let mut db = store();
        let known = |db: &Store| {
            let known = (0..7).filter(|&id| db.knows(1, id).unwrap());
            Vec::from_iter(known)
        };
        assert!(known(&db).is_empty());
        db.ask_friend(1, "Boris", "", &LIMITS, 0).unwrap();
        db.block_user(1, "clara").unwrap();
        db.connection
            .execute_batch(
                "INSERT INTO guilds(id, name, name_key, leader_id, founded)
                 VALUES (9, 'Mates', 'mates', 4, 0), (8, 'Others', 'others', 5, 0);
                 INSERT INTO guild_ranks(guild_id, id, name) VALUES (9, 1, 'M'), (8, 1, 'M');
                 INSERT INTO guild_members(character_id, guild_id, rank_id)
                 VALUES (1, 9, 1), (4, 9, 1), (5, 8, 1);",
            )
            .unwrap();
        // A character in a guild knows itself through it.
        assert_eq!(known(&db), [1, 2, 3, 4]);
        // Nobody learns that they are blocked.
        assert!(!db.knows(3, 1).unwrap());
    }

    #[test]
    fn friends_saved_before_requests_existed_stay_friends() {
        let mut db = store();
        db.connection
            .execute(
                "INSERT INTO character_friends(character_id, friend_name) VALUES (1, 'Boris')",
                [],
            )
            .unwrap();
        assert_eq!(kinds(&db, 1), [("Boris".into(), FriendKind::Friends)]);
        assert_eq!(db.friend_count(1), Ok(1));
        // The other side joins without a question.
        assert_eq!(
            db.ask_friend(2, "Alice", "", &LIMITS, 0).unwrap(),
            AskFriend::Friends(peer(1, "Alice"))
        );
        assert_eq!(kinds(&db, 2), [("Alice".into(), FriendKind::Friends)]);
        // A deleted character leaves every list, so nobody inherits its friends.
        assert!(db.delete("b", 2).unwrap());
        assert!(kinds(&db, 1).is_empty());
    }
}
