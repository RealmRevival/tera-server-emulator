// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::game::hit_area;

/// Snapshot for `S_TARGET_INFO`.
pub struct NpcTargetInfo {
    pub hp: i64,
    pub max_hp: i64,
    pub level: i32,
    /// ID, remaining milliseconds and stacks.
    pub abnormalities: Vec<(u32, i64, u32)>,
}

/// Radius of a body the catalog has no hit cylinders of.
const UNKNOWN_BODY: f32 = 30.0;

impl SpawnedNpc {
    /// Whether it is alive and fights. A thing counts as fighting for the events alone: it can
    /// hold nobody in a fight.
    pub(super) fn is_embattled(&self) -> bool {
        self.alive && self.state == NpcStatus::Combat && !self.is_thing()
    }
}

impl NpcRegistry {
    pub fn has_aggro_on(&self, char_id: i32) -> bool {
        self.npcs
            .awake()
            .any(|npc| npc.alive && npc.aggro_target == Some(char_id) && !npc.is_thing())
    }

    #[cfg(test)]
    pub(super) fn is_embattled(&self, space: WorldSpace) -> bool {
        self.npcs.within(space).any(SpawnedNpc::is_embattled)
    }

    /// Whether a living NPC has the player on its hate list.
    pub fn is_fighting(&self, space: WorldSpace, npc_id: u64, char_id: i32) -> bool {
        self.npcs.get(&npc_id).is_some_and(|npc| {
            npc.space == space
                && npc.alive
                && (npc.aggro_target == Some(char_id) || npc.threat.contains_key(&char_id))
        })
    }

    pub fn npc_hp(&self, space: WorldSpace, npc_id: u64) -> Option<(i64, i64, bool)> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive).then_some((npc.hp, npc.max_hp, npc.can_be_attacked()))
    }

    pub fn npc_target_info(&self, space: WorldSpace, npc_id: u64) -> Option<NpcTargetInfo> {
        let npc = self.npcs.get(&npc_id)?;
        if npc.space != space || !npc.alive {
            return None;
        }
        let now = tokio::time::Instant::now();
        let abnormalities = npc
            .abnormalities
            .iter()
            .filter_map(|&(id, expires)| {
                let remaining = expires.checked_duration_since(now)?;
                let remaining = remaining.as_millis().min(i64::MAX as u128) as i64;
                Some((id, remaining, npc.abnormality_stacks(id)))
            })
            .collect();
        Some(NpcTargetInfo {
            hp: npc.hp,
            max_hp: npc.max_hp,
            level: npc.template.level,
            abnormalities,
        })
    }

    pub fn npc_key(&self, space: WorldSpace, npc_id: u64) -> Option<QuestNpc> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive).then_some(npc.template.key)
    }

    /// Game ID of the player the NPC is fighting, or 0.
    pub fn npc_target_game_id(&self, space: WorldSpace, npc_id: u64) -> u64 {
        self.npcs
            .get(&npc_id)
            .filter(|npc| npc.space == space)
            .and_then(|npc| npc.aggro_target)
            .map_or(0, game_id)
    }

    /// Position, heading and widest hit-cylinder radius of a living NPC in `space`.
    pub fn npc_body(&self, space: WorldSpace, npc_id: u64) -> Option<([f32; 3], i16, f32)> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive).then(|| {
            let radius = npc
                .template
                .hit_cylinders
                .iter()
                .map(|body| body.radius)
                .fold(0.0, f32::max);
            (npc.xyz, npc.heading, radius)
        })
    }

    /// Whether a living NPC has abnormality `id`.
    pub fn carries(&self, space: WorldSpace, npc_id: u64, id: u32) -> bool {
        self.npcs.get(&npc_id).is_some_and(|npc| {
            let mut held = npc.abnormalities.iter();
            npc.space == space && npc.alive && held.any(|&(carried, _)| carried == id)
        })
    }

    pub fn npc_position(&self, space: WorldSpace, npc_id: u64) -> Option<[f32; 3]> {
        let npc = self.npcs.get(&npc_id)?;
        (npc.space == space && npc.alive).then_some(npc.xyz)
    }

    pub fn find_targets(
        &self,
        space: WorldSpace,
        visible: &HashSet<u64>,
        query: TargetQuery<'_>,
    ) -> Vec<u64> {
        let found = self.targets_by_area(space, visible, query);
        found.into_iter().map(|(target, _)| target).collect()
    }

    /// The targets of `query`, each with the first of its areas that takes it.
    pub fn targets_by_area(
        &self,
        space: WorldSpace,
        visible: &HashSet<u64>,
        query: TargetQuery<'_>,
    ) -> Vec<(u64, usize)> {
        let TargetQuery {
            origin,
            heading,
            areas,
            range,
            angle_deg,
            max_targets,
            explicit_target,
            explicit_locked,
            explicit_only,
        } = query;
        if !areas.is_empty() && !explicit_only && !explicit_locked {
            return self.targets_in_areas(space, visible, areas, origin, heading);
        }
        let range = if range > 0.0 { range } else { 220.0 };
        let range_sq = range * range;
        if explicit_target != 0
            && visible.contains(&explicit_target)
            && let Some(npc) = self.npcs.get(&explicit_target)
            && npc.space == space
            && npc.alive
            && npc.can_be_attacked()
            // The allowance for the target's body and movement grows with the area, so a
            // contact-sized area does not reach a target the skill's main hit would.
            && (explicit_locked
                || npc.hit_bodies().any(|(center, radius, height)| {
                    let horizontal = dist_sq_2d(center, origin).sqrt();
                    let vertical = origin[2] - origin[2].clamp(center[2], center[2] + height);
                    (horizontal - radius).max(0.0).powi(2) + vertical.powi(2)
                        <= (range + range.min(80.0)).powi(2)
                }))
        {
            return vec![(explicit_target, 0)];
        }
        if explicit_only {
            return Vec::new();
        }
        let rad = f32::from(heading) * (PI / 32_768.0);
        let (fx, fy) = (rad.cos(), rad.sin());
        let half_cos = if angle_deg > 0.0 && angle_deg < 359.0 {
            Some((angle_deg.to_radians() * 0.5).cos())
        } else {
            None
        };
        let mut hits: Vec<(f32, u64)> = self
            .npcs
            .within(space)
            .filter(|npc| npc.alive && npc.can_be_attacked() && visible.contains(&npc.game_id))
            .filter_map(|npc| {
                npc.hit_bodies()
                    .filter_map(|(center, body_radius, height)| {
                        let dx = center[0] - origin[0];
                        let dy = center[1] - origin[1];
                        let vertical = origin[2] - origin[2].clamp(center[2], center[2] + height);
                        let horizontal = dx.hypot(dy);
                        let d2 = (horizontal - body_radius).max(0.0).powi(2) + vertical.powi(2);
                        if d2 > range_sq {
                            return None;
                        }
                        if let Some(min_cos) = half_cos
                            && horizontal > body_radius.max(1.0)
                        {
                            let spread = (body_radius / horizontal).asin();
                            let half_angle = min_cos.acos() + spread;
                            if half_angle < PI
                                && (dx * fx + dy * fy) / horizontal < half_angle.cos()
                            {
                                return None;
                            }
                        }
                        Some(d2)
                    })
                    .min_by(f32::total_cmp)
                    .map(|d2| (d2, npc.game_id))
            })
            .collect();
        hits.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        hits.into_iter()
            .map(|(_, id)| (id, 0))
            .take(max_targets.max(1))
            .collect()
    }

    /// NPCs touched by any of `areas`, nearest first. Each area takes at most its own number
    /// of targets, and a wall between the caster and a target it cannot touch saves it.
    fn targets_in_areas(
        &self,
        space: WorldSpace,
        visible: &HashSet<u64>,
        areas: &[tera_datacenter::SkillArea],
        origin: [f32; 3],
        heading: i16,
    ) -> Vec<(u64, usize)> {
        let facing = hit_area::facing(heading);
        let mut found: Vec<(f32, u64, usize)> = Vec::new();
        for (index, area) in areas.iter().enumerate() {
            if area.players_only {
                continue;
            }
            let mut struck: Vec<(f32, u64)> = self
                .npcs
                .within(space)
                .filter(|npc| npc.alive && npc.can_be_attacked() && visible.contains(&npc.game_id))
                .filter_map(|npc| {
                    npc.hit_bodies()
                        .map(|(center, radius, height)| hit_area::Body {
                            center,
                            radius,
                            height,
                        })
                        .filter(|&body| hit_area::touches(area, facing, origin, body))
                        .map(|body| (dist_sq_2d(body.center, origin), body))
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .filter(|&(distance, body)| {
                            let middle = area.height.map_or(0.0, |(low, high)| (low + high) * 0.5);
                            distance.sqrt() <= body.radius + hit_area::RADIUS_TOLERANCE
                                || crate::game::terrain::sees(
                                    space.zone_id(),
                                    [origin[0], origin[1], origin[2] + middle],
                                    [
                                        body.center[0],
                                        body.center[1],
                                        body.center[2] + body.height * 0.5,
                                    ],
                                )
                        })
                        .map(|(distance, _)| (distance, npc.game_id))
                })
                .collect();
            struck.sort_by(|a, b| a.0.total_cmp(&b.0));
            if area.max_targets > 0 {
                struck.truncate(area.max_targets as usize);
            }
            found.extend(struck.into_iter().map(|(at, id)| (at, id, index)));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut seen = HashSet::new();
        found
            .into_iter()
            .map(|(_, id, area)| (id, area))
            .filter(|&(id, _)| seen.insert(id))
            .collect()
    }

    /// The first attackable NPC a projectile meets on its way from `origin` along the
    /// horizontal direction `dir` (unit length) over `length` units, and how far it flew.
    /// `radius` is the projectile's own radius plus an allowance for the target's body.
    pub fn projectile_target(
        &self,
        space: WorldSpace,
        visible: &HashSet<u64>,
        origin: [f32; 3],
        dir: [f32; 2],
        length: f32,
        radius: f32,
    ) -> Option<(u64, f32)> {
        self.projectile_targets(space, visible, (origin, dir), (length, radius), 1)
            .into_iter()
            .next()
    }

    /// Whether a body of the NPC stands within `width` of the way from a place along a unit
    /// horizontal direction.
    pub fn stands_on_way(
        &self,
        space: WorldSpace,
        npc_id: u64,
        way: ([f32; 3], [f32; 2]),
        width: f32,
    ) -> bool {
        self.npcs.get(&npc_id).is_some_and(|npc| {
            npc.space == space
                && npc.hit_bodies().any(|(center, radius, height)| {
                    let body = hit_area::Body {
                        center,
                        radius,
                        height,
                    };
                    hit_area::on_way(body, way, width)
                })
        })
    }

    /// Attackable visible NPCs hit by a projectile travelling from `origin` along unit horizontal
    /// direction `dir` over `length` units with a `radius` wide path, nearest first, with the way
    /// to the edge of their body.
    pub fn projectile_targets(
        &self,
        space: WorldSpace,
        visible: &HashSet<u64>,
        (origin, dir): ([f32; 3], [f32; 2]),
        (length, radius): (f32, f32),
        max_targets: usize,
    ) -> Vec<(u64, f32)> {
        let mut hits: Vec<(u64, f32)> = self
            .npcs
            .within(space)
            .filter(|npc| npc.alive && npc.can_be_attacked() && visible.contains(&npc.game_id))
            .filter_map(|npc| {
                let ways = npc.hit_bodies().filter_map(|(center, body, height)| {
                    let body = if npc.template.hit_cylinders.is_empty() {
                        UNKNOWN_BODY
                    } else {
                        body
                    };
                    let above = origin[2] - origin[2].clamp(center[2], center[2] + height);
                    let (dx, dy) = (center[0] - origin[0], center[1] - origin[1]);
                    let along = dx * dir[0] + dy * dir[1];
                    let side = (dx * dir[1] - dy * dir[0]).abs();
                    let reach = body + radius;
                    let to_edge = along - (body * body - side * side).max(0.0).sqrt();
                    (above.abs() <= PROJECTILE_HEIGHT_TOLERANCE
                        && side <= reach
                        && along >= -reach
                        && to_edge <= length + radius)
                        .then_some(to_edge.max(0.0))
                });
                Some((npc.game_id, ways.min_by(f32::total_cmp)?))
            })
            .collect();
        hits.sort_by(|(_, a), (_, b)| a.total_cmp(b));
        hits.truncate(max_targets);
        hits
    }

    /// Combat stats of an attackable NPC and the side the attacker stands on. `None` when the
    /// catalog has no authored defence for it.
    pub fn defender(
        &self,
        space: WorldSpace,
        npc_id: u64,
        attacker: [f32; 3],
    ) -> Option<(crate::damage::Defender, crate::damage::Direction)> {
        let npc = self.npcs.get(&npc_id)?;
        if npc.space != space || !npc.alive || npc.template.defence <= 0.0 {
            return None;
        }
        let defender = crate::damage::Defender::npc(
            npc.template.key.hunting_zone_id,
            npc.template.key.template_id,
            npc.template.level,
            npc.template.defence,
            npc.template.size,
            npc.template.elite,
        );
        Some((
            self.catalog.as_deref().map_or(defender, |catalog| {
                defender.with_stats(&npc.stat_sheet(Instant::now(), catalog))
            }),
            crate::damage::Direction::from_positions(npc.xyz, npc.heading, attacker),
        ))
    }

    /// Context of a living NPC needed by conditional passivities when an attack lands.
    pub fn attack_context(
        &self,
        space: WorldSpace,
        npc_id: u64,
        attacker: [f32; 3],
        attacker_char_id: i32,
    ) -> Option<NpcAttackContext> {
        let npc = self.npcs.get(&npc_id)?;
        let now = Instant::now();
        (npc.space == space && npc.alive).then(|| NpcAttackContext {
            direction: crate::damage::Direction::from_positions(npc.xyz, npc.heading, attacker),
            size: npc.template.size,
            species: npc.template.species,
            hp_ratio: npc.hp as f64 / npc.max_hp.max(1) as f64,
            enraged: npc.is_enraged(now),
            aggro_on_attacker: npc.aggro_target == Some(attacker_char_id),
            in_reaction: npc.in_reaction(now),
            airborne: npc.air_reaction.is_some_and(|air| air.is_airborne(now)),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NpcAttackContext {
    pub direction: crate::damage::Direction,
    pub size: tera_datacenter::NpcSize,
    pub species: i32,
    pub hp_ratio: f64,
    pub enraged: bool,
    pub aggro_on_attacker: bool,
    pub in_reaction: bool,
    pub airborne: bool,
}

/// What a player skill targeting looks for: its origin and facing, its area, how many
/// targets it takes and the target the client chose (locked when a lock-on accepted it,
/// exclusive when the skill strikes only that target).
pub struct TargetQuery<'a> {
    pub origin: [f32; 3],
    pub heading: i16,
    /// Authored areas of the targeting. Without any, `range` and `angle_deg` are a sector
    /// around the origin.
    pub areas: &'a [tera_datacenter::SkillArea],
    pub range: f32,
    pub angle_deg: f32,
    pub max_targets: usize,
    pub explicit_target: u64,
    pub explicit_locked: bool,
    pub explicit_only: bool,
}
