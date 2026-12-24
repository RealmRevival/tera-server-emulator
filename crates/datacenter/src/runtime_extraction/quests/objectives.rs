// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn read_objectives<'a>(
    container: Node<'a>,
    read: impl Fn(Node<'a>) -> io::Result<Option<Objective>>,
) -> io::Result<Vec<Objective>> {
    let mut objectives = Vec::new();
    for row in container.children()? {
        let Some(objective) = read(row)? else {
            return Ok(Vec::new());
        };
        objectives.push(objective);
    }
    Ok(objectives)
}

pub(super) fn task_objectives(
    body: Node<'_>,
    name: &str,
    area: Option<&Area>,
    (quest_id, task_id): (i32, i32),
) -> io::Result<(Kind, Vec<Objective>)> {
    let result = match name {
        "사냥Task" => (
            Kind::Kill,
            read_objectives(body.child("몬스터지정")?, |node| {
                let count = node.amount("사냥마리수")?;
                Ok(node
                    .npc("몬스터Id")?
                    .filter(|_| count > 0)
                    .map(|npc| Objective {
                        targets: vec![npc],
                        required_count: count,
                        ..Objective::default()
                    }))
            })?,
        ),
        "그룹사냥Task" => (
            Kind::Kill,
            read_objectives(body.child("몬스터그룹")?, |node| {
                let count = node.number_at("사냥마리수")?;
                let mut seen = HashSet::new();
                let mut targets = Vec::new();
                for entry in node.child("몬스터지정")?.children()? {
                    let Some(target) = entry.npc("몬스터Id")? else {
                        return Ok(None);
                    };
                    if seen.insert(target) {
                        targets.push(target);
                    }
                }
                Ok((count > 0 && !targets.is_empty()).then_some(Objective {
                    targets,
                    required_count: count,
                    ..Objective::default()
                }))
            })?,
        ),
        "방문Task" => {
            // Every NPC of the group has to be visited, in any order.
            (
                Kind::VisitNpc,
                read_objectives(body.child("방문그룹")?, |group| {
                    Ok(group.npc("NPCId")?.map(|npc| Objective {
                        targets: vec![npc],
                        required_count: 1,
                        ..Objective::default()
                    }))
                })?,
            )
        }
        "오브젝트동작Task" => (
            Kind::WorkObject,
            read_objectives(body.child("오브젝트지정")?, |node| {
                let work_object_id = node.number_at("오브젝트Id")?;
                let required_count = node.number_at("동작횟수")?;
                Ok(
                    (work_object_id > 0 && required_count > 0).then_some(Objective {
                        work_object_id,
                        required_count,
                        ..Objective::default()
                    }),
                )
            })?,
        ),
        "채집완료Task" => (Kind::Gather, gather(body)?.into_iter().collect()),
        "아이템사용Task" => (
            Kind::Unsupported,
            item_use_objective(body)?.into_iter().collect(),
        ),
        "아이템전달Task" => delivery_task(body)?,
        "PC이동Task" => (
            Kind::ReachArea,
            area.into_iter()
                .map(|area| Objective {
                    territory_id: area.territory_id,
                    required_count: 1,
                    ..Objective::default()
                })
                .collect(),
        ),
        // The client data keeps the NPC, goal territory, count and time limit without a route,
        // so the NPC follows the player instead.
        "호위Task" => (
            Kind::Escort,
            match (body.npc("대상NPC지정")?, area) {
                (Some(npc), Some(area)) => vec![Objective {
                    targets: vec![npc],
                    territory_id: area.territory_id,
                    required_count: 1,
                    ..Objective::default()
                }],
                _ => Vec::new(),
            },
        ),
        // GF keeps only the NPC and the time limit; the attacking monsters are stripped.
        "수호Task" => (
            Kind::Defend,
            body.npc("대상NPC지정")?
                .into_iter()
                .map(|npc| Objective {
                    targets: vec![npc],
                    required_count: 1,
                    ..Objective::default()
                })
                .collect(),
        ),
        "사냥전달Task" => (Kind::HuntDeliver, hunt_delivery(body)?),
        "사냥수집Task" => match hunt_collect(body)? {
            objectives if objectives.is_empty() => (Kind::Unsupported, objectives),
            objectives => (Kind::HuntCollect, objectives),
        },
        "이상상태Task" => (
            Kind::Abnormality,
            // GF keeps only the monster; the abnormality comes from the curated table.
            read_objectives(body.child("이상상태지정")?, |node| {
                Ok(node.npc("몬스터Id")?.and_then(|npc| {
                    let abnormality_id = tera_assets::quest_task_abnormality(
                        quest_id,
                        task_id,
                        npc.hunting_zone_id,
                        npc.template_id,
                    )?;
                    Some(Objective {
                        targets: vec![npc],
                        required_count: 1,
                        abnormality_id,
                        ..Objective::default()
                    })
                }))
            })?,
        ),
        // The body names only the dungeon; the dungeon's own events finish the task.
        "던전이벤트Task" => (
            Kind::DungeonEvent,
            vec![Objective {
                required_count: 1,
                ..Objective::default()
            }],
        ),
        "스킬타격Task" => (
            Kind::SkillHit,
            read_objectives(body.child("스킬지정")?, |node| {
                let skill_id = node.number_at("스킬Id")?.max(0) as u32;
                let required_count = node.number_at("횟수")?.max(1);
                let target = node.npc("대상NPC지정")?;
                Ok((skill_id > 0).then(|| Objective {
                    targets: target.into_iter().collect(),
                    required_count,
                    skill_id,
                    ..Objective::default()
                }))
            })?,
        ),
        "소셜Task" => {
            let social_id = match body.number_at("소셜ID")?.max(0) as u32 {
                0 => tera_assets::quest_task_social(quest_id, task_id).unwrap_or(0),
                authored => authored,
            };
            (
                Kind::Social,
                if social_id > 0 {
                    vec![Objective {
                        required_count: 1,
                        social_id,
                        ..Objective::default()
                    }]
                } else {
                    Vec::new()
                },
            )
        }
        "낚시성공Task" => (
            Kind::Fish,
            vec![Objective {
                required_count: body.number_at("횟수")?.max(1),
                ..Objective::default()
            }],
        ),
        "수호자임무보상획득Task" => (
            Kind::GuardianReward,
            vec![Objective {
                required_count: body.number_at("횟수")?.max(1),
                ..Objective::default()
            }],
        ),
        "수호자임무점수획득Task" => (
            Kind::GuardianPoints,
            vec![Objective {
                required_count: body.number_at("획득점수")?.max(1),
                ..Objective::default()
            }],
        ),
        "반복Task" => (Kind::RepeatHunt, repeat_hunt(body)?.into_iter().collect()),
        "채집Task" => (Kind::GatherDeliver, gather_delivery(body)?),
        "조건Task" => condition(body)?,
        "분기Task" => (
            Kind::Branch,
            body.npc("대상NPC지정")?
                .into_iter()
                .map(|npc| Objective {
                    targets: vec![npc],
                    required_count: 1,
                    ..Objective::default()
                })
                .collect(),
        ),
        "찔러준아이템전달Task" => {
            let objectives = body
                .npc("대상NPC지정")?
                .into_iter()
                .map(|npc| Objective {
                    targets: vec![npc],
                    required_count: 1,
                    ..Objective::default()
                })
                .collect();
            (Kind::DeliverWorkSample, objectives)
        }
        _ => (Kind::Unsupported, Vec::new()),
    };
    Ok(result)
}

/// `조건Task` completed by one `완료조건`: using `아이템갯수` of `아이템사용/아이템Id`, or learning
/// `스킬습득/스킬Id`. Gamble attempts are not supported.
fn condition(body: Node<'_>) -> io::Result<(Kind, Vec<Objective>)> {
    let mut conditions = body.child("완료조건")?.children()?;
    let (Some(condition), None) = (conditions.next(), conditions.next()) else {
        return Ok((Kind::Unsupported, Vec::new()));
    };
    Ok(match condition.name()?.as_str() {
        "아이템사용" => {
            let item = condition.number_at("아이템Id")?;
            let count = condition.number_at("아이템갯수")?.max(1);
            (
                Kind::ConditionUseItem,
                (item > 0)
                    .then_some(Objective {
                        item_id: item as u32,
                        required_count: count,
                        ..Objective::default()
                    })
                    .into_iter()
                    .collect(),
            )
        }
        "스킬습득" => {
            let skill = condition.number_at("스킬Id")?;
            (
                Kind::ConditionLearnSkill,
                (skill > 0)
                    .then_some(Objective {
                        skill_id: skill as u32,
                        required_count: 1,
                        ..Objective::default()
                    })
                    .into_iter()
                    .collect(),
            )
        }
        "전장승리" => {
            let battleground = condition.number_at("전장Id")?;
            (
                Kind::WinBattleground,
                (battleground > 0)
                    .then_some(Objective {
                        battleground_id: battleground as u32,
                        required_count: condition.number_at("승리횟수")?.max(1),
                        ..Objective::default()
                    })
                    .into_iter()
                    .collect(),
            )
        }
        "강화시도" => (
            Kind::ConditionEnchant,
            vec![Objective {
                required_count: condition.number_at("강화횟수")?.max(1),
                ..Objective::default()
            }],
        ),
        _ => (Kind::Unsupported, Vec::new()),
    })
}

fn gather(body: Node<'_>) -> io::Result<Option<Objective>> {
    let mut nodes = body.child("채집물지정")?.children()?;
    let mut rewards = body.child("수집아이템지정")?.children()?;
    let (Some(node), None, Some(reward), None) =
        (nodes.next(), nodes.next(), rewards.next(), rewards.next())
    else {
        return Ok(None);
    };
    let collection_id = node.number_at("콜렉션Id")?;
    let item = reward.number_at("획득아이템Id")?;
    let required_count = reward.number_at("목표수량")?;
    Ok(
        (collection_id > 0 && item > 0 && required_count > 0).then_some(Objective {
            collection_id,
            item_id: item as u32,
            required_count,
            ..Objective::default()
        }),
    )
}

fn item_use_objective(body: Node<'_>) -> io::Result<Option<Objective>> {
    let mut rows = body.child("아이템지정")?.children()?;
    let (Some(row), None) = (rows.next(), rows.next()) else {
        return Ok(None);
    };
    let item = row.number_at("아이템Id")?;
    Ok((item > 0).then_some(Objective {
        item_id: item as u32,
        required_count: 1,
        ..Objective::default()
    }))
}
