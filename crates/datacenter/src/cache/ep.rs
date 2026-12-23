// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points (EP): the levels that EP experience leads to, the points they give, and the
//! perks those points pay for.

use super::*;

/// Passivities of the perks get IDs from here on, above all of the client.
const FIRST_PASSIVITY: i32 = 2_000_000_000;

/// The EP system of the client (`EpData`, `EpExp`, `EpPerk`). Empty when it has none.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct EpSystem {
    pub max_level: i32,
    /// Most points a character can have, from levels and items together.
    pub max_points: i32,
    /// Pages of perks a character can own.
    pub pages: i32,
    /// Money for one more page.
    pub page_cost: i64,
    /// From level 0 on.
    pub levels: Vec<EpLevel>,
    pub perks: Vec<EpPerk>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct EpLevel {
    /// The total experience at which it ends.
    pub ends: i64,
    /// Points for reaching it.
    pub points: i32,
}

/// One perk (`EpPerk/Perk`) with all its levels.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct EpPerk {
    pub id: i32,
    /// Zero-based class ID; `None` for the perks of every class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_class: Option<i32>,
    /// From level 1 on.
    pub levels: Vec<EpPerkLevel>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct EpPerkLevel {
    pub cost: i32,
    /// The character level it asks for.
    pub required_level: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub required_ep_level: i32,
    /// The points the character has to have in all, spent or not.
    pub required_points: i32,
    /// Perks and the levels they have to have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<(i32, i32)>,
    pub effects: Vec<EpEffect>,
    /// The passivities that `effects` make.
    #[serde(skip)]
    pub passivities: Vec<i32>,
}

/// A passivity with the value and chance this level gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct EpEffect {
    pub passivity: i32,
    pub value: f64,
    pub prob: f32,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

/// Learned perks and their levels.
pub type EpPage = BTreeMap<i32, i32>;

/// What decides about the perks of a character.
#[derive(Clone, Copy, Debug)]
pub struct EpOwner {
    pub character_class: i32,
    pub level: i32,
    pub ep_level: i32,
    /// All its points, spent or not.
    pub points: i32,
}

impl EpPerk {
    pub fn level(&self, level: i32) -> Option<&EpPerkLevel> {
        let index = usize::try_from(level).ok()?.checked_sub(1)?;
        self.levels.get(index)
    }

    /// What the levels up to `level` cost together.
    fn cost(&self, level: i32) -> i32 {
        let reached = usize::try_from(level).unwrap_or(0);
        self.levels.iter().take(reached).map(|it| it.cost).sum()
    }
}

impl EpSystem {
    pub fn perk(&self, id: i32) -> Option<&EpPerk> {
        let found = self.perks.binary_search_by_key(&id, |perk| perk.id);
        found.ok().map(|index| &self.perks[index])
    }

    /// The EP level a total of `exp` leads to.
    pub fn level(&self, exp: i64) -> i32 {
        let reached = self.levels.iter().take_while(|it| it.ends <= exp).count();
        i32::try_from(reached).map_or(self.max_level, |level| level.min(self.max_level))
    }

    /// The points of a character with `exp` and `extra` ones from items.
    pub fn points(&self, exp: i64, extra: i32) -> i32 {
        let reached = usize::try_from(self.level(exp)).unwrap_or(0);
        let earned: i32 = self
            .levels
            .iter()
            .take(reached + 1)
            .map(|it| it.points)
            .sum();
        earned.saturating_add(extra).clamp(0, self.max_points)
    }

    /// The points in the perks of `page`.
    pub fn used(&self, page: &EpPage) -> i32 {
        let cost = |(&id, &level)| self.perk(id).map_or(0, |perk| perk.cost(level));
        page.iter().map(cost).sum()
    }

    /// `page` with the perks `wanted`, each with the level it shall have; `None` when `owner` may
    /// not have one of them. Every level on the way is checked, and what one of them needs may be
    /// learned with it.
    pub fn learn(&self, owner: &EpOwner, page: &EpPage, wanted: &[(i32, i32)]) -> Option<EpPage> {
        let mut learned = page.clone();
        for &(id, level) in wanted {
            let before = page.get(&id).copied().unwrap_or(0);
            if level <= before || learned.insert(id, level) != page.get(&id).copied() {
                return None;
            }
        }
        for &(id, wanted) in wanted {
            let perk = self.perk(id)?;
            let class = perk.character_class;
            if class.is_some_and(|class| class != owner.character_class) {
                return None;
            }
            for level in page.get(&id).copied().unwrap_or(0) + 1..=wanted {
                let step = perk.level(level)?;
                let known = |&(id, level): &(i32, i32)| {
                    learned.get(&id).is_some_and(|&reached| reached >= level)
                };
                if step.required_level > owner.level
                    || step.required_ep_level > owner.ep_level
                    || step.required_points > owner.points
                    || !step.needs.iter().all(known)
                {
                    return None;
                }
            }
        }
        (!wanted.is_empty() && self.used(&learned) <= owner.points).then_some(learned)
    }

    /// Whether `owner` could have learned all of `page`.
    pub fn allows(&self, owner: &EpOwner, page: &EpPage) -> bool {
        let all: Vec<_> = page.iter().map(|(&id, &level)| (id, level)).collect();
        all.is_empty() || self.learn(owner, &EpPage::new(), &all).is_some()
    }

    /// The passivities of the perks on `page`.
    pub fn passivities(&self, page: &EpPage) -> Vec<i32> {
        let reached = page
            .iter()
            .filter_map(|(&id, &level)| self.perk(id)?.level(level));
        reached
            .flat_map(|level| level.passivities.iter().copied())
            .collect()
    }

    /// Puts what the perks make of their passivities into `passivities`: a level brings its own
    /// value and chance, the rest is that of the client's passivity, also the ID by which
    /// tables and cooldowns know it. A character has one level of a perk at a time.
    pub(super) fn bind(&mut self, passivities: &mut HashMap<i32, Passivity>) {
        self.perks.sort_unstable_by_key(|perk| perk.id);
        let mut next = FIRST_PASSIVITY;
        for level in self.perks.iter_mut().flat_map(|perk| &mut perk.levels) {
            for effect in &level.effects {
                let Some(base) = passivities.get(&effect.passivity) else {
                    continue;
                };
                let own = Passivity {
                    value: effect.value,
                    prob: effect.prob,
                    ..base.clone()
                };
                passivities.insert(next, own);
                level.passivities.push(next);
                next += 1;
            }
        }
    }
}

impl RuntimeCatalog {
    pub fn ep(&self) -> &EpSystem {
        &self.ep
    }

    /// The ID the client gives passivity `id`: that of a perk has another one here at every
    /// level.
    pub fn authored_passivity(&self, id: i32) -> Option<i32> {
        self.passivities.get(&id).map(|passivity| passivity.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(cost: i32, required_points: i32, needs: &[(i32, i32)]) -> EpPerkLevel {
        EpPerkLevel {
            cost,
            required_level: 1,
            required_points,
            needs: needs.to_vec(),
            ..Default::default()
        }
    }

    /// Perk 1 is for everybody, 2 for class 0 and asks for level 65 at its second level, 3 needs
    /// the second level of 2, and 4 belongs to class 1.
    fn system() -> EpSystem {
        let perk = |id, character_class, levels| EpPerk {
            id,
            character_class,
            levels,
        };
        let late = EpPerkLevel {
            required_level: 65,
            ..level(2, 0, &[])
        };
        EpSystem {
            max_level: 4,
            max_points: 7,
            pages: 5,
            page_cost: 100,
            levels: [(1, 0), (100, 1), (200, 1), (300, 1), (500, 2), (900, 9)]
                .map(|(ends, points)| EpLevel { ends, points })
                .to_vec(),
            perks: vec![
                perk(1, None, vec![level(1, 0, &[]), level(1, 5, &[])]),
                perk(2, Some(0), vec![level(1, 0, &[]), late]),
                perk(3, Some(0), vec![level(1, 0, &[(2, 2)])]),
                perk(4, Some(1), vec![level(1, 0, &[])]),
            ],
        }
    }

    const OWNER: EpOwner = EpOwner {
        character_class: 0,
        level: 65,
        ep_level: 4,
        points: 5,
    };

    #[test]
    fn a_level_ends_at_its_experience_and_gives_points_when_reached() {
        let ep = system();
        let at = |exp| (ep.level(exp), ep.points(exp, 0));
        assert_eq!(at(0), (0, 0));
        assert_eq!((at(1), at(99), at(100)), ((1, 1), (1, 1), (2, 2)));
        assert_eq!((at(301), at(499)), ((4, 5), (4, 5)));
        // The last level has no end.
        assert_eq!(at(1_000_000), (4, 5));
        // Items add points, up to the most a character can have.
        assert_eq!((ep.points(1, 1), ep.points(301, 9)), (2, 7));
        assert_eq!(EpSystem::default().level(500), 0);
    }

    #[test]
    fn every_level_of_a_perk_has_to_be_allowed() {
        let ep = system();
        let none = EpPage::new();
        let learn = |owner: &EpOwner, page: &EpPage, wanted: &[(i32, i32)]| {
            ep.learn(owner, page, wanted)
                .map(|page| page.into_iter().collect::<Vec<_>>())
        };
        let new = |wanted: &[(i32, i32)]| learn(&OWNER, &none, wanted);
        assert_eq!(new(&[(1, 1)]), Some(vec![(1, 1)]));
        assert_eq!(new(&[(2, 2), (3, 1)]), Some(vec![(2, 2), (3, 1)]));
        // What it needs may be known already.
        let page = EpPage::from([(2, 2)]);
        assert_eq!(learn(&OWNER, &page, &[(3, 1)]), Some(vec![(2, 2), (3, 1)]));
        for refused in [
            &[][..],
            &[(9, 1)],
            // Another class, a level that does not exist, no level at all.
            &[(4, 1)],
            &[(1, 3)],
            &[(1, 0)],
            &[(1, -1)],
            &[(1, i32::MAX)],
            // Without what it needs, or with too little of it.
            &[(3, 1)],
            &[(2, 1), (3, 1)],
            // The same perk twice.
            &[(1, 1), (1, 2)],
            &[(1, 1), (1, 1)],
            // One that is not allowed spoils the others.
            &[(1, 1), (4, 1)],
            // Six points, and there are five.
            &[(1, 2), (2, 2), (3, 1)],
        ] {
            assert_eq!(new(refused), None, "{refused:?}");
        }
        assert_eq!(learn(&OWNER, &page, &[(2, 2)]), None, "known already");
        assert_eq!(learn(&OWNER, &page, &[(2, 1)]), None, "back");
        let young = EpOwner { level: 64, ..OWNER };
        assert!(learn(&young, &none, &[(2, 1)]).is_some());
        assert_eq!(learn(&young, &none, &[(2, 2)]), None);
        let poor = EpOwner { points: 4, ..OWNER };
        assert_eq!(learn(&poor, &none, &[(1, 2)]), None, "five points in all");
    }

    #[test]
    fn a_page_is_allowed_when_it_could_be_learned_now() {
        let ep = system();
        let allows = |page: &[(i32, i32)]| ep.allows(&OWNER, &page.iter().copied().collect());
        assert!(allows(&[]) && allows(&[(2, 2), (3, 1)]));
        assert!(!allows(&[(3, 1)]) && !allows(&[(4, 1)]) && !allows(&[(1, 2), (2, 2), (3, 1)]));
        assert_eq!(ep.used(&EpPage::from([(1, 2), (2, 2), (9, 4)])), 5);
    }
}
