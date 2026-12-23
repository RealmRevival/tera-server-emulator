// SPDX-License-Identifier: AGPL-3.0-only
//! Reputation points: what requests pay, the reputation window, and a GM command. Nothing takes
//! points yet.

use super::*;
use tera_assets::Reputation;
use tera_database::ReputationPaid;

fn update(visit: &Visit, reputation: Reputation, points: i32) -> io::Result<Vec<u8>> {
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

/// Shows a payment, or that the character cannot hold more points.
pub(super) fn paid(visit: &Visit, paid: &ReputationPaid) -> io::Result<Vec<Vec<u8>>> {
    let Some(reputation) = tera_assets::reputation(paid.reputation) else {
        return Ok(Vec::new());
    };
    if paid.gained == 0 {
        let name = format!("@npcguild:{}", paid.reputation);
        return system_message(
            "SMT_CANNOT_GAIN_REPUTATION_POINT_BY_MAXLIMIT",
            &[("NpcGuildName", &name)],
        );
    }
    let gained = S_SEND_CHANGE_REPUTATION_POINT {
        Reputation: paid.reputation,
        Gained: paid.gained,
    };
    Ok(vec![
        update(visit, reputation, paid.points)?,
        gained.encode()?,
    ])
}

/// The reputations of the named character, who has to be online. No name is the player's own.
pub(super) async fn list(db: Database, visit: &Visit, name: &str) -> io::Result<Vec<Vec<u8>>> {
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
        let reputation = tera_assets::reputation(id)?;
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
    visit: &Visit,
    id: i32,
    points: i32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(reputation) = tera_assets::reputation(id) else {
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
