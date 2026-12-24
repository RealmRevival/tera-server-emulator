// SPDX-License-Identifier: AGPL-3.0-only
//! What happened in a guild, for the first tab of its window. An entry belongs to the transaction
//! of its deed, and names stay as they were at that time.

use rusqlite::{Connection, Result, params};

use crate::Store;

/// The entries a guild keeps (an emulator choice).
const KEPT: i64 = 1_000;

/// The kinds of entries, with the numbers of the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildEvent {
    Founded = 1,
    Joined = 11,
    Left = 12,
    Banished = 13,
    RankAdded = 21,
    RankRemoved = 22,
    NewLeader = 31,
    RankGiven = 32,
    Announcement = 43,
    Recruiting = 44,
    Incentive = 45,
    WarSurrendered = 56,
    WarDeclared = 58,
    WarWithdrawn = 59,
}

impl GuildEvent {
    const ALL: [Self; 14] = [
        Self::Founded,
        Self::Joined,
        Self::Left,
        Self::Banished,
        Self::RankAdded,
        Self::RankRemoved,
        Self::NewLeader,
        Self::RankGiven,
        Self::Announcement,
        Self::Recruiting,
        Self::Incentive,
        Self::WarSurrendered,
        Self::WarDeclared,
        Self::WarWithdrawn,
    ];

    fn from_id(id: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|event| *event as i32 == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildEntry {
    pub at: i64,
    pub event: GuildEvent,
    /// Who did it, if somebody did.
    pub by: String,
    /// Whom or what it is about, and what became of it.
    pub about: [String; 2],
}

/// The name of a character; empty for nobody.
pub(crate) fn name(db: &Connection, character: i32) -> Result<String> {
    db.query_row(
        "SELECT COALESCE((SELECT name FROM characters WHERE id = ?1), '')",
        [character],
        |row| row.get(0),
    )
}

/// The name of a rank of `guild`.
pub(super) fn rank(db: &Connection, guild: i32, rank: i32) -> Result<String> {
    db.query_row(
        "SELECT COALESCE((SELECT name FROM guild_ranks WHERE guild_id = ?1 AND id = ?2), '')",
        [guild, rank],
        |row| row.get(0),
    )
}

/// Notes what `by` (0 for nobody) did.
pub(crate) fn note(
    db: &Connection,
    guild: i32,
    event: GuildEvent,
    by: i32,
    about: [&str; 2],
) -> Result<()> {
    db.execute(
        "INSERT INTO guild_log (guild_id, at, kind, who, first, second)
         VALUES (?1, server_time(), ?2, ?3, ?4, ?5)",
        params![guild, event as i32, name(db, by)?, about[0], about[1]],
    )?;
    db.execute(
        "DELETE FROM guild_log WHERE guild_id = ?1 AND id <=
             (SELECT id FROM guild_log WHERE guild_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        params![guild, KEPT],
    )?;
    Ok(())
}

impl Store {
    /// A page of the log of a guild, the newest entry first, its number and that of all pages.
    pub fn guild_log(
        &self,
        guild: i32,
        page: i32,
        per_page: usize,
    ) -> Result<(Vec<GuildEntry>, usize, usize)> {
        let entries: usize = self.connection.query_row(
            "SELECT COUNT(*) FROM guild_log WHERE guild_id = ?1",
            [guild],
            |row| row.get(0),
        )?;
        let pages = entries.div_ceil(per_page).max(1);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages);
        let mut query = self.connection.prepare_cached(
            "SELECT at, kind, who, first, second FROM guild_log
             WHERE guild_id = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = query.query(params![guild, per_page, (page - 1) * per_page])?;
        let mut shown = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(event) = GuildEvent::from_id(row.get(1)?) {
                shown.push(GuildEntry {
                    at: row.get(0)?,
                    event,
                    by: row.get(2)?,
                    about: [row.get(3)?, row.get(4)?],
                });
            }
        }
        Ok((shown, page, pages))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{LIMITS, NOW, founded, store};
    use super::*;
    use crate::GuildRank;

    fn entries(db: &Store, guild: i32) -> Vec<(GuildEvent, String)> {
        let (entries, ..) = db.guild_log(guild, 1, 50).unwrap();
        let line = |one: GuildEntry| format!("{}:{}:{}", one.by, one.about[0], one.about[1]);
        let mut lines: Vec<_> = entries
            .into_iter()
            .map(|one| (one.event, line(one)))
            .collect();
        lines.reverse();
        lines
    }

    #[test]
    fn every_deed_leaves_its_line_and_a_refused_one_none() {
        use GuildEvent::*;
        let mut db = store();
        let guild = founded(&mut db);
        db.join_guild(3, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        assert!(db.add_guild_rank(3, "Scout").unwrap().is_err());
        let (_, scout) = db.add_guild_rank(1, "Scout").unwrap().unwrap();
        db.set_guild_member_rank(1, 3, scout.id).unwrap().unwrap();
        let hunter = GuildRank {
            name: "Hunter".into(),
            ..scout
        };
        db.edit_guild_rank(1, &hunter).unwrap().unwrap();
        db.set_guild_announcement(1, "Hi").unwrap().unwrap();
        assert!(db.set_guild_announcement(3, "Ho").unwrap().is_err());
        db.set_recruiting(1, &crate::Recruiting::default(), NOW)
            .unwrap()
            .unwrap();
        db.remove_guild_rank(1, hunter.id).unwrap().unwrap();
        db.banish_guild_member(1, 3, NOW).unwrap().unwrap();
        db.change_guild_leader(1, "Hero2").unwrap().unwrap();
        db.join_guild(4, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        db.leave_guild(1, NOW).unwrap().unwrap();
        let expected = [
            (Founded, "Hero1::"),
            (Joined, ":Hero2:"),
            (Joined, ":Hero3:"),
            (RankAdded, ":Scout:"),
            (RankGiven, "Hero1:Hero3:Scout"),
            (Announcement, "Hero1:Hero1:"),
            (Recruiting, "Hero1:Hero1:"),
            (RankRemoved, "Hero1:Hunter:"),
            (Banished, ":Hero3:"),
            (NewLeader, "Hero1:Hero2:"),
            (Joined, ":Hero4:"),
            (Left, ":Hero1:"),
        ];
        let expected = expected.map(|(event, line)| (event, line.to_owned()));
        assert_eq!(entries(&db, guild), expected);
    }

    #[test]
    fn pages_begin_with_the_newest_entry_and_the_oldest_ones_go() {
        let mut db = store();
        let guild = founded(&mut db);
        let tx = db.connection.transaction().unwrap();
        for number in 0..KEPT + 5 {
            let number = number.to_string();
            note(&tx, guild, GuildEvent::Announcement, 1, [&number, ""]).unwrap();
        }
        tx.commit().unwrap();
        let first = |page| {
            let (entries, page, pages) = db.guild_log(guild, page, 20).unwrap();
            (entries[0].about[0].clone(), entries.len(), page, pages)
        };
        assert_eq!(first(1), ("1004".into(), 20, 1, 50));
        assert_eq!(first(2), ("984".into(), 20, 2, 50));
        assert_eq!(first(i32::MAX), ("24".into(), 20, 50, 50));
        assert_eq!(first(-1).2, 1);
        assert_eq!(db.guild_log(99, 1, 20).unwrap(), (Vec::new(), 1, 1));
        db.disband_guild(1).unwrap().unwrap();
        assert_eq!(db.guild_log(guild, 1, 20).unwrap().0, []);
    }
}
