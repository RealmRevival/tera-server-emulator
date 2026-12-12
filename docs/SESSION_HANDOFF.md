# Session Handoff

Retest **To Protect the Sorrow Tree** on GF. After one Agitated Ghilliedhu kill, check that red markers disappear from survivors unless another hunt needs them. The final hunt count now precedes journal replacement.

Manual Learn follows the historical sequence of result, list, inventory and crest refresh. Verify Shield Barrage I in a free slot and an upgrade in its existing slot. Previously learned skills are left alone.

To Soothe a Crying Child now awards and announces Damaged Zo-Zo and Needle and Thread at their respective contacts. Only Sticky Grass drops at harvest. The server ignores obsolete task restoration data in existing format 21 catalogs. Verify a fresh playthrough from the doll interaction.

Catalog format 21 includes documents and skill-specific speed modifiers. World corrections are now importer inputs in `assets/world_corrections`. Rebuild after regenerating `assets/world`. Run `cargo test --locked -p tera-server stepstone_runtime_catalog -- --ignored` with a local GF catalog to check the letter, Lancer modifier, pose, speech, ally targets and boss triggers.

Desktop checks pending for Sticky Grass markers and bag tint (#7, #20), turn-in popups (#18), Anya and Zo-Zo during departure (#21), Shadetree speech (#24), Emun and Valkyon allies (#25, #31), Shield Barrage speed and expiry (#26), Predator phase (#27), Emun's letter (#29), Bertell (#30) and Deplen (#32). For #33 test inventory first, then Deplen's **Use Flare Gun** fallback. Check both the next dialogue and rescue visuals.

For #28 use **XP ledger file** in launcher diagnostics or set `TERA_XP_TRACE_PATH=data/xp.tsv` before server startup. Each run replaces the file. Compare committed awards at Predator and Walgrey by character, source, zone, template or quest, level, cumulative XP and remaining XP. No multiplier has been assumed.

[Datasheet coverage](DATASHEETS.md) compares all 651 source inventories with extracted nodes and measures ten runtime projections. Use the documented --check command after regeneration. Unmapped fields and test names are review leads. Only manual checkboxes record client passes.

The NPC registry now separates targets, damage, loot, simulation and presentation. NPC visibility is per viewer and no longer cancels other players' attacks. The Deplen scene override suppresses ambient actions on the injured model (#32). Verify the pose and the #21 and #30 transitions in the client. Combat, skills, dialogue and work objects now separate dispatch from lifecycle and effects.

The [playtest register](manual/README.md) links each indexed name to the checklist and shows passes per name for quests, classes, skills and dungeons. The coverage report counts named and unresolved candidates separately from tester results. Summary refresh preserves the last source report.

Issue #28 remains open. Imported 10,220 historical base kill values. Of 12,425 GF non-villager templates with zero XP, 9,927 match zone, template, shape and level. The recorded Stepstone route originally reached 8,149 total XP after Predator and 16,041 at Walgrey. Replaying with these values predicts 11,662 and 19,554 (levels 4 and 5). Investigate missing multipliers or reward sources before treating levels 5 and 7 as verified.

Issues #20, #21 and #33. Gathering and quest turn-in send changed bag slots. Departure scripts retain the source NPCs while work markers update. An encrypted fixture verifies Flare advances task 10 once if a request arrives. Confirm client item state, departure visuals and the rescue sequence on desktop.

Issue #30. Bertell remains visible through the first objective of For Valorous Service. An embedded-world regression covers acceptance and departure. Confirm the transition in the GF client. For #33 the local trace reaches step 10 with Flare in the bag but contains no subsequent item-use request. The client-side cause is still open.

Only desktop testers mark checkboxes. Source keys stay in Markdown comments. Unresolved labels are omitted from the totals. Full generation reads the GF image and runtime catalog. Summary refresh works without local client data.

Keep this file at or under 200 lines. Older sessions live in git history (and, on the owner's machine, in the gitignored `docs/SESSION_HISTORY.local.md`). Commit handoff and doc updates together with the feature, fix or refactor they describe, never on their own.

## Reference handler parity (2026-12-12)

- Handlers are compared with the historical server's replies (its `Handler_C_*` functions and the packets they write). Gaps found in existing systems: `S_COMPLETE_QUEST`, `S_REPLY_RET_VILLAGE_INFO`, `S_CONNECT_SKILL_ARROW`, `S_USER_MOVETYPE`, `S_LOCKON_YOU`; unhandled requests in existing systems: `C_TRY_NPC_INTERACTION`, `C_PARTY_MARKER`, `C_SHOW_QUEST_INFO_DIALOG`, `C_SIMPLE_TIP_DONT_REPEAT`.
- `C_PARTY_MARKER` from the leader reaches every member as `S_PARTY_MARKER` (`{u16 colour, u64 target}` entries from the historical parser; desktop check pending). Not gaps for current systems: `S_USER_MOVETYPE` is only sent while moving under fear, `C_TRY_NPC_INTERACTION` drives flying-interaction quest tasks.
- Tutorial tips: `C_SIMPLE_TIP_DONT_REPEAT` stores the tip per character (`character_hidden_tips`) and `S_SIMPLE_TIP_REPEAT_CHECK.Hide` answers it, like the historical `CheckTutorialSimpleTip`. Not modelled: the datasheet limit on how often a tip shows.
- Locking onto a player (supportive lock-on skills) now sends that player `S_LOCKON_YOU {source, skill}`, like the historical `CheckLockOnTarget`.
- Conversations: `C_DIALOG_EVENT` (`DialogId`, `Type` 0/1 open, 2 close, `Value`) now reaches the NPC like the historical `Npc::OnDialogEvent`: nearby players get `S_DIALOG_EVENT` (the client turns the NPC to the talker), the NPC stops patrolling while it has partners, and `S_SOCIAL_CANCEL` ends the pose when the last one leaves (silent partners expire after 2 min, an emulator safeguard). Desktop check: Niyum and patrolling villagers.
- `C_COMPLETE_QUEST` is a query, as on the historical server: `S_COMPLETE_QUEST` answers whether the quest is completed. It no longer turns a quest in; turn-ins go through the conversation.

## Quest engine (2026-12-12)

- `quests::engine` replaces seven hand-written transitions (kills, condition items, skill learn, gathering, quest item use, talks/deliveries/branches, movies, auto-teleports, work objects, territory). Like the historical server's per-task event messages, a source only reports its credits. The rules are now the same everywhere: a backward or missing `next_id` ends the tasks, the step reward is paid by every source, `auto_complete` applies everywhere.
- Journal updates follow the historical server: the full replacement (`S_CLEAR_QUEST_INFO`) only on world entry; in play a changed task or an accepted quest resends only that quest (`S_QUEST_INFO`), a counter change sends only `S_UPDATE_QUEST`, a quest that completes on its own gets `S_DELETE_QUEST` (and the mission list). The replacement made the client announce every quest as newly accepted, with its sound. Item-use and work-object grants show the loot popup and `S_INVEN_CHANGEDSLOT`; the bag follows the journal.
- Sticky Grass is no longer special-cased. `quest/task_items.tsv` (generated by `tera-codegen datasheets`) restores task completion items for 184 quests, and a use-item task of a crafting tool (`ItemData@itemMixId`) spends the recipe and yields its result, which enables 9 more quests (50533-50541). Rebuild `data/game_data` (previous catalog in `data/game_data.before-task-items`).
- Historical detail not mirrored: a use-item task is credited at task start when its item is already equipped. None of the 10 GF use-item task items is equipment.
- #33 root cause: the server never sent `S_ENABLE_DISABLE_SELLABLE_ITEM_LIST`, so the client kept the territory-only Flare Gun disabled (GF strips the enable lists from its area data). `item_sections.rs` now sends each section's lists on entry/exit; the Deplen button is gone. Desktop check: use the Flare Gun from the bag in the World Tree Shrine. Task kinds are the `TaskKind` enum, shared by the extractor and the cache; catalog numbers are unchanged.

## Quest reward popups and fighting allies (2026-12-11, issues #18, #25, #31)

- #18 sends a separate native reward message for each positive money and XP payment. Check once per confirmed step and turn-in, alongside the item popup. The earlier deletion-only approach failed on desktop.
- #25/#31: guards and quest companions (villagers placed `isAggressiveMonster`: Emun `828:102` and other placed Shadetree fighters, the Valkyon soldiers `599:165`) now fight. GF authors their skills with `totalAtk="0"` and hit areas, so `NpcAttackSkill::hits` counts those as playable; perception rows are imported for aggressive villagers and `PcTargetByAggro()` is an always-true selector. `npcs/fights.rs`: an ally picks the nearest hostile NPC inside its view radius (`npc_target`), the struck monster fights back unless a player holds it, NPC impacts on NPCs are queued (`PendingNpcHit`) and applied after the NPC pass with the common damage formula. Allies never drop below 1 HP (emulator choice); a monster an ally kills credits the last player who hit it.
- NPC states (2026-12-12) follow the historical FSM: `set_state` sends `S_NPC_STATUS` only on a change, allies and the monsters they hit enter Combat, a fight without target leaves through Return/Peace, returning NPCs are out of reach of new NPC fights, and allies only take targets inside their leash (the chase/return loop).
- Desktop retest wanted: Emun and the Shadetree party engage the Argon sentries and raiders; the soldiers near the Argon Soldiers fight those that walk within 200 units.

## Scripted encounter phases (2026-12-11, issue #27)

- The AI import now keeps every work the tension list, a `ShorttermTarget` trigger or a `nextAttackId` link reaches: skills, scripted moves (`ActiveMove` types 0 and 1) and `dungeonEventGroup` works. `NpcCombatAi::triggers` hold the HP thresholds; `compatible` skips works whose skill GF lacks and relinks around them. Triggers fire whenever the NPC is free (they bypass the 2.2 s attack pause); linked works ignore range, cooldown and conditions.
- `dungeonEvents` / `eventTerritories` (5,529 events from all `DungeonData_*.xml`) start from an AI work (`group`), an NPC HP threshold (`npcHp`, 0 = death) or a `flag`. `npcs/events.rs` runs them per world space: message (`S_DUNGEON_EVENT_MESSAGE`, or an NPC balloon), NPC and player abnormalities, territory spawn/despawn, `killNpc` (credit through `WorkEvent::NpcKilled`), action scripts and flags. Quest-progress, timer and territory triggers and the other task types are not modelled; the import report counts them.
- NPCs holding an effect 245 (`Immunity`, renamed from `SkillRedirect`) or 221 abnormality take no damage. Catalog format 20 keeps motion-only NPC skills (`totalAtk="0"`, `NpcAttackSkill::motion_only`) so AI works can play roars and back jumps; general attack selection skips them.
- Argon Predator (`828:5000`): below 80% HP it shows `@dungeon:9828008`, gets `99000085` (15 s), walks to two points, summons the argon spike `828:6000` (territory `82800109`), back-jumps and plays scripted attack 3113; the spike's death kills it 3 s later. The reference screenshot at 19.7% fits a fast burst past the 80% check.
- Desktop retest wanted: the warning renders center screen (type 42), the boss shows the buff and takes no damage, the spike spawns, and the quest credits the kill when the spike dies. `data/game_data` is format 21 (previous catalog in `data/game_data.before-format21`).

## Hotbar on skill unlock and rank-up (2026-12-11, issues #23 and #22)

- The GF client places skills on the hotbar only on a successful `S_SKILL_LEARN_RESULT` (static client analysis; see `docs/PROTOCOL.md`). `Visit::apply_progression_from` now sends one per newly granted active rank on level-up (`OldSkill` = previous rank), manual learns carry `PrevSkillId`, and every level-up path resends `S_SKILL_LIST`.
- Desktop retest wanted: a free hotbar slot gets the new skill at level-up; learning rank II swaps the rank I slot in place.

## Quest talks count on confirmation (2026-12-11, issue #19)

- Opening a quest conversation (type 3) no longer credits its talk objective; the closing button (`Choice::Confirm`) does, then turns in a quest whose last talk this was, opens the next conversation at the same NPC, or closes. Closing the window leaves the objective pending. Manual branches were already deferred; auto branches now roll on confirmation.
- Desktop retest wanted: Niyum in 59902 should keep "talk" until **F**, then show the Thorn Bush step.

## CI and launcher icon (2026-12-11)

- Windows reports a client that closes while the server is writing as `ConnectionAborted` (10053); the server and the test harness now treat it like `ConnectionReset`/EOF as a normal disconnect.
- The combat end-to-end test respawns its mob after 1500 ms (was 350 ms) so the respawn cannot overtake the cooldown rejection on slow runners.
- CI caches Cargo builds (`Swatinem/rust-cache`, saved from `main` only), cancels superseded runs only on PRs so every `main` push is verified, and uses the Node 24 action majors.
- `assets/ui/tera.ico` is now the client's own icon (6 images, 16-64 px) rebuilt from the GF `TERA.exe` icon group, as DarkBlood ships its game icon; the launcher and installer embed it unchanged.

## Server banner (2026-12-11)

- The first world entry of a connection sends a `System` chat line naming the project and its GitHub link, right after `S_USER_BLOCK_LIST` (`session.greeted`); the test login helper expects that `S_CHAT`.
- `NOTICE.md` adds AGPL section 7(b) terms: every version must keep showing users that attribution; the release ZIP ships it next to `LICENSE`.

## Blocking (2026-12-11)

- `PlayerSkill::defence` (`SkillDefence { all_direction, stamina_drain }`) comes from GF `Property@defence`, `Defence@allDirection` and the repeating `Targeting` `Cost@st`: 217 rows (Lancer, Berserker, Warrior blocks and the Brawler redirects), 66 with a drain. `play_skill` sets `online::Player::block.stance`; every skill end clears it. `resolve_attack_hit` blocks covered NPC hits (front half, an emulator assumption), records `block.succeeded_at` and broadcasts `S_DEFEND_SUCCESS`.
- Catalog format 19 adds `PlayerSkill::stamina_recovery_delay_ms` (from `combat/stamina_recovery_delays.tsv`, generated by `tera-codegen datasheets`), `PlayerSkill::only_after_defence`, `NpcAttackSkill::ignore_defence` and `SkillArea::ignore_defence`. `CombatState::spend_stamina` sets `stamina_recovers_at`; the recovery tick waits for it. `ActiveSkill::stamina_drain` charges in `combat::tick` and ends the block (type 0) when the pool is short. A held block runs up to `HELD_BLOCK_LIMIT_MS` (1 h cap); other held skills keep `HELD_SKILL_LIMIT_MS` (8 s). `Block::follow_up` allows `onlyAfter` skills within 2 s of a block and is spent only when the cast starts.
- `data/game_data` is format 19 (old catalog in `data/game_data.before-format19`). Not modelled: PvP blocks (no PvP damage yet) and the forced attack after repeated blocks (two TW AI entries, absent from GF). Next: check a Lancer block, its RE bar and Riposte on the desktop, then `S_WEAK_POINT` runemarks.

## Party buffs, shields and changed slots (2026-12-11)

- `Directory::update_buffs` runs from `Visit::apply_abnormality` and on expiry. Shield pools live in `online::Player::shields` (filled on begin, cleared on expiry) and `Player::absorb` drains them in the NPC hit path. Catalog format 17 adds `Shield`; type 162 is `DamageDealtMultiplier`, 227 is `Shield`.
- `inventory::changed_slots` diffs two bag snapshots; only loot pickups use it so far. Next: use it for quest rewards and gathering.

## Native system messages (2026-12-11)

- `tera_protocol::sysmsg::format("SMT_…", &[(param, value)])` and `social::system_message` build `S_SYSTEM_MESSAGE`. Prefer them over `system_chat` whenever `StrSheet_SystemMessage` has a matching `SMT_*` text. The ID table came from the unpacked GF client (local notes record how); regenerate it only from that client.
- Passive cooldown resets send `S_CREST_MESSAGE` type 6 after the zero-length `S_START_COOLTIME_SKILL`. Next: desktop check that the banner and the native messages render.

## Gameplay coverage bars (2026-12-11)

- `tera-codegen progress` adds a **Gameplay systems** table to the README and combat registry: abnormality effects, passivity effects and quest tasks, each weighted by how often the TW `100.02` datasheets author it (`assets/game/progress/*.tsv`, written by `tera-codegen datasheets`). Supported quest task kinds are listed in `SUPPORTED_QUEST_TASKS` in the codegen; update it with the catalog's task mapping.

## Monster loot and periodic abnormalities (2026-12-11)

- Loot comes from `assets/world/npcLoot*` and the shared `lootBags*` lists (`import-world-content` deduplicates identical item lists). The local TW `100.02` datasheets regenerate the tables exactly.
- Motes and other `IMMEDIATE` items apply their linked skill on pickup (`ItemCatalog::pickup_effect`). Catalog format 16 adds abnormality `Ticks`; `Visit::expire_abnormalities` runs due ticks before expiry. Type 52 is MP.
- Level-up already restores full HP and MP (progression rebuilds vitals at the new level and the server sends a stat update). No evidence was found for a cooldown reset on level-up.
- Next: desktop check of a mote pickup and an MP-over-time tick; NPC abnormality ticks and stamina (type 53) remain open.

## Current setup

- Rust workspace only (Rust 1.100+, edition 2024, AGPL-3.0). Build with `cargo build --workspace --locked`, verify with `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- Target client: GF EU `115.02` x64 `TERA.exe`, SHA-256 `9fe1a5d6e53a89cca11cb9ea8eb2378e89984edd202cd4ea7e5be0fa71534b95`, set through `--client` / `TERA_CLIENT_EXE` and `TERA_DATACENTER_PATH`.
- `tera-server` listens on `127.0.0.1:7801` with the status port `7802`; `tera-portal` serves the HTTP portal. Gameplay tables are compiled in from `assets/game` and `assets/world`; `assets/world_corrections` holds hand-checked overrides.
- Machine-specific paths, binary anchors and local findings live in the gitignored `docs/LOCAL_NOTES.md` and `*.local.md` files.

## User preferences

- Never launch `TERA.exe` or `tera-launcher` from an agent session; the user starts the launcher from their desktop. Agents may start headless `tera-server` / `tera-portal`.
- No docs-only commits; handoff and session docs stay at or under 200 lines (same rule in the DarkBlood repo).
- Documentation in English. No binary addresses or decompiled names in tracked files.
- Owner `saitatter` pushes verified commits directly to `main`.

## Party quest sharing (2026-12-08)

- Quest journal sharing delivers an offer ID in system chat to other members of the same party and world space. Respond with `!questaccept <id>` or `!questdecline <id>` within 30 seconds. Acceptance uses the normal quest start transaction and starts at the first task.
- A three-client encrypted regression checks the chat prompt, SQLite quest and item effects, and rejected replies from a non-member or with a stale offer ID.
- The checked-in opcode map names the native prompt and cancel packets. Their GF `115.02` payloads remain unverified. A static search of the packed executable's defined strings found no matching quest share names. Desktop confirmation of the chat flow and issues #7, #8 and #13 remains open.

## Launcher catalog startup (2026-12-07)

- The launcher's Runtime catalog setting now controls whether it prepares game data on startup. A custom directory is passed to the server for normal catalog validation. The default directory retains automatic generation and format upgrades.
- Automatic generation takes an exclusive lock in `data/` and checks readiness again after acquiring it. If replacing the active catalog fails, the launcher attempts to restore it and surfaces the setup error before server startup.
- Launcher tests cover catalog path selection, successful replacement, and rollback. The PR author reported that concurrent requests against a stub DataCenter command generated one catalog. Windows desktop verification is pending.
- Integration of PR #15 passed workspace build, tests, Clippy, formatting, and the generated protocol progress check on Windows with Rust 1.100.1.

## Issue triage and reference parity fixes (2026-12-06)

- **#7 (Sticky Grass markers)**: The earlier change added an incremental journal update after gathering. The GF retest confirmed that the tracker advanced while markers remained on already visible plants.
- **#8 (Needle and Thread progress bar)**: Removed the `TERA_NATIVE_ITEM_MIX_TEST` env gate in `consumables.rs` so `C_USE_ITEM` on mix items opens the native merge contract (type 33, `S_REQUEST_CONTRACT` + `S_SOCIAL`), and `C_MERGE_ITEM_EXECUTE` now completes the merge immediately when received instead of stalling at 100% until `ready_at`.
- **#9 (Shadetree Entrance ground arrows)**: `world_content_import` now skips peace-state `RandomMove` profiles for `isObjectNpc="true"` templates. Regenerating `assets/world` removed 330 object NPCs (including guide arrows `827:243`, `827:244`, `827:245`) from `npcRandomMoves.tsv` so they stay stationary along the trail.
- **#10 (Skill auto-grant and cost)**: Catalog format 15 extracts `AutoLearn` (`DefaultSkillSet` and `learnType="level"`), `Cost` and `PrevSkillId` from `SkillGetConList`. Level-up no longer auto-grants `learnType="npc"` skills; `C_SKILL_LEARN_LIST` reports authored prices and availability; `C_SKILL_LEARN_REQUEST` validates level/prerequisites, deducts cost atomically in SQLite, and rejects unaffordable unlocks.
- **#11 (Duplicate equip sound)**: Checked against the historical server: it sends the same `S_ITEMLIST` + `S_USER_EXTERNAL_CHANGE` + `S_EQUIP_ITEM` set on equip; desktop confirmation remains open.
- **#12 (Grayed-out unequipped items)**: `S_ITEMLIST` now sets `BoundToPlayer` to the character's DB ID when `SoulboundStatus != 0` (previously left at `0`, causing the client to dim unequipped soulbound items as bound to another character).
- **#13 (Tiaran Sapling yellow arrow)**: Restored floating marker NPC `827:241` (`shapeId 730250`, `59905` task 2, `z = -3267.25` with `offsetZ = 50`) in `assets/world_corrections` and `assets/world` without re-adding a `workVisuals` alias.
- **#14 (Bertell missing in 59909)**: `sync_quest_world` in `session/routes.rs` now checks `if active.entered()` after `work_objects::sync`. Previously, a same-zone quest teleport (`59909` task 4) spawned destination NPCs (`599:161` Bertell) before `C_LOAD_TOPO_FIN`, causing the client to discard them during loading and the server to skip them on arrival.
- **XP bar not updating on quest/monster XP**: `S_PLAYER_CHANGE_EXP` previously sent `LevelExp: 0` and per-level `TotalExp`, causing the client XP bar (which reads `LevelExp / NextLevelExp`) to stay at 0%. `S_PLAYER_CHANGE_EXP` and `S_LOGIN` now send `LevelExp` (current level progress), cumulative `TotalExp` (`tera_assets::cumulative_exp`), and `NextLevelExp`, and monster kills pass `MonsterGameId` for the floating XP popup.
- **Territory quest stuck when already inside (`59912` task 4)**: `quests::credit_objectives` now runs `territory::apply(..., None)` after advancing a quest (and `loot.rs` syncs phased NPCs whenever a kill quest changes), and `territory::apply` now credits single-entry (`progress == 0 && target_count <= 1`) active territory tasks whenever the player is inside the area (including after crossing via a skill or advancing the prior task inside the polygon), while preserving boundary-crossing checks for multi-count tasks and quest starts.
- **Slow NPC patrol / movement speeds (Niyum `599:118` and all NPCs)**: The GF client DataCenter strips `Stat@walkSpeed` and `Stat@runSpeed` from `NpcData`; `world_npcs.rs` previously fell back to `NpcShape` `baseWalkSpeed`/`baseRunSpeed`, which are client animation reference speeds (`10`/`25` for Niyum instead of `60`/`110`, making patrolling 6× slower). Added `assets/game/combat/npc_speeds.tsv` (via `tera-codegen datasheets`, default `60`/`110`, 13,099 overrides), resolved it in `tera_assets::npc_speeds` and `crates/datacenter`, and removed the hardcoded 5-second pause between patrol waypoints in `crates/server/src/npcs/movement.rs` so patrols with `socialDuration="0"` move continuously like the historical server.
- **Level-up XP reset, dead-NPC attack telegraph, and Sticky Grass markers**: `world/stats.rs` now sends `S_USER_LEVELUP` + `S_PLAYER_STAT_UPDATE` **before** `S_PLAYER_CHANGE_EXP` (matching the historical server) so the client does not reset overflow XP to 0 on level-up. Killing an attacking NPC in `npcs.rs` / `combat/hits.rs` now broadcasts `S_ACTION_END` (`Type: 23`, matching historical death cancel) before `S_DESPAWN_NPC` so the dead mob's animation and ground telegraph stop immediately. `journal::update_quests` now sends `S_UPDATE_QUEST` alone (without prepending `S_QUEST_INFO`, which masked the step transition in the client).
- **Arcane Pulse (and all flying `userslug` projectiles)**: Added `assets/game/combat/user_projectiles.tsv` (564 rows via `tera-codegen datasheets`) carrying `ProjectileSkill` speed, range, radius, launch delay, detach offset and piercing flag. `combat/skills.rs` now emits `S_START_USER_PROJECTILE` (raw slug skill ID, e.g. `40120..40123`) and `S_END_USER_PROJECTILE`, uses the slug skill's authored `TotalAtk` across charge tiers, and raycasts piercing/non-piercing targets along the projectile path (`525` units for Arcane Pulse instead of the parent skill's `800`-unit 360° fallback).
- **Starting racial and class passives not auto-unlocked**: The GF `115.02` client DataCenter strips `DefaultSkillSet.passiveSkillIdList`, leaving all starting racial passives (`class -1`, `19100..19602`) and starting class passives (`10000`–`10002`, `14070`, `90001..94013`) marked `AutoLearn: false` (and omitting base movement-speed passives from `SkillGetConList` for Lancer, Reaper, Brawler, Ninja and Valkyrie). `cache/skills.rs` and `runtime_extraction.rs` now auto-grant free starting passives (`!is_active && cost == 0 && prev_skill_id == 0 && required_level <= starting_level`) plus those five classes' base speed passives, restoring passive skills in `S_SKILL_LIST`, run-speed bonuses in `S_PLAYER_STAT_UPDATE`, and excluding them from `C_SKILL_LEARN_LIST`.
- **Valkyrie Slash (and redirect/abnormality combo chains) stuck on hit 1**: `combat/skills.rs::connected_cast` previously returned immediately on pure `ChangeSkill`/redirect buttons (such as Valkyrie Slash `10199 -> 10100`/`15100`, 249 redirect-to-connect skills across classes) without evaluating the redirected skill's `IsConnect` rules, and never ended consumed chain-marker abnormalities (`10155006..10155008`, Ninja `10154000..10154005`, Reaper `10151020..10151023`), which prevented advancing past hit 2 or wrapping cleanly after the final hit. `connected_cast` now unwraps pure redirect wrappers before evaluating `Connections` and `play_skill` ends the consumed chain-marker abnormality before applying the next step's `ConnectionEffect`.
- **Zozo doll departure script & marker hide (`81813` / `5990001`)**: `work_objects.rs` previously sent `S_START_ACTION_SCRIPT` (`5990001`, `playingTime=5000` with fade-out and red system text at `1000 ms`) and `S_LOAD_TOPO` in the same burst. It now syncs/despawns the work object marker immediately when starting the departure script and delays `teleport_to` via `PendingWorkTeleport` for the script's authored duration (`5000 ms` for `5990001`, `4200 ms` for `40000`, `3000 ms` for `5990009`/`9507006`).
- **Air reactions (knockup / aerial suspension, e.g. Valkyrie Leaping Slash `60100`)**: Added `assets/game/combat/skill_air_reactions.tsv` and `assets/game/combat/npc_air_reactions.tsv` (via `tera-codegen datasheets`) and `S_AIR_REACTION_END` in `schemas/combat.prot`. `combat/hits.rs` and `npcs.rs` now track per-targeting `Targeting` indices, retain zero-power air-reaction targetings (such as Leaping Slash's aerial slam-down), populate `S_EACH_SKILL_RESULT`'s `ReactionEnable`/`ReactionAir`/`ReactionAirChain`/`ReactionSkillId` for normal/minion NPCs, pause airborne NPC AI, and broadcast `S_AIR_REACTION_END` when the air reaction finishes.
- **Desktop feedback pass (2026-12-07)**: Fixed per-class base `RunSpeed`/`WalkSpeed`/`AttackSpeed` in `world/stats.rs` (`UserData` base 95–130 + starting speed passive = 170 instead of 150 + 60 = 210); restored a 3 s waypoint dwell with `NPC_MOVE_STOP` in `npcs/movement.rs::patrol`; added `S_SYSTEM_MESSAGE_LOOT_ITEM` (`@379`) popups for loot pickups, gathering and quest rewards; implemented passive crit-rate multipliers (`type 155, method 3`, e.g. Valkyrie `94009` 5× crit on Slash 4th hit) and passive skill cooldown resets (`type 76`, e.g. Valkyrie `94002` resetting Leaping Slash category `13006`); fixed `S_UPDATE_QUEST`'s second `int32` field (`DbId`, not `Step`) and restored incremental `S_QUEST_INFO` (without `S_CLEAR_QUEST_INFO`) + `S_UPDATE_QUEST` in `journal::update_quests` so quest gathering advances the tracker and clears Sticky Grass markers.
- **Ambient balloons, typed effects registry and launcher icon (2026-12-07)**: Imported `PeaceState` `popupMsg`/`msgProb`/`msgInterval` into `assets/world/npcBalloons*.tsv` and broadcast periodic `S_QUEST_BALLOON` (`@npc:<id>`) in `npcs/movement.rs`; added `tera_assets::effects` (`AbnormalityEffectType` and `PassivityEffectType`) replacing raw effect IDs plus `docs/COMBAT_REGISTRY.md` (effect progress + 13-class skill checklist) via `tera-codegen progress`; added `assets/ui/tera.ico` embedded via `crates/launcher/build.rs` (`winresource`) and `packaging/installer.iss`.
- Rebuilt local format-15 catalog (28/28 checksums verified); all workspace tests and Clippy passed.

## Combat and quest parity pass (2026-12-06)

- GF omits the damage-immunity window from player skill actions. The catalog matches historical skill windows and exception categories by template, skill and primary category. Warrior Evasive Roll authors a 0–1,000 ms hit window and a distinct 0–850 ms movement window. Incoming NPC hits now check the former at their impact time.
- Historical second-hit targetings reuse the ID of their primary targeting. The catalog attaches their self effects to the primary impact time. Effect 248 triggers a linked effect at the authored threshold, then adjusts the retained count by method. Effect 235 supplies the generic attack-speed modifier. Warrior Combo Attack links 14 stacks to a 10 s, +20% speed bonus and retains 13 stacks when it triggers. The linked bonus does not refresh while active. Misses and unrelated skills do not advance it. Authored application chances and intermediate icon presentation still need parity work.
- Combative Strike rank I authors a 74 HP cost in both sources. The runtime projects and spends authored cast HP costs alongside MP and stamina. Both sources give the Argon Predator the same three rest-pose hit cylinders. Melee uses projected bodies, while NPC telegraphs use authored radial bounds, origin and sector rotation. Desktop tests still need to cover the telegraph edge and terrain height.
- Source placements keep nearby guide arrows and their signed turn-unit headings. The historical spawn writer carries a 16-bit heading immediately after XYZ. The client's visual orientation still needs a desktop check. The 16 historical placements for Argon Soldier `599:5022` are neutral, so their aggro behavior stays as authored.
- For Valorous Service (`59912`): territory crossings now drive the next task's work and movie sync immediately. The historical quest plays movie 3003, grants item 81258 on acceptance and removes it at the final talk. Active item-use tasks restore that configured starting item if missing, including characters already at task 10. Catalog format 14 requires regeneration.
- All 126 workspace tests and Clippy passed. The rebuilt local format 14 catalog verified all 28 checksums, and a disposable headless server started with it and answered the status endpoint. The previous catalog was retained as a local backup.

## Releases, self-update and repository rules (2026-12-05, notes 2026-12-11)

- `0.2.0-alpha` (DarkBlood-style tag `v0.2.0-alpha`) is published as a full release marked Latest, not a pre-release. `packaging/release-notes.ps1` writes the notes in the DarkBlood layout: quick start, the `CHANGELOG.md` section, the commits since the previous tag grouped by type with `@login` (via `gh api`), checksums and the compare link; it runs locally on Windows PowerShell. `packaging/package.ps1 [-Installer]` builds the portable zip, the Inno Setup installer (`OutputDir` now a define), `SHA256SUMS.txt` and `notes.md` from `target/release`, identically in CI and locally (Inno Setup 6 per user under `%LOCALAPPDATA%\Programs`, pass `-Iscc`). `tera-codegen progress` now ignores only inline `#[cfg(test)] mod x { }` blocks, so a `mod tests;` declaration no longer hides a file (it had dropped `S_NPC_STATUS`).
- TERA stays alpha until the playable milestone. `CHANGELOG.md` holds one section per release. A `v*` tag runs `.github/workflows/release.yml`: tests, release build of `tera-server`, `tera-launcher`, `tera-datacenter`, staging (`TeraEmulator/` with LICENSE, README, CHANGELOG), the portable zip, the Inno Setup installer (`packaging/installer.iss`, per user in `%LOCALAPPDATA%\Programs\TERA Emulator`, no admin), `SHA256SUMS.txt` and the GitHub release. A manual run only uploads the files as an artifact.
- Game data is never shipped. `tera-datacenter build-catalog --input <DataCenter> --output <dir>` does an image-only extraction (no 9 GB element dump) into a staging folder, builds the catalog and removes the staging folder: 17 s, byte-identical to the local catalog. `check-catalog --catalog <dir>` fails unless the format is current. The launcher runs both before starting the server (catalog into `data/game_data.new`, swapped in, old kept as `game_data.previous`).
- Launcher: outside a source checkout the root is the executable's folder; release builds use the Windows GUI subsystem; the dead `TERA_DATACENTER_PATH` hand-off is gone. At start it removes `*.old` leftovers and asks GitHub for a newer release (pre-releases included); the footer then shows an update button that downloads the matching package (installer when `unins000.exe` is present, else portable), checks SHA-256, then runs the installer silently or unpacks over the install folder (never `data/`) and restarts. The News tab still reads Git history only in a checkout.
- `emu-launcher` 0.3.0 adds the `update` module (unit tests for release choice, digests, portable apply and cleanup), crates.io metadata (`cargo publish --workspace --dry-run` passes) and a publish workflow that needs the `CARGO_REGISTRY_TOKEN` secret; it creates the GitHub release from the kit's `CHANGELOG.md`. Kit releases 0.1.0–0.3.0 are published as normal releases with notes.
- Repository rules on both repos: ruleset `main` (pull request with code-owner approval, required CI checks, no force push or deletion) and `release tags` (`v*` creation, update, deletion), both bypassed by repository admins, so the owner pushes directly (confirmed: GitHub reports the bypass). CODEOWNERS, issue forms, a PR template, `SECURITY.md` and branch rules in `CONTRIBUTING.md`; merged branches are deleted automatically.
- A manual run of the release workflow produced both packages and matching checksums (13 MB zip, 10 MB installer). Unpacked into an empty folder, the bundled `tera-datacenter build-catalog` failed because `data/` did not exist yet; it now creates the output's parent. The packaged server then started from that folder on spare ports, loaded the tables and corrections and created its database.
- README rewritten for visitors (install, status, build, docs), with the coverage tables and the workspace layout collapsed; the tool commands, every environment variable and the gameplay rules example moved to `ARCHITECTURE.md`. The repository About and topics describe the Rust project.
- `emu-launcher` 0.3.0 is on crates.io (published by the owner; later tags publish through crates.io Trusted Publishing). `tera-launcher` now depends on `emu-launcher-core`/`emu-launcher-ui` `0.3` instead of the Git tag.
- Not verified yet: the installer and the update flow on a desktop.

## Review fixes: loot, achievement rewards, zone saves, peer despawns (2026-12-05)

- A loot pickup into a full bag removed the drop from the registry and lost it. A failed grant now puts the drop back and tells the player the bag is full; the combat test fills the bag, fails, frees it and loots the same drop.
- Achievements were stored as done before their rewards, each reward in its own transaction, so a full bag lost items. Completion, money and items now commit together; what does not fit goes out as an `Achievements` parcel (database test).
- Location saves never wrote the zone: Teleport to Village, quest teleports into another zone and the logout save paired the old zone with new coordinates. `save_location` and `save_world_state` now always store the zone (the GM teleport uses the same call); the services test starts in zone 13 and checks zone 5 after the village teleport.
- Peer replication dropped a `S_DESPAWN_USER`/companion despawn when the viewer's mailbox was full while forgetting the avatar, leaving a ghost. Such despawns are queued per viewer and retried before the next spawn and on the viewer's reconcile (unit test).
- `tera-portal` accepts `TERA_PORT` like the server (`TERA_GAME_PORT` still wins). `AGENTS.md` known gaps and the architecture's catalog format note were stale and were updated.
- Not done: party achievements still come from roster packets (only a dropped roster loses them); SQLite contention needs measuring before any pool; typed test fixtures and the `npcs.rs`/`dialog` splits are refactors left for later. The server ignores `TERA_DATACENTER_PATH` (the launcher sets it); it loads only the prebuilt catalog, which matters for releases.

## NPC menu type, quest offers, starter items and adventure coins (2026-12-05)

- Desktop report: Glennock's menu showed only Cancel. The GF `S_DIALOG` handler opens the NPC menu window (the only one listing quest entries) for dialog type 1 alone; type 0 opened the conversation window, which ignores quest buttons. The menu now uses type 1 (confirmed on the desktop).
- Quest offers (type 2) carry one `Accept` bar with the interaction key (button type 5), without Goodbye or the quest title, as in GF footage; closing the window declines.
- After a turn-in the NPC menu reopens in the same conversation when the NPC still has quests or services (no new contact needed, as in GF footage where 59902 follows 59901); the player picks the next quest from the list instead of landing in its offer. The quest dialog test covers the reopened menu and picking the follow-up.
- Starter items follow the historical creation data: 20 minor HP (6550) and 20 minor MP (6560) potions; Reapers get 6551/6561 ×20, 362 ×10, 391 ×3 and 200999 ×5. Before: 10 × 6550 and 10 × 6552. Existing characters keep their bags; only new characters get the new set.
- Adventure coins: maximum 1,400 (GF footage at level 1) instead of 1,000. The historical servers have no adventure coin system (their "fatigability" is the production points, `FatigueConfig` max 4,000), so the regeneration rate is unknown; nothing spends coins yet, so they stay full.
