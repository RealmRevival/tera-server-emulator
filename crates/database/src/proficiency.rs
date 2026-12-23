// SPDX-License-Identifier: AGPL-3.0-only
//! Grades of professions, and the proficiency tests that lead to them.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::{Container, Store, inventory::changes::remove_from};

/// How far a character has got in its professions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grades {
    /// Professions above the first grade, which is 0.
    pub reached: Vec<(i32, i32)>,
    /// The profession whose test runs, and the points of each part.
    pub test: Option<(i32, Vec<(i32, i32)>)>,
}

impl Grades {
    pub fn of(&self, profession: i32) -> i32 {
        let mut reached = self.reached.iter();
        reached
            .find(|(id, _)| *id == profession)
            .map_or(0, |&(_, grade)| grade)
    }

    /// The points of the running test of `profession`.
    pub fn test_points(&self, profession: i32) -> Option<i32> {
        let (_, parts) = self.test.as_ref().filter(|(id, _)| *id == profession)?;
        Some(parts.iter().map(|(_, points)| points).sum())
    }

    /// Whether the test for the grade after the present one may run: one test runs at a time, and
    /// a character has `places` for professions of each grade.
    pub fn may_test(&self, profession: i32, places: usize) -> bool {
        let next = self.of(profession) + 1;
        let taken = self.reached.iter().filter(|&&(_, grade)| grade == next);
        taken.count() < places && self.test.as_ref().is_none_or(|(id, _)| *id == profession)
    }
}

/// What one piece of work counts for in the test for `grade`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestCredit {
    pub grade: i32,
    pub part: i32,
    pub points: i32,
    /// The most points of the part, and what the whole test needs.
    pub most: i32,
    pub needed: i32,
}

/// Where a running test stands after a piece of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestProgress {
    pub grade: i32,
    pub part: i32,
    pub points: i32,
    pub total: i32,
    /// The profession has this grade now.
    pub passed: bool,
}

/// What came of giving a grade up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradeReset {
    /// The profession has no such grade, or its test runs.
    Refused,
    MissingItem,
    Done,
}

pub(crate) fn grades(db: &Connection, owner: i32) -> Result<Grades> {
    let reached = db
        .prepare_cached(
            "SELECT profession_id,grade FROM character_profession_grades
             WHERE character_id=?1 ORDER BY profession_id",
        )?
        .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    let parts: Vec<(i32, i32, i32)> = db
        .prepare_cached(
            "SELECT profession_id,part_id,points FROM character_profession_tests
             WHERE character_id=?1 ORDER BY profession_id,part_id",
        )?
        .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_>>()?;
    let test = parts.first().map(|&(profession, ..)| {
        let own = parts.iter().filter(|part| part.0 == profession);
        (profession, own.map(|part| (part.1, part.2)).collect())
    });
    Ok(Grades { reached, test })
}

pub(crate) fn proficiency(db: &Connection, owner: i32, profession: i32) -> Result<i32> {
    let known = db
        .prepare_cached(
            "SELECT proficiency FROM character_professions
             WHERE character_id=?1 AND profession_id=?2",
        )?
        .query_row([owner, profession], |row| row.get(0))
        .optional()?;
    Ok(known.unwrap_or(0))
}

fn end_test(db: &Connection, owner: i32, profession: i32) -> Result<usize> {
    db.execute(
        "DELETE FROM character_profession_tests WHERE character_id=?1 AND profession_id=?2",
        params![owner, profession],
    )
}

/// Counts work on `profession` for its running test, if that is for the grade of a credit.
pub(crate) fn count(
    db: &Connection,
    owner: i32,
    profession: i32,
    credits: &[TestCredit],
) -> Result<Option<TestProgress>> {
    let mut grades = grades(db, owner)?;
    let next = grades.of(profession) + 1;
    let Some(credit) = credits.iter().find(|credit| credit.grade == next) else {
        return Ok(None);
    };
    let Some((_, parts)) = grades.test.as_mut().filter(|(id, _)| *id == profession) else {
        return Ok(None);
    };
    let Some((_, points)) = parts.iter_mut().find(|(part, _)| *part == credit.part) else {
        return Ok(None);
    };
    if *points >= credit.most {
        return Ok(None);
    }
    *points = (*points + credit.points).min(credit.most);
    let points = *points;
    let total = parts.iter().map(|(_, points)| points).sum();
    let passed = total >= credit.needed;
    if passed {
        end_test(db, owner, profession)?;
        db.execute(
            "INSERT INTO character_profession_grades (character_id,profession_id,grade)
             VALUES (?1,?2,?3)
             ON CONFLICT(character_id,profession_id) DO UPDATE SET grade=?3",
            params![owner, profession, next],
        )?;
    } else {
        db.execute(
            "UPDATE character_profession_tests SET points=?4
             WHERE character_id=?1 AND profession_id=?2 AND part_id=?3",
            params![owner, profession, credit.part, points],
        )?;
    }
    Ok(Some(TestProgress {
        grade: next,
        part: credit.part,
        points,
        total,
        passed,
    }))
}

impl Store {
    pub fn profession_grades(&self, owner: i32) -> Result<Grades> {
        grades(&self.connection, owner)
    }

    /// Begins the test of `profession` for `grade` with no points in any of its `parts`, once the
    /// character has the `proficiency` for it. `false` when it may not begin or runs already.
    pub fn begin_test(
        &mut self,
        owner: i32,
        (profession, grade): (i32, i32),
        proficiency_needed: i32,
        parts: &[i32],
        places: usize,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let grades = grades(&tx, owner)?;
        if grades.of(profession) + 1 != grade
            || grades.test.is_some()
            || !grades.may_test(profession, places)
            || proficiency(&tx, owner, profession)? < proficiency_needed
        {
            return Ok(false);
        }
        for part in parts {
            tx.execute(
                "INSERT INTO character_profession_tests (character_id,profession_id,part_id,points)
                 VALUES (?1,?2,?3,0)",
                params![owner, profession, part],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Ends the running test of `profession`; its points are lost.
    pub fn cancel_test(&mut self, owner: i32, profession: i32) -> Result<bool> {
        Ok(end_test(&self.connection, owner, profession)? > 0)
    }

    /// Gives up `grade` of `profession` for one `item`: back to the first grade with at most
    /// `most_proficiency`, and without the `recipes` of higher grades.
    pub fn reset_grade(
        &mut self,
        owner: i32,
        (profession, grade): (i32, i32),
        item: u32,
        most_proficiency: i32,
        recipes: &[i32],
    ) -> Result<GradeReset> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let grades = grades(&tx, owner)?;
        if grade <= 0 || grades.of(profession) != grade || grades.test_points(profession).is_some()
        {
            return Ok(GradeReset::Refused);
        }
        if remove_from(&tx, owner, Container::Inventory, item, 1)? > 0
            && remove_from(&tx, owner, Container::Pocket, item, 1)? > 0
        {
            return Ok(GradeReset::MissingItem);
        }
        tx.execute(
            "DELETE FROM character_profession_grades WHERE character_id=?1 AND profession_id=?2",
            params![owner, profession],
        )?;
        tx.execute(
            "UPDATE character_professions SET proficiency=MIN(proficiency,?3)
             WHERE character_id=?1 AND profession_id=?2",
            params![owner, profession, most_proficiency],
        )?;
        for recipe in recipes {
            tx.execute(
                "DELETE FROM character_recipes WHERE character_id=?1 AND recipe_id=?2",
                params![owner, recipe],
            )?;
        }
        tx.commit()?;
        Ok(GradeReset::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProductionRules, Work, Worked};
    use tera_protocol::packets::C_CREATE_USER;

    const COOKING: i32 = 24;
    const ALCHEMY: i32 = 6;
    const SCROLL: u32 = 6_446;
    const SOUP: i32 = 5;
    const FEAST: i32 = 7;
    const RULES: ProductionRules = ProductionRules {
        most: 1_000,
        first: 1_000,
        growth: 1,
        every_s: 1_000,
    };

    /// Alice, who cooks and brews as well as the first grade allows.
    fn store() -> Store {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|_| 100).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        for profession in [COOKING, ALCHEMY] {
            let sql = "INSERT INTO character_professions VALUES (1,?1,500)";
            db.connection.execute(sql, [profession]).unwrap();
        }
        let design = (900, None);
        assert!(db.grant_loot(1, 900, 1, 0).unwrap().is_some());
        let lesson = db.learn_recipe(1, design, SOUP, (COOKING, 0)).unwrap();
        assert_eq!(lesson, crate::Lesson::Learned);
        db
    }

    fn begin(db: &mut Store, profession: i32, grade: i32) -> bool {
        db.begin_test(1, (profession, grade), 500, &[1, 2], 1)
            .unwrap()
    }

    /// Cooks once, which is good for 3 points in one part of the test, and tells how it stands.
    fn cook(db: &mut Store, part: i32) -> Option<TestProgress> {
        let credit = |grade| TestCredit {
            grade,
            part,
            points: 3,
            most: 5,
            needed: 10,
        };
        let work = Work {
            recipe: SOUP,
            profession: COOKING,
            proficiency: 0,
            grade: 0,
            most_proficiency: &[500, 800, 800],
            gain: 1,
            cost: 1,
            tests: &[credit(1)],
            materials: &[],
            outcomes: &[vec![(901, 1)]],
        };
        match db.craft(1, &work, RULES, Some(0)).unwrap() {
            Worked::Done { test, .. } => test,
            refused => panic!("{refused:?}"),
        }
    }

    #[test]
    fn a_test_counts_each_part_up_to_its_most_and_gives_the_grade() {
        let mut db = store();
        // Without a test nothing counts.
        assert_eq!(cook(&mut db, 1), None);
        assert!(!begin(&mut db, COOKING, 2), "one grade after the other");
        assert!(begin(&mut db, COOKING, 1) && !begin(&mut db, COOKING, 1));
        assert!(!begin(&mut db, ALCHEMY, 1), "one test at a time");
        let at = |part, points, total, passed| {
            let grade = 1;
            Some(TestProgress {
                grade,
                part,
                points,
                total,
                passed,
            })
        };
        assert_eq!(cook(&mut db, 1), at(1, 3, 3, false));
        assert_eq!(cook(&mut db, 1), at(1, 5, 5, false));
        assert_eq!(cook(&mut db, 1), None, "the part is full");
        assert_eq!(
            db.profession_grades(1).unwrap().test_points(COOKING),
            Some(5)
        );
        assert_eq!(cook(&mut db, 2), at(2, 3, 8, false));
        assert_eq!(cook(&mut db, 2), at(2, 5, 10, true));
        let grades = db.profession_grades(1).unwrap();
        assert_eq!((grades.of(COOKING), &grades.test), (1, &None));
        // The proficiency grows beyond the first grade now, and the next test needs all of it.
        assert_eq!(proficiency(&db.connection, 1, COOKING).unwrap(), 500);
        cook(&mut db, 1);
        assert_eq!(proficiency(&db.connection, 1, COOKING).unwrap(), 501);
        let next = db.begin_test(1, (COOKING, 2), 800, &[1], 1).unwrap();
        assert!(!next);
        // There is one place for each grade.
        assert!(!begin(&mut db, ALCHEMY, 1));
        let sql = "UPDATE character_profession_grades SET grade=2";
        db.connection.execute(sql, []).unwrap();
        assert!(begin(&mut db, ALCHEMY, 1), "the place is free again");
    }

    #[test]
    fn a_cancelled_test_begins_from_nothing() {
        let mut db = store();
        assert!(!db.cancel_test(1, COOKING).unwrap());
        assert!(begin(&mut db, COOKING, 1));
        cook(&mut db, 1);
        assert!(!db.cancel_test(1, ALCHEMY).unwrap());
        assert!(db.cancel_test(1, COOKING).unwrap());
        assert_eq!(db.profession_grades(1).unwrap(), Grades::default());
        assert!(begin(&mut db, COOKING, 1));
        assert_eq!(
            db.profession_grades(1).unwrap().test_points(COOKING),
            Some(0)
        );
    }

    #[test]
    fn a_grade_goes_with_its_recipes_for_an_item() {
        let mut db = store();
        let reset = |db: &mut Store, profession, grade| {
            db.reset_grade(1, (profession, grade), SCROLL, 500, &[FEAST])
                .unwrap()
        };
        assert_eq!(reset(&mut db, COOKING, 0), GradeReset::Refused);
        assert!(db.grant_loot(1, 902, 2, 0).unwrap().is_some());
        let design = (902, None);
        let learn = |db: &mut Store| db.learn_recipe(1, design, FEAST, (COOKING, 1)).unwrap();
        assert_eq!(learn(&mut db), crate::Lesson::GradeTooLow);
        let sql = "INSERT INTO character_profession_grades VALUES (1,24,1);
                   UPDATE character_professions SET proficiency=650 WHERE profession_id=24";
        db.connection.execute_batch(sql).unwrap();
        assert_eq!(learn(&mut db), crate::Lesson::Learned);

        assert_eq!(reset(&mut db, COOKING, 2), GradeReset::Refused);
        assert_eq!(reset(&mut db, COOKING, 1), GradeReset::MissingItem);
        assert!(db.grant_loot(1, SCROLL, 1, 0).unwrap().is_some());
        // Not while the next test runs.
        assert!(begin(&mut db, COOKING, 2));
        assert_eq!(reset(&mut db, COOKING, 1), GradeReset::Refused);
        assert!(db.cancel_test(1, COOKING).unwrap());
        assert_eq!(reset(&mut db, COOKING, 1), GradeReset::Done);
        assert_eq!(db.profession_grades(1).unwrap(), Grades::default());
        assert_eq!(proficiency(&db.connection, 1, COOKING).unwrap(), 500);
        let known: Vec<i32> = db.recipes(1).unwrap().iter().map(|one| one.id).collect();
        assert_eq!(known, [SOUP]);
        assert_eq!(reset(&mut db, COOKING, 1), GradeReset::Refused);
    }
}
