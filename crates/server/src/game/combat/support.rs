// SPDX-License-Identifier: AGPL-3.0-only
//! What a player's skill does for its caster's side: HP and MP at the time and in the area of
//! its targetings.
//!
//! The server chooses the targets. An ally is every player in the same space who is no duel
//! opponent; party areas reach the party alone. Lock-on skills work only on the targets the
//! server accepted, and only while they stand in the area.

use super::*;
use crate::{
    game::{
        damage::{Roll, SplitMix},
        healing::Healer,
        hit_area::{self, Body, follows_ground, in_sight},
        hp_change::FixedChange,
        skill_effects,
    },
    online::Player,
};
use tera_assets::FriendlyOrder;
use tera_datacenter::{FriendlyArea, FriendlySide, PlayerSkill};

/// `S_EACH_SKILL_RESULT` types of a hit that restores HP or MP.
const HEALED: i16 = 2;
const REFRESHED: i16 = 3;
/// `S_CREATURE_CHANGE_HP` type of healing by a skill.
const BY_HEAL: u32 = 8;

/// A friendly area of a running skill waiting for its time.
pub(super) struct PendingSupport {
    pub(super) due_at: tokio::time::Instant,
    action_id: u32,
    skill_id: u64,
    /// Place in [`PlayerSkill::friendly`].
    index: usize,
}

/// Where an area is laid out.
#[derive(Clone, Copy)]
struct Center {
    xyz: [f32; 3],
    heading: i16,
}

/// Puts the friendly areas of a skill that starts at `now` on their time.
pub(super) fn schedule(
    visit: &mut Visit,
    skill: &PlayerSkill,
    (action_id, skill_id): (u32, u64),
    now: tokio::time::Instant,
    speed: f32,
) {
    // Projectiles and second hits work where they strike, and the areas of a charge belong to
    // its stages.
    if skill.life_ms.is_some() || skill.is_held {
        return;
    }
    let areas = skill.friendly.iter().enumerate();
    visit
        .combat
        .pending_support
        .extend(
            areas
                .filter(|(_, area)| area.after_hit.is_none())
                .map(|(index, area)| PendingSupport {
                    due_at: now
                        + Duration::from_millis(scale_ms(area.delay_ms, speed).max(0) as u64),
                    action_id,
                    skill_id,
                    index,
                }),
        );
}

/// Runs the areas that are due. A cut action does not reach its targeting time.
pub(super) fn tick(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if !visit
        .combat
        .pending_support
        .iter()
        .any(|pending| pending.due_at <= now)
    {
        return Ok(frames);
    }
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.pending_support)
        .into_iter()
        .partition(|pending| pending.due_at <= now);
    visit.combat.pending_support = waiting;
    for pending in due {
        let running = visit
            .combat
            .active_skill
            .as_ref()
            .is_some_and(|active| active.action_id == pending.action_id);
        if !running || visit.vitals().hp <= 0 || visit.flying() {
            continue;
        }
        let Some(skill) = catalog
            .combat
            .player_skill(visit.template_id(), skill_template(pending.skill_id))
        else {
            continue;
        };
        follow(visit, pending.due_at);
        let center = Center {
            xyz: visit.location().1,
            heading: visit.heading(),
        };
        let area = &skill.friendly[pending.index];
        support(
            npcs,
            visit,
            (skill, area),
            (pending.action_id, pending.skill_id),
            center,
            &mut frames,
        )?;
    }
    Ok(frames)
}

/// Gives what `area` holds to those it reaches.
fn support(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    (skill, area): (&PlayerSkill, &FriendlyArea),
    (action_id, skill_id): (u32, u64),
    center: Center,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let order = tera_assets::friendly_rule(skill.template_id, skill.skill_id).order;
    let targets = reached(visit, action_id, area, order, center);
    if targets.is_empty() {
        return Ok(());
    }
    let healer = visit.healer(&skill.categories);
    let critical = visit.critical_heal(skill, area, &healer);
    let (own_id, own_gid, space) = (visit.character().Id, visit.game_id(), visit.world_space());
    let template_id = visit.template_id();
    let mp = (f64::from(area.mp) * visit.given_mp_scale(&skill.categories)) as i32;
    let mut threat = Vec::new();
    for id in targets {
        visit.combat.next_hit_id = visit.combat.next_hit_id.wrapping_add(1).max(1);
        let hit_id = visit.combat.next_hit_id;
        let mut roll = SplitMix((u64::from(hit_id) << 32) ^ own_gid ^ skill_id);
        let critical = area.area.hp_change.is_some() && roll.unit() < critical;
        let mut online = visit.online().lock();
        let Some(target) = online
            .players
            .get_mut(&id)
            .filter(|target| target.targetable())
        else {
            continue;
        };
        let points = FixedChange::of([&area.area], 1).exact(target.max_hp);
        let received = target.incoming_stats.healing_received();
        let healed = if points > 0.0 {
            healer.heal(points, critical, received)
        } else {
            0
        };
        let (gained_hp, gained_mp) = target.restore(healed, mp);
        let vitals = Vitals {
            hp: target.hp,
            mp: target.mp,
            max_hp: target.max_hp,
            max_mp: target.max_mp,
        };
        let result = |kind, value, crit| {
            S_EACH_SKILL_RESULT {
                Source: own_gid,
                Target: crate::online::game_id(id),
                TemplateId: template_id,
                SkillId: skill_id,
                OriginSkill: skill_id,
                Id: hit_id,
                Value: value,
                Type: kind,
                Crit: crit,
                ..Default::default()
            }
            .encode()
        };
        // Everybody sees the healing, and the healer all of it, also what was too much.
        let mut seen = Vec::new();
        if points > 0.0 {
            seen.push(result(HEALED, healed, critical)?);
        } else if mp > 0 {
            seen.push(result(REFRESHED, i64::from(mp), false)?);
        }
        if gained_hp > 0 {
            seen.push(
                S_CREATURE_CHANGE_HP {
                    CurHp: vitals.hp,
                    MaxHp: vitals.max_hp,
                    Diff: gained_hp,
                    Type: BY_HEAL,
                    Target: crate::online::game_id(id),
                    Source: own_gid,
                    Crit: critical,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        let mana = (gained_mp > 0)
            .then(|| {
                S_PLAYER_CHANGE_MP {
                    Current: vitals.mp,
                    Max: vitals.max_mp,
                    Diff: gained_mp,
                    Type: 0,
                    Target: crate::online::game_id(id),
                    Source: own_gid,
                }
                .encode()
            })
            .transpose()?;
        for viewer in online
            .players
            .values()
            .filter(|viewer| viewer.id != own_id)
            .filter(|viewer| viewer.id == id || viewer.displayed.contains(&id))
        {
            for frame in &seen {
                let _ = viewer.mailbox.try_send(frame.clone());
            }
        }
        frames.append(&mut seen);
        if let Some(mana) = mana {
            if id == own_id {
                frames.push(mana);
            } else if let Some(target) = online.players.get(&id) {
                let _ = target.mailbox.try_send(mana);
            }
        }
        drop(online);
        if gained_hp > 0 || gained_mp > 0 {
            visit.show_party_vitals(id, &vitals)?;
        }
        if gained_hp > 0 {
            threat.push((id, gained_hp));
        }
    }
    let scale = visit.stat_sheet().get(crate::stat_sheet::Stat::Threat);
    for (id, gained) in threat {
        npcs.lock()
            .record_heal_aggro(space, own_id, id, gained as f64 * scale);
    }
    Ok(())
}

/// The players `area` reaches, in the order it takes them.
fn reached(
    visit: &Visit,
    action_id: u32,
    area: &FriendlyArea,
    order: FriendlyOrder,
    center: Center,
) -> Vec<i32> {
    let own_id = visit.character().Id;
    if area.side == FriendlySide::Caster {
        return vec![own_id];
    }
    let party = visit.party_members();
    let (space, now) = (visit.world_space(), Instant::now());
    let mut found: Vec<Candidate> = {
        let online = visit.online().lock();
        let opponent = online.duel_opponent(own_id).map(|player| player.id);
        online
            .players
            .values()
            .filter(|player| {
                player.targetable()
                    && space.contains_player(player.id, player.zone)
                    && Some(player.id) != opponent
                    && if player.id == own_id {
                        !area.others_only
                    } else {
                        area.side == FriendlySide::Allies || party.contains(&player.id)
                    }
                    && (!area.locked
                        || visit
                            .combat
                            .fired_locks
                            .holds(Some(action_id), player.game_id()))
            })
            .map(|player| Candidate::new(player, center, party.contains(&player.id), now))
            .collect()
    };
    let zone = space.zone_id();
    found.retain(|candidate| reaches(zone, area, center, candidate.body));
    found.sort_by(|a, b| {
        // With too many allies the own party comes first.
        b.in_party
            .cmp(&a.in_party)
            .then_with(|| a.key(order).total_cmp(&b.key(order)))
    });
    if area.area.max_targets > 0 {
        found.truncate(area.area.max_targets as usize);
    }
    found.into_iter().map(|candidate| candidate.id).collect()
}

/// A player an area may reach.
struct Candidate {
    id: i32,
    body: Body,
    in_party: bool,
    distance: f32,
    /// Angle away from the facing of the caster, in 16-bit turn units.
    aside: u16,
    hp: i64,
}

impl Candidate {
    fn new(player: &Player, center: Center, in_party: bool, now: Instant) -> Self {
        let at = player.place(now);
        let (radius, height) = crate::npcs::PLAYER_BODY;
        Self {
            id: player.id,
            body: Body {
                center: at,
                radius,
                height,
            },
            in_party,
            distance: dist_sq(at, center.xyz),
            aside: crate::damage::turn_to(center.xyz, center.heading, at).unsigned_abs(),
            hp: player.hp,
        }
    }

    fn key(&self, order: FriendlyOrder) -> f64 {
        match order {
            FriendlyOrder::Distance => f64::from(self.distance),
            FriendlyOrder::Direction => f64::from(self.aside),
            FriendlyOrder::LowestHp => self.hp as f64,
        }
    }
}

/// Whether `body` stands in the area around `center`.
fn reaches(zone: i32, area: &FriendlyArea, center: Center, body: Body) -> bool {
    let facing = hit_area::facing(center.heading);
    let shape = area.area;
    let inside = if shape.on_ground {
        let level = tera_datacenter::SkillArea {
            height: None,
            ..shape
        };
        hit_area::touches(&level, facing, center.xyz, body) && {
            let ground =
                crate::game::terrain::ground_below(zone, body.center).unwrap_or(body.center[2]);
            follows_ground(&shape, center.xyz, ground, body)
        }
    } else {
        hit_area::touches(&shape, facing, center.xyz, body)
    };
    inside && (!shape.needs_sight || in_sight(zone, &shape, center.xyz, body))
}

impl Visit {
    /// What the character brings to the heals of a skill with `categories`.
    fn healer(&self, categories: &[i32]) -> Healer {
        use crate::stat_sheet::Stat;
        let sheet = self.stat_sheet();
        let class = self.character().Class;
        Healer {
            heal_power: sheet.get(Stat::HealPower),
            magical_attack: sheet.get(Stat::MagicalAttack),
            critical_factor: sheet.get(Stat::CritFactor),
            critical_power: sheet.get(Stat::MagicalCritPower),
            shares: tera_assets::heal_shares(class),
            bonus: self.healing_bonus(categories),
        }
    }

    /// Chance that a heal of `area` is critical.
    fn critical_heal(&self, skill: &PlayerSkill, area: &FriendlyArea, healer: &Healer) -> f64 {
        let vitals = self.vitals();
        // Conditions that need an enemy never hold.
        let attack = crate::passive_conditions::Attack {
            categories: &skill.categories,
            direction: crate::damage::Direction::Front,
            target_size: None,
            target_hp: 1.0,
            own_hp: vitals.hp as f64 / vitals.max_hp.max(1) as f64,
            target_enraged: false,
            target_has_aggro_on_self: false,
            target_in_reaction: false,
            target_airborne: false,
        };
        let contact = skill_effects::Contact {
            categories: &skill.categories,
            other: None,
        };
        let passives =
            crate::passive_conditions::critical_chance(&self.conditional_passives(), &attack).plus(
                skill_effects::critical_chance(&self.skill_effects(), contact),
            );
        let rate = tera_assets::targeting_critical_rate(
            skill.template_id,
            skill.skill_id,
            area.area.hp_change.map_or(0, |change| change.targeting) as i32,
        );
        healer.critical_chance(rate, (passives.bonus, passives.scale))
    }
}
