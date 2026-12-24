// SPDX-License-Identifier: AGPL-3.0-only
//! The skills a guild master uses for all (`quest/guild_skills.tsv`): Convergence asks the members
//! whether they want to come, Battle Will and Impregnable strengthen them against other players.
//! They cost guild funds. Rights, the skill and the funds are checked in the transaction that
//! takes the funds.
//!
//! None of them reaches members in dungeons and battlegrounds. Nobody is summoned out of a fight,
//! out of the air or from the dead either, neither when the master asks nor when the member says
//! yes, and nobody summons from such a place.

use tera_assets::GuildSkill;
use tera_database::GuildSkillRefusal;

use super::*;
use crate::{
    combat::{encode_action_skill_id, skill_template},
    world::Visit,
};

/// Whether guild skills reach the player where it is.
fn reaches(visit: &Visit) -> bool {
    visit.entered()
        && visit.vitals().hp > 0
        && !visit.world_space().is_dungeon()
        && !visit.in_battleground()
}

/// Whether the player may be taken away from where it is, and others be brought there. A copy of a
/// map is no such place: others would come into their own.
pub(crate) fn may_be_summoned(visit: &Visit) -> bool {
    reaches(visit)
        && visit.world_space().copy().is_none()
        && !visit.airborne()
        && !visit.combat.in_combat()
        && visit.combat.active_skill_id().is_none()
        && !duels(visit)
}

/// Whether the player duels, alone or in a group, the countdown included.
fn duels(visit: &Visit) -> bool {
    let (me, online) = (visit.character().Id, visit.online().lock());
    online.opponent(me).is_some() || online.bound_by_group_duel(me)
}

/// Gives the player what a skill of its guild gives, where it reaches it.
pub(crate) fn receive(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    abnormality: u32,
) -> io::Result<Frames> {
    let duration = catalog.abnormality_duration(abnormality);
    match duration.filter(|_| reaches(visit)) {
        Some(duration) => visit.apply_abnormality(abnormality, duration),
        None => Ok(Vec::new()),
    }
}

/// Uses the skill the guild master asked for.
pub(crate) async fn start(
    ctx: &ServerContext,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Frames> {
    let asked = C_START_GUILD_SKILL::decode(packet)?.SkillId;
    let refused = |reason: Option<&str>| {
        let mut frames = match reason {
            Some(reason) => system_message(reason, &[])?,
            None => Vec::new(),
        };
        frames.push(S_CANNOT_START_SKILL { SkillId: asked }.encode()?);
        Ok(frames)
    };
    let Some(skill) = tera_assets::guild_skill(skill_template(asked)) else {
        return refused(None);
    };
    if visit.vitals().hp <= 0 || visit.combat.is_resting(skill.id) {
        return refused(None);
    }
    let player = visit.character().Id;
    let summons = skill.abnormality.is_none();
    if summons && !may_be_summoned(visit) {
        return refused(Some("SMT_SUMMON_PARTY_INVALID_LOCATION"));
    }
    let paid = in_hall(ctx, move |hall| hall.pay_skill(player, skill)).await?;
    let guild = match paid {
        Ok(guild) => guild,
        Err(GuildSkillRefusal::NoAuthority) => {
            return refused(Some("SMT_GUILD_SKILL_FAIL_AUTHORITY"));
        }
        Err(GuildSkillRefusal::NoFunds) => return refused(Some("SMT_GUILD_SKILL_FAIL_NOCOIN")),
        Err(GuildSkillRefusal::NotLearned) => return refused(None),
    };
    visit.combat.rest(skill.id, skill.cooldown);
    call(ctx, visit, guild, skill);
    let cooldown = S_START_COOLTIME_SKILL {
        SkillId: encode_action_skill_id(skill.id),
        Milliseconds: skill.cooldown.as_millis() as i32,
        UsedStacks: 0,
        NextStackMilliseconds: 0,
    };
    Ok(vec![cooldown.encode()?])
}

/// Lets the sessions of all members in the world know.
fn call(ctx: &ServerContext, visit: &Visit, guild: i32, skill: GuildSkill) {
    let player = visit.character().Id;
    let (zone, xyz) = visit.location();
    let online = ctx.players.lock();
    for member in online.guilds.online_members(guild) {
        let event = match skill.abnormality {
            Some(abnormality) => WorkEvent::GuildEffect(abnormality),
            None if member == player => continue,
            None => WorkEvent::GuildSummons {
                from: visit.character().Name.clone(),
                zone,
                xyz,
                heading: visit.heading(),
            },
        };
        if let Some(member) = online.players.get(&member) {
            let _ = member.work_mailbox.try_send(event);
        }
    }
}

impl Hall<'_> {
    /// Takes what `skill` costs from the guild `player` leads, and tells the members.
    fn pay_skill(
        &mut self,
        player: i32,
        skill: GuildSkill,
    ) -> io::Result<Result<i32, GuildSkillRefusal>> {
        let paid = self
            .store
            .pay_guild_skill(player, skill.id as i32, skill.funds)
            .map_err(io::Error::other)?;
        let (guild, funds) = match paid {
            Ok(paid) => paid,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let left = S_GUILD_MONEY_INFO_CHANGED {
            GuildId: guild,
            Funds: funds,
        };
        self.tell_guild(guild, &[left.encode()?], None);
        Ok(Ok(guild))
    }
}
