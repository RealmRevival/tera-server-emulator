// SPDX-License-Identifier: AGPL-3.0-only
//! Loot pickup, kill rewards and kill objectives.

use super::*;
use tera_assets::{COMMON_TEMPLATE, effects::AbnormalityEffectType};

use crate::{
    npcs::Kill,
    online::KillShare,
    party::Pickup,
    world::{Owner, Taker},
};

/// The popup for a new item that no monster dropped.
pub(crate) fn loot_item_popup(
    catalog: &RuntimeCatalog,
    player_name: &str,
    item_id: u32,
    amount: i32,
) -> io::Result<Vec<u8>> {
    let grade = catalog.unidentified_grade(item_id, false).unwrap_or(0);
    item_popup(player_name, (item_id, amount), 0, grade)
}

/// Builds the native TERA item-acquisition popup (`S_SYSTEM_MESSAGE_LOOT_ITEM`, `@379`).
pub(crate) fn item_popup(
    player_name: &str,
    (item_id, amount): (u32, i32),
    enchant: u32,
    unidentified: u32,
) -> io::Result<Vec<u8>> {
    S_SYSTEM_MESSAGE_LOOT_ITEM {
        SysMessage: format!(
            "@379\x0bUserName\x0b{player_name}\x0bItemAmount\x0b{amount}\x0bItemName\x0b@item:{item_id}"
        ),
        Item: item_id as i32,
        EnchantCount: enchant as i32,
        UnidentifiedGrade: unidentified as i32,
        Amount: amount,
        Show: true,
        Awakened: false,
        ..Default::default()
    }
    .encode()
}

/// What the party of `name` reads when it has received an item.
fn member_loot(name: &str, (item_id, amount): (u32, i32)) -> io::Result<Vec<u8>> {
    let message = tera_protocol::sysmsg::id("SMT_PARTY_LOOT_ITEM_PARTYPLAYER").unwrap_or(0);
    S_PARTY_MEMBER_LOOT_ITEM {
        Name: name.to_owned(),
        Message: format!(
            "@{message}\x0bPartyPlayerName\x0b{{PartyPlayerName}}\x0bItemName\x0b@item:{item_id}\x0bItemAmount\x0b{amount}"
        ),
        ..Default::default()
    }
    .encode()
}

pub(super) async fn handle_loot(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let drop = C_TRY_LOOT_DROPITEM::decode(packet)?.GameId;
    let (_, xyz) = visit.location();
    pick_up(db, catalog, npcs, visit, drop, xyz).await
}

/// Takes the drop `id` for the player, who reaches for it from `xyz` or sends a companion there.
/// It stays where it is if the player may not have it or has no room.
pub(crate) async fn pick_up(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    id: u64,
    xyz: [f32; 3],
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let space = visit.world_space();
    let owner = visit.character().Id;
    let Some(drop) = npcs.lock().claim_drop(space, id, owner, xyz) else {
        return Ok(Vec::new());
    };
    // In a fight of groups nobody is healed by the motes of others.
    if catalog.items.pickup_effect(drop.item_id).is_some() {
        let online = visit.online().lock();
        let mut makers = drop.owners.players.iter();
        if !makers.any(|&maker| online.may_help(maker, owner)) && online.fights_in_group(owner) {
            std::mem::drop(online);
            npcs.lock().restore_drop(drop);
            return Ok(Vec::new());
        }
    }
    match visit.pick_up(drop)? {
        Pickup::Take(drop) => take_drop(db, catalog, npcs, visit, drop).await,
        Pickup::Settled => Ok(Vec::new()),
        Pickup::Gone(drop) => visit.show_pickup(&drop),
        Pickup::Stays(drop, reason) => {
            npcs.lock().restore_drop(drop);
            reason.map_or_else(|| Ok(Vec::new()), |name| system_message(name, &[]))
        }
    }
}

/// This player's part of the gold a party member picked up, with the boosts of its own.
pub(crate) async fn take_gold(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    amount: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let amount = own_gold(visit, amount);
    with_database(db.clone(), move |store| {
        store
            .grant_loot(owner, GOLD_ITEM_ID, amount, GOLD_ITEM_ID)
            .map_err(io::Error::other)
    })
    .await?;
    let mut frames = system_message("SMT_LOOTED_MONEY", &[("Money", &amount.to_string())])?;
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    let event = crate::achievements::Event::MoneyEarned(i64::from(amount));
    frames.extend(crate::achievements::record(db, catalog, visit, &[event]).await?);
    Ok(frames)
}

/// `amount` of picked up gold with what the player's boosts add.
pub(crate) fn own_gold(visit: &Visit, amount: u32) -> u32 {
    let boosted = visit.boosted(i64::from(amount), AbnormalityEffectType::MonsterGold);
    u32::try_from(boosted).unwrap_or(u32::MAX)
}

/// Grants a drop already removed from the registry (pickup, or the GM `lootitem`).
pub(crate) async fn take_drop(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    drop: crate::npcs::LootDrop,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let item_id = drop.item_id;
    let mut amount = u32::try_from(drop.amount).unwrap_or(0);
    if item_id == GOLD_ITEM_ID {
        amount = own_gold(visit, amount);
    }
    // Motes and other `IMMEDIATE` drops apply their linked skill's effect on pickup and never
    // enter the inventory.
    if let Some(effect) = catalog.items.pickup_effect(item_id).cloned() {
        let mut frames = visit.show_pickup(&drop)?;
        if let Some(what) = catalog
            .items
            .link_skill(item_id)
            .and_then(|skill| tera_assets::cleanse(COMMON_TEMPLATE, skill as u32, -1))
        {
            frames.extend(super::cleanse(visit, what)?);
        }
        let mp_diff = effect.mp_for(visit.character().Class);
        if effect.hp_diff != 0 || mp_diff != 0 {
            let mut vitals = visit.vitals();
            let before_hp = vitals.hp;
            vitals.hp = (vitals.hp + i64::from(effect.hp_diff)).clamp(0, vitals.max_hp);
            let healed = (vitals.hp - before_hp).max(0);
            vitals.mp = (vitals.mp + mp_diff).clamp(0, vitals.max_mp);
            frames.extend(visit.apply_vitals(vitals)?);
            if healed > 0 {
                let threat = visit.stat_sheet().get(crate::stat_sheet::Stat::Threat);
                npcs.lock().record_heal_aggro(
                    visit.world_space(),
                    owner,
                    owner,
                    healed as f64 * threat,
                );
            }
        }
        for &abnormality in &effect.abnormalities {
            let duration = catalog.abnormality_duration(abnormality).unwrap_or(10_000);
            frames.extend(visit.apply_abnormality(abnormality, duration)?);
        }
        return Ok(frames);
    }
    // So does skill polishing experience. The party's part of it went out with the pickup.
    if let Some(gives) = tera_assets::skill_polishing_item(item_id)
        .filter(|gives| gives.source != tera_assets::PolishingSource::Use)
    {
        let mut frames = visit.show_pickup(&drop)?;
        frames.extend(
            crate::handlers::polishing::found(db, &catalog, visit, gives.of(drop.amount)).await?,
        );
        return Ok(frames);
    }
    let granted = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let Some(_) = store
            .grant_drop(owner, item_id, amount, GOLD_ITEM_ID)
            .map_err(io::Error::other)?
        else {
            return Ok(None);
        };
        Ok(Some(inventory::changed_slots(
            &before,
            &inventory::bag_snapshot(store, owner)?,
        )))
    })
    .await;
    let changed = match granted {
        Ok(Some(changed)) => changed,
        Ok(None) => {
            npcs.lock().restore_drop(drop);
            return system_message("SMT_INVEN_FULL", &[]);
        }
        Err(error) => {
            npcs.lock().restore_drop(drop);
            return Err(error);
        }
    };
    let mut frames = visit.show_pickup(&drop)?;
    if item_id == GOLD_ITEM_ID {
        frames.extend(system_message(
            "SMT_LOOTED_MONEY",
            &[("Money", &amount.to_string())],
        )?);
    } else {
        let grade = catalog.unidentified_grade(item_id, true).unwrap_or(0);
        frames.push(item_popup(
            &visit.character().Name,
            (item_id, drop.amount),
            0,
            grade,
        )?);
        if !catalog.items.is_quest_item(item_id) {
            let name = &visit.character().Name;
            visit.tell_party_here(&member_loot(name, (item_id, drop.amount))?);
        }
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(inventory::changed_slot_frames(changed)?);
    let event = if item_id == GOLD_ITEM_ID {
        crate::achievements::Event::MoneyEarned(i64::from(amount))
    } else {
        crate::achievements::Event::Looted(item_id)
    };
    frames.extend(crate::achievements::record(db, catalog, visit, &[event]).await?);
    Ok(frames)
}

/// Sees to a kill that `taker` owns. This player, if it is one of the owners, pays out all of them;
/// otherwise one of them hears of it.
///
/// - The kill counts for the quests and requests of each owner that took HP from the monster
///   itself, however far away it is by now, and also when it died meanwhile. An owner that did not
///   strike gets nothing for them, and neither does anybody who is no owner.
/// - The living owners within reach share the experience, whether they struck or not: in a
///   dungeon all of them, elsewhere those near the monster. See [`shared_exp`]. They get the part
///   of it that they and the fallen ones took of the HP.
/// - Experience for enhancement points goes undivided and whole to the same players.
///
/// Who is above the level of the monster gets less of everything; for a party the highest level
/// that shares the kill decides.
///
/// Who belonged to the fight of an NPC that was back for a quest (`encore`) gives nothing but credit
/// for quests, and that to every owner in the same world space, whether it struck or not. Only who
/// has neither struck nor helped nor begun a run that costs something gets nothing, and pays
/// nothing.
pub(crate) async fn on_monster_killed(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    taker: Taker,
    mut kill: Kill,
) -> io::Result<Vec<Vec<u8>>> {
    // A battleground asks who struck last, not who owns the kill.
    if visit.in_battleground() && !kill.handed_on {
        let mut online = visit.online().lock();
        let fallen = (kill.template.key, &*kill.template.name);
        let now = tokio::time::Instant::now();
        online.battleground_monster_fell(visit.character().Id, fallen, now)?;
    }
    let scene = match taker {
        Taker::Here(scene) => scene,
        Taker::There(owner) => {
            kill.handed_on = true;
            let _ = owner.try_send(crate::online::WorkEvent::NpcKilled(Box::new(kill)));
            return Ok(Vec::new());
        }
        Taker::Nobody => return Ok(Vec::new()),
    };
    let (npc_id, template, encore) = (kill.npc_id, &kill.template, kill.encore);
    visit.note_party_kill();
    let me = visit.character().Id;
    let hitters = &kill.tally.hitters;
    // Whom nobody has struck died for the player it was after.
    let struck = |id: i32| hitters.contains(&id) || (hitters.is_empty() && id == me);
    if !encore && visit.online().lock().guilds.first_death(npc_id) {
        let mut who: Vec<i32> = scene.owners.iter().map(|owner| owner.id).collect();
        who.retain(|&id| struck(id));
        // The guild of the one who sees to it comes first.
        who.sort_by_key(|&id| id != me);
        let deed = match template.is_boss {
            true => tera_assets::GuildDeed::Boss,
            false => tera_assets::GuildDeed::Monster,
        };
        crate::handlers::guild::quests::deed(db.clone(), visit.online(), &catalog, who, deed)
            .await?;
    }
    let shares = |owner: &Owner| owner.alive && owner.near;
    let sharing = || scene.owners.iter().filter(|owner| shares(owner));
    let members = sharing().count().max(1);
    let highest = sharing().map(|owner| owner.level).max();
    let gap = tera_assets::level_gap(highest.unwrap_or(visit.character().Level), template.level);
    let whole = npc_key_exp(template) as f64 * gap.exp * scene.reward.exp;
    let ep = (crate::game::ep::hunt(template.key, template.size) as f64 * gap.exp) as i64;
    let share_of = |owner: &Owner| {
        let part = shares(owner) && !encore;
        let levels = (highest.unwrap_or(owner.level), owner.level);
        KillShare {
            exp: if part {
                shared_exp(whole, levels, members)
            } else {
                0
            },
            counts: struck(owner.id) || encore,
            struck: struck(owner.id),
            ep: if part { ep } else { 0 },
            encore,
        }
    };
    let mut own = None;
    for owner in &scene.owners {
        let share = share_of(owner);
        if share.exp <= 0 && share.ep <= 0 && !share.counts {
            continue;
        }
        if owner.id == me {
            own = Some(share);
            continue;
        }
        let _ = owner
            .mailbox
            .try_send(crate::online::WorkEvent::PartyNpcKilled {
                npc_id,
                template: Box::new(template.clone()),
                share,
            });
    }
    let mut frames = Vec::new();
    if let Some(share) = own {
        let (catalog, npcs) = (catalog, npcs.clone());
        frames = award_kill_credit(db, catalog, npcs, visit, npc_id, template, share).await?;
    }
    // Nothing falls for owners who are all far away.
    if encore || scene.owners.iter().all(|owner| !owner.near) {
        return Ok(frames);
    }

    // Loot drops once for the owners, where the monster died. A run that cannot be paid may have
    // taken the player away from there.
    let space = scene.space;
    let name = visit.character().Name.clone();
    let drop_frames = npcs
        .lock()
        .spawn_loot(npc_id, kill.xyz, &scene, &name, (template, gap))?;
    for drop_frame in drop_frames {
        visit.broadcast_in(space, &drop_frame);
        if visit.entered() && visit.world_space() == space {
            frames.push(drop_frame);
        }
    }

    Ok(frames)
}

/// What one of `members` gets of the experience `exp`, whose own level is the second of `levels`
/// and the highest among them the first: an equal part, less for who is far below the highest,
/// and the bonus of the party on top.
fn shared_exp(exp: f64, (highest, own): (i32, i32), members: usize) -> i64 {
    let part = (exp * tera_assets::party_level_gap(highest, own) / members as f64) as i64;
    part + (part as f64 * tera_assets::party_exp_bonus(members)) as i64
}

pub(crate) async fn on_party_monster_killed(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    npc_id: u64,
    template: &tera_datacenter::NpcTemplate,
    share: KillShare,
) -> io::Result<Vec<Vec<u8>>> {
    award_kill_credit(db, catalog, npcs, visit, npc_id, template, share).await
}

async fn award_kill_credit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    npc_id: u64,
    template: &tera_datacenter::NpcTemplate,
    share: KillShare,
) -> io::Result<Vec<Vec<u8>>> {
    // The kill may be the first of a run, or the first after its end.
    let (mut frames, counts) =
        crate::dungeons::before_kill(&db, &catalog, visit, &share, template.key).await?;
    if !counts {
        return Ok(frames);
    }
    if share.exp > 0 {
        let exp = share.exp;
        frames.extend(gain_exp(db.clone(), catalog.clone(), visit, npc_id, template, exp).await?);
    }
    if share.ep > 0 {
        let offer = crate::game::ep::Offer::Limited(share.ep);
        frames.extend(crate::handlers::ep::gain(db.clone(), &catalog, visit, offer).await?);
    }

    // Credit active kill quests.
    let quest_npc = npc_quest_key(template);
    let (kill_frames, credited) = if share.counts {
        credit_kill_objectives(db.clone(), catalog.clone(), visit, quest_npc).await?
    } else {
        Default::default()
    };
    let quest_changed = !kill_frames.is_empty();
    frames.extend(kill_frames);
    if quest_changed {
        frames.extend(crate::quests::sync_world(db.clone(), &catalog, &npcs, visit, true).await?);
    } else if catalog
        .encounter_stages(visit.location().0)
        .next()
        .is_some()
    {
        frames.extend(
            dialog::sync_world_npcs(db.clone(), catalog.clone(), npcs.clone(), visit).await?,
        );
    }

    let killed = (quest_npc, share.encore);
    crate::quests::after_kill(db.clone(), &catalog, &npcs, visit, killed, &credited).await?;
    if share.encore {
        return Ok(frames);
    }
    frames.extend(
        crate::achievements::record(
            db.clone(),
            catalog.clone(),
            visit,
            &[crate::achievements::Event::Kill {
                boss: template.is_boss,
                npc: (template.key.hunting_zone_id, template.key.template_id),
            }],
        )
        .await?,
    );
    frames.extend(crate::dungeons::on_kill(db, &catalog, &npcs, visit).await?);

    Ok(frames)
}

/// Books `gained_exp` for the kill and shows it, with a level up if it makes one.
async fn gain_exp(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    npc_id: u64,
    template: &tera_datacenter::NpcTemplate,
    gained_exp: i64,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous_level = visit.character().Level;
    // Boosts do not reach what a rested character gains on top.
    let (hunted, wanted) = (
        visit.boosted(gained_exp, AbnormalityEffectType::HuntingExp),
        gained_exp,
    );

    let (progression, rested) = with_database(db.clone(), move |store| {
        let current = store
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let rested = if current.level < tera_assets::max_level() {
            store.use_rest(owner, wanted).map_err(io::Error::other)?
        } else {
            0
        };
        let gained = hunted + rested;
        let next = crate::progression::calculate_progression(current, gained, 0, class);
        store
            .save_progression(owner, next)
            .map_err(io::Error::other)?;
        Ok((next, rested))
    })
    .await?;
    let gained_exp = hunted + rested;
    visit.rested.points -= rested;
    visit.rest_used = rested;
    crate::progression::record(
        owner,
        "kill",
        template.key.hunting_zone_id,
        template.key.template_id.into(),
        gained_exp,
        progression,
    );
    frames.extend(visit.apply_progression_from(progression, gained_exp, npc_id)?);
    if visit.character().Level > previous_level {
        frames.extend(journal::skills(db, catalog, visit).await?);
    }
    Ok(frames)
}

pub(super) async fn credit_kill_objectives(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    killed: QuestNpc,
) -> io::Result<(Vec<Vec<u8>>, Vec<(i32, i32)>)> {
    let credited = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let noted = credited.clone();
    let credits_for = move |quest_id: i32, task: &tera_datacenter::JournalTask| {
        // Hunt kills grant their quest item with the monster's chance. The GF DataCenter strips
        // `ìˆ˜ì—¬í™•ë¥ `; the curated table restores it.
        let credits: Vec<(i32, i32)> = task
            .kill_credits(killed)
            .into_iter()
            .filter(|&(index, _)| {
                let percent =
                    task.kill_credit_percent(index, killed)
                        .min(tera_assets::hunt_credit_percent(
                            quest_id,
                            task.id,
                            index,
                            killed.hunting_zone_id,
                            killed.template_id,
                        ));
                percent >= 100 || getrandom::u32().map_or(true, |roll| roll % 100 < percent)
            })
            .collect();
        if !credits.is_empty() {
            noted.lock().push((quest_id, task.id));
        }
        credits
    };
    let frames = crate::quests::credit_objectives(db, catalog, visit, credits_for).await?;
    let credited = std::mem::take(&mut *credited.lock());
    Ok((frames, credited))
}
