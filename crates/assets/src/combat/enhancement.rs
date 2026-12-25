// SPDX-License-Identifier: AGPL-3.0-only
//! Class Change rules for the two classes with enhancement lines.

use crate::table::rows;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnhancementKind {
    Active,
    Passive,
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassChoice {
    pub order: u32,
    pub effect: u32,
    pub kind: EnhancementKind,
    pub from: u32,
    pub also_from: Option<u32>,
    pub to: u32,
}

#[derive(Debug)]
pub struct EnhancementLine {
    pub class: i32,
    pub line: u32,
    pub quest: i32,
    pub level: i32,
    pub material: u32,
    pub price: i64,
    pub innate_passive: u32,
    pub choices: Vec<ClassChoice>,
}

pub fn enhancement_lines() -> &'static [EnhancementLine] {
    static LINES: OnceLock<Vec<EnhancementLine>> = OnceLock::new();
    LINES.get_or_init(|| {
        let mut lines: Vec<_> = rows(crate::tables::ENHANCEMENT_LINES)
            .map(|row| EnhancementLine {
                class: row.get(0),
                line: row.get(1),
                quest: row.get(2),
                level: row.get(3),
                material: row.get(4),
                price: row.get(5),
                innate_passive: row.get(6),
                choices: Vec::new(),
            })
            .collect();
        for row in rows(crate::tables::CLASS_ENHANCEMENT) {
            let key: (i32, u32) = (row.get(0), row.get(1));
            let line = lines
                .iter_mut()
                .find(|line| (line.class, line.line) == key)
                .expect("choice without an enhancement line");
            let kind = match row.text(4) {
                "active" => EnhancementKind::Active,
                "passive" => EnhancementKind::Passive,
                "icon" => EnhancementKind::Icon,
                other => panic!("unknown class enhancement kind {other}"),
            };
            let second: u32 = row.get(6);
            line.choices.push(ClassChoice {
                order: row.get(2),
                effect: row.get(3),
                kind,
                from: row.get(5),
                also_from: (second != 0).then_some(second),
                to: row.get(7),
            });
        }
        lines
    })
}

pub fn enhancement_line(class: i32, line: u32) -> Option<&'static EnhancementLine> {
    enhancement_lines()
        .iter()
        .find(|rule| rule.class == class && rule.line == line)
}

/// Only replacements of active skills compete with ordinary trainer grants.
pub fn class_enhancement_skill(class: i32, skill_id: u32) -> bool {
    enhancement_lines()
        .iter()
        .filter(|line| line.class == class)
        .flat_map(|line| &line.choices)
        .any(|choice| choice.kind == EnhancementKind::Active && choice.to == skill_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_class_has_five_lines_and_eight_choices() {
        let mut effects = std::collections::HashSet::new();
        assert_eq!(enhancement_lines().len(), 10);
        for class in [2, 5] {
            for index in 1..=5 {
                let rule = enhancement_line(class, index).unwrap();
                assert_eq!(rule.choices.len(), if index <= 2 { 1 } else { 2 });
                assert_eq!(rule.level, 65);
                assert!(rule.price > 0 && rule.material > 0);
                for (i, choice) in rule.choices.iter().enumerate() {
                    assert_eq!(choice.order as usize, i + 1);
                    assert!(effects.insert(choice.effect));
                }
            }
        }
        assert_eq!(effects.len(), 16);
        assert_eq!(
            enhancement_line(2, 3).unwrap().choices[0].also_from,
            Some(13051)
        );
        assert_eq!(enhancement_line(5, 5).unwrap().choices[0].effect, 18063402);
    }
}
