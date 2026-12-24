// SPDX-License-Identifier: AGPL-3.0-only
//! Reputation points: what requests pay, the reputation window, and a GM command. Shops that take
//! points are in [`crate::handlers::currency_shop`].

use super::*;
use tera_database::ReputationPaid;
use tera_datacenter::Reputation;

fn update(visit: &Visit, reputation: &Reputation, points: i32) -> io::Result<Vec<u8>> {
    S_UPDATE_NPCGUILD {
        GameId: visit.game_id(),
        Group: reputation.group,
        Reputation: reputation.id,
        Grade: reputation.grade,
        Points: points,
        ..Default::default()
    }
    .encode()
}

/// Shows the points left after a purchase.
pub(crate) fn points(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    id: i32,
    left: i32,
) -> io::Result<Option<Vec<u8>>> {
    let known = catalog.reputation(id);
    known.map(|known| update(visit, known, left)).transpose()
}

/// Shows a payment, and that the character cannot hold more points when some are lost.
pub(crate) fn paid(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    paid: &ReputationPaid,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(reputation) = catalog.reputation(paid.reputation) else {
        return Ok(Vec::new());
    };
    let mut full = Vec::new();
    if paid.lost > 0 || paid.gained == 0 {
        let name = format!("@npcguild:{}", paid.reputation);
        full = system_message(
            "SMT_CANNOT_GAIN_REPUTATION_POINT_BY_MAXLIMIT",
            &[("NpcGuildName", &name)],
        )?;
    }
    if paid.gained == 0 {
        return Ok(full);
    }
    let gained = S_SEND_CHANGE_REPUTATION_POINT {
        Reputation: paid.reputation,
        Gained: paid.gained,
    };
    let mut frames = vec![update(visit, reputation, paid.points)?, gained.encode()?];
    frames.extend(full);
    Ok(frames)
}

/// The reputations of the named character, who has to be online. No name is the player's own.
pub(super) async fn list(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    name: &str,
) -> io::Result<Vec<Vec<u8>>> {
    let name = name.trim();
    let own = name.is_empty() || name == visit.character().Name;
    let (owner, game_id) = if own {
        (visit.character().Id, visit.game_id())
    } else {
        match crate::online::find_player(visit.online(), name) {
            Some(player) => (player.id, player.game_id()),
            None => return Ok(Vec::new()),
        }
    };
    let held = with_database(db, move |store| {
        store.reputations(owner).map_err(io::Error::other)
    })
    .await?;
    let entries = held.into_iter().filter_map(|(id, points)| {
        let reputation = catalog.reputation(id)?;
        Some(ReputationEntry {
            Group: reputation.group,
            Reputation: id,
            Grade: reputation.grade,
            Exp: 0,
            Points: points,
        })
    });
    let list = S_NPCGUILD_LIST {
        Reputations: entries.collect(),
        GameId: game_id,
    };
    Ok(vec![list.encode()?])
}

/// Sets the points of a reputation, for GM commands. `None` for an unknown one.
pub(crate) async fn gm_set_points(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    id: i32,
    points: i32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(reputation) = catalog.reputation(id) else {
        return Ok(None);
    };
    let owner = visit.character().Id;
    let points = points.clamp(0, reputation.most_points);
    with_database(db, move |store| {
        store
            .set_reputation(owner, id, points)
            .map_err(io::Error::other)
    })
    .await?;
    Ok(Some(vec![update(visit, reputation, points)?]))
}
