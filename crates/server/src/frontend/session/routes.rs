// SPDX-License-Identifier: AGPL-3.0-only

//! Request routes. `handlers::Registry` declares which handler groups own each opcode, in
//! order; `run` executes one group and reports whether it answered the request. An opcode with
//! several groups (`C_USE_ITEM`, the contract requests) tries them in declaration order until
//! one returns [`Outcome::Handled`].

use super::dispatch::{ServerContext, Session};
use crate::{
    combat, consumables, dialog, enchanting, gathering, gm,
    handlers::Handler,
    inventory, lobby, merchant, party, persistence,
    quests::{self, journal},
    services, social, territory, work_objects, world,
};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};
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
        Handler::Merchant => merchant(session, ctx, code, packet).await,
        Handler::Warehouse => warehouse(session, ctx, code, packet).await,
        Handler::Inventory => inventory(session, ctx, code, packet).await,
        Handler::Journal => journal(session, ctx, code, packet).await,
        Handler::Services => services(session, ctx, code, packet).await,
        Handler::AccountSettings => account_settings(session, ctx, packet).await,
        Handler::UserSettings => user_settings(session, ctx, packet).await,
        Handler::SectionVisit => section_visit(session, packet).await,
        Handler::Social => social(session, ctx, code, packet).await,
        Handler::Chat => chat(session, ctx, packet).await,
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
        let rows = quests::load_journal(db.clone(), v.character().Id).await?;
        replies.extend(gathering::sync_quest_collections(catalog, v, &rows)?);
        replies.extend(v.dialogs.spawn_actors(catalog, v.location().0, &rows)?);
        replies.extend(dialog::sync_world_npcs_with(catalog, npcs, v, &rows)?);
        replies.extend(work_objects::sync(db.clone(), catalog.clone(), v).await?);
    }
    if code == opcode::C_RETURN_TO_LOBBY {
        npcs.lock().cleanup_solo(v.character().Id);
        session.visit = None;
    }
    session.out.send_all(replies).await?;
    Ok(Handled)
}

async fn combat(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames = combat::dispatch(
            ctx.db.clone(),
            ctx.catalog.clone(),
            ctx.npcs.clone(),
            active,
            code,
            packet,
        )
        .await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

async fn npc_dialog(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    active
        .dialogs
        .refresh_world_locations(&ctx.npcs, active.world_space());
    if code == opcode::C_DIALOG_EVENT {
        let event = C_DIALOG_EVENT::decode(packet)?;
        if let Some((npc, world, text_id)) = active
            .dialogs
            .dialog_partner(event.DialogId, event.Type == 2)
        {
            if world {
                // NPC registry before players, the order the NPC tick takes them in.
                let mut npcs = ctx.npcs.lock();
                let online = ctx.players.lock();
                npcs.dialog_event(
                    &online,
                    npc,
                    active.character().Id,
                    (event.Type, text_id, event.Value),
                    std::time::Instant::now(),
                );
            } else {
                // A quest actor exists only for this player.
                let mut frames = Vec::new();
                if event.Type == 2 {
                    frames.push(S_SOCIAL_CANCEL { Target: npc }.encode()?);
                }
                frames.push(
                    S_DIALOG_EVENT {
                        Npc: npc,
                        User: active.game_id(),
                        Type: event.Type,
                        TextId: text_id,
                        Page: event.Value,
                    }
                    .encode()?,
                );
                session.out.send_all(frames).await?;
            }
        }
        return Ok(Handled);
    }
    let frames =
        dialog::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?;
    session.out.send_all(frames).await?;
    sync_quest_world(session, ctx, true).await?;
    Ok(Handled)
}

async fn work_object(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames =
            work_objects::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet)
                .await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

async fn gathering(session: &mut Session, code: u16, packet: &[u8]) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames = gathering::dispatch(active, code, packet)?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

async fn consumable(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let Some(frames) =
        consumables::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?
    else {
        return Ok(Pass);
    };
    session.out.send_all(frames).await?;
    sync_quest_world(session, ctx, true).await?;
    Ok(Handled)
}

async fn enchanting(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    match enchanting::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await? {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

async fn merchant(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    match merchant::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await? {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

async fn warehouse(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let Some(frames) =
        inventory::warehouse::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet)
            .await?
    else {
        return Ok(Pass);
    };
    session.out.send_all(frames).await?;
    Ok(Handled)
}

async fn inventory(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    let mut update = inventory::dispatch(
        ctx.db.clone(),
        ctx.catalog.clone(),
        active,
        code,
        std::mem::take(packet),
    )
    .await?;
    if let Some(appearance) = update.appearance {
        update.frames.push(active.publish_equipment(appearance)?);
        active.refresh_stat_inputs().await?;
        update.frames.push(active.build_stat_update().encode()?);
    }
    session.out.send_all(update.frames).await?;
    Ok(Handled)
}

async fn journal(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    let mut frames =
        journal::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?;
    if code == opcode::C_CANCEL_QUEST {
        frames.extend(dialog::refresh_markers(ctx.db.clone(), ctx.catalog.clone(), active).await?);
    }
    session.out.send_all(frames).await?;
    Ok(Handled)
}

async fn services(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames = services::dispatch(
            ctx.db.clone(),
            ctx.catalog.clone(),
            active,
            ctx.status_port,
            code,
            packet,
        )
        .await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

async fn save_settings(
    ctx: &ServerContext,
    owner: SettingsTarget,
    data: Vec<u8>,
) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    persistence::with_database(ctx.db.clone(), move |db| {
        let owner = match &owner {
            SettingsTarget::Account(account) => tera_database::SettingsOwner::Account(account),
            SettingsTarget::Character(id) => tera_database::SettingsOwner::Character(*id),
        };
        db.save_client_settings(owner, &data)
            .map_err(io::Error::other)
    })
    .await
}

enum SettingsTarget {
    Account(String),
    Character(i32),
}

async fn account_settings(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(owner) = session.account.clone() {
        let request = C_SAVE_CLIENT_ACCOUNT_SETTING::decode(packet)?;
        save_settings(ctx, SettingsTarget::Account(owner), request.Data).await?;
    }
    Ok(Handled)
}

async fn user_settings(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(v) = &session.visit {
        v.save_settings(packet).await?;
    } else if let Some(char_id) = session.last_character_id {
        let request = C_SAVE_CLIENT_USER_SETTING::decode(packet)?;
        save_settings(ctx, SettingsTarget::Character(char_id), request.Data).await?;
    }
    Ok(Handled)
}

async fn section_visit(session: &mut Session, packet: &[u8]) -> io::Result<Outcome> {
    if let Some(v) = session.visit.as_ref().filter(|v| v.entered()) {
        let reply = v.visit_section(packet).await?;
        session.out.send(reply).await?;
    }
    Ok(Handled)
}

async fn social(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    if let Some(active) = session.visit.as_ref().filter(|v| v.entered()) {
        let frames = social::dispatch(
            ctx.db.clone(),
            ctx.players.clone(),
            active,
            code,
            std::mem::take(packet),
        )
        .await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

async fn chat(session: &mut Session, ctx: &ServerContext, packet: &[u8]) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    let request = C_CHAT::decode(packet)?;
    let plain = social::plain_chat(&request.Message);
    // `!` is the emulator prefix; the historical console wrote `/@command`.
    let command = plain
        .strip_prefix("/@")
        .or_else(|| plain.strip_prefix('@'))
        .or_else(|| plain.strip_prefix('!'));
    let frames = if let Some(frames) =
        journal::reply_to_quest_share(ctx.db.clone(), ctx.catalog.clone(), active, plain).await?
    {
        frames
    } else if let Some(args) = plain.strip_prefix("!gear ") {
        inventory::workshop::handle(ctx.db.clone(), ctx.catalog.clone(), active, args).await?
    } else if let Some(command) = command {
        let outcome = gm::execute(ctx, active, command).await?;
        let mut frames = outcome.frames;
        if !outcome.message.is_empty() {
            frames.extend(social::system_chat(&outcome.message)?);
        }
        frames
    } else {
        social::chat(&ctx.players, &ctx.parties, active, request)?
    };
    session.out.send_all(frames).await?;
    Ok(Handled)
}

async fn party(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = session.visit.as_ref().filter(|v| v.entered()) else {
        return Ok(Handled);
    };
    let frames = party::dispatch(
        ctx.db.clone(),
        &ctx.players,
        &ctx.parties,
        active.character().Id,
        code,
        packet,
    )
    .await?;
    session.out.send_all(frames).await?;
    Ok(Handled)
}

async fn system(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let frames = match code {
        opcode::C_EXIT => {
            session.visit = None;
            vec![
                S_PREPARE_EXIT::default().encode()?,
                S_EXIT::default().encode()?,
            ]
        }
        opcode::C_CANCEL_EXIT => vec![S_CANCEL_EXIT::default().encode()?],
        opcode::C_CANCEL_RETURN_TO_LOBBY if session.visit.is_some() => {
            vec![S_CANCEL_RETURN_TO_LOBBY::default().encode()?]
        }
        opcode::C_REQUEST_PLAYTIME => vec![S_REMAIN_PLAY_TIME::default().encode()?],
        opcode::C_SIMPLE_TIP_REPEAT_CHECK => {
            let tip = C_SIMPLE_TIP_REPEAT_CHECK::decode(packet)?.Tip;
            let hide = match session.visit.as_ref().map(|v| v.character().Id) {
                Some(owner) => {
                    crate::persistence::with_database(ctx.db.clone(), move |db| {
                        db.tip_hidden(owner, tip).map_err(io::Error::other)
                    })
                    .await?
                }
                None => false,
            };
            vec![
                S_SIMPLE_TIP_REPEAT_CHECK {
                    Tip: tip,
                    Hide: hide,
                }
                .encode()?,
            ]
        }
        opcode::C_SIMPLE_TIP_DONT_REPEAT => {
            let tip = C_SIMPLE_TIP_DONT_REPEAT::decode(packet)?.Tip;
            if let Some(owner) = session.visit.as_ref().map(|v| v.character().Id) {
                crate::persistence::with_database(ctx.db.clone(), move |db| {
                    db.hide_tip(owner, tip).map_err(io::Error::other)
                })
                .await?;
            }
            Vec::new()
        }
        _ => return Ok(Pass),
    };
    session.out.send_all(frames).await?;
    Ok(Handled)
}

async fn lobby(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    if session.visit.is_some() {
        return Ok(Handled);
    }
    if let Some(owner) = session.account.clone()
        && let Some(reply) = lobby::dispatch(
            ctx.db.clone(),
            ctx.catalog.clone(),
            owner,
            code,
            std::mem::take(packet),
        )
        .await?
    {
        session.out.send(reply).await?;
    }
    Ok(Handled)
}

async fn handshake(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let replies = match code {
        opcode::C_CHECK_VERSION => {
            tera_protocol::versions(packet)?;
            vec![S_CHECK_VERSION::default().encode()?]
        }
        opcode::C_LOGIN_ARBITER if session.account.is_none() => {
            let owner = tera_protocol::account(packet)?;
            session.account = Some(if owner.trim().is_empty() {
                "dev".to_owned()
            } else {
                owner
            });
            vec![
                S_LOADING_SCREEN_CONTROL_INFO::default().encode()?,
                S_REMAIN_PLAY_TIME::default().encode()?,
                S_LOGIN_ARBITER::default().encode()?,
                S_LOGIN_ACCOUNT_INFO {
                    ServerName: ctx.name.to_string(),
                    ..Default::default()
                }
                .encode()?,
            ]
        }
        opcode::C_REQUEST_GAMESTAT_PING => vec![S_RESPONSE_GAMESTAT_PONG::default().encode()?],
        opcode::C_GUARD_PK_POLICY => vec![S_GUARD_PK_POLICY::default().encode()?],
        opcode::C_SERVER_TIME => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?;
            vec![
                S_SERVER_TIME {
                    Time: i64::try_from(now.as_secs()).map_err(io::Error::other)?,
                }
                .encode()?,
            ]
        }
        _ => return Ok(Handled),
    };
    session.out.send_all(replies).await?;
    Ok(Handled)
}
