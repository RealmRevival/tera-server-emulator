// SPDX-License-Identifier: AGPL-3.0-only
//! Build the manual playtest register. Only a human can record a pass.
use emu_reporting::manual::{Cases, Labels, Result, add, tsv, valid};
use std::{collections::BTreeMap, fs, path::Path};

fn render(labels: &Labels, dir: &Path, cases: Cases, command: &str) -> Result<()> {
    emu_reporting::manual::render(
        dir,
        cases,
        command,
        "from the local GF catalog, data/extracted-115/image.dat and world tables",
        |group, key| lookup(labels, group, key),
    )
}
fn main() -> Result<()> {
    std::env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    let mut c = Cases::new();
    for (group, checks) in [
        (
            "Session",
            "Create a character|Reject duplicate name|Delete a character|Return to character select|Reconnect after network loss|Restore position on login|Restart server and restore character|Switch channels|Log out during combat",
        ),
        (
            "Social",
            "Local chat|Whisper|Party chat|Guild chat|Invite a friend|Remove a friend|Block a player|Create guild|Invite guild member|Promote member|Leave guild|Disband guild|Send mail|Claim attachment once|Trade accept|Trade cancel|Reject trade with full bag",
        ),
        (
            "Party",
            "Invite|Reject invitation|Transfer leadership|Kick member|Leave group|Reconnect member|Share XP|Share quest credit|Distribute loot once|Observe movement on second client|Isolate simultaneous dungeon groups",
        ),
        (
            "Inventory",
            "Split stack|Merge stacks|Move slot|Equip|Unequip|Repair|Buy|Sell|Buy back|Reject purchase without funds|Deposit in storage|Withdraw from storage|Reject duplicate claim|Persist quick slots|Reject full bag overflow|Dismantle|Enchant|Bind item",
        ),
        (
            "Combat",
            "Miss|Critical hit|Block|Interrupt cast|Stun|Knockdown|Recover|Die|Revive|Restore health|Restore mana|Apply buff|Expire buff|Cleanse debuff|Reset encounter on wipe|Observe peer attack animation|Duel start|Duel end",
        ),
        (
            "Launcher",
            "Save settings|Restore settings|Start local server|Stop local server|Join LAN host|Report unreachable host|Launch client|Reconnect after restart",
        ),
    ] {
        for check in checks.split('|') {
            add(
                &mut c,
                group,
                check,
                &["Verify expected client and server state"],
            );
        }
    }
    if std::env::args().nth(1).as_deref() == Some("--summary") {
        c.clear();
    } else {
        populate(&mut c)?;
    }
    render(
        &if c.is_empty() {
            Labels::new()
        } else {
            labels()?
        },
        Path::new("docs/manual"),
        c,
        "cargo run --locked -p tera-datacenter --example manual",
    )
}

#[test]
fn human_pass_survives_insertion_and_missing_source() -> Result<()> {
    let path = std::env::temp_dir().join(format!(
        "{}-manual-{}",
        env!("CARGO_PKG_NAME"),
        std::process::id()
    ));
    fs::create_dir(&path)?;
    let mut c = Cases::new();
    add(&mut c, "Session", 2, &["Finish"]);
    render(&Labels::new(), &path, c, "test")?;
    let page = path.join("Session/0001.md");
    fs::write(&page, fs::read_to_string(&page)?.replace("[ ]", "[X]"))?;
    let mut c = Cases::new();
    add(&mut c, "Session", 1, &["Finish"]);
    render(&Labels::new(), &path, c, "test")?;
    let text = fs::read_to_string(page)?;
    assert!(text.contains("[x] `2` Finish") && text.contains("[ ] `1` Finish"));
    fs::remove_dir_all(path)?;
    Ok(())
}

fn populate(c: &mut Cases) -> Result<()> {
    use serde_json::Value;
    let table = |name: &str| -> Result<Value> {
        Ok(serde_json::from_reader(std::io::BufReader::new(
            fs::File::open(format!("data/game_data/{name}.json"))?,
        ))?)
    };
    for q in table("quests")?.as_array().ok_or("Missing quests")? {
        let id = q["QuestId"].as_u64().ok_or("Missing quest ID")?;
        add(
            c,
            "Quests",
            id,
            &[
                "Accept and open journal",
                "Turn in and verify rewards",
                "Restore progress after relog",
            ],
        );
        for t in q["Tasks"].as_array().ok_or("Missing tasks")? {
            add(
                c,
                "Quest-steps",
                format!("{id}/{}", t["Id"]),
                &["Complete objective and check tracker"],
            );
        }
    }
    for t in table("unsupported_quests")?
        .as_array()
        .ok_or("Missing candidates")?
    {
        add(
            c,
            "Quest-steps",
            format!("{}/{}", t["quest_id"], t["task_id"]),
            &["Complete objective and check tracker"],
        );
    }
    let mut classes = BTreeMap::new();
    tsv(
        &format!(
            "assets/game/{}",
            tera_assets::tables::CLASS_SKILLS_CATALOG.path
        ),
        |r| {
            classes.insert(r[0].to_owned(), r[1].to_owned());
            add(
                c,
                "Classes",
                r[1],
                &[
                    "Creation",
                    "Starting equipment",
                    "Resource recovery",
                    "Basic attack",
                    "Defensive action",
                    "Class mechanic",
                    "Party role",
                    "Level up",
                    "Skill bar after relog",
                ],
            );
        },
    )?;
    for (class, skills) in table("class_skills")?
        .as_object()
        .ok_or("Missing classes")?
    {
        let name = classes.get(class).map_or("Common", String::as_str);
        for skill in skills.as_array().ok_or("Missing grants")? {
            add(
                c,
                &format!("Skills-{name}"),
                &skill["SkillId"],
                &[
                    "Learn at required level",
                    "Verify effect",
                    "Check costs and cooldown where applicable",
                ],
            );
        }
    }
    for (file, group, field, action) in [
        (
            "achievements",
            "Achievements",
            "Id",
            "Meet conditions and verify credit",
        ),
        (
            "crafting_recipes",
            "Crafting",
            "Id",
            "Verify ingredients and output",
        ),
        ("crests", "Glyphs", "Id", "Apply and verify effect"),
        (
            "pegasus_routes",
            "Travel",
            "PathId",
            "Fly and verify arrival",
        ),
        (
            "work_objects",
            "Work-objects",
            "TemplateId",
            "Interact and verify world state",
        ),
        (
            "item_use",
            "Item-use",
            "TemplateId",
            "Check allowed use and resulting state",
        ),
    ] {
        for row in table(file)?.as_array().ok_or("Invalid table")? {
            add(c, group, row[field].as_u64().ok_or(field)?, &[action]);
        }
    }
    tsv("data/game_data/npcs.tsv", |r| {
        add(
            c,
            "NPCs",
            format!("{}/{}", r[0], r[1]),
            &["Verify spawn and interaction or combat"],
        )
    })?;
    tsv(
        &format!(
            "assets/world/{}",
            tera_datacenter::world_tables::layout::path("dungeonEvents")?
        ),
        |r| {
            add(
                c,
                "Dungeon-zones",
                r[7],
                &[
                    "Entry",
                    "Party visibility",
                    "Encounter triggers",
                    "Clear",
                    "Rewards",
                    "Reset",
                ],
            );
            if !r[5].is_empty() {
                add(
                    c,
                    "Encounter-phases",
                    format!("{}/{}/{}%", r[7], r[5], r[6]),
                    &["Trigger phase once at threshold"],
                );
            }
        },
    )?;
    for (id, action) in [
        (7, "Clear markers without node respawn"),
        (18, "Show quest rewards once"),
        (20, "Show Sticky Grass correctly on receipt"),
        (21, "Keep Anya and Zo-Zo visible as required"),
        (24, "Show Shadetree dialogue balloons"),
        (25, "Emun joins combat"),
        (26, "Verify Lancer combo effects"),
        (27, "Trigger Predator low HP phase"),
        (28, "Verify Predator and Walgrey XP"),
        (29, "Open Emun's Note"),
        (30, "Keep Bertell available"),
        (31, "Soldiers engage enemies"),
        (32, "Keep Deplen prone on re-entry"),
        (33, "Use Flare and summon rescuers"),
    ] {
        add(c, "Regressions", id, &[action]);
    }
    Ok(())
}
use tera_datacenter::{Document, Value};
fn labels() -> Result<Labels> {
    let doc = Document::parse(fs::read("data/extracted-115/image.dat")?)?;
    let mut labels = Labels::new();
    let mut names = BTreeMap::new();
    let classes = [
        "Warrior",
        "Lancer",
        "Slayer",
        "Berserker",
        "Sorcerer",
        "Archer",
        "Priest",
        "Mystic",
        "Reaper",
        "Gunner",
        "Brawler",
        "Ninja",
        "Valkyrie",
    ];
    for sheet in doc.children(doc.root()?)? {
        let n = doc.name(sheet)?;
        let Some(kind) = n.strip_prefix("StrSheet_") else {
            continue;
        };
        if !matches!(
            kind,
            "Quest"
                | "Item"
                | "Dungeon"
                | "Achievement"
                | "Crest"
                | "Creature"
                | "UserSkill"
                | "Region"
                | "HuntingZone"
        ) {
            continue;
        }
        for row in doc.children(sheet)? {
            let fields = doc.attributes(row)?;
            let Some(id) = number(&fields, "id") else {
                continue;
            };
            if kind == "Creature" {
                for npc in doc.children(row)? {
                    let attrs = doc.attributes(npc)?;
                    if let Some(t) = number(&attrs, "templateId") {
                        let name = text(&attrs, "name");
                        if valid(name) {
                            labels.insert(("NPCs".into(), format!("{id}/{t}")), name.into());
                        }
                    }
                }
                continue;
            }
            let name = text(
                &fields,
                if matches!(kind, "Crest" | "UserSkill") {
                    "name"
                } else {
                    "string"
                },
            );
            if !valid(name) {
                continue;
            }
            if kind == "UserSkill" {
                let class = text(&fields, "class").to_ascii_lowercase();
                let class = [
                    "warrior",
                    "lancer",
                    "slayer",
                    "berserker",
                    "sorcerer",
                    "archer",
                    "priest",
                    "elementalist",
                    "soulless",
                    "engineer",
                    "fighter",
                    "assassin",
                    "glaiver",
                ]
                .iter()
                .position(|v| *v == class)
                .map_or("Common", |i| classes[i]);
                labels
                    .entry((format!("Skills-{class}"), id.to_string()))
                    .or_insert_with(|| name.into());
            } else {
                names
                    .entry((kind.to_string(), id))
                    .or_insert_with(|| name.to_string());
            }
        }
    }
    for ((kind, id), name) in &names {
        let (group, key) = match kind.as_str() {
            "Quest" if id % 1000 == 1 => ("Quests", id / 1000),
            "Item" => ("Item-use", *id),
            "Dungeon" => ("Dungeon-zones", *id),
            "Achievement" if id % 1000 == 1 => ("Achievements", id / 1000),
            "Crest" => ("Glyphs", *id),
            _ => continue,
        };
        labels.insert((group.into(), key.to_string()), name.clone());
    }
    for (file, group, key, field, kind) in [
        ("crafting_recipes", "Crafting", "Id", "ResultItemId", "Item"),
        (
            "pegasus_routes",
            "Travel",
            "PathId",
            "DestinationRegionId",
            "Region",
        ),
        (
            "work_objects",
            "Work-objects",
            "TemplateId",
            "QuestId",
            "Quest",
        ),
    ] {
        let data: serde_json::Value =
            serde_json::from_slice(&fs::read(format!("data/game_data/{file}.json"))?)?;
        for r in data.as_array().ok_or("Missing rows")? {
            let Some(mut id) = r[field].as_u64() else {
                continue;
            };
            if kind == "Quest" {
                id = id * 1000 + 1;
            }
            if let Some(name) = names.get(&(kind.into(), id as u32)) {
                labels.insert((group.into(), r[key].to_string()), name.clone());
            }
        }
    }
    tsv(
        &format!(
            "assets/world/{}",
            tera_datacenter::world_tables::layout::path("dungeonEvents")?
        ),
        |r| {
            if let Some(zone) = labels.get(&("Dungeon-zones".into(), r[7].into())) {
                let actor = labels
                    .get(&("NPCs".into(), format!("{}/{}", r[4], r[5])))
                    .map_or("Encounter", String::as_str);
                let label = format!("{zone} / {actor} at {}% HP", r[6]);
                labels.insert(
                    (
                        "Encounter-phases".into(),
                        format!("{}/{}/{}%", r[7], r[5], r[6]),
                    ),
                    label,
                );
            }
        },
    )?;
    Ok(labels)
}
fn number(fields: &[(String, Value)], key: &str) -> Option<u32> {
    fields.iter().find_map(|(k, v)| match v {
        Value::Integer(i) if k == key => Some(*i),
        _ => None,
    })
}
fn text<'a>(fields: &'a [(String, Value)], key: &str) -> &'a str {
    fields
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if k == key => Some(s.as_str()),
            _ => None,
        })
        .unwrap_or_default()
}
fn lookup(labels: &Labels, group: &str, key: &str) -> Option<String> {
    if group == "Quest-steps" {
        let (q, t) = key.split_once('/')?;
        return Some(format!(
            "{} / Step {t:0>2}",
            labels.get(&("Quests".into(), q.into()))?
        ));
    }
    if group == "Regressions" {
        return Some("Stepstone".into());
    }
    if group == "Classes" {
        return Some(key.into());
    }
    labels.get(&(group.into(), key.into())).cloned()
}

#[test]
fn label_changes_preserve_only_the_matching_action() -> Result<()> {
    let path = std::env::temp_dir().join(format!(
        "{}-rename-{}",
        env!("CARGO_PKG_NAME"),
        std::process::id()
    ));
    fs::create_dir(&path)?;
    let mut c = Cases::new();
    add(&mut c, "Quests", "Q", &["Accept", "Finish"]);
    let mut labels = Labels::new();
    let key = ("Quests".to_string(), "Q".to_string());
    labels.insert(key.clone(), "First name".into());
    render(&labels, &path, c.clone(), "test")?;
    let page = path.join("Quests/0001.md");
    fs::write(
        &page,
        fs::read_to_string(&page)?.replacen("- [ ]", "- [x]", 1),
    )?;
    labels.insert(key, "Second name".into());
    render(&labels, &path, c, "test")?;
    render(&Labels::new(), &path, Cases::new(), "test")?;
    let text = fs::read_to_string(page)?;
    assert!(
        fs::read_to_string(path.join("Quests/README.md"))?
            .contains("[`Second name`](0001.md) (1/2)")
    );
    assert!(!text.contains("First name"));
    assert!(text.contains("[x] `Second name` Accept") && text.contains("[ ] `Second name` Finish"));
    assert!(fs::read_to_string(path.join("coverage.md"))?.contains("| Quests | 2 | 2 | 0 |"));
    fs::remove_dir_all(path)?;
    Ok(())
}
