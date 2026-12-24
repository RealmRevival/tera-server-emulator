// SPDX-License-Identifier: AGPL-3.0-only
//! Who waits for a battleground, and who fights whom. Whoever has waited longest comes first.

use std::time::Duration;

use tera_assets::{Battleground, TeamEntry};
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
    if field.entry == TeamEntry::Anybody {
        let units = waiting.iter().map(|&index| queue[index].members.clone());
        let units: Vec<Members> = units.take(MOST_LOOKED_AT).collect();
        let least = if patient { field.team_size } else { 1 };
        let mut sizes = (least..=field.team_size).rev();
        // Whoever comes first must not keep the others waiting when nobody fits.
        let teams =
            sizes.find_map(|size| mix(&units, size, true).or_else(|| mix(&units, size, false)))?;
        return Some(leave_queue(queue, teams));
    }
    let size = |index: &usize| queue[*index].members.len();
    let chosen: Vec<usize> = if field.entry == TeamEntry::Alone {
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
    let teams = if field.entry == TeamEntry::Alone {
        let mut players: Vec<_> = chosen.iter().map(|&unit| queue[unit].members[0]).collect();
        deal(&mut players)
    } else {
        let team = |unit: usize| queue[unit].members.iter().map(|&(id, _)| id).collect();
        [team(chosen[0]), team(chosen[1])]
    };
    Some(leave_queue(queue, teams))
}

/// Whoever has found a match waits for nothing else any more.
fn leave_queue(queue: &mut Vec<Unit>, teams: [Vec<i32>; 2]) -> [Vec<i32>; 2] {
    queue.retain(|unit| !teams.iter().flatten().any(|&id| unit.has(id)));
    teams
}

type Members = Vec<(i32, MatchRole)>;

/// So many units at the head of a queue are looked at for one match.
const MOST_LOOKED_AT: usize = 64;

/// Fills two teams of `size` with whole units, whoever has waited longest first. `None` when they
/// do not come out even, or not with the first unit when that is `needed`.
fn mix(units: &[Members], size: usize, needed: bool) -> Option<[Vec<i32>; 2]> {
    // For each pair of sizes that the first units can make: the team each of them is in, if any.
    let mut made: Vec<Option<Vec<Option<usize>>>> = vec![None; (size + 1) * (size + 1)];
    let at = |sizes: [usize; 2]| sizes[0] * (size + 1) + sizes[1];
    made[at([0, 0])] = Some(Vec::new());
    for (index, unit) in units.iter().enumerate() {
        // From the largest down, so that a unit is not taken twice.
        for first in (0..=size).rev() {
            for second in (0..=size).rev() {
                if made[at([first, second])].is_some() {
                    continue;
                }
                let joined = [0, 1].into_iter().find_map(|team| {
                    let mut before = [first, second];
                    before[team] = before[team].checked_sub(unit.len())?;
                    let mut chosen = made[at(before)].clone()?;
                    // The first one chosen opens the first team.
                    if before == [0, 0] && (team == 1 || (needed && index > 0)) {
                        return None;
                    }
                    chosen.resize(index, None);
                    chosen.push(Some(team));
                    Some(chosen)
                });
                made[at([first, second])] = joined;
            }
        }
        if made[at([size, size])].is_some() {
            break;
        }
    }
    let chosen = made[at([size, size])].take()?;
    let mut teams = [Vec::new(), Vec::new()];
    for (unit, team) in units.iter().zip(chosen) {
        if let Some(team) = team {
            teams[team].push(unit.clone());
        }
    }
    for role in [MatchRole::Healer, MatchRole::Tank] {
        even_out(&mut teams, role);
    }
    Some(teams.map(|units| units.into_iter().flatten().map(|(id, _)| id).collect()))
}

/// Exchanges players who came alone until no team has two more of `role` than the other.
fn even_out(teams: &mut [Vec<Members>; 2], role: MatchRole) {
    let count = |team: &Vec<Members>| team.iter().flatten().filter(|it| it.1 == role).count();
    loop {
        let [first, second] = [count(&teams[0]), count(&teams[1])];
        let more = usize::from(second > first);
        if first.abs_diff(second) < 2 {
            return;
        }
        let alone = |unit: &Members, wanted: bool| {
            let healer = unit[0].1 == MatchRole::Healer && role != MatchRole::Healer;
            unit.len() == 1 && (unit[0].1 == role) == wanted && !healer
        };
        let from = teams[more].iter().position(|unit| alone(unit, true));
        let to = teams[1 - more].iter().position(|unit| alone(unit, false));
        let (Some(from), Some(to)) = (from, to) else {
            return;
        };
        let given = teams[more][from].clone();
        teams[more][from] = std::mem::replace(&mut teams[1 - more][to], given);
    }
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
    fn parties_and_lone_players_fill_two_teams() {
        const SITES: i32 = 30;
        let start = Instant::now();
        let units: [&[_]; 8] = [
            &[
                (1, Damage),
                (2, Healer),
                (3, Tank),
                (4, Damage),
                (5, Damage),
            ],
            &[(6, Damage), (7, Damage), (8, Damage)],
            &[(9, Damage), (10, Damage), (11, Healer), (12, Tank)],
            &[(13, Damage)],
            &[(14, Damage)],
            &[(15, Healer)],
            &[(16, Healer), (17, Damage)],
            &[(18, Damage)],
        ];
        let mut few = queue(SITES, &units[..4], start);
        assert_eq!(take_teams(&mut few, field(SITES), None, start), None);
        let mut waiting = queue(SITES, &units, start);
        let teams = take_teams(&mut waiting, field(SITES), None, start).unwrap();
        assert_eq!(teams.each_ref().map(Vec::len), [7, 7]);
        let of = |id: i32| usize::from(teams[1].contains(&id));
        assert!(
            [2, 3, 4, 5].iter().all(|&id| of(id) == of(1)),
            "a party stays together"
        );
        assert!([10, 11, 12].iter().all(|&id| of(id) == of(9)));
        assert_ne!(of(1), of(9));
        assert_eq!(
            waiting.iter().map(|unit| unit.members.len()).sum::<usize>(),
            4
        );

        // Later the largest even teams will do.
        let mut few = queue(SITES, &units[..5], start);
        let late = start + Duration::from_secs(60);
        let patience = Some(Duration::from_secs(60));
        let teams = take_teams(&mut few, field(SITES), patience, late).unwrap();
        assert_eq!(teams.each_ref().map(Vec::len), [7, 7]);
        let mut pair = queue(SITES, &[&[(1, Damage), (2, Damage)], &[(3, Damage)]], start);
        assert_eq!(take_teams(&mut pair, field(SITES), patience, late), None);

        // Nobody fits the party of three, but the two others go on without it.
        let odd: [&[_]; 3] = [
            &[(1, Damage), (2, Damage), (3, Damage)],
            &[(4, Damage)],
            &[(5, Damage)],
        ];
        let mut waiting = queue(SITES, &odd, start);
        let teams = take_teams(&mut waiting, field(SITES), patience, late);
        assert_eq!(teams, Some([vec![4], vec![5]]));

        // Healers who came alone are shared out.
        let healers: [&[_]; 4] = [
            &[(1, Healer)],
            &[(2, Healer)],
            &[(3, Damage)],
            &[(4, Damage)],
        ];
        let mut waiting = queue(SITES, &healers, start);
        let [first, _] = take_teams(&mut waiting, field(SITES), patience, late).unwrap();
        assert_ne!(first.contains(&1), first.contains(&2));
    }

    #[test]
    fn many_who_do_not_come_out_even_cost_little() {
        let start = Instant::now();
        let pairs: Vec<[(i32, MatchRole); 2]> = (0..500)
            .map(|id| [(2 * id, Damage), (2 * id + 1, Tank)])
            .collect();
        let units: Vec<&[_]> = pairs.iter().map(|pair| &pair[..]).collect();
        let mut waiting = queue(30, &units, start);
        assert_eq!(take_teams(&mut waiting, field(30), None, start), None);
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "{:?}",
            start.elapsed()
        );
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
