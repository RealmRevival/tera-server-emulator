// SPDX-License-Identifier: AGPL-3.0-only
//! Revive requests.

use super::*;

/// The window a dead character chooses its revival in. The number is the minutes until the
/// character revives on its own; `S_SHOW_REVIVE_UI` instead offers another player's
/// resurrection.
pub(crate) fn death_window() -> S_SHOW_DEAD_UI {
    S_SHOW_DEAD_UI {
        SecondsRemaining: tera_assets::constant("revival_auto_min") as _,
        ..Default::default()
    }
}

pub(super) async fn handle_revive(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let _req = C_REVIVE_NOW::decode(packet)?;
    let current = visit.vitals();
    if current.hp > 0 {
        return Ok(Vec::new());
    }
    visit.combat.clear_skill_connection();
    // `Revival@recoveryRateHp`: revival restores a fraction of maximum HP.
    let revived_hp = ((current.max_hp as f64) * tera_assets::constant("revival_hp_rate"))
        .round_ties_even()
        .max(1.0) as i64;
    let (hp, mp, max_hp, max_mp) = (
        revived_hp.min(current.max_hp),
        current.max_mp,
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
        crate::achievements::record(db, catalog, visit, &[crate::achievements::Event::Death])
            .await?,
    );
    Ok(frames)
}
