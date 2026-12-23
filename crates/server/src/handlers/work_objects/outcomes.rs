// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn select_outcome(outcomes: &[WorkOutcome], mut roll: f32) -> Option<&WorkOutcome> {
    let total = outcomes.iter().try_fold(0.0, |sum, outcome| {
        let weight = outcome.probability;
        (weight > 0.0 && weight <= 1.0).then_some(sum + weight)
    })?;
    if total > 1.00001 {
        return None;
    }
    outcomes.iter().find(|outcome| {
        roll -= outcome.probability;
        roll < 0.0
    })
}

pub(super) fn apply_outcome(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    template: &QuestWorkObject,
    position: QuestPosition,
) -> io::Result<Vec<Vec<u8>>> {
    if template.outcomes.is_empty() {
        return Ok(Vec::new());
    }
    let origin = [position.x, position.y, position.z];
    let space = visit.world_space();
    let mut registry = npcs.lock();
    let roll = getrandom::u32().map_or_else(
        |_| registry.unit_roll(),
        |bits| (bits >> 8) as f32 / 16_777_216.0,
    );
    let Some(outcome) = select_outcome(&template.outcomes, roll) else {
        return Ok(Vec::new());
    };
    let added = registry.spawn_work(
        space,
        catalog,
        (template.template_id, origin),
        visit.heading(),
        &outcome.spawns,
    );
    drop(registry);
    if added {
        visit.notify_work_peers(|_| Some(WorkEvent::RefreshNpcs));
    }
    let mut frames = Vec::new();
    for abnormality in &outcome.abnormalities {
        let radius = abnormality.radius;
        let Some(duration_ms) = catalog
            .abnormality_duration(abnormality.id)
            .filter(|_| radius.is_finite() && radius > 0.0)
        else {
            continue;
        };
        let id = abnormality.id;
        if visit.vitals().hp > 0 && dist_sq_2d(visit.location().1, origin) <= radius * radius {
            frames.extend(visit.apply_abnormality(id, duration_ms)?);
        }
        visit.notify_work_peers(|peer| {
            (peer.hp > 0 && dist_sq_2d([peer.x, peer.y, peer.z], origin) <= radius * radius)
                .then_some(WorkEvent::Abnormality {
                    origin,
                    radius,
                    id,
                    duration_ms,
                    links: Vec::new(),
                    strength: 1.0,
                    from: None,
                })
        });
    }
    Ok(frames)
}
