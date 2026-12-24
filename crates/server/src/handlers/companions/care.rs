// SPDX-License-Identifier: AGPL-3.0-only
//! What an owner does with a companion besides feeding it: giving it a name and letting it go.

use tera_database::{ReleaseOutcome, RenameOutcome};

use super::*;

/// The Companion Name Change Voucher. The first name of a companion needs none.
const VOUCHER: u32 = 206_910;

/// Whether a companion can have this name: as long as that of a character, and one that clients
/// can neither take for markup nor for the key of a text. Two companions may share a name.
fn is_name(name: &str) -> bool {
    (2..=16).contains(&name.encode_utf16().count()) && crate::handlers::text::is_plain_name(name)
}

pub(super) async fn rename(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_CHANGE_SERVANT_NAME,
) -> io::Result<Vec<Vec<u8>>> {
    let name = request.Name.trim().to_owned();
    if !is_name(&name) {
        return system_message("SMT_RE_CONFIG_LETTER_RESTRICTION", &[]);
    }
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let voucher = StackRef::new(0, VOUCHER);
    let bound = visit.contracts.holds(voucher) || visit.online().lock().offers(owner, voucher);
    let given = name.clone();
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        store
            .rename_companion(owner, id, &given, (VOUCHER, bound), now)
            .map_err(io::Error::other)
    })
    .await?;
    let paid = match outcome {
        RenameOutcome::Renamed { paid } => paid,
        RenameOutcome::NoVoucher if bound => {
            return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
        }
        RenameOutcome::NoVoucher => {
            return system_message("SMT_CANNOT_SERVANTNAME_CHANGE_NO_ITEM", &[]);
        }
        RenameOutcome::Nothing => return Ok(Vec::new()),
    };
    let out = visit.companion();
    let actor = out.filter(|actor| actor.CompanionId == request.CompanionId);
    let news = S_CHANGE_SERVANT_NAME {
        Name: name.clone(),
        GameId: actor.as_ref().map_or(0, |actor| actor.GameId),
        CompanionId: request.CompanionId,
    }
    .encode()?;
    if actor.is_some() {
        visit.change_companion(|actor| actor.Name = name);
        visit.tell_viewers(&news);
    }
    let mut frames = vec![news];
    if paid {
        frames.extend(inventory::initial(db, catalog, visit).await?);
    }
    Ok(frames)
}

/// Lets a companion go for good. One that is out or wears something stays.
pub(super) async fn release(
    db: Database,
    visit: &Visit,
    request: C_DELETE_SERVANT,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.companion_id() == Some(request.CompanionId) {
        return system_message("SMT_CANNOT_SERVANT_DELETE_SPAWNED", &[]);
    }
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let outcome = with_database(db, move |store| {
        store.release_companion(owner, id).map_err(io::Error::other)
    })
    .await?;
    match outcome {
        ReleaseOutcome::Released => {}
        ReleaseOutcome::Dressed => {
            return system_message("SMT_CANNOT_SERVANT_DELETE_EQUIPSTYLE", &[]);
        }
        ReleaseOutcome::Away => {
            return system_message("SMT_CANNOT_TARGET_ADVENTURING_SERVANT", &[]);
        }
        ReleaseOutcome::Nothing => return Ok(Vec::new()),
    }
    let farewell = S_DELETE_SERVANT {
        CompanionId: request.CompanionId,
        ..Default::default()
    };
    Ok(vec![farewell.encode()?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_short_plain_words() {
        for good in ["Luna", "Mr2", "Ñandú", "すずめ", "sixteen0letters0"] {
            assert!(is_name(good), "{good}");
        }
        for bad in [
            "",
            "L",
            "seventeen0letters",
            "Two words",
            "@servant:84",
            "<b>",
            "a&b",
            "Lu\nna",
            "Lunа",
        ] {
            assert!(!is_name(bad), "{bad}");
        }
    }
}
