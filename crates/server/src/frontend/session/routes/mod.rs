// SPDX-License-Identifier: AGPL-3.0-only

//! Request routes. `handlers::Registry` declares which handler groups own each opcode, in
//! order; `run` executes one group and reports whether it answered the request. An opcode with
//! several groups (`C_USE_ITEM`, the contract requests) tries them in declaration order until
//! one returns [`Outcome::Handled`].

mod gameplay;
mod system;
use super::dispatch::{ServerContext, Session};
use crate::{
    combat, consumables, dialog, enchanting, gathering, gm,
    handlers::Handler,
    inventory, lobby, merchant, party, persistence,
    quests::{self, journal},
    services, social, territory, work_objects, world,
};
use gameplay::*;
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};
use system::*;
use tera_protocol::{opcode, packets::*, wire::Packet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Handled,
    /// The group declined the request; the next registered group may answer it.
    Pass,
}

use Outcome::{Handled, Pass};

pub(super) async fn run(
    handler: Handler,
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    match handler {
        Handler::SelectUser => select_user(session, ctx, packet).await,
        Handler::WorldVisit => world_visit(session, ctx, code, packet).await,
        Handler::Combat => combat(session, ctx, code, packet).await,
        Handler::NpcDialog => npc_dialog(session, ctx, code, packet).await,
        Handler::WorkObject => work_object(session, ctx, code, packet).await,
        Handler::Gathering => gathering(session, code, packet).await,
        Handler::Consumable => consumable(session, ctx, code, packet).await,
        Handler::Enchanting => enchanting(session, ctx, code, packet).await,
        Handler::InGameStore => ingame_store(session, ctx, code, packet).await,
        Handler::Merchant => merchant(session, ctx, code, packet).await,
        Handler::Warehouse => warehouse(session, ctx, code, packet).await,
        Handler::Inventory => inventory(session, ctx, code, packet).await,
        Handler::Journal => journal(session, ctx, code, packet).await,
        Handler::Services => services(session, ctx, code, packet).await,
        Handler::AccountSettings => account_settings(session, ctx, packet).await,
        Handler::UserSettings => user_settings(session, ctx, packet).await,
        Handler::SectionVisit => section_visit(session, ctx, packet).await,
        Handler::Social => social(session, ctx, code, packet).await,
        Handler::Chat => chat(session, ctx, packet).await,
        Handler::Channels => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let frames = match code {
                opcode::C_SPAWN_BUILD_OBJECT => {
                    let request = C_SPAWN_BUILD_OBJECT::decode(packet)?;
                    let message: String = request.Message.chars().take(64).collect();
                    let (space, (_, xyz)) = (active.world_space(), active.location());
                    let owner = (active.character().Id, active.character().Name.clone());
                    let mut npcs = ctx.npcs.lock();
                    let online = ctx.players.lock();
                    npcs.place_sign(
                        &online,
                        space,
                        (owner.0, &owner.1),
                        (request.ItemId, xyz, request.Heading, message),
                    );
                    Vec::new()
                }
                // A player's name card: class, level and whether a party or guild invite fits.
                opcode::C_ASK_INTERACTIVE => {
                    let request = C_ASK_INTERACTIVE::decode(packet)?;
                    let Some(player) = crate::online::find_player(&ctx.players, &request.Name)
                    else {
                        return Ok(Handled);
                    };
                    let has_party = !ctx.parties.lock().members(player.id).is_empty();
                    let template =
                        crate::world::player_template_id(player.race, player.gender, player.class);
                    vec![
                        S_ANSWER_INTERACTIVE {
                            Name: player.name.clone(),
                            Type: request.Type,
                            PlayerId: player.id as u32,
                            TemplateId: template as i32,
                            Level: player.level,
                            HasParty: has_party,
                            HasGuild: false,
                            ServerId: request.ServerId,
                        }
                        .encode()?,
                    ]
                }
                // Aiming (gunners, archers): the others see the aim.
                opcode::C_USER_AIM => {
                    let request = C_USER_AIM::decode(packet)?;
                    active.broadcast_space_except(
                        &S_USER_AIM {
                            GameId: active.game_id(),
                            Yaw: request.Yaw,
                            Pitch: request.Pitch,
                            ToYaw: request.ToYaw,
                            ToPitch: request.ToPitch,
                            ..Default::default()
                        }
                        .encode()?,
                    );
                    Vec::new()
                }
                opcode::C_DESPAWN_BUILD_OBJECT => {
                    let id = C_DESPAWN_BUILD_OBJECT::decode(packet)?.GameId;
                    let mut npcs = ctx.npcs.lock();
                    let online = ctx.players.lock();
                    npcs.remove_sign(&online, active.character().Id, id);
                    Vec::new()
                }
                _ => crate::channels::dispatch(&ctx.players, active, code, packet)?,
            };
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Party => party(session, ctx, code, packet).await,
        Handler::System => system(session, ctx, code, packet).await,
        Handler::Lobby => lobby(session, ctx, code, packet).await,
        Handler::Handshake => handshake(session, ctx, code, packet).await,
        Handler::Ignore => Ok(Handled),
    }
}

fn entered(visit: &mut Option<world::Visit>) -> Option<&mut world::Visit> {
    visit.as_mut().filter(|v| v.entered())
}

/// Quest-dependent world state the client sees after an interaction changes quest progress.
async fn sync_quest_world(
    session: &mut Session,
    ctx: &ServerContext,
    include_work_objects: bool,
) -> io::Result<()> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(());
    };
    if include_work_objects {
        let frames = work_objects::sync(ctx.db.clone(), ctx.catalog.clone(), active).await?;
        session.out.send_all(frames).await?;
    }
    if active.entered() {
        let frames =
            quests::sync_world(ctx.db.clone(), &ctx.catalog, &ctx.npcs, active, false).await?;
        session.out.send_all(frames).await?;
    }
    Ok(())
}

async fn select_user(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    if session.visit.is_some() {
        return Ok(Pass);
    }
    let Some(owner) = session.account.clone() else {
        return Ok(Handled);
    };
    session.visit = world::Visit::select(
        ctx.db.clone(),
        ctx.players.clone(),
        ctx.parties.clone(),
        ctx.fallback_usage.clone(),
        ctx.catalog.clone(),
        owner,
        packet,
    )
    .await?;
    if let Some(v) = &session.visit {
        session.last_character_id = Some(v.character().Id);
        session.out.send_all(v.load()?).await?;
    }
    Ok(Handled)
}

async fn world_visit(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(v) = &mut session.visit else {
        return Ok(Handled);
    };
    let (db, catalog, npcs) = (&ctx.db, &ctx.catalog, &ctx.npcs);
    let before = v.location();
    let motion;
    let (code, packet) = if matches!(
        code,
        opcode::C_NOTIFY_LOCATION_IN_REACTION | opcode::C_UPDATE_REACTION_POS
    ) {
        let Some(report) = v.reaction_motion(code, packet)? else {
            return Ok(Handled);
        };
        motion = report.encode()?;
        (opcode::C_PLAYER_LOCATION, motion.as_slice())
    } else {
        if code == opcode::C_PLAYER_LOCATION {
            v.clear_reaction();
        }
        (code, packet)
    };
    let mut replies = v.handle(code, packet)?;
    if code == opcode::C_SOCIAL && v.entered() {
        let emote = C_SOCIAL::decode(packet)?.Emote;
        let social_frames =
            quests::credit_objectives(db.clone(), catalog.clone(), v, move |_, task| {
                task.social_credits(emote)
            })
            .await?;
        if !social_frames.is_empty() {
            replies.extend(social_frames);
            replies.extend(quests::sync_world(db.clone(), catalog, npcs, v, false).await?);
        }
    }
    if code == opcode::C_PLAYER_LOCATION {
        replies.extend(merchant::close_if_outside(v)?);
        let (user, location) = (v.game_id(), v.location());
        replies.extend(v.gathering.on_movement(user, location)?);
        let report = C_PLAYER_LOCATION::decode(packet)?;
        replies.extend(work_objects::on_movement(
            v,
            [report.DestX, report.DestY, report.DestZ],
        )?);
        v.dialogs.refresh_world_locations(npcs, v.world_space());
        if v.entered() {
            npcs.lock().player_moved(
                v.world_space(),
                v.character().Id,
                location.1,
                v.vitals().hp > 0,
            );
        }
        replies.extend(v.dialogs.on_movement(catalog, user, location)?);
        v.schedule_companion();
        v.update_party_position()?;
        if v.entered() && before != location {
            replies.extend(crate::item_sections::sync(v)?);
            let changes = territory::apply(db.clone(), catalog.clone(), v, Some(before)).await?;
            if changes.journal {
                replies.extend(
                    journal::changed(
                        db.clone(),
                        catalog.clone(),
                        v,
                        changes.advanced.clone(),
                        changes.counted.clone(),
                    )
                    .await?,
                );
                replies.extend(dialog::refresh_markers(db.clone(), catalog.clone(), v).await?);
            }
            if changes.inventory {
                replies.extend(inventory::initial(db.clone(), catalog.clone(), v).await?);
            }
            if changes.journal {
                replies.extend(work_objects::sync(db.clone(), catalog.clone(), v).await?);
                if v.entered() {
                    replies.extend(quests::sync_world(db.clone(), catalog, npcs, v, false).await?);
                }
            } else {
                replies.extend(
                    dialog::sync_world_npcs(db.clone(), catalog.clone(), npcs.clone(), v).await?,
                );
            }
        }
    }
    if code == opcode::C_LOAD_TOPO_FIN
        && !replies.is_empty()
        && let Some(owner) = session.account.as_ref()
    {
        replies.extend(v.initial_vitals_packets()?);
        replies.extend(crate::item_sections::reset(v)?);
        territory::apply(db.clone(), catalog.clone(), v, None).await?;
        replies.extend(inventory::initial(db.clone(), catalog.clone(), v).await?);
        replies.extend(journal::initial(db.clone(), catalog.clone(), v).await?);
        replies.push(services::crest_info(db.clone(), v.character().Id).await?);
        // The historical server pushes the achievement list on every spawn; the GF window
        // shows nothing without it and does not request it on open.
        replies.extend(crate::achievements::record(db.clone(), catalog.clone(), v, &[]).await?);
        replies.push(crate::achievements::list(db.clone(), catalog, v).await?);
        replies
            .extend(crate::achievements::initial_progress(db.clone(), catalog.clone(), v).await?);
        replies.extend(v.load_settings(owner.clone()).await?);
        replies.push(
            social::initial_block_list(db.clone(), ctx.players.clone(), v.character().Id).await?,
        );
        // Author attribution that NOTICE.md (AGPL-3.0 section 7(b)) requires every version to keep
        // displaying, once per connection.
        if !session.greeted {
            session.greeted = true;
            replies.push(social::system_chat_frame(
                "TERA Server Emulator by saitatter - github.com/RealmRevival/tera-server-emulator",
            )?);
        }
        v.gathering =
            gathering::Gathering::load(db.clone(), catalog, v.character().Id, v.location().0)
                .await?;
        replies.extend(v.gathering.spawn_ready(tokio::time::Instant::now())?);
        let rows = quests::cached_journal(db.clone(), v).await?;
        replies.extend(gathering::sync_quest_collections(catalog, v, &rows)?);
        replies.extend(v.dialogs.spawn_actors(catalog, v.location().0, &rows)?);
        replies.extend(dialog::sync_world_npcs_with(catalog, npcs, v, &rows)?);
        replies.extend(quests::escort::sync(catalog, v, &rows)?);
        if v.arrived_by_travel {
            replies.extend(crate::dungeons::on_arrival(db.clone(), catalog.clone(), v).await?);
        }
        replies.extend(npcs.lock().geo_spawns(v.world_space()));
        replies.extend(work_objects::sync(db.clone(), catalog.clone(), v).await?);
    }
    if code == opcode::C_RETURN_TO_LOBBY {
        npcs.lock().cleanup_solo(v.character().Id);
        if let Some(visit) = session.visit.take() {
            visit.close().await;
        }
    }
    session.out.send_all(replies).await?;
    Ok(Handled)
}
