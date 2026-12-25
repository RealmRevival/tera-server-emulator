// SPDX-License-Identifier: AGPL-3.0-only

//! Request routes. `handlers::Registry` declares which handler groups own each opcode, in
//! order; `run` executes one group and reports whether it answered the request. An opcode with
//! several groups (`C_USE_ITEM`, the contract requests) tries them in declaration order until
//! one returns [`Outcome::Handled`].

mod gameplay;
mod system;
use super::dispatch::{ServerContext, Session, taken_over};
use crate::party::Departure;
use crate::{
    combat, consumables, dialog, enchanting, gathering, gm,
    handlers::Handler,
    inventory, lobby, merchant, persistence,
    quests::{self, journal},
    seat::{Refusal, Seat},
    services, social, territory, work_objects, world,
};
use gameplay::*;
use std::io;
use system::*;
use tera_protocol::{
    opcode,
    packets::*,
    wire::{Cursor, Packet, Record},
};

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
    let flying = session.visit.as_ref().is_some_and(world::Visit::flying);
    if flying && refused_in_flight(handler, code) {
        return Ok(Handled);
    }
    if let Some(active) = entered(&mut session.visit) {
        let player = active.character().Id;
        let refused = crate::handlers::group_duel::refusal(ctx, player, code, packet)?;
        if let Some(frames) = refused {
            session.out.send_all(frames).await?;
            return Ok(Handled);
        }
    }
    match handler {
        Handler::SelectUser => select_user(session, ctx, packet).await,
        Handler::WorldVisit => world_visit(session, ctx, code, packet).await,
        Handler::Combat => combat(session, ctx, code, packet).await,
        Handler::NpcDialog => npc_dialog(session, ctx, code, packet).await,
        Handler::WorkObject => work_object(session, ctx, code, packet).await,
        Handler::Gathering => gathering(session, code, packet).await,
        Handler::Fishing => fishing(session, ctx, code, packet).await,
        Handler::Consumable => consumable(session, ctx, code, packet).await,
        Handler::Enchanting => enchanting(session, ctx, code, packet).await,
        Handler::Mail => mail(session, ctx, code, packet).await,
        Handler::InGameStore => ingame_store(session, ctx, code, packet).await,
        Handler::Merchant => merchant(session, ctx, code, packet).await,
        Handler::Broker => broker(session, ctx, code, packet).await,
        Handler::Warehouse => warehouse(session, ctx, code, packet).await,
        Handler::Inventory => inventory(session, ctx, code, packet).await,
        Handler::Journal => journal(session, ctx, code, packet).await,
        Handler::Services => services(session, ctx, code, packet).await,
        Handler::Travel => travel(session, ctx, code, packet).await,
        Handler::AccountSettings => account_settings(session, ctx, packet).await,
        Handler::UserSettings => user_settings(session, ctx, packet).await,
        Handler::ClientOptions => client_options(session, ctx, code, packet).await,
        Handler::SectionVisit => section_visit(session, ctx, packet).await,
        Handler::Social => social(session, ctx, code, packet).await,
        Handler::Chat => chat(session, ctx, packet).await,
        Handler::Channels => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let db = ctx.db.clone();
            let frames = crate::channels::dispatch(db, &ctx.players, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Interactions => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let frames = crate::handlers::interactions::dispatch(ctx, active, code, packet)?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::NameCards => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Handled);
            };
            if active.name_questions.allows(tokio::time::Instant::now()) {
                let asker = (active.character().Id, &session.out.seen);
                let card = crate::handlers::name_cards::dispatch(ctx, asker, code, packet).await?;
                session.out.send_all(Vec::from_iter(card)).await?;
            }
            Ok(Handled)
        }
        Handler::Cards => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Handled);
            };
            let seen = &session.out.seen;
            let frames = crate::handlers::cards::dispatch(ctx, active, seen, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Trade => trade(session, ctx, code, packet).await,
        Handler::Companions => {
            // The client asks for the list while it still loads its first map.
            let Some(active) = &mut session.visit else {
                return Ok(Pass);
            };
            let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
            let frames = crate::companions::dispatch(db, catalog, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Looks
            if matches!(
                code,
                opcode::C_COMMIT_CHANGE_USER_APPEARANCE | opcode::C_CANCEL_CHANGE_USER_APPEARANCE
            ) =>
        {
            end_makeover(session, ctx, code, packet).await
        }
        Handler::Looks => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Handled);
            };
            let frames = crate::handlers::looks::dispatch(ctx, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Polishing => {
            // The client asks for both lists only once, while it still loads its first map.
            let Some(active) = &mut session.visit else {
                return Ok(Pass);
            };
            let frames = crate::handlers::polishing::state(&ctx.catalog, active, code)?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::EpInfo => {
            let Some(active) = &mut session.visit else {
                return Ok(Pass);
            };
            session
                .out
                .send(crate::handlers::ep::info(&ctx.catalog, active)?)
                .await?;
            Ok(Handled)
        }
        Handler::Vanguard => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let (db, catalog) = (ctx.db.clone(), ctx.catalog.clone());
            let frames =
                crate::handlers::vanguard::dispatch(db, catalog, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Guardian => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let frames = crate::handlers::guardian::dispatch(ctx, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Party => party(session, ctx, code, packet).await,
        Handler::Matching => {
            let Some(active) = entered(&mut session.visit) else {
                return Ok(Pass);
            };
            let frames = crate::handlers::matching::dispatch(ctx, active, code, packet).await?;
            session.out.send_all(frames).await?;
            Ok(Handled)
        }
        Handler::Guild => guild(session, ctx, code, packet).await,
        Handler::System => system(session, ctx, code, packet).await,
        Handler::Lobby => lobby(session, ctx, code, packet).await,
        Handler::Handshake => handshake(session, ctx, code, packet).await,
        Handler::Ignore => Ok(Handled),
    }
}

/// What a player on a Pegasus cannot do. Location reports are late ones from before the client
/// learned of the flight: it moves its own rider.
fn refused_in_flight(handler: Handler, code: u16) -> bool {
    handler == Handler::Combat
        || matches!(
            code,
            opcode::C_PLAYER_LOCATION
                | opcode::C_PLAYER_FLYING_LOCATION
                | opcode::C_NOTIFY_LOCATION_IN_REACTION
                | opcode::C_UPDATE_REACTION_POS
                | opcode::C_USE_ITEM
                | opcode::C_USE_SERVANT_FEED_ITEM
                | opcode::C_EQUIP_SERVANT_ITEM
                | opcode::C_UNEQUIP_SERVANT_ITEM
                | opcode::C_CHANGE_LOOKS_SERVANT
                | opcode::C_MERGE_ITEM
                | opcode::C_COLLECTION_PICKSTART
                | opcode::C_START_CLIMBING
                | opcode::C_BROADCAST_CLIMBING
                | opcode::C_END_CLIMBING
        )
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
    let selected = tokio::time::timeout(STUCK, take_character(ctx, owner, packet)).await;
    let (mut visit, seat) = match selected {
        Ok(selected) => match selected? {
            Selected::Character(visit, seat) => (visit, seat),
            Selected::Strange => return Ok(Handled),
            Selected::Newer => return Err(taken_over()),
            Selected::Busy => return refuse_character(session).await,
        },
        // The client may ask again.
        Err(_) => return refuse_character(session).await,
    };
    session.makeover = None;
    session.out.takeover = Some(seat.takeover());
    visit.seat = Some(seat);
    visit.set_movement_checks(ctx.movement_checks);
    session.last_character_id = Some(visit.character().Id);
    crate::dungeons::before_login(ctx.db.clone(), &mut visit).await?;
    let frames = visit.load();
    session.visit = Some(*visit);
    session.out.send_all(frames?).await?;
    Ok(Handled)
}

/// A slow database is no reason to turn a player away, one that does not answer at all is.
const STUCK: std::time::Duration = std::time::Duration::from_secs(60);

/// What became of a selected character.
enum Selected {
    Character(Box<world::Visit>, Seat),
    /// It does not belong to the account.
    Strange,
    /// Another client has selected it after this one.
    Newer,
    /// Whoever holds it does not give it up.
    Busy,
}

/// Selects a character, once the session that plays it has saved it. Only the account that owns
/// the character may push a session out.
async fn take_character(ctx: &ServerContext, owner: String, packet: &[u8]) -> io::Result<Selected> {
    let id = i32::read(packet, &mut Cursor::at(packet, 4))?;
    let account = owner.clone();
    let owned = persistence::with_database(ctx.db.clone(), move |store| {
        let characters = store.list(&account).map_err(io::Error::other)?;
        // One that waits for its deletion does not play.
        let deleted = store.deletion(id).map_err(io::Error::other)?.is_some();
        Ok(!deleted && characters.iter().any(|character| character.Id == id))
    })
    .await?;
    if !owned {
        return Ok(Selected::Strange);
    }
    let seat = match ctx.seats.take(id).await {
        Ok(seat) => seat,
        Err(Refusal::Newer) => return Ok(Selected::Newer),
        Err(Refusal::Taken) => return Ok(Selected::Busy),
    };
    let visit = world::Visit::select(
        ctx.db.clone(),
        ctx.players.clone(),
        ctx.parties.clone(),
        ctx.fallback_usage.clone(),
        ctx.catalog.clone(),
        owner,
        packet,
    )
    .await?;
    Ok(visit.map_or(Selected::Busy, |visit| {
        Selected::Character(Box::new(visit), seat)
    }))
}

/// Saves the character and takes it out of the world. The session stays.
pub(super) async fn leave_world(session: &mut Session, ctx: &ServerContext) {
    if let Some(visit) = session.visit.take() {
        ctx.npcs.lock().forget_player(visit.character().Id);
        session.out.takeover = None;
        ctx.close_visit(visit, Departure::Meant).await;
    }
}

/// What the player decided about the new appearance; then the character comes back.
async fn end_makeover(
    session: &mut Session,
    ctx: &ServerContext,
    code: u16,
    packet: &[u8],
) -> io::Result<Outcome> {
    let Some(makeover) = session.makeover.take() else {
        return Ok(Handled);
    };
    let character = makeover.character;
    let frames = crate::handlers::looks::makeover::finish(ctx, makeover, code, packet).await?;
    session.out.send_all(frames).await?;
    let back = tera_protocol::frame(opcode::C_SELECT_USER, &character.to_le_bytes())?;
    select_user(session, ctx, &back).await
}

async fn refuse_character(session: &mut Session) -> io::Result<Outcome> {
    let refusal = social::system_message("SMT_LOBBY_CANNOT_CONNECT_ALREADY_LOGIN", &[])?;
    session.out.send_all(refusal).await?;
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
    let before = if code == opcode::C_PLAYER_LOCATION {
        v.previous_location()
    } else {
        Some(v.location())
    };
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
        // A staggered or fallen player goes nowhere by itself; what still arrives was sent
        // before the client knew.
        if code == opcode::C_PLAYER_LOCATION && v.reacting().is_some() {
            return Ok(Handled);
        }
        (code, packet)
    };
    if code == opcode::C_LOAD_TOPO_FIN && !v.entered() {
        quests::returns::on_load(db.clone(), catalog, npcs, v).await?;
    }
    let place = v.location();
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
    // Where the player goes now, on foot or through the air; a report that did not count leads
    // nowhere.
    let destination = match code {
        opcode::C_PLAYER_LOCATION => {
            let report = C_PLAYER_LOCATION::decode(packet)?;
            Some([report.DestX, report.DestY, report.DestZ])
        }
        opcode::C_PLAYER_FLYING_LOCATION if v.location() != place => {
            let report = C_PLAYER_FLYING_LOCATION::decode(packet)?;
            Some([report.DestX, report.DestY, report.DestZ])
        }
        _ => None,
    };
    if let Some(destination) = destination {
        replies.extend(v.mind_riding()?);
        replies.extend(merchant::close_if_outside(v)?);
        replies.extend(crate::handlers::travel::close_if_away(v)?);
        replies.extend(gathering::on_movement(v)?);
        replies.extend(crate::handlers::crafting::on_movement(v)?);
        let (user, location) = (v.game_id(), v.location());
        replies.extend(work_objects::on_movement(v, destination)?);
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
        v.schedule_followers();
        v.update_party_position()?;
        if v.entered() && before != Some(location) {
            replies.extend(crate::item_sections::sync(v)?);
            let changes = territory::apply(db.clone(), catalog.clone(), v, before).await?;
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
        crate::game::terrain::preload(v.location().0);
        // The session holds the abnormalities and cooldowns now; a crash must not bring them
        // back.
        if v.first_entry {
            let id = v.character().Id;
            persistence::with_database(db.clone(), move |store| {
                store
                    .save_abnormalities(id, &[])
                    .and_then(|()| store.save_passivity_cooldowns(id, &[]))
                    .and_then(|()| store.save_skill_cooldowns(id, &[]))
                    .map_err(std::io::Error::other)
            })
            .await?;
            v.rejoin_party()?;
            // Its party may have given up on it.
            replies.extend(v.label_dropout()?);
        }
        replies.extend(v.initial_vitals_packets()?);
        replies.extend(crate::item_sections::reset(v)?);
        territory::apply(db.clone(), catalog.clone(), v, None).await?;
        if v.first_entry {
            crate::handlers::expansion::settle(db.clone(), v).await?;
        }
        replies.extend(inventory::initial(db.clone(), catalog.clone(), v).await?);
        replies.extend(journal::initial(db.clone(), catalog.clone(), v).await?);
        replies.extend(v.switch_notices()?);
        replies.extend(crate::handlers::vanguard::enter(db.clone(), catalog, v).await?);
        replies.extend(crate::handlers::guardian::enter(db.clone(), catalog, v).await?);
        replies.extend(crate::handlers::glyphs::settle(db.clone(), catalog, v).await?);
        replies.extend(crate::handlers::ep::settle(db.clone(), catalog, v).await?);
        // Push the achievement list on every spawn; the GF window
        // shows nothing without it and does not request it on open.
        replies.extend(crate::achievements::record(db.clone(), catalog.clone(), v, &[]).await?);
        replies.push(crate::achievements::list(db.clone(), catalog, v).await?);
        replies
            .extend(crate::achievements::initial_progress(db.clone(), catalog.clone(), v).await?);
        replies.extend(v.load_settings(owner.clone()).await?);
        replies.push(
            social::initial_block_list(db.clone(), ctx.players.clone(), v.character().Id).await?,
        );
        replies.extend(crate::handlers::rewards::enter(db.clone(), v).await?);
        if v.first_entry {
            replies.extend(crate::handlers::rankings::enter(db.clone()).await?);
        }
        replies.push(crate::handlers::mail::counters(db.clone(), v.character().Id).await?);
        if v.first_entry {
            replies.push(gathering::on_login(db.clone(), v).await?);
            replies.extend(crate::handlers::crafting::lists(db.clone(), catalog, v).await?);
            replies.extend(inventory::known_pocket_names(db.clone(), v.character().Id).await?);
        }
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
        let (zone, who) = (v.location().0, v.applicant());
        replies.extend(v.dialogs.spawn_actors(catalog, zone, &rows, who)?);
        replies.extend(dialog::sync_world_npcs_with(catalog, npcs, v, &rows)?);
        quests::report_tasks(npcs, v, &rows);
        quests::renew_monsters(db.clone(), catalog, npcs, v, &rows).await?;
        replies.extend(quests::escort::sync(catalog, v, &rows)?);
        replies.extend(quests::timed::sync(catalog, v, &rows)?);
        replies.extend(crate::companions::enter(db.clone(), catalog, v).await?);
        if v.arrived_by_travel || v.first_entry {
            replies.extend(v.label_deserter().await?);
            replies.extend(crate::dungeons::on_arrival(db.clone(), catalog.clone(), v).await?);
            replies.extend(crate::ace::on_arrival(npcs, v)?);
            replies.extend(crate::dungeons::bonus::on_arrival(db.clone(), v).await?);
        }
        if v.entered() {
            replies.extend(v.show_fittings()?);
            replies.extend(crate::handlers::travel::pegasus::begin_stage(catalog, v)?);
        }
        replies.extend(npcs.lock().geo_spawns(v.world_space()));
        replies.extend(npcs.lock().drops_in(v.world_space())?);
        replies.extend(work_objects::sync(db.clone(), catalog.clone(), v).await?);
        if v.first_entry {
            replies.extend(crate::handlers::emotes::enter(db.clone(), v).await?);
            replies.extend(crate::handlers::guild::login(ctx, v.character().Id).await?);
            let waiting = crate::handlers::broker::sales::waiting(db.clone(), v.character().Id);
            replies.extend(waiting.await?);
            replies.extend(crate::combat::show_cooldowns(catalog, v)?);
            if !catalog.cards.cards.is_empty() {
                replies.push(crate::handlers::cards::enter(catalog, v)?);
            }
        }
    }
    if code == opcode::C_RETURN_TO_LOBBY {
        leave_world(session, ctx).await;
    }
    session.out.send_all(replies).await?;
    Ok(Handled)
}
