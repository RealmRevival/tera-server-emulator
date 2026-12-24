// SPDX-License-Identifier: AGPL-3.0-only
//! Cards and their collection book (`CardTemplateData`, `CardCombineList`, `CollectionBook`,
//! `CardCompose`, `PresetSlotExpend`).

use super::*;

/// Everything the client knows about cards. Empty when it has none.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct CardSystem {
    /// Ordered by ID.
    pub cards: Vec<Card>,
    /// The card each item is a fragment of (`ItemData@linkCardId`).
    pub fragments: BTreeMap<u32, i32>,
    pub sets: Vec<CardSet>,
    /// Levels of the book, from level 1 on.
    pub levels: Vec<BookLevel>,
    pub rewards: Vec<BookReward>,
    /// Most presets a character can have.
    pub most_presets: i32,
    /// The money for one more preset, from the second on.
    pub preset_costs: Vec<i64>,
    pub fusions: Vec<Fusion>,
    /// Fragments that no fusion takes (`NonComposable`).
    pub unfusable: Vec<u32>,
    pub mileage: Mileage,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Card {
    pub id: i32,
    /// The rank, from 0 (common) on.
    pub level: i32,
    /// Its type: character, monster, gatherable, fish, location or companion.
    pub property: i32,
    /// Cards of one motif in all their ranks.
    pub category: i32,
    /// Fragments that complete it.
    pub needed: i32,
    pub cost: i32,
    /// Points in the book for each fragment.
    pub points: i32,
    /// The fragment of the same card one rank higher, 0 for the highest.
    pub superior: u32,
    pub passivities: Vec<i32>,
}

/// Cards that belong together (`CombineList`). Completed ones count, worn or not.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CardSet {
    pub id: i32,
    pub categories: Vec<i32>,
    pub passivities: Vec<i32>,
    /// More passivities for the lowest rank among its cards: rank and passivity.
    pub bonuses: Vec<(i32, i32)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BookLevel {
    pub points: i32,
    pub most_cost: i32,
    pub most_cards: i32,
    /// Cards of one type in a preset.
    pub most_alike: i32,
    pub most_sets: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BookReward {
    pub id: i32,
    pub points: i32,
    pub item: u32,
    pub amount: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
pub enum FusionKind {
    /// Different fragments of one rank.
    Random,
    /// Many fragments of one card.
    Same,
    /// As random, with better chances for the cards of the season.
    Season,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Fusion {
    pub id: i32,
    pub kind: FusionKind,
    /// The rank of the fragments it takes.
    pub level: i32,
    /// Different cards, and fragments of each.
    pub kinds: u32,
    pub each: u32,
    pub money: i64,
    /// Mileage points for each fragment when it fails.
    pub mileage: i32,
    /// What a failure gives one of; none for [`FusionKind::Same`].
    pub failure: Vec<u32>,
    /// What a success gives one of; for [`FusionKind::Same`] the next rank of the card instead.
    pub success: Vec<u32>,
    pub seasons: Vec<Season>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Season {
    pub order: i32,
    pub success: Vec<u32>,
    /// The fragments with the better chance.
    pub favoured: Vec<u32>,
}

/// Points for failed fusions, and what a full bar gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Mileage {
    pub full: i32,
    pub item: u32,
    pub amount: u32,
}

/// Why a card cannot go into a preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardRefusal {
    Incomplete,
    SameCard,
    Full,
    TooCostly,
    TooManyAlike,
}

impl CardSystem {
    pub fn card(&self, id: i32) -> Option<&Card> {
        let found = self.cards.binary_search_by_key(&id, |card| card.id);
        found.ok().map(|index| &self.cards[index])
    }

    /// The card `item` is a fragment of. Ten items name a card that does not exist.
    pub fn fragment(&self, item: u32) -> Option<&Card> {
        self.card(*self.fragments.get(&item)?)
    }

    pub fn set(&self, id: i32) -> Option<&CardSet> {
        self.sets.iter().find(|set| set.id == id)
    }

    pub fn reward(&self, id: i32) -> Option<&BookReward> {
        self.rewards.iter().find(|reward| reward.id == id)
    }

    /// The level of a book with `points`, from 1 on, and what it allows.
    pub fn level(&self, points: i32) -> (i32, BookLevel) {
        let reached = self
            .levels
            .iter()
            .take_while(|level| level.points <= points);
        let index = reached.count().max(1);
        let allows = self.levels.get(index - 1).copied().unwrap_or_default();
        (index as i32, allows)
    }

    /// The points of a book with these `copies` of cards.
    pub fn points<'a>(&self, copies: impl IntoIterator<Item = (&'a i32, &'a i32)>) -> i32 {
        let worth =
            |(id, &copies): (&i32, &i32)| self.card(*id).map_or(0, |card| card.points * copies);
        copies.into_iter().map(worth).sum()
    }

    /// Whether `copies` complete `card`.
    pub fn complete(&self, copies: &BTreeMap<i32, i32>, id: i32) -> bool {
        self.card(id)
            .is_some_and(|card| copies.get(&id).is_some_and(|&held| held >= card.needed))
    }

    /// Whether `id` may join the cards of a preset, `worn`.
    pub fn may_wear(
        &self,
        copies: &BTreeMap<i32, i32>,
        worn: &[i32],
        id: i32,
    ) -> Result<(), CardRefusal> {
        let (_, allows) = self.level(self.points(copies));
        let Some(card) = self.card(id).filter(|_| self.complete(copies, id)) else {
            return Err(CardRefusal::Incomplete);
        };
        let others: Vec<_> = worn.iter().filter_map(|&id| self.card(id)).collect();
        let alike = |other: &&&Card| other.property == card.property;
        if others.iter().any(|other| other.category == card.category) {
            Err(CardRefusal::SameCard)
        } else if worn.len() as i32 >= allows.most_cards {
            Err(CardRefusal::Full)
        } else if others.iter().map(|other| other.cost).sum::<i32>() + card.cost > allows.most_cost
        {
            Err(CardRefusal::TooCostly)
        } else if others.iter().filter(alike).count() as i32 >= allows.most_alike {
            Err(CardRefusal::TooManyAlike)
        } else {
            Ok(())
        }
    }

    /// The lowest rank among the best completed cards of `set`; `None` while one is missing.
    pub fn set_rank(&self, copies: &BTreeMap<i32, i32>, set: &CardSet) -> Option<i32> {
        let best = |&category: &i32| {
            let cards = self.cards.iter().filter(|card| card.category == category);
            let done = cards.filter(|card| self.complete(copies, card.id));
            done.map(|card| card.level).max()
        };
        let ranks: Option<Vec<i32>> = set.categories.iter().map(best).collect();
        ranks?.into_iter().min()
    }

    /// What the `worn` cards and the chosen `sets` give. A set has the bonus of its rank only.
    pub fn passivities(&self, copies: &BTreeMap<i32, i32>, worn: &[i32], sets: &[i32]) -> Vec<i32> {
        let cards = worn.iter().filter(|&&id| self.complete(copies, id));
        let cards = cards.filter_map(|&id| self.card(id));
        let own = cards.flat_map(|card| card.passivities.iter().copied());
        let sets = sets.iter().filter_map(|&id| {
            let set = self.set(id)?;
            let rank = self.set_rank(copies, set)?;
            let bonus = set.bonuses.iter().filter(move |bonus| bonus.0 == rank);
            Some(set.passivities.iter().copied().chain(bonus.map(|it| it.1)))
        });
        own.chain(sets.flatten()).collect()
    }

    /// The fusion of this kind for fragments of rank `level`.
    pub fn fusion(&self, kind: FusionKind, level: i32) -> Option<&Fusion> {
        let mut fusions = self.fusions.iter();
        fusions.find(|fusion| (fusion.kind, fusion.level) == (kind, level))
    }

    /// The rank of `item`, if fusions take it.
    pub fn fusable(&self, item: u32) -> Option<i32> {
        let card = self.fragment(item)?;
        (!self.unfusable.contains(&item)).then_some(card.level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: i32, level: i32, property: i32, cost: i32) -> Card {
        Card {
            id,
            level,
            property,
            category: id % 100,
            needed: 2,
            cost,
            points: 5,
            passivities: vec![id * 10],
            ..Default::default()
        }
    }

    /// Motifs 1 and 2 are of type 1, 3 to 5 of type 2. Motifs 1 and 2 have two ranks.
    fn system() -> CardSystem {
        let level = |points, most_cost, most_cards, most_alike, most_sets| BookLevel {
            points,
            most_cost,
            most_cards,
            most_alike,
            most_sets,
        };
        CardSystem {
            cards: vec![
                card(101, 0, 1, 3),
                card(102, 0, 1, 3),
                card(103, 0, 2, 3),
                card(104, 0, 2, 7),
                card(105, 0, 3, 1),
                card(201, 1, 1, 4),
                card(202, 1, 1, 4),
            ],
            sets: vec![CardSet {
                id: 1,
                categories: vec![1, 2],
                passivities: vec![7],
                bonuses: vec![(1, 8), (2, 9)],
            }],
            levels: vec![level(0, 9, 2, 1, 1), level(40, 12, 3, 2, 2)],
            ..Default::default()
        }
    }

    #[test]
    fn a_preset_takes_what_the_level_of_the_book_allows() {
        let system = system();
        let mut copies: BTreeMap<_, _> = [101, 103, 104, 105].map(|id| (id, 2)).into();
        copies.insert(102, 1);
        assert_eq!((system.points(&copies), system.level(39).0), (45, 1));
        copies.remove(&104);
        // Level 1 now: two cards, one of a type, for nine points.
        let may = |copies: &_, worn: &[i32], id| system.may_wear(copies, worn, id);
        assert_eq!(may(&copies, &[], 101), Ok(()));
        assert_eq!(may(&copies, &[], 102), Err(CardRefusal::Incomplete));
        assert_eq!(may(&copies, &[], 999), Err(CardRefusal::Incomplete));
        assert_eq!(may(&copies, &[101], 101), Err(CardRefusal::SameCard));
        assert_eq!(may(&copies, &[101, 103], 105), Err(CardRefusal::Full));
        copies.extend([(102, 2)]);
        assert_eq!(system.level(system.points(&copies)).0, 2);
        assert_eq!(may(&copies, &[101], 102), Ok(()));
        copies.extend([(104, 2), (201, 2)]);
        assert_eq!(may(&copies, &[103, 101], 104), Err(CardRefusal::TooCostly));
        assert_eq!(may(&copies, &[101], 201), Err(CardRefusal::SameCard));
        let few: BTreeMap<_, _> = [(101, 2), (102, 2)].into();
        assert_eq!(may(&few, &[101], 102), Err(CardRefusal::TooManyAlike));
    }

    #[test]
    fn a_set_counts_completed_cards_and_the_lowest_of_their_ranks() {
        let system = system();
        let given = |copies: &[(i32, i32)], worn: &[i32]| {
            system.passivities(&copies.iter().copied().collect(), worn, &[1])
        };
        assert_eq!(given(&[(101, 2), (102, 1)], &[101, 102]), [1010]);
        assert_eq!(given(&[(101, 2), (102, 2)], &[]), [7]);
        assert_eq!(given(&[(201, 2), (102, 2)], &[201]), [2010, 7]);
        assert_eq!(given(&[(201, 2), (101, 2), (202, 2)], &[]), [7, 8]);
    }
}
