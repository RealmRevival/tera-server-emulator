// SPDX-License-Identifier: AGPL-3.0-only
//! What the client data leaves out about the projectiles of NPC skills.

use super::landing::npc_skills;
use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// How a projectile of an NPC skill behaves.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NpcProjectileRule {
    /// It follows its target; one that lies still is put where the target stands.
    pub homing: bool,
    /// It lies still although it has a speed.
    pub stays: bool,
    /// It ends with its first hit.
    pub vanishes: bool,
    /// Walls do not shelter from it.
    pub sees_through: bool,
    /// Nothing tells how it moves and ends: it is left out.
    pub unknown: bool,
}

#[derive(Default)]
struct Rules {
    projectiles: HashMap<(u16, u32, u32), NpcProjectileRule>,
    everyone: std::collections::HashSet<(u16, u32, u32)>,
}

/// `combat/npc/projectiles.tsv`.
fn rules() -> &'static Rules {
    static TABLE: OnceLock<Rules> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut found = Rules::default();
        for row in rows(crate::tables::NPC_PROJECTILES) {
            let skills = npc_skills(&row, 1);
            if row.text(0) == "everyone" {
                found.everyone.extend(skills);
                continue;
            }
            for skill in skills {
                let rule = found.projectiles.entry(skill).or_default();
                let flag = match row.text(0) {
                    "homing" => &mut rule.homing,
                    "stays" => &mut rule.stays,
                    "vanishes" => &mut rule.vanishes,
                    "sees_through" => &mut rule.sees_through,
                    "unknown" => &mut rule.unknown,
                    kind => panic!("{}:{}: invalid kind {kind}", row.name, row.line),
                };
                *flag = true;
            }
        }
        found
    })
}

/// The rule for the projectile `skill` (zone, template, skill).
pub fn npc_projectile_rule(skill: (u16, u32, u32)) -> NpcProjectileRule {
    rules().projectiles.get(&skill).copied().unwrap_or_default()
}

/// Whether `skill` (zone, template, skill) sends its projectiles at every player in its range
/// instead of only at the target.
pub fn npc_skill_aims_at_everyone(skill: (u16, u32, u32)) -> bool {
    rules().everyone.contains(&skill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_projectile_has_every_kind_that_names_it() {
        let rule = npc_projectile_rule((5, 7020, 1307));
        assert!(rule.homing && rule.vanishes && !rule.unknown);
        assert!(npc_projectile_rule((19, 7101, 1117)).stays);
        assert!(npc_projectile_rule((3040, 1000, 1155)).unknown);
        assert_eq!(npc_projectile_rule((1, 1, 1)), Default::default());
        assert!(npc_skill_aims_at_everyone((13, 7008, 1302)));
        assert!(!npc_skill_aims_at_everyone((5, 7020, 1307)));
    }

    #[test]
    fn the_absorption_of_the_gossamer_regent_comes_once() {
        for boss in [3101, 3201] {
            let rule = crate::npc_hp_rule((boss, 2000, 1226), (0, 0));
            assert!(rule.once && rule.split && !rule.unknown);
        }
        let split = crate::npc_hp_rule((3033, 2000, 1226), (0, 0));
        assert!(split.split && !split.once);
        assert!(crate::npc_hp_rule((3107, 1000, 1371), (0, 0)).unknown);
    }
}
