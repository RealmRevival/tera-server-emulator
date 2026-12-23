// SPDX-License-Identifier: AGPL-3.0-only
//! What a strike loses when it takes several targets.

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The share of its damage that a strike keeps (`combat/target_count_adjust.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetCountShare {
    /// Against each of so many targets.
    pub shared: f64,
    /// Against the target it strikes at this place in the order.
    pub pierced: f64,
}

/// The shares for `count` targets; more than the table knows keep those of its last row.
pub fn target_count_share(count: usize) -> TargetCountShare {
    static TABLE: OnceLock<Vec<TargetCountShare>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::TARGET_COUNT_ADJUST)
            .enumerate()
            .map(|(index, row)| {
                assert_eq!(row.get::<usize>(0), index + 1, "{}: a gap", row.name);
                TargetCountShare {
                    shared: row.get(1),
                    pierced: row.get(2),
                }
            })
            .collect()
    });
    table[count.clamp(1, table.len()) - 1]
}

/// A flying projectile that follows a rule of its own
/// (`combat/skills/target_count_exceptions.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetCountException {
    /// It loses nothing.
    Exempt,
    /// It loses by the order and by the number.
    Both,
}

pub fn target_count_exception(template_id: u32, skill_id: u32) -> Option<TargetCountException> {
    static TABLE: OnceLock<HashMap<(u32, u32), TargetCountException>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut found = HashMap::new();
        for row in rows(crate::tables::TARGET_COUNT_EXCEPTIONS) {
            let rule = match row.text(1) {
                "exempt" => TargetCountException::Exempt,
                "both" => TargetCountException::Both,
                other => panic!("{}:{}: unknown rule {other}", row.name, row.line),
            };
            for skill in row.text(3).split(',') {
                let skill = skill
                    .parse()
                    .unwrap_or_else(|_| panic!("{}:{}: skill {skill}", row.name, row.line));
                found.insert((row.get(0), skill), rule);
            }
        }
        found
    });
    let class = (template_id % 100).checked_sub(1)?;
    table.get(&(class, skill_id)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_target_takes_everything_and_the_last_row_goes_on() {
        let one = target_count_share(1);
        assert_eq!((one.shared, one.pierced), (1.0, 1.0));
        let three = target_count_share(3);
        assert_eq!((three.shared, three.pierced), (0.7, 0.96));
        assert_eq!(target_count_share(0), one);
        assert_eq!(target_count_share(500), target_count_share(32));
    }

    #[test]
    fn exceptions_belong_to_flying_projectiles() {
        let dream_slash = target_count_exception(10_113, 100_120);
        assert_eq!(dream_slash, Some(TargetCountException::Exempt));
        // The bolts of the Gunner; the same number of another class means nothing.
        let bolt = target_count_exception(10_310, 10_120);
        assert_eq!(bolt, Some(TargetCountException::Both));
        assert_eq!(target_count_exception(10_101, 10_120), None);
    }
}
