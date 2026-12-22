// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};
use tera_protocol::packets::{S_SPAWN_NPC, S_SPAWN_USER};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct Player {
    pub id: i32,
    pub name: String,
    pub zone: i32,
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
    pub mailbox: mpsc::Sender<Vec<u8>>,
    pub work_mailbox: mpsc::Sender<WorkEvent>,
    pub avatar: Arc<S_SPAWN_USER>,
    pub heading: i16,
    pub displayed: BTreeSet<i32>,
    pub companion: Option<S_SPAWN_NPC>,
    pub displayed_companions: BTreeMap<i32, u64>,
    /// Despawns that did not fit this player's full mailbox. They are retried before any
    /// other peer frame, so a departed avatar or companion never lingers on screen.
    pub pending_despawns: Vec<Vec<u8>>,
    pub visible_npcs: HashSet<u64>,
    /// GM protection against incoming damage.
    pub damage_guard: DamageGuard,
    pub reaction: Option<Reaction>,
    pub skill_hit_invincibility: Option<SkillHitWindow>,
    /// Stance of the defence skill the player holds.
    pub block: Option<BlockStance>,
    /// What blocked hits cost, until the player's session books it.
    pub block_toll: BlockToll,
    /// When an NPC last damaged this player (PvE damage-taken time); it
    /// starts and holds the combat stance. Cleared when the stance ends.
    pub pve_damaged_at: Option<std::time::Instant>,
    /// When the player's combat stance last ended; older shared party damage cannot restart
    /// it.
    pub pve_cleared_at: Option<std::time::Instant>,
    /// The skills the player started recently, newest last, for the NPC AI's skill category
    /// selectors.
    pub recent_skills: std::collections::VecDeque<SkillUse>,
    pub duel: Option<crate::duel::Duel>,
}

/// A skill the player started: its categories, when, and when its action ends.
#[derive(Clone)]
pub struct SkillUse {
    pub categories: Vec<i32>,
    pub started: std::time::Instant,
    pub ends: std::time::Instant,
}

impl Player {
    /// The longest window AI conditions ask about (`PcTargetBySkillCategoryUsed`).
    const SKILL_MEMORY: usize = 8;

    pub fn record_skill(&mut self, categories: Vec<i32>, duration: std::time::Duration) {
        let started = std::time::Instant::now();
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
        since: Option<std::time::Instant>,
        now: std::time::Instant,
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

/// A short, server-issued push along the line away from the attacker.
#[derive(Clone, Copy)]
pub struct Reaction {
    id: u32,
    start: [f32; 3],
    axis: [f32; 2],
    progress: f32,
    sequence: Option<u32>,
    deadline: std::time::Instant,
}

impl Reaction {
    pub fn new(id: u32, source: [f32; 3], start: [f32; 3]) -> Option<Self> {
        let dx = start[0] - source[0];
        let dy = start[1] - source[1];
        let length = dx.hypot(dy);
        if id == 0 || !length.is_finite() || length < 0.01 {
            return None;
        }
        Some(Self {
            id,
            start,
            axis: [dx / length, dy / length],
            progress: 0.0,
            sequence: None,
            deadline: std::time::Instant::now() + std::time::Duration::from_millis(650),
        })
    }

    pub fn accept(&mut self, behavior: u64, sequence: Option<u32>, xyz: [f32; 3]) -> bool {
        if behavior != u64::from(self.id)
            || std::time::Instant::now() >= self.deadline
            || xyz.iter().any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
            || sequence
                .zip(self.sequence)
                .is_some_and(|(next, last)| next <= last)
        {
            return false;
        }
        let dx = xyz[0] - self.start[0];
        let dy = xyz[1] - self.start[1];
        let [x, y] = self.axis;
        let progress = dx * x + dy * y;
        if !(self.progress..=100.0).contains(&progress)
            || (dx * y - dy * x).abs() > 4.0
            || (xyz[2] - self.start[2]).abs() > 8.0
        {
            return false;
        }
        self.progress = progress;
        self.sequence = sequence.or(self.sequence);
        true
    }
}

/// Block stance of a held defence skill (`Property@defence` in the GF skill data).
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
}

/// What blocked hits cost a player: stamina, and the block they ended.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockToll {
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
    pub time: std::ops::Range<std::time::Instant>,
    pub exception_categories: Vec<i32>,
}

impl SkillHitWindow {
    pub fn blocks(&self, impact: std::time::Instant, categories: &[i32]) -> bool {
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

pub enum WorkEvent {
    RefreshNpcs,
    /// Damage used up the player's shield: end its abnormality.
    ShieldBroken,
    /// Another actor's hit killed the player: end what does not survive death.
    Died,
    /// An NPC hit this player while no PvE damage was on record: re-check the combat stance.
    PveDamaged,
    /// A blocked hit cost stamina or ended the block: book [`Player::block_toll`].
    BlockedHit,
    Abnormality {
        origin: [f32; 3],
        radius: f32,
        id: u32,
        duration_ms: u64,
    },
    /// A scripted event killed an NPC this player fought or saw: credit the kill as if the
    /// player had landed the final hit.
    NpcKilled {
        npc_id: u64,
        xyz: [f32; 3],
        template: Box<tera_datacenter::NpcTemplate>,
    },
    /// A party teammate in the same world space killed an NPC: award shared XP, quest kill
    /// credits, and achievements without spawning duplicate loot.
    PartyNpcKilled {
        npc_id: u64,
        template: Box<tera_datacenter::NpcTemplate>,
        exp: i64,
    },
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
    /// Another player or a GM offers this player a teleport (`S_ASK_TELEPORT`).
    TeleportOffer {
        from: String,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
    },
    /// A scripted event of the player's space finished a quest's dungeon-event task.
    QuestTask {
        quest: i32,
        task: i32,
    },
    /// The player won a party dice roll: the drop goes into their bag.
    RollWon(Box<crate::npcs::LootDrop>),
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
    /// Takes `damage` from the shield first; returns the absorbed amount. The player's session
    /// ends the abnormality of a shield that is used up.
    pub fn absorb(&mut self, damage: i64) -> i64 {
        let (absorbed, broken) = crate::abnormality_rules::absorb(&mut self.shield, damage);
        if broken {
            let _ = self.work_mailbox.try_send(WorkEvent::ShieldBroken);
        }
        absorbed
    }

    pub fn game_id(&self) -> u64 {
        game_id(self.id)
    }

    /// Judges an abnormality of a hit on this player.
    pub fn judge_landing(
        &self,
        catalog: &tera_datacenter::RuntimeCatalog,
        attempt: &crate::game::landing::Attempt,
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
                knocked_down: false,
            },
            roll,
        )
    }
}

pub fn game_id(id: i32) -> u64 {
    0x0000_8000_0000_0000 | u64::from(id as u32)
}

#[derive(Default)]
pub struct Online {
    pub players: BTreeMap<i32, Player>,
    pub solo_zones: BTreeSet<i32>,
    /// Password-protected chat rooms (`C_JOIN_PRIVATE_CHANNEL`).
    pub private_channels: crate::channels::PrivateChannels,
    pub duels: crate::duel::Requests,
}

impl Online {
    pub fn same_space(&self, first: &Player, second: &Player) -> bool {
        first.zone == second.zone && !self.solo_zones.contains(&first.zone)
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
