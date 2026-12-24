// SPDX-License-Identifier: AGPL-3.0-only
//! Guild requests: founding (contract 10), the guild window, invitations, members, ranks, the
//! announcement and disbanding. The database decides what a character may do; the frames for
//! everyone concerned leave while the store is still held, so they arrive in the order of the
//! changes.

mod adverts;
mod applications;
mod emblem;
mod frames;
mod growth;
mod incentive;
mod manage;
pub(crate) mod quests;
mod search;
pub(crate) mod skills;
pub(crate) mod wars;

use std::{io, sync::Arc};
use tokio::time::Instant;

use tera_database::{Departure, Guild, GuildLimits, GuildRefusal, NewGuild, Store};
use tera_datacenter::{GuildEffect, GuildRules, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    guild::{Answered, CONTRACT, NAME_UNITS, OFFLINE, ONLINE, Outcome, Proposal, member_update},
    handlers::party::ARBITER_YES,
    online::{Players, WorkEvent, find_player},
    persistence::{Database, with_database},
    session::ServerContext,
    social::system_message,
};

pub(crate) use emblem::remove_emblem;
use frames::CHANGED;
pub(crate) use growth::{busy, settle};

type Frames = Vec<Vec<u8>>;

/// The longest guild and rank names, in UTF-16 units.
const GUILD_NAME: usize = 36;
const RANK_NAME: usize = 15;
/// `C_REQUEST_GUILD_INFO@Kind`.
const WINDOW_WITHOUT_GUILD: i32 = 1;
const OWN_GUILD: i32 = 2;
const OTHER_GUILD: i32 = 3;
const MEMBERS: i32 = 5;
const QUESTS: i32 = 6;
/// The entries on a page of the log, and of that of the bank.
const LOG_PAGE: usize = 20;

/// The store and everyone online, while a request reads or changes a guild.
struct Hall<'a> {
    store: &'a mut Store,
    players: &'a Players,
    catalog: &'a RuntimeCatalog,
}

/// Runs `action` on a blocking thread that holds the store.
async fn in_hall<T: Send + 'static>(
    ctx: &ServerContext,
    action: impl FnOnce(&mut Hall<'_>) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    enter_hall(
        ctx.db.clone(),
        ctx.players.clone(),
        Arc::clone(&ctx.catalog),
        action,
    )
    .await
}

async fn enter_hall<T: Send + 'static>(
    db: Database,
    players: Players,
    catalog: Arc<RuntimeCatalog>,
    action: impl FnOnce(&mut Hall<'_>) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    with_database(db, move |store| {
        action(&mut Hall {
            store,
            players: &players,
            catalog: &catalog,
        })
    })
    .await
}

/// Requests and answers of contract 10, and the window of contract 84; `None` for other packets.
pub async fn contract(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Frames>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type == incentive::CONTRACT {
                let window = in_hall(ctx, move |hall| hall.open_incentive(player));
                return window.await.map(Some);
            }
            if request.Type != CONTRACT {
                return Ok(None);
            }
            propose(ctx, player, request.Data).await.map(Some)
        }
        opcode::C_REPLY_THROUGH_ARBITER_CONTRACT => {
            let reply = C_REPLY_THROUGH_ARBITER_CONTRACT::decode(packet)?;
            if reply.Type != CONTRACT {
                return Ok(None);
            }
            let accept = reply.Answer == ARBITER_YES;
            in_hall(ctx, move |hall| hall.answer(reply.Id, player, accept)).await?;
            Ok(Some(Vec::new()))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type == incentive::CONTRACT {
                return incentive::closed(player, request.Id).map(Some);
            }
            if request.Type != CONTRACT {
                return Ok(None);
            }
            ctx.players.lock().cancel_founding(player)?;
            Ok(Some(Vec::new()))
        }
        _ => Ok(None),
    }
}

/// Asks the founder's party whether to found the guild: everyone who may be in a guild now. A
/// founder without the level or the money gets no answer, because the client checks both
/// before it asks.
async fn propose(ctx: &ServerContext, founder: i32, data: Vec<u8>) -> io::Result<Frames> {
    if ctx.players.lock().guilds.tag(founder).is_some() {
        return system_message("SMT_GC_SYSMSG_ALREADY_IN_GUILD", &[]);
    }
    let party: Vec<i32> = ctx
        .parties
        .lock()
        .members(founder)
        .iter()
        .map(|member| member.id)
        .filter(|&member| member != founder)
        .collect();
    if party.is_empty() {
        return system_message("SMT_GUILD_CREATE_PARTY", &[]);
    }
    let Some([name, leader_rank, member_rank]) = founding_names(&data) else {
        return Ok(Vec::new());
    };
    if let Some(refusal) = name_refusal(&name) {
        return system_message(refusal, &[]);
    }
    in_hall(ctx, move |hall| {
        let Some((level, cost)) = hall.rules().founding else {
            return Ok(Vec::new());
        };
        let money = hall.store.money(founder).map_err(io::Error::other)?;
        let founder_name = hall
            .players
            .lock()
            .players
            .get(&founder)
            .filter(|player| player.level >= level && money >= cost)
            .map(|player| player.name.clone());
        let Some(founder_name) = founder_name else {
            return Ok(Vec::new());
        };
        if let Some(until) = hall.wait(founder)? {
            return founding_refusal(GuildRefusal::TooSoon(until), &name, "");
        }
        let taken = hall.store.guild_named(&name).map_err(io::Error::other)?;
        if taken.is_some() {
            return founding_refusal(GuildRefusal::NameTaken, &name, "");
        }
        let (members, mut frames) = hall.possible_founders(&party)?;
        if members.is_empty() {
            return Ok(frames);
        }
        let proposal = Proposal {
            founder,
            founder_name,
            name,
            leader_rank,
            member_rank,
        };
        let asked = hall
            .players
            .lock()
            .propose_guild(proposal, &members, Instant::now())?;
        if asked {
            frames.extend(system_message("SMT_GUILD_MAKE_MESSAGE_SEND_TO_PARTY", &[])?);
        }
        Ok(frames)
    })
    .await
}

/// The guild name and the names of its two first ranks in the data of contract 10. The ranks
/// need two different names.
fn founding_names(data: &[u8]) -> Option<[String; 3]> {
    let (units, []) = data.as_chunks::<2>() else {
        return None;
    };
    if units.len() != NAME_UNITS.iter().sum::<usize>() {
        return None;
    }
    let mut rest = units;
    let mut field = |length: usize| {
        let (field, others) = rest.split_at(length);
        rest = others;
        let text: Vec<u16> = field
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16(&text).ok()
    };
    let [guild, leader, member] = NAME_UNITS;
    let guild = field(guild)?;
    let (leader, member) = (field(leader)?, field(member)?);
    let (leader, member) = (leader.trim(), member.trim());
    (fits(&guild, GUILD_NAME) && rank_name(leader) && rank_name(member) && leader != member)
        .then(|| [guild, leader.into(), member.into()])
}

/// Why nobody may found a guild called `name`. The client's own messages name spaces and
/// special letters. Letters of several scripts are refused too, because names could look the
/// same (an emulator choice).
fn name_refusal(name: &str) -> Option<&'static str> {
    if name.contains(char::is_whitespace) {
        Some("SMT_GUILD_NAME_WHITESPACE")
    } else if !super::text::is_plain_name(name) {
        Some("SMT_GUILD_NAME_SPECIAL_LETTER")
    } else {
        None
    }
}

fn fits(text: &str, most: usize) -> bool {
    (1..=most).contains(&text.encode_utf16().count())
}

/// Letters that are not seen or that turn the direction of a text around, and line breaks. In a text
/// of one player they could hide a word or make it look like another.
fn hidden(letter: char) -> bool {
    super::text::is_invisible(letter) || matches!(letter, '\u{2028}' | '\u{2029}')
}

/// Whether a rank can have this name; clients draw it as markup.
fn rank_name(name: &str) -> bool {
    fits(name, RANK_NAME) && !name.contains(|c: char| c.is_control() || "<>&".contains(c))
}

/// The character enters the world after its login, and its guild hears of it. Returns what
/// the player sees of its guild and open invitations.
pub async fn login(ctx: &ServerContext, player: i32) -> io::Result<Frames> {
    in_hall(ctx, move |hall| {
        let guild = hall.players.lock().guilds.enter(player);
        let mut own = Vec::new();
        let invitations = hall.invitations(player)?;
        if invitations != 0 {
            own.push(frames::invitation_count(invitations)?);
        }
        let Some(guild) = guild else {
            return Ok(own);
        };
        let Some(mut guild) = hall.guild(guild)? else {
            return Ok(own);
        };
        // The server stopped between the experience and the level it brought.
        if hall.rules().level(guild.exp) > guild.level {
            hall.grow(guild.id)?;
            guild = hall.guild(guild.id)?.unwrap_or(guild);
        }
        own.push(hall.info(&guild, player, CHANGED)?);
        own.push(hall.application_count(guild.id, player)?);
        if hall.has_quests(guild.id, player)? {
            own.push(hall.board(&guild, player)?);
        }
        own.extend(hall.war_news(guild.id)?);
        if !guild.announcement.is_empty() {
            own.push(
                S_GUILD_ANNOUNCE {
                    Text: guild.announcement.clone(),
                }
                .encode()?,
            );
        }
        if let Some(member) = guild.member(player) {
            let mut news = vec![member_update(member, ONLINE)?];
            news.extend(system_message(
                "SMT_GUILD_MEMBER_LOGON_NO_MESSAGE",
                &[("UserName", &member.name)],
            )?);
            hall.tell_guild(guild.id, &news, Some(player));
        }
        Ok(own)
    })
    .await
}

/// The character `player` has a new name, which its guild reads at once.
pub(crate) async fn renamed(ctx: &ServerContext, player: i32) -> io::Result<()> {
    in_hall(ctx, move |hall| {
        if let Some(guild) = hall.own_guild(player)?
            && let Some(member) = guild.member(player)
        {
            hall.tell_guild(guild.id, &[member_update(member, ONLINE)?], None);
        }
        Ok(())
    })
    .await
}

/// A deleted character is out of `guild`, the guild it was in until then, and waits for none of
/// `applied` any more.
pub(crate) fn after_deletion(
    store: &mut Store,
    players: &Players,
    catalog: &RuntimeCatalog,
    guild: Option<&Guild>,
    applied: &[i32],
    character: i32,
) -> io::Result<()> {
    let hall = Hall {
        store,
        players,
        catalog,
    };
    hall.tell_applications(applied)?;
    let Some(guild) = guild else {
        return Ok(());
    };
    let departure = Departure {
        guild: guild.id,
        name: guild.name.clone(),
        disbanded: hall.guild(guild.id)?.is_none(),
        members: guild
            .members
            .iter()
            .map(|member| member.id)
            .filter(|&member| member != character)
            .collect(),
    };
    let name = guild
        .member(character)
        .map_or("", |member| member.name.as_str());
    let news = system_message("SMT_GUILD_LOG_LEAVE", &[("UserName", name)])?;
    hall.tell_guild(guild.id, &news, None);
    hall.after_departure(&departure)
}

/// Requests of the guild window. Answers for the player itself are returned; everything
/// about a change goes through the mailboxes.
pub async fn dispatch(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Frames> {
    match code {
        opcode::C_REQUEST_GUILD_LIST | opcode::C_REQUEST_GUILD_LIST_PAGE => {
            search::dispatch(ctx, player, code, packet).await
        }
        opcode::C_REQUEST_GUILD_INFO => {
            let request = C_REQUEST_GUILD_INFO::decode(packet)?;
            in_hall(ctx, move |hall| {
                hall.window(player, request.GuildId, request.Kind)
            })
            .await
        }
        opcode::C_REQUEST_GUILD_INCENTIVE => {
            let request = C_REQUEST_GUILD_INCENTIVE::decode(packet)?;
            in_hall(ctx, move |hall| hall.share_funds(player, &request)).await
        }
        opcode::C_GET_GUILD_HISTORY => {
            let page = C_GET_GUILD_HISTORY::decode(packet)?.Page;
            in_hall(ctx, move |hall| hall.log(player, page)).await
        }
        opcode::C_GET_GUILD_WARE_HISTORY => {
            let page = C_GET_GUILD_WARE_HISTORY::decode(packet)?.Page;
            in_hall(ctx, move |hall| hall.bank_log(player, page)).await
        }
        opcode::C_REQUEST_START_GUILD_QUEST
        | opcode::C_REQUEST_CANCEL_GUILD_QUEST
        | opcode::C_REQUEST_FINISH_GUILD_QUEST
        | opcode::C_GET_GUILD_QUEST_WEEKLY_REWARD
        | opcode::C_SHOW_GUILD_QUEST_LIST => quests::dispatch(ctx, player, code, packet).await,
        opcode::C_OPEN_GUILD_WAR_WINDOW
        | opcode::C_VIEW_GUILD_WAR
        | opcode::C_CHECK_TO_DECLARE_GUILD_WAR
        | opcode::C_DECLARE_GUILD_WAR
        | opcode::C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR
        | opcode::C_OPPOSITE_DECLARE_GUILD_WAR
        | opcode::C_WITHDRAW_GUILD_WAR
        | opcode::C_REQUEST_GUILD_WAR_PENALTY_INFO
        | opcode::C_GIVE_UP_GUILD_WAR => wars::dispatch(ctx, player, code, packet).await,
        opcode::C_REQUEST_GUILD_PERK_LIST => {
            in_hall(ctx, move |hall| {
                let guild = hall.own_guild(player)?;
                guild
                    .map(|guild| frames::perks(&guild, hall.rules()))
                    .into_iter()
                    .collect()
            })
            .await
        }
        opcode::C_REQUEST_LEARN_GUILD_PERK => {
            let wanted = C_REQUEST_LEARN_GUILD_PERK::decode(packet)?.Perks;
            in_hall(ctx, move |hall| hall.learn(player, &wanted)).await
        }
        opcode::C_INVITE_USER_TO_GUILD => {
            let request = C_INVITE_USER_TO_GUILD::decode(packet)?;
            in_hall(ctx, move |hall| {
                hall.invite(player, request.PlayerId, request.Name.trim())
            })
            .await
        }
        opcode::C_REQUEST_INVITE_GUILD_LIST => {
            in_hall(ctx, move |hall| hall.invitation_page(player, 1)).await
        }
        opcode::C_REQUEST_INVITE_GUILD_LIST_PAGE => {
            let page = C_REQUEST_INVITE_GUILD_LIST_PAGE::decode(packet)?.Page;
            in_hall(ctx, move |hall| hall.invitation_page(player, page)).await
        }
        opcode::C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD => {
            let request = C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD::decode(packet)?;
            in_hall(ctx, move |hall| {
                hall.join(player, request.GuildId, request.Name.trim())
            })
            .await
        }
        opcode::C_SET_GUILD_JOIN_CONDITION => {
            let request = C_SET_GUILD_JOIN_CONDITION::decode(packet)?;
            in_hall(ctx, move |hall| hall.recruit(player, request)).await
        }
        opcode::C_REQUEST_SET_GUILD_WANTED_WRITING => {
            let request = C_REQUEST_SET_GUILD_WANTED_WRITING::decode(packet)?;
            in_hall(ctx, move |hall| hall.advertise(player, request)).await
        }
        opcode::C_REQUEST_GUILD_WANTED_WRITING_LIST => {
            in_hall(ctx, move |hall| hall.adverts(player, 1)).await
        }
        opcode::C_REQUEST_GUILD_WANTED_WRITING_LIST_PAGE => {
            let page = C_REQUEST_GUILD_WANTED_WRITING_LIST_PAGE::decode(packet)?.Page;
            in_hall(ctx, move |hall| hall.adverts(player, page)).await
        }
        opcode::C_UPDATE_GUILD_LOGO => {
            emblem::upload(ctx, player, C_UPDATE_GUILD_LOGO::decode(packet)?.Data).await
        }
        opcode::C_REQUEST_IMAGE_DATA => {
            emblem::picture(ctx, player, C_REQUEST_IMAGE_DATA::decode(packet)?.Name).await
        }
        opcode::C_APPLY_GUILD => {
            let request = C_APPLY_GUILD::decode(packet)?;
            in_hall(ctx, move |hall| {
                hall.apply(player, request.Name.trim(), &request.Message)
            })
            .await
        }
        opcode::C_GUILD_APPLY_LIST => in_hall(ctx, move |hall| hall.applicants(player, 1)).await,
        opcode::C_GUILD_APPLY_LIST_PAGE => {
            let page = C_GUILD_APPLY_LIST_PAGE::decode(packet)?.Page;
            in_hall(ctx, move |hall| hall.applicants(player, page)).await
        }
        opcode::C_ACCEPT_GUILD_APPLY => {
            let request = C_ACCEPT_GUILD_APPLY::decode(packet)?;
            in_hall(ctx, move |hall| {
                hall.decide(player, request.PlayerId, request.Accept)
            })
            .await
        }
        opcode::C_REJECT_INVITE_USER_TO_GUILD => {
            let guild = C_REJECT_INVITE_USER_TO_GUILD::decode(packet)?.GuildId;
            in_hall(ctx, move |hall| {
                hall.store
                    .decline_guild(player, guild)
                    .map_err(io::Error::other)?;
                Ok(vec![frames::invitation_count(hall.invitations(player)?)?])
            })
            .await
        }
        _ => {
            let packet = packet.to_vec();
            in_hall(ctx, move |hall| hall.manage(player, code, &packet)).await?;
            Ok(Vec::new())
        }
    }
}

impl Hall<'_> {
    /// The time in Unix seconds, by the clock of the store.
    fn now(&self) -> i64 {
        self.store.clock().now()
    }

    fn rules(&self) -> &GuildRules {
        &self.catalog.guild_rules
    }

    fn guild(&self, id: i32) -> io::Result<Option<Guild>> {
        self.store.guild(id).map_err(io::Error::other)
    }

    fn own_guild(&self, player: i32) -> io::Result<Option<Guild>> {
        match self.store.guild_of(player).map_err(io::Error::other)? {
            Some(guild) => self.guild(guild),
            None => Ok(None),
        }
    }

    fn invitations(&self, player: i32) -> io::Result<usize> {
        let guilds = self.store.guild_invitations(player, self.now());
        Ok(guilds.map_err(io::Error::other)?.len())
    }

    /// The guilds `character` waits for. They have one applicant less once it is in a guild.
    fn applied(&self, character: i32) -> io::Result<Vec<i32>> {
        let guilds = self.store.applied_guilds(character);
        guilds.map_err(io::Error::other)
    }

    /// When `character` may be in a guild again, if it left one too recently.
    fn wait(&self, character: i32) -> io::Result<Option<i64>> {
        self.store
            .guild_wait(character, limits().rejoin_seconds, self.now())
            .map_err(io::Error::other)
    }

    /// Who of a founder's `party` can found a guild with it, and what the founder reads about
    /// the others.
    fn possible_founders(&self, party: &[i32]) -> io::Result<(Vec<i32>, Frames)> {
        let (mut free, mut frames, mut taken) = (Vec::new(), Vec::new(), false);
        for &member in party {
            let name = {
                let online = self.players.lock();
                if online.guilds.tag(member).is_some() {
                    taken = true;
                    continue;
                }
                match online.players.get(&member) {
                    Some(player) => player.name.clone(),
                    None => continue,
                }
            };
            match self.wait(member)? {
                Some(until) => frames.extend(founding_refusal(
                    GuildRefusal::OtherTooSoon(until),
                    "",
                    &name,
                )?),
                None => free.push(member),
            }
        }
        if free.is_empty() && taken {
            frames.extend(system_message("SMT_GC_MSGBOX_CREATERESULT_4", &[])?);
        }
        Ok((free, frames))
    }

    fn info(&self, guild: &Guild, viewer: i32, kind: i32) -> io::Result<Vec<u8>> {
        let limit = self.account_limit(&guild.perks);
        let online = self.players.lock();
        frames::info(guild, self.rules(), &online.guilds, limit, viewer, kind)
    }

    /// The accounts a guild takes in that learned `perks`.
    fn account_limit(&self, perks: &[i32]) -> u32 {
        let more = self.catalog.guild_effect(GuildEffect::Accounts, perks);
        limits().accounts + more
    }

    /// How many may join `guild`.
    fn limits(&self, guild: i32) -> io::Result<GuildLimits> {
        let perks = self.store.guild_perks(guild).map_err(io::Error::other)?;
        Ok(GuildLimits {
            accounts: self.account_limit(&perks),
            ..limits()
        })
    }

    fn members(&self, guild: &Guild, open: bool) -> io::Result<Frames> {
        let now = self.now();
        frames::members(guild, self.rules(), &self.players.lock().guilds, now, open)
    }

    fn tell(&self, player: i32, frames: &[Vec<u8>]) {
        self.players.lock().guilds.tell(player, frames);
    }

    fn tell_guild(&self, guild: i32, frames: &[Vec<u8>], except: Option<i32>) {
        self.players.lock().guilds.tell_guild(guild, frames, except);
    }

    fn name(&self, character: i32) -> io::Result<String> {
        let name = self.store.character_name(character);
        Ok(name.map_err(io::Error::other)?.unwrap_or_default())
    }

    /// Shows a character's stored guild and rank over it.
    fn show_name(&self, player: i32) -> io::Result<()> {
        let tag = self.store.guild_tag(player).map_err(io::Error::other)?;
        self.players.lock().set_guild(player, tag)
    }

    fn window(&self, player: i32, guild: i32, kind: i32) -> io::Result<Frames> {
        let Some(guild) = self.guild(guild)? else {
            let mut frames = vec![S_EMPTY_GUILD_WINDOW {}.encode()?];
            if kind != WINDOW_WITHOUT_GUILD {
                frames.extend(system_message("SMT_GUILD_NOT_EXIST", &[])?);
            }
            return Ok(frames);
        };
        match (kind, guild.member(player).is_some()) {
            (OWN_GUILD, true) | (OTHER_GUILD, false) => Ok(vec![self.info(&guild, player, kind)?]),
            (MEMBERS, true) => self.members(&guild, true),
            (QUESTS, true) => Ok(vec![self.board(&guild, player)?]),
            _ => Ok(Vec::new()),
        }
    }

    /// Answers proposal `id`. The first yes founds the guild, later ones join it.
    fn answer(&mut self, id: i32, member: i32, accept: bool) -> io::Result<()> {
        let (founder, names, outcome) = {
            let mut online = self.players.lock();
            let Some(Answered { proposal, outcome }) =
                online.answer_founding(id, member, accept, Instant::now())?
            else {
                return Ok(());
            };
            let names = [
                proposal.name.clone(),
                proposal.leader_rank.clone(),
                proposal.member_rank.clone(),
            ];
            (proposal.founder, names, outcome)
        };
        match (accept, outcome) {
            (true, Outcome::Open) => self.found(id, founder, member, &names)?,
            (true, Outcome::Founded(guild)) => {
                let applied = self.applied(member)?;
                let limits = self.limits(guild)?;
                let joined = self
                    .store
                    .join_guild(member, guild, false, limits, self.now())
                    .map_err(io::Error::other)?;
                if joined.is_ok() {
                    self.joined(guild, member, &self.arrival(member)?, &applied)?;
                }
            }
            (true, Outcome::Failed) => {}
            (false, _) => {
                let news = system_message(
                    "SMT_GC_MSGBOX_APPLYRESULT_2",
                    &[
                        ("Name1", &self.name(member)?),
                        ("Name2", &self.name(founder)?),
                    ],
                )?;
                let mut online = self.players.lock();
                online.guilds.tell(founder, &news);
                online.guilds.tell(member, &news);
            }
        }
        self.players.lock().finish_founding(id)
    }

    fn found(
        &mut self,
        id: i32,
        founder: i32,
        member: i32,
        [name, leader_rank, member_rank]: &[String; 3],
    ) -> io::Result<()> {
        let Some((min_level, cost)) = self.rules().founding else {
            return Ok(());
        };
        let new = NewGuild {
            name,
            leader_rank,
            member_rank,
            min_level,
            cost,
            rejoin_seconds: limits().rejoin_seconds,
        };
        let mut applied = self.applied(founder)?;
        applied.extend(self.applied(member)?);
        let founded = self
            .store
            .found_guild(founder, member, &new, self.now())
            .map_err(io::Error::other)?;
        let guild = match founded {
            Ok(guild) => guild,
            Err(refusal) => {
                self.players
                    .lock()
                    .set_founding_outcome(id, Outcome::Failed);
                let other = self.name(member)?;
                self.tell(founder, &founding_refusal(refusal, name, &other)?);
                return Ok(());
            }
        };
        self.players
            .lock()
            .set_founding_outcome(id, Outcome::Founded(guild));
        self.tell_applications(&applied)?;
        let Some(guild) = self.guild(guild)? else {
            return Ok(());
        };
        for (own, other) in [(founder, member), (member, founder)] {
            self.show_name(own)?;
            let result = S_CREATE_GUILD_RESULT {
                Guild: guild.name.clone(),
                Member: guild
                    .member(other)
                    .map_or_else(String::new, |other| other.name.clone()),
                Founded: true,
            };
            // Invitations of other guilds ended with the founding.
            self.tell(
                own,
                &[
                    result.encode()?,
                    self.info(&guild, own, CHANGED)?,
                    frames::invitation_count(0)?,
                ],
            );
        }
        if let Some(player) = self.players.lock().players.get(&founder) {
            let _ = player.work_mailbox.try_send(WorkEvent::RefreshInventory);
        }
        Ok(())
    }

    /// Whom an invitation names, by ID or name, or the message about nobody. Players who are
    /// offline can be invited as long as their advert is shown.
    fn invitee(&self, target: i32, name: &str) -> io::Result<Result<(i32, String), &'static str>> {
        let online = if target == 0 {
            find_player(self.players, name)
        } else {
            self.players.lock().players.get(&target).cloned()
        };
        if let Some(player) = online {
            return Ok(Ok((player.id, player.name)));
        }
        let (id, missing) = if target == 0 {
            let known = self.store.character_named(name).map_err(io::Error::other)?;
            (known, "SMT_INVITE_GUILD_FAIL_MSG")
        } else {
            let gone = "SMT_INVITE_GUILD_FAIL_BECAUSE_NOT_EXIST_WANTEDWRITING";
            (Some(target), gone)
        };
        let Some(id) = id else {
            return Ok(Err(missing));
        };
        let advert = self.store.has_advert(id, self.now());
        if !advert.map_err(io::Error::other)? {
            return Ok(Err(missing));
        }
        Ok(Ok((id, self.name(id)?)))
    }

    fn invite(&mut self, inviter: i32, target: i32, name: &str) -> io::Result<Frames> {
        let guild = self.store.guild_of(inviter).map_err(io::Error::other)?;
        if guild.is_none() {
            return system_message("SMT_INVITE_GUILD_FAIL_MSG", &[]);
        }
        if !self.store.may_invite(inviter).map_err(io::Error::other)? {
            return refusal_message(GuildRefusal::NoAuthority);
        }
        let (target, target_name) = match self.invitee(target, name)? {
            Ok(found) => found,
            Err(refusal) => return system_message(refusal, &[]),
        };
        let blocked = self
            .store
            .blocks(target, &self.name(inviter)?)
            .map_err(io::Error::other)?;
        if blocked {
            return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
        }
        let user = [("userName", target_name.as_str())];
        let invited = self
            .store
            .invite_to_guild(inviter, target, self.now())
            .map_err(io::Error::other)?;
        let guild = match invited {
            Ok(guild) => guild,
            Err(GuildRefusal::OtherInGuild) => {
                return system_message("SMT_GUILD_CANNOT_INVITE_BECAUSE_ALREADY_GUILD_JOIN", &user);
            }
            Err(refusal) => return refusal_message(refusal),
        };
        let mut news = vec![frames::invitation_count(self.invitations(target)?)?];
        news.extend(system_message(
            "SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITEE",
            &[("guildName", &guild)],
        )?);
        self.tell(target, &news);
        system_message("SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITOR", &user)
    }

    fn invitation_page(&self, player: i32, page: i32) -> io::Result<Frames> {
        let ids = self.store.guild_invitations(player, self.now());
        let guilds = ids
            .map_err(io::Error::other)?
            .into_iter()
            .filter_map(|id| self.guild(id).transpose())
            .collect::<io::Result<Vec<_>>>()?;
        Ok(vec![frames::invitations(&guilds, page)?])
    }

    /// The guild of the player called `name`.
    fn guild_of_named(&self, name: &str) -> io::Result<Option<i32>> {
        let player = self.store.character_named(name).map_err(io::Error::other)?;
        match player {
            Some(player) => self.store.guild_of(player).map_err(io::Error::other),
            None => Ok(None),
        }
    }

    /// An invited player joins the guild; anybody else is asked about an application to it.
    fn join(&mut self, player: i32, guild: i32, name: &str) -> io::Result<Frames> {
        let guild = if guild == 0 {
            let named = self.store.guild_named(name).map_err(io::Error::other)?;
            match named {
                Some(guild) => guild,
                None => match self.guild_of_named(name)? {
                    Some(guild) => guild,
                    None => {
                        return system_message(
                            "SMT_CONTRACT_GUILD_JOIN_FAIL_MISS_USERNAME",
                            &[("UserName", name)],
                        );
                    }
                },
            }
        } else {
            guild
        };
        let applied = self.applied(player)?;
        let limits = self.limits(guild)?;
        let joined = self
            .store
            .join_guild(player, guild, true, limits, self.now())
            .map_err(io::Error::other)?;
        match joined {
            Ok(()) => {}
            Err(GuildRefusal::NotInvited) => return self.question(player, guild),
            Err(refusal) => return refusal_message(refusal),
        }
        self.joined(guild, player, &self.arrival(player)?, &applied)?;
        Ok(Vec::new())
    }

    /// A page of what happened in the guild of `player`, the newest first.
    fn log(&self, player: i32, page: i32) -> io::Result<Frames> {
        let Some(guild) = self.store.guild_of(player).map_err(io::Error::other)? else {
            return Ok(Vec::new());
        };
        let log = self.store.guild_log(guild, page, LOG_PAGE);
        let (entries, page, pages) = log.map_err(io::Error::other)?;
        let entries = entries.into_iter().map(|entry| GuildHistoryEntry {
            Text: frames::log_text(&entry),
            Name: entry.by,
            At: entry.at,
            Kind: entry.event as i32,
        });
        let list = S_GUILD_HISTORY {
            Entries: entries.collect(),
            Page: page as i32,
            Pages: pages as i32,
        };
        Ok(vec![list.encode()?])
    }

    /// A page of what members stored in the guild bank and took out of it.
    fn bank_log(&self, player: i32, page: i32) -> io::Result<Frames> {
        let Some(guild) = self.store.guild_of(player).map_err(io::Error::other)? else {
            return Ok(Vec::new());
        };
        let log = self.store.guild_bank_log(guild, page, LOG_PAGE);
        let (entries, page, pages) = log.map_err(io::Error::other)?;
        let entries = entries.into_iter().map(|entry| GuildWareEntry {
            Name: entry.who,
            Id: entry.id,
            At: entry.at,
            Action: entry.action,
            ItemId: entry.item,
            Amount: entry.amount,
            Money: entry.money,
            ..Default::default()
        });
        let list = S_GUILD_WARE_HISTORY {
            Entries: entries.collect(),
            Page: page as i32,
            Pages: pages as i32,
        };
        Ok(vec![list.encode()?])
    }

    /// What everybody reads when `player` joined by itself.
    fn arrival(&self, player: i32) -> io::Result<Frames> {
        system_message(
            "SMT_GC_MSGBOX_APPLYLIST_1",
            &[("Name", &self.name(player)?)],
        )
    }

    /// Tells the guild and its new member of each other, both with `message`, and the guilds the
    /// player had `applied` to that it does not wait any more.
    fn joined(
        &self,
        guild: i32,
        player: i32,
        message: &[Vec<u8>],
        applied: &[i32],
    ) -> io::Result<()> {
        self.show_name(player)?;
        self.tell_applications(applied)?;
        let Some(guild) = self.guild(guild)? else {
            return Ok(());
        };
        let Some(member) = guild.member(player) else {
            return Ok(());
        };
        let online = self.players.lock().guilds.is_online(player);
        let status = if online { ONLINE } else { OFFLINE };
        let mut news = vec![frames::added(member, status)?];
        news.extend(message.to_vec());
        self.tell_guild(guild.id, &news, Some(player));
        let mut own = vec![
            self.info(&guild, player, CHANGED)?,
            frames::invitation_count(0)?,
        ];
        own.extend(message.to_vec());
        own.push(self.application_count(guild.id, player)?);
        self.tell(player, &own);
        Ok(())
    }
}

fn limits() -> GuildLimits {
    let rules = tera_assets::guild_joining();
    GuildLimits {
        accounts: rules.accounts,
        characters: rules.characters,
        rejoin_seconds: i64::from(rules.rejoin_hours) * 3_600,
    }
}

/// What a founder reads when the guild called `guild` was not founded with `other`.
fn founding_refusal(refusal: GuildRefusal, guild: &str, other: &str) -> io::Result<Frames> {
    match refusal {
        GuildRefusal::NameTaken => system_message(
            "SMT_GUILD_CANT_MAKE_GUILD_ALREADY_NAME",
            &[("GuildName", guild)],
        ),
        GuildRefusal::NotEnoughMoney => system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]),
        GuildRefusal::TooSoon(until) => system_message(
            "SMT_CANNOT_GUILD_CREATE_COOLTIME",
            &[("dateTime", &until.to_string())],
        ),
        GuildRefusal::OtherTooSoon(until) => system_message(
            "SMT_CANNOT_GUILD_CREATE_JOIN_COOLTIME",
            &[("USERNAME", other), ("dateTime", &until.to_string())],
        ),
        _ => refusal_message(refusal),
    }
}

/// What a player reads when inviting or joining was refused; nothing where the client already
/// prevents it.
fn refusal_message(refusal: GuildRefusal) -> io::Result<Frames> {
    let name = match refusal {
        GuildRefusal::InGuild => "SMT_GC_SYSMSG_ALREADY_IN_GUILD",
        GuildRefusal::NoSuchGuild => "SMT_GUILD_NOT_EXIST",
        GuildRefusal::NotInvited | GuildRefusal::NotTakenIn => "SMT_GUILD_CANNOT_APPLY",
        GuildRefusal::AlreadyInvited => "SMT_INVITE_GUILD_FAIL_BECAUSE_ALREADY",
        GuildRefusal::NoAuthority => "SMT_INVITE_GUILD_FAIL_HAVENOT_POWER",
        GuildRefusal::Full => "SMT_INVITE_GUILD_FAIL_BECAUSE_LIMIT",
        GuildRefusal::TooSoon(until) => {
            return system_message(
                "SMT_CANNOT_GUILD_JOIN_COOLTIME",
                &[("dateTime", &until.to_string())],
            );
        }
        GuildRefusal::OtherInGuild
        | GuildRefusal::NameTaken
        | GuildRefusal::NotEnoughMoney
        | GuildRefusal::OtherTooSoon(_)
        | GuildRefusal::NotAllowed => return Ok(Vec::new()),
    };
    system_message(name, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str, leader: &str, member: &str) -> Vec<u8> {
        let mut data = Vec::new();
        for (text, units) in [(name, 37), (leader, 16), (member, 16)] {
            let mut field: Vec<u16> = text.encode_utf16().collect();
            field.resize(units, 0);
            data.extend(field.into_iter().flat_map(u16::to_le_bytes));
        }
        data
    }

    #[test]
    fn founding_data_holds_three_fixed_names() {
        let sent = data("Wolves", "Master", "Recruit");
        assert_eq!(sent.len(), 138);
        assert_eq!(
            founding_names(&sent),
            Some(["Wolves", "Master", "Recruit"].map(String::from))
        );
        // Exactly this size, and two ranks that can be told apart.
        assert_eq!(founding_names(&sent[..137]), None);
        assert_eq!(founding_names(&sent[..136]), None);
        assert_eq!(founding_names(&[sent.as_slice(), &[0, 0]].concat()), None);
        assert_eq!(
            founding_names(&data("Wolves", " Master ", "Recruit")),
            founding_names(&sent)
        );
        assert_eq!(founding_names(&data("Wolves", " ", "Recruit")), None);
        assert_eq!(founding_names(&data("Wolves", "Same", "Same ")), None);
        assert_eq!(founding_names(&data("", "Master", "Recruit")), None);
        assert_eq!(founding_names(&data(&"x".repeat(37), "a", "b")), None);
        assert_eq!(founding_names(&data("Wolves", "<b>", "Recruit")), None);
    }

    #[test]
    fn guild_names_are_letters_and_digits() {
        assert_eq!(name_refusal("Wölfe7"), None);
        assert_eq!(name_refusal("Two Words"), Some("SMT_GUILD_NAME_WHITESPACE"));
        assert_eq!(name_refusal("<b>"), Some("SMT_GUILD_NAME_SPECIAL_LETTER"));
        // One script per name: the second letter is a Cyrillic o.
        assert_eq!(
            name_refusal("W\u{43e}lves"),
            Some("SMT_GUILD_NAME_SPECIAL_LETTER")
        );
        assert_eq!(name_refusal("Волки7"), None);
        assert_eq!(name_refusal("狼のギルド"), None);
    }
}
