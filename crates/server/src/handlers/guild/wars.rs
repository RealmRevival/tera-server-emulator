// SPDX-License-Identifier: AGPL-3.0-only
//! Wars between guilds: declaring one by the name of the guild, answering the declaration of
//! another, withdrawing, surrendering, the window with the wars that run and the history. The
//! store keeps the rules (`guilds/wars.rs`); `state/guild/war.rs` makes the members hostile.

use tera_database::{War, WarChange, WarDeed, WarRefusal, WarSide};

use super::*;

/// The entries on a page of the history.
const HISTORY_PAGE: usize = 10;

type Answer<T> = Result<T, WarRefusal>;

pub(super) async fn dispatch(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Frames> {
    match code {
        opcode::C_OPEN_GUILD_WAR_WINDOW => {
            return in_hall(ctx, move |hall| hall.wars(player)).await;
        }
        opcode::C_VIEW_GUILD_WAR => {
            let page = C_VIEW_GUILD_WAR::decode(packet)?.Page;
            return in_hall(ctx, move |hall| hall.war_history(player, page)).await;
        }
        _ => {}
    }
    // Nobody decides about wars from a dungeon or a battleground.
    let away = {
        let online = ctx.players.lock();
        let player = online.players.get(&player);
        player.is_some_and(|player| player.instance.is_some() || player.side.is_some())
    };
    if away {
        return system_message("SMT_GUILD_WAR_CANT_CONTROL", &[]);
    }
    let name = match code {
        opcode::C_CHECK_TO_DECLARE_GUILD_WAR => C_CHECK_TO_DECLARE_GUILD_WAR::decode(packet)?.Name,
        opcode::C_DECLARE_GUILD_WAR => C_DECLARE_GUILD_WAR::decode(packet)?.Name,
        _ => String::new(),
    };
    let other = match code {
        opcode::C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR => {
            C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR::decode(packet)?.GuildId
        }
        opcode::C_OPPOSITE_DECLARE_GUILD_WAR => {
            C_OPPOSITE_DECLARE_GUILD_WAR::decode(packet)?.GuildId
        }
        opcode::C_WITHDRAW_GUILD_WAR => C_WITHDRAW_GUILD_WAR::decode(packet)?.GuildId,
        opcode::C_REQUEST_GUILD_WAR_PENALTY_INFO => {
            C_REQUEST_GUILD_WAR_PENALTY_INFO::decode(packet)?.GuildId
        }
        opcode::C_GIVE_UP_GUILD_WAR => C_GIVE_UP_GUILD_WAR::decode(packet)?.GuildId,
        _ => 0,
    };
    in_hall(ctx, move |hall| {
        let answer = match code {
            opcode::C_CHECK_TO_DECLARE_GUILD_WAR => hall.check_war(player, name.trim())?,
            opcode::C_DECLARE_GUILD_WAR => hall.declare_war(player, name.trim())?,
            opcode::C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR => hall.check_answer(player, other)?,
            opcode::C_OPPOSITE_DECLARE_GUILD_WAR => hall.begin_war(player, other, true)?,
            opcode::C_WITHDRAW_GUILD_WAR => hall.withdraw_war(player, other)?,
            opcode::C_REQUEST_GUILD_WAR_PENALTY_INFO => hall.war_penalty(player, other)?,
            _ => hall.surrender(player, other)?,
        };
        let surrenders = matches!(
            code,
            opcode::C_REQUEST_GUILD_WAR_PENALTY_INFO | opcode::C_GIVE_UP_GUILD_WAR
        );
        match answer {
            Ok(frames) => Ok(frames),
            Err(refusal) => refused(refusal, surrenders),
        }
    })
    .await
}

fn refused(refusal: WarRefusal, surrenders: bool) -> io::Result<Frames> {
    let name = match refusal {
        WarRefusal::NoAuthority => "SMT_GUILDWAR_CANT_SURRENDER_NO_AUTHORITY",
        WarRefusal::NoSuchGuild => "SMT_GUILD_WAR_CANT_DECLARE_NOGUILD",
        WarRefusal::OwnGuild => "SMT_GUILDWAR_CANT_DECLARER_GUILDNAME3",
        WarRefusal::AlreadyAtWar => "SMT_GUILDWAR_CANT_DECLARER_GUILDNAME1",
        WarRefusal::NotAtWar => "SMT_GUILDWAR_FAIL_REQUEST",
        WarRefusal::TooManyDeclared => "SMT_GUILDWAR_CANT_DECLARE_MAXCOUNT",
        WarRefusal::TooManyReceived => "SMT_GUILDWAR_CANT_DECLARER_GUILDNAME7",
        WarRefusal::NotEnoughFunds if surrenders => "SMT_GUILD_WAR_CANT_SURRENDER_GUILDMONEY",
        WarRefusal::NotEnoughFunds => "SMT_GUILD_WAR_CANT_DECLARE_GUILDMONEY",
        WarRefusal::Resting(seconds) | WarRefusal::TooEarly(seconds) => {
            let name = match refusal {
                WarRefusal::Resting(_) => "SMT_GUILDWAR_CANT_DECLARER_GUILDNAME2",
                _ => "SMT_GUILDWAR_CANT_SURRENDER",
            };
            return system_message(name, &[("RESTCOOLTIME", &seconds.to_string())]);
        }
    };
    system_message(name, &[])
}

/// A number for a field the client reads as 32 bits.
fn small(number: i64) -> i32 {
    i32::try_from(number).unwrap_or(i32::MAX)
}

fn entry(war: War) -> GuildWarEntry {
    let [declarer, target]: [WarSide; 2] = war.sides;
    GuildWarEntry {
        DeclarerName: declarer.name,
        DeclarerEmblem: declarer.emblem,
        TargetName: target.name,
        TargetEmblem: target.emblem,
        DeclarerId: declarer.guild.into(),
        DeclarerDeclared: declarer.declared,
        DeclarerKills: declarer.kills,
        DeclarerSpent: declarer.spent,
        DeclarerUpkeep: small(declarer.upkeep),
        DeclarerOver: declarer.over,
        TargetId: target.guild.into(),
        TargetDeclared: target.declared,
        TargetKills: target.kills,
        TargetSpent: target.spent,
        TargetUpkeep: small(target.upkeep),
        TargetOver: target.over,
        Started: war.started,
    }
}

impl Hall<'_> {
    /// The window with the wars of `player`'s guild.
    fn wars(&self, player: i32) -> io::Result<Frames> {
        let Some(guild) = self.store.guild_of(player).map_err(io::Error::other)? else {
            return Ok(vec![S_OPEN_GUILD_WAR_WINDOW::default().encode()?]);
        };
        let rules = self.rules();
        let size_of = |accounts| rules.size(accounts);
        let wars = self.store.guild_wars(guild, size_of);
        let count = self.store.guild_war_count(guild, size_of, self.now());
        let (this_week, per_week) = count.map_err(io::Error::other)?;
        let window = S_OPEN_GUILD_WAR_WINDOW {
            Wars: wars
                .map_err(io::Error::other)?
                .into_iter()
                .map(entry)
                .collect(),
            ThisWeek: this_week,
            PerWeek: per_week,
        };
        Ok(vec![window.encode()?])
    }

    fn war_history(&self, player: i32, page: i32) -> io::Result<Frames> {
        let Some(guild) = self.store.guild_of(player).map_err(io::Error::other)? else {
            return Ok(Vec::new());
        };
        let log = self.store.guild_war_log(guild, page, HISTORY_PAGE);
        let (lines, page, pages) = log.map_err(io::Error::other)?;
        let entries = lines.into_iter().map(|line| {
            let ([name, other], [emblem, other_emblem]) = (line.names, line.emblems);
            GuildWarHistoryEntry {
                Name: name,
                Emblem: emblem,
                OtherName: other,
                OtherEmblem: other_emblem,
                // The client knows no word for an answer.
                Kind: match line.deed {
                    WarDeed::Answered => WarDeed::Declared as i32,
                    deed => deed as i32,
                },
                At: line.at,
            }
        });
        let list = S_VIEW_GUILD_WAR {
            Entries: entries.collect(),
            Page: page as i32,
            Pages: pages as i32,
        };
        Ok(vec![list.encode()?])
    }

    fn check_war(&self, player: i32, name: &str) -> io::Result<Answer<Frames>> {
        let other = self.store.guild_to_fight(player, name);
        let quote = match other.map_err(io::Error::other)? {
            Ok(other) => self.quote_war(player, other)?,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let quote = match quote {
            Ok(quote) => quote,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let [own_emblem, other_emblem] = quote.emblems;
        let check = S_CHECK_TO_DECLARE_GUILD_WAR {
            Text: name.into(),
            OwnEmblem: own_emblem,
            OtherEmblem: other_emblem,
            Allowed: true,
            Cost: small(quote.cost),
            ThisWeek: quote.this_week,
            PerWeek: quote.a_week,
        };
        Ok(Ok(vec![check.encode()?]))
    }

    fn quote_war(&self, player: i32, other: i32) -> io::Result<Answer<tera_database::WarQuote>> {
        let rules = self.rules();
        let size_of = |accounts| rules.size(accounts);
        let quote = self.store.quote_war(player, other, size_of, self.now());
        quote.map_err(io::Error::other)
    }

    fn check_answer(&self, player: i32, other: i32) -> io::Result<Answer<Frames>> {
        let quote = match self.quote_war(player, other)? {
            Ok(quote) => quote,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let check = S_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR {
            GuildId: other,
            Cost: small(quote.cost),
        };
        Ok(Ok(vec![check.encode()?]))
    }

    fn declare_war(&mut self, player: i32, name: &str) -> io::Result<Answer<Frames>> {
        let other = self.store.guild_to_fight(player, name);
        match other.map_err(io::Error::other)? {
            Ok(other) => self.begin_war(player, other, false),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    fn begin_war(&mut self, player: i32, other: i32, answer: bool) -> io::Result<Answer<Frames>> {
        let now = self.now();
        let rules = &self.catalog.guild_rules;
        let size_of = |accounts| rules.size(accounts);
        let begun = self.store.declare_war(player, other, answer, size_of, now);
        let change = match begun.map_err(io::Error::other)? {
            Ok(change) => change,
            Err(refusal) => return Ok(Err(refusal)),
        };
        self.players.lock().set_war(change.guilds, true)?;
        let news = war_message("SMT_GUILD_WAR_DECLARE", &change.names)?;
        self.players.lock().guilds.tell_everybody(&news);
        let [declarer, target] = change.names.clone();
        let [declarer_emblem, target_emblem] = change.emblems.clone();
        let start = S_START_GUILD_WAR {
            Declarer: declarer,
            DeclarerEmblem: declarer_emblem,
            Target: target,
            TargetEmblem: target_emblem,
        };
        self.war_changed(&change, &[start.encode()?])?;
        Ok(Ok(Vec::new()))
    }

    fn withdraw_war(&mut self, player: i32, other: i32) -> io::Result<Answer<Frames>> {
        let now = self.now();
        let withdrawn = self.store.withdraw_war(player, other, now);
        match withdrawn.map_err(io::Error::other)? {
            Ok(change) => {
                self.after_war(&change, "SMT_GUILD_WAR_WITHDRAW")?;
                Ok(Ok(Vec::new()))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    fn war_penalty(&self, player: i32, other: i32) -> io::Result<Answer<Frames>> {
        let rules = self.rules();
        let size_of = |accounts| rules.size(accounts);
        let amount = self.store.war_penalty(player, other, size_of, self.now());
        let amount = match amount.map_err(io::Error::other)? {
            Ok(amount) => amount,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let info = S_GUILD_WAR_PENALTY_INFO {
            GuildId: other,
            Amount: amount,
        };
        Ok(Ok(vec![info.encode()?]))
    }

    fn surrender(&mut self, player: i32, other: i32) -> io::Result<Answer<Frames>> {
        let now = self.now();
        let rules = &self.catalog.guild_rules;
        let size_of = |accounts| rules.size(accounts);
        let over = self.store.surrender_war(player, other, size_of, now);
        match over.map_err(io::Error::other)? {
            Ok(change) => {
                self.after_war(&change, "SMT_GUILD_WAR_SURRENDER")?;
                Ok(Ok(Vec::new()))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    /// A guild takes no part in a war any more, or the war is over: both guilds read `message`.
    fn after_war(&self, change: &WarChange, message: &str) -> io::Result<()> {
        if change.ended {
            self.players.lock().set_war(change.guilds, false)?;
        }
        self.war_changed(change, &war_message(message, &change.names)?)
    }

    /// Tells both guilds `news`, how many wars they are in, and their funds.
    fn war_changed(&self, change: &WarChange, news: &[Vec<u8>]) -> io::Result<()> {
        for guild in change.guilds {
            let mut frames = news.to_vec();
            frames.push(self.war_total(guild)?);
            for &(guild, funds) in change.funds.iter().filter(|&&(whose, _)| whose == guild) {
                let funds = S_GUILD_MONEY_INFO_CHANGED {
                    GuildId: guild,
                    Funds: funds,
                };
                frames.push(funds.encode()?);
            }
            frames.push(S_NOTIFY_GUILD_WAR_STATUS_CHANGE {}.encode()?);
            self.tell_guild(guild, &frames, None);
        }
        Ok(())
    }

    fn war_total(&self, guild: i32) -> io::Result<Vec<u8>> {
        let wars = self.players.lock().guilds.wars_of(guild).len();
        S_TOTAL_GUILD_WAR_DATA { Wars: wars as i32 }.encode()
    }

    /// What a member reads about the wars of `guild` when it enters the world.
    pub(super) fn war_news(&self, guild: i32) -> io::Result<Frames> {
        let wars = self.players.lock().guilds.wars_of(guild).len();
        if wars == 0 {
            return Ok(Vec::new());
        }
        let info = S_NOTIFY_GUILD_WAR_INFO { Wars: wars as i32 };
        Ok(vec![self.war_total(guild)?, info.encode()?])
    }

    /// The wars of a guild that is no more are over.
    pub(super) fn end_wars_of(&self, departure: &Departure) -> io::Result<()> {
        let wars = self.players.lock().guilds.wars_of(departure.guild);
        for war in wars {
            let began = war[0] == departure.guild;
            let other = war[usize::from(began)];
            let name = self.store.guild_name(other).map_err(io::Error::other)?;
            let name = name.unwrap_or_default();
            let (message, names) = if began {
                (
                    "SMT_GUILD_WAR_WITHDRAW_DISMISS_1",
                    [&*departure.name, &name],
                )
            } else {
                (
                    "SMT_GUILD_WAR_WITHDRAW_DISMISS_2",
                    [&*name, &departure.name],
                )
            };
            self.players.lock().set_war(war, false)?;
            let mut news = war_message(message, &names)?;
            for &member in &departure.members {
                self.tell(member, &news);
            }
            news.push(self.war_total(other)?);
            news.push(S_NOTIFY_GUILD_WAR_STATUS_CHANGE {}.encode()?);
            self.tell_guild(other, &news, None);
        }
        Ok(())
    }

    /// Lets the guilds pay for the wars whose hour is over.
    pub(super) fn charge_wars(&mut self) -> io::Result<()> {
        let now = self.now();
        let rules = &self.catalog.guild_rules;
        let charged = self.store.charge_wars(|accounts| rules.size(accounts), now);
        let (paid, withdrawn) = charged.map_err(io::Error::other)?;
        for change in &paid {
            self.war_changed(change, &[])?;
        }
        for change in &withdrawn {
            self.after_war(change, "SMT_GUILD_WAR_WITHDRAW_GUILDMONEY")?;
        }
        Ok(())
    }

    /// Counts that `killer` killed `victim`, and tells their guilds.
    fn war_kill(&mut self, killer: i32, victim: i32) -> io::Result<()> {
        let guild = |character| self.store.guild_of(character).map_err(io::Error::other);
        let Some((own, other)) = guild(killer)?.zip(guild(victim)?) else {
            return Ok(());
        };
        let names = [self.name(killer)?, self.name(victim)?];
        let war = self.store.war_kill(own, other);
        let Some(war) = war.map_err(io::Error::other)? else {
            return Ok(());
        };
        // Everybody reads it from the side of the own guild.
        for (reader, log, [user, hostile]) in [
            (own, "SMT_GUILDWAR_KILL_LOG", [&names[0], &names[1]]),
            (other, "SMT_GUILDWAR_DEATH_LOG", [&names[1], &names[0]]),
        ] {
            let [side, enemy] = war.seen_by(reader);
            let mut news = system_message(
                log,
                &[
                    ("USERNAME", user),
                    ("HOSTILEGUILDNAME", &enemy.name),
                    ("HOSTILEUSERNAME", hostile),
                ],
            )?;
            news.extend(system_message(
                "SMT_GUILDWAR_POINT_LOG",
                &[
                    ("GUILDWARPOINT", &side.kills.to_string()),
                    ("GUILDNAME", &side.name),
                    ("HOSTILEGUILDPOINT", &enemy.kills.to_string()),
                    ("HOSTILEGUILDNAME", &enemy.name),
                ],
            )?);
            self.tell_guild(reader, &news, None);
        }
        Ok(())
    }
}

fn war_message(name: &str, [one, other]: &[impl AsRef<str>; 2]) -> io::Result<Frames> {
    let names = [("GuildName1", one.as_ref()), ("GuildName2", other.as_ref())];
    system_message(name, &names)
}

/// `victim` died: that counts if a member of a guild at war with its own killed it.
pub(crate) async fn settle_death(ctx: &ServerContext, victim: i32) -> io::Result<()> {
    let killer = ctx.players.lock().guilds.take_slayer(victim);
    match killer {
        Some(killer) => in_hall(ctx, move |hall| hall.war_kill(killer, victim)).await,
        None => Ok(()),
    }
}
