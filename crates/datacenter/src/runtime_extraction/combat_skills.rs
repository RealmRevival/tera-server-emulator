// SPDX-License-Identifier: AGPL-3.0-only

mod effects;
mod gifts;
mod impacts;
mod npc;
mod player;
mod reactions;

use effects::{
    ally_abnormalities, ally_zone, bursts, charge_limit_ms, charge_stages, friendly_areas,
    overcharge, skill_abnormalities, skill_launches, skill_placements, stamina_drain,
};

use impacts::{
    Impacts, is_shot, only_launches, read_impacts, repetition, strikes_enemies, targeting_list,
};

use player::player;

use npc::{npc, npc_projectile};

#[cfg(test)]
pub(super) mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
};

use crate::{
    DamageType, Document, Element, NpcAttackSkill, NpcLaunch, NpcProjectile, PlayerSkill,
    ProjectileSpec, SelfAbnormality, SkillAnimSeq, SkillArea, SkillImpact, TypeFactors,
    combat::{
        AllyAbnormality, FriendlyArea, FriendlySide, NpcAttackFallbacks, NpcSkillGroup,
        SkillConnection, SkillLaunch, SkillPlacement,
    },
};

use std::f32::consts::PI;

use super::{Attributes, fields, first_child, sheets};

pub(crate) struct CombatSkills {
    pub(crate) players: Vec<PlayerSkill>,
    pub(crate) npcs: Vec<NpcSkillGroup>,
    pub(crate) reactions: Vec<crate::BodyReaction>,
}

/// Root motion of an animation clip (`AnimationData/AnimSet/Animation`).
#[derive(Clone, Copy)]
pub(super) struct Clip {
    /// Distance covered after each seventh of the clip (`moveDistance1..7`).
    distances: [f32; 7],
    /// Authored `moveDir` heading offset in 16-bit turn units (`0` = forward).
    move_dir: i16,
    duration_ms: i32,
}

/// Animation clips keyed by lowercase animation set and name.
pub(super) struct AnimationDistances(HashMap<(String, String), Clip>);

impl AnimationDistances {
    pub(super) fn read(doc: &Document) -> io::Result<Self> {
        let mut distances = HashMap::new();
        for sheet in sheets(doc, "AnimationData")? {
            for set in doc.children(sheet)? {
                if doc.name(set)? != "AnimSet" {
                    continue;
                }
                let set_name = fields(doc, Some(set))?.text("name").to_ascii_lowercase();
                for animation in doc.children(set)? {
                    let attrs = fields(doc, Some(animation))?;
                    let mut curve = [0.0; 7];
                    if attrs.flag("rootMotion") {
                        for (index, distance) in curve.iter_mut().enumerate() {
                            let name = format!("moveDistance{}", index + 1);
                            *distance = finite(attrs.float(&name, 0.0), 0.0).abs();
                        }
                    }
                    let move_dir = attrs.integer("moveDir", 0) as i16;
                    distances.insert(
                        (set_name.clone(), attrs.text("name").to_ascii_lowercase()),
                        Clip {
                            distances: curve,
                            move_dir,
                            duration_ms: attrs.integer("animDuration", 0).max(0),
                        },
                    );
                }
            }
        }
        Ok(Self(distances))
    }

    fn get(&self, set: &str, name: &str) -> Option<Clip> {
        self.0
            .get(&(set.to_ascii_lowercase(), name.to_ascii_lowercase()))
            .copied()
    }
}

pub(crate) fn read(doc: &Document) -> io::Result<CombatSkills> {
    let animations = AnimationDistances::read(doc)?;
    let mut players = BTreeMap::new();
    let mut connect_next = HashMap::new();
    let mut npcs = BTreeMap::<_, NpcSkillGroup>::new();
    let mut seen_attacks = HashSet::new();
    for sheet in sheets(doc, "SkillData")? {
        let zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0);
        let zone = u16::try_from(zone.max(0))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        for skill in doc.children(sheet)? {
            let attrs = fields(doc, Some(skill))?;
            let template_id = attrs.integer("templateId", 0) as u32;
            let skill_id = attrs.integer("id", 0) as u32;
            if skill_id == 0 {
                continue;
            }
            if zone == 0 {
                if is_player_skill(template_id, skill_id) {
                    let row = player(doc, skill, &attrs, template_id, skill_id, &animations)?;
                    let next = attrs.integer("connectNextSkill", 0);
                    if row.show_cooldown_ms > 0 && next > 0 {
                        connect_next.insert((template_id, skill_id), next as u32);
                    }
                    players.insert((template_id, skill_id), row);
                }
            } else if template_id != 0
                && u16::try_from(skill_id).is_ok()
                && !seen_attacks.contains(&(zone, template_id, skill_id))
            {
                let key = (zone, template_id, skill_id);
                let projectile = npc_projectile(doc, skill, &attrs, key)?;
                let attack = match projectile {
                    Some(_) => None,
                    None => npc(doc, skill, &attrs, key, &animations)?,
                };
                if projectile.is_none() && attack.is_none() {
                    continue;
                }
                seen_attacks.insert(key);
                let group = npcs
                    .entry((zone, template_id))
                    .or_insert_with(|| NpcSkillGroup {
                        hunting_zone_id: zone,
                        template_id,
                        skills: Vec::new(),
                        projectiles: Vec::new(),
                    });
                group.skills.extend(attack);
                group.projectiles.extend(projectile);
            }
        }
    }
    for group in npcs.values_mut() {
        group.keep_launched();
    }
    npcs.retain(|_, group| !group.skills.is_empty());
    // `showCoolTime` is only a cooldown when the skill opens a chain whose follow-up carries
    // that `coolTime` (the Brawler's Quick Dash 400100 shows the 8 s of 400130). Elsewhere it
    // is display state with no server cooldown, such as the Gunner's 100 s on Blast.
    let chain_cooldowns: Vec<_> = players
        .iter()
        .filter(|(_, skill)| skill.cooldown_ms == 0 && skill.show_cooldown_ms > 0)
        .map(|(&key, skill)| {
            let held = connect_next.get(&key).is_some_and(|&next| {
                players
                    .get(&(key.0, next))
                    .is_some_and(|follow_up| follow_up.cooldown_ms == skill.show_cooldown_ms)
            });
            (key, held)
        })
        .collect();
    for (key, held) in chain_cooldowns {
        if !held && let Some(skill) = players.get_mut(&key) {
            skill.show_cooldown_ms = 0;
        }
    }
    for skill in players.values_mut().filter(|skill| skill.cooldown_ms > 0) {
        skill.show_cooldown_ms = 0;
    }
    let connection_triggers: HashSet<_> = players
        .values()
        .flat_map(|skill| {
            skill
                .connections
                .iter()
                .filter_map(|rule| Some((skill.template_id, rule.required_abnormality?)))
        })
        .collect();
    for skill in players.values_mut() {
        if skill.connection_effect.is_some_and(|effect| {
            !connection_triggers.contains(&(skill.template_id, effect.abnormality_id))
        }) {
            skill.connection_effect = None;
        }
    }
    Ok(CombatSkills {
        players: players.into_values().collect(),
        npcs: npcs.into_values().collect(),
        reactions: reactions::read(doc, &animations)?,
    })
}

/// Whether the catalog lists a skill with those of the player: the skills of the classes, and
/// of the common ones those of the scrolls that raise the dead.
pub(super) fn is_player_skill(template_id: u32, skill_id: u32) -> bool {
    (10_000..=20_000).contains(&template_id)
        || (template_id == tera_assets::COMMON_TEMPLATE
            && tera_assets::resurrection(template_id, skill_id).is_some())
}

impl Attributes {
    pub(super) fn float_or_text(&self, name: &str) -> f32 {
        let value = self.float(name, 0.0);
        if value <= 0.0 {
            self.text(name).trim().parse().unwrap_or(value)
        } else {
            value
        }
    }
}

pub(super) fn time_rate(attrs: &Attributes, minimum: f32) -> f32 {
    let time_rate = attrs.float("timeRate", 1.0);
    if time_rate > minimum && time_rate.is_finite() {
        time_rate
    } else {
        1.0
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn round_ms(value: f32) -> i32 {
    value.round_ties_even() as i32
}

#[derive(Default)]
pub(super) struct Stages {
    pub(super) durations_ms: Vec<i32>,
    animations: Vec<Vec<SkillAnimSeq>>,
    pub(super) authored_durations: usize,
    pub(super) has_duration_fields: bool,
    /// A sequence plays until something ends it (`duration="-1"`).
    pub(super) endless: bool,
}

impl Stages {
    /// An action lasts until its last targeting, even when its animations are over before.
    pub(super) fn last_until(&mut self, last_targeting_ms: i32) {
        let total: i32 = self.durations_ms.iter().sum();
        if !self.endless
            && let Some(last) = self.durations_ms.last_mut()
        {
            *last += (last_targeting_ms - total).max(0);
        }
    }

    fn root_motion(&self) -> f32 {
        let distance = self
            .animations
            .iter()
            .flatten()
            .map(|seq| {
                let rad = f32::from(seq.move_dir) * (PI / 32_768.0);
                seq.distance * rad.cos()
            })
            .sum();
        finite(distance, 0.0).clamp(-800.0, 800.0)
    }
}

/// Reads the stage list. A sequence moves its clip's root motion times `rootMotionXYRate`. It
/// lasts the clip at `animRate`, or the authored time when it loops; an authored time on a
/// sequence that plays once only counts when `clips` does not have the clip.
pub(super) fn read_stages(
    doc: &Document,
    action: Option<Element<'_>>,
    rate: f32,
    clips: Option<&AnimationDistances>,
) -> io::Result<Stages> {
    let mut result = Stages::default();
    let Some(list) = first_child(doc, action, "StageList")? else {
        return Ok(result);
    };
    for stage in doc.children(list)? {
        if doc.name(stage)? != "Stage" {
            continue;
        }
        let mut sum_explicit = 0_i32;
        let mut max_read_only = 0;
        let mut animations = Vec::new();
        for seq in doc.children(stage)? {
            if doc.name(seq)? != "AnimSeq" {
                continue;
            }
            let attrs = fields(doc, Some(seq))?;
            let clip =
                clips.and_then(|index| index.get(attrs.text("animSet"), attrs.text("animName")));
            let anim_rate = finite(attrs.float("animRate", 1.0), 1.0).max(0.01);
            let authored = attrs.integer("duration", 0);
            result.endless |= authored < 0;
            let duration = match clip.filter(|clip| clip.duration_ms > 0) {
                Some(clip) if !attrs.authored_flag("bAnimLooping") => {
                    if authored < 0 {
                        authored
                    } else {
                        (clip.duration_ms as f32 / anim_rate) as i32
                    }
                }
                Some(clip) if authored == 0 => clip.duration_ms,
                _ => authored,
            };
            let read_only = attrs.float_or_text("readOnlyDuration");
            result.has_duration_fields |=
                attrs.value("duration").is_some() || attrs.value("readOnlyDuration").is_some();
            sum_explicit = sum_explicit.saturating_add(duration.max(0));
            max_read_only = max_read_only.max(round_ms(read_only));
            let seq_ms = if duration > 0 {
                duration
            } else {
                round_ms(read_only)
            };
            let xy_rate = finite(
                attrs.float("rootMotionXYRate", f32::NAN),
                attrs.float("xyRate", 1.0),
            );
            let z_rate = finite(
                attrs.float("rootMotionZRate", f32::NAN),
                attrs.float("zRate", 1.0),
            );
            let xy_rate = finite(xy_rate, 1.0);
            let clip_distance = clip.map_or(0.0, |clip| clip.distances[6]);
            let distance = clip_distance * xy_rate;
            // A loop repeats its clip's pace; it is taken as even.
            let pace = clip
                .filter(|_| distance > 0.0 && !attrs.authored_flag("bAnimLooping"))
                .map(|clip| std::array::from_fn(|index| clip.distances[index] / clip_distance));
            // Keep one entry per authored sequence: the client pairs the `S_ACTION_STAGE`
            // sequences with its own, and a shorter list crashed it on the Brawler's 20110.
            animations.push(SkillAnimSeq {
                duration_ms: round_ms(seq_ms as f32 / rate).clamp(0, 60_000) as u32,
                xy_rate,
                z_rate: finite(z_rate, 1.0),
                distance: finite(distance, 0.0).max(0.0),
                move_dir: clip.map_or(0, |clip| clip.move_dir),
                pace,
            });
        }
        let raw_ms = if sum_explicit > 0 {
            sum_explicit
        } else {
            max_read_only
        };
        let duration = if raw_ms > 0 {
            result.authored_durations += 1;
            round_ms(raw_ms as f32 / rate).clamp(1, 60_000)
        } else {
            650
        };
        result.durations_ms.push(duration);
        result.animations.push(animations);
    }
    Ok(result)
}

/// The widest distance between two positions the server takes from a client (each coordinate
/// lies within a million units). A number beyond it says nothing about the world.
const WORLD_SPAN: f32 = 2_000_000.0;
/// Areas with a greater radius are named in `combat/npc/wide_areas.tsv` where walls matter.
const WIDE: f32 = 10_000.0;
/// Most targets the client authors for one area.
const MOST_TARGETS: i32 = 1_000;

/// Whether an area of this outer radius can strike anything. Wide ones are meant: a full circle
/// covers the whole room, and a thin ring whose center lies far behind the caster is a straight
/// beam (radius 10,000 to 15,000 around a point 10,000 behind reaches from 0 to 5,000 ahead).
pub(super) fn valid_radius(radius: f32) -> bool {
    radius.is_finite() && radius > 0.0 && radius <= WORLD_SPAN
}

/// `Area@offsetDistance`: how far ahead of the caster the center lies, behind when negative.
fn area_offset(attrs: &Attributes) -> f32 {
    finite(attrs.float("offsetDistance", 0.0), 0.0).clamp(-WORLD_SPAN, WORLD_SPAN)
}

/// Largest `HpDiff` that means a share of the maximum HP; greater values are points. GF ships
/// the value without its meaning.
const MOST_SHARE: f64 = 5.0;

/// `Effect/HpDiff` of an area. `rule` knows the exceptions.
fn hp_change(
    doc: &Document,
    effect: Option<Element<'_>>,
    targeting: u32,
    rule: tera_assets::HpRule,
) -> io::Result<Option<crate::combat::AreaHpChange>> {
    let Some(effect) = effect.filter(|_| !rule.unknown) else {
        return Ok(None);
    };
    let mut change = crate::combat::AreaHpChange {
        split: rule.split,
        targeting,
        ..Default::default()
    };
    for node in doc.children(effect)? {
        if doc.name(node)? != "HpDiff" {
            continue;
        }
        let value = fields(doc, Some(node))?.precise("value");
        if value.abs() <= MOST_SHARE && !rule.points {
            change.share += value;
        } else {
            change.points += value;
        }
    }
    Ok((change.points != 0.0 || change.share != 0.0).then_some(change))
}

/// NPC actions the AI can play. Skills without `totalAtk` (roars, back jumps, groggy and summon
/// motions) are kept so authored AI works and scripted phases can play them; general attack
/// selection skips them.
pub(super) fn is_npc_attack(attrs: &Attributes) -> bool {
    matches!(
        attrs.text("type"),
        "normal" | "movingSkill" | "dash" | "combo" | "combo_instance" | "chaseEffect"
    ) || is_npc_shot(attrs)
}

/// An NPC skill that shoots at its target instead of striking an area.
fn is_npc_shot(attrs: &Attributes) -> bool {
    attrs.text("type") == "instance"
}

/// A skill that is an object of its own once an NPC launches it.
fn is_projectile(attrs: &Attributes) -> bool {
    attrs.text("type").eq_ignore_ascii_case("projectile")
}

fn total_atk(attrs: &Attributes) -> f64 {
    attrs
        .text("totalAtk")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(0.0)
}

fn type_factors(attrs: &Attributes) -> TypeFactors {
    let factor = |field| {
        let value = finite(attrs.float(field, 1.0), 1.0);
        if value < 0.0 { 1.0 } else { value.min(20.0) }
    };
    TypeFactors {
        physical: factor("physicalFactor"),
        magical: factor("magicalFactor"),
        damage_type: DamageType::parse(attrs.text("skillDamageType")),
    }
}

/// Area power: a share of `totalAtk` when the authored
/// `Effect@atk` lies in `[0, 1]` and `totalAtk` is positive, otherwise the raw value.
pub(crate) fn hit_power(total_atk: f64, atk: f32) -> f64 {
    let atk = f64::from(atk);
    if total_atk > 0.0 && (0.0..=1.0).contains(&atk) {
        total_atk * atk
    } else {
        atk
    }
}

pub(super) fn impact_reach(impacts: &[SkillImpact]) -> f32 {
    impacts
        .iter()
        .flat_map(|impact| &impact.areas)
        .map(|area| area.radius + area.offset)
        .reduce(f32::max)
        .unwrap_or_default()
}
