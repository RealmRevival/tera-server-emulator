// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn check(
    directory: &Path,
    manifest: &Manifest,
    npcs: &Keys,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    let players = Table {
        directory,
        name: "player_skills.json",
        expected: manifest.player_skills,
    };
    let rows = players.json::<PlayerSkill>()?;
    let mut player_keys = Keys::new();
    let mut skill_ids = Keys::new();
    for row in &rows {
        players.unique(&mut player_keys, pair(row.template_id, row.skill_id))?;
        skill_ids.insert(id(row.skill_id));
    }
    for row in rows {
        let key = pair(row.template_id, row.skill_id);
        for (field, target) in [
            ("RedirectSkillId", row.redirect_skill_id),
            ("NextSkillId", row.next_skill_id),
        ] {
            if target != 0 {
                reference(
                    findings,
                    (players.name, key, field),
                    (players.name, pair(row.template_id, target), &player_keys),
                );
            }
        }
    }
    let npc = Table {
        directory,
        name: "npc_skills.json",
        expected: manifest.npc_skill_groups,
    };
    let mut npc_keys = Keys::new();
    let mut attacks = 0;
    for row in npc.json::<NpcSkillGroup>()? {
        let key = pair(row.hunting_zone_id, row.template_id);
        npc.unique(&mut npc_keys, key)?;
        let mut ids = Keys::new();
        for skill in row.skills {
            npc.unique(&mut ids, id(skill.skill_id))?;
            attacks += 1;
        }
        reference(
            findings,
            (npc.name, key, "TemplateId"),
            ("npcs.tsv", key, npcs),
        );
    }
    count("NPC attack skills", manifest.npc_attack_skills, attacks)?;
    let reactions = Table {
        directory,
        name: "reactions.json",
        expected: manifest.reactions,
    };
    let mut bodies = HashSet::new();
    for row in reactions.json::<crate::BodyReaction>()? {
        if !bodies.insert((row.npc, row.body, row.motion)) {
            return Err(invalid("reactions.json: duplicate reaction of a body"));
        }
    }
    let templates = Table {
        directory,
        name: "skills.tsv",
        expected: manifest.player_template_skill_sets,
    };
    let mut template_keys = Keys::new();
    tsv(
        &templates,
        "template_id\tskill_ids",
        |[template, skills]| {
            let template = number::<u32>("player template", template)?;
            templates.unique(&mut template_keys, id(template))?;
            let mut ids = Keys::new();
            for raw in skills.split(',') {
                let skill = number::<u32>("skill ID", raw)?;
                templates.unique(&mut ids, id(skill))?;
                reference(
                    findings,
                    (templates.name, pair(template, skill), "skill_ids"),
                    (players.name, pair(template, skill), &player_keys),
                );
            }
            Ok(())
        },
    )?;

    let classes: BTreeMap<i32, Vec<SkillGrant>> = read_json(directory, "class_skills.json")?;
    count(
        "class skill groups",
        manifest.class_skill_groups,
        classes.len(),
    )?;
    count(
        "class skill grants",
        manifest.class_skill_grants,
        classes.values().map(Vec::len).sum(),
    )?;
    for (class, grants) in classes {
        let mut unique = HashSet::new();
        for grant in grants {
            let skill = i64::try_from(grant.skill_id)
                .map_err(|_| invalid("class_skills.json: invalid skill ID"))?;
            if !unique.insert((skill, grant.race, grant.gender, grant.is_active)) {
                return Err(invalid(format!(
                    "class_skills.json: duplicate grant for class {class} and skill {skill}"
                )));
            }
            reference(
                findings,
                ("class_skills.json", pair(class, skill), "SkillId"),
                ("player skill IDs", id(skill), &skill_ids),
            );
        }
    }
    Ok(())
}
