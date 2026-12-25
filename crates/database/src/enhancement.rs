// SPDX-License-Identifier: AGPL-3.0-only
//! Class Change storage. No packet route charges a character until the wire contract is known.

use crate::{
    Store,
    inventory::changes::{change_balance, remove_items},
};
use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use tera_assets::{EnhancementLine, enhancement_line};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassSelection {
    Off,
    Innate,
    Effect(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenLine {
    pub line: u32,
    pub selection: ClassSelection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnhancementResult {
    Updated,
    AlreadyOpen,
    Locked,
    Ineligible,
    InvalidChoice,
    NoMoney,
    NoMaterial,
}

fn eligible(db: &Connection, owner: i32, line: u32) -> Result<Option<&'static EnhancementLine>> {
    let character: Option<(i32, i32)> = db
        .query_row(
            "SELECT class,level FROM characters WHERE id=?1",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((class, level)) = character else {
        return Ok(None);
    };
    let Some(rule) = enhancement_line(class, line).filter(|r| level >= r.level) else {
        return Ok(None);
    };
    let completed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM character_quests WHERE character_id=?1 AND quest_id=?2 AND completed=1)",
        params![owner,rule.quest], |row| row.get(0),
    )?;
    Ok(completed.then_some(rule))
}

/// Preview for a fresh list of (skill ID, active). Icon swaps and Innate Power IDs
/// are separate because neither is evidence of a learned skill or a combat effect.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EnhancementPreview {
    pub skills: Vec<(u64, bool)>,
    pub icons: Vec<(u32, u32)>,
    pub innate: Vec<u32>,
}

impl EnhancementPreview {
    fn apply(&mut self, rule: &EnhancementLine, selection: ClassSelection) {
        use tera_assets::EnhancementKind;
        let id = match selection {
            ClassSelection::Off => return,
            ClassSelection::Innate => {
                self.innate.push(rule.innate_passive);
                return;
            }
            ClassSelection::Effect(id) => id,
        };
        let Some(choice) = rule.choices.iter().find(|choice| choice.effect == id) else {
            return;
        };
        if choice.kind == EnhancementKind::Icon {
            self.icons.push((choice.from, choice.to));
            return;
        }
        let active = choice.kind == EnhancementKind::Active;
        let before = self.skills.len();
        self.skills.retain(|&(skill, is_active)| {
            active != is_active
                || (skill != u64::from(choice.from)
                    && Some(skill) != choice.also_from.map(u64::from))
        });
        let replacement = (u64::from(choice.to), active);
        if self.skills.len() != before && !self.skills.contains(&replacement) {
            self.skills.push(replacement);
        }
    }
}

impl Store {
    /// Apply eligible selections to a copy only, leaving the permanent skill book intact.
    pub fn preview_class_enhancements(
        &self,
        owner: i32,
        skills: Vec<(u64, bool)>,
    ) -> Result<EnhancementPreview> {
        let mut preview = EnhancementPreview {
            skills,
            ..Default::default()
        };
        for open in self.class_enhancements(owner)? {
            if let Some(rule) = eligible(&self.connection, owner, open.line)? {
                preview.apply(rule, open.selection);
            }
        }
        Ok(preview)
    }
    /// Returns only the current class's lines, including unlocked but inactive lines.
    pub fn class_enhancements(&self, owner: i32) -> Result<Vec<OpenLine>> {
        let mut query = self.connection.prepare_cached(
            "SELECT e.line,e.effect,e.innate FROM character_enhancement_lines e
             JOIN characters c ON c.id=e.character_id AND c.class=e.class
             WHERE e.character_id=?1 ORDER BY e.line",
        )?;
        query
            .query_map([owner], |row| {
                let effect: Option<u32> = row.get(1)?;
                let selection = match effect {
                    Some(id) => ClassSelection::Effect(id),
                    None if row.get::<_, bool>(2)? => ClassSelection::Innate,
                    None => ClassSelection::Off,
                };
                Ok(OpenLine {
                    line: row.get(0)?,
                    selection,
                })
            })?
            .collect()
    }

    /// Provisional policy: pay once per line. A repeated request never consumes another book.
    pub fn open_class_line(&mut self, owner: i32, line: u32) -> Result<EnhancementResult> {
        use EnhancementResult::*;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(rule) = eligible(&tx, owner, line)? else {
            return Ok(Ineligible);
        };
        let inserted = tx.execute(
            "INSERT INTO character_enhancement_lines(character_id,class,line) VALUES (?1,?2,?3)
             ON CONFLICT(character_id,class,line) DO NOTHING",
            params![owner, rule.class, line],
        )?;
        if inserted == 0 {
            return Ok(AlreadyOpen);
        }
        if rule.price <= 0 || change_balance(&tx, owner, -rule.price)?.is_none() {
            return Ok(NoMoney);
        }
        if !remove_items(&tx, owner, rule.material, 1)? {
            return Ok(NoMaterial);
        }
        tx.commit()?;
        Ok(Updated)
    }

    /// Record one choice on an open line. This never edits the permanent learned-skill list.
    pub fn select_class_enhancement(
        &mut self,
        owner: i32,
        choice: OpenLine,
    ) -> Result<EnhancementResult> {
        use EnhancementResult::*;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(rule) = eligible(&tx, owner, choice.line)? else {
            return Ok(Ineligible);
        };
        let (effect, innate) = match choice.selection {
            ClassSelection::Off => (None, false),
            ClassSelection::Innate => (None, true),
            ClassSelection::Effect(id) if rule.choices.iter().any(|c| c.effect == id) => {
                (Some(id), false)
            }
            ClassSelection::Effect(_) => return Ok(InvalidChoice),
        };
        if tx.execute(
            "UPDATE character_enhancement_lines SET effect=?4,innate=?5
             WHERE character_id=?1 AND class=?2 AND line=?3",
            params![owner, rule.class, choice.line, effect, innate],
        )? != 1
        {
            return Ok(Locked);
        }
        tx.commit()?;
        Ok(Updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EnhancementResult::*;
    use tera_protocol::packets::C_CREATE_USER;

    fn archer(db: &Store) {
        let user = C_CREATE_USER {
            Name: "Archerqa".into(),
            Class: 5,
            ..Default::default()
        };
        assert!(db.create("one", &user).unwrap());
        db.connection
            .execute_batch(
                "UPDATE characters SET level=65,money=2000000 WHERE id=1;
             INSERT INTO character_quests(character_id,quest_id,completed) VALUES (1,6312,1);",
            )
            .unwrap();
    }

    #[test]
    fn previews_keep_icons_and_innate_power_separate_from_learned_skills() {
        let mut preview = EnhancementPreview {
            skills: vec![
                (140800, true),
                (13050, false),
                (13051, false),
                (13050, true),
            ],
            ..Default::default()
        };
        let apply = |preview: &mut EnhancementPreview, line, id| {
            preview.apply(
                enhancement_line(2, line).unwrap(),
                ClassSelection::Effect(id),
            );
        };
        apply(&mut preview, 1, 18033001);
        apply(&mut preview, 2, 18033101); // Base skill not learned.
        apply(&mut preview, 3, 18035001);
        apply(&mut preview, 5, 18032702);
        preview.apply(enhancement_line(2, 4).unwrap(), ClassSelection::Innate);
        assert_eq!(
            preview.skills,
            [(13050, true), (300100, true), (13072, false)]
        );
        assert_eq!(preview.icons, [(270100, 270150)]);
        assert_eq!(preview.innate, [99903]);
    }

    #[test]
    fn opening_checks_eligibility_and_rolls_back_both_costs() {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        archer(&db);
        assert_eq!(db.open_class_line(1, 1).unwrap(), NoMaterial);
        assert_eq!(db.money(1).unwrap(), 2_000_000);
        db.grant_loot(1, 9480, 1, 0).unwrap().unwrap();
        for (level, quest, money, expected) in [
            (64, 6312, 2_000_000, Ineligible),
            (65, 6310, 2_000_000, Ineligible),
            (65, 6312, 999_999, NoMoney),
        ] {
            db.connection
                .execute(
                    "UPDATE characters SET level=?1,money=?2 WHERE id=1",
                    params![level, money],
                )
                .unwrap();
            db.connection
                .execute(
                    "UPDATE character_quests SET quest_id=?1 WHERE character_id=1",
                    [quest],
                )
                .unwrap();
            assert_eq!(db.open_class_line(1, 1).unwrap(), expected);
            assert!(db.class_enhancements(1).unwrap().is_empty());
            assert_eq!(db.money(1).unwrap(), money);
        }
        db.connection
            .execute("UPDATE characters SET money=1000000 WHERE id=1", [])
            .unwrap();
        assert_eq!(db.open_class_line(1, 1).unwrap(), Updated);
        assert_eq!(db.money(1).unwrap(), 0);
        assert_eq!(db.open_class_line(1, 1).unwrap(), AlreadyOpen);
        assert!(db.items(1, crate::Container::Inventory).unwrap().is_empty());
    }

    #[test]
    fn a_choice_survives_reopen_and_never_charges_for_switching() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = Store::open(&path).unwrap();
        archer(&db);
        // Model a database created before the additive table existed.
        db.connection
            .execute("DROP TABLE character_enhancement_lines", [])
            .unwrap();
        drop(db);
        let mut db = Store::open(&path).unwrap();
        let choose = |selection| OpenLine { line: 3, selection };
        let first = choose(ClassSelection::Effect(18065001));
        let second = choose(ClassSelection::Effect(18065002));
        assert_eq!(db.select_class_enhancement(1, first).unwrap(), Locked);
        db.grant_loot(1, 9482, 1, 0).unwrap().unwrap();
        assert_eq!(db.open_class_line(1, 3).unwrap(), Updated);
        assert_eq!(
            db.class_enhancements(1).unwrap(),
            [choose(ClassSelection::Off)]
        );
        for choice in [
            first,
            choose(ClassSelection::Innate),
            choose(ClassSelection::Off),
            second,
        ] {
            assert_eq!(db.select_class_enhancement(1, choice).unwrap(), Updated);
            assert_eq!(db.class_enhancements(1).unwrap(), [choice]);
        }
        for id in [18035001, 18063701, 0] {
            assert_eq!(
                db.select_class_enhancement(1, choose(ClassSelection::Effect(id)))
                    .unwrap(),
                InvalidChoice
            );
        }
        drop(db);
        let db = Store::open(&path).unwrap();
        assert_eq!(db.class_enhancements(1).unwrap(), [second]);
        let preview = db
            .preview_class_enhancements(1, vec![(16039, false)])
            .unwrap();
        assert_eq!(preview.skills, [(16090, false)]);
        assert_eq!(db.money(1).unwrap(), 1_000_000);
        assert!(db.learned_skills(1).unwrap().is_empty());
    }
}
