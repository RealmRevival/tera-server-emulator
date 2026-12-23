// SPDX-License-Identifier: AGPL-3.0-only
//! Vanguard requests from `EventMatching`, with the levels of their quests.

use std::{collections::HashMap, io};

use crate::{
    Document, Element, PayKind, RequestKind, RequestLetter, RequestLimits, RequestPay,
    RequestPlace, VanguardRequest, VanguardRules, WeeklyBonus, cache::QuestItemAmount,
};

use super::{Attributes, fields, first_child, quests::Node, read_position, rows, sheets};

pub(crate) fn vanguard(doc: &Document) -> io::Result<VanguardRules> {
    let levels = quest_levels(doc)?;
    let mut texts = HashMap::new();
    rows(doc, "StrSheet_EventMatching", |row| {
        texts.insert(row.integer("id", 0), row.text("string").to_owned());
    })?;
    let mut rules = VanguardRules::default();
    for sheet in sheets(doc, "DungeonConstraint")? {
        for list in doc.children(sheet)? {
            for entry in doc.children(list)? {
                let attrs = fields(doc, Some(entry))?;
                let coins = attrs.integer("requiredActPoint", 0);
                if coins > 0 {
                    let continent = attrs.integer("continentId", 0);
                    rules.entry_coins.insert(continent, coins);
                }
            }
        }
    }
    for sheet in sheets(doc, "EventMatching")? {
        let attrs = fields(doc, Some(sheet))?;
        rules.from_level = attrs.integer("beginLevel", 0);
        rules.reputation = attrs.integer("npcGuildId", 0);
        for part in doc.children(sheet)? {
            match doc.name(part)?.as_str() {
                "AdditionalReward" => {
                    let attrs = fields(doc, Some(part))?;
                    rules.reset_weekday = weekday(attrs.text("resetDay"))?;
                    for band in doc.children(part)? {
                        rules.bonus_letter = letter(&fields(doc, Some(band))?, &texts);
                        rules.weekly_bonuses.push(weekly_bonus(doc, band)?);
                    }
                }
                "CompleteLimitPerDay" => {
                    for band in doc.children(part)? {
                        let attrs = fields(doc, Some(band))?;
                        rules.limits.push(RequestLimits {
                            min_level: attrs.integer("minLevel", 0),
                            max_level: attrs.integer("maxLevel", 0),
                            total: attrs.integer("common", 0),
                            dungeons: attrs.integer("dungeon", 0),
                            battlegrounds: attrs.integer("battleField", 0),
                            fields: attrs.integer("field", 0),
                        });
                    }
                }
                "EventGroup" => {
                    let full_pay = fields(doc, Some(part))?.flag("isSpecialCompensation");
                    for event in doc.children(part)? {
                        if let Some(list) = first_child(doc, Some(event), "CompensationList")? {
                            // The same for all of them.
                            rules.pay_letter = letter(&fields(doc, Some(list))?, &texts);
                        }
                        rules
                            .requests
                            .extend(request(doc, event, full_pay, &levels)?);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(rules)
}

/// The mail that a list of rewards names, with its texts (`@EventMatching:` and an ID).
fn letter(list: &Attributes, texts: &HashMap<i32, String>) -> RequestLetter {
    let text = |name| {
        let reference = list.text(name).trim_start_matches("@EventMatching:");
        let id = reference.parse::<i32>().ok();
        id.and_then(|id| texts.get(&id))
            .cloned()
            .unwrap_or_default()
    };
    RequestLetter {
        sender: text("mailSender"),
        title: text("mailTitle"),
        body: text("mailBody"),
    }
}

/// Days from Monday.
fn weekday(name: &str) -> io::Result<i64> {
    const DAYS: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let day = DAYS.iter().position(|day| name.eq_ignore_ascii_case(day));
    day.map(|day| day as i64).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("EventMatching: unknown reset day '{name}'"),
        )
    })
}

/// Lowest, highest and "over" level (`초과레벨`) of each quest that has any.
fn quest_levels(doc: &Document) -> io::Result<HashMap<i32, [i32; 3]>> {
    let mut levels = HashMap::new();
    for sheet in sheets(doc, "Quest")? {
        let quest = Node::new(doc, sheet);
        let bounds = quest.child("Header")?.child("수행조건")?;
        let bounds = [
            bounds.number_at("최소레벨")?,
            bounds.number_at("최대레벨")?,
            bounds.number_at("초과레벨")?,
        ];
        if let Some(id) = quest.number("id")?
            && bounds != [0; 3]
        {
            levels.insert(id, bounds);
        }
    }
    Ok(levels)
}

fn weekly_bonus(doc: &Document, band: Element<'_>) -> io::Result<WeeklyBonus> {
    let attrs = fields(doc, Some(band))?;
    let mut bonus = WeeklyBonus {
        min_level: attrs.integer("minLevel", 0),
        max_level: attrs.integer("maxLevel", 0),
        goal: attrs.integer("completeCount", 0),
        items: Vec::new(),
    };
    for pay in pay(doc, band)? {
        // Nothing but items is authored here.
        if pay.kind == PayKind::Item {
            bonus.items.push(QuestItemAmount {
                item_id: pay.item_id,
                amount: pay.amount as i32,
            });
        }
    }
    Ok(bonus)
}

fn pay(doc: &Document, list: Element<'_>) -> io::Result<Vec<RequestPay>> {
    let mut entries = Vec::new();
    for entry in doc.children(list)? {
        let attrs = fields(doc, Some(entry))?;
        let kind = match attrs.text("type") {
            "item" => PayKind::Item,
            "money" => PayKind::Money,
            "exp" => PayKind::Exp,
            "reputationPoint" => PayKind::Reputation,
            "skillPolishingExp" => PayKind::SkillPolishingExp,
            "epExp" => PayKind::ElitePointExp,
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("EventMatching: unknown reward '{other}'"),
                ));
            }
        };
        entries.push(RequestPay {
            kind,
            item_id: attrs.number("templateId"),
            amount: i64::from(attrs.number("amount")),
            reputation: attrs.integer("npcGuildId", 0),
        });
    }
    Ok(entries)
}

fn request(
    doc: &Document,
    event: Element<'_>,
    full_pay: bool,
    levels: &HashMap<i32, [i32; 3]>,
) -> io::Result<Option<VanguardRequest>> {
    let attrs = fields(doc, Some(event))?;
    if !attrs.flag("active") {
        return Ok(None);
    }
    let kind = match attrs.text("type") {
        "Field" => RequestKind::Field,
        "Dungeon" => RequestKind::Dungeon,
        "SoloDungeon" => RequestKind::SoloDungeon,
        "BattleField" => RequestKind::Battleground,
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("EventMatching: unknown request type '{other}'"),
            ));
        }
    };
    let mut places = Vec::new();
    if let Some(targets) = first_child(doc, Some(event), "TargetList")? {
        for target in doc.children(targets)? {
            let attrs = fields(doc, Some(target))?;
            let zone_id = attrs.integer("teleportContinentId", 0);
            let mut parts = attrs.text("teleportPos").split(',');
            if let Some([x, y, z]) = read_position(&mut parts).filter(|_| zone_id > 0) {
                places.push(RequestPlace {
                    id: attrs.integer("id", 0),
                    zone_id,
                    x,
                    y,
                    z,
                });
            }
        }
    }
    let mut paid = Vec::new();
    if let Some(list) = first_child(doc, Some(event), "CompensationList")? {
        paid = pay(doc, list)?;
    }
    let quest_id = attrs.integer("questId", 0);
    let [min_level, max_level, keep_level] = levels.get(&quest_id).copied().unwrap_or_default();
    Ok(Some(VanguardRequest {
        id: attrs.integer("id", 0),
        kind,
        quest_id,
        category: attrs.integer("categoryId", 0),
        full_pay,
        repeats: attrs.flag("repeat"),
        item_level: attrs.decimal("requiredItemLevel").unwrap_or(0.0) as f32,
        min_level,
        max_level,
        keep_level,
        places,
        pay: paid,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StringTable, Value};
    use Value::{Bool, Float, Integer, Text};

    struct Row(&'static str, Vec<(&'static str, Value)>, Vec<Row>);

    fn text(text: &str) -> Value {
        Text(text.into())
    }

    /// Strings and where each of them starts.
    #[derive(Default)]
    struct Texts(Vec<u8>);

    impl Texts {
        fn add(&mut self, text: &str) -> u32 {
            let start = self.0.len() as u32 / 2;
            let units = text.encode_utf16().chain([0]);
            self.0.extend(units.flat_map(u16::to_le_bytes));
            start
        }
    }

    /// A document with the children of one element next to each other.
    fn document(root: Row) -> Document {
        let (mut names, mut strings) = (Texts::default(), Texts::default());
        let mut addresses: Vec<u32> = Vec::new();
        let mut name = |text: &str| {
            addresses.push(names.add(text) << 16);
            addresses.len() as u32
        };
        let mut elements: Vec<u32> = Vec::new();
        let mut attributes: Vec<u32> = Vec::new();
        let mut waiting = std::collections::VecDeque::from([root]);
        let mut placed = 1;
        while let Some(Row(tag, attrs, children)) = waiting.pop_front() {
            elements.extend([
                name(tag),
                attrs.len() as u32 | (children.len() as u32) << 16,
                (attributes.len() as u32 / 3) << 16,
                0,
                placed << 16,
                0,
            ]);
            placed += children.len() as u32;
            waiting.extend(children);
            for (key, value) in attrs {
                let (kind, raw) = match value {
                    Integer(value) => (1, value),
                    Float(value) => (2, value.to_bits()),
                    Bool(value) => (5, value.into()),
                    Text(text) => (3, strings.add(&text) << 16),
                };
                attributes.extend([name(key) | kind << 16, raw, 0]);
            }
        }
        let mut bytes = Vec::new();
        let mut part = |part: Vec<u8>| {
            let start = bytes.len();
            bytes.extend(part);
            start..bytes.len()
        };
        let words = |words: Vec<u32>| words.into_iter().flat_map(u32::to_le_bytes).collect();
        let elements = part(words(elements));
        let attributes = part(words(attributes));
        let names = StringTable {
            segments: vec![part(names.0)],
            addresses: part(words(addresses)),
        };
        let strings = StringTable {
            segments: vec![part(strings.0)],
            addresses: 0..0,
        };
        Document {
            bytes,
            version: 1,
            elements: vec![elements],
            attributes: vec![attributes],
            names,
            strings,
        }
    }

    fn paid(kind: &str, item: u32, amount: u32) -> Row {
        let attrs = vec![
            ("type", text(kind)),
            ("templateId", Integer(item)),
            ("amount", Integer(amount)),
            ("npcGuildId", Integer(609)),
        ];
        Row("Compensation", attrs, vec![])
    }

    fn sheets_of_the_client(reward: &str) -> Document {
        let letter = || {
            vec![
                ("mailSender", text("@EventMatching:1")),
                ("mailTitle", text("@EventMatching:2")),
                ("mailBody", text("@EventMatching:3")),
            ]
        };
        let string = |id, string| {
            let attrs = vec![("id", Integer(id)), ("string", text(string))];
            Row("String", attrs, vec![])
        };
        let mut weekly = letter();
        weekly.extend([
            ("minLevel", Integer(20)),
            ("maxLevel", Integer(37)),
            ("completeCount", Integer(16)),
        ]);
        let place = |zone, position| {
            let attrs = vec![
                ("id", Integer(3)),
                ("teleportContinentId", Integer(zone)),
                ("teleportPos", text(position)),
            ];
            Row("Target", attrs, vec![])
        };
        let hunt = Row(
            "Event",
            vec![
                ("id", Integer(800030)),
                ("type", text("Field")),
                ("active", Bool(true)),
                ("questId", Integer(800030)),
                ("categoryId", Integer(7)),
                ("repeat", Bool(true)),
                ("requiredItemLevel", Float(48.0)),
            ],
            vec![
                Row(
                    "CompensationList",
                    letter(),
                    vec![paid(reward, 20000001, 11906), paid("item", 98309, 1)],
                ),
                Row(
                    "TargetList",
                    vec![],
                    vec![place(7001, "107906,16551,2712.5"), place(0, "")],
                ),
            ],
        );
        let retired = Row(
            "Event",
            vec![("id", Integer(5)), ("active", Bool(false))],
            vec![],
        );
        let limits = ["common", "dungeon", "battleField", "field"];
        let mut limits: Vec<_> = limits.into_iter().zip((16..).map(Integer)).collect();
        limits.extend([("minLevel", Integer(10)), ("maxLevel", Integer(59))]);
        let level = |name, level| Row(name, vec![("__value__", text(level))], vec![]);
        let levels = Row(
            "수행조건",
            vec![],
            vec![
                level("최소레벨", "20"),
                level("최대레벨", "22"),
                level("초과레벨", "23"),
            ],
        );
        let quest = Row(
            "Quest",
            vec![("id", Integer(800030))],
            vec![Row("Header", vec![], vec![levels])],
        );
        let texts = vec![string(1, "Vanguard"), string(2, "Pay"), string(3, "Full")];
        let entry = |continent, coins| {
            let attrs = vec![
                ("continentId", Integer(continent)),
                ("requiredActPoint", Integer(coins)),
            ];
            Row("Constraint", attrs, vec![])
        };
        let entries = Row(
            "ConstraintList",
            vec![],
            vec![entry(9087, 40), entry(9069, 0)],
        );
        document(Row(
            "",
            vec![],
            vec![
                Row("StrSheet_EventMatching", vec![], texts),
                Row("DungeonConstraint", vec![], vec![entries]),
                quest,
                Row(
                    "EventMatching",
                    vec![("beginLevel", Integer(20)), ("npcGuildId", Integer(609))],
                    vec![
                        Row(
                            "AdditionalReward",
                            vec![("resetDay", text("wednesday"))],
                            vec![Row("CompensationList", weekly, vec![paid("item", 366, 2)])],
                        ),
                        Row(
                            "EventGroup",
                            vec![("isSpecialCompensation", Bool(true))],
                            vec![hunt, retired],
                        ),
                        Row(
                            "CompleteLimitPerDay",
                            vec![],
                            vec![Row("Setting", limits, vec![])],
                        ),
                    ],
                ),
            ],
        ))
    }

    #[test]
    fn requests_carry_their_levels_places_and_pay() {
        let rules = vanguard(&sheets_of_the_client("exp")).unwrap();
        assert_eq!((rules.from_level, rules.reputation), (20, 609));
        assert_eq!(rules.reset_weekday, 2);
        assert_eq!(
            rules
                .entry_coins
                .iter()
                .map(|(&id, &coins)| (id, coins))
                .collect::<Vec<_>>(),
            [(9087, 40)]
        );
        let limits = rules.limits(59);
        assert_eq!((limits.total, limits.dungeons), (16, 17));
        assert_eq!((limits.battlegrounds, limits.fields), (18, 19));
        assert_eq!(rules.limits(60), RequestLimits::default());
        let bonus = rules.weekly_bonus(20).unwrap();
        assert_eq!((bonus.goal, bonus.items[0].item_id), (16, 366));
        for letter in [&rules.pay_letter, &rules.bonus_letter] {
            assert_eq!(letter.sender, "Vanguard");
            assert_eq!(
                (letter.title.as_str(), letter.body.as_str()),
                ("Pay", "Full")
            );
        }

        assert_eq!(rules.requests.len(), 1, "without the inactive one");
        let hunt = rules.request(800030).unwrap();
        assert!(hunt.full_pay && hunt.repeats && hunt.kind == RequestKind::Field);
        assert_eq!((hunt.category, hunt.item_level), (7, 48.0));
        assert_eq!(
            (hunt.min_level, hunt.max_level, hunt.keep_level),
            (20, 22, 23)
        );
        // A place without a position is none.
        assert_eq!(hunt.places.len(), 1);
        let place = hunt.places[0];
        assert_eq!((place.id, place.zone_id, place.z), (3, 7001, 2712.5));
        let pay: Vec<_> = hunt.pay.iter().map(|pay| (pay.kind, pay.amount)).collect();
        assert_eq!(pay, [(PayKind::Exp, 11906), (PayKind::Item, 1)]);
    }

    #[test]
    fn an_unknown_kind_of_pay_is_an_error() {
        let error = vanguard(&sheets_of_the_client("honour")).err().unwrap();
        assert!(error.to_string().contains("honour"));
    }
}
