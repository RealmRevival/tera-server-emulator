# Generalization and Data-Driven Refactoring Plan

## Catalog format 13

| Runtime value | Data source | Behavior |
| --- | --- | --- |
| NPC movement speed | `NpcData/Template/Stat@walkSpeed` and `@runSpeed`, with `NpcShape@baseWalkSpeed` and `@baseRunSpeed` as the GF fallback | Spawn and movement packets carry the selected speeds. Step length comes from speed and tick duration. The GF shape supplies 80/200 for the Argon Predator and 30/60 for the mole. Templates without a positive speed keep the emulator defaults. |
| NPC HP, experience, attack and defence | `NpcData/Template/Stat` | Numeric attributes accept integers, native floats and decimal text. HP rounds up, experience remains integral, and attack and defence preserve fractional values. |
| Consumable cooldown | `ItemData@coolTime` and `@coolTimeGroup` | An accepted use begins the declared duration. Positive groups share lockout within the visit. The client gets the used item ID, and items without a timer skip the cooldown packet. GF item `6552` has 10 seconds and group 66. |
| Quest item mixing | `ItemData@itemMixId` to `ItemMixData@progressTime` and `@progressSocial` | Needle and Thread resolves recipe `801` to 5,000 ms and social 37. Explicit quest task overrides retain priority. The GF contract start and execute exchange still need wire evidence. |

Area-of-interest margins, NPC spawn grace, root-motion stop distance and the remaining service limits listed below stay emulator defaults pending independent evidence. The GF shape speeds provide a movement baseline. Terrain navigation and the territory-specific area-of-interest origin still need reconstruction.

This plan replaces per-ID branches in the Rust server with rules driven by the GF DataCenter catalog and the curated tables in [`assets/game`](../assets/game/README.md). Each entry names the current special case, the data that describes the behavior for every case, and the replacement.

## Special cases and their data

| Current special case | Location | Data that generalizes it | Replacement |
| --- | --- | --- | --- |
| Warrior roll: `class == 0 && skill == 20100`, fixed 500 RE cost, `MAX_RE = 1000`, estimated RE recovery | `combat/` | Skill `Precondition/Cost@st`; GF `WorldData/{Class}@maxST`; `assets/game/combat/resources/stamina.tsv` (maximum, tick and recovery rate per class, dynamic maximum by level) | Done: `tera_assets::class_resource` gives every class with a `Stamina` entry its pool. Costs come from `Cost@st`, regenerating pools recover `recovery_normal × max` every `tick_ms`, and pools that skills generate start empty without decay yet. GF `WorldData` carries no `maxST`. |
| Skirmish Running: `skill == 9020100 && race == 3`, abnormality `90300` | `combat/`, `cache/` | Skill `TargetingList/Targeting/AreaList/Area/Effect/AbnormalityOnCommon` and `Abnormality` effect types | Apply authored self-abnormalities at their targeting time for every skill; read speed bonuses from the abnormality effect list. |
| Backward evade skill list `70100 | 60100 | 260100` and fixed evade distance | `combat/` | `Action/StageList/Stage/AnimSeq@rootMotionXYRate` and the animation root-motion distance | Use the authored root-motion vector; its sign gives the direction. Keep the distance fallback only when the animation has none. |
| Fireball projectile range 465 and radius 45 by category `5001` | `combat_skills.rs` | `Bullet` (`flyingDuration`, `shotSkill`) and the projectile skill's `Projectile/TargetingList/.../Area@maxRadius` | Derive range from speed × flight time and radius from the projectile area for every bullet skill. |
| NPC hit delay and duration clamps (`250–300`, `700–4500`) | `combat_skills.rs`, `npcs.rs` | `Targeting@time`, stage durations, `timeRate` | Use authored values; keep a fallback counter instead of clamping authored data. |
| Potion IDs `6550`, `6551`/`6552`, Needle and Thread `81252` | `consumables.rs`, `npcs.rs` | `ItemData` use effects (`item_use.json`), abnormality-based recovery | Drive all consumables from the item-use catalog. The two potion constants disagree on the mana potion ID today. |
| Critter detection by Korean template names | `world_npcs.rs` | `NpcData/Template` flags (`isObjectNpc`, `villager`, `size`, `npcType`, `speciesId`) and territory groups | Classify ambient NPCs by template flags and their territory group. |
| Achievement condition `templateId == 4012` | `world_services.rs` | The achievement condition schema (`type`, `templateId`, `value1`) | Name the condition kinds in one table and interpret every supported kind. |
| Quest `59902` and item `81251` branches | `quests.rs` | Quest task types and work-object effects | Express them as task and work-object rules. |
| Class HP/MP formula, `500 × L^2.2` experience | `database`, `progression.rs` | `assets/game/progression/class_levels.tsv`, `levels.tsv` | Done: the tables drive both. |
| Fixed critical ×2 and 25 % critical chance | `stats.rs`, `combat/` | Damage engine inputs | Done: `damage.rs` with `assets/game/combat`. |

## Hardcoded value audit (2026-12-03)

A search of `crates/server` for numeric constants, inline clamps and ID comparisons, checked against the gameplay tables and the GF `115.02` DataCenter.

Replaced with `assets/game/combat/constants.tsv` values:

| Former value | Source now |
|---|---|
| Client `NextLevelExp` from `500 × L^2.2` and a level cap of 70 | `progression/levels.tsv`; the server already used it for level-ups |
| Combat stance ends 5 s after the last action | `UserCombatStatus@timeoutOnPve` (15 s) |
| Loot reserved for 30 s, removed after 60 s, pickup range 450 | `DroppedItem` ownership 45 s, despawn 60 s, `lootingDistance` 90 |
| HP regeneration of 5 % every 2 s | `UserHpRecovery`: 0.5 % every 3 s out of combat |
| Revival to full HP | `Revival@recoveryRateHp` (30 %) |
| NPC return distance 1,400 without authored perception | `Aggro@returnDistance` (2,500) |

Open, with the data that can replace them:

| Value | Location | Source | Status |
|---|---|---|---|
| Class mana recovery and decay | `vitals.rs` | `UserData/Template/ManaPoint` projected to `combat/resources/mana.tsv` | The runtime uses the inherited one-second heartbeat. `tickCycle` gives the number of heartbeats and `effectValue` is signed. Type A recovers in and out of combat. Type B uses `decayStartTime` or `decayStartTimeMpFull` after a gain. GF timing and state-specific decay exceptions still need a desktop check. |
| NPC walk 60, run 160, step 36 and 12 | `npcs.rs` | `NpcData/Template/Stat@walkSpeed`, `@runSpeed` | `combat/npc/speeds.tsv` supplies non-default walk/run pairs with `60`/`110` as the default. |
| NPC attack fallbacks: damage `level × 18 + 25`, duration 600–10,000 ms, hit delay at least 150 ms | `npcs.rs` | Authored NPC skills | Fallback usage is already recorded. Remove the fallbacks once the catalog covers the observed NPCs. |
| Player stage duration clamp 150–10,000 ms | `combat/` | Authored stage durations | Same approach as the NPC clamps above. |
| Companion stop range 95 and speed 220 | `companions.rs` | `ServantConfig/ServantAi@distMarginFromOwner` (60), not in GF. `WorldData/FollowConfig` is not it: only the client reads it, for following another player | The rule is known (third pass, below) but needs the body radius of the companion, which a configured companion does not have. |
| NPC visibility 2,048 (4,096 for wide broadcasters) and despawn 512 later; players see everyone in the zone | `npcs/presentation.rs`, `peers.rs` | A grid of 2,048-unit cells, 3×3 around the viewer, 5×5 for wide broadcasters | Kept, see the third pass below. |
| 55 glyph points, return-to-village point | `services.rs` | No `WorldData` or `CrestData` field found. `WorldData/VillagePos` and `GlobalSysReturn` hold other return points. | Open. |

### Second pass (2026-12-04)

Replaced with GF DataCenter data:

| Previous rule | Source now |
|---|---|
| Health potion `6550` and "mana potion" `6552` restore 50 % of the pool | The item's `linkSkillId` names a common skill (template 9999). Its area `Effect` gives `HpDiff`, `MpDiff` (with the caster `bonusClass`/`bonusValue` bonus) and `AbnormalityOnCommon`. `6550`–`6552` are HP potions (2,500, 7,520 and 14,500), `6560` restores 205 MP, and the Speed Potion `8007` applies abnormality `1470`. Every catalogued consumable with an effect now works. |
| Fallback loot "mana potion" `6551` | `6560`, the Minor Replenishment Potable. The fallback loot itself is still an estimate. |
| Skirmish Running `9020100` applies `90300` after 300 ms to Castanic characters | `Targeting` areas of type `me` apply their `AbnormalityOnCommon` to the caster at the targeting time, and `abnormalityOnShot` applies at its invoke time. 7,827 player skills carry such buffs. The Aman Archer variant applies `90400`, not `90300`. |
| NPC skill duration 4.5 s and stage 4 s caps, root motion 0 | `AnimationData` clip lengths and distances (catalog format 10). |

Still open: the Needle and Thread recipe special case `(59902, 7, 81252)`, NPC walk and run speeds, MP regeneration and the glyph limit.

### Third pass: values checked against the historical server (2026-12-22)

Each value was looked up in the historical server's data and rules and, where the GF client ships it, in the GF DataCenter, which wins.

| Value | Before | Now | Source |
|---|---|---|---|
| Party invitation | 30 s, noticed only when answered | 20 s, then withdrawn on both sides | Rule of the party contract; `party_invite_sec` |
| Dice roll for a rare drop | 30 s | 60 s, plus half a second for late answers | `DroppedItem@divideSec`; `party_roll_sec` |
| Party board | 10 listings per page, 64 characters, whole search text | 16 per page, 60 characters, any word of the search, own listing first | Rules of the board |
| Private channel members | No limit | 100 | Rule of the chat channels |
| Saved teleport positions | 20 | 15 | GF `WorldData/BookmarkTeleport@maxTeleportPosCount` |
| Gathering range | 350, in space | 70 over the ground, 150 up or down | GF `WorldData/ActionKey` `Collect@interactionDist` (40) plus the 30 the historical server adds; `interact_*` |
| Work object range | 350, checked at the start and the end | 100 over the ground (`WorkObject@interactionDist` 70 plus 30), or the object's own `volumeInteractionDist`; 150 up or down; checked at the start | GF `WorldData/ActionKey` and `WorkObjectData` (catalog format 69) |
| Quest gathering time and respawn | 2 s and 15 s for all | Per node, usually 6 s and 30 s; Sticky Grass 2 s and 3 s | `quest/collections.tsv`: `neededPickTimePoint` over the skill's `gatherPoint` in seconds, at least 2 s, and the territory's `respawnTime` |
| Revival | In place, at full MP, never on its own | At the revive point of the section where the player died, with the MP it had, and on its own after 30 min; 30 % HP is cut to a whole number | `area/revive_points.tsv` (`Section@recallRevivePos` within the GF sections; a missing continent or position comes from the section or area around it); `Revival@autoRevivalTime` |
| Anger rate bands | Even thirds of the HP | Low below 30 %, medium below 60 %, high above | Rule of the anger gauge; `anger_low_hp`, `anger_high_hp` |
| Aggro decay of 9 % plus 3 each second | As now | Unchanged, now confirmed | `Aggro@aggroDecreaseRate`, `@basicAggroDecreaseAmount` |
| Default item cooldown of 10 s | Already gone | Items without `coolTime` have none | GF `ItemData` |
| Party size, private channels per player, warehouse page, mailbox | 5, 8, 72 slots, 100 parcels | Unchanged, now confirmed | Rules of the party, chat and warehouse; `Parcel@maxRecvListCnt` |

Checked without a change:

- NPC visibility. The historical grid shows an NPC from 2,048 to 4,096 units away, depending on where the cell borders lie; the emulator shows it from 2,048 and keeps it 512 longer. The real grid would send 2.1 times as many NPCs (84 instead of 39 on average around the 42,002 standard spawns, 243 instead of 113 at the 95th percentile), while the client draws characters up to 2,500 units at most. The origin of the cells follows from server map data that are not at hand.
- Player visibility. The same grid hides players outside the 3×3 block. The emulator shows everyone in the zone. Hiding them needs a spawn that carries mount, buffs, death and running actions, because a player coming back into view would lose them; until then the wider view is the smaller error.
- Companions. The historical companion starts to walk when it is farther from its owner than 1.5 times both body radii plus 60, stops at 1.5 times both radii, and jumps to the owner after 5 s without arriving. Its speed comes from its template.
- Player summons (leash 600, decoy radius 1,000). They follow and draw aggro through their AI scripts (`TargetMyOwner()`, `TargetMyOwnerTarget()`) and `SummonNpc@getAggroFromPc`. The scripts name no leash; what the server does with `getAggroFromPc` was not traced.
- Eye heights for the line of sight (90 % of the body, at most 200). The historical server tests sight on its own height map, which has no matching value. Its view also ends at 500 units of height, or at the view range where that is shorter.
- The 250 ms in which a chain skill still opens after the action's end is a deliberate allowance for latency.
- Not looked up yet: NPC spawn grace (1.5 s), patrol dwell (3 s), root-motion stop distance (40), body gap (25), catch-back retry (10) and the 500 ms between gifts of a placed projectile.
- A raid holds 30 members and a warehouse grows by pages of 72 slots up to eight; neither raids nor warehouse pages are modelled. Applications from the party board also lapse after 20 s; here they wait for an answer.
- Revival: 25 continents with monsters name no point anywhere, 23 of them only GF has; there the player revives in place, as before. In each other place where GF spawns monsters the table gives the point the historical rule gives. The other choices of the death window (dungeon retry, revival items, battlefields, guild wars) and the buff `Revival@abnormalityId` (`999996`) are not modelled. `Section@recallScrollPos` holds the return point of village scrolls and could replace the fixed village in `services.rs`.
- NPC conversations: the historical server allows 180 units over the ground (`NpcTalk@interactionDist` 150 plus 30) and 150 up or down, or the villager's own `villagerVolumeInteractionDist` and `villagerVolumeHalfHeight`. The emulator still allows 350, also for NPCs that stand in for a work object, because the catalog lacks the villager volumes.
- Gathering tools, skills and buffs shorten a pick in the historical server, and ore and plants return after a random extra time. Neither is modelled. Four quest nodes (`561`, `917`-`919`) are authored without a respawn time and use the default.
- A duel request has no time limit of its own in the historical server. The 30 s here stay, because no other rule was found.
- The longest parcel title and body (64 and 1,000 characters) are the emulator's; only the client's input box was found to limit them.

Quest marker icons, contract types and work-object states are protocol enumerations, not gameplay data, and stay as named constants.

## Packet dispatch

`crates/server/src/handlers.rs` already declares every request once, with its packet type and handler group, and the compiler checks each opcode against its packet type. `session/dispatch.rs` then tests each group with `Registry::has(code, Handler::X)` in a long chain. Several opcodes belong to more than one group, and the chain order decides which handler answers (`C_REQUEST_CONTRACT`: enchanting, merchant, party; `C_USE_ITEM`: consumable, inventory).

Target design, comparable to the former C# `[PacketHandler]` attributes:

1. **One session context.** Move the per-connection state (`account`, `visit`, `last_character_id`, writer and crypto) into a `Session` struct, so every handler takes `(&mut Session, &ServerContext, code, &[u8])`.
2. **Ordered routes.** Keep `register!` as the single declaration. Each entry names the handler function and an optional guard (`entered`, `in_lobby`, contract type). Multiple routes for one opcode run in declaration order until one returns `Handled`.
3. **One dispatch loop.** `for route in Registry::routes(code) { if route.run(&mut session, &ctx, packet).await? == Handled { break } }` replaces the `if` chain, and each module keeps its own `match` over the opcodes it owns.
4. **Generated documentation.** `tera-codegen progress` already reads `handlers.rs`; it can list the handler for every opcode in the registry.

Steps 1–3 are done: `session/dispatch.rs` owns the connection event loop and a `Session` (account, visit, last character and the encrypted `Outbound` writer), and `session/routes.rs` runs one function per handler group. A group returns `Outcome::Pass` to let the next registered group answer, which is how `C_USE_ITEM` falls from consumables to inventory and the contract requests fall from enchanting to merchant to party. Next, move each route function into the module that owns its opcodes and let step 4 list them.

## Simulation cadence and ECS

The measurements in [Simulation research](SIMULATION_RESEARCH.md) support deadline-driven scheduling inside each world space, not a global fixed tick. Player hits already run on per-connection deadlines with a p95 overshoot of about 5 ms at 32 instances. The opt-in NPC impact-deadline queue cut the NPC hit overshoot p95 from about 60 ms (350 ms fixture) and 200 ms (400 ms fixture) to 10–14 ms.

Recommendation:

1. Make the NPC impact-deadline queue the default after a dense-encounter run confirms the result.
2. Move NPC perception, chase and regeneration to the same per-space deadline queue so idle spaces do not wake.
3. Keep the current ownership (connection tasks plus a shared NPC registry). The [storage benchmark](SIMULATION_RESEARCH.md#npc-storage-layout-and-the-ecs-question) found parallel-vector (ECS-style) storage no faster than the current structs. Grouping players by space was about 3× faster at 100 spaces, and the production tick takes four to six times as long as its perception work alone.
4. Done: the tick indexes players by zone and scans once per NPC, 5–24× faster in the benchmark ([profile](SIMULATION_RESEARCH.md#profile-and-optimization)). Reconsider an ECS only after a profile shows storage as the cost. Re-evaluate after the data-driven skill and effect engines exist, because those define the component set.
