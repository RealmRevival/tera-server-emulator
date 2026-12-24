// SPDX-License-Identifier: AGPL-3.0-only
//! What worn gear is worth and grants.
//!
//! Enchanting raises each stat of an item by its own authored rate. The gains of the steps add
//! up and never compound, a rate authored for one step replaces the ordinary rate at that step,
//! and a stat without a rate does not grow.
//!
//! Passivities come from the crystals in the items, the items themselves, their enchant effects
//! and equipment sets. Every source adds: an enchant effect stays when the next step is reached,
//! a set keeps the effects of its smaller piece counts, and the same passivity counts once per
//! item granting it. Kinds that work only once are sorted out later, together with those of
//! skills and glyphs ([`RuntimeCatalog::first_of_each_kind`]).

use super::*;
use crate::EquipmentCombatStats;

/// All that decides what one worn item is worth and grants.
#[derive(Clone, Debug, Default)]
pub struct WornItem {
    pub template: u32,
    pub enchant: u32,
    /// Templates of the crystals in its sockets, in their order.
    pub crystals: Vec<u32>,
    /// What it drew when it was made, of the set that works; empty for items that draw nothing
    /// and for those made before options existed.
    pub options: Vec<i32>,
    /// Lines it took from other gear.
    pub merged: Vec<i32>,
    /// Passivities of the etching on it.
    pub etching: Vec<i32>,
}

/// Enchant data an item links to (`EquipmentEnchantData`).
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EnchantProfile {
    pub(crate) id: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) rates: Vec<StatRate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) effects: Vec<EnchantEffect>,
}

/// A stat of an item that enchanting raises (`BasicStat@kind`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) enum GearStat {
    Attack,
    Defence,
    Impact,
    Balance,
    PhysicalAttack,
    MagicalAttack,
    PhysicalDefence,
    MagicalDefence,
}

/// How much a stat gains per enchant step: at every step, or at `step` only.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct StatRate {
    pub(crate) stat: GearStat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<u32>,
    pub(crate) rate: f32,
}

impl EnchantProfile {
    /// Multiplier of `stat` at an enchant level.
    fn factor(&self, stat: GearStat, enchant: u32) -> f32 {
        let rate = |step| {
            self.rates
                .iter()
                .find(|rate| rate.stat == stat && rate.step == step)
                .map(|rate| rate.rate)
        };
        let ordinary = rate(None).unwrap_or(1.0);
        (1..=enchant).fold(1.0, |factor, step| {
            factor + (rate(Some(step)).unwrap_or(ordinary).max(1.0) - 1.0)
        })
    }
}

/// A passivity an item has from enchant level `step` on.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EnchantEffect {
    pub(crate) step: u32,
    /// The same for every copy of the item, or 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) passivity_id: i32,
    /// The pool each copy draws its own from, or 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) pool: i32,
}

/// What an option or an enchant effect is drawn from (`EquipmentEnchantData` `Category`). A
/// passivity that is listed several times is that much likelier.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PassivityPool {
    pub(crate) id: i32,
    pub(crate) passivities: Vec<i32>,
    /// Players cannot choose from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unchangeable: bool,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

/// An equipment set (`EquipmentSetData`): what wearing enough of its items grants.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EquipmentSet {
    pub(crate) id: i32,
    pub(crate) effects: Vec<SetEffect>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct SetEffect {
    pub(crate) pieces: usize,
    pub(crate) passivities: Vec<i32>,
}

impl RuntimeCatalog {
    fn enchant_effects(&self, template: u32) -> &[EnchantEffect] {
        self.items
            .enchant_profile(template)
            .and_then(|id| self.enchant_profiles.get(&id))
            .map_or(&[], |profile| &profile.effects)
    }

    /// Draws both option sets of a new item `template`: its options, then its enchant effects,
    /// with the fixed ones in their places. `draw` returns an index below its argument. `None`
    /// for items that draw nothing.
    ///
    /// A pool that lists a passivity several times draws it that much more often. Within the
    /// options, and within the enchant effects, no passivity comes twice.
    pub fn roll_options(
        &self,
        template: u32,
        mut draw: impl FnMut(usize) -> usize,
    ) -> Option<[Vec<i32>; 2]> {
        if !self.draws_options(template) {
            return None;
        }
        let effects = self.enchant_effects(template);
        let mut set = || {
            let mut lines = self.draw_options(template, &[], &mut draw);
            let options = lines.len();
            for effect in effects {
                lines.push(if effect.pool == 0 {
                    effect.passivity_id
                } else {
                    self.pick(effect.pool, &lines[options..], &mut draw)
                });
            }
            lines
        };
        Some([set(), set()])
    }

    /// Draws the options of item `template`, without its enchant effects. The `kept` ones, by
    /// their places, stay and are not drawn a second time.
    pub fn draw_options(
        &self,
        template: u32,
        kept: &[(usize, i32)],
        mut draw: impl FnMut(usize) -> usize,
    ) -> Vec<i32> {
        let pools = self.items.option_pools(template);
        let mut lines = vec![0; pools.len()];
        for &(place, id) in kept {
            if let Some(line) = lines.get_mut(place) {
                *line = id;
            }
        }
        for (place, &pool) in pools.iter().enumerate() {
            if lines[place] == 0 {
                lines[place] = self.pick(pool, &lines, &mut draw);
            }
        }
        lines
    }

    /// Draws a passivity of `pool` that is not `taken`. Zero, which keeps the places of the lines
    /// after it, when there is none.
    fn pick(&self, pool: i32, taken: &[i32], draw: &mut impl FnMut(usize) -> usize) -> i32 {
        let pool = self.passivity_pools.get(&pool);
        let left: Vec<i32> = pool
            .into_iter()
            .flat_map(|pool| pool.passivities.iter().copied())
            .filter(|id| !taken.contains(id))
            .collect();
        left.get(draw(left.len().max(1))).copied().unwrap_or(0)
    }

    /// Whether item `template` draws options or enchant effects when it is made.
    pub fn draws_options(&self, template: u32) -> bool {
        let drawn = |effect: &EnchantEffect| effect.pool != 0;
        !self.items.option_pools(template).is_empty()
            || self.enchant_effects(template).iter().any(drawn)
    }

    /// The lines a player can choose on item `template`: their places among all its options and
    /// enchant effects, and what each can be. The client counts only these lines, so lines with
    /// one possible passivity and those of unchangeable pools have no number of their own.
    pub fn option_choices(&self, template: u32) -> Vec<(usize, &[i32])> {
        if self.items.fixed_options.contains(&template) {
            return Vec::new();
        }
        let options = self.items.option_pools(template).iter().copied();
        let effects = self.enchant_effects(template).iter();
        options
            .chain(effects.map(|effect| effect.pool))
            .enumerate()
            .filter_map(|(place, pool)| Some((place, self.passivity_pools.get(&pool)?)))
            .filter(|(_, pool)| pool.passivities.len() > 1 && !pool.unchangeable)
            .map(|(place, pool)| (place, &pool.passivities[..]))
            .collect()
    }

    /// How many of the lines of item `template` are options; the enchant effects follow them.
    pub fn option_count(&self, template: u32) -> usize {
        self.items.option_pools(template).len()
    }

    /// Lets all gear draw its options when it is made, whatever its data says.
    pub fn identify_all_gear(&mut self) {
        self.items.unidentified.clear();
    }

    /// The grade of new gear whose options the player still has to choose, `dropped` by a monster
    /// or received in any other way. `None` for gear that draws them at once: also where the data
    /// says otherwise but leaves nothing to choose, or nobody could ever wear it.
    pub fn unidentified_grade(&self, template: u32, dropped: bool) -> Option<u32> {
        let &grade = self.items.unidentified.get(&template)?;
        let identified = dropped && self.items.identified_drops.contains(&template);
        (!identified && !self.option_choices(template).is_empty()).then_some(grade)
    }

    /// The options and enchant effects of an item that drew `lines`, each with the enchant level
    /// it works from; 0 in a drawn place without a line.
    ///
    /// An emulator choice: an item that evolved keeps the lines its new form draws too, and has
    /// the fixed effects of the new form instead of those of the old one.
    pub fn option_lines<'a>(
        &'a self,
        template: u32,
        lines: &'a [i32],
    ) -> impl Iterator<Item = (u32, i32)> + 'a {
        let options = self.items.option_pools(template).iter().map(|_| (0, 0));
        let effects = self.enchant_effects(template).iter();
        options
            .chain(effects.map(|effect| (effect.step, effect.passivity_id)))
            .enumerate()
            .map(|(place, (step, fixed))| match fixed {
                0 => (step, lines.get(place).copied().unwrap_or(0)),
                fixed => (step, fixed),
            })
    }

    /// What item `template` is worth at an enchant level. Impact and balance keep their
    /// fraction; the other values are truncated.
    pub fn item_stats(&self, template: u32, enchant: u32) -> EquipmentCombatStats {
        let base = self.items.combat_stats(template);
        let Some(profile) = self
            .items
            .enchant_profile(template)
            .filter(|_| enchant > 0)
            .and_then(|id| self.enchant_profiles.get(&id))
        else {
            return base;
        };
        let factor = |stat| profile.factor(stat, enchant);
        let grown = |value: i32, stat| (value as f32 * factor(stat)) as i32;
        EquipmentCombatStats {
            min_atk: grown(base.min_atk, GearStat::Attack),
            max_atk: grown(base.max_atk, GearStat::Attack),
            defense: grown(base.defense, GearStat::Defence),
            impact: base.impact * factor(GearStat::Impact),
            balance: base.balance * factor(GearStat::Balance),
            physical_attack: grown(base.physical_attack, GearStat::PhysicalAttack),
            magical_attack: grown(base.magical_attack, GearStat::MagicalAttack),
            physical_defence: grown(base.physical_defence, GearStat::PhysicalDefence),
            magical_defence: grown(base.magical_defence, GearStat::MagicalDefence),
        }
    }

    /// What worn `gear` is worth together. Attack, defence, impact and balance start at 1, also
    /// without any gear.
    pub fn gear_stats(&self, gear: &[WornItem]) -> EquipmentCombatStats {
        let bare = EquipmentCombatStats {
            min_atk: 1,
            max_atk: 1,
            defense: 1,
            impact: 1.0,
            balance: 1.0,
            ..EquipmentCombatStats::default()
        };
        gear.iter().fold(bare, |total, worn| {
            let item = self.item_stats(worn.template, worn.enchant);
            EquipmentCombatStats {
                min_atk: total.min_atk.saturating_add(item.min_atk),
                max_atk: total.max_atk.saturating_add(item.max_atk),
                defense: total.defense.saturating_add(item.defense),
                impact: total.impact + item.impact,
                balance: total.balance + item.balance,
                physical_attack: total.physical_attack.saturating_add(item.physical_attack),
                magical_attack: total.magical_attack.saturating_add(item.magical_attack),
                physical_defence: total.physical_defence.saturating_add(item.physical_defence),
                magical_defence: total.magical_defence.saturating_add(item.magical_defence),
            }
        })
    }

    /// Passivities of worn `gear`: for each item those of its crystals, its own, its options and
    /// its enchant effects up to its level, then the sets. Every worn item of a set is a piece, so two equal
    /// rings are two pieces.
    pub fn gear_passivities(&self, gear: &[WornItem]) -> Vec<i32> {
        let mut passivities = Vec::new();
        let mut pieces = BTreeMap::<i32, usize>::new();
        for worn in gear {
            let template = worn.template;
            let crystals = worn
                .crystals
                .iter()
                .filter_map(|&id| self.items.crystal(id));
            passivities.extend(crystals.flat_map(|crystal| &crystal.passivities));
            passivities.extend(self.items.passivities(template));
            passivities.extend(
                self.option_lines(template, &worn.options)
                    .filter(|&(step, id)| step <= worn.enchant && id > 0)
                    .map(|(_, id)| id),
            );
            passivities.extend(&worn.merged);
            passivities.extend(&worn.etching);
            if let Some(set) = self.items.equipment_set(template) {
                *pieces.entry(set).or_default() += 1;
            }
        }
        for (set, worn) in pieces {
            passivities.extend(
                self.equipment_sets
                    .get(&set)
                    .into_iter()
                    .flatten()
                    .filter(|effect| effect.pieces <= worn)
                    .flat_map(|effect| &effect.passivities),
            );
        }
        passivities
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items by template and enchant level, without crystals.
    fn worn(items: &[(u32, u32)]) -> Vec<WornItem> {
        let item = |&(template, enchant)| WornItem {
            template,
            enchant,
            ..Default::default()
        };
        items.iter().map(item).collect()
    }

    /// Gloves 10 (own passivity 1, effects at +3, +6 and +9), ring 20 (two pieces when worn
    /// twice) and belt 21 of a set with effects for two and three pieces.
    fn catalog() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},"passivities":{"10":[1]},
                    "enchant_profiles":{"10":3500},"equipment_sets":{"20":7,"21":7}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":3500,"Effects":[{"Step":3,"PassivityId":2},
                    {"Step":6,"PassivityId":3},{"Step":9,"PassivityId":1}]}]"#,
            ),
            (
                "equipment_sets.json",
                r#"[{"Id":7,"Effects":[{"Pieces":2,"Passivities":[4]},
                    {"Pieces":3,"Passivities":[5,6]}]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    /// GF gear: 13549 Flawless Blood & Gore (level 22), 17943 Chitinous Hauberk (level 50),
    /// Kaia's Fury Twin Swords 90747 and Hauberk 90851, Kaia's Soul Twin Swords 98880, and
    /// 9441 Keen Frost Flower Hauberk.
    fn gear() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        let rate = |stat: &str, rate: f32| format!(r#"{{"Stat":"{stat}","Rate":{rate}}}"#);
        let steps = |stat: &str, steps: std::ops::RangeInclusive<u32>, rate: f32| {
            steps
                .map(|step| format!(r#"{{"Stat":"{stat}","Step":{step},"Rate":{rate}}}"#))
                .collect::<Vec<_>>()
                .join(",")
        };
        let profiles = [
            (1, vec![rate("Attack", 1.03), rate("Impact", 1.07)]),
            (2, vec![rate("Defence", 1.045), rate("Balance", 1.07)]),
            (
                3,
                vec![
                    rate("PhysicalAttack", 1.084),
                    steps("PhysicalAttack", 11..=15, 1.11),
                    rate("PhysicalDefence", 1.084),
                    steps("PhysicalDefence", 11..=15, 1.11),
                    rate("MagicalDefence", 1.084),
                    steps("MagicalDefence", 11..=15, 1.11),
                ],
            ),
            (
                4,
                vec![
                    rate("PhysicalAttack", 1.062),
                    steps("PhysicalAttack", 7..=9, 1.0),
                ],
            ),
            (
                5,
                vec![rate("Defence", 1.01), rate("PhysicalDefence", 1.02)],
            ),
        ]
        .map(|(id, rates)| format!(r#"{{"Id":{id},"Rates":[{}]}}"#, rates.join(",")))
        .join(",");
        for (file, text) in [
            (
                "equipment_stats.json",
                r#"[{"ItemId":13549,"MinAtk":209,"MaxAtk":209,"Impact":170,"ItemLevel":22},
                    {"ItemId":17943,"Defense":1486,"Balance":1648,"ItemLevel":50},
                    {"ItemId":90747,"MinAtk":46119,"MaxAtk":50973,"Impact":54722,
                     "PhysicalAttack":21277,"ItemLevel":110},
                    {"ItemId":90851,"PhysicalDefence":11370,"MagicalDefence":7580,"ItemLevel":106},
                    {"ItemId":98880,"PhysicalAttack":56435,"ItemLevel":1},
                    {"ItemId":9441,"Defense":99215,"PhysicalDefence":73806,"ItemLevel":65}]"#
                    .to_owned(),
            ),
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},"enchant_profiles":
                    {"13549":1,"17943":2,"90747":3,"90851":3,"98880":4,"9441":5}}"#
                    .to_owned(),
            ),
            ("enchant_profiles.json", format!("[{profiles}]")),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    #[test]
    fn enchanting_adds_the_authored_rate_of_every_step() {
        let catalog = gear();
        let of = |item, value: fn(EquipmentCombatStats) -> i32, levels: &[u32]| {
            levels
                .iter()
                .map(|&enchant| value(catalog.item_stats(item, enchant)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of(13549, |item| item.max_atk, &[0, 1, 3, 6, 10, 12]),
            [209, 215, 227, 246, 271, 284]
        );
        assert_eq!(
            of(17943, |item| item.defense, &[1, 3, 6, 10, 12]),
            [1552, 1686, 1887, 2154, 2288]
        );
        assert_eq!(
            of(9441, |item| item.defense, &[1, 6, 12]),
            [100_207, 105_167, 111_120]
        );
        assert_eq!(
            of(9441, |item| item.physical_defence, &[1, 6, 12]),
            [75_282, 82_662, 91_519]
        );
        // Impact and balance are not rounded.
        for (item, enchant, impact, balance) in [
            (13549, 1, 181.9, 0.0),
            (13549, 6, 241.4, 0.0),
            (13549, 12, 312.8, 0.0),
            (17943, 1, 0.0, 1763.36),
            (17943, 6, 0.0, 2340.16),
            (17943, 12, 0.0, 3032.32),
        ] {
            let stats = catalog.item_stats(item, enchant);
            assert!((stats.impact - impact).abs() < 0.01, "{item} +{enchant}");
            assert!((stats.balance - balance).abs() < 0.01, "{item} +{enchant}");
        }
    }

    #[test]
    fn a_step_rate_replaces_the_ordinary_one_and_stats_without_a_rate_stay() {
        let catalog = gear();
        let swords = |enchant| catalog.item_stats(90747, enchant);
        assert_eq!(
            [1, 3, 10, 11, 15].map(|enchant| swords(enchant).physical_attack),
            [23_064, 26_638, 39_149, 41_490, 50_852]
        );
        assert_eq!((swords(15).min_atk, swords(15).max_atk), (46_119, 50_973));
        assert_eq!(swords(15).impact, 54_722.0);
        let hauberk = |enchant| catalog.item_stats(90851, enchant);
        assert_eq!(
            [1, 10, 11, 15].map(|enchant| hauberk(enchant).physical_defence),
            [12_325, 20_920, 22_171, 27_174]
        );
        assert_eq!(
            [10, 11, 15].map(|enchant| hauberk(enchant).magical_defence),
            [13_947, 14_780, 18_116]
        );
        // Steps with a rate of 1 add nothing.
        assert_eq!(
            [1, 4, 6, 7, 9].map(|enchant| catalog.item_stats(98880, enchant).physical_attack),
            [59_933, 70_430, 77_428, 77_428, 77_428]
        );
    }

    #[test]
    fn worn_gear_adds_up_from_one() {
        let catalog = gear();
        let bare = catalog.gear_stats(&[]);
        assert_eq!((bare.min_atk, bare.max_atk, bare.defense), (1, 1, 1));
        assert_eq!((bare.impact, bare.balance), (1.0, 1.0));
        assert_eq!((bare.physical_attack, bare.magical_defence), (0, 0));
        // Each item is truncated before it is added.
        let worn = catalog.gear_stats(&worn(&[(13549, 1), (13549, 1), (90851, 1)]));
        assert_eq!(worn.max_atk, 1 + 2 * 215);
        assert_eq!(worn.physical_defence, 12_325);
    }

    #[test]
    fn enchant_effects_add_up_from_their_step_on() {
        let catalog = catalog();
        let granted = |enchant| catalog.gear_passivities(&worn(&[(10, enchant)]));
        assert_eq!(granted(0), [1]);
        assert_eq!(granted(2), [1]);
        assert_eq!(granted(3), [1, 2]);
        assert_eq!(granted(8), [1, 2, 3]);
        // The effect of +9 equals the item's own passivity: both count.
        assert_eq!(granted(15), [1, 2, 3, 1]);
        // Two copies of an item each grant theirs.
        assert_eq!(
            catalog.gear_passivities(&worn(&[(10, 3), (10, 0)])),
            [1, 2, 1]
        );
    }

    #[test]
    fn sets_count_every_worn_piece_and_keep_smaller_bonuses() {
        let catalog = catalog();
        let granted = |items: &[u32]| {
            let items: Vec<_> = items.iter().map(|&id| (id, 0)).collect();
            catalog.gear_passivities(&worn(&items))
        };
        assert!(granted(&[20]).is_empty());
        assert_eq!(granted(&[20, 20]), [4]);
        assert_eq!(granted(&[20, 21]), [4]);
        assert_eq!(granted(&[20, 21, 20]), [4, 5, 6]);
        // Items outside the set are no pieces.
        assert_eq!(granted(&[20, 10]), [1]);
    }

    /// Crystals 30 (kind 0) and 31 (kind 50, two passivities) and passivity 43 of a skill.
    #[test]
    fn crystals_come_first_and_a_kind_works_once() {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},"passivities":{"10":[1]},
                    "crystals":{"30":{"Part":"Weapon","Passivities":[40]},
                        "31":{"Part":"Weapon","Passivities":[41,42],"DeathChance":0.36}}}"#,
            ),
            (
                "passivities.json",
                r#"[{"Id":1,"Type":1,"Method":2,"Value":1.0,"Condition":0},
                    {"Id":40,"Type":152,"Method":3,"Value":1.085,"Condition":25},
                    {"Id":41,"Type":167,"Method":2,"Value":1.5,"Condition":24,"Kind":50},
                    {"Id":42,"Type":1,"Method":2,"Value":9.0,"Condition":0},
                    {"Id":43,"Type":167,"Method":2,"Value":1.1,"Condition":24,"Kind":50}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let sword = |crystals: &[u32]| WornItem {
            template: 10,
            crystals: crystals.to_vec(),
            ..Default::default()
        };
        // An unknown crystal grants nothing.
        let all = catalog.gear_passivities(&[sword(&[30, 31, 30, 31, 99]), sword(&[31])]);
        assert_eq!(all, [40, 41, 42, 40, 41, 42, 1, 41, 42, 1]);
        // Both damage crystals count, of the three with kind 50 only the first.
        let once = catalog.first_of_each_kind(all.iter().copied());
        assert_eq!(once, [40, 41, 42, 40, 42, 1, 42, 1]);
        // What a skill grants comes before the gear.
        let once = catalog.first_of_each_kind([43].into_iter().chain(all));
        assert_eq!(once, [43, 40, 42, 40, 42, 1, 42, 1]);
    }

    /// Sword 10 draws two options, the second and third from one pool of two, and has effects at
    /// +3 (drawn) and +6 (fixed). Its next form 11 has one option and one effect. Belt 12 has a
    /// fixed effect only.
    fn drawing() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "option_pools":{"10":[100,200,200],"11":[100]},
                    "enchant_profiles":{"10":1,"11":2,"12":3}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":1,"Effects":[{"Step":3,"Pool":200},{"Step":6,"PassivityId":9}]},
                    {"Id":2,"Effects":[{"Step":0,"Pool":100}]},
                    {"Id":3,"Effects":[{"Step":0,"PassivityId":9}]}]"#,
            ),
            (
                "passivity_pools.json",
                r#"[{"Id":100,"Passivities":[1,1,1,1,1,1,2,2,2,3]},{"Id":200,"Passivities":[4,5]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    #[test]
    fn options_are_drawn_by_weight_and_never_twice_in_a_block() {
        let catalog = drawing();
        // Every index of the first pool once: 1 has six of ten, 2 three and 3 one.
        let mut first = Vec::new();
        for index in 0..10 {
            let mut draws = [index, 0, 0, 1].into_iter().cycle();
            let sets = catalog.roll_options(10, |choices| draws.next().unwrap() % choices);
            let [one, two] = sets.unwrap();
            assert_eq!(one, two, "the same draws");
            // The third line finds one passivity left, and the effect draws from both again.
            assert_eq!(one[1..], [4, 5, 5, 9]);
            first.push(one[0]);
        }
        assert_eq!(first, [1, 1, 1, 1, 1, 1, 2, 2, 2, 3]);
        // The two sets are drawn on their own, with four draws each.
        let mut draws = 0..;
        let sets = catalog.roll_options(10, |choices| {
            if draws.next().unwrap() < 4 {
                0
            } else {
                choices - 1
            }
        });
        assert_eq!(sets.unwrap(), [[1, 4, 5, 4, 9], [3, 5, 4, 5, 9]]);
        for item in [12, 13] {
            let drawn = catalog.roll_options(item, |_| panic!("nothing to draw"));
            assert!(drawn.is_none());
        }
    }

    #[test]
    fn kept_options_stay_and_are_not_drawn_again() {
        let catalog = drawing();
        // The last line of the pool of two is kept, so the one before it is left with the other.
        let mut counts = Vec::new();
        let lines = catalog.draw_options(10, &[(2, 4)], |choices| {
            counts.push(choices);
            choices - 1
        });
        assert_eq!((lines, counts), (vec![3, 5, 4], vec![10, 1]));
        let all = catalog.draw_options(10, &[(0, 1), (1, 4), (2, 5)], |_| panic!("all kept"));
        assert_eq!(all, [1, 4, 5]);
        // Kept lines the item has no place for are gone, and enchant effects are not drawn.
        assert_eq!(catalog.draw_options(11, &[(1, 4)], |_| 0), [1]);
        assert!(catalog.draw_options(12, &[(0, 4)], |_| 0).is_empty());
    }

    #[test]
    fn only_lines_with_a_choice_are_numbered() {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "option_pools":{"10":[1,2,3,4],"11":[1],"12":[2],"13":[1],"14":[1]},
                    "enchant_profiles":{"10":1},"fixed_options":[13],
                    "unidentified":{"10":1,"11":2,"12":1,"13":1},"identified_drops":[11]}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":1,"Effects":[{"Step":3,"PassivityId":9},{"Step":6,"Pool":4}]}]"#,
            ),
            (
                "passivity_pools.json",
                r#"[{"Id":1,"Passivities":[1,2]},{"Id":2,"Passivities":[3]},
                    {"Id":3,"Passivities":[4,5],"Unchangeable":true},{"Id":4,"Passivities":[6,6,7]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        // Neither the line of one passivity, the unchangeable one nor the fixed effect at +3.
        assert_eq!(
            catalog.option_choices(10),
            [(0, &[1, 2][..]), (3, &[6, 6, 7]), (5, &[6, 6, 7])]
        );
        assert_eq!(catalog.option_count(10), 4);
        for (item, given, dropped) in [
            (10, Some(1), Some(1)),
            (11, Some(2), None),
            // Nothing to choose, choosing is disabled, and identified by its data.
            (12, None, None),
            (13, None, None),
            (14, None, None),
        ] {
            assert_eq!(catalog.unidentified_grade(item, false), given, "{item}");
            assert_eq!(catalog.unidentified_grade(item, true), dropped, "{item}");
        }
        let mut catalog = catalog;
        catalog.identify_all_gear();
        assert_eq!(catalog.unidentified_grade(10, false), None);
        assert!(catalog.draws_options(10) && !catalog.option_choices(10).is_empty());
    }

    #[test]
    fn drawn_effects_work_from_their_enchant_level() {
        let catalog = drawing();
        let granted = |template, enchant, options: &[i32]| {
            catalog.gear_passivities(&[WornItem {
                template,
                enchant,
                options: options.to_vec(),
                ..Default::default()
            }])
        };
        let lines = [1, 4, 5, 5, 9];
        assert_eq!(granted(10, 2, &lines), [1, 4, 5]);
        assert_eq!(granted(10, 3, &lines), [1, 4, 5, 5]);
        assert_eq!(granted(10, 6, &lines), lines);
        // Made before options existed: the fixed effect only.
        assert_eq!(granted(10, 6, &[]), [9]);
        assert_eq!(granted(12, 0, &[]), [9]);
        // The next form has a place for two of the lines.
        assert_eq!(granted(11, 9, &lines), [1, 4]);
        let shown: Vec<_> = catalog.option_lines(10, &lines).collect();
        assert_eq!(shown, [(0, 1), (0, 4), (0, 5), (3, 5), (6, 9)]);
    }

    /// Weapon 88372 becomes 88639: both draw an option and an effect at +0, then 88372 has fixed
    /// effects at +7, +8 and +9 and 88639 one at +3.
    #[test]
    fn an_evolved_item_has_the_fixed_effects_of_its_new_form() {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "option_pools":{"88372":[100],"88639":[100]},
                    "enchant_profiles":{"88372":20323,"88639":20340}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":20323,"Effects":[{"Step":0,"Pool":200},{"Step":7,"PassivityId":1410172},
                        {"Step":8,"PassivityId":1410173},{"Step":9,"PassivityId":1410174}]},
                    {"Id":20340,"Effects":[{"Step":0,"Pool":200},{"Step":3,"PassivityId":1410181}]}]"#,
            ),
            (
                "passivity_pools.json",
                r#"[{"Id":100,"Passivities":[1,2]},{"Id":200,"Passivities":[4,5]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let [lines, _] = catalog.roll_options(88372, |choices| choices - 1).unwrap();
        assert_eq!(lines, [2, 5, 1410172, 1410173, 1410174]);
        let granted = |template, enchant, lines: &[i32]| {
            catalog.gear_passivities(&[WornItem {
                template,
                enchant,
                options: lines.to_vec(),
                ..Default::default()
            }])
        };
        assert_eq!(granted(88372, 7, &lines), [2, 5, 1410172]);
        assert_eq!(granted(88639, 2, &lines), [2, 5]);
        assert_eq!(granted(88639, 3, &lines), [2, 5, 1410181]);
        assert_eq!(granted(88639, 9, &lines), [2, 5, 1410181]);
        // Also when the old form had fewer lines, or none.
        assert_eq!(granted(88639, 3, &lines[..2]), [2, 5, 1410181]);
        assert_eq!(granted(88639, 3, &[]), [1410181]);
    }
}
