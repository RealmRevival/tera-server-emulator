# Gameplay tables

Compact TSV tables for gameplay data that the GF `115.02` client DataCenter does not ship. The `tera-assets` crate embeds them at compile time. Regenerate them from a datasheet directory with:

```powershell
cargo run -p tera-codegen -- datasheets --input <Datasheet directory>
```

| Table | Contents |
| --- | --- |
| `area/fall_teleport.tsv` | Continents that recall players who fall below them (the floating islands 2000 and 2050): baseline height and landing, from the historical falling-out teleport data, which GF strips. |
| `area/item_sections.tsv` | Area sections with item rules: fence, height bounds and the enabled, disabled and sellable item lists. The server sends them on entering and leaving a section; GF strips the enabled lists, without which territory-only items (Stepstone's Flare Gun) cannot be used. |
| `quest/fixed_poses.tsv` | Hand-checked scene overrides. Keep the model pose by suppressing ambient movement and social animations for the matching template and shape. |
| `progression/monster_exp.tsv` | Historical kill XP rounded to whole points. Used only for matching zone, template, shape and level when GF has no positive XP. |
| `combat/classes/stats.tsv` | Class power, endurance, attack speed, critical factor, resist and power, and directional critical adjustment |
| `combat/constants.tsv` | Named combat, recovery, loot and aggro constants |
| `combat/level_adjust.tsv` | Damage and critical adjustment per level gap |
| `combat/npc/critical.tsv` | NPC critical stats; the `0 0` row is the default for unlisted templates |
| `combat/npc/speeds.tsv` | NPC authored walk and run speeds (`Stat@walkSpeed`/`runSpeed`), which GF strips; the `0 0` row is the default (`60`/`110`) |
| `combat/skills/mp_on_hit.tsv` | MP a landed targeting restores per class and skill (historical `Targeting@mpBonusTypeB`, which GF strips) |
| `combat/skills/player_summons.tsv` | NPCs player skills summon per player template (historical `SummonNpc`: delay, NPC, distance, HP/attack/defence ratios, aggro rate, `NpcData@lifeTime`, owner abnormality), which GF strips |
| `combat/skills/edge_gain.tsv` | Warrior Edge each struck target gives per skill (historical `Effect/StackAccum`, which GF strips) |
| `combat/abnormality_max_stacks.tsv` | Most stacks a stacking abnormality holds (historical `Abnormal@maxStackCount`, which GF strips) |
| `combat/skills/projectiles.tsv` | Flying `ProjectileSkill` launches (`slug_skill_id`, launch delay, speed, range, radius, detach offset, piercing) for server-spawned `userslug` projectiles |
| `combat/resources/stamina.tsv` | Class resource maximum, tick and recovery rates, with level-dependent maximums |
| `combat/resources/mana.tsv` | Class mana management mode, heartbeat cycle, recovery or decay amount, and decay delays |
| `combat/target_count_adjust.tsv` | Damage share by number of targets hit |
| `progression/class_levels.tsv` | Maximum HP and MP by class and level |
| `progression/item_levels.tsv` | Equipment level of each item with an `itemLevelId` (`EquipmentItemLevelData` base level, per-enchant and per-step additions), which GF strips; the character item level weights these by slot |
| `services/merchant_items.tsv` | Goods of each world merchant in shop order (`VillagerMenu` merchant menu -> `BuyMenuList` -> `BuyList`), with `buyPrice` x `priceRevision` and the `sellPrice` paid back |
| `progression/levels.tsv` | Cumulative XP threshold to leave each level (`StatByLevel.expNeeded`) |
| `progression/exp_level_gap.tsv` | Experience, gold and item penalties by level gap |
| `quest/hunt_credit.tsv` | Quest item chance below 100 % per monster of hunt-and-deliver objectives |
| `quest/task_items.tsv` | Items each quest task inserts (`완료시삽입아이템`) and deletes (`완료시삭제아이템`) on completion, which GF strips from its quest data. The extractor merges them into every supported task. |
| `quest/complete_buttons.tsv` | `StrSheet_Quest` string of the conversation button that completes each task (`완료버튼Text`), which GF strips from its quest data |
| `coverage/abnormality_effects.tsv`, `coverage/passivity_effects.tsv` | How many abnormalities, effect rows and passivities author each effect type; weights for the `tera-codegen progress` coverage bars |
| `coverage/quest_tasks.tsv` | Authored quest tasks per task kind, with condition tasks split by condition; weights for the quest coverage bar |
| `progression/achievement_any_condition.tsv` | Achievements accomplished by any one condition (`conditionCheckMethod="OR"`), which GF strips |
