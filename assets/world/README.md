# World content tables

Normalized tables of server-side world rules: NPC combat AI, perception and aggro, monster loot, wandering, quest-driven NPC visibility, extra placements, work-object headings and effects, and quest tasks. The build script of `tera-datacenter` compiles every `*.tsv` here into the server.

The [layout registry](../../crates/datacenter/src/world_tables/layout.rs) maps the logical names below to paths under npc, events, quests, work and loot in both trees. Teleports stay at the root.

| Logical table | Contents |
| --- | --- |
| `npcCombatAi` → `_profiles` → `_profiles_attacks` (→ `_conditions`, `_nexts`), `_profiles_triggers` (→ `_conditions`), `_profiles_cuts` (→ `_conditions`), `_profiles_phases` (→ `_works`, `_triggers`, `_rage_works`, `_rage_triggers`) | Each NPC's AI profile: its flee rule; its answer to players who only run (`counterFlee`: the work, whether it rages, how many times as fast it walks, and after how long a walk, a time without a hit or an idle target); its works (skill, scripted move, walk by the target (`action.walk`: `beside` it at x, y as it faces, `apart` from it by a distance, or `upTo` that near) or zone event group, whether it first walks into the reach of its skill (`walksIntoReach`) and steps back for it (`keepsDistance`), with cooldown, distance, probability, conditions, whether it ignores a new target, the trigger whose work comes after the chain, what it says with it (`says`: numbers of the client's `monsterBehavior` texts, the chance, the pause between them, and whether `atOnce`, before it walks), and in `_nexts` the works of which one may follow, in the order of the roll; one with `checked` follows only while its own conditions hold; numbers of abnormalities in conditions are kinds, not IDs); and its short-term triggers (the HP thresholds that start a scripted phase). `newTarget` names the works for another target, near or far, and the cuts are works that take the place of others: `during` a time of the fight in milliseconds, or after a work while their conditions hold; those have IDs from 1,000,000 on. The patterns (`phases`) name works and triggers in the order they are tried; those of rage are there only where they differ, and an empty count means the same as calm. `last` plays when none of a pattern can (0: one the tables lack). A summon group (`_spawns`) names companions (`_members`) or event territories (`_territories`), each with when it leaves |
| `npcAiRelatives` | NPCs without AI data that borrow the AI of a relative, an emulator choice: the relative, what the NPC's skill IDs are higher by (`skillOffset`), and its skills that are of another kind and stay out (`unlike`) |
| `dungeonEvents` → `_tasks` | Scripted zone events by continent: started by an AI work, an NPC health threshold, flags or cleared territories; their messages, abnormalities, spawns, despawns, kills, action scripts and flags in order, with the wait after each. `chances` lists the alternatives of an event, of which a start picks one; `choice` is the alternative of a step (the first if empty). `waitCleared` holds an event until the last NPC of these territories has died |
| `fieldMissions` → `_clears`, `_events` (→ `_tasks`), `_points`, `_untouchable`, `_territories` (→ `_npcs`, `_routes`) | Guardian Legion missions: when they start, where they are and who takes part, the ordinary monsters that leave for the time, their events, the ways to earn points, those of the scene nobody can strike, and territories of their own with the ways their NPCs walk or fly. `pace` is how much of the progress of a step counts for how many players, `interaction` the client's rule by which players take what an NPC in the air has, `flight` its way there, and `bring` lets an NPC let go of another one. The events are like `dungeonEvents` but run only with their mission |
| `eventTerritories` → `_npcs` | The NPCs an event spawn or despawn step names through its territory, one row for each place: how many live there (`count`), whether the place is `random` in the fence or on one of the `spots`, the `party`, whether the party comes in `formation` to a random place, and when they come back (`respawn`: after `afterMs` give or take `spreadMs`, alone or as a whole `party`). Rows with a `chance` share one place: one of them is drawn. `eventOnly` territories stand only after a spawn step, those with `placedIn` from the start in these dungeons |
| `npcPerceptions` → `_profiles` | Aggro, alert and leash ranges |
| `npcAggro` → `_profiles` | Aggro weights (sight, hate skills, reactions) and clan sharing (spread rates, clan name and distance, receive rate) |
| `npcLoot` → `_profiles` → `_profiles_bags` | Each monster's loot bags: drop chance in basis points (fractions for rare goods, above 10,000 for more than one) and the shared item list it rolls |
| `npcLoot_profiles_classBags` | Bags for one class, mostly gear; a kill rolls those of one class of its owners |
| `lootBags` → `_items` | Distinct loot item lists (item, amount range, weight); 2,705 NPCs share about 2,060 lists |
| `npcRandomMoves` → `_profiles` | Idle wandering and social motions |
| `npcPhases` | When quest progress shows or hides an NPC |
| `npcPlacements`, `npcPatrols` | NPCs the client data does not place, and patrol routes. `at` tells where the one stands that walks a route; without it all of its kind on the map do |
| `instanceQuests` → `_stages` (→ `_stages_area_fence`, `_stages_encounterSpawns`), `_startArea_fence` | Quest task stages: areas, encounters, movies, teleports and item use |
| `workEffects` → `_outcomes` (→ `_spawns`, `_abnormalities`), `_grantItems` | Outcomes of work objects |
| `workHeadings`, `workVisuals`, `teleports`, `openingQuests` | Work-object orientation, visual NPCs, teleport destinations and the opening quest |

## Format

- One column per field. A field of a nested object is a dotted column (`npc.huntingZoneId`, `action.skill`).
- A list of objects is a child table with logical ID `<parent>_<field>`. Its `@parent` column holds the 1-based row of the parent row, and the parent records the count in `<field>[]`.
- Each cell holds the field's JSON value; an empty cell is an absent field. Lists of plain values (`socials`, patrol points) and empty lists stay as JSON cells.
- The per-NPC perception, wandering, loot and combat AI rows share profiles: `mappings.tsv` maps each NPC to a `profile` row of `profiles.tsv`.

The tables convert back to the world-content JSON document.

## Validation

```powershell
cargo run -p tera-datacenter --release -- world-tables --input data/world_content.local.json --output assets/world --check
```

The writer stages and reads back the full document before publishing changes. It skips unchanged tables, removes obsolete registered tables and rolls back failed replacements. Unknown TSV files stop writing. Keep other exports outside this directory. A `data/world_content.local.json` file, when present, replaces these tables at startup for experiments.
