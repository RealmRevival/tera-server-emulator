// SPDX-License-Identifier: AGPL-3.0-only

use std::{io, sync::Arc};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    world::Visit,
};

const MAX_GLYPH_POINTS: i32 = 55;
/// Zone and position of the safe village.
pub(crate) fn safe_village() -> (i32, [f32; 3]) {
    (SAFE_VILLAGE_ZONE, SAFE_VILLAGE_XYZ)
}

const SAFE_VILLAGE_ZONE: i32 = 5;
const SAFE_VILLAGE_XYZ: [f32; 3] = [16260.0, 1253.0, -4410.0];

pub async fn crest_info(db: Database, owner: i32) -> io::Result<Vec<u8>> {
    let crests = with_database(db, move |store| {
        store.active_crests(owner).map_err(io::Error::other)
    })
    .await?;
    let active_points = (crests.len() as i32 * 3).min(MAX_GLYPH_POINTS);
    S_CREST_INFO {
        Crests: crests
            .into_iter()
            .map(|id| CrestEntry {
                Id: id,
                Enable: true,
            })
            .collect(),
        Points: MAX_GLYPH_POINTS,
        PointsActive: active_points,
    }
    .encode()
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    match code {
        opcode::C_CREST_APPLY => {
            let req = C_CREST_APPLY::decode(packet)?;
            if req.Id <= 0 {
                return Ok(Vec::new());
            }
            with_database(db.clone(), move |store| {
                store
                    .set_crest(owner, req.Id, req.Enable)
                    .map_err(io::Error::other)
            })
            .await?;
            visit.refresh_stat_inputs().await?;
            Ok(vec![
                S_CREST_APPLY {
                    Id: req.Id,
                    Enable: req.Enable,
                }
                .encode()?,
                crest_info(db, owner).await?,
            ])
        }
        opcode::C_CREST_APPLY_LIST => {
            let req = C_CREST_APPLY_LIST::decode(packet)?;
            let ids: Vec<i32> = req.Glyphs.into_iter().map(|g| g.Id).collect();
            with_database(db.clone(), move |store| {
                store.replace_crests(owner, &ids).map_err(io::Error::other)
            })
            .await?;
            visit.refresh_stat_inputs().await?;
            Ok(vec![crest_info(db, owner).await?])
        }
        opcode::C_CREST_DISAPPLY_ALL => {
            with_database(db.clone(), move |store| {
                store.replace_crests(owner, &[]).map_err(io::Error::other)
            })
            .await?;
            visit.refresh_stat_inputs().await?;
            Ok(vec![crest_info(db, owner).await?])
        }
        opcode::C_LIST_PARCEL => {
            let req = C_LIST_PARCEL::decode(packet)?;
            let parcels = with_database(db, move |store| {
                store.list_parcels(owner).map_err(io::Error::other)
            })
            .await?;
            let total = parcels.len() as i32;
            let messages = parcels
                .into_iter()
                .map(|p| ParcelListEntry {
                    Sender: p.sender,
                    Title: p.title,
                    Id: p.id,
                    Type: 0,
                    Status: p.status,
                    ExpireTime: 86_400 * 30,
                    Money: p.money,
                })
                .collect();
            Ok(vec![
                S_LIST_PARCEL {
                    Messages: messages,
                    Type: req.Type,
                    TotalCount: total,
                    Page: req.Page,
                }
                .encode()?,
            ])
        }
        opcode::C_SHOW_PARCEL_MESSAGE => {
            let req = C_SHOW_PARCEL_MESSAGE::decode(packet)?;
            let parcel = with_database(db, move |store| {
                let parcel = store.get_parcel(owner, req.Id).map_err(io::Error::other)?;
                if parcel.is_some() {
                    store
                        .mark_parcel_read(owner, req.Id)
                        .map_err(io::Error::other)?;
                }
                Ok(parcel)
            })
            .await?;
            let Some(p) = parcel else {
                return Ok(Vec::new());
            };
            let items = if p.item_id > 0 && p.item_amount > 0 {
                vec![ParcelItemEntry {
                    Id: p.item_id as i32,
                    Amount: p.item_amount as i32,
                    Enchant: 0,
                }]
            } else {
                Vec::new()
            };
            Ok(vec![
                S_SHOW_PARCEL_MESSAGE {
                    Items: items,
                    Sender: p.sender,
                    Title: p.title,
                    Body: p.body,
                    Id: p.id,
                    Type: 0,
                    Money: p.money,
                }
                .encode()?,
            ])
        }
        opcode::C_RECV_PARCEL => {
            let req = C_RECV_PARCEL::decode(packet)?;
            let claimed = with_database(db.clone(), move |store| {
                store.claim_parcel(owner, req.Id).map_err(io::Error::other)
            })
            .await?;
            let mut frames = vec![
                S_RECV_PARCEL {
                    Id: req.Id,
                    Success: claimed,
                }
                .encode()?,
            ];
            if claimed {
                frames.extend(inventory::initial(db, catalog, visit).await?);
            }
            Ok(frames)
        }
        opcode::C_DELETE_PARCEL => {
            let req = C_DELETE_PARCEL::decode(packet)?;
            let ids: Vec<u32> = req.Ids.into_iter().map(|e| e.Id).collect();
            let deleted = with_database(db, move |store| {
                store.delete_parcels(owner, &ids).map_err(io::Error::other)
            })
            .await?;
            Ok(vec![
                S_DELETE_PARCEL {
                    Ids: deleted
                        .into_iter()
                        .map(|id| ParcelIdEntry { Id: id })
                        .collect(),
                }
                .encode()?,
            ])
        }
        opcode::C_REQUEST_COUPON_LIST => {
            let req = C_REQUEST_COUPON_LIST::decode(packet)?;
            Ok(vec![
                S_COUPON_LIST {
                    Page: req.Page,
                    ..Default::default()
                }
                .encode()?,
            ])
        }
        opcode::C_REQUEST_RIGHT_ITEM_LIST => Ok(vec![S_RIGHT_ITEM_LIST::default().encode()?]),
        opcode::C_EVENT_GUIDE => Ok(vec![event_guide(unix_days())?]),
        opcode::C_REQUEST_ACHIEVEMENT_LIST => {
            Ok(vec![crate::achievements::list(db, &catalog, visit).await?])
        }
        opcode::C_APPLY_TITLE => {
            crate::achievements::apply_title(db, &catalog, visit, packet).await
        }
        opcode::C_SKILL_LEARN_LIST => {
            let character = visit.character();
            let (class, level, race, gender, template) = (
                character.Class,
                character.Level,
                character.Race,
                character.Gender,
                visit.template_id(),
            );
            let learned = with_database(db, move |store| {
                store.learned_skills(owner).map_err(io::Error::other)
            })
            .await?;
            let mut owned: std::collections::HashSet<u64> = catalog
                .granted_skills(class, level, template, race, gender)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            owned.extend(learned.iter().copied());
            let skills = catalog
                .learnable_skills(class, race, gender)
                .into_iter()
                .filter(|skill| !owned.contains(&skill.skill_id))
                .map(|skill| {
                    let has_prev = skill.prev_skill_id == 0 || owned.contains(&skill.prev_skill_id);
                    SkillLearnEntry {
                        RequiredSkills: (skill.prev_skill_id != 0)
                            .then_some(SkillLearnRequirement {
                                Id: skill.prev_skill_id as u32,
                                Active: skill.is_active,
                            })
                            .into_iter()
                            .collect(),
                        Id: skill.skill_id as u32,
                        Active: skill.is_active,
                        Cost: skill.cost,
                        RequiredLevel: skill.required_level.max(0) as u32,
                        Available: skill.required_level <= level && has_prev,
                        ..Default::default()
                    }
                })
                .collect();
            Ok(vec![S_SKILL_LEARN_LIST { Skills: skills }.encode()?])
        }
        // Skill advancement and class enhancement are not modelled yet. The client asks for
        // both lists at login and whenever the skill window opens; empty replies describe a
        // character with nothing advanced or unlocked.
        opcode::C_RQ_SKILL_POLISHING_LIST => {
            Ok(vec![S_RP_SKILL_POLISHING_LIST::default().encode()?])
        }
        opcode::C_RQ_SKILL_POLISHING_EXP_INFO => {
            Ok(vec![S_RP_SKILL_POLISHING_EXP_INFO::default().encode()?])
        }
        opcode::C_CLASS_ENHANCE_SKILL_LIST => {
            Ok(vec![S_CLASS_ENHANCE_SKILL_LIST::default().encode()?])
        }
        opcode::C_TELEPORT_TO_VILLAGE => {
            let owner = visit.character().Id;
            with_database(db, move |store| {
                store
                    .save_location(owner, SAFE_VILLAGE_ZONE, SAFE_VILLAGE_XYZ, 0)
                    .map_err(io::Error::other)
            })
            .await?;
            visit.teleport_to(SAFE_VILLAGE_ZONE, SAFE_VILLAGE_XYZ, 0)
        }
        // The client moves its player on the shuttle; the others see it board and leave.
        opcode::C_GET_IN_SHUTTLE => {
            let request = C_GET_IN_SHUTTLE::decode(packet)?;
            let frame = S_GET_IN_SHUTTLE {
                Shuttle: request.GameId,
                GameId: visit.game_id(),
                ShuttleX: request.ShuttleX,
                ShuttleY: request.ShuttleY,
                ShuttleZ: request.ShuttleZ,
            }
            .encode()?;
            visit.broadcast_space_except(&frame);
            Ok(vec![frame])
        }
        opcode::C_GET_OUT_SHUTTLE => {
            let request = C_GET_OUT_SHUTTLE::decode(packet)?;
            let frame = S_GET_OUT_SHUTTLE {
                Shuttle: request.GameId,
                GameId: visit.game_id(),
                X: request.X,
                Y: request.Y,
                Z: request.Z,
            }
            .encode()?;
            visit.broadcast_space_except(&frame);
            Ok(vec![frame])
        }
        opcode::C_DUNGEON_COOL_TIME_LIST => Ok(vec![crate::dungeons::cooldowns(db, visit).await?]),
        opcode::C_RESET_ALL_DUNGEON => {
            with_database(db.clone(), move |store| {
                store.reset_dungeon_entries(owner).map_err(io::Error::other)
            })
            .await?;
            Ok(vec![crate::dungeons::cooldowns(db, visit).await?])
        }
        opcode::C_ADD_TELEPORT_TO_POS_LIST
        | opcode::C_DELETE_TELEPORT_TO_POS_LIST
        | opcode::C_TELEPORT_TO_POS
        | opcode::C_REPLY_TELEPORT => crate::teleports::dispatch(db, visit, code, packet).await,
        _ => Ok(Vec::new()),
    }
}

fn unix_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| (elapsed.as_secs() / 86_400) as i64)
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Year and month for days since 1970-01-01.
fn civil_month(days: i64) -> (i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2), month)
}

/// Attendance calendar for the current UTC month in Monday-first weeks, with no rewards.
fn event_guide(today: i64) -> io::Result<Vec<u8>> {
    let (year, month) = civil_month(today);
    let first = days_from_civil(year, month, 1);
    let next = if month == 12 {
        days_from_civil(year + 1, 1, 1)
    } else {
        days_from_civil(year, month + 1, 1)
    };
    // 1970-01-01 was a Thursday, which is index 3 in a Monday-first week.
    let mut week = first - (first + 3).rem_euclid(7);
    let mut weeks = Vec::new();
    while week < next {
        weeks.push(AttendanceWeek {
            Days: vec![AttendanceDay::default(); 7],
            Time: week * 86_400,
        });
        week += 7;
    }
    S_EVENT_GUIDE {
        Weeks: weeks,
        ..Default::default()
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_round_trip_and_event_guide_covers_the_month() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_month(days_from_civil(2026, 12, 3)), (2026, 12));
        assert_eq!(civil_month(days_from_civil(2024, 2, 29)), (2024, 2));
        // December 2026 starts on a Tuesday, so the calendar starts on Monday 30 November
        // and needs five weeks to reach 31 December.
        let today = days_from_civil(2026, 12, 3);
        let packet = S_EVENT_GUIDE::decode(&event_guide(today).unwrap()).unwrap();
        assert_eq!(packet.Weeks.len(), 5);
        assert_eq!(packet.Weeks[0].Time, days_from_civil(2026, 11, 30) * 86_400);
        assert!(packet.Weeks.iter().all(|week| week.Days.len() == 7));
    }
}
