// SPDX-License-Identifier: AGPL-3.0-only
//! Who waits for a battleground, and who fights whom. Whoever has waited longest comes first.

use std::time::Duration;

use tera_assets::Battleground;
use tera_datacenter::MatchRole;
use tokio::time::Instant;

/// Somebody who waits, or a party that does.
#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    /// The leader first, each with the role it plays.
    pub members: Vec<(i32, MatchRole)>,
    pub battleground: i32,
    pub since: Instant,
}

impl Unit {
    pub fn has(&self, player: i32) -> bool {
        self.members.iter().any(|&(id, _)| id == player)
    }
}

/// How long the longest waiting looks for full teams before even smaller ones will do. `None`
/// waits for full teams forever.
pub type Patience = Option<Duration>;

/// Takes two teams for `field` out of the queue.
pub fn take_teams(
    queue: &mut Vec<Unit>,
    field: &Battleground,
    patience: Patience,
    now: Instant,
) -> Option<[Vec<i32>; 2]> {
    let waiting: Vec<usize> = (0..queue.len())
        .filter(|&index| queue[index].battleground == field.id)
        .collect();
    let first = queue.get(*waiting.first()?)?;
    let patient = patience.is_none_or(|time| now.duration_since(first.since) < time);
    let size = |index: &usize| queue[*index].members.len();
    let chosen: Vec<usize> = if field.solo {
        let full = 2 * field.team_size;
        let count = match waiting.len() {
            many if many >= full => full,
            few if patient || few < 2 => return None,
            few => few / 2 * 2,
        };
        waiting[..count].to_vec()
    } else {
        let pair = |a: &usize| {
            let b = waiting.iter().find(|b| *b != a && size(b) == size(a))?;
            Some(vec![*a, *b])
        };
        let mut full = waiting.iter().filter(|unit| size(unit) == field.team_size);
        let full = full.next().and_then(pair);
        full.or_else(|| {
            if patient {
                return None;
            }
            waiting.iter().find_map(pair)
        })?
    };
    let teams = if field.solo {
        let mut players: Vec<_> = chosen.iter().map(|&unit| queue[unit].members[0]).collect();
        deal(&mut players)
    } else {
        let team = |unit: usize| queue[unit].members.iter().map(|&(id, _)| id).collect();
        [team(chosen[0]), team(chosen[1])]
    };
    // Whoever has found a match waits for nothing else any more.
    queue.retain(|unit| !teams.iter().flatten().any(|&id| unit.has(id)));
    Some(teams)
}

/// Makes two teams that are as alike as the roles allow: healers first, then those who take the
/// hits, dealt one for you, two for me, one for you.
fn deal(players: &mut [(i32, MatchRole)]) -> [Vec<i32>; 2] {
    players.sort_by_key(|&(_, role)| match role {
        MatchRole::Healer => 0,
        MatchRole::Tank => 1,
        MatchRole::Damage => 2,
    });
    let mut teams = [Vec::new(), Vec::new()];
    for (index, &(id, _)) in players.iter().enumerate() {
        teams[usize::from(matches!(index % 4, 1 | 2))].push(id);
    }
    teams
}

#[cfg(test)]
mod tests {
    use super::*;
    use MatchRole::{Damage, Healer, Tank};

    const TEAMS: i32 = 37;
    const ALONE: i32 = 38;

    fn field(id: i32) -> &'static Battleground {
        tera_assets::battleground(id).unwrap()
    }

    /// Units in the order they came, a second apart.
    fn queue(field: i32, units: &[&[(i32, MatchRole)]], start: Instant) -> Vec<Unit> {
        let units = units.iter().enumerate();
        units
            .map(|(index, members)| Unit {
                members: members.to_vec(),
                battleground: field,
                since: start + Duration::from_secs(index as u64),
            })
            .collect()
    }

    #[test]
    fn six_lone_players_make_two_teams_alike() {
        let now = Instant::now();
        let units: [&[_]; 7] = [
            &[(1, Damage)],
            &[(2, Healer)],
            &[(3, Tank)],
            &[(4, Damage)],
            &[(5, Healer)],
            &[(6, Damage)],
            &[(7, Damage)],
        ];
        let mut few = queue(ALONE, &units[..5], now);
        assert_eq!(take_teams(&mut few, field(ALONE), None, now), None);
        let mut waiting = queue(ALONE, &units, now);
        let [first, second] = take_teams(&mut waiting, field(ALONE), None, now).unwrap();
        assert_eq!((first, second), (vec![2, 1, 4], vec![5, 3, 6]));
        assert_eq!(waiting.len(), 1, "the seventh goes on waiting");
    }

    #[test]
    fn after_a_while_smaller_teams_fight_when_they_are_even() {
        let start = Instant::now();
        let patience = Some(Duration::from_secs(60));
        let units: [&[_]; 3] = [&[(1, Damage)], &[(2, Damage)], &[(3, Damage)]];
        let mut waiting = queue(ALONE, &units, start);
        let soon = start + Duration::from_secs(59);
        assert_eq!(take_teams(&mut waiting, field(ALONE), patience, soon), None);
        let late = start + Duration::from_secs(60);
        assert_eq!(
            take_teams(&mut waiting, field(ALONE), None, late),
            None,
            "only full teams"
        );
        let teams = take_teams(&mut waiting, field(ALONE), patience, late).unwrap();
        assert_eq!(teams, [vec![1], vec![2]]);
        assert_eq!(take_teams(&mut waiting, field(ALONE), patience, late), None);
    }

    #[test]
    fn a_party_meets_one_of_its_size() {
        let start = Instant::now();
        let units: [&[_]; 4] = [
            &[(1, Damage), (2, Healer)],
            &[(3, Damage), (4, Tank), (5, Damage)],
            &[(6, Damage), (7, Damage), (8, Healer)],
            &[(9, Damage), (10, Damage)],
        ];
        let mut waiting = queue(TEAMS, &units, start);
        let patience = Some(Duration::from_secs(60));
        let teams = take_teams(&mut waiting, field(TEAMS), patience, start);
        assert_eq!(teams, Some([vec![3, 4, 5], vec![6, 7, 8]]));
        assert_eq!(
            take_teams(&mut waiting, field(TEAMS), patience, start),
            None
        );
        let late = start + Duration::from_secs(60);
        let teams = take_teams(&mut waiting, field(TEAMS), patience, late);
        assert_eq!(teams, Some([vec![1, 2], vec![9, 10]]));
    }

    #[test]
    fn a_match_ends_all_waiting() {
        let start = Instant::now();
        let mut waiting = queue(TEAMS, &[&[(1, Damage)]], start);
        waiting.extend(queue(ALONE, &[&[(1, Damage)], &[(2, Damage)]], start));
        let teams = take_teams(&mut waiting, field(ALONE), Some(Duration::ZERO), start);
        assert_eq!(teams, Some([vec![1], vec![2]]));
        assert!(waiting.is_empty());
    }
}
