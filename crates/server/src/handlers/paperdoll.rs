// SPDX-License-Identifier: AGPL-3.0-only
//! Inspecting another character's equipment and stats (`C_REQUEST_USER_PAPERDOLL_INFO`,
//! `C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID`). The inspected player's own session answers,
//! because it holds the stats; characters that are offline cannot be inspected.

use std::io;

use tera_database::{Container, Item};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    dungeons, inventory::details::ItemDetails, online::WorkEvent, persistence::with_database,
    session::ServerContext, social::system_message, world::Visit,
};

/// Bytes of the send counter and checksum some client packets carry after the header.
const COUNTER: usize = 8;
const HEADER: usize = 4;

pub fn dispatch(
    ctx: &ServerContext,
    visit: &Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let (name, target, zoom) = if code == opcode::C_REQUEST_USER_PAPERDOLL_INFO {
        let request = C_REQUEST_USER_PAPERDOLL_INFO::decode(&without_counter(code, packet))?;
        (Some(request.Name), 0, request.Zoom)
    } else {
        let request =
            C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID::decode(&without_counter(code, packet))?;
        (None, request.GameId, request.Zoom)
    };
    let asked = ctx.players.lock().players.values().any(|player| {
        name.as_ref().map_or(player.game_id() == target, |name| {
            player.name.eq_ignore_ascii_case(name)
        }) && player
            .work_mailbox
            .try_send(WorkEvent::Inspect {
                viewer: visit.character().Id,
                zoom,
            })
            .is_ok()
    });
    if asked {
        Ok(Vec::new())
    } else {
        system_message("SMT_PAPERDOLL_CANNOT_FIND_TARGET", &[])
    }
}

/// `packet` without the send counter and checksum, when it carries them: the fixed fields of
/// the two requests tell both forms apart.
fn without_counter(code: u16, packet: &[u8]) -> Vec<u8> {
    let mut plain = packet.to_vec();
    if code == opcode::C_REQUEST_USER_PAPERDOLL_INFO {
        // The name follows its offset (2), the server ID (4) and the zoom flag (1).
        const NAME: usize = HEADER + 7;
        let offset = |at: usize| {
            packet
                .get(at..at + 2)
                .map(|bytes| usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
        };
        if offset(HEADER) != Some(NAME) && offset(HEADER + COUNTER) == Some(NAME + COUNTER) {
            plain.drain(HEADER..HEADER + COUNTER);
            plain[HEADER..HEADER + 2].copy_from_slice(&(NAME as u16).to_le_bytes());
        }
    } else if packet.len() >= HEADER + COUNTER + 9 {
        plain.drain(HEADER..HEADER + COUNTER);
    }
    let length = plain.len() as u16;
    plain[..2].copy_from_slice(&length.to_le_bytes());
    plain
}

/// Sends what `visit`'s player wears and their stats to the player `viewer`.
pub async fn show(ctx: &ServerContext, visit: &Visit, viewer: i32, zoom: bool) -> io::Result<()> {
    let info = describe(ctx, visit, zoom).await?.encode()?;
    if let Some(player) = ctx.players.lock().players.values().find(|p| p.id == viewer) {
        let _ = player.mailbox.try_send(info);
    }
    Ok(())
}

fn entry(item: &Item, owner: i32, catalog: &RuntimeCatalog) -> PaperdollItem {
    let details = ItemDetails(item);
    let [first, second, third, fourth, fifth] = details.sockets();
    PaperdollItem {
        MergedPassivities: details.merged(),
        PassivitySets: details.option_sets(catalog),
        PassivitySet: details.active_set(),
        ExtraPassivitySets: details.extra_sets(),
        Id: item.template as i32,
        DbId: item.db_id as u64,
        OwnerId: owner as u64,
        Container: Container::Equipment as i32,
        Slot: item.position.slot,
        Amount: item.amount as i32,
        Enchant: item.enchant as i32,
        Durability: 100 - item.wear.min(100) as i32,
        Soulbound: item.soulbound,
        Crystal1: first,
        Crystal2: second,
        Crystal3: third,
        Crystal4: fourth,
        Crystal5: fifth,
        ..Default::default()
    }
}

async fn describe(
    ctx: &ServerContext,
    visit: &Visit,
    zoom: bool,
) -> io::Result<S_USER_PAPERDOLL_INFO> {
    let (db, catalog) = (ctx.db.clone(), &ctx.catalog);
    let character = visit.character();
    let owner = character.Id;
    let dungeons = dungeons::entries_left(db.clone(), visit).await?;
    let (equipment, status) = with_database(db, move |store| {
        Ok((
            store
                .items(owner, Container::Equipment)
                .map_err(io::Error::other)?,
            store.description(owner).map_err(io::Error::other)?,
        ))
    })
    .await?;
    let slot = |slot: u32| {
        equipment
            .iter()
            .find(|item| item.position.slot == slot)
            .map_or(0, |item| item.template)
    };
    let (guild, guild_rank) = visit
        .online()
        .lock()
        .guilds
        .tag(owner)
        .map(|tag| (tag.name.clone(), tag.rank.clone()))
        .unwrap_or_default();
    let stats = visit.build_stat_update();
    let level = character.Level.clamp(1, tera_assets::max_level());
    let level_xp = visit.level_exp();
    Ok(S_USER_PAPERDOLL_INFO {
        Items: equipment
            .iter()
            .map(|item| entry(item, owner, catalog))
            .collect(),
        Dungeons: dungeons
            .into_iter()
            .map(|row| PaperdollDungeon {
                Id: row.Id,
                EntriesDay: row.EntriesDay,
                ..Default::default()
            })
            .collect(),
        Name: character.Name.clone(),
        Status: status,
        Guild: guild,
        GuildRank: guild_rank,
        TemplateId: visit.template_id(),
        ServerId: S_LOGIN::default().ServerId as u32,
        GameId: visit.game_id(),
        PlayerId: owner as u32,
        Level: level as u16,
        TotalXp: tera_assets::cumulative_exp(level, level_xp),
        LevelXp: level_xp,
        NextLevelXp: tera_assets::exp_to_next(level).unwrap_or(0),
        Weapon: slot(1),
        Body: slot(3),
        Hand: slot(4),
        Feet: slot(5),
        Underwear: slot(11),
        Head: slot(12),
        Face: slot(13),
        StyleHead: slot(14),
        StyleFace: slot(15),
        StyleBack: slot(18),
        StyleWeapon: slot(16),
        StyleBody: slot(17),
        StyleFootprint: slot(21),
        FlightSpeedMultiplier: stats.FlightSpeedMul,
        Zoom: zoom,
        Power: stats.Power,
        Endurance: stats.Endurance,
        CritRate: stats.CritRate,
        CritResist: stats.CritResist,
        CritPower: stats.CritPower,
        CritPowerPhysical: stats.CritPowerPhysical,
        CritPowerMagical: stats.CritPowerMagical,
        AttackSpeed: stats.AttackSpeed,
        RunSpeed: stats.RunSpeed,
        WalkSpeed: stats.WalkSpeed,
        ImpactFactor: stats.ImpactFactor,
        BalanceFactor: stats.BalanceFactor,
        TotalAttack: stats.TotalAttack,
        TotalDefense: stats.TotalDefense,
        AttackMin: stats.AttackMin,
        AttackMax: stats.AttackMax,
        AttackPhysicalMin: stats.AttackPhysicalMin,
        AttackPhysicalMax: stats.AttackPhysicalMax,
        AttackMagicalMin: stats.AttackMagicalMin,
        AttackMagicalMax: stats.AttackMagicalMax,
        Defense: stats.Defense,
        DefensePhysical: stats.DefensePhysical,
        DefenseMagical: stats.DefenseMagical,
        DefenseReductionPhysical: stats.DefenseReductionPhysical,
        DefenseReductionMagical: stats.DefenseReductionMagical,
        PiercingPhysical: stats.PiercingPhysical,
        PiercingMagical: stats.PiercingMagical,
        ResistWeakening: stats.ResistWeakening,
        ResistPeriodic: stats.ResistPeriodic,
        ResistStun: stats.ResistStun,
        PowerBonus: stats.PowerBonus,
        EnduranceBonus: stats.EnduranceBonus,
        ImpactFactorBonus: stats.ImpactFactorBonus,
        BalanceFactorBonus: stats.BalanceFactorBonus,
        RunSpeedBonus: stats.RunSpeedBonus,
        AttackSpeedBonus: stats.AttackSpeedBonus,
        CritRateBonus: stats.CritRateBonus,
        CritResistBonus: stats.CritResistBonus,
        CritPowerBonus: stats.CritPowerBonus,
        CritPowerPhysicalBonus: stats.CritPowerPhysicalBonus,
        CritPowerMagicalBonus: stats.CritPowerMagicalBonus,
        AttackMinBonus: stats.AttackMinBonus,
        AttackMaxBonus: stats.AttackMaxBonus,
        DefenseBonus: stats.DefenseBonus,
        AttackPhysicalMinBonus: stats.AttackPhysicalMinBonus,
        AttackPhysicalMaxBonus: stats.AttackPhysicalMaxBonus,
        DefensePhysicalBonus: stats.DefensePhysicalBonus,
        AttackMagicalMinBonus: stats.AttackMagicalMinBonus,
        AttackMagicalMaxBonus: stats.AttackMagicalMaxBonus,
        DefenseMagicalBonus: stats.DefenseMagicalBonus,
        DefenseReductionPhysicalBonus: stats.DefenseReductionPhysicalBonus,
        DefenseReductionMagicalBonus: stats.DefenseReductionMagicalBonus,
        PiercingPhysicalBonus: stats.PiercingPhysicalBonus,
        PiercingMagicalBonus: stats.PiercingMagicalBonus,
        ResistWeakeningBonus: stats.ResistWeakeningBonus,
        ResistPeriodicBonus: stats.ResistPeriodicBonus,
        ResistStunBonus: stats.ResistStunBonus,
        Condition: stats.Condition,
        ConditionMax: stats.ConditionMax,
        ItemLevelInventory: stats.ItemLevelInventory,
        ItemLevel: stats.ItemLevel,
        ..Default::default()
    })
}
