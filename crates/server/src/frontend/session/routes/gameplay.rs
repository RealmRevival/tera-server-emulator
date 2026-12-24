// SPDX-License-Identifier: AGPL-3.0-only
//! Gameplay packet routes: combat, NPC dialogs, work objects, gathering, items, inventory, and quests.

use super::*;

pub(super) async fn combat(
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

pub(super) async fn npc_dialog(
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
        // Keep a client-closed page alive until the registry processes its close event.
        let conversation = active.dialogs.conversation();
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
                    conversation
                        .as_ref()
                        .map(std::sync::Arc::downgrade)
                        .unwrap_or_default(),
                    tokio::time::Instant::now(),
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

pub(super) async fn work_object(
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

pub(super) async fn gathering(
    session: &mut Session,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames = gathering::dispatch(active, code, packet)?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

pub(super) async fn fishing(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
        let frames = crate::fishing::dispatch(db, catalog, active, code, packet).await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

pub(super) async fn consumable(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let campfire = crate::handlers::campfires::dispatch(ctx, active, code, packet).await?;
    if let Some(frames) = campfire {
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    let Some(frames) =
        consumables::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?
    else {
        return Ok(Pass);
    };
    session.out.send_all(frames).await?;
    sync_quest_world(session, ctx, true).await?;
    Ok(Handled)
}

pub(super) async fn enchanting(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
    let mut answer =
        enchanting::dispatch(db.clone(), catalog.clone(), active, code, packet).await?;
    if answer.is_none() {
        answer = crate::handlers::looks::fitting::contract(active, code, packet)?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::repair::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::evolution::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer = crate::handlers::dismantling::dispatch(
            db.clone(),
            catalog.clone(),
            active,
            code,
            packet,
        )
        .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::binding::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::options::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::expansion::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::polishing::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::companions::raising::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer = crate::handlers::ep::dispatch(db.clone(), catalog.clone(), active, code, packet)
            .await?;
    }
    if answer.is_none() {
        answer = crate::handlers::cards::fusion::dispatch(
            db.clone(),
            catalog.clone(),
            active,
            code,
            packet,
        )
        .await?;
    }
    if answer.is_none() {
        answer = crate::handlers::gear::dispatch(db.clone(), catalog.clone(), active, code, packet)
            .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::cubes::dispatch(db.clone(), catalog.clone(), active, code, packet)
                .await?;
    }
    if answer.is_none() {
        answer =
            crate::handlers::enchant_scrolls::dispatch(db, catalog, active, code, packet).await?;
    }
    match answer {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

pub(super) async fn mail(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
    match crate::handlers::mail::dispatch(db, catalog, &ctx.players, active, code, packet).await? {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

pub(super) async fn ingame_store(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    match crate::ingame_store::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet)
        .await?
    {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

pub(super) async fn merchant(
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

pub(super) async fn broker(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    // The client asks for the highest item level while it still loads its first map.
    let Some(active) = &mut session.visit else {
        return Ok(Pass);
    };
    if !active.entered() && code != opcode::C_TRADE_BROKER_HIGHEST_ITEM_LEVEL {
        return Ok(Pass);
    }
    let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
    match crate::handlers::broker::dispatch(db, catalog, &ctx.players, active, code, packet).await?
    {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

pub(super) async fn warehouse(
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

pub(super) async fn inventory(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    if code == opcode::C_REQUEST_NONDB_ITEM_INFO
        && !active.tooltips.allows(tokio::time::Instant::now())
    {
        return Ok(Handled);
    }
    let update = inventory::dispatch(
        ctx.db.clone(),
        ctx.catalog.clone(),
        active,
        code,
        std::mem::take(packet),
    )
    .await?;
    let frames = update.apply(active).await?;
    session.out.send_all(frames).await?;
    Ok(Handled)
}

pub(super) async fn journal(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    if matches!(code, opcode::C_REQUEST_CONTRACT | opcode::C_CANCEL_CONTRACT) {
        let Some(frames) = crate::handlers::training::contract(active, code, packet)? else {
            return Ok(Pass);
        };
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    if code == opcode::C_JUMP_QUEST {
        let Some(account) = session.account.clone() else {
            return Ok(Handled);
        };
        let quest = C_JUMP_QUEST::decode(packet)?.QuestId;
        let frames =
            quests::skip::skip_group(ctx.db.clone(), ctx.catalog.clone(), &account, active, quest)
                .await?;
        session.out.send_all(frames).await?;
        return sync_quest_world(session, ctx, false)
            .await
            .map(|()| Handled);
    }
    if code == opcode::C_REQUEST_QUEST_BACKUP_ITEM {
        let request = C_REQUEST_QUEST_BACKUP_ITEM::decode(packet)?;
        let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
        let frames = quests::recovery::requested(db, catalog, active, request).await?;
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    let mut frames =
        journal::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?;
    if code == opcode::C_CANCEL_QUEST {
        frames.extend(dialog::refresh_markers(ctx.db.clone(), ctx.catalog.clone(), active).await?);
    }
    session.out.send_all(frames).await?;
    Ok(Handled)
}

pub(super) async fn services(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let frames =
            services::dispatch(ctx.db.clone(), ctx.catalog.clone(), active, code, packet).await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

pub(super) async fn travel(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
    match crate::handlers::travel::dispatch(db, catalog, active, code, packet).await? {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}
