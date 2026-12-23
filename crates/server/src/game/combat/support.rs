// SPDX-License-Identifier: AGPL-3.0-only
//! What a player's skill does for its caster's side: HP and MP at the time and in the area of
//! its targetings.
//!
//! The server chooses the targets. An ally is every player in the same space who is no duel
//! opponent; party areas reach the party alone. Lock-on skills work only on the targets the
//! server accepted, and only while they stand in the area. Areas of `second_hit` targetings
//! follow around whom another one struck or helped, and projectiles bring theirs along.

use super::*;
use crate::{
    game::{
        damage::{Roll, SplitMix},
        healing::Healer,
        hit_area::{self, Body, follows_ground, in_sight},
        hp_change::FixedChange,
        skill_effects,
    },
    online::{Player, WorkEvent},
};
use tera_assets::{COMMON_TEMPLATE, Cleanse, FriendlyOrder};
use tera_datacenter::{FriendlyArea, FriendlySide, FriendlyStrike, PlayerSkill, SelfAbnormality};

mod flying;
pub(super) use flying::{Flying, tick_flying};

/// `S_EACH_SKILL_RESULT` types of a hit that restores HP or MP.
const HEALED: i16 = 2;
const REFRESHED: i16 = 3;
/// `S_CREATURE_CHANGE_HP` type of healing by a skill.
const BY_HEAL: u32 = 8;

/// Pause between two gifts of an area that only gives abnormalities (emulator choice): the data
/// asks for one every 50 ms, far more often than the effects run out.
pub(super) const GIFT_PERIOD_MS: i32 = 500;

/// Something a running skill does for its caster's side, waiting for its time.
pub(super) struct PendingSupport {
    pub(super) due_at: tokio::time::Instant,
    action_id: u32,
    skill_id: u64,
    step: Step,
}

#[derive(Clone, Copy)]
enum Step {
    /// Place in [`PlayerSkill::friendly`], and the target it follows if it is not laid out
    /// around the caster.
    Area(usize, Option<Center>),
    /// The area with this place follows around the enemies that this one of its strikes finds.
    Strike(usize, usize),
}

/// A place and a facing.
#[derive(Clone, Copy)]
pub(super) struct Center {
    pub(super) xyz: [f32; 3],
    pub(super) heading: i16,
}

/// Where an area is laid out.
#[derive(Clone, Copy)]
pub(super) enum Spot {
    /// Around the caster itself.
    Caster(Center),
    At(Center),
    /// All along the way from the first place to the second.
    Path([f32; 3], Center),
}

impl Spot {
    fn center(self) -> Center {
        let (Self::Caster(center) | Self::At(center) | Self::Path(_, center)) = self;
        center
    }

    /// The center nearest to `body`.
    fn nearest(self, body: [f32; 3]) -> Center {
        let Self::Path(from, center) = self else {
            return self.center();
        };
        let to = center.xyz;
        let way = [to[0] - from[0], to[1] - from[1]];
        let length = way[0] * way[0] + way[1] * way[1];
        let share = if length > 0.0 {
            (((body[0] - from[0]) * way[0] + (body[1] - from[1]) * way[1]) / length).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Center {
            xyz: std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * share),
            ..center
        }
    }
}

/// Whom each area of a projectile has reached: its place in [`PlayerSkill::friendly`] and the
/// player.
pub(super) type Reached = HashSet<(usize, i32)>;

/// Pause between two uses of a repeating area.
pub(super) fn pause_ms(area: &FriendlyArea) -> i32 {
    let restores = area.area.hp_change.is_some() || area.mp > 0;
    if restores || area.interval_ms <= 0 {
        area.interval_ms
    } else {
        area.interval_ms.max(GIFT_PERIOD_MS)
    }
}

/// Puts what a skill that starts at `now` does for its caster's side on its time.
pub(super) fn schedule(
    visit: &mut Visit,
    skill: &PlayerSkill,
    (action_id, skill_id): (u32, u64),
    now: tokio::time::Instant,
    speed: f32,
) {
    // Projectiles work where they are, and the areas of a charge belong to its stages.
    if skill.life_ms.is_some() || skill.is_held || skill.friendly.is_empty() {
        return;
    }
    let areas = skill
        .friendly
        .iter()
        .enumerate()
        .filter(|(_, area)| area.after_hit.is_none())
        .flat_map(|(index, area)| {
            // One with a positive ID reaches everybody once.
            let interval = if area.targeting_id > 0 {
                0
            } else {
                pause_ms(area)
            };
            let end = area.until_ms.max(area.delay_ms) + 1;
            placed::times(area.delay_ms, interval, area.until_ms, None, end)
                .into_iter()
                .map(move |time| (time, Step::Area(index, None)))
        });
    let strikes = skill.friendly.iter().enumerate().flat_map(|(index, area)| {
        let strikes = area.strikes.iter().enumerate();
        strikes.map(move |(place, strike)| (strike.delay_ms, Step::Strike(index, place)))
    });
    visit
        .combat
        .pending_support
        .extend(areas.chain(strikes).map(|(time, step)| PendingSupport {
            due_at: now + Duration::from_millis(scale_ms(time, speed).max(0) as u64),
            action_id,
            skill_id,
            step,
        }));
}

/// The areas of a charge that is held from `now` on work when the stage with the number of their
/// targeting begins, the first of them at once.
pub(super) fn schedule_stages(
    visit: &mut Visit,
    skill: &PlayerSkill,
    (action_id, skill_id): (u32, u64),
    now: tokio::time::Instant,
    speed: f32,
) {
    let mut begins = 0;
    for (number, stage) in (1..).zip(&skill.charge_stages) {
        let areas = skill.friendly.iter().enumerate();
        let due = areas.filter(|(_, area)| area.targeting_id == number);
        let steps = due.map(|(index, _)| PendingSupport {
            due_at: now + Duration::from_millis(scale_ms(begins, speed).max(0) as u64),
            action_id,
            skill_id,
            step: Step::Area(index, None),
        });
        visit.combat.pending_support.extend(steps);
        begins += stage.duration_ms;
    }
}

impl PendingSupport {
    /// Whether it takes a stance or an aura off, which makes room for what the skill gives.
    fn switches(&self, catalog: &RuntimeCatalog, template_id: u32) -> bool {
        let Step::Area(index, _) = self.step else {
            return false;
        };
        let skill_id = skill_template(self.skill_id);
        catalog
            .combat
            .player_skill(template_id, skill_id)
            .and_then(|skill| {
                tera_assets::cleanse(template_id, skill_id, skill.friendly[index].targeting_id)
            })
            .is_some_and(|cleanse| !cleanse.kinds.is_empty())
    }
}

/// Runs what is due, or of that only what takes a stance or an aura off. A cut action does not
/// reach its targeting time.
pub(super) fn tick(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
    switches_only: bool,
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
    let template_id = visit.template_id();
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.pending_support)
        .into_iter()
        .partition(|pending| {
            pending.due_at <= now && (!switches_only || pending.switches(catalog, template_id))
        });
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
        let own = Center {
            xyz: visit.location().1,
            heading: visit.heading(),
        };
        match pending.step {
            Step::Strike(index, place) => {
                let area = &skill.friendly[index];
                let struck = struck(
                    catalog,
                    npcs,
                    visit,
                    (skill, pending.action_id),
                    &area.strikes[place],
                    own,
                );
                follow_up(visit, skill, &pending, index, &struck);
            }
            Step::Area(index, at) => {
                let helped = support(
                    npcs,
                    visit,
                    (skill, index, Some(pending.action_id)),
                    at.map_or(Spot::Caster(own), Spot::At),
                    None,
                    &mut frames,
                )?;
                let first = &skill.friendly[index];
                if first.after_hit.is_none() {
                    for (index, area) in skill.friendly.iter().enumerate() {
                        if area.after_hit == Some(first.targeting_id) {
                            follow_up(visit, skill, &pending, index, &helped);
                        }
                    }
                }
            }
        }
    }
    Ok(frames)
}

/// Puts the area with place `index` around each of `centers`, its own delay after `first`.
fn follow_up(
    visit: &mut Visit,
    skill: &PlayerSkill,
    first: &PendingSupport,
    index: usize,
    centers: &[Center],
) {
    let speed = visit.attack_speed_multiplier(&skill.categories);
    let delay = scale_ms(skill.friendly[index].delay_ms, speed).max(0) as u64;
    let steps = centers.iter().map(|&center| PendingSupport {
        due_at: first.due_at + Duration::from_millis(delay),
        action_id: first.action_id,
        skill_id: first.skill_id,
        step: Step::Area(index, Some(center)),
    });
    visit.combat.pending_support.extend(steps);
}

/// Where the enemies stand that `strike` finds around `own`.
fn struck(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
    (skill, action_id): (&PlayerSkill, u32),
    strike: &FriendlyStrike,
    own: Center,
) -> Vec<Center> {
    let reached = catalog.passive_skill_reach(&visit.active_passivity_ids(), &skill.categories);
    let found = if strike.locked {
        locked_enemies(
            npcs,
            visit,
            action_id,
            own.xyz,
            reached.of(strike.area.radius),
        )
    } else {
        let reach = Reach::authored(&[strike.area], reached);
        placed::touched(npcs, visit, &reach, (own.xyz, own.heading))
    };
    found
        .into_iter()
        .map(|(xyz, heading)| Center { xyz, heading })
        .collect()
}

/// The enemies the server let the caster lock on, as far as they are within `range`.
fn locked_enemies(
    npcs: &WorldNpcs,
    visit: &Visit,
    action_id: u32,
    from: [f32; 3],
    range: f32,
) -> Vec<([f32; 3], i16)> {
    let locks = &visit.combat.fired_locks;
    let locked = |target| locks.holds(Some(action_id), target);
    let space = visit.world_space();
    let mut found: Vec<_> = {
        let registry = npcs.lock();
        let held = locks.targets.iter().filter(|&&id| locked(id));
        let bodies = held.filter_map(|&id| registry.npc_body(space, id));
        bodies
            .map(|(at, facing, radius)| ((at, facing), radius))
            .collect()
    };
    let online = visit.online().lock();
    found.extend(
        online
            .duel_opponent(visit.character().Id)
            .filter(|opponent| opponent.targetable() && locked(opponent.game_id()))
            .map(|opponent| {
                let at = opponent.place(Instant::now());
                ((at, opponent.heading), crate::npcs::PLAYER_BODY.0)
            }),
    );
    found
        .into_iter()
        .filter(|&((at, _), radius)| (at[0] - from[0]).hypot(at[1] - from[1]) <= range + radius)
        .map(|(place, _)| place)
        .collect()
}

/// Gives what an area of `skill` holds to those it reaches; returns where they stand. With
/// `before`, nobody gets it twice from one with a positive ID.
pub(super) fn support(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    (skill, index, action_id): (&PlayerSkill, usize, Option<u32>),
    spot: Spot,
    before: Option<&mut Reached>,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<Vec<Center>> {
    let mut area = skill.friendly[index].clone();
    // Glyphs let it reach farther, like a strike.
    let farther = visit.skill_reach(&skill.categories);
    area.area.radius = farther.of(area.area.radius);
    let area = &area;
    let order = tera_assets::friendly_rule(skill.template_id, skill.skill_id).order;
    let mut targets = reached(visit, action_id, area, order, spot);
    let mut most = area.area.max_targets.max(0) as usize;
    if let Some(before) = before {
        // Its number of targets counts for the whole life of the projectile.
        let used = before.iter().filter(|&&(area, _)| area == index).count();
        targets.retain(|target| !before.contains(&(index, target.id)));
        if most > 0 {
            targets.truncate(most.saturating_sub(used));
        }
        before.extend(targets.iter().map(|target| (index, target.id)));
        most = 0;
    }
    if most > 0 {
        targets.truncate(most);
    }
    let ids: Vec<i32> = targets.iter().map(|target| target.id).collect();
    if area.side == FriendlySide::Dead {
        raise(visit, skill, &ids)?;
        return Ok(Vec::new());
    }
    if let Some(what) = tera_assets::cleanse(skill.template_id, skill.skill_id, area.targeting_id) {
        cleanse_all(visit, what, &ids, frames)?;
    }
    if !ids.is_empty() && (area.area.hp_change.is_some() || area.mp > 0) {
        restore(npcs, visit, (skill, area), &ids, frames)?;
    }
    bless(visit, (skill, area), &ids, frames)?;
    if let Some(action_id) = action_id.filter(|_| !skill.hurts()) {
        glyphs_help(visit, &skill.categories, &ids, action_id, frames)?;
    }
    if let Some(amount) = tera_assets::support_aggro(skill.template_id, skill.skill_id) {
        let amount = amount * visit.stat_sheet().get(crate::stat_sheet::Stat::Threat);
        let (own_id, space) = (visit.character().Id, visit.world_space());
        for target in &targets {
            let helped = (target.id, target.body.center);
            npcs.lock()
                .record_support_aggro(space, own_id, helped, amount);
        }
    }
    Ok(targets
        .into_iter()
        .map(|target| Center {
            xyz: target.body.center,
            heading: target.heading,
        })
        .collect())
}

/// Offers the dead `targets` the resurrection of `skill`; returns whom it asked.
fn raise(visit: &Visit, skill: &PlayerSkill, targets: &[i32]) -> io::Result<Vec<i32>> {
    let Some(mut offer) = tera_assets::resurrection(skill.template_id, skill.skill_id) else {
        return Ok(Vec::new());
    };
    if let Some(share) = visit.resurrection_share(&skill.categories) {
        (offer.hp, offer.mp) = (share, share);
    }
    let mut online = visit.online().lock();
    let mut asked = Vec::new();
    for &target in targets {
        if offer_resurrection(&mut online, target, &visit.character().Name, offer)? {
            asked.push(target);
        }
    }
    Ok(asked)
}

/// The end of the scroll with the common skill `skill_id`: offers a dead player before the
/// reader to get up. Returns whom it asked.
pub(crate) fn raise_by_scroll(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    skill_id: u32,
) -> io::Result<Option<i32>> {
    let Some(skill) = catalog.combat.player_skill(COMMON_TEMPLATE, skill_id) else {
        return Ok(None);
    };
    let own = Center {
        xyz: visit.location().1,
        heading: visit.heading(),
    };
    let order = tera_assets::friendly_rule(skill.template_id, skill.skill_id).order;
    for area in &skill.friendly {
        let targets = reached(visit, None, area, order, Spot::Caster(own));
        let most = area.area.max_targets.max(1) as usize;
        let ids: Vec<i32> = targets.iter().take(most).map(|target| target.id).collect();
        if let Some(&asked) = raise(visit, skill, &ids)?.first() {
            return Ok(Some(asked));
        }
    }
    Ok(None)
}

/// Takes back what [`raise_by_scroll`] offered `target`.
pub(crate) fn withdraw_resurrection(visit: &Visit, target: i32) {
    if let Some(player) = visit.online().lock().players.get_mut(&target) {
        player.resurrection = None;
    }
}

/// Takes `what` off the player.
pub(crate) fn cleanse(visit: &mut Visit, what: &Cleanse) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = visit.cleanse(what)?;
    if what.reactions {
        frames.extend(reactions::ended_by_ally(visit)?);
    }
    Ok(frames)
}

/// Takes `what` off `targets`.
fn cleanse_all(
    visit: &mut Visit,
    what: &'static Cleanse,
    targets: &[i32],
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let (own_id, space) = (visit.character().Id, visit.world_space());
    for &target in targets {
        if target == own_id {
            frames.extend(cleanse(visit, what)?);
        } else if let Some(target) = visit.online().lock().players.get(&target) {
            let _ = target.work_mailbox.try_send(WorkEvent::Cleanse {
                space,
                cleanse: what,
            });
        }
    }
    Ok(())
}

/// What the glyphs of the caster add when a skill with `categories` has reached `targets`: for the
/// caster, and for each of them, once for a use of the skill.
pub(super) fn glyphs_help(
    visit: &mut Visit,
    categories: &[i32],
    targets: &[i32],
    action_id: u32,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let mut glyphs = visit.glyphs_without_a_blow(categories);
    for triggers in [&mut glyphs.own, &mut glyphs.theirs] {
        // One that wants a monster or an opponent has nothing here.
        triggers.retain(|trigger| trigger.other.is_none());
    }
    let own_id = visit.character().Id;
    let mut roll = SplitMix((u64::from(action_id) << 32) ^ visit.game_id());
    let once = Some(action_id);
    for &target in targets {
        // Numbers of characters and of monsters do not meet.
        let key = target as u64;
        for trigger in &glyphs.own {
            if visit.holds_for(trigger)
                && visit.combat.may_judge(trigger.passivity, true, once, key)
            {
                frames.extend(visit.fire_triggers([*trigger], categories, &mut roll)?);
            }
        }
        for trigger in &glyphs.theirs {
            if !visit.combat.may_judge(trigger.passivity, true, once, key)
                || !visit.combat.trigger_fires(trigger, &mut roll)
            {
                continue;
            }
            if target == own_id {
                frames.extend(visit.receive_from_skill(trigger.abnormality, categories)?);
            } else {
                send_support(visit, target, trigger.abnormality, categories);
            }
        }
    }
    if !targets.is_empty() && !glyphs.restores.is_empty() {
        for restore in &mut glyphs.restores {
            restore.once = true;
        }
        let keys: Vec<u64> = targets.iter().map(|&id| id as u64).collect();
        // Nothing is known of them, and the glyphs that work here ask for nothing.
        let reached = crate::passive_conditions::LandedHit {
            attack: crate::passive_conditions::Attack::of(categories),
            target_held: Vec::new(),
            killed: false,
        };
        let reached = vec![reached; keys.len()];
        frames.extend(visit.restore_on_hit(&glyphs.restores, &keys, &reached, once)?);
    }
    Ok(())
}

/// Gives abnormality `id` to the character and the living of its party within `radius` of
/// `center`.
pub(crate) fn give_party(
    visit: &mut Visit,
    id: u32,
    (center, radius): ([f32; 3], f32),
    categories: &[i32],
) -> io::Result<Vec<Vec<u8>>> {
    let near = |at| tera_datacenter::distance_squared(center, at) <= radius * radius;
    let mates: Vec<i32> = {
        let mates = visit.party_teammates_in_space();
        let online = visit.online().lock();
        let there = mates.iter().filter(|mate| {
            let player = online.players.get(&mate.id);
            mate.alive && player.is_some_and(|player| near([player.x, player.y, player.z]))
        });
        there.map(|mate| mate.id).collect()
    };
    for mate in mates {
        send_support(visit, mate, id, categories);
    }
    if visit.vitals().hp > 0 && near(visit.location().1) {
        return visit.receive_from_skill(id, categories);
    }
    Ok(Vec::new())
}

/// Sends abnormality `id` of a skill with `categories` to the player `target`.
fn send_support(visit: &Visit, target: i32, id: u32, categories: &[i32]) {
    let Some((duration_ms, links, potency)) = visit.support_for_ally(id, categories) else {
        return;
    };
    let space = visit.world_space();
    if let Some(target) = visit.online().lock().players.get(&target) {
        let _ = target.work_mailbox.try_send(WorkEvent::Support {
            space,
            id,
            duration_ms,
            links,
            potency,
        });
    }
}

/// What the glyphs add to a skill that gives its caster something. One that hurts somebody has it
/// with its hits, and not when it misses.
pub(super) fn glyphs_help_caster(
    visit: &mut Visit,
    skill: &PlayerSkill,
    action_id: u32,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    if skill.hurts() {
        return Ok(());
    }
    let own_id = visit.character().Id;
    glyphs_help(visit, &skill.categories, &[own_id], action_id, frames)
}

/// Gives the abnormalities of `area` to `targets`.
fn bless(
    visit: &mut Visit,
    (skill, area): (&PlayerSkill, &FriendlyArea),
    targets: &[i32],
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    if targets.is_empty() {
        return Ok(());
    }
    let (own_id, space) = (visit.character().Id, visit.world_space());
    for &id in &area.abnormalities {
        let Some((duration_ms, links, potency)) = visit.support_for_ally(id, &skill.categories)
        else {
            continue;
        };
        for &target in targets {
            if target == own_id {
                // Its own area may give the caster the same.
                let has = |own: &SelfAbnormality| own.abnormality_id == id;
                if !skill.self_abnormalities.iter().any(has) {
                    frames.extend(visit.receive_from_skill(id, &skill.categories)?);
                }
            } else if let Some(target) = visit.online().lock().players.get(&target) {
                let _ = target.work_mailbox.try_send(WorkEvent::Support {
                    space,
                    id,
                    duration_ms,
                    links: links.clone(),
                    potency,
                });
            }
        }
    }
    Ok(())
}

/// Restores the HP and MP of `area` to `targets`.
fn restore(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    (skill, area): (&PlayerSkill, &FriendlyArea),
    targets: &[i32],
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let skill_id = encode_action_skill_id(skill.skill_id);
    let healer = visit.healer(&skill.categories);
    let critical = visit.critical_heal(skill, area, &healer);
    let (own_id, own_gid, space) = (visit.character().Id, visit.game_id(), visit.world_space());
    let template_id = visit.template_id();
    let mp = (f64::from(area.mp) * visit.given_mp_scale(&skill.categories)) as i32;
    let fixed_aggro = tera_assets::support_aggro(skill.template_id, skill.skill_id);
    let mut threat = Vec::new();
    for &id in targets {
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
        // The healed player's passivities (110) count in the same sum as the healer's.
        let healer = Healer {
            bonus: healer.bonus + target.incoming_stats.healing_share,
            ..healer
        };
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
        // Most skills have a fixed amount instead.
        if gained_hp > 0 && fixed_aggro.is_none() {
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

/// The players `area` reaches, in the order it takes them. Their number is not limited yet.
fn reached(
    visit: &Visit,
    action_id: Option<u32>,
    area: &FriendlyArea,
    order: FriendlyOrder,
    spot: Spot,
) -> Vec<Candidate> {
    let own_id = visit.character().Id;
    let itself = area.side == FriendlySide::Caster;
    let dead = area.side == FriendlySide::Dead;
    let center = spot.center();
    let party = visit.party_members();
    let (space, now) = (visit.world_space(), Instant::now());
    let mut found: Vec<Candidate> = {
        let online = visit.online().lock();
        let opponent = online.duel_opponent(own_id).map(|player| player.id);
        online
            .players
            .within(space)
            .filter(|player| {
                (if dead {
                    player.hp <= 0
                } else {
                    player.targetable()
                }) && Some(player.id) != opponent
                    && if itself || player.id == own_id {
                        player.id == own_id && !area.others_only
                    } else {
                        dead || area.side == FriendlySide::Allies || party.contains(&player.id)
                    }
                    && (!area.locked || visit.combat.fired_locks.holds(action_id, player.game_id()))
            })
            .map(|player| Candidate::new(player, center, party.contains(&player.id), now))
            .collect()
    };
    let zone = space.zone_id();
    // Around the caster its own area always holds it.
    if !(itself && matches!(spot, Spot::Caster(_))) {
        found.retain(|candidate| {
            let body = candidate.body;
            reaches(zone, area, spot.nearest(body.center), body)
        });
    }
    found.sort_by(|a, b| {
        // With too many allies the own party comes first.
        b.in_party
            .cmp(&a.in_party)
            .then_with(|| a.key(order).total_cmp(&b.key(order)))
    });
    found
}

/// A player an area may reach.
struct Candidate {
    id: i32,
    body: Body,
    heading: i16,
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
            heading: player.heading,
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
    let mut shape = area.area;
    if area.locked && shape.angle == 0.0 {
        // The lock already named the target; only the range is left to check.
        (shape.angle, shape.height) = (360.0, None);
    }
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
    pub(crate) fn healer(&self, categories: &[i32]) -> Healer {
        use crate::stat_sheet::Stat;
        let sheet = self.stat_sheet();
        let class = self.character().Class;
        Healer {
            heal_power: sheet.get(Stat::HealPower) * self.heal_power_scale(categories),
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
            target_down: false,
            target_airborne: false,
            critical: false,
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
