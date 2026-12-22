// SPDX-License-Identifier: AGPL-3.0-only

//! Relative paths used by the generator and compile-time readers.
pub struct Table {
    pub path: &'static str,
    pub(crate) text: &'static str,
}

macro_rules! tables {
    ($($id:ident => $path:literal),* $(,)?) => {
        $(
            pub const $id: Table = Table {
                path: $path,
                text: include_str!(concat!("../../../assets/game/", $path)),
            };
        )*
        pub const ALL: &[Table] = &[$($id),*];
    };
}

tables! {
    ITEM_SECTIONS => "area/item_sections.tsv",
    REVIVE_POINTS => "area/revive_points.tsv",
    FALL_TELEPORTS => "area/fall_teleport.tsv",
    ABNORMALITY_EFFECT_RULES => "combat/abnormality_effect_rules.tsv",
    ABNORMALITY_RANGES => "combat/abnormality_ranges.tsv",
    ABNORMALITY_RULES => "combat/abnormality_rules.tsv",
    ABNORMALITY_STACK_TRIGGERS => "combat/abnormality_stack_triggers.tsv",
    ABNORMALITY_TARGETS => "combat/abnormality_targets.tsv",
    BOSS_GAUGE_LAYERS => "combat/boss_gauge_layers.tsv",
    CLASS_SKILLS_CATALOG => "combat/classes/skills.tsv",
    CLASS_STATS => "combat/classes/stats.tsv",
    CONSTANTS => "combat/constants.tsv",
    LEVEL_ADJUST => "combat/level_adjust.tsv",
    MANA => "combat/resources/mana.tsv",
    NPC_AIR_REACTIONS => "combat/npc/air_reactions.tsv",
    NPC_ANGER => "combat/npc/anger.tsv",
    NPC_ANGER_RATES => "combat/npc/anger_rates.tsv",
    NPC_BLOCKABLE_ALL_AROUND => "combat/npc/blockable_all_around.tsv",
    NPC_CRITICAL => "combat/npc/critical.tsv",
    NPC_SPEEDS => "combat/npc/speeds.tsv",
    SKILL_AGGRO => "combat/skills/aggro.tsv",
    SKILL_AIR_REACTIONS => "combat/skills/air_reactions.tsv",
    SKILL_BLOCKABLE_ALL_AROUND => "combat/skills/blockable_all_around.tsv",
    SKILL_CONNECTION_EFFECTS => "combat/skills/connection_effects.tsv",
    SKILL_CONNECTIONS => "combat/skills/connections.tsv",
    SKILL_EVADE_REDIRECTS => "combat/skills/evade_redirects.tsv",
    SKILL_HIT_INVINCIBILITY => "combat/skills/hit_invincibility.tsv",
    LOCKED_SKILL_CATEGORIES => "combat/skills/locked_categories.tsv",
    SKILL_ON_HIT_GAINS => "combat/skills/on_hit_gains.tsv",
    SKILL_CRITICAL_RATES => "combat/skills/critical_rates.tsv",
    SECOND_HIT_REACTIONS => "combat/skills/second_hit_reactions.tsv",
    SKILL_CREST_CONNECTIONS => "combat/skills/crest_connections.tsv",
    SKILL_COOLDOWN_ON_HIT => "combat/skills/cooldown_on_hit.tsv",
    VANISHING_PROJECTILES => "combat/skills/vanishing_projectiles.tsv",
    PLAYER_SUMMONS => "combat/skills/player_summons.tsv",
    SKILL_EDGE_GAIN => "combat/skills/edge_gain.tsv",
    BLOCK_COSTS => "combat/resources/block_costs.tsv",
    SHIELD_WALLS => "combat/skills/shield_walls.tsv",
    STAMINA => "combat/resources/stamina.tsv",
    STAMINA_RECOVERY_DELAYS => "combat/resources/recovery_delays.tsv",
    TARGET_COUNT_ADJUST => "combat/target_count_adjust.tsv",
    USER_PROJECTILES => "combat/skills/projectiles.tsv",
    ABNORMALITY_EFFECTS => "coverage/abnormality_effects.tsv",
    PASSIVITY_EFFECTS => "coverage/passivity_effects.tsv",
    QUEST_TASKS => "coverage/quest_tasks.tsv",
    ITEM_LEVELS => "progression/item_levels.tsv",
    MERCHANT_ITEMS => "services/merchant_items.tsv",
    DUNGEONS => "services/dungeons.tsv",
    DUNGEON_CLEARS => "services/dungeon_clears.tsv",
    ACHIEVEMENT_ANY_CONDITION => "progression/achievement_any_condition.tsv",
    ACHIEVEMENT_TARGETS => "progression/achievement_targets.tsv",
    CLASS_LEVELS => "progression/class_levels.tsv",
    DISMANTLE_RANDOM => "progression/dismantle_random.tsv",
    EQUIPMENT_EVOLUTION => "progression/equipment_evolution.tsv",
    EXP_LEVEL_GAP => "progression/exp_level_gap.tsv",
    LEVELS => "progression/levels.tsv",
    MONSTER_EXP => "progression/monster_exp.tsv",
    ABNORMALITY_TASKS => "quest/abnormality_tasks.tsv",
    BRANCHES => "quest/branches.tsv",
    COLLECTIONS => "quest/collections.tsv",
    COMPLETE_BUTTONS => "quest/complete_buttons.tsv",
    FIXED_POSES => "quest/fixed_poses.tsv",
    HUNT_CREDIT => "quest/hunt_credit.tsv",
    JUMP_GROUPS => "quest/jump_groups.tsv",
    TASK_ABNORMALITIES => "quest/task_abnormalities.tsv",
    TASK_ITEMS => "quest/task_items.tsv",
}
