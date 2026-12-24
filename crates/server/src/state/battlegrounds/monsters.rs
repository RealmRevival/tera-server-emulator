// SPDX-License-Identifier: AGPL-3.0-only
//! Monsters that come into a match at their time and bring whoever defeats them points and an
//! effect (`services/battleground_monsters.tsv`). The NPCs put them there ([`Arrival`]).

use std::io;

use tera_assets::BattlegroundMonster;
use tera_datacenter::QuestNpc;
use tokio::time::Instant;

use super::{Call, Match, Phase};
use crate::{npcs::WorldSpace, online::Online};

/// A monster that comes into a match now.
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub space: WorldSpace,
    pub monster: &'static BattlegroundMonster,
}

/// A monster of a match, and when it comes the next time.
#[derive(Clone, Copy, Debug)]
pub(super) struct Expected {
    monster: &'static BattlegroundMonster,
    at: Option<Instant>,
}

/// The monsters of a match that opens `now`.
pub(super) fn expected(battleground: i32, now: Instant) -> Vec<Expected> {
    tera_assets::battleground_monsters(battleground)
        .map(|monster| Expected {
            monster,
            at: Some(now + monster.first),
        })
        .collect()
}

impl Match {
    /// The monsters that are due.
    pub(super) fn arrivals(&mut self, now: Instant) -> Vec<Arrival> {
        if matches!(self.phase, Phase::Over { .. }) {
            return Vec::new();
        }
        let space = WorldSpace::Copy(self.field.continent, self.copy);
        let due = self.monsters.iter_mut();
        let due = due.filter(|it| it.at.is_some_and(|at| now >= at));
        due.map(|it| {
            it.at = None;
            Arrival {
                space,
                monster: it.monster,
            }
        })
        .collect()
    }
}

impl Online {
    /// `killer` has struck the last blow at `npc`, called `name`. What a monster of its match
    /// brings goes to its team.
    pub(crate) fn battleground_monster_fell(
        &mut self,
        killer: i32,
        (npc, name): (QuestNpc, &str),
        now: Instant,
    ) -> io::Result<()> {
        let found = self.battlegrounds.match_of(killer).map(|it| it.copy);
        let Some(mut it) = found.and_then(|copy| self.battlegrounds.matches.remove(&copy)) else {
            return Ok(());
        };
        let told = self.monster_fell(&mut it, killer, (npc, name), now);
        self.battlegrounds.matches.insert(it.copy, it);
        told
    }

    fn monster_fell(
        &mut self,
        it: &mut Match,
        killer: i32,
        (npc, name): (QuestNpc, &str),
        now: Instant,
    ) -> io::Result<()> {
        let fighting = matches!(it.phase, Phase::Fighting { .. });
        let mut known = it.monsters.iter_mut();
        let Some(expected) = known.find(|it| {
            let its = (it.monster.hunting_zone_id, it.monster.template_id);
            it.at.is_none() && its == (npc.hunting_zone_id, npc.template_id)
        }) else {
            return Ok(());
        };
        let monster = expected.monster;
        expected.at = monster.again.map(|after| now + after);
        let Some(member) = it.member(killer).filter(|member| member.is_here()) else {
            return Ok(());
        };
        let (team, killer_name) = (member.team, member.name.clone());
        if !fighting {
            return Ok(());
        }
        if let Some(hold) = &mut it.hold {
            hold.give(team, monster.points);
        }
        let blessed = |id: i32| monster.whole_team || id == killer;
        for member in it.members.iter_mut().filter(|it| it.team == team) {
            if member.stands() && blessed(member.id) {
                member.ask(Call::Bless(monster.effect));
            }
        }
        if monster.points > 0 {
            let params = [("UserName", &*killer_name), ("NpcName", name)];
            self.tell_team(it, team, "SMT_BATTLEFIELD_OUR_KILL_MONSTER", &params)?;
            self.tell_team(it, 3 - team, "SMT_BATTLEFIELD_ENEMY_KILL_MONSTER", &params)?;
        }
        Ok(())
    }
}
