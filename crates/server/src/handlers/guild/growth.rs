// SPDX-License-Identifier: AGPL-3.0-only
//! The level of a guild and the skills it learns. Members bring experience when they reach
//! certain levels; the store books it together with their level. Skills that work by themselves
//! are passivities of every member.

use tera_database::{PerkRefusal, PerkTerms};

use super::*;
use crate::world::Visit;

/// Why `visit` cannot choose skills now, as when it learns its own.
pub(crate) fn busy(visit: &Visit) -> Option<&'static str> {
    if visit.combat.in_combat() {
        Some("SMT_CANT_LEARN_SKILL_IN_COMBAT")
    } else if visit.flying() {
        Some("SMT_CANT_LEARN_SKILL_IN_PEGASUS")
    } else if visit.gathering.deadline().is_some() {
        Some("SMT_CANT_LEARN_SKILL_WHILE_PICKING")
    } else if visit.moving() || visit.combat.active_skill_id().is_some() {
        Some("SMT_CANT_LEARN_SKILL_SHORTCUTCHANGE")
    } else {
        None
    }
}

/// Follows up on what happened to the guild of `visit`: experience the character brought, and
/// skills that came or went, also with the guild itself.
pub(crate) async fn settle(ctx: &ServerContext, visit: &mut Visit) -> io::Result<Frames> {
    if visit.take_guild_exp() {
        let player = visit.character().Id;
        in_hall(ctx, move |hall| {
            let guild = hall.store.guild_of(player).map_err(io::Error::other)?;
            guild.map_or(Ok(()), |guild| hall.grow(guild))
        })
        .await?;
    }
    if !visit.take_perk_change() {
        return Ok(Vec::new());
    }
    visit.refresh_stat_inputs().await?;
    visit.refresh_stats()
}

impl Hall<'_> {
    /// Tells the members the level and experience of `guild`, after they changed.
    pub(super) fn grow(&mut self, guild: i32) -> io::Result<()> {
        let rules = &self.catalog.guild_rules;
        let grown = self
            .store
            .settle_guild_level(guild, |exp| rules.level(exp))
            .map_err(io::Error::other)?;
        let Some(grown) = grown else {
            return Ok(());
        };
        let mut news = vec![
            S_GUILD_LEVEL_INFO_CHANGED {
                GuildId: guild,
                Level: grown.level,
                Exp: grown.exp,
            }
            .encode()?,
        ];
        if grown.level == grown.from {
            self.tell_guild(guild, &news, None);
            return Ok(());
        }
        news.push(
            S_GUILD_POINT_INFO_CHANGED {
                GuildId: guild,
                Points: grown.points,
            }
            .encode()?,
        );
        news.extend(system_message(
            "SMT_CHANGE_GUILDLEVEL",
            &[("GuildLevel", &grown.level.to_string())],
        )?);
        self.tell_guild(guild, &news, None);
        // The experience for the next level.
        match self.guild(guild)? {
            Some(guild) => self.show_guild(&guild),
            None => Ok(()),
        }
    }

    /// The leader chooses skills; they work for all members at once.
    pub(super) fn learn(&mut self, player: i32, wanted: &[WantedPerkEntry]) -> io::Result<Frames> {
        let perks = &self.rules().perks;
        let terms = wanted.iter().map(|wanted| {
            let perk = perks.get(&wanted.SkillId)?;
            Some(PerkTerms {
                id: perk.id,
                level: perk.level,
                points: perk.points,
                previous: perk.previous,
            })
        });
        // No client asks for more than there are, or for nothing.
        if wanted.is_empty() || wanted.len() > perks.len() {
            return Ok(Vec::new());
        }
        let Some(terms) = terms.collect::<Option<Vec<_>>>() else {
            return Ok(Vec::new());
        };
        let learned = self.store.learn_guild_perks(player, &terms);
        let refusal = match learned.map_err(io::Error::other)? {
            Ok(guild) => {
                self.learned(guild)?;
                return Ok(vec![S_RESULT_LEARN_GUILD_PERK { Learned: true }.encode()?]);
            }
            Err(PerkRefusal::Points) => "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_POINT",
            Err(PerkRefusal::GuildLevel) => "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_LEVEL",
            Err(PerkRefusal::Previous) => "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_PRE_SKILL",
            Err(PerkRefusal::NoAuthority | PerkRefusal::Known) => "SMT_SKILL_LEARN_FAILED",
        };
        system_message(refusal, &[])
    }

    fn learned(&self, guild: i32) -> io::Result<()> {
        let Some(guild) = self.guild(guild)? else {
            return Ok(());
        };
        let mut news = vec![frames::perks(&guild, self.rules())?];
        news.push(
            S_GUILD_ACCOUNT_LIMIT_INFO_CHANGED {
                GuildId: guild.id,
                Accounts: self.account_limit(&guild.perks) as i32,
            }
            .encode()?,
        );
        news.extend(system_message("SMT_LEARN_GUILD_SKILL_SUCCESS", &[])?);
        self.tell_guild(guild.id, &news, None);
        let online = self.players.lock();
        for member in online.guilds.online_members(guild.id) {
            online.perks_changed(member);
        }
        Ok(())
    }
}
