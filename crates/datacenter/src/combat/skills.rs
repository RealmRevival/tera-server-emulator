// SPDX-License-Identifier: AGPL-3.0-only
//! Player skill data: impacts, areas, projectiles, defence, connections and abnormalities.

use super::*;

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillImpact {
    #[serde(default, deserialize_with = "null_to_default")]
    pub delay_ms: i32,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub areas: SharedList<SkillArea>,
    /// Hit power of the strongest area at this time: `totalAtk × Effect@atk` when the share
    /// is in `[0, 1]` and the skill has a positive `totalAtk`, otherwise the raw `Effect@atk`.
    #[serde(default)]
    pub power: f64,
    /// `Targeting@id` of the strongest area. Targetings sharing a positive ID are one hit: a
    /// later slice (a sweep, or the same area again) only reaches targets the earlier ones
    /// missed. `-1` marks an independent hit; `0` is a catalog from before this field.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub targeting_id: i32,
    /// A `super_armor_reflect` targeting: a reaction to striking super armor, not a hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub super_armor_reflect: bool,
    /// Position of the strongest area's `<Targeting>` in `<TargetingList>`; `None` when it
    /// equals the position in the impact list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targeting_index: Option<u32>,
    /// A `second_hit` targeting: it strikes around each target that the targeting with the
    /// same ID hit, `delay_ms` after that hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_hit: bool,
    /// `Targeting@interval`: the targeting strikes again each time this many milliseconds pass.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub interval_ms: i32,
    /// `Targeting@until`, on the clock of `delay_ms`: the last moment a repeat may fall on.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub until_ms: i32,
}

impl SkillImpact {
    /// The times a cast strikes with this targeting: once, or at every interval up to and
    /// including `until_ms`.
    pub fn strike_times(&self) -> impl Iterator<Item = i32> + use<> {
        let repeats = if self.interval_ms > 0 && self.until_ms > self.delay_ms {
            (self.until_ms - self.delay_ms) / self.interval_ms
        } else {
            0
        };
        let (delay, interval) = (self.delay_ms, self.interval_ms);
        (0..=repeats).map(move |repeat| delay + repeat * interval)
    }
}

/// A `ProjectileSkill` without flying speed: a skill of its own that stays where it is put.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct SkillPlacement {
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    /// `detachDistance`: how far ahead of the caster it is put.
    #[serde(default)]
    pub distance: f32,
    /// It comes from a `second_hit` targeting of a projectile: it is put where that one ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_end: bool,
}

/// A projectile of a `delayed` targeting: it follows a strike that found the runemarks it needs,
/// and chases its target.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Burst {
    /// Position of the targeting it follows.
    pub after: u32,
    /// Its own position, by which it has gains of its own.
    #[serde(default)]
    pub targeting: u32,
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
}

/// A `ProjectileSkill` with a flying speed: a skill of its own that the caster sends out.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct SkillLaunch {
    pub skill_id: u32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    pub speed: f32,
    pub range: f32,
    /// `areaRadius`: how close it must pass.
    pub radius: f32,
    /// `detachDistance`, `detachAngle` (degrees from the caster's facing) and `detachHeight`:
    /// where it starts.
    pub distance: f32,
    pub angle: f32,
    pub height: f32,
    /// `shootAngle`: degrees between its way and the way to the crosshair.
    pub turn: f32,
    /// `shootForward`: it flies where the caster faces, not to the crosshair.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub forward: bool,
    /// It comes from a `second_hit` targeting of a projectile and starts where that one ends.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub at_end: bool,
    /// `ignoreGeo`: walls and hills do not stop it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignores_walls: bool,
    /// A `delayedShot`: it leaves even when the action that prepared it is over.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_its_own: bool,
}

/// `Targeting/Cost@mp` of a player skill.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TargetingCost {
    pub mp: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    /// It is due again each time this many milliseconds pass, until `until_ms` or the end of
    /// the action.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub interval_ms: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub until_ms: i32,
}

/// How much longer than its stages a charge may be held before its shot goes off by itself.
pub const LAST_STAGE_HOLD_MS: u32 = 5_000;

/// What a charge costs and gains while its last stage lasts (`Interval`): a step each time the
/// interval is over, for as long as the caster can pay.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Overcharge {
    pub interval_ms: i32,
    pub steps: u32,
    /// Share of the maximum HP that a step costs.
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub hp_share: f32,
    /// HP that a step costs when there is no share.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub hp: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub mp: i32,
}

/// A stage of a held charge.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ChargeStage {
    pub duration_ms: i32,
    /// Due when the stage begins, on top of what the skill has cost when it started.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub mp: i32,
    /// The skill that follows when the charge is let go in this stage.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub shot: u32,
}

/// Whom of the caster's side an area reaches (`Area@type`). A raid counts as a party: there are
/// no larger groups.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum FriendlySide {
    /// `me`.
    #[default]
    Caster,
    /// `ally`: every player who is no opponent.
    Allies,
    /// `party` and `raid`.
    Party,
    /// `allyOnDeath`: every dead player who is no opponent. The skill offers them a
    /// resurrection ([`tera_assets::resurrection`]).
    Dead,
}

/// An area of a player skill that restores HP or MP, gives abnormalities or takes them off
/// ([`tera_assets::cleanse`]), or raises the dead on its caster's side.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FriendlyArea {
    /// `Targeting@id`: a positive one reaches everybody only once, however often it repeats.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub targeting_id: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    /// It works again each time this many milliseconds pass, until `until_ms`.
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub interval_ms: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub until_ms: i32,
    pub side: FriendlySide,
    /// The caster is left out (`allyExceptMe` and the like).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub others_only: bool,
    /// Its HP are in [`SkillArea::hp_change`].
    pub area: SkillArea,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub mp: i32,
    /// For others than the caster of a `Caster` area, which has them in
    /// [`PlayerSkill::self_abnormalities`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub abnormalities: Vec<u32>,
    /// `Targeting@method="useCollected"`: only the targets the caster locked on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// It works around each target that the targeting with this ID struck or helped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_hit: Option<i32>,
    /// The areas of that targeting that look for enemies.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strikes: Vec<FriendlyStrike>,
}

/// An area whose struck enemies are the centers of a [`FriendlyArea`].
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FriendlyStrike {
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    /// Only the targets the caster locked on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    pub area: SkillArea,
}

/// An abnormality a projectile gives to the players of its owner's side around it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct AllyAbnormality {
    pub abnormality_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub delay_ms: i32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub interval_ms: i32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub until_ms: i32,
    pub radius: f32,
    #[serde(default)]
    pub min_radius: f32,
}

pub(crate) fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillArea {
    pub radius: f32,
    #[serde(default)]
    pub min_radius: f32,
    #[serde(default = "default_full_angle")]
    pub angle: f32,
    #[serde(default)]
    pub offset: f32,
    #[serde(default)]
    pub offset_angle: f32,
    #[serde(default)]
    pub rotate_angle: f32,
    #[serde(default)]
    pub max_targets: i32,
    /// Authored `Effect@atk`: the share of the skill's `totalAtk` dealt by this area.
    #[serde(default)]
    pub atk: f32,
    /// Lowest and highest point of the area over its center (`minHeight`, `maxHeight`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<(f32, f32)>,
    /// `Area@type="pvp"`: only players are struck.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub players_only: bool,
    /// Authored `Area@ignoreAdjustment`: the radius gets no tolerance.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// Authored `Area@subIgnoreDefence`: a block does not stop a hit from this area.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_defence: bool,
    /// Walls and hills shelter from it (known for the areas in `combat/npc/wide_areas.tsv`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_sight: bool,
    /// `height` counts from the ground under each target, not from the caster.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_ground: bool,
    /// Its `(targeting, area)` place, set in NPC skills of which an area strikes only some of
    /// the creatures it reaches (`combat/npc/target_conditions.tsv`), and in player skills that
    /// deal with runemarks (`combat/skills/runemarks.tsv`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<(u32, u32)>,
    /// The fixed change of HP it causes besides its attack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hp_change: Option<AreaHpChange>,
    /// How it staggers and knocks down whom it strikes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction: Option<AreaReaction>,
}

impl SkillArea {
    /// The least outer radius of a wide area. `needs_sight` and `on_ground` are known for wide
    /// areas only (`combat/npc/wide_areas.tsv`).
    const WIDE: f32 = 10_000.0;
    /// A full circle that reaches this far from its caster leaves nobody a way out.
    const INESCAPABLE: f32 = 2_000.0;

    /// Whether it opens no angle: it strikes only those the cast aims at, a shot's targets or
    /// those a lock-on collected, up to its radius away.
    pub fn is_aimed(&self) -> bool {
        self.angle <= 0.0
    }

    /// Whether it covers a whole room, or is a beam or wave cut from a ring that large. `scale`
    /// is what the area has been enlarged by.
    pub fn is_wide(&self, scale: f32) -> bool {
        self.radius > Self::WIDE * scale
    }

    /// Whether everybody around the caster stands in it, wherever they run.
    pub fn is_inescapable(&self) -> bool {
        self.angle >= 360.0
            && self.min_radius <= 0.0
            && self.radius - self.offset.abs() >= Self::INESCAPABLE
    }
}

/// `Effect/HpDiff`: what an area adds to the HP of whom it strikes, or takes when negative.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AreaHpChange {
    #[serde(skip_serializing_if = "super::is_zero_f64")]
    pub points: f64,
    /// Share of the target's maximum HP.
    #[serde(skip_serializing_if = "super::is_zero_f64")]
    pub share: f64,
    /// The targets of the strike divide a loss among themselves.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split: bool,
    /// Place of the `Targeting` in its list. Of the areas of one targeting only the first that
    /// reaches a target counts.
    #[serde(skip_serializing_if = "super::is_zero_u32")]
    pub targeting: u32,
}

/// The reactions an area causes: the client's rates with the curated motions
/// ([`tera_assets::AreaReactions`]).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AreaReaction {
    /// Rate of a knockdown (`basicRate`); 100 is ordinary.
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub basic_rate: f32,
    /// Rate of a stagger (`miniRate`).
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub mini_rate: f32,
    /// It needs no roll, and works through the protection of skills and earlier reactions.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignores_protection: bool,
    #[serde(skip_serializing_if = "super::is_zero_u8")]
    pub basic_motion: u8,
    #[serde(skip_serializing_if = "super::is_zero_u8")]
    pub mini_motion: u8,
    /// Replaces the basic motion with the chance `second_chance`.
    #[serde(skip_serializing_if = "super::is_zero_u8")]
    pub second_motion: u8,
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub second_chance: f32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    pub grade: i32,
    /// Code of a [`tera_assets::ReactionDirection`].
    #[serde(skip_serializing_if = "super::is_zero_u8")]
    pub direction: u8,
    /// Rates against small, medium and large monsters, when they differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basic_by_size: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mini_by_size: Option<[f32; 3]>,
    /// Rates between players.
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub pvp_basic_rate: f32,
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub pvp_mini_rate: f32,
    /// Points it adds to the gauge that forces a knockdown.
    #[serde(skip_serializing_if = "zero_u32")]
    pub gauge: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<Push>,
}

/// The motion of a [`tera_assets::STAGGER`], the only one that a push replaces.
pub const PUSHED_MOTION: u8 = 1;

/// How an area pushes or pulls whom it staggers (`DynamicReaction`): the client's speeds with
/// the curated way ([`tera_assets::AreaPush`]).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Push {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pull: bool,
    /// `value` is how far from the centre it ends, not how far it goes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub relative: bool,
    pub value: f32,
    /// It goes along the facing of the attacker, turned by `angle` degrees.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub facing: bool,
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub angle: f32,
    /// How far ahead of where the strike comes from the centre lies, and in which direction
    /// (`offsetDistance` and `rotateAngle` of the area).
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub ahead: f32,
    #[serde(skip_serializing_if = "super::is_zero_f32")]
    pub ahead_angle: f32,
    /// It may take the place of an earlier push that still runs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cuts: bool,
    /// `reactionSpeed`, `reactionEndSpeed` and `reactionAccel`.
    pub speed: f32,
    pub end_speed: f32,
    pub acceleration: f32,
}

impl Push {
    /// Seconds a push lasts at most (an emulator choice).
    const LONGEST: f32 = 5.0;

    /// Its first speed, the one it keeps in the end, and how long and how far it goes until then.
    fn course(&self) -> (f32, f32, f32, f32) {
        const SLOWEST: f32 = 50.0;
        let (start, end) = (self.speed.max(SLOWEST), self.end_speed.max(SLOWEST));
        let changing = if self.acceleration == 0.0 {
            0.0
        } else {
            ((end - start) / self.acceleration).max(0.0)
        };
        let kept = if changing > 0.0 { end } else { start };
        (start, kept, changing, (start + end) * 0.5 * changing)
    }

    /// How far it goes in the longest time.
    pub fn reach(&self) -> f32 {
        let (start, kept, changing, covered) = self.course();
        if Self::LONGEST <= changing {
            Self::LONGEST * (start + self.acceleration * Self::LONGEST * 0.5)
        } else {
            covered + (Self::LONGEST - changing) * kept
        }
    }

    /// How long the client takes for `distance`: from its speed to its end speed, which it keeps.
    pub fn duration(&self, distance: f32) -> std::time::Duration {
        let (start, kept, changing, covered) = self.course();
        let seconds = if distance <= covered {
            // distance = start t + a/2 t^2
            let root = (start * start + 2.0 * self.acceleration * distance)
                .max(0.0)
                .sqrt();
            2.0 * distance / (start + root)
        } else {
            changing + (distance - covered) / kept
        };
        std::time::Duration::from_secs_f32(seconds.clamp(0.0, Self::LONGEST))
    }
}

impl AreaReaction {
    /// Whether it may throw down, stagger or push a monster of this size at all.
    pub fn works_on(&self, size: super::NpcSize) -> bool {
        let rate = |by_size: Option<[f32; 3]>, common| {
            by_size.map_or(common, |rates| rates[size as usize])
        };
        (self.basic_motion > 0 && rate(self.basic_by_size, self.basic_rate) > 0.0)
            || (self.mini_motion > 0 && rate(self.mini_by_size, self.mini_rate) > 0.0)
    }

    /// Joins the client's rates with the curated `motions`; `None` when the area never pushes
    /// anybody.
    pub fn authored(
        (basic_rate, mini_rate, ignores_protection): (f32, f32, bool),
        motions: tera_assets::AreaReactions,
    ) -> Option<Self> {
        let by_size = |rates: [Option<f32>; 3], common| {
            rates
                .iter()
                .any(Option::is_some)
                .then(|| rates.map(|rate| rate.unwrap_or(common)))
        };
        let reaction = Self {
            basic_rate,
            mini_rate,
            ignores_protection,
            basic_motion: motions.basic_motion,
            mini_motion: motions.mini_motion,
            second_motion: motions.second.0,
            second_chance: motions.second.1,
            grade: motions.grade,
            direction: motions.direction as u8,
            basic_by_size: by_size(motions.basic_by_size, basic_rate),
            mini_by_size: by_size(motions.mini_by_size, mini_rate),
            pvp_basic_rate: motions.pvp_basic,
            pvp_mini_rate: motions.pvp_mini,
            gauge: motions.gauge,
            push: None,
        };
        let pushes = |rate: f32, by_size: Option<[f32; 3]>, pvp: f32| {
            rate > 0.0 || pvp > 0.0 || by_size.is_some_and(|rates| rates.iter().any(|r| *r > 0.0))
        };
        let basic = reaction.basic_motion > 0
            && (ignores_protection
                || pushes(basic_rate, reaction.basic_by_size, reaction.pvp_basic_rate));
        let mini = reaction.mini_motion > 0
            && pushes(mini_rate, reaction.mini_by_size, reaction.pvp_mini_rate);
        (basic || mini).then_some(reaction)
    }

    /// Rates of a knockdown and a stagger against a monster of `size`, or a player.
    pub fn rates(&self, size: Option<super::NpcSize>) -> (f32, f32) {
        let index = match size {
            Some(super::NpcSize::Small) => 0,
            Some(super::NpcSize::Medium) => 1,
            Some(super::NpcSize::Large) => 2,
            None => return (self.basic_rate, self.mini_rate),
        };
        (
            self.basic_by_size
                .map_or(self.basic_rate, |rates| rates[index]),
            self.mini_by_size
                .map_or(self.mini_rate, |rates| rates[index]),
        )
    }
}

/// One reaction of a body: a player template, or an NPC's `basicActionId`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct BodyReaction {
    pub npc: bool,
    pub body: u32,
    /// The motion a skill names: 1 stagger, 2 and 3 knockdown.
    pub motion: u8,
    pub reaction_id: u32,
    pub duration_ms: u32,
    /// Until the creature lies on the ground: the time before it may get up counts from here.
    pub front_ms: u32,
    /// Distance along the creature's facing; negative goes backward.
    pub distance: f32,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProjectileSpec {
    pub speed: f32,
    pub range: f32,
    pub radius: f32,
    #[serde(default)]
    pub launch_delay_ms: i32,
    #[serde(default)]
    pub visual_skill_id: u32,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillAnimSeq {
    #[serde(default, deserialize_with = "null_to_default")]
    pub duration_ms: u32,
    #[serde(default = "default_one_f32")]
    pub xy_rate: f32,
    #[serde(default = "default_one_f32")]
    pub z_rate: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub distance: f32,
    /// Authored `AnimationData@moveDir` heading offset in 16-bit turn units (`0` = forward).
    #[serde(default, skip_serializing_if = "is_zero_i16")]
    pub move_dir: i16,
    /// Shares of `distance` covered after each seventh of the duration (`moveDistance1..6`);
    /// `None` for an even pace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace: Option<[f32; 6]>,
}

impl SkillAnimSeq {
    /// How a stage of `duration` milliseconds moves along: `(time, share of the whole way)`
    /// at every bend of its sequences' paces, without the start and the end.
    pub fn pacing(seqs: &[Self], duration: f32) -> Vec<(f32, f32)> {
        let total: f32 = seqs.iter().map(|seq| seq.distance).sum();
        let time: f32 = seqs.iter().map(|seq| seq.duration_ms as f32).sum();
        if total <= 0.0 || time <= 0.0 {
            return Vec::new();
        }
        let mut points = Vec::with_capacity(seqs.len() * 7);
        let (mut before, mut elapsed) = (0.0, 0.0);
        for seq in seqs {
            for step in 1..=7 {
                let part = step as f32 / 7.0;
                points.push((
                    (elapsed + seq.duration_ms as f32 * part) / time * duration,
                    (before + seq.distance * seq.covered(part)) / total,
                ));
            }
            before += seq.distance;
            elapsed += seq.duration_ms as f32;
        }
        points.pop();
        points
    }

    /// Share of the distance covered after the share `time` of the duration.
    pub fn covered(&self, time: f32) -> f32 {
        let time = time.clamp(0.0, 1.0);
        let Some(pace) = self.pace else {
            return time;
        };
        let at = time * 7.0;
        let index = (at as usize).min(6);
        let point = |index: usize| match index {
            0 => 0.0,
            7 => 1.0,
            _ => pace[index - 1],
        };
        point(index) + (point(index + 1) - point(index)) * (at - index as f32)
    }
}

/// How a strike of a player skill weakens when it takes several targets, by the `type` of the
/// skill. Every attack that monsters play is [`Self::Shared`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Spread {
    /// Every target takes the less, the more there are.
    #[default]
    Shared,
    /// Each target takes a little less than the one before it: shots (`instance` and
    /// `combo_instance`).
    InOrder,
    /// Flying projectiles (`userslug`): by the order of the whole flight. What bursts from them
    /// loses nothing.
    Flight,
}

impl Spread {
    pub(crate) fn of(kind: &str) -> Self {
        match kind {
            "instance" | "combo_instance" => Self::InOrder,
            "userslug" => Self::Flight,
            _ => Self::Shared,
        }
    }

    pub(crate) fn is_shared(&self) -> bool {
        *self == Self::Shared
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlayerSkill {
    pub template_id: u32,
    pub skill_id: u32,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub categories: Vec<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub redirect_skill_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mp_cost: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hp_cost: i32,
    /// Share of maximum HP the cast costs (`Cost@hpRate`), in place of `hp_cost`.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub hp_cost_rate: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamina_cost: Option<i32>,
    /// Time after this skill spends stamina before the pool regenerates again
    /// (`combat/resources/recovery_delays.tsv`).
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub stamina_recovery_delay_ms: u32,
    /// It gets the caster up from a knockdown (`type="stand"`, such as Retaliate).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gets_up: bool,
    /// It can start during any reaction (`useSkillWhileReaction`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub while_reacting: bool,
    /// Authored `Property@afterDefenceSuccess="onlyAfter"`: the skill (Riposte, Shield
    /// Counter) can only follow a successful block.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_after_defence: bool,
    /// Authored maximum held-charge duration from `ChargingStageList` (ms); zero uses the fallback.
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub max_charge_ms: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cooldown_ms: i32,
    /// Authored `showCoolTime`: the cooldown the client displays for a skill without its own
    /// `coolTime`, such as the first part of a chained dash whose follow-up holds the real one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub show_cooldown_ms: i32,
    #[serde(default = "default_one")]
    pub max_stacks: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cooldown_group: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub shared_cooldown_ms: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub invincible_ms: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_invincibility: Option<HitInvincibility>,
    /// Block stance of an authored defence skill (`Property@defence`): while the skill is
    /// held, attacks it covers are blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defence: Option<SkillDefence>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_delay_ms: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub attack_range: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub attack_angle: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub offset_distance: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_non_damaging: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_on_release: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub moves_caster: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub root_motion_distance: f32,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    /// Authored `Skill@ignoreDefence`: no block stops this skill.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_defence: bool,
    #[serde(default = "default_one_f32")]
    pub physical_factor: f32,
    #[serde(default = "default_one_f32")]
    pub magical_factor: f32,
    #[serde(default = "default_crit_bp")]
    pub critical_chance_basis_points: u32,
    /// Authored `totalAtk`.
    #[serde(default)]
    pub total_atk: f64,
    /// Authored `skillDamageType`.
    #[serde(default)]
    pub damage_type: DamageType,
    #[serde(default, deserialize_with = "null_to_default")]
    pub impacts: SharedList<SkillImpact>,
    /// The skill has areas, but none for enemies: it strikes nobody.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spares_enemies: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_durations_ms: SharedList<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_anim_seqs: SharedList<SharedList<SkillAnimSeq>>,
    #[serde(default)]
    pub next_skill_id: u32,
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub connect_next_skill_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_connect: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_held: bool,
    /// Authored `Cancel@rearCancelStartTime`: from this point another skill may interrupt the
    /// cast.
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub rear_cancel_ms: u32,
    /// Authored `Pending@startTime`: from this point the next skill of a chain may start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_from_ms: Option<u32>,
    /// Authored `pushtarget="stop"`: the caster's own movement stops at its target's body.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stops_at_target: bool,
    /// Authored `Cancel@moveCancelStartTime`: from this point moving may cancel the cast. `None`
    /// (negative or missing) means movement never cancels it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_cancel_ms: Option<u32>,
    /// Authored `Dash` of a `dash` skill (Charging Slash): it rushes to its target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<SkillDash>,
    /// The order a `spirit*` targeting gives the caster's summons (Command: Attack/Follow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summon_command: Option<SummonCommand>,
    /// A `catchBack` skill (Backstab): the caster appears behind its target first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catch_back: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<SkillConnection>,
    /// Skills this one turns into, which count as learned with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leads_to: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_effect: Option<SelfAbnormality>,
    /// What the skill puts on its caster when it starts, the connection effect among it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_abnormalities: Vec<SelfAbnormality>,
    #[serde(default)]
    pub projectile: Option<ProjectileSpec>,
    /// Set for a shot (`type` `instance` or `combo_instance`): when it leaves the caster
    /// (`Bullet@detachTime`). It strikes the targets that the client's crosshair found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot_leaves_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Spread::is_shared")]
    pub spread: Spread,
    /// Abnormalities the skill applies to its caster: `Targeting` areas of type `me` at their
    /// targeting time, and `abnormalityOnShot` at its invoke time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub self_abnormalities: Vec<SelfAbnormality>,
    /// Abnormalities the skill applies to the enemies a targeting strikes (`Targeting` areas
    /// of type `enemy` or `enemyOrPvp`), at that targeting's time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_abnormalities: Vec<TargetAbnormality>,
    /// Projectiles the skill puts down.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placements: Vec<SkillPlacement>,
    /// Projectiles that follow a strike on runemarks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bursts: Vec<Burst>,
    /// Projectiles the skill sends out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launches: Vec<SkillLaunch>,
    /// Set for a projectile that strikes whom it meets (`userslug`). Its first impact is that
    /// strike; the `second_hit`s burst around it. Others strike at the times of their targetings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collides: bool,
    /// `Projectile@instanceShotHit`: what this projectile leaves behind waits for a shot that
    /// sets it off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits_for_shot: bool,
    /// `Bullet@projectileHit`: a shot that sets off the waiting projectiles of its caster.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sets_off: bool,
    /// `Projectile@lifeTime` of a projectile skill; zero ends it after its last targeting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_ms: Option<u32>,
    /// What a projectile skill gives to its owner's side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ally_abnormalities: Vec<AllyAbnormality>,
    /// What the skill does for its caster's side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub friendly: Vec<FriendlyArea>,
    /// The stages of a held charge. If it helps others while it is held, its [`Self::friendly`]
    /// areas with targeting ID `n` work when stage `n` begins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charge_stages: Vec<ChargeStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overcharge: Option<Overcharge>,
    /// MP its targetings cost besides `mp_cost`, each time they work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targeting_costs: Vec<TargetingCost>,
    /// Skills it opens: all its connections, also those whose condition the client data lacks,
    /// the shots of a charge, the way back of a drain, and what its keys, a missed dash or its
    /// continuation start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<u32>,
    /// `Targeting@method` `lockOn` or `autoLockOn`: while it runs its caster picks the targets of the skill in
    /// `next_skill_id`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locks_on: bool,
    /// MP the targets it picked cost, however many they are, when it goes over into that skill.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub lock_mp: i32,
}

impl PlayerSkill {
    /// Whether it, or something it sends out, hurts whom it reaches.
    pub fn hurts(&self) -> bool {
        self.total_atk > 0.0
            || self.impacts.iter().any(|impact| impact.power > 0.0)
            || self.projectile.is_some()
            || !self.launches.is_empty()
            || !self.placements.is_empty()
    }

    /// Whether it gets stronger while its button is held, and strikes when that is let go.
    pub fn is_charge(&self) -> bool {
        self.is_held && self.hit_on_release
    }

    /// The abnormality that `off` ends when the two switch it on and off, like a stance or an
    /// aura: they name each other as next skill, and only this one gives something. Steps of a
    /// combo may name each other too, but give nothing.
    pub fn switched_off_by(&self, off: &Self) -> Option<u32> {
        let given = self.self_abnormalities.first()?;
        (self.next_skill_id == off.skill_id
            && off.next_skill_id == self.skill_id
            && off.self_abnormalities.is_empty())
        .then_some(given.abnormality_id)
    }
}

/// `Targeting@method` of a summon order.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum SummonCommand {
    /// `spiritAttack`: the summons attack the nearest enemy in the area.
    Attack,
    /// `spiritFollow`: the summons stop fighting and follow the caster.
    Follow,
    /// `spiritStandBy`: the summons hold where they are.
    StandBy,
    /// `spiritUseSkill`: the summons strike the caster's target.
    UseSkill,
}

impl SummonCommand {
    pub fn parse(method: &str) -> Option<Self> {
        Some(match method {
            "spiritAttack" => Self::Attack,
            "spiritFollow" => Self::Follow,
            "spiritStandBy" => Self::StandBy,
            "spiritUseSkill" => Self::UseSkill,
            _ => return None,
        })
    }
}

/// `Dash@speed` (units per second) and `Dash@dashRedirectSkill`, the strike that follows
/// once the dash reaches its target.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct SkillDash {
    pub speed: f32,
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub redirect_skill_id: u32,
}

/// How surely a skill puts an abnormality on a target, and for how long. The client data leaves
/// this out; the curated `abnormality_landing.tsv` tables have it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct AbnormalityLanding {
    /// Multiplied with strength and resistance; no probability of its own.
    pub rate: f32,
    /// It lands without a roll and whatever the target is immune to.
    pub forced: bool,
    /// Multiplier of the duration on small, medium and large monsters and on players.
    pub time: [f32; 4],
}

impl Default for AbnormalityLanding {
    fn default() -> Self {
        tera_assets::AbnormalityLanding::default().into()
    }
}

impl From<tera_assets::AbnormalityLanding> for AbnormalityLanding {
    fn from(landing: tera_assets::AbnormalityLanding) -> Self {
        Self {
            rate: landing.rate,
            forced: landing.forced,
            time: landing.time,
        }
    }
}

impl AbnormalityLanding {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct TargetAbnormality {
    pub delay_ms: u32,
    pub abnormality_id: u32,
    #[serde(default, skip_serializing_if = "AbnormalityLanding::is_default")]
    pub landing: AbnormalityLanding,
    /// It comes with the `second_hit` around the struck target, not with the first strike.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_hit: bool,
    /// The [`place`](SkillArea::place) of the area it comes with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<(u32, u32)>,
    /// It comes `delay_ms` after the strike whose targeting has this ID (a `delayed` targeting),
    /// to everybody whom that has struck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillDefence {
    /// It blocks while it strikes or runs (`Defence@superArmor`), and is not held up like a
    /// shield (`Property@defence`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub striking: bool,
    /// Authored `Defence@allDirection`: blocks attacks from every side, not only the front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_direction: bool,
    /// Stamina the held stance spends: the repeating `Targeting` (`interval`, `until=-1`)
    /// with a `Cost@st`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamina_drain: Option<StaminaDrain>,
    /// Where the block also shelters allies struck by the same attack: the first area of its
    /// first `Targeting`, unless that is for the blocker alone (`type="me"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ally_zone: Option<SkillArea>,
}

/// Stamina a held skill spends: `amount` at `first_ms` after the start, then every
/// `interval_ms` while it is held.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct StaminaDrain {
    pub amount: i32,
    pub first_ms: u32,
    pub interval_ms: u32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct HitInvincibility {
    pub start_ms: u32,
    pub end_ms: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exception_categories: Vec<i32>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillConnection {
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_abnormality: Option<u32>,
    /// `AddCrestConnectSkill@crestId`: the caster has this glyph applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_crest: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_categories: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_categories: Vec<i32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SelfAbnormality {
    pub delay_ms: u32,
    pub abnormality_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_hit: bool,
}

/// How a skill uses the physical and magical attack of its caster, and which of the target's two
/// defences stands against it.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TypeFactors {
    /// `physicalFactor`, 1 when absent.
    pub physical: f32,
    /// `magicalFactor`, 1 when absent.
    pub magical: f32,
    pub damage_type: DamageType,
}

impl Default for TypeFactors {
    fn default() -> Self {
        Self {
            physical: 1.0,
            magical: 1.0,
            damage_type: DamageType::None,
        }
    }
}

impl TypeFactors {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `skillDamageType` of a skill.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum DamageType {
    #[default]
    None,
    Physical,
    Magical,
}

impl DamageType {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "physical" => Self::Physical,
            "magical" => Self::Magical,
            _ => Self::None,
        }
    }
}

#[cfg(test)]
mod push_tests {
    use super::Push;

    #[test]
    fn a_push_slows_down_to_its_end_speed_and_keeps_it() {
        let push = |speed, end_speed, acceleration| Push {
            speed,
            end_speed,
            acceleration,
            ..Default::default()
        };
        let ms = |push: Push, distance| push.duration(distance).as_millis();
        assert_eq!(ms(push(500.0, 500.0, 0.0), 250.0), 500);
        // 1,000 to 500 at 500 a second takes a second and 750 units.
        let braking = push(1_000.0, 500.0, -500.0);
        assert_eq!(ms(braking, 750.0), 1_000);
        assert_eq!(ms(braking, 1_000.0), 1_500);
        assert_eq!(ms(braking, 0.0), 0);
        // Without any speed it does not last for ever.
        assert_eq!(ms(Push::default(), 100_000.0), 5_000);
    }

    #[test]
    fn a_push_reaches_as_far_as_five_seconds_carry_it() {
        let push = |speed, end_speed, acceleration| Push {
            speed,
            end_speed,
            acceleration,
            ..Default::default()
        };
        // At 50 a second 250 units; 850 would take 17 seconds.
        assert_eq!(push(50.0, 50.0, 0.0).reach(), 250.0);
        // 750 units in the first second, four more at 500.
        assert_eq!(push(1_000.0, 500.0, -500.0).reach(), 2_750.0);
        // Still slowing down after five seconds: 1,000 x 5 - 100 x 25 / 2.
        let slow = push(1_000.0, 100.0, -100.0);
        assert_eq!(slow.reach(), 3_750.0);
        for push in [push(50.0, 50.0, 0.0), slow, push(1_000.0, 500.0, -500.0)] {
            let lasts = push.duration(push.reach()).as_secs_f32();
            assert!((lasts - 5.0).abs() < 1e-3, "{lasts}");
        }
    }
}
