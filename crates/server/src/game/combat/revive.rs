// SPDX-License-Identifier: AGPL-3.0-only
//! How the dead get up: at the revive point, or where they lie when they accept another
//! player's resurrection.

use super::*;
use crate::online::Online;
use tera_assets::Resurrection;

/// The window a dead character chooses its revival in: the minutes until it revives on its own
/// and the region it returns to. `S_SHOW_REVIVE_UI` instead offers another player's resurrection.
pub(crate) fn death_window(
    (zone, xyz): (i32, [f32; 3]),
    left: std::time::Duration,
) -> S_SHOW_DEAD_UI {
    S_SHOW_DEAD_UI {
        MinutesRemaining: (left.as_secs() / 60) as i32,
        Destination: tera_assets::revive_point(zone, xyz).map_or(0, |point| point.region),
        ..Default::default()
    }
}

/// `S_SHOW_DEAD_UI@ProceedType` of a battleground.
const WATCH: i32 = 1;

/// What the dead get in a battleground of rounds instead of the window: the client lets them watch
/// the others of their team. Without a time it shows no window.
pub(crate) fn watch_prompt() -> S_SHOW_DEAD_UI {
    S_SHOW_DEAD_UI {
        ProceedType: WATCH,
        ..Default::default()
    }
}

/// Time from a death until the character revives on its own (`Revival@autoRevivalTime`).
pub(crate) fn revival_time() -> std::time::Duration {
    std::time::Duration::from_secs_f64(tera_assets::constant("revival_auto_min") * 60.0)
}

/// `C_REVIVE_NOW` type that accepts a resurrection.
const ACCEPT: u32 = 1;

/// Asks the dead player `target` whether it wants to be raised, by `from` or, without a name, by
/// an abnormality it died with. A player considers one offer at a time: the next one does
/// nothing. Returns whether it was asked.
pub(crate) fn offer_resurrection(
    online: &mut Online,
    target: i32,
    from: &str,
    offer: Resurrection,
) -> io::Result<bool> {
    let Some(player) = online
        .players
        .get_mut(&target)
        // In a battleground the dead wait for the next round.
        .filter(|player| player.hp <= 0 && player.side.is_none())
        .filter(|player| !player.getting_up && player.resurrection.is_none())
    else {
        return Ok(false);
    };
    let window = S_SHOW_REVIVE_UI {
        Name: from.to_owned(),
        ..Default::default()
    };
    let asked = player.mailbox.try_send(window.encode()?).is_ok();
    if asked {
        player.resurrection = Some(offer);
    }
    Ok(asked)
}

/// The type that takes the retry of a dungeon.
const RETRY: u32 = 6;

/// `C_REVIVE_NOW`. Type 0 returns the player to the revive point of the section, type 1 accepts a
/// resurrection, type 6 the retry of a dungeon. The other types (battlefield, revival items, guild
/// wars) belong to systems that are not modelled, so they count as the ordinary one.
pub(super) async fn handle_revive(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match C_REVIVE_NOW::decode(packet)?.Type {
        ACCEPT => accept(db, catalog, visit).await,
        RETRY => crate::retry::accept(db, catalog, npcs, visit).await,
        _ => return_and_revive(db, catalog, visit).await,
    }
}

/// Gets the dead player up where it lies, with the shares it was offered. Whoever offered it need
/// not be there any more, and nothing is worn out.
async fn accept(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let current = visit.vitals();
    if current.hp > 0 {
        return system_message("SMT_BATTLE_CANNOT_RESURRECT", &[]);
    }
    if visit.death_pending() {
        return Ok(Vec::new());
    }
    let Some(offer) = visit.take_resurrection() else {
        return system_message("SMT_CANNOT_RESURRECT", &[]);
    };
    let hp = ((current.max_hp as f32 * offer.hp as f32) as i64).clamp(1, current.max_hp);
    let mp = ((current.max_mp as f32 * offer.mp as f32) as i32).clamp(0, current.max_mp);
    let mut frames = get_up(db, catalog, visit, (hp, mp), 0).await?;
    let name = visit.character().Name.clone();
    frames.extend(system_message(
        "SMT_BATTLE_RESURRECT",
        &[("UserName", &name)],
    )?);
    for notice in system_message("SMT_BATTLE_PARTY_RESURRECT", &[("PartyPlayerName", &name)])? {
        visit.tell_party(&notice);
    }
    Ok(frames)
}

/// Revives a dead player at the revive point of the section it died in, or where it lies when
/// neither the section nor anything around it names one.
pub(crate) async fn return_and_revive(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let current = visit.vitals();
    // Whoever has just been killed cannot have asked for it yet.
    if current.hp > 0 || visit.death_pending() || visit.in_battleground() {
        return Ok(Vec::new());
    }
    // `Revival@recoveryRateHp`: revival restores a fraction of maximum HP.
    // MP stays as it was at the death.
    // In a Guardian Legion mission it is the mission's own place, with all of the HP.
    let mission = visit.mission_revive();
    let share = match mission {
        Some(_) => 1.0,
        None => tera_assets::constant("revival_hp_rate") as f32,
    };
    let revived_hp = ((current.max_hp as f32 * share) as i64).max(1);
    let pools = (revived_hp.min(current.max_hp), current.mp);
    let wear = catalog.workshop.revive_wear;
    let mut frames = get_up(db.clone(), catalog, visit, pools, wear).await?;
    let (zone, xyz) = visit.location();
    if let Some((zone, place)) = mission {
        let (xyz, heading) = ([place.x, place.y, place.z], visit.heading());
        frames.extend(crate::teleports::travel(db, visit, zone, xyz, heading).await?);
    } else if let Some(point) = tera_assets::revive_point(zone, xyz) {
        let heading = visit.heading();
        frames.extend(
            crate::teleports::travel(db, visit, point.continent, point.xyz, heading).await?,
        );
        // The dungeon run goes on: no new entry, and its kills still count.
        visit.reviving_here = visit.location().0 == zone;
    }
    Ok(frames)
}

/// Gives a player all its HP and MP, wherever it is, and gets it up when it is dead. Between the
/// rounds of a battleground nothing is worn out.
pub(crate) async fn recover(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let vitals = visit.vitals();
    let full = (vitals.max_hp, vitals.max_mp);
    if vitals.hp <= 0 {
        return get_up(db, catalog, visit, full, 0).await;
    }
    visit.apply_vitals(Vitals {
        hp: full.0,
        mp: full.1,
        ..vitals
    })
}

/// Gets a dead player up where it lies, with `hp` and `mp`. Its equipment loses `wear` points.
async fn get_up(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    pools: (i64, i32),
    wear: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let frames = get_up_for(db, catalog, visit, pools, (wear, 0)).await?;
    Ok(frames.unwrap_or_default())
}

/// The same for a `price`; `None` when the player cannot pay it.
pub(crate) async fn get_up_for(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (hp, mp): (i64, i32),
    (wear, price): (u32, i64),
) -> io::Result<Option<Vec<Vec<u8>>>> {
    visit.combat.clear_skill_connection();
    let restored = Vitals {
        hp,
        mp,
        ..visit.vitals()
    };
    let owner = visit.character().Id;
    visit.set_getting_up(true);
    let stored = with_database(db.clone(), move |store| {
        store
            .revive(owner, (hp, mp), wear, price)
            .map_err(io::Error::other)
    })
    .await;
    if !matches!(stored, Ok(true)) {
        visit.set_getting_up(false);
    }
    if !stored? {
        return Ok(None);
    }
    let mut frames = visit.apply_vitals(restored)?;
    let (_, [x, y, z]) = visit.location();
    let life = S_CREATURE_LIFE {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Alive: true,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&life);
    frames.push(life);
    frames.push(visit.build_stat_update().encode()?);
    frames.extend(visit.risen()?);
    if wear > 0 || price > 0 {
        frames.extend(crate::inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
    // Every revive follows a death; counting it here keeps the counter in the session.
    frames.extend(
        crate::achievements::record(
            db.clone(),
            catalog,
            visit,
            &[crate::achievements::Event::Death],
        )
        .await?,
    );
    Ok(Some(frames))
}
