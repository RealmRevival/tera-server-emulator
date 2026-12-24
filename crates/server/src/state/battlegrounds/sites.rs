// SPDX-License-Identifier: AGPL-3.0-only
//! Battlegrounds with sites to hold, as Shore Hold: whoever outnumbers the other team at a site
//! pulls its gauge to its own side, held sites and kills bring points, and the first team with
//! enough of them wins. The dead come back at their base.

use std::{io, time::Duration};

use tera_assets::{BattlegroundSite, SiteRules};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::{Match, Phase, more};
use crate::{
    online::{Online, game_id},
    social::system_message,
};

/// `S_BATTLE_FIELD_END_OCCUPATION@Kind` of a site that a team has taken together.
const TAKEN_BY_TEAM: i32 = 2;

/// What a site did in one second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    /// Its gauge did not move.
    Still,
    /// As many defend it as attack it, or more.
    Contested,
    Moved,
    /// Its team has lost it, and nobody has it yet.
    Freed,
    /// This team has it now.
    Taken(i32),
}

/// A site during a match.
#[derive(Clone, Debug)]
pub(super) struct Site {
    pub place: &'static BattlegroundSite,
    /// The team that holds it, or 0.
    pub owner: i32,
    /// From -most, held by the first team, to +most, held by the second one.
    pub gauge: i32,
    /// The members who stood in it a second ago.
    inside: Vec<i32>,
    turn: Turn,
}

impl Site {
    fn new(place: &'static BattlegroundSite) -> Self {
        Self {
            place,
            owner: 0,
            gauge: 0,
            inside: Vec::new(),
            turn: Turn::Still,
        }
    }

    /// One second with so many of each team inside.
    pub fn pass(&mut self, there: [i32; 2], rules: &SiteRules) -> Turn {
        let [first, second] = there;
        // Without an enemy it goes back to its team, or to the middle when nobody has it.
        let attackers = match self.owner {
            1 => second,
            2 => first,
            _ => first + second,
        };
        if attackers == 0 {
            let home = match self.owner {
                1 => -rules.gauge,
                2 => rules.gauge,
                _ => 0,
            };
            let step = (home - self.gauge).clamp(-rules.restore, rules.restore);
            self.gauge += step;
            return if step == 0 { Turn::Still } else { Turn::Moved };
        }
        let lead = second - first;
        let defended = match self.owner {
            1 => lead <= 0,
            2 => lead >= 0,
            _ => lead == 0,
        };
        if defended {
            return Turn::Contested;
        }
        let one = lead.signum();
        let before = self.gauge;
        self.gauge += rules.first_player * one + rules.each_more * (lead - one);
        let freed = self.owner != 0 && self.gauge.signum() != before.signum();
        if freed {
            self.owner = 0;
        }
        if self.gauge.abs() >= rules.gauge {
            self.gauge = rules.gauge * one;
            let team = if one < 0 { 1 } else { 2 };
            self.owner = team;
            return Turn::Taken(team);
        }
        if freed { Turn::Freed } else { Turn::Moved }
    }
}

/// The sites of a match and the points of its teams.
pub(super) struct Hold {
    pub rules: &'static SiteRules,
    pub sites: Vec<Site>,
    pub points: [i32; 2],
    /// How many of the milestones each team has reached.
    milestones: [usize; 2],
    /// The team that was last known to lead, once both have enough points.
    leads: Option<i32>,
}

impl Hold {
    pub fn new(rules: &'static SiteRules) -> Self {
        Self {
            rules,
            sites: rules.sites.iter().map(Site::new).collect(),
            points: [0; 2],
            milestones: [0; 2],
            leads: None,
        }
    }

    pub fn give(&mut self, team: i32, points: i32) {
        let own = &mut self.points[team as usize - 1];
        *own = (*own + points).min(self.rules.target);
    }

    /// Whether a player stands in one of the sites, where waiting is no idling.
    pub fn holds(&self, xyz: [f32; 3]) -> bool {
        self.sites.iter().any(|site| site.place.contains(xyz))
    }

    /// Who has won, once a team has all the points.
    fn decided(&self) -> Option<i32> {
        let target = self.rules.target;
        let there = self.points.contains(&target);
        there.then(|| more(self.points[0], self.points[1]))
    }
}

impl Match {
    /// The sites, for somebody who comes in.
    pub(super) fn site_info(&self, team: i32) -> io::Result<Option<Vec<u8>>> {
        let Some(hold) = &self.hold else {
            return Ok(None);
        };
        let users = |site: &Site| {
            let inside = site.inside.iter();
            let known = inside.filter_map(|id| self.members.iter().find(|it| it.id == *id));
            known
                .map(|member| SiteUser {
                    PlayerId: member.id as u32,
                    Ally: member.team == team,
                })
                .collect()
        };
        let sites = hold.sites.iter().map(|site| BattlegroundSiteInfo {
            Users: users(site),
            Id: site.place.id,
            NameId: site.place.name_id,
            State: site.owner,
        });
        let info = S_BASE_POINT_BATTLE_FIELD_NODEPOINT_INFO {
            Sites: sites.collect(),
        };
        info.encode().map(Some)
    }
}

impl Online {
    /// One second of the fight for the sites. Returns the winner when it is decided.
    pub(super) fn tick_sites(&mut self, it: &mut Match, now: Instant) -> io::Result<Option<i32>> {
        let Some(mut hold) = it.hold.take() else {
            return Ok(None);
        };
        let decided = self.pass_sites(it, &mut hold, now);
        it.hold = Some(hold);
        decided
    }

    fn pass_sites(
        &mut self,
        it: &mut Match,
        hold: &mut Hold,
        now: Instant,
    ) -> io::Result<Option<i32>> {
        let rules = hold.rules;
        let mut gauges = Vec::new();
        for site in &mut hold.sites {
            let standing = it.members.iter().filter(|member| member.stands());
            let inside: Vec<(i32, i32)> = standing
                .filter(|member| {
                    let player = self.players.get(&member.id);
                    player.is_some_and(|player| {
                        player.hp > 0 && site.place.contains([player.x, player.y, player.z])
                    })
                })
                .map(|member| (member.id, member.team))
                .collect();
            self.tell_who_moved(site, &inside)?;
            let count = |team| inside.iter().filter(|it| it.1 == team).count() as i32;
            let there = [count(1), count(2)];
            let before = (site.gauge, site.turn);
            let turn = site.pass(there, rules);
            site.turn = turn;
            // A site that nothing happens at is no news, but that it has stopped moving is.
            if turn != Turn::Still || before.1 != Turn::Still {
                gauges.push(BattlegroundSiteGauge {
                    Id: site.place.id,
                    First: there[0],
                    Second: there[1],
                    Gauge: site.gauge,
                    Change: site.gauge - before.0,
                });
            }
            match turn {
                Turn::Freed => {
                    let free = S_BATTLE_FIELD_STRONGHOLD_NONE_STATE { Id: site.place.id };
                    self.tell_match(it, &free.encode()?);
                }
                Turn::Taken(team) => {
                    for &(id, _) in inside.iter().filter(|it| it.1 == team) {
                        if let Some(member) = it.member(id) {
                            member.captures += 1;
                        }
                    }
                    let taken = S_BATTLE_FIELD_END_OCCUPATION {
                        Id: site.place.id,
                        NameId: site.place.name_id,
                        First: team == 1,
                        State: team,
                        Kind: TAKEN_BY_TEAM,
                        ..Default::default()
                    };
                    self.tell_match(it, &taken.encode()?);
                    self.tell_team(it, team, "SMT_BF_INFO_I_CAPTURE_TO_STRONGHOLD", &[])?;
                }
                _ => {}
            }
        }
        if !gauges.is_empty() {
            let gauges = S_BATTLE_FIELD_NODEPOINT_GAUGE_INFO { Sites: gauges };
            self.tell_match(it, &gauges.encode()?);
        }
        for team in [1, 2] {
            let held = hold.sites.iter().filter(|site| site.owner == team);
            let points = held.map(|site| site.place.points_a_second).sum();
            hold.give(team, points);
        }
        self.tell_about_points(it, hold)?;
        // The dead go back to their base after a moment.
        for member in &mut it.members {
            if member.gets_up_at.is_some_and(|at| now >= at) {
                member.gets_up_at = None;
                member.returns = true;
                member.ask(super::Call::ToBase);
            }
        }
        Ok(hold.decided())
    }

    fn tell_who_moved(&self, site: &mut Site, inside: &[(i32, i32)]) -> io::Result<()> {
        let now: Vec<i32> = inside.iter().map(|it| it.0).collect();
        let id = site.place.id;
        for player in now.iter().filter(|id| !site.inside.contains(id)) {
            self.tell(
                *player,
                &S_BATTLE_FIELD_USER_OCCUPIABLE_ENTER { Id: id }.encode()?,
            );
        }
        for player in site.inside.iter().filter(|id| !now.contains(id)) {
            self.tell(
                *player,
                &S_BATTLE_FIELD_USER_OCCUPIABLE_LEAVE { Id: id }.encode()?,
            );
        }
        site.inside = now;
        Ok(())
    }

    /// Announces milestones and a change of the lead, to each team in its own words.
    fn tell_about_points(&self, it: &Match, hold: &mut Hold) -> io::Result<()> {
        for team in [1, 2] {
            let index = team as usize - 1;
            let next = hold.rules.milestones.get(hold.milestones[index]);
            let Some(&reached) = next.filter(|&&next| hold.points[index] >= next) else {
                continue;
            };
            hold.milestones[index] += 1;
            let points = [("TensionPoint", &*reached.to_string())];
            self.tell_team(it, team, "SMT_BF_REACH_TENSION_POINT_OUR_TEAM", &points)?;
            let enemy = "SMT_BF_REACH_TENSION_POINT_ENEMY_TEAM";
            self.tell_team(it, 3 - team, enemy, &points)?;
        }
        let [first, second] = hold.points;
        if first.min(second) < hold.rules.lead_counts_from || first == second {
            return Ok(());
        }
        let leader = more(first, second);
        if hold.leads.replace(leader).is_some_and(|it| it != leader) {
            let own = "SMT_BATTLEFIELD_TURNAROUND_TEAMPOINT_OUR";
            self.tell_team(it, leader, own, &[])?;
            let enemy = "SMT_BATTLEFIELD_TURNAROUND_TEAMPOINT_ENEMY";
            self.tell_team(it, 3 - leader, enemy, &[])?;
        }
        Ok(())
    }

    pub(super) fn tell_team(
        &self,
        it: &Match,
        team: i32,
        name: &str,
        params: &[(&str, &str)],
    ) -> io::Result<()> {
        let frames = system_message(name, params)?;
        for member in it.team(team).filter(|member| member.is_here()) {
            self.tell_all_of(member.id, &frames);
        }
        Ok(())
    }

    /// `victim` gets up at its base in a moment, and its client counts the seconds.
    pub(super) fn wait_for_revival(
        &self,
        it: &mut Match,
        victim: i32,
        now: Instant,
    ) -> io::Result<()> {
        let Some(wait) = it.hold.as_ref().map(|hold| hold.rules.revival) else {
            return Ok(());
        };
        let fighting = matches!(it.phase, Phase::Fighting { .. });
        if let Some(member) = it.member(victim).filter(|_| fighting) {
            member.gets_up_at = Some(now + wait);
            self.tell(victim, &revival_window(wait).encode()?);
        }
        Ok(())
    }
}

fn revival_window(wait: Duration) -> S_SHOW_DEAD_UI {
    S_SHOW_DEAD_UI {
        // Of this kind it counts seconds.
        MinutesRemaining: wait.as_secs() as i32,
        ..crate::combat::watch_prompt()
    }
}

/// `S_INIT_BASE_POINT_BATTLE_FIELD` for `team`.
pub(super) fn begun(it: &Match, team: i32) -> S_INIT_BASE_POINT_BATTLE_FIELD {
    let enemies = it.team(3 - team);
    let here = enemies.filter(|member| member.is_here());
    let leader = here.chain(it.team(3 - team)).next();
    S_INIT_BASE_POINT_BATTLE_FIELD {
        EnemyLeader: leader
            .map(|leader| BattlegroundLeader {
                PlayerId: leader.id as u32,
                GameId: game_id(leader.id),
            })
            .into_iter()
            .collect(),
        Id: it.field.id,
        Team: team,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> &'static SiteRules {
        let field = tera_assets::battleground(30).unwrap();
        field.sites.as_ref().unwrap()
    }

    fn site() -> Site {
        Site::new(&rules().sites[0])
    }

    /// Lets seconds go by until something else than moving happens.
    fn until_news(site: &mut Site, there: [i32; 2]) -> (Turn, i32) {
        for second in 1..200 {
            let turn = site.pass(there, rules());
            if turn != Turn::Moved {
                return (turn, second);
            }
        }
        panic!("nothing happened");
    }

    #[test]
    fn a_site_goes_to_whoever_is_more() {
        let mut site = site();
        assert_eq!(site.pass([0, 0], rules()), Turn::Still);
        // One alone needs 13 seconds, three need 8.
        assert_eq!(until_news(&mut site, [1, 0]), (Turn::Taken(1), 13));
        assert_eq!((site.owner, site.gauge), (1, -100));
        assert_eq!(site.pass([1, 0], rules()), Turn::Still);
        let mut other = self::site();
        assert_eq!(until_news(&mut other, [0, 3]), (Turn::Taken(2), 8));
        // As many defenders as attackers hold it, one more takes it away and then has it.
        assert_eq!(site.pass([2, 2], rules()), Turn::Contested);
        assert_eq!(site.pass([2, 1], rules()), Turn::Contested);
        assert_eq!(site.gauge, -100);
        assert_eq!(until_news(&mut site, [1, 2]), (Turn::Freed, 13));
        assert_eq!((site.owner, site.gauge), (0, 4));
        assert_eq!(until_news(&mut site, [1, 2]), (Turn::Taken(2), 12));
    }

    #[test]
    fn a_site_left_alone_goes_back() {
        let mut site = site();
        site.pass([1, 0], rules());
        assert_eq!(site.gauge, -8);
        // Nobody has it: it goes back to the middle, but not while somebody is there.
        assert_eq!(site.pass([1, 1], rules()), Turn::Contested);
        assert_eq!(until_news(&mut site, [0, 0]), (Turn::Still, 5));
        assert_eq!(site.gauge, 0);
        // Its own team gets it back, whether somebody is there or not.
        until_news(&mut site, [1, 0]);
        site.pass([0, 1], rules());
        assert_eq!(site.gauge, -92);
        assert_eq!(until_news(&mut site, [1, 0]), (Turn::Still, 5));
        assert_eq!((site.owner, site.gauge), (1, -100));
    }

    #[test]
    fn points_end_at_the_target() {
        let mut hold = Hold::new(rules());
        assert_eq!(hold.rules.target, 5_000);
        hold.give(1, 4_999);
        assert_eq!(hold.decided(), None);
        hold.give(1, 10);
        assert_eq!((hold.points, hold.decided()), ([5_000, 0], Some(1)));
        hold.give(2, 6_000);
        assert_eq!(hold.decided(), Some(super::super::DRAW));
    }
}
