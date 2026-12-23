// SPDX-License-Identifier: AGPL-3.0-only
//! Recipes and professions of a character, and the work itself: materials and points go and the
//! goods come in one transaction.

use rusqlite::{Result, TransactionBehavior, params};

use crate::{
    Container, ProductionRules, Store, TestCredit, TestProgress,
    inventory::{
        boxes::{fits_each, put},
        changes::{consume_inventory_item, remove_from},
    },
    production, proficiency,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownRecipe {
    pub id: i32,
    /// Unix seconds.
    pub learned_at: i64,
    pub marked: bool,
}

/// What came of using a design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lesson {
    /// The bag does not hold it.
    Missing,
    Known,
    /// The profession has not reached the grade of the recipe.
    GradeTooLow,
    Learned,
}

/// One piece of work.
#[derive(Clone, Copy, Debug)]
pub struct Work<'a> {
    pub recipe: i32,
    pub profession: i32,
    pub proficiency: i32,
    /// The grade of the profession it takes.
    pub grade: i32,
    /// The proficiency this work leads to at most by the grade the character has, and what a
    /// success gives.
    pub most_proficiency: &'a [i32],
    pub gain: i32,
    /// Production points.
    pub cost: i32,
    /// What it counts for in the proficiency tests of the profession.
    pub tests: &'a [TestCredit],
    /// Items and amounts, the additive among them.
    pub materials: &'a [(u32, u32)],
    /// All that may come of it. Each has to fit, so that a refusal does not tell what would.
    pub outcomes: &'a [Vec<(u32, u32)>],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Worked {
    /// The character does not know the recipe.
    Unknown,
    Unskilled,
    TooFewPoints,
    MissingMaterials,
    BagFull,
    Done {
        /// Production points that are left.
        points: i32,
        proficiency: i32,
        /// Whether the proficiency grew.
        learned: bool,
        test: Option<TestProgress>,
    },
}

impl Store {
    /// The recipes `owner` knows, the newest last.
    pub fn recipes(&self, owner: i32) -> Result<Vec<KnownRecipe>> {
        self.connection
            .prepare_cached(
                "SELECT recipe_id,learned_at,marked FROM character_recipes
                 WHERE character_id=?1 ORDER BY learned_at,recipe_id",
            )?
            .query_map([owner], |row| {
                Ok(KnownRecipe {
                    id: row.get(0)?,
                    learned_at: row.get(1)?,
                    marked: row.get(2)?,
                })
            })?
            .collect()
    }

    /// Proficiency by profession, for those `owner` has worked in.
    pub fn professions(&self, owner: i32) -> Result<Vec<(i32, i32)>> {
        self.connection
            .prepare_cached(
                "SELECT profession_id,proficiency FROM character_professions
                 WHERE character_id=?1 ORDER BY profession_id",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Uses up the design `item` and learns its recipe, which takes a `grade` in `profession`. A
    /// known recipe leaves the design alone.
    pub fn learn_recipe(
        &mut self,
        owner: i32,
        (item, instance): (u32, Option<i64>),
        recipe: i32,
        (profession, grade): (i32, i32),
    ) -> Result<Lesson> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, instance)? {
            return Ok(Lesson::Missing);
        }
        let learned = tx.execute(
            "INSERT OR IGNORE INTO character_recipes (character_id,recipe_id,learned_at)
             VALUES (?1,?2,server_time())",
            params![owner, recipe],
        )?;
        if learned == 0 {
            return Ok(Lesson::Known);
        }
        if proficiency::grades(&tx, owner)?.of(profession) < grade {
            return Ok(Lesson::GradeTooLow);
        }
        tx.commit()?;
        Ok(Lesson::Learned)
    }

    /// Marks a known recipe or takes the mark away; `false` when it is not known.
    pub fn mark_recipe(&mut self, owner: i32, recipe: i32, marked: bool) -> Result<bool> {
        let changed = self.connection.execute(
            "UPDATE character_recipes SET marked=?3 WHERE character_id=?1 AND recipe_id=?2",
            params![owner, recipe, marked],
        )?;
        Ok(changed == 1)
    }

    /// Does `work`, whose outcome number `outcome` comes this time. Without one it only tells
    /// whether the work can be done. Anything but [`Worked::Done`] changes nothing.
    pub fn craft(
        &mut self,
        owner: i32,
        work: &Work<'_>,
        rules: ProductionRules,
        outcome: Option<usize>,
    ) -> Result<Worked> {
        let mut tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: bool = tx
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM character_recipes
                               WHERE character_id=?1 AND recipe_id=?2)",
            )?
            .query_row([owner, work.recipe], |row| row.get(0))?;
        if !known {
            return Ok(Worked::Unknown);
        }
        let before = proficiency::proficiency(&tx, owner, work.profession)?;
        let grade = proficiency::grades(&tx, owner)?.of(work.profession);
        if before < work.proficiency || grade < work.grade {
            return Ok(Worked::Unskilled);
        }
        let most = work.most_proficiency.get(grade as usize).copied();
        let Some(points) = production::spend(&tx, owner, rules, work.cost)? else {
            return Ok(Worked::TooFewPoints);
        };
        for &(item, amount) in work.materials {
            // The client counts the bag and the extra pocket.
            let left = remove_from(&tx, owner, Container::Inventory, item, amount)?;
            if left > 0 && remove_from(&tx, owner, Container::Pocket, item, left)? > 0 {
                return Ok(Worked::MissingMaterials);
            }
        }
        if !fits_each(&mut tx, owner, work.outcomes)? {
            return Ok(Worked::BagFull);
        }
        let grown = before + work.gain.min(most.unwrap_or(0) - before).max(0);
        let done = |test| Worked::Done {
            points,
            proficiency: grown,
            learned: grown > before,
            test,
        };
        let Some(goods) = outcome.map(|index| &work.outcomes[index]) else {
            return Ok(done(None));
        };
        if !put(&tx, owner, goods)?.0.is_empty() {
            return Ok(Worked::BagFull);
        }
        tx.execute(
            "INSERT INTO character_professions (character_id,profession_id,proficiency)
             VALUES (?1,?2,?3)
             ON CONFLICT(character_id,profession_id) DO UPDATE SET proficiency=?3",
            params![owner, work.profession, grown],
        )?;
        let test = proficiency::count(&tx, owner, work.profession, work.tests)?;
        tx.commit()?;
        Ok(done(test))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const DESIGN: u32 = 900;
    const ORE: u32 = 901;
    const INGOT: u32 = 902;
    const JUNK: u32 = 903;
    const RULES: ProductionRules = ProductionRules {
        most: 100,
        first: 20,
        growth: 1,
        every_s: 1_000,
    };

    fn store() -> Store {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == JUNK { 1 } else { 10 })
            .unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        db
    }

    fn give(db: &mut Store, item: u32, amount: u32) -> bool {
        db.grant_loot(1, item, amount, 0).unwrap().is_some()
    }

    fn held(db: &Store, item: u32) -> u32 {
        let bag = db.items(1, Container::Inventory).unwrap();
        let stacks = bag.iter().filter(|held| held.template == item);
        stacks.map(|held| held.amount).sum()
    }

    fn work<'a>(outcomes: &'a [Vec<(u32, u32)>]) -> Work<'a> {
        Work {
            recipe: 5,
            profession: 21,
            proficiency: 0,
            grade: 0,
            most_proficiency: &[5, 9],
            gain: 3,
            cost: 8,
            tests: &[],
            materials: &[(ORE, 4)],
            outcomes,
        }
    }

    fn done(points: i32, proficiency: i32, learned: bool) -> Worked {
        Worked::Done {
            points,
            proficiency,
            learned,
            test: None,
        }
    }

    #[test]
    fn a_design_teaches_once() {
        let mut db = store();
        let design = (DESIGN, None);
        assert_eq!(
            db.learn_recipe(1, design, 5, (21, 0)).unwrap(),
            Lesson::Missing
        );
        assert!(give(&mut db, DESIGN, 2));
        assert_eq!(
            db.learn_recipe(1, design, 5, (21, 0)).unwrap(),
            Lesson::Learned
        );
        assert_eq!(
            db.learn_recipe(1, design, 5, (21, 0)).unwrap(),
            Lesson::Known
        );
        assert_eq!(held(&db, DESIGN), 1);
        assert!(db.mark_recipe(1, 5, true).unwrap());
        assert!(!db.mark_recipe(1, 6, true).unwrap());
        let known = db.recipes(1).unwrap();
        assert_eq!((known.len(), known[0].id, known[0].marked), (1, 5, true));
    }

    #[test]
    fn work_takes_materials_and_points_and_teaches_up_to_its_limit() {
        let mut db = store();
        let outcomes = [vec![(INGOT, 1)], vec![(INGOT, 2)]];
        let work = work(&outcomes);
        let craft = |db: &mut Store, outcome| db.craft(1, &work, RULES, outcome).unwrap();
        assert_eq!(craft(&mut db, Some(0)), Worked::Unknown);
        assert!(give(&mut db, DESIGN, 1) && give(&mut db, ORE, 9));
        db.learn_recipe(1, (DESIGN, None), 5, (21, 0)).unwrap();
        // Asking changes nothing.
        assert_eq!(craft(&mut db, None), done(12, 3, true));
        assert_eq!((held(&db, ORE), held(&db, INGOT)), (9, 0));
        assert_eq!(craft(&mut db, Some(0)), done(12, 3, true));
        assert_eq!(craft(&mut db, Some(1)), done(4, 5, true));
        assert_eq!((held(&db, ORE), held(&db, INGOT)), (1, 3));
        assert_eq!(db.professions(1).unwrap(), [(21, 5)]);
        assert_eq!(craft(&mut db, Some(0)), Worked::TooFewPoints);
        let rules = ProductionRules { first: 0, ..RULES };
        let free = Work { cost: 0, ..work };
        let missing = db.craft(1, &free, rules, Some(0)).unwrap();
        assert_eq!(missing, Worked::MissingMaterials);
        assert!(give(&mut db, ORE, 3));
        let learned = db.craft(1, &free, rules, Some(0)).unwrap();
        assert_eq!(learned, done(4, 5, false));
        let hard = Work {
            proficiency: 6,
            ..free
        };
        let refused = db.craft(1, &hard, rules, Some(0)).unwrap();
        assert_eq!(refused, Worked::Unskilled);
    }

    #[test]
    fn a_full_bag_refuses_whatever_would_come() {
        let mut db = store();
        assert!(give(&mut db, DESIGN, 1));
        db.learn_recipe(1, (DESIGN, None), 5, (21, 0)).unwrap();
        // One more ingot has room on its stack, two have not.
        assert!(give(&mut db, INGOT, 9) && give(&mut db, ORE, 5));
        while give(&mut db, JUNK, 1) {}
        let outcomes = [vec![(INGOT, 1)], vec![(INGOT, 2)]];
        for outcome in [None, Some(0), Some(1)] {
            let refused = db.craft(1, &work(&outcomes), RULES, outcome).unwrap();
            assert_eq!(refused, Worked::BagFull);
        }
        assert_eq!((held(&db, ORE), held(&db, INGOT)), (5, 9));
        assert_eq!(db.production_points(1, RULES).unwrap(), 20);
        // Materials that are used up make room.
        let last = Work {
            materials: &[(ORE, 5)],
            ..work(&outcomes)
        };
        let made = db.craft(1, &last, RULES, Some(1)).unwrap();
        assert_eq!(made, done(12, 3, true));
        assert_eq!(held(&db, INGOT), 11);
    }

    #[test]
    fn materials_come_from_the_extra_pocket_too() {
        let mut db = store();
        assert!(give(&mut db, DESIGN, 1));
        db.learn_recipe(1, (DESIGN, None), 5, (21, 0)).unwrap();
        assert!(give(&mut db, ORE, 2));
        let pocket = "UPDATE inventory_items SET container=101 WHERE item_id=?1";
        db.connection.execute(pocket, [ORE]).unwrap();
        assert!(give(&mut db, ORE, 1));
        let all = |db: &Store| {
            let sum = "SELECT COALESCE(SUM(amount),0) FROM inventory_items WHERE item_id=?1";
            let sum = db
                .connection
                .query_row(sum, [ORE], |row| row.get::<_, u32>(0));
            sum.unwrap()
        };
        let outcomes = [vec![(INGOT, 1)]];
        let hungry = Work {
            materials: &[(ORE, 4)],
            ..work(&outcomes)
        };
        let refused = db.craft(1, &hungry, RULES, Some(0)).unwrap();
        assert_eq!((refused, all(&db)), (Worked::MissingMaterials, 3));
        let fed = Work {
            materials: &[(ORE, 2)],
            ..work(&outcomes)
        };
        assert!(matches!(
            db.craft(1, &fed, RULES, Some(0)).unwrap(),
            Worked::Done { .. }
        ));
        // The bag first, then the pocket.
        assert_eq!((held(&db, ORE), all(&db)), (0, 1));
    }
}
