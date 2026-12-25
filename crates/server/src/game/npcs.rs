// SPDX-License-Identifier: AGPL-3.0-only
mod damage;
mod drops;
mod obstacles;
mod simulation;
mod targeting;
pub use damage::SkillAbnormality;
pub use obstacles::{OPEN, Obstacles, PLAYER_BODY};
pub use targeting::NpcTargetInfo;
pub use targeting::TargetQuery;
#[cfg(test)]
mod tests;

use parking_lot::Mutex;

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    f32::consts::PI,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::time::Instant;

mod aggro;
mod air;
mod battlegrounds;
pub use air::Taker;
mod combat;
mod combat_ai;
mod debug;
mod event_triggers;
mod events;
mod fear;
mod fights;
mod geo;
mod gifts;
mod gm;
pub use gm::GmNpcAction;
pub use player_summons::SummonRequest;
mod loot;
pub(crate) use loot::roll_loot_bags;
mod missions;
pub use missions::MissionRefusal;
mod movement;
mod parts;
mod perception;
mod player_summons;
mod population;
mod presentation;
pub(crate) use presentation::is_objective_arrow;
mod reactions;
mod records;
pub use reactions::{CHAIN_NEAR, CHAIN_REACH, Dragged, area_reaction};
mod rings;
pub(crate) use rings::Rings;
mod spawn;
mod summons;
mod tally;
pub use tally::{Kill, Reward, Striker, Tally};

pub use aggro::AggroSource;
use combat::ActiveNpcAttack;
#[cfg(test)]
use combat::NpcImpact;
use debug::{debug_passive, is_invisible, recovery_off};
pub use debug::{set_invisible, set_no_recovery};

use crate::party::{CopyId, CopyKind};
use tera_assets::constant;
use tera_datacenter::RuntimeCatalog;
use tera_datacenter::{EncounterSpawn, NpcAttackSkill, NpcTemplate, QuestNpc};
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    fallbacks::Usage,
    online::{Online, Player, Players, game_id},
    party::DropOwners,
};

pub const GOLD_ITEM_ID: u32 = 20_000_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NpcStatus {
    Peace = 0,
    Caution = 1,
    Combat = 2,
    Return = 3,
    Dead = 4,
}

impl NpcStatus {
    pub(crate) fn encode_with_enrage(
        self,
        game_id: u64,
        hp_level: i32,
        target: u64,
        enraged: bool,
        remaining_enrage_ms: i32,
    ) -> io::Result<Vec<u8>> {
        S_NPC_STATUS {
            GameId: game_id,
            Enraged: enraged,
            RemainingEnrageTime: remaining_enrage_ms.max(0),
            HpLevel: hp_level,
            Target: target,
            Status: self as i32,
        }
        .encode()
    }
}

/// Height difference a projectile still treats as the same level: the aim point sits on the
/// target's body while NPC positions are at its feet.
pub const PROJECTILE_HEIGHT_TOLERANCE: f32 = 200.0;
static NEXT_WORLD_NPC_ID: AtomicU64 = AtomicU64::new(0x0000_A000_0000_0001);
static NEXT_DROP_ID: AtomicU64 = AtomicU64::new(0x0000_D000_0000_0001);

pub type WorldNpcs = Arc<Mutex<NpcRegistry>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorldSpace {
    /// A continent that everybody shares.
    Shared(i32),
    /// A copy of a dungeon.
    Copy(i32, CopyId),
}

impl WorldSpace {
    pub fn for_player(online: &Online, zone: i32, char_id: i32) -> Self {
        if let Some(&(_, copy)) = online
            .instances
            .get(&char_id)
            .filter(|(dungeon, _)| *dungeon == zone)
        {
            Self::Copy(zone, copy)
        } else {
            Self::Shared(zone)
        }
    }

    pub fn zone_id(self) -> i32 {
        match self {
            Self::Shared(zone) | Self::Copy(zone, _) => zone,
        }
    }

    /// Whether it is a dungeon, where a party shares its kills at any distance.
    pub(crate) fn is_dungeon(self) -> bool {
        let zone = self.zone_id();
        let copied = self.copy().is_some() && tera_assets::dungeon_place(zone).is_some();
        copied || tera_assets::dungeon_rule(zone).is_some()
    }

    pub fn copy(self) -> Option<CopyId> {
        match self {
            Self::Shared(_) => None,
            Self::Copy(_, copy) => Some(copy),
        }
    }

    /// Whether this is a copy made for that.
    pub(crate) fn is_for(self, kind: CopyKind) -> bool {
        self.copy().is_some_and(|copy| copy.kind == kind)
    }

    pub(crate) fn contains_player(self, player: &Player) -> bool {
        player.zone == self.zone_id() && player.instance == self.copy()
    }
}

/// What an NPC's running abnormalities allow it this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcEffects {
    /// A stun (type 211).
    pub stunned: bool,
    /// Anything that takes control of it, stuns among them (types 211, 212, 246 and 340): it
    /// drops what it does and stands.
    pub held: bool,
    /// Fear (type 232): it drops what it does and runs.
    pub frightened: bool,
    /// A skill restraint without categories (type 210): no new attack.
    pub silenced: bool,
    /// Multiplier of the distance its skill stages move it (type 28).
    pub skill_move_rate: f32,
    /// Its run speed when abnormalities may change it (type 5); walking is never slowed.
    pub run_speed: Option<i16>,
    /// Pace of the skills it starts (types 24 and 45).
    pub attack_speed: f32,
    /// Type 45 runs, which also changes the pace of skills that otherwise keep theirs.
    pub paces_every_skill: bool,
}

impl Default for NpcEffects {
    fn default() -> Self {
        Self {
            stunned: false,
            held: false,
            frightened: false,
            silenced: false,
            skill_move_rate: 1.0,
            run_speed: None,
            attack_speed: 1.0,
            paces_every_skill: false,
        }
    }
}

/// Two-stage air reaction lifecycle:
/// - Stage 0 (`now < airborne_until`): airborne / juggleable (`DoingAirReaction`).
/// - Stage 1 (`airborne_until <= now < standing_until`): landing + `DownEnd` stand-up
///   (`DoingAirReactionStanding`); the NPC holds position without sending `S_AIR_REACTION_END`.
#[derive(Clone, Copy, Debug)]
pub struct AirReactionState {
    pub airborne_until: Instant,
    pub standing_until: Instant,
    pub dest_xyz: [f32; 3],
    pub landed: bool,
}

impl AirReactionState {
    pub fn is_airborne(&self, now: Instant) -> bool {
        now < self.airborne_until
    }

    pub fn is_active(&self, now: Instant) -> bool {
        now < self.standing_until
    }
}

/// The one shield a creature has, whichever abnormality gave it.
#[derive(Default)]
struct NpcShield {
    /// Damage it still absorbs.
    pool: i64,
    /// The abnormality that filled the pool last.
    giver: u32,
    /// Absorbed damage the viewers have not been told about.
    absorbed: i64,
    /// It was used up; its abnormality ends with the next tick.
    broken: bool,
}

pub struct SpawnedNpc {
    pub game_id: u64,
    pub space: WorldSpace,
    pub template: NpcTemplate,
    presentation: presentation::Presentation,
    pub attack_skills: Arc<[NpcAttackSkill]>,
    pub spawn_xyz: [f32; 3],
    pub spawn_heading: i16,
    /// Where it stood when it last left its peace.
    fought_from: Option<[f32; 3]>,
    pub xyz: [f32; 3],
    pub heading: i16,
    pub hp: i64,
    pub max_hp: i64,
    pub alive: bool,
    pub passive: bool,
    patrol_points: Vec<[f32; 3]>,
    patrol_index: usize,
    /// It walks its route once and stays at the end.
    one_way: bool,
    next_patrol_at: Option<Instant>,
    next_balloon_at: Option<Instant>,
    /// Destination of the current peace-state random move.
    wander_target: Option<[f32; 3]>,
    wander_rng: crate::damage::SplitMix,
    pub alert_target: Option<i32>,
    /// Walking back to the spawn point after losing the target (FSM return state).
    returning: bool,
    /// The state the client last saw (`S_NPC_STATUS`).
    state: NpcStatus,
    /// The state the events of its space last heard of.
    noted_state: NpcStatus,
    /// The NPC ignores perception until this time after it becomes visible, so the client can
    /// finish loading its model before movement and combat packets arrive.
    engage_after: Option<Instant>,
    pub aggro_target: Option<i32>,
    pub active_attack: Option<ActiveNpcAttack>,
    pub air_reaction: Option<AirReactionState>,
    /// The stagger or knockdown it is in.
    pub reaction: Option<crate::game::reactions::Reaction>,
    /// The breakable parts that events have opened so far.
    parts: HashMap<u32, parts::Part>,
    /// How worn it is by knockdowns and by staggers.
    wear: [reactions::Wear; 2],
    /// What its running abnormalities allow, refreshed every tick.
    pub effects: NpcEffects,
    pub next_attack_at: Option<Instant>,
    combat_ai: combat_ai::CombatAiState,
    /// Number of attacks started; rotates through the skills in range.
    attacks_started: usize,
    pub respawn_at: Option<Instant>,
    encounter: Option<(EncounterSpawn, tokio::time::Instant)>,
    work_origin: Option<(i32, [f32; 3])>,
    /// Kinds of abnormalities the NPC grew resistant to.
    repeats: Vec<events::Repeat>,
    /// Abnormalities a scripted event or skill put on the NPC, with their end.
    abnormalities: Vec<(u32, Instant)>,
    /// Stacks of the running abnormalities.
    abnormality_levels: HashMap<u32, u32>,
    /// What ended abnormalities leave behind, started once the current change is complete.
    abnormality_follow_ups: Vec<tera_datacenter::FollowUp>,
    /// HP changes of abnormalities that have just begun, with their stacks and their caster.
    hp_changes: Vec<(tera_datacenter::HpChange, u32, Option<u64>)>,
    /// The game IDs of those who put the running abnormalities on.
    abnormality_casters: HashMap<u32, u64>,
    shield: NpcShield,
    /// Damage taken since those abnormalities began that end after a certain amount.
    abnormality_damage: HashMap<u32, i64>,
    /// What it carried when it went home, which leaves only what survives death.
    left_behind: Vec<u32>,
    /// Skills whose abnormality kills it, left out where no authored AI asks for them.
    suicides: Vec<u32>,
    /// The skill a device repeats while players are near, and the time between two starts.
    repeated_skill: Option<(u32, Duration)>,
    /// The skill it casts when it dies.
    death_skill: Option<u32>,
    /// What it still does although it is dead.
    last_act: Option<LastAct>,
    /// Its flight while it is frightened.
    fear: Option<fear::Fear>,
    /// Somebody else has just taken control of it, which breaks off what it does.
    cut_short: bool,
    /// What its skills left to do for others this tick.
    aftermath: Vec<gifts::Aftermath>,
    /// Frames of abnormalities that ended in between, for the next that begins or the next tick.
    abnormality_frames: Vec<Vec<u8>>,
    /// Next periodic HP tick per `(abnormality_id, tick_index)`.
    abnormality_ticks: HashMap<(u32, usize), Instant>,
    /// What the abnormalities draw from the stats of their casters.
    stat_links: crate::stat_sheet::StatLinks,
    /// Multiplier the caster's passivities put on an abnormality, when there is one.
    abnormality_strength: HashMap<u32, f64>,
    /// A `turnAi` step turned the NPC's AI off: it neither notices nor attacks anyone.
    ai_off: bool,
    /// Hate list: aggro per player; the highest entry is `aggro_target` (see `aggro`).
    threat: HashMap<i32, f64>,
    /// Spread list: aggro shared with clan members each second (see `aggro`).
    spread: HashMap<i32, f64>,
    /// When non-target hate entries next decay.
    aggro_decay_at: Option<Instant>,
    /// A player a `TopAggro` skill forces to the top of the hate list, until the instant.
    forced_top: Option<(i32, Instant)>,
    /// Anger gauge filled by damage taken outside anger mode.
    anger: i64,
    /// When the current anger mode ends.
    enraged_until: Option<Instant>,
    /// Event territory whose `spawn` step created the NPC.
    event_territory: Option<u32>,
    /// Its place in that territory, which also says whether it respawns.
    event_place: Option<tera_datacenter::EventTerritoryNpc>,
    /// Its party there. Its summons belong to the same territory and party.
    event_party: Option<events::PartyKey>,
    /// Health-threshold events this life of the NPC already started.
    hp_events_fired: Vec<usize>,
    /// The NPC this one fights (guards and companions against monsters, and back).
    npc_target: Option<u64>,
    /// Players in conversation with this NPC and when they last reported it.
    /// The NPC stands still while it has any.
    dialog_partners: HashMap<i32, fights::DialogPartner>,
    /// The last player who hit the NPC, credited when another NPC lands the killing blow.
    last_player_attacker: Option<i32>,
    /// Who took how much HP from the NPC in this fight.
    tally: Tally,
    /// Speed of the active walk/run movement if the client is currently moving this NPC.
    moving_speed: Option<i16>,
    /// The NPC whose `dynamicSpawn` work summoned this one; a summon never respawns.
    summoner: Option<summons::Summoner>,
    /// The player whose skill summoned this one (Warrior shadows, Mystic thralls).
    player_owner: Option<player_summons::PlayerOwner>,
    /// A player's summon that drew this monster away from its owner; it fights the decoy
    /// while the decoy lives.
    decoy: Option<u64>,
    /// The way to a chased target or home, and when a blocked chase may search again.
    route: crate::game::terrain::Route,
    path_retry_at: Option<Instant>,
    /// Failed path searches in a row.
    path_failures: u8,
    /// It has entered a fight and not left it yet, whatever it does for the moment.
    in_fight: bool,
    /// An event has given it another AI than the one it begins with.
    ai_switched: bool,
    /// When its HP recover next, if they do by themselves.
    recovers_at: Option<Instant>,
    /// Where the target was at the last step toward it.
    chased: Option<[f32; 3]>,
    /// The Guardian Legion mission whose scene it belongs to.
    mission: Option<usize>,
    /// It does nothing but what the steps of its scene tell it.
    on_orders: bool,
    /// Part of the scene of a mission that no player can strike, though it may strike them.
    untouchable: bool,
    /// The skill it has been told to use now.
    ordered: Option<u32>,
    /// It hangs or flies in the air of a mission, for players to take what it has.
    air: Option<Box<air::Airborne>>,
    /// It has come back after its death because a quest asks for it. Its death counts for quests
    /// alone.
    back: bool,
    /// The kind of the one that is back and to whose fight it belongs, or its own kind if it is
    /// that one.
    encore: Option<QuestNpc>,
}

impl SpawnedNpc {
    fn hit_bodies(&self) -> impl Iterator<Item = ([f32; 3], f32, f32)> + '_ {
        let heading = f32::from(self.heading) * (PI / 32_768.0);
        self.template
            .hit_cylinders
            .iter()
            .map(move |body| {
                let (y, x) = (heading + body.angle.to_radians()).sin_cos();
                (
                    [
                        self.xyz[0] + x * body.distance,
                        self.xyz[1] + y * body.distance,
                        self.xyz[2] + body.z,
                    ],
                    body.radius,
                    body.height,
                )
            })
            .chain(
                self.template
                    .hit_cylinders
                    .is_empty()
                    .then_some((self.xyz, 0.0, 0.0)),
            )
    }

    /// The widest hit cylinder, or the bare position without one.
    fn body(&self) -> crate::game::hit_area::Body {
        self.hit_bodies()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(center, radius, height)| crate::game::hit_area::Body {
                center,
                radius,
                height,
            })
            .expect("hit_bodies never is empty")
    }

    fn broadcast(&self, online: &Online, frame: &[u8]) {
        broadcast_npc_viewers(online, self.space, self.game_id, None, frame);
    }

    /// Tells the viewers, and `player` even when it is too far away to be one.
    fn tell(&self, online: &Online, player: i32, frame: &[u8]) {
        self.broadcast(online, frame);
        if let Some(player) = online.players.get(&player)
            && !player.visible_npcs.contains(&self.game_id)
        {
            let _ = player.mailbox.try_send(frame.to_vec());
        }
    }

    /// Moves the NPC to `status` and tells its viewers; an unchanged state sends nothing.
    fn set_state(&mut self, online: &Online, status: NpcStatus, target: u64) {
        if self.state == status {
            return;
        }
        self.leave_peace();
        self.state = status;
        self.in_fight |= status == NpcStatus::Combat;
        self.show_state(online, target);
    }

    /// Remembers where it stands if its peace is about to end. The summon of a player keeps to
    /// its owner instead.
    fn leave_peace(&mut self) {
        if self.state == NpcStatus::Peace && self.player_owner.is_none() {
            self.fought_from = Some(self.xyz);
        }
    }

    /// The place from which counts how far it may stray in a fight: where it left its peace.
    fn home(&self) -> [f32; 3] {
        self.fought_from.unwrap_or(self.spawn_xyz)
    }

    /// Where it goes when its fight is over.
    fn way_back(&self) -> [f32; 3] {
        let key = self.template.key;
        if tera_assets::npc_returns_to_spawn(key.hunting_zone_id, key.template_id) {
            self.spawn_xyz
        } else {
            self.home()
        }
    }

    /// Whether it is so far from where its fight began that it gives up. The height does not
    /// count.
    fn has_strayed(&self) -> bool {
        dist_sq_2d(self.home(), self.xyz) > self.leash_sq()
    }

    /// Tells the viewers its state and whether it rages.
    fn show_state(&self, online: &Online, target: u64) {
        let (enraged, remaining_ms) = self.enrage_status(Instant::now());
        if let Ok(frame) = self.state.encode_with_enrage(
            self.game_id,
            i32::from(self.hp_level()),
            target,
            enraged,
            remaining_ms,
        ) {
            self.broadcast(online, &frame);
        }
    }

    pub(super) fn is_enraged(&self, now: Instant) -> bool {
        self.enraged_until.is_some_and(|until| until > now)
    }

    pub(super) fn enrage_status(&self, now: Instant) -> (bool, i32) {
        match self.enraged_until {
            Some(until) if until > now => (
                true,
                i32::try_from(until.duration_since(now).as_millis()).unwrap_or(i32::MAX),
            ),
            _ => (false, 0),
        }
    }

    /// Ends its fight for good and goes home: whoever it was after is told, and the running
    /// attack ends. The registry owes the zone the events of its reset.
    fn give_up(&mut self, online: &Online) {
        self.release_target(online);
        self.drop_attack();
        self.next_attack_at = None;
        self.npc_target = None;
        self.combat_ai.reset();
        self.leave_combat(online);
    }

    /// Tells the player it is after that it no longer is.
    fn release_target(&self, online: &Online) {
        let target = self.aggro_target.and_then(|id| online.players.get(&id));
        if let Some(player) = target
            && let Ok(frame) = (S_NPC_TARGET_USER {
                Target: self.game_id,
                Status: 0,
            })
            .encode()
        {
            let _ = player.mailbox.try_send(frame);
        }
    }

    /// Leaves combat once nothing is left to fight: back home through the return state, or
    /// straight to peace when already there. Its wounds heal at once, unless its AI keeps them,
    /// and what its HP have set off can happen again.
    pub(super) fn leave_combat(&mut self, online: &Online) {
        self.in_fight = false;
        self.decoy = None;
        self.tally.clear();
        self.clear_aggro();
        self.end_anger();
        self.route = Default::default();
        self.path_failures = 0;
        self.chased = None;
        let carried = self.abnormalities.iter().map(|&(id, _)| id);
        self.left_behind = carried.collect();
        self.hp_events_fired.clear();
        if self.heals() {
            self.change_hp(online, self.max_hp - self.hp);
            // The next fight begins with the first pattern.
            self.combat_ai.forget_pattern();
        }
        if dist_sq_3d(self.xyz, self.way_back()) > 4.0 {
            self.returning = true;
            self.set_state(online, NpcStatus::Return, 0);
        } else {
            self.set_state(online, NpcStatus::Peace, 0);
        }
    }

    /// Whether its wounds heal when a fight is over.
    fn heals(&self) -> bool {
        let key = self.template.key;
        !tera_assets::npc_keeps_wounds(key.hunting_zone_id, key.template_id)
    }

    /// Gains or loses HP outside of any skill and shows it.
    fn change_hp(&mut self, online: &Online, change: i64) {
        let before = self.hp;
        if !self.alive || before <= 0 {
            return;
        }
        self.hp = before.saturating_add(change).clamp(0, self.max_hp);
        let change = self.hp - before;
        if change == 0 {
            return;
        }
        let key = self.template.key;
        let shown = S_CREATURE_CHANGE_HP {
            CurHp: self.hp,
            MaxHp: self.max_hp,
            Diff: change,
            Target: self.game_id,
            ..Default::default()
        };
        if let Ok(frame) = shown.encode() {
            self.broadcast(online, &frame);
        }
        if !self.template.is_boss {
            return;
        }
        let bar = S_BOSS_GAGE_INFO {
            GameId: self.game_id,
            HuntingZoneId: u32::from(key.hunting_zone_id),
            TemplateId: key.template_id,
            Target: self.aggro_target.map_or(0, game_id),
            Unk1: i32::try_from(change).unwrap_or(i32::MAX),
            CurHp: self.hp,
            MaxHp: self.max_hp,
            Unk3: 1,
            ..Default::default()
        };
        if let Ok(frame) = bar.encode() {
            self.broadcast(online, &frame);
        }
        let bars = crate::game::combat::boss_gauge_stack(self.game_id, key, self.hp, self.max_hp);
        if let Ok(Some(frame)) = bars {
            self.broadcast(online, &frame);
        }
    }

    /// The HP it gains or loses by itself, and after how many seconds each time.
    fn recovery(&self) -> Option<(i64, u64)> {
        self.recovers_at?;
        let key = self.template.key;
        let (share, seconds) = tera_assets::npc_hp_recovery(key.hunting_zone_id, key.template_id)?;
        // A share of less than one HP is none.
        let change = (self.max_hp as f64 * share) as i64;
        (change != 0).then_some((change, seconds.max(1)))
    }

    /// Whether its HP are about to change by themselves.
    fn is_recovering(&self) -> bool {
        let recovery = self.recovery();
        recovery.is_some_and(|(change, _)| change < 0 || self.hp < self.max_hp)
    }

    /// The HP some monsters gain or lose by themselves, in a fight and out of it. Returns
    /// whether that was their end.
    fn recover(&mut self, online: &Online, now: Instant) -> bool {
        if self.recovers_at.is_none_or(|at| now < at) {
            return false;
        }
        let Some((change, seconds)) = self.recovery() else {
            return false;
        };
        self.recovers_at = Some(now + Duration::from_secs(seconds));
        self.change_hp(online, change);
        self.hp == 0
    }

    pub fn hp_level(&self) -> i16 {
        if self.max_hp <= 0 || self.hp <= 0 {
            return 0;
        }
        ((self.hp * 5 + self.max_hp - 1) / self.max_hp).clamp(1, 5) as i16
    }

    /// HP as a share of the maximum. Divided in 64 bits: bosses have more HP than an `f32`
    /// counts exactly.
    fn health_ratio(&self) -> f32 {
        (self.hp as f64 / self.max_hp.max(1) as f64) as f32
    }

    /// Whether players may attack it: a villager never, and nobody on the way home.
    pub fn can_be_attacked(&self) -> bool {
        !self.template.is_villager && !self.returning
    }
}

/// Active NPC attack interrupted by death so the client cancels its animation and telegraph.
#[derive(Clone, Copy)]
pub struct CancelledNpcAttack {
    pub skill_id: u64,
    pub action_id: u32,
    pub heading: i16,
}

/// Air reaction (knockup / aerial chain) started on a living NPC.
#[derive(Clone, Copy)]
pub struct AppliedAirReaction {
    pub reaction_skill_id: u64,
    pub reaction_id: u32,
    pub reaction_xyz: [f32; 3],
    pub reaction_heading: i16,
    pub chain: bool,
}

pub struct DamageResult {
    pub npc_id: u64,
    pub template: NpcTemplate,
    pub xyz: [f32; 3],
    pub hp: i64,
    pub max_hp: i64,
    pub applied_damage: i64,
    /// What a breakable part took in its place.
    pub part_damage: i64,
    /// The hit counts, though a shield or an immunity may have kept the HP whole.
    pub landed: bool,
    pub killed: bool,
    /// It is dead, but its body stays until its last skill is over.
    pub lingers: bool,
    pub newly_aggroed: bool,
    pub aggro_target_game_id: u64,
    pub enraged: bool,
    pub remaining_enrage_ms: i32,
    pub cancelled_attack: Option<CancelledNpcAttack>,
    /// The fight against the NPC, once it is dead.
    pub tally: Tally,
    /// It gives nothing but credit for quests.
    pub encore: bool,
}

/// The skill of an object that dies: it is gone when the skill is over.
#[derive(Clone, Copy, PartialEq)]
enum LastAct {
    Due(u32),
    Runs,
}

#[derive(Clone)]
pub struct LootDrop {
    pub game_id: u64,
    pub space: WorldSpace,
    pub item_id: u32,
    pub amount: i32,
    pub xyz: [f32; 3],
    /// Who may pick the drop up before its reservation ends, and the party rule that shares it.
    pub owners: DropOwners,
    pub owner_name: String,
    pub owner_game_id: u64,
    /// The creature that let it fall, or 0.
    pub source: u64,
    pub reserved_until: Instant,
    pub expires_at: Instant,
    /// Whether it binds to whoever picks it up.
    pub binds: bool,
}

impl LootDrop {
    /// Reserves the drop for `players` alone from now on: the party has decided about it.
    pub fn hold_for(&mut self, players: Vec<i32>) {
        let now = Instant::now();
        self.owners = DropOwners {
            players,
            party: None,
        };
        let (lies, reserved) = tera_assets::drop_times(self.item_id, self.binds);
        self.reserved_until = now + Duration::from_secs_f64(reserved);
        self.expires_at = now + Duration::from_secs_f64(lies);
    }

    /// Whether `player` is close enough to receive a share of the drop.
    pub fn in_sharing_range(&self, player: &Player) -> bool {
        self.space.contains_player(player)
            && dist_sq_3d(self.xyz, [player.x, player.y, player.z])
                <= (constant("loot_distribution_distance") as f32).powi(2)
    }
}

#[derive(Default)]
pub struct NpcRegistry {
    initialized_spaces: HashSet<WorldSpace>,
    /// Players whom no monster hates more for what they do (effect 216), as of the last tick.
    unnoticed: HashSet<i32>,
    npcs: population::Population,
    drops: HashMap<u64, LootDrop>,
    next_action_id: u32,
    next_hit_id: u32,
    rng_state: u64,
    impact_deadlines: Option<BinaryHeap<Reverse<ImpactDeadline>>>,
    catalog: Option<Arc<RuntimeCatalog>>,
    events: events::EventRuntime,
    records: records::Records,
    geo: geo::GeoRuntime,
    missions: missions::Missions,
    npc_hits: Vec<fights::PendingNpcHit>,
    /// Projectiles that leave their NPCs now, and those that have.
    launched: Vec<combat::Launched>,
    projectiles: combat::Projectiles,
    recoils: Vec<fights::Recoil>,
    /// Members of `dynamicSpawn` works waiting for their delay.
    summons: Vec<summons::PendingSummon>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ImpactDeadline {
    at: Instant,
    npc_id: u64,
    action_id: u32,
}

pub struct VisibleWorldNpc {
    pub game_id: u64,
    pub npc: QuestNpc,
    pub xyz: [f32; 3],
    pub is_villager: bool,
    pub packet: S_SPAWN_NPC,
    /// What it carries.
    pub abnormalities: Vec<S_ABNORMALITY_BEGIN>,
    /// How it flies.
    pub flight: Vec<Vec<u8>>,
}

/// A world NPC leaving a player's visibility set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DespawnedNpc {
    pub game_id: u64,
    pub xyz: [f32; 3],
    /// `S_DESPAWN_NPC.Type`: `1` out of view, `2` phase/scripted despawn.
    pub reason: u32,
    /// Authored `NpcData/Template@despawnScriptId` played on scripted/phase despawn.
    pub despawn_script_id: u32,
}

#[derive(Default)]
pub struct NpcVisibility {
    pub spawned: Vec<VisibleWorldNpc>,
    pub despawned: Vec<DespawnedNpc>,
    pub next_encounter_spawn: Option<tokio::time::Instant>,
}

impl NpcRegistry {
    fn next_rand(&mut self) -> u64 {
        let mut x = if self.rng_state == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            self.rng_state
        };
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        x
    }

    pub fn unit_roll(&mut self) -> f32 {
        (self.next_rand() >> 40) as f32 / 16_777_216.0
    }

    /// Forgets everything in these spaces; the next visit finds them new.
    fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.initialized_spaces.retain(|space| !gone(*space));
        self.npcs.forget_spaces(&gone);
        self.drops.retain(|_, drop| !gone(drop.space));
        self.events.forget_spaces(&gone);
        self.records.forget_spaces(&gone);
        self.geo.forget_spaces(&gone);
    }

    /// Ends a copy of a dungeon.
    pub fn forget_copy(&mut self, copy: CopyId) {
        self.forget_spaces(|space| space.copy() == Some(copy));
    }

    /// Whether anybody has been in `space` since it began.
    pub(crate) fn has_begun(&self, space: WorldSpace) -> bool {
        self.initialized_spaces.contains(&space)
    }

    /// The player leaves the world.
    pub fn forget_player(&mut self, char_id: i32) {
        self.geo.forget_owner(char_id);
        self.events.triggers.forget_player(char_id);
    }
}

pub fn broadcast_space(online: &Online, space: WorldSpace, frame: &[u8]) {
    for player in online.players.within(space) {
        let _ = player.mailbox.try_send(frame.to_vec());
    }
}

pub fn broadcast_npc_viewers(
    online: &Online,
    space: WorldSpace,
    npc_id: u64,
    exclude_char: Option<i32>,
    frame: &[u8],
) {
    for player in online
        .players
        .within(space)
        .filter(|player| Some(player.id) != exclude_char && player.visible_npcs.contains(&npc_id))
    {
        let _ = player.mailbox.try_send(frame.to_vec());
    }
}

pub fn broadcast_space_except(online: &Online, space: WorldSpace, exclude_char: i32, frame: &[u8]) {
    for player in online.players.within(space) {
        if player.id != exclude_char {
            let _ = player.mailbox.try_send(frame.to_vec());
        }
    }
}

pub(crate) fn dist_sq_2d(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

pub(crate) fn dist_sq_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn heading_toward(from: [f32; 3], to: [f32; 3]) -> i16 {
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
    ((angle * (32_768.0 / PI)).round_ties_even() as i32) as i16
}

pub fn npc_key_exp(template: &NpcTemplate) -> i64 {
    if template.exp > 0 {
        template.exp
    } else if !template.is_villager
        && let Some(exp) = tera_assets::monster_exp(
            template.key.hunting_zone_id,
            template.key.template_id,
            template.shape_id,
            template.level,
        )
    {
        exp
    } else {
        i64::from(template.level.max(1)) * 35
    }
}

pub fn npc_quest_key(template: &NpcTemplate) -> QuestNpc {
    template.key
}

#[cfg(test)]
pub(crate) mod tick_bench;

#[cfg(test)]
pub(crate) fn bench_player(id: i32, zone: i32) -> crate::online::Player {
    tick_bench::player(id, zone, Default::default())
}
