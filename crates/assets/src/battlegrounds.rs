// SPDX-License-Identifier: AGPL-3.0-only
//! The battlegrounds the server runs (`services/battlegrounds.tsv`). The client knows more of
//! them; those without a row are not offered.

use std::{sync::OnceLock, time::Duration};

use crate::table::{Row, rows};

/// Where a team begins, and the door that keeps it there until the battle begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeamBase {
    pub xyz: [f32; 3],
    pub heading: i16,
    pub door: u32,
}

/// What the members of a team get at the end of a match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BattlegroundPay {
    /// Points of [`Battleground::reputation`].
    pub points: i32,
    /// How many of [`Battleground::item`].
    pub items: u32,
}

/// Who makes the teams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamEntry {
    /// A party is a team.
    Party,
    /// Everybody comes alone, and the server makes the teams.
    Alone,
    /// The server makes the teams of parties and of players who come alone.
    Anybody,
}

/// A site that a team can take and hold.
#[derive(Clone, Debug, PartialEq)]
pub struct BattlegroundSite {
    pub id: i32,
    /// `StrSheet_BattleField`
    pub name_id: i32,
    pub xyz: [f32; 3],
    pub radius: f32,
    /// How far it reaches down and up.
    pub below: f32,
    pub above: f32,
    /// What it brings its team.
    pub points_a_second: i32,
}

impl BattlegroundSite {
    pub fn contains(&self, [x, y, z]: [f32; 3]) -> bool {
        let up = z - self.xyz[2];
        (x - self.xyz[0]).hypot(y - self.xyz[1]) <= self.radius
            && (-self.below..=self.above).contains(&up)
    }
}

/// How teams fight for sites (`services/battleground_site_rules.tsv`,
/// `services/battleground_sites.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct SiteRules {
    /// The points that win.
    pub target: i32,
    /// What a kill brings the team.
    pub kill_points: i32,
    /// A site belongs to a team once it has pulled its gauge so far.
    pub gauge: i32,
    /// What one player more than the enemy pulls in a second, and each beyond that.
    pub first_player: i32,
    pub each_more: i32,
    /// What the gauge goes back in a second when no enemy is there.
    pub restore: i32,
    /// What a capture brings each player who took part, on the scoreboard.
    pub capture_points: i32,
    /// Until the dead get up at their base.
    pub revival: Duration,
    /// The abnormalities that protect whoever has just got up there.
    pub protection: Vec<u32>,
    /// A change of the lead is announced once both teams have so many points.
    pub lead_counts_from: i32,
    /// Points that are announced.
    pub milestones: Vec<i32>,
    pub sites: Vec<BattlegroundSite>,
}

/// A battleground. Without sites it is one of rounds: a round is won when nobody of the other team
/// is left. With sites there is one long round, and points decide.
#[derive(Clone, Debug, PartialEq)]
pub struct Battleground {
    pub id: i32,
    /// `BattleField@type` as the packets number it.
    pub kind: i32,
    pub continent: i32,
    pub entry: TeamEntry,
    pub team_size: usize,
    pub min_level: i32,
    pub max_level: i32,
    /// How long the doors stay closed before each round.
    pub prepare: Duration,
    /// The longest a round goes on.
    pub round: Duration,
    pub rounds: i32,
    pub rounds_to_win: i32,
    /// From the end of a round until everybody is back at its base.
    pub round_result: Duration,
    /// From the end of the match until everybody has to leave.
    pub exit: Duration,
    /// Until somebody who has been in a match may ask for another one.
    pub cooldown: Duration,
    /// Whoever does not move for so long in a round has deserted.
    pub idle: Duration,
    pub kill_points: i32,
    pub assist_points: i32,
    pub reputation: i32,
    pub item: u32,
    pub win: BattlegroundPay,
    /// Also for a draw.
    pub lose: BattlegroundPay,
    pub bases: [TeamBase; 2],
    pub sites: Option<SiteRules>,
}

/// A monster that comes into matches (`services/battleground_monsters.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct BattlegroundMonster {
    battleground: i32,
    pub hunting_zone_id: u16,
    pub template_id: u32,
    pub xyz: [f32; 3],
    pub heading: i16,
    /// From the opening of the match until it comes.
    pub first: Duration,
    /// From its death until it comes again, if it does.
    pub again: Option<Duration>,
    /// What defeating it brings the team.
    pub points: i32,
    /// The abnormality it gives whoever struck last, or the whole team.
    pub effect: u32,
    pub whole_team: bool,
    /// The abnormality it wears itself.
    pub carries: u32,
    /// `StrSheet_MonsterBehavior` text that tells of its coming.
    pub announcement: Option<i32>,
}

/// The monsters of matches in `battleground`.
pub fn battleground_monsters(
    battleground: i32,
) -> impl Iterator<Item = &'static BattlegroundMonster> {
    static TABLE: OnceLock<Vec<BattlegroundMonster>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::BATTLEGROUND_MONSTERS)
            .map(|row| {
                let again: u64 = row.get(8);
                let announcement: i32 = row.get(13);
                BattlegroundMonster {
                    battleground: row.get(0),
                    hunting_zone_id: row.get(1),
                    template_id: row.get(2),
                    xyz: [row.get(3), row.get(4), row.get(5)],
                    heading: heading(row.get(6)),
                    first: Duration::from_secs(row.get(7)),
                    again: (again > 0).then(|| Duration::from_secs(again)),
                    points: row.get(9),
                    effect: row.get(10),
                    whole_team: row.get::<u8>(11) != 0,
                    carries: row.get(12),
                    announcement: (announcement > 0).then_some(announcement),
                }
            })
            .collect()
    });
    let its = move |monster: &&BattlegroundMonster| monster.battleground == battleground;
    table.iter().filter(its)
}

fn heading(degrees: f32) -> i16 {
    (degrees * 65_536.0 / 360.0) as i32 as i16
}

fn site_rules(battleground: i32) -> Option<SiteRules> {
    let mut known = rows(crate::tables::BATTLEGROUND_SITE_RULES);
    let row = known.find(|row| row.get::<i32>(0) == battleground)?;
    let sites = rows(crate::tables::BATTLEGROUND_SITES);
    let sites = sites.filter(|row| row.get::<i32>(0) == battleground);
    Some(SiteRules {
        target: row.get(1),
        kill_points: row.get(2),
        gauge: row.get(3),
        first_player: row.get(4),
        each_more: row.get(5),
        restore: row.get(6),
        capture_points: row.get(7),
        revival: Duration::from_secs(row.get(8)),
        lead_counts_from: row.get(9),
        milestones: row
            .text(10)
            .split(',')
            .map(|points| points.parse().expect("points of a milestone"))
            .collect(),
        protection: row
            .text(11)
            .split(',')
            .map(|id| id.parse().expect("an abnormality"))
            .collect(),
        sites: sites
            .map(|row| BattlegroundSite {
                id: row.get(1),
                name_id: row.get(2),
                xyz: [row.get(3), row.get(4), row.get(5)],
                radius: row.get(6),
                below: row.get(7),
                above: row.get(8),
                points_a_second: row.get(9),
            })
            .collect(),
    })
}

fn base(row: &Row, from: usize) -> TeamBase {
    TeamBase {
        xyz: [row.get(from), row.get(from + 1), row.get(from + 2)],
        heading: heading(row.get(from + 3)),
        door: row.get(from + 4),
    }
}

/// Every battleground that is offered.
pub fn battlegrounds() -> &'static [Battleground] {
    static TABLE: OnceLock<Vec<Battleground>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::BATTLEGROUNDS)
            .map(|row| {
                let seconds = |column| Duration::from_secs(row.get(column));
                Battleground {
                    id: row.get(0),
                    kind: row.get(1),
                    continent: row.get(2),
                    entry: match row.text(3) {
                        "party" => TeamEntry::Party,
                        "alone" => TeamEntry::Alone,
                        "anybody" => TeamEntry::Anybody,
                        other => panic!("unknown way into a battleground {other}"),
                    },
                    team_size: row.get(4),
                    min_level: row.get(5),
                    max_level: row.get(6),
                    prepare: seconds(7),
                    round: seconds(8),
                    rounds: row.get(9),
                    rounds_to_win: row.get(10),
                    round_result: seconds(11),
                    exit: seconds(12),
                    cooldown: seconds(13) * 60,
                    idle: seconds(14),
                    kill_points: row.get(15),
                    assist_points: row.get(16),
                    reputation: row.get(17),
                    win: BattlegroundPay {
                        points: row.get(18),
                        items: row.get(21),
                    },
                    lose: BattlegroundPay {
                        points: row.get(19),
                        items: row.get(22),
                    },
                    item: row.get(20),
                    bases: [base(&row, 23), base(&row, 28)],
                    sites: site_rules(row.get(0)),
                }
            })
            .collect()
    })
}

pub fn battleground(id: i32) -> Option<&'static Battleground> {
    battlegrounds().iter().find(|known| known.id == id)
}

/// Whether matches are fought on the continent `continent`.
pub fn is_battleground(continent: i32) -> bool {
    battlegrounds()
        .iter()
        .any(|known| known.continent == continent)
}

/// How a match ended for a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchResult {
    Won,
    Drawn,
    Lost,
}

/// How ratings change (`services/battleground_rating.tsv`).
struct RatingRule {
    first: i32,
    won: f64,
    drawn: f64,
    lost: f64,
    /// Ten times as likely to win are players with so much more.
    spread: f64,
    step: f64,
    step_from: f64,
    step_range: f64,
    step_least: f64,
}

fn rating_rule() -> &'static RatingRule {
    static RULE: OnceLock<RatingRule> = OnceLock::new();
    RULE.get_or_init(|| {
        let row = rows(crate::tables::BATTLEGROUND_RATING).next();
        let row = row.expect("the rule for ratings");
        RatingRule {
            first: row.get(0),
            won: row.get(1),
            drawn: row.get(2),
            lost: row.get(3),
            spread: row.get(4),
            step: row.get(5),
            step_from: row.get(6),
            step_range: row.get(7),
            step_least: row.get(8),
        }
    })
}

/// The rating of somebody who has not fought in a battleground yet.
pub fn first_rating() -> i32 {
    rating_rule().first
}

/// What a match changes on the rating `own` against a team that has `theirs` on average: the more,
/// the less the result was to be expected, and the less, the higher `own` is.
pub fn rating_change(result: MatchResult, own: i32, theirs: i32) -> i32 {
    let rule = rating_rule();
    let (own, theirs) = (f64::from(own), f64::from(theirs));
    let expected = 1.0 / (10f64.powf((theirs - own) / rule.spread) + 1.0);
    let step = rule.step / (10f64.powf((own - rule.step_from) / rule.step_range) + rule.step_least);
    let result = match result {
        MatchResult::Won => rule.won,
        MatchResult::Drawn => rule.drawn,
        MatchResult::Lost => rule.lost,
    };
    ((result - expected) * step) as i32
}

#[cfg(test)]
mod tests {
    use super::{MatchResult::*, *};

    #[test]
    fn a_rating_moves_with_how_little_the_result_was_expected() {
        let equal = [Won, Drawn, Lost].map(|result| rating_change(result, 1000, 1000));
        assert_eq!(equal, [37, 0, -33]);
        let against_better = [Won, Drawn, Lost].map(|result| rating_change(result, 1000, 1400));
        assert_eq!(against_better, [64, 27, -6]);
        let against_worse = [Won, Drawn, Lost].map(|result| rating_change(result, 1400, 1000));
        assert_eq!(against_worse, [6, -20, -44]);
        assert_eq!(rating_change(Lost, 1000, i32::MAX), 0);
        assert!(rating_change(Won, 3000, 3000) < 1);
    }
}
