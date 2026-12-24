// SPDX-License-Identifier: AGPL-3.0-only
//! Guardian Legion missions ("field events" in packet names) on the side of a player: the list of
//! the map, the way to a mission, points and rewards. The scenes themselves run in
//! [`crate::npcs`].
//!
//! Points and claimed rewards belong to the account. The day begins with that of the Vanguard
//! requests.

mod passing;
pub(crate) use passing::Passing;

use std::{io, sync::Arc};

use tera_assets::constant;
use tera_database::{
    GuardianClaim, GuardianPoints, GuardianReward, GuardianRules, NewParcel, ReputationPay,
};
use tera_datacenter::{RuntimeCatalog, TaskKind};
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use crate::{
    damage::{Roll, SplitMix},
    npcs::MissionRefusal,
    persistence::{Database, with_database},
    quests,
    session::ServerContext,
    social::system_message,
    world::Visit,
};

type Frames = io::Result<Vec<Vec<u8>>>;

/// Kinds of goods in the reward list.
const ITEM: i32 = 0;
const REPUTATION: i32 = 2;

fn rules() -> GuardianRules {
    GuardianRules {
        cost: constant("guardian_reward_points") as i64,
        most: constant("guardian_rewards_a_day") as i32,
    }
}

fn today(store: &tera_database::Store) -> i64 {
    crate::game::vanguard::period(store.clock().now(), 0).day
}

/// Whether anybody of this level can take part in a mission.
fn concerns(catalog: &RuntimeCatalog, level: i32) -> bool {
    let missions = catalog.combat.dungeon_events().missions().iter();
    let mut levels = missions.map(|it| it.min_level..=it.max_level);
    levels.any(|levels| levels.contains(&level))
}

pub async fn dispatch(ctx: &ServerContext, visit: &mut Visit, code: u16, packet: &[u8]) -> Frames {
    match code {
        opcode::C_REQUEST_ONGOING_FIELD_EVENT_LIST => {
            // Whoever has reached the level since it came here learns of the rewards now.
            let mut frames = enter(ctx.db.clone(), &ctx.catalog, visit).await?;
            frames.push(ongoing(ctx)?);
            Ok(frames)
        }
        opcode::C_TRY_TELEPORT_FIELD_EVENT => {
            let wanted = C_TRY_TELEPORT_FIELD_EVENT::decode(packet)?;
            teleport(ctx, visit, (wanted.Map, wanted.Mission)).await
        }
        opcode::C_REQUEST_FIELD_POINT_REWARD => {
            claim(ctx.db.clone(), ctx.catalog.clone(), visit).await
        }
        opcode::C_FIELD_EVENT_BAN => send_away(ctx, visit).await,
        opcode::C_TRY_NPC_INTERACTION => {
            passing::take(ctx, visit, &C_TRY_NPC_INTERACTION::decode(packet)?)
        }
        opcode::C_REQUEST_FLY_MOVE_INFO => {
            let wanted = C_REQUEST_FLY_MOVE_INFO::decode(packet)?;
            passing::flight(ctx, visit, wanted.Npc)
        }
        _ => Ok(Vec::new()),
    }
}

/// The missions that run, none of them included.
fn ongoing(ctx: &ServerContext) -> io::Result<Vec<u8>> {
    let missions = ctx.npcs.lock().ongoing_missions(&ctx.catalog);
    let missions = missions.into_iter().map(|mission| OngoingMissionEntry {
        State: mission.state.into(),
        Map: mission.zone,
        Mission: mission.id,
        Seconds: mission.seconds,
        Progress: mission.percent,
    });
    S_ONGOING_FIELD_EVENT_LIST {
        Missions: missions.collect(),
    }
    .encode()
}

/// Shows the rewards and what the account has, once a visit and only from the level on.
pub(crate) async fn enter(db: Database, catalog: &RuntimeCatalog, visit: &mut Visit) -> Frames {
    let (owner, level) = (visit.character().Id, visit.character().Level);
    if visit.knows_guardian_rewards || !concerns(catalog, level) {
        return Ok(Vec::new());
    }
    visit.knows_guardian_rewards = true;
    let goods = tera_assets::guardian_rewards().iter();
    let goods = goods.filter(|part| (part.min_level..=part.max_level).contains(&level));
    let goods = goods.flat_map(|part| {
        let item = part.item.map(|(item, amount)| MissionRewardEntry {
            Kind: ITEM,
            Item: item as i32,
            Amount: amount.into(),
            ..Default::default()
        });
        let reputation = part
            .reputation
            .map(|(reputation, points)| MissionRewardEntry {
                Kind: REPUTATION,
                Reputation: reputation,
                Amount: points.into(),
                ..Default::default()
            });
        item.into_iter().chain(reputation)
    });
    let list = S_FIELD_POINT_REWARD_INFO_LIST {
        Rewards: vec![MissionRewardsEntry {
            Goods: goods.collect(),
            Times: rules().most,
        }],
    };
    let held = with_database(db, move |store| {
        let day = today(store);
        store
            .guardian_points(owner, day, rules())
            .map_err(io::Error::other)
    })
    .await?;
    Ok(vec![list.encode()?, info(held)?])
}

/// What the account has. The client counts each reward from zero, and shows the last one full
/// once they are all reached.
fn info(held: GuardianPoints) -> io::Result<Vec<u8>> {
    let rules = rules();
    let reached = held.reached(rules);
    let toward = if reached < rules.most {
        held.points - i64::from(reached) * rules.cost
    } else {
        rules.cost
    };
    S_FIELD_POINT_INFO {
        Points: toward as i32,
        Cost: rules.cost as i32,
        Claimed: held.claimed - 1,
        Reached: reached,
    }
    .encode()
}

/// Saves the points a mission has given, shows them and credits quests that ask for some.
pub(crate) async fn earned(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (mission, points): ((i32, i32), i64),
) -> Frames {
    let owner = visit.character().Id;
    let (before, now) = with_database(db.clone(), move |store| {
        let day = today(store);
        store
            .add_guardian_points(owner, day, rules(), points)
            .map_err(io::Error::other)
    })
    .await?;
    let mut frames = vec![info(now)?];
    if now.reached(rules()) > before.reached(rules()) {
        frames.extend(system_message("SMT_FIELD_EVENT_REWARD_AVAILABLE", &[])?);
    }
    let amount = i32::try_from(points).unwrap_or(i32::MAX);
    let counts = move |quest| tera_assets::mission_counts(quest, mission);
    let kind = TaskKind::GuardianPoints;
    frames.extend(credit(db, catalog, visit, (kind, amount), counts).await?);
    Ok(frames)
}

async fn credit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (kind, amount): (TaskKind, i32),
    counts: impl Fn(i32) -> bool + Send + 'static,
) -> Frames {
    let scope = quests::engine::Scope {
        amount,
        ..Default::default()
    };
    quests::engine::credit_and_publish(db, catalog, visit, scope, move |quest, task| {
        if counts(quest) {
            task.guardian_credits(kind)
        } else {
            Vec::new()
        }
    })
    .await
}

/// Claims the next reward, by the button of the window.
async fn claim(db: Database, catalog: Arc<RuntimeCatalog>, visit: &mut Visit) -> Frames {
    let (owner, level) = (visit.character().Id, visit.character().Level);
    let parts = tera_assets::guardian_rewards().iter();
    let parts = parts.filter(|part| (part.min_level..=part.max_level).contains(&level));
    let (mut items, mut reputation) = (Vec::new(), Vec::new());
    for part in parts {
        items.extend(part.item);
        let pay = part.reputation.and_then(|(id, points)| {
            Some(ReputationPay {
                reputation: id,
                points,
                most: catalog.reputation(id)?.most_points,
            })
        });
        reputation.extend(pay);
    }
    let claimed = with_database(db.clone(), move |store| {
        let day = today(store);
        let reward = GuardianReward {
            items: &items,
            reputation: &reputation,
        };
        store
            .claim_guardian_reward(owner, day, rules(), &reward)
            .map_err(io::Error::other)
    })
    .await?;
    let paid = match claimed {
        GuardianClaim::Paid(paid) => paid,
        GuardianClaim::BagFull => return system_message("SMT_INVEN_FULL", &[]),
        GuardianClaim::Nothing => {
            // Another character of the account may have been faster.
            let held = with_database(db, move |store| {
                let day = today(store);
                store
                    .guardian_points(owner, day, rules())
                    .map_err(io::Error::other)
            });
            return Ok(vec![info(held.await?)?]);
        }
    };
    let mut frames = vec![info(paid.now)?];
    for gained in &paid.reputation {
        frames.extend(super::vanguard::reputation_paid(&catalog, visit, gained)?);
    }
    for &(item, amount) in &paid.items.bag {
        let (item, amount) = (format!("@item:{item}"), amount.to_string());
        let params = [("ItemName", item.as_str()), ("ItemAmount", amount.as_str())];
        frames.extend(system_message("SMT_LOOTED_ITEM", &params)?);
    }
    let received = super::vanguard::received(db.clone(), catalog.clone(), visit, &paid.items);
    frames.extend(received.await?);
    let kind = TaskKind::GuardianReward;
    frames.extend(credit(db, catalog, visit, (kind, 1), |_| true).await?);
    Ok(frames)
}

/// A mission has ended well. Whoever has enough points in it gets something by mail.
pub(crate) async fn cleared(
    ctx: &ServerContext,
    visit: &mut Visit,
    (reward, points): (u32, i64),
) -> Frames {
    let roll = SplitMix(getrandom::u64().unwrap_or_default()).unit() as f32;
    let Some((item, amount)) = tera_assets::guardian_clear_reward(reward, points, roll) else {
        return Ok(Vec::new());
    };
    let owner = visit.character().Id;
    let sent = with_database(ctx.db.clone(), move |store| {
        let [sender, title, body] = [
            "SMT_FIELD_EVENT_CLEAR_REWARD_PARCEL_SENDER",
            "SMT_FIELD_EVENT_CLEAR_REWARD_PARCEL_TITLE",
            "SMT_FIELD_EVENT_CLEAR_REWARD_PARCEL_BODY",
        ]
        .map(|text| sysmsg::format(text, &[]));
        let letter = NewParcel {
            sender: &sender,
            title: &title,
            body: &body,
            money: 0,
            item_id: item,
            item_amount: amount,
        };
        store
            .create_parcel(owner, &letter)
            .map_err(io::Error::other)
    });
    if sent.await?.is_none() {
        return Ok(Vec::new());
    }
    super::mail::notify(ctx.db.clone(), &ctx.players, owner).await?;
    system_message("SMT_FIELD_EVENT_CLEAR_REWARD_SENT", &[])
}

/// Takes the player to a mission. The map asks before it sends this, and does not offer it in
/// dungeons and battlegrounds.
async fn teleport(ctx: &ServerContext, visit: &mut Visit, wanted: (i32, i32)) -> Frames {
    let zone = visit.location().0;
    if tera_assets::dungeon_place(zone).is_some() || ctx.catalog.items.is_battlefield(zone) {
        return Ok(Vec::new());
    }
    let who = (visit.character().Id, visit.character().Level);
    let way = ctx.npcs.lock().way_to_mission(&ctx.catalog, wanted, who);
    let place = match way {
        Ok(place) => place,
        Err(refusal) => {
            let message = match refusal {
                MissionRefusal::Gone => "SMT_FIELD_EVENT_TELEPORT_FAIL_NONEXISTENT_EVENT",
                MissionRefusal::TakesPart => "SMT_FIELD_EVENT_TELEPORT_FAIL_ENTERED_EVENT",
                MissionRefusal::Full => "SMT_FIELD_EVENT_USER_LIMIT_FULL",
                // The client shows missions only to those who have the level.
                MissionRefusal::Level => return Ok(Vec::new()),
            };
            return system_message(message, &[]);
        }
    };
    if visit.combat.in_combat() {
        return system_message("SMT_FIELD_EVENT_TELEPORT_FAIL_IN_COMBAT", &[]);
    }
    if super::travel::occupied(visit) {
        return system_message("SMT_TELEPORT_CANNOT_TELEPORT_IN_COMBAT_OR_PEGASUS", &[]);
    }
    let xyz = [place.x, place.y, place.z];
    crate::teleports::travel(ctx.db.clone(), visit, wanted.0, xyz, place.heading).await
}

/// The client has seen nobody at the keyboard for too long: whoever takes part has to leave.
async fn send_away(ctx: &ServerContext, visit: &mut Visit) -> Frames {
    let id = visit.character().Id;
    let takes_part = {
        let online = ctx.players.lock();
        let player = online.players.get(&id);
        player.is_some_and(|player| player.mission.is_some())
    };
    if !takes_part || super::travel::occupied(visit) {
        return Ok(Vec::new());
    }
    let mut frames = system_message("SMT_FIELD_EVENT_BAN_MESSAGE", &[])?;
    let (zone, xyz) = visit.location();
    let refuge = tera_assets::revive_point(zone, xyz).map(|point| (point.continent, point.xyz));
    let (zone, xyz) = refuge.unwrap_or_else(super::services::safe_village);
    let heading = visit.heading();
    frames.extend(crate::teleports::travel(ctx.db.clone(), visit, zone, xyz, heading).await?);
    Ok(frames)
}
