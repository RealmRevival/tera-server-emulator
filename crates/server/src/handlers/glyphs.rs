// SPDX-License-Identifier: AGPL-3.0-only
//! Glyphs, "crests" in the client's packets. A character knows those of its class and level and
//! those that items have taught it, and a better glyph takes the place of the one it improves.
//! It switches them on and off within the points of its level, but not in a fight. Every request
//! is checked against that; the rules are in [`RuntimeCatalog::knows_crest`].

use std::{io, sync::Arc};

use tera_database::Crests;
use tera_datacenter::{Crest, CrestOwner, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::{system_chat, system_message},
    world::Visit,
};

/// Kinds of `S_CREST_MESSAGE`, which the client puts into words.
const KNOWN_ALREADY: u32 = 3;
const LEARNED: u32 = 5;

fn owner(visit: &Visit) -> CrestOwner<'_> {
    owner_of(visit, visit.glyphs())
}

fn owner_of<'a>(visit: &Visit, glyphs: &'a Crests) -> CrestOwner<'a> {
    let character = visit.character();
    CrestOwner {
        character_class: character.Class,
        level: character.Level.max(1),
        learned: &glyphs.learned,
        extra_points: glyphs.extra_points,
    }
}

fn ids(crests: &[&Crest]) -> Vec<i32> {
    crests.iter().map(|crest| crest.id).collect()
}

fn cost(crests: &[&Crest]) -> i32 {
    crests.iter().map(|crest| crest.cost_points).sum()
}

/// The glyphs that work now.
fn active(catalog: &RuntimeCatalog, visit: &Visit) -> Vec<i32> {
    ids(&catalog.fitting_crests(&owner(visit), &visit.glyphs().active))
}

/// All glyphs the player knows, which are on, and its points.
fn info(catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = owner(visit);
    let active = catalog.fitting_crests(&owner, &visit.glyphs().active);
    let known = catalog.known_crests(&owner);
    let entries = known.iter().map(|crest| CrestEntry {
        Id: crest.id,
        Enable: active.contains(crest),
    });
    S_CREST_INFO {
        Crests: entries.collect(),
        Points: catalog.crest_points(&owner),
        PointsActive: cost(&active),
    }
    .encode()
}

fn message(crest: i32, kind: u32) -> io::Result<Vec<u8>> {
    S_CREST_MESSAGE {
        CrestId: crest,
        Type: kind,
        ..Default::default()
    }
    .encode()
}

/// The glyphs on entering a map or after the level has gone down. Saved ones that the character
/// does not know, or that do not fit into its points, are switched off for good, and it is told.
pub(crate) async fn settle(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let kept = active(catalog, visit);
    let dropped = visit.glyphs().active.len() - kept.len();
    let mut frames = Vec::new();
    if dropped > 0 {
        activate(db, visit, kept).await?;
        frames.extend(system_chat(&format!(
            "{dropped} of your active glyphs are off now: you have not learned them, or your \
             glyph points are not enough. Choose others in the glyph window."
        ))?);
    }
    frames.push(info(catalog, visit)?);
    Ok(frames)
}

/// What a new level brings: more points, and glyphs the class learns now.
pub(crate) fn leveled(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    before: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let now = owner(visit);
    let before = CrestOwner {
        level: before,
        ..now
    };
    let new = catalog.known_crests(&now).iter().any(|crest| {
        // Not one that an item has taught and that waited for this level.
        !crest.by_item && !catalog.knows_crest(&before, crest.id)
    });
    let mut frames = vec![info(catalog, visit)?];
    if new {
        frames.push(S_SHOW_CREST_LEARN {}.encode()?);
    }
    Ok(frames)
}

async fn activate(db: Database, visit: &mut Visit, active: Vec<i32>) -> io::Result<()> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        store
            .activate_crests(owner, &active)
            .map_err(io::Error::other)
    })
    .await?;
    visit.refresh_stat_inputs().await
}

/// Whether the glyph `id` is on, for the client, which has switched it already.
fn state(catalog: &RuntimeCatalog, visit: &Visit, id: i32) -> io::Result<Vec<u8>> {
    S_CREST_APPLY {
        Id: id,
        Enable: active(catalog, visit).contains(&id),
    }
    .encode()
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if code == opcode::C_CREST_APPLY {
        let request = C_CREST_APPLY::decode(packet)?;
        return switch(db, catalog, visit, request.Id, request.Enable).await;
    }
    let wanted: Vec<i32> = match code {
        opcode::C_CREST_APPLY_LIST => {
            let request = C_CREST_APPLY_LIST::decode(packet)?;
            request.Glyphs.iter().map(|glyph| glyph.Id).collect()
        }
        opcode::C_CREST_DISAPPLY_ALL if C_CREST_DISAPPLY_ALL::decode(packet)?.Confirmed => {
            Vec::new()
        }
        _ => return Ok(Vec::new()),
    };
    let mut frames = Vec::new();
    if visit.combat.in_combat() {
        frames.extend(system_message("SMT_CANT_CHANGE_CREST_INCOMBAT", &[])?);
    } else {
        // A set of the client may name glyphs that a better one has replaced since.
        let owner = owner(visit);
        let own = |&id: &i32| catalog.crest_in_place(&owner, id);
        let mut known: Vec<i32> = wanted.iter().filter_map(own).map(|own| own.id).collect();
        let strange = wanted.len() - known.len();
        known.sort_unstable();
        known.dedup();
        if strange > 0 {
            frames.extend(system_chat(&format!(
                "{strange} glyphs of this set are left out: you have not learned them."
            ))?);
        }
        let fitting = ids(&catalog.fitting_crests(&owner, &known));
        if fitting.len() < known.len() {
            frames.extend(system_message("SMT_CREST_INSUFFICIENCY", &[])?);
        } else {
            activate(db, visit, known).await?;
            frames.push(visit.build_stat_update().encode()?);
        }
    }
    frames.push(info(catalog, visit)?);
    Ok(frames)
}

/// Switches one glyph on or off.
async fn switch(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    id: i32,
    enable: bool,
) -> io::Result<Vec<Vec<u8>>> {
    if !catalog.knows_crest(&owner(visit), id) {
        return Ok(Vec::new());
    }
    let mut frames = Vec::new();
    if visit.combat.in_combat() {
        frames.extend(system_message("SMT_CANT_CHANGE_CREST_INCOMBAT", &[])?);
        frames.push(state(catalog, visit, id)?);
        return Ok(frames);
    }
    let mut wanted = active(catalog, visit);
    wanted.retain(|&other| other != id);
    if enable {
        wanted.push(id);
    }
    if catalog.fitting_crests(&owner(visit), &wanted).len() < wanted.len() {
        frames.extend(system_message("SMT_CREST_INSUFFICIENCY", &[])?);
        frames.push(state(catalog, visit, id)?);
        return Ok(frames);
    }
    activate(db, visit, wanted).await?;
    Ok(vec![
        state(catalog, visit, id)?,
        info(catalog, visit)?,
        visit.build_stat_update().encode()?,
    ])
}

/// Uses an item that teaches a glyph or gives glyph points; `None` when `item` does neither.
/// What the character cannot learn stays in the bag.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let points = catalog.items.crest_points(item);
    let crest = catalog.items.crest(item).and_then(|id| catalog.crest(id));
    if points.is_none() && crest.is_none() {
        return Ok(None);
    }
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let mut after = visit.glyphs().clone();
    // Told once the item is used up.
    let mut news = Vec::new();
    if let Some((points, level)) = points {
        if visit.character().Level < level {
            return system_message("SMT_BATTLE_USE_ITEM_DISABLE_LEVEL", &[]).map(Some);
        }
        after.extra_points += points;
        let points = points.to_string();
        news.extend(system_message(
            "SMT_CREST_INCREATE_POINT",
            &[("point", &points)],
        )?);
    }
    if let Some(crest) = crest {
        // It may take the place of an active one, and those stay as they are in a fight.
        if visit.combat.in_combat() {
            return system_message("SMT_CANT_CHANGE_CREST_INCOMBAT", &[]).map(Some);
        }
        if let Some(refusal) = refusal(&catalog, visit, crest)? {
            return Ok(Some(refusal));
        }
        if let Some(old) = learn(&catalog, visit, &mut after, crest) {
            let upgraded = S_CREST_UPGRADE_INFO {
                Old: old,
                New: crest.id,
            };
            news.push(upgraded.encode()?);
        }
        news.push(message(crest.id, LEARNED)?);
    }
    let owner = visit.character().Id;
    let learned = with_database(db.clone(), move |store| {
        store
            .learn_crests(owner, Some((item, instance)), &after)
            .map_err(io::Error::other)
    })
    .await?;
    if !learned {
        return Ok(Some(Vec::new()));
    }
    visit.refresh_stat_inputs().await?;
    let mut frames = inventory::initial(db, catalog.clone(), visit).await?;
    frames.push(info(&catalog, visit)?);
    frames.extend(news);
    frames.push(visit.build_stat_update().encode()?);
    Ok(Some(frames))
}

/// Why the character cannot learn `crest`, in the client's words.
fn refusal(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    crest: &Crest,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let owner = owner(visit);
    if crest.character_class != owner.character_class {
        return system_message("SMT_BATTLE_USE_ITEM_DISABLE_CLASS", &[]).map(Some);
    }
    if crest.required_level > owner.level {
        return system_message("SMT_BATTLE_USE_ITEM_DISABLE_LEVEL", &[]).map(Some);
    }
    if catalog.knows_crest(&owner, crest.id) {
        return Ok(Some(vec![message(crest.id, KNOWN_ALREADY)?]));
    }
    let family = catalog.known_crests(&owner);
    let better = |known: &&Crest| known.family() == crest.family() && known.grade > crest.grade;
    if family.iter().copied().any(|known| better(&known)) {
        return system_message("SMT_CREST_OVERLAPPING_LOWGRADE", &[]).map(Some);
    }
    Ok(None)
}

/// Adds `crest` to `glyphs` in place of the one of its family, and switches it on when that one
/// was on and the points allow it. Returns the one it replaces. One that asks for a higher level
/// waits beside the lower one, which goes on working until then.
fn learn(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    glyphs: &mut Crests,
    crest: &Crest,
) -> Option<i32> {
    let of_family = |id: &i32| {
        let known = catalog.crest(*id);
        known.is_some_and(|known| known.family() == crest.family())
    };
    if crest.required_level > visit.character().Level.max(1) {
        if !glyphs.learned.contains(&crest.id) {
            glyphs.learned.push(crest.id);
        }
        return None;
    }
    let known = ids(&catalog.known_crests(&owner(visit)));
    let old = known.into_iter().find(of_family);
    let was_active = active(catalog, visit).iter().any(of_family);
    glyphs.learned.retain(|id| !of_family(id));
    glyphs.learned.push(crest.id);
    glyphs.active.retain(|id| !of_family(id));
    if was_active {
        glyphs.active.push(crest.id);
        let owner = owner_of(visit, glyphs);
        let fitting = ids(&catalog.fitting_crests(&owner, &glyphs.active));
        glyphs.active = fitting;
    }
    old
}

/// Teaches glyphs for GM commands; those above its level wait for it. Without any it forgets all
/// that items have taught. Returns how many the character knows then.
pub(crate) async fn gm_learn(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    crests: &[i32],
) -> io::Result<(usize, Vec<Vec<u8>>)> {
    let mut after = Crests::default();
    if !crests.is_empty() {
        after = visit.glyphs().clone();
        for crest in crests.iter().filter_map(|&id| catalog.crest(id)) {
            learn(catalog, visit, &mut after, crest);
        }
    }
    let owner = visit.character().Id;
    with_database(db.clone(), move |store| {
        store
            .learn_crests(owner, None, &after)
            .map_err(io::Error::other)
    })
    .await?;
    visit.refresh_stat_inputs().await?;
    let known = catalog.known_crests(&self::owner(visit)).len();
    let mut frames = settle(db, catalog, visit).await?;
    frames.push(visit.build_stat_update().encode()?);
    Ok((known, frames))
}
