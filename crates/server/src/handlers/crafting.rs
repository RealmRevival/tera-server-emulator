// SPDX-License-Identifier: AGPL-3.0-only
//! Crafting: designs that teach recipes, the lists of the crafting window, and the work. The
//! client asks for one piece at a time. Materials and production points go when it is done, so
//! work that is cut short costs nothing.

use std::{io, sync::Arc, time::Duration};

use tera_assets::{
    Profession, additive_chance, constant, craft_result, effects::AbnormalityEffectType,
    professions,
};
use tera_database::{Lesson, Work, Worked};
use tera_datacenter::{JournalTask, Recipe, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use super::{enchanting, gathering, proficiency};
use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(crate) const CONTRACT: i32 = 31;
/// Recipes in one packet.
const LIST_PART: usize = 50;

/// The work a player is at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crafting {
    recipe: i32,
    additive: u32,
    /// The player's last action when it began. Any other one ends the work.
    action: u32,
    ready_at: Instant,
}

impl Crafting {
    pub(crate) fn ready_at(&self) -> Instant {
        self.ready_at
    }
}

fn profession(id: i32) -> Option<&'static Profession> {
    professions().iter().find(|known| known.id == id)
}

/// Goods of one piece of work, as item and amount.
type Goods = Vec<(u32, u32)>;

/// What work on `recipe` takes and what may come of it: the usual goods, then the exceptional
/// ones if there are any, with their chance.
struct Plan {
    materials: Goods,
    outcomes: Vec<Goods>,
    critical_chance: f64,
}

/// `None` when `additive` is none for this profession.
fn plan(recipe: &Recipe, additive: u32) -> Option<Plan> {
    let mut chance = craft_result(recipe.id).critical_chance;
    let needed = recipe.materials.iter();
    let mut materials: Goods = needed.map(|one| (one.item_id, one.amount)).collect();
    let mut outcomes = vec![vec![(recipe.result_item_id, recipe.result_count)]];
    // Where the chance is not known, nothing exceptional comes, whatever is added.
    if chance > 0.0 && recipe.critical_item_id > 0 && recipe.critical_count > 0 {
        outcomes.push(vec![(recipe.critical_item_id, recipe.critical_count)]);
    } else {
        chance = 0.0;
    }
    if additive > 0 {
        let more = additive_chance(additive, recipe.profession)?;
        if chance <= 0.0 {
            return None;
        }
        chance += more;
        materials.push((additive, 1));
    }
    Some(Plan {
        materials,
        outcomes,
        critical_chance: chance,
    })
}

/// Both lists of the crafting window.
pub(crate) async fn lists(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (known, skilled, grades) = with_database(db, move |store| {
        let known = store.recipes(owner).map_err(io::Error::other)?;
        let skilled = store.professions(owner).map_err(io::Error::other)?;
        let grades = store.profession_grades(owner).map_err(io::Error::other)?;
        Ok((known, skilled, grades))
    })
    .await?;
    let entries = professions().iter().map(|one| {
        let skill = skilled.iter().find(|(id, _)| *id == one.id);
        proficiency::entry(one, &grades, skill.map_or(0, |skill| skill.1))
    });
    let list = S_ARTISAN_SKILL_LIST {
        Professions: entries.collect(),
        ..Default::default()
    };
    let mut frames = vec![list.encode()?];
    let recipes: Vec<_> = known
        .iter()
        .filter_map(|known| Some((known, catalog.recipe(known.id)?)))
        .map(|(known, recipe)| RecipeEntry {
            Materials: recipe
                .materials
                .iter()
                .map(|one| RecipeMaterialEntry {
                    Item: one.item_id as i32,
                    Amount: one.amount as i32,
                    ..Default::default()
                })
                .collect(),
            Id: recipe.id,
            Profession: recipe.profession,
            Item: recipe.result_item_id as i32,
            Amount: recipe.result_count as i32,
            Proficiency: recipe.proficiency,
            LearnedAt: known.learned_at,
            Marked: known.marked,
            ..Default::default()
        })
        .collect();
    let parts = recipes.chunks(LIST_PART).count().max(1);
    for part in 0..parts {
        let list = S_ARTISAN_RECIPE_LIST {
            Recipes: recipes
                .iter()
                .skip(part * LIST_PART)
                .take(LIST_PART)
                .cloned()
                .collect(),
            Added: part > 0,
            Last: part + 1 == parts,
        };
        frames.push(list.encode()?);
    }
    Ok(frames)
}

/// Whether an open window or a trade uses one of these items.
pub(super) fn in_use(visit: &Visit, items: &[(u32, u32)]) -> bool {
    let (owner, online) = (visit.character().Id, visit.online().lock());
    items.iter().any(|&(item, _)| {
        let stack = StackRef::new(0, item);
        visit.contracts.holds(stack) || online.offers(owner, stack)
    })
}

/// Learns the recipe of the design `item`; `None` when it is none.
pub(crate) async fn use_design(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(recipe) = catalog.taught_by(item) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    if in_use(visit, &[(item, 1)]) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]).map(Some);
    }
    let (owner, id) = (visit.character().Id, recipe.id);
    let needs = (recipe.profession, recipe.grade);
    let lesson = with_database(db.clone(), move |store| {
        store
            .learn_recipe(owner, (item, instance), id, needs)
            .map_err(io::Error::other)
    })
    .await?;
    let mut frames = match lesson {
        Lesson::Missing => return Ok(Some(Vec::new())),
        Lesson::GradeTooLow => {
            return system_message("SMT_CANT_LEARN_RECIPE_GRADE_NOT_MATCH", &[]).map(Some);
        }
        Lesson::Known => system_message("SMT_ALREADY_HAS_RECIPE", &[])?,
        Lesson::Learned => {
            let name = format!("@item:{}", recipe.result_item_id);
            let mut frames = lists(db.clone(), &catalog, visit).await?;
            frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
            frames.extend(system_message("SMT_LEARN_RECIPE", &[("Recipe", &name)])?);
            frames
        }
    };
    let learned = id as u32;
    let waiting = move |_, task: &JournalTask| task.learned_skill_credits(learned);
    frames.extend(crate::quests::credit_objectives(db, catalog, visit, waiting).await?);
    Ok(Some(frames))
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_START_PRODUCE => {
            let request = C_START_PRODUCE::decode(packet)?;
            let additive = u32::try_from(request.Additive).ok();
            let begun = match (catalog.recipe(request.Recipe), additive) {
                (Some(recipe), Some(additive)) => begin(db, visit, recipe, additive).await?,
                _ => Err("SMT_INVALID_RECIPE"),
            };
            match begun {
                Ok(frames) => Ok(Some(frames)),
                Err(reason) => {
                    let mut frames = system_message(reason, &[])?;
                    // It ends the series of the client, unless other work goes on.
                    if visit.contracts.crafting.is_none() {
                        frames.push(S_END_PRODUCE { Success: false }.encode()?);
                    }
                    Ok(Some(frames))
                }
            }
        }
        opcode::C_SET_RECIPE_BOOKMARK => {
            let C_SET_RECIPE_BOOKMARK { Recipe, Marked } = C_SET_RECIPE_BOOKMARK::decode(packet)?;
            let owner = visit.character().Id;
            let known = with_database(db, move |store| {
                store
                    .mark_recipe(owner, Recipe, Marked)
                    .map_err(io::Error::other)
            })
            .await?;
            if !known {
                return Ok(Some(Vec::new()));
            }
            Ok(Some(vec![
                S_SET_RECIPE_BOOKMARK { Recipe, Marked }.encode()?,
            ]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            cancel(visit).map(Some)
        }
        _ => proficiency::dispatch(db, catalog, visit, code, packet).await,
    }
}

/// The message for work that cannot be done.
fn refusal(outcome: Worked) -> Option<&'static str> {
    Some(match outcome {
        Worked::Done { .. } => return None,
        Worked::Unknown => "SMT_INVALID_RECIPE",
        Worked::Unskilled => "SMT_NOT_ENOUGH_SKILL_PROF",
        Worked::TooFewPoints => "SMT_YOU_CANT_PRODUCE_NOT_ENOUGH_FATIGUE",
        Worked::MissingMaterials => "SMT_NOT_ENOUGH_MATERIAL",
        Worked::BagFull => "SMT_INVEN_FULL",
    })
}

/// Does the work, or with no `outcome` only finds out whether it can be done.
async fn work(
    db: Database,
    visit: &Visit,
    recipe: &Recipe,
    plan: Plan,
    outcome: Option<usize>,
) -> io::Result<Worked> {
    let owner = visit.character().Id;
    let most = profession(recipe.profession).map_or(&[][..], |known| &known.most_proficiency);
    let most = most.iter().map(|&most| most.min(recipe.most_proficiency));
    let most: Vec<i32> = most.collect();
    let tests = proficiency::credits(recipe);
    let (id, profession, proficiency) = (recipe.id, recipe.profession, recipe.proficiency);
    let grade = recipe.grade;
    let (gain, cost) = (recipe.proficiency_gain, recipe.production_points);
    with_database(db, move |store| {
        let work = Work {
            recipe: id,
            profession,
            proficiency,
            grade,
            most_proficiency: &most,
            gain,
            cost,
            tests: &tests,
            materials: &plan.materials,
            outcomes: &plan.outcomes,
        };
        store
            .craft(owner, &work, gathering::production_rules(true), outcome)
            .map_err(io::Error::other)
    })
    .await
}

async fn begin(
    db: Database,
    visit: &mut Visit,
    recipe: &Recipe,
    additive: u32,
) -> io::Result<Result<Vec<Vec<u8>>, &'static str>> {
    if visit.contracts.crafting.is_some() || visit.contracts.pending_recipe.is_some() {
        return Ok(Err("SMT_ARTISAN_CANT_ACTION_THIS_STATE"));
    }
    let (Some(plan), Some(profession)) = (plan(recipe, additive), profession(recipe.profession))
    else {
        return Ok(Err("SMT_INVALID_RECIPE"));
    };
    if !enchanting::may_open(visit) {
        return Ok(Err("SMT_CANNOT_CONTINUE_CONTRACT"));
    }
    if in_use(visit, &plan.materials) {
        return Ok(Err("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
    }
    if let Some(reason) = refusal(work(db, visit, recipe, plan, None).await?) {
        return Ok(Err(reason));
    }
    let own = visit
        .catalog_handle()
        .passive_crafting_time(&visit.active_passivity_ids(), recipe.profession);
    let faster = visit.boost(AbnormalityEffectType::CraftingTime) * own;
    let duration = Duration::from_millis((constant("crafting_ms") * faster).round() as u64);
    visit.contracts.crafting = Some(Crafting {
        recipe: recipe.id,
        additive,
        action: visit.combat.last_action(),
        ready_at: Instant::now() + duration,
    });
    let social = S_SOCIAL {
        Target: visit.game_id(),
        Animation: profession.motion,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&social);
    let bar = S_START_PRODUCE {
        DurationMs: duration.as_millis() as i64,
    };
    Ok(Ok(vec![bar.encode()?, social]))
}

/// The end of the bar and of the motion.
fn stopped(visit: &Visit, success: bool) -> io::Result<Vec<Vec<u8>>> {
    let still = S_SOCIAL_CANCEL {
        Target: visit.game_id(),
    }
    .encode()?;
    visit.broadcast_space_except(&still);
    Ok(vec![still, S_END_PRODUCE { Success: success }.encode()?])
}

/// Ends the work, if there is any. It costs nothing.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    match visit.contracts.crafting.take() {
        Some(_) => stopped(visit, false),
        None => Ok(Vec::new()),
    }
}

/// Whoever walks away stops working.
pub(crate) fn on_movement(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.moving() {
        return cancel(visit);
    }
    Ok(Vec::new())
}

/// The work is done: the materials go and the goods come.
pub(crate) async fn finish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(crafting) = visit.contracts.crafting else {
        return Ok(Vec::new());
    };
    let recipe = catalog.recipe(crafting.recipe);
    let planned = recipe.and_then(|recipe| Some((recipe, plan(recipe, crafting.additive)?)));
    let undisturbed = visit.combat.last_action() == crafting.action && enchanting::may_open(visit);
    let Some((recipe, plan)) = planned.filter(|_| undisturbed) else {
        return cancel(visit);
    };
    if in_use(visit, &plan.materials) {
        let mut frames = system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[])?;
        frames.extend(cancel(visit)?);
        return Ok(frames);
    }
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let critical = rng.unit() < plan.critical_chance;
    let goods = plan.outcomes[usize::from(critical)].clone();
    let outcome = work(db.clone(), visit, recipe, plan, Some(usize::from(critical))).await?;
    let Worked::Done {
        points,
        learned,
        test,
        ..
    } = outcome
    else {
        let reason = refusal(outcome).unwrap_or("SMT_CANNOT_CONTINUE_CONTRACT");
        let mut frames = system_message(reason, &[])?;
        frames.extend(cancel(visit)?);
        return Ok(frames);
    };
    visit.contracts.crafting = None;
    // The client asks for the next piece when this one ends, so the bag goes first.
    let mut frames = inventory::initial(db.clone(), catalog.clone(), visit).await?;
    frames.push(visit.production.changed(points)?);
    if let Some(test) = test {
        frames.extend(proficiency::progress(recipe.profession, test)?);
    }
    if learned || test.is_some_and(|test| test.passed) {
        frames.extend(lists(db.clone(), &catalog, visit).await?);
    }
    if learned {
        let open = proficiency::invitation(db.clone(), visit, recipe.profession);
        frames.extend(open.await?);
    }
    let name = visit.character().Name.clone();
    for (item, amount) in goods {
        let popup = crate::combat::loot::loot_item_popup(&catalog, &name, item, amount as i32);
        frames.push(popup?);
    }
    if critical {
        frames.extend(system_message("SMT_SUCCESS_PRODUCE_CRITICAL", &[])?);
        frames.push(S_PRODUCE_CRITICAL {}.encode()?);
    }
    let exp = craft_result(recipe.id).exp;
    let source = ("craft", visit.location().0 as u16, i64::from(recipe.id));
    frames.extend(gathering::award_exp(db, catalog.clone(), visit, source, exp).await?);
    frames.extend(stopped(visit, true)?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::Players;
    use parking_lot::Mutex;
    use tera_database::{Container, Store};
    use tera_protocol::frame;

    /// Ruby by the client's own numbers.
    const RUBY: i32 = 28_604;
    const RUBY_DESIGN: u32 = 28_604;
    const KIT: u32 = 204_050;
    const RUBY_ITEM: u32 = 366;
    const SAPPHIRE_ITEM: u32 = 367;
    /// Of grade 1.
    const SAPPHIRE_DESIGN: u32 = 28_605;
    const ADDITIVE: u32 = 5_275;
    /// Exceptional work with a chance of 5%.
    const CREAM: i32 = 204_150;
    /// A recipe whose chance nobody knows.
    const SWORDS: i32 = 4_811;

    fn recipes() -> String {
        let recipe = |id: i32, profession, grade, points, result, critical| {
            format!(
                r#"{{"Id":{id},"CategoryId":1,"ResultItemId":{result},"ResultCount":1,
                "CriticalItemId":{critical},"CriticalCount":1,"RequiredSkillId":{profession},
                "RequiredProficiency":0,"Grade":{grade},"MostProficiency":800,
                "ProficiencyGain":5,"ProductionPoints":{points},"DesignItemId":{id},
                "Materials":[{{"ItemId":{KIT},"Amount":110}}]}}"#
            )
        };
        let all = [
            recipe(RUBY, 6, 0, 5, RUBY_ITEM, SAPPHIRE_ITEM),
            recipe(28_605, 6, 1, 20, SAPPHIRE_ITEM, 368),
            recipe(CREAM, 6, 0, 5, 5_271, 5_272),
            recipe(SWORDS, 21, 0, 800, 4_717, 4_718),
        ];
        format!("[{}]", all.join(","))
    }

    struct World {
        db: Database,
        catalog: Arc<RuntimeCatalog>,
        visit: Visit,
        _temp: tempfile::TempDir,
    }

    impl World {
        async fn new(items: &[(u32, u32)]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let file = |name: &str, text: &str| {
                std::fs::write(temp.path().join(name), text).unwrap();
            };
            file("crafting_recipes.json", &recipes());
            file(
                "abnormalities.json",
                r#"[{"Id":901,"DurationMs":3600000,"IsBuff":true,
                    "TooltipValues":[{"EffectType":26,"Value":0.5}]}]"#,
            );
            file(
                "passivities.json",
                r#"[{"Id":801,"Type":204,"Method":3,"Value":0.9,"Condition":1,"ConditionValue":6.0},
                    {"Id":802,"Type":204,"Method":3,"Value":0.5,"Condition":1,"ConditionValue":21.0}]"#,
            );
            file(
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "max_stacks":{"204050":10000,"366":100,"367":100,"5275":100}}"#,
            );
            let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
            let path = temp.path().join("test.db");
            let store = Store::open(&path).unwrap();
            let db: Database = Arc::new(Mutex::new(store));
            let user = C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            };
            assert!(db.lock().create("first", &user).unwrap());
            let most = catalog.clone();
            db.lock()
                .limit_stacks(move |item| most.items.max_stack(item))
                .unwrap();
            // She has used up what a new character gets.
            rusqlite::Connection::open(&path)
                .unwrap()
                .execute_batch(
                    "INSERT INTO equipment_seeded SELECT id FROM characters;
                     INSERT INTO inventory_seeded SELECT id FROM characters;",
                )
                .unwrap();
            for &(item, amount) in items {
                let given = db.lock().grant_loot(1, item, amount, 0).unwrap();
                assert!(given.is_some());
            }
            let select = frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap();
            let mut visit = Visit::select(
                db.clone(),
                Players::default(),
                crate::party::Parties::default(),
                Arc::default(),
                catalog.clone(),
                "first".into(),
                &select,
            )
            .await
            .unwrap()
            .unwrap();
            visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
            Self {
                db,
                catalog,
                visit,
                _temp: temp,
            }
        }

        fn held(&self, item: u32) -> u32 {
            let bag = self.db.lock().items(1, Container::Inventory).unwrap();
            let stacks = bag.iter().filter(|held| held.template == item);
            stacks.map(|held| held.amount).sum()
        }

        fn points(&self) -> i32 {
            let rules = gathering::production_rules(true);
            self.db.lock().production_points(1, rules).unwrap()
        }

        async fn learn(&mut self, item: u32) -> Vec<Vec<u8>> {
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            let used = use_design(db, catalog, &mut self.visit, item, None).await;
            used.unwrap().expect("it is a design")
        }

        async fn ask(&mut self, recipe: i32, additive: u32) -> Vec<Vec<u8>> {
            let request = C_START_PRODUCE {
                Recipe: recipe,
                Additive: additive as i32,
            };
            let request = request.encode().unwrap();
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            let code = opcode::C_START_PRODUCE;
            let answer = dispatch(db, catalog, &mut self.visit, code, &request).await;
            answer.unwrap().unwrap()
        }

        async fn finish(&mut self) -> Vec<Vec<u8>> {
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            finish(db, catalog, &mut self.visit).await.unwrap()
        }
    }

    fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
        let ours = frames
            .iter()
            .filter(|frame| u16::from_le_bytes([frame[2], frame[3]]) == P::OPCODE);
        ours.map(|frame| P::decode(frame).unwrap()).collect()
    }

    /// The answer to work that cannot begin.
    fn refused(reason: &str) -> Vec<Vec<u8>> {
        let mut frames = system_message(reason, &[]).unwrap();
        frames.push(S_END_PRODUCE { Success: false }.encode().unwrap());
        frames
    }

    #[tokio::test]
    async fn a_design_teaches_a_recipe_once() {
        let mut world = World::new(&[(RUBY_DESIGN, 2), (SAPPHIRE_DESIGN, 1)]).await;
        let frames = world.learn(RUBY_DESIGN).await;
        let list = &all::<S_ARTISAN_RECIPE_LIST>(&frames)[0];
        let ruby = &list.Recipes[0];
        assert!(list.Last && !list.Added && list.Recipes.len() == 1);
        assert_eq!((ruby.Id, ruby.Profession, ruby.Item), (RUBY, 6, 366));
        let kit = &ruby.Materials[0];
        assert_eq!((kit.Item, kit.Amount, kit.Enchant), (KIT as i32, 110, -1));
        assert_eq!(all::<S_ARTISAN_SKILL_LIST>(&frames)[0].Professions.len(), 5);
        let known = system_message("SMT_ALREADY_HAS_RECIPE", &[]).unwrap();
        assert_eq!(world.learn(RUBY_DESIGN).await, known);
        // Nobody has a higher grade yet. The design stays.
        let grade = system_message("SMT_CANT_LEARN_RECIPE_GRADE_NOT_MATCH", &[]);
        assert_eq!(world.learn(SAPPHIRE_DESIGN).await, grade.unwrap());
        let held = [RUBY_DESIGN, SAPPHIRE_DESIGN].map(|item| world.held(item));
        assert_eq!(held, [1, 1]);
    }

    #[tokio::test]
    async fn oil_and_the_talent_of_a_race_make_work_faster() {
        let mut world = World::new(&[(RUBY_DESIGN, 1), (KIT, 220)]).await;
        world.learn(RUBY_DESIGN).await;
        let own = |ids: &[i32], profession| world.catalog.passive_crafting_time(ids, profession);
        // Only that of the profession counts.
        assert!((own(&[801, 802], 6) - 0.9).abs() < 1e-9);
        assert!((own(&[801, 802], 23) - 1.0).abs() < 1e-9);
        world.visit.apply_abnormality(901, 60_000).unwrap();
        let bar = &all::<S_START_PRODUCE>(&world.ask(RUBY, 0).await)[0];
        assert_eq!(bar.DurationMs, 5_000);
    }

    #[tokio::test]
    async fn work_costs_nothing_until_it_is_done() {
        let mut world = World::new(&[(RUBY_DESIGN, 1), (KIT, 220)]).await;
        assert_eq!(world.ask(RUBY, 0).await, refused("SMT_INVALID_RECIPE"));
        world.learn(RUBY_DESIGN).await;
        let bar = &all::<S_START_PRODUCE>(&world.ask(RUBY, 0).await)[0];
        assert_eq!(bar.DurationMs, 10_000);
        // A second request does not end the first piece of work.
        let busy = system_message("SMT_ARTISAN_CANT_ACTION_THIS_STATE", &[]);
        assert_eq!(world.ask(RUBY, 0).await, busy.unwrap());
        assert!(world.visit.contracts.crafting.is_some());
        let frames = cancel(&mut world.visit).unwrap();
        assert!(!all::<S_END_PRODUCE>(&frames)[0].Success);
        assert!(world.finish().await.is_empty());
        assert_eq!((world.held(KIT), world.points()), (220, 1_500));

        // Another action in the middle spoils it.
        world.ask(RUBY, 0).await;
        crate::combat::play_item_skill(&mut world.visit, 60_401_100).unwrap();
        assert!(!all::<S_END_PRODUCE>(&world.finish().await)[0].Success);
        assert_eq!((world.held(KIT), world.points()), (220, 1_500));
    }

    #[tokio::test]
    async fn work_that_is_done_gives_goods_proficiency_and_experience() {
        let mut world = World::new(&[(RUBY_DESIGN, 1), (KIT, 230)]).await;
        world.learn(RUBY_DESIGN).await;
        for (made, points) in [(1, 1_495), (2, 1_490)] {
            assert_eq!(all::<S_START_PRODUCE>(&world.ask(RUBY, 0).await).len(), 1);
            let frames = world.finish().await;
            assert!(all::<S_END_PRODUCE>(&frames)[0].Success);
            assert_eq!(all::<S_FATIGABILITY_POINT>(&frames)[0].Points, points);
            assert_eq!(
                all::<S_PLAYER_CHANGE_EXP>(&frames)[0].GainedTotalExp,
                26_452
            );
            let list = &all::<S_ARTISAN_SKILL_LIST>(&frames)[0];
            let alchemy = list.Professions.iter().find(|one| one.Id == 6);
            assert_eq!(alchemy.unwrap().Proficiency, made * 5);
            let goods = world.held(RUBY_ITEM) + world.held(SAPPHIRE_ITEM);
            assert_eq!((goods as i32, world.points()), (made, points));
        }
        assert_eq!(world.held(KIT), 10);
        let few = refused("SMT_NOT_ENOUGH_MATERIAL");
        assert_eq!(world.ask(RUBY, 0).await, few);
    }

    #[tokio::test]
    async fn what_is_gone_at_the_end_spoils_the_work() {
        let mut world = World::new(&[(RUBY_DESIGN, 1), (KIT, 110)]).await;
        world.learn(RUBY_DESIGN).await;
        world.ask(RUBY, 0).await;
        assert!(
            world
                .db
                .lock()
                .remove_bag_amount(
                    1,
                    tera_database::ItemSlot {
                        container: tera_database::Container::Inventory,
                        slot: 1
                    },
                    60
                )
                .unwrap()
        );
        let frames = world.finish().await;
        let few = system_message("SMT_NOT_ENOUGH_MATERIAL", &[]).unwrap();
        assert!(frames[0] == few[0] && !all::<S_END_PRODUCE>(&frames)[0].Success);
        assert_eq!((world.held(KIT), world.held(RUBY_ITEM)), (50, 0));
        assert_eq!(world.points(), 1_500);
    }

    #[test]
    fn exceptional_work_comes_by_its_known_chance_only() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("crafting_recipes.json"), recipes()).unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let cream = catalog.recipe(CREAM).unwrap();
        let usual = plan(cream, 0).unwrap();
        assert_eq!(usual.outcomes, [[(5_271, 1)], [(5_272, 1)]]);
        assert_eq!((usual.critical_chance, usual.materials.len()), (0.05, 1));
        let better = plan(cream, ADDITIVE).unwrap();
        assert!((better.critical_chance - 0.25).abs() < 1e-9);
        assert_eq!(better.materials, [(KIT, 110), (ADDITIVE, 1)]);
        // An additive of another profession, and one for work that is never exceptional.
        assert!(plan(cream, 5_280).is_none());
        // Jewels never are, or they would bring more gold than they cost.
        let ruby = catalog.recipe(RUBY).unwrap();
        assert!(plan(ruby, ADDITIVE).is_none());
        assert_eq!(plan(ruby, 0).unwrap().outcomes, [[(RUBY_ITEM, 1)]]);
        let swords = catalog.recipe(SWORDS).unwrap();
        assert!(plan(swords, 5_280).is_none());
        let usual = plan(swords, 0).unwrap();
        assert_eq!((usual.critical_chance, usual.outcomes.len()), (0.0, 1));
    }
}
