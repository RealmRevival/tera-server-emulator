// SPDX-License-Identifier: AGPL-3.0-only
//! Cooldowns that abnormalities start and reset (effect 261).
//!
//! The first press of a chain such as Blade Waltz costs no cooldown while the chain may go on:
//! an abnormality marks that time, and its end starts the cooldown of the button. Such a cast
//! leaves a [`Debt`]: if the mark never comes, because the cast is cut or misses, the cooldown
//! starts as soon as the chain cannot go on.

use std::collections::BTreeSet;
use tera_assets::{CooldownChange, CooldownMoment, abnormality_cooldowns};
use tera_datacenter::PlayerSkill;

use super::*;

/// A cooldown that waits for the end of a chain.
#[derive(Clone, Debug)]
pub(in crate::game::combat) struct Debt {
    /// The skill whose cooldown it is.
    holder: u32,
    /// The category of the button that the marks are about.
    category: i32,
    /// Abnormalities that say that the chain may go on.
    marks: Vec<u32>,
    /// The cast that brings them.
    pub(in crate::game::combat) action_id: u32,
    /// The marks of the cast that began the chain. The skills that a button begins with, whatever
    /// came before it, all bring the same; every further step brings others or none.
    opening: Vec<u32>,
}

impl Debt {
    /// The start of the cooldown, unless it runs already.
    fn falls_due(&self) -> CooldownChange {
        CooldownChange {
            skill_category: self.category,
            when: CooldownMoment::Ended,
            starts: true,
            only_ready: true,
        }
    }

    /// Whether it is about `button`.
    fn is_of(&self, button: &PlayerSkill) -> bool {
        button.categories.contains(&self.category)
    }

    /// Whether a cast that owes `other` would begin the chain anew.
    pub(super) fn is_begun_by(&self, other: Option<&Self>) -> bool {
        other.is_some_and(|other| other.opening == self.opening)
    }

    /// What is owed after a further step of the chain, which owes `more` itself. A step that
    /// says nothing takes the debt on: it ends with that cast, or with a mark that still runs.
    pub(super) fn go_on(before: Option<Self>, more: Option<Self>) -> Option<Self> {
        match (before, more) {
            (Some(before), Some(mut more)) => {
                more.marks.extend(before.marks);
                more.opening = before.opening;
                more.holder = before.holder;
                Some(more)
            }
            (before, more) => more.or(before),
        }
    }
}

/// Does what `change` asks for with the skills the character learned.
pub(crate) fn change_cooldowns(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    change: &CooldownChange,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if change.starts {
        if visit.combat.no_cooldown {
            return Ok(frames);
        }
        // Who owes it pays: a polishing option may have put another skill in place of the learned
        // one. Without a debt it is every learned skill of the category.
        let (paid, others): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.debts)
            .into_iter()
            .partition(|debt| debt.category == change.skill_category);
        visit.combat.debts = others;
        let mut buttons: Vec<_> = paid.iter().map(|debt| debt.holder).collect();
        if buttons.is_empty() {
            buttons.extend(visit.learned_skills());
            buttons.extend(visit.unlocked_skills());
        }
        for button in buttons {
            start_button(catalog, visit, button, change, &mut frames)?;
        }
    } else {
        reset_cooldowns(catalog, visit, &[change.skill_category], &mut frames)?;
    }
    Ok(frames)
}

/// Starts the cooldown of `button` when it has the category. A chain whose button has none of
/// its own takes that of the skill in it that has the longest, which its icon shows.
fn start_button(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    button: u32,
    change: &CooldownChange,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let template_id = visit.template_id();
    let within = |id: u32| {
        let skill = catalog.combat.player_skill(template_id, id);
        skill.filter(|skill| skill.categories.contains(&change.skill_category))
    };
    let Some(skill) = within(button) else {
        return Ok(());
    };
    let holder = if skill.cooldown_ms > 0 {
        Some(skill)
    } else {
        let rank = button / 100 * 100;
        (rank..rank + 100)
            .filter_map(within)
            .max_by_key(|skill| skill.cooldown_ms)
    };
    let Some(holder) = holder.filter(|holder| holder.cooldown_ms > 0) else {
        return Ok(());
    };
    let stacks = skill.max_stacks.max(1) as usize;
    let now = Instant::now();
    let time = Duration::from_millis(cooldown_time(visit, holder));
    let queue = visit.combat.skill_cooldowns.entry(button).or_default();
    queue.retain(|&ready| ready > now);
    if change.only_ready && !queue.is_empty() {
        return Ok(());
    }
    if stacks == 1 {
        queue.clear();
    } else if queue.len() >= stacks {
        return Ok(());
    }
    queue.push_back(queue.back().copied().unwrap_or(now) + time);
    let left = queue[0].saturating_duration_since(now).as_millis() as i32;
    let used = queue.len() as u32;
    let several = stacks > 1;
    frames.push(
        S_START_COOLTIME_SKILL {
            SkillId: encode_action_skill_id(button),
            Milliseconds: if several {
                time.as_millis() as i32
            } else {
                left
            },
            UsedStacks: if several { used } else { 0 },
            NextStackMilliseconds: if several { left } else { 0 },
        }
        .encode()?,
    );
    Ok(())
}

/// Starts the cooldowns whose chain cannot go on any more: the cast that owes them is over, and
/// none of its marks runs.
pub(in crate::game::combat) fn settle_debts(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    visit.combat.debts_changed = false;
    let running = visit.combat.active_skill.as_ref().map(|it| it.action_id);
    let (waiting, due): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.debts)
        .into_iter()
        .partition(|debt| {
            running == Some(debt.action_id)
                || debt.marks.iter().any(|&id| visit.has_abnormality(id))
        });
    visit.combat.debts = waiting;
    let mut frames = Vec::new();
    for debt in due {
        start_button(catalog, visit, debt.holder, &debt.falls_due(), &mut frames)?;
    }
    Ok(frames)
}

/// Ends the chains of a character that leaves the game: what they owe begins to run. Returns
/// their marks, which do not outlast it.
pub(crate) fn close_chains(catalog: &RuntimeCatalog, visit: &mut Visit) -> Vec<u32> {
    let mut marks = Vec::new();
    for debt in std::mem::take(&mut visit.combat.debts) {
        marks.extend(&debt.marks);
        // The client is gone.
        let mut unsent = Vec::new();
        let change = debt.falls_due();
        if let Err(error) = start_button(catalog, visit, debt.holder, &change, &mut unsent) {
            tracing::warn!("Failed to start a cooldown at logout: {error}");
        }
    }
    marks
}

/// Tells the client of the cooldowns that a character brings along.
pub(crate) fn show_cooldowns(catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    let running = visit.combat.skill_cooldowns.iter();
    running
        .filter(|(_, queue)| queue.back().is_some_and(|&ready| ready > now))
        .map(|(&id, queue)| {
            let skill = catalog.combat.player_skill(visit.template_id(), id);
            let several = skill.is_some_and(|skill| skill.max_stacks > 1);
            let left = queue[0].saturating_duration_since(now).as_millis() as i32;
            let whole = skill.map_or(left, |skill| cooldown_time(visit, skill) as i32);
            S_START_COOLTIME_SKILL {
                SkillId: encode_action_skill_id(id),
                Milliseconds: if several { whole } else { left },
                UsedStacks: if several { queue.len() as u32 } else { 0 },
                NextStackMilliseconds: if several { left } else { 0 },
            }
            .encode()
        })
        .collect()
}

/// What a cast of `played` owes when `button` turned into it: the cooldown of `holder`, if that
/// waits for the end of an abnormality that the cast may put on its caster.
pub(super) fn debt_of(button: &PlayerSkill, played: &PlayerSkill, holder: u32) -> Option<Debt> {
    let category = |id: u32| {
        abnormality_cooldowns(id)
            .iter()
            .filter(|change| change.starts)
            .map(|change| change.skill_category)
            .find(|category| button.categories.contains(category))
    };
    /// More targetings than any skill has.
    const TARGETINGS: i32 = 32;
    let hits = (0..TARGETINGS).flat_map(|targeting| {
        tera_assets::on_hit_gains(played.template_id, played.skill_id, targeting)
    });
    let given = [&played.start_abnormalities, &played.self_abnormalities];
    let marks: Vec<_> = given
        .into_iter()
        .flatten()
        .map(|given| given.abnormality_id)
        .chain(hits.map(|gain| gain.abnormality))
        .filter_map(|id| Some((id, category(id)?)))
        .collect();
    let &(_, category) = marks.first()?;
    let marks: BTreeSet<_> = marks.into_iter().map(|(id, _)| id).collect();
    Some(Debt {
        holder,
        category,
        marks: marks.iter().copied().collect(),
        action_id: 0,
        opening: marks.into_iter().collect(),
    })
}

/// What an earlier cast of `button` still owes.
pub(super) fn owed(visit: &Visit, button: &PlayerSkill) -> Option<Debt> {
    let mut debts = visit.combat.debts.iter();
    debts.find(|debt| debt.is_of(button)).cloned()
}

/// Forgets what `button` owes: its cooldown has begun, or a further cast owes it.
pub(super) fn forgive(visit: &mut Visit, button: &PlayerSkill) {
    visit.combat.debts.retain(|debt| !debt.is_of(button));
}

/// Ends the cooldowns of all skills in one of `categories`, and tells the player which.
pub(crate) fn reset_cooldowns(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    categories: &[i32],
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let template_id = visit.template_id();
    let mut cleared = Vec::new();
    visit.combat.skill_cooldowns.retain(|&id, queue| {
        let skill = catalog.combat.player_skill(template_id, id);
        let belongs = skill.is_some_and(|skill| {
            let mut own = skill.categories.iter();
            own.any(|category| categories.contains(category))
        });
        if belongs && !queue.is_empty() {
            cleared.push(id);
        }
        !belongs || queue.is_empty()
    });
    cleared.sort_unstable();
    for id in cleared {
        frames.push(
            S_START_COOLTIME_SKILL {
                SkillId: encode_action_skill_id(id),
                Milliseconds: 0,
                UsedStacks: 0,
                NextStackMilliseconds: 0,
            }
            .encode()?,
        );
        // The native "cooldown reset" banner and sound (`S_CREST_MESSAGE` type 6).
        frames.push(crest_message(CREST_MESSAGE_COOLDOWN_RESET, id)?);
    }
    Ok(())
}
