// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles a skill puts down (`ProjectileSkill` without flying speed): traps, a rain of
//! arrows, smoke and late blasts. They stay where they are put, run their own targetings and
//! outlive the action that made them.

use super::support::{Center, Reached, Spot};
use super::*;
use crate::game::npcs::TargetQuery;

/// A projectile waiting for its targeting time.
pub(super) struct Placement {
    skill_id: u32,
    at: tokio::time::Instant,
    /// How far ahead of the caster it goes, or its fixed place and facing.
    place: Place,
    /// The action that must still run at the given time, or it is never put down.
    action: Option<(u32, tokio::time::Instant)>,
    flight: Option<Course>,
    /// The use of the skill it comes from.
    cast: Option<u32>,
}

/// How a projectile that strikes at its own times flies: straight ahead for `range`. Then it
/// stays where it is until its time is over.
#[derive(Clone, Copy)]
struct Course {
    speed: f32,
    range: f32,
}

#[derive(Clone, Copy)]
pub(super) enum Place {
    Ahead(f32),
    Fixed([f32; 3], i16),
    /// Where this enemy stands then, or the nearest one around the place.
    Chase(Option<u64>, [f32; 3]),
}

impl Placement {
    pub(super) fn new(
        skill_id: u32,
        at: tokio::time::Instant,
        place: Place,
        action: Option<(u32, tokio::time::Instant)>,
    ) -> Self {
        Self {
            skill_id,
            at,
            place,
            action,
            flight: None,
            cast: None,
        }
    }

    pub(super) fn of_cast(self, cast: impl Into<Option<u32>>) -> Self {
        Self {
            cast: cast.into(),
            ..self
        }
    }

    #[cfg(test)]
    pub(super) fn fixed(&self) -> Option<[f32; 3]> {
        match self.place {
            Place::Fixed(xyz, _) => Some(xyz),
            _ => None,
        }
    }

    pub(super) fn flying(mut self, speed: f32, range: f32) -> Self {
        self.flight = Some(Course { speed, range });
        self
    }
}

/// A projectile lying in the world.
pub(super) struct Placed {
    id: u64,
    skill_id: u32,
    /// Where it lies, or where it started to fly at `since`.
    xyz: [f32; 3],
    heading: i16,
    flight: Option<Course>,
    since: tokio::time::Instant,
    /// Its remaining targetings, by time.
    beats: VecDeque<(tokio::time::Instant, Beat)>,
    ends_at: tokio::time::Instant,
    cast: Option<u32>,
    /// Whom its friendly areas have reached.
    reached: Reached,
    /// The monsters its chain holds, which it pulls to itself.
    chained: Vec<u64>,
}

impl Placed {
    pub(super) fn is(&self, id: u64) -> bool {
        self.id == id
    }

    fn place_at(&self, now: tokio::time::Instant) -> [f32; 3] {
        self.flight.map_or(self.xyz, |course| {
            let time = now.saturating_duration_since(self.since).as_secs_f32();
            ahead(
                self.xyz,
                self.heading,
                (course.speed * time).min(course.range),
            )
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Beat {
    /// Index into the skill's impacts.
    Strike(usize),
    /// Index into the skill's friendly areas.
    Support(usize),
    /// Index into the skill's ally abnormalities: those for its owner alone.
    Gift(usize),
    /// It pulls whom it struck.
    Pull,
}

/// When a targeting that starts at `delay` strikes: once, or at each interval until the next
/// targeting begins, its own end or the end of the projectile.
pub(super) fn times(
    delay: i32,
    interval: i32,
    until: i32,
    next: Option<i32>,
    life: i32,
) -> Vec<i32> {
    if interval <= 0 {
        return if delay <= life {
            vec![delay]
        } else {
            Vec::new()
        };
    }
    std::iter::successors(Some(delay), |time| time.checked_add(interval))
        .take_while(|&time| {
            time < life && next.is_none_or(|next| time < next) && (until <= 0 || time <= until)
        })
        .collect()
}

fn timeline(skill: &tera_datacenter::PlayerSkill) -> Vec<(i32, Beat)> {
    let life = skill.life_ms.unwrap_or(0) as i32;
    let strikes = || {
        skill
            .impacts
            .iter()
            .enumerate()
            .filter(|(_, impact)| !impact.second_hit && !impact.super_armor_reflect)
    };
    let mut beats = Vec::new();
    for (index, impact) in strikes() {
        let next = strikes()
            .map(|(_, other)| other.delay_ms)
            .filter(|&delay| delay > impact.delay_ms)
            .min();
        beats.extend(
            times(
                impact.delay_ms,
                impact.interval_ms,
                impact.until_ms,
                next,
                life,
            )
            .into_iter()
            .map(|time| (time, Beat::Strike(index))),
        );
    }
    for (index, area) in skill.friendly.iter().enumerate() {
        if area.after_hit.is_some() {
            continue;
        }
        let next = skill
            .friendly
            .iter()
            .map(|other| other.delay_ms)
            .filter(|&delay| delay > area.delay_ms)
            .min();
        let pause = support::pause_ms(area);
        beats.extend(
            times(area.delay_ms, pause, area.until_ms, next, life)
                .into_iter()
                .map(|time| (time, Beat::Support(index))),
        );
    }
    for (index, gift) in skill.ally_abnormalities.iter().enumerate() {
        // Friendly areas have those for allies.
        if skill
            .friendly
            .iter()
            .any(|area| area.abnormalities.contains(&gift.abnormality_id))
        {
            continue;
        }
        let interval = if gift.interval_ms > 0 {
            gift.interval_ms.max(support::GIFT_PERIOD_MS)
        } else {
            0
        };
        beats.extend(
            times(gift.delay_ms, interval, gift.until_ms, None, life)
                .into_iter()
                .map(|time| (time, Beat::Gift(index))),
        );
    }
    if let Some(capture) = tera_assets::capture(skill.template_id, skill.skill_id) {
        beats.push((capture.pull_ms, Beat::Pull));
    }
    beats.sort_by_key(|&(time, _)| time);
    beats
}

impl CombatState {
    /// The next moment a projectile on the ground, or one still to be put there, acts.
    pub(super) fn placed_deadline(&self) -> Option<tokio::time::Instant> {
        let waiting = self.placements.iter().map(|placement| {
            placement
                .action
                .map_or(placement.at, |(_, until)| until.min(placement.at))
        });
        let lying = self.placed.iter().map(|placed| {
            placed
                .beats
                .front()
                .map_or(placed.ends_at, |&(due, _)| due.min(placed.ends_at))
        });
        waiting.chain(lying).min()
    }

    /// Forgets every projectile; returns the frames that remove the visible ones.
    pub(super) fn clear_placed(&mut self) -> Vec<Vec<u8>> {
        self.placements.clear();
        self.struck_by.clear();
        self.placed
            .drain(..)
            .filter_map(|placed| despawn(placed.id, false, false).ok())
            .collect()
    }
}

fn despawn(id: u64, hit: bool, followed: bool) -> io::Result<Vec<u8>> {
    S_DESPAWN_PROJECTILE {
        Id: id,
        Hit: hit,
        Followed: followed,
    }
    .encode()
}

/// Puts the projectile `skill_id` down; its targetings count from `at`.
fn put_down(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    skill_id: u32,
    (xyz, heading): ([f32; 3], i16),
    (flight, cast): (Option<Course>, Option<u32>),
    at: tokio::time::Instant,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let template_id = visit.template_id();
    let Some(skill) = catalog.combat.player_skill(template_id, skill_id) else {
        return Ok(());
    };
    let Some(life_ms) = skill.life_ms else {
        return Ok(());
    };
    let id = next_projectile_id();
    let range = flight.map_or(0.0, |course| course.range);
    let dest = ahead(xyz, heading, range);
    let frame = S_SPAWN_PROJECTILE {
        Id: id,
        HuntingZone: 0,
        SkillId: encode_action_skill_id(skill_id),
        X: xyz[0],
        Y: xyz[1],
        Z: xyz[2],
        DestX: dest[0],
        DestY: dest[1],
        DestZ: dest[2],
        Moving: flight.is_some(),
        Speed: flight.map_or(0.0, |course| course.speed),
        Owner: visit.game_id(),
        TemplateId: template_id as i32,
        VelocityType: 0,
        Acceleration: 0.0,
        Heading: heading,
        ProjectileSpeed: 1.0,
        FlyingDistance: range,
        EffectScale: 1.0,
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    frames.push(frame);
    let after = |ms: i32| at + Duration::from_millis(ms.max(0) as u64);
    // What it puts down itself follows on its own clock.
    visit
        .combat
        .placements
        .extend(
            skill
                .placements
                .iter()
                .filter(|child| !child.at_end)
                .map(|child| {
                    Placement::new(
                        child.skill_id,
                        after(child.delay_ms),
                        Place::Fixed(ahead(xyz, heading, child.distance), heading),
                        None,
                    )
                    .of_cast(cast)
                }),
        );
    visit.combat.placed.push(Placed {
        id,
        skill_id,
        xyz,
        heading,
        flight,
        since: at,
        beats: timeline(skill)
            .into_iter()
            .map(|(time, beat)| (after(time), beat))
            .collect(),
        ends_at: after(life_ms as i32),
        cast,
        reached: Reached::new(),
        chained: Vec::new(),
    });
    Ok(())
}

pub(super) fn ahead(xyz: [f32; 3], heading: i16, distance: f32) -> [f32; 3] {
    let angle = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
    [
        xyz[0] + angle.cos() * distance,
        xyz[1] + angle.sin() * distance,
        xyz[2],
    ]
}

/// A place `distance` ahead of the caster, on the ground and short of walls.
fn ahead_on_ground(npcs: &WorldNpcs, visit: &Visit, distance: f32) -> ([f32; 3], i16) {
    let (zone, xyz) = visit.location();
    let heading = visit.heading();
    if distance == 0.0 {
        return (xyz, heading);
    }
    let clear = npcs.lock().stop_at_obstacles(
        visit.world_space(),
        None,
        crate::game::npcs::PLAYER_BODY,
        xyz,
        ahead(xyz, heading, distance),
    );
    let end = crate::game::terrain::walk_reachable(zone, xyz, clear, false).end;
    (end, heading)
}

/// Puts down what is due and runs the targetings of the projectiles on the ground.
pub(super) async fn tick(
    db: &Database,
    catalog: &Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if visit.combat.placed_deadline().is_none_or(|due| due > now) {
        return Ok(frames);
    }
    let running = visit
        .combat
        .active_skill
        .as_ref()
        .map(|active| active.action_id);
    let mut due = Vec::new();
    visit.combat.placements.retain_mut(|placement| {
        if let Some((action, until)) = placement.action {
            if running != Some(action) {
                return false;
            }
            if until <= now {
                placement.action = None;
            }
        }
        if placement.at > now {
            return true;
        }
        due.push((
            placement.skill_id,
            placement.at,
            placement.place,
            (placement.flight, placement.cast),
        ));
        false
    });
    for (skill_id, at, place, flight) in due {
        let place = match place {
            Place::Ahead(distance) => {
                follow(visit, at);
                ahead_on_ground(npcs, visit, distance)
            }
            Place::Fixed(xyz, heading) => (xyz, heading),
            Place::Chase(target, from) => {
                let Some(place) = runemarks::chased(npcs, visit, target, from) else {
                    continue;
                };
                place
            }
        };
        put_down(catalog, visit, skill_id, place, flight, at, &mut frames)?;
    }

    let mut kept = Vec::new();
    for mut placed in std::mem::take(&mut visit.combat.placed) {
        let Some(skill) = catalog
            .combat
            .player_skill(visit.template_id(), placed.skill_id)
        else {
            continue;
        };
        let vanishes = tera_assets::projectile_vanishes(visit.template_id(), placed.skill_id);
        let (mut hit, mut spent) = (false, false);
        while let Some((due, beat)) = placed.beats.pop_front_if(|(due, _)| *due <= now) {
            let there = placed.place_at(due);
            match beat {
                // What still flies when its owner dies strikes nobody, like other projectiles.
                // Whether traps on the ground go on is unknown; they do.
                Beat::Strike(_) if placed.flight.is_some() && visit.vitals().hp <= 0 => {}
                // What somebody in the air has left on the ground does nothing.
                Beat::Strike(_) | Beat::Gift(_) if visit.airborne() => {}
                Beat::Strike(index) => {
                    if strike(
                        db,
                        catalog,
                        npcs,
                        visit,
                        (&placed, there, skill, index),
                        &mut frames,
                    )
                    .await?
                    {
                        chain(npcs, visit, &mut placed, &mut frames)?;
                        hit = true;
                        // One that strikes whom it meets goes off once.
                        spent = vanishes || skill.collides;
                    }
                }
                Beat::Pull => pull(npcs, visit, &placed, &mut frames)?,
                Beat::Support(index) => {
                    if visit.vitals().hp > 0 && !visit.airborne() {
                        let once = skill.friendly[index].targeting_id > 0;
                        let center = Center {
                            xyz: there,
                            heading: placed.heading,
                        };
                        support::support(
                            npcs,
                            visit,
                            (skill, index, None),
                            Spot::At(center),
                            once.then_some(&mut placed.reached),
                            &mut frames,
                        )?;
                    }
                }
                Beat::Gift(index) => {
                    let gift = skill.ally_abnormalities[index];
                    let away = dist_sq(visit.location().1, there).sqrt();
                    if visit.vitals().hp > 0 && (gift.min_radius..=gift.radius).contains(&away) {
                        let id = gift.abnormality_id;
                        frames.extend(visit.receive_from_skill(id, &skill.categories)?);
                    }
                }
            }
            if spent {
                break;
            }
        }
        if !spent && placed.ends_at > now {
            kept.push(placed);
            continue;
        }
        let at = if spent { now } else { placed.ends_at };
        let there = placed.place_at(at);
        let followers: Vec<_> = skill
            .placements
            .iter()
            .filter(|child| child.at_end)
            .map(|child| {
                Placement::new(
                    child.skill_id,
                    at,
                    Place::Fixed(ahead(there, placed.heading, child.distance), placed.heading),
                    None,
                )
                .of_cast(placed.cast)
            })
            .chain(
                skill
                    .launches
                    .iter()
                    .filter(|next| next.at_end)
                    .map(|next| {
                        let start = ahead(there, placed.heading, next.distance);
                        let facing = crate::game::hit_area::facing(placed.heading);
                        let way = [facing.cos(), facing.sin()];
                        let range = clear_range(visit, next, start, way);
                        let start = Place::Fixed(start, placed.heading);
                        Placement::new(next.skill_id, at, start, None)
                            .of_cast(placed.cast)
                            .flying(next.speed, range)
                    }),
            )
            .collect();
        let frame = despawn(placed.id, hit, !followers.is_empty())?;
        visit.combat.placements.extend(followers);
        visit.broadcast_space_except(&frame);
        frames.push(frame);
    }
    kept.append(&mut visit.combat.placed);
    visit.combat.placed = kept;
    Ok(frames)
}

/// Lays the chain of a projectile that pulls (`captures.tsv`) around the monsters it has just
/// struck. Duelists are left out: what the packet tells of a pulled player is unknown.
fn chain(
    npcs: &WorldNpcs,
    visit: &Visit,
    placed: &mut Placed,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    if tera_assets::capture(visit.template_id(), placed.skill_id).is_none() {
        return Ok(());
    }
    let struck = visit.combat.struck_by.iter();
    let own = struck.filter(|&&(by, ..)| by == placed.id);
    for target in own.map(|&(.., target)| target).collect::<Vec<_>>() {
        if placed.chained.contains(&target) {
            continue;
        }
        let Some(movable) = npcs.lock().can_be_dragged(visit.world_space(), target) else {
            continue;
        };
        placed.chained.push(target);
        let frame = S_READY_PULL {
            Projectile: placed.id,
            Target: target,
            Movable: movable,
            Captures: true,
        }
        .encode()?;
        visit.broadcast_npc_viewers(target, &frame);
        frames.push(frame);
    }
    Ok(())
}

/// The chain of a projectile pulls whom it holds to a place just ahead of it.
fn pull(
    npcs: &WorldNpcs,
    visit: &Visit,
    placed: &Placed,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let Some(capture) = tera_assets::capture(visit.template_id(), placed.skill_id) else {
        return Ok(());
    };
    let to = ahead(placed.xyz, placed.heading, capture.ahead);
    for &target in &placed.chained {
        let dragged = npcs.lock().drag(visit.world_space(), target, to);
        let Some(dragged) = dragged else {
            continue;
        };
        let [x, y, z] = dragged.at;
        let frame = S_INSTANT_PULL {
            Projectile: placed.id,
            Target: target,
            X: x,
            Y: y,
            Z: z,
            Heading: dragged.heading,
            Moved: dragged.moved,
            Captures: true,
            ..Default::default()
        }
        .encode()?;
        visit.broadcast_npc_viewers(target, &frame);
        frames.push(frame);
    }
    Ok(())
}

/// Where the enemies stand that an area laid out at `at` touches, and their facing.
pub(super) fn touched(
    npcs: &WorldNpcs,
    visit: &Visit,
    reach: &Reach,
    (xyz, heading): ([f32; 3], i16),
) -> Vec<([f32; 3], i16)> {
    let mut touched: Vec<([f32; 3], i16)> = {
        let space = visit.world_space();
        let registry = npcs.lock();
        registry
            .find_targets(
                space,
                &visit.visible_npcs,
                TargetQuery {
                    origin: xyz,
                    heading,
                    areas: &reach.areas,
                    range: reach.range,
                    angle_deg: reach.angle,
                    max_targets: reach.max_targets,
                    explicit_target: 0,
                    explicit_locked: false,
                    explicit_only: false,
                },
            )
            .into_iter()
            .filter_map(|id| registry.npc_body(space, id))
            .map(|(at, facing, _)| (at, facing))
            .collect()
    };
    let rivals = rivals::in_reach(visit, reach, xyz, heading).into_iter();
    touched.extend(rivals.map(|(_, at, facing)| (at, facing)));
    touched
}

/// One targeting of a projectile; `true` when it touched an enemy. The `second_hit`s follow
/// around each touched enemy.
async fn strike(
    db: &Database,
    catalog: &Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    (placed, there, skill, index): (&Placed, [f32; 3], &tera_datacenter::PlayerSkill, usize),
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<bool> {
    let first = &skill.impacts[index];
    let reached = catalog.passive_skill_reach(&visit.active_passivity_ids(), &skill.categories);
    let reach = Reach::authored(&first.areas, reached);
    let touched = touched(npcs, visit, &reach, (there, placed.heading));
    // A blast that a shot has set off (Arcane Barrage) goes off where it is, whoever is near.
    let blast = skill.collides.then_some((there, placed.heading));
    if touched.is_empty() && blast.is_none() {
        return Ok(false);
    }
    let seconds: Vec<_> = skill
        .impacts
        .iter()
        .enumerate()
        .filter(|(_, impact)| impact.second_hit && impact.targeting_id == first.targeting_id)
        .collect();
    let mut hits = Vec::new();
    // A trigger without power only sets off its second hits.
    if first.power > 0.0 || seconds.is_empty() {
        hits.push((index, first, there, placed.heading));
    }
    let around = if blast.is_some() {
        blast.into_iter().collect()
    } else {
        touched
    };
    for &(at, facing) in &around {
        hits.extend(
            seconds
                .iter()
                .map(|&(place, impact)| (place, impact, at, facing)),
        );
    }
    for (place, impact, xyz, heading) in hits {
        let mut spec = HitSpec::new(
            Some(skill),
            impact.power,
            impact.damage_multiplier,
            impact.delay_ms.max(0) as u32,
        )
        .with_targeting(impact.targeting_index.map_or(place, |index| index as usize));
        spec.targeting_id = impact.targeting_id;
        spec.second_hit = impact.second_hit;
        spec.reaction = impact.areas.iter().find_map(|area| area.reaction);
        frames.extend(
            resolve_skill_hits(
                db.clone(),
                catalog.clone(),
                npcs.clone(),
                visit,
                Strike {
                    action_id: None,
                    cast: placed.cast,
                    projectile: Some(placed.id),
                    skill_id: encode_action_skill_id(placed.skill_id),
                    xyz,
                    heading,
                    reach: Reach::authored(&impact.areas, reached),
                    spec,
                    target: 0,
                    at: tokio::time::Instant::now(),
                },
                None,
            )
            .await?,
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_run_until_the_next_targeting_their_end_or_the_projectile_s() {
        // A trap arms after 1 s and looks for a target until it is gone.
        assert_eq!(times(1_000, 350, 0, None, 2_000), [1_000, 1_350, 1_700]);
        // Arrow Fall strikes seven times.
        assert_eq!(times(0, 500, 3_000, None, 3_500).len(), 7);
        assert_eq!(times(0, 400, 11_500, Some(1_000), 12_000), [0, 400, 800]);
        assert_eq!(times(2_200, 0, 0, None, 2_200), [2_200]);
        assert!(times(300, 0, 0, None, 0).is_empty());
    }
}
