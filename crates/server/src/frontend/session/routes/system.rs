// SPDX-License-Identifier: AGPL-3.0-only
//! Session, settings, social, chat, party, system, lobby, and handshake packet routes.

use super::*;

use crate::handlers::client_options::{self, Owner, SettingsTarget};

/// Holds back who saves settings faster than a client does. Nothing is lost: the last save may be
/// the one that counts.
async fn take_turn(session: &mut Session) {
    let wait = session.saves.wait(tokio::time::Instant::now());
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
}

async fn save_settings(
    ctx: &ServerContext,
    target: SettingsTarget,
    data: Vec<u8>,
) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    persistence::with_database(ctx.db.clone(), move |db| {
        db.save_client_settings(target.owner(), &data)
            .map_err(io::Error::other)
    })
    .await
}

pub(super) async fn account_settings(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(owner) = session.account.clone() {
        let request = C_SAVE_CLIENT_ACCOUNT_SETTING::decode(packet)?;
        take_turn(session).await;
        save_settings(ctx, SettingsTarget::Account(owner), request.Data).await?;
    }
    Ok(Handled)
}

pub(super) async fn user_settings(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    take_turn(session).await;
    if let Some(v) = &session.visit {
        v.save_settings(packet).await?;
    } else if let Some(char_id) = session.last_character_id {
        let request = C_SAVE_CLIENT_USER_SETTING::decode(packet)?;
        save_settings(ctx, SettingsTarget::Character(char_id), request.Data).await?;
    }
    Ok(Handled)
}

pub(super) async fn client_options(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(account) = session.account.clone() else {
        return Ok(Handled);
    };
    if client_options::saves(code) {
        take_turn(session).await;
    }
    let playing = session.visit.as_ref().map(|visit| visit.character().Id);
    let owner = Owner {
        account,
        character: playing.or(session.last_character_id),
    };
    let (task, reply) = client_options::read(&owner, code, packet)?;
    if let Some(task) = task {
        let answer = persistence::with_database(ctx.db.clone(), move |db| task.run(db)).await?;
        session.out.send_all(Vec::from_iter(answer)).await?;
    }
    session.out.send_all(Vec::from_iter(reply)).await?;
    Ok(Handled)
}

pub(super) async fn section_visit(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    if let Some(v) = session.visit.as_mut().filter(|v| v.entered()) {
        let reply = v.visit_section(packet).await?;
        // Section visits satisfy visit achievements (template 4209).
        let updates =
            crate::achievements::record(ctx.db.clone(), ctx.catalog.clone(), v, &[]).await?;
        session.out.send(reply).await?;
        for frame in updates {
            session.out.send(frame).await?;
        }
    }
    Ok(Handled)
}

pub(super) async fn social(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    if let Some(active) = entered(&mut session.visit) {
        let now = tokio::time::Instant::now();
        if code == opcode::C_WHISPER && !active.lines.allows(now) {
            let refusal = social::system_message("SMT_CHAT_PENALTY_START", &[])?;
            session.out.send_all(refusal).await?;
            return Ok(Handled);
        }
        if code == opcode::C_REQUEST_MEGAPHONE {
            let request = C_REQUEST_MEGAPHONE::decode(packet)?;
            let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
            let frames = social::megaphone(db, catalog, &ctx.players, active, request).await?;
            session.out.send_all(frames).await?;
            return Ok(Handled);
        }
        if matches!(
            code,
            opcode::C_BOARD_ITEM_LIST | opcode::C_REQUEST_WRITE_BOARD | opcode::C_WRITE_BOARD
        ) {
            let db = ctx.db.clone();
            let frames = crate::handlers::boards::dispatch(db, active, code, packet).await?;
            session.out.send_all(frames).await?;
            return Ok(Handled);
        }
        let tells_friends = match code {
            opcode::C_CHANGE_MY_PROFILE => active.introductions.allows(now),
            opcode::C_CHANGE_MY_STATE => active.states.allows(now),
            _ => false,
        };
        let frames = social::dispatch(
            ctx.db.clone(),
            ctx.players.clone(),
            active,
            code,
            std::mem::take(packet),
            tells_friends,
        )
        .await?;
        session.out.send_all(frames).await?;
    }
    Ok(Handled)
}

pub(super) async fn chat(
    session: &mut Session,
    ctx: &ServerContext,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    let request = C_CHAT::decode(packet)?;
    let plain = social::plain_chat(&request.Message);
    // GM commands use the `/@command` or `@command` console syntax.
    let command = plain.strip_prefix("/@").or_else(|| plain.strip_prefix('@'));
    let frames = if let Some(command) = command {
        let outcome = gm::execute(ctx, active, command).await?;
        let mut frames = outcome.frames;
        if !outcome.message.is_empty() {
            frames.extend(social::system_chat(&outcome.message)?);
        }
        frames
    } else if active.lines.allows(tokio::time::Instant::now()) {
        social::chat(&ctx.players, &ctx.parties, active, request)?
    } else {
        social::system_message("SMT_CHAT_PENALTY_START", &[])?
    };
    session.out.send_all(frames).await?;
    Ok(Handled)
}

pub(super) async fn trade(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Pass);
    };
    let db = ctx.db.clone();
    match crate::handlers::trade::dispatch(db, &ctx.catalog, &ctx.players, active, code, packet)
        .await?
    {
        Some(frames) => {
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        None => Ok(Pass),
    }
}

pub(super) async fn party(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    let now = tokio::time::Instant::now();
    let allowed = match code {
        opcode::C_SHARE_USER_PING => active.pings.allows(now),
        opcode::C_SWAP_PARTY | opcode::C_EXTEND_PARTY | opcode::C_CHANGE_PARTY_MEMBER_AUTHORITY => {
            active.raid_changes.allows(now)
        }
        _ => true,
    };
    if !allowed {
        return Ok(Handled);
    }
    let player = active.character().Id;
    if let Some(frames) = crate::handlers::guild::contract(ctx, player, code, packet).await? {
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    if let Some(frames) = crate::handlers::group_duel::dispatch(ctx, player, code, packet).await? {
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    if let Some(frames) = crate::handlers::duel::dispatch(
        ctx.db.clone(),
        &ctx.players,
        &ctx.parties,
        player,
        code,
        packet,
    )
    .await?
    {
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    let in_match = ctx.players.lock().battlegrounds.is_over(player) == Some(false);
    if in_match {
        match code {
            // "Give up" on the scoreboard. A party is left like any other.
            opcode::C_LEAVE_PARTY => {
                let now = tokio::time::Instant::now();
                ctx.players.lock().give_battleground_up(player, now);
            }
            opcode::C_DISMISS_PARTY | opcode::C_BAN_PARTY_MEMBER | opcode::C_VOTE_DISMISS_PARTY => {
                let refusal = social::system_message("SMT_BF_CANT_BAN_PARTY_MEMBER", &[])?;
                session.out.send_all(refusal).await?;
                return Ok(Handled);
            }
            _ => {}
        }
    }
    let frames = crate::handlers::party::dispatch(
        ctx.db.clone(),
        (&ctx.players, &ctx.parties, &ctx.npcs),
        player,
        code,
        packet,
    )
    .await?;
    session.out.send_all(frames).await?;
    Ok(Handled)
}

pub(super) async fn guild(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(active) = entered(&mut session.visit) else {
        return Ok(Handled);
    };
    if code == opcode::C_START_GUILD_SKILL {
        let frames = crate::handlers::guild::skills::start(ctx, active, packet).await?;
        session.out.send_all(frames).await?;
        return Ok(Handled);
    }
    let player = active.character().Id;
    let refusal =
        crate::handlers::guild::busy(active).filter(|_| code == opcode::C_REQUEST_LEARN_GUILD_PERK);
    let frames = match refusal {
        Some(refusal) => social::system_message(refusal, &[])?,
        None => crate::handlers::guild::dispatch(ctx, player, code, packet).await?,
    };
    session.out.send_all(frames).await?;
    Ok(Handled)
}

pub(super) async fn system(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let frames = match code {
        opcode::C_EXIT => {
            if let Some(visit) = session.visit.take() {
                session.out.takeover = None;
                ctx.close_visit(visit, Departure::Meant).await;
            }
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

pub(super) async fn lobby(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &mut Vec<u8>,
) -> io::Result<Outcome> {
    if session.visit.is_some() {
        return Ok(Handled);
    }
    if let Some(owner) = session.account.clone()
        && matches!(code, opcode::C_DELETE_USER | opcode::C_CANCEL_DELETE_USER)
        && let Some(id) = packet.get(4..8)
    {
        let id = i32::from_le_bytes([id[0], id[1], id[2], id[3]]);
        let refusal = persistence::with_database(ctx.db.clone(), move |db| {
            lobby::refusal(db, &owner, code, id)
        });
        if let Some(refusal) = refusal.await? {
            let told = social::system_message(refusal, &[])?;
            session.out.send_all(told).await?;
        }
    }
    if let Some(owner) = session.account.clone()
        && let Some(reply) = lobby::dispatch(
            ctx.db.clone(),
            (ctx.players.clone(), ctx.parties.clone()),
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

pub(super) async fn handshake(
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
            let time = S_SERVER_TIME {
                Time: ctx.clock.now(),
            };
            vec![time.encode()?]
        }
        _ => return Ok(Handled),
    };
    session.out.send_all(replies).await?;
    Ok(Handled)
}
