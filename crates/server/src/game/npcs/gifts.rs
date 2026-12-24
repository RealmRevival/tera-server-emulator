// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities NPC skills give to their caster and its side, or take off them: shields, rage,
//! marks.
//!
//! Monsters stand on one side, villagers and players on the other. A party is the one of the
//! territory data.

use super::{fights::NpcIndex, *};
use crate::{
    game::{hit_area, target_condition::Subject},
    online::WorkEvent,
};
use tera_assets::{Removal, TargetCondition};
use tera_datacenter::{NpcGift, OwnSide};

/// A gift of a running skill.
#[derive(Clone)]
pub(super) struct DueGift {
    pub(super) at: Instant,
    pub(super) gift: NpcGift,
    /// What its area asks of whom it reaches.
    pub(super) condition: Option<&'static TargetCondition>,
    /// What it takes off them first.
    pub(super) removals: &'static [Removal],
    /// Whom this cast has reached already.
    pub(super) reached: Reached,
}

/// Whom a cast has reached, by the ID of the targeting.
pub(super) type Reached = Arc<parking_lot::Mutex<HashSet<(u32, Receiver)>>>;

/// What the skill of an NPC left to do for others, carried out after the NPC pass.
pub(super) enum Aftermath {
    /// The skill gives something, from where its caster stood.
    Gift {
        due: Box<DueGift>,
        origin: [f32; 3],
        heading: i16,
    },
    /// The skill calls members of its caster's party, aiming at this player.
    Call(&'static tera_assets::SkillCall, i32),
    /// The skill is over, or was cut short; its categories.
    SkillEnded(Vec<i32>),
}

/// The NPCs of each space.
/// Who may get a gift.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Receiver {
    Npc(u64),
    Player(i32),
}

impl DueGift {
    /// Every time the skill (zone, template, skill) gives `gift`, at `pace` since `start`. All
    /// gifts of a cast share `reached`.
    pub(super) fn all<'a>(
        skill: (u16, u32, u32),
        gift: &'a NpcGift,
        start: Instant,
        pace: impl Fn(u64) -> u64 + 'a,
        reached: &Reached,
    ) -> impl Iterator<Item = Self> + 'a {
        let place = gift.area.place;
        let condition = place.and_then(|place| tera_assets::npc_target_condition(skill, place));
        let reached = reached.clone();
        let removals = place.map_or(&[][..], |at| tera_assets::npc_skill_removals(skill, at));
        times(gift).map(move |ms| Self {
            at: start + Duration::from_millis(pace(u64::from(ms))),
            gift: gift.clone(),
            condition,
            removals,
            reached: reached.clone(),
        })
    }

    /// The part of its reach that counts once per cast.
    fn once(&self, receiver: Receiver) -> Option<(u32, Receiver)> {
        let id = self.gift.targeting_id;
        (id > 0).then_some((id, receiver))
    }

    /// The `gifts` of a cast in time, the first one last; those of one moment stay in the order
    /// of the skill.
    pub(super) fn of(
        skill: (u16, u32, u32),
        gifts: &[NpcGift],
        start: Instant,
        pace: impl Fn(u64) -> u64 + Copy,
    ) -> Vec<Self> {
        let reached = Reached::default();
        let mut due: Vec<_> = gifts
            .iter()
            .flat_map(|gift| Self::all(skill, gift, start, pace, &reached))
            .collect();
        due.sort_by_key(|due| due.at);
        due.reverse();
        due
    }

    /// The areas of one targeting choose whom they reach together.
    fn moment(&self) -> (Instant, Option<u32>) {
        (
            self.at,
            self.gift.area.place.map(|(targeting, _)| targeting),
        )
    }
}

/// When `gift` is given, in milliseconds of the skill. A repetition without an end goes on until
/// the skill is over.
fn times(gift: &NpcGift) -> impl Iterator<Item = u32> + use<> {
    let (first, step, until) = (gift.delay_ms, gift.interval_ms, gift.until_ms);
    let again = step > 0;
    (0u32..)
        .map(move |round| first.saturating_add(round.saturating_mul(step.max(1))))
        .take_while(move |&ms| ms == first || again && (until == 0 || ms <= until))
        .take(if again { 600 } else { 1 })
}

/// The skills among `skills` that kill their caster, who has `max_hp`, by an abnormality.
pub(super) fn suicides(
    skills: &[tera_datacenter::NpcAttackSkill],
    max_hp: i64,
    catalog: &RuntimeCatalog,
) -> Vec<u32> {
    let kills = |given: &tera_datacenter::GivenAbnormality| {
        catalog
            .abnormality_hp_on_end(given.abnormality_id)
            .is_some_and(|change| change.amount(max_hp, max_hp, 1) <= -max_hp)
    };
    skills
        .iter()
        .filter(|skill| {
            let mut own = skill.gifts.iter();
            own.any(|gift| {
                gift.side != OwnSide::OtherAllies && gift.abnormalities.iter().any(kills)
            })
        })
        .map(|skill| skill.skill_id)
        .collect()
}

impl SpawnedNpc {
    /// Drops the running attack; abnormalities that last until its end go with it.
    pub(super) fn drop_attack(&mut self) -> Option<ActiveNpcAttack> {
        let attack = self.active_attack.take()?;
        let categories = attack.categories.clone();
        self.aftermath.push(Aftermath::SkillEnded(categories));
        Some(attack)
    }
}

impl NpcRegistry {
    /// Carries out what the skills of this tick left to do.
    pub(super) fn settle_aftermath(&mut self, online: &Online, index: &NpcIndex, now: Instant) {
        let mut casters: Vec<(u64, Vec<Aftermath>)> = self
            .npcs
            .awake_mut()
            .filter(|npc| !npc.aftermath.is_empty())
            .map(|npc| (npc.game_id, std::mem::take(&mut npc.aftermath)))
            .collect();
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        if casters.is_empty() {
            return;
        }
        casters.sort_unstable_by_key(|&(id, _)| id);
        for (caster, list) in casters {
            let mut list = list.into_iter().peekable();
            while let Some(next) = list.next() {
                match next {
                    Aftermath::SkillEnded(categories) => {
                        if let Some(npc) = self.npcs.get_mut(&caster) {
                            npc.skill_ended(&categories, now, &catalog);
                        }
                    }
                    Aftermath::Call(call, aim) => self.answer_call(online, caster, call, aim, now),
                    Aftermath::Gift {
                        due,
                        origin,
                        heading,
                    } => {
                        let moment = due.moment();
                        let mut areas = vec![*due];
                        while let Some(Aftermath::Gift { due, .. }) = list.next_if(|next| {
                            matches!(next, Aftermath::Gift { due, origin: at, .. }
                                if due.moment() == moment && *at == origin)
                        }) {
                            areas.push(*due);
                        }
                        let place = (origin, heading);
                        self.give((online, index), caster, &areas, place, now, &catalog);
                    }
                }
            }
        }
    }

    /// Gives what the areas of one targeting hold.
    fn give(
        &mut self,
        (online, near): (&Online, &NpcIndex),
        caster: u64,
        areas: &[DueGift],
        place: ([f32; 3], i16),
        now: Instant,
        catalog: &RuntimeCatalog,
    ) {
        let Some(npc) = self.npcs.get(&caster) else {
            return;
        };
        if !npc.alive && npc.last_act.is_none() {
            return;
        };
        let (space, encore) = (npc.space, npc.encore);
        let key = npc.template.key;
        let strength = tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id)
            .abnormality_strength;
        let stats = npc.stat_sheet(now, catalog);
        let mut taken: Vec<Receiver> = Vec::new();
        let chosen: Vec<Vec<Receiver>> = areas
            .iter()
            .map(|due| {
                let world = (online, near);
                let found = self.receivers(world, npc, due, place, &taken, (now, catalog));
                taken.extend(&found);
                found
            })
            .collect();
        for (due, receivers) in areas.iter().zip(chosen) {
            for receiver in receivers {
                // What the areas before it gave counts.
                let strikes = due.condition.is_none_or(|asks| {
                    self.subject_of(online, receiver, now, catalog)
                        .is_some_and(|who| who.is_taken(asks) && who.is_struck(asks))
                });
                if !strikes {
                    continue;
                }
                due.reached.lock().extend(due.once(receiver));
                for &(zone, group) in &due.gift.events {
                    if zone == space.zone_id() {
                        self.in_encore(encore, |world| world.queue_group(space, group));
                    }
                }
                for removal in due.removals {
                    self.take_off(online, receiver, removal, (caster, now, catalog));
                }
                for given in &due.gift.abnormalities {
                    let id = given.abnormality_id;
                    let target = match receiver {
                        Receiver::Npc(target) => target,
                        Receiver::Player(player) => {
                            give_player(online, player, id, (key, &stats), catalog);
                            continue;
                        }
                    };
                    self.next_hit_id = self.next_hit_id.wrapping_add(1).max(1);
                    let seed = (u64::from(self.next_hit_id) << 32) ^ caster ^ u64::from(id);
                    let landed = self.apply_skill_abnormality(
                        space,
                        target,
                        &SkillAbnormality {
                            id,
                            landing: Some((given.landing, 1.0)),
                            strength,
                            shift: Default::default(),
                            source: caster,
                            caster_stats: Some(&stats),
                            duration_scale: 1.0,
                            strength_scale: 1.0,
                        },
                        &mut crate::damage::SplitMix(seed),
                    );
                    if let Some(npc) = self.npcs.get(&target) {
                        for frame in landed.frames {
                            npc.broadcast(online, &frame);
                        }
                    }
                }
            }
        }
    }

    fn take_off(
        &mut self,
        online: &Online,
        receiver: Receiver,
        removal: &'static Removal,
        (caster, now, catalog): (u64, Instant, &RuntimeCatalog),
    ) {
        match receiver {
            Receiver::Npc(id) => {
                let by = super::events::Applied {
                    catalog,
                    now,
                    source: caster,
                    caster: None,
                    strength: 1.0,
                };
                if let Some(npc) = self.npcs.get_mut(&id) {
                    for frame in npc.take_off(*removal, by) {
                        npc.broadcast(online, &frame);
                    }
                }
            }
            Receiver::Player(id) => {
                if let Some(player) = online.players.get(&id) {
                    let _ = player.work_mailbox.try_send(WorkEvent::TakeOff(removal));
                }
            }
        }
    }

    fn subject_of<'a>(
        &self,
        online: &Online,
        receiver: Receiver,
        now: Instant,
        catalog: &'a RuntimeCatalog,
    ) -> Option<Subject<'a>> {
        match receiver {
            Receiver::Npc(id) => Some(self.npcs.get(&id)?.subject(now, Some(catalog))),
            Receiver::Player(id) => Some(Subject::player(online.players.get(&id)?, Some(catalog))),
        }
    }

    /// Whom the area of `due` takes from `origin`, without those `taken` before it: the nearest
    /// first, and no more than its most targets.
    fn receivers(
        &self,
        (online, near): (&Online, &NpcIndex),
        caster: &SpawnedNpc,
        due: &DueGift,
        (origin, heading): ([f32; 3], i16),
        taken: &[Receiver],
        (now, catalog): (Instant, &RuntimeCatalog),
    ) -> Vec<Receiver> {
        let gift = &due.gift;
        let free = |receiver: Receiver| {
            !taken.contains(&receiver)
                && due
                    .once(receiver)
                    .is_none_or(|it| !due.reached.lock().contains(&it))
                && due.condition.is_none_or(|asks| {
                    self.subject_of(online, receiver, now, catalog)
                        .is_some_and(|who| who.is_taken(asks))
                })
        };
        if gift.side == OwnSide::Caster {
            let itself = Receiver::Npc(caster.game_id);
            return free(itself).then_some(itself).into_iter().collect();
        }
        let area = hit_area::scaled(gift.area, caster.template.scale);
        let facing = hit_area::facing(heading);
        let party = caster.template.behavior.party.as_ref();
        let in_party = |npc: &SpawnedNpc| {
            npc.game_id == caster.game_id
                || party.is_some_and(|party| {
                    let mut members = party.members.iter();
                    members.any(|member| member.key() == npc.template.key)
                })
        };
        // The index holds the NPCs with players around.
        let near = near.around(caster.side());
        let near = near.filter_map(|(id, _)| self.npcs.get(&id));
        let mut found: Vec<(f32, Receiver)> = near
            .filter(|npc| {
                npc.alive
                    && !npc.returning
                    && npc.template.is_villager == caster.template.is_villager
                    && (gift.side == OwnSide::Allies || npc.game_id != caster.game_id)
                    && (!gift.party || in_party(npc))
                    && hit_area::touches(&area, facing, origin, npc.body())
                    && free(Receiver::Npc(npc.game_id))
            })
            .map(|npc| (dist_sq_3d(origin, npc.xyz), Receiver::Npc(npc.game_id)))
            .collect();
        // What a villager gives reaches players too, if it helps them.
        let helps = |given: &tera_datacenter::GivenAbnormality| {
            catalog.abnormality_is_buff(given.abnormality_id)
        };
        if caster.template.is_villager && !gift.party && gift.abnormalities.iter().all(helps) {
            found.extend(online.players.within(caster.space).filter_map(|player| {
                let xyz = [player.x, player.y, player.z];
                (player.hp > 0
                    && hit_area::touches(&area, facing, origin, combat::player_body(xyz))
                    && free(Receiver::Player(player.id)))
                .then(|| (dist_sq_3d(origin, xyz), Receiver::Player(player.id)))
            }));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        if area.max_targets > 0 {
            found.truncate(area.max_targets as usize);
        }
        found.into_iter().map(|(_, receiver)| receiver).collect()
    }
}

/// Puts buff `id` of an NPC with these `stats` on a player.
fn give_player(
    online: &Online,
    player: i32,
    id: u32,
    (giver, stats): (QuestNpc, &crate::stat_sheet::StatSheet),
    catalog: &RuntimeCatalog,
) {
    let (Some(player), Some(duration_ms)) = (
        online.players.get(&player),
        catalog.abnormality_duration(id),
    ) else {
        return;
    };
    let effects = catalog.abnormality_stat_effects(id);
    let _ = player.work_mailbox.try_send(WorkEvent::Abnormality {
        origin: [player.x, player.y, player.z],
        radius: 500.0,
        id,
        duration_ms,
        links: crate::stat_sheet::linked_stats(effects, || *stats),
        strength: 1.0,
        from: Some(giver),
    });
}

#[cfg(test)]
mod tests;
