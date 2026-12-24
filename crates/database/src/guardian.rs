// SPDX-License-Identifier: AGPL-3.0-only
//! Points of Guardian Legion missions and the rewards claimed for them. All characters of an
//! account share them.
//!
//! Points buy the rewards of a day one after the other. A new day takes off what the claimed ones
//! cost and lets them be claimed anew; points nobody has used stay. An account never holds more
//! points than the rewards of one day cost.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use crate::{
    PaidItems, ReputationPaid, ReputationPay, Store, inventory::changes::add_item,
    requests::add_reputation,
};

/// How many points one reward costs, and how many of them an account may claim in a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardianRules {
    pub cost: i64,
    pub most: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuardianPoints {
    pub points: i64,
    /// Rewards claimed today.
    pub claimed: i32,
}

impl GuardianRules {
    /// The most points an account holds.
    fn limit(self) -> i64 {
        self.cost * i64::from(self.most)
    }
}

impl GuardianPoints {
    /// How many rewards of the day the points have reached, claimed ones among them.
    pub fn reached(&self, rules: GuardianRules) -> i32 {
        (self.points / rules.cost.max(1)).min(i64::from(rules.most)) as i32
    }
}

/// What a claimed reward gives.
pub struct GuardianReward<'a> {
    pub items: &'a [(u32, u32)],
    pub reputation: &'a [ReputationPay],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuardianClaim {
    Paid(GuardianPaid),
    /// Without the points, or when the rewards of the day are used up.
    Nothing,
    /// The bag has no room for all of it.
    BagFull,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuardianPaid {
    pub now: GuardianPoints,
    pub items: PaidItems,
    pub reputation: Vec<ReputationPaid>,
}

/// The account of `owner` and what it has on `day`. A clock that was set back starts no new day.
fn today(
    tx: &Transaction<'_>,
    owner: i32,
    day: i64,
    rules: GuardianRules,
) -> Result<Option<(String, i64, GuardianPoints)>> {
    let found: Option<(String, Option<i64>, GuardianPoints)> = tx
        .prepare_cached(
            "SELECT c.account_name,p.day,IFNULL(p.points,0),IFNULL(p.claimed,0) FROM characters c
             LEFT JOIN account_guardian_points p ON p.account_name=c.account_name WHERE c.id=?1",
        )?
        .query_row([owner], |row| {
            let held = GuardianPoints {
                points: row.get(2)?,
                claimed: row.get(3)?,
            };
            Ok((row.get(0)?, row.get(1)?, held))
        })
        .optional()?;
    Ok(found.map(|(account, saved, held)| {
        let saved = saved.unwrap_or(day);
        let held = if saved < day {
            let used = i64::from(held.claimed) * rules.cost;
            GuardianPoints {
                points: (held.points - used).max(0),
                claimed: 0,
            }
        } else {
            held
        };
        (account, saved.max(day), held)
    }))
}

fn save(tx: &Transaction<'_>, account: &str, day: i64, held: GuardianPoints) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO account_guardian_points (account_name,day,points,claimed)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(account_name) DO UPDATE SET day=?2,points=?3,claimed=?4",
    )?
    .execute(params![account, day, held.points, held.claimed])?;
    Ok(())
}

impl Store {
    /// What the account of `owner` has on `day`.
    pub fn guardian_points(
        &mut self,
        owner: i32,
        day: i64,
        rules: GuardianRules,
    ) -> Result<GuardianPoints> {
        let tx = self.connection.transaction()?;
        Ok(today(&tx, owner, day, rules)?.map_or_else(Default::default, |(.., held)| held))
    }

    /// Adds `gained` points to the account of `owner`. Returns what it had and has.
    pub fn add_guardian_points(
        &mut self,
        owner: i32,
        day: i64,
        rules: GuardianRules,
        gained: i64,
    ) -> Result<(GuardianPoints, GuardianPoints)> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((account, day, before)) = today(&tx, owner, day, rules)? else {
            return Ok(Default::default());
        };
        let after = GuardianPoints {
            points: before
                .points
                .saturating_add(gained.max(0))
                .min(rules.limit().max(before.points)),
            ..before
        };
        save(&tx, &account, day, after)?;
        tx.commit()?;
        Ok((before, after))
    }

    /// Pays `owner` the next reward its account has the points for, all of it or nothing.
    pub fn claim_guardian_reward(
        &mut self,
        owner: i32,
        day: i64,
        rules: GuardianRules,
        reward: &GuardianReward<'_>,
    ) -> Result<GuardianClaim> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((account, day, held)) = today(&tx, owner, day, rules)? else {
            return Ok(GuardianClaim::Nothing);
        };
        if held.claimed >= held.reached(rules) {
            return Ok(GuardianClaim::Nothing);
        }
        let now = GuardianPoints {
            claimed: held.claimed + 1,
            ..held
        };
        save(&tx, &account, day, now)?;
        let mut items = PaidItems::default();
        for &(item, amount) in reward.items {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(GuardianClaim::BagFull);
            }
            items.bag.push((item, amount));
        }
        let reputation = reward.reputation.iter();
        let reputation = reputation
            .map(|pay| add_reputation(&tx, owner, *pay))
            .collect::<Result<_>>()?;
        tx.commit()?;
        Ok(GuardianClaim::Paid(GuardianPaid {
            now,
            items,
            reputation,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const RULES: GuardianRules = GuardianRules { cost: 100, most: 3 };
    const BOX: u32 = 98_582;

    /// Characters 1 and 2 of one account, and 3 of another.
    fn store(path: &std::path::Path) -> Store {
        let store = Store::open(path).unwrap();
        for (account, name) in [("one", "Alice"), ("one", "Anna"), ("two", "Boris")] {
            let request = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(store.create(account, &request).unwrap());
        }
        store
    }

    fn reward() -> GuardianReward<'static> {
        GuardianReward {
            items: &[(BOX, 1)],
            reputation: &[ReputationPay {
                reputation: 611,
                points: 250,
                most: 100_000,
            }],
        }
    }

    fn claim(store: &mut Store, owner: i32, day: i64) -> Option<GuardianPaid> {
        let claimed = store.claim_guardian_reward(owner, day, RULES, &reward());
        match claimed.unwrap() {
            GuardianClaim::Paid(paid) => Some(paid),
            GuardianClaim::Nothing => None,
            GuardianClaim::BagFull => panic!("there is room"),
        }
    }

    #[test]
    fn the_characters_of_an_account_share_points_claims_and_the_limit_of_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir.path().join("test.db"));
        store.add_guardian_points(1, 5, RULES, 150).unwrap();
        let (_, now) = store.add_guardian_points(2, 5, RULES, 100).unwrap();
        assert_eq!((now.points, now.reached(RULES)), (250, 2));
        // Points beyond the three rewards of a day are lost, before and after the claims.
        let (_, now) = store.add_guardian_points(2, 5, RULES, 400).unwrap();
        assert_eq!((now.points, now.reached(RULES)), (300, 3));
        for (owner, claimed) in [(1, 1), (2, 2), (1, 3)] {
            let paid = claim(&mut store, owner, 5).unwrap();
            assert_eq!(paid.now.claimed, claimed);
            assert_eq!(paid.items.bag, [(BOX, 1)]);
            assert_eq!(paid.reputation[0].gained, 250);
        }
        assert!(claim(&mut store, 1, 5).is_none());
        assert!(claim(&mut store, 2, 5).is_none());
        let (_, now) = store.add_guardian_points(1, 5, RULES, 90).unwrap();
        assert_eq!((now.points, now.claimed), (300, 3));
        assert_eq!(store.guardian_points(1, 6, RULES).unwrap().points, 0);
        assert_eq!(store.reputations(1).unwrap(), [(611, 500)]);
        assert_eq!(store.reputations(2).unwrap(), [(611, 250)]);
        // The other account has nothing of it.
        assert_eq!(
            store.guardian_points(3, 5, RULES).unwrap(),
            GuardianPoints::default()
        );
    }

    #[test]
    fn a_new_day_takes_only_what_claimed_rewards_cost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let mut store = store(&path);
        store.add_guardian_points(1, 5, RULES, 270).unwrap();
        claim(&mut store, 1, 5).unwrap();
        // The day turns between two beats of one mission, and the server starts anew.
        drop(store);
        let mut store = Store::open(&path).unwrap();
        let (before, after) = store.add_guardian_points(1, 6, RULES, 40).unwrap();
        assert_eq!((before.points, before.claimed), (170, 0));
        assert_eq!((after.points, after.claimed), (210, 0));
        assert_eq!(claim(&mut store, 1, 6).unwrap().now.claimed, 1);
        assert_eq!(claim(&mut store, 1, 6).unwrap().now.claimed, 2);
        assert!(claim(&mut store, 1, 6).is_none());
        // Days without a claim change nothing, and neither does a clock that is set back.
        assert_eq!(store.guardian_points(2, 5, RULES).unwrap().claimed, 2);
        assert_eq!(store.guardian_points(2, 9, RULES).unwrap().points, 10);
    }

    #[test]
    fn without_the_points_nothing_is_paid() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir.path().join("test.db"));
        store.add_guardian_points(1, 5, RULES, 99).unwrap();
        assert!(claim(&mut store, 1, 5).is_none());
        assert!(claim(&mut store, 3, 5).is_none());
        assert!(claim(&mut store, 77, 5).is_none());
        assert!(store.reputations(1).unwrap().is_empty());
    }
}
