// SPDX-License-Identifier: AGPL-3.0-only
//! Whom an area of a monster skill strikes among the creatures it reaches (`TargetCondition`):
//! named NPCs, or carriers of an abnormality. It decides about the whole hit: damage, fixed
//! changes of HP, abnormalities and reactions.

use crate::game::reactions::ReactionKind;
use tera_assets::TargetCondition;
use tera_datacenter::{QuestNpc, RuntimeCatalog};

/// What a condition can ask of a creature.
pub struct Subject<'a> {
    /// `None` for a player.
    pub npc: Option<QuestNpc>,
    /// HP over maximum HP.
    pub health: f32,
    /// Its running abnormalities.
    pub running: Vec<u32>,
    pub staggered: bool,
    pub catalog: Option<&'a RuntimeCatalog>,
}

impl<'a> Subject<'a> {
    pub fn player(player: &crate::online::Player, catalog: Option<&'a RuntimeCatalog>) -> Self {
        let now = tokio::time::Instant::now();
        Self {
            npc: None,
            health: player.hp as f32 / player.max_hp.max(1) as f32,
            running: player
                .abnormalities
                .iter()
                .filter(|&(_, &until)| until > now)
                .map(|(&id, _)| id)
                .collect(),
            staggered: player
                .reacting(tokio::time::Instant::now())
                .is_some_and(|reaction| reaction.kind() == ReactionKind::Stagger),
            catalog,
        }
    }

    /// Whether the area takes the creature as a target.
    pub fn is_taken(&self, condition: &TargetCondition) -> bool {
        self.is_named(condition, false)
            && !self.carries(&condition.not_kinds, &condition.not_ids)
            && (!condition.early || self.carries_wanted(condition))
    }

    /// Whether the area does anything to a creature it has taken.
    pub fn is_struck(&self, condition: &TargetCondition) -> bool {
        self.is_named(condition, true)
            && self.carries_wanted(condition)
            && (self.staggered || !condition.staggered)
    }

    fn carries_wanted(&self, condition: &TargetCondition) -> bool {
        (condition.kinds.is_empty() && condition.ids.is_empty())
            || self.carries(&condition.kinds, &condition.ids)
    }

    fn carries(&self, kinds: &[i32], ids: &[u32]) -> bool {
        self.running.iter().any(|&id| {
            let kind = || {
                self.catalog
                    .map_or(0, |catalog| catalog.abnormality_stats(id).kind)
            };
            ids.contains(&id) || (!kinds.is_empty() && kinds.contains(&kind()))
        })
    }

    fn is_named(&self, condition: &TargetCondition, with_health: bool) -> bool {
        let is = |wanted: &tera_assets::NamedTarget| {
            let (least, most) = wanted.health;
            let zone = self.npc.map(|npc| u32::from(npc.hunting_zone_id));
            let template = self.npc.map(|npc| npc.template_id);
            (wanted.zone.is_none() || wanted.zone == zone)
                && (wanted.template.is_none() || wanted.template == template)
                && (!with_health || (least..=most).contains(&self.health))
        };
        condition.targets.is_empty() || condition.targets.iter().any(is)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_assets::NamedTarget;

    fn subject(npc: Option<(u16, u32)>, running: &[u32]) -> Subject<'static> {
        Subject {
            npc: npc.map(|(hunting_zone_id, template_id)| QuestNpc {
                hunting_zone_id,
                template_id,
            }),
            health: 0.5,
            running: running.to_vec(),
            staggered: false,
            catalog: None,
        }
    }

    #[test]
    fn a_named_npc_is_no_player_and_no_other_npc() {
        let named = |zone, template, health| TargetCondition {
            targets: vec![NamedTarget {
                zone,
                template,
                health,
            }],
            ..Default::default()
        };
        let helper = named(Some(467), Some(46_756), (0.0, 1.0));
        assert!(subject(Some((467, 46_756)), &[]).is_struck(&helper));
        assert!(!subject(Some((467, 46_755)), &[]).is_taken(&helper));
        assert!(!subject(None, &[]).is_taken(&helper));
        // Without a name it means everybody with that much HP, who is taken all the same.
        let healthy = named(None, None, (0.7, 1.0));
        let player = subject(None, &[]);
        assert!(player.is_taken(&healthy) && !player.is_struck(&healthy));
    }

    #[test]
    fn carriers_are_struck_and_the_excluded_not_even_taken() {
        let wanted = |early| TargetCondition {
            ids: vec![7],
            not_ids: vec![9],
            early,
            ..Default::default()
        };
        let (bare, carrier) = (subject(None, &[]), subject(None, &[7]));
        assert!(carrier.is_taken(&wanted(true)) && carrier.is_struck(&wanted(true)));
        assert!(bare.is_taken(&wanted(false)) && !bare.is_struck(&wanted(false)));
        assert!(!bare.is_taken(&wanted(true)));
        assert!(!subject(None, &[7, 9]).is_taken(&wanted(false)));
        let staggered = TargetCondition {
            staggered: true,
            ..Default::default()
        };
        assert!(!bare.is_struck(&staggered));
    }
}
