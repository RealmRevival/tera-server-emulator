// SPDX-License-Identifier: AGPL-3.0-only
//! The instance matching window: its dungeons with who may not enter them
//! (`S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST`), requests to go to some (`C_MATCH_ADD`), their
//! withdrawal (`C_MATCH_DEL`) and "Enter now" (`C_ENTER_DUNGEON`). A full party whose roles fit
//! is on its way at once; lone players and smaller parties wait for others. Waiting and the run
//! of a party belong to the party directory (`state/party/queue.rs`, `matched.rs`).

pub(crate) mod battlegrounds;

use std::io;

use tera_assets::effects::AbnormalityEffectType;
use tera_database::RunBar;
use tera_datacenter::{Composition, MatchRole, MatchedDungeon, RoleCounts};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::party::CopyKind;
use crate::{
    battlegrounds::BATTLEGROUND, dungeons, online::Player, party::Content,
    persistence::with_database, session::ServerContext, social::system_message, world::Visit,
};

/// `MatchRequest@Type` of dungeons; [`crate::battlegrounds::BATTLEGROUND`] is the other one.
const DUNGEON: i32 = 0;
/// `MatchListDungeon@Status` when a member may not enter.
const SOMEBODY_BARRED: i32 = 4;

type Frames = io::Result<Vec<Vec<u8>>>;

pub async fn dispatch(ctx: &ServerContext, visit: &mut Visit, code: u16, packet: &[u8]) -> Frames {
    match code {
        opcode::C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST => list(ctx, visit).await,
        opcode::C_MATCH_ADD => {
            let asked = C_MATCH_ADD::decode(packet)?;
            let mut contents = asked.Contents.iter();
            if !asked.Contents.is_empty() && contents.all(|it| it.Type == BATTLEGROUND) {
                battlegrounds::request(ctx, visit, asked).await
            } else {
                request(ctx, visit, asked).await
            }
        }
        opcode::C_MATCH_DEL => {
            let asked = C_MATCH_DEL::decode(packet)?;
            if asked.Contents.iter().any(|it| it.Type == BATTLEGROUND) {
                battlegrounds::withdraw(ctx, visit, &asked)
            } else {
                withdraw(ctx, visit, asked)
            }
        }
        opcode::C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST => battlegrounds::list(ctx, visit).await,
        opcode::C_ENTER_BATTLE_FIELD => battlegrounds::enter(ctx, visit).await,
        opcode::C_BATTLE_FIELD_BOARD_REQUEST => battlegrounds::board(visit),
        opcode::C_BATTLE_FIELD_REWARD => battlegrounds::leave(ctx, visit).await,
        opcode::C_REPLY_INTER_PARTY_MAKE => {
            let answer = C_REPLY_INTER_PARTY_MAKE::decode(packet)?;
            let me = visit.character().Id;
            let mut parties = ctx.parties.lock();
            parties.answer_join(me, answer.Question, answer.Accept)?;
            Ok(Vec::new())
        }
        opcode::C_ENTER_DUNGEON => enter(ctx, visit, C_ENTER_DUNGEON::decode(packet)?.Id).await,
        opcode::C_REQUEST_DUNGEON_WORK_LIST
        | opcode::C_DUNGEON_WORK_ENTER
        | opcode::C_DUNGEON_WORK_LEAVE => super::ace::dispatch(ctx, visit, code, packet).await,
        _ => Ok(Vec::new()),
    }
}

/// Somebody who wants to go to a dungeon, with what decides whether it may.
struct Candidate {
    player: Player,
    item_level: f32,
    /// Entries of today by continent.
    entries: Vec<(i32, u32)>,
    /// The dungeons whose run it cannot begin or go on with.
    run_bars: Vec<(i32, RunBar)>,
    /// Its story still holds it on the map it is on.
    confined: bool,
}

/// Why a candidate may not enter a dungeon.
enum Bar {
    TooLow(i32),
    TooHigh(i32),
    ItemLevel(f32),
    Run(RunBar),
}

impl Candidate {
    /// Entries left in `dungeon` today, `None` without a limit.
    fn entries_left(&self, dungeon: i32) -> Option<u32> {
        let limit = tera_assets::dungeon_rule(dungeon).map_or(0, |rule| rule.daily_limit);
        let used = self.entries.iter().find(|(known, _)| *known == dungeon);
        (limit > 0).then(|| limit.saturating_sub(used.map_or(0, |(_, used)| *used)))
    }

    fn run_bar(&self, dungeon: i32) -> Option<RunBar> {
        let barred = self.run_bars.iter().find(|(known, _)| *known == dungeon);
        barred.map(|(_, bar)| *bar)
    }

    fn bar(&self, dungeon: &MatchedDungeon) -> Option<Bar> {
        let level = self.player.level;
        if level < dungeon.min_level {
            Some(Bar::TooLow(dungeon.min_level))
        } else if level > dungeon.max_level {
            Some(Bar::TooHigh(dungeon.max_level))
        } else if self.item_level < dungeon.min_item_level {
            Some(Bar::ItemLevel(dungeon.min_item_level))
        } else {
            self.run_bar(dungeon.id).map(Bar::Run)
        }
    }

    /// Whether it left a matched party too early a short while ago.
    fn is_dropout(&self) -> bool {
        let label = tera_assets::constant("dropout_abnormality") as u32;
        let until = self.player.abnormalities.get(&label);
        until.is_some_and(|&until| until > tokio::time::Instant::now())
    }

    /// Whether its situation allows it to go anywhere: not held on the map its story begins on,
    /// alive, on its own feet, in no duel and not in a dungeon.
    fn is_free(&self) -> bool {
        let player = &self.player;
        !self.confined
            && player.hp > 0
            && !player.off_ground()
            && player.duel.is_none()
            && tera_assets::dungeon_place(player.zone).is_none()
    }
}

impl Bar {
    fn message(&self) -> Frames {
        match self {
            Self::TooLow(level) => system_message(
                "SMT_ENTER_FAILED_REASON_LEVEL_OVER",
                &[("level", &level.to_string())],
            ),
            Self::TooHigh(level) => system_message(
                "SMT_ENTER_FAILED_REASON_LEVEL_UNDER",
                &[("level", &level.to_string())],
            ),
            Self::ItemLevel(level) => system_message(
                "SMT_ENTER_FAILED_REASON_ITEMLEVEL_OVER",
                &[("itemLevel", &level.to_string())],
            ),
            Self::Run(RunBar::NoEntries) => {
                system_message("SMT_CANT_ENTER_DUNGEON_COUNT_LIMIT", &[])
            }
            Self::Run(RunBar::LacksCoins) => Ok(vec![S_PLAYER_LACK_OF_ACTPOINT {}.encode()?]),
        }
    }
}

/// The player and the members of its party, the leader first, as far as they are in the world,
/// with what keeps them from a new run in `dungeons`.
async fn candidates(
    ctx: &ServerContext,
    visit: &Visit,
    dungeons: impl Iterator<Item = i32>,
) -> io::Result<Vec<Candidate>> {
    let me = visit.character().Id;
    let mut members: Vec<i32> = ctx
        .parties
        .lock()
        .members(me)
        .iter()
        .map(|m| m.id)
        .collect();
    if members.is_empty() {
        members.push(me);
    }
    let players: Vec<Player> = {
        let online = ctx.players.lock();
        let players = members.iter().filter_map(|id| online.players.get(id));
        players.cloned().collect()
    };
    let places = dungeons.map(|dungeon| (dungeon, 0)).collect();
    weigh(ctx, players, places).await
}

/// What decides whether `players` may enter the dungeons of `places`: each with its copy, and
/// whether they go back into their run there.
async fn weigh(
    ctx: &ServerContext,
    players: Vec<Player>,
    places: Vec<(i32, u64)>,
) -> io::Result<Vec<Candidate>> {
    let (catalog, clock) = (ctx.catalog.clone(), ctx.clock.clone());
    let day = dungeons::today(&clock);
    with_database(ctx.db.clone(), move |store| {
        players
            .into_iter()
            .map(|player| {
                let equipped = store.items(player.id, tera_database::Container::Equipment)?;
                let now = tokio::time::Instant::now();
                let free = player.abnormalities.iter().any(|(&id, &until)| {
                    let effect = AbnormalityEffectType::FreeDungeonEntry;
                    until > now && catalog.abnormality_has_effect(id, effect)
                });
                let mut run_bars = Vec::new();
                for &(dungeon, copy) in &places {
                    if let Some(terms) = dungeons::terms(&catalog, &clock, (dungeon, copy), free)
                        && let Some(bar) = store.run_bar(player.id, &terms)?
                    {
                        run_bars.push((dungeon, bar));
                    }
                }
                let who = (player.id, player.class, player.zone);
                Ok(Candidate {
                    confined: crate::handlers::travel::is_confined(store, who)?,
                    run_bars,
                    item_level: crate::stats::item_level(&catalog, &equipped),
                    entries: store.dungeon_entries(player.id, day)?,
                    player,
                })
            })
            .collect::<tera_database::StoreResult<_>>()
            .map_err(io::Error::other)
    })
    .await
}

/// The dungeons whose levels fit the player, with the members of its party who may not enter.
async fn list(ctx: &ServerContext, visit: &Visit) -> Frames {
    let me = visit.character();
    let fits =
        |dungeon: &&MatchedDungeon| (dungeon.min_level..=dungeon.max_level).contains(&me.Level);
    let offered = || ctx.catalog.offered_dungeons().filter(fits);
    let candidates = candidates(ctx, visit, offered().map(|dungeon| dungeon.id)).await?;
    let mine = candidates.iter().find(|known| known.player.id == me.Id);
    if mine.is_some_and(Candidate::is_dropout) {
        return system_message("SMT_CANT_DUNGEONMATCHING_PENALTY_BUFF", &[]);
    }
    let dungeons = offered()
        .map(|dungeon| {
            let barred: Vec<_> = candidates
                .iter()
                .filter(|candidate| candidate.bar(dungeon).is_some())
                .map(|candidate| MatchListMember {
                    Name: candidate.player.name.clone(),
                })
                .collect();
            let limit = tera_assets::dungeon_rule(dungeon.id).map_or(0, |rule| rule.daily_limit);
            let left = mine.and_then(|mine| mine.entries_left(dungeon.id));
            MatchListDungeon {
                Id: dungeon.id,
                Status: if barred.is_empty() {
                    -1
                } else {
                    SOMEBODY_BARRED
                },
                Barred: barred,
                Coins: dungeon.coins,
                EntriesDay: limit as i32,
                EntriesLeftDay: left.unwrap_or(0) as i32,
                ..Default::default()
            }
        })
        .collect();
    Ok(vec![
        S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST {
            Dungeons: dungeons,
            ..Default::default()
        }
        .encode()?,
    ])
}

fn entrance(dungeon: i32) -> Option<([f32; 3], i16)> {
    tera_assets::dungeon_place(dungeon)?.start
}

/// Asks for a dungeon, for the player or for the party it leads.
async fn request(ctx: &ServerContext, visit: &Visit, request: C_MATCH_ADD) -> Frames {
    let refuse = |name| system_message(name, &[]);
    if request
        .Contents
        .iter()
        .any(|content| content.Type != DUNGEON)
    {
        return refuse("SMT_BATTLEFIELDMATCHING_SERVERDOWN");
    }
    if request.Additional {
        return recruit(ctx, visit, &request.Contents);
    }
    let me = visit.character().Id;
    let party = ctx.parties.lock().members(me).len();
    let wanted = request.Contents.iter().map(|content| content.Id);
    let candidates = candidates(ctx, visit, wanted).await?;
    if party > 0
        && candidates
            .first()
            .is_none_or(|leader| leader.player.id != me)
    {
        return refuse("SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER");
    }
    if ctx.parties.lock().raid_size(me).is_some() {
        return refuse("SMT_CANT_DUNGEONMATCHING_RAID");
    }
    if ctx.parties.lock().misses_somebody(me) {
        return refuse("SMT_CANT_REQUEST_PARTYWAITING_OFFLINE");
    }
    // Somebody may be loading a map.
    let absent = candidates.len() < party.max(1);
    if absent || ctx.parties.lock().is_away(me) {
        return refuse("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION");
    }
    let unable = |candidate: &&Candidate| candidate.is_dropout() || !candidate.is_free();
    if let Some(busy) = candidates.iter().find(unable) {
        return if busy.player.id == me {
            refuse(if busy.is_dropout() {
                "SMT_CANT_DUNGEONMATCHING_PENALTY_BUFF"
            } else {
                "SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION"
            })
        } else {
            let name = busy.player.name.as_str();
            system_message("SMT_DUNGEONMATCHING_CANT_REQUEST4", &[("UserName", name)])
        };
    }
    let Some(roles) = roles(ctx, &candidates, &request.Members) else {
        return refuse("SMT_CANT_DUNGEONMATCHING_INVALID_ROLE");
    };
    let wants_lead = request.Contents.iter().any(|content| content.WantsLead);
    let mut wanted: Vec<Content> = Vec::new();
    for content in request.Contents {
        let content = Content {
            dungeon: content.Id,
            free_roles: content.FreeRoles != 0,
        };
        if !wanted.contains(&content) {
            wanted.push(content);
        }
    }
    let players = |candidates: Vec<Candidate>, roles| {
        let players = candidates.into_iter().map(|candidate| candidate.player);
        players.zip(roles).collect::<Vec<_>>()
    };
    let mut waits = Vec::new();
    for content in wanted {
        match judge(ctx, &candidates, &roles, content)? {
            Verdict::Ready(seats) => {
                let members = players(candidates, roles);
                return if ctx.parties.lock().start_run(members, content, seats)? {
                    Ok(Vec::new())
                } else {
                    refuse("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION")
                };
            }
            Verdict::Waits => waits.push(content),
            Verdict::Refused(reason) => return Ok(reason),
        }
    }
    let mut parties = ctx.parties.lock();
    if waits.is_empty()
        || waits
            .iter()
            .any(|wish| parties.waits_for(me).contains(wish))
    {
        return refuse("SMT_DUNGEONMATCHING_ALREADYREQUEST");
    }
    let needed = |content| needed(ctx, content);
    if parties.enqueue(players(candidates, roles), waits, wants_lead, needed)? {
        Ok(Vec::new())
    } else {
        refuse("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION")
    }
}

/// The full party for `content`.
fn needed(ctx: &ServerContext, content: Content) -> Option<Composition> {
    let rules = &ctx.catalog.dungeon_matching;
    let dungeon = rules.dungeon(content.dungeon)?;
    rules.composition(dungeon, content.free_roles).copied()
}

/// The leader of a matched party looks for more members for its dungeon.
fn recruit(ctx: &ServerContext, visit: &Visit, contents: &[MatchRequest]) -> Frames {
    let refusal = match contents {
        [wanted] => {
            let me = visit.character().Id;
            let mut parties = ctx.parties.lock();
            parties.recruit(me, wanted.Id, |content| needed(ctx, content))?
        }
        _ => Some("SMT_CANT_DUNGEON_PLUS_RECRUIT"),
    };
    refusal.map_or_else(|| Ok(Vec::new()), |name| system_message(name, &[]))
}

/// Takes dungeons off what the player, or the party it leads, waits for.
fn withdraw(ctx: &ServerContext, visit: &Visit, request: C_MATCH_DEL) -> Frames {
    let me = visit.character().Id;
    let mut parties = ctx.parties.lock();
    if parties
        .members(me)
        .first()
        .is_some_and(|leader| leader.id != me)
    {
        return system_message("SMT_CANT_DUNGEONMATCHING_CANCEL_PARTY_MEMBER", &[]);
    }
    let contents = request
        .Contents
        .iter()
        .filter(|content| content.Type == DUNGEON);
    let contents: Vec<_> = contents
        .map(|content| Content {
            dungeon: content.Id,
            free_roles: content.FreeRoles != 0,
        })
        .collect();
    if parties.withdraw(me, &contents)? || parties.cancel_recruiting(me)? {
        return Ok(Vec::new());
    }
    system_message("SMT_PARTYMATCHING_CANT_CANCEL", &[])
}

/// The role each candidate has chosen; `None` unless all have one their class can play.
fn roles(
    ctx: &ServerContext,
    candidates: &[Candidate],
    chosen: &[MatchRequestMember],
) -> Option<Vec<MatchRole>> {
    let rules = &ctx.catalog.dungeon_matching;
    candidates
        .iter()
        .map(|Candidate { player, .. }| {
            let choice = chosen.iter().find(|one| one.PlayerId == player.id as u32)?;
            let role = MatchRole::from_client(choice.Role)?;
            rules
                .can_play(player.class, role, player.level)
                .then_some(role)
        })
        .collect()
}

/// What becomes of the wish for a dungeon.
enum Verdict {
    /// They can go now; the dungeon has so many places.
    Ready(u32),
    /// They wait for others.
    Waits,
    Refused(Vec<Vec<u8>>),
}

fn judge(
    ctx: &ServerContext,
    candidates: &[Candidate],
    roles: &[MatchRole],
    content: Content,
) -> io::Result<Verdict> {
    let refuse = |name| system_message(name, &[]).map(Verdict::Refused);
    let rules = &ctx.catalog.dungeon_matching;
    let offered = ctx.catalog.offered_dungeon(content.dungeon);
    let Some((dungeon, composition)) = offered.and_then(|dungeon| {
        let composition = rules.composition(dungeon, content.free_roles)?;
        Some((dungeon, composition))
    }) else {
        return refuse("SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON");
    };
    let barred = |candidate: &Candidate| Some((candidate.player.id, candidate.bar(dungeon)?));
    if let Some((player, bar)) = candidates.iter().find_map(barred) {
        let mut told = bar.message()?;
        if player != candidates[0].player.id
            && let Some(other) = candidates.iter().find(|known| known.player.id == player)
        {
            let name = other.player.name.as_str();
            told = system_message("SMT_DUNGEONMATCHING_CANT_REQUEST4", &[("UserName", name)])?;
        }
        return Ok(Verdict::Refused(told));
    }
    let mut counts = RoleCounts::default();
    for &role in roles {
        counts[role as usize] += 1;
    }
    if candidates.len() > composition.members as usize {
        let most = composition.members.to_string();
        let most = [("number", most.as_str())];
        system_message("SMT_CAN_MATCH_UNDER_MAX_MEMBER_COUNT", &most).map(Verdict::Refused)
    } else if composition.completed_by(counts) || ctx.small_parties {
        Ok(Verdict::Ready(composition.members))
    } else if composition.admits(counts) {
        Ok(Verdict::Waits)
    } else {
        refuse("SMT_DUNGEONMATCHING_CANT_REQUEST3")
    }
}

/// "Enter now": takes a member of a matched party into its dungeon.
async fn enter(ctx: &ServerContext, visit: &mut Visit, dungeon: i32) -> Frames {
    let (from, me) = (visit.location(), visit.character().Id);
    if !ctx.parties.lock().may_enter(me, dungeon) || from.0 == dungeon {
        return system_message("SMT_DUNGEONMATCHING_CANNOT_TELEPORT", &[]);
    }
    let later = |mut reason: Vec<Vec<u8>>| {
        reason.push(S_ENTER_DUNGEON_POP_UP_REOPEN {}.encode()?);
        Ok(reason)
    };
    let myself = ctx.players.lock().players.get(&me).cloned();
    let dueling = myself.as_ref().is_some_and(|me| me.duel.is_some());
    if visit.vitals().hp <= 0 || visit.airborne() || dueling || visit.combat.in_combat() {
        return later(system_message(
            "SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION",
            &[],
        )?);
    }
    let rules = &ctx.catalog.dungeon_matching;
    let (Some((xyz, heading)), Some(rule)) = (entrance(dungeon), rules.dungeon(dungeon)) else {
        return system_message("SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON", &[]);
    };
    let copy = ctx.parties.lock().copy_of(me, dungeon);
    let copy = copy.filter(|(copy, _)| copy.kind == CopyKind::Matched);
    let Some((copy, again)) = copy else {
        return system_message("SMT_DUNGEONMATCHING_CANNOT_TELEPORT", &[]);
    };
    // Its level, gear and coins may have changed since the request. Whoever was inside may have
    // outgrown it there, but not a run it still has to pay.
    let places = vec![(dungeon, copy.number)];
    let myself = weigh(ctx, myself.into_iter().collect(), places).await?;
    let bar = myself.first().and_then(|me| {
        let run = || me.run_bar(dungeon).map(Bar::Run);
        if again { run() } else { me.bar(rule) }
    });
    if let Some(bar) = bar {
        return later(bar.message()?);
    }
    let from = (from.0, from.1, visit.heading());
    with_database(ctx.db.clone(), move |store| {
        store
            .enter_dungeon(me, (dungeon, xyz, heading), from)
            .map_err(io::Error::other)
    })
    .await?;
    visit.teleport_to(dungeon, xyz, heading)
}
