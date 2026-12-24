# GF EU 115.02 Patch Notes & Client Differences

This document records the gameplay, combat, protocol and DataCenter changes leading up to our
target client, **TERA Online PC — Gameforge EU `115.02` x64** (DataCenter revision `387463`,
final official PC release, June 2022).

---

## 1. Patch-by-Patch Summary (`101` → `115.02`)

### Patch 101 — Dungeon Gauntlets (Late 2020)
- **Dungeon Gauntlets:** High-difficulty dungeon gauntlet progression with tiered challenges and
  expanded card fragments/collections.

### Patch 102 — The Catalepticon (January 2021)
- **New Instances:** *The Catalepticon* (Normal & Hard, 5-player, boss Lumikan, no entry limit)
  and *Ruinous Manor (Hard)* returned to rotation.
- **Kaia's Soul Gear:** Upgrade tier above Mythical gear (+0 to +9) with early safe-enchant
  protection.

### Patch 103 — The Crimson Killing Grounds (February 2021)
- **New Instances:** *Killing Grounds* (Normal & Hard, boss Gardan); *The Catalepticon* added as
  a solo **Ace Dungeon**.
- **Etchings:** Permanent etching adjustments.

### Patch 104 — Battleground Rewards (March 2021)
- **PvP:** Reward restructuring and balance adjustments for *Fraywind Canyon* and *Corsairs'
  Stronghold*.

### Patch 105 — The DPS Meter (April / May 2021)
- **Official In-Game DPS Meter:** Native client damage meter tracking personal and party DPS
  during boss encounters (fed by `S_EACH_SKILL_RESULT` and `S_BOSS_GAGE_INFO`).
- **Instances & Accessories:** *RK-9 Kennel (Hard)* returned; masks, brooches and belts with
  random Fury/Wisdom options and Golden Cryolite option locking/extraction.
- **QoL:** Cutscene auto-skip option, extra Highwatch channels, inventory auto-fill helpers.

### Patch 106 — Additional Features & TERA Battle Pass (June 2021)
- **Expanded DPS Meter:** Skill sequence tracking and player ranking inspection (gear, glyphs,
  EP, card collections).
- **Solo Trial:** *Harnovog's Trial*.
- **TERA Battle Pass:** Native Battle Pass UI (`BattlePassExp` / `BattlePassMission` sheets).
- **Battlegrounds & Brooches:** Corsairs' Stronghold tank HP/speed tweaks, Fraywind Canyon
  healer cap reduction, unified brooch cleanse behavior.

### Patch 107 — Class Balancing & Interface (July 2021)
- **Class Balancing:** Broad skill damage/buff passes across classes, notably Berserker
  *Unleashed* stacking up to 7 and Warrior Skill Advancement updates.
- **Combat UI:** Boss telegraph and battle UI refinements.

### Patch 108 — Fusion Laboratory & Mahtnan's Gear (August 2021)
- **New Instances:** *The Fusion Laboratory* (Normal & Hard, Exodor Verrak Fortress Depths, boss
  Rogash); temporary returns of *The Abscess* and *Velik's Hold*.
- **Mahtnan's Gear:** Dungeon-dropped gear (Blue / Gold / Purple) enchantable to `+12` without
  degradation or repair on failure, with fixed class passives and rerollable options.
- **Protocol:** `S_PLAYER_STAT_UPDATE` updated to layout `.17` (physical/magical min/max attack,
  physical/magical defence, piercing, defence reduction, physical/magical crit power, heal value,
  adventure coins, elemental edges).
- **GvG:** Weekly GvG declaration cap and increased Guild Fund costs.

### Patch 109 — Baldera (August / September 2021)
- **New Zone:** Level 71 open-world zone **Baldera** (north of Oblivion Woods) with town
  **Balderon**, new quests and achievements.
- **Solo Instance:** *Rogash's Trial* (Level 70, iLvl 504).
- **QoL:** DPS meter CPU/memory optimizations (timer stops immediately after combat), extra Elin
  eye options, TERA Pass updates.

### Patch 110 — Resonance Dungeons & Combat Formula Rework (September / October 2021)
- **Resonance Gates:** *Resonance Gates* and *Bloody Resonance Gates* in Balderon (5-player timed
  challenges requiring `Resonance Stones` from level 65+ dungeons).
- **Piercing order (unverified):** an earlier version of this note said piercing (`1007`/`1008`)
  now applies before flat resistance reduction (`1009`/`1010`). No public patch note or GF
  evidence was found for it, so the emulator keeps flat reduction first (see section 2).
- **Resistance debuffs from the caster's stats (`StatLink`):** an earlier version of this note
  called this new in patch 110. It is older than that: 40 abnormalities have had it. GF ships
  no `StatLink` at all and 0 as the value of the debuffs (see section 2). New in GF is that each
  of the class debuffs lowers both resistances instead of one.
- **PvP:** Temporary 5v5 *Coastal Battleground*.

### Patches 111 & 112 — Cursed Antaroth's Abyss (December 2021, bundled in EU)
- **New Instance:** *Cursed Antaroth's Abyss*.
- **Baldera & World:** *Second Argon Invasion* questline, monster placement rebalancing, solo
  content NPCs moved from Highwatch to Balderon, Island of Dawn BAM & Vanguard cleanup.
- **Events:** TERA Advent Calendar and World Dungeon Challenge integration.

### Patches 113 & 114 — Ice Throne & Skill Cooldown Stacks (February 2022, bundled in EU)
- **New Instance:** *Ice Throne* (5-player Hard, Chaos, and Solo variants, Ice Wyvern boss) plus
  Shandra Manaya-themed endgame updates.
- **Gear & Cards:** *Frost Flower* gear, rare/legendary accessory crystals, expanded legendary
  card collection.
- **Class Updates:** New elite/class change skills (notably Slayer and Archer) and balance passes.
- **Protocol:** `S_START_COOLTIME_SKILL` updated with `UsedStacks` and `NextStackMilliseconds`
  for multi-charge/stacked cooldown skills.

### Patch 115 / `115.02` — Final Maintenance Build (March – June 2022)
- **Maintenance & Wind-Down:** Minor backend/hotfix client revision (`115.02`, DataCenter
  `387463`) with minor Slayer/card adjustments prior to the global PC shutdown on June 30, 2022.

---

## 2. Combat, AI & Stat Deltas (Patch 101 – `115.02`)

| Area | Earlier Patch | GF EU `115.02` | Emulator Status |
| :--- | :--- | :--- | :--- |
| **Piercing vs Ignore Defence** | Flat reduction (`1009`/`1010`) first, clamped to `[-maxIgnoreDefence, defence]`; piercing (`1007`/`1008`) then scales a non-negative result by `1 - min(p / (p + 10000), 0.8)` | No GF evidence of a change | **Implemented** in `crates/server/src/game/damage.rs` |
| **Abnormality rules** | The server sheet carries `variation`, `min`, `max`, `maxStackCount`, `noRefresh`, `cancelCondition` and other server-only attributes | GF strips them; `kind`, `level`, `priority`, `infinity`, `notCareDeath` and `canHold` remain. 2,561 GF abnormalities have no older row | **Implemented** with `combat/abnormality_rules.tsv` and `combat/abnormality_effect_rules.tsv`; GF-only rows follow the defaults |
| **Landing of debuffs** | `abnormalityRate`, `force`, `timeOverride*` and `abnormalMultiHitAdjustId` on skills, `Abnormality` strength and resistance on NPCs and classes, categories on abnormalities | GF ships only the abnormality IDs and their `property`; the layouts of `S_ABNORMALITY_FAIL` and `S_ABNORMALITY_RESIST` are those of the older server | **Implemented** in `game/landing.rs` with curated tables |
| **Fixed changes of HP** | `HpDiff@value` with `method` (`add` or `rate`), `Effect@variance` to split a loss | GF ships only `value` | **Implemented** for monster skills in `game/hp_change.rs` with `combat/npc/hp_changes.tsv` |
| **Conditions of monster areas** | `Area/TargetCondition`: named NPCs, abnormalities by ID or kind, excluded ones, a stagger; decides about the whole hit | GF does not ship it for monsters; unknown for 5,797 of 14,409 areas that change HP | **Implemented** in `game/target_condition.rs` with `combat/npc/target_conditions.tsv`; losses that kill at once and have no known condition are left out |
| **Abnormalities that monster skills take off** | `Effect/AbnormalityOff` in 1,968 areas | GF ships the element empty | **Implemented** with `combat/npc/skill_removals.tsv` |
| **Dungeon events of monster skills** | `Effect/CallDungeonEvent` in 773 areas | GF strips it; the event groups are server data | **Partly implemented** with `combat/npc/skill_events.tsv`: the 488 of the caster whose group puts an abnormality on an NPC |
| **Skills object NPCs repeat** | `ObjectNpcAiParam/RepeatSkill` with skill and interval | GF ships the element empty | **Partly implemented** with `combat/npc/repeated_skills.tsv`: the 108 whose skill only gives abnormalities |
| **Items a quest starts with** | `시작아이템` in the header of 41 quests | GF strips it | **Implemented** with `quest/starting_items.tsv` |
| **Another AI by an event** | `npcAi` steps with monster and AI number | GF strips the steps and the AI | **Implemented** with `npc.ai` in `npc/combat_ai/mappings.tsv` |
| **Leaving a dungeon** | Whether it is made for one player, where its exit leads, and the task each of its quests goes back to | GF ships the quests a dungeon restores (`RestoreTargetQuest`), not the rest | **Implemented** with `services/dungeon_places.tsv` and `quest/return_tasks.tsv` |
| **Where a class begins** | Level, place, finished quests and the hold on its first map, by class | GF ships only the intro movie of map 7087 and the conditions of the Reaper's quests | **Implemented** with `progression/creation.tsv`, `quest/finished_at_creation.tsv` and `area/class_confinement.tsv` |
| **Monster skills that break immunity** | `Skill@breakInvincible` | GF ships it (4,207 attack skills) | **Implemented** in `npcs/combat/hits.rs` and `game/landing.rs` |
| **Healing of monsters** | `hpResetWhenCombatEnd` of the AI (true without it) and `recoverHpRatio`, `recoverHpInterval` of `NpcData` | GF ships neither | **Implemented** with `combat/npc/keeps_wounds.tsv` and `combat/npc/hp_recovery.tsv` |
| **Nearest reach of monster skills** | `attackRangeMin`: how near a target may be for the AI to use the skill | GF strips it and keeps `attackRange`, `attackRangeMax` and `adjustTargetingPos` | **Implemented** with `combat/npc/nearest_reach.tsv` for the 1,705 skills an AI asks about |
| **Sight and ground of areas** | `ignoreLos` and `setRangeHeightToGround` on every skill area | GF ships neither; sizes and offsets are the same | **Implemented** for monster areas with a radius over 10,000 (`combat/npc/wide_areas.tsv`) |
| **Reactions** | Motion IDs, rates by size and in PvP, gauges, resistance and no-reaction windows on skills; `Reaction` stats on NPCs and classes | GF keeps `basicRate`, `miniRate` and `ignoreSkill` (nearly all equal to the older data), `BasicActionData`, `ReactionData` without its no-reaction windows, and `ReactionCancel` | **Implemented** in `game/reactions.rs` with curated tables |
| **Physical and Magical Stats of Monsters** | `NpcData/Stat` authors `physicalAttack`, `magicalAttack`, `physicalDefence` and `magicalDefence` for 521 templates | GF strips them, but keeps `physicalFactor`, `magicalFactor` and `skillDamageType` of NPC skills (the type differs on six) and has changed `atk` or `def` of 164 of the templates | **Implemented** with `combat/npc/type_stats.tsv`; GF-only templates have no source |
| **Class Ratios and Level Gap in Damage** | `WorldData` authors `SoloAdjust`, `LightPartyAdjust`, `EliteAdjust`, `LevelBalanceAdjust` and `LevelAdjust/Damage`; `NpcData/Template` authors `elite`, `isLightParty` and `isSoloAdjust` | GF strips all but `elite`, which differs on 4 shared templates (all elite in GF) | **Implemented** with `combat/classes/damage_ratios.tsv`, `combat/classes/level_balance.tsv` and `combat/npc/elite_tiers.tsv` |
| **Pace of Monster Skills** | `ignoreAttackSpeed` on 392 skills of 28 bosses keeps their pace under attack speed changes | GF strips the flag; 374 of the skills are still there | **Implemented** with `combat/npc/fixed_speed_skills.tsv`; skills only GF has follow the attack speed |
| **Linked Debuffs (`StatLink`)** | 40 abnormalities take a share of a stat of the caster | GF strips the element from all 40. The texts (`$calcValue(multiple,type,ratio,..)`) name the type of the effect, never the stat of the caster, and have the ratio 0 in all but one: Pledge of Protection has 0.15. A 0 in a text does not mean that the link is off | **Partly implemented** with `combat/abnormality_stat_links.tsv` for the 18 that change stats. That GF still applied the links is **Inferred**; the rest is listed below |
| **Abnormality Target and Bounds** | `Abnormal@mobSize` limits hit effects to players, monsters or one size; `min`/`max` bound healing (105) or roll damage dealt (162) | GF strips the three attributes. One value contradicts the GF text and is left out (`75000021`, "reduces healing effects by 10%") | **Implemented** with `combat/abnormality_targets.tsv` and `combat/abnormality_ranges.tsv` |
| **Equipment Lock (338)** | On 3 abnormalities | On 51, among them Deadly Gamble, Guardian Shout and Fiery Rage; no client text mentions it | **Open** |
| **Boss Gauge Layers** | `BossGage.xml` authors `layer` (segmented `X10` bars) | `BossGage` drops `layer`; client renders one bar and uses `S_BOSS_GAGE_STACK_INFO` for infinity/stack mode | **Implemented** in `combat/hits.rs` |
| **DPS Meter** | Absent | **Patch 105–109:** Native client DPS meter driven by `S_EACH_SKILL_RESULT` & `S_BOSS_GAGE_INFO` | **Compatible** (wire fields match) |
| **Player Stat Packet** | Earlier `S_PLAYER_STAT_UPDATE` layout | **Patch 108:** `.17` layout with physical/magical attack, defence, crit power, piercing, defence reduction, heal value | **Implemented** in `schemas/stats.prot` & `world/stats.rs` |
| **Skill Cooldown Packet** | Single cooldown duration | **Patch 114:** `S_START_COOLTIME_SKILL` adds `UsedStacks` and `NextStackMilliseconds` | **Implemented** in `schemas/combat.prot` |
| **Anger mode & hate list** | Per template `NpcData/Anger`: `gaugeSize`, `time`, `moveSpeedUpRate`; damage fills the gauge; highest aggro is the target, a new target gets `+100`, other entries decay `9% + 3`/s (`WorldData/Aggro`) | GF keeps only `Anger@gaugeSize`; no evidence of a rule change | **Implemented** in `npcs/aggro.rs` (`time` and speed from `combat/npc/anger.tsv`); the patterns of rage are in `npc/combat_ai/rage_works.tsv` |
| **Monster AI** | Works, conditions, patterns, links between works and the AI of each NPC | GF keeps `AIData` (12,753 AIs) and `AiTemplate` as empty shells with a few times and distances. Skill names in `SkillData` tell steps and phases of some bosses | **Implemented** with `npc/combat_ai`; two bosses only GF has borrow the AI of a relative (`npc/ai_relatives.tsv`), the others rotate through their avoidable attacks |
| **Guild member packets** | Members are removed by name (`C_BANISH_GUILD_MEMBER`); member entries have 73 fixed bytes | Members are removed by player ID; `S_GUILD_MEMBER_LIST` entries, `S_ADD_GUILD_MEMBER` and `S_UPDATE_GUILD_MEMBER` carry one more 32-bit value after the section (the gauntlet difficulty, sent as 0) | **Implemented** in `schemas/guild.prot` |
| **Adventure coins** | The data names the three minutes between two gains, dungeons that take their price on entry, and the coins of each item | `ActPoint` has maximum and amount without the time, `DungeonConstraint` the prices; items name their coins only in their title | **Implemented** in `handlers/coins.rs` and `handlers/dungeons.rs`; the rest is in `services/adventure_coin_items.tsv`, `services/dungeons_paid_on_entry.tsv` and `combat/constants.tsv` |
| **Vanguard requests** | Next to the requests stand the festival or opening times some need, the reset hour, and bonuses for 3, 8 and 16 reports a day | `EventMatching` keeps the requests, pay, limits and the weekly bonus and strips the rest; its bonus message names only the weekly one | **Implemented** in `handlers/vanguard.rs`; no bonus for a day, and festival requests are left out |
| **Pets & partners** | 238 companions in `ServantData`, with starting energy and energy loss per minute | 371 companions (337 pets, 34 partners) with maximum energy only; 133 of them have no source for the energy loss | **Partial** in `handlers/companions.rs`: adopting, energy, food, looting, clothes, looks, growth and adventures; bond skills, most gifted skills, gathering and special storage are missing |
| **Blocked hits** | Server data authors the stamina rate per attacker kind, the ally share (`DefenceDamageAdjust`), perfect-block windows (`CriticalSuperArmor`) and the Shield Wall flags | GF keeps the block value of weapons (passivity `109`), its scaling (abnormality effect `113`), `superArmor`, `allDirection` and the zone; the rest is absent, with no evidence of a rule change | **Implemented** in `game/block.rs`, except perfect blocks |
| **Passivity cooldowns** | `Passivity@passivityCoolTime` lets a passivity rest after it worked; 158 rows that GF still has carry one | GF strips the attribute. Eleven newer rows (Kaia's Soul) state their 60 or 300 s only in their texts | **Implemented** with `combat/passivity_cooldowns.tsv` |
| **Cooldown passivities** | `Passivity@targetCategory` names the skills whose cooldown type `182` shortens | GF strips the attribute. Two rows are new (13077, 13078); their texts name the same skills as 13050 and 13051 | **Implemented** with `combat/passivity_cooldown_targets.tsv` |
| **Enchanting and repair** | `MaterialEnchantData` and `MaterialRepairData` author chances, failure bonus, level loss, damage, price and materials; one packet with a flag adds and removes protection items | GF strips all of these and keeps the number of materials per step, the highest level and the item links. Rows 1125 to 1144 are new, and rows 1103, 1106, 1109 and 1112 need one material from +10 instead of two. Three additive types are new, and protection amounts differ | **Implemented** in `handlers/enchanting.rs` and `handlers/repair.rs` with curated tables; steps where both versions differ or no source exists are refused, additives are missing |
| **Dismantling** | One item per add request with a success flag in the reply; at most two fixed outputs per enchant | An array of items per request, no flag the client reads, up to four fixed outputs, and other amounts in 85 of the 363 shared rows. The chances and amounts of random outputs are not shipped | **Implemented** in `handlers/dismantling.rs`; random outputs from `progression/dismantle_random.tsv` |
| **Binding** | `boundType` with `Loot`, `Equip` and `EquipToItem` | The same, with `Identify` as a fourth type no item has | **Implemented**: bound on pickup, by wearing and by the gear a crystal goes into (contract 32); unbinding is missing |
| **Item options** | `linkPassivityCategoryId` and the effects of `EquipmentEnchantData` with pools | The same pools with their weights, 13,573 items; 234 newer items have a system of their own (`RandomEquipmentTemplate`) without weights | **Implemented**: chosen by the player for unidentified gear (contract 52), drawn when all other gear is made and anew by 137 tokens (contract 108); an evolved item keeps the drawn lines and has the fixed effects of its new form (an emulator choice); taking back a draw and merging are missing |
| **Crystals** | `CustomizingItems` with one passivity per crystal, a chance to break when taken out (0 everywhere) and one when dying | The chance of taking out is gone, 248 rows have two passivities, and 48 new jewellery crystals always break on death. The flag that exempts worlds from the loss is not shipped | **Implemented** in `handlers/inventory/crystals.rs` and `handlers/binding.rs`; worlds of type `battleField` and `citywar` are exempt as a guess in the player's favour |
| **Padded x64 Request Frames** | Unpadded 32-bit/early 64-bit layouts | GF `115.02` x64 adds an 8-byte prefix on `C_START_SKILL`, `C_START_TARGETED_SKILL`, `C_START_INSTANCE_SKILL(_EX)`, `C_START_COMBO_INSTANT_SKILL`, `C_SKILL_LEARN_REQUEST` | **Implemented** in `schemas/*.prot` |
| **Critical rates (`Property@criticalRate`, `Targeting@criticalRate`)** | 914 player skills and 522 with rates on single targetings | GF strips both attributes everywhere | **Implemented** with curated rates (`combat/skills/critical_rates.tsv`, `targeting_critical_rates.tsv`); skills only GF has count as 1 |
| **Edge explosion (`StackExplode`)** | Power and critical chance by Edge, and the limits of Edge (`StackSystem`: 3 to 10, 8 s) | The element is on the same 22 skills without values; the limits and the Edge each hit gives (`StackAccum`) are gone | **Implemented** in `game/combat/edge.rs` with curated values |
| **Power by learn level (`TotalAtkBonusPerLevel`)** | 3.5% per level above the learn level, until 65 | GF ships the learn levels and the links between skills, not the rate | **Implemented** with a curated rate (`combat/constants.tsv`) |

Links not implemented yet. The share of the stat the caster has at that moment, per stack, belongs on top of the value of the effect:

- Periodic damage `100510`, `100530`, `600907`, `600927`, `700800`, `700820`, periodic healing `201850`, and the MP drains `503101` to `503103`, which do nothing without it.
- Shields `702001` and `800304`, and the mana shields `201305` and `500602`.
- Damage multipliers (162) `300301`, `602103`, `10152050`, `10154030`, `10154400`, `10154482`, `10155533`, `10155552`.

---

## 3. Server-Side Tables in `assets/game` and `assets/world`

The shipped GF `115.02` client `DataCenter_Final_EUR.dat` only ships client-facing data.
Server-side combat and world rules live in curated TSV tables in `assets/game` and `assets/world`:

- **Combat constants & base stats:** combat constants, base class stats,
  critical, level adjust, mana and stamina pools (`assets/game/combat/`).
- **NPC combat & movement:** AI profiles, dungeon events, NPC walk/run speeds, perception
  radii/aggression, and loot bags (`assets/world/` + `assets/game/combat/`).
- **Player skill metadata:** hit-immunity windows, stamina recovery delays,
  starting passives, and which projectiles fly back (`assets/game/combat/`).
- **Projectiles of monsters:** which follow their target, lie still, end with their first hit, pass
  walls or go to every player (`combat/npc/projectiles.tsv`). GF ships their speed, distance, muzzle,
  life time and areas.
- **Shops:** what merchants and tokens sell, and for how much. The client ships only the titles of
  windows and tabs (`assets/game/services/`), and for reputation points also price and grade
  (`ReputationItem`), but not the shop. What merchants pay for items is in the client
  (`ItemData@sellPrice`); that they take nothing free is an emulator rule.
- **Quest & world tasks:** quest movie/teleport/item-use stages, work-object effects,
  teleport coordinates, and NPC quest phase windows (`assets/world/`).
- **Dungeons:** GF ships the dungeons of the matching window with levels, item level, coins and
  party, but neither where a dungeon begins nor where it lets players out, only the direction for
  some (`services/dungeon_places.tsv`).
- **Etchings:** GF ships the items, their texts and the passivities, but not which passivities an
  etching gives (`progression/etchings.tsv`).
- **Travel:** GF ships where each scroll leads (the `Teleport` effect of its skill) and the
  Pegasus flight paths, but neither the towns of Safe Haven scrolls, nor which travel items are
  kept on use, nor the routes with their fees and levels. NPC teleports have names, conditions
  and continents but no positions, and camps only names; which NPC offers which list is missing
  too (`assets/game/area/`, `assets/game/services/`).
