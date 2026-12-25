// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_datacenter::{GivenAbnormality, SkillArea};

/// A shield, a rage, marks of two kinds, one that survives death and one that ends with skills
/// of category 1004, and one that takes 10,000 HP at its end.
const ABNORMALITIES: &str = r#"[
    {"Id":2060,"DurationMs":60000,"IsBuff":true,"Shield":100},
    {"Id":2061,"DurationMs":60000,"IsBuff":true,"Shield":400},
    {"Id":3,"DurationMs":60000,"IsBuff":true,"StatEffects":[{"Type":3,"Method":3,"Value":1.5}]},
    {"Id":10,"DurationMs":60000,"IsBuff":true,"Kind":77},
    {"Id":11,"DurationMs":60000,"IsBuff":true,"Kind":78},
    {"Id":12,"DurationMs":60000,"IsBuff":true,"KeptOnDeath":true},
    {"Id":21020,"DurationMs":60000,"IsBuff":true},
    {"Id":99002180,"DurationMs":1000,"HpOnEnd":{"Method":2,"Value":-10000.0,"OfMaximum":false}}]"#;

struct Pack {
    registry: NpcRegistry,
    catalog: Arc<RuntimeCatalog>,
}

impl Pack {
    /// Monsters 1, 2 and 3 at 0, 100 and 1,000 units, and a villager (4) at 50.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("abnormalities.json"), ABNORMALITIES).unwrap();
        let rules = directory.path().join("rules.json");
        let npcs: Vec<_> = [(1, 0), (2, 100), (3, 1_000), (4, 50)]
            .map(|(id, x)| {
                format!(
                    r#"{{"Npc":{{"HuntingZoneId":9,"TemplateId":{id}}},"MaxHp":1000,
                         "Spawns":[{{"ZoneId":5,"X":{x},"Y":0,"Z":0}}]}}"#
                )
            })
            .into();
        std::fs::write(&rules, format!(r#"{{"Npcs":[{}]}}"#, npcs.join(","))).unwrap();
        let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        catalog.load_gameplay_rules(&rules).unwrap();
        let catalog = Arc::new(catalog);
        let mut registry = NpcRegistry::default();
        registry.ensure_space(WorldSpace::Shared(5), &catalog);
        registry.catalog = Some(catalog.clone());
        // The stats of a common monster.
        for npc in registry.npcs.values_mut() {
            npc.template.attack = 100.0;
        }
        let mut pack = Self { registry, catalog };
        pack.npc(4).template.is_villager = true;
        pack
    }

    fn npc(&mut self, template: u32) -> &mut SpawnedNpc {
        let mut npcs = self.registry.npcs.values_mut();
        npcs.find(|npc| npc.template.key.template_id == template)
            .unwrap()
    }

    /// Monster 1 gives these with the areas of one targeting.
    fn give(&mut self, gifts: &[NpcGift]) {
        let asking: Vec<_> = gifts.iter().map(|gift| (gift.clone(), None)).collect();
        self.give_asking(1, &asking);
    }

    /// NPC `caster` gives these, each with what its area asks.
    fn give_asking(&mut self, caster: u32, gifts: &[(NpcGift, Option<TargetCondition>)]) {
        self.give_after(&[], caster, gifts);
    }

    /// The same, after they took off the `removals`.
    fn give_after(
        &mut self,
        removals: &[Removal],
        caster: u32,
        gifts: &[(NpcGift, Option<TargetCondition>)],
    ) {
        let now = Instant::now();
        let caster = self.npc(caster);
        let origin = caster.xyz;
        let due = gifts.iter().cloned().map(|(gift, asks)| Aftermath::Gift {
            due: Box::new(DueGift {
                at: now,
                gift,
                condition: asks.map(|asks| &*Box::leak(Box::new(asks))),
                removals: Box::leak(removals.into()),
                reached: Default::default(),
            }),
            origin,
            heading: 0,
        });
        caster.aftermath.extend(due);
        self.settle(now);
    }

    fn settle(&mut self, now: Instant) {
        let index = self.registry.snapshot(|_| true);
        self.registry
            .settle_aftermath(&Online::default(), &index, now);
    }

    /// The monsters and villagers that carry `abnormality`.
    fn holders(&self, abnormality: u32) -> Vec<u32> {
        let now = Instant::now();
        let mut holders: Vec<_> = self
            .registry
            .npcs
            .values()
            .filter(|npc| npc.running(now).any(|id| id == abnormality))
            .map(|npc| npc.template.key.template_id)
            .collect();
        holders.sort_unstable();
        holders
    }

    fn strike(&mut self, damage: i64) -> i64 {
        let id = self.npc(1).game_id;
        self.registry
            .apply_damage(WorldSpace::Shared(5), id, 1, damage)
            .unwrap();
        self.npc(1).hp
    }

    fn expire(&mut self, later: Duration) {
        let catalog = self.catalog.clone();
        self.npc(1).expire_abnormalities(
            &Online::default(),
            Instant::now() + later,
            Some(&catalog),
        );
    }
}

fn gift(abnormality_id: u32, side: OwnSide) -> NpcGift {
    NpcGift {
        delay_ms: 0,
        interval_ms: 0,
        until_ms: 0,
        targeting_id: 0,
        side,
        party: false,
        area: SkillArea {
            radius: 500.0,
            angle: 360.0,
            ..Default::default()
        },
        abnormalities: vec![GivenAbnormality {
            abnormality_id,
            landing: Default::default(),
        }],
        events: Vec::new(),
    }
}

#[test]
fn a_shield_takes_the_damage_until_it_breaks_or_expires() {
    let mut pack = Pack::new();
    pack.give(&[gift(2060, OwnSide::Caster)]);
    assert_eq!(pack.holders(2060), [1]);
    assert_eq!(pack.strike(60), 1_000);
    assert_eq!(pack.strike(60), 980);
    pack.expire(Duration::ZERO);
    assert!(pack.holders(2060).is_empty());

    // A new one is full again, and what is left of it goes when its time is up.
    pack.give(&[gift(2060, OwnSide::Caster)]);
    assert_eq!(pack.strike(10), 980);
    pack.expire(Duration::from_secs(61));
    assert!(pack.holders(2060).is_empty());
    assert_eq!(pack.strike(10), 970);
}

#[test]
fn an_ally_buff_reaches_the_monsters_in_its_area() {
    let mut pack = Pack::new();
    pack.give(&[gift(3, OwnSide::Allies)]);
    pack.give(&[gift(10, OwnSide::OtherAllies)]);
    // Neither the villager nor the monster too far away.
    assert_eq!(pack.holders(3), [1, 2]);
    assert_eq!(pack.holders(10), [2]);
    // The rage makes its hits stronger.
    let catalog = pack.catalog.clone();
    let mut attack = |template| {
        let sheet = pack.npc(template).stat_sheet(Instant::now(), &catalog);
        let attacker = crate::damage::Attacker::npc(9, 502, 1, 100.0, false);
        attacker.with_stats(&sheet).attack
    };
    assert_eq!((attack(1), attack(3)), (150.0, 100.0));

    // An area that takes one receiver takes the nearest.
    let mut nearest = gift(11, OwnSide::Allies);
    nearest.area.max_targets = 1;
    pack.give(&[nearest]);
    assert_eq!(pack.holders(11), [1]);

    // Villagers have a side of their own.
    pack.give_asking(4, &[(gift(12, OwnSide::Allies), None)]);
    assert_eq!(pack.holders(12), [4]);
}

#[test]
fn a_party_buff_reaches_the_members_of_the_party() {
    let mut pack = Pack::new();
    let member = |template_id| tera_datacenter::EventNpc {
        hunting_zone_id: 9,
        template_id,
    };
    let to_party = |id, side| NpcGift {
        party: true,
        ..gift(id, side)
    };
    // Without a party there is only the caster.
    pack.give(&[to_party(3, OwnSide::Allies)]);
    assert_eq!(pack.holders(3), [1]);
    pack.npc(1).template.behavior.party = Some(tera_datacenter::NpcParty {
        members: vec![member(1), member(2), member(3)],
        boss: None,
    });
    pack.give(&[to_party(10, OwnSide::OtherAllies)]);
    // 3 is too far away.
    assert_eq!(pack.holders(10), [2]);
}

#[test]
fn of_the_areas_of_one_targeting_the_first_that_takes_a_creature_counts() {
    let mut pack = Pack::new();
    let needs = |kind| TargetCondition {
        kinds: vec![kind],
        ..Default::default()
    };
    // The first area takes the caster and does nothing to it.
    let own = |id| gift(id, OwnSide::Caster);
    pack.give_asking(1, &[(own(3), Some(needs(77))), (own(10), None)]);
    assert!(pack.holders(3).is_empty() && pack.holders(10).is_empty());
    // One that looks at the mark before it takes somebody leaves the caster to the next.
    let early = TargetCondition {
        early: true,
        ..needs(77)
    };
    pack.give_asking(1, &[(own(3), Some(early.clone())), (own(10), None)]);
    assert!(pack.holders(3).is_empty());
    assert_eq!(pack.holders(10), [1]);
    pack.give_asking(1, &[(own(3), Some(early)), (own(11), None)]);
    assert_eq!(pack.holders(3), [1]);
    assert!(pack.holders(11).is_empty());
}

#[test]
fn gifts_ask_for_the_kinds_a_receiver_carries() {
    let asking = |kinds: &[i32], not_kinds: &[i32]| TargetCondition {
        kinds: kinds.into(),
        not_kinds: not_kinds.into(),
        ..Default::default()
    };
    for (condition, carried, wanted) in [
        (asking(&[77], &[]), None, false),
        (asking(&[77, 5], &[]), Some(10), true),
        (asking(&[77], &[78]), Some(10), true),
        (asking(&[], &[77]), Some(10), false),
        (asking(&[], &[77]), None, true),
    ] {
        let mut pack = Pack::new();
        if let Some(id) = carried {
            pack.give(&[gift(id, OwnSide::Caster)]);
        }
        let label = format!("{condition:?}");
        pack.give_asking(1, &[(gift(3, OwnSide::Caster), Some(condition))]);
        assert_eq!(!pack.holders(3).is_empty(), wanted, "{label}");
    }
}

#[test]
fn a_dead_caster_gives_nothing_more() {
    let mut pack = Pack::new();
    pack.strike(5_000);
    pack.give(&[gift(3, OwnSide::Allies)]);
    assert!(pack.holders(3).is_empty());
}

#[test]
fn walking_home_ends_what_does_not_survive_death() {
    let mut pack = Pack::new();
    for id in [2060, 12] {
        pack.give(&[gift(id, OwnSide::Caster)]);
    }
    pack.npc(1).leave_combat(&Online::default());
    pack.expire(Duration::ZERO);
    assert!(pack.holders(2060).is_empty());
    assert_eq!(pack.holders(12), [1]);
    // The shield went with it.
    assert_eq!(pack.strike(10), 990);
}

#[test]
fn a_reset_leaves_the_next_fight_alone() {
    let mut pack = Pack::new();
    // It went home with nothing, and with something that the next fight brings again.
    for before in [None, Some(10)] {
        if let Some(id) = before {
            pack.give(&[gift(id, OwnSide::Caster)]);
        }
        pack.npc(1).leave_combat(&Online::default());
        pack.give(&[gift(3, OwnSide::Caster)]);
        pack.expire(Duration::ZERO);
        assert_eq!(pack.holders(3), [1]);
        assert!(pack.holders(10).is_empty());
        pack.expire(Duration::ZERO);
        assert_eq!(pack.holders(3), [1]);
    }
}

#[test]
fn a_skill_takes_marks_off_before_it_gives_new_ones() {
    let mut pack = Pack::new();
    let mark = [(gift(10, OwnSide::Allies), None)];
    pack.give_after(&[], 1, &mark);
    let others = [(gift(3, OwnSide::OtherAllies), None)];
    let kind = |kind| Removal::Kind { kind, level: 99 };
    // Another kind, and one of a higher level, stay.
    for removal in [
        kind(78),
        Removal::Kind {
            kind: 77,
            level: -1,
        },
        Removal::Whole(11),
    ] {
        pack.give_after(&[removal], 1, &others);
        assert_eq!(pack.holders(10), [1, 2]);
    }
    // It takes them off those its area reaches, not off its caster here.
    pack.give_after(&[kind(77)], 1, &others);
    assert_eq!((pack.holders(10), pack.holders(3)), (vec![1], vec![2]));
    // An area that takes a kind off can give it anew.
    pack.give_after(&[kind(77)], 1, &mark);
    assert_eq!(pack.holders(10), [1, 2]);
    pack.give_after(&[Removal::Whole(10)], 1, &others);
    assert_eq!(pack.holders(10), [1]);
}

#[test]
fn a_targeting_with_an_id_reaches_each_once_per_cast() {
    let repeated = |targeting_id| NpcGift {
        interval_ms: 100,
        until_ms: 300,
        targeting_id,
        ..gift(10, OwnSide::OtherAllies)
    };
    for (id, times) in [(0, 4), (1, 1)] {
        let mut pack = Pack::new();
        let now = Instant::now();
        let due = DueGift::of((9, 1, 1), &[repeated(id)], now, |ms| ms);
        assert_eq!(due.len(), 4);
        let mut given = 0;
        for due in due.into_iter().rev() {
            let caster = pack.npc(1);
            caster.aftermath.push(Aftermath::Gift {
                origin: caster.xyz,
                heading: 0,
                due: Box::new(due),
            });
            pack.settle(now);
            given += usize::from(!pack.holders(10).is_empty());
            pack.npc(2).abnormalities.clear();
        }
        assert_eq!(given, times);
    }
}

#[test]
fn a_skill_can_take_a_single_stack() {
    let mut pack = Pack::new();
    pack.give(&[gift(10, OwnSide::Caster)]);
    pack.npc(1).abnormality_levels.insert(10, 3);
    let nothing = NpcGift {
        abnormalities: Vec::new(),
        ..gift(10, OwnSide::Caster)
    };
    for left in [vec![1], vec![1], vec![]] {
        pack.give_after(&[Removal::Stack(10)], 1, &[(nothing.clone(), None)]);
        assert_eq!(pack.holders(10), left);
    }
}

#[test]
fn a_skill_knows_what_it_takes_off() {
    // Valona's 3103 ends the mark that made her cast it.
    let marked = NpcGift {
        area: SkillArea {
            place: Some((1, 0)),
            ..Default::default()
        },
        ..gift(3, OwnSide::Caster)
    };
    let due = DueGift::all(
        (756, 1003, 3103),
        &marked,
        Instant::now(),
        |ms| ms,
        &Default::default(),
    );
    let removals: Vec<_> = due.flat_map(|due| due.removals).collect();
    let mark = Removal::Kind {
        kind: 45_615,
        level: 99,
    };
    assert_eq!(removals, [&mark]);
}

#[test]
fn the_end_of_an_old_shield_leaves_the_new_one() {
    let mut pack = Pack::new();
    pack.give(&[gift(2060, OwnSide::Caster)]);
    pack.give(&[gift(2061, OwnSide::Caster)]);
    let nothing = NpcGift {
        abnormalities: Vec::new(),
        ..gift(10, OwnSide::Caster)
    };
    pack.give_after(&[Removal::Whole(2060)], 1, &[(nothing, None)]);
    assert_eq!(pack.strike(300), 1000, "the pool of 400 is whole");
    assert_eq!(pack.strike(300), 800);
}

#[test]
fn who_comes_into_sight_is_told_what_a_monster_carries() {
    let mut pack = Pack::new();
    pack.give(&[gift(2060, OwnSide::Caster)]);
    let now = Instant::now();
    pack.npc(1).abnormalities.push((3, now));
    let catalog = pack.catalog.clone();
    let mut sees = std::collections::HashSet::new();
    let space = WorldSpace::Shared(5);
    let known = Default::default();
    let mut seen = |pack: &mut Pack| {
        let registry = &mut pack.registry;
        let near = registry.spawn_near(
            space,
            &catalog,
            [0.0; 3],
            &mut sees,
            &known,
            super::super::tests::anyone(),
        );
        near.spawned
            .into_iter()
            .flat_map(|npc| npc.abnormalities)
            .collect::<Vec<_>>()
    };
    let told = seen(&mut pack);
    assert_eq!(told.len(), 1, "not what is over");
    assert_eq!((told[0].Id, told[0].Stacks), (2060, 1));
    assert!((55_000..=60_000).contains(&told[0].Duration));
    assert!(seen(&mut pack).is_empty(), "only at first sight");
}

#[test]
fn some_abnormalities_end_with_the_skill() {
    let mut pack = Pack::new();
    for id in [21_020, 10] {
        pack.give(&[gift(id, OwnSide::Caster)]);
    }
    for (category, held) in [(1_012, vec![1]), (1_004, vec![])] {
        let ended = Aftermath::SkillEnded(vec![category]);
        pack.npc(1).aftermath.push(ended);
        pack.settle(Instant::now());
        assert_eq!(pack.holders(21_020), held);
    }
    assert_eq!(pack.holders(10), [1]);
}

#[test]
fn a_repeated_gift_comes_until_its_time_is_over() {
    let ms = |interval_ms, until_ms| {
        let gift = NpcGift {
            delay_ms: 100,
            interval_ms,
            until_ms,
            ..gift(3, OwnSide::Caster)
        };
        times(&gift).take(4).collect::<Vec<_>>()
    };
    assert_eq!(ms(0, 0), [100]);
    assert_eq!(ms(200, 500), [100, 300, 500]);
    assert_eq!(ms(200, 0), [100, 300, 500, 700]);
}

fn blow(skill_id: u32) -> tera_datacenter::NpcAttackSkill {
    let text = format!(r#"{{"SkillId":{skill_id},"TotalAtk":10.0,"DurationMs":1000}}"#);
    serde_json::from_str(&text).unwrap()
}

#[test]
fn an_npc_without_ai_keeps_the_enraged_versions_of_its_attacks_for_its_rage() {
    let mut pack = Pack::new();
    let npc = pack.npc(1);
    let mut picked = |skills: &[u32], harmless: u32, enraged: bool| {
        npc.attack_skills = skills.iter().map(|&id| blow(id)).collect();
        for skill in Arc::make_mut(&mut npc.attack_skills) {
            skill.motion_only = skill.skill_id == harmless;
        }
        npc.enraged_until = enraged.then(|| Instant::now() + Duration::from_secs(60));
        let turns = (0..8).filter_map(|turn| {
            npc.attacks_started = turn;
            Some(npc.select_attack(20.0, 150.0, None)?.skill_id)
        });
        turns.collect::<std::collections::BTreeSet<_>>()
    };
    // 1102 has no enraged version, 2105 is the version of nothing, and 3101 is another attack.
    let all = [1101, 1102, 2101, 2105, 3101];
    assert_eq!(picked(&all, 0, false), [1101, 1102, 2105, 3101].into());
    assert_eq!(picked(&all, 0, true), [1102, 2101, 2105, 3101].into());
    // Only one of the two hurts. The enraged blow of a roar still waits for the rage, and a
    // blow whose enraged version is a roar stays.
    let pair = [1101, 1103, 2103];
    assert_eq!(picked(&pair, 1103, false), [1101].into());
    assert_eq!(picked(&pair, 1103, true), [1101, 2103].into());
    assert_eq!(picked(&pair, 2103, true), [1101, 1103].into());
}

#[test]
fn an_npc_without_ai_blows_itself_up_only_if_it_has_nothing_else() {
    let mut pack = Pack::new();
    let catalog = pack.catalog.clone();
    let skill = |skill_id: u32, gifts: Vec<NpcGift>| {
        let mut skill = blow(skill_id);
        skill.gifts = gifts;
        skill
    };
    let explosion = vec![gift(99_002_180, OwnSide::Caster)];
    let npc = pack.npc(1);
    npc.attack_skills = vec![skill(1, Vec::new()), skill(2, explosion)].into();
    npc.suicides = suicides(&npc.attack_skills, npc.max_hp, &catalog);
    assert_eq!(npc.suicides, [2]);
    // 10,000 HP are not all somebody stronger has.
    assert!(suicides(&npc.attack_skills, 10_001, &catalog).is_empty());
    let mut picked = Vec::new();
    for turn in 0..3 {
        npc.attacks_started = turn;
        picked.push(npc.select_attack(20.0, 150.0, None).unwrap().skill_id);
    }
    assert_eq!(picked, [1, 1, 1]);
    npc.attack_skills = npc.attack_skills[1..].into();
    assert_eq!(npc.select_attack(20.0, 150.0, None).unwrap().skill_id, 2);
}

/// One that is back for a quest helps nobody of the dungeon, and gets no help from there.
#[test]
fn a_buff_stays_on_the_side_of_the_fight_for_a_quest() {
    let mut pack = Pack::new();
    let back = pack.npc(1);
    back.encore = Some(back.template.key);
    pack.give(&[gift(3, OwnSide::Allies)]);
    pack.give_asking(2, &[(gift(10, OwnSide::Allies), None)]);
    assert_eq!((pack.holders(3), pack.holders(10)), (vec![1], vec![2]));
}
