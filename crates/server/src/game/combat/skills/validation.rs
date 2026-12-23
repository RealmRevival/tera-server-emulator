// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) struct PreparedCast {
    pub(super) player_skill_id: u32,
    pub(super) button_id: u32,
    pub(super) consumed_abnormality: Option<u32>,
    pub(super) skill_info: Option<tera_datacenter::PlayerSkill>,
    pub(super) evasive: bool,
    pub(super) stamina_recovery_delay_ms: u32,
    /// A glyph let this cast go without its MP.
    pub(super) free_mp: bool,
    /// The cooldown that it still owes.
    pub(super) debt: Option<Debt>,
}
/// Resolve the connection and check costs and cooldowns before committing resources.
pub(super) fn prepare_cast(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    cast: &mut SkillCast,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<Option<PreparedCast>> {
    let vitals = visit.vitals();
    if vitals.hp <= 0 {
        return Ok(None);
    }

    let template_id = visit.template_id();
    let requested_skill_id = cast.skill_id;
    let requested_template_skill = cast.button.unwrap_or_else(|| skill_template(cast.skill_id));
    // The client named the step it wants, so it remembers the chain itself.
    let memory = cast.button.map_or(Duration::ZERO, |_| CHAIN_MEMORY);
    let Some((player_skill_id, button_id, consumed_abnormality)) =
        connected_cast(catalog, visit, requested_template_skill, memory)
    else {
        *frames = vec![
            S_CANNOT_START_SKILL {
                SkillId: requested_skill_id,
            }
            .encode()?,
        ];
        return Ok(None);
    };
    let skill_info = catalog
        .combat
        .player_skill(template_id, player_skill_id)
        .cloned();
    let categories = skill_info
        .as_ref()
        .map_or(&[][..], |skill| skill.categories.as_slice());
    if !visit.may_start(skill_info.as_ref())
        || !visit.polishing_allows(requested_template_skill, categories)
        || !visit.may_fuse(player_skill_id)
    {
        *frames = vec![
            S_CANNOT_START_SKILL {
                SkillId: requested_skill_id,
            }
            .encode()?,
        ];
        return Ok(None);
    }
    if player_skill_id != requested_template_skill {
        cast.skill_id = encode_action_skill_id(player_skill_id);
        cast.held_input &= skill_info
            .as_ref()
            .is_some_and(|skill| skill.is_held || skill.hit_on_release);
    }
    // Non-damaging evasive movement (rolls, dashes) does not enter the combat stance.
    let evasive = skill_info.as_ref().is_some_and(|skill| {
        skill.is_non_damaging && (skill.stamina_cost.is_some() || skill.moves_caster)
    });
    // A new cast interrupts the playing skill only from its `rearCancelStartTime`. Before that
    // only its chains, evasive moves and a lock-on skill firing at its targets may cut in;
    // cancelling unconditionally let queued presses cut Blade Draw and other skills short.
    let now = tokio::time::Instant::now();
    let resting = visit.combat.guard_rests.is_some_and(|until| now < until)
        && skill_info
            .as_ref()
            .is_some_and(execution::strikes_while_held);
    let locked = visit.combat.active_skill.as_ref().is_some_and(|active| {
        !active.pressed
            && now < active.cancel_at
            && !(!cast.targets.is_empty()
                && skill_template(active.skill_id) == requested_template_skill)
    });
    if resting
        || locked
            && !evasive
            && !chains_from_previous(
                catalog,
                visit,
                requested_template_skill,
                player_skill_id,
                consumed_abnormality,
            )
    {
        *frames = vec![
            S_CANNOT_START_SKILL {
                SkillId: requested_skill_id,
            }
            .encode()?,
        ];
        return Ok(None);
    }
    // The requested skill keeps its own cooldown when it was redirected.
    let cooldown_info = catalog
        .combat
        .skill_cooldown(template_id, requested_template_skill)
        .filter(|info| {
            requested_template_skill == player_skill_id
                || info.cooldown_ms > 0
                || info.cooldown_group > 0
        })
        .or_else(|| catalog.combat.skill_cooldown(template_id, player_skill_id))
        .cloned();

    let costs = visit.skill_costs(skill_info.as_ref().map_or(&[], |s| &s.categories));
    // Glyphs may let a cast go without its MP or its cooldown.
    let mut roll = crate::damage::SplitMix(
        (u64::from(visit.combat.next_action_id) << 32)
            ^ u64::from(player_skill_id)
            ^ visit.game_id(),
    );
    let mut lucky = |chances: &[f32]| {
        chances.iter().fold(false, |lucky, &chance| {
            lucky | (crate::damage::Roll::unit(&mut roll) < f64::from(chance))
        })
    };
    // The first strike of Rotation Combo names no cost, but the button that turns into it does,
    // as much as the later ones cost (Inferred).
    let button = catalog
        .combat
        .player_skill(template_id, requested_template_skill)
        .filter(|button| button.redirect_skill_id == player_skill_id);
    let full_mp_cost = skill_info.as_ref().map_or(0, |s| {
        let own = match button {
            Some(button) if s.mp_cost == 0 && s.targeting_costs.is_empty() => button.mp_cost,
            _ => s.mp_cost,
        };
        visit
            .abnormality_mp_cost(&s.categories, costs.mp_cost(own))
            .max(0)
    });
    let free_mp = full_mp_cost > 0 && lucky(&costs.free_mp);
    let no_cooldown = lucky(&costs.no_cooldown);
    let mp_cost = if free_mp { 0 } else { full_mp_cost };
    // A share of maximum HP never kills: it leaves at least 1 HP.
    let hp_rate = skill_info
        .as_ref()
        .map_or(0.0, |s| s.hp_cost_rate * costs.hp as f32);
    let sacrifice = (vitals.max_hp as f32 * hp_rate) as i64;
    let hp_cost = if hp_rate > 0.0 {
        sacrifice.min(vitals.hp - 1)
    } else {
        let flat = skill_info.as_ref().map_or(0, |s| i64::from(s.hp_cost));
        (flat as f64 * costs.hp) as i64
    };
    let stamina_cost = skill_info
        .as_ref()
        .and_then(|skill| skill.stamina_cost)
        .filter(|&cost| cost > 0)
        .map_or(0, |cost| {
            let change = costs
                .stamina
                .saturating_add(crate::skill_effects::stamina_cost(
                    &visit.skill_effects(),
                    categories,
                ));
            cost.saturating_add(change).max(0)
        });
    let (stamina, stamina_max) = visit.stamina();
    // Riposte and Smoke Flanker (`afterDefenceSuccess="onlyAfter"`) answer a block that is
    // still held; starting them ends it, so one block opens one follow-up.
    let follows_block = skill_info.as_ref().is_some_and(|s| s.only_after_defence);
    if follows_block && !visit.block_succeeded() {
        *frames = vec![
            S_CANNOT_START_SKILL {
                SkillId: encode_action_skill_id(player_skill_id),
            }
            .encode()?,
        ];
        return Ok(None);
    }
    let categories = skill_info.as_ref().map_or(&[][..], |s| &s.categories);
    let blocked = visit.skill_blocked(categories) || visit.skill_locked(categories);
    if blocked
        || hp_cost >= vitals.hp
        || mp_cost > vitals.mp
        || (stamina_cost > 0 && (stamina_max == 0 || stamina_cost > stamina))
    {
        *frames = vec![
            S_CANNOT_START_SKILL {
                SkillId: encode_action_skill_id(player_skill_id),
            }
            .encode()?,
        ];
        return Ok(None);
    }

    // A chain that cannot go on costs its cooldown before anything new begins.
    frames.extend(settle_debts(catalog, visit)?);
    let mut debt = None;
    let now = Instant::now();
    visit.combat.cooldown_on_hit = None;
    if let Some(info) = cooldown_info.as_ref().filter(|_| !visit.combat.no_cooldown) {
        if info.cooldown_group > 0
            && visit
                .combat
                .shared_cooldowns
                .get(&info.cooldown_group)
                .is_some_and(|&until| until > now)
        {
            *frames = vec![
                S_CANNOT_START_SKILL {
                    SkillId: encode_action_skill_id(player_skill_id),
                }
                .encode()?,
            ];
            return Ok(None);
        }
        // `showCoolTime` is display-only on the client; only start
        // cooldowns from `coolTime`. Chain openers (e.g. Quick Dash 400100 -> 400130) leave
        // the first cast free and only trigger the cooldown on the follow-up cast, while
        // still refusing a new opener while that follow-up cooldown is running.
        if info.cooldown_ms == 0
            && info.show_cooldown_ms > 0
            && info.connect_next_skill_id != 0
            && let Some(queue) = visit
                .combat
                .skill_cooldowns
                .get_mut(&info.connect_next_skill_id)
        {
            while queue.front().is_some_and(|&ready| ready <= now) {
                queue.pop_front();
            }
            let follow_up_stacks = catalog
                .combat
                .player_skill(template_id, info.connect_next_skill_id)
                .map_or(1, |follow_up| follow_up.max_stacks.max(1) as usize);
            if queue.len() >= follow_up_stacks {
                *frames = vec![
                    S_CANNOT_START_SKILL {
                        SkillId: encode_action_skill_id(player_skill_id),
                    }
                    .encode()?,
                ];
                return Ok(None);
            }
        }
        // The button counts as well: the end of its chain may have started its cooldown.
        let button = [info.skill_id, requested_template_skill];
        // But the next step of a chain comes while its marker runs, whatever the button does,
        // unless both spend the same charges (Savage Strike).
        let shares_charges = skill_info
            .as_ref()
            .is_some_and(|played| played.max_stacks > 1 && played.max_stacks == info.max_stacks);
        let chained =
            consumed_abnormality.is_some() && info.skill_id != player_skill_id && !shares_charges;
        let before = owed(visit, info);
        let owes = skill_info
            .as_ref()
            .and_then(|played| debt_of(info, played))
            .filter(|_| info.max_stacks <= 1);
        if before
            .as_ref()
            .is_some_and(|debt| debt.is_begun_by(owes.as_ref()))
        {
            *frames = vec![
                S_CANNOT_START_SKILL {
                    SkillId: encode_action_skill_id(player_skill_id),
                }
                .encode()?,
            ];
            return Ok(None);
        }
        let own = [player_skill_id; 2];
        for id in if chained { own } else { button } {
            let stacks = catalog
                .combat
                .player_skill(template_id, id)
                .map_or(1, |skill| skill.max_stacks.max(1) as usize);
            let Some(queue) = visit.combat.skill_cooldowns.get_mut(&id) else {
                continue;
            };
            while queue.front().is_some_and(|&ready| ready <= now) {
                queue.pop_front();
            }
            if queue.len() >= stacks {
                *frames = vec![
                    S_CANNOT_START_SKILL {
                        SkillId: encode_action_skill_id(player_skill_id),
                    }
                    .encode()?,
                ];
                return Ok(None);
            }
        }
        if no_cooldown {
            if info.cooldown_ms > 0 {
                frames.push(crest_message(
                    CREST_MESSAGE_COOLDOWN_RESET,
                    player_skill_id,
                )?);
            }
        } else if tera_assets::cooldown_starts_on_hit(template_id, player_skill_id) {
            visit.combat.cooldown_on_hit =
                Some((player_skill_id, requested_template_skill, info.skill_id));
        } else if let Some((played, owes)) = skill_info.as_ref().and_then(|played| {
            let cooling = visit.combat.skill_cooldowns.get(&info.skill_id);
            let cooling = cooling.is_some_and(|queue| queue.iter().any(|&ready| ready > now));
            // Without a cooldown of its own the button cannot pay with this step.
            let owes = if owes.is_some() || info.cooldown_ms == 0 {
                Debt::go_on(before.clone(), owes)
            } else {
                None
            };
            let turned = played.skill_id != info.skill_id;
            (owes.is_some() || (turned && chained && cooling)).then_some((played, owes))
        }) {
            debt = owes;
            if played.skill_id != info.skill_id {
                start_cooldown(catalog, visit, player_skill_id, played, frames)?;
            }
        } else {
            start_cooldown(catalog, visit, requested_template_skill, info, frames)?;
        }
        forgive(visit, info);
    }

    // Nothing refuses the cast any more: a rider gets off. A refusal before would have left the
    // client on a mount the server had taken away.
    if visit.mount_id != 0 {
        frames.splice(0..0, visit.set_mount(0, 0)?);
    }

    // Apply passive skill cooldown resets (passivity type 76, e.g. Valkyrie Slash 4th hit
    // resetting Leaping Slash category 13006).
    if let Some(skill) = skill_info.as_ref() {
        let resets = catalog
            .passive_cooldown_reset_categories(&visit.active_passivity_ids(), &skill.categories);
        let mut reset_categories = Vec::new();
        for (category, chance) in resets {
            if lucky(&[chance]) {
                reset_categories.push(category);
            }
        }
        if !reset_categories.is_empty() {
            reset_cooldowns(catalog, visit, &reset_categories, frames)?;
        }
    }

    if free_mp {
        frames.push(crest_message(CREST_MESSAGE_FREE_MP, player_skill_id)?);
    }
    if hp_rate > 0.0 {
        visit.combat.sacrificed_hp = sacrifice;
    }
    if hp_cost > 0 || mp_cost > 0 {
        let updated = Vitals {
            hp: vitals.hp - hp_cost,
            mp: (vitals.mp - mp_cost).max(0),
            ..vitals
        };
        frames.extend(visit.apply_vitals(updated)?);
    }
    let stamina_recovery_delay_ms = skill_info
        .as_ref()
        .map_or(0, |s| s.stamina_recovery_delay_ms);
    if stamina_cost > 0 {
        let pool = visit.class_resource();
        frames.push(
            visit
                .combat
                .spend_stamina(pool, stamina_cost, stamina_recovery_delay_ms)?,
        );
    }

    Ok(Some(PreparedCast {
        player_skill_id,
        button_id,
        consumed_abnormality,
        skill_info,
        evasive,
        stamina_recovery_delay_ms,
        free_mp,
        debt,
    }))
}

/// The client's banner for a glyph or passive that worked on `skill_id`.
pub(super) fn crest_message(kind: u32, skill_id: u32) -> io::Result<Vec<u8>> {
    S_CREST_MESSAGE {
        Type: kind,
        SkillId: skill_id,
        ..Default::default()
    }
    .encode()
}

/// The cooldown of `skill` in milliseconds after glyphs and abnormalities.
pub(super) fn cooldown_time(visit: &Visit, skill: &tera_datacenter::PlayerSkill) -> u64 {
    (f64::from(skill.cooldown_ms)
        * visit.skill_costs(&skill.categories).cooldown
        * visit.abnormality_cooldown_scale(&skill.categories))
    .round_ties_even()
    .max(1.0) as u64
}

/// Starts the cooldown `info` holds, for a cast that came from the skill `requested`.
pub(in crate::game::combat) fn start_cooldown(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    requested: u32,
    info: &tera_datacenter::PlayerSkill,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let now = Instant::now();
    let template_id = visit.template_id();
    let max_stacks = info.max_stacks.max(1) as usize;
    let base_cooldown_ms = info.cooldown_ms;
    if base_cooldown_ms > 0 {
        let cooldown_ms = cooldown_time(visit, info) as i32;
        let queue = visit
            .combat
            .skill_cooldowns
            .entry(info.skill_id)
            .or_default();
        let start = queue.back().copied().unwrap_or(now);
        let cd = Duration::from_millis(cooldown_ms as u64);
        let ready_at = start + cd;
        queue.push_back(ready_at);
        let remaining = queue.front().map_or(0, |&ready| {
            ready.saturating_duration_since(now).as_millis() as i32
        });
        let uses_stacks = max_stacks > 1;
        frames.push(
            S_START_COOLTIME_SKILL {
                SkillId: encode_action_skill_id(info.skill_id),
                Milliseconds: if uses_stacks { cooldown_ms } else { remaining },
                UsedStacks: if uses_stacks { queue.len() as u32 } else { 0 },
                NextStackMilliseconds: if uses_stacks { remaining } else { 0 },
            }
            .encode()?,
        );
        // When a zero-cooldown opener redirects into a terminal follow-up (e.g. Quick Dash
        // 400100 -> 400130), mirror the follow-up cooldown onto the opener
        // so the hotbar button shows and enforces the cooldown.
        if requested != info.skill_id
            && info.connect_next_skill_id == 0
            && info.connections.is_empty()
            && catalog
                .combat
                .skill_cooldown(template_id, requested)
                .is_some_and(|opener| opener.cooldown_ms == 0)
        {
            let opener_queue = visit.combat.skill_cooldowns.entry(requested).or_default();
            opener_queue.clear();
            opener_queue.push_back(ready_at);
            frames.push(
                S_START_COOLTIME_SKILL {
                    SkillId: encode_action_skill_id(requested),
                    Milliseconds: remaining,
                    UsedStacks: 0,
                    NextStackMilliseconds: 0,
                }
                .encode()?,
            );
        }
    }
    if info.cooldown_group > 0 && info.shared_cooldown_ms > 0 {
        visit.combat.shared_cooldowns.insert(
            info.cooldown_group,
            now + Duration::from_millis(info.shared_cooldown_ms as u64),
        );
    }
    Ok(())
}

/// Takes `less` off the running cooldowns of the skills in `category` and tells the client what
/// is left of each.
pub(in crate::game::combat) fn shorten_cooldowns(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    category: i32,
    less: Duration,
) -> io::Result<Vec<Vec<u8>>> {
    if less.is_zero() {
        return Ok(Vec::new());
    }
    let now = Instant::now();
    let template_id = visit.template_id();
    let mut frames = Vec::new();
    for (&skill_id, queue) in &mut visit.combat.skill_cooldowns {
        while queue.front().is_some_and(|&ready| ready <= now) {
            queue.pop_front();
        }
        let belongs = catalog
            .combat
            .player_skill(template_id, skill_id)
            .is_some_and(|skill| skill.categories.contains(&category));
        if queue.is_empty() || !belongs {
            continue;
        }
        for ready in queue.iter_mut() {
            *ready = ready.checked_sub(less).map_or(now, |ready| ready.max(now));
        }
        let left = queue[0].saturating_duration_since(now);
        queue.retain(|&ready| ready > now);
        frames.push(
            S_DECREASE_COOLTIME_SKILL {
                SkillId: encode_action_skill_id(skill_id),
                Cooldown: left.as_millis() as u32,
                ..Default::default()
            }
            .encode()?,
        );
    }
    Ok(frames)
}
