// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};
use tera_protocol::{
    packets::{S_PLAYER_CHANGE_MP, S_SPAWN_USER},
    wire::Packet,
};
use tokio::sync::mpsc;

use crate::game::reactions::{self, Reaction};

use crate::followers::{Follower, FollowerKind};

mod crowd;
mod links;
pub use crowd::Crowd;
pub(crate) use links::{ItemLinks, Linker};

#[derive(Clone)]
pub struct Player {
    pub id: i32,
    pub name: String,
    pub zone: i32,
    /// The copy of a dungeon it is in, of those that belong to matched parties.
    pub instance: Option<crate::party::CopyId>,
    pub level: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub class: i32,
    pub race: i32,
    pub gender: i32,
    pub hp: i64,
    pub mp: i32,
    pub max_hp: i64,
    pub max_mp: i32,
    pub mana: crate::vitals::ManaState,
    pub incoming_stats: crate::stats::IncomingStats,
    pub abnormalities: HashMap<u32, tokio::time::Instant>,
    /// Damage the running shield abnormality still absorbs; a newer one overwrites it.
    pub shield: i64,
    /// What a great shield (effect 337) still takes.
    pub great_shield: i64,
    /// Damage it still has to take when what keeps it alive (effect 328) ends.
    pub owed_damage: i64,
    /// What the running mana barrier still absorbs once the shield is gone, for MP.
    pub barrier: tera_datacenter::Barrier,
    /// HP lost since each running abnormality began that ends after a certain loss.
    pub abnormality_damage: HashMap<u32, DamageCount>,
    pub mailbox: mpsc::Sender<Vec<u8>>,
    pub work_mailbox: mpsc::Sender<WorkEvent>,
    pub avatar: Arc<S_SPAWN_USER>,
    pub heading: i16,
    pub displayed: BTreeSet<i32>,
    /// The escorted NPC and the companion that walk behind this player.
    pub followers: Vec<Follower>,
    /// Game IDs of the other players' followers on this player's screen, by owner and kind.
    pub displayed_followers: BTreeMap<(i32, FollowerKind), u64>,
    /// Despawns that did not fit this player's full mailbox. They are retried before any
    /// other peer frame, so a departed avatar or follower never lingers on screen.
    pub pending_despawns: Vec<Vec<u8>>,
    pub visible_npcs: HashSet<u64>,
    /// GM protection against incoming damage.
    pub damage_guard: DamageGuard,
    /// On a Pegasus: nobody can attack this player.
    pub flying: bool,
    /// Where and how it flies on its own mount, as its viewers were told last.
    pub soaring: Option<Vec<u8>>,
    /// It lost HP in the saddle, and its session had no room to hear of it.
    pub unseated: bool,
    /// The stagger or knockdown it is in, or was in last.
    pub reaction: Option<Reaction>,
    pub reaction_gauge: ReactionGauge,
    /// The skill it plays.
    pub action: Option<PlayerAction>,
    pub skill_hit_invincibility: Option<SkillHitWindow>,
    /// Stance of the defence skill the player holds.
    pub block: Option<BlockStance>,
    /// What blocked hits cost, until the player's session books it.
    pub block_toll: BlockToll,
    /// The combat stance the player shows.
    pub in_combat: bool,
    /// When an NPC last damaged this player (PvE damage-taken time); it
    /// starts and holds the combat stance. Cleared when the stance ends.
    pub pve_damaged_at: Option<tokio::time::Instant>,
    /// How long the last blow from or against another player keeps the combat stance.
    pub rivals_until: Option<tokio::time::Instant>,
    /// When the player's combat stance last ended; older shared party damage cannot restart
    /// it.
    pub pve_cleared_at: Option<tokio::time::Instant>,
    /// The skills the player started recently, newest last, for the NPC AI's skill category
    /// selectors.
    pub recent_skills: std::collections::VecDeque<SkillUse>,
    /// The hits in a row on its screen.
    pub combo: crate::combat::Combo,
    /// What it does for the tasks of the Ace dungeon it is in.
    pub feats: Option<crate::ace::SharedFeats>,
    /// The name of whoever killed it, until its session tells of the death.
    pub killer: Option<String>,
    pub duel: Option<crate::duel::Duel>,
    /// The team it fights for in a battleground.
    pub side: Option<crate::battlegrounds::Side>,
    /// The resurrection the dead player is asked about. The living have none.
    pub resurrection: Option<tera_assets::Resurrection>,
    /// The player has chosen how to get up and is about to; nobody can offer it anything more.
    pub getting_up: bool,
    /// The Guardian Legion mission it takes part in.
    pub mission: Option<MissionSeat>,
}

/// The part a player has in a mission.
#[derive(Clone, Debug)]
pub struct MissionSeat {
    /// The index of the mission.
    pub mission: usize,
    /// Its map and number.
    pub place: (i32, i32),
    /// Where it lets those who died get up now.
    pub revive: Vec<tera_datacenter::MissionPlace>,
    /// The abnormalities the scene has given it since the last look.
    pub marks: Vec<u32>,
    /// Points its session has not been told of yet.
    pub points: i64,
    /// What damage has earned beyond whole points.
    pub part: f64,
    /// When its session was told last.
    pub settled: Option<tokio::time::Instant>,
}

impl MissionSeat {
    pub fn new(mission: usize, place: (i32, i32)) -> Self {
        Self {
            mission,
            place,
            revive: Vec::new(),
            marks: Vec::new(),
            points: 0,
            part: 0.0,
            settled: None,
        }
    }
}

impl Player {
    pub fn takes_part_in(&self, mission: usize) -> bool {
        self.mission
            .as_ref()
            .is_some_and(|it| it.mission == mission)
    }

    /// Whether abnormality `id` would begin or be renewed on it now.
    pub fn would_take(&self, catalog: &tera_datacenter::RuntimeCatalog, id: u32) -> bool {
        use crate::abnormality_rules::{Admission, admit};
        let holder = (self.level, self.in_combat);
        admit(catalog, &self.held_abnormalities(), id, holder) != Admission::Refused
    }

    /// Notes for its mission that the scene has given it abnormality `id`.
    pub fn mark_for_mission(&mut self, id: u32) {
        if let Some(seat) = &mut self.mission {
            seat.marks.push(id);
        }
    }

    /// Sends the points of the mission to the session, which saves them. They wait while its
    /// mailbox is full.
    pub fn settle_mission_points(&mut self) {
        if let Some(seat) = self.mission.as_mut().filter(|seat| seat.points > 0) {
            let event = WorkEvent::GuardianPoints {
                mission: seat.place,
                points: seat.points,
            };
            if self.work_mailbox.try_send(event).is_ok() {
                seat.points = 0;
            }
        }
    }
}

/// A skill the player started: its categories, when, and when its action ends.
#[derive(Clone)]
pub struct SkillUse {
    pub categories: Vec<i32>,
    pub started: tokio::time::Instant,
    pub ends: tokio::time::Instant,
}

impl Player {
    /// Whether it is in the air, on a Pegasus or its own mount.
    pub fn off_ground(&self) -> bool {
        self.flying || self.soaring.is_some()
    }

    /// Whether monsters and duelists can attack this player.
    pub fn targetable(&self) -> bool {
        self.hp > 0 && !self.flying
    }

    /// `by` struck the player and took `lost` HP: its combo ends, and a death has a name.
    pub(crate) fn note_blow(&mut self, by: &str, lost: i64) {
        if lost <= 0 {
            return;
        }
        if let Some(frame) = self.combo.end(tokio::time::Instant::now()) {
            let _ = self.mailbox.try_send(frame);
        }
        if self.hp <= 0 {
            self.killer = Some(by.to_owned());
        }
    }

    /// The longest window AI conditions ask about (`PcTargetBySkillCategoryUsed`).
    const SKILL_MEMORY: usize = 8;

    pub fn record_skill(&mut self, categories: Vec<i32>, duration: std::time::Duration) {
        let started = tokio::time::Instant::now();
        if self.recent_skills.len() == Self::SKILL_MEMORY {
            self.recent_skills.pop_front();
        }
        self.recent_skills.push_back(SkillUse {
            categories,
            started,
            ends: started + duration,
        });
    }

    /// Whether the player casts a skill of `category` now (`within: None`), or started one
    /// after `since` and within the last `within` seconds.
    pub fn used_skill_category(
        &self,
        category: i32,
        within: Option<u32>,
        since: Option<tokio::time::Instant>,
        now: tokio::time::Instant,
    ) -> bool {
        match within {
            None => self
                .recent_skills
                .back()
                .is_some_and(|last| now < last.ends && last.categories.contains(&category)),
            Some(seconds) => self.recent_skills.iter().any(|used| {
                used.categories.contains(&category)
                    && since.is_none_or(|since| used.started >= since)
                    && now.saturating_duration_since(used.started)
                        <= std::time::Duration::from_secs(u64::from(seconds))
            }),
        }
    }
}

/// How much damage an abnormality has seen its holder take.
#[derive(Clone, Copy, Debug)]
pub struct DamageCount {
    pub taken: i64,
    /// What a share of the holder's HP refers to: the maximum of its class, level and gear.
    pub max_hp: i64,
}

/// The skill a player's action plays.
#[derive(Clone, Debug)]
pub struct PlayerAction {
    pub skill_id: u64,
    pub action_id: u32,
    pub started: tokio::time::Instant,
    pub speed: f32,
    /// It gets the player up from a knockdown.
    pub gets_up: bool,
    /// Multiplier on the damage the player takes meanwhile.
    pub damage_rate: f64,
    /// Where it carries the player.
    pub(crate) motion: Arc<crate::combat::Motion>,
}

/// Points hits add until a full gauge knocks the player down without a roll.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReactionGauge {
    points: u32,
    gained: Option<tokio::time::Instant>,
}

impl ReactionGauge {
    /// `UserData` `Reaction@maxBasicGauge` and `basicGaugeResetTime`, the same for every class.
    const FULL: u32 = 300;
    const RESET: std::time::Duration = std::time::Duration::from_secs(10);

    /// Adds `points` and tells whether the gauge is full, which empties it.
    pub fn fill(&mut self, points: u32, now: tokio::time::Instant) -> bool {
        if self.gained.is_some_and(|at| now >= at + Self::RESET) {
            self.points = 0;
        }
        if points > 0 {
            self.points = self.points.saturating_add(points);
            self.gained = Some(now);
        }
        let full = self.points >= Self::FULL;
        if full {
            self.points = 0;
        }
        full
    }

    pub fn empty(&mut self) {
        self.points = 0;
    }
}

/// Block of a held defence skill, or of one that blocks while it strikes.
#[derive(Clone, Copy, Debug)]
pub struct BlockStance {
    /// The action that holds the block.
    pub action_id: u32,
    /// Authored `Defence@allDirection`.
    pub all_direction: bool,
    /// The stance has stopped an attack. Only then, and only while it is still held, does it
    /// open a follow-up (`afterDefenceSuccess="onlyAfter"`, such as Riposte).
    pub succeeded: bool,
    /// Where the block also shelters allies.
    pub zone: Option<tera_datacenter::SkillArea>,
    /// Set for a Shield Wall, which lets no damage through: the abnormality an attack that
    /// ignores blocks leaves when it ends the wall.
    pub wall: Option<u32>,
    /// Stamina left for the next blocked hit, and its maximum.
    pub stamina: i32,
    pub max_stamina: i32,
    pub perfect: PerfectStance,
    /// The abnormality a perfect block brings; `0` for none.
    pub perfect_gift: u32,
    /// The abnormality that lets the skill block, and without which it does not.
    pub lent_by: Option<u32>,
    /// It stops no attack of a player.
    pub monsters_only: bool,
}

/// When a block is perfect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PerfectStance {
    #[default]
    Never,
    Until(tokio::time::Instant),
    Always,
}

/// A perfect block close enough to the attacker that its skill may strike back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrikeBack {
    /// The action skill ID of the block, and its action.
    pub blocking: u64,
    pub action_id: u32,
    pub attacker: u64,
}

/// What blocked hits cost a player: stamina, and the Shield Wall they ended.
#[derive(Clone, Debug, Default)]
pub struct BlockToll {
    /// The skill that was held, once for each attack it has stopped.
    pub blocked_by: Vec<u64>,
    pub stamina: i32,
    pub ended: Option<BlockEnd>,
}

/// A block that a hit ended.
#[derive(Clone, Copy, Debug)]
pub struct BlockEnd {
    pub action_id: u32,
    /// `S_ACTION_END` type.
    pub end_type: u32,
    /// Abnormality the blocker gets.
    pub abnormality: Option<u32>,
}

impl BlockStance {
    /// Half of the front arc a stance without `allDirection` covers: 60° in TERA units.
    const FRONT_HALF_ARC: u16 = 0x2aaa;

    /// Whether this stance stops an attack from `attacker` against a defender at `defender`
    /// facing `heading`. Some attacks can be blocked `all_around`.
    pub fn covers(
        &self,
        defender: [f32; 3],
        heading: i16,
        attacker: [f32; 3],
        all_around: bool,
    ) -> bool {
        self.all_direction
            || all_around
            || crate::damage::turn_to(defender, heading, attacker).unsigned_abs()
                <= Self::FRONT_HALF_ARC
    }
}

#[derive(Clone)]
pub struct SkillHitWindow {
    pub time: std::ops::Range<tokio::time::Instant>,
    pub exception_categories: Vec<i32>,
}

impl SkillHitWindow {
    pub fn blocks(&self, impact: tokio::time::Instant, categories: &[i32]) -> bool {
        self.time.contains(&impact)
            && !categories
                .iter()
                .any(|id| self.exception_categories.contains(id))
    }
}

/// GM protection against incoming damage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DamageGuard {
    #[default]
    None,
    /// HP never drops below 1.
    Immortal,
    /// No damage at all.
    Invincible,
}

impl DamageGuard {
    /// Damage left after the guard, given the current HP.
    pub fn limit(self, damage: i64, hp: i64) -> i64 {
        match self {
            Self::None => damage,
            Self::Immortal => damage.min(hp - 1).max(0),
            Self::Invincible => 0,
        }
    }
}

/// Result of a GM command run inside a player's session.
pub struct GmReply {
    pub ok: bool,
    pub message: String,
}

/// What a party member gets for a kill.
#[derive(Clone)]
pub struct KillShare {
    /// Its experience; 0 for the dead, for who is too far away and for who is far above the
    /// monster.
    pub exp: i64,
    /// The kill counts for its quests and requests.
    pub counts: bool,
    /// The experience for enhancement points it gets.
    pub ep: i64,
    /// It took HP from the NPC, or helped those who fought one that was back for a quest.
    pub struck: bool,
    /// The NPC belonged to the fight of one that is back for a quest: only quests get anything
    /// of it.
    pub encore: bool,
}

pub enum WorkEvent {
    /// The skills of the player's guild changed: the session looks at them before it goes on.
    GuildPerks,
    RefreshNpcs,
    /// Damage used up the player's shield: end its abnormality.
    ShieldBroken,
    /// A chain has drawn the player to this place.
    Dragged([f32; 3]),
    /// A hit used up the great shield: end its abnormality.
    GreatShieldBroken,
    /// A passivity has saved the player from a fatal hit and brings this abnormality.
    Rescued {
        passivity: i32,
        abnormality: u32,
    },
    /// The same for its mana barrier.
    BarrierBroken,
    /// The player lost as much HP as some of its abnormalities last: end them.
    WoreOff,
    /// A skill of these categories cost the player HP: end what lasts until then.
    Struck(Vec<i32>),
    /// Another actor's hit killed the player: end what does not survive death.
    Died,
    /// An NPC hit this player while no PvE damage was on record: re-check the combat stance.
    PveDamaged,
    /// It lost HP in the saddle: whatever that was threw it off.
    Unseated,
    /// A hit staggered the player or threw it down: what it was doing ends.
    Reacted,
    /// The player's duel is over: its runemarks go.
    DuelEnded,
    /// The player's battleground match wants something of it.
    Battleground(crate::battlegrounds::Call),
    /// A hit on the player starts its passivities; `perfect` is what the skill that blocked it
    /// perfectly brings.
    Answers {
        triggers: Vec<tera_datacenter::PassiveTrigger>,
        perfect: Option<u32>,
        strike_back: Option<StrikeBack>,
        /// The monster that struck.
        from: Option<tera_datacenter::QuestNpc>,
        /// Abnormalities that waited for a block, and what each gives.
        gifts: Vec<(u32, u32)>,
    },
    /// A blocked hit cost stamina or ended the block: book [`Player::block_toll`].
    BlockedHit,
    Abnormality {
        origin: [f32; 3],
        radius: f32,
        id: u32,
        duration_ms: u64,
        /// What it draws from the stats of its caster.
        links: Vec<crate::stat_sheet::LinkedStat>,
        /// What passivities of who applied it make of its effects.
        strength: f64,
        /// The NPC whose skill gives it.
        from: Option<tera_datacenter::QuestNpc>,
    },
    /// A player's skill gives its ally an abnormality. The server found the ally in its area;
    /// `space` is where. The rest is as in [`Self::Abnormality`].
    Support {
        space: crate::npcs::WorldSpace,
        id: u32,
        duration_ms: u64,
        links: Vec<crate::stat_sheet::LinkedStat>,
        potency: crate::world::Potency,
    },
    /// The player stands in an aura of `holder`. The effect lasts until all who give it take it
    /// back, or are not heard of for as long as `lasts`.
    Aura {
        space: crate::npcs::WorldSpace,
        holder: i32,
        effect: u32,
        lasts: std::time::Duration,
        links: Vec<crate::stat_sheet::LinkedStat>,
    },
    /// The player takes this damage in place of somebody it protects.
    SuffersForAnother(i64),
    /// The player is near this campfire in `space`.
    Campfire {
        space: crate::npcs::WorldSpace,
        fire: &'static tera_assets::Campfire,
    },
    /// The player has `effect` from `holder` no more.
    AuraGone {
        holder: i32,
        effect: u32,
    },
    /// A player's skill takes debuffs off its ally in `space`, or gets it up again.
    Cleanse {
        space: crate::npcs::WorldSpace,
        cleanse: &'static tera_assets::Cleanse,
    },
    /// A monster's skill takes this off the player.
    TakeOff(&'static tera_assets::Removal),
    /// An NPC died that this player, or somebody who struck it later, has fought: see whose kill
    /// it is and pay it out.
    NpcKilled(Box<crate::npcs::Kill>),
    /// The party of the player owns the kill of an NPC, whose loot a teammate sees to.
    PartyNpcKilled {
        npc_id: u64,
        template: Box<tera_datacenter::NpcTemplate>,
        share: KillShare,
    },
    /// The player has earned points in a Guardian Legion mission, given by map and number.
    GuardianPoints {
        mission: (i32, i32),
        points: i64,
    },
    /// A Guardian Legion mission has ended well: the player has earned so many `points` in it,
    /// for which `reward` may send something by mail.
    MissionClear {
        reward: u32,
        points: i64,
    },
    /// A party teammate picked up skill polishing experience for the whole party.
    PolishingExp(i64),
    /// The player stands in a territory whose abnormality is on. It ends with the territory
    /// or the zone.
    TerritoryAbnormality {
        id: u32,
        duration_ms: u64,
    },
    /// Ends an abnormality the player carries (a territory abnormality left behind).
    EndAbnormality(u32),
    /// A scripted event moves the player (`setPos`, `teleport`); `zone` absent keeps the zone.
    Teleport {
        zone: Option<i32>,
        xyz: [f32; 3],
        heading: i16,
    },
    /// The dungeon in this continent closes: who is still inside has to leave.
    /// The dungeon on this continent does not belong to the player any more.
    DungeonLost(i32),
    /// A skill of the player's guild gives this abnormality to all members.
    GuildEffect(u32),
    /// The master of the player's guild asks all members to come.
    GuildSummons {
        from: String,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
    },
    /// Another player or a GM offers this player a teleport (`S_ASK_TELEPORT`).
    TeleportOffer {
        from: String,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
        /// How long it waits for an answer.
        timeout: std::time::Duration,
    },
    /// A scripted event of the player's space finished a quest's dungeon-event task.
    QuestTask {
        quest: i32,
        task: i32,
    },
    /// Something outside the session changed the player's bag or money: show it.
    RefreshInventory,
    /// The party's looting rule gives this player a drop: it goes into their bag.
    Loot(Box<crate::npcs::LootDrop>),
    /// This player's part of the gold a party member picked up.
    GoldShare(u32),
    /// A trade changed the player's bag and purse: show them again.
    InventoryChanged,
    /// Another player (character ID) inspects this one: send them the paperdoll.
    Inspect {
        viewer: i32,
        zoom: bool,
    },
    /// A GM command from the launcher bridge, run against this player's session.
    Gm {
        line: String,
        reply: tokio::sync::oneshot::Sender<GmReply>,
    },
}

impl Player {
    /// Multiplier on the damage the player takes because of the skill it plays: the share of the
    /// skill itself, and what passivities make of it.
    pub fn damage_while_casting(&self) -> f64 {
        let now = tokio::time::Instant::now();
        self.action.as_ref().map_or(1.0, |action| {
            action.damage_rate * action.own_damage_share(self.template_id(), now)
        })
    }
}

impl PlayerAction {
    fn template(&self) -> u32 {
        (self.skill_id & 0x0FFF_FFFF) as u32
    }

    /// Milliseconds of the skill at normal speed that have passed.
    fn elapsed_ms(&self, now: tokio::time::Instant) -> f64 {
        now.saturating_duration_since(self.started).as_secs_f64() * 1_000.0 * f64::from(self.speed)
    }

    fn guard(&self, template_id: u32) -> &'static tera_assets::ReactionGuard {
        tera_assets::skill_reaction_guard(template_id, self.template())
    }

    /// What the skill by itself makes of the damage its caster takes at `now`.
    fn own_damage_share(&self, template_id: u32, now: tokio::time::Instant) -> f64 {
        let taken = tera_assets::skill_damage_taken(template_id, self.template());
        taken.map_or(1.0, |taken| {
            let elapsed = self.elapsed_ms(now);
            let over = |window: &std::ops::Range<u32>| elapsed >= f64::from(window.end);
            let before = |window: &std::ops::Range<u32>| elapsed < f64::from(window.start);
            match &taken.window {
                Some(window) if before(window) || over(window) => 1.0,
                _ => taken.share,
            }
        })
    }
}

/// A hit that may stagger a player or throw it down.
#[derive(Clone, Copy)]
pub struct Push<'a> {
    pub area: &'a tera_datacenter::AreaReaction,
    /// Action ID of the reaction it causes.
    pub id: u32,
    pub from: [f32; 3],
    /// Facing of the attacker.
    pub heading: i16,
    pub strength: f64,
    pub level: i32,
    /// `None` for a player.
    pub size: Option<tera_datacenter::NpcSize>,
    pub enraged: bool,
    pub shift: crate::game::landing::Shift,
    pub critical: bool,
    pub categories: &'a [i32],
    /// What stops a player on the way; a monster asks its registry.
    pub obstacles: &'a crate::npcs::Obstacles,
}

impl Player {
    /// Takes `damage` from the shield first, then from the mana barrier; returns the absorbed
    /// amount. The player's session ends the abnormality of one that is used up.
    pub fn absorb(&mut self, damage: i64) -> i64 {
        // A great shield comes before all others, and lets nothing of its last hit through.
        if self.great_shield > 0 && damage > 0 {
            self.great_shield = (self.great_shield - damage).max(0);
            if self.great_shield == 0 {
                let _ = self.work_mailbox.try_send(WorkEvent::GreatShieldBroken);
            }
            return damage;
        }
        let (shielded, broken) = crate::abnormality_rules::absorb(&mut self.shield, damage);
        let before = self.mp;
        let (paid_for, dry) = crate::abnormality_rules::absorb_for_mp(
            &mut self.barrier,
            &mut self.mp,
            damage - shielded,
        );
        if self.mp != before {
            let change = S_PLAYER_CHANGE_MP {
                Current: self.mp,
                Max: self.max_mp,
                Diff: self.mp - before,
                Type: 0,
                Target: self.game_id(),
                Source: self.game_id(),
            };
            if let Ok(frame) = change.encode() {
                let _ = self.mailbox.try_send(frame);
            }
        }
        for (used_up, event) in [
            (broken, WorkEvent::ShieldBroken),
            (dry, WorkEvent::BarrierBroken),
        ] {
            if used_up {
                let _ = self.work_mailbox.try_send(event);
            }
        }
        shielded + paid_for
    }

    /// Lets a passivity turn `damage` of a monster that would kill into one that leaves 1 HP. It
    /// rests afterwards, which the player's session sees to.
    pub fn rescued_from(&mut self, damage: i64) -> i64 {
        if self.hp <= 0 || damage < self.hp {
            return damage;
        }
        let now = tokio::time::Instant::now();
        let rescues = &mut self.incoming_stats.rescues;
        let Some(index) = rescues.iter().position(|rescue| rescue.from <= now) else {
            return damage;
        };
        let rescue = rescues.swap_remove(index);
        let _ = self.work_mailbox.try_send(WorkEvent::Rescued {
            passivity: rescue.passivity,
            abnormality: rescue.abnormality,
        });
        self.hp - 1
    }

    /// The abnormalities it carries now.
    pub fn held_abnormalities(&self) -> Vec<u32> {
        let now = tokio::time::Instant::now();
        let running = self.abnormalities.iter();
        running
            .filter(|&(_, &until)| until > now)
            .map(|(&id, _)| id)
            .collect()
    }

    /// A skill with `categories` cost the player `damage` HP: some abnormalities end with it,
    /// sleep among them, before the skill adds its own.
    pub fn struck(&mut self, categories: &[i32], damage: i64) {
        if damage <= 0 {
            return;
        }
        let ends = |&id: &u32| {
            tera_assets::abnormality_rule(id)
                .cancelled_by(tera_assets::CancelCondition::Struck, categories)
        };
        if self.hp > 0 && self.abnormalities.keys().any(ends) {
            let event = WorkEvent::Struck(categories.to_vec());
            let _ = self.work_mailbox.try_send(event);
        }
        self.suffer(damage);
    }

    /// Counts `damage` to its HP for the abnormalities that end after a certain loss; the
    /// player's session ends them.
    pub fn suffer(&mut self, damage: i64) {
        if damage <= 0 {
            return;
        }
        if self.avatar.Mount != 0 {
            self.unseated |= self.work_mailbox.try_send(WorkEvent::Unseated).is_err();
        }
        if self.abnormality_damage.is_empty() {
            return;
        }
        for count in self.abnormality_damage.values_mut() {
            count.taken = count.taken.saturating_add(damage);
        }
        if self.worn_off().next().is_some() {
            let _ = self.work_mailbox.try_send(WorkEvent::WoreOff);
        }
    }

    /// The abnormalities whose limit of lost HP is reached.
    pub fn worn_off(&self) -> impl Iterator<Item = u32> {
        self.abnormality_damage
            .iter()
            .filter(|&(&id, count)| {
                tera_assets::abnormality_rule(id).ended_by_damage(count.taken, count.max_hp)
            })
            .map(|(&id, _)| id)
    }

    pub fn game_id(&self) -> u64 {
        game_id(self.id)
    }

    /// Gives a living player HP and MP up to its maxima; returns what it really gained.
    pub fn restore(&mut self, hp: i64, mp: i32) -> (i64, i32) {
        let (no_hp, no_mp) = self.incoming_stats.recovery_blocked();
        let (hp, mp) = (if no_hp { 0 } else { hp }, if no_mp { 0 } else { mp });
        let gained_hp = hp.min(self.max_hp - self.hp).max(0);
        let gained_mp = mp.min(self.max_mp - self.mp).max(0);
        self.mana
            .record_gain(self.class, self.mp, self.mp + gained_mp, self.max_mp);
        self.hp += gained_hp;
        self.mp += gained_mp;
        (gained_hp, gained_mp)
    }

    /// The reaction under way.
    pub fn reacting(&self, now: tokio::time::Instant) -> Option<&Reaction> {
        self.reaction.as_ref().filter(|it| it.is_running(now))
    }

    /// Where the player is at `now`. Its session stores the way a skill carries it only when it
    /// needs it, so `x`, `y` and `z` may still be where the skill began.
    pub(crate) fn place(&self, now: tokio::time::Instant) -> [f32; 3] {
        self.action
            .as_ref()
            .and_then(|action| {
                let elapsed = now.saturating_duration_since(action.started);
                action.motion.place(elapsed)
            })
            .unwrap_or([self.x, self.y, self.z])
    }

    /// Puts the player at its [`place`](Self::place), where a hit finds it.
    pub(crate) fn follow_action(&mut self, now: tokio::time::Instant) {
        [self.x, self.y, self.z] = self.place(now);
    }

    /// Whether the player sits on a mount.
    pub(crate) fn mounted(&self) -> bool {
        self.avatar.Mount != 0
    }

    /// Puts the player at `place`, from where neither its skill nor a push carries it further.
    pub(crate) fn put_down(&mut self, place: [f32; 3]) {
        [self.x, self.y, self.z] = place;
        if let Some(action) = self.action.as_mut() {
            action.motion = Default::default();
        }
        if let Some(reaction) = self.reaction.as_mut() {
            reaction.stay_at(place);
        }
    }

    /// Whether a knockdown holds the player.
    pub fn is_down(&self, now: tokio::time::Instant) -> bool {
        self.reacting(now).is_some_and(|it| it.knockdown)
    }

    /// Whether a stun or fear holds the player.
    pub fn is_held(&self, catalog: &tera_datacenter::RuntimeCatalog) -> bool {
        let now = tokio::time::Instant::now();
        self.abnormalities
            .iter()
            .any(|(&id, &until)| until > now && crate::game::landing::holds(catalog, id))
    }

    /// Whether what the player does, or an earlier reaction, protects it from every push.
    fn withstands(&self, push: &Push<'_>, now: tokio::time::Instant) -> bool {
        let action = self.action.as_ref();
        action.is_some_and(|action| action.gets_up)
            || (!push.area.ignores_protection
                && (self.reaction.is_some_and(|it| {
                    it.protects(now) && !reactions::Slide::may_cut(push.area, Some(&it))
                }) || action.is_some_and(|action| {
                    let window = &action.guard(self.template_id()).no_reaction;
                    let elapsed = action.elapsed_ms(now);
                    f64::from(window.start) < elapsed && elapsed < f64::from(window.end)
                })))
    }

    /// What is left of `damage` to its HP after what keeps it alive.
    pub fn limit_damage(&mut self, damage: i64) -> i64 {
        let damage = self.damage_guard.limit(damage, self.hp);
        self.spare(damage, self.hp)
    }

    /// The part of [`Self::limit_damage`] that abnormalities do, with `hp` left. What one only
    /// postpones is owed.
    pub fn spare(&mut self, damage: i64, hp: i64) -> i64 {
        let damage = self.incoming_stats.survived(damage, hp, self.max_hp);
        let now = tokio::time::Instant::now();
        let postponed = &self.incoming_stats.postponed;
        if hp <= 0 || damage < hp || !postponed.iter().any(|&until| until > now) {
            return damage;
        }
        self.owed_damage = self.owed_damage.saturating_add(damage - (hp - 1));
        hp - 1
    }

    pub fn template_id(&self) -> u32 {
        crate::world::player_template_id(self.race, self.gender, self.class)
    }

    /// The odds of a reaction with `rate`; `mini` for a stagger.
    fn reaction_odds(
        &self,
        catalog: &tera_datacenter::RuntimeCatalog,
        push: &Push<'_>,
        mini: bool,
        now: tokio::time::Instant,
    ) -> reactions::Odds {
        let own = tera_assets::class_reactions(self.class);
        let guard = self
            .action
            .as_ref()
            .map(|action| (action, action.guard(self.template_id())))
            .filter(|(action, guard)| {
                let elapsed = now.saturating_duration_since(action.started);
                guard.resists_at(elapsed.as_millis() as i64)
            })
            .map(|(_, guard)| guard);
        let in_skill = 1.0 + self.incoming_stats.skill_resistance;
        let resistance = match (guard, mini) {
            (None, _) => 100.0,
            (Some(guard), false) => guard.basic_resistance * in_skill,
            (Some(guard), true) => guard.mini_resistance * in_skill,
        };
        let (basic_rate, mini_rate) = if push.size.is_none() {
            (push.area.pvp_basic_rate, push.area.pvp_mini_rate)
        } else {
            push.area.rates(None)
        };
        let position = ([self.x, self.y, self.z], self.heading);
        let (factors, pvp_resistance) = if push.size.is_none() {
            (own.pvp_direction, own.pvp_resistance)
        } else {
            (own.pve_direction, 0.0)
        };
        let running = tokio::time::Instant::now();
        reactions::Odds {
            rate: f64::from(if mini { mini_rate } else { basic_rate }),
            resistance,
            strength: push.strength,
            balance: self
                .incoming_stats
                .changed(crate::stat_sheet::Stat::Balance, own.resistance)
                + pvp_resistance,
            levels: (push.level, self.level),
            size: push.size,
            grade: if mini {
                let critical = if push.critical { 5 } else { 0 };
                tera_assets::reaction_grade_chance(push.area.grade + critical - self.level)
            } else {
                0.0
            },
            direction: reactions::by_side(factors, position, push.from),
            shift: push.shift,
            worn: 0.0,
            taken: reactions::reactions_taken(
                catalog,
                self.abnormalities
                    .iter()
                    .filter(|&(_, &until)| until > running)
                    .map(|(&id, _)| (id, 1)),
                push.categories,
            ),
        }
    }

    /// Rolls whether the hit knocks the player down, and starts the knockdown.
    pub fn knock_down(
        &mut self,
        catalog: &tera_datacenter::RuntimeCatalog,
        push: &Push<'_>,
        roll: &mut impl crate::damage::Roll,
    ) -> Option<Reaction> {
        let now = tokio::time::Instant::now();
        let down = self.is_down(now);
        let resisted = self.action.as_ref().map_or(10, |action| {
            action.guard(self.template_id()).gauge_resistance
        });
        let points = push.area.gauge.saturating_sub(resisted);
        let full = self.reaction_gauge.fill(if down { 0 } else { points }, now);
        if self.withstands(push, now) || push.area.basic_motion == 0 {
            return None;
        }
        let odds = self.reaction_odds(catalog, push, false, now);
        let certain = push.area.ignores_protection || (full && odds.rate > 0.0);
        if !certain && (odds.rate <= 0.0 || !odds.happens(roll)) {
            return None;
        }
        let motion = reactions::basic_motion(push.area, roll);
        let started = self.react(catalog, push, motion, true, now)?;
        self.reaction_gauge.empty();
        Some(started)
    }

    /// Rolls whether the hit staggers the player, unless something holds it already.
    pub fn stagger(
        &mut self,
        catalog: &tera_datacenter::RuntimeCatalog,
        push: &Push<'_>,
        roll: &mut impl crate::damage::Roll,
    ) -> Option<Reaction> {
        let now = tokio::time::Instant::now();
        let held = self.reacting(now);
        if push.area.mini_motion == 0
            || (held.is_some() && !reactions::Slide::may_cut(push.area, held))
            || self.withstands(push, now)
        {
            return None;
        }
        let odds = self.reaction_odds(catalog, push, true, now);
        if odds.rate <= 0.0 || !odds.happens(roll) {
            return None;
        }
        self.react(catalog, push, push.area.mini_motion, false, now)
    }

    /// What the player was doing is over. The hit that did it tells everybody; then
    /// [`WorkEvent::Reacted`] tells the player's session.
    pub fn interrupt(&mut self) {
        self.action = None;
        self.block = None;
        self.skill_hit_invincibility = None;
    }

    fn react(
        &mut self,
        catalog: &tera_datacenter::RuntimeCatalog,
        push: &Push<'_>,
        motion: u8,
        knockdown: bool,
        now: tokio::time::Instant,
    ) -> Option<Reaction> {
        let body = catalog.combat.reaction(false, self.template_id(), motion)?;
        let at = [self.x, self.y, self.z];
        let clear = |from, to| {
            let clear = push.obstacles.stop(crate::npcs::PLAYER_BODY, from, to);
            crate::game::terrain::walk_reachable(self.zone, from, clear, false).end
        };
        let strike = (push.from, push.heading);
        let slide = reactions::slide(push.area, motion, None, at, strike, clear);
        let cause = reactions::Cause {
            id: push.id,
            knockdown,
            at,
            heading: self.heading,
            from: push.from,
            attacker_heading: push.heading,
            direction: push.area.direction,
            by: reactions::Causer {
                size: push.size,
                enraged: push.enraged,
            },
            slide,
        };
        let reaction = Reaction::new(body, &cause, now);
        self.heading = reaction.heading;
        self.reaction = Some(reaction);
        Some(reaction)
    }

    /// Judges an abnormality of a hit on this player.
    pub fn judge_landing(
        &self,
        catalog: &tera_datacenter::RuntimeCatalog,
        attempt: &crate::game::landing::Attempt,
        knocked_down: bool,
        roll: &mut impl crate::damage::Roll,
    ) -> crate::game::landing::Verdict {
        use crate::game::landing;
        let now = tokio::time::Instant::now();
        let running: Vec<u32> = self
            .abnormalities
            .iter()
            .filter(|&(_, &until)| until > now)
            .map(|(&id, _)| id)
            .collect();
        landing::judge(
            catalog,
            attempt,
            &landing::Target {
                size: None,
                resistance: landing::resistances(
                    &self.incoming_stats.sheet(),
                    tera_assets::class_stats(self.class).abnormality_resist,
                ),
                repeat: 0.0,
                received: catalog.received_factor(&self.incoming_stats.received, attempt.id),
                running: &running,
                immunity: self.incoming_stats.immunity(),
                immune_categories: &[],
                knocked_down,
            },
            roll,
        )
    }
}

pub fn game_id(id: i32) -> u64 {
    0x0000_8000_0000_0000 | u64::from(id as u32)
}

/// The character behind a [`game_id`], if it is the one of a player.
pub fn character_id(game_id: u64) -> Option<i32> {
    let id = game_id as u32 as i32;
    (self::game_id(id) == game_id).then_some(id)
}

/// What friends see of somebody who plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Presence {
    /// 0 online, 1 busy, 2 offline, as the player chose.
    pub state: i32,
    /// World, guard and section of the map.
    pub section: [i32; 3],
}

#[derive(Default)]
pub struct Online {
    pub players: Crowd,
    /// The copy of a dungeon each character is in or loads the map of, with its continent.
    pub instances: HashMap<i32, (i32, crate::party::CopyId)>,
    /// Password-protected chat rooms (`C_JOIN_PRIVATE_CHANNEL`).
    pub private_channels: crate::channels::PrivateChannels,
    /// What friends see of the characters that play.
    pub(crate) presence: HashMap<i32, Presence>,
    pub duels: crate::duel::Requests,
    pub battlegrounds: crate::battlegrounds::Battlegrounds,
    pub group_duels: crate::group_duel::GroupDuels,
    pub trades: crate::trade::Trades,
    pub(crate) haggling: super::haggling::Haggling,
    /// Items that somebody has linked in the chat.
    pub(crate) links: ItemLinks,
    pub guilds: crate::guild::Guilds,
    /// The plants, ores and essences everybody can gather.
    pub(crate) nodes: super::nodes::Nodes,
}

impl Online {
    /// Who takes a share of the damage of the player `id` now: how much, and where they hear of it.
    pub(crate) fn protectors_of(&self, id: i32) -> Vec<(f64, mpsc::Sender<WorkEvent>)> {
        let Some(player) = self.players.get(&id) else {
            return Vec::new();
        };
        let now = tokio::time::Instant::now();
        let at = [player.x, player.y, player.z];
        let willing = player.incoming_stats.protectors.iter();
        willing
            .filter(|protector| protector.until > now)
            .filter_map(|protector| {
                let other = self.players.get(&protector.player)?;
                let near = tera_datacenter::distance_squared([other.x, other.y, other.z], at)
                    < protector.radius * protector.radius;
                (other.hp > 0 && near && self.same_space(other, player))
                    .then(|| (protector.share, other.work_mailbox.clone()))
            })
            .collect()
    }

    pub fn same_space(&self, first: &Player, second: &Player) -> bool {
        first.zone == second.zone && first.instance == second.instance
    }

    /// The character logs out: it leaves its chat channels, the prices it named and got at the
    /// broker are void, and friends forget its state.
    pub(crate) fn chat_logout(&mut self, id: i32) {
        crate::channels::leave_all(self, id);
        self.forget_prices(id);
        self.presence.remove(&id);
    }

    /// Lets `readers` look at what `message` of `author` links. Whoever has logged out in the
    /// meantime reads nothing any more.
    pub(crate) fn keep_links(&mut self, author: (i32, &str), message: &str, readers: &[i32]) {
        let there = |id: &&i32| self.guilds.is_online(**id);
        let readers: Vec<i32> = readers.iter().filter(there).copied().collect();
        self.links.keep(author, message, &readers);
    }

    /// Sends the chat line `wire` to `readers`, who may look at what `message` of `author` links.
    pub(crate) fn say(&mut self, author: (i32, &str), message: &str, readers: &[i32], wire: &[u8]) {
        self.keep_links(author, message, readers);
        for online in readers.iter().filter_map(|id| self.players.get(id)) {
            let _ = online.mailbox.try_send(wire.to_vec());
        }
    }
}

pub type Players = Arc<Mutex<Online>>;

pub fn find_player(players: &Players, name: &str) -> Option<Player> {
    players
        .lock()
        .players
        .values()
        .find(|player| player.name.eq_ignore_ascii_case(name))
        .cloned()
}
