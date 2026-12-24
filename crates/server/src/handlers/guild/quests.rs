// SPDX-License-Identifier: AGPL-3.0-only
//! Guild quests. Any member who was in the guild before this week accepts quests and hands them
//! in; the deeds of all members count, and the pay goes to the guild. The tokens of a week open
//! rewards that every member takes for itself.

use std::time::Duration;

use tera_assets::{GuildDeed, GuildQuest, guild_quest, guild_quests};
use tera_database::{QuestProgress, QuestRefusal, REWARD_STEPS, RunningQuest, weekly_tokens};

use super::*;
use crate::persistence::Database;

/// States of a quest in the client's window.
const FREE: i32 = 0;
const RUNNING: i32 = 1;
const REACHED: i32 = 2;
/// Items that stand for the pay of a guild.
const FUNDS: i32 = 20_000_000;
const EXP: i32 = 20_000_001;
/// How often the server looks for quests whose time is over.
const SWEEP: Duration = Duration::from_secs(30);

/// Requests of the window's quest tab.
pub(super) async fn dispatch(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Frames> {
    // The quest, or the step of the reward.
    let number = match code {
        opcode::C_REQUEST_START_GUILD_QUEST => C_REQUEST_START_GUILD_QUEST::decode(packet)?.QuestId,
        opcode::C_REQUEST_CANCEL_GUILD_QUEST => {
            C_REQUEST_CANCEL_GUILD_QUEST::decode(packet)?.QuestId
        }
        opcode::C_REQUEST_FINISH_GUILD_QUEST => {
            C_REQUEST_FINISH_GUILD_QUEST::decode(packet)?.QuestId
        }
        opcode::C_GET_GUILD_QUEST_WEEKLY_REWARD => {
            C_GET_GUILD_QUEST_WEEKLY_REWARD::decode(packet)?.Step
        }
        _ => {
            let request = C_SHOW_GUILD_QUEST_LIST::decode(packet)?;
            return show(ctx, player, request.QuestId, request.Shown);
        }
    };
    // Changes go to all members, so nobody makes them faster than by hand.
    if !ctx.players.lock().guilds.may_act(player) {
        return Ok(Vec::new());
    }
    in_hall(ctx, move |hall| {
        let changed = match code {
            opcode::C_REQUEST_START_GUILD_QUEST => hall.accept_quest(player, number)?,
            opcode::C_REQUEST_CANCEL_GUILD_QUEST => hall.cancel_quest(player, number)?,
            opcode::C_REQUEST_FINISH_GUILD_QUEST => hall.finish_quest(player, number)?,
            _ => hall.take_reward(player, number)?,
        };
        match changed {
            Ok(frames) => Ok(frames),
            Err(QuestRefusal::BagFull) => system_message("SMT_INVEN_FULL", &[]),
            // The client offers no button for the rest, so its board is an old one.
            Err(_) => hall.quests(player),
        }
    })
    .await
}

type Changed = Result<Frames, QuestRefusal>;

/// The player keeps an eye on a quest, or not any more, until it logs out.
fn show(ctx: &ServerContext, player: i32, quest: i32, shown: bool) -> io::Result<Frames> {
    if guild_quest(quest).is_none() {
        return Ok(Vec::new());
    }
    ctx.players.lock().guilds.watch_quest(player, quest, shown);
    let shown = ShownQuestEntry {
        QuestId: quest,
        Shown: shown,
    };
    let list = S_SHOW_GUILD_QUEST_LIST {
        Quests: vec![shown],
    };
    Ok(vec![list.encode()?])
}

/// The client finds the name in its own texts.
fn title(quest: &GuildQuest) -> String {
    format!("@GuildQuest:{}001", quest.id)
}

fn goal(run: Option<&RunningQuest>, quest: &GuildQuest) -> (i32, i32) {
    (run.map_or(0, |run| run.value), quest.goal)
}

fn state(run: &RunningQuest, quest: &GuildQuest) -> i32 {
    if run.reached(quest) { REACHED } else { RUNNING }
}

impl Hall<'_> {
    /// The quest tab of `player`'s own guild.
    pub(super) fn quests(&self, player: i32) -> io::Result<Frames> {
        match self.own_guild(player)? {
            Some(guild) => Ok(vec![self.board(&guild, player)?]),
            None => Ok(Vec::new()),
        }
    }

    /// Whether `guild` runs quests, which its members see beside the map.
    pub(super) fn has_quests(&self, guild: i32, player: i32) -> io::Result<bool> {
        let board = self.store.guild_quest_board(guild, player, self.now());
        Ok(!board.map_err(io::Error::other)?.running.is_empty())
    }

    pub(super) fn board(&self, guild: &Guild, viewer: i32) -> io::Result<Vec<u8>> {
        let now = self.now();
        let board = self.store.guild_quest_board(guild.id, viewer, now);
        let board = board.map_err(io::Error::other)?;
        let accounts = guild.accounts();
        let size = self.rules().size(accounts);
        let hidden = self.players.lock().guilds.hidden_quests(viewer);
        let entry = |quest: &GuildQuest| {
            let run = board.running.iter().find(|run| run.quest == quest.id);
            let (value, goal) = goal(run, quest);
            GuildQuestEntry {
                Goals: vec![GuildQuestGoalEntry {
                    Value: value,
                    Goal: goal,
                    ..Default::default()
                }],
                Pay: vec![
                    GuildQuestPayEntry {
                        TemplateId: FUNDS,
                        Amount: quest.funds,
                    },
                    GuildQuestPayEntry {
                        TemplateId: EXP,
                        Amount: quest.exp,
                    },
                ],
                Title: title(quest),
                Description: format!("@GuildQuest:{}002", quest.id),
                OccupiedBy: run.map_or_else(String::new, |_| guild.name.clone()),
                QuestId: quest.id,
                Tokens: quest.tokens as i32,
                Deed: quest.deed.client_kind(),
                Minutes: quest.minutes,
                Status: run.map_or(FREE, |run| state(run, quest)),
                Seconds: run.map_or(quest.seconds(), |run| run.left(quest, now)) as i32,
                SortType: quest.sort_type,
                SortNumber: quest.sort_number,
                Shown: !hidden.contains(&quest.id),
                ..Default::default()
            }
        };
        // What runs comes first.
        let running = |quest: &&GuildQuest| board.running.iter().any(|run| run.quest == quest.id);
        let (first, others): (Vec<_>, Vec<_>) = guild_quests().iter().partition(running);
        let rewards = (0..REWARD_STEPS as i32).filter_map(|step| {
            let reward = tera_assets::guild_weekly_reward(size, step)?;
            let taken = board.rewarded[step as usize];
            Some(GuildRewardEntry {
                Step: step,
                Tokens: reward.tokens as i32,
                Free: !taken && !board.newcomer && board.tokens >= reward.tokens,
                Taken: taken,
            })
        });
        S_GUILD_QUEST_LIST {
            Quests: first.into_iter().chain(others).map(entry).collect(),
            Rewards: rewards.collect(),
            Guild: guild.name.clone(),
            LeaderName: guild.leader_name().into(),
            GuildId: guild.id,
            LeaderId: guild.leader,
            Level: guild.level,
            Exp: guild.exp,
            NextLevelExp: self.rules().next_level_exp(guild.level),
            Funds: guild.funds,
            Characters: guild.members.len() as i32,
            Accounts: accounts as i32,
            Size: size,
            Founded: guild.founded,
            Tokens: board.tokens as i32,
            MostTokens: weekly_tokens(size) as i32,
            Newcomer: board.newcomer,
        }
        .encode()
    }

    /// Tells the members who are online `news`, and then what the quests of `guild` are now.
    fn tell_quests(&self, guild: i32, news: &[Vec<u8>]) -> io::Result<()> {
        self.tell_guild(guild, news, None);
        let Some(guild) = self.guild(guild)? else {
            return Ok(());
        };
        let members = self.players.lock().guilds.online_members(guild.id);
        for member in members {
            self.tell(member, &[self.board(&guild, member)?]);
        }
        Ok(())
    }

    fn accept_quest(&mut self, player: i32, quest: i32) -> io::Result<Changed> {
        let now = self.now();
        let rules = &self.catalog.guild_rules;
        let accepted = self
            .store
            .accept_guild_quest(player, quest, |accounts| rules.size(accounts), now)
            .map_err(io::Error::other)?;
        let guild = match accepted {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Some(quest) = guild_quest(quest) {
            let mut news = system_message(
                "SMT_GQUEST_NORMAL_ACCEPT",
                &[("guildQuestName", &title(quest))],
            )?;
            news.push(
                S_START_GUILD_QUEST {
                    Guild: self
                        .store
                        .guild_name(guild)
                        .map_err(io::Error::other)?
                        .unwrap_or_default(),
                    Started: true,
                    QuestId: quest.id,
                }
                .encode()?,
            );
            self.tell_quests(guild, &news)?;
        }
        Ok(Ok(Vec::new()))
    }

    fn cancel_quest(&mut self, player: i32, quest: i32) -> io::Result<Changed> {
        let now = self.now();
        let cancelled = self.store.cancel_guild_quest(player, quest, now);
        let guild = match cancelled.map_err(io::Error::other)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Some(quest) = guild_quest(quest) {
            let name = self.name(player)?;
            let mut news = system_message(
                "SMT_GQUEST_NORMAL_CANCEL",
                &[("userName", &name), ("guildQuestName", &title(quest))],
            )?;
            news.push(S_FAIL_GUILD_QUEST { QuestId: quest.id }.encode()?);
            self.tell_quests(guild, &news)?;
        }
        Ok(Ok(Vec::new()))
    }

    fn finish_quest(&mut self, player: i32, quest: i32) -> io::Result<Changed> {
        let now = self.now();
        let finished = self.store.finish_guild_quest(player, quest, now);
        let (guild, funds) = match finished.map_err(io::Error::other)? {
            Ok(paid) => paid,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Some(quest) = guild_quest(quest) {
            let mut news = vec![
                S_FINISH_GUILD_QUEST {
                    Finished: true,
                    QuestId: quest.id,
                }
                .encode()?,
                S_GUILD_MONEY_INFO_CHANGED {
                    GuildId: guild,
                    Funds: funds,
                }
                .encode()?,
            ];
            news.extend(system_message(
                "SMT_GQUEST_NORMAL_COMPLETE",
                &[("guildQuestName", &title(quest))],
            )?);
            self.tell_guild(guild, &news, None);
        }
        self.grow(guild)?;
        self.tell_quests(guild, &[])?;
        Ok(Ok(Vec::new()))
    }

    fn take_reward(&mut self, player: i32, step: i32) -> io::Result<Changed> {
        let now = self.now();
        let rules = &self.catalog.guild_rules;
        let taken = self
            .store
            .take_guild_reward(player, step, |accounts| rules.size(accounts), now)
            .map_err(io::Error::other)?;
        if let Err(refusal) = taken {
            return Ok(Err(refusal));
        }
        if let Some(player) = self.players.lock().players.get(&player) {
            let _ = player.work_mailbox.try_send(WorkEvent::RefreshInventory);
        }
        Ok(Ok(self.quests(player)?))
    }

    fn progressed(&self, progress: &[QuestProgress]) -> io::Result<()> {
        for one in progress.iter().filter(|one| one.advanced) {
            let Some(quest) = guild_quest(one.run.quest) else {
                continue;
            };
            let (value, goal) = goal(Some(&one.run), quest);
            let news = S_UPDATE_GUILD_QUEST_STATUS {
                Goals: vec![GuildQuestStatusEntry {
                    Goal: goal,
                    Value: value,
                    ..Default::default()
                }],
                QuestId: quest.id,
                Status: state(&one.run, quest),
                Seconds: one.run.left(quest, self.now()) as i32,
            };
            self.tell_guild(one.guild, &[news.encode()?], None);
        }
        Ok(())
    }
}

/// Counts a deed that `who` did together, for the quests of their guilds.
pub(crate) async fn deed(
    db: Database,
    players: &Players,
    catalog: &Arc<RuntimeCatalog>,
    who: Vec<i32>,
    deed: GuildDeed,
) -> io::Result<()> {
    // Nobody in a guild: nothing to look up.
    let who: Vec<i32> = {
        let online = players.lock();
        let member = |id: &i32| online.guilds.tag(*id).is_some();
        who.into_iter().filter(member).collect()
    };
    if who.is_empty() {
        return Ok(());
    }
    enter_hall(db, players.clone(), catalog.clone(), move |hall| {
        let now = hall.now();
        let progress = hall.store.guild_deed(&who, deed, now);
        hall.progressed(&progress.map_err(io::Error::other)?)
    })
    .await
}

/// Ends quests whose time is over and collects the price of the wars, until `closing` changes.
pub(crate) async fn sweep(
    db: Database,
    players: Players,
    catalog: Arc<RuntimeCatalog>,
    mut closing: tokio::sync::watch::Receiver<bool>,
) {
    let mut interval = tokio::time::interval(SWEEP);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = closing.changed() => break,
            _ = interval.tick() => {}
        }
        let swept = enter_hall(db.clone(), players.clone(), catalog.clone(), |hall| {
            let failed = hall.store.fail_guild_quests(hall.now());
            for (guild, quest) in failed.map_err(io::Error::other)? {
                let Some(quest) = guild_quest(quest) else {
                    continue;
                };
                let mut news = system_message(
                    "SMT_GQUEST_NORMAL_FAIL_OVERTIME",
                    &[("guildQuestName", &title(quest))],
                )?;
                news.push(S_FAIL_GUILD_QUEST { QuestId: quest.id }.encode()?);
                hall.tell_quests(guild, &news)?;
            }
            hall.charge_wars()
        });
        if let Err(error) = swept.await {
            tracing::warn!("Guild quests and wars: {error}");
        }
    }
}
