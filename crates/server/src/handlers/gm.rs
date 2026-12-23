// SPDX-License-Identifier: AGPL-3.0-only

//! GM commands. In-game chat lines starting with `/@` (or `@`) and launcher bridge requests both
//! run here,
//! inside the target player's session, so a command can change live state (level, vitals,
//! quests, cooldowns) and send the matching packets. `assets/gm/commands.tsv` catalogues every
//! GM console command; `tera_assets::gm::IMPLEMENTED` lists the ones
//! this server runs, and one of the category modules (`character`, `world`, `items`, `npc`,
//! `dungeon`, `achievements`, `quest`) must handle each of them.

mod achievements;
mod args;
mod character;
mod dungeon;
mod items;
mod npc;
mod quest;
mod world;
use args::{Args, int, switch};

use crate::{
    dialog, inventory,
    npcs::GOLD_ITEM_ID,
    online::DamageGuard,
    persistence::{Database, with_database},
    quests::journal,
    services,
    session::ServerContext,
    social::system_chat,
    vitals::Vitals,
    world::Visit,
};
use std::io;
use tera_assets::gm::{self as catalog, IMPLEMENTED, ParamKind};
use tera_database::{CharacterProgression, Container, ExpandOutcome, ExpansionCost};
use tera_protocol::{packets::*, wire::Packet};

pub(crate) struct Outcome {
    pub ok: bool,
    pub message: String,
    pub frames: Vec<Vec<u8>>,
    /// False when a category module does not own the command.
    handled: bool,
}

#[derive(Clone, Copy)]
enum Module {
    Character,
    World,
    Items,
    Npc,
    Dungeon,
    Achievements,
    Quest,
}

impl Outcome {
    fn done(message: impl Into<String>, frames: Vec<Vec<u8>>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            frames,
            handled: true,
        }
    }

    fn fail(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            frames: Vec::new(),
            handled: true,
        }
    }

    fn unhandled() -> Self {
        Self {
            handled: false,
            ..Self::fail("")
        }
    }
}

/// Runs one command line (`/@command` or `@command`, prefix optional) against `visit`.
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
            "/@{} ({}) is catalogued but not implemented yet.",
            command.name,
            catalog::category_title(command.category)
        )));
    }
    let args = match Args::parse(command, rest) {
        Ok(args) => args,
        Err(message) => return Ok(Outcome::fail(message)),
    };
    run(ctx, visit, command.name, &args).await
}
async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    // Each category module answers `unhandled` for names it does not own.
    let modules = [
        Module::Character,
        Module::World,
        Module::Items,
        Module::Npc,
        Module::Dungeon,
        Module::Achievements,
        Module::Quest,
    ];
    for module in modules {
        let outcome = match module {
            Module::Character => character::run(ctx, visit, name, args).await?,
            Module::World => world::run(ctx, visit, name, args).await?,
            Module::Items => items::run(ctx, visit, name, args).await?,
            Module::Npc => npc::run(ctx, visit, name, args).await?,
            Module::Dungeon => dungeon::run(ctx, visit, name, args).await?,
            Module::Achievements => achievements::run(ctx, visit, name, args).await?,
            Module::Quest => quest::run(ctx, visit, name, args).await?,
        };
        if outcome.handled {
            return Ok(outcome);
        }
    }
    Ok(Outcome::fail(format!("/@{name} has no handler.")))
}

/// `hunting zone:template`.
fn parse_npc(text: &str) -> Option<tera_datacenter::QuestNpc> {
    let (zone, template) = text.trim().split_once(':')?;
    Some(tera_datacenter::QuestNpc {
        hunting_zone_id: zone.trim().parse().ok()?,
        template_id: template.trim().parse().ok()?,
    })
}

fn alive_again(visit: &Visit) -> io::Result<Vec<u8>> {
    let (_, [x, y, z]) = visit.location();
    let frame = S_CREATURE_LIFE {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Alive: true,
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

/// Replaces the saved progression by what `change` makes of it and returns the result. Reading
/// and writing are one job, so money another player's trade moves meanwhile is never undone.
async fn edit_progression(
    db: Database,
    owner: i32,
    change: impl FnOnce(CharacterProgression) -> CharacterProgression + Send + 'static,
) -> io::Result<CharacterProgression> {
    with_database(db, move |db| {
        let current = db
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let updated = change(current);
        db.save_progression(owner, updated)
            .map_err(io::Error::other)?;
        Ok(updated)
    })
    .await
}

async fn save_vitals(ctx: &ServerContext, owner: i32, hp: i64, mp: i32) -> io::Result<()> {
    with_database(ctx.db.clone(), move |db| {
        db.save_vitals(owner, hp, mp).map_err(io::Error::other)
    })
    .await
}

/// Sets the level with full HP and MP and no experience in the new level.
async fn set_level(ctx: &ServerContext, visit: &mut Visit, level: i32) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous = visit.character().Level;
    let vitals = Vitals::from_saved(class, level, 0, i32::MAX);
    let (hp, mp) = (vitals.hp, vitals.mp);
    let updated = edit_progression(ctx.db.clone(), owner, move |current| CharacterProgression {
        level,
        exp: 0,
        hp,
        mp,
        ..current
    })
    .await?;
    let mut frames = visit.apply_progression(updated, 0)?;
    if level < previous {
        frames.extend(crate::handlers::glyphs::settle(ctx.db.clone(), &ctx.catalog, visit).await?);
        frames.extend(crate::handlers::ep::settle(ctx.db.clone(), &ctx.catalog, visit).await?);
        frames.push(visit.build_stat_update().encode()?);
    }
    // What gear and passives add belongs to a full bar as well.
    let mut full = visit.vitals();
    (full.hp, full.mp) = (full.max_hp, full.max_mp);
    frames.extend(visit.apply_vitals(full)?);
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

    #[tokio::test]
    async fn progression_edits_keep_money_that_moves_meanwhile() {
        let store = tera_database::Store::open(std::path::Path::new(":memory:")).unwrap();
        let request = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        let owner = store.create_with_id("account", &request).unwrap().unwrap();
        let before = store.money(owner).unwrap();
        let db: Database = std::sync::Arc::new(parking_lot::Mutex::new(store));
        let mut jobs = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let (edited, held) = (db.clone(), db.clone());
            jobs.spawn(async move {
                edit_progression(edited, owner, move |current| {
                    // Nobody can write between the read and the write.
                    assert!(held.try_lock().is_none());
                    CharacterProgression {
                        exp: current.exp + 1,
                        ..current
                    }
                })
                .await
                .map(drop)
            });
            let earning = db.clone();
            jobs.spawn(async move {
                with_database(earning, move |db| {
                    db.exchange(owner, &[], 5)
                        .map(drop)
                        .map_err(io::Error::other)
                })
                .await
            });
        }
        while let Some(job) = jobs.join_next().await {
            job.unwrap().unwrap();
        }
        let saved = db.lock().progression(owner).unwrap().unwrap();
        assert_eq!((saved.exp, saved.money), (20, before + 100));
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
