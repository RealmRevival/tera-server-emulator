// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Ambient {
    spawn: QuestNpc,
}

pub(super) fn check(
    directory: &Path,
    manifest: &Manifest,
    findings: &mut Vec<MissingReference>,
) -> io::Result<Keys> {
    let mut npcs = Keys::new();
    let table = Table {
        directory,
        name: "npcs.tsv",
        expected: manifest.world_npcs.npc_templates,
    };
    tsv(
        &table,
        crate::combat::NPC_TABLE_HEADER,
        |[
            zone,
            template,
            shape,
            level,
            hp,
            scale,
            villager,
            _,
            appear,
            appear_task,
            hide,
            hide_task,
            exp,
            hide_at_start,
            attack,
            defence,
            size,
            wide_broadcaster,
            walk_speed,
            run_speed,
            hit_cylinders,
            anger_gauge,
            spawn_script_id,
            despawn_script_id,
            obstacle,
            body,
            elite,
            species,
            shows_target,
            shows_pick,
        ]| {
            let zone = number::<u16>("hunting zone", zone)?;
            let template = number::<u32>("NPC template", template)?;
            number::<i32>("shape", shape)?;
            number::<i32>("level", level)?;
            number::<i32>("species", species)?;
            number::<i64>("HP", hp)?;
            if !number::<f32>("attack", attack)?.is_finite()
                || !number::<f32>("defence", defence)?.is_finite()
                || number::<u8>("size", size)? > 2
            {
                return Err(invalid("invalid NPC combat stats"));
            }
            if !number::<f32>("scale", scale)?.is_finite()
                || !matches!(villager, "0" | "1")
                || !matches!(obstacle, "0" | "1")
                || !matches!(elite, "0" | "1")
                || !matches!(shows_target, "0" | "1")
                || !matches!(shows_pick, "0" | "1")
                || !matches!(hide_at_start, "0" | "1")
                || !matches!(wide_broadcaster, "0" | "1")
            {
                return Err(invalid("invalid NPC scale or flag"));
            }
            for value in [walk_speed, run_speed] {
                let speed = number::<f32>("movement speed", value)?;
                if !speed.is_finite() || !(0.0..=f32::from(i16::MAX)).contains(&speed) {
                    return Err(invalid("invalid NPC movement speed"));
                }
            }
            let cylinders: Vec<crate::combat::HitCylinder> = serde_json::from_str(hit_cylinders)?;
            if cylinders.iter().any(|body| {
                body.radius <= 0.0
                    || body.height <= 0.0
                    || ![body.radius, body.height, body.angle, body.distance, body.z]
                        .iter()
                        .all(|value| value.is_finite())
            }) {
                return Err(invalid("invalid NPC hit cylinder"));
            }
            for value in [appear, appear_task, hide, hide_task] {
                number::<i32>("quest phase", value)?;
            }
            number::<i64>("experience", exp)?;
            if number::<i64>("anger gauge", anger_gauge)? < 0 {
                return Err(invalid("invalid NPC anger gauge"));
            }
            number::<u32>("spawn script", spawn_script_id)?;
            number::<u32>("despawn script", despawn_script_id)?;
            number::<u32>("body", body)?;
            table.unique(&mut npcs, pair(zone, template))
        },
    )?;
    let mut missing = 0;
    let spawns = Table {
        directory,
        name: "spawns.tsv",
        expected: manifest.world_npcs.npc_spawns,
    };
    tsv(
        &spawns,
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz",
        |[zone, hz, template, x, y, z]| {
            number::<i32>("continent", zone)?;
            let key = pair(
                number::<u16>("hunting zone", hz)?,
                number::<u32>("NPC template", template)?,
            );
            for value in [x, y, z] {
                if !number::<f32>("position", value)?.is_finite() {
                    return Err(invalid("invalid spawn position"));
                }
            }
            missing += usize::from(!npcs.contains(&key));
            reference(
                findings,
                (spawns.name, key, "template"),
                (table.name, key, &npcs),
            );
            Ok(())
        },
    )?;
    count(
        "spawns without NPC templates",
        manifest.world_npcs.npc_spawns_without_template,
        missing,
    )?;
    let ambient = Table {
        directory,
        name: "ambient_npcs.json",
        expected: manifest.world_npcs.ambient_npc_spawns,
    };
    for row in ambient.json::<Ambient>()? {
        let key = npc_key(row.spawn);
        reference(
            findings,
            (ambient.name, key, "Spawn"),
            (table.name, key, &npcs),
        );
    }
    Ok(npcs)
}
