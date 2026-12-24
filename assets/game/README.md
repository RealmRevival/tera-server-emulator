# Gameplay tables

Compact TSV tables for server gameplay balance and rules. The `tera-assets` crate embeds them at compile time.

| Table | Contents |
| --- | --- |
| `area/fall_teleport.tsv` | Continents that recall players who fall below them (the floating islands 2000 and 2050): baseline height, landing and the bounds of the wait for a predicted fall. |
| `area/revive_points.tsv` | Where the dead return per area section: a tree of nodes per continent (parent `0` is an area, whose fence column lists its map blocks of 15,360 units) with priority, fence, height bounds, the revive point and its region name (`StrSheet_Region`). A point missing in part is already filled in from around it. Subsections with the point and priority of their parent are left out |
| `area/scroll_points.tsv` | Sections of `area/revive_points.tsv` whose Safe Haven scrolls lead elsewhere than the revive point (`-`: nowhere) |
| `area/camps.tsv`, `services/camp_menus.tsv` | Where the camps lie that NPCs send players to, and the camps and fees of each menu |
| `area/item_sections.tsv` | Area sections with item rules: fence, height bounds and the enabled, disabled and sellable item lists. The server sends them on entering and leaving a section so territory-only items (such as Stepstone's Flare Gun) can be used. |
| `quest/fixed_poses.tsv` | Hand-checked scene overrides. Keep the model pose by suppressing ambient movement and social animations for the matching template and shape. |
| `progression/monster_exp.tsv` | Base kill XP rounded to whole points. Used for matching zone, template, shape and level when the client catalog has no positive XP. |
| `combat/classes/stats.tsv` | Class power, endurance, attack speed, critical factor, resist and power, and directional critical adjustment |
| `combat/constants.tsv` | Named combat, recovery, loot, aggro, party and interaction constants |
| `combat/level_adjust.tsv` | Damage and critical adjustment per level gap |
| `combat/npc/critical.tsv` | NPC critical stats; the `0 0` row is the default for unlisted templates |
| `combat/npc/anger_rates.tsv` | How fast NPC templates gather anger with low, medium and high HP, for those that differ from 1 (0 never enrages) |
| `combat/npc/fixed_speed_skills.tsv` | NPC skills that keep their pace whatever the attack speed (`ignoreAttackSpeed`), per template |
| `combat/npc/blockable_all_around.tsv` | NPC attacks a block stops from every side (`allDirectionDefence`), per template |
| `combat/npc/borrowed_skills.tsv` | Monsters that use the skills of another template of their zone (`lender`). GF ships those skills, but not who borrows them. Inferred: listed are only monsters whose own skills are missing or have no power in GF, which have the body or the model of the lender, and whose level is at most three away from its level. Tables of skills list the lender |
| `combat/npc/speeds.tsv` | NPC walk and run speeds (`Stat@walkSpeed`/`runSpeed`); the `0 0` row is the default (`60`/`110`) |
| `combat/npc/abnormality_landing.tsv`, `combat/skills/abnormality_landing.tsv` | How surely a skill puts an abnormality on its target: rate, force (no roll) and duration factor for small, medium and large monsters and players. Unlisted ones land at rate 1. Player rows name a class (last two digits of the template) or one template; NPC skills are written `zone:templates:skills` |
| `combat/classes/damage_ratios.tsv` | What each class deals to and takes from solo, light party and elite monsters |
| `combat/classes/level_balance.tsv` | The same by class and level, against every monster; 1 without a row |
| `combat/npc/elite_tiers.tsv` | Elite NPC templates made for one player or a light party; the other elite ones are for a full party |
| `combat/npc/type_stats.tsv` | Physical and magical attack and defence of NPC templates and the multiplier of that attack in critical hits; unlisted ones have none |
| `combat/npc/reaction_stats.tsv` | What decides whether reactions and abnormalities work on an NPC: strength, resistances, knockdown gauge, immune categories and the time after which it forgets repeated abnormalities. The first row (`*`) holds for every unlisted template. The last one lists the newer bosses the older data lacks (a `BossGage` entry, or `elite`, `showAggroTarget` and at least a billion HP) with the values its bosses share |
| `combat/npc/repeat_resistance.tsv`, `combat/npc/repeat_resistance_steps.tsv` | Resistance a monster grows against a kind of abnormality after the first and each further landing, and templates with another step |
| `combat/skills/runemark_gifts.tsv` | The abnormality a Valkyrie gets with its first, second and further runemark, and the one it gets when the marked enemy dies with so many. GF does not ship it |
| `combat/skills/runemarks.tsv` | What an area of a Valkyrie skill (`targeting`, `area`) has to do with runemarks: how many it adds or takes (`count`) and how many it needs (`from`, `to`). `own` areas are meant for marks the Valkyrie holds itself after their enemy died. GF does not ship it |
| `combat/npc/hp_changes.tsv` | Exceptions for the fixed changes of HP of monster skills (`Effect/HpDiff`): `points` although the value is as small as a share of the maximum HP, `split` among the targets, and `unknown` for a loss that kills at once, or by repeating within three seconds, while nothing tells whether it has a target condition: with 1 it is left out, with 2 it comes once per cast, because only its repeating is in doubt. `areas` lists `targeting/area` places |
| `combat/npc/target_conditions.tsv` | Whom an area of a monster skill strikes, or gives abnormalities to on its own side: `npcs` as `zone:template` (`*` for any), with `<` or `>` and a share of the HP; carriers of one of the abnormality `kinds` or `ids`, and not of `not_kinds` or `not_ids`; `staggered` ones. With `early` the wanted abnormality already counts when the area looks for targets, so a later area of the same targeting can still take the others. `areas` lists `targeting/area` places |
| `combat/skills/resurrections.tsv` | Shares of the maximum HP and MP a dead player gets up with, by the skill that raised it; `common` skills belong to scrolls. GF ships the skills without the shares |
| `combat/skills/cleanses.tsv` | What a targeting of a skill takes off its targets: debuffs up to a `level`, or abnormalities of the listed `kinds` (stances and auras that are switched off or make room for another), or staggers and knockdowns (`reactions`). GF does not ship it |
| `combat/skills/uncleansable.tsv` | Debuffs that no skill takes off although their level would allow it: the snowman curses, which only end by moving |
| `combat/npc/death_skills.tsv` | The skill an object NPC casts when it dies, before it is gone. Only skills that GF has are listed |
| `combat/npc/repeated_skills.tsv` | The skill an object NPC repeats while players are near, and the time from one start to the next. GF marks these NPCs (`ObjectNpcAiParam/RepeatSkill`) and leaves the values out. Only skills that give abnormalities without damage are listed. |
| `combat/npc/skill_removals.tsv` | What an area of an NPC skill takes off those it reaches, before it gives anything: `kind:<kind>:<highest level>`, `id:<abnormality>`, or one `stack:<abnormality>`. `areas` lists `targeting/area` places |
| `combat/npc/skill_calls.tsv` | Whom a skill of an NPC calls: one row for each called member of its party (`call` numbers the calls of a skill), `at_ms` after its start at the pace of the skill, then `delay_ms`. `place` is `me`, `target` (whom it hates most) or `aim` (whom the skill aims at), `x` before it and `y` beside it, `faces` one of these, `owner` or an angle in degrees. `flags`: `dies` leaves with the death of its caller, `owner` as soon as its caller does not fight, `stays` does not leave with the end of its own fight, `alone` hates only the target it comes to, `flies` keeps the height `z`. A row with a `territory` calls the NPCs of that event territory instead of a member |
| `combat/npc/skill_events.tsv` | Dungeon events (`zone:group`) that an area of an NPC skill starts when it takes its caster, those that put an abnormality on an NPC. `areas` lists `targeting/area` places |
| `combat/skills/support_aggro.tsv` | How much more monsters that hate a player hate whoever helps that player with a skill, whatever the help was worth. Skills without a row give half of the HP they restore |
| `combat/skills/common_switches.tsv` | Common skills taught by skill books that turn something on (Darkan's Wings), and the skill that turns it off again |
| `combat/skills/friendly_areas.tsv` | How the areas of player skills for allies and the party choose: whom first (`distance`, `direction`, `lowest_hp`), whether they go through walls, and whether their height counts from the ground. Unlisted skills take the nearest and need sight |
| `combat/classes/healing.tsv` | Share of heal power and of magical attack in the heals of a class (`HealAdjust`, `MagicalHealAdjust`) |
| `combat/npc/reaction_guards.tsv`, `combat/skills/reaction_guards.tsv` | What a running skill protects its caster from: a window without reactions, and resistances that replace or add to its own |
| `combat/npc/area_reactions.tsv`, `combat/skills/area_reactions.tsv` | Which reaction an area causes: basic motion (2 and 3 knock down), stagger, a second motion and its chance, grade, turn of the target, gauge points, and for players rates by monster size and between players. `areas` lists `targeting/area` places or `*`. NPC skills without a row use motions 2 and 1; player skills without one cause none |
| `combat/npc/hp_recovery.tsv` | The share of its HP a monster gains (or loses, under zero) every so many seconds, in a fight and out of it (`recoverHpRatio`, `recoverHpInterval`; 94 monsters) |
| `combat/npc/keeps_wounds.tsv` | Monsters that keep the HP they have lost when a fight is over (`hpResetWhenCombatEnd` of their AI is `false`), per zone; all others are whole again |
| `combat/npc/nearest_reach.tsv` | How near a target may be for the AI to use a monster skill (`attackRangeMin`, for ordinary size): the 1,738 skills whose reach a condition of the AI asks for |
| `combat/npc/strike_back_allowance.tsv` | How much farther than 200 units some large monsters may stand from a perfect block that strikes back. GF does not ship it; inferred: it keeps these values |
| `combat/npc/pushes.tsv`, `combat/skills/pushes.tsv` | Where an area pushes or pulls whom it staggers: `value` units toward (`pull`) or away from (`push`) the centre, or (`relative`) until it is that far from it, along the line through the centre or the `facing` of the attacker turned by `angle`; `cuts` lets it take the place of a push that still runs. GF ships only the speeds. `certainty` of a monster row: Confirmed, or Inferred from a skill of another monster with the same name, places and speeds. The rows of Thunderbolt 290901, 290902, 290920 and 290921 are Inferred from 290900 |
| `combat/npc/projectiles.tsv` | What GF does not ship about the projectiles of monster skills, by kind: `homing` ones follow their target, or lie where it stands; `stays` ones lie still although they have a speed; `vanishes` ones end with their first hit; walls do not shelter from `sees_through` ones; how `unknown` ones behave nobody knows, and they are not launched. `everyone` names skills that launch one at every player in range. A projectile can stand in several rows |
| `combat/npc/wide_areas.tsv` | Monster areas with a radius over 10,000: whether walls and hills shelter from them (`sight`) and whether their height counts from the ground under each target (`ground`). `areas` lists `targeting/area` places. Unlisted ones have neither |
| `combat/reactions.tsv` | Reactions (`npc` 0 for players) that turn the creature to the attacker, and the milliseconds in which they protect from another one |
| `combat/reaction_grades.tsv`, `combat/impact_by_level.tsv` | What the grade of a hit adds to a stagger, and the impact and balance of each level |
| `combat/abnormality_categories.tsv` | Categories of client debuffs, and those that cannot begin during a knockdown |
| `combat/multi_hit_landing.tsv`, `combat/skills/multi_hit_landing.tsv` | Factor on the landing chance by number of targets, and the skills that do not use row 1 |
| `combat/classes/reactions.tsv` | Strength and resistance of each class for reactions, strength of its abnormalities, and direction factors for reactions |
| `combat/skills/blockable_all_around.tsv` | Player skills a block stops from every side (`allDirectionDefence`), used in duels |
| `combat/skills/shield_walls.tsv` | Blocks that let no damage through to the blocker or the allies in their zone (Lancer Shield Wall), and the abnormality an attack that ignores blocks leaves when it ends them |
| `combat/skills/crest_connections.tsv` | Skills a glyph turns into another one when cast |
| `combat/skills/own_resource.tsv` | Share of the class resource that a skill gives its own caster, whether or not it strikes |
| `combat/skills/damage_taken.tsv` | Share of the damage that a skill lets its caster take while it runs, and the milliseconds it holds for (0 and 0 for all of it) |
| `combat/skills/charge_abnormalities.tsv` | What a charge puts on its caster as long as it is held: half the run speed |
| `combat/abnormality_hp_on_hit.tsv` | Buffs that change the HP of their holder with the strikes of a skill, and whether each target counts once for a use |
| `combat/skills/cooldown_on_hit.tsv` | Skills whose cooldown starts with the first landed hit |
| `combat/skills/vanishing_projectiles.tsv` | Projectiles lying in the world that burst once and disappear when a target sets them off |
| `combat/skills/button_rows.tsv` | Skills that GF has split off from a button, and the button whose rows count for them in all tables of this folder (Inferred: both strike alike). A skill with rows of its own does not belong here |
| `combat/skills/second_hit_delays.tsv` | How long the second hits of a skill wait after the hit they follow (One-Inch Punch). GF does not ship it |
| `combat/skills/second_hit_reactions.tsv` | Skills whose second hit needs a target in a certain reaction (`abnormal`: held by a stun) |
| `combat/skills/player_summons.tsv` | NPCs player skills summon per player template (delay, NPC, distance, HP/attack/defence ratios, aggro rate, lifetime, owner abnormality) |
| `combat/skills/critical_rates.tsv`, `combat/skills/targeting_critical_rates.tsv` | Factor on the critical chance of a skill's hits, and of single targetings where they have their own; 1 without a row |
| `combat/skills/edge_gain.tsv` | Warrior Edge a skill gives each time one of the listed targetings lands, whatever the number of targets |
| `combat/skills/counter_hits.tsv` | The skill with which a counter strikes back; it counts as learned with the counter |
| `combat/skills/edge_explosions.tsv` | What Edge adds to the hits that spend it: shares of `totalAtk` and factors on the critical chance at the least and the most Edge |
| `combat/abnormality_rules.tsv` | What the client data leaves out about abnormalities: most and first stacks, holder levels, a needed abnormality, refresh and overwrite flags, and the conditions that cancel them (`code` or `code:value`). `held_back` marks those that do lasting harm because what ends or answers them is not modelled: they never begin. Holds only client abnormalities that differ from the defaults; an unlisted one follows the defaults |
| `combat/abnormality_effect_rules.tsv` | The server-side parameter (`variation`) of follow-ups (223), final HP changes (221) and companions (264), the MP a mana barrier (228) takes for each point of damage, and the bounds of periodic changes (51, 52, 53), per abnormality, effect and value |
| `combat/abnormality_stack_triggers.tsv` | Stacks at which an abnormality brings another one (248) |
| `combat/passivity_cooldown_targets.tsv` | Category of the skills whose cooldown a passivity shortens (types 182, 192 and 195; `targetCategory`, stripped from GF). 13077 and 13078 have no older row; their texts name the skills of 13050 and 13051 |
| `combat/passivity_stat_links.tsv` | The stat of its holder a passivity draws on, and the share of it that joins its value. The ratios stand in the GF texts of the passivities |
| `combat/passivity_crit_stacks.tsv` | Passivities whose abnormality grows with each hit that is not critical and goes with the first that is, as their GF texts say |
| `combat/skills/perfect_blocks.tsv` | How long after its start a block is perfect (`0`: as long as it lasts), and the abnormality that brings (`*`: every skill of the class). GF does not ship it; inferred: it keeps these times, also for its own skills |
| `combat/skills/blocks_monsters_only.tsv` | Skills whose block stops no attack of a player. GF does not ship it; inferred: it keeps them |
| `combat/passivity_cooldowns.tsv` | Milliseconds a passivity rests after it worked (`passivityCoolTime`, stripped from GF); eleven newer ones (5012237 to 5012250) come from the times their GF texts state |
| `combat/abnormality_ranges.tsv` | `min` and `max` of healing received (type 105: bounds of the running product) and of damage dealt (type 162: a factor rolled per hit) |
| `combat/abnormality_stat_links.tsv` | Effects whose strength is a share (`ratio`) of a stat of the caster (`source_type`), per abnormality and effect type; the client leaves the share out. Only effects on stats; periodic effects, shields and damage multipliers do not read links yet |
| `combat/abnormality_targets.tsv` | Creatures the hit effects of an abnormality are limited to (`any` monster, `player`, or one size); unlisted ones work on everyone |
| `combat/skills/elements.tsv` | The element a landed hit of a Sorcerer skill charges (`fire`, `ice`, `arcane`). GF does not ship it |
| `combat/skills/fusions.tsv` | The Fusion skill that charged elements open, by the element that is missing (`-` for none), and the abnormality that lasts as long. GF does not ship it |
| `combat/skills/power_by_hp.tsv` | Skills whose power follows the HP of their caster (`own`) or `target`: its share in equal steps from full HP down. GF does not ship it |
| `combat/skills/locked_categories.tsv` | Skill categories that need an abnormality of type 209. Only those whose unlocking abnormalities the server applies; 15 more are not locked. Nothing unlocks 5436, the Fusion without elements |
| `combat/skills/projectile_flights.tsv` | Projectiles that turn around when their second targeting begins and fly back to their caster, through everybody again (`returns`), and those that fly to the crosshair in one go with a speed, range and radius of their own. The Sorcerer's are inferred: Prime Flame has the same two targetings as the Mystic's Boomerang Pulse, and one flight of Iceberg stands for six short ones. `bursts` marks those that go off at the first they meet instead of flying on, and `ends_in_blast` those that go off at the end of their way when no shot has set them off before (Snare, Inferred from its text). How all others start and fly comes from the client data |
| `combat/skills/start_abnormalities.tsv` | The abnormalities a skill puts on its caster when it starts, and after how many milliseconds at normal speed. GF does not ship it |
| `combat/abnormality_cooldowns.tsv` | When an abnormality starts or resets the cooldown of a skill category (effect 261): when it begins, runs out or ends; `only_ready` spares skills that are cooling down. GF ships the effect without the moment. The row of 10152354 is not from the effect: the text of Rolling Reload lets its cooldown start after the second dodge |
| `combat/resources/stamina.tsv` | Class resource maximum, tick and recovery rates (negative: decay), with level-dependent maximums, the abnormality held while full and whether death empties it |
| `combat/resources/block_costs.tsv` | Stamina a blocked hit costs per class (share of the maximum for a hit as large as the block value), from monsters and from players; classes without a row pay nothing |
| `combat/resources/mana.tsv` | Class mana management mode, heartbeat cycle, recovery or decay amount, and decay delays |
| `combat/target_count_adjust.tsv` | The share of its damage that a strike keeps against each of so many targets (`normal`), and a shot or flying projectile against the target it strikes at this place (`pierce`). GF names the rule in its texts, but does not ship the numbers |
| `combat/skills/target_count_exceptions.tsv` | Flying projectiles that lose nothing (`exempt`) or by both shares (`both`), and how sure that is. Targets that a skill locked on are no matter of this table: each is struck alone and takes everything |
| `progression/class_levels.tsv` | Maximum HP and MP by class and level |
| `progression/combining_starts.tsv` | Items that start a recipe and differ from the others of their `combatItemType` in whether combining uses them up beside the materials (1) or not (0), such as the cooking recipes, which stay. GF does not ship it (Inferred); where a text of GF names an amount, it agrees |
| `progression/etchings.tsv` | Passivities that each etching gives the gear it is put on. The client data has the passivities and the text of the etchings, but not which belong together. Inferred: all of these agree with the text number by number; a few add an effect the text does not name. Etchings that work by chance and those for the back are left out |
| `progression/item_levels.tsv` | Equipment level of each item with an `itemLevelId` (base level, per-enchant and per-step additions); the character item level weights these by slot. GF does not ship the levels. Inferred: ranks 23 and 24 (Kaia's Soul, Mahtnan, Frost Flower) from what the dungeons that came with them ask for, the belts and brooches of Kaia's Fury and the Starshimmer jewellery as the next steps of their kind. 219 items have the level of the one with the same category, rank and stats |
| `progression/equipment_evolution.tsv` | Gear that evolves into another item: required enchant, result, whether it must be bound, price and materials (`item:amount`). Holds the certain evolutions of items without masterwork or awakening whose result matches the client's `EquipmentEvolutionData`; chance-based ones are left out |
| `progression/dismantle_random.tsv` | Random outputs of dismantling per `DecompositionData` row and enchant: chance and amount range (both ends included). The client data names the same items but not their chances or amounts; fixed outputs come from the client data |
| `progression/enchanting.tsv` | One enchant attempt per `materialEnchantId` and current level: chance, failure bonus in 1/10,000, chances to lose a level and to be damaged, whether the window hides the chance, price and materials (`item:amount`). Holds the rows client items use, without rows 1125 to 1136, 1141 to 1144 and rows 1103, 1106, 1109 and 1112 from +10, whose costs do not agree with the client data. Rows 1137 to 1140 (Frost Flower): GF ships the kinds of material, chances and prices are those of rows 1121 to 1124 and the amounts an emulator choice |
| `progression/repair.tsv` | Price and materials to repair a damaged item, per `materialRepairId` and enchant; every listed repair is certain |
| `progression/ep_attack.tsv` | The attack of each class from level 65 on, of which EP perks add a share to a skill |
| `progression/ep_daily_limits.tsv` | EP experience of a day at each EP level. Beyond it a little less and less is gained |
| `progression/ep_enchant.tsv` | The share of an EP level that enchanting gear of a rank to a level gives |
| `progression/ep_items.tsv` | What items do to enhancement points: `points` for good, `exp`, a fresh `daily_limit`, or `clear_page` for the page of perks in use. GF ships the kind of each item (`combatItemType`), the amounts are in its texts or curated |
| `progression/ep_monsters.tsv` | EP experience of monsters that do not follow the rule for their size (large ones give `ep_large_monster`, others none) |
| `progression/skill_polishing_exp.tsv` | Total skill polishing experience at which each level ends, from level 0, and the points the level gives |
| `progression/skill_polishing_items.tsv` | Skill polishing experience of items: used from the bag (`use`), on pickup (`pickup`), or on pickup for the party (`party`), and the character level an item from the bag needs |
| `services/companion_abilities.tsv` | What each pet and partner can do from the start. `source`: `text`, the text of its item in GF names the same abilities; `inferred`, no text of GF does or it leaves some out. 54 companions without either are left out |
| `services/companion_foods.tsv` | The experience a food gives a pet, as its text in GF tells. Food that is not listed gives none |
| `fishing/rods.tsv` | The grades of fish each rod catches and the abnormality with its bonuses. A lucky draw gives one grade more, which GF's texts count |
| `fishing/areas.tsv` | Water with fish: its height, its shore and its rewards. Confirmed by the sections where GF allows bait; the exact shore is Inferred |
| `fishing/rewards.tsv` | What bites, per water: the draws in their order with their chance, the grade by weight, then one catch by weight with its minigame, experience and goods (`item:amount`, `item:least-most`). The fish of each water agree with GF's texts; chances, weights, levels and experience are Inferred |
| `fishing/chance_bonuses.tsv` | Which draw bait, rods and dishes raise, and how. The values are GF's |
| `fishing/minigame.tsv` | The shortest time each level of the minigame can be won in: how long the fish has to stay in the box. GF's values |
| `fishing/experience.tsv` | What the experience of a catch is multiplied by at each level. Inferred |
| `services/box_chances.tsv` | Chances of the goods of which one comes out of a box, in the order of the client data (`Gacha`, `RandomReward`), per class, race and gender where it has lists of their own. GF ships the goods, not the chances. Inferred: only boxes whose goods and amounts agree with GF one by one are listed. The accessory chests 90187 and 90188 have equal chances, an emulator choice |
| `services/box_goods.tsv` | Goods of boxes that open without a window and of which GF ships no goods (`ItemConversion`): one draw comes, with all of its rows. Draw 0 tells the amount of a fixed good. Inferred; where GF tells how many sets there are and how large, they agree |
| `services/dungeon_loot.tsv` | What bosses of dungeons drop besides `assets/world/npc/loot`: how often each item is drawn, the chance of a draw and the amount. The items follow from the texts of the client, amounts and chances are an emulator choice |
| `services/adventure_coin_items.tsv` | Adventure coins of the item skills, with their certainty: known, or read from the name of the item |
| `services/dungeons_paid_on_entry.tsv` | Dungeons whose runs are paid on entry instead of when the first fight begins |
| `services/merchant_items.tsv` | Goods of each world merchant in shop order, with `buyPrice` x `priceRevision`. What merchants pay comes from the client data |
| `services/doors.tsv` | Work objects that only teleport: place, direction, the quest that opens them (0 for everyone), destination and departure script |
| `services/quest_journeys.tsv` | NPCs that offer their journey only during a quest, or one of several |
| `services/guild_joining.tsv` | The most accounts and characters in a guild, and the hours a character waits after leaving one |
| `services/guild_managers.tsv` | World NPCs whose menu founds a guild |
| `services/skill_trainers.tsv` | World NPCs who teach skills, with a title in the client data or without |
| `services/travel_menus.tsv` | NPCs that offer a teleport list, a camp list or Pegasus flights, and which one. NPCs whose list is unknown are left out, and so is `72:1450`: the events of its dungeon (9028) wait for monsters that the client data lacks |
| `services/dungeon_places.tsv` | Where a dungeon begins (position, direction in degrees) and where it lets players out. GF ships only some directions of the exits. Three directions (9021, 9506, 9750) were authored in the 65,536 units of the client and are converted (inferred). `-`: unknown; the matching window leaves out dungeons without a known beginning. `private`: made for one player, so that everybody has a copy of its own |
| `services/teleport_lists.tsv` | Destinations of the NPC teleport lists with position and direction in degrees (`-`: unknown, refused with a message). Names and conditions come from the client |
| `services/pegasus_routes.tsv` | Pegasus routes per menu: flight path, fee, least level, region names of both ends, and whether the flight starts without the map. The Village Atlas lists their destinations |
| `services/reusable_travel_items.tsv` | Teleport scrolls and Village Atlases that stay in the bag when used |
| `services/token_shops.tsv` | The shop each token item opens when used: menu (window title, `MenuList`), tab (`StrSheet_Npc`), item and price in tokens, in shop order. Only tokens and goods that the client has and names are listed |
| `services/token_merchants.tsv` | Tokens without a shop of their own whose merchants stand nowhere: menu and NPC (hunting zone and template). Only used to tell the player; those shops are not modelled |
| `services/point_shops.tsv` | Goods of the shops for reputation points in shop order: reputation, menu (window title, `MenuList`), tab (`StrSheet_Npc`), item, whether the tab is known or inferred, and why an item is held back, if it is. Prices and grades come from the client data |
| `services/merchant_token_shops.tsv` | Goods of merchants that take a token which opens no shop itself: token, menu, tab, item, price in tokens, and why an item is held back, if it is. Only goods that the client has and names are listed |
| `services/shop_npcs.tsv` | Merchants that take something else than gold, and the menu of their shop |
| `services/reputation_merchants_place.tsv` | Where the button of the request window leads, and from which level on |
| `services/trade_broker.tsv` | Fees and limits of the trade broker, each with its certainty. The client data names the fees and the limit of offers without their values; a text of the client names the three days of the average price |
| `progression/levels.tsv` | Cumulative XP threshold to leave each level (`StatByLevel.expNeeded`) |
| `progression/exp_level_gap.tsv` | Experience, gold and item penalties by level gap |
| `quest/hunt_credit.tsv` | Quest item chance below 100 % per monster of hunt-and-deliver objectives |
| `crafting/results.tsv` | Chance of exceptional work and experience by recipe, for the recipes where they are known. The jewels (28604 to 28607) have a chance of 0: with their critical results they would bring more gold than they cost |
| `crafting/professions.tsv` | The five professions: name, motion of the work, and the most proficiency by grade |
| `crafting/tests.tsv` | Proficiency tests by profession and grade, as in the client data: the points that pass it, and for each part the recipes that count, their points and the most points |
| `crafting/additives.tsv` | Additives: profession, and how much more often work turns out exceptionally well |
| `gathering/nodes.tsv` | Nodes that everybody can gather: continent, kind, gift, how many stand at a time, seconds until one returns and how far that varies, and the places they share (x, y, z, heading). Places without a floor that players get to are left out |
| `gathering/kinds.tsv` | Time and production points of a pick by kind, and the richer gift with its chance |
| `gathering/gifts.tsv` | What a gift gives: every bag comes by its own chance and then gives one of its items |
| `quest/collections.tsv` | How long quest collection nodes take to gather and to return, for those that differ from the default row `0` (6 s and 30 s) |
| `quest/task_items.tsv` | Items each quest task inserts (`완료시삽입아이템`) and deletes (`완료시삭제아이템`) on completion. The extractor merges them into every supported task. |
| `quest/finished_at_creation.tsv` | The missions a new character has behind it, for classes that begin later in the story: the client's story groups 1 to 15 for Reapers |
| `progression/creation.tsv` | Level, map, place and direction (degrees) of new characters that do not begin at level 1 on Stepstone Isle |
| `progression/starting_kit.tsv` | What new characters of each class wear (slot) and have in the bag (slot 0). All of it is bound |
| `area/class_confinement.tsv` | The quest task after which scrolls, saved places, offers and the matching window lead a class away from the map its story begins on |
| `quest/starting_items.tsv` | Items a quest hands out when it begins. GF does not ship them. Those no task needs and players could pass on come once per character |
| `quest/begin_beside_giver.tsv` | Quests that begin by themselves although their giver stands in the open world, where others wait for it |
| `quest/presents.tsv` | Items that a task hands out only once per character, because they have other sources and can be sold. An emulator choice |
| `quest/dungeon_quests.tsv` | The quests that go back when their player leaves a dungeon (`RestoreTargetQuest` of the client) |
| `quest/return_tasks.tsv` | The task each task of these quests goes back to, the same one if it only starts over. Three rows that would skip a task are left out |
| `quest/social_tasks.tsv` | The emote of the social tasks whose `소셜ID` the client data leaves out |
| `quest/recovery_items.tsv` | Items the quest journal hands out again while their task is active, and how many the task needs. The client marks them (`QuestTaskItemIcon@backupItem`); the amounts are curated or, where the task differs, what the client's own task asks for. Gear that draws options is listed but never handed out again. Marked entries without a known amount, or whose task the catalog does not have, are left out |
| `quest/jump_groups.tsv` | Quests that "Skip this for now" finishes together (`QuestJumpGroup`), in the order they follow each other |
| `quest/complete_buttons.tsv` | `StrSheet_Quest` string of the conversation button that completes each task (`완료버튼Text`) |
| `coverage/abnormality_effects.tsv`, `coverage/passivity_effects.tsv` | How many abnormalities, effect rows and passivities author each effect type; weights for the `tera-codegen progress` coverage bars |
| `coverage/quest_tasks.tsv` | Authored quest tasks per task kind, with condition tasks split by condition; weights for the quest coverage bar |
| `progression/achievement_any_condition.tsv` | Achievements accomplished by any one condition (`conditionCheckMethod="OR"`) |
