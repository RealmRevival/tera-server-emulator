// SPDX-License-Identifier: AGPL-3.0-only
//! Monsters that hits knock down or stagger.

use super::*;
use crate::{
    damage::Roll,
    game::reactions::{self, CUT_BY_CHOICE, CUT_BY_REACTION, Cause, Odds, Reaction, Slide, WEAR},
    online::Push,
    stat_sheet::Stat,
};
use tera_datacenter::{AreaReaction, NpcSize, SkillArea};

/// How worn an NPC is by reactions of one sort.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Wear {
    points: f64,
    since: Option<Instant>,
}

impl Wear {
    fn left(self, now: Instant) -> f64 {
        self.since.map_or(0.0, |since| {
            reactions::recovered(self.points, now.saturating_duration_since(since))
        })
    }

    fn add(&mut self, now: Instant) {
        self.points = self.left(now) + WEAR;
        self.since = Some(now);
    }
}

/// A reaction an NPC has just begun.
pub struct NpcReaction {
    pub reaction: Reaction,
    /// Where it stands.
    pub at: [f32; 3],
    /// The end of the attack it interrupted, for the viewers.
    pub interruption: Option<Vec<u8>>,
}

impl SpawnedNpc {
    /// The stagger or knockdown under way.
    pub(super) fn reacting(&self, now: Instant) -> Option<&Reaction> {
        self.reaction.as_ref().filter(|it| it.is_running(now))
    }

    pub(super) fn is_staggered(&self, now: Instant) -> bool {
        self.reacting(now).is_some_and(|it| !it.knockdown)
    }

    /// What the conditions of skills may ask of it.
    pub(super) fn subject<'a>(
        &self,
        now: Instant,
        catalog: Option<&'a RuntimeCatalog>,
    ) -> crate::game::target_condition::Subject<'a> {
        crate::game::target_condition::Subject {
            npc: Some(self.template.key),
            health: self.health_ratio(),
            running: self.running(now).collect(),
            staggered: self.is_staggered(now),
            catalog,
        }
    }

    pub(super) fn is_down(&self, now: Instant) -> bool {
        self.reacting(now).is_some_and(|it| it.knockdown)
    }

    /// Whether any reaction holds the NPC, in the air or on the ground.
    pub(super) fn in_reaction(&self, now: Instant) -> bool {
        self.reacting(now).is_some() || self.air_reaction.is_some_and(|air| air.is_active(now))
    }

    fn is_held(&self, now: Instant, catalog: &RuntimeCatalog) -> bool {
        self.abnormalities
            .iter()
            .any(|&(id, until)| until > now && crate::game::landing::holds(catalog, id))
    }

    /// Whether what the NPC does, or an earlier reaction, protects it from every push.
    fn withstands(&self, area: &AreaReaction, ignores_protection: bool, now: Instant) -> bool {
        // Large ones keep their protection against every skill.
        if ignores_protection && self.template.size != NpcSize::Large {
            return false;
        }
        self.reaction
            .is_some_and(|it| it.protects(now) && !Slide::may_cut(area, Some(&it)))
            || self.active_attack.as_ref().is_some_and(|attack| {
                let window = &attack.guard(self.template.key).no_reaction;
                let elapsed = attack.skill_time(now);
                u64::from(window.start) < elapsed && elapsed < u64::from(window.end)
            })
    }

    /// The odds of a reaction with `rate` that a player's hit causes; `mini` for a stagger.
    fn reaction_odds(
        &self,
        catalog: &RuntimeCatalog,
        push: &Push<'_>,
        rate: f32,
        mini: bool,
        now: Instant,
    ) -> Odds {
        let key = self.template.key;
        let own = tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id);
        let guard = self.active_attack.as_ref().and_then(|attack| {
            let guard = attack.guard(key);
            guard
                .resists_at(attack.skill_time(now) as i64)
                .then_some(guard)
        });
        let resistance = match (guard, mini) {
            (Some(guard), false) => guard.basic_resistance,
            (Some(guard), true) => guard.mini_resistance,
            (None, false) => own.basic_resistance,
            (None, true) => own.mini_resistance,
        };
        Odds {
            rate: f64::from(rate),
            resistance,
            strength: push.strength,
            balance: self.stat_sheet(now, catalog).get(Stat::Balance),
            levels: (push.level, self.template.level),
            size: push.size,
            grade: 0.0,
            direction: 1.0,
            shift: push.shift,
            worn: self.wear[usize::from(mini)].left(now),
            taken: reactions::reactions_taken(
                catalog,
                self.abnormalities
                    .iter()
                    .filter(|&&(_, until)| until > now)
                    .map(|&(id, _)| (id, self.abnormality_stacks(id))),
                push.categories,
            ),
        }
    }

    /// Whether the push throws the NPC down.
    fn falls(
        &self,
        catalog: &RuntimeCatalog,
        push: &Push<'_>,
        now: Instant,
        roll: &mut impl Roll,
    ) -> bool {
        let ignores = push.area.ignores_protection && self.template.size != NpcSize::Large;
        let (rate, _) = push.area.rates(Some(self.template.size));
        if push.area.basic_motion == 0 || self.withstands(push.area, ignores, now) {
            return false;
        }
        if ignores {
            return true;
        }
        let key = self.template.key;
        let own = tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id);
        // No skill of a player fills the gauge; one without room is always full.
        rate > 0.0
            && (own.gauge_max == 0
                || self
                    .reaction_odds(catalog, push, rate, false, now)
                    .happens(roll))
    }

    /// Whether the push staggers the NPC, which nothing else may hold.
    fn staggers(
        &self,
        catalog: &RuntimeCatalog,
        push: &Push<'_>,
        now: Instant,
        roll: &mut impl Roll,
    ) -> bool {
        let (_, rate) = push.area.rates(Some(self.template.size));
        push.area.mini_motion > 0
            && rate > 0.0
            && (!self.in_reaction(now) || Slide::may_cut(push.area, self.reacting(now)))
            && !self.is_held(now, catalog)
            && !self.withstands(push.area, push.area.ignores_protection, now)
            && self
                .reaction_odds(catalog, push, rate, true, now)
                .happens(roll)
    }

    /// Lets another target than before cut what the NPC is doing, unless it may go on, and
    /// starts the work it has for a new target.
    pub(super) fn heed_new_target(&mut self, online: &Online, now: Instant) {
        let taunted = std::mem::take(&mut self.combat_ai.taunted);
        if !std::mem::take(&mut self.combat_ai.new_target)
            || self.in_reaction(now)
            || self.combat_ai.keeps_walking()
        {
            return;
        }
        // A taunt also cuts works that go on for any other target.
        let profile = self.template.behavior.combat_ai.as_ref();
        let cut_by_taunt = taunted && profile.is_some_and(|profile| !profile.ignores_new_target);
        if !self.combat_ai.keeps_on() || cut_by_taunt {
            self.stop_acting(online, now);
        } else if self.active_attack.is_some() || self.combat_ai.is_busy() {
            return;
        }
        let target = self.aggro_target.and_then(|id| online.players.get(&id));
        if let Some(player) = target
            && let Some(work) = self.work_for_new_target([player.x, player.y])
        {
            self.combat_ai.start_at_once(work);
            self.next_attack_at = None;
        }
    }

    /// Starts the work that takes the place of everything when the fight has lasted long enough.
    /// A reaction puts it off.
    pub(super) fn heed_the_time(&mut self, online: &Online, now: Instant) {
        if self.in_reaction(now) {
            return;
        }
        let cuts = self.template.behavior.combat_ai.as_ref();
        let cuts = cuts.map_or(&[][..], |profile| &profile.cuts);
        if let Some(work) = self.combat_ai.due_cut(cuts, now) {
            self.stop_acting(online, now);
            self.combat_ai.start_at_once(work);
            self.next_attack_at = None;
        }
    }

    /// Starts the work it has against players who only run (`CounterFlee`), in place of its walk.
    pub(super) fn heed_a_runner(&mut self, online: &Online, target: i32, now: Instant) {
        let Some(player) = online.players.get(&target) else {
            return;
        };
        let used_skill_at = player.recent_skills.back().map(|used| used.started);
        let Some(rule) = self.answer_to_a_runner(target, used_skill_at, now) else {
            return;
        };
        self.stop_acting(online, now);
        if rule.to_anger {
            self.rage_at_once(now);
            self.show_state(online, crate::online::game_id(target));
        }
        self.combat_ai.start_at_once(rule.work);
        self.next_attack_at = None;
    }

    /// Breaks off attack, chain and scripted move by its own choice.
    fn stop_acting(&mut self, online: &Online, now: Instant) {
        if let Some(end) = self.interrupt(now, CUT_BY_CHOICE) {
            self.broadcast(online, &end);
            self.next_attack_at = None;
        }
        self.combat_ai.moving = None;
        self.combat_ai.following = None;
        self.combat_ai.patience.walking_since = None;
    }

    /// Breaks off the running attack where the NPC stands, with the rest of its chain, and tells
    /// how.
    pub(super) fn interrupt(&mut self, now: Instant, kind: u32) -> Option<Vec<u8>> {
        self.combat_ai.cut_chain();
        let attack = self.drop_attack()?;
        self.xyz = crate::game::terrain::walk_reachable(
            self.space.zone_id(),
            self.xyz,
            attack.position_at(now),
            true,
        )
        .end;
        S_ACTION_END {
            GameId: self.game_id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Heading: self.heading,
            TemplateId: self.template.key.skill_lender().template_id,
            SkillId: attack.skill_id,
            Type: kind,
            ActionId: attack.action_id,
        }
        .encode()
        .ok()
    }

    /// Carries a knocked down NPC to where it lands and ends a reaction that is over. `true`
    /// while it holds the NPC.
    pub(super) fn advance_reaction(&mut self, online: &Online, now: Instant) -> bool {
        let Some(reaction) = self.reaction else {
            return false;
        };
        if reaction.is_running(now) {
            return true;
        }
        self.reaction = None;
        if let Ok(end) = (S_ACTION_END {
            GameId: self.game_id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Heading: self.heading,
            TemplateId: self.template.key.skill_lender().template_id,
            SkillId: reaction.skill_id,
            ActionId: reaction.id,
            ..Default::default()
        })
        .encode()
        {
            self.broadcast(online, &end);
        }
        false
    }
}

impl NpcRegistry {
    /// The stagger or knockdown a living NPC is in.
    /// The abnormalities of a living NPC.
    pub fn abnormality_ids(&self, npc_id: u64) -> Vec<u32> {
        let now = Instant::now();
        let held = self.npcs.get(&npc_id).filter(|npc| npc.alive);
        let held = held.iter().flat_map(|npc| &npc.abnormalities);
        held.filter(|(_, until)| *until > now)
            .map(|&(id, _)| id)
            .collect()
    }

    pub fn reaction_kind(&self, space: WorldSpace, npc_id: u64) -> Option<reactions::ReactionKind> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive)
            .then(|| npc.reacting(Instant::now()).map(Reaction::kind))
            .flatten()
    }
}

/// How far a chain reaches.
pub const CHAIN_REACH: f32 = 1_000.0;
/// How near to the place the way of whom it pulls must lead.
pub const CHAIN_NEAR: f32 = 15.0;

/// Where a chain leaves an NPC, and whether it moved it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dragged {
    pub at: [f32; 3],
    pub heading: i16,
    pub moved: bool,
}

/// How the first of `areas` that touches `body` pushes it; without areas, `fallback` does.
pub fn area_reaction(
    areas: &[SkillArea],
    origin: [f32; 3],
    heading: i16,
    body: crate::game::hit_area::Body,
    fallback: Option<tera_datacenter::AreaReaction>,
) -> Option<tera_datacenter::AreaReaction> {
    let facing = crate::game::hit_area::facing(heading);
    if areas.is_empty() {
        return fallback;
    }
    areas
        .iter()
        .find(|area| crate::game::hit_area::touches(area, facing, origin, body))
        .map_or(fallback, |area| area.reaction)
}

/// Where a slide or a throw `from → to` that ends at `clear(to)` leaves an NPC whose fight began at `home` and that
/// may stray as far as `leash_sq` says: past that it would forget the fight and go home, so it
/// ends there (an emulator choice).
pub(super) fn within_leash(
    (home, leash_sq): ([f32; 3], f32),
    from: [f32; 3],
    to: [f32; 3],
    clear: impl Fn([f32; 3]) -> [f32; 3],
) -> [f32; 3] {
    let within = |at| dist_sq_2d(home, at) <= leash_sq;
    let end = clear(to);
    if within(end) {
        return end;
    }
    let (mut best, mut near, mut far) = (from, 0.0, 1.0);
    for _ in 0..8 {
        let share = (near + far) * 0.5;
        let end = clear(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share));
        if within(end) {
            (best, near) = (end, share);
        } else {
            far = share;
        }
    }
    best
}

impl NpcRegistry {
    /// The hit body of a living NPC.
    pub fn hit_body(&self, space: WorldSpace, npc_id: u64) -> Option<crate::game::hit_area::Body> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive).then(|| npc.body())
    }

    /// Whether a chain could move the living NPC: large ones stay where they are. `None` when
    /// there is none to chain.
    pub fn can_be_dragged(&self, space: WorldSpace, npc_id: u64) -> Option<bool> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive)
            .then(|| npc.template.size != NpcSize::Large && !npc.template.obstacle)
    }

    /// Whether somebody can switch places with the NPC. `None` when there is none.
    pub fn gives_way(&self, space: WorldSpace, npc_id: u64) -> Option<bool> {
        let boss = self.npcs.get(&npc_id)?.template.is_boss;
        Some(self.can_be_dragged(space, npc_id)? && !boss)
    }

    /// Puts the living NPC at `place`; returns where it looks.
    pub fn place_at(&mut self, space: WorldSpace, npc_id: u64, place: [f32; 3]) -> Option<i16> {
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive {
            return None;
        }
        npc.moving_speed = None;
        npc.xyz = place;
        Some(npc.heading)
    }

    /// Drags the NPC `to` a place, if it is stunned or in a reaction and nothing is in the way;
    /// otherwise it stays. `None` when it is gone.
    pub fn drag(&mut self, space: WorldSpace, npc_id: u64, to: [f32; 3]) -> Option<Dragged> {
        let movable = self.can_be_dragged(space, npc_id)?;
        let catalog = self.catalog.clone()?;
        let now = Instant::now();
        let npc = self.npcs.get(&npc_id)?;
        let stay = Dragged {
            at: npc.xyz,
            heading: npc.heading,
            moved: false,
        };
        let held = npc.current_effects(now, &catalog).stunned || npc.reacting(now).is_some();
        let from = npc.xyz;
        if !movable || !held || dist_sq_3d(from, to) > CHAIN_REACH * CHAIN_REACH {
            return Some(stay);
        }
        let home = (npc.home(), npc.leash_sq());
        let (body, zone) = (Self::npc_displacement_body(npc), npc.space.zone_id());
        let end = within_leash(home, from, to, |to| {
            let clear = self.stop_at_obstacles(space, Some(npc_id), body, from, to);
            crate::game::terrain::walk_reachable(zone, from, clear, false).end
        });
        let off = (end[0] - to[0]).hypot(end[1] - to[1]);
        if off > CHAIN_NEAR {
            return Some(stay);
        }
        let npc = self.npcs.get_mut(&npc_id)?;
        npc.moving_speed = None;
        npc.xyz = end;
        Some(Dragged {
            at: end,
            moved: true,
            ..stay
        })
    }

    /// Rolls whether a player's hit throws the NPC down (or, for `mini`, staggers it) and starts
    /// the reaction. An NPC in the air reacts to nothing of the kind.
    pub fn react(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        push: &Push<'_>,
        mini: bool,
        roll: &mut impl Roll,
    ) -> Option<NpcReaction> {
        let catalog = self.catalog.clone()?;
        let now = Instant::now();
        let npc = self
            .npcs
            .get_mut(&npc_id)
            .filter(|npc| npc.space == space && npc.alive && npc.can_be_attacked())?;
        let key = npc.template.key;
        if tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id).immune
            || npc.immunity(now, &catalog).blocks_reactions()
            || npc.air_reaction.is_some_and(|air| air.is_active(now))
        {
            return None;
        }
        let motion = if mini {
            npc.staggers(&catalog, push, now, roll)
                .then_some(push.area.mini_motion)
        } else {
            npc.falls(&catalog, push, now, roll)
                .then(|| reactions::basic_motion(push.area, roll))
        }?;
        let body = *catalog.combat.reaction(true, npc.template.body, motion)?;
        let interruption = npc.interrupt(now, CUT_BY_REACTION);
        let (at, size, fixed) = (npc.xyz, npc.template.size, npc.template.obstacle);
        let home = (npc.home(), npc.leash_sq());
        // Where it lands is settled at once, as for a throw into the air.
        let (footprint, zone) = (Self::npc_displacement_body(npc), npc.space.zone_id());
        let clear = |registry: &Self, from, to| {
            let clear = registry.stop_at_obstacles(space, Some(npc_id), footprint, from, to);
            crate::game::terrain::walk_reachable(zone, from, clear, false).end
        };
        let strike = (push.from, push.heading);
        let open = |registry: &Self, from, to| {
            within_leash(home, from, to, |to| clear(registry, from, to))
        };
        // Fixed objects stay where they are (an emulator choice).
        let slide = (!fixed)
            .then(|| {
                reactions::slide(push.area, motion, Some(size), at, strike, |from, to| {
                    open(self, from, to)
                })
            })
            .flatten();
        let npc = self.npcs.get_mut(&npc_id)?;
        npc.moving_speed = None;
        npc.wear[usize::from(mini)].add(now);
        let reaction = Reaction::new(
            &tera_datacenter::BodyReaction {
                distance: body.distance * npc.template.scale,
                ..body
            },
            &Cause {
                id: push.id,
                knockdown: !mini,
                at,
                heading: npc.heading,
                from: push.from,
                attacker_heading: push.heading,
                direction: push.area.direction,
                by: Default::default(),
                slide,
            },
            now,
        );
        npc.heading = reaction.heading;
        npc.reaction = Some(reaction);
        npc.reaction_began(reaction.kind() as i32, now, &catalog);
        npc.next_attack_at = npc.next_attack_at.max(Some(reaction.ends));
        let landing = match slide {
            Some(slide) => slide.to,
            None => open(self, at, reaction.destination()),
        };
        if let Some(npc) = self.npcs.get_mut(&npc_id) {
            npc.xyz = landing;
        }
        Some(NpcReaction {
            reaction,
            at,
            interruption,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_ends_at_the_leash() {
        let home = ([0.0; 3], 1_000.0_f32.powi(2));
        let slide = |from, to| within_leash(home, from, to, |to| to);
        let (near, far) = ([900.0, 0.0, 0.0], [1_300.0, 0.0, 0.0]);
        // 400 units out, of which 100 are left.
        let end = slide(near, far);
        assert!((998.0..=1_000.0).contains(&end[0]), "{end:?}");
        assert_eq!(slide(near, [990.0, 0.0, 0.0]), [990.0, 0.0, 0.0]);
        // Back home it may go from anywhere, farther away it may not.
        assert_eq!(slide(far, near), near);
        assert_eq!(slide(far, [1_400.0, 0.0, 0.0]), far);
        // The wall comes first.
        let walled = within_leash(home, near, far, |_| [950.0, 0.0, 0.0]);
        assert_eq!(walled, [950.0, 0.0, 0.0]);
    }
}
