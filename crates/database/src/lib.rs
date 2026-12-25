// SPDX-License-Identifier: AGPL-3.0-only
pub use coins::{CoinItem, CoinRules, Coins, Run, RunBar, RunStep, RunTerms};
pub use rest::Rest;
pub use rusqlite::{Error as StoreError, Result as StoreResult};
mod abnormalities;
mod achievements;
mod battlegrounds;
mod boards;
mod broker;
mod cards;
mod clock;
mod coins;
mod companions;
mod contacts;
mod crafting;
mod crests;
mod dungeon_returns;
mod enhancement;
mod ep;
mod friends;
mod gm;
mod guardian;
mod guilds;
mod inventory;
mod journal;
mod looks;
mod parcels;
mod polishing;
mod production;
mod proficiency;
mod quest_progress;
mod records;
mod requests;
mod rest;
mod rewards;
mod schema;
mod services;
mod settings;
mod skill_ends;
mod upgrade;
pub use abnormalities::SavedAbnormality;
pub use achievements::BagGrowth;
pub use battlegrounds::{BattlegroundReport, RatingChange};
pub use boards::BoardMessage;
pub use broker::{
    Collected, Listing, NewOffer, Offer, OfferLimits, OfferOutcome, PricedKind, Purchase, Sale,
    Withdrawal,
};
pub use cards::{CardChange, CardDeal, CardState};
pub use clock::{Clock, ClockStart, computer_time};
pub use companions::{
    AdoptOutcome, Adventure, Change, ChangeOutcome, Clothes, Companion, CompanionCare,
    DressOutcome, Homecoming, LookOutcome, Meal, MealOutcome, NewCompanion, Newborn,
    ReleaseOutcome, Remodel, RenameOutcome, SendOff, Spent, UndressOutcome, grown,
};
pub use contacts::Contact;
pub use crafting::{KnownRecipe, Lesson, Work, Worked};
pub use crests::Crests;
pub use dungeon_returns::Place;
pub use enhancement::{ClassSelection, EnhancementPreview, EnhancementResult, OpenLine};
pub use ep::{EpChange, EpCost, EpDay, EpState};
pub use friends::{AskFriend, EndedFriend, Friend, FriendKind, FriendLimits, Peer};
pub use guardian::{GuardianClaim, GuardianPaid, GuardianPoints, GuardianReward, GuardianRules};
pub use guilds::{
    AUTHORITY_QUESTS, AUTHORITY_WAR, Advert, Adverts, Application, Applied, Departure, FoundGuild,
    FoundGuilds, Guild, GuildAnswer, GuildEntry, GuildEvent, GuildGrowth, GuildLimits, GuildMember,
    GuildRank, GuildRefusal, GuildSearch, GuildSkillRefusal, GuildTag, Incentive, IncentiveRefusal,
    IncentiveRules, JoinMethod, NewGuild, PerkRefusal, PerkTerms, QuestBoard, QuestProgress,
    QuestRefusal, REWARD_STEPS, Recruiting, RunningQuest, War, WarAnswer, WarChange, WarDeed,
    WarLine, WarQuote, WarRefusal, WarSide, Wish, weekly_tokens,
};
pub use inventory::{
    BANK_TAB, BankAction, BankAnswer, BankEntry, BankMove, BankRefusal, Combined, Container,
    Crystal, Detached, DismantleInput, DismantleOutcome, DismantleOutput, Drawn, Dye, DyeOutcome,
    EndedItems, EtchOutcome, Etching, ExpandOutcome, ExpansionCost, Fitting, Fusing, Item,
    ItemCondition, ItemRework, ItemSlot, ItemState, ItemTraits, KeptItem, Landed, MoveItem,
    MoveOutcome, NewOptions, OpenedBox, OptionChange, OptionOutcome, PastItem, PastTrade,
    PocketOutcome, ReworkOutcome, SOCKETS, Tackle, TimedItem, TradeItem, TradeOffer, TradeOutcome,
    Yield,
};
pub use journal::{GivenUp, SavedQuest};
pub use looks::{BodyOutcome, NameOutcome, NewFace, NewLook, Voucher};
pub use parcels::{
    Attach, Attachment, Letter, MailLimits, MailPage, Mailbox, NewParcel, PARCEL_SLOTS, Parcel,
    ParcelItem, ParcelKind, ParcelStatus, SendParcel, TakeParcel, TakenParcel, TakenParcels,
};
pub use polishing::{OwnedPolishing, PolishingOutcome, PolishingPurchase, PolishingState};
pub use production::ProductionRules;
pub use proficiency::{GradeReset, Grades, TestCredit, TestProgress};
pub use quest_progress::{
    CharacterProgression, QuestEffects, QuestEvent, QuestItemChange, QuestItemMode, QuestRecovery,
    QuestRestore, QuestStart, QuestTransition, QuestTravel,
};
pub use records::{Board, Ranked, Season};
pub use requests::{
    PaidItems, ReputationPaid, ReputationPay, RequestCount, RequestPaid, RequestPeriod,
    RequestReport, RequestState,
};
pub use rewards::LoginRewards;
use rusqlite::{
    Connection, OptionalExtension, Result, functions::FunctionFlags, params, types::Value,
};
pub use schema::OpenError;
pub use services::{EvolveOutcome, Fare, ItemEvolution, SaleStack, SavedPosition, ShopPurchase};
pub use settings::SettingsOwner;
pub use skill_ends::SkillLesson;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tera_protocol::packets::{C_CREATE_USER, LobbyEntry, LobbySlot};
pub use upgrade::Upgraded;

pub struct Store {
    connection: Connection,
    selected_ids: HashSet<i32>,
    journal_version: std::sync::Arc<std::sync::atomic::AtomicU64>,
    clock: Clock,
    saved_copy: Option<std::path::PathBuf>,
    /// See `Store::recent_accounts`: when they were counted, for how many members, and how many.
    guild_sizes: std::cell::RefCell<HashMap<i32, (std::time::Instant, i64, i32)>>,
}

pub struct CharacterCard {
    pub id: i32,
    pub name: String,
    pub gender: i32,
    pub race: i32,
    pub class: i32,
    pub level: i32,
}

pub struct Selected {
    pub character: LobbyEntry,
    pub exp: i64,
    pub zone: i32,
    pub xyz: [f32; 3],
    pub heading: i16,
}

/// The slot of each colour in [`LobbyEntry::Dyes`]; the client looks at no other.
pub const DYE_SLOTS: [i32; 13] = [1, -1, -1, 3, 4, 5, -1, -1, -1, 11, 18, 14, 15];

pub const CHARACTER_LIMIT: i32 = 8;

/// Base and per-level HP and MP from the ClassBaseStats profiles (13 classes).
/// Maximum HP and MP from `assets/game/progression/class_levels.tsv`.
pub fn class_max_vitals(class: i32, level: i32) -> (i64, i32) {
    let level = level.clamp(1, tera_assets::max_level());
    tera_assets::class_vitals(class, level)
        .or_else(|| tera_assets::class_vitals(0, level))
        .unwrap_or((1, 1))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        schema::check(&db, path)?;
        let saved_copy = upgrade::set_aside(&mut db, path)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        // All tables or none, and the disk is waited for once.
        let tx = db.transaction()?;
        tx.execute_batch(schema::SCHEMA)?;
        tx.commit()?;
        // Any change to a quest journal table bumps the version, so callers holding a copy
        // of a journal know when to read it again without taking the store lock.
        let journal_version = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let version = journal_version.clone();
        db.update_hook(Some(
            move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                if matches!(table, "character_quests" | "quest_terminal_tasks") {
                    version.fetch_add(1, std::sync::atomic::Ordering::Release);
                }
            },
        ));
        let store = Self {
            connection: db,
            selected_ids: HashSet::new(),
            journal_version,
            clock: Clock::new(),
            saved_copy,
            guild_sizes: Default::default(),
        };
        store.limit_stacks(|_| u32::MAX)?;
        store.bind_on_pickup(|_| false)?;
        store.sort_into_pockets(|_| 0)?;
        store.roll_options(|_, _| Ok(None))?;
        store.limit_lifetimes(|_| None)?;
        store.grow_coins(|_| CoinRules::default())?;
        store.publish_clock()?;
        Ok(store)
    }

    /// Sets how many copies of an item one stack holds. Everything that adds items to a bag
    /// keeps to it; a new store has no limit. It is an SQL function of this connection, so that
    /// grants deep inside a transaction know it without being handed the item catalog.
    pub fn limit_stacks(&self, max_stack: impl Fn(u32) -> u32 + Send + 'static) -> Result<()> {
        self.connection.create_scalar_function(
            "max_stack",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| Ok(max_stack(context.get(0)?).clamp(1, i32::MAX as u32)),
        )
    }

    /// Sets which items are bound to whoever receives them. Everything that adds items to a bag
    /// keeps to it; a new store binds none. An SQL function like [`Self::limit_stacks`].
    pub fn bind_on_pickup(&self, binds: impl Fn(u32) -> bool + Send + 'static) -> Result<()> {
        self.connection.create_scalar_function(
            "binds_on_pickup",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| Ok(binds(context.get(0)?)),
        )
    }

    /// Sets which filter of a pocket wants an item, 0 for none. Everything that adds items to a bag
    /// keeps to it; in a new store no filter wants any. An SQL function like
    /// [`Self::limit_stacks`].
    pub fn sort_into_pockets(&self, filter: impl Fn(u32) -> u32 + Send + 'static) -> Result<()> {
        self.connection.create_scalar_function(
            "pocket_filter",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| Ok(filter(context.get(0)?)),
        )
    }

    /// Sets what a new item starts with, given its kind and whether a monster dropped it.
    /// Everything that makes an item asks once for it, in the transaction that makes it; a new
    /// store draws nothing. An SQL function like [`Self::limit_stacks`], which answers with both
    /// sets as text or the grade of an unidentified item as a number.
    pub fn roll_options(
        &self,
        roll: impl Fn(u32, bool) -> std::io::Result<Option<NewOptions>> + Send + 'static,
    ) -> Result<()> {
        let list = |lines: &[i32]| {
            let lines: Vec<_> = lines.iter().map(i32::to_string).collect();
            lines.join(",")
        };
        self.connection.create_scalar_function(
            "roll_options",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| {
                let made = roll(context.get(0)?, context.get(1)?)
                    .map_err(|error| rusqlite::Error::UserFunctionError(error.into()))?;
                Ok(match made {
                    None => Value::Null,
                    Some(NewOptions::Drawn([first, second])) => {
                        Value::Text(format!("{};{}", list(&first), list(&second)))
                    }
                    Some(NewOptions::Unidentified(grade)) => Value::Integer(grade.into()),
                })
            },
        )
    }

    /// The quest journal version: it changes whenever any journal row is written.
    pub fn journal_version(&self) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
        self.journal_version.clone()
    }

    /// Whether the account has room for one more character. Those that wait for their deletion
    /// take none.
    pub fn can_create(&self, account: &str) -> Result<bool> {
        self.connection.query_row(
            "SELECT count(*) < ?2 FROM characters WHERE account_name=?1
             AND id NOT IN (SELECT character_id FROM character_deletions)",
            params![account, CHARACTER_LIMIT],
            |r| r.get(0),
        )
    }

    pub fn name_available(&self, name: &str) -> Result<bool> {
        self.connection.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM characters WHERE name=?1)",
            [name],
            |r| r.get(0),
        )
    }

    pub fn character_name(&self, id: i32) -> Result<Option<String>> {
        self.connection
            .query_row("SELECT name FROM characters WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn character_named(&self, name: &str) -> Result<Option<i32>> {
        self.connection
            .query_row(
                "SELECT id FROM characters WHERE name=?1 COLLATE NOCASE",
                [name],
                |row| row.get(0),
            )
            .optional()
    }

    /// Whether `other` is a friend of `owner`, in its guild or blocked by it.
    pub fn knows(&self, owner: i32, other: i32) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM characters c JOIN character_friends f
                           ON f.friend_name = c.name AND f.character_id = ?1 WHERE c.id = ?2)
                 OR EXISTS(SELECT 1 FROM characters c JOIN character_blocked_users b
                           ON b.blocked_name = c.name AND b.character_id = ?1 WHERE c.id = ?2)
                 OR EXISTS(SELECT 1 FROM guild_members mine JOIN guild_members theirs
                           ON theirs.guild_id = mine.guild_id
                           WHERE mine.character_id = ?1 AND theirs.character_id = ?2)",
            [owner, other],
            |row| row.get(0),
        )
    }

    /// Who a character is, whether it is online or not.
    pub fn character_card(&self, id: i32) -> Result<Option<CharacterCard>> {
        self.connection
            .query_row(
                "SELECT id, name, gender, race, class, level FROM characters WHERE id=?1",
                [id],
                |row| {
                    Ok(CharacterCard {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        gender: row.get(2)?,
                        race: row.get(3)?,
                        class: row.get(4)?,
                        level: row.get(5)?,
                    })
                },
            )
            .optional()
    }

    pub fn create(&self, account: &str, c: &C_CREATE_USER) -> Result<bool> {
        Ok(self.create_with_id(account, c)?.is_some())
    }

    pub fn create_with_id(&self, account: &str, c: &C_CREATE_USER) -> Result<Option<i32>> {
        let creation = tera_assets::creation(c.Class);
        let level = creation.map_or(1, |creation| creation.level);
        let (hp, mp) = class_max_vitals(c.Class, level);
        let tx = self.connection.unchecked_transaction()?;
        let changed = tx.execute(
            "INSERT INTO characters (
                account_name, name, gender, race, class, details, shape, appearance, appearance2,
                hp, mp, lobby_slot, created_at_unix, last_logout_time
             )
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                    COALESCE(MAX(lobby_slot), 0) + 1, unixepoch(), unixepoch()
             FROM characters WHERE account_name = ?1
             HAVING COUNT(*) - (SELECT COUNT(*) FROM character_deletions
                                JOIN characters ON id=character_id WHERE account_name=?1) < ?12
             ON CONFLICT(name) DO NOTHING",
            params![
                account,
                c.Name,
                c.Gender,
                c.Race,
                c.Class,
                c.Details,
                c.Shape,
                c.Appearance,
                c.Appearance2,
                hp,
                mp,
                CHARACTER_LIMIT,
            ],
        )?;
        if changed != 1 {
            return Ok(None);
        }
        let id = tx.last_insert_rowid() as i32;
        if let Some(creation) = creation {
            let [x, y, z] = creation.xyz;
            tx.execute(
                "UPDATE characters SET level=?2, zone_id=?3, x=?4, y=?5, z=?6, heading=?7
                 WHERE id=?1",
                params![id, level, creation.zone, x, y, z, creation.heading],
            )?;
            for quest in tera_assets::quests_finished_at_creation(c.Class) {
                tx.execute(
                    "INSERT INTO character_quests (character_id, quest_id, step, completed)
                     VALUES (?1, ?2, 0, 1)",
                    params![id, quest],
                )?;
            }
        }
        tx.commit()?;
        Ok(Some(id))
    }

    /// Marks a character for deletion in `seconds`. `false`, with nothing changed, for one that
    /// [`Store::delete`] would refuse. One that waits already goes on waiting.
    pub fn delete_later(&mut self, account: &str, id: i32, seconds: i64) -> Result<bool> {
        if self.selected_ids.contains(&id) {
            return Ok(false);
        }
        self.connection.execute(
            "INSERT INTO character_deletions
             SELECT id,server_time(),server_time()+?3 FROM characters
             WHERE account_name=?1 AND id=?2
               AND NOT EXISTS (SELECT 1 FROM guilds WHERE leader_id=?2)
             ON CONFLICT(character_id) DO NOTHING",
            params![account, id, seconds],
        )?;
        Ok(self.deletion(id)?.is_some() && self.owns(account, id)?)
    }

    /// Takes a deletion back. `None` when the character does not wait for one, `false` when the
    /// account has no room for it any more.
    pub fn keep_character(&mut self, account: &str, id: i32) -> Result<Option<bool>> {
        let Some((_, ends)) = self.deletion(id)? else {
            return Ok(None);
        };
        if !self.owns(account, id)? || ends <= self.clock().now() {
            return Ok(None);
        }
        if !self.can_create(account)? {
            return Ok(Some(false));
        }
        self.connection.execute(
            "DELETE FROM character_deletions WHERE character_id=?1",
            [id],
        )?;
        Ok(Some(true))
    }

    fn owns(&self, account: &str, id: i32) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM characters WHERE account_name=?1 AND id=?2)",
            params![account, id],
            |row| row.get(0),
        )
    }

    /// When the deletion of a character was asked for and when it takes place, in Unix seconds.
    pub fn deletion(&self, id: i32) -> Result<Option<(i64, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT asked_at,ends_at FROM character_deletions WHERE character_id=?1",
            )?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
    }

    /// The characters of an account whose time is up.
    pub fn characters_to_delete(&self, account: &str) -> Result<Vec<i32>> {
        self.connection
            .prepare_cached(
                "SELECT id FROM characters JOIN character_deletions ON character_id=id
                 WHERE account_name=?1 AND ends_at<=server_time()",
            )?
            .query_map([account], |row| row.get(0))?
            .collect()
    }

    /// Whether offers of a character run at the trade broker, or money or items wait for it there.
    pub fn is_busy_at_broker(&self, id: i32) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM broker_offers WHERE seller=?1 AND NOT seller_settled)
                 OR EXISTS(SELECT 1 FROM broker_offers WHERE buyer=?1 AND NOT buyer_settled)",
            [id],
            |row| row.get(0),
        )
    }

    /// Deletes a character that is not in the world and does not lead a guild, with its items and
    /// all that is on them. A guild left with nobody but its leader ends.
    pub fn delete(&mut self, account: &str, id: i32) -> Result<bool> {
        if self.selected_ids.contains(&id) {
            return Ok(false);
        }
        let guild = self.guild_of(id)?;
        let tx = self.connection.transaction()?;
        // These lists hold names: a later character of the same name must not inherit them.
        for (table, column) in [
            ("character_friends", "friend_name"),
            ("character_blocked_users", "blocked_name"),
        ] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE character_id=?2 OR {column}=
                         (SELECT name FROM characters WHERE account_name=?1 AND id=?2)"
                ),
                params![account, id],
            )?;
        }
        if let Some(guild) = guild {
            let name = guilds::log::name(&tx, id)?;
            guilds::note(&tx, guild, GuildEvent::Left, 0, [&name, ""])?;
        }
        let deleted = tx.execute(
            "DELETE FROM characters WHERE account_name=?1 AND id=?2
               AND NOT EXISTS (SELECT 1 FROM guilds WHERE leader_id=?2)
               AND NOT EXISTS (SELECT 1 FROM companion_adventures
                   JOIN owned_companions ON id=companion_id WHERE character_id=?2)",
            params![account, id],
        )? == 1;
        if deleted {
            tx.execute("DELETE FROM inventory_items WHERE character_id=?1", [id])?;
            tx.execute(
                "DELETE FROM inventory_items
                 WHERE db_id IN (SELECT instance FROM ended_items WHERE owner=?1)",
                [id],
            )?;
            parcels::forget_character(&tx, id)?;
            broker::forget_character(&tx, id)?;
            inventory::trade::forget_character(&tx, id)?;
            if let Some(guild) = guild {
                guilds::settle(&tx, guild)?;
            }
            tx.commit()?;
        }
        Ok(deleted)
    }

    pub fn slots(&mut self, account: &str, positions: &[LobbySlot]) -> Result<()> {
        let tx = self.connection.transaction()?;
        for p in positions {
            tx.execute(
                "UPDATE characters SET lobby_slot=?3 WHERE account_name=?1 AND id=?2",
                params![account, p.CharacterId, p.Slot],
            )?;
        }
        tx.commit()
    }

    pub fn select(&mut self, account: &str, id: i32) -> Result<Option<Selected>> {
        if self.selected_ids.contains(&id) {
            return Ok(None);
        }
        let Some(character) = self.list(account)?.into_iter().find(|c| c.Id == id) else {
            return Ok(None);
        };
        let state = self.connection.query_row(
            "SELECT exp,zone_id,x,y,z,heading FROM characters WHERE id=?1",
            [id],
            |r| {
                Ok(Selected {
                    character,
                    exp: r.get(0)?,
                    zone: r.get(1)?,
                    xyz: [r.get(2)?, r.get(3)?, r.get(4)?],
                    heading: r.get(5)?,
                })
            },
        )?;
        self.selected_ids.insert(id);
        Ok(Some(state))
    }

    pub fn release(&mut self, id: i32) {
        self.selected_ids.remove(&id);
    }

    /// Stores where a character stands. The zone is always written with the coordinates,
    /// so a teleport into another zone can never pair the old zone with new coordinates.
    pub fn save_location(&self, id: i32, zone: i32, xyz: [f32; 3], heading: i16) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached(
                "UPDATE characters SET zone_id = ?2, x = ?3, y = ?4, z = ?5, heading = ?6
                 WHERE id = ?1",
            )?
            .execute(params![id, zone, xyz[0], xyz[1], xyz[2], heading])?
            == 1)
    }

    pub fn save_world_state(
        &self,
        id: i32,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
        hp: i64,
        mp: i32,
    ) -> Result<()> {
        self.connection
            .prepare_cached(
                "UPDATE characters SET zone_id = ?2, x = ?3, y = ?4, z = ?5, heading = ?6,
                                       hp = ?7, mp = ?8, last_logout_time = unixepoch()
                 WHERE id = ?1",
            )?
            .execute(params![id, zone, xyz[0], xyz[1], xyz[2], heading, hp, mp])?;
        Ok(())
    }

    pub fn list(&self, account: &str) -> Result<Vec<LobbyEntry>> {
        let mut stmt = self.connection.prepare(
            "SELECT c.id, name, gender, race, class, level, hp, mp, world_id, guard_id, section_id,
                    COALESCE(NULLIF(last_logout_time, 0), created_at_unix),
                    appearance, details, shape, appearance2, lobby_slot,
                    (SELECT COUNT(*) * 15 FROM character_quests q
                     WHERE q.character_id = c.id AND q.completed != 0),
                    COALESCE((SELECT g.name FROM guild_members m JOIN guilds g ON g.id = m.guild_id
                              WHERE m.character_id = c.id), '')
             FROM characters c WHERE account_name = ?1 ORDER BY lobby_slot, id",
        )?;
        let mut entries = stmt
            .query_map([account], |r| {
                let level = r.get(5)?;
                let app: Vec<u8> = r.get(12)?;
                let mut appearance = [0; 8];
                let n = app.len().min(8);
                appearance[..n].copy_from_slice(&app[..n]);
                let points = r.get(17)?;
                Ok(LobbyEntry {
                    Id: r.get(0)?,
                    Name: r.get(1)?,
                    Gender: r.get(2)?,
                    Race: r.get(3)?,
                    Class: r.get(4)?,
                    Level: level,
                    IsNew: level == 1,
                    Hp: r.get(6)?,
                    Mp: r.get(7)?,
                    WorldId: r.get(8)?,
                    GuardId: r.get(9)?,
                    SectionId: r.get(10)?,
                    LastLogout: r.get(11)?,
                    Appearance: appearance,
                    Details: r.get(13)?,
                    Shape: r.get(14)?,
                    Appearance2: r.get(15)?,
                    Slot: r.get(16)?,
                    AchievementPoints: points,
                    Laurel: if points > 0 { 0 } else { -1 },
                    Guild: r.get(18)?,
                    ..Default::default()
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let mut items = self.connection.prepare(
            "SELECT slot, item_id, enchant, COALESCE(colour, 0) FROM inventory_items
             LEFT JOIN item_dyes ON instance = db_id AND (ends_at IS NULL OR ends_at > server_time())
             WHERE character_id = ?1 AND container = 14 ORDER BY db_id",
        )?;
        for entry in &mut entries {
            let rest = self.rest(entry.Id)?;
            (entry.RestXp, entry.MaxRestXp) = (rest.points, rest.most);
            let mut rows = items.query([entry.Id])?;
            while let Some(row) = rows.next()? {
                let slot: i32 = row.get(0)?;
                let id: u32 = row.get(1)?;
                for (slots, bytes) in [
                    (
                        &[1, 6, 7, 3, 4, 5, -1, 8, 9, 11, 12, 13][..],
                        &mut entry.Equipment[..],
                    ),
                    (&[14, 15, 18, 16, 17, 21][..], &mut entry.Styles[..]),
                ] {
                    if let Some(i) = slots.iter().position(|&s| s == slot && s >= 0) {
                        bytes[i * 4..i * 4 + 4].copy_from_slice(&id.to_le_bytes());
                    }
                }
                if slot == 1 {
                    entry.WeaponEnchant = row.get(2)?;
                }
                let colour: u32 = row.get(3)?;
                if let Some(i) = DYE_SLOTS.iter().position(|&dyed| dyed == slot) {
                    entry.Dyes[i * 4..i * 4 + 4].copy_from_slice(&colour.to_le_bytes());
                } else if slot == 17 {
                    entry.CostumeDye = colour;
                }
            }
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_limit_name_and_account_ownership() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        for index in 0..CHARACTER_LIMIT {
            let req = C_CREATE_USER {
                Name: format!("Character{index}"),
                ..Default::default()
            };
            assert!(db.create("one", &req).unwrap());
            assert!(!db.create("two", &req).unwrap());
        }
        assert!(!db.can_create("one").unwrap());
        assert!(
            !db.create(
                "one",
                &C_CREATE_USER {
                    Name: "Extra".into(),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        let first = db.list("one").unwrap().remove(0);
        assert!(db.list("two").unwrap().is_empty());
        assert!(!db.delete("two", first.Id).unwrap());
        db.slots(
            "two",
            &[LobbySlot {
                CharacterId: first.Id,
                Slot: 55,
            }],
        )
        .unwrap();
        assert_eq!(db.list("one").unwrap()[0].Slot, 1);
        assert!(db.select("two", first.Id).unwrap().is_none());
        assert!(db.select("one", first.Id).unwrap().is_some());
        assert!(db.select("one", first.Id).unwrap().is_none());
        assert!(!db.delete("one", first.Id).unwrap());
        let location = [123.0, -220.0, 0.0];
        assert!(db.save_location(first.Id, 13, location, 75).unwrap());
        db.release(first.Id);
        let selected = db.select("one", first.Id).unwrap().unwrap();
        assert_eq!(
            (selected.zone, selected.xyz, selected.heading),
            (13, location, 75)
        );
        db.release(first.Id);
        assert!(db.delete("one", first.Id).unwrap());
        assert!(db.can_create("one").unwrap());
    }

    #[test]
    fn new_character_gets_full_class_vitals_and_idempotent_starter_gear() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        let berserker_id = db
            .create_with_id(
                "acc",
                &C_CREATE_USER {
                    Name: "Anothertest".into(),
                    Class: 3, // Berserker
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        let priest_id = db
            .create_with_id(
                "acc",
                &C_CREATE_USER {
                    Name: "Healer".into(),
                    Class: 6, // Priest
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();

        let before = db.list("acc").unwrap();
        assert_eq!((before[0].Hp, before[0].Mp), class_max_vitals(3, 1));
        assert_eq!((before[1].Hp, before[1].Mp), class_max_vitals(6, 1));

        db.ensure_starter_equipment(berserker_id, 3).unwrap();
        db.ensure_starter_items(berserker_id, 3).unwrap();
        // Second call is idempotent.
        db.ensure_starter_equipment(berserker_id, 3).unwrap();
        db.ensure_starter_items(berserker_id, 3).unwrap();

        let after = db.list("acc").unwrap();
        let eq = |index: usize| {
            u32::from_le_bytes(
                after[0].Equipment[index * 4..index * 4 + 4]
                    .try_into()
                    .unwrap(),
            )
        };
        // Weapon (slot 1 -> index 0), Body (slot 3 -> index 3), Gloves (slot 4 -> index 4), Boots (slot 5 -> index 5)
        assert_eq!((eq(0), eq(3), eq(4), eq(5)), (10004, 15001, 15002, 15003));
        assert_eq!(
            db.items(berserker_id, Container::Inventory).unwrap().len(),
            2
        );
        assert_eq!(
            db.items(berserker_id, Container::Equipment).unwrap().len(),
            4
        );
        assert_eq!(db.items(priest_id, Container::Equipment).unwrap().len(), 0);
        // What every character begins with is bound, also the potions of a Reaper.
        db.ensure_starter_items(priest_id, 8).unwrap();
        for owner in [berserker_id, priest_id] {
            let bag = db.items(owner, Container::Inventory).unwrap();
            assert!(bag.iter().all(crate::Item::is_from_starting_kit));
        }
        let kit = db.items(priest_id, Container::Inventory).unwrap();
        let kit: Vec<_> = kit
            .iter()
            .map(|item| (item.template, item.amount))
            .collect();
        assert_eq!(
            kit,
            [(6551, 20), (6561, 20), (362, 10), (391, 3), (200999, 5)]
        );
    }

    #[test]
    fn a_reaper_begins_at_level_fifty_with_the_earlier_story_behind_it() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        let create = |name: &str, class| {
            let request = C_CREATE_USER {
                Name: name.into(),
                Class: class,
                ..Default::default()
            };
            db.create_with_id("acc", &request).unwrap().unwrap()
        };
        let (reaper, warrior) = (create("Alice", 8), create("Bob", 0));
        let place = |id: i32| {
            db.connection
                .query_row(
                    "SELECT level, exp, zone_id, x, heading FROM characters WHERE id=?1",
                    [id],
                    |row| {
                        Ok((
                            row.get::<_, i32>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i32>(2)?,
                            row.get::<_, f32>(3)?,
                            row.get::<_, i32>(4)?,
                        ))
                    },
                )
                .unwrap()
        };
        assert_eq!(place(reaper), (50, 0, 7087, -48_077.0, -20_206));
        assert_eq!(place(warrior), (1, 0, 5, 16_260.0, 0));
        let list = db.list("acc").unwrap();
        assert_eq!((list[0].Hp, list[0].Mp), class_max_vitals(8, 50));

        let journal = db.quest_journal(reaper).unwrap();
        assert_eq!(journal.len(), 99);
        assert!(journal.iter().all(|row| row.completed && row.step == 0));
        assert!(!journal.iter().any(|row| row.id == 8701));
        assert!(db.quest_journal(warrior).unwrap().is_empty());
    }
}
