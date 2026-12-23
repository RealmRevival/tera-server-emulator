// SPDX-License-Identifier: AGPL-3.0-only
//! Achievement completion, resets and condition counters.

use super::*;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    match name {
        "set_achievement_accomplished"
        | "set_all_achievement_accomplished"
        | "accomplish_achievement_rate" => {
            let class = visit.character().Class;
            let mut ids: Vec<i32> = ctx
                .catalog
                .achievements(class)
                .filter(|achievement| achievement.active)
                .map(|achievement| achievement.id)
                .collect();
            ids.sort_unstable();
            match name {
                "set_achievement_accomplished" => {
                    let id = int(args, 0) as i32;
                    if !ids.contains(&id) {
                        return Ok(Outcome::fail(format!(
                            "Achievement {id} is not available to your class."
                        )));
                    }
                    ids = vec![id];
                }
                "accomplish_achievement_rate" => {
                    let percent = int(args, 0).clamp(0, 100) as usize;
                    ids.truncate(ids.len() * percent / 100);
                }
                _ => {}
            }
            let (count, frames) =
                crate::achievements::gm_accomplish(ctx.db.clone(), ctx.catalog.clone(), visit, ids)
                    .await?;
            Ok(Outcome::done(
                format!("Accomplished {count} achievement(s)."),
                frames,
            ))
        }
        "clear_achievement" | "clear_all_achievement" => {
            let ids = (name == "clear_achievement").then(|| vec![int(args, 0) as i32]);
            let (removed, frame) =
                crate::achievements::gm_clear(ctx.db.clone(), ctx.catalog.clone(), visit, ids)
                    .await?;
            Ok(Outcome::done(
                format!("Reset {removed} achievement(s)."),
                vec![frame],
            ))
        }
        "set_achievement_cond_value" => {
            let template = int(args, 0) as i32;
            let param = args.int(1).unwrap_or(0);
            let value = args.int(2).unwrap_or(0);
            let frames = crate::achievements::gm_set_counter(
                ctx.db.clone(),
                ctx.catalog.clone(),
                visit,
                (template, param, value),
            )
            .await?;
            Ok(Outcome::done(
                format!("Condition {template}:{param} = {value}."),
                frames,
            ))
        }
        "set_npcguild_point" => {
            let (id, points) = (int(args, 0) as i32, int(args, 1) as i32);
            let db = ctx.db.clone();
            let set = crate::handlers::vanguard::gm_set_points(db, &ctx.catalog, visit, id, points)
                .await?;
            Ok(match set {
                Some(frames) => Outcome::done(format!("Reputation {id}: {points} points."), frames),
                None => Outcome::fail(format!("Unknown reputation {id}.")),
            })
        }
        _ => Ok(Outcome::unhandled()),
    }
}
