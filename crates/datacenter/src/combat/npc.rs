// SPDX-License-Identifier: AGPL-3.0-only
//! NPC data: sizes, behaviour, loot, templates, spawns and attack skills.

use super::*;

/// Creatures a passivity is limited to (`Passive@mobSize`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum PassiveTarget {
    /// Monsters of every size, but no players.
    Monster,
    Player,
    Small,
    Medium,
    Large,
}

impl PassiveTarget {
    /// `None` when the passivity works on everyone (`all` or absent).
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "any" => Some(Self::Monster),
            "player" => Some(Self::Player),
            "small" => Some(Self::Small),
            "medium" => Some(Self::Medium),
            "large" => Some(Self::Large),
            _ => None,
        }
    }

    /// Whether a creature of `size` is meant; a player has no size.
    pub fn includes(self, size: Option<NpcSize>) -> bool {
        match self {
            Self::Monster => size.is_some(),
            Self::Player => size.is_none(),
            Self::Small => size == Some(NpcSize::Small),
            Self::Medium => size == Some(NpcSize::Medium),
            Self::Large => size == Some(NpcSize::Large),
        }
    }
}

/// NPC `size` used by the critical power multiplier.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub enum NpcSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl NpcSize {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "small" => Self::Small,
            "large" => Self::Large,
            _ => Self::Medium,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Small => 0,
            Self::Medium => 1,
            Self::Large => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Small,
            2 => Self::Large,
            _ => Self::Medium,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LootRule {
    #[serde(alias = "itemId")]
    pub item_id: u32,
    #[serde(alias = "minAmount", default = "default_one")]
    pub min_amount: i32,
    #[serde(alias = "maxAmount", default = "default_one")]
    pub max_amount: i32,
    #[serde(alias = "chanceBasisPoints", default = "default_ten_thousand")]
    pub chance_basis_points: u32,
}

pub(crate) fn default_ten_thousand() -> u32 {
    10_000
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcBehaviorRule {
    #[serde(alias = "aggressive", default)]
    pub aggressive: bool,
    #[serde(alias = "passiveCaution", default)]
    pub passive_caution: bool,
    #[serde(alias = "aggroRadius", default)]
    pub aggro_radius: f32,
    #[serde(alias = "alertRadius", default)]
    pub alert_radius: f32,
    #[serde(alias = "alertAngle", default = "default_full_angle")]
    pub alert_angle: f32,
    #[serde(alias = "viewAngle", default = "default_full_angle")]
    pub view_angle: f32,
    #[serde(alias = "attackRange", default = "default_attack_range")]
    pub attack_range: f32,
    #[serde(alias = "leashRange", default = "default_leash_range")]
    pub leash_range: f32,
    #[serde(alias = "respawnMs", default = "default_respawn_ms")]
    pub respawn_ms: u64,
    #[serde(alias = "attackDamage", default)]
    pub attack_damage: i64,
    #[serde(alias = "attackCooldownMs", default = "default_attack_cooldown_ms")]
    pub attack_cooldown_ms: u64,
    #[serde(alias = "attackPriority", default)]
    pub attack_priority: Vec<u32>,
    #[serde(alias = "attackPhases", default)]
    pub attack_phases: Vec<NpcAttackPhase>,
    /// Peace-state `RandomMove` from the NPC's AI.
    #[serde(skip)]
    pub random_move: Option<NpcRandomMove>,
    /// Peace-state ambient speech balloons (`popupMsg`/`msgProb`/`msgInterval`).
    #[serde(skip)]
    pub balloon: Option<NpcBalloonRule>,
    #[serde(skip)]
    pub combat_ai: Option<Arc<crate::NpcCombatAi>>,
    /// The NPC's party, for the AI's group queries.
    #[serde(skip)]
    pub party: Option<crate::NpcParty>,
    /// Aggro weights and sharing (`NpcData/Aggro`, placement overrides).
    #[serde(skip)]
    pub aggro: Option<NpcAggroRule>,
}

/// How an NPC weighs the aggro it receives and shares it with nearby NPCs (`NpcData/Aggro`;
/// view and sharing distances from the NPC's placements when they agree).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NpcAggroRule {
    /// Sight used by the sight weight and `aggroReceiveOnlyInSight`.
    pub view_radius: f32,
    pub view_angle: f32,
    /// Multiplier for an attacker inside the NPC's sight (`sightRangeAggroWeight`).
    pub sight_weight: f32,
    /// Multiplier for an attacker using one of `hate_skill_categories` (`hateSkillAggroWeight`).
    pub hate_skill_weight: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hate_skill_categories: Vec<i32>,
    /// Multiplier while the NPC is in a big reaction (`bigReactionAggroWeight`).
    pub big_reaction_weight: f32,
    /// Share of gained aggro kept for spreading once the attacker is already on the spread
    /// list (`aggroSendStackRate`), and on the first attack (`...WhenFirstAttacked`).
    pub send_stack_rate: f32,
    pub send_stack_rate_first: f32,
    /// Multiplier on aggro received from other NPCs (`aggroReceiveRate`).
    pub receive_rate: f32,
    /// Receive shared aggro only for attackers in sight (`aggroReceiveOnlyInSight`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub receive_only_in_sight: bool,
    /// NPCs with the same clan name (an empty name included) share aggro.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub clan_name: String,
    /// Range of sharing with clan members (`aggroSendToClanDistance`).
    pub clan_distance: f32,
    /// Range of sharing with the members of the NPC's `TerritoryData` party that clan sharing
    /// did not reach (`aggroSendToPartyDistance`).
    #[serde(default)]
    pub party_distance: f32,
}

/// Peace-state ambient speech balloon emitted periodically via `S_QUEST_BALLOON` (`@npc:<id>`).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcBalloonRule {
    pub interval_ms: u64,
    pub probability: f32,
    #[serde(default)]
    pub messages: Vec<i32>,
}

/// Peace-state wandering: every `check_interval_ms` the NPC walks a random
/// `min_distance..=max_distance` step inside `radius` of its spawn with `move_probability`,
/// otherwise plays one of `socials` with `social_probability`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcRandomMove {
    pub check_interval_ms: u64,
    pub move_probability: f32,
    pub social_probability: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub radius: f32,
    #[serde(default)]
    pub socials: Vec<u32>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcAttackPhase {
    #[serde(alias = "healthPercentAtMost")]
    pub health_percent_at_most: u8,
    #[serde(alias = "attackPriority")]
    pub attack_priority: Vec<u32>,
}

pub(crate) fn default_full_angle() -> f32 {
    360.0
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

pub(crate) fn default_attack_range() -> f32 {
    140.0
}

/// NPCs without an authored return distance use the world default (`Aggro@returnDistance`).
pub(crate) fn default_leash_range() -> f32 {
    tera_assets::constant("aggro_return_distance") as f32
}

pub(crate) fn default_respawn_ms() -> u64 {
    15_000
}

pub(crate) fn default_attack_cooldown_ms() -> u64 {
    2_200
}

impl Default for NpcBehaviorRule {
    fn default() -> Self {
        Self {
            aggressive: false,
            passive_caution: false,
            aggro_radius: 0.0,
            alert_radius: 0.0,
            alert_angle: 360.0,
            view_angle: 360.0,
            attack_range: default_attack_range(),
            leash_range: default_leash_range(),
            respawn_ms: default_respawn_ms(),
            attack_damage: 0,
            attack_cooldown_ms: default_attack_cooldown_ms(),
            attack_priority: Vec::new(),
            attack_phases: Vec::new(),
            random_move: None,
            balloon: None,
            combat_ai: None,
            party: None,
            aggro: None,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ConfiguredNpcRule {
    #[serde(alias = "npc")]
    pub npc: QuestNpc,
    #[serde(alias = "name", default)]
    pub name: String,
    #[serde(alias = "level", default = "default_one")]
    pub level: i32,
    #[serde(alias = "maxHp", default = "default_npc_hp")]
    pub max_hp: i64,
    #[serde(alias = "shapeId", default)]
    pub shape_id: u32,
    #[serde(alias = "isVillager", default)]
    pub is_villager: bool,
    #[serde(alias = "isBoss", default)]
    pub is_boss: bool,
    #[serde(alias = "exp", default)]
    pub exp: i64,
    #[serde(alias = "behavior", default)]
    pub behavior: NpcBehaviorRule,
    #[serde(alias = "loot", default)]
    pub loot: Vec<LootRule>,
    #[serde(alias = "spawns", default)]
    pub spawns: Vec<ConfiguredSpawn>,
}

pub(crate) fn default_npc_hp() -> i64 {
    1_000
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ConfiguredSpawn {
    #[serde(alias = "zoneId")]
    pub zone_id: i32,
    #[serde(alias = "x")]
    pub x: f32,
    #[serde(alias = "y")]
    pub y: f32,
    #[serde(alias = "z")]
    pub z: f32,
    #[serde(alias = "heading", default)]
    pub heading: i16,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NpcLootItem {
    pub item_id: u32,
    pub min_amount: i32,
    pub max_amount: i32,
    /// Relative selection weight within its bag (`Item@probability`, scaled to basis points).
    pub weight_bp: u32,
}

/// One monster loot bag: it drops with `chance_bp` and then yields one item picked by weight.
#[derive(Clone, Debug, PartialEq)]
pub struct NpcLootBag {
    /// Drop chance in basis points. Rare goods have a small part of one, and above 10,000 the bag
    /// drops more than once.
    pub chance_bp: f64,
    /// The shared item list of this bag (`lootBags`).
    pub items: Arc<[NpcLootItem]>,
}

#[derive(Clone)]
pub struct NpcTemplate {
    pub key: QuestNpc,
    pub name: String,
    pub shape_id: u32,
    pub level: i32,
    pub max_hp: i64,
    /// Authored `NpcData/Template@scale` (scales hit cylinders and skill root motion).
    pub scale: f32,
    pub is_villager: bool,
    pub is_boss: bool,
    pub exp: i64,
    pub appear_quest_id: i32,
    pub appear_quest_task_id: i32,
    pub hide_quest_id: i32,
    pub hide_quest_task_id: i32,
    pub hide_at_task_start: bool,
    /// The NPC appears once its appear task is complete instead of when that task starts.
    /// Objective markers use this window: they float over the next task's target.
    pub appear_after_task: bool,
    pub behavior: NpcBehaviorRule,
    pub loot: Option<Vec<LootRule>>,
    /// The bags that every kill rolls.
    pub loot_bags: Vec<NpcLootBag>,
    /// Bags for one class, mostly its gear. A kill rolls those of a single class.
    pub class_loot: Arc<[(i32, NpcLootBag)]>,
    /// Authored `Stat@atk`.
    pub attack: f32,
    /// Authored `Stat@def`.
    pub defence: f32,
    pub size: NpcSize,
    /// `isWideBroadcaster`: seen from twice the normal area-of-interest distance.
    pub wide_broadcaster: bool,
    pub walk_speed: i16,
    pub run_speed: i16,
    pub hit_cylinders: Vec<HitCylinder>,
    /// The body whose reactions it plays (`basicActionId`).
    pub body: u32,
    /// GF `Anger@gaugeSize`: accumulated anger that starts anger mode (0 never enrages).
    pub anger_gauge: i64,
    /// Authored `NpcData/Template@spawnScriptId`: action script played on scripted/phase spawn.
    pub spawn_script_id: u32,
    /// Authored `NpcData/Template@despawnScriptId`: action script played on scripted/phase despawn.
    pub despawn_script_id: u32,
    /// An object NPC whose body stops knockbacks and dashes (`isObjectNpc` with
    /// `cannotPassThrough`).
    pub obstacle: bool,
    /// `elite`: made for a party (see `tera_assets::enemy_tier`).
    pub elite: bool,
    /// `speciesId`: what kind of creature it is, for bonuses against one; 0 for none.
    pub species: i32,
    /// `showAggroTarget`: players see under whom it hates most.
    pub shows_target: bool,
    /// `showShorttermTarget`: they also see whom it picks in between.
    pub shows_pick: bool,
}

impl NpcTemplate {
    /// Whether players see whom its short-term trigger `trigger` picks.
    pub fn shows_picks_of(&self, trigger: u32) -> bool {
        let QuestNpc {
            hunting_zone_id,
            template_id,
        } = self.key;
        self.shows_pick && !tera_assets::npc_hides_pick(hunting_zone_id, template_id, trigger)
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct HitCylinder {
    pub radius: f32,
    pub angle: f32,
    pub distance: f32,
    pub z: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct NpcSpawn {
    pub zone_id: i32,
    pub npc: QuestNpc,
    pub xyz: [f32; 3],
    pub heading: i16,
    pub passive: bool,
    pub patrol_points: Vec<[f32; 3]>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcAttackSkill {
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<i32>,
    #[serde(
        default = "default_npc_duration_ms",
        deserialize_with = "null_to_default"
    )]
    pub duration_ms: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_delay_ms: u64,
    /// Authored `attackRange`, for a monster of ordinary size.
    #[serde(default = "default_attack_range", deserialize_with = "null_to_default")]
    pub attack_range: f32,
    /// How near a target may be for conditions of the AI that ask for the reach.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attack_range_min: f32,
    /// `attackRangeMax`, if it differs from `attackRange`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_range_max: Option<f32>,
    /// Where its areas lie.
    #[serde(default, skip_serializing_if = "AreasAt::is_caster")]
    pub areas_at: AreasAt,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    /// Authored `totalAtk`.
    #[serde(default)]
    pub total_atk: f64,
    /// Authored `physicalFactor`, `magicalFactor` and `skillDamageType`.
    #[serde(default, skip_serializing_if = "super::TypeFactors::is_default")]
    pub type_factors: super::TypeFactors,
    #[serde(default, deserialize_with = "null_to_default")]
    pub impacts: SharedList<SkillImpact>,
    /// Duration of each authored stage in milliseconds.
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_durations_ms: SharedList<i32>,
    /// Animation sequences of each stage.
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_anim_seqs: SharedList<SharedList<SkillAnimSeq>>,
    #[serde(default)]
    pub root_motion_distance: f32,
    /// Authored `Skill@ignoreDefence`: no block stops this attack.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_defence: bool,
    #[serde(default, skip_serializing_if = "NpcAttackFallbacks::is_empty")]
    pub fallbacks: NpcAttackFallbacks,
    /// The skill authors `totalAtk="0"` (a roar, back jump or summon motion) or is of type
    /// `chaseEffect` (blasts under the players, which many helpers carry without using them):
    /// only AI works and scripted phases play it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub motion_only: bool,
    /// Abnormalities its enemy areas author (`Area/Effect/AbnormalityOnCommon`), each at the time
    /// of its targeting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_abnormalities: Vec<super::TargetAbnormality>,
    /// `Skill@breakInvincible`: no immunity of the target helps against it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub breaks_immunity: bool,
    /// Areas that change the HP of the caster or its allies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_side: Vec<OwnSideChange>,
    /// The projectiles it launches, by [`NpcLaunch::skill_id`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launches: Vec<NpcLaunch>,
    #[serde(skip)]
    pub projectiles: Vec<Arc<NpcProjectile>>,
    /// Areas that give abnormalities to the caster or its allies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gifts: Vec<NpcGift>,
    /// Set for a shot (type `instance`): when its arrow leaves (`Bullet@detachTime`). It strikes
    /// the target of the cast wherever that one is by then, and nobody else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_ms: Option<u32>,
}

/// `TargetingList@adjustTargetingPos`: where the areas of an aimed skill lie. It is settled when
/// the skill begins; the target may walk out of them.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum AreasAt {
    /// Around the caster (`notUse`).
    #[default]
    Caster,
    /// Where the target stands (`toTarget`).
    Target,
    /// As far toward the target as the ground lets one walk (`toTargetWithGeo`).
    TowardTarget,
}

impl AreasAt {
    fn is_caster(&self) -> bool {
        *self == Self::Caster
    }
}

impl NpcAttackSkill {
    /// How far away from its caster it can be used: `attackRangeMax`, or `attackRange`. A
    /// maximum of 0, with which it could never be used, counts as not given (emulator choice).
    pub fn farthest(&self) -> f32 {
        let given = self.attack_range_max.filter(|&max| max > 0.0);
        given.unwrap_or(self.attack_range)
    }

    /// How far a caster that keeps its distance stays away: `attackRangeMin` where the skill has
    /// a maximum, else `attackRange`.
    pub fn keeps_away(&self) -> f32 {
        match self.attack_range_max {
            Some(max) if max > 0.0 => self.attack_range_min,
            _ => self.attack_range,
        }
    }

    /// From how far away it begins: `attackRange`, or all the way if it is only for targets
    /// farther away than that.
    pub fn begins_within(&self) -> f32 {
        if self.attack_range_min > self.attack_range {
            self.farthest()
        } else {
            self.attack_range
        }
    }

    /// Makes the reach that of a monster `scale` times as large as usual.
    pub fn reach_as_far_as(&mut self, scale: f32) {
        self.attack_range *= scale;
        self.attack_range_min *= scale;
        self.attack_range_max = self.attack_range_max.map(|range| range * scale);
    }
}

/// A `ProjectileSkill` in a targeting of an NPC skill.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct NpcLaunch {
    pub skill_id: u32,
    #[serde(skip_serializing_if = "super::is_zero_i32")]
    pub delay_ms: i32,
    /// It is launched again each time this many milliseconds pass, until `until_ms`.
    #[serde(skip_serializing_if = "super::is_zero_i32")]
    pub interval_ms: i32,
    #[serde(skip_serializing_if = "super::is_zero_i32")]
    pub until_ms: i32,
    /// Where it leaves the caster: `detachDistance` ahead, turned by `detachAngle` degrees, and
    /// `detachHeight` above its feet.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub distance: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub angle: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub height: f32,
    /// Units per second; zero for one that lies still.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub speed: f32,
    /// `flyingDistance`.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub range: f32,
    /// `shootAngle`: degrees it flies beside the line to its target.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub turn: f32,
    /// It follows its target; one that lies still is put where the target stands.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub homing: bool,
    /// `ignoreGeo`: walls do not stop it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub through_walls: bool,
    /// One for every player at most this far from the caster (`attackRangeMax`), not only for
    /// its target; zero otherwise.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub everyone_within: f32,
    /// The area `(targeting, area)` whose condition those players have to meet, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<(u32, u32)>,
}

fn is_zero_f32(value: &f32) -> bool {
    *value == 0.0
}

/// A skill of type `projectile`: an object of its own that strikes on its own clock.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcProjectile {
    pub skill: NpcAttackSkill,
    /// `Projectile@lifeTime`; zero without a limit of its own.
    #[serde(default, skip_serializing_if = "super::is_zero_i32")]
    pub life_ms: i32,
    /// `Skill@timeRate`, the pace the client plays it at.
    #[serde(default = "default_one_f32")]
    pub rate: f32,
    /// It ends with its first hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vanishes: bool,
}

/// An area of an NPC skill for its caster's own side, with the abnormalities it gives, itself or
/// by a dungeon event. Of the
/// areas of one targeting only the first that takes a creature counts, so one that gives nothing
/// is kept where another follows.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcGift {
    #[serde(default)]
    pub delay_ms: u32,
    /// It comes again at this interval until `until_ms`; zero for once.
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub interval_ms: u32,
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub until_ms: u32,
    /// `Targeting@id`: a positive one reaches a creature once per cast, however often it
    /// comes. Zero for none.
    #[serde(default, skip_serializing_if = "super::is_zero_u32")]
    pub targeting_id: u32,
    pub side: OwnSide,
    /// Of its side only the party of the caster is meant (`party`, `partyExceptMe`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub party: bool,
    /// Knows its [`place`](super::SkillArea::place). The caster is reached wherever it lies.
    pub area: super::SkillArea,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abnormalities: Vec<GivenAbnormality>,
    /// Groups of dungeon events it starts, as `(zone, group)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<(i32, u32)>,
}

/// An abnormality of an [`NpcGift`]. One named several times adds a stack each time.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GivenAbnormality {
    pub abnormality_id: u32,
    #[serde(default)]
    pub landing: super::AbnormalityLanding,
}

fn is_zero_ms(value: &u32) -> bool {
    *value == 0
}

/// An area that heals or harms its caster's own side.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct OwnSideChange {
    #[serde(default)]
    pub delay_ms: i32,
    /// It works again each time this many milliseconds pass, until `until_ms`.
    #[serde(default, skip_serializing_if = "super::is_zero_i32")]
    pub interval_ms: i32,
    #[serde(default, skip_serializing_if = "super::is_zero_i32")]
    pub until_ms: i32,
    pub side: OwnSide,
    /// Holds the change in [`SkillArea::hp_change`](super::SkillArea::hp_change).
    pub area: super::SkillArea,
}

/// Whom of its own side an area reaches (`Area@type`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum OwnSide {
    /// `me`: the caster, wherever the area lies.
    Caster,
    /// `ally`, `party`, `raid`: the caster and its allies.
    Allies,
    /// `allyExceptMe`, `partyExceptMe`, `raidExceptMe`.
    OtherAllies,
}

impl OwnSide {
    /// The part of the caster's own side in an area for everybody.
    pub fn among_all(kind: &str) -> Option<Self> {
        match kind.to_ascii_lowercase().as_str() {
            "all" => Some(Self::Allies),
            "allexceptme" => Some(Self::OtherAllies),
            _ => None,
        }
    }

    pub fn parse(kind: &str) -> Option<Self> {
        match kind.to_ascii_lowercase().as_str() {
            "me" => Some(Self::Caster),
            "ally" | "party" | "raid" => Some(Self::Allies),
            "allyexceptme" | "partyexceptme" | "raidexceptme" => Some(Self::OtherAllies),
            _ => None,
        }
    }
}

impl NpcAttackSkill {
    /// Whether the skill can be chosen as an attack.
    pub fn deals_damage(&self) -> bool {
        !self.motion_only
    }

    /// Whether the skill strikes everybody around with no way to avoid it. The authored AI
    /// data casts such skills only in answer to something: as the next work of a chain, from a
    /// trigger, or under conditions (a failed mechanic, the end of a time limit). Only
    /// invisible helper NPCs choose them freely.
    pub fn is_inescapable(&self) -> bool {
        self.impacts
            .iter()
            .flat_map(|impact| &impact.areas)
            .any(crate::SkillArea::is_inescapable)
            || self.projectiles.iter().any(|it| it.skill.is_inescapable())
    }

    /// Whether the skill can hit anything: an attack, or authored hit areas without `totalAtk`
    /// (guards and quest companions author their attacks on monsters this way).
    pub fn hits(&self) -> bool {
        self.deals_damage() || !self.impacts.is_empty() || !self.launches.is_empty()
    }

    /// The projectile `skill_id` of its launches.
    pub fn projectile(&self, skill_id: u32) -> Option<&Arc<NpcProjectile>> {
        self.projectiles
            .iter()
            .find(|projectile| projectile.skill.skill_id == skill_id)
    }

    /// Finds the projectiles of its launches among those of its template.
    fn link(&mut self, known: &[Arc<NpcProjectile>]) {
        for launch in &self.launches {
            let id = launch.skill_id;
            let found = known.iter().find(|known| known.skill.skill_id == id);
            if let Some(found) = found.filter(|_| self.projectile(id).is_none()) {
                self.projectiles.push(found.clone());
            }
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NpcAttackFallbacks {
    pub hit_delay: bool,
    pub range: bool,
}

impl NpcAttackFallbacks {
    fn is_empty(&self) -> bool {
        !self.hit_delay && !self.range
    }
}

pub(crate) fn default_npc_duration_ms() -> u64 {
    1_400
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct NpcSkillGroup {
    pub(crate) hunting_zone_id: u16,
    pub(crate) template_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(crate) skills: Vec<NpcAttackSkill>,
    /// The projectiles they launch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) projectiles: Vec<NpcProjectile>,
}

impl NpcSkillGroup {
    /// Drops the projectiles nothing launches, and the launches of projectiles it has not.
    pub(crate) fn keep_launched(&mut self) {
        let known: HashSet<u32> = self
            .projectiles
            .iter()
            .map(|projectile| projectile.skill.skill_id)
            .collect();
        let skills = self.skills.iter_mut();
        for skill in skills.chain(self.projectiles.iter_mut().map(|it| &mut it.skill)) {
            skill
                .launches
                .retain(|launch| known.contains(&launch.skill_id));
        }
        let launched: HashSet<u32> = self
            .skills
            .iter()
            .chain(self.projectiles.iter().map(|it| &it.skill))
            .flat_map(|skill| skill.launches.iter().map(|launch| launch.skill_id))
            .collect();
        self.projectiles
            .retain(|projectile| launched.contains(&projectile.skill.skill_id));
    }

    /// The skills, each with its projectiles; a projectile that launches others has those too,
    /// whatever their order. Of projectiles that launch each other in a circle the last ones launch
    /// what is known by then.
    pub(crate) fn linked(self) -> Vec<NpcAttackSkill> {
        let mut waiting = self.projectiles;
        let mut known: Vec<Arc<NpcProjectile>> = Vec::new();
        while !waiting.is_empty() {
            let waits_for = |projectile: &NpcProjectile, other: &NpcProjectile| {
                let (id, other) = (projectile.skill.skill_id, &other.skill);
                let mut launches = projectile.skill.launches.iter();
                id != other.skill_id && launches.any(|it| it.skill_id == other.skill_id)
            };
            let complete =
                |projectile: &NpcProjectile| !waiting.iter().any(|it| waits_for(projectile, it));
            let next = waiting.iter().position(complete).unwrap_or(0);
            let mut projectile = waiting.remove(next);
            projectile.skill.link(&known);
            known.push(Arc::new(projectile));
        }
        let mut skills = self.skills;
        for skill in &mut skills {
            skill.link(&known);
        }
        skills
    }
}
