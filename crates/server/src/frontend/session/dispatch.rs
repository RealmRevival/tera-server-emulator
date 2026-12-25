// SPDX-License-Identifier: AGPL-3.0-only
use super::{
    routes::{self, Outcome},
    transport::{accept_keys, read_frame_into, send_frame, send_work_frames},
};
use crate::party::Departure;
use crate::{
    combat, consumables, dialog, gathering, gm, handlers, handlers::name_cards::SeenPlayers,
    inventory::crystals, npcs, online, party, persistence, quests, seat, social,
    state::allowance::Allowance, work_objects, world,
};
use std::{io, sync::Arc, time::Duration};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{
    OpcodeMap, field_u16, opcode,
    packets::{C_REQUEST_CONTRACT, S_PARTY_MEMBER_LIST, S_REPLY_REQUEST_CONTRACT},
    wire::Packet,
};
use tokio::{
    net::{TcpStream, tcp::OwnedWriteHalf},
    time::Instant,
};
async fn wait_until(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    } else {
        std::future::pending::<()>().await;
    }
}
#[derive(Clone)]
pub(crate) struct ServerContext {
    pub(crate) name: Arc<str>,
    pub(crate) db: persistence::Database,
    pub(crate) clock: tera_database::Clock,
    pub(crate) players: online::Players,
    pub(crate) parties: party::Parties,
    pub(crate) seats: seat::Seats,
    pub(crate) npcs: npcs::WorldNpcs,
    pub(crate) opcodes: Arc<OpcodeMap>,
    pub(crate) catalog: Arc<RuntimeCatalog>,
    pub(crate) fallback_usage: Arc<crate::fallbacks::Usage>,
    pub(crate) trace_work_travel: bool,
    pub(crate) movement_checks: bool,
    /// See [`crate::ServerConfig::small_parties`].
    pub(crate) small_parties: bool,
    /// See [`crate::ServerConfig::guild_emblems`].
    pub(crate) guild_emblems: bool,
    pub(crate) timing: Option<Arc<crate::timing::Trace>>,
    pub(crate) login_deadline: Duration,
}

impl ServerContext {
    /// Ends a character's visit; party drops on their way to it go back on the ground.
    pub(super) async fn close_visit(&self, visit: world::Visit, departure: Departure) {
        let drops = visit.close(departure).await;
        if !drops.is_empty() {
            let mut npcs = self.npcs.lock();
            for drop in drops {
                npcs.restore_drop(drop);
            }
        }
    }
}

/// Encrypted, opcode-mapped write half of a client connection.
pub(super) struct Outbound {
    writer: OwnedWriteHalf,
    cipher: tera_crypto::Pike,
    opcodes: Arc<OpcodeMap>,
    connection: u32,
    /// Set while the session plays a character.
    pub(super) takeover: Option<seat::Takeover>,
    /// The characters this client has been told about.
    pub(super) seen: SeenPlayers,
}

/// Waits until another session takes over the character of this one.
async fn pushed(takeover: &mut Option<seat::Takeover>) {
    match takeover {
        Some(takeover) => takeover.pushed().await,
        None => std::future::pending().await,
    }
}

/// Ends a session whose character another one plays now.
pub(super) fn taken_over() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "the character was selected in another session",
    )
}

impl Outbound {
    /// A client that is gone without a word takes no more frames at some point. The session must
    /// not wait for it when the player is back in another one.
    pub(super) async fn send(&mut self, frame: Vec<u8>) -> io::Result<()> {
        self.seen.note(&frame);
        tokio::select! {
            biased;
            sent = send_frame(
                &mut self.writer,
                &mut self.cipher,
                &self.opcodes,
                self.connection,
                frame,
            ) => sent,
            () = pushed(&mut self.takeover) => Err(taken_over()),
        }
    }

    /// Tells the client why its session ends, unless it is gone.
    async fn farewell(&mut self) {
        self.takeover = None;
        let text = social::system_message("SMT_LOBBY_CANNOT_CONNECT_ALREADY_LOGIN", &[]);
        for frame in text.into_iter().flatten() {
            let _ = tokio::time::timeout(Duration::from_secs(1), self.send(frame)).await;
        }
    }

    /// [`Self::send`] for the frames of work objects, whose journeys can be traced.
    async fn send_work(
        &mut self,
        frames: Vec<Vec<u8>>,
        trace_travel: bool,
        player: u64,
    ) -> io::Result<()> {
        tokio::select! {
            biased;
            sent = send_work_frames(
                &mut self.writer,
                &mut self.cipher,
                &self.opcodes,
                self.connection,
                frames,
                trace_travel,
                player,
            ) => sent,
            () = pushed(&mut self.takeover) => Err(taken_over()),
        }
    }

    pub(super) async fn send_all(&mut self, frames: Vec<Vec<u8>>) -> io::Result<()> {
        for frame in frames {
            self.send(frame).await?;
        }
        Ok(())
    }
}

/// Per-connection state shared by every request route.
pub(super) struct Session {
    pub(super) account: Option<String>,
    pub(super) visit: Option<world::Visit>,
    pub(super) last_character_id: Option<i32>,
    /// The character that is out of the world for a new appearance.
    pub(super) makeover: Option<crate::handlers::looks::makeover::Makeover>,
    /// The server banner was shown on the first world entry.
    pub(super) greeted: bool,
    /// How many settings the client may still save now.
    pub(super) saves: Allowance,
    pub(super) out: Outbound,
    npcs: npcs::WorldNpcs,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(visit) = &self.visit {
            self.npcs.lock().forget_player(visit.character().Id);
        }
    }
}

/// What a timer or work event changed, and so which quest-dependent views to resend.
#[derive(Clone, Copy)]
enum Change {
    /// NPC visibility may differ: resend nearby world NPCs.
    Npcs,
    /// Quest progress may differ: resend markers and quest collections as well.
    Quests,
}

/// Brings an entered player's view back in line after a world change, then mirrors the
/// visible NPCs to the simulation. Every timer branch goes through here so none skips a step.
async fn after_world_change(
    ctx: &ServerContext,
    out: &mut Outbound,
    active: &mut world::Visit,
    change: Change,
) -> io::Result<()> {
    if !active.entered() {
        return Ok(());
    }
    let frames = match change {
        Change::Npcs => {
            dialog::sync_world_npcs(
                ctx.db.clone(),
                ctx.catalog.clone(),
                ctx.npcs.clone(),
                active,
            )
            .await?
        }
        Change::Quests => {
            quests::sync_world(ctx.db.clone(), &ctx.catalog, &ctx.npcs, active, true).await?
        }
    };
    out.send_all(frames).await?;
    active.sync_online_visible_npcs();
    Ok(())
}

static NEXT_CONNECTION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

pub(crate) async fn serve(mut stream: TcpStream, ctx: ServerContext) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let crypto = tokio::time::timeout(Duration::from_secs(10), accept_keys(&mut stream)).await??;
    let tera_crypto::Session {
        outbound,
        mut inbound,
    } = crypto;
    let (mut reader, writer) = stream.into_split();
    let mut session = Session {
        account: None,
        visit: None,
        last_character_id: None,
        makeover: None,
        greeted: false,
        saves: Allowance::new(20.0, 2.0),
        npcs: ctx.npcs.clone(),
        out: Outbound {
            writer,
            cipher: outbound,
            opcodes: ctx.opcodes.clone(),
            connection: NEXT_CONNECTION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            takeover: None,
            seen: SeenPlayers::default(),
        },
    };
    let login_by = Instant::now() + ctx.login_deadline;
    let mut packet = Vec::with_capacity(4096);
    // The loop ends with the connection (an error); the visit is then saved off the workers.
    let result: io::Result<()> = async {
    loop {
        // The simulation can target this player from newly visible NPCs after
        // the previous dispatch writes the spawn frames to this connection.
        if let Some(active) = &session.visit {
            active.sync_online_visible_npcs();
            active.sync_engaged();
        }
        // Keep the frame read alive while sending peer messages. Dropping a partial
        // read here would misalign both TCP framing and the inbound cipher.
        {
            let frame = read_frame_into(&mut reader, &mut inbound, &mut packet);
            tokio::pin!(frame);
            if let Some(active) = &mut session.visit {
                let mut takeover = session.out.takeover.clone();
                let leaves = loop {
                    // Every way to die, by a request, a timer or a monster, comes past here.
                    settle_death(&ctx, &mut session.out, active).await?;
                    // So does every way into a fight.
                    let frames = crate::dungeons::settle(&ctx.db, &ctx.catalog, active).await?;
                    session.out.send_all(frames).await?;
                    let frames = crate::dungeons::settle_party_leave(ctx.db.clone(), active).await?;
                    session.out.send_all(frames).await?;
                    // So does every new level and every change of gear.
                    if active.entered() && active.quest.conditions_changed {
                        let frames = crate::quests::starts::settle(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                        let changed = !frames.is_empty();
                        session.out.send_all(frames).await?;
                        if changed {
                            after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                        }
                    }

                    if active.entered() && crate::handlers::ep::begins(&ctx.catalog, active) {
                        let frames = crate::handlers::ep::settle(ctx.db.clone(), &ctx.catalog, active).await?;
                        session.out.send_all(frames).await?;
                    }

                    // And every change of the guild's level and skills.
                    if active.entered() && active.guild_news() {
                        // The list of skills was queued before.
                        send_queued(&mut session.out, active).await?;
                        let frames = crate::handlers::guild::settle(&ctx, active).await?;
                        session.out.send_all(frames).await?;
                    }

                    // Or past what ends fishing.
                    session.out.send_all(crate::fishing::settle(active)?).await?;
                    if active.entered() {
                        let news = crate::handlers::noctenium::settle(ctx.db.clone(), active).await?;
                        session.out.send_all(news).await?;
                    }
                    let abnormality_deadline = active.abnormality_deadline();
                    let revival_deadline = active.revival_deadline();
                    let retry_deadline = active.retry_again;
                    let flight_deadline = active.flight_deadline();
                    let energy_deadline = active.energy_deadline();
                    let jump_deadline = active.jump_deadline();
                    let rest_deadline = active.rest_deadline();
                    let quest_deadline = crate::quests::escort::next_check(active)
                        .into_iter()
                        .chain(crate::quests::timed::next_check(active))
                        .min()
                        .filter(|_| active.entered());
                    let regeneration_deadline = active.regeneration_deadline();
                    tokio::select! {
                        packet = &mut frame => {
                            packet?;
                            break false;
                        }
                        () = pushed(&mut takeover) => {
                            session.out.farewell().await;
                            return Err(taken_over());
                        }
                        Some(message) = active.inbox.recv() => {
                            note_mail(active, &message);
                            session.out.send(message).await?;
                            flush_achievements(&ctx, &mut session.out, active).await?;
                        }
                        Some(event) = active.work_inbox.recv(), if active.entered() => {
                            settle_death(&ctx, &mut session.out, active).await?;
                            let frames = match event {
                                online::WorkEvent::RefreshNpcs => {
                                    after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                                    Vec::new()
                                }
                                hit @ (online::WorkEvent::PveDamaged
                                | online::WorkEvent::BlockedHit
                                | online::WorkEvent::ShieldBroken
                                | online::WorkEvent::GreatShieldBroken
                                | online::WorkEvent::Rescued { .. }
                                | online::WorkEvent::BarrierBroken
                                | online::WorkEvent::WoreOff
                                | online::WorkEvent::Struck(_)
                                | online::WorkEvent::Unseated
                                | online::WorkEvent::Dragged(_)
                                | online::WorkEvent::Reacted) => {
                                    // The hit frames were queued before this event: send them
                                    // first so what the hit causes follows it.
                                    send_queued(&mut session.out, active).await?;
                                    match hit {
                                        online::WorkEvent::GreatShieldBroken => {
                                            active.great_shield_broken()?
                                        }
                                        online::WorkEvent::Rescued { passivity, abnormality } => {
                                            active.rescued(passivity, abnormality)?
                                        }
                                        online::WorkEvent::ShieldBroken => active.shield_broken()?,
                                        online::WorkEvent::BarrierBroken => active.barrier_broken()?,
                                        online::WorkEvent::WoreOff => active.wear_off()?,
                                        online::WorkEvent::Struck(categories) => active
                                            .cancel_abnormalities_by_skill(
                                                tera_assets::CancelCondition::Struck,
                                                &categories,
                                            )?,
                                        online::WorkEvent::Reacted => combat::reacted(active)?,
                                        online::WorkEvent::Unseated => active.set_mount(0, 0)?,
                                        online::WorkEvent::Dragged(place) => {
                                            active.dragged(place);
                                            Vec::new()
                                        }
                                        online::WorkEvent::BlockedHit => {
                                            combat::settle_block(&ctx.catalog, active)?
                                        }
                                        _ => combat::update_stance(&ctx.npcs, active)?,
                                    }
                                }
                                online::WorkEvent::Abnormality { origin, radius, id, duration_ms, strength, links, from }
                                    if active.vitals().hp > 0
                                        && npcs::dist_sq_2d(active.published_place(), origin) <= radius * radius =>
                                {
                                    // Its hit comes first here too.
                                    send_queued(&mut session.out, active).await?;
                                    let potency = world::Potency { strength, ..Default::default() };
                                    let frames = active.receive_abnormality(id, duration_ms, potency, links)?;
                                    session.out.send_all(frames).await?;
                                    let credited = crate::quests::abnormality_from(ctx.db.clone(), ctx.catalog.clone(), active, from, id).await?;
                                    if !credited.is_empty() {
                                        session.out.send_all(credited).await?;
                                        after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                                    }
                                    Vec::new()
                                }
                                online::WorkEvent::Support { space, id, duration_ms, links, potency }
                                    if active.vitals().hp > 0 && !active.flying() && active.world_space() == space =>
                                {
                                    active.receive_support(id, duration_ms, links, potency)?
                                }
                                online::WorkEvent::Aura { space, holder, effect, lasts, links }
                                    if active.vitals().hp > 0 && active.world_space() == space =>
                                {
                                    active.receive_aura(holder, effect, Some(lasts), links)?
                                }
                                online::WorkEvent::Campfire { space, fire }
                                    if active.world_space() == space =>
                                {
                                    active.near_campfire(fire)?
                                }
                                online::WorkEvent::SuffersForAnother(damage) => {
                                    active.suffer_for_another(damage)?
                                }
                                online::WorkEvent::AuraGone { holder, effect } => {
                                    active.aura_gone(holder, effect)?
                                }
                                online::WorkEvent::Cleanse { space, cleanse }
                                    if active.vitals().hp > 0 && active.world_space() == space =>
                                {
                                    combat::cleanse(active, cleanse)?
                                }
                                online::WorkEvent::TerritoryAbnormality { id, duration_ms }
                                    if active.vitals().hp > 0 =>
                                {
                                    active.enter_abnormal_territory(id, duration_ms)?
                                }
                                online::WorkEvent::Teleport { zone, xyz, heading } => {
                                    let zone = zone.unwrap_or(active.location().0);
                                    crate::teleports::travel(ctx.db.clone(), active, zone, xyz, heading).await?
                                }
                                online::WorkEvent::DungeonLost(zone) => {
                                    if active.location().0 == zone && active.vitals().hp > 0 {
                                        crate::dungeons::leave(ctx.db.clone(), active).await?
                                    } else {
                                        Vec::new()
                                    }
                                }
                                online::WorkEvent::GuildEffect(abnormality) => {
                                    crate::handlers::guild::skills::receive(&ctx.catalog, active, abnormality)?
                                }
                                online::WorkEvent::GuildSummons { from, zone, xyz, heading } => {
                                    crate::teleports::offer_from_guild(active, &from, zone, xyz, heading)?
                                }
                                online::WorkEvent::TeleportOffer { from, zone, xyz, heading, timeout } => {
                                    crate::teleports::offer_from_event(active, &from, (zone, xyz, heading), timeout)?
                                }
                                online::WorkEvent::Inspect { viewer, zoom } => {
                                    crate::handlers::paperdoll::show(&ctx, active, viewer, zoom).await?;
                                    Vec::new()
                                }
                                online::WorkEvent::InventoryChanged => {
                                    // The trade's result was queued first.
                                    send_queued(&mut session.out, active).await?;
                                    crate::inventory::initial(ctx.db.clone(), ctx.catalog.clone(), active).await?
                                }
                                online::WorkEvent::DuelEnded => active.clear_runemarks()?,
                                online::WorkEvent::Battleground(call) => {
                                    // What the match told everybody comes first.
                                    send_queued(&mut session.out, active).await?;
                                    crate::handlers::matching::battlegrounds::answer(&ctx, active, call).await?
                                }
                                online::WorkEvent::Answers { triggers, perfect, strike_back, from, gifts } => {
                                    // The frames of the hit were queued first here too.
                                    send_queued(&mut session.out, active).await?;
                                    if let Some(back) = strike_back {
                                        combat::strike_back(&ctx.catalog, active, back);
                                    }
                                    let marks: Vec<u32> = triggers.iter().map(|it| it.abnormality).collect();
                                    let frames = active.answer_blow(triggers, perfect, &gifts)?;
                                    session.out.send_all(frames).await?;
                                    for mark in marks {
                                        if !active.held_abnormalities().contains(&mark) {
                                            continue;
                                        }
                                        let credited = crate::quests::abnormality_from(ctx.db.clone(), ctx.catalog.clone(), active, from, mark).await?;
                                        if !credited.is_empty() {
                                            session.out.send_all(credited).await?;
                                            after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                                        }
                                    }
                                    Vec::new()
                                }
                                online::WorkEvent::EndAbnormality(id) => {
                                    active.end_abnormalities(|carried| carried == id)?
                                }
                                online::WorkEvent::TakeOff(removal) => active.apply_removal(*removal)?,
                                online::WorkEvent::NpcKilled(kill) => {
                                    let taker = active.taker(&kill);
                                    crate::combat::loot::on_monster_killed(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        ctx.npcs.clone(),
                                        active,
                                        taker,
                                        *kill,
                                    )
                                    .await?
                                }
                                online::WorkEvent::PartyNpcKilled { npc_id, template, share } => {
                                    crate::combat::loot::on_party_monster_killed(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        ctx.npcs.clone(),
                                        active,
                                        npc_id,
                                        &template,
                                        share,
                                    )
                                    .await?
                                }
                                online::WorkEvent::PolishingExp(exp) => {
                                    crate::handlers::polishing::found(
                                        ctx.db.clone(),
                                        &ctx.catalog,
                                        active,
                                        exp,
                                    )
                                    .await?
                                }
                                online::WorkEvent::GuardianPoints { mission, points } => {
                                    crate::handlers::guardian::earned(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        active,
                                        (mission, points),
                                    )
                                    .await?
                                }
                                online::WorkEvent::MissionClear { reward, points } => {
                                    crate::handlers::guardian::cleared(
                                        &ctx,
                                        active,
                                        (reward, points),
                                    )
                                    .await?
                                }
                                online::WorkEvent::QuestTask { quest, task } => {
                                    let frames = crate::quests::credit_objectives(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        active,
                                        move |quest_id, journal_task| {
                                            if quest_id == quest && journal_task.id == task {
                                                journal_task.dungeon_event_credits()
                                            } else {
                                                Vec::new()
                                            }
                                        },
                                    )
                                    .await?;
                                    session.out.send_all(frames).await?;
                                    after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                                    Vec::new()
                                }
                                online::WorkEvent::RefreshInventory => {
                                    crate::inventory::initial(ctx.db.clone(), ctx.catalog.clone(), active).await?
                                }
                                online::WorkEvent::GoldShare(amount) => {
                                    crate::combat::loot::take_gold(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        active,
                                        amount,
                                    )
                                    .await?
                                }
                                online::WorkEvent::Loot(drop) => {
                                    crate::combat::loot::take_drop(
                                        ctx.db.clone(),
                                        ctx.catalog.clone(),
                                        ctx.npcs.clone(),
                                        active,
                                        *drop,
                                    )
                                    .await?
                                }
                                online::WorkEvent::Gm { line, reply } => {
                                    let outcome = gm::execute(&ctx, active, &line).await?;
                                    let mut frames = outcome.frames;
                                    if !outcome.message.is_empty() {
                                        frames.extend(social::system_chat(&format!("[GM] {}", outcome.message))?);
                                    }
                                    let _ = reply.send(online::GmReply { ok: outcome.ok, message: outcome.message });
                                    frames
                                }
                                // A death only wakes the loop; it was settled above.
                                _ => Vec::new(),
                            };
                            session.out.send_all(frames).await?;
                            // A reaction whose event found the mailbox full comes after the rest.
                            if active.missed_reaction() {
                                send_queued(&mut session.out, active).await?;
                                session.out.send_all(combat::reacted(active)?).await?;
                            }
                            flush_achievements(&ctx, &mut session.out, active).await?;
                            active.sync_online_visible_npcs();
                        }
                        _ = wait_until(active.gathering.deadline()) => {
                            let frames = gathering::tick(ctx.db.clone(), ctx.catalog.clone(), &ctx.npcs, active).await?;
                            session.out.send_all(frames).await?;
                            after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                        }
                        _ = wait_until(active.gathering.look_at()) => {
                            let frames = gathering::look(active)?;
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(active.production.deadline()), if active.entered() => {
                            let frames = gathering::count_points(ctx.db.clone(), active).await?;
                            session.out.send_all(frames).await?;
                        }

                        _ = wait_until(active.fishing.deadline()) => {
                            let frames = crate::fishing::tick(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                            flush_achievements(&ctx, &mut session.out, active).await?;
                        }
                        _ = wait_until(active.contracts.pending_recipe.as_ref().map(|recipe| recipe.deadline())) => {
                            let frames = consumables::finish_recipe(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                            after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                        }
                        _ = wait_until(active.contracts.crafting.map(|work| work.ready_at())) => {
                            let frames = handlers::crafting::finish(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(active.contracts.cube.as_ref().and_then(|cube| cube.ready_at())) => {
                            let frames = handlers::cubes::finish(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                            after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                        }
                        _ = wait_until(active.contracts.makeover.map(|waiting| waiting.at)) => {
                            let begun = handlers::looks::makeover::begin(&ctx, active).await?;
                            let (makeover, frames) = begun;
                            session.out.send_all(frames).await?;
                            if makeover.is_some() {
                                session.makeover = makeover;
                                break true;
                            }
                        }
                        _ = wait_until(active.work_objects.deadline()) => {
                            let replies = work_objects::tick(ctx.db.clone(), ctx.catalog.clone(), &ctx.npcs, active).await?;
                            session.out.send_work(replies, ctx.trace_work_travel, active.game_id()).await?;
                            after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                        }
                        _ = wait_until(active.combat.deadline()) => {
                            let _combat = emu_telemetry::scope!("session.combat_tick");
                            if active.missed_reaction() {
                                send_queued(&mut session.out, active).await?;
                            }
                            let frames = combat::tick(ctx.db.clone(), ctx.catalog.clone(), ctx.npcs.clone(), active, ctx.timing.as_deref()).await?;
                            session.out.send_all(frames).await?;
                            flush_achievements(&ctx, &mut session.out, active).await?;
                            active.sync_online_visible_npcs();
                        }
                        _ = wait_until(active.encounter_deadline), if active.entered() => {
                            after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                        }
                        _ = wait_until(abnormality_deadline) => {
                            session.out.send_all(active.expire_abnormalities()?).await?;
                        }
                        _ = wait_until(regeneration_deadline) => {
                            session.out.send_all(active.regenerate()?).await?;
                        }
                        _ = wait_until(quest_deadline) => {
                            let mut frames = crate::quests::escort::tick(ctx.db.clone(), ctx.catalog.clone(), &ctx.npcs, active).await?;
                            frames.extend(crate::quests::timed::tick(ctx.db.clone(), ctx.catalog.clone(), active).await?);
                            let changed = !frames.is_empty();
                            session.out.send_all(frames).await?;
                            if changed {
                                after_world_change(&ctx, &mut session.out, active, Change::Quests).await?;
                            }
                        }
                        _ = wait_until(revival_deadline), if active.entered() => {
                            let frames = combat::return_and_revive(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                            flush_achievements(&ctx, &mut session.out, active).await?;
                        }
                        _ = wait_until(retry_deadline), if active.entered() => {
                            let frames = crate::retry::offer(&ctx.db, &ctx.npcs, active).await?;
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(flight_deadline), if active.entered() => {
                            let progress = crate::handlers::travel::pegasus::tick(&ctx.catalog, active)?;
                            session.out.send_all(progress.frames).await?;
                            if progress.landed {
                                after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                            }
                        }
                        _ = wait_until(rest_deadline), if active.entered() => {
                            session.out.send_all(active.leave_campfire()?).await?;
                        }
                        _ = wait_until(jump_deadline), if active.entered() => {
                            session.out.send_all(active.end_jump()?).await?;
                            after_world_change(&ctx, &mut session.out, active, Change::Npcs).await?;
                        }
                        _ = wait_until(energy_deadline), if active.entered() => {
                            session.out.send_all(active.beat_wings()?).await?;
                        }
                        _ = wait_until(active.follower_tick) => {
                            session.out.send_all(active.move_followers()?).await?;
                        }
                        _ = wait_until(active.outing.deadline()) => {
                            let frames = crate::companions::tick(ctx.db.clone(), ctx.catalog.clone(), ctx.npcs.clone(), active).await?;
                            session.out.send_all(frames).await?;
                            flush_achievements(&ctx, &mut session.out, active).await?;
                        }
                        _ = wait_until(Some(active.lifetimes.deadline())), if active.entered() => {
                            let frames = crate::inventory::lifetimes::tick(ctx.db.clone(), ctx.catalog.clone(), active).await?;
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(active.purse.deadline()), if active.entered() => {
                            let frames = crate::handlers::coins::grow(ctx.db.clone(), active).await?;
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(Some(active.requests.deadline())), if active.entered() => {
                            let mut frames = crate::handlers::vanguard::refresh(ctx.db.clone(), &ctx.catalog, active).await?;
                            frames.extend(crate::handlers::rewards::tick(active)?);
                            session.out.send_all(frames).await?;
                        }
                        _ = wait_until(active.dungeon_bonus.deadline()), if active.entered() => {
                            session.out.send_all(crate::dungeons::bonus::renew(active)?).await?;
                        }
                        _ = wait_until(active.fall_recall_at) => {
                            session.out.send_all(active.reserved_fall_recall()?).await?;
                        }
                    }
                };
                if leaves {
                    routes::leave_world(&mut session, &ctx).await;
                    // The request that was being read is still on its way.
                    frame.await?;
                }
            } else if session.account.is_none() {
                // Nobody may hold a connection without saying who it is.
                tokio::time::timeout_at(login_by, frame).await.map_err(|_| {
                    let reason = "the client did not log in";
                    io::Error::new(io::ErrorKind::ConnectionAborted, reason)
                })??
            } else {
                frame.await?
            }
        }
        // The player may have died since the loop looked last, and the request may be the revival.
        if let Some(active) = &mut session.visit {
            settle_death(&ctx, &mut session.out, active).await?;
        }
        let Some(code) = ctx.opcodes.incoming(field_u16(&packet, 2)?) else {
            continue;
        };
        packet[2..4].copy_from_slice(&code.to_le_bytes());
        crate::packet_trace::record(session.out.connection, false, &packet);
        let _request = emu_telemetry::scope!("session.request");
        // The client holds back every later contract request until this reply arrives, so each
        // one is answered here whatever its type and outcome.
        let mut contract = None;
        if code == opcode::C_REQUEST_CONTRACT
            && session.visit.as_ref().is_some_and(world::Visit::entered)
            && let Ok(request) = C_REQUEST_CONTRACT::decode(&packet)
        {
            contract = Some(request.Type);
            let reply = S_REPLY_REQUEST_CONTRACT { Type: request.Type };
            session.out.send_all(vec![reply.encode()?]).await?;
        }
        let mut routed = false;
        for handler in handlers::Registry::routes(code) {
            routed = true;
            let _route = emu_telemetry::span(handler.scope());
            if routes::run(handler, &mut session, &ctx, code, &mut packet).await?
                == Outcome::Handled
            {
                break;
            }
        }
        if (!routed || contract.is_some())
            && let Some(active) = session.visit.as_mut().filter(|v| v.entered())
        {
            let now = tokio::time::Instant::now();
            let frames = active.notices.answer(code, contract, now)?;
            session.out.send_all(frames).await?;
        }
        if let Some(active) = session.visit.as_mut() {
            // A new friend can complete a friend-count achievement.
            if matches!(code, opcode::C_ADD_FRIEND | opcode::C_ACCEPT_FRIEND) {
                active
                    .achievement_events
                    .push(crate::achievements::Event::Check);
            }
            flush_achievements(&ctx, &mut session.out, active).await?;
        }
    }
    }
    .await;
    if let Some(visit) = session.visit.take() {
        ctx.npcs.lock().forget_player(visit.character().Id);
        ctx.close_visit(visit, Departure::Lost).await;
    }
    result
}

/// Sends the peer messages already waiting, so what follows cannot overtake them.
async fn send_queued(out: &mut Outbound, active: &mut world::Visit) -> io::Result<()> {
    while let Ok(message) = active.inbox.try_recv() {
        note_mail(active, &message);
        out.send(message).await?;
    }
    Ok(())
}

/// Counts the achievement events queued while handling a request or timer.
async fn flush_achievements(
    ctx: &ServerContext,
    out: &mut Outbound,
    active: &mut world::Visit,
) -> io::Result<()> {
    if active.achievement_events.is_empty() || !active.entered() {
        return Ok(());
    }
    let events = std::mem::take(&mut active.achievement_events);
    let frames =
        crate::achievements::record(ctx.db.clone(), ctx.catalog.clone(), active, &events).await?;
    out.send_all(frames).await
}

/// Does what follows from a death the session has not seen yet: abnormalities end, windows that
/// work on items close, and a crystal may break. Nothing revives a player before this ran.
async fn settle_death(
    ctx: &ServerContext,
    out: &mut Outbound,
    active: &mut world::Visit,
) -> io::Result<()> {
    out.send_all(gathering::settle(active)?).await?;
    if !active.death_pending() {
        return Ok(());
    }
    // The killing hit is still in the mailbox.
    send_queued(out, active).await?;
    let mut frames = vec![active.tell_death()?];
    frames.extend(active.end_abnormalities_on_death()?);
    frames.extend(handlers::enchanting::end_on_death(active)?);
    frames.extend(handlers::crafting::cancel(active)?);
    frames.extend(handlers::dismantling::end_on_death(active)?);
    frames.extend(crystals::settle_death(ctx.db.clone(), ctx.catalog.clone(), active).await?);
    handlers::guild::wars::settle_death(ctx, active.character().Id).await?;
    // On top of the window that is open by now.
    frames.extend(crate::retry::offer(&ctx.db, &ctx.npcs, active).await?);
    out.send_all(frames).await?;
    active.keep_promise()
}

/// Party rosters reach the members through their mailboxes. The first roster after being
/// alone counts as making a party for its leader and joining one for the others. A friend list
/// from there tells that another player accepted a request, which can complete an achievement.
fn note_mail(active: &mut world::Visit, message: &[u8]) {
    if field_u16(message, 2).ok() == Some(opcode::S_FRIEND_LIST) {
        active
            .achievement_events
            .push(crate::achievements::Event::Check);
        return;
    }
    if field_u16(message, 2).ok() != Some(opcode::S_PARTY_MEMBER_LIST) {
        if matches!(
            field_u16(message, 2),
            Ok(opcode::S_LEAVE_PARTY | opcode::S_BAN_PARTY)
        ) {
            active.party_size = 0;
            active.left_party = true;
        }
        return;
    }
    let Ok(roster) = S_PARTY_MEMBER_LIST::decode(message) else {
        return;
    };
    let size = roster.Members.len();
    if active.party_size < 2 && size > 1 {
        let event = if roster.LeaderPlayerId == active.character().Id as u32 {
            crate::achievements::Event::PartyMade
        } else {
            crate::achievements::Event::PartyJoined
        };
        active.achievement_events.push(event);
    }
    active.party_size = size;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_session_stuck_on_a_dead_line_gives_its_character_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        // This client never reads, so the line is full at some point.
        let _client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (_reader, writer) = stream.into_split();
        let seats = seat::Seats::default();
        let seat = seats.take(1).await.unwrap();
        let mut out = Outbound {
            writer,
            cipher: tera_crypto::Pike::new(&[7; 128]),
            opcodes: Arc::new(OpcodeMap::load(None).unwrap()),
            connection: 0,
            takeover: Some(seat.takeover()),
            seen: SeenPlayers::default(),
        };
        let old = async {
            let _seat = seat;
            loop {
                let frame = tera_protocol::frame(opcode::S_CHAT, &[0; 60_000]).unwrap();
                if let Err(error) = out.send(frame).await {
                    return error.kind();
                }
            }
        };
        let (ended, new) = tokio::join!(old, seats.take(1));
        assert_eq!(ended, io::ErrorKind::ConnectionAborted);
        assert!(new.is_ok());
    }
}
