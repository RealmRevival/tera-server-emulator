// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Each `아이템작성` row collects `전달수량` quest items from its monsters, each kill granting one
/// with the monster's `수여확률` percent. A final objective delivers them to `대상NPC지정`.
pub(super) fn hunt_delivery(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let Some(delivery) = body.npc("대상NPC지정")? else {
        return Ok(Vec::new());
    };
    let mut objectives = Vec::new();
    for item in body.child("아이템작성")?.children()? {
        let count = item.number_at("전달수량")?;
        let mut targets = Vec::new();
        let mut credit_percents = Vec::new();
        for monster in item.child("몬스터지정")?.children()? {
            let Some(npc) = monster.npc("몬스터Id")? else {
                return Ok(Vec::new());
            };
            let percent = match monster.text("수여확률")?.trim() {
                "" => 100,
                text => match text.parse::<u8>() {
                    Ok(percent @ 1..=100) => percent,
                    _ => return Ok(Vec::new()),
                },
            };
            if !targets.contains(&npc) {
                targets.push(npc);
                credit_percents.push(percent);
            }
        }
        if count <= 0 || targets.is_empty() {
            return Ok(Vec::new());
        }
        if credit_percents.iter().all(|&percent| percent == 100) {
            credit_percents.clear();
        }
        objectives.push(Objective {
            targets,
            required_count: count,
            credit_percents,
            ..Objective::default()
        });
    }
    if objectives.is_empty() {
        return Ok(Vec::new());
    }
    objectives.push(Objective {
        targets: vec![delivery],
        required_count: 1,
        ..Objective::default()
    });
    Ok(objectives)
}

/// Each `수집아이템지정` row is one objective: kills of its monster fill `목표수량` with
/// `획득확률` percent. Rows that grant more than one per kill (`획득수량`) are not modelled.
pub(super) fn hunt_collect(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let mut objectives = Vec::new();
    for row in body.child("수집아이템지정")?.children()? {
        let Some(npc) = row.npc("몬스터Id")? else {
            return Ok(Vec::new());
        };
        let count = row.number_at("목표수량")?;
        let per_kill = match row.text("획득수량")?.trim() {
            "" => 1,
            text => text.parse::<i32>().unwrap_or(0),
        };
        let percent = match row.text("획득확률")?.trim() {
            "" => 100,
            text => match text.parse::<u8>() {
                Ok(percent @ 1..=100) => percent,
                _ => return Ok(Vec::new()),
            },
        };
        if count <= 0 || per_kill != 1 {
            return Ok(Vec::new());
        }
        objectives.push(Objective {
            targets: vec![npc],
            required_count: count,
            credit_percents: if percent == 100 {
                Vec::new()
            } else {
                vec![percent]
            },
            ..Objective::default()
        });
    }
    Ok(objectives)
}

/// A `반복Task` hunting for its items (`반복목표` 사냥): kills of the `몬스터지정` monsters grant
/// one item each with `수여확률` percent, and `아이템작성/전달수량` items complete one round.
pub(super) fn repeat_hunt(body: Node<'_>) -> io::Result<Option<Objective>> {
    if body.text("반복목표")?.trim() != "사냥" || repeat_limit(body)?.is_none() {
        return Ok(None);
    }
    let count = body.child("아이템작성")?.number_at("전달수량")?;
    let mut targets = Vec::new();
    let mut credit_percents = Vec::new();
    for monster in body.child("몬스터지정")?.children()? {
        let Some(npc) = monster.npc("몬스터Id")? else {
            return Ok(None);
        };
        let percent = match monster.text("수여확률")?.trim() {
            "" => 100,
            text => match text.parse::<u8>() {
                Ok(percent @ 1..=100) => percent,
                _ => return Ok(None),
            },
        };
        if !targets.contains(&npc) {
            targets.push(npc);
            credit_percents.push(percent);
        }
    }
    if count <= 0 || targets.is_empty() {
        return Ok(None);
    }
    if credit_percents.iter().all(|&percent| percent == 100) {
        credit_percents.clear();
    }
    Ok(Some(Objective {
        targets,
        required_count: count,
        credit_percents,
        ..Objective::default()
    }))
}

/// `반복방식` 무한 repeats without limit (0); 유한 allows `반복횟수` turn-ins.
pub(super) fn repeat_limit(body: Node<'_>) -> io::Result<Option<u32>> {
    Ok(match body.text("반복방식")?.trim() {
        "무한" => Some(0),
        "유한" => u32::try_from(body.number_at("반복횟수")?)
            .ok()
            .filter(|&limit| limit > 0),
        _ => None,
    })
}

/// `채집Task`: gather `채집물지정/콜렉션Id` until `전달아이템지정/전달수량` items are held, then
/// deliver them to `대상NPC지정`. Timed gathers are not supported.
pub(super) fn gather_delivery(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let timer = body.child("제한시간설정")?.text("제한시간")?;
    let mut nodes = body.child("채집물지정")?.children()?;
    let mut items = body.child("전달아이템지정")?.children()?;
    let (Some(node), None, Some(item), None, Some(delivery)) = (
        nodes.next(),
        nodes.next(),
        items.next(),
        items.next(),
        body.npc("대상NPC지정")?,
    ) else {
        return Ok(Vec::new());
    };
    let collection_id = node.number_at("콜렉션Id")?;
    let item_id = item.number_at("아이템Id")?;
    let count = item.number_at("전달수량")?;
    if !matches!(timer.trim(), "" | "0,0") || collection_id <= 0 || item_id <= 0 || count <= 0 {
        return Ok(Vec::new());
    }
    Ok(vec![
        Objective {
            collection_id,
            item_id: item_id as u32,
            required_count: count,
            ..Objective::default()
        },
        Objective {
            targets: vec![delivery],
            required_count: 1,
            ..Objective::default()
        },
    ])
}
