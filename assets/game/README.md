# Gameplay tables

Compact TSV tables for server gameplay balance and rules. The `tera-assets` crate embeds them at compile time.

| Table | Contents |
| --- | --- |
| `area/fall_teleport.tsv` | Continents that recall players who fall below them (the floating islands 2000 and 2050): baseline height, landing and the bounds of the wait for a predicted fall. |
| `area/revive_points.tsv` | Where the dead return per area section: a tree of nodes per continent (parent `0` is an area, whose fence column lists its map blocks of 15,360 units) with priority, fence, height bounds, the revive point and its region name (`StrSheet_Region`). A point missing in part is already filled in from around it. Subsections with the point and priority of their parent are left out |
| `area/scroll_points.tsv` | Sections of `area/revive_points.tsv` whose Safe Haven scrolls lead elsewhere than the revive point (`-`: nowhere) |
| `area/item_sections.tsv` | Area sections with item rules: fence, height bounds and the enabled, disabled and sellable item lists. The server sends them on entering and leaving a section so territory-only items (such as Stepstone's Flare Gun) can be used. |
| `quest/fixed_poses.tsv` | Hand-checked scene overrides. Keep the model pose by suppressing ambient movement and social animations for the matching template and shape. |
| `progression/monster_exp.tsv` | Base kill XP rounded to whole points. Used for matching zone, template, shape and level when the client catalog has no positive XP. |
| `combat/classes/stats.tsv` | Class power, endurance, attack speed, critical factor, resist and power, and directional critical adjustment |
| `combat/constants.tsv` | Named combat, recovery, loot and aggro constants |
| `combat/level_adjust.tsv` | Damage and critical adjustment per level gap |
| `combat/npc/critical.tsv` | NPC critical stats; the `0 0` row is the default for unlisted templates |
| `combat/npc/anger_rates.tsv` | How fast NPC templates gather anger with low, medium and high HP, for those that differ from 1 (0 never enrages) |
| `combat/npc/speeds.tsv` | NPC walk and run speeds (`Stat@walkSpeed`/`runSpeed`); the `0 0` row is the default (`60`/`110`) |
| `combat/skills/crest_connections.tsv` | Skills a glyph turns into another one when cast |
| `combat/skills/cooldown_on_hit.tsv` | Skills whose cooldown starts with the first landed hit |
| `combat/skills/vanishing_projectiles.tsv` | Projectiles lying in the world that burst once and disappear when a target sets them off |
| `combat/skills/second_hit_reactions.tsv` | Skills whose second hit needs a target in a certain reaction (`abnormal`: held by a stun) |
| `combat/skills/player_summons.tsv` | NPCs player skills summon per player template (delay, NPC, distance, HP/attack/defence ratios, aggro rate, lifetime, owner abnormality) |
| `combat/skills/edge_gain.tsv` | Warrior Edge each struck target gives per skill |
| `combat/abnormality_max_stacks.tsv` | Most stacks a stacking abnormality holds |
| `combat/skills/projectiles.tsv` | Flying `ProjectileSkill` launches (`slug_skill_id`, launch delay, speed, range, radius, detach offset, piercing) for server-spawned `userslug` projectiles |
| `combat/resources/stamina.tsv` | Class resource maximum, tick and recovery rates (negative: decay), with level-dependent maximums, the abnormality held while full and whether death empties it |
| `combat/resources/mana.tsv` | Class mana management mode, heartbeat cycle, recovery or decay amount, and decay delays |
| `combat/target_count_adjust.tsv` | Damage share by number of targets hit |
| `progression/class_levels.tsv` | Maximum HP and MP by class and level |
| `progression/item_levels.tsv` | Equipment level of each item with an `itemLevelId` (base level, per-enchant and per-step additions); the character item level weights these by slot |
| `progression/equipment_evolution.tsv` | Gear that evolves into another item: required enchant, result, whether it must be bound, price and materials (`item:amount`). Holds the certain evolutions of items without masterwork or awakening whose result matches the client's `EquipmentEvolutionData`; chance-based ones are left out |
| `area/camps.tsv`, `services/camp_menus.tsv` | Where the camps lie that NPCs send players to, and the camps and fees of each menu |
| `services/travel_menus.tsv` | NPCs that offer a teleport list, a camp list or Pegasus flights, and which one. NPCs whose list has no source are left out |
| `services/teleport_lists.tsv` | Destinations of the NPC teleport lists with position and direction in degrees (`-`: no source, refused with a message). Names and conditions come from the client |
| `services/pegasus_routes.tsv` | Pegasus routes per menu: flight path, fee, least level, region names of both ends, and whether the flight starts without the map. The Village Atlas lists their destinations |
| `services/reusable_travel_items.tsv` | Teleport scrolls and Village Atlases that stay in the bag when used |
| `services/merchant_items.tsv` | Goods of each world merchant in shop order, with `buyPrice` x `priceRevision` and the `sellPrice` paid back |
| `progression/levels.tsv` | Cumulative XP threshold to leave each level (`StatByLevel.expNeeded`) |
| `progression/exp_level_gap.tsv` | Experience, gold and item penalties by level gap |
| `quest/hunt_credit.tsv` | Quest item chance below 100 % per monster of hunt-and-deliver objectives |
| `quest/task_items.tsv` | Items each quest task inserts (`완료시삽입아이템`) and deletes (`완료시삭제아이템`) on completion. The extractor merges them into every supported task. |
| `quest/jump_groups.tsv` | Quests that "Skip this for now" finishes together (`QuestJumpGroup`), in the order they follow each other |
| `quest/complete_buttons.tsv` | `StrSheet_Quest` string of the conversation button that completes each task (`완료버튼Text`) |
| `coverage/abnormality_effects.tsv`, `coverage/passivity_effects.tsv` | How many abnormalities, effect rows and passivities author each effect type; weights for the `tera-codegen progress` coverage bars |
| `coverage/quest_tasks.tsv` | Authored quest tasks per task kind, with condition tasks split by condition; weights for the quest coverage bar |
| `progression/achievement_any_condition.tsv` | Achievements accomplished by any one condition (`conditionCheckMethod="OR"`) |
