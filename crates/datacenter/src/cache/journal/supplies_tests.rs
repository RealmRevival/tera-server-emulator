// SPDX-License-Identifier: AGPL-3.0-only
//! What the main story hands its players on the way: gear and potions fit for their level.

use super::*;

/// The last quests of the story's parts, and those of the Reapers.
const PARTS: [i32; 4] = [2505, 49302, 5205, 5002];
const REAPER_PARTS: [i32; 2] = [8709, 5002];
const REAPER: i32 = 8;
/// What a new Reaper wears.
const REAPER_GEAR: [u32; 4] = [80396, 80397, 80398, 80399];
/// The levels of the story once Stepstone Isle is left.
const LEVELS: std::ops::RangeInclusive<i32> = 11..=64;
/// Weapon, body, hands and feet.
const SLOTS: [u32; 4] = [1, 3, 4, 5];
/// The most item levels a piece may be behind its wearer.
const MOST_BEHIND: i32 = 7;
/// The least share of the life a character has without gear that one potion gives back.
const LEAST_POTION: f64 = 0.2;

fn story(catalog: &RuntimeCatalog, class: i32) -> Vec<&JournalQuest> {
    let parts: &[i32] = if class == REAPER {
        &REAPER_PARTS
    } else {
        &PARTS
    };
    let part = |&last: &i32| {
        let before = |quest: &&JournalQuest| catalog.quest(quest.prerequisites().max()?);
        let mut quests: Vec<_> = std::iter::successors(catalog.quest(last), before).collect();
        quests.reverse();
        quests
    };
    parts.iter().flat_map(part).collect()
}

/// The experience of the kills a quest asks for.
fn kill_exp(catalog: &RuntimeCatalog, quest: &JournalQuest) -> i64 {
    let hunts = quest.tasks().iter().filter(|task| {
        matches!(
            task.kind(),
            TaskKind::Kill | TaskKind::HuntCollect | TaskKind::HuntDeliver | TaskKind::RepeatHunt
        )
    });
    hunts
        .flat_map(|task| &task.objectives)
        .filter_map(|goal| {
            let npc = catalog.combat.npc(*goal.targets.first()?)?;
            Some(npc.exp * i64::from(goal.required_count))
        })
        .sum()
}

/// The strongest potion merchants sell for gold, by what it gives back.
fn sold_potion(catalog: &RuntimeCatalog) -> i32 {
    let people = catalog.combat.all_spawns().map(|(_, spawn)| spawn.npc);
    people
        .flat_map(|npc| tera_assets::merchant_items(npc.hunting_zone_id, npc.template_id))
        .map(|goods| potion(catalog, goods.item_id))
        .max()
        .unwrap_or_default()
}

/// The life a potion gives back at once.
fn potion(catalog: &RuntimeCatalog, item: u32) -> i32 {
    let effect = catalog.items.use_effect(item);
    let fight = catalog.items.category(item) == Some("combat");
    effect.filter(|_| fight).map_or(0, |effect| effect.hp_diff)
}

/// Every class walks the story and wears the best it has been given. A quest pays at its end, so
/// each level is judged with what the quests before gave.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_main_story_keeps_every_class_in_gear_and_potions() {
    let mut catalog = RuntimeCatalog::load(&journal_task_tests::gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let sold = sold_potion(&catalog);
    let mut faults = Vec::new();
    for class in 0..13 {
        let (mut held, mut exp) = (Vec::new(), 0);
        if class == REAPER {
            held.extend(REAPER_GEAR);
            exp = tera_assets::cumulative_exp(50, 0);
        }
        let level_of = |exp: i64| {
            let levels = 1..=tera_assets::max_level();
            let reached = |level: &i32| tera_assets::cumulative_exp(*level, 0) <= exp;
            levels.take_while(reached).last().unwrap()
        };
        let mut line = std::collections::BTreeMap::new();
        for quest in story(&catalog, class) {
            exp = exp.max(tera_assets::cumulative_exp(quest.min_level, 0));
            exp += kill_exp(&catalog, quest);
            let level = level_of(exp);
            if LEVELS.contains(&level) {
                let worn = SLOTS.map(|slot| {
                    let fits = |item: &&u32| {
                        let wearers = catalog.items.wearers(**item);
                        catalog.items.slot(**item) == Some(slot)
                            && catalog.items.fits_class(**item, class)
                            && wearers.level as i32 <= level
                    };
                    let pieces = held.iter().filter(fits);
                    let levels = pieces.filter_map(|&item| catalog.items.item_level(item));
                    levels.max().unwrap_or_default()
                });
                let given = held.iter().map(|&item| potion(&catalog, item)).max();
                let heals = given.unwrap_or_default().max(sold);
                let life = tera_assets::class_vitals(class, level).unwrap().0;
                let share = f64::from(heals) / life as f64;
                line.entry(level)
                    .or_insert_with(|| format!("{level}:{worn:?}:{share:.2}"));
                let at = format!("class {class} level {level} quest {}", quest.quest_id);
                if worn.iter().any(|&piece| level - piece > MOST_BEHIND) {
                    faults.push(format!("{at}: gear {worn:?}"));
                }
                if share < LEAST_POTION {
                    faults.push(format!("{at}: a potion heals {share:.2}"));
                }
            }
            // Some pay for a task in between, too.
            for reward in quest.rewards.iter().flatten() {
                exp += reward.exp;
                let own = reward.items.iter().filter(|item| {
                    let of = item.character_class;
                    of.is_none_or(|of| of == class)
                });
                held.extend(own.map(|item| item.item_id));
            }
            let granted = quest.tasks().iter().flat_map(|task| &task.granted_items);
            held.extend(granted.map(|item| item.item_id));
        }
        eprintln!(
            "class {class}: {}",
            line.into_values().collect::<Vec<_>>().join(" ")
        );
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
