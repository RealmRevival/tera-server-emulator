// SPDX-License-Identifier: AGPL-3.0-only

//! GM commands. In-game chat lines starting with `!` and launcher bridge requests both run here,
//! inside the target player's session, so a command can change live state (level, vitals,
//! quests, cooldowns) and send the matching packets. `assets/gm/commands.tsv` catalogues every
//! command of the historical server's console; `tera_assets::gm::IMPLEMENTED` lists the ones
//! this server runs, and `run` must handle each of them.

use crate::{
    companions, dialog, inventory, npcs::GOLD_ITEM_ID, online::DamageGuard,
    persistence::with_database, quests::journal, services, session::ServerContext,
    social::system_chat, vitals::Vitals, world::Visit,
};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};
use tera_assets::gm::{self as catalog, IMPLEMENTED, ParamKind};
use tera_database::CharacterProgression;
use tera_protocol::{packets::*, wire::Packet};

pub(crate) struct Outcome {
    pub ok: bool,
    pub message: String,
    pub frames: Vec<Vec<u8>>,
}

impl Outcome {
    fn done(message: impl Into<String>, frames: Vec<Vec<u8>>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            frames,
        }
    }

    fn fail(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            frames: Vec::new(),
        }
    }
}

enum Value {
    Int(i64),
    Text(String),
}

/// Arguments checked against the catalogued parameters. Missing optional values without a
/// default are `None`.
struct Args(Vec<Option<Value>>);

impl Args {
    fn parse(command: &catalog::Command, rest: &str) -> Result<Self, String> {
        let mut words = rest.split_whitespace().peekable();
        let mut values = Vec::with_capacity(command.params.len());
        let last = command.params.len().saturating_sub(1);
        for (index, param) in command.params.iter().enumerate() {
            let word = if param.kind == ParamKind::Text && index == last {
                let text: Vec<&str> = words.by_ref().collect();
                (!text.is_empty()).then(|| text.join(" "))
            } else {
                words.next().map(str::to_owned)
            };
            let word = match word {
                Some(word) => Some(word),
                None if param.optional => (!param.default.is_empty()).then(|| param.default.into()),
                None => return Err(format!("Usage: {}", command.usage())),
            };
            values.push(match (word, &param.kind) {
                (None, _) => None,
                (Some(word), ParamKind::Integer { min, max }) => {
                    let value: i64 = word
                        .parse()
                        .map_err(|_| format!("{} must be a whole number.", param.name))?;
                    if !(*min..=*max).contains(&value) {
                        return Err(format!("{} must be between {min} and {max}.", param.name));
                    }
                    Some(Value::Int(value))
                }
                (Some(word), ParamKind::Text) => Some(Value::Text(word)),
            });
        }
        if words.peek().is_some() {
            return Err(format!("Usage: {}", command.usage()));
        }
        Ok(Self(values))
    }

    fn int(&self, index: usize) -> Option<i64> {
        match self.0.get(index)? {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        }
    }

    fn text(&self, index: usize) -> &str {
        match self.0.get(index) {
            Some(Some(Value::Text(text))) => text,
            _ => "",
        }
    }
}

/// Runs one command line (with or without its `!`) against `visit`.
pub(crate) async fn execute(
    ctx: &ServerContext,
    visit: &mut Visit,
    line: &str,
) -> io::Result<Outcome> {
    let line = line.trim();
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let Some(command) = catalog::command(word) else {
        return Ok(Outcome::fail(format!("Unknown GM command: {word}")));
    };
    if !IMPLEMENTED.contains(&command.name) {
        return Ok(Outcome::fail(format!(
            "!{} ({}) is catalogued but not implemented yet.",
            command.name,
            catalog::category_title(command.category)
        )));
    }
    let args = match Args::parse(command, rest) {
        Ok(args) => args,
        Err(message) => return Ok(Outcome::fail(message)),
    };
    run(ctx, visit, command.name, &args, line).await
}

/// `on`, `off`, or nothing to toggle `current`; the historical console takes `on`/`off` and
/// `1`/`0`.
fn switch(args: &Args, current: bool) -> Result<bool, String> {
    match args.text(0).to_ascii_lowercase().as_str() {
        "" => Ok(!current),
        "on" | "1" => Ok(true),
        "off" | "0" => Ok(false),
        other => Err(format!("Expected on or off, not `{other}`.")),
    }
}

fn int(args: &Args, index: usize) -> i64 {
    args.int(index).unwrap_or_default()
}

async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
    line: &str,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "level" | "set_pc_level" => set_level(ctx, visit, int(args, 0) as i32).await,
        "set_exp" => {
            let level = visit.character().Level;
            let cap = tera_assets::exp_to_next(level).map_or(0, |next| next - 1);
            let exp = int(args, 0).min(cap);
            let progression = progression(ctx, owner).await?;
            save_progression(ctx, owner, CharacterProgression { exp, ..progression }).await?;
            let frames = visit.apply_progression(CharacterProgression { exp, ..progression }, 0)?;
            Ok(Outcome::done(format!("Experience set to {exp}."), frames))
        }
        "add_exp" => {
            let amount = int(args, 0);
            let class = visit.character().Class;
            let current = progression(ctx, owner).await?;
            let updated = crate::progression::calculate_progression(current, amount, 0, class);
            save_progression(ctx, owner, updated).await?;
            let previous = visit.character().Level;
            crate::progression::record(visit.character().Id, "gm", 0, 0, amount, updated);
            let mut frames = visit.apply_progression(updated, amount)?;
            if updated.level != previous {
                frames.extend(journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
            }
            Ok(Outcome::done(
                format!("Granted {amount} experience (level {}).", updated.level),
                frames,
            ))
        }
        "add_hp" | "add_mp" | "mpfull" => {
            let mut vitals = visit.vitals();
            if vitals.hp <= 0 {
                return Ok(Outcome::fail("The character is dead; use !resurrection."));
            }
            match name {
                "add_hp" => vitals.hp = (vitals.hp + int(args, 0)).clamp(1, vitals.max_hp),
                "add_mp" => {
                    vitals.mp = (i64::from(vitals.mp) + int(args, 0))
                        .clamp(0, i64::from(vitals.max_mp)) as i32
                }
                _ => vitals.mp = vitals.max_mp,
            }
            let (hp, mp) = (vitals.hp, vitals.mp);
            save_vitals(ctx, owner, hp, mp).await?;
            let frames = visit.apply_vitals(vitals)?;
            Ok(Outcome::done(format!("HP {hp}, MP {mp}."), frames))
        }
        "invincible" | "itisagooddaytodie" | "nodie" => {
            let guard = if name == "nodie" {
                DamageGuard::Immortal
            } else {
                DamageGuard::Invincible
            };
            let enabled = match switch(args, visit.damage_guard() == guard) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let next = if enabled { guard } else { DamageGuard::None };
            visit.set_damage_guard(next);
            let state = match next {
                DamageGuard::None => "off",
                DamageGuard::Immortal => "on: HP stays above 0",
                DamageGuard::Invincible => "on: no damage",
            };
            Ok(Outcome::done(format!("Damage guard {state}."), Vec::new()))
        }
        "killme" | "killme2" => {
            let mut vitals = visit.vitals();
            if vitals.hp <= 0 {
                return Ok(Outcome::fail("The character is already dead."));
            }
            vitals.hp = 0;
            save_vitals(ctx, owner, 0, vitals.mp).await?;
            let mut frames = visit.apply_vitals(vitals)?;
            frames.push(life(visit, false)?);
            frames.push(S_SHOW_REVIVE_UI::default().encode()?);
            Ok(Outcome::done("Killed.", frames))
        }
        "resurrection" => {
            let vitals = visit.vitals();
            let dead = vitals.hp <= 0;
            let full = Vitals {
                hp: vitals.max_hp,
                mp: vitals.max_mp,
                max_hp: vitals.max_hp,
                max_mp: vitals.max_mp,
            };
            save_vitals(ctx, owner, full.hp, full.mp).await?;
            visit.combat.clear_skill_connection();
            let mut frames = visit.apply_vitals(full)?;
            if dead {
                frames.push(life(visit, true)?);
            }
            frames.push(visit.build_stat_update().encode()?);
            Ok(Outcome::done("Resurrected with full HP and MP.", frames))
        }
        "show_user_status" => {
            let character = visit.character();
            let vitals = visit.vitals();
            let progression = progression(ctx, owner).await?;
            let (zone, [x, y, z]) = visit.location();
            Ok(Outcome::done(
                format!(
                    "{} level {}, HP {}/{}, MP {}/{}, EXP {}, {} copper, zone {zone} ({x:.0}, {y:.0}, {z:.0}), damage guard {:?}.",
                    character.Name,
                    character.Level,
                    vitals.hp,
                    vitals.max_hp,
                    vitals.mp,
                    vitals.max_mp,
                    progression.exp,
                    progression.money,
                    visit.damage_guard()
                ),
                Vec::new(),
            ))
        }
        "gopos" | "iwanttomove" | "teleport" | "move_to_village" => {
            let (zone, xyz) = match name {
                "gopos" => (
                    visit.location().0,
                    [int(args, 0), int(args, 1), int(args, 2)].map(|value| value as f32),
                ),
                "iwanttomove" | "teleport" => (
                    int(args, 0) as i32,
                    [int(args, 1), int(args, 2), int(args, 3)].map(|value| value as f32),
                ),
                _ => services::safe_village(),
            };
            let heading = visit.heading();
            with_database(ctx.db.clone(), move |db| {
                db.save_location(owner, zone, xyz, heading)
                    .map_err(io::Error::other)
            })
            .await?;
            let frames = visit.teleport_to(zone, xyz, heading)?;
            Ok(Outcome::done(
                format!(
                    "Teleporting to zone {zone} ({:.0}, {:.0}, {:.0}).",
                    xyz[0], xyz[1], xyz[2]
                ),
                frames,
            ))
        }
        "whereis" | "showpos" => {
            let (zone, [x, y, z]) = visit.location();
            Ok(Outcome::done(
                format!(
                    "{}: zone {zone} ({x:.0}, {y:.0}, {z:.0}), heading {}.",
                    visit.character().Name,
                    visit.heading()
                ),
                Vec::new(),
            ))
        }
        "item_add" | "insert_item" | "makeitem" | "item" => {
            let item = int(args, 0) as u32;
            let amount = args.int(1).unwrap_or(1) as u32;
            let granted = with_database(ctx.db.clone(), move |db| {
                db.grant_loot(owner, item, amount, GOLD_ITEM_ID)
                    .map_err(io::Error::other)
            })
            .await?;
            if granted.is_none() {
                return Ok(Outcome::fail("The inventory has no room for that item."));
            }
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Granted item #{item} x{amount}."),
                frames,
            ))
        }
        "makemoney" | "gold" | "setmoney" | "set_money" => {
            let amount = int(args, 0);
            let current = progression(ctx, owner).await?;
            let money = if matches!(name, "makemoney" | "gold") {
                current.money.saturating_add(amount)
            } else {
                amount
            };
            save_progression(ctx, owner, CharacterProgression { money, ..current }).await?;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Money is now {money} copper."),
                frames,
            ))
        }
        "mail" => {
            let item = args.int(0).unwrap_or(0) as u32;
            let amount = args.int(1).unwrap_or(1) as u32;
            let money = args.int(2).unwrap_or(0);
            let id = with_database(ctx.db.clone(), move |db| {
                db.create_parcel(
                    owner,
                    "GM",
                    "GM Delivery",
                    "Delivered from GM Console.",
                    money,
                    item,
                    amount,
                )
                .map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done(format!("Sent parcel #{id}."), Vec::new()))
        }
        "start_quest" | "jump_task" => {
            let quest_id = int(args, 0) as i32;
            let Some(quest) = ctx.catalog.quest(quest_id) else {
                return Ok(Outcome::fail(format!("Unknown quest #{quest_id}.")));
            };
            let task = match args.int(1) {
                Some(task) => quest.task(task as i32),
                None => quest.first_task(),
            };
            let Some(task) = task else {
                return Ok(Outcome::fail(format!(
                    "Quest #{quest_id} has no such task."
                )));
            };
            set_quest_step(
                ctx,
                visit,
                quest_id,
                task.id,
                task.target_count().unwrap_or(1),
            )
            .await
        }
        "next_task" => {
            let quest_id = int(args, 0) as i32;
            let Some(quest) = ctx.catalog.quest(quest_id) else {
                return Ok(Outcome::fail(format!("Unknown quest #{quest_id}.")));
            };
            let row = journal_rows(ctx, owner)
                .await?
                .into_iter()
                .find(|row| row.id == quest_id && !row.completed);
            let Some(row) = row else {
                return Ok(Outcome::fail(format!(
                    "Quest #{quest_id} is not in progress."
                )));
            };
            let next = quest
                .task(row.step)
                .and_then(|task| {
                    task.next_id
                        .or_else(|| task.branches.first().map(|branch| branch.next_id))
                })
                .and_then(|next| quest.task(next));
            let Some(next) = next else {
                return Ok(Outcome::fail(format!(
                    "Task {} is the last task of #{quest_id}; use !complete_quest {quest_id}.",
                    row.step
                )));
            };
            set_quest_step(
                ctx,
                visit,
                quest_id,
                next.id,
                next.target_count().unwrap_or(1),
            )
            .await
        }
        "clear_quest" if args.int(0).is_none() => {
            let count = with_database(ctx.db.clone(), move |db| {
                db.gm_clear_all_quests(owner).map_err(io::Error::other)
            })
            .await?;
            let frames = quest_frames(ctx, visit).await?;
            Ok(Outcome::done(format!("Forgot {count} quests."), frames))
        }
        "clear_quest" => {
            let quest_id = int(args, 0) as i32;
            let cleared = with_database(ctx.db.clone(), move |db| {
                db.gm_clear_quest(owner, quest_id).map_err(io::Error::other)
            })
            .await?;
            if !cleared {
                return Ok(Outcome::fail(format!(
                    "Quest #{quest_id} has no saved state."
                )));
            }
            let frames = quest_frames(ctx, visit).await?;
            Ok(Outcome::done(
                format!("Quest #{quest_id} forgotten."),
                frames,
            ))
        }
        "complete_quest" => {
            let quest_id = int(args, 0) as i32;
            let Some((mut frames, exp, money)) =
                dialog::force_complete_quest(ctx.db.clone(), ctx.catalog.clone(), visit, quest_id)
                    .await?
            else {
                return Ok(Outcome::fail(format!(
                    "Quest #{quest_id} is unknown or its reward does not fit in the inventory."
                )));
            };
            frames.extend(quest_frames(ctx, visit).await?);
            Ok(Outcome::done(
                format!("Completed quest #{quest_id}: {exp} XP, {money} copper."),
                frames,
            ))
        }
        "complete_all_quest" => {
            let open: Vec<i32> = journal_rows(ctx, owner)
                .await?
                .into_iter()
                .filter(|row| !row.completed)
                .map(|row| row.id)
                .collect();
            let mut frames = Vec::new();
            let mut completed = 0;
            for quest_id in &open {
                if let Some((quest_frames, _, _)) = dialog::force_complete_quest(
                    ctx.db.clone(),
                    ctx.catalog.clone(),
                    visit,
                    *quest_id,
                )
                .await?
                {
                    frames.extend(quest_frames);
                    completed += 1;
                }
            }
            frames.extend(quest_frames(ctx, visit).await?);
            Ok(Outcome::done(
                format!("Completed {completed} of {} open quests.", open.len()),
                frames,
            ))
        }
        "refresh_quest" => {
            let frames = quest_frames(ctx, visit).await?;
            Ok(Outcome::done("Quest journal resent.", frames))
        }
        "get_quest" => {
            let quest_id = int(args, 0) as i32;
            let row = journal_rows(ctx, owner)
                .await?
                .into_iter()
                .find(|row| row.id == quest_id);
            let title = ctx
                .catalog
                .quest(quest_id)
                .map_or("unknown quest", |quest| quest.title.as_str());
            let message = match row {
                None => format!("#{quest_id} {title}: not started."),
                Some(row) if row.completed => format!("#{quest_id} {title}: completed."),
                Some(row) => format!(
                    "#{quest_id} {title}: task {}, progress {}/{}.",
                    row.step, row.progress, row.target_count
                ),
            };
            Ok(Outcome::done(message, Vec::new()))
        }
        "learn_skill" | "forget_skill" | "clear_all_skill" => {
            let skill = int(args, 0) as u64;
            let changed = with_database(ctx.db.clone(), {
                let name = name.to_owned();
                move |db| {
                    match name.as_str() {
                        "learn_skill" => db.learn_skill(owner, skill).map(usize::from),
                        "forget_skill" => db.gm_forget_skill(owner, skill).map(usize::from),
                        _ => db.gm_forget_all_skills(owner),
                    }
                    .map_err(io::Error::other)
                }
            })
            .await?;
            let frames = journal::skills(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            let message = match name {
                "learn_skill" if changed > 0 => format!("Learned skill {skill}."),
                "learn_skill" => format!("Skill {skill} was already learned."),
                "forget_skill" if changed > 0 => format!("Forgot skill {skill}."),
                "forget_skill" => format!("Skill {skill} was not learned."),
                _ => format!("Forgot {changed} learned skills."),
            };
            Ok(Outcome::done(message, frames))
        }
        "clearcool" => {
            let frames = visit
                .combat
                .reset_cooldowns()
                .into_iter()
                .map(|skill| {
                    S_DECREASE_COOLTIME_SKILL {
                        SkillId: skill,
                        Cooldown: 0,
                        ..Default::default()
                    }
                    .encode()
                })
                .collect::<io::Result<Vec<_>>>()?;
            Ok(Outcome::done(
                format!("Reset {} skill cooldowns.", frames.len()),
                frames,
            ))
        }
        "nocool" => {
            visit.combat.no_cooldown = match switch(args, visit.combat.no_cooldown) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let state = if visit.combat.no_cooldown {
                "off"
            } else {
                "on"
            };
            Ok(Outcome::done(
                format!("Skill cooldowns {state}."),
                Vec::new(),
            ))
        }
        "abnormality" | "abnormality_time" | "buff" => {
            let id = int(args, 0) as u32;
            let duration = args.int(1).unwrap_or(10_000) as u64;
            if visit.vitals().hp <= 0 {
                return Ok(Outcome::fail("The character is dead."));
            }
            let frames = visit.apply_abnormality(id, duration)?;
            Ok(Outcome::done(
                format!("Applied abnormality {id} for {duration} ms."),
                frames,
            ))
        }
        "abnormality_off" => {
            let id = int(args, 0) as u32;
            let frames = visit.end_abnormalities(|active| active == id)?;
            if frames.is_empty() {
                return Ok(Outcome::fail(format!("Abnormality {id} is not active.")));
            }
            Ok(Outcome::done(format!("Removed abnormality {id}."), frames))
        }
        "clearallabnormality" | "clearbuff" => {
            let count = visit.active_abnormalities().len();
            let frames = visit.end_abnormalities(|_| true)?;
            Ok(Outcome::done(
                format!("Removed {count} abnormalities."),
                frames,
            ))
        }
        "abnormality_show" => {
            let list = visit.active_abnormalities();
            let message = if list.is_empty() {
                "No active abnormalities.".to_owned()
            } else {
                list.iter()
                    .map(|(id, ms)| format!("{id} ({} s)", ms / 1000))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            Ok(Outcome::done(message, Vec::new()))
        }
        "mount" => {
            let id = int(args, 0) as u32;
            let frames = visit.set_mount(id, 0)?;
            let message = if id == 0 {
                "Dismounted.".to_owned()
            } else {
                format!("Mounted {id}.")
            };
            Ok(Outcome::done(message, frames))
        }
        "companion" => {
            let line = format!("!{}", line.trim_start_matches('!'));
            let frames = companions::command(ctx.db.clone(), &ctx.catalog, visit, &line)
                .await?
                .unwrap_or_default();
            Ok(Outcome::done("", frames))
        }
        "notify" | "msg_system" | "announce" => {
            let message = args.text(0);
            let frames = system_chat(&format!("[GM] {message}"))?;
            for frame in &frames {
                visit.broadcast_all_except(frame);
            }
            Ok(Outcome::done(format!("Announced: {message}"), frames))
        }
        "list" => {
            let roster = visit.online_roster();
            let names: Vec<String> = roster
                .iter()
                .map(|(name, zone, level)| format!("{name} (level {level}, zone {zone})"))
                .collect();
            Ok(Outcome::done(
                format!("{} online: {}", names.len(), names.join(", ")),
                Vec::new(),
            ))
        }
        "show_time" => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_secs();
            let day = now % 86_400;
            Ok(Outcome::done(
                format!(
                    "Server time {:02}:{:02}:{:02} UTC (unix {now}).",
                    day / 3600,
                    day / 60 % 60,
                    day % 60
                ),
                Vec::new(),
            ))
        }
        "passive" => {
            let npc = args.text(0);
            Ok(match crate::npcs::toggle_debug_passive(npc) {
                Some(true) => Outcome::done(format!("NPC {npc} is passive."), Vec::new()),
                Some(false) => Outcome::done(format!("NPC {npc} fights again."), Vec::new()),
                None => Outcome::fail("Use hunting zone:template, for example 828:5000."),
            })
        }
        _ => Ok(Outcome::fail(format!("!{name} has no handler."))),
    }
}

fn life(visit: &Visit, alive: bool) -> io::Result<Vec<u8>> {
    let (_, [x, y, z]) = visit.location();
    let frame = S_CREATURE_LIFE {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Alive: alive,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(frame)
}

async fn progression(ctx: &ServerContext, owner: i32) -> io::Result<CharacterProgression> {
    with_database(ctx.db.clone(), move |db| {
        db.progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "character progression missing"))
    })
    .await
}

async fn save_progression(
    ctx: &ServerContext,
    owner: i32,
    progression: CharacterProgression,
) -> io::Result<()> {
    with_database(ctx.db.clone(), move |db| {
        db.save_progression(owner, progression)
            .map(drop)
            .map_err(io::Error::other)
    })
    .await
}

async fn save_vitals(ctx: &ServerContext, owner: i32, hp: i64, mp: i32) -> io::Result<()> {
    with_database(ctx.db.clone(), move |db| {
        db.save_vitals(owner, hp, mp).map_err(io::Error::other)
    })
    .await
}

async fn journal_rows(
    ctx: &ServerContext,
    owner: i32,
) -> io::Result<Vec<tera_database::SavedQuest>> {
    crate::quests::load_journal(ctx.db.clone(), owner).await
}

/// Journal, skill list and quest markers after a quest state change.
async fn quest_frames(ctx: &ServerContext, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
    frames.extend(dialog::refresh_markers(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    Ok(frames)
}

async fn set_quest_step(
    ctx: &ServerContext,
    visit: &mut Visit,
    quest_id: i32,
    step: i32,
    target_count: i32,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let saved = with_database(ctx.db.clone(), move |db| {
        db.gm_set_quest_step(owner, quest_id, step, target_count)
            .map_err(io::Error::other)
    })
    .await?;
    if !saved {
        return Ok(Outcome::fail(format!(
            "Quest #{quest_id} could not be saved."
        )));
    }
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done(
        format!("Quest #{quest_id} is at task {step}."),
        frames,
    ))
}

/// Sets the level with full HP and MP and no experience in the new level.
async fn set_level(ctx: &ServerContext, visit: &mut Visit, level: i32) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous = visit.character().Level;
    let current = progression(ctx, owner).await?;
    let vitals = Vitals::from_saved(class, level, 0, i32::MAX);
    let updated = CharacterProgression {
        level,
        exp: 0,
        hp: vitals.hp,
        mp: vitals.mp,
        money: current.money,
    };
    save_progression(ctx, owner, updated).await?;
    let mut frames = visit.apply_progression(updated, 0)?;
    if level < previous {
        frames.push(visit.build_stat_update().encode()?);
    }
    frames.extend(visit.apply_vitals(vitals)?);
    frames.extend(journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    frames.extend(
        crate::achievements::record(ctx.db.clone(), ctx.catalog.clone(), visit, &[]).await?,
    );
    Ok(Outcome::done(
        format!("Level {previous} -> {level}."),
        frames,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_implemented_command_is_catalogued_once() {
        let mut seen = std::collections::HashSet::new();
        for name in IMPLEMENTED {
            let command = catalog::command(name);
            assert!(
                command.is_some_and(|c| c.in_scope),
                "{name} is not catalogued in scope"
            );
            assert!(seen.insert(name), "{name} is listed twice");
        }
    }

    #[test]
    fn arguments_follow_the_catalogued_parameters() {
        let jump = catalog::command("jump_task").unwrap();
        let args = Args::parse(jump, "59901 3").ok().unwrap();
        assert_eq!((args.int(0), args.int(1)), (Some(59901), Some(3)));
        assert!(
            Args::parse(jump, "59901")
                .err()
                .unwrap()
                .starts_with("Usage")
        );
        assert!(Args::parse(jump, "59901 3 4").is_err());

        let item = catalog::command("item_add").unwrap();
        assert_eq!(Args::parse(item, "6552").ok().unwrap().int(1), Some(1));
        let level = catalog::command("level").unwrap();
        assert!(
            Args::parse(level, "71")
                .err()
                .unwrap()
                .contains("between 1 and 70")
        );

        let notify = catalog::command("notify").unwrap();
        assert_eq!(
            Args::parse(notify, "hello  world").ok().unwrap().text(0),
            "hello world"
        );
    }
}
