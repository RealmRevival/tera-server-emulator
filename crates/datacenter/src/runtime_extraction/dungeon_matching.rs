// SPDX-License-Identifier: AGPL-3.0-only
//! The dungeons, compositions and class roles of the instance matching window.

use super::*;
use crate::cache::{ClassRole, Composition, DungeonMatching, MatchRole, MatchedDungeon};

pub(super) fn dungeon_matching(doc: &Document) -> io::Result<DungeonMatching> {
    let mut coins = HashMap::new();
    for sheet in sheets(doc, "DungeonConstraint")? {
        for list in doc.children(sheet)? {
            for row in doc.children(list)? {
                let row = fields(doc, Some(row))?;
                coins.insert(
                    row.integer("continentId", 0),
                    row.integer("requiredActPoint", 0),
                );
            }
        }
    }
    let mut matching = DungeonMatching::default();
    for sheet in sheets(doc, "DungeonMatching")? {
        for entry in doc.children(sheet)? {
            match doc.name(entry)?.as_str() {
                "Dungeon" => {
                    let row = fields(doc, Some(entry))?;
                    let id = row.integer("id", 0);
                    matching.dungeons.push(MatchedDungeon {
                        id,
                        composition: row.integer("matchingRoleId", 0),
                        min_level: row.integer("dungeonMinLevel", 0),
                        max_level: row.integer("dungeonMaxLevel", 0),
                        min_item_level: row.decimal("minItemLevel").unwrap_or_default() as f32,
                        coins: coins.get(&id).copied().unwrap_or(0),
                    });
                }
                "ClassPosition" => {
                    for class in doc.children(entry)? {
                        class_roles(&fields(doc, Some(class))?, &mut matching.class_roles);
                    }
                }
                _ => {}
            }
        }
    }
    for sheet in sheets(doc, "MatchRole")? {
        for role in doc.children(sheet)? {
            // Battlegrounds of two unlike teams have `BlueTeamRoleData` and `RedTeamRoleData`.
            let Some(data) = first_child(doc, Some(role), "RoleData")? else {
                continue;
            };
            let (role, data) = (fields(doc, Some(role))?, fields(doc, Some(data))?);
            let counts = |end: &str| {
                ["tanker", "dealer", "healer"].map(|name| data.number(&format!("{name}{end}")))
            };
            matching.compositions.push(Composition {
                id: role.integer("id", 0),
                members: data.number("totalUser"),
                least: counts("Min"),
                most: counts("Max"),
                free: role.integer("changeRoleId", 0),
            });
        }
    }
    Ok(matching)
}

/// The up to three roles of a class. The same role may be named twice.
fn class_roles(row: &Attributes, roles: &mut Vec<ClassRole>) {
    let Some(class) = class_index(row.text("name")) else {
        return;
    };
    let mut known = Vec::new();
    for position in ["default", "second", "third"] {
        let Some(role) = MatchRole::from_client(row.integer(&format!("{position}Position"), -1))
        else {
            continue;
        };
        if !known.contains(&role) {
            known.push(role);
            let level = row.integer(&format!("{position}PositionLevel"), 0);
            roles.push(ClassRole { class, role, level });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        combat_skills::tests::{Tree, planted},
        *,
    };

    #[test]
    fn the_window_gets_its_dungeons_compositions_and_class_roles() {
        let leaf = |name, attrs| Tree(name, attrs, vec![]);
        let dungeon = vec![
            ("id", "9920"),
            ("matchingRoleId", "17"),
            ("dungeonMinLevel", "70"),
            ("dungeonMaxLevel", "70"),
            ("minItemLevel", "456.5"),
        ];
        let berserker = vec![
            ("name", "Berserker"),
            ("defaultPosition", "1"),
            ("secondPosition", "0"),
            ("secondPositionLevel", "65"),
            ("thirdPosition", "1"),
        ];
        let five = vec![
            ("totalUser", "5"),
            ("tankerMin", "1"),
            ("tankerMax", "1"),
            ("dealerMin", "1"),
            ("dealerMax", "3"),
            ("healerMin", "1"),
            ("healerMax", "1"),
        ];
        let doc = planted(vec![
            Tree(
                "DungeonMatching",
                vec![],
                vec![
                    leaf("Dungeon", dungeon),
                    Tree("ClassPosition", vec![], vec![leaf("Class", berserker)]),
                ],
            ),
            Tree(
                "DungeonConstraint",
                vec![],
                vec![Tree(
                    "ConstraintList",
                    vec![],
                    vec![leaf(
                        "Constraint",
                        vec![("continentId", "9920"), ("requiredActPoint", "265")],
                    )],
                )],
            ),
            Tree(
                "MatchRole",
                vec![],
                vec![
                    Tree(
                        "Role",
                        vec![("id", "17"), ("changeRoleId", "24")],
                        vec![leaf("RoleData", five)],
                    ),
                    Tree(
                        "Role",
                        vec![("id", "14")],
                        vec![leaf("BlueTeamRoleData", vec![])],
                    ),
                ],
            ),
        ]);
        let matching = dungeon_matching(&doc).unwrap();
        assert_eq!(
            matching.dungeons,
            [MatchedDungeon {
                id: 9920,
                composition: 17,
                min_level: 70,
                max_level: 70,
                min_item_level: 456.5,
                coins: 265,
            }]
        );
        assert_eq!(
            matching.compositions,
            [Composition {
                id: 17,
                members: 5,
                least: [1, 1, 1],
                most: [1, 3, 1],
                free: 24,
            }]
        );
        assert_eq!(
            matching.class_roles,
            [
                ClassRole {
                    class: 3,
                    role: MatchRole::Damage,
                    level: 0
                },
                ClassRole {
                    class: 3,
                    role: MatchRole::Tank,
                    level: 65
                },
            ]
        );
    }
}
