// SPDX-License-Identifier: AGPL-3.0-only
//! Revive requests.

use super::*;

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

/// Time from a death until the character revives on its own (`Revival@autoRevivalTime`).
pub(crate) fn revival_time() -> std::time::Duration {
    std::time::Duration::from_secs_f64(tera_assets::constant("revival_auto_min") * 60.0)
}

/// `C_REVIVE_NOW`. Type 0 returns the player to the revive point of the section. The other types
/// (dungeon retry, battlefield, revival items, guild wars) belong to systems that are not
/// modelled, so they count as the ordinary one.
pub(super) async fn handle_revive(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    C_REVIVE_NOW::decode(packet)?;
    return_and_revive(db, catalog, visit).await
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
    if current.hp > 0 || visit.death_pending() {
        return Ok(Vec::new());
    }
    visit.combat.clear_skill_connection();
    // `Revival@recoveryRateHp`: revival restores a fraction of maximum HP.
    // MP stays as it was at the death.
    let revived_hp =
        ((current.max_hp as f32 * tera_assets::constant("revival_hp_rate") as f32) as i64).max(1);
    let (hp, mp, max_hp, max_mp) = (
        revived_hp.min(current.max_hp),
        current.mp,
        current.max_hp,
        current.max_mp,
    );
    let restored = Vitals {
        hp,
        mp,
        max_hp,
        max_mp,
    };
    let owner = visit.character().Id;
    let wear = catalog.workshop.revive_wear;
    with_database(db.clone(), move |store| {
        store
            .revive_with_wear(owner, hp, mp, wear)
            .map_err(io::Error::other)
    })
    .await?;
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
    if wear > 0 {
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
    let (zone, xyz) = visit.location();
    if let Some(point) = tera_assets::revive_point(zone, xyz) {
        let heading = visit.heading();
        frames.extend(
            crate::teleports::travel(db, visit, point.continent, point.xyz, heading).await?,
        );
        // The dungeon run goes on: no new entry, and its kills still count.
        visit.reviving_here = point.continent == zone;
    }
    Ok(frames)
}
