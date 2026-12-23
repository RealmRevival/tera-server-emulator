// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon strings, event flags, leaving and entry resets.

use super::*;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "msg_dungeon" => {
            let frame = S_DUNGEON_EVENT_MESSAGE {
                Message: format!("@dungeon:{}", int(args, 0)),
                Type: 42,
                Chat: false,
                Channel: 0,
            }
            .encode()?;
            Ok(Outcome::done(
                format!("Shown dungeon string {}.", int(args, 0)),
                vec![frame],
            ))
        }
        "dungeon_flag" => {
            let flag = args.text(0).to_owned();
            let value = args.int(1).unwrap_or(1) as i32;
            ctx.npcs.lock().gm_flag(visit.world_space(), &flag, value);
            Ok(Outcome::done(format!("Flag {flag} = {value}."), Vec::new()))
        }
        "leave_dungeon" => {
            let (zone, xyz) = services::safe_village();
            let frames = crate::teleports::travel(ctx.db.clone(), visit, zone, xyz, 0).await?;
            Ok(Outcome::done("Leaving the dungeon.", frames))
        }
        "reset_dungeon_enter_count" | "reset_dungeonhistory" => {
            with_database(ctx.db.clone(), move |db| {
                db.reset_dungeon_entries(owner)
                    .and_then(|()| db.forget_runs(owner))
                    .map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done("Dungeon entries reset.", Vec::new()))
        }
        _ => Ok(Outcome::unhandled()),
    }
}
