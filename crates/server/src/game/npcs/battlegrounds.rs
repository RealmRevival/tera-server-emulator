// SPDX-License-Identifier: AGPL-3.0-only
//! Puts the monsters of battlegrounds into their matches.

use super::{events::notify_space, *};
use crate::battlegrounds::Arrival;

impl NpcRegistry {
    pub(crate) fn bring_monsters(&mut self, online: &Online, arrivals: &[Arrival]) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let catalog = &*catalog;
        for &Arrival { space, monster } in arrivals {
            let spawn = tera_datacenter::NpcSpawn {
                zone_id: space.zone_id(),
                npc: tera_datacenter::QuestNpc {
                    hunting_zone_id: monster.hunting_zone_id,
                    template_id: monster.template_id,
                },
                xyz: monster.xyz,
                heading: monster.heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            let Some(npc) = self.insert_spawn(space, catalog, &spawn, None) else {
                continue;
            };
            // It belongs to no territory, but like those it does not come back by itself: the
            // match calls it again.
            npc.event_territory = Some(0);
            let id = npc.game_id;
            if let Some(duration) = catalog.abnormality_duration(monster.carries) {
                let by = events::Applied {
                    catalog,
                    now: Instant::now(),
                    source: id,
                    caster: None,
                    strength: 1.0,
                };
                npc.apply_abnormality(monster.carries, duration, by);
            }
            notify_space(online, space, || crate::online::WorkEvent::RefreshNpcs);
            if let Some(announcement) = monster.announcement
                && let Ok(frame) = (S_QUEST_BALLOON {
                    Source: id,
                    Message: format!("@monsterBehavior:{announcement}"),
                })
                .encode()
            {
                broadcast_space(online, space, &frame);
            }
        }
    }
}
