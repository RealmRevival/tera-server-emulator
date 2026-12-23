// SPDX-License-Identifier: AGPL-3.0-only
//! Proficiency tests: whoever has the most proficiency of a grade takes a test, which counts what
//! is crafted while it runs, and gets the next grade.

use std::{io, sync::Arc};

use tera_assets::{Profession, ProficiencyTest, constant, professions, proficiency_tests};
use tera_database::{GradeReset, Grades, TestCredit, TestProgress};
use tera_datacenter::{Recipe, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use super::crafting::{in_use, lists};
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

fn test_for(profession: i32, grade: i32) -> Option<&'static ProficiencyTest> {
    let mut tests = proficiency_tests().iter();
    tests.find(|test| (test.profession, test.grade) == (profession, grade))
}

/// How many professions of each grade a character may have.
fn places() -> usize {
    constant("profession_places") as usize
}

/// Whether the test for the next grade of `profession` can begin.
fn can_begin(profession: &Profession, grades: &Grades, proficiency: i32) -> bool {
    let grade = grades.of(profession.id);
    let most = profession.most_proficiency.get(grade as usize);
    test_for(profession.id, grade + 1).is_some()
        && grades.test.is_none()
        && most.is_some_and(|&most| proficiency >= most)
        && grades.may_test(profession.id, places())
}

/// The line of `profession` in the crafting window.
pub(super) fn entry(profession: &Profession, grades: &Grades, proficiency: i32) -> ProfessionEntry {
    let (grade, points) = (grades.of(profession.id), grades.test_points(profession.id));
    ProfessionEntry {
        Id: profession.id,
        NameId: profession.name_id,
        Proficiency: proficiency,
        Grade: grade,
        Test: match points {
            Some(_) => 3,
            None if can_begin(profession, grades, proficiency) => 2,
            None => 4,
        },
        TestPoints: points.unwrap_or(-1),
        NextGrade: grade + 1,
    }
}

/// What work on `recipe` counts for in the tests of its profession.
pub(super) fn credits(recipe: &Recipe) -> Vec<TestCredit> {
    let tests = proficiency_tests().iter();
    let tests = tests.filter(|test| test.profession == recipe.profession);
    let credits = tests.flat_map(|test| {
        let parts = test.parts.iter();
        let parts = parts.filter(|part| part.recipes.contains(&recipe.id));
        parts.map(|part| TestCredit {
            grade: test.grade,
            part: part.id,
            points: part.points,
            most: part.most,
            needed: test.needed,
        })
    });
    credits.collect()
}

/// Tells how far the test of `profession` is, and that it is passed.
pub(super) fn progress(profession: i32, test: TestProgress) -> io::Result<Vec<Vec<u8>>> {
    let now = S_PROMOTION_PROCESS {
        Profession: profession,
        Grade: test.grade,
        Total: test.total,
        Part: test.part,
        Points: test.points,
        ..Default::default()
    };
    let mut frames = vec![now.encode()?];
    if test.passed {
        let success = S_PROMOTION_SUCCESS {
            Profession: profession,
            Grade: test.grade,
            ..Default::default()
        };
        frames.push(success.encode()?);
    }
    Ok(frames)
}

/// Tells whose proficiency has just grown that the next test is open, if it is.
pub(super) async fn invitation(
    db: Database,
    visit: &Visit,
    profession: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (skilled, grades) = with_database(db, move |store| {
        let skilled = store.professions(owner).map_err(io::Error::other)?;
        let grades = store.profession_grades(owner).map_err(io::Error::other)?;
        Ok((skilled, grades))
    })
    .await?;
    let skill = skilled.iter().find(|(id, _)| *id == profession);
    let known = professions().iter().find(|known| known.id == profession);
    match known.zip(skill) {
        Some((known, &(_, proficiency))) if can_begin(known, &grades, proficiency) => {
            system_message("SMT_ARTISAN_POSSIBLE_UPGRADE", &[])
        }
        _ => Ok(Vec::new()),
    }
}

/// The window of the running test of `profession`, if there is one.
async fn window(db: Database, visit: &Visit, profession: i32) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let grades = with_database(db, move |store| {
        store.profession_grades(owner).map_err(io::Error::other)
    })
    .await?;
    let grade = grades.of(profession) + 1;
    let Some((_, parts)) = grades.test.filter(|(id, _)| *id == profession) else {
        return Ok(Vec::new());
    };
    let parts = parts.into_iter().map(|(id, points)| TestPartEntry {
        Id: id,
        Points: points,
    });
    let window = S_PROMOTION_INFO {
        Parts: parts.collect(),
        Profession: profession,
        Grade: grade,
        ..Default::default()
    };
    Ok(vec![window.encode()?])
}

async fn begin(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    test: &'static ProficiencyTest,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let known = professions().iter().find(|one| one.id == test.profession);
    let before = usize::try_from(test.grade - 1).ok();
    let most = known.zip(before);
    let most = most.and_then(|(known, before)| known.most_proficiency.get(before).copied());
    let Some(most) = most else {
        return Ok(Vec::new());
    };
    let begun = with_database(db.clone(), move |store| {
        let parts: Vec<i32> = test.parts.iter().map(|part| part.id).collect();
        let what = (test.profession, test.grade);
        store
            .begin_test(owner, what, most, &parts, places())
            .map_err(io::Error::other)
    })
    .await?;
    if !begun {
        return Ok(Vec::new());
    }
    let mut frames = lists(db.clone(), catalog, visit).await?;
    frames.extend(window(db, visit, test.profession).await?);
    Ok(frames)
}

/// Gives `grade` of `profession` up for an item: back to the first grade, without the recipes of
/// the higher ones.
async fn reset(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (profession, grade): (i32, i32),
) -> io::Result<Vec<Vec<u8>>> {
    let known = professions().iter().find(|known| known.id == profession);
    let Some(&most) = known.and_then(|known| known.most_proficiency.first()) else {
        return Ok(Vec::new());
    };
    let item = constant("profession_reset_item") as u32;
    if in_use(visit, &[(item, 1)]) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let advanced = catalog.recipes();
    let advanced = advanced.filter(|one| one.profession == profession && one.grade > 0);
    let advanced: Vec<i32> = advanced.map(|recipe| recipe.id).collect();
    let owner = visit.character().Id;
    let reset = with_database(db.clone(), move |store| {
        store
            .reset_grade(owner, (profession, grade), item, most, &advanced)
            .map_err(io::Error::other)
    })
    .await?;
    match reset {
        // The window of the client shows something else than what is so.
        GradeReset::Refused => lists(db, &catalog, visit).await,
        GradeReset::MissingItem => {
            let name = format!("@item:{item}");
            system_message("SMT_CANNOT_ARTISAN_RESET_GRADE", &[("Item_Name", &name)])
        }
        GradeReset::Done => {
            let mut frames = lists(db.clone(), &catalog, visit).await?;
            frames.extend(inventory::initial(db, catalog, visit).await?);
            frames.extend(system_message("SMT_ARTISAN_RESET_GRADE", &[])?);
            Ok(frames)
        }
    }
}

pub(super) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    // All four are alike: the kind, 0 for crafting, a profession and a grade.
    let (kind, profession, grade) = match code {
        opcode::C_PROMOTION_START => {
            let asked = C_PROMOTION_START::decode(packet)?;
            (asked.Kind, asked.Profession, asked.Grade)
        }
        opcode::C_PROMOTION_INFO => {
            let asked = C_PROMOTION_INFO::decode(packet)?;
            (asked.Kind, asked.Profession, asked.Grade)
        }
        opcode::C_PROMOTION_CANCEL => {
            let asked = C_PROMOTION_CANCEL::decode(packet)?;
            (asked.Kind, asked.Profession, asked.Grade)
        }
        opcode::C_PROMOTION_RESET => {
            let asked = C_PROMOTION_RESET::decode(packet)?;
            (asked.Kind, asked.Profession, asked.Grade)
        }
        _ => return Ok(None),
    };
    if kind != 0 {
        return Ok(Some(Vec::new()));
    }
    let frames = match code {
        opcode::C_PROMOTION_START => match test_for(profession, grade) {
            Some(test) => begin(db, &catalog, visit, test).await?,
            None => Vec::new(),
        },
        opcode::C_PROMOTION_INFO => window(db, visit, profession).await?,
        opcode::C_PROMOTION_CANCEL => {
            let owner = visit.character().Id;
            let ended = with_database(db.clone(), move |store| {
                store
                    .cancel_test(owner, profession)
                    .map_err(io::Error::other)
            });
            if ended.await? {
                lists(db, &catalog, visit).await?
            } else {
                Vec::new()
            }
        }
        _ => reset(db, catalog, visit, (profession, grade)).await?,
    };
    Ok(Some(frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Nobody begins a proficiency test that cannot be passed: for every part some merchant in
    /// the world offers a design in its menu, for gold, points or tokens.
    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn every_part_of_a_proficiency_test_has_a_design_on_sale() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let mut on_sale = HashSet::new();
        for (_, spawn) in catalog.combat.all_spawns() {
            on_sale.extend(crate::dialog::sold_by(&catalog, spawn.npc).unwrap_or_default());
            let shop = tera_assets::merchant_shop(spawn.npc.hunting_zone_id, spawn.npc.template_id);
            let goods = shop.iter().flat_map(|shop| &shop.tabs);
            on_sale.extend(goods.flat_map(|tab| tab.goods.iter().map(|good| good.0)));
        }
        let mut shut = Vec::new();
        for test in proficiency_tests() {
            for part in &test.parts {
                let recipes = part.recipes.iter().map(|&id| catalog.recipe(id).unwrap());
                let recipes: Vec<_> = recipes.collect();
                for recipe in &recipes {
                    assert_eq!(recipe.profession, test.profession);
                    assert!(recipe.grade < test.grade, "{}", recipe.id);
                }
                let mut designs = recipes.iter().map(|recipe| recipe.design_item_id);
                if !designs.any(|design| on_sale.contains(&design)) {
                    shut.push((test.profession, test.grade, part.id, &part.recipes));
                }
            }
        }
        assert!(
            shut.is_empty(),
            "profession, grade, part, recipes: {shut:?}"
        );
    }
}
