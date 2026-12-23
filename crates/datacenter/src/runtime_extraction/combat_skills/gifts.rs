// SPDX-License-Identifier: AGPL-3.0-only
//! What NPC skills give to their caster and its side, or take off them.

use super::{impacts::shape, *};
use crate::combat::{GivenAbnormality, NpcGift, OwnSide};

/// Whom an area for `kind` means, and whether only the caster's party.
fn receivers(kind: &str) -> Option<(OwnSide, bool)> {
    let party = kind.to_ascii_lowercase().starts_with("party");
    let side = OwnSide::among_all(kind).or_else(|| OwnSide::parse(kind))?;
    // No NPC skill of the client data gives a raid anything.
    (!kind.to_ascii_lowercase().starts_with("raid")).then_some((side, party))
}

/// The areas of an NPC skill that give abnormalities to its own side (`me`, `ally`, `party`) or
/// to everyone (`all`), in their order.
pub(super) fn npc_gifts(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    (zone, template_id, skill_id): (u16, u32, u32),
) -> io::Result<Vec<NpcGift>> {
    let mut gifts = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(gifts);
    };
    let mut listed = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let index = listed;
        listed += 1;
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let timing = fields(doc, Some(targeting))?;
        let delay_ms = round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000) as u32;
        let (interval_ms, until_ms) = repetition(&timing, rate);
        let mut place = 0;
        let first = gifts.len();
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let here = (index, place);
            place += 1;
            let attrs = fields(doc, Some(area))?;
            let Some((side, party)) = receivers(attrs.text("type")) else {
                continue;
            };
            let radius = finite(attrs.float("maxRadius", 0.0), 0.0).max(0.0);
            let area_shape = SkillArea {
                exact: attrs.authored_flag("ignoreAdjustment"),
                place: Some(here),
                ..shape(&attrs, radius)
            };
            if side != OwnSide::Caster && (!valid_radius(radius) || area_shape.angle == 0.0) {
                continue;
            }
            let mut abnormalities = Vec::new();
            if let Some(effect) = first_child(doc, Some(area), "Effect")? {
                for node in doc.children(effect)? {
                    if doc.name(node)? != "AbnormalityOnCommon" {
                        continue;
                    }
                    let abnormality_id = fields(doc, Some(node))?.number("id");
                    if abnormality_id != 0 {
                        let landing = tera_assets::npc_abnormality_landing(
                            zone,
                            template_id,
                            skill_id,
                            abnormality_id,
                        );
                        abnormalities.push(GivenAbnormality {
                            abnormality_id,
                            landing: landing.into(),
                        });
                    }
                }
            }
            let events = tera_assets::npc_skill_events((zone, template_id, skill_id), here);
            gifts.push(NpcGift {
                delay_ms,
                interval_ms: interval_ms as u32,
                until_ms: until_ms as u32,
                targeting_id: timing.integer("id", 0).max(0) as u32,
                side,
                party,
                area: area_shape,
                abnormalities,
                events: events.iter().map(|it| (it.zone, it.group)).collect(),
            });
        }
        // Nothing depends on what an empty area takes after the last one that does something.
        let removes = |gift: &NpcGift| {
            let skill = (zone, template_id, skill_id);
            let removals = |place| tera_assets::npc_skill_removals(skill, place);
            gift.area.place.is_some_and(|at| !removals(at).is_empty())
        };
        let last = gifts[first..].iter().rposition(|gift| {
            !gift.abnormalities.is_empty() || !gift.events.is_empty() || removes(gift)
        });
        gifts.truncate(first + last.map_or(0, |last| last + 1));
    }
    Ok(gifts)
}
