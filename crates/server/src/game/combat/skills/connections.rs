// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn emits_abnormality(skill: &tera_datacenter::PlayerSkill, abnormality_id: u32) -> bool {
    skill
        .connection_effect
        .is_some_and(|effect| effect.abnormality_id == abnormality_id)
        || [&skill.self_abnormalities, &skill.start_abnormalities]
            .into_iter()
            .flatten()
            .any(|effect| effect.abnormality_id == abnormality_id)
}

fn is_chain_marker_abnormality(
    catalog: &RuntimeCatalog,
    template: u32,
    button_skill: &tera_datacenter::PlayerSkill,
    abnormality_id: u32,
) -> bool {
    emits_abnormality(button_skill, abnormality_id)
        || button_skill.connections.iter().any(|rule| {
            catalog
                .combat
                .player_skill(template, rule.skill_id)
                .is_some_and(|target| emits_abnormality(target, abnormality_id))
        })
}

/// Whether `off` ends what `on` has switched on, a stance or an aura: the two skills lead to each
/// other, and the character still has what `on` gives.
fn switched_on(
    visit: &Visit,
    on: &tera_datacenter::PlayerSkill,
    off: &tera_datacenter::PlayerSkill,
) -> bool {
    on.next_skill_id == off.skill_id
        && off.next_skill_id == on.skill_id
        && on
            .self_abnormalities
            .iter()
            .any(|given| visit.has_abnormality(given.abnormality_id))
}

/// The button through which the character may start `skill` now, a skill that nobody learns.
///
/// It is a further step of a chain. Either its button would play it if pressed, and then it costs
/// what the button costs. Or the running skill, or one that has just ended, leads to it by a way
/// whose condition the server does not know; then it counts as a button of its own. So does the
/// skill that ends a stance or an aura, for as long as that lasts.
pub(in crate::game::combat) fn opened_by(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    skill: u32,
) -> Option<u32> {
    let template = visit.template_id();
    let now = tokio::time::Instant::now();
    let buttons = visit.learned_skills().iter().copied();
    let mut pressed = buttons.chain(visit.unlocked_skills()).filter(|&button| {
        // The skill that a button turns into is another name for it.
        let turns_into = catalog.combat.player_skill(template, button);
        turns_into.is_some_and(|button| button.redirect_skill_id == skill)
            || connected_cast(catalog, visit, button, CHAIN_MEMORY)
                .is_some_and(|(id, ..)| id == skill)
    });
    if let Some(button) = pressed.next() {
        return Some(button);
    }
    let known = |id| catalog.combat.player_skill(template, id);
    let buttons = visit.learned_skills().iter().copied();
    if let Some(off) = known(skill)
        && buttons
            .chain(visit.unlocked_skills())
            .filter_map(known)
            .any(|on| switched_on(visit, on, off))
    {
        return Some(skill);
    }
    let previous = visit.combat.last_cast.as_ref()?;
    // No step follows itself, although the client data says so of some, but for the automatic
    // fire of the Gunner: shots without a cooldown.
    let fires_on =
        known(skill).is_some_and(|it| it.shot_leaves_ms.is_some() && it.cooldown_ms == 0);
    if previous.skill_id == skill && !fires_on {
        return None;
    }
    // Where the button or its first skill names the condition, that has just failed: the second
    // strike of Shining Crescent asks for seven runemarks.
    let first = known(previous.button_id);
    let buttons = visit.learned_skills().iter().copied();
    let mut family = buttons
        .chain(visit.unlocked_skills())
        .filter_map(known)
        .filter(|button| button.redirect_skill_id == previous.button_id)
        .chain(first);
    if family.any(|it| it.connections.iter().any(|rule| rule.skill_id == skill)) {
        return None;
    }
    // The first skill of the chain speaks for itself, not for later steps.
    let button = first
        .filter(|first| [first.skill_id, first.redirect_skill_id].contains(&previous.skill_id));
    let leads = known(previous.skill_id)
        .into_iter()
        .chain(button)
        .any(|prior| {
            let known = |rule: &tera_datacenter::SkillConnection| rule.skill_id == skill;
            prior.next_skill_id == skill
                || prior.connect_next_skill_id == skill
                || prior.opens.contains(&skill) && !prior.connections.iter().any(known)
        });
    (leads && previous.ready_at <= now && now < previous.expires_at + CHAIN_MEMORY).then_some(skill)
}

/// What the button `requested` plays now, with the button it stands for and the mark that this
/// uses up. The running skill goes on with its chain for `memory` after the usual time.
pub(in crate::game::combat) fn connected_cast(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    requested: u32,
    memory: Duration,
) -> Option<(u32, u32, Option<u32>)> {
    let now = tokio::time::Instant::now();
    let previous = visit
        .combat
        .last_cast
        .as_ref()
        .filter(|cast| cast.expires_at + memory > now);
    connected_cast_after(catalog, visit, requested, previous)
}

/// Whether `skill_id`, resolved from the `requested` button, continues the playing skill: a
/// category or `connectNextSkill` chain that would not resolve without it, or a chain marker
/// abnormality.
pub(super) fn chains_from_previous(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    requested: u32,
    skill_id: u32,
    consumed_abnormality: Option<u32>,
) -> bool {
    consumed_abnormality.is_some()
        || connected_cast_after(catalog, visit, requested, None).map(|(id, ..)| id)
            != Some(skill_id)
}

fn connected_cast_after(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    requested: u32,
    previous: Option<&LastCast>,
) -> Option<(u32, u32, Option<u32>)> {
    let template = visit.template_id();
    let now = tokio::time::Instant::now();
    let previous_skill =
        previous.and_then(|cast| catalog.combat.player_skill(template, cast.skill_id));
    let mut button = catalog
        .combat
        .change_skill_button(template, requested)
        .unwrap_or(requested);
    let Some(mut button_skill) = catalog.combat.player_skill(template, button) else {
        return Some((requested, button, None));
    };
    let matches = |rule: &tera_datacenter::SkillConnection| {
        let excluded = previous_skill.is_some_and(|prior| {
            rule.excluded_categories
                .iter()
                .any(|category| prior.categories.contains(category))
        });
        !excluded
            && if let Some(crest) = rule.required_crest {
                visit.has_crest(crest)
            } else if let Some(abnormality) = rule.required_abnormality {
                visit.can_inspect_abnormality(visit.game_id(), abnormality)
            } else {
                !rule.required_categories.is_empty()
                    && previous_skill.is_some_and(|prior| {
                        rule.required_categories
                            .iter()
                            .all(|category| prior.categories.contains(category))
                    })
            }
    };
    let candidates = |skill: &tera_datacenter::PlayerSkill| {
        skill
            .connections
            .iter()
            .filter(|rule| matches(rule))
            .filter_map(|rule| {
                catalog
                    .combat
                    .player_skill(template, rule.skill_id)
                    .map(|target| (target, rule.required_abnormality))
            })
            .collect::<Vec<_>>()
    };

    // Unwrap pure redirect / ChangeSkill wrappers (e.g. Valkyrie Slash 10199 -> 10100 or
    // 15100 during Ragnarok, or Brawler Counter 20100 -> 20112 after Punch even while 20111's
    // abnormality is still active) before resolving the target skill's own combo connections.
    // A `change` skill always turns into its redirect skill, also when it has stages like Blade
    // Waltz: only that skill goes on with the chain.
    let mut redirected = false;
    if !button_skill.is_connect
        && (button_skill.redirect_skill_id != 0 || button_skill.stage_durations_ms.is_empty())
    {
        let wrapper_candidates = candidates(button_skill);
        let wrapper_target = wrapper_candidates
            .iter()
            .find(|&&(target, _)| target.is_connect && !candidates(target).is_empty())
            .or_else(|| wrapper_candidates.first())
            .map(|&(target, _)| target)
            .or_else(|| {
                (button_skill.redirect_skill_id != 0)
                    .then(|| {
                        catalog
                            .combat
                            .player_skill(template, button_skill.redirect_skill_id)
                    })
                    .flatten()
            });
        if let Some(target) = wrapper_target {
            button = target.skill_id;
            button_skill = target;
            redirected = true;
        }
    }

    let mut matched = None;
    for (skill, required_abnormality) in candidates(button_skill) {
        if skill.is_connect
            && skill
                .connections
                .iter()
                .any(|rule| !rule.required_categories.is_empty())
        {
            if let Some((action, nested_abn)) = candidates(skill).first().copied() {
                let consumed = nested_abn
                    .filter(|&abn| is_chain_marker_abnormality(catalog, template, skill, abn));
                matched = Some((action, consumed));
                break;
            }
            // Nothing follows this step yet, so it plays itself (Boomerang Shuriken).
            if matched.is_none()
                && let Some(marker) = required_abnormality
                && !skill.stage_durations_ms.is_empty()
            {
                let marks = is_chain_marker_abnormality(catalog, template, button_skill, marker);
                matched = Some((skill, marks.then_some(marker)));
            }
        } else if matched.is_none() {
            let consumed = required_abnormality
                .filter(|&abn| is_chain_marker_abnormality(catalog, template, button_skill, abn));
            matched = Some((skill, consumed));
        }
    }
    if let Some((action, consumed)) = matched {
        if button_skill.is_connect
            && previous.is_some_and(|cast| cast.button_id == button && cast.ready_at > now)
        {
            return None;
        }
        return Some((action.skill_id, button, consumed));
    }
    if let Some(prior) = previous
        && let Some(previous_skill) = previous_skill
        && catalog
            .combat
            .player_skill(template, prior.button_id)
            .is_some_and(|skill| skill.is_connect)
    {
        let next = previous_skill.connect_next_skill_id;
        if next != 0
            && (button == prior.button_id || requested == next)
            && catalog.combat.player_skill(template, next).is_some()
        {
            return (prior.ready_at <= now).then_some((next, prior.button_id, None));
        }
    }
    if button_skill.is_connect
        && previous.is_some_and(|cast| cast.button_id == button && cast.ready_at > now)
    {
        return None;
    }
    if button_skill.redirect_skill_id != 0
        && catalog
            .combat
            .player_skill(template, button_skill.redirect_skill_id)
            .is_some()
    {
        return Some((button_skill.redirect_skill_id, button, None));
    }
    Some((if redirected { button } else { requested }, button, None))
}
