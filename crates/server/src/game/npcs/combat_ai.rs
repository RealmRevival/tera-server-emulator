// SPDX-License-Identifier: AGPL-3.0-only
//! Data-driven NPC combat AI: work selection, direction/range/HP conditions, short-term triggers,
//! linked follow-up works, flee rules, and anger-mode actions.

use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    f32::consts::PI,
    time::Duration,
};
use tokio::time::Instant;

use tera_datacenter::{
    NpcAiAction, NpcAiCondition, NpcAiMove, NpcAiWalk, PICK_FIRST, PICK_RANDOM, RuntimeCatalog,
    WalkKind,
};

use crate::damage::Roll;

use super::{
    SpawnedNpc, WorldSpace,
    fights::{NpcIndex, Side},
};
use crate::online::Online;

/// Radians to TERA angle units (slightly below
/// `32768 / PI`).
const UNITS_PER_RADIAN: f32 = 10_430.219;

/// Where a player stands, as the AI conditions see it: the current target or a candidate of
/// the hate list for a target selector.
#[derive(Clone, Copy, Debug)]
pub(super) struct TargetView {
    pub(super) char_id: i32,
    pub(super) xyz: [f32; 3],
    pub(super) distance: f32,
    /// Direction from the NPC to the target in TERA angle units (65,536 per turn).
    pub(super) angle: i16,
    pub(super) class: Option<i32>,
    /// HP over maximum HP (`GetTargetHpRatio`); zero when unknown, like a missing target.
    pub(super) health: f32,
    /// Set when an `NpcTargetBy*` selector aims the work at another NPC.
    pub(super) npc: Option<u64>,
}

impl TargetView {
    pub(super) fn new(from: [f32; 3], to: [f32; 3], distance: f32, class: Option<i32>) -> Self {
        let radians = (to[1] - from[1]).atan2(to[0] - from[0]);
        Self {
            char_id: 0,
            xyz: to,
            distance,
            // Truncated to an integer, then wrapped to 16 bits.
            angle: (radians * UNITS_PER_RADIAN) as i32 as i16,
            class,
            health: 0.0,
            npc: None,
        }
    }

    pub(super) fn of_npc(mut self, game_id: u64) -> Self {
        self.npc = Some(game_id);
        self
    }

    pub(super) fn of(mut self, char_id: i32) -> Self {
        self.char_id = char_id;
        self
    }

    pub(super) fn with_health(mut self, hp: i64, max_hp: i64) -> Self {
        self.health = if max_hp > 0 {
            (hp as f64 / max_hp as f64) as f32
        } else {
            0.0
        };
        self
    }
}

/// Target selection among the hate-list players a selector accepted: 0 the nearest
/// on the ground, 1 the farthest, 2 the smallest absolute world direction from the NPC, 3 the
/// lowest and 4 the highest HP ratio, `PICK_FIRST` the first in aggro order and `PICK_RANDOM`
/// one chosen by `roll` (`0..1`). Ties keep the earlier candidate.
fn pick(origin: [f32; 3], mode: u8, roll: f64, candidates: &[TargetView]) -> Option<TargetView> {
    if mode == PICK_RANDOM {
        let index = (roll * candidates.len() as f64) as usize;
        return candidates
            .get(index.min(candidates.len().saturating_sub(1)))
            .copied();
    }
    let ground = |view: &TargetView| super::dist_sq_2d(origin, view.xyz);
    candidates.iter().copied().reduce(|best, next| {
        let better = match mode {
            0 => ground(&next) < ground(&best),
            1 => ground(&next) > ground(&best),
            2 => i32::from(next.angle).abs() < i32::from(best.angle).abs(),
            3 => next.health < best.health,
            4 => next.health > best.health,
            PICK_FIRST => false,
            _ => false,
        };
        if better { next } else { best }
    })
}

/// `GetTargetDir()`: the target direction minus the NPC heading, converted to
/// degrees with truncation toward zero. The difference is not wrapped, so a target just across
/// the rear seam reads close to `-360` or `360`.
fn target_dir(angle: i16, heading: i16) -> i32 {
    (i32::from(angle) - i32::from(heading)) * 360 / 65_536
}

/// Sector test of `PcTargetByDirectionEx`: the sector center is the heading plus the
/// authored direction, wrapped to 16 bits, and spans half the authored range on each side. The
/// target angle may match directly or one full turn up or down.
pub(super) fn in_sector(angle: i16, heading: i16, direction: i32, range: i32) -> bool {
    let offset = ((direction * 65_536 / 360) & 0xffff) as u16 as i16;
    let center = i32::from(heading.wrapping_add(offset));
    let half = ((range * 65_536 / 360) as u32 >> 1) as i32;
    let (low, high) = (center - half, center + half);
    let angle = i32::from(angle);
    [angle, angle + 65_536, angle - 65_536]
        .iter()
        .any(|angle| (low..=high).contains(angle))
}

#[derive(Default)]
pub(super) struct CombatAiState {
    pub(super) started: Option<Instant>,
    pub(super) flee_remaining: f32,
    flee_checked: bool,
    work_ready: HashMap<u32, Instant>,
    trigger_ready: HashMap<u32, Instant>,
    /// The work a trigger started; it runs next.
    queued: Option<Queued>,
    /// The work under way, if other works are linked to it.
    linked: Option<u32>,
    /// The work that has ended and whose links are to be followed.
    ended: Option<u32>,
    /// How many links led to the work under way.
    links: u32,
    /// Whom the chain is aimed at: a player, or an NPC.
    chain_target: Option<(i32, Option<u64>)>,
    /// Works of linked triggers, which run after the chain.
    pended: VecDeque<Queued>,
    /// The work under way goes on when another player becomes the target.
    ignores_new_target: bool,
    /// Another player than the one it fought has become the target.
    pub(super) new_target: bool,
    /// That player taunted it.
    pub(super) taunted: bool,
    /// The walk under way goes on for any target.
    keeps_walking: bool,
    /// A walk after the target, and how near.
    pub(super) following: Option<f32>,
    /// The skill it has chosen and walks into the reach of.
    pub(super) approach: Option<Approach>,
    /// What it is about to say, and when.
    speech: VecDeque<(Instant, u32)>,
    /// What it says once it has walked into the reach of its work.
    unsaid: Option<Box<tera_datacenter::NpcAiSpeech>>,
    /// What the rule against runners looks at.
    pub(super) patience: Patience,
    /// Since when it has found nothing to do where it stands, and how near it comes for that.
    pub(super) at_a_loss: Option<(Instant, f32)>,
    /// It shoots, but something stands between it and its target.
    pub(super) blind: bool,
    /// How long the fight had lasted when the works that wait for a time were last checked.
    cuts_checked: u64,
    /// When such a work may cut in again.
    cut_ready: HashMap<u32, Instant>,
    /// Destination of a scripted move (`activeMove`).
    pub(super) moving: Option<[f32; 3]>,
    /// Event group an AI work started, for the registry to run.
    pub(super) pending_event: Option<u32>,
    /// `dynamicSpawn` group an AI work started, for the registry to summon.
    pub(super) pending_spawn: Option<u32>,
    /// How many `dynamicSpawn` works started this fight (`GetDynamicSpawnCount`).
    spawns_started: u32,
    /// The last ten works started (`IsPrevAttack`).
    recent: RecentWorks,
    /// The player the chosen work aims at, when a selector picked someone other than the
    /// aggro target.
    pub(super) aimed: Option<TargetView>,
    /// The player a short-term trigger picked, while its works go on and players may see it.
    picked: Option<i32>,
    /// When the NPC took its recent hits (`GetDamagedCount`).
    damaged: DamagedHits,
    /// How often each work started this fight (`GetWorkIdExeCount`).
    work_counts: HashMap<u32, u32>,
    /// Whether the last attack hit a player (`IsHit`).
    last_hit: bool,
    /// The player the last target selector chose (`PcTargetByLastTarget`).
    last_target: Option<i32>,
    /// The aggro target before the current one (`PcTargetByLastAggroTarget`).
    last_aggro_target: Option<i32>,
    /// When a skill category selector last asked (`PcTargetBySkillCategoryUsed`): only
    /// skills started since then count.
    category_asked_at: Option<Instant>,
    /// A party member died during this fight (`IsPartyNpcDead`).
    party_member_died: bool,
    /// When the NPC last started a skill work (`GetSecSinceLastSkill`).
    last_skill_at: Option<Instant>,
    /// The `onChangeAngerMode` skill to cast next, set on entering anger mode.
    pub(super) anger_skill: Option<u32>,
    /// The event gauges of the NPC's space (`GetEventGage`).
    pub(super) gauges: HashMap<String, i32>,
    /// The pattern list a `changePatternList` event chose; the first list otherwise.
    pattern_list: Option<u32>,
    /// The pattern in use and when it started (`GetPatternTime`).
    phase: Option<(usize, Instant)>,
}

/// A work that waits to run regardless of range and cooldown.
#[derive(Clone, Copy)]
struct Queued {
    work: u32,
    /// Whom the target selectors of the trigger chose.
    target: Option<TargetView>,
    /// Players see whom it is about.
    shown: bool,
}

/// How long an NPC stands without anything to do before it comes nearer.
const AT_A_LOSS: Duration = Duration::from_secs(1);
/// How long nothing it could do has begun before a monster without a way to its target gives
/// up. Longer than the pauses between attacks (emulator choice).
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);
/// How long an NPC steps back from a target that comes after it, before it uses its skill all the
/// same. An emulator choice.
const STEPS_BACK_FOR: Duration = Duration::from_secs(5);
/// How much nearer than its skill reaches a target may be before the NPC steps back.
const NEAR_ENOUGH: f32 = 4.0;
/// How far out a step may end, as a share of how far the NPC may stray from its place. The rest is
/// for the attacks that follow, which carry it farther. An emulator choice.
const ROOM_FOR_STEPS: f32 = 0.8;
/// Most works a chain has.
const LONGEST_CHAIN: u32 = 30;

/// What the AI sees beyond its own NPC: the online players and the other NPCs.
#[derive(Default, Clone, Copy)]
pub(super) struct AiWorld<'a> {
    pub(super) online: Option<&'a Online>,
    pub(super) npcs: Option<&'a NpcIndex>,
    /// The fenced event territories (`IsNpcInTerritory`).
    pub(super) territories: Option<&'a tera_datacenter::DungeonEvents>,
    /// Tells the kind of an abnormality.
    pub(super) catalog: Option<&'a RuntimeCatalog>,
}

impl AiWorld<'_> {
    /// Living players of `space` with their position, for counts around the NPC.
    fn players_in(&self, space: WorldSpace) -> impl Iterator<Item = (i32, [f32; 3])> + '_ {
        self.online.into_iter().flat_map(move |online| {
            online
                .players
                .within(space)
                .filter(|player| player.targetable())
                .map(|player| (player.id, [player.x, player.y, player.z]))
        })
    }

    fn player_used(
        &self,
        char_id: i32,
        used: tera_datacenter::CategoryUse,
        since: Option<Instant>,
        now: Instant,
    ) -> bool {
        self.online
            .and_then(|online| online.players.get(&char_id))
            .is_some_and(|player| {
                player.used_skill_category(used.category, used.within_seconds, since, now)
            })
    }

    /// Whether the player is in a hit reaction. Every kind counts, so every
    /// requested kind matches one.
    fn player_in_reaction(&self, char_id: i32) -> bool {
        self.online
            .and_then(|online| online.players.get(&char_id))
            .is_some_and(|player| player.reacting(tokio::time::Instant::now()).is_some())
    }

    fn player_view(&self, origin: [f32; 3], char_id: i32) -> Option<TargetView> {
        let player = self.online?.players.get(&char_id)?;
        let xyz = [player.x, player.y, player.z];
        Some(
            TargetView::new(
                origin,
                xyz,
                super::dist_sq_3d(origin, xyz).sqrt(),
                Some(player.class),
            )
            .of(char_id)
            .with_health(player.hp, player.max_hp),
        )
    }

    /// Where the player looks.
    fn facing(&self, char_id: i32) -> Option<i16> {
        Some(self.online?.players.get(&char_id)?.heading)
    }

    /// The player or NPC a chain is aimed at, if it still can be a target.
    fn still_there(
        &self,
        space: WorldSpace,
        origin: [f32; 3],
        (player, npc): (i32, Option<u64>),
    ) -> Option<TargetView> {
        match npc {
            Some(npc) => self.npc_view(origin, npc),
            None => self
                .players_in(space)
                .any(|(id, _)| id == player)
                .then(|| self.player_view(origin, player))?,
        }
    }

    fn npc_view(&self, origin: [f32; 3], game_id: u64) -> Option<TargetView> {
        let npc = self.npcs?.get(&game_id)?;
        let mut view = TargetView::new(
            origin,
            npc.xyz,
            super::dist_sq_3d(origin, npc.xyz).sqrt(),
            None,
        )
        .of_npc(game_id);
        view.health = npc.health;
        Some(view)
    }

    /// Whether abnormality `id` is of `kind`. The AI asks for kinds, never for one abnormality:
    /// every boss has its own copies of a mark, and they share the kind.
    fn is_kind(&self, id: u32, kind: u32) -> bool {
        self.catalog.is_some_and(|catalog| {
            u32::try_from(catalog.abnormality_stats(id).kind) == Ok(kind) && kind > 0
        })
    }

    /// Whether the player carries an abnormality of `kind`.
    fn player_has(&self, char_id: i32, kind: u32) -> bool {
        self.online
            .and_then(|online| online.players.get(&char_id))
            .is_some_and(|player| {
                player
                    .abnormalities
                    .keys()
                    .any(|&carried| self.is_kind(carried, kind))
            })
    }
}

/// The hits an NPC took in the last 64 seconds with their damage, the span of the
/// per-second rings that `GetDamagedCount(seconds)` and `GetDamagePerSec(seconds)` sum.
#[derive(Default)]
struct DamagedHits(VecDeque<(Instant, i64)>);

impl DamagedHits {
    const SPAN: Duration = Duration::from_secs(64);

    fn record(&mut self, now: Instant, damage: i64) {
        while self
            .0
            .front()
            .is_some_and(|&(at, _)| now.saturating_duration_since(at) >= Self::SPAN)
        {
            self.0.pop_front();
        }
        self.0.push_back((now, damage));
    }

    fn recent(&self, seconds: u32, now: Instant) -> impl Iterator<Item = i64> + '_ {
        let span = Duration::from_secs(u64::from(seconds.min(64)));
        self.0
            .iter()
            .filter(move |&&(at, _)| now.saturating_duration_since(at) < span)
            .map(|&(_, damage)| damage)
    }

    fn within(&self, seconds: u32, now: Instant) -> u32 {
        self.recent(seconds, now).count() as u32
    }

    /// Damage over the last `seconds` divided by `seconds`, truncated with
    /// integer division; 0 for zero seconds.
    fn per_second(&self, seconds: u32, now: Instant) -> i64 {
        if seconds == 0 {
            return 0;
        }
        self.recent(seconds, now).sum::<i64>() / i64::from(seconds.min(64))
    }
}

/// AI attack history: a ring of the last ten work IDs. The slot index starts
/// at zero and advances before each write, so the first work lands in slot one.
#[derive(Default, Clone, Copy)]
struct RecentWorks {
    ids: [u32; 10],
    last: usize,
}

impl RecentWorks {
    fn push(&mut self, work: u32) {
        self.last = (self.last + 1) % self.ids.len();
        self.ids[self.last] = work;
    }

    fn is_empty(&self) -> bool {
        self.last == 0 && self.ids[0] == 0
    }

    fn matches(&self, last_only: bool, work: u32) -> bool {
        if last_only {
            self.ids[self.last] == work
        } else {
            self.ids.contains(&work)
        }
    }
}

impl CombatAiState {
    /// The fight is over: the NPC has nobody left to fight, or goes home. Another target, also
    /// after the death of the last one, or another pattern leaves everything as it is.
    pub(super) fn reset(&mut self) {
        if self.started.is_some() || self.queued.is_some() || self.is_walking() {
            let pending_event = self.pending_event.take();
            let gauges = std::mem::take(&mut self.gauges);
            *self = Self {
                pending_event,
                gauges,
                pattern_list: self.pattern_list,
                ..Self::default()
            };
        }
    }

    /// Notes whether an impact of the current attack hit a player, for `IsHit`.
    pub(super) fn note_hit(&mut self, landed: bool, now: Instant) {
        self.last_hit |= landed;
        if landed {
            self.patience.hit_at = Some(now);
        }
    }

    #[cfg(test)]
    pub(super) fn has_hit(&self) -> bool {
        self.last_hit && self.patience.hit_at.is_some()
    }

    /// Counts a hit the NPC took, for `GetDamagedCount` and `GetDamagePerSec`.
    pub(super) fn record_damaged(&mut self, now: Instant, damage: i64) {
        self.damaged.record(now, damage);
    }

    /// The NPC has another AI: nothing of the one before counts any more.
    pub(super) fn change_ai(&mut self) {
        self.reset();
        self.forget_pattern();
        self.queued = None;
    }

    #[cfg(test)]
    pub(super) fn has_pattern_list(&self) -> bool {
        self.pattern_list.is_some()
    }

    /// Begins with the first pattern again.
    pub(super) fn forget_pattern(&mut self) {
        self.pattern_list = None;
        self.phase = None;
    }

    /// Switches to another pattern list; its pattern starts at the next choice.
    pub(super) fn change_pattern_list(&mut self, list: u32) {
        if self.pattern_list != Some(list) {
            self.pattern_list = Some(list);
            self.phase = None;
        }
    }

    /// The pattern of `profile` for the NPC's list and HP, noting when it changed. Returns its
    /// index and how long it has run.
    fn enter_phase(
        &mut self,
        profile: &tera_datacenter::NpcCombatAi,
        health: f32,
        now: Instant,
    ) -> (Option<usize>, Option<Duration>) {
        let Some(index) = profile.phase_index(self.pattern_list, health) else {
            self.phase = None;
            return (None, None);
        };
        let started = match self.phase {
            Some((current, started)) if current == index => started,
            _ => {
                self.phase = Some((index, now));
                now
            }
        };
        (Some(index), Some(now.saturating_duration_since(started)))
    }

    /// Notes that a member of the NPC's party died, for `IsPartyNpcDead`. Entering
    /// combat clears the flag, so only a death during the NPC's fight counts.
    pub(super) fn note_party_death(&mut self) {
        if self.started.is_some() {
            self.party_member_died = true;
        }
    }

    /// A skill of it called companions, which counts like a call of its AI.
    pub(super) fn summons_called(&mut self) {
        self.spawns_started += 1;
    }

    /// The companions it called found no place in its party.
    pub(super) fn summons_refused(&mut self) {
        self.spawns_started = self.spawns_started.saturating_sub(1);
    }

    /// Whom a short-term trigger picked, as long as its works go on.
    pub(super) fn picked(&self, attacking: bool) -> Option<i32> {
        self.picked.filter(|_| attacking || self.is_busy())
    }

    /// Whether a scripted move is under way or a work waits.
    pub(super) fn is_busy(&self) -> bool {
        self.is_walking() || self.has_queued()
    }

    /// Lets `work` run next, whatever its cooldown, conditions and range say.
    pub(super) fn start_at_once(&mut self, work: u32) {
        self.queued = Some(Queued {
            work,
            target: None,
            shown: false,
        });
    }

    /// The work whose time has come since the last check.
    pub(super) fn due_cut(
        &mut self,
        cuts: &[tera_datacenter::NpcAiCut],
        now: Instant,
    ) -> Option<u32> {
        let lasted = now.saturating_duration_since(self.started?).as_millis() as u64;
        let last = std::mem::replace(&mut self.cuts_checked, lasted);
        let cut = cuts.iter().find(|cut| {
            cut.during.is_some_and(|[from, to]| {
                (from..=to).contains(&lasted) || last <= from && to <= lasted
            }) && self.cut_ready.get(&cut.work).is_none_or(|&at| now >= at)
        })?;
        let ready = now + Duration::from_millis(u64::from(cut.cooldown_ms));
        self.cut_ready.insert(cut.work, ready);
        Some(cut.work)
    }

    /// Whether a chained or triggered work may run now regardless of range and cooldown.
    pub(super) fn has_queued(&self) -> bool {
        self.queued.is_some() || self.ended.is_some() || !self.pended.is_empty()
    }

    /// Whether nothing is left of a fight, and nothing waits for the next tick.
    pub(super) fn is_idle(&self) -> bool {
        self.started.is_none()
            && !self.has_queued()
            && self.moving.is_none()
            && !self.new_target
            && !self.taunted
            && self.pending_event.is_none()
            && self.pending_spawn.is_none()
    }

    /// The work under way is over: the next choice follows its links. The skill that begins a rage
    /// is no work, so the chain it came into still waits.
    pub(super) fn finish_work(&mut self) {
        self.ended = self.linked.take().or(self.ended.take());
    }

    /// Whether another target leaves the work under way alone. Without authored works nothing
    /// tells, so everything goes on.
    pub(super) fn keeps_on(&self) -> bool {
        self.ignores_new_target || self.recent.is_empty()
    }

    pub(super) fn is_walking(&self) -> bool {
        self.moving.is_some() || self.following.is_some() || self.approach.is_some()
    }

    /// Whether the NPC is on a walk that no new target stops: one whose data says so, and any to
    /// a fixed place, since the scene that waits there would never play. The latter is an
    /// emulator choice.
    pub(super) fn keeps_walking(&self) -> bool {
        self.keeps_walking && self.is_walking()
    }

    /// The skill it walked for, if the target is in its reach now, `distance` away on the ground.
    /// No time ends the walk: it goes on until the target is there, is another or is too far from
    /// the NPC's place.
    pub(super) fn arrive(&mut self, distance: f32, now: Instant) -> Option<u32> {
        let approach = self.approach?;
        let late = now >= approach.until;
        if distance <= approach.reach && (late || distance >= approach.nearest - NEAR_ENOUGH) {
            self.approach = None;
            if let Some(speech) = self.unsaid.take() {
                self.say(&speech, now);
            }
            return Some(approach.skill);
        }
        None
    }

    /// Says `speech` from now on, one message after the other.
    fn say(&mut self, speech: &tera_datacenter::NpcAiSpeech, now: Instant) {
        let pause = Duration::from_millis(u64::from(speech.interval_ms));
        let messages = speech.messages.iter().enumerate();
        self.speech
            .extend(messages.map(|(nth, &message)| (now + pause * nth as u32, message)));
    }

    /// The next message whose time has come.
    pub(super) fn due_message(&mut self, now: Instant) -> Option<u32> {
        let (at, message) = *self.speech.front()?;
        (at <= now).then(|| {
            self.speech.pop_front();
            message
        })
    }

    /// Drops the rest of the chain and what waits behind it.
    pub(super) fn cut_chain(&mut self) {
        self.linked = None;
        self.ended = None;
        self.pended.clear();
        self.approach = None;
        self.unsaid = None;
    }
}

/// What the authored AI chose to do.
pub(super) enum Chosen {
    /// Use the general attack rules.
    Rules,
    /// Wait: no authored work applies now.
    Wait,
    /// Stay put until the pause after the last attack is over.
    Pause,
    Act(NpcAiAction),
    /// Walk into the reach of the chosen skill first.
    Approach,
}

/// For how long an NPC has put up with a target that it does not get hold of (`CounterFlee`).
#[derive(Default)]
pub(super) struct Patience {
    /// Since when it has been walking without a break.
    pub(super) walking_since: Option<Instant>,
    /// When it last hit a player.
    hit_at: Option<Instant>,
    /// Its target, and since when: only what that one does meanwhile counts.
    target: Option<(i32, Instant)>,
    /// When its target of that time last used a skill.
    target_acted_at: Option<Instant>,
    /// The work that answers is under way, and it walks so many times as fast into its reach.
    answering: Option<f32>,
}

impl Patience {
    /// Whether it is at an end. The times of hits and skills begin with the fight, at `started`;
    /// another target begins neither anew.
    fn is_over(
        &mut self,
        rule: tera_datacenter::NpcAiCounterFlee,
        started: Instant,
        (target, used_skill_at): (i32, Option<Instant>),
        now: Instant,
    ) -> bool {
        let since = match self.target {
            Some((known, since)) if known == target => since,
            _ => {
                self.target = Some((target, now));
                now
            }
        };
        let acted = used_skill_at.filter(|&at| at >= since);
        self.target_acted_at = self.target_acted_at.max(acted);
        let longer = |from: Option<Instant>, ms: u32| {
            let from = from.unwrap_or(started).max(started);
            now.saturating_duration_since(from) > Duration::from_millis(u64::from(ms))
        };
        self.walking_since.is_some() && longer(self.walking_since, rule.longest_walk_ms)
            || longer(self.hit_at, rule.without_hit_ms)
            || longer(self.target_acted_at, rule.target_idle_ms)
    }
}

/// A chosen skill whose target is not in reach yet.
#[derive(Clone, Copy)]
pub(super) struct Approach {
    skill: u32,
    pub(super) reach: f32,
    /// How near the target may be; it steps back from one that is nearer.
    pub(super) nearest: f32,
    until: Instant,
}

impl SpawnedNpc {
    /// Remembers the aggro target the NPC leaves, for `PcTargetByLastAggroTarget`.
    pub(super) fn note_aggro_change(&mut self, next: Option<i32>) {
        if let Some(previous) = self.aggro_target
            && next != Some(previous)
        {
            self.combat_ai.last_aggro_target = Some(previous);
        }
    }

    /// The work its rule against runners starts now, if its patience with this player is at an end.
    pub(super) fn answer_to_a_runner(
        &mut self,
        target: i32,
        used_skill_at: Option<Instant>,
        now: Instant,
    ) -> Option<tera_datacenter::NpcAiCounterFlee> {
        let profile = self.template.behavior.combat_ai.as_ref()?;
        let rule = profile.counter_flee?;
        let work = profile.attack(rule.work)?;
        let stays = self.is_rooted();
        let busy = self.combat_ai.is_busy();
        let state = &mut self.combat_ai;
        let started = state.started.unwrap_or(now);
        let over = (state.patience).is_over(rule, started, (target, used_skill_at), now);
        if state.patience.answering.is_some() {
            if busy {
                return None;
            }
            state.patience.answering = None;
        }
        // The scene that waits at a fixed place would never play.
        if !over || state.keeps_walking() || state.flee_remaining > 0.0 {
            return None;
        }
        // It answers again and again until it hits. What cannot bring that about would hold it
        // forever, so it waits as long as before the first time. An emulator choice.
        let strikes = |action| match action {
            NpcAiAction::Skill(id) => {
                let mut skills = self.attack_skills.iter();
                skills.any(|skill| skill.skill_id == id && skill.deals_damage())
            }
            _ => false,
        };
        if stays || !work.walks_into_reach || !strikes(work.action) {
            state.patience.hit_at = Some(now);
            state.patience.target_acted_at = Some(now);
        }
        state.patience.walking_since = None;
        state.patience.answering = Some(rule.speed_rate);
        Some(rule)
    }

    /// How many times as fast as otherwise it walks now.
    pub(super) fn haste(&self) -> f32 {
        let answering = self.combat_ai.patience.answering;
        let rate = answering.filter(|_| self.combat_ai.approach.is_some());
        rate.unwrap_or(1.0)
    }

    /// The work for a new target at `place`, if the AI has one.
    pub(super) fn work_for_new_target(&self, place: [f32; 2]) -> Option<u32> {
        let profile = self.template.behavior.combat_ai.as_ref()?;
        let works = profile.new_target?;
        let distance = (place[0] - self.xyz[0]).hypot(place[1] - self.xyz[1]);
        let enraged = self.is_enraged(Instant::now());
        let reaches = |work: &u32| {
            let Some(NpcAiAction::Skill(id)) =
                profile.attack(*work).map(|work| work.action_for(enraged))
            else {
                return false;
            };
            let mut skills = self.attack_skills.iter();
            skills.any(|skill| skill.skill_id == id && skill.attack_range > distance)
        };
        works.near.filter(reaches).or(works.far)
    }

    /// How far the longest work of its pattern reaches.
    pub(super) fn combat_attack_range(&self) -> f32 {
        let longest = self.reaches().into_iter().reduce(f32::max);
        longest.unwrap_or_else(|| self.template.behavior.attack_range.max(60.0))
    }

    /// How near the NPC comes to a target at `distance`, given whether it has found something to
    /// do there. If it has not for a while, it comes into the next shorter reach of its works.
    pub(super) fn approach(&mut self, busy: bool, distance: f32, now: Instant) -> f32 {
        let longest = self.combat_attack_range();
        let usual = longest.min(self.template.behavior.attack_range.max(60.0));
        if busy || distance > longest {
            self.combat_ai.at_a_loss = None;
            return usual;
        }
        let (since, near) = *self.combat_ai.at_a_loss.get_or_insert((now, usual));
        if distance > near || now.saturating_duration_since(since) < AT_A_LOSS {
            return near;
        }
        let shorter = self.reaches().into_iter().filter(|&reach| reach < near);
        let near = shorter.reduce(f32::max).unwrap_or(near);
        self.combat_ai.at_a_loss = Some((now, near));
        near
    }

    /// Whether it cannot fight a target at `distance` from where it is: no work reaches so far,
    /// or for a long time none has begun.
    pub(super) fn is_out_of_reach(&self, distance: f32, now: Instant) -> bool {
        let idle = self
            .combat_ai
            .at_a_loss
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= GIVE_UP_AFTER);
        idle || self.combat_ai.blind || distance > self.combat_attack_range()
    }

    /// How far each skill of its pattern reaches.
    fn reaches(&self) -> Vec<f32> {
        let fallback = self.template.behavior.attack_range.max(60.0);
        let Some(profile) = self.template.behavior.combat_ai.as_ref() else {
            return Vec::new();
        };
        // Works of other patterns, and skills the client does not have, must not keep it at a
        // distance from which it can do nothing.
        let phase = profile.phase_index(self.combat_ai.pattern_list, self.health_ratio());
        let phase = phase.and_then(|index| profile.phases.get(index));
        let known = |id| self.attack_skills.iter().any(|skill| skill.skill_id == id);
        let enraged = self.is_enraged(Instant::now());
        let works = profile.works_in(phase, enraged).into_iter();
        let works = works.filter(|(_, weight)| weight.probability > 0.0);
        let rates = works.map(|(work, weight)| (work, weight.distance_rate));
        let last = profile.last_in(phase, enraged);
        rates
            .chain(last.map(|work| (work, work.distance_rate)))
            .filter_map(|(work, distance_rate)| match work.action {
                NpcAiAction::Skill(id) => known(id).then(|| {
                    let range = skill_range(&self.attack_skills, id, fallback);
                    scaled_range(range, distance_rate)
                }),
                NpcAiAction::Flee(_) => Some(fallback),
                NpcAiAction::Move(_)
                | NpcAiAction::Walk(_)
                | NpcAiAction::Event(_)
                | NpcAiAction::Social(_)
                | NpcAiAction::Spawn(_)
                | NpcAiAction::Rotate(_) => None,
            })
            .collect()
    }

    /// How far the skill of its pattern reaches that reaches farthest.
    pub(super) fn longest_reach(&self) -> f32 {
        self.reaches().into_iter().fold(0.0, f32::max)
    }

    /// Starts to run away over `distance`. A monster that never leaves its place fights on, as it
    /// would never get there.
    pub(super) fn start_flight(&mut self, distance: f32) {
        if !self.is_rooted() {
            self.combat_ai.flee_remaining = distance;
        }
    }

    pub(super) fn check_flee(&mut self) {
        if self.combat_ai.flee_checked || self.combat_ai.flee_remaining > 0.0 {
            return;
        }
        if let Some(flee) = self
            .template
            .behavior
            .combat_ai
            .as_ref()
            .and_then(|profile| profile.flee)
            && self.health_ratio() <= flee.health_ratio
        {
            self.combat_ai.flee_checked = true;
            if self.wander_rng.unit() < f64::from(flee.probability) {
                self.start_flight(flee.distance);
            }
        }
    }

    /// Picks the next work: a queued link first, then a short-term trigger whose conditions
    /// hold, then the first tension work that is in range, ready and wins its roll. An absent
    /// profile uses the general attack rules.
    #[cfg(test)]
    pub(super) fn choose_work(&mut self, distance: f32, now: Instant) -> Chosen {
        let ahead = TargetView {
            char_id: 0,
            xyz: [self.xyz[0] + distance, self.xyz[1], self.xyz[2]],
            distance,
            angle: self.heading,
            class: None,
            health: 1.0,
            npc: None,
        };
        self.choose_work_for(ahead, &[], AiWorld::default(), now)
    }

    pub(super) fn choose_work_for(
        &mut self,
        target: TargetView,
        candidates: &[TargetView],
        world: AiWorld<'_>,
        now: Instant,
    ) -> Chosen {
        self.combat_ai.aimed = None;
        let distance = target.distance;
        let behavior = &self.template.behavior;
        if !behavior.attack_priority.is_empty()
            || !behavior.attack_phases.is_empty()
            || behavior
                .combat_ai
                .as_ref()
                .is_none_or(|profile| profile.attacks.is_empty())
        {
            return Chosen::Rules;
        }
        // Entering anger mode casts the template's `onChangeAngerMode` skill first.
        if let Some(skill) = self.combat_ai.anger_skill.take() {
            self.combat_ai.last_skill_at = Some(now);
            return Chosen::Act(NpcAiAction::Skill(skill));
        }
        if !self.combat_ai.has_queued() {
            self.fire_trigger(target, candidates, world, now);
        }
        let ended = self.combat_ai.ended.take();
        // A chain stays with its target while that one lives.
        let aggro_target = target;
        let target = ended
            .and(self.combat_ai.chain_target)
            .and_then(|chosen| world.still_there(self.space, self.xyz, chosen))
            .unwrap_or(target);
        let enraged = self.is_enraged(now);
        let behavior = &self.template.behavior;
        let Some(profile) = behavior.combat_ai.as_ref() else {
            return Chosen::Rules;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.health_ratio();
        let (phase, pattern_elapsed) = self.combat_ai.enter_phase(profile, health, now);
        let phase = phase.and_then(|index| profile.phases.get(index));
        let fallback = behavior.attack_range.max(60.0);
        let roll = self.wander_rng.unit();
        let hostile = !self.template.is_villager && self.can_be_attacked();
        let mut aimed = None;
        let at = Situation {
            elapsed,
            health,
            origin: self.xyz,
            heading: self.heading,
            target,
            candidates,
            skills: &self.attack_skills,
            fallback_range: fallback,
            recent: &self.combat_ai.recent,
            enraged,
            damaged: &self.combat_ai.damaged,
            now,
            roll,
            world,
            npc: NpcView {
                game_id: self.game_id,
                space: self.space,
                side: self.side(),
                hostile,
                spawn_xyz: self.spawn_xyz,
                home: self.home(),
                scale: self.template.scale,
                abnormalities: &self.abnormalities,
                party: self
                    .template
                    .behavior
                    .party
                    .as_ref()
                    .map_or(&[], |party| party.members.as_slice()),
                boss: self
                    .template
                    .behavior
                    .party
                    .as_ref()
                    .and_then(|party| party.boss),
                summoner: self.summoner.map(|summoner| summoner.id),
                owner: self
                    .player_owner
                    .as_ref()
                    .map(|owner| (owner.char_id, owner.target)),
            },
            work_counts: &self.combat_ai.work_counts,
            spawns_started: self.combat_ai.spawns_started,
            works: &profile.attacks,
            last_hit: self.combat_ai.last_hit,
            last_target: self.combat_ai.last_target,
            last_aggro_target: self.combat_ai.last_aggro_target,
            category_asked_at: self.combat_ai.category_asked_at,
            party_member_died: self.combat_ai.party_member_died,
            last_skill_at: self.combat_ai.last_skill_at,
            gauges: &self.combat_ai.gauges,
            pattern_elapsed: pattern_elapsed.unwrap_or(elapsed),
            last_attacker: self.last_player_attacker,
            category_asked: Cell::new(false),
            selected: Cell::new(None),
        };
        let mut selected = None;
        let mut chained = false;
        let mut distance_rate = None;
        let stance = self.stance(world.facing(target.char_id));
        let mut picked = None;
        let was_linked = ended
            .filter(|_| self.combat_ai.links < LONGEST_CHAIN)
            .and_then(|work| profile.attack(work));
        let cut = ended.and_then(|_| {
            let mut cuts = profile.cuts.iter().filter(|cut| cut.during.is_none());
            cuts.find_map(|cut| Some((cut.work, holds(&cut.conditions, &at)?)))
        });
        if let Some((work, aim)) = cut {
            aimed = Some(aim);
            selected = profile.attack(work);
            chained = selected.is_some();
        } else if let Some(work) = was_linked {
            if let Some(link) = work.next_trigger
                && self.wander_rng.unit() < f64::from(link.probability)
                && let Some(trigger) = profile.trigger(link.trigger)
                && self
                    .combat_ai
                    .trigger_ready
                    .get(&trigger.id)
                    .is_none_or(|&ready| now >= ready)
                && let Some(chosen) = holds(&trigger.conditions, &at)
            {
                self.combat_ai.trigger_ready.insert(
                    trigger.id,
                    now + Duration::from_millis(u64::from(trigger.cooldown_ms)),
                );
                self.combat_ai.pended.push_back(Queued {
                    work: trigger.attack,
                    target: Some(chosen),
                    shown: self.template.shows_picks_of(trigger.id),
                });
            }
            let roll = self.wander_rng.unit();
            let mut passed = 0.0;
            for next in &work.nexts {
                passed += f64::from(next.probability);
                if roll < passed {
                    // If the drawn work asks for its conditions and they fail, no other follows.
                    // Target selectors among them aim it, as for an ordinary choice.
                    aimed = if next.checked {
                        profile
                            .attack(next.attack)
                            .and_then(|work| holds(&work.conditions, &at))
                    } else {
                        Some(target)
                    };
                    selected = profile.attack(next.attack).filter(|next| {
                        let to = aimed.map(|aimed| aimed.xyz);
                        to.is_some_and(|to| {
                            !stance.leads_away(next.action_for(enraged), to, &self.attack_skills)
                        })
                    });
                    chained = selected.is_some();
                    break;
                }
            }
        }
        if selected.is_none() {
            let waiting = self.combat_ai.queued.take();
            let waiting = waiting.or_else(|| self.combat_ai.pended.pop_front());
            aimed = waiting.and_then(|waiting| waiting.target);
            picked = waiting.filter(|waiting| waiting.shown).and(aimed);
            selected = waiting.and_then(|waiting| profile.attack(waiting.work));
        }
        if selected.is_none() && ended.is_some() {
            // The chain ends here, and the usual pause before the next choice counts again.
            if self.next_attack_at.is_some_and(|at| now < at) {
                return Chosen::Pause;
            }
        }
        if selected.is_none() {
            aimed = None;
            let works = profile.works_in(phase, enraged);
            let drawn = works.iter().find(|(work, weight)| {
                let action = work.action_for(enraged);
                let range = match action {
                    NpcAiAction::Skill(id) => work_range(&self.attack_skills, work, id, fallback),
                    NpcAiAction::Flee(_) => fallback,
                    NpcAiAction::Move(_)
                    | NpcAiAction::Walk(_)
                    | NpcAiAction::Event(_)
                    | NpcAiAction::Social(_)
                    | NpcAiAction::Spawn(_)
                    | NpcAiAction::Rotate(_) => f32::INFINITY,
                };
                weight.probability > 0.0
                    && (work.walks_into_reach && !stance.stays
                        || stance.acts_from_afar
                        || work
                            .conditions
                            .iter()
                            .any(NpcAiCondition::asks_for_distance)
                        || distance <= scaled_range(range, weight.distance_rate))
                    && self
                        .combat_ai
                        .work_ready
                        .get(&work.id)
                        .is_none_or(|&ready| now >= ready)
                    && !stance.leads_away(action, target.xyz, &self.attack_skills)
                    && {
                        at.selected.set(None);
                        true
                    }
                    && holds(&work.conditions, &at).is_some_and(|chosen| {
                        aimed = Some(chosen);
                        true
                    })
                    && self.wander_rng.unit() < f64::from(weight.probability)
            });
            if let Some(&(work, weight)) = drawn {
                selected = Some(work);
                distance_rate = Some(weight.distance_rate);
            } else if let Some(work) = profile.last_in(phase, enraged) {
                // Nothing can play: the last one does, unless it would strike the air. A gesture or
                // a step (back, most of them) heeds its cooldown and does not follow itself, or
                // the monster would step back until it goes home.
                let ready = self.combat_ai.work_ready.get(&work.id);
                let again = self.combat_ai.recent.matches(true, work.id);
                let plays = match work.action_for(enraged) {
                    NpcAiAction::Skill(id) => {
                        let range = work_range(&self.attack_skills, work, id, fallback);
                        let reach = scaled_range(range, work.distance_rate);
                        (distance <= reach
                            || stance.acts_from_afar
                            || work.walks_into_reach && !stance.stays)
                            && !stance.leads_away(
                                work.action_for(enraged),
                                target.xyz,
                                &self.attack_skills,
                            )
                    }
                    action => {
                        !again
                            && ready.is_none_or(|&ready| now >= ready)
                            && !stance.leads_away(action, target.xyz, &self.attack_skills)
                    }
                };
                selected = plays.then_some(work);
                aimed = Some(target);
            }
        }
        let selector_choice = at.selected.get();
        let category_asked = at.category_asked.get();
        let aim = aimed.unwrap_or(target);
        if !chained {
            let picked = picked.filter(|picked: &TargetView| picked.npc.is_none());
            self.combat_ai.picked = picked.map(|picked| picked.char_id);
        }
        self.combat_ai.chain_target = Some((aim.char_id, aim.npc));
        self.combat_ai.aimed = aimed.filter(|chosen| {
            (chosen.char_id, chosen.npc) != (aggro_target.char_id, aggro_target.npc)
        });
        let Some(work) = selected else {
            return Chosen::Wait;
        };
        let action = work.action_for(enraged);
        let speech = work.says.as_ref().filter(|speech| {
            // It speaks as often as its data says.
            self.wander_rng.unit() < f64::from(speech.probability)
        });
        let mut later = speech.cloned();
        if let Some(speech) = later.take_if(|speech| speech.at_once) {
            self.combat_ai.say(&speech, now);
        }
        if selector_choice.is_some() {
            self.combat_ai.last_target = selector_choice;
        }
        if category_asked {
            self.combat_ai.category_asked_at = Some(now);
        }
        // A linked work neither heeds nor starts its cooldown, and does not count as started.
        if chained {
            self.combat_ai.links += 1;
        } else {
            self.combat_ai.links = 0;
            *self.combat_ai.work_counts.entry(work.id).or_default() += 1;
            self.combat_ai.work_ready.insert(
                work.id,
                now + Duration::from_millis(u64::from(work.cooldown_ms)),
            );
        }
        if matches!(action, NpcAiAction::Skill(_)) {
            self.combat_ai.last_skill_at = Some(now);
        }
        self.combat_ai.last_hit = false;
        self.combat_ai.recent.push(work.id);
        let followed = !work.nexts.is_empty()
            || work.next_trigger.is_some()
            || profile.cuts.iter().any(|cut| cut.during.is_none());
        self.combat_ai.linked = followed.then_some(work.id);
        self.combat_ai.ignores_new_target = profile.ignores_new_target || work.ignores_new_target;
        match action {
            NpcAiAction::Move(point) => {
                self.combat_ai.moving = Some(stance.destination(point));
                self.combat_ai.keeps_walking = point.ignores_new_target || !point.relative;
            }
            NpcAiAction::Walk(walk) => {
                self.begin_walk(walk, aim.xyz, self.stance(world.facing(aim.char_id)));
            }
            NpcAiAction::Event(group) => {
                // Zero is no event: such a work only chooses among those that follow it.
                self.combat_ai.pending_event = (group != 0).then_some(group);
                self.combat_ai.finish_work();
            }
            NpcAiAction::Social(_) | NpcAiAction::Rotate(_) => {
                self.combat_ai.finish_work();
            }
            NpcAiAction::Spawn(group) => {
                self.combat_ai.pending_spawn = Some(group);
                self.combat_ai.spawns_started += 1;
                self.combat_ai.finish_work();
            }
            NpcAiAction::Skill(id) => {
                let rate = distance_rate.unwrap_or(work.distance_rate);
                let range = work_range(&self.attack_skills, work, id, fallback);
                let reach = scaled_range(range, rate);
                let mut skills = self.attack_skills.iter();
                let nearest = match skills.find(|skill| skill.skill_id == id) {
                    Some(skill) if work.keeps_distance => scaled_range(skill.keeps_away(), rate),
                    _ => 0.0,
                };
                let back = NpcAiAction::Walk(NpcAiWalk {
                    kind: WalkKind::Apart,
                    x: 0.0,
                    y: 0.0,
                    distance: nearest,
                    spread: 0.0,
                    ignores_new_target: false,
                });
                let stays = stance.leads_away(back, aim.xyz, &self.attack_skills);
                let nearest = if stays { 0.0 } else { nearest };
                let ground = super::dist_sq_2d(self.xyz, aim.xyz).sqrt();
                let there = ground <= reach && ground >= nearest - NEAR_ENOUGH;
                let walks = work.walks_into_reach && !stance.stays;
                if walks && self.combat_ai.aimed.is_none() && !there {
                    self.combat_ai.unsaid = later;
                    self.combat_ai.keeps_walking = false;
                    self.combat_ai.approach = Some(Approach {
                        skill: id,
                        reach,
                        nearest,
                        until: now + STEPS_BACK_FOR,
                    });
                    return Chosen::Approach;
                }
            }
            NpcAiAction::Flee(_) => {}
        }
        if let Some(speech) = later {
            self.combat_ai.say(&speech, now);
        }
        Chosen::Act(action)
    }

    /// Starts a walk that depends on the target at `at`.
    fn begin_walk(&mut self, walk: NpcAiWalk, at: [f32; 3], stance: Stance) {
        self.combat_ai.keeps_walking = walk.ignores_new_target;
        let mut place = match walk.kind {
            WalkKind::UpTo => {
                let extra = self.wander_rng.unit() as f32 * walk.spread;
                self.combat_ai.following = Some(walk.distance + extra);
                return;
            }
            WalkKind::Beside => stance.beside(at, walk),
            WalkKind::Apart => stance.apart(at, walk.distance),
        };
        if walk.spread > 0.0 {
            let (sin, cos) = (self.wander_rng.unit() as f32 * 2.0 * PI).sin_cos();
            let far = (self.wander_rng.unit() as f32).sqrt() * walk.spread;
            place = [place[0] + cos * far, place[1] + sin * far, place[2]];
        }
        self.combat_ai.moving = Some(place);
    }

    /// Checks the short-term triggers and queues the work of the first that fires.
    /// `ShorttermTarget` runs whenever the NPC is free to act, before the
    /// pause between ordinary attacks.
    pub(super) fn fire_trigger(
        &mut self,
        target: TargetView,
        candidates: &[TargetView],
        world: AiWorld<'_>,
        now: Instant,
    ) -> bool {
        let Some(profile) = self.template.behavior.combat_ai.as_ref() else {
            return false;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.health_ratio();
        let (phase, pattern_elapsed) = self.combat_ai.enter_phase(profile, health, now);
        let phase = phase.and_then(|index| profile.phases.get(index));
        let fallback = self.template.behavior.attack_range.max(60.0);
        let enraged = self.is_enraged(now);
        let roll = self.wander_rng.unit();
        let hostile = !self.template.is_villager && self.can_be_attacked();
        let mut aimed = None;
        let at = Situation {
            elapsed,
            health,
            origin: self.xyz,
            heading: self.heading,
            target,
            candidates,
            skills: &self.attack_skills,
            fallback_range: fallback,
            recent: &self.combat_ai.recent,
            enraged,
            damaged: &self.combat_ai.damaged,
            now,
            roll,
            world,
            npc: NpcView {
                game_id: self.game_id,
                space: self.space,
                side: self.side(),
                hostile,
                spawn_xyz: self.spawn_xyz,
                home: self.home(),
                scale: self.template.scale,
                abnormalities: &self.abnormalities,
                party: self
                    .template
                    .behavior
                    .party
                    .as_ref()
                    .map_or(&[], |party| party.members.as_slice()),
                boss: self
                    .template
                    .behavior
                    .party
                    .as_ref()
                    .and_then(|party| party.boss),
                summoner: self.summoner.map(|summoner| summoner.id),
                owner: self
                    .player_owner
                    .as_ref()
                    .map(|owner| (owner.char_id, owner.target)),
            },
            work_counts: &self.combat_ai.work_counts,
            spawns_started: self.combat_ai.spawns_started,
            works: &profile.attacks,
            last_hit: self.combat_ai.last_hit,
            last_target: self.combat_ai.last_target,
            last_aggro_target: self.combat_ai.last_aggro_target,
            category_asked_at: self.combat_ai.category_asked_at,
            party_member_died: self.combat_ai.party_member_died,
            last_skill_at: self.combat_ai.last_skill_at,
            gauges: &self.combat_ai.gauges,
            pattern_elapsed: pattern_elapsed.unwrap_or(elapsed),
            last_attacker: self.last_player_attacker,
            category_asked: Cell::new(false),
            selected: Cell::new(None),
        };
        let triggers = profile.triggers_in(phase, enraged);
        let stance = self.stance(world.facing(target.char_id));
        let drawn = triggers.iter().find(|(trigger, probability)| {
            let work = profile.attack(trigger.attack);
            !work.is_some_and(|work| {
                stance.leads_away(work.action_for(enraged), target.xyz, &self.attack_skills)
            }) && self
                .combat_ai
                .trigger_ready
                .get(&trigger.id)
                .is_none_or(|&ready| now >= ready)
                && {
                    at.selected.set(None);
                    true
                }
                && holds(&trigger.conditions, &at).is_some_and(|chosen| {
                    aimed = Some(chosen);
                    true
                })
                && self.wander_rng.unit() < f64::from(*probability)
        });
        let selector_choice = at.selected.get();
        let category_asked = at.category_asked.get();
        let Some(&(trigger, _)) = drawn else {
            return false;
        };
        if selector_choice.is_some() {
            self.combat_ai.last_target = selector_choice;
        }
        if category_asked {
            self.combat_ai.category_asked_at = Some(now);
        }
        self.combat_ai.trigger_ready.insert(
            trigger.id,
            now + Duration::from_millis(u64::from(trigger.cooldown_ms)),
        );
        self.combat_ai.queued = Some(Queued {
            work: trigger.attack,
            target: aimed,
            shown: self.template.shows_picks_of(trigger.id),
        });
        true
    }

    /// Steps back from a target at `at` that is nearer than the chosen skill asks for. `false` if
    /// it is not.
    pub(super) fn steps_back(&mut self, online: &Online, at: [f32; 3], distance: f32) -> bool {
        let nearest = self.combat_ai.approach.map_or(0.0, |it| it.nearest);
        if distance >= nearest - NEAR_ENOUGH {
            return false;
        }
        let place = self.stance(None).apart(at, nearest);
        if self.step_to(online, place)
            && let Some(approach) = &mut self.combat_ai.approach
        {
            // There, or against a wall: it uses the skill from here.
            approach.nearest = 0.0;
        }
        true
    }

    /// `faces`: where its target looks, if that is a player.
    fn stance(&self, faces: Option<i16>) -> Stance {
        Stance {
            faces: faces.unwrap_or_default(),
            xyz: self.xyz,
            heading: self.heading,
            scale: self.template.scale,
            home: self.home(),
            leash_sq: self.leash_sq(),
            stays: self.is_rooted() || self.own_run_speed(Instant::now()) <= 0,
            acts_from_afar: self.template.obstacle && self.is_rooted(),
        }
    }
}

/// Where an NPC stands and how far it may stray, for its steps.
#[derive(Clone, Copy)]
struct Stance {
    xyz: [f32; 3],
    heading: i16,
    scale: f32,
    home: [f32; 3],
    leash_sq: f32,
    /// It never leaves its place, so it uses only what reaches from there.
    stays: bool,
    /// It is an object in its place, which acts however far away its target is: no pattern asks
    /// for the reach of its skill, that only keeps monsters from striking the air.
    acts_from_afar: bool,
    /// Where its target looks.
    faces: i16,
}

impl Stance {
    /// The point a scripted move walks to: fixed, or (forward, left, up) from the NPC.
    fn destination(&self, point: NpcAiMove) -> [f32; 3] {
        if !point.relative {
            return [point.x, point.y, point.z];
        }
        let (sin, cos) = (f32::from(self.heading) * (PI / 32_768.0)).sin_cos();
        [
            self.xyz[0] + cos * point.x - sin * point.y,
            self.xyz[1] + sin * point.x + cos * point.y,
            self.xyz[2] + point.z,
        ]
    }

    /// The place of `walk` beside the target at `at`.
    fn beside(&self, at: [f32; 3], walk: NpcAiWalk) -> [f32; 3] {
        let (sin, cos) = (f32::from(self.faces) * (PI / 32_768.0)).sin_cos();
        let forward = [cos * walk.x - sin * walk.y, sin * walk.x + cos * walk.y];
        [at[0] + forward[0], at[1] + forward[1], at[2]]
    }

    /// The place `distance` away from `at`, on the line to where the NPC stands.
    fn apart(&self, at: [f32; 3], distance: f32) -> [f32; 3] {
        let away = [self.xyz[0] - at[0], self.xyz[1] - at[1]];
        let length = away[0].hypot(away[1]);
        let rate = if length > 1.0 { distance / length } else { 0.0 };
        [at[0] + away[0] * rate, at[1] + away[1] * rate, at[2]]
    }

    /// Whether `action` is a step that would end so far from the NPC's place that it is about to go
    /// home and be whole again. Such steps are left out, an emulator choice.
    fn leads_away(
        &self,
        action: NpcAiAction,
        target: [f32; 3],
        skills: &[tera_datacenter::NpcAttackSkill],
    ) -> bool {
        let place = match action {
            // Many steps back are skills. One that only goes forward ends at the target.
            NpcAiAction::Skill(id) => {
                let skill = skills.iter().find(|skill| skill.skill_id == id);
                let motion = skill.map_or(&[][..], |skill| &skill.stage_anim_seqs);
                let steps = motion.iter().flatten();
                if steps.clone().all(|step| step.move_dir == 0) {
                    return false;
                }
                steps.fold(self.xyz, |at, step| {
                    let way = f32::from(self.heading.wrapping_add(step.move_dir));
                    let (sin, cos) = (way * (PI / 32_768.0)).sin_cos();
                    let far = step.distance.abs() * self.scale;
                    [at[0] + cos * far, at[1] + sin * far, at[2]]
                })
            }
            NpcAiAction::Move(point) if point.relative => self.destination(point),
            NpcAiAction::Walk(walk) if walk.kind == WalkKind::Apart => {
                self.apart(target, walk.distance + walk.spread)
            }
            NpcAiAction::Walk(walk) if walk.kind == WalkKind::Beside => self.beside(target, walk),
            _ => return false,
        };
        let strays = super::dist_sq_2d(place, self.home);
        let most = self.leash_sq * ROOM_FOR_STEPS * ROOM_FOR_STEPS;
        strays > most && strays > super::dist_sq_2d(self.xyz, self.home)
    }
}

fn skill_range(skills: &[tera_datacenter::NpcAttackSkill], id: u32, fallback: f32) -> f32 {
    skills
        .iter()
        .find(|skill| skill.skill_id == id)
        .map(tera_datacenter::NpcAttackSkill::begins_within)
        .filter(|&range| range > 0.0)
        .unwrap_or(fallback)
}

/// How far away the target of `work` may be for its skill `id`. One it walks for reaches all the
/// way.
fn work_range(
    skills: &[tera_datacenter::NpcAttackSkill],
    work: &tera_datacenter::NpcAiAttack,
    id: u32,
    fallback: f32,
) -> f32 {
    let mut known = skills.iter();
    match known.find(|skill| skill.skill_id == id && work.walks_into_reach) {
        Some(skill) if skill.farthest() > 0.0 => skill.farthest(),
        _ => skill_range(skills, id, fallback),
    }
}

fn scaled_range(range: f32, rate: f32) -> f32 {
    if rate > 0.0 { range * rate } else { range }
}

/// The deciding NPC, as the AI conditions see it.
struct NpcView<'a> {
    game_id: u64,
    space: WorldSpace,
    side: Side,
    /// Monsters count monsters as their side, villagers villagers (`GetNpcCountInRange`).
    hostile: bool,
    spawn_xyz: [f32; 3],
    home: [f32; 3],
    scale: f32,
    /// Its abnormalities with their end (`IsInAbnormality`).
    abnormalities: &'a [(u32, Instant)],
    /// Its `TerritoryData` party's templates and boss.
    party: &'a [tera_datacenter::EventNpc],
    boss: Option<tera_datacenter::EventNpc>,
    summoner: Option<u64>,
    /// The player who summoned it, with the NPC that player last struck.
    owner: Option<(i32, Option<u64>)>,
}

impl NpcView<'_> {
    /// Whether another NPC belongs to this one's group: its party, or its side without one.
    fn groups_with(&self, other: &super::fights::NpcSnapshot) -> bool {
        if self.party.is_empty() {
            other.hostile == self.hostile
        } else {
            self.party.iter().any(|member| member.key() == other.key)
        }
    }
}

/// What the AI conditions are checked against.
struct Situation<'a> {
    elapsed: Duration,
    health: f32,
    origin: [f32; 3],
    heading: i16,
    target: TargetView,
    /// The players of the hate list, highest aggro first, for target selectors.
    candidates: &'a [TargetView],
    skills: &'a [tera_datacenter::NpcAttackSkill],
    fallback_range: f32,
    recent: &'a RecentWorks,
    enraged: bool,
    damaged: &'a DamagedHits,
    now: Instant,
    /// A uniform roll in `0..1` for random target selectors.
    roll: f64,
    world: AiWorld<'a>,
    npc: NpcView<'a>,
    work_counts: &'a HashMap<u32, u32>,
    spawns_started: u32,
    /// The NPC's authored works, for queries about a work's skill.
    works: &'a [tera_datacenter::NpcAiAttack],
    last_hit: bool,
    last_target: Option<i32>,
    last_aggro_target: Option<i32>,
    category_asked_at: Option<Instant>,
    party_member_died: bool,
    last_skill_at: Option<Instant>,
    gauges: &'a HashMap<String, i32>,
    /// How long the current pattern has run (`GetPatternTime`); the combat time without
    /// patterns.
    pattern_elapsed: Duration,
    /// The player who last hit the NPC (`PcTargetByLastAttacker`).
    last_attacker: Option<i32>,
    /// Whether a recently-used skill category selector asked while checking.
    category_asked: Cell<bool>,
    /// The player a target selector chose while checking the current work.
    selected: Cell<Option<i32>>,
}

/// Checks `conditions` in order and returns the player the work aims at when they all hold.
/// A target selector (`PcTargetByDirection`, `...Ex`, `...Hp`, ...)
/// chooses a player of the hate list, and the conditions after it look at that player.
fn holds(conditions: &[NpcAiCondition], at: &Situation<'_>) -> Option<TargetView> {
    holds_from(conditions, at, at.target)
}

fn holds_from(
    conditions: &[NpcAiCondition],
    at: &Situation<'_>,
    mut target: TargetView,
) -> Option<TargetView> {
    for condition in conditions {
        match evaluate(condition, at, target) {
            Some(Some(chosen)) => {
                if chosen.npc.is_none() {
                    at.selected.set(Some(chosen.char_id));
                }
                target = chosen;
            }
            Some(None) => {}
            None => return None,
        }
    }
    Some(target)
}

/// One condition: `None` when it fails, `Some(Some(player))` when a selector chose a player.
fn evaluate(
    condition: &NpcAiCondition,
    at: &Situation<'_>,
    target: TargetView,
) -> Option<Option<TargetView>> {
    // From where to where a skill the NPC has may be used, by what the rates make of it.
    let reach = |skill_id: u32, nearest: f32, farthest: f32| {
        let mut skills = at.skills.iter();
        let skill = skills.find(|skill| skill.skill_id == skill_id)?;
        Some((
            skill.attack_range_min * nearest,
            skill.farthest() * farthest,
        ))
    };
    let select = |direction: i32,
                  spread: i32,
                  near: f32,
                  far: f32,
                  mode: u8,
                  health: Option<[f32; 2]>,
                  abnormality: Option<u32>,
                  category: Option<tera_datacenter::CategoryUse>,
                  without: Option<u32>,
                  min_stacks: Option<u32>| {
        if category.is_some_and(|used| used.within_seconds.is_some()) {
            at.category_asked.set(true);
        }
        let accepted: Vec<_> = at
            .candidates
            .iter()
            .copied()
            .filter(|view| {
                let ground = super::dist_sq_2d(at.origin, view.xyz).sqrt();
                (near..=far).contains(&ground)
                    && in_sector(view.angle, at.heading, direction, spread)
                    && health.is_none_or(|[low, high]| (low..=high).contains(&view.health))
                    && abnormality.is_none_or(|id| {
                        at.world.player_has(view.char_id, id) && stacks_reach(min_stacks)
                    })
                    && without.is_none_or(|id| !at.world.player_has(view.char_id, id))
                    && category.is_none_or(|used| {
                        at.world
                            .player_used(view.char_id, used, at.category_asked_at, at.now)
                    })
            })
            .collect();
        pick(at.origin, mode, at.roll, &accepted)
    };
    let check = |holds: bool| holds.then_some(None);
    let compare = |compare: &tera_datacenter::Compare, left: f64, right: f64| {
        check(compare.test(left, right))
    };
    match condition {
        NpcAiCondition::CombatTimeBelow(ms) => check(at.elapsed < Duration::from_millis(*ms)),
        NpcAiCondition::CombatTimeAbove(ms) => check(at.elapsed > Duration::from_millis(*ms)),
        NpcAiCondition::HealthBelow(ratio) => check(at.health < *ratio),
        NpcAiCondition::HealthAbove(ratio) => check(at.health > *ratio),
        NpcAiCondition::TargetDirAbove(degrees) => {
            check(target_dir(target.angle, at.heading) > *degrees)
        }
        NpcAiCondition::TargetDirBelow(degrees) => {
            check(target_dir(target.angle, at.heading) < *degrees)
        }
        NpcAiCondition::TargetInArea {
            direction,
            range: spread,
            min_distance,
            max_distance,
            pick: mode,
            health,
            abnormality,
            skill_category,
            without_abnormality,
            min_stacks,
        } => select(
            *direction,
            *spread,
            *min_distance,
            *max_distance,
            *mode,
            *health,
            *abnormality,
            *skill_category,
            *without_abnormality,
            *min_stacks,
        )
        .map(Some),
        NpcAiCondition::TargetInSector {
            direction,
            range: spread,
            skill_id,
            min_rate,
            max_rate,
            pick: mode,
            skill_category,
        } => {
            let (nearest, farthest) = reach(*skill_id, *min_rate, *max_rate)?;
            select(
                *direction,
                *spread,
                nearest,
                farthest,
                *mode,
                None,
                None,
                *skill_category,
                None,
                None,
            )
            .map(Some)
        }
        NpcAiCondition::InSkillRange(skill_id, min_rate, max_rate) => {
            let (nearest, farthest) = reach(*skill_id, *min_rate, *max_rate)?;
            let away = super::dist_sq_2d(at.origin, target.xyz).sqrt();
            check(away >= nearest && away <= farthest)
        }
        NpcAiCondition::TargetClassIn(classes) => {
            check(target.class.is_some_and(|class| classes.contains(&class)))
        }
        NpcAiCondition::PrevAttack {
            last_only,
            work,
            expected,
        } => check(at.recent.matches(*last_only, *work) == *expected),
        NpcAiCondition::TargetDistance { compare: op, value } => compare(
            op,
            f64::from(super::dist_sq_3d(at.origin, target.xyz).sqrt()),
            f64::from(*value),
        ),
        NpcAiCondition::TargetDistanceScaled { compare: op, value } => {
            let scale = if at.npc.scale > 0.0 {
                at.npc.scale
            } else {
                1.0
            };
            compare(
                op,
                f64::from(super::dist_sq_3d(at.origin, target.xyz).sqrt() / scale),
                f64::from(*value),
            )
        }
        NpcAiCondition::TargetHealth { compare: op, value } => {
            compare(op, f64::from(target.health), f64::from(*value))
        }
        NpcAiCondition::InAnger(expected) => check(at.enraged == *expected),
        NpcAiCondition::DamagedCount {
            seconds,
            compare: op,
            value,
        } => compare(
            op,
            f64::from(at.damaged.within(*seconds, at.now)),
            f64::from(*value),
        ),
        NpcAiCondition::InAbnormality { id, expected } => {
            let carries = at
                .npc
                .abnormalities
                .iter()
                .any(|&(carried, until)| until > at.now && at.world.is_kind(carried, *id));
            check(carries == *expected)
        }
        NpcAiCondition::TargetInAbnormality { id, expected } => {
            check(at.world.player_has(target.char_id, *id) == *expected)
        }
        NpcAiCondition::PlayersInArea {
            min_distance,
            max_distance,
            range: spread,
            offset,
            direction,
            target_only,
            compare: op,
            value,
            scaled,
        } => {
            let scale = match scaled {
                None => 1.0,
                Some(0) => at.npc.scale,
                Some(skill) => skill_range(at.skills, *skill, at.fallback_range),
            };
            let (min_distance, max_distance) = (min_distance * scale, max_distance * scale);
            let facing = at
                .heading
                .wrapping_add(((direction * 65_536 / 360) & 0xffff) as u16 as i16);
            let (sin, cos) = (f32::from(facing) * (PI / 32_768.0)).sin_cos();
            let center = [
                at.origin[0] + cos * offset,
                at.origin[1] + sin * offset,
                at.origin[2],
            ];
            let inside = |view: &TargetView| {
                let ground = super::dist_sq_2d(center, view.xyz).sqrt();
                let from_center = TargetView::new(center, view.xyz, ground, None);
                (min_distance..=max_distance).contains(&ground)
                    && in_sector(from_center.angle, at.heading, *direction, *spread)
            };
            let count = if *target_only {
                u32::from(inside(&target))
            } else {
                at.candidates.iter().filter(|view| inside(view)).count() as u32
            };
            compare(op, f64::from(count), f64::from(*value))
        }
        NpcAiCondition::AbnormalPlayers {
            abnormality,
            min_distance,
            max_distance,
            compare: op,
            value,
        } => {
            let count = at
                .world
                .players_in(at.npc.space)
                .filter(|&(char_id, xyz)| {
                    let ground = super::dist_sq_2d(at.origin, xyz).sqrt();
                    (*min_distance..=*max_distance).contains(&ground)
                        && at.world.player_has(char_id, *abnormality)
                })
                .count();
            compare(op, count as f64, f64::from(*value))
        }
        NpcAiCondition::PlayersInWorkRange {
            work,
            min_rate,
            max_rate,
            compare: op,
            value,
        } => {
            let mut works = at.works.iter();
            let NpcAiAction::Skill(skill) = works.find(|attack| attack.id == *work)?.action else {
                return None;
            };
            let (near, far) = reach(skill, *min_rate, *max_rate)?;
            let count = at
                .candidates
                .iter()
                .filter(|view| {
                    (near..=far).contains(&super::dist_sq_3d(at.origin, view.xyz).sqrt())
                })
                .count();
            compare(op, count as f64, f64::from(*value))
        }
        NpcAiCondition::NpcsInRange {
            range: reach,
            compare: op,
            value,
            scaled,
        } => {
            let reach = if *scaled {
                reach * at.npc.scale.max(f32::EPSILON)
            } else {
                *reach
            };
            let count = at.world.npcs.map_or(0, |npcs| {
                npcs.around(at.npc.side)
                    .filter(|&(id, other)| {
                        id != at.npc.game_id
                            && at.npc.groups_with(other)
                            && super::dist_sq_2d(at.origin, other.xyz) <= reach * reach
                    })
                    .count()
            });
            compare(op, count as f64, f64::from(*value))
        }
        NpcAiCondition::NpcInTerritory {
            npc,
            territory,
            expected,
        } => {
            let fence = at
                .world
                .territories
                .and_then(|events| events.territory(*territory));
            let inside = fence.is_some_and(|fence| {
                at.world.npcs.is_some_and(|npcs| {
                    npcs.around(at.npc.side)
                        .any(|(_, other)| other.key == npc.key() && fence.contains(other.xyz))
                })
            });
            check(inside == *expected)
        }
        NpcAiCondition::OutOfCombatSpace { distance, expected } => {
            let away = super::dist_sq_2d(at.origin, at.npc.home).sqrt() > *distance;
            check(away == *expected)
        }
        NpcAiCondition::PatternTime { compare: op, value } => {
            compare(op, at.pattern_elapsed.as_millis() as f64, *value)
        }
        NpcAiCondition::WorkCount {
            work,
            compare: op,
            value,
        } => compare(
            op,
            f64::from(at.work_counts.get(work).copied().unwrap_or(0)),
            f64::from(*value),
        ),
        NpcAiCondition::LastAttackHit(expected) => check(at.last_hit == *expected),
        NpcAiCondition::NpcInArea {
            direction,
            range: spread,
            min_distance,
            max_distance,
            pick: mode,
            all,
            template,
            health,
            abnormality,
            reaction,
            min_stacks,
        } => {
            let npcs = at.world.npcs?;
            let accepted: Vec<TargetView> = npcs
                .around(at.npc.side)
                .filter(|&(id, other)| {
                    let ground = super::dist_sq_2d(at.origin, other.xyz).sqrt();
                    let view = TargetView::new(at.origin, other.xyz, ground, None);
                    id != at.npc.game_id
                        && !other.returning
                        && (*all || at.npc.groups_with(other))
                        && template.is_none_or(|template| other.key.template_id == template)
                        && health.is_none_or(|[low, high]| (low..=high).contains(&other.health))
                        && abnormality.is_none_or(|id| {
                            let carries = |&carried| at.world.is_kind(carried, id);
                            other.abnormalities.iter().any(carries) && stacks_reach(*min_stacks)
                        })
                        && reaction.is_none_or(|_| other.in_reaction)
                        && (*min_distance..=*max_distance).contains(&ground)
                        && in_sector(view.angle, at.heading, *direction, *spread)
                })
                .filter_map(|(id, _)| at.world.npc_view(at.origin, id))
                .collect();
            // The index is a map: order by game ID so ties and random picks are stable.
            let mut accepted = accepted;
            accepted.sort_by_key(|view| view.npc);
            pick(at.origin, *mode, at.roll, &accepted).map(Some)
        }
        NpcAiCondition::Boss => {
            let boss = at.npc.boss?;
            let npcs = at.world.npcs?;
            let (id, _) = npcs
                .around(at.npc.side)
                .filter(|(_, other)| other.key == boss.key())
                .min_by(|a, b| {
                    super::dist_sq_2d(at.origin, a.1.xyz)
                        .total_cmp(&super::dist_sq_2d(at.origin, b.1.xyz))
                })?;
            at.world.npc_view(at.origin, id).map(Some)
        }
        NpcAiCondition::BossDistance { compare: op, value } => {
            let distance = at
                .npc
                .boss
                .zip(at.world.npcs)
                .and_then(|(boss, npcs)| {
                    npcs.around(at.npc.side)
                        .filter(|(_, other)| other.key == boss.key())
                        .map(|(_, other)| super::dist_sq_2d(at.origin, other.xyz).sqrt())
                        .min_by(f32::total_cmp)
                })
                .unwrap_or(0.0);
            compare(op, f64::from(distance), f64::from(*value))
        }
        NpcAiCondition::Owner => match at.npc.owner {
            Some((owner, _)) => at.world.player_view(at.origin, owner).map(Some),
            None => at
                .npc
                .summoner
                .and_then(|owner| at.world.npc_view(at.origin, owner))
                .map(Some),
        },
        // A player's summon aims at the monster its owner last struck.
        NpcAiCondition::OwnerTarget => match at.npc.owner {
            Some((_, target)) => target
                .and_then(|npc| at.world.npc_view(at.origin, npc))
                .map(Some),
            None => at
                .npc
                .summoner
                .and_then(|owner| at.world.npcs?.get(&owner)?.aggro_target)
                .and_then(|player| at.world.player_view(at.origin, player))
                .map(Some),
        },
        NpcAiCondition::PlayerInReaction {
            direction,
            range: spread,
            min_distance,
            max_distance,
            kind: _,
        } => at
            .candidates
            .iter()
            .find(|view| {
                let ground = super::dist_sq_2d(at.origin, view.xyz).sqrt();
                (*min_distance..=*max_distance).contains(&ground)
                    && in_sector(view.angle, at.heading, *direction, *spread)
                    && at.world.player_in_reaction(view.char_id)
            })
            .map(|view| Some(*view)),
        NpcAiCondition::TargetInReaction { kind: _, expected } => {
            let reacting = match target.npc {
                Some(id) => at
                    .world
                    .npcs
                    .and_then(|npcs| npcs.get(&id))
                    .is_some_and(|other| other.in_reaction),
                None => at.world.player_in_reaction(target.char_id),
            };
            check(reacting == *expected)
        }
        NpcAiCondition::LastAggroTarget => at
            .last_aggro_target
            .and_then(|id| at.candidates.iter().find(|view| view.char_id == id))
            .map(|view| Some(*view)),
        NpcAiCondition::DynamicSpawnCount { compare: op, value } => {
            compare(op, f64::from(at.spawns_started), f64::from(*value))
        }
        NpcAiCondition::LastTarget => at
            .last_target
            .and_then(|id| at.candidates.iter().find(|view| view.char_id == id))
            .map(|view| Some(*view)),
        NpcAiCondition::TargetNearSpawn { distance, expected } => {
            let near = super::dist_sq_2d(target.xyz, at.npc.spawn_xyz).sqrt() <= *distance;
            check(near == *expected)
        }
        NpcAiCondition::TargetClass { compare: op, value } => {
            let class = target.class?;
            compare(op, f64::from(class), f64::from(*value))
        }
        NpcAiCondition::PartyMemberDead(expected) => check(at.party_member_died == *expected),
        NpcAiCondition::TargetInDirRange { from, to } => check(in_sector(
            target.angle,
            at.heading,
            (from + to) / 2,
            (to - from).abs(),
        )),
        NpcAiCondition::SecondsSinceSkill { compare: op, value } => {
            let seconds = at.last_skill_at.map_or(60, |started| {
                at.now.saturating_duration_since(started).as_secs().min(60)
            });
            compare(op, seconds as f64, f64::from(*value))
        }
        NpcAiCondition::Health { compare: op, value } => {
            compare(op, f64::from(at.health), f64::from(*value))
        }
        NpcAiCondition::TargetDir { compare: op, value } => compare(
            op,
            f64::from(target_dir(target.angle, at.heading)),
            f64::from(*value),
        ),
        NpcAiCondition::WorkCountPair {
            left,
            right,
            compare: op,
        } => {
            let count = |work| f64::from(at.work_counts.get(work).copied().unwrap_or(0));
            compare(op, count(left), count(right))
        }
        NpcAiCondition::TargetUsedCategory { used, expected } => {
            if used.within_seconds.is_some() {
                at.category_asked.set(true);
            }
            let using = target.npc.is_none()
                && at
                    .world
                    .player_used(target.char_id, *used, at.category_asked_at, at.now);
            check(using == *expected)
        }
        NpcAiCondition::OwnerHealth { compare: op, value } => {
            let health = at
                .npc
                .summoner
                .and_then(|owner| at.world.npcs?.get(&owner))
                .map_or(0.0, |owner| owner.health);
            compare(op, f64::from(health), f64::from(*value))
        }
        NpcAiCondition::TargetInAnger(expected) => {
            let enraged = target
                .npc
                .and_then(|id| at.world.npcs?.get(&id))
                .is_some_and(|other| other.enraged);
            check(enraged == *expected)
        }
        NpcAiCondition::PartyInReaction(expected) => {
            let reacting = !at.npc.party.is_empty()
                && at.world.npcs.is_some_and(|npcs| {
                    npcs.around(at.npc.side).any(|(id, other)| {
                        id != at.npc.game_id && at.npc.groups_with(other) && other.in_reaction
                    })
                });
            check(reacting == *expected)
        }
        NpcAiCondition::DamagePerSecond {
            seconds,
            compare: op,
            value,
        } => compare(op, at.damaged.per_second(*seconds, at.now) as f64, *value),
        NpcAiCondition::EventGauge {
            name,
            compare: op,
            value,
        } => compare(
            op,
            f64::from(at.gauges.get(name).copied().unwrap_or(0)),
            *value,
        ),
        NpcAiCondition::LastAttacker => at
            .last_attacker
            .and_then(|id| at.candidates.iter().find(|view| view.char_id == id))
            .map(|view| Some(*view)),
        NpcAiCondition::Any(alternatives) => alternatives
            .iter()
            .find_map(|alternative| holds_from(alternative, at, target))
            .map(|chosen| (chosen.char_id != target.char_id).then_some(chosen)),
        NpcAiCondition::NoTarget(selector) => {
            let before = at.selected.get();
            let found = evaluate(selector, at, target).is_some();
            at.selected.set(before);
            check(!found)
        }
    }
}

/// Whether a carried abnormality reaches `min_stacks`. Abnormalities do not stack yet, so a
/// carried one counts as a single stack.
fn stacks_reach(min_stacks: Option<u32>) -> bool {
    min_stacks.is_none_or(|count| count <= 1)
}

#[cfg(test)]
mod chain_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: i32 = 65_536 / 360;

    #[test]
    fn target_dir_is_an_unwrapped_heading_difference_truncated_toward_zero() {
        assert_eq!(target_dir(0, 0), 0);
        // 59.99 degrees to the left reads 59, to the right -59.
        assert_eq!(target_dir((60 * DEG - 1) as i16, 0), 59);
        assert_eq!(target_dir((-60 * DEG + 1) as i16, 0), -59);
        // Facing +170 degrees with the target at -170 degrees: about -340, not +20.
        let heading = (170 * DEG) as i16;
        assert_eq!(target_dir((-170 * DEG) as i16, heading), -339);
    }

    #[test]
    fn sector_is_centered_on_heading_plus_direction_and_wraps_the_seam() {
        // `PcTargetByDirectionEx(270, 120, ...)`: 210..=330 degrees to the left, i.e. the right.
        assert!(in_sector((-90 * DEG) as i16, 0, 270, 120));
        assert!(!in_sector((90 * DEG) as i16, 0, 270, 120));
        // Centered on 10 degrees, the sector reaches back across 0 to -50.
        assert!(in_sector((-40 * DEG) as i16, 0, 10, 120));
        assert!(!in_sector((-80 * DEG) as i16, 0, 10, 120));
        // Heading near the seam: the center wraps to 16 bits.
        let heading = (175 * DEG) as i16;
        assert!(in_sector((-175 * DEG) as i16, heading, 10, 60));
    }

    #[test]
    fn selectors_pick_nearest_farthest_or_smallest_world_direction() {
        let at = |char_id, xyz: [f32; 3]| TargetView::new([0.0; 3], xyz, 0.0, None).of(char_id);
        let views = [
            at(1, [300.0, 0.0, 0.0]),
            at(2, [100.0, 100.0, 0.0]),
            at(3, [0.0, -500.0, 0.0]),
        ];
        assert_eq!(pick([0.0; 3], 0, 0.0, &views).unwrap().char_id, 2);
        assert_eq!(pick([0.0; 3], 1, 0.0, &views).unwrap().char_id, 3);
        assert_eq!(
            pick([0.0; 3], 2, 0.0, &views).unwrap().char_id,
            1,
            "angle 0 is smallest"
        );
        assert!(pick([0.0; 3], 0, 0.0, &[]).is_none());
        // `PcTargetByAreaRandom`: the roll indexes the accepted players.
        let random = |roll| pick([0.0; 3], PICK_RANDOM, roll, &views).unwrap().char_id;
        assert_eq!((random(0.0), random(0.5), random(0.999)), (1, 2, 3));
        assert!(pick([0.0; 3], PICK_RANDOM, 0.5, &[]).is_none());
    }

    /// A catalog that knows these abnormalities, `(id, kind)`, and the files given.
    fn catalog(kinds: &[(u32, i32)], files: &[(&str, &str)]) -> RuntimeCatalog {
        let directory = tempfile::tempdir().unwrap();
        let rows: Vec<String> = kinds
            .iter()
            .map(|(id, kind)| format!(r#"{{"Id":{id},"DurationMs":90000,"Kind":{kind}}}"#))
            .collect();
        let rows = format!("[{}]", rows.join(","));
        for (name, text) in files.iter().chain([&("abnormalities.json", rows.as_str())]) {
            std::fs::write(directory.path().join(name), text).unwrap();
        }
        RuntimeCatalog::from_cache(directory.path()).unwrap()
    }

    /// The shared parts of a test situation; `at` borrows them.
    struct Fixture {
        recent: RecentWorks,
        damaged: DamagedHits,
        work_counts: HashMap<u32, u32>,
        abnormalities: Vec<(u32, Instant)>,
        gauges: HashMap<String, i32>,
        now: Instant,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                recent: RecentWorks::default(),
                damaged: DamagedHits::default(),
                work_counts: HashMap::new(),
                abnormalities: Vec::new(),
                gauges: HashMap::new(),
                now: Instant::now(),
            }
        }

        fn at<'a>(&'a self, target: TargetView, candidates: &'a [TargetView]) -> Situation<'a> {
            Situation {
                elapsed: Duration::ZERO,
                health: 1.0,
                origin: [0.0; 3],
                heading: 0,
                target,
                candidates,
                skills: &[],
                fallback_range: 60.0,
                recent: &self.recent,
                enraged: true,
                damaged: &self.damaged,
                now: self.now,
                roll: 0.0,
                world: AiWorld::default(),
                npc: NpcView {
                    game_id: 1,
                    space: WorldSpace::Shared(5),
                    side: WorldSpace::Shared(5).into(),
                    hostile: true,
                    spawn_xyz: [0.0; 3],
                    home: [0.0; 3],
                    scale: 2.0,
                    abnormalities: &self.abnormalities,
                    party: &[],
                    boss: None,
                    summoner: None,
                    owner: None,
                },
                work_counts: &self.work_counts,
                spawns_started: 0,
                works: &[],
                last_hit: false,
                last_target: None,
                last_aggro_target: None,
                category_asked_at: None,
                party_member_died: false,
                last_skill_at: None,
                gauges: &self.gauges,
                pattern_elapsed: Duration::ZERO,
                last_attacker: None,
                category_asked: Cell::new(false),
                selected: Cell::new(None),
            }
        }
    }

    #[test]
    fn spawn_area_direction_range_class_and_own_history_queries() {
        use tera_datacenter::Compare;
        let mut fixture = Fixture::new();
        let now = fixture.now;
        fixture.damaged.record(now - Duration::from_secs(1), 30);
        fixture.damaged.record(now, 20);
        fixture.work_counts.insert(320, 2);
        fixture.work_counts.insert(321, 2);
        // A Lancer (class 1) 300 ahead and slightly left of an NPC facing +X.
        let target = TargetView::new([0.0; 3], [300.0, 20.0, 0.0], 300.0, Some(1)).of(7);
        let other = TargetView::new([0.0; 3], [-50.0, 0.0, 0.0], 50.0, Some(4)).of(8);
        let candidates = [target, other];
        let mut at = fixture.at(target, &candidates);
        let check = |at: &Situation<'_>, condition| holds(&[condition], at).is_some();
        assert!(check(
            &at,
            NpcAiCondition::TargetNearSpawn {
                distance: 400.0,
                expected: true
            }
        ));
        assert!(!check(
            &at,
            NpcAiCondition::TargetNearSpawn {
                distance: 200.0,
                expected: true
            }
        ));
        assert!(check(
            &at,
            NpcAiCondition::TargetInDirRange { from: 0, to: 90 }
        ));
        assert!(!check(
            &at,
            NpcAiCondition::TargetInDirRange { from: 90, to: 270 }
        ));
        assert!(check(
            &at,
            NpcAiCondition::TargetClass {
                compare: Compare::LessOrEqual,
                value: 8
            }
        ));
        // 50 damage over 5 seconds.
        assert!(check(
            &at,
            NpcAiCondition::DamagePerSecond {
                seconds: 5,
                compare: Compare::Equal,
                value: 10.0
            }
        ));
        assert!(check(
            &at,
            NpcAiCondition::WorkCountPair {
                left: 320,
                right: 321,
                compare: Compare::Equal
            }
        ));
        // Without a skill yet the value is capped at 60 seconds.
        assert!(check(
            &at,
            NpcAiCondition::SecondsSinceSkill {
                compare: Compare::Greater,
                value: 59
            }
        ));
        at.last_skill_at = Some(now - Duration::from_secs(3));
        assert!(!check(
            &at,
            NpcAiCondition::SecondsSinceSkill {
                compare: Compare::Greater,
                value: 5
            }
        ));
        assert!(!check(&at, NpcAiCondition::PartyMemberDead(true)));
        at.party_member_died = true;
        assert!(check(&at, NpcAiCondition::PartyMemberDead(true)));
        assert!(holds(&[NpcAiCondition::LastAttacker], &at).is_none());
        at.last_attacker = Some(8);
        assert_eq!(
            holds(&[NpcAiCondition::LastAttacker], &at).map(|view| view.char_id),
            Some(8)
        );
        assert!(check(
            &at,
            NpcAiCondition::Health {
                compare: Compare::Equal,
                value: 1.0
            }
        ));
        // Players are never in anger.
        assert!(check(&at, NpcAiCondition::TargetInAnger(false)));
    }

    #[test]
    fn numeric_queries_compare_distance_target_health_anger_and_recent_hits() {
        use tera_datacenter::Compare;
        let mut fixture = Fixture::new();
        let now = fixture.now;
        for ago in [70, 8, 2, 1] {
            fixture.damaged.record(now - Duration::from_secs(ago), 1);
        }
        fixture.damaged.record(now, 1);
        // The 70 s old hit left the 64 s ring when the later ones arrived.
        assert_eq!(fixture.damaged.within(64, now), 4);
        assert_eq!(fixture.damaged.within(3, now), 3);
        let target = TargetView::new([0.0; 3], [300.0, 0.0, 400.0], 300.0, None)
            .of(7)
            .with_health(30, 100);
        let at = fixture.at(target, &[]);
        let check = |condition| holds(&[condition], &at).is_some();
        // 3D distance: 500 although the ground distance is 300; 250 over the NPC scale of 2.
        assert!(check(NpcAiCondition::TargetDistance {
            compare: Compare::Greater,
            value: 450.0
        }));
        assert!(check(NpcAiCondition::TargetDistanceScaled {
            compare: Compare::Equal,
            value: 250.0
        }));
        assert!(check(NpcAiCondition::TargetHealth {
            compare: Compare::Less,
            value: 0.5
        }));
        assert!(!check(NpcAiCondition::InAnger(false)));
        assert!(check(NpcAiCondition::DamagedCount {
            seconds: 3,
            compare: Compare::Equal,
            value: 3
        }));
        assert!(!check(NpcAiCondition::DamagedCount {
            seconds: 10,
            compare: Compare::Less,
            value: 2
        }));
    }

    #[test]
    fn own_state_queries_read_abnormalities_spawn_distance_work_counts_and_hits() {
        use tera_datacenter::Compare;
        let mut fixture = Fixture::new();
        let now = fixture.now;
        let catalog = catalog(&[(700, 28_803), (28_804, 5), (701, 9)], &[]);
        let soon = now + Duration::from_secs(5);
        fixture.abnormalities = vec![(700, soon), (28_804, soon), (701, now)];
        fixture.work_counts.insert(210, 2);
        let target = TargetView::new([0.0; 3], [100.0, 0.0, 0.0], 100.0, None).of(7);
        let mut at = fixture.at(target, &[]);
        at.world.catalog = Some(&catalog);
        at.origin = [1300.0, 0.0, 0.0];
        at.last_hit = true;
        let check = |at: &Situation<'_>, condition| holds(&[condition], at).is_some();
        assert!(check(
            &at,
            NpcAiCondition::InAbnormality {
                id: 28803,
                expected: true
            }
        ));
        // The number names a kind, not an ID that happens to be the same.
        assert!(check(
            &at,
            NpcAiCondition::InAbnormality {
                id: 28804,
                expected: false
            }
        ));
        // An abnormality that ended this instant no longer counts.
        assert!(check(
            &at,
            NpcAiCondition::InAbnormality {
                id: 9,
                expected: false
            }
        ));
        assert!(check(
            &at,
            NpcAiCondition::OutOfCombatSpace {
                distance: 1200.0,
                expected: true
            }
        ));
        assert!(!check(
            &at,
            NpcAiCondition::OutOfCombatSpace {
                distance: 1500.0,
                expected: true
            }
        ));
        assert!(check(
            &at,
            NpcAiCondition::WorkCount {
                work: 210,
                compare: Compare::Greater,
                value: 0
            }
        ));
        assert!(check(
            &at,
            NpcAiCondition::WorkCount {
                work: 903,
                compare: Compare::Equal,
                value: 0
            }
        ));
        assert!(check(&at, NpcAiCondition::LastAttackHit(true)));
        at.pattern_elapsed = Duration::from_secs(20);
        assert!(check(
            &at,
            NpcAiCondition::PatternTime {
                compare: Compare::Greater,
                value: 15_000.0
            }
        ));
    }

    #[test]
    fn hp_and_area_selectors_filter_and_order_the_hate_list() {
        use tera_datacenter::Compare;
        let fixture = Fixture::new();
        let at_xyz = |char_id, xyz: [f32; 3], hp| {
            TargetView::new([0.0; 3], xyz, 0.0, None)
                .of(char_id)
                .with_health(hp, 100)
        };
        let views = [
            at_xyz(1, [100.0, 0.0, 0.0], 90),
            at_xyz(2, [200.0, 0.0, 0.0], 15),
            at_xyz(3, [-150.0, 0.0, 0.0], 5),
        ];
        let at = fixture.at(views[0], &views);
        let by_hp = |pick, health| NpcAiCondition::TargetInArea {
            direction: 0,
            range: 360,
            min_distance: 0.0,
            max_distance: 300.0,
            pick,
            health,
            abnormality: None,
            skill_category: None,
            without_abnormality: None,
            min_stacks: None,
        };
        // `PcTargetByHp(1,360,0,300,0,0.2,0)`: the nearest below 20 % HP.
        assert_eq!(
            holds(&[by_hp(0, Some([0.0, 0.2]))], &at).unwrap().char_id,
            3
        );
        assert_eq!(holds(&[by_hp(3, None)], &at).unwrap().char_id, 3);
        assert_eq!(holds(&[by_hp(4, None)], &at).unwrap().char_id, 1);
        assert_eq!(holds(&[by_hp(PICK_FIRST, None)], &at).unwrap().char_id, 1);
        assert!(holds(&[by_hp(0, Some([0.5, 0.6]))], &at).is_none());
        // `== 0`: no player qualifies, so the target stays.
        at.selected.set(None);
        let none = NpcAiCondition::NoTarget(Box::new(by_hp(0, Some([0.5, 0.6]))));
        assert_eq!(holds(&[none], &at).unwrap().char_id, 1);
        assert!(at.selected.get().is_none());
        // `GetRangePcNum(0, 200, 90, 0, 180, 0)`: one player within 200 behind the NPC.
        let behind = |target_only, value| NpcAiCondition::PlayersInArea {
            min_distance: 0.0,
            max_distance: 200.0,
            range: 90,
            offset: 0.0,
            direction: 180,
            target_only,
            compare: Compare::Equal,
            value,
            scaled: None,
        };
        assert!(holds(&[behind(false, 1)], &at).is_some());
        assert!(holds(&[behind(true, 0)], &at).is_some());
        // `OR`: the first alternative that holds decides the target.
        let any = NpcAiCondition::Any(vec![vec![by_hp(0, Some([0.5, 0.6]))], vec![by_hp(1, None)]]);
        assert_eq!(holds(&[any], &at).unwrap().char_id, 2);
        at.selected.set(None);
        assert_eq!(
            holds(
                &[
                    by_hp(1, None),
                    NpcAiCondition::TargetHealth {
                        compare: Compare::Less,
                        value: 0.2
                    }
                ],
                &at
            )
            .unwrap()
            .char_id,
            2,
            "later terms look at the selected player"
        );
        assert_eq!(at.selected.get(), Some(2));
    }

    #[test]
    fn npc_selectors_aim_at_party_members_the_boss_and_the_owner() {
        use super::super::fights::NpcSnapshot;
        use tera_datacenter::{EventNpc, QuestNpc};
        let snapshot = |template, xyz, health: f32, abnormalities: Vec<u32>| NpcSnapshot {
            solid: Vec::new(),
            side: WorldSpace::Shared(5).into(),
            xyz,
            body: crate::game::hit_area::Body {
                center: xyz,
                radius: 0.0,
                height: 0.0,
            },
            hostile: true,
            ally_fighter: false,
            returning: false,
            key: QuestNpc {
                hunting_zone_id: 10,
                template_id: template,
            },
            health,
            abnormalities,
            in_reaction: template == 22,
            staggered: false,
            aggro_target: (template == 30).then_some(7),
            enraged: false,
        };
        let index: NpcIndex = [
            (2, snapshot(20, [100.0, 0.0, 0.0], 0.3, vec![700])),
            (3, snapshot(21, [200.0, 0.0, 0.0], 0.9, vec![])),
            (4, snapshot(22, [150.0, 0.0, 0.0], 1.0, vec![])),
            (5, snapshot(30, [300.0, 0.0, 0.0], 1.0, vec![])),
            (6, snapshot(99, [50.0, 0.0, 0.0], 0.1, vec![])),
        ]
        .into_iter()
        .collect();
        let party = [20, 21, 22, 30].map(|template_id| EventNpc {
            hunting_zone_id: 10,
            template_id,
        });
        let fixture = Fixture::new();
        let target = TargetView::new([0.0; 3], [10.0, 0.0, 0.0], 10.0, None).of(7);
        let mut at = fixture.at(target, &[]);
        let catalog = catalog(&[(700, 45_603)], &[]);
        at.world = AiWorld {
            npcs: Some(&index),
            catalog: Some(&catalog),
            ..AiWorld::default()
        };
        at.npc.party = &party;
        at.npc.boss = Some(party[3]);
        at.npc.summoner = Some(5);
        let area = |pick, all, health, abnormality, reaction| NpcAiCondition::NpcInArea {
            direction: 0,
            range: 360,
            min_distance: 0.0,
            max_distance: 1000.0,
            pick,
            all,
            template: None,
            health,
            abnormality,
            reaction,
            min_stacks: None,
        };
        let chosen = |condition| holds(&[condition], &at).and_then(|view| view.npc);
        // The nearest party member; 99:99 is closer but outside the party.
        assert_eq!(chosen(area(0, false, None, None, None)), Some(2));
        assert_eq!(chosen(area(0, true, None, None, None)), Some(6));
        assert_eq!(chosen(area(4, false, None, None, None)), Some(4));
        assert_eq!(
            chosen(area(0, false, Some([0.5, 1.0]), None, None)),
            Some(4)
        );
        assert_eq!(
            chosen(area(PICK_FIRST, false, None, Some(45603), None)),
            Some(2)
        );
        assert_eq!(
            chosen(area(PICK_FIRST, false, None, None, Some(0))),
            Some(4)
        );
        assert_eq!(chosen(NpcAiCondition::Boss), Some(5));
        assert!(
            holds(
                &[NpcAiCondition::BossDistance {
                    compare: tera_datacenter::Compare::Equal,
                    value: 300.0
                }],
                &at
            )
            .is_some()
        );
        assert_eq!(chosen(NpcAiCondition::Owner), Some(5));
        // An NPC choice is not a player choice for `PcTargetByLastTarget`.
        assert!(at.selected.get().is_none());
        // Party members count toward `GetNpcCountInRange`, other NPCs do not.
        assert!(
            holds(
                &[NpcAiCondition::NpcsInRange {
                    range: 1000.0,
                    compare: tera_datacenter::Compare::Equal,
                    value: 4,
                    scaled: false,
                }],
                &at
            )
            .is_some()
        );
    }

    /// Shandra Manaya (427:2005) marks three players, waits (work 75) and then breaks loose
    /// (work 57, skill 2204) if one of the three marks is missing.
    #[test]
    fn a_failed_mechanic_is_punished_and_a_passed_one_is_not() {
        let mut catalog = catalog(
            &[
                (47_702_900, 28_899),
                (98_850_092, 28_900),
                (30_471_006, 28_901),
            ],
            &[
                (
                    "npcs.tsv",
                    "header\n427\t2005\t302120\t60\t1000\t1\t0\tShandra\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t[]\n",
                ),
                (
                    "npc_skills.json",
                    r#"[{"HuntingZoneId":427,"TemplateId":2005,"Skills":[
                        {"SkillId":1310,"AttackRange":500},{"SkillId":2204,"AttackRange":500}]}]"#,
                ),
            ],
        );
        catalog.load_embedded_world_content().unwrap();
        let now = Instant::now();
        // What follows the wait while the first players of the room carry `marks`.
        let after_the_wait = |marks: &[u32], paused: bool| {
            let space = WorldSpace::Shared(5);
            let mut registry = super::super::NpcRegistry::default();
            let mut online = Online::default();
            let key = tera_datacenter::QuestNpc {
                hunting_zone_id: 427,
                template_id: 2005,
            };
            registry.gm_spawn(&online, &catalog, space, (key, 1), ([0.0; 3], 0));
            let npc = registry.npcs.values_mut().next().unwrap();
            for id in 1..=3 {
                let mut player = super::super::tick_bench::player(id, 5, Default::default());
                (player.x, player.y) = (100.0 * id as f32, 0.0);
                let until = tokio::time::Instant::now() + Duration::from_secs(90);
                let mark = marks.get(id as usize - 1);
                player.abnormalities.extend(mark.map(|&mark| (mark, until)));
                online.players.insert(id, player);
                npc.add_aggro(id, 100.0 / f64::from(id));
            }
            let views = npc.hate_list_views(&online);
            let world = AiWorld {
                online: Some(&online),
                catalog: Some(&catalog),
                ..AiWorld::default()
            };
            npc.combat_ai.started = Some(now);
            npc.combat_ai.queued = Some(Queued {
                work: 75,
                target: None,
                shown: false,
            });
            let wait = npc.choose_work_for(views[0], &views, world, now);
            assert!(matches!(wait, Chosen::Act(NpcAiAction::Skill(1310))));
            npc.combat_ai.finish_work();
            npc.next_attack_at = paused.then(|| now + Duration::from_secs(1));
            npc.choose_work_for(views[0], &views, world, now)
        };
        let punished = |chosen: &Chosen| matches!(chosen, Chosen::Act(NpcAiAction::Skill(2204)));
        // Every boss has marks of its own; the kinds tell that all three are there.
        let all = [47_702_900, 98_850_092, 30_471_006];
        for paused in [false, true] {
            assert!(punished(&after_the_wait(&[], paused)));
            assert!(punished(&after_the_wait(&all[..2], paused)));
            // The kind's own number is no mark.
            assert!(punished(&after_the_wait(&[all[0], all[1], 28_901], paused)));
            assert!(!punished(&after_the_wait(&all, paused)));
        }
        // The chain has ended, and the pause after the last attack counts again.
        assert!(matches!(after_the_wait(&all, true), Chosen::Pause));
    }

    #[test]
    fn nightmare_rk_9_wipes_only_with_its_mark() {
        let mut catalog = catalog(
            &[(9_350_074, 48_074), (9_350_075, 48_075)],
            &[
                (
                    "npcs.tsv",
                    "header\n935\t3000\t1\t65\t1000\t1\t0\tRK-9\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t[]\n",
                ),
                (
                    "npc_skills.json",
                    r#"[{"HuntingZoneId":935,"TemplateId":3000,"Skills":[
                        {"SkillId":1321,"AttackRange":500},{"SkillId":1322,"AttackRange":500}]}]"#,
                ),
            ],
        );
        catalog.load_embedded_world_content().unwrap();
        let now = Instant::now();
        // What follows skill 1321 while the boss carries `marks`.
        let next = |marks: &[u32]| {
            let mut registry = super::super::NpcRegistry::default();
            let mut online = Online::default();
            let key = tera_datacenter::QuestNpc {
                hunting_zone_id: 935,
                template_id: 3000,
            };
            let space = WorldSpace::Shared(5);
            registry.gm_spawn(&online, &catalog, space, (key, 1), ([0.0; 3], 0));
            let npc = registry.npcs.values_mut().next().unwrap();
            let mut player = super::super::tick_bench::player(1, 5, Default::default());
            (player.x, player.y) = (100.0, 0.0);
            online.players.insert(1, player);
            npc.add_aggro(1, 100.0);
            let until = now + Duration::from_secs(90);
            npc.abnormalities
                .extend(marks.iter().map(|&mark| (mark, until)));
            let views = npc.hate_list_views(&online);
            let world = AiWorld {
                online: Some(&online),
                catalog: Some(&catalog),
                ..AiWorld::default()
            };
            npc.combat_ai.started = Some(now);
            npc.combat_ai.queued = Some(Queued {
                work: 220,
                target: None,
                shown: false,
            });
            let first = npc.choose_work_for(views[0], &views, world, now);
            assert!(matches!(first, Chosen::Act(NpcAiAction::Skill(1321))));
            npc.combat_ai.finish_work();
            npc.choose_work_for(views[0], &views, world, now)
        };
        let wipes = |chosen: Chosen| matches!(chosen, Chosen::Act(NpcAiAction::Skill(1322)));
        assert!(!wipes(next(&[])));
        assert!(wipes(next(&[9_350_074])));
        assert!(!wipes(next(&[9_350_074, 9_350_075])));
    }

    #[test]
    fn kylos_strikes_with_his_wings_and_tail() {
        let mut catalog = catalog(
            &[],
            &[
                (
                    "npcs.tsv",
                    "header\n782\t3000\t1\t65\t1000\t1\t0\tKylos\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t[]\n",
                ),
                (
                    "npc_skills.json",
                    r#"[{"HuntingZoneId":782,"TemplateId":3000,"Skills":[
                        {"SkillId":1101,"AttackRange":500},{"SkillId":1104,"AttackRange":500},
                        {"SkillId":1160,"AttackRange":500},{"SkillId":1161,"AttackRange":500}]}]"#,
                ),
            ],
        );
        catalog.load_embedded_world_content().unwrap();
        let now = Instant::now();
        // What he does after a work that starts no event of the dungeon but only chooses.
        let next = |work: u32, seed: u64| {
            let mut registry = super::super::NpcRegistry::default();
            let mut online = Online::default();
            let key = tera_datacenter::QuestNpc {
                hunting_zone_id: 782,
                template_id: 3000,
            };
            let space = WorldSpace::Shared(5);
            registry.gm_spawn(&online, &catalog, space, (key, 1), ([0.0; 3], 0));
            let npc = registry.npcs.values_mut().next().unwrap();
            npc.wander_rng = crate::damage::SplitMix(seed);
            let mut player = super::super::tick_bench::player(1, 5, Default::default());
            (player.x, player.y) = (100.0, 0.0);
            online.players.insert(1, player);
            npc.add_aggro(1, 100.0);
            let views = npc.hate_list_views(&online);
            let world = AiWorld {
                online: Some(&online),
                catalog: Some(&catalog),
                ..AiWorld::default()
            };
            npc.combat_ai.started = Some(now);
            npc.combat_ai.queued = Some(Queued {
                work,
                target: None,
                shown: false,
            });
            let chosen = npc.choose_work_for(views[0], &views, world, now);
            assert!(matches!(chosen, Chosen::Act(NpcAiAction::Event(0))));
            assert_eq!(npc.combat_ai.pending_event, None);
            npc.combat_ai.finish_work();
            match npc.choose_work_for(views[0], &views, world, now) {
                Chosen::Act(NpcAiAction::Skill(id)) => id,
                _ => 0,
            }
        };
        let all = |work| {
            (0..40)
                .map(|seed| next(work, seed))
                .collect::<std::collections::HashSet<_>>()
        };
        assert_eq!(all(101), [1101, 1104].into());
        assert_eq!(all(12), [1160, 1161].into());
    }

    #[test]
    fn last_target_returns_to_the_player_a_selector_chose() {
        let fixture = Fixture::new();
        let views = [
            TargetView::new([0.0; 3], [100.0, 0.0, 0.0], 100.0, None).of(1),
            TargetView::new([0.0; 3], [200.0, 0.0, 0.0], 200.0, None).of(2),
        ];
        let mut at = fixture.at(views[0], &views);
        assert!(holds(&[NpcAiCondition::LastTarget], &at).is_none());
        at.last_target = Some(2);
        assert_eq!(
            holds(&[NpcAiCondition::LastTarget], &at).unwrap().char_id,
            2
        );
        // A last target that left the hate list cannot be chosen.
        at.last_target = Some(9);
        assert!(holds(&[NpcAiCondition::LastTarget], &at).is_none());
    }
    #[test]
    fn recent_works_hold_the_last_ten_and_start_in_slot_one() {
        let mut recent = RecentWorks::default();
        assert!(recent.matches(true, 0), "slot zero starts empty");
        for work in 1..=11 {
            recent.push(work);
        }
        assert!(recent.matches(true, 11));
        assert!(!recent.matches(true, 10));
        assert!(recent.matches(false, 2));
        assert!(
            !recent.matches(false, 1),
            "the eleventh push overwrote the first"
        );
    }

    #[test]
    fn npc_in_territory_looks_for_the_template_inside_the_fence() {
        use super::super::fights::NpcSnapshot;
        use tera_datacenter::{DungeonEvents, EventNpc, EventTerritory, QuestNpc};
        let snapshot = |template, xyz| NpcSnapshot {
            solid: Vec::new(),
            side: WorldSpace::Shared(5).into(),
            xyz,
            body: crate::game::hit_area::Body {
                center: xyz,
                radius: 0.0,
                height: 0.0,
            },
            hostile: true,
            ally_fighter: false,
            returning: false,
            key: QuestNpc {
                hunting_zone_id: 10,
                template_id: template,
            },
            health: 1.0,
            abnormalities: Vec::new(),
            in_reaction: false,
            staggered: false,
            aggro_target: None,
            enraged: false,
        };
        let mut events = DungeonEvents::default();
        events.extend(
            Vec::new(),
            vec![EventTerritory {
                id: 77,
                npcs: Vec::new(),
                fence: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
                min_z: -10.0,
                max_z: 10.0,
                ..Default::default()
            }],
        );
        let index: NpcIndex = [
            (2, snapshot(20, [50.0, 50.0, 0.0])),
            (3, snapshot(21, [500.0, 0.0, 0.0])),
        ]
        .into_iter()
        .collect();
        let fixture = Fixture::new();
        let target = TargetView::new([0.0; 3], [10.0, 0.0, 0.0], 10.0, None).of(7);
        let inside = |template, expected| NpcAiCondition::NpcInTerritory {
            npc: EventNpc {
                hunting_zone_id: 10,
                template_id: template,
            },
            territory: 77,
            expected,
        };
        {
            let mut at = fixture.at(target, &[]);
            at.world = AiWorld {
                npcs: Some(&index),
                territories: Some(&events),
                ..AiWorld::default()
            };
            assert!(holds(&[inside(20, true)], &at).is_some());
            assert!(holds(&[inside(20, false)], &at).is_none());
            assert!(
                holds(&[inside(21, true)], &at).is_none(),
                "21 stands outside"
            );
            assert!(holds(&[inside(21, false)], &at).is_some());
            let unknown = NpcAiCondition::NpcInTerritory {
                npc: EventNpc {
                    hunting_zone_id: 10,
                    template_id: 20,
                },
                territory: 78,
                expected: true,
            };
            assert!(holds(&[unknown], &at).is_none(), "no fence, nobody inside");
        }
        // Another space does not count, nor does the fight of one who is back for a quest.
        let boss = QuestNpc {
            hunting_zone_id: 10,
            template_id: 1,
        };
        for side in [
            WorldSpace::Shared(6).into(),
            Side::of_encore(WorldSpace::Shared(5), boss),
        ] {
            let elsewhere = NpcSnapshot {
                side,
                ..snapshot(20, [50.0, 50.0, 0.0])
            };
            let index: NpcIndex = [(2, elsewhere)].into_iter().collect();
            let mut at = fixture.at(target, &[]);
            at.world = AiWorld {
                npcs: Some(&index),
                territories: Some(&events),
                ..AiWorld::default()
            };
            assert!(holds(&[inside(20, true)], &at).is_none());
        }
    }

    #[test]
    fn target_view_uses_the_tera_angle_conversion() {
        let view = TargetView::new([0.0; 3], [0.0, 100.0, 0.0], 100.0, None);
        assert_eq!(
            view.angle,
            (std::f32::consts::FRAC_PI_2 * UNITS_PER_RADIAN) as i16
        );
        let behind = TargetView::new([0.0; 3], [-100.0, 0.0, 0.0], 100.0, None);
        assert_eq!(behind.angle, (PI * UNITS_PER_RADIAN) as i32 as i16);
    }
}
