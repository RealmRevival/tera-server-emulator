// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn reconcile_visibility(
    visit: &mut Visit,
    catalog: &RuntimeCatalog,
    mut desired: Vec<(QuestWorkObject, QuestPosition, bool)>,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let mut retained = Vec::new();
    for mut existing in visit.work_objects.visible.drain(..) {
        if let Some(index) = desired.iter().position(|(t, p, _)| {
            t.template_id == existing.template.template_id && *p == existing.position
        }) {
            let (_, _, interactive) = desired.remove(index);
            if existing.available != interactive && !existing.in_use {
                existing.available = interactive;
                frames.push(
                    S_SET_WORKOBJECT {
                        GameId: existing.game_id,
                        State: if interactive {
                            WORK_READY
                        } else {
                            WORK_INACTIVE
                        },
                    }
                    .encode()?,
                );
            }
            retained.push(existing);
        } else {
            if visit
                .work_objects
                .active
                .as_ref()
                .is_some_and(|a| a.game_id == existing.game_id)
            {
                visit.work_objects.active = None;
            }
            frames.push(
                S_DESPAWN_WORKOBJECT {
                    GameId: existing.game_id,
                    ..Default::default()
                }
                .encode()?,
            );
        }
    }
    visit.work_objects.visible = retained;

    // Spawn newly required work objects.
    for (template, position, interactive) in desired {
        let game_id = NEXT_WORK_ID.fetch_add(1, Ordering::Relaxed);
        let state = if interactive {
            WORK_READY
        } else {
            WORK_INACTIVE
        };
        frames.push(
            S_SPAWN_WORKOBJECT {
                GameId: game_id,
                TemplateId: template.template_id,
                X: position.x,
                Y: position.y,
                Z: position.z,
                Heading: catalog
                    .work_object_heading(template.template_id, position)
                    .unwrap_or_default(),
                Status: state as i32,
                ..Default::default()
            }
            .encode()?,
        );
        frames.push(
            S_SET_WORKOBJECT {
                GameId: game_id,
                State: state,
            }
            .encode()?,
        );
        visit.work_objects.visible.push(VisibleWork {
            game_id,
            template,
            position,
            in_use: false,
            available: interactive,
        });
    }

    Ok(())
}
