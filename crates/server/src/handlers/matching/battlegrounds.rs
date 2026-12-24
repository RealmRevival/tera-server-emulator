// SPDX-License-Identifier: AGPL-3.0-only
//! The battleground window (`S_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST`), requests to fight in
//! some, "Enter now", and what a match asks of a player's session: to go back to its base, to
//! take its pay, to leave. Waiting and the matches themselves are in `state/battlegrounds.rs`.

use std::sync::Arc;

use tera_assets::{Battleground, TeamEntry, battleground};
use tera_database::{BattlegroundReport, NewParcel, RatingChange, ReputationPay};
use tera_datacenter::{JournalTask, MatchRole, RuntimeCatalog};
use tokio::time::Instant;

use super::*;
use crate::{
    battlegrounds::{BATTLEGROUND, Call, Outcome, queue::Unit},
    handlers::vanguard,
    persistence::Database,
    social::system_chat,
};

/// `MatchListBattleground@Status` when somebody may not enter.
const BARRED: i32 = 4;

fn fits(field: &Battleground, player: &Player) -> bool {
    (field.min_level..=field.max_level).contains(&player.level)
}

/// The battlegrounds for the player's level, with the members of its party who may not enter.
pub(super) async fn list(ctx: &ServerContext, visit: &Visit) -> Frames {
    let me = visit.character();
    let candidates = candidates(ctx, visit, std::iter::empty()).await?;
    let id = me.Id;
    let ratings = with_database(ctx.db.clone(), move |store| {
        store.battleground_ratings(id).map_err(io::Error::other)
    })
    .await?;
    let level = |field: &&Battleground| (field.min_level..=field.max_level).contains(&me.Level);
    let fields = tera_assets::battlegrounds().iter().filter(level);
    let battlegrounds = fields
        .map(|field| {
            let players = candidates.iter().map(|candidate| &candidate.player);
            let barred: Vec<_> = players
                .filter(|player| !fits(field, player))
                .map(|player| MatchListMember {
                    Name: player.name.clone(),
                })
                .collect();
            MatchListBattleground {
                Status: if barred.is_empty() { -1 } else { BARRED },
                Barred: barred,
                Id: field.id,
                Type: field.kind,
                ..Default::default()
            }
        })
        .collect();
    let party = candidates.len() > 1;
    Ok(vec![
        S_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST {
            Battlegrounds: battlegrounds,
            Ratings: ratings
                .into_iter()
                .map(|(id, rating)| BattlegroundRating {
                    Id: id,
                    Rating: rating,
                })
                .collect(),
            Alone: !party,
            Party: party,
        }
        .encode()?,
    ])
}

impl Candidate {
    /// Whether it left a match too early a short while ago.
    fn is_deserter(&self) -> bool {
        let label = tera_assets::constant("deserter_abnormality") as u32;
        let until = self.player.abnormalities.get(&label);
        until.is_some_and(|&until| until > Instant::now())
    }
}

/// Asks for battlegrounds, for the player or for the party it leads.
pub(super) async fn request(ctx: &ServerContext, visit: &Visit, request: C_MATCH_ADD) -> Frames {
    let refuse = |name| system_message(name, &[]);
    let me = visit.character().Id;
    let party = ctx.parties.lock().members(me).len();
    let candidates = candidates(ctx, visit, std::iter::empty()).await?;
    let leads = candidates.first().is_some_and(|it| it.player.id == me);
    if party > 0 && !leads {
        return refuse("SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER");
    }
    // Somebody may be gone or loading a map.
    if ctx.parties.lock().misses_somebody(me) || candidates.len() < party.max(1) {
        return refuse("SMT_CANT_REQUEST_PARTYWAITING_OFFLINE");
    }
    if ctx.parties.lock().is_away(me) {
        return refuse("SMT_CANT_BATTLEFIELDMATCHING_CURRENT_SITUATION");
    }
    let mut fields: Vec<&Battleground> = Vec::new();
    for content in &request.Contents {
        let Some(field) = battleground(content.Id) else {
            return refuse("SMT_BATTLEFIELDMATCHING_SERVERDOWN");
        };
        if !fields.iter().any(|known| known.id == field.id) {
            fields.push(field);
        }
    }
    if fields.iter().any(|field| {
        let most = match field.entry {
            TeamEntry::Alone => 1,
            TeamEntry::Party | TeamEntry::Anybody => field.team_size,
        };
        candidates.len() > most
    }) {
        return refuse("SMT_BATTLE_FIELD_TOO_MANY_USER_IN_TEAM");
    }
    let now = Instant::now();
    for candidate in &candidates {
        let (own, name) = (candidate.player.id == me, candidate.player.name.as_str());
        if candidate.is_deserter() {
            return refuse("SMT_BATTLE_FIELD_DESERTER_WARNING");
        }
        if !candidate.is_free() {
            return refuse("SMT_CANT_BATTLEFIELDMATCHING_CURRENT_SITUATION");
        }
        if fields.iter().any(|field| !fits(field, &candidate.player)) {
            return if own {
                refuse("SMT_BF_CANT_JOIN_MISS_LEVEL_CONDITION")
            } else {
                system_message("SMT_BF_CANT_MATCHING_LEVEL_LIMIT", &[("UserName", name)])
            };
        }
        let online = ctx.players.lock();
        if online.battlegrounds.plays(candidate.player.id) {
            return refuse("SMT_BATTLEFIELD_CANT_MATCHING_REMAIN_BATTLEFIELD");
        }
        if let Some(rest) = online.battlegrounds.rest(candidate.player.id, now) {
            // The started second counts.
            let left = rest.as_secs() + 1;
            let (minutes, seconds) = ((left / 60).to_string(), (left % 60).to_string());
            let mut told = vec![("Min", minutes.as_str()), ("Sec", seconds.as_str())];
            return if own {
                system_message("SMT_CANT_ENTER_BATTLEFIELD_COOLTIME", &told)
            } else {
                told.push(("UserName", name));
                system_message("SMT_CANT_ENTER_BATTLEFIELD_COOLTIME_PARTY", &told)
            };
        }
    }
    let role = |player: &Player| {
        let mut chosen = request.Members.iter();
        let chosen = chosen.find(|member| member.PlayerId == player.id as u32);
        let role = chosen.and_then(|member| MatchRole::from_client(member.Role));
        role.unwrap_or(MatchRole::Damage)
    };
    let members: Vec<_> = candidates
        .iter()
        .map(|candidate| (candidate.player.id, role(&candidate.player)))
        .collect();
    let mut online = ctx.players.lock();
    let known = online.battlegrounds.waits_for(me);
    fields.retain(|field| !known.contains(&field.id));
    if fields.is_empty() {
        return refuse("SMT_BATTLE_FIELD_REQUEST_EXIST");
    }
    for field in fields {
        online.wait_for_battleground(Unit {
            members: members.clone(),
            battleground: field.id,
            since: now,
        })?;
    }
    Ok(Vec::new())
}

/// Takes battlegrounds off what the player, or the party it leads, waits for.
pub(super) fn withdraw(ctx: &ServerContext, visit: &Visit, request: &C_MATCH_DEL) -> Frames {
    let me = visit.character().Id;
    let leader = ctx.parties.lock().members(me).first().map(|first| first.id);
    if leader.is_some_and(|leader| leader != me) {
        return system_message("SMT_CANT_DUNGEONMATCHING_CANCEL_PARTY_MEMBER", &[]);
    }
    let fields = request.Contents.iter();
    let fields = fields.filter(|content| content.Type == BATTLEGROUND);
    let fields: Vec<i32> = fields.map(|content| content.Id).collect();
    let mut online = ctx.players.lock();
    if online.withdraw_from_battlegrounds(me, Some(&fields))? {
        return Ok(Vec::new());
    }
    system_message("SMT_PARTYMATCHING_CANT_CANCEL", &[])
}

/// "Enter now": takes the player to the base of its team.
pub(super) async fn enter(ctx: &ServerContext, visit: &mut Visit) -> Frames {
    let me = visit.character().Id;
    let invited = ctx.players.lock().battlegrounds.invited(me);
    let Some((field, team)) = invited else {
        return system_message("SMT_BATTLE_FIELD_ALREADY_FINISHED", &[]);
    };
    if visit.location().0 == field.continent {
        return Ok(Vec::new());
    }
    let (myself, trading) = {
        let online = ctx.players.lock();
        (online.players.get(&me).cloned(), online.is_trading(me))
    };
    let myself = weigh(ctx, myself.into_iter().collect(), Vec::new()).await?;
    let free = myself.first().is_some_and(Candidate::is_free);
    if !free || trading || visit.combat.in_combat() {
        let mut frames = system_message("SMT_CANT_BATTLEFIELDMATCHING_CURRENT_SITUATION", &[])?;
        // The client may ask again.
        frames.push(S_BATTLE_FIELD_ENTRANCE_INFO { Id: field.id }.encode()?);
        return Ok(frames);
    }
    let base = field.bases[team as usize - 1];
    let to = (field.continent, base.xyz, base.heading);
    let (zone, xyz) = visit.location();
    let from = (zone, xyz, visit.heading());
    let ratings = with_database(ctx.db.clone(), move |store| {
        let ratings = store.battleground_ratings(me).map_err(io::Error::other)?;
        store
            .enter_dungeon(me, to, from)
            .map_err(io::Error::other)?;
        Ok(ratings)
    })
    .await?;
    let rating = ratings.iter().find(|&&(id, _)| id == field.id);
    let rating = rating.map_or_else(tera_assets::first_rating, |&(_, rating)| rating);
    ctx.players.lock().battlegrounds.rate(me, rating);
    // Nobody brings along what items and skills have given it.
    let mut frames = visit.end_abnormalities_on_death()?;
    frames.extend(visit.teleport_to(to.0, to.1, to.2)?);
    Ok(frames)
}

/// The player stands on a new continent. `None` unless its match is fought there.
pub(crate) fn arrive(visit: &Visit) -> io::Result<Option<Vec<Vec<u8>>>> {
    let mut online = visit.online().lock();
    let (me, zone) = (visit.character().Id, visit.location().0);
    if online.battlegrounds.copy_for(me, zone).is_none() {
        return Ok(None);
    }
    online.enter_battleground(me, Instant::now())
}

pub(super) fn board(visit: &Visit) -> Frames {
    let online = visit.online().lock();
    let board = online.battleground_board(visit.character().Id, Instant::now())?;
    Ok(board.into_iter().collect())
}

/// "Leave" in the result window.
pub(super) async fn leave(ctx: &ServerContext, visit: &mut Visit) -> Frames {
    let over = {
        let online = ctx.players.lock();
        online.battlegrounds.is_over(visit.character().Id)
    };
    match over {
        Some(true) => go_back(ctx.db.clone(), ctx.catalog.clone(), visit).await,
        Some(false) => system_message("SMT_BF_CANT_EXIT_BATTLEFIELD_IN_PLAY", &[]),
        None => Ok(Vec::new()),
    }
}

async fn go_back(db: Database, catalog: Arc<RuntimeCatalog>, visit: &mut Visit) -> Frames {
    if !tera_assets::is_battleground(visit.location().0) {
        return Ok(Vec::new());
    }
    let mut frames = crate::combat::recover(db.clone(), catalog, visit).await?;
    frames.extend(dungeons::leave(db, visit).await?);
    Ok(frames)
}

/// Does what its match asks of the player.
pub(crate) async fn answer(ctx: &ServerContext, visit: &mut Visit, call: Call) -> Frames {
    let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
    match call {
        Call::Leave => go_back(db, catalog, visit).await,
        Call::Bless(effect) => match catalog.abnormality_duration(effect) {
            Some(duration) if visit.vitals().hp > 0 => visit.apply_abnormality(effect, duration),
            _ => Ok(Vec::new()),
        },
        Call::ToBase => {
            let me = visit.character().Id;
            let place = ctx.players.lock().battlegrounds.invited(me);
            let Some((field, team)) = place.filter(|it| it.0.continent == visit.location().0)
            else {
                return Ok(Vec::new());
            };
            // Everybody begins alike.
            let mut frames = visit.end_abnormalities_on_death()?;
            frames.extend(crate::combat::recover(db.clone(), catalog, visit).await?);
            let base = field.bases[team as usize - 1];
            let (zone, xyz, heading) = (field.continent, base.xyz, base.heading);
            frames.extend(crate::teleports::travel(db, visit, zone, xyz, heading).await?);
            Ok(frames)
        }
        Call::Over(outcome) => pay(db, catalog, visit, outcome).await,
    }
}

/// Pays the player for its match and shows the result window.
async fn pay(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    outcome: Outcome,
) -> Frames {
    let Some(field) = battleground(outcome.battleground) else {
        return Ok(Vec::new());
    };
    let pay = if outcome.won { field.win } else { field.lose };
    let mut frames = Vec::new();
    let mut paid = None;
    if !outcome.void {
        let (owner, day) = (visit.character().Id, dungeons::today(&visit.clock));
        let most = catalog.reputation(field.reputation);
        let most = most.map_or(i32::MAX, |known| known.most_points);
        let (item, reputation) = (field.item, field.reputation);
        paid = with_database(db.clone(), move |store| {
            let report = BattlegroundReport {
                opponents: &outcome.small_against,
                most: tera_assets::constant("battleground_small_matches_a_day") as u32,
                day,
                items: &[(item, pay.items)],
                reputation: ReputationPay {
                    reputation,
                    points: pay.points,
                    most,
                },
                rating: RatingChange {
                    battleground: field.id,
                    first: tera_assets::first_rating(),
                    change: outcome.rating_change,
                },
                letter: NewParcel {
                    sender: "@battleField:7",
                    title: "@battleField:8",
                    body: "@battleField:9",
                    money: 0,
                    item_id: 0,
                    item_amount: 0,
                },
            };
            let paid = store.pay_battleground(owner, &report);
            paid.map_err(io::Error::other)
        })
        .await?;
        if paid.is_none() {
            frames.extend(system_chat(
                "This match does not pay: you have fought too often against the same players today.",
            )?);
        }
    }
    let gained = paid.as_ref().map_or(0, |paid| paid.reputation[0].gained);
    let result = S_BATTLE_FIELD_RESULT {
        Winners: outcome
            .winners
            .iter()
            .map(|&team| BattlegroundWinner { Team: team })
            .collect(),
        Rewards: vec![BattlegroundReward {
            Result: gained,
            ..Default::default()
        }],
        RatingChange: if paid.is_some() {
            outcome.rating_change
        } else {
            0
        },
    };
    frames.push(result.encode()?);
    // A win that does not pay is none for quests and requests either.
    if outcome.won && paid.is_some() {
        let id = field.id;
        let won = move |_, task: &JournalTask| task.victory_credits(id);
        let credited = crate::quests::credit_objectives(db.clone(), catalog.clone(), visit, won);
        frames.extend(credited.await?);
    }
    if let Some(paid) = paid {
        for reputation in &paid.reputation {
            frames.extend(vanguard::reputation_paid(&catalog, visit, reputation)?);
        }
        if !paid.items.mailed.is_empty() {
            frames.extend(system_message("SMT_BF_SEND_REWARD_TO_PARCEL", &[])?);
        }
        frames.extend(vanguard::received(db, catalog, visit, &paid.items).await?);
    }
    Ok(frames)
}
