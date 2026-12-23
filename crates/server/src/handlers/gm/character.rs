// SPDX-License-Identifier: AGPL-3.0-only
//! Character state: level, experience, vitals, guards, skills, cooldowns, abnormalities, speed, stamina, passivities and glyphs.

use super::*;
use crate::handlers::ep::GmChange;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "level" | "set_pc_level" => set_level(ctx, visit, int(args, 0) as i32).await,
        "perfect_level" => {
            let mut outcome = set_level(ctx, visit, int(args, 0) as i32).await?;
            let learned = learn_level_skills(ctx, visit).await?;
            // One list for all of them: a list per skill froze the client's skill window.
            outcome
                .frames
                .extend(journal::skills(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
            outcome.message = format!("{} Learned {learned} skills.", outcome.message);
            Ok(outcome)
        }
        "set_exp" => {
            let level = visit.character().Level;
            let cap = tera_assets::exp_to_next(level).map_or(0, |next| next - 1);
            let exp = int(args, 0).min(cap);
            let updated = edit_progression(ctx.db.clone(), owner, move |current| {
                CharacterProgression { exp, ..current }
            })
            .await?;
            let frames = visit.apply_progression(updated, 0)?;
            Ok(Outcome::done(format!("Experience set to {exp}."), frames))
        }
        "add_exp" => {
            let amount = int(args, 0);
            let class = visit.character().Class;
            let updated = edit_progression(ctx.db.clone(), owner, move |current| {
                crate::progression::calculate_progression(current, amount, 0, class)
            })
            .await?;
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
        "add_skill_polishing_exp" | "perfect_skillPolishing" => {
            let amount = if name == "perfect_skillPolishing" {
                i64::MAX
            } else {
                int(args, 0)
            };
            let frames =
                crate::handlers::polishing::gain(ctx.db.clone(), &ctx.catalog, visit, amount)
                    .await?;
            let progress = tera_assets::skill_polishing_progress(visit.polishing().exp);
            Ok(Outcome::done(
                format!(
                    "Skill advancement level {}, {} experience.",
                    progress.level, progress.exp
                ),
                frames,
            ))
        }
        "add_ep" | "reset_ep" | "reset_epperk" | "reset_daily_epexp" => {
            let change = match name {
                "add_ep" => GmChange::Points(int(args, 0) as i32),
                "reset_ep" => GmChange::Restart,
                "reset_daily_epexp" => GmChange::Day,
                _ => GmChange::Clear,
            };
            let changed =
                crate::handlers::ep::gm_change(ctx.db.clone(), &ctx.catalog, visit, change).await?;
            Ok(match changed {
                Some(frames) => Outcome::done("Enhancement points changed.".to_owned(), frames),
                None => Outcome::fail("The character has no enhancement points yet."),
            })
        }
        "add_epexp" => {
            let offer = crate::game::ep::Offer::Limited(int(args, 0));
            let frames =
                crate::handlers::ep::gain(ctx.db.clone(), &ctx.catalog, visit, offer).await?;
            Ok(if frames.is_empty() {
                Outcome::fail("The character can gain no EP experience now.")
            } else {
                Outcome::done("EP experience gained.".to_owned(), frames)
            })
        }
        "learn_epperk" => {
            let wanted = vec![(int(args, 0) as i32, int(args, 1) as i32)];
            let mut frames = Vec::new();
            let learned =
                crate::handlers::ep::buy(ctx.db.clone(), &ctx.catalog, visit, &mut frames, wanted)
                    .await?;
            if !learned {
                return Ok(Outcome::fail(
                    "The perk belongs to another class or needs more points, levels or perks.",
                ));
            }
            frames.push(crate::handlers::ep::info(&ctx.catalog, visit)?);
            frames.push(visit.build_stat_update().encode()?);
            Ok(Outcome::done("Perk learned.".to_owned(), frames))
        }
        "add_hp" | "add_mp" | "mpfull" => {
            let mut vitals = visit.vitals();
            if vitals.hp <= 0 {
                return Ok(Outcome::fail("The character is dead; use /@resurrection."));
            }
            match name {
                "add_hp" => vitals.hp = (vitals.hp + int(args, 0)).clamp(1, vitals.max_hp),
                "add_mp" => {
                    vitals.mp = (i64::from(vitals.mp) + int(args, 0))
                        .clamp(0, i64::from(vitals.max_mp)) as i32
                }
                _ => vitals.mp = vitals.max_mp,
            }
            let wanted = (vitals.hp, vitals.mp);
            let frames = visit.apply_vitals(vitals)?;
            let (hp, mp) = (visit.vitals().hp, visit.vitals().mp);
            save_vitals(ctx, owner, hp, mp).await?;
            let blocked = if (hp, mp) == wanted {
                ""
            } else {
                " An abnormality blocks the recovery."
            };
            Ok(Outcome::done(format!("HP {hp}, MP {mp}.{blocked}"), frames))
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
            frames.extend(visit.show_death()?);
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
            visit.combat.clear_skill_connection();
            let mut frames = visit.apply_vitals(full)?;
            let now = visit.vitals();
            save_vitals(ctx, owner, now.hp, now.mp).await?;
            if dead {
                frames.push(alive_again(visit)?);
                frames.extend(visit.risen()?);
            }
            frames.push(visit.build_stat_update().encode()?);
            let result = if (now.hp, now.mp) == (full.hp, full.mp) {
                "Resurrected with full HP and MP."
            } else {
                "An abnormality blocks the recovery."
            };
            Ok(Outcome::done(result, frames))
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
        "abnormality" | "abnormality_time" => {
            let id = int(args, 0) as u32;
            let duration = args.int(1).unwrap_or(10_000) as u64;
            if visit.vitals().hp <= 0 {
                return Ok(Outcome::fail("The character is dead."));
            }
            let frames = visit.apply_abnormality(id, duration)?;
            if frames.is_empty() {
                return Ok(Outcome::fail(format!(
                    "Abnormality {id} is refused: one of its kind runs, or a rule forbids it."
                )));
            }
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
        "crest" | "clear_all_crest" | "crest_all" => {
            let crests: Vec<i32> = match name {
                "crest" => vec![int(args, 0) as i32],
                "crest_all" => {
                    let own = ctx.catalog.class_crests(visit.character().Class);
                    let mut taught: Vec<_> = own.iter().filter(|crest| crest.by_item).collect();
                    // The best of each family stays.
                    taught.sort_by_key(|crest| crest.grade);
                    taught.iter().map(|crest| crest.id).collect()
                }
                _ => Vec::new(),
            };
            let (known, frames) =
                crate::handlers::glyphs::gm_learn(ctx.db.clone(), &ctx.catalog, visit, &crests)
                    .await?;
            Ok(Outcome::done(
                match name {
                    "crest" => format!("Learned glyph {}.", int(args, 0)),
                    "crest_all" => format!("You know {known} glyphs now."),
                    _ => "Forgot every glyph that items taught.".to_owned(),
                },
                frames,
            ))
        }
        "social" => {
            let animation = int(args, 0) as u32;
            let frame = S_SOCIAL {
                Target: visit.game_id(),
                Animation: animation,
                ..Default::default()
            }
            .encode()?;
            visit.broadcast_space_except(&frame);
            Ok(Outcome::done(
                format!("Playing social {animation}."),
                vec![frame],
            ))
        }
        "recalc_stat" => {
            visit.refresh_stat_inputs().await?;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done("Stats recalculated.", frames))
        }
        "invisible" => {
            let on = args.text(0) != "off";
            crate::npcs::set_invisible(owner, on);
            Ok(Outcome::done(
                if on {
                    "Monsters no longer notice you."
                } else {
                    "Monsters notice you again."
                },
                Vec::new(),
            ))
        }
        "speed" | "iamtheflashman" | "atk_speed" => {
            let multiplier = args
                .text(0)
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite() && *value > 0.0)
                .map(|value| value.clamp(0.1, 10.0));
            let reset = multiplier.is_none_or(|value| value == 1.0);
            let value = if reset { None } else { multiplier };
            if name == "atk_speed" {
                visit.combat.gm_attack_speed = value;
            } else {
                visit.combat.gm_run_speed = value;
            }
            let frame = visit.build_stat_update().encode()?;
            let what = if name == "atk_speed" {
                "Attack"
            } else {
                "Movement"
            };
            Ok(Outcome::done(
                match value {
                    Some(value) => format!("{what} speed x{value}."),
                    None => format!("{what} speed back to normal."),
                },
                vec![frame],
            ))
        }
        "add_actpoint" => {
            let (owner, change) = (visit.character().Id, int(args, 0) as i32);
            let coins = with_database(ctx.db.clone(), move |store| {
                store.add_coins(owner, change).map_err(io::Error::other)
            })
            .await?;
            let frame = crate::handlers::coins::changed(visit, coins)?;
            Ok(Outcome::done(
                format!("Adventure coins {}/{}.", coins.amount, coins.most),
                vec![frame],
            ))
        }
        "add_st" => {
            let frame = visit.change_stamina(int(args, 0) as i32)?;
            let (current, max) = visit.stamina();
            Ok(Outcome::done(
                format!("Stamina {current}/{max}."),
                frame.into_iter().collect(),
            ))
        }
        "stfull" | "nonrecovery_st" => {
            let current = if name == "stfull" {
                visit.combat.stamina_full
            } else {
                visit.combat.no_stamina_recovery
            };
            let enabled = match switch(args, current) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let mut frames = Vec::new();
            if name == "stfull" {
                visit.combat.stamina_full = enabled;
                if enabled {
                    let (_, max) = visit.stamina();
                    frames.extend(visit.change_stamina(max)?);
                }
            } else {
                visit.combat.no_stamina_recovery = enabled;
            }
            let state = if enabled { "on" } else { "off" };
            Ok(Outcome::done(format!("/@{name} {state}."), frames))
        }
        "nonrecovery_hp" | "nonrecovery_mp" => {
            let on = args.text(0) != "off";
            crate::npcs::set_no_recovery(owner, name == "nonrecovery_mp", on);
            let what = if name == "nonrecovery_mp" { "MP" } else { "HP" };
            Ok(Outcome::done(
                format!("Natural {what} recovery {}.", if on { "off" } else { "on" }),
                Vec::new(),
            ))
        }
        "accept_revival" => {
            if visit.vitals().hp > 0 {
                return Ok(Outcome::fail("You are alive."));
            }
            let frames = crate::combat::dispatch(
                ctx.db.clone(),
                ctx.catalog.clone(),
                ctx.npcs.clone(),
                visit,
                tera_protocol::opcode::C_REVIVE_NOW,
                &C_REVIVE_NOW::default().encode()?,
            )
            .await?;
            Ok(Outcome::done("Revived.", frames))
        }
        "cancelaction" => {
            let Some(skill) = visit.combat.active_skill_id() else {
                return Ok(Outcome::fail("No action is running."));
            };
            let frames = crate::combat::dispatch(
                ctx.db.clone(),
                ctx.catalog.clone(),
                ctx.npcs.clone(),
                visit,
                tera_protocol::opcode::C_CANCEL_SKILL,
                &C_CANCEL_SKILL {
                    SkillId: skill,
                    Type: 2,
                }
                .encode()?,
            )
            .await?;
            Ok(Outcome::done("Action cancelled.", frames))
        }
        "passive_on" | "passive_off" => {
            let id = args.int(0).map(|id| id as i32);
            if name == "passive_on" {
                let Some(id) = id else {
                    return Ok(Outcome::fail("Name a passivity."));
                };
                visit.combat.gm_passivities.push(id);
            } else {
                match id {
                    Some(id) => visit.combat.gm_passivities.retain(|&known| known != id),
                    None => visit.combat.gm_passivities.clear(),
                }
            }
            visit.refresh_stat_inputs().await?;
            let frame = visit.build_stat_update().encode()?;
            Ok(Outcome::done(
                format!("GM passivities: {:?}.", visit.combat.gm_passivities),
                vec![frame],
            ))
        }
        "passive_show" => {
            let ids = visit.active_passivity_ids();
            let listed: Vec<String> = ids.iter().take(80).map(i32::to_string).collect();
            Ok(Outcome::done(
                format!("{} passivities: {}.", ids.len(), listed.join(", ")),
                Vec::new(),
            ))
        }
        _ => Ok(Outcome::unhandled()),
    }
}

/// Learns every rank a trainer would teach up to the character's level; returns how many were new.
async fn learn_level_skills(ctx: &ServerContext, visit: &Visit) -> io::Result<usize> {
    let character = visit.character();
    let (owner, level) = (character.Id, character.Level);
    let skills = ctx
        .catalog
        .learnable_skills(character.Class, character.Race, character.Gender);
    with_database(ctx.db.clone(), move |db| {
        let mut learned = 0;
        for skill in skills.iter().filter(|skill| skill.required_level <= level) {
            learned += usize::from(
                db.learn_skill(owner, skill.skill_id)
                    .map_err(io::Error::other)?,
            );
        }
        Ok(learned)
    })
    .await
}
