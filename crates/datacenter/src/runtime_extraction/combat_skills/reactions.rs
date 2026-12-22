// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::BodyReaction;

/// Reads which reaction each body plays for a motion (`BasicActionData`), and how long it lasts
/// and how far it carries the creature (`ReactionData`).
pub(super) fn read(
    doc: &Document,
    animations: &AnimationDistances,
) -> io::Result<Vec<BodyReaction>> {
    let mut reactions = HashMap::new();
    for sheet in sheets(doc, "ReactionData")? {
        let npc = fields(doc, Some(sheet))?.flag("isNpc");
        for reaction in doc.children(sheet)? {
            let id = fields(doc, Some(reaction))?.number("id");
            let action = first_child(doc, Some(reaction), "Action")?;
            let stages = read_stages(doc, action, 1.0, Some(animations))?;
            let Some(first) = stages.animations.first() else {
                continue;
            };
            // It falls with the first clip and lies there with the second; the rest gets it up.
            let front: u32 = first.iter().take(2).map(|clip| clip.duration_ms).sum();
            let duration = stages.durations_ms.iter().sum::<i32>().max(0) as u32;
            reactions.insert(
                (npc, id),
                BodyReaction {
                    npc,
                    reaction_id: id,
                    duration_ms: duration,
                    front_ms: front,
                    distance: stages.root_motion(),
                    ..Default::default()
                },
            );
        }
    }
    let mut bodies = BTreeMap::new();
    for sheet in sheets(doc, "BasicActionData")? {
        let npc = fields(doc, Some(sheet))?.flag("isNpc");
        for body in doc.children(sheet)? {
            let id = fields(doc, Some(body))?.number("id");
            let Some(motions) = first_child(doc, Some(body), "ReactionMotionList")? else {
                continue;
            };
            for motion in doc.children(motions)? {
                let attrs = fields(doc, Some(motion))?;
                // Staggers and knockdowns; stuns, throws and shoves run on other ways.
                let kind @ 1..=3 = attrs.number("id") else {
                    continue;
                };
                if let Some(&reaction) = reactions.get(&(npc, attrs.number("reaction"))) {
                    bodies.entry((npc, id, kind)).or_insert(BodyReaction {
                        body: id,
                        motion: kind as u8,
                        ..reaction
                    });
                }
            }
        }
    }
    Ok(bodies.into_values().collect())
}
