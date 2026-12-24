// SPDX-License-Identifier: AGPL-3.0-only
//! How companions grow besides eating: partners are promoted with other partners, pets evolve
//! into partners or are combined, abilities move from one companion to another, and gifts are
//! drawn anew. Each of these pays, uses up and changes everything in one transaction, or nothing.
//!
//! What a companion can do at first comes from tables. As soon as that changes, the companion
//! keeps a list of its own.

use tera_assets::{companion_draws, companion_fellowship, companion_gifts};
use tera_database::{Change, ChangeOutcome, Newborn};

use super::*;
use crate::damage::{Roll, SplitMix};

/// Where a new companion comes from (`S_REGISTER_SERVANT_RESULT@Origin`).
const COMBINED: i32 = 1;
const EVOLVED: i32 = 2;

/// Why the rules say no: the name of a message, or nothing for what no client asks.
type Refusal = &'static str;
const SILENT: Refusal = "";

pub(super) fn dice() -> SplitMix {
    SplitMix(getrandom::u64().unwrap_or_default())
}

/// One of `entries` by its weight.
fn draw<T: Copy>(entries: &[(T, f64)], rng: &mut impl Roll) -> Option<T> {
    let all: f64 = entries.iter().map(|entry| entry.1).sum();
    let mut roll = rng.unit() * all;
    let hit = entries.iter().find(|entry| {
        roll -= entry.1;
        roll < 0.0
    });
    hit.or(entries.last()).map(|entry| entry.0)
}

/// The gift a new partner of this kind comes with; none for pets.
pub(super) fn first_gifts(template: i32) -> Option<Vec<i32>> {
    another_gift(template, 0).map(|gift| vec![gift])
}

/// A gift for a partner of this kind that is not `other`.
fn another_gift(template: i32, other: i32) -> Option<i32> {
    let gifts = companion_gifts(template).iter();
    let gifts: Vec<_> = gifts.filter(|&&gift| gift != other).collect();
    let gifts: Vec<_> = gifts.into_iter().map(|&gift| (gift, 1.0)).collect();
    draw(&gifts, &mut dice())
}

/// The three places for gifts, of which the first one is in use.
pub(super) fn shown_gifts(companion: &Companion) -> Vec<ServantGift> {
    let mut places = vec![ServantGift::default(); 3];
    let gifts = companion.gifts.iter().flatten();
    for (place, &gift) in places.iter_mut().zip(gifts) {
        *place = ServantGift {
            Id: gift,
            Changeable: true,
        };
    }
    places
}

fn newborn(catalog: &RuntimeCatalog, draws: &str, rng: &mut impl Roll) -> Option<Newborn> {
    let template = catalog.companions.get(draw(companion_draws(draws), rng)?)?;
    Some(Newborn {
        template: template.id,
        energy: template.max_energy,
        gifts: first_gifts(template.id).unwrap_or_default(),
    })
}

/// Lets `decide` change the companions `ids`. What stands in the way becomes a message; `money`
/// and `item` are those for what is missing.
async fn change(
    db: Database,
    visit: &Visit,
    ids: Vec<u64>,
    (money, item): (Refusal, Refusal),
    decide: impl FnOnce(&[Companion]) -> Result<Change, Refusal> + Send + 'static,
) -> io::Result<Result<Option<i64>, Vec<Vec<u8>>>> {
    let owner = visit.character().Id;
    let ids: Vec<i64> = ids.into_iter().map(|id| id as i64).collect();
    let outcome = with_database(db, move |store| {
        let now = store.clock().now();
        store
            .change_companions(owner, &ids, now, decide)
            .map_err(io::Error::other)
    })
    .await?;
    let refusal = match outcome {
        ChangeOutcome::Done(born) => return Ok(Ok(born)),
        ChangeOutcome::Refused(refusal) => refusal,
        ChangeOutcome::LowMoney => money,
        ChangeOutcome::NoItem => item,
        ChangeOutcome::BagFull => "SMT_INVEN_FULL",
        ChangeOutcome::Dressed => "SMT_CANNOT_SERVANT_DELETE_EQUIPSTYLE",
        ChangeOutcome::Away => "SMT_CANNOT_TARGET_ADVENTURING_SERVANT",
        ChangeOutcome::Nothing => SILENT,
    };
    Ok(Err(refused(refusal)?))
}

fn refused(refusal: Refusal) -> io::Result<Vec<Vec<u8>>> {
    if refusal == SILENT {
        Ok(Vec::new())
    } else {
        system_message(refusal, &[])
    }
}

/// Whether another window or a trade uses this kind of item.
pub(super) fn is_held(visit: &Visit, item: u32) -> bool {
    let stack = StackRef::new(0, item);
    let owner = visit.character().Id;
    visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack)
}

/// The bag, the money and the companions as they are now.
pub(super) async fn refresh(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = inventory::initial(db.clone(), catalog.clone(), visit).await?;
    frames.push(list(db, &catalog, visit, WINDOW_LIST).await?);
    Ok(frames)
}

/// Uses up a partner for a level and some fellowship of another one.
pub(super) async fn promote(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_SERVANT_LEVEL_UP,
) -> io::Result<Vec<Vec<u8>>> {
    // The window waits for this answer, whatever comes of it.
    let answer = |error: i32, (level, before, after): (i32, i32, i32)| {
        S_REQUEST_SERVANT_LEVEL_UP {
            Error: error,
            MaterialId: request.MaterialId,
            CompanionId: request.CompanionId,
            Level: level,
            OldFellowship: before,
            Fellowship: after,
        }
        .encode()
    };
    if visit.companion_id() == Some(request.MaterialId) {
        let refusal = "SMT_CANNOT_PARTNER_LEVELUP_SELECT_PARTNER_SPAWNED";
        let mut frames = system_message(refusal, &[])?;
        frames.push(answer(7, (0, 0, 0))?);
        return Ok(frames);
    }
    let rules = catalog.clone();
    let (tell, result) = std::sync::mpsc::channel();
    let decide = move |companions: &[Companion]| {
        let [material, main] = companions else {
            return Err(SILENT);
        };
        let kind = |one: &Companion| rules.companions.get(one.template);
        let (Some(used), Some(grows)) = (kind(material), kind(main)) else {
            return Err(SILENT);
        };
        if !used.partner || !grows.partner {
            return Err("SMT_CANNOT_PARTNER_LEVELUP_SELECT_PET");
        }
        if material.expires_at > 0 || main.expires_at > 0 {
            return Err("SMT_CANNOT_SELECT_PARTNER_PERIOD");
        }
        if main.level >= grows.max_level {
            return Err("SMT_CANNOT_PARTNER_LEVELUP_MAXLEVEL");
        }
        if material.clothes.is_some() {
            return Err("SMT_CANNOT_PARTNER_LEVELUP_EQUIPSTYLE");
        }
        let growth = &rules.companions.growth;
        let row = growth.promotion_prices.get(main.level as usize - 1);
        let price = row.and_then(|row| row.get(material.level as usize - 1));
        let gained = draw(companion_fellowship(material.level), &mut dice());
        let (Some(&price), Some(gained)) = (price, gained) else {
            return Err(SILENT);
        };
        let mut after = main.clone();
        after.level += 1;
        after.fellowship = (after.fellowship + gained).min(growth.most_fellowship);
        let _ = tell.send((after.level, main.fellowship, after.fellowship));
        Ok(Change {
            price,
            gone: vec![material.id],
            changed: vec![after],
            ..Default::default()
        })
    };
    let ids = vec![request.MaterialId, request.CompanionId];
    let words = ("SMT_CANNOT_PARTNER_LEVELUP_LOW_MONEY", SILENT);
    if let Err(mut frames) = change(db.clone(), visit, ids, words, decide).await? {
        frames.push(answer(9, (0, 0, 0))?);
        return Ok(frames);
    }
    let result = result.try_recv().unwrap_or_default();
    if visit.companion_id() == Some(request.CompanionId) {
        visit.change_companion(|actor| (actor.Level, _, actor.Fellowship) = result);
    }
    let mut frames = vec![answer(0, result)?];
    frames.extend(refresh(db, catalog, visit).await?);
    Ok(frames)
}

/// Tries to make a partner of a pet. When it fails, the pet loses a level.
pub(super) async fn evolve(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_SERVANT_EVOLUTION,
) -> io::Result<Vec<Vec<u8>>> {
    let done = |success| S_REQUEST_SERVANT_EVOLUTION { Success: success }.encode();
    let out = visit.companion_id() == Some(request.CompanionId);
    let needed = &catalog.companions.growth.evolution.materials;
    let refusal = if out {
        Some("SMT_CANNOT_PET_EVOLUTION_SPAWNED")
    } else if needed.iter().any(|&item| is_held(visit, item)) {
        Some("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT")
    } else {
        None
    };
    if let Some(refusal) = refusal {
        let mut frames = system_message(refusal, &[])?;
        frames.push(done(false)?);
        return Ok(frames);
    }
    let rules = catalog.clone();
    let (tell, result) = std::sync::mpsc::channel();
    let decide = move |companions: &[Companion]| {
        let [pet] = companions else {
            return Err(SILENT);
        };
        let evolution = &rules.companions.growth.evolution;
        let kind = rules.companions.get(pet.template).ok_or(SILENT)?;
        if kind.partner {
            return Err("SMT_CANNOT_PET_EVOLUTION_SELECT_PARTNER");
        }
        if pet.expires_at > 0 {
            return Err("SMT_CANNOT_SELECT_PET_PERIOD");
        }
        if evolution.level == 0 || pet.level < evolution.level {
            return Err(SILENT);
        }
        let mut change = Change {
            price: evolution.price,
            materials: evolution.materials.clone(),
            ..Default::default()
        };
        let mut rng = dice();
        if rng.unit() < constant("companion_evolution_chance") {
            let born = newborn(&rules, "partner", &mut rng).ok_or(SILENT)?;
            let _ = tell.send(Ok(born.template));
            change.gone.push(pet.id);
            change.born = Some(born);
        } else {
            let mut after = pet.clone();
            let lost = constant("companion_evolution_loss") as i32;
            after.level = (after.level - lost).max(1);
            after.exp = 0;
            let _ = tell.send(Err((shown_name(pet, kind), after.level)));
            change.changed.push(after);
        }
        Ok(change)
    };
    let words = (
        "SMT_CANNOT_PET_EVOLUTION_LOW_MONEY",
        "SMT_CANNOT_PET_EVOLUTION_NOT_ENOUGH_MATERIAL",
    );
    let ids = vec![request.CompanionId];
    let born = match change(db.clone(), visit, ids, words, decide).await? {
        Ok(born) => born,
        Err(mut frames) => {
            frames.push(done(false)?);
            return Ok(frames);
        }
    };
    let mut frames = vec![done(born.is_some())?];
    match result.try_recv() {
        Ok(Ok(template)) => frames.push(register(born, true, template, EVOLVED)?),
        Ok(Err((name, level))) => {
            let level = level.to_string();
            let words = [("ServantName", name.as_str()), ("level", level.as_str())];
            frames.extend(system_message("SMT_PET_EVOLUTION_FAIL", &words)?);
        }
        Err(_) => {}
    }
    frames.extend(refresh(db, catalog, visit).await?);
    Ok(frames)
}

fn register(born: Option<i64>, partner: bool, template: i32, origin: i32) -> io::Result<Vec<u8>> {
    S_REGISTER_SERVANT_RESULT {
        CompanionId: born.unwrap_or_default() as u64,
        Type: i32::from(partner),
        ServantId: template,
        Origin: origin,
        ..Default::default()
    }
    .encode()
}

/// The chance that two pets make a partner, by the sum of their levels.
fn partner_chance(levels: i32) -> f64 {
    let curve = constant("companion_combining_scale")
        / (f64::from(levels) + constant("companion_combining_levels"));
    curve + constant("companion_combining_base")
}

/// Makes one companion of two pets: a partner, or a pet without abilities.
pub(super) async fn combine(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_SERVANT_COMPOSE,
) -> io::Result<Vec<Vec<u8>>> {
    let ids = vec![request.CompanionId, request.OtherId];
    if visit.companion_id().is_some_and(|out| ids.contains(&out)) {
        return system_message("SMT_CANNOT_PET_MIX_SPAWNED", &[]);
    }
    let rules = catalog.clone();
    let (tell, result) = std::sync::mpsc::channel();
    let decide = move |companions: &[Companion]| {
        for one in companions {
            let kind = rules.companions.get(one.template).ok_or(SILENT)?;
            if kind.partner {
                return Err("SMT_CANNOT_PET_MIX_SELECT_PARTNER");
            }
            if one.expires_at > 0 {
                return Err("SMT_CANNOT_SELECT_PET_PERIOD");
            }
        }
        let levels = companions.iter().map(|one| one.level).sum();
        let mut rng = dice();
        let partner = rng.unit() < partner_chance(levels);
        let draws = if partner { "partner" } else { "pet" };
        let born = newborn(&rules, draws, &mut rng).ok_or(SILENT)?;
        let _ = tell.send((partner, born.template));
        Ok(Change {
            price: rules.companions.growth.combining_price,
            gone: companions.iter().map(|one| one.id).collect(),
            born: Some(born),
            ..Default::default()
        })
    };
    let words = ("SMT_CANNOT_PET_MIX_LOW_MONEY", SILENT);
    let born = match change(db.clone(), visit, ids, words, decide).await? {
        Ok(born) => born,
        Err(frames) => return Ok(frames),
    };
    let (partner, template) = result.try_recv().unwrap_or_default();
    let mut frames = vec![register(born, partner, template, COMBINED)?];
    frames.extend(refresh(db, catalog, visit).await?);
    Ok(frames)
}

/// Moves abilities from one companion to a partner.
pub(super) async fn transfer(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_ABILITY_TRANSFER,
) -> io::Result<Vec<Vec<u8>>> {
    let done = |success| S_REQUEST_ABILITY_TRANSFER { Success: success }.encode();
    let ids = vec![request.CompanionId, request.SourceId];
    if visit.companion_id().is_some_and(|out| ids.contains(&out)) {
        let mut frames = system_message("SMT_CANNOT_TRANSFER_ABILITY_SPAWNED", &[])?;
        frames.push(done(false)?);
        return Ok(frames);
    }
    let rules = catalog.clone();
    let wanted: Vec<i32> = request.Abilities.iter().map(|one| one.Id).collect();
    let (tell, result) = std::sync::mpsc::channel();
    let decide = move |companions: &[Companion]| {
        let [learns, source] = companions else {
            return Err(SILENT);
        };
        let kind = |one: &Companion| rules.companions.get(one.template).ok_or(SILENT);
        let (pupil, teacher) = (kind(learns)?, kind(source)?);
        if learns.expires_at > 0 || source.expires_at > 0 {
            return Err("SMT_CANNOT_SELECT_PARTNER_PERIOD");
        }
        if !pupil.partner || !tera_assets::companion_learns(pupil.id) {
            return Err("SMT_CANNOT_TRANSFER_ABILITY");
        }
        let (mut has, mut keeps) = (own_abilities(learns), own_abilities(source));
        let category = |id: i32| rules.companions.ability(id).map(|known| known.category);
        let mut price = 0;
        for &id in &wanted {
            let place = keeps.iter().position(|&own| own == id).ok_or(SILENT)?;
            let known = rules.companions.ability(id).ok_or(SILENT)?;
            let Some(becomes) = known.transfer else {
                return Err("SMT_CANNOT_TRANSFER_ABILITY_DISABLE");
            };
            let new = category(becomes.ability).ok_or(SILENT)?;
            if has.iter().any(|&own| category(own) == Some(new)) {
                return Err("SMT_CANNOT_TRANSFER_ABILITY_SAME_CATEGORY");
            }
            keeps.remove(place);
            has.push(becomes.ability);
            price += becomes.price;
        }
        if wanted.is_empty() {
            return Err(SILENT);
        }
        if has.len() > constant("companion_abilities") as usize {
            return Err("SMT_CANNOT_TRANSFER_ABILITY_MAXCOUNT");
        }
        let _ = tell.send((shown_name(source, teacher), shown_name(learns, pupil)));
        let changed = [(learns, has), (source, keeps)].map(|(one, abilities)| Companion {
            abilities: Some(abilities),
            ..one.clone()
        });
        Ok(Change {
            price,
            changed: changed.into(),
            ..Default::default()
        })
    };
    let words = ("SMT_CANNOT_TRANSFER_ABILITY_LOW_MONEY", SILENT);
    if let Err(mut frames) = change(db.clone(), visit, ids, words, decide).await? {
        frames.push(done(false)?);
        return Ok(frames);
    }
    let (source, learns) = result.try_recv().unwrap_or_default();
    let words = [
        ("SubServantName", source.as_str()),
        ("MainServantName", learns.as_str()),
    ];
    let mut frames = vec![done(true)?];
    frames.extend(system_message("SMT_TRANSFER_ABILITY_COMPLETE", &words)?);
    frames.extend(refresh(db, catalog, visit).await?);
    Ok(frames)
}

/// Takes an ability from a companion that was taught.
pub(super) async fn forget(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_DELETE_SERVANT_ABILITY,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.companion_id() == Some(request.CompanionId) {
        return system_message("SMT_CANNOT_DELETE_ABILITY_SPAWNED", &[]);
    }
    let known = catalog.companions.ability(request.Ability);
    if !known.is_some_and(|ability| ability.deletable) {
        return Ok(Vec::new());
    }
    let decide = move |companions: &[Companion]| {
        let mut after = companions[0].clone();
        let mut abilities = own_abilities(&after);
        let place = abilities.iter().position(|&own| own == request.Ability);
        abilities.remove(place.ok_or(SILENT)?);
        after.abilities = Some(abilities);
        Ok(Change {
            changed: vec![after],
            ..Default::default()
        })
    };
    let ids = vec![request.CompanionId];
    match change(db.clone(), visit, ids, (SILENT, SILENT), decide).await? {
        Ok(_) => Ok(vec![list(db, &catalog, visit, WINDOW_LIST).await?]),
        Err(frames) => Ok(frames),
    }
}

/// Draws another gift for a partner in the place of one.
pub(super) async fn change_gift(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_CHANGE_SERVANT_CONDITIONAL_SKILL,
) -> io::Result<Vec<Vec<u8>>> {
    let voucher = catalog.companions.growth.gift_voucher;
    // The client has no words for a partner that is out; it does not offer it.
    if voucher == 0 || visit.companion_id() == Some(request.CompanionId) {
        return Ok(Vec::new());
    }
    if is_held(visit, voucher) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let (tell, result) = std::sync::mpsc::channel();
    let decide = move |companions: &[Companion]| {
        let mut after = companions[0].clone();
        let gifts = after.gifts.as_mut().ok_or(SILENT)?;
        let place = gifts.iter_mut().find(|gift| **gift == request.Gift);
        let place = place.ok_or(SILENT)?;
        *place = another_gift(companions[0].template, request.Gift).ok_or(SILENT)?;
        let _ = tell.send(*place);
        Ok(Change {
            materials: vec![voucher],
            changed: vec![after],
            ..Default::default()
        })
    };
    let words = (SILENT, "SMT_CANNOT_CONDITIONALSKILL_CHANGE_NO_ITEM");
    let ids = vec![request.CompanionId];
    if let Err(frames) = change(db.clone(), visit, ids, words, decide).await? {
        return Ok(frames);
    }
    let news = S_CHANGE_SERVANT_CONDITIONAL_SKILL {
        CompanionId: request.CompanionId,
        Gift: result.try_recv().unwrap_or_default(),
    };
    // The list first: the client looks the gift up there.
    let mut frames = refresh(db, catalog, visit).await?;
    frames.push(news.encode()?);
    Ok(frames)
}

/// Uses an item that makes room for more companions.
pub(crate) async fn make_room(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    (item, db_id): (u32, Option<i64>),
    more: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let first = catalog.companions.storage;
    let most = catalog.companions.growth.most_places.saturating_sub(first);
    let places = with_database(db.clone(), move |store| {
        store
            .add_companion_places(owner, (item, db_id), more, most)
            .map_err(io::Error::other)
    })
    .await?;
    let Some(places) = places else {
        return system_message("SMT_CANNOT_INCREASE_SERVANT_STORAGE_SIZE", &[]);
    };
    let grown = S_INCREASE_SERVANT_STORAGE_COUNT {
        Storage: (first + places) as i32,
    };
    let mut frames = vec![grown.encode()?];
    frames.extend(system_message("SMT_INCREASE_SERVANT_STORAGE_SIZE", &[])?);
    frames.extend(refresh(db, catalog, visit).await?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(f64);
    impl Roll for Fixed {
        fn unit(&mut self) -> f64 {
            self.0
        }
    }

    #[test]
    fn higher_pets_make_a_partner_more_often() {
        let near = |levels, chance: f64| (partner_chance(levels) - chance).abs() < 0.002;
        assert!(near(2, 0.258) && near(10, 0.400) && near(20, 1.0));
        let chances: Vec<f64> = (2..=20).map(partner_chance).collect();
        assert!(chances.is_sorted() && chances[0] > 0.25);
    }

    #[test]
    fn a_draw_follows_the_weights() {
        let entries = [(1, 0.2), (2, 0.7), (3, 0.1)];
        let drawn = |roll| draw(&entries, &mut Fixed(roll));
        assert_eq!(
            [0.0, 0.19, 0.21, 0.89, 0.91, 0.999].map(drawn),
            [1, 1, 2, 2, 3, 3].map(Some)
        );
        assert_eq!(draw::<i32>(&[], &mut Fixed(0.5)), None);
    }

    /// The gains of GF's texts: 3 or 4 at level 1, up to 6 from level 8 on.
    #[test]
    fn what_a_promotion_gives_depends_on_the_level_of_the_material() {
        let range = |level| {
            let gains = companion_fellowship(level).iter().map(|gain| gain.0);
            (gains.clone().min(), gains.max())
        };
        assert_eq!(range(1), (Some(3), Some(4)));
        for (levels, least, most) in [(2..=4, 3, 5), (5..=7, 4, 5), (8..=10, 5, 6)] {
            for level in levels {
                assert_eq!(range(level), (Some(least), Some(most)), "{level}");
            }
        }
        for level in 1..=10 {
            let sum: f64 = companion_fellowship(level).iter().map(|gain| gain.1).sum();
            assert!((sum - 1.0).abs() < 1e-9);
        }
        assert!(companion_fellowship(11).is_empty());
    }

    #[test]
    fn another_gift_is_never_the_same() {
        for _ in 0..200 {
            let gift = another_gift(1001, 2).unwrap();
            assert!(gift != 2 && companion_gifts(1001).contains(&gift));
        }
        assert_eq!(first_gifts(84), None, "pets have none");
    }
}
