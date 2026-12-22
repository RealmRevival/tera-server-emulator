// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::atomic::{AtomicU64, Ordering};
use tera_datacenter::ActorTemplate;
use tera_protocol::packets::{S_DESPAWN_NPC, S_SPAWN_NPC};

static NEXT_ID: AtomicU64 = AtomicU64::new(0x0000_C000_0000_0000);

/// A fresh game ID for an actor.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub fn spawn(template: ActorTemplate, position: [f32; 3]) -> S_SPAWN_NPC {
    let [x, y, z] = position;
    S_SPAWN_NPC {
        GameId: next_id(),
        X: x,
        Y: y,
        Z: z,
        HuntingZoneId: template.hunting_zone_id,
        TemplateId: template.template_id,
        ShapeId: template.shape_id,
        ..Default::default()
    }
}

pub fn despawn(actor: &S_SPAWN_NPC) -> S_DESPAWN_NPC {
    S_DESPAWN_NPC {
        GameId: actor.GameId,
        X: actor.X,
        Y: actor.Y,
        Z: actor.Z,
        ..Default::default()
    }
}
