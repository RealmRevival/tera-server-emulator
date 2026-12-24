// SPDX-License-Identifier: AGPL-3.0-only
mod flights;
pub(in crate::game) use flights::next_projectile_id;
use flights::{Flight, LaterLaunch, Waiting};
mod lifecycle;
pub(crate) use lifecycle::leave_fight;
use lifecycle::summon_for_skill;
pub use lifecycle::{tick, update_stance};
mod target_bars;
use target_bars::TargetBars;
mod dispatch;
pub use dispatch::dispatch;
pub use skills::{Reading, ScrollEffect, play_item_skill, read_scroll, settle_block};
mod combo;
pub use combo::Combo;
mod costs;
mod effects;
mod reactions;
pub(crate) use effects::encode_action_skill_id;
use effects::{compute_hp_level, dist_sq, is_valid_coord, stage_delay_ms};
pub use reactions::reacted;
pub(crate) use skills::{
    Motion, change_cooldowns, close_chains, reset_cooldowns, shorten_cooldowns, show_cooldowns,
};
pub(crate) use support::give_party;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

use tera_datacenter::{QuestNpc, RuntimeCatalog, SkillAnimSeq};
use tera_protocol::{
    opcode,
    packets::*,
    wire::{Cursor, Packet, Record},
};

use crate::{
    dialog,
    fallbacks::{Fallback, PlayerReason},
    inventory,
    npcs::{GOLD_ITEM_ID, NpcStatus, WorldNpcs, npc_key_exp, npc_quest_key},
    persistence::{Database, with_database},
    quests::journal,
    social::system_message,
    vitals::Vitals,
    world::Visit,
};

mod edge;
mod elements;
mod hits;
mod hooks;
pub(crate) mod loot;
mod motes;
mod place_swap;
mod placed;
mod revive;
mod rivals;
mod runemarks;
mod skills;
mod strike_back;
mod support;
mod triggers;
mod weak_direction;

pub use edge::{Edge, edge_max, edge_min};
pub use elements::Elements;
pub(crate) use hits::boss_gauge_stack;
use hits::*;
use loot::*;
pub(crate) use loot::{loot_item_popup, take_drop};
use placed::{Place, Placed, Placement};
use revive::*;
pub(crate) use revive::{
    death_window, get_up_for, offer_resurrection, recover, return_and_revive, revival_time,
    watch_prompt,
};
use skills::*;
pub(crate) use strike_back::strike_back;
pub(crate) use support::{cleanse, raise_by_scroll, withdraw_resurrection};

/// Packed skill IDs carry the skill type in the high nibble above the template ID.
const SKILL_TEMPLATE_MASK: u64 = 0x0FFF_FFFF;

/// The skill template ID of a packed wire skill ID (`C_START_SKILL@SkillId` and kin).
pub(crate) fn skill_template(packed: u64) -> u32 {
    (packed & SKILL_TEMPLATE_MASK) as u32
}

#[derive(Default)]
pub struct CombatState {
    skill_cooldowns: HashMap<u32, VecDeque<Instant>>,
    shared_cooldowns: HashMap<i32, Instant>,
    /// When passivities that rest after they worked may work again.
    resting: HashMap<i32, Instant>,
    active_skill: Option<ActiveSkill>,
    last_cast: Option<LastCast>,
    pending_hits: Vec<PendingHit>,
    pending_support: Vec<support::PendingSupport>,
    pending_costs: Vec<costs::PendingCost>,
    pending_hooks: Vec<hooks::PendingHook>,
    /// Whom Soul Reversal can switch places with.
    swap_mark: Option<place_swap::Mark>,
    /// What the targets that the running lock-on skill picks will cost.
    lock_mp: i32,
    /// Stages the last charge with [`tera_datacenter::PlayerSkill::charge_stages`] has begun.
    paid_stages: u32,
    /// Steps of overcharging that the last charge has paid.
    overcharge_steps: u32,
    /// The share that overcharging adds to the shot that starts next.
    next_shot_gain: f64,
    /// The action that is such a shot, and its share.
    overcharged_shot: (u32, f64),
    runemarks: runemarks::Runemarks,
    /// The weak side that Find Weakness has opened on a monster.
    weak_direction: Option<weak_direction::WeakDirection>,
    /// Projectiles in the air that help the caster's side.
    flying: Vec<support::Flying>,
    flights: Vec<Flight>,
    launches: Vec<LaterLaunch>,
    /// Projectiles waiting to be put down, and those lying in the world.
    placements: Vec<Placement>,
    placed: Vec<Placed>,
    /// A cooldown that starts when the running cast first lands: (cast skill, requested skill,
    /// skill that holds it).
    cooldown_on_hit: Option<(u32, u32, u32)>,
    /// Cooldowns that wait for the end of a chain.
    debts: Vec<Debt>,
    /// An action or an abnormality ended since they were last looked through.
    debts_changed: bool,
    /// Caster abnormalities of the active skill: (action, abnormality, due time).
    pending_self_buffs: Vec<(u32, u32, tokio::time::Instant)>,
    /// Summons of the active skill waiting for their targeting time: (action, skill, due).
    pending_summons: Vec<(u32, u32, tokio::time::Instant)>,
    /// Motes of the active skill waiting for their time.
    motes: Vec<motes::Pending>,
    /// How far the charge that was let go last had come, from 0 to 1.
    charged: f32,
    /// What running actions, by their ID, still do besides striking and giving.
    pending_calls: Vec<(u32, Call, tokio::time::Instant)>,
    /// The scroll the running cast reads, with its action and the time it takes effect.
    reading: Option<(u32, tokio::time::Instant, Reading)>,
    /// HP paid by the last cast that costs a share of it; its summon takes it over.
    sacrificed_hp: i64,
    /// Current class resource; `None` until first spent, so a fresh pool uses its initial value.
    stamina: Option<i32>,
    stamina_due: Option<tokio::time::Instant>,
    /// The pool changed since its full-pool abnormality was last checked.
    stamina_changed: bool,
    /// The pool was full at that check.
    stamina_was_full: bool,
    /// The pool does not regenerate before this time (the spending skill's
    /// `stRecoveryDelay`).
    stamina_recovers_at: Option<tokio::time::Instant>,
    /// NPCs whose boss gauge the client requested; damage updates keep the gauge current.
    boss_gauges: HashSet<u64>,
    target_bars: TargetBars,
    /// When the stagger or knockdown the player is in is over.
    reaction_ends: Option<tokio::time::Instant>,
    in_combat: bool,
    edge: Edge,
    elements: Elements,
    last_combat_at: Option<tokio::time::Instant>,
    /// When the player last attacked, whether it struck or not.
    pub(crate) attacked_at: Option<tokio::time::Instant>,
    /// When the player last hit an NPC (PvE damage-dealt time).
    pve_dealt_at: Option<tokio::time::Instant>,
    next_action_id: u32,
    /// Actions with the passivities already judged for a target, for those that judge each target
    /// once per skill use.
    judged: HashSet<(u32, i32, u64)>,
    next_hit_id: u32,
    /// Targets accepted by `C_CAN_LOCKON_TARGET` for the current lock-on skill.
    locked_targets: Vec<u64>,
    fired_locks: FiredLocks,
    /// Whom a projectile that lies or flies has struck, by the ID of its targeting.
    struck_by: HashSet<(u64, i32, u64)>,
    /// Until then a held guard that has struck does not start again.
    guard_rests: Option<tokio::time::Instant>,
    /// GM switch: skills ignore their cooldowns.
    pub no_cooldown: bool,
    /// GM switch (`stfull`): the class resource is never spent.
    pub stamina_full: bool,
    /// GM switch (`nonrecovery_st`): the class resource does not regenerate.
    pub no_stamina_recovery: bool,
    /// GM multipliers (`speed`, `atk_speed`) over the computed run and attack speeds.
    pub gm_run_speed: Option<f32>,
    pub gm_attack_speed: Option<f32>,
    /// Passivities a GM applied to themselves (`passive_on`); a repeat stacks.
    pub gm_passivities: Vec<i32>,
}

impl CombatState {
    /// Whether the request being handled fires at `target`, which the lock-on skill picked.
    fn has_fired_lock(&self, target: u64) -> bool {
        self.fired_locks.action_id == 0 && self.fired_locks.targets.contains(&target)
    }

    /// Forgets whom projectiles have struck that will strike nobody any more.
    fn forget_spent_projectiles(&mut self) {
        let (hits, placed) = (&self.pending_hits, &self.placed);
        self.struck_by.retain(|&(by, ..)| {
            hits.iter().any(|hit| hit.projectile == Some(by)) || placed.iter().any(|it| it.is(by))
        });
    }

    /// Gives up the scroll being read, if any; nothing has been taken for it yet.
    pub(crate) fn stop_reading(&mut self) {
        self.reading = None;
    }

    /// The skill of the running action, if any.
    pub fn active_skill_id(&self) -> Option<u64> {
        self.active_skill.as_ref().map(|active| active.skill_id)
    }

    /// An abnormality of the character is over: a chain may be as well.
    pub(crate) fn abnormality_ended(&mut self) {
        self.debts_changed = true;
    }

    /// Whether a cooldown of the skill `id` runs.
    pub(crate) fn cooling(&self, id: u32) -> bool {
        let now = Instant::now();
        self.skill_cooldowns
            .get(&id)
            .is_some_and(|queue| queue.iter().any(|&ready| ready > now))
    }

    /// Every running cooldown ends `sooner`, but for those of guild skills: a guild waits the same
    /// time wherever its master rests.
    pub(crate) fn cool_faster(&mut self, sooner: Duration) {
        for (&id, queue) in &mut self.skill_cooldowns {
            if tera_assets::guild_skill(id).is_some() {
                continue;
            }
            for ready in queue {
                *ready = ready.checked_sub(sooner).unwrap_or(*ready);
            }
        }
    }

    /// Whether the skill `id` still cools down.
    pub(crate) fn is_resting(&self, id: u32) -> bool {
        let now = Instant::now();
        let queue = self.skill_cooldowns.get(&id);
        queue.is_some_and(|queue| queue.iter().any(|&ready| ready > now))
    }

    /// Starts a cooldown that nothing shortens.
    pub(crate) fn rest(&mut self, id: u32, time: Duration) {
        let ready = Instant::now() + time;
        self.skill_cooldowns.insert(id, [ready].into());
    }

    /// Forgets every running skill cooldown and returns the client skill IDs to reset.
    pub fn reset_cooldowns(&mut self) -> Vec<u64> {
        self.shared_cooldowns.clear();
        self.resting.clear();
        self.skill_cooldowns
            .drain()
            .map(|(skill, _)| encode_action_skill_id(skill))
            .collect()
    }
}

impl CombatState {
    /// Whether passivity `id` may work now. One with a cooldown rests from here on.
    pub(crate) fn passivity_works(&mut self, id: i32) -> bool {
        let cooldown = tera_assets::passivity_cooldown(id);
        if cooldown == 0 || self.no_cooldown {
            return true;
        }
        let now = Instant::now();
        if self.resting.get(&id).is_some_and(|&until| now < until) {
            return false;
        }
        self.resting
            .insert(id, now + Duration::from_millis(cooldown));
        true
    }

    /// From when on passivity `id` may work again.
    pub(crate) fn rested_at(&self, id: i32) -> Instant {
        let rests = self.resting.get(&id).filter(|_| !self.no_cooldown);
        rests.copied().unwrap_or_else(Instant::now)
    }

    /// The number of the last skill or item motion.
    pub(crate) fn last_action(&self) -> u32 {
        self.next_action_id
    }

    /// Whether passivity `id`, which judges each target `once` per skill use, may judge `target`
    /// for `action`. The chance does not matter: it is not rolled again.
    pub(crate) fn may_judge(
        &mut self,
        id: i32,
        once: bool,
        action: Option<u32>,
        target: u64,
    ) -> bool {
        let Some(action) = action.filter(|_| once) else {
            return true;
        };
        // Projectiles of a cast may strike after later ones, but not after that many.
        let newest = self.next_action_id;
        self.judged
            .retain(|&(of, ..)| newest.wrapping_sub(of) < JUDGED_ACTIONS);
        self.judged.insert((action, id, target))
    }

    /// The skills that cool down, with the milliseconds left, once for every used charge.
    pub(crate) fn running_cooldowns(&self) -> Vec<(u32, i64)> {
        let now = Instant::now();
        self.skill_cooldowns
            .iter()
            .flat_map(|(&id, queue)| queue.iter().map(move |until| (id, until)))
            .map(|(id, until)| (id, until.saturating_duration_since(now).as_millis() as i64))
            .filter(|&(_, left)| left > 0)
            .collect()
    }

    /// Lets skills go on cooling down after a login; the shortest come first.
    pub(crate) fn restore_cooldowns(&mut self, running: &[(u32, i64)]) {
        let now = Instant::now();
        for &(id, left) in running {
            let left = Duration::from_millis(left.max(0) as u64);
            if let Some(ready) = now.checked_add(left) {
                self.skill_cooldowns.entry(id).or_default().push_back(ready);
            }
        }
    }

    /// The passivities that rest, with the milliseconds left.
    pub(crate) fn resting_passivities(&self) -> Vec<(i32, i64)> {
        let now = Instant::now();
        self.resting
            .iter()
            .map(|(&id, until)| (id, until.saturating_duration_since(now).as_millis() as i64))
            .filter(|&(_, left)| left > 0)
            .collect()
    }

    /// Lets passivities go on resting after a login.
    pub(crate) fn rest_passivities(&mut self, resting: &[(i32, i64)]) {
        let now = Instant::now();
        self.resting
            .extend(resting.iter().filter_map(|&(id, left)| {
                let left = Duration::from_millis(u64::try_from(left).ok()?);
                Some((id, now.checked_add(left)?))
            }));
    }

    /// Rolls the chance of `trigger` and whether its passivity may work.
    pub(crate) fn trigger_fires(
        &mut self,
        trigger: &tera_datacenter::PassiveTrigger,
        roll: &mut impl crate::damage::Roll,
    ) -> bool {
        (trigger.chance >= 1.0 || roll.unit() < f64::from(trigger.chance))
            && self.passivity_works(trigger.passivity)
    }
}

#[derive(Clone)]
struct PendingHit {
    due_at: tokio::time::Instant,
    action_id: u32,
    skill_id: u64,
    reach: Reach,
    spec: HitSpec,
    target: u64,
    /// Where the hit is measured from. A projectile keeps its launch point while the caster
    /// moves on; other impacts follow the caster.
    origin: Option<[f32; 3]>,
    /// Facing of the hit when it is not the caster's: a second hit faces like the target it
    /// starts from.
    heading: Option<i16>,
    /// When its projectile leaves the caster. From then on it lands even when the action is
    /// cut.
    launched_at: Option<tokio::time::Instant>,
    /// The projectile that brings it. Each strikes for itself, whatever others of its cast did.
    projectile: Option<u64>,
}

/// What some skills do at a time of their own.
#[derive(Clone, Copy)]
enum Call {
    /// Monsters up to this level forget the caster.
    Forget(i32),
    /// The party may come to the caster.
    Party,
}

/// For how many actions it is remembered whom passivities have judged that count once per use.
const JUDGED_ACTIONS: u32 = 32;

/// The area one impact reaches.
#[derive(Clone)]
struct Reach {
    /// Authored areas; when there are none, `range` and `angle` describe a sector ahead.
    areas: Arc<[tera_datacenter::SkillArea]>,
    range: f32,
    angle: f32,
    /// `MaxTargets` of the impact's widest area.
    max_targets: usize,
    /// A projectile hits only the NPC it collided with: no area search follows when that
    /// target is gone, and the hit lands even after the caster's action ended.
    explicit_only: bool,
}

impl Reach {
    const DEFAULT_MAX_TARGETS: usize = 8;

    fn area(range: f32, angle: f32, max_targets: i32) -> Self {
        Self {
            areas: Arc::default(),
            range,
            angle,
            max_targets: usize::try_from(max_targets)
                .ok()
                .filter(|&n| n > 0)
                .unwrap_or(Self::DEFAULT_MAX_TARGETS),
            explicit_only: false,
        }
    }

    /// The authored areas, their outer radius grown by what passivities make of the `reach`.
    fn authored(areas: &[tera_datacenter::SkillArea], reach: tera_datacenter::SkillReach) -> Self {
        let areas: Vec<_> = areas
            .iter()
            .map(|&area| tera_datacenter::SkillArea {
                radius: reach.of(area.radius),
                ..area
            })
            .collect();
        let widest = areas
            .iter()
            .max_by(|a, b| a.radius.total_cmp(&b.radius))
            .map_or(Self::area(0.0, 360.0, 0), |area| {
                Self::area(area.radius, area.angle, area.max_targets)
            });
        Self {
            areas: areas.into(),
            ..widest
        }
    }
}

/// Damage inputs of one skill impact.
#[derive(Clone, Copy)]
struct HitSpec {
    /// `totalAtk × Effect@atk`; zero when the catalog lacks it.
    power: f64,
    physical_factor: f32,
    magical_factor: f32,
    damage_type: tera_datacenter::DamageType,
    /// Estimate used without authored power.
    legacy_multiplier: f32,
    legacy_crit_bp: u32,
    /// Catalog delay before attack-speed and projectile travel adjustments.
    targeting_ms: u32,
    /// Index of `<Targeting>` in `<TargetingList>` (used for client reaction/air-reaction lookup).
    targeting_index: i32,
    /// `Targeting@id` (see `SkillImpact::targeting_id`): a positive ID strikes each target once
    /// per cast.
    targeting_id: i32,
    /// How the hit pushes whom no area of its own names: a projectile's target.
    reaction: Option<tera_datacenter::AreaReaction>,
    /// Set for a `second_hit` around a struck target; it starts no further one.
    second_hit: bool,
    /// It answers an attack that a perfect block has stopped.
    strikes_back: bool,
    /// It brings the debuffs that follow an earlier strike, to one whom that has struck.
    late: bool,
    /// How many targets this arrow or piercing shell struck before this one, for the rule that
    /// damage falls with their number.
    nth: u32,
    /// It brings abnormalities at most, so a missing power is no reason to estimate one.
    harmless: bool,
    /// Factor on the critical chance of a strike that Edge makes explode; `None` for others.
    exploding: Option<f64>,
}

/// What a skill learned at `learned` gains in power by `level`: a share per level above, which
/// stops counting at `max_skill_attack_advantage_level`.
fn level_advantage(level: i32, learned: i32) -> f64 {
    let constant = tera_assets::constant;
    let level = f64::from(level).min(constant("max_skill_attack_advantage_level"));
    1.0 + constant("skill_attack_advantage_rate") * (level - f64::from(learned)).max(0.0)
}

impl HitSpec {
    fn new(
        skill: Option<&tera_datacenter::PlayerSkill>,
        power: f64,
        legacy_multiplier: f32,
        targeting_ms: u32,
    ) -> Self {
        Self {
            power,
            physical_factor: skill.map_or(1.0, |s| s.physical_factor),
            magical_factor: skill.map_or(1.0, |s| s.magical_factor),
            damage_type: skill.map_or_else(Default::default, |s| s.damage_type),
            legacy_multiplier,
            legacy_crit_bp: skill.map_or(2500, |s| s.critical_chance_basis_points),
            targeting_ms,
            targeting_index: 0,
            targeting_id: 0,
            reaction: None,
            second_hit: false,
            strikes_back: false,
            late: false,
            nth: 0,
            harmless: false,
            exploding: None,
        }
    }

    /// The strike of `skill` as `visit` lands it now: the Edge of the caster adds its explosion,
    /// and every level above the one the skill is learned at a share of the power.
    fn landing(
        mut self,
        catalog: &RuntimeCatalog,
        visit: &Visit,
        skill: Option<&tera_datacenter::PlayerSkill>,
    ) -> Self {
        let Some(skill) = skill.filter(|_| self.power > 0.0) else {
            return self;
        };
        let targeting = self.targeting_index;
        if let Some(explosion) = tera_assets::edge_explosion(
            skill.template_id,
            skill.skill_id,
            targeting,
        )
        .and_then(|explosion| {
            let scale = catalog
                .passive_edge_explosion_scale(&visit.active_passivity_ids(), &skill.categories);
            let now = tokio::time::Instant::now();
            visit.combat.edge.explode(explosion, scale, now)
        }) {
            self.power += explosion.power * skill.total_atk;
            self.exploding = Some(explosion.critical);
        }
        let learned = catalog.learn_level(skill.template_id, skill.skill_id);
        self.power *= learned.map_or(1.0, |learned| {
            level_advantage(visit.character().Level, learned)
        });
        self
    }

    fn with_targeting(mut self, index: usize) -> Self {
        self.targeting_index = index as i32;
        self
    }
}

#[derive(Clone)]
struct ActiveSkill {
    action_id: u32,
    skill_id: u64,
    /// Skill the client asked for; differs from `skill_id` when a `change` skill redirected.
    requested_skill_id: u64,
    origin: [f32; 3],
    stage: u32,
    started_at: tokio::time::Instant,
    next_stage_at: tokio::time::Instant,
    stage_durations_ms: Vec<i32>,
    /// From here another skill may interrupt the cast (`Cancel@rearCancelStartTime`).
    cancel_at: tokio::time::Instant,
    /// From here moving may cancel the cast (`Cancel@moveCancelStartTime`); `None` never.
    move_cancel_at: Option<tokio::time::Instant>,
    speed: f32,
    moving: bool,
    /// Where the skill's root motion carries the caster; hits on the caster read it too.
    motion: Arc<Motion>,
    stage_moves: Vec<StageMove>,
    dest: [f32; 3],
    target: u64,
    pressed: bool,
    /// Targets already struck by this cast, by `Targeting@id` (`0` for the whole cast).
    hit_targets: HashSet<(i32, u64)>,
    /// Stamina a held block spends, with the time of its next charge.
    stamina_drain: Option<(tera_datacenter::StaminaDrain, tokio::time::Instant)>,
    /// `stRecoveryDelay` of the skill, applied after each drain charge.
    stamina_recovery_delay_ms: u32,
    /// Skill that follows when this action ends: the strike of a dash that reached its
    /// target (`Dash@dashRedirectSkill`), with that target.
    follow_up: Option<(u32, u64)>,
}

struct LastCast {
    button_id: u32,
    skill_id: u32,
    ready_at: tokio::time::Instant,
    expires_at: tokio::time::Instant,
}

impl CombatState {
    pub fn clear_skill_connection(&mut self) {
        self.last_cast = None;
    }

    /// Current and maximum class resource for `pool`.
    pub fn stamina(&self, pool: Option<tera_assets::ClassResource>) -> (i32, i32) {
        pool.map_or((0, 0), |pool| {
            let current = self.stamina.unwrap_or_else(|| pool.initial());
            (current.clamp(0, pool.max), pool.max)
        })
    }

    /// Drops what the cut action `action_id` would still have struck. Projectiles that have
    /// left the caster fly on.
    fn cut_hits(&mut self, action_id: u32, now: tokio::time::Instant) {
        self.pending_hits.retain(|hit| {
            hit.action_id != action_id || hit.launched_at.is_some_and(|launched| launched <= now)
        });
    }

    pub fn in_combat(&self) -> bool {
        self.in_combat
    }

    pub fn elements(&self) -> &Elements {
        &self.elements
    }

    pub fn edge(&self) -> &Edge {
        &self.edge
    }

    /// Spends `amount` of the class resource and holds regeneration for `recovery_delay_ms`.
    fn spend_stamina(
        &mut self,
        pool: Option<tera_assets::ClassResource>,
        amount: i32,
        recovery_delay_ms: u32,
    ) -> io::Result<Vec<u8>> {
        let (current, max) = self.stamina(pool);
        let remaining = if self.stamina_full {
            current
        } else {
            current - amount
        };
        self.stamina = Some(remaining);
        self.stamina_changed = true;
        let now = tokio::time::Instant::now();
        if recovery_delay_ms > 0 {
            let until = now + Duration::from_millis(u64::from(recovery_delay_ms));
            self.stamina_recovers_at =
                Some(self.stamina_recovers_at.map_or(until, |at| at.max(until)));
        }
        if self.stamina_due.is_none()
            && let Some(pool) = pool
            && pool.ticks_at(remaining)
        {
            self.stamina_due = Some(now + Duration::from_millis(pool.interval_ms()));
        }
        stamina_frame(remaining, max)
    }

    /// Applies a signed `delta` to the class resource, clamped to `[0, max]`.
    pub fn change_stamina(
        &mut self,
        pool: Option<tera_assets::ClassResource>,
        delta: i32,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(pool) = pool else {
            return Ok(None);
        };
        let (current, max) = self.stamina(Some(pool));
        if self.stamina_full && delta < 0 {
            return Ok(None);
        }
        let next = current.saturating_add(delta).clamp(0, max);
        if next == current {
            return Ok(None);
        }
        self.stamina = Some(next);
        self.stamina_changed = true;
        if self.stamina_due.is_none() && pool.ticks_at(next) {
            self.stamina_due =
                Some(tokio::time::Instant::now() + Duration::from_millis(pool.interval_ms()));
        }
        Ok(Some(stamina_frame(next, max)?))
    }

    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        let action = self.active_skill.as_ref().map(|a| {
            a.stamina_drain
                .map_or(a.next_stage_at, |(_, due)| due.min(a.next_stage_at))
        });
        let hit = self.pending_hits.iter().map(|h| h.due_at).min();
        let support = self.pending_support.iter().map(|it| it.due_at).min();
        let cost = self.pending_costs.iter().map(|it| it.due_at).min();
        let hook = self.pending_hooks.iter().map(|it| it.due_at).min();
        let flying = self.flying.iter().map(support::Flying::deadline).min();
        let stance = if self.in_combat && self.active_skill.is_none() {
            self.last_combat_at.map(|t| t + COMBAT_PEACE_GRACE)
        } else {
            None
        };
        [
            action,
            hit,
            support,
            cost,
            hook,
            flying,
            self.flights.iter().map(|it| it.end_at).min(),
            self.launches.iter().map(|it| it.at).min(),
            stance,
            self.placed_deadline(),
            self.pending_self_buffs.iter().map(|&(_, _, due)| due).min(),
            self.pending_summons.iter().map(|&(_, _, due)| due).min(),
            self.motes.iter().map(|mote| mote.at).min(),
            self.pending_calls.iter().map(|&(_, _, due)| due).min(),
            self.reading.as_ref().map(|&(_, due, _)| due),
            self.stamina_due,
            self.stamina_changed.then(tokio::time::Instant::now),
            (self.debts_changed && !self.debts.is_empty()).then(tokio::time::Instant::now),
            self.target_bars.deadline(),
            self.reaction_ends,
            self.edge.deadline(),
            self.runemarks.deadline(),
            self.weak_direction.as_ref().map(|weak| weak.deadline()),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Pause after the last combat action before the stance is re-evaluated.
///
/// Leaves PvE combat on the next status update once no living enemy
/// holds the player in its aggro list; while one still does, it leaves once
/// [`combat_timeout_pve`] passes without PvE damage dealt or taken. The 2 s pause stands in for
/// that update cadence.
const COMBAT_PEACE_GRACE: Duration = Duration::from_secs(2);

/// `UserCombatStatus@timeoutOnPve`: PvE damage dealt or taken within it starts the combat
/// stance and keeps it while an enemy holds aggro.
fn combat_timeout_pve() -> Duration {
    Duration::from_millis(tera_assets::constant("combat_timeout_pve_ms") as u64)
}

fn stamina_frame(current: i32, max: i32) -> io::Result<Vec<u8>> {
    S_PLAYER_CHANGE_STAMINA {
        Current: current,
        Max: max,
        ..Default::default()
    }
    .encode()
}

/// Lock-on targets of the last targeted cast. Their distance was accepted at lock time, so its
/// impacts reach them wherever they stand; no other cast has any use of them.
#[derive(Default)]
struct FiredLocks {
    action_id: u32,
    targets: HashSet<u64>,
}

impl FiredLocks {
    fn holds(&self, action_id: Option<u32>, target: u64) -> bool {
        action_id == Some(self.action_id) && self.targets.contains(&target)
    }
}

struct SkillCast {
    skill_id: u64,
    /// The button that a client pressed when it asked for a further step of its chain by name.
    button: Option<u32>,
    xyz: [f32; 3],
    heading: i16,
    moving: bool,
    dest: [f32; 3],
    target: u64,
    held_input: bool,
    /// Lock-on targets of a targeted cast; each receives the skill's impacts.
    targets: Vec<u64>,
    /// Whom the client's crosshair found, in a request to shoot. `None` when nobody has aimed:
    /// the server lets go of a charged shot by itself.
    shot_at: Option<Crosshair>,
}

/// What the client's crosshair found: whom, and where the arrows end.
struct Crosshair {
    targets: Vec<u64>,
    ends: Vec<[f32; 3]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_above_the_learn_level_add_three_and_a_half_percent_each() {
        for (level, learned, expected) in [
            (20, 20, 1.0),
            (25, 20, 1.175),
            // Never less than the skill itself, and no more after 65.
            (10, 20, 1.0),
            (70, 61, 1.14),
            (70, 65, 1.0),
        ] {
            let advantage = level_advantage(level, learned);
            assert!(
                (advantage - expected).abs() < 1e-9,
                "{level} {learned}: {advantage}"
            );
        }
    }

    #[tokio::test]
    async fn a_guild_skill_rests_as_long_at_a_campfire() {
        let mut combat = CombatState::default();
        let (convergence, strike) = (8_881_001, 10_100);
        for id in [convergence, strike] {
            combat.rest(id, Duration::from_secs(60));
        }
        combat.cool_faster(Duration::from_secs(61));
        assert!(combat.is_resting(convergence));
        assert!(!combat.is_resting(strike));
    }
}
