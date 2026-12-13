# Session Handoff

For v0.2.0-alpha, check upgrades with the default catalog and a custom format 32 catalog. The release notes read the required format from the catalog source.

Personal warehouse changes have encrypted headless coverage. Verify the GF storage panel, money transfers, partial stacks, slot moves and sort. Check the unknown page fields and withdrawal layout before extending beyond one page.

Map loads now discard old interactions before acknowledgement. Retest village travel within shop range, travel while gathering and immediate reentry during an NPC conversation. Check that the shop reopens empty and the NPC resumes its patrol.

Session phases distinguish initial selection, active presence and travel. Headless checks cover failed starter setup, disconnect during a departure script and disconnect before destination acknowledgement. On desktop check a two-player party during ordinary travel and interrupted travel. Confirm the saved destination and live HP and MP after reconnect.

Delayed launches now own their effects until release. Verify interrupted casts and travel during flight with two clients. Check that the old space sees the end before despawn and that no old impacts reach the destination.

Inventory changes now require a transaction or savepoint. Test discarding a partial stack and retrieving a stored starting item on desktop. Stored copies count toward recovery and must be retrieved for use.

Rebuild the runtime catalog for format 33. Run `cargo test --locked -p tera-datacenter gf_branch_routes -- --ignored --nocapture` with local GF data. World stages restored routes in 11 missions. Verify choices and endings in 801, 3901 and 4001 on desktop. Event credits now commit together, with a savepoint per quest. Recovery checks the active step and reports changed slots. #28 and #33 still need fresh desktop evidence.

The opcode registry distinguishes ignored requests, empty responses, partial handlers and routes. Use `// coverage: empty` or `// coverage: partial` on registrations and rerun `tera-codegen progress` after a change.

Retest **To Protect the Sorrow Tree** on GF. After one Agitated Ghilliedhu kill, check that red markers disappear from survivors unless another hunt needs them. The final hunt count now precedes journal replacement.

Manual Learn follows the historical sequence of result, list, inventory and crest refresh. Verify Shield Barrage I in a free slot and an upgrade in its existing slot. Previously learned skills are left alone.

To Soothe a Crying Child now awards and announces Damaged Zo-Zo and Needle and Thread at their respective contacts. Only Sticky Grass drops at harvest. Verify a fresh playthrough from the doll interaction.

Catalog format 22 includes documents and skill-specific speed modifiers. World corrections are now importer inputs in `assets/world_corrections`. Rebuild after regenerating `assets/world`. Run `cargo test --locked -p tera-server stepstone_runtime_catalog -- --ignored` with a local GF catalog to check the letter, Lancer modifier, pose, speech, ally targets and boss triggers.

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

## NPC aggro, anger and AI direction parity (2026-12-13)

- Review of the day's combat commits against the TW `100.02` server found guessed rules; they now follow the historical server (anchors in `docs/LOCAL_NOTES.md`).
- Type defence: flat reduction (`1009`/`1010`) first, clamped to `[-maxIgnoreDefence, defence]`; piercing (`1007`/`1008`) then scales only a non-negative result. The earlier order came from an unsourced patch-110 note, now marked unverified in `docs/GF_115_DIFFERENCES.md`.
- Hate list (`npcs/aggro.rs`): damage adds aggro, the NPC targets the highest entry, a newly chosen target gets `newTargetAggroBonus` (100), other entries lose `trunc(9% + 3)` per second, noticing a player adds `firstAggroByMonsterView` (20), and a dead or lost target leaves the list so the next entry takes over. Replaces the 1.1× hysteresis.
- Anger mode: catalog format 36 extracts GF `Anger@gaugeSize` (23,011 of 25,979 templates; the Stepstone monsters author 0 and never enrage). `combat/npc_anger.tsv` restores the stripped `time`, `moveSpeedUpRate` and `clearAngerModeWhenDied`. Damage outside anger mode fills the gauge; expiry or leaving combat empties it; villagers never enrage; angry NPCs run `moveSpeedUpRate` times faster. Replaces 10% HP / 36 s.
- AI conditions: `GetTargetDir()` is the unwrapped heading difference truncated to degrees (`-359..359`); `PcTargetByDirectionEx` is a 16-bit wrapping sector `heading + direction ± range / 2` within the skill range. The old import clamped sectors and the server compared an unsigned 0–180° angle, so one-sided works never fired. `IsPrevAttack(mode, work)` (ring of the last ten works) and parenthesized `AND` groups now parse. Re-run `import-world-content` to refresh `data/world_content.local.json`.
- Codegen NpcData passes share one template visitor (existing tables byte-identical); `constants.tsv` gains the `WorldData/Aggro` values.
- Rebuild `data/game_data` (format 36). Desktop checks: Stepstone mobs never show the enrage icon; a gauge monster enrages and speeds up; boss side and rear works fire.

## Reaction pushes & combat parity (2026-12-13)

- An NPC skill with `reaction_skill_id` pushes the player it hits: `S_EACH_SKILL_RESULT` carries the reaction, and `C_NOTIFY_LOCATION_IN_REACTION` / `C_UPDATE_REACTION_POS` are accepted along that push (≤ 100 units, 650 ms, rising sequence). Catalog format 34 extracts `reaction_skill_id` from `Area/Reaction` (`basicMotionId` / `miniMotionId`).
- Physical/magical amplification (`1001`, `1002`), resistance (`1003`, `1004`), crit power (`19`, `1005`, `1006`), piercing (`1007`, `1008`), ignore defence (`1009`, `1010`), heal power (`168`) and heal received (`105`) now run through `StatSheet`, `damage.rs`, `S_PLAYER_STAT_UPDATE`, and healing paths.
- Passivity triggers now run: block `DamageReduction` (`109`, bleed-through above weapon cap), `LinkedEffect` target debuffs (`156`), `ApplyAbnormalityOnHit` (`157`), `SkillThreatScale` (`164`), `SkillHealScale` (`165`), `ConditionalCritPower` (`167`, Focused/Bitter/Savage), `AirTargetCritMultiplier` (`179`), `StaminaRecoveryOnHit` (`183`), `CritPowerScale` (`194`), `SkillAbnormalityTrigger` (`209`), `SkillRangeScale` (`77`), `MpRegen` (`21`), `AttackSpeed` (`25`), `Threat` (`20`), and Valkyrie runemarks (`193` + `S_WEAK_POINT`).
- NPC aggro and enrage (`S_NPC_STATUS.Enraged`) unlock passive conditions `9`–`11`, `21`, `26` and `29`. Combat AI now imports and plays `AngerMode` skills (`anger_action`), `Social` works, and `IsInSkillAttackRange`/`GetTargetClass` conditions (aggro, anger and direction rules: see the next section). Dungeon events now support `eliminate`, `timer`, `npcreset` and `initialize` triggers plus `timer` and `eventstate` tasks. GF 110+ `StatLink` dynamic debuff scaling and authored `ChargingStageList` charge limits (`max_charge_ms`) now run (catalog format 35; GF `100.02`→`115.02` patch notes in `docs/GF_115_DIFFERENCES.md`). Passivity coverage reached 89%; abnormality coverage reached 77%.  Desktop checks pending for enrage, AngerMode AI, `S_WEAK_POINT`, block bleed-through and NPC DoT kills.

## Gear workshop (2026-12-13)

- `!gear` chat controls drive inventory operations that have no verified desktop request yet: pocket expansion, filter and collection, equipment presets (save/apply), bind/unbind, repair, and combine/dismantle recipes. Rules (`workshop` in the world content file: recipes, pocket, unbind and repair costs, revive wear) are validated on load. Reviving wears equipped gear by `revive_wear` percent. Replace the commands with the client's own requests once captured.

## Abnormality stat engine (2026-12-13)

- Effects now run through the historical four-method engine (`stat_sheet.rs`): 1 sets, 2 adds, 3 adds a share of the post-1/2 value (percentages add up; the `0.999999` pivot is kept), 4 multiplies. Catalog format 24 keeps raw `StatEffects` for max HP/MP, power, endurance, crit factor/resist, impact, balance, attack speed (24, 45), damage taken (104) and dealt (162). They drive `S_PLAYER_STAT_UPDATE` (class base plus bonus fields), max HP/MP, attacker and defender stats and the damage multipliers.
- Effect-type names were checked against the datasheet names and corrected: 24 is attack speed, not damage taken; 104 is damage taken (`0` = invulnerable); 235 is category-limited attack speed; 211 stun, 210 restraint, 221 instant HP change (no longer makes NPCs immune), 19 crit power, 20 threat. Rebuild `data/game_data`. Desktop check: a 20% attack-speed buff shows `+24` on a Warrior and speeds skills.
- Skill debuffs now reach the enemies a targeting strikes (catalog format 25 `TargetAbnormalities`: `AbnormalityOnCommon` in `enemy`/`enemyOrPvp` areas, 5,711 GF skills). NPCs get `S_ABNORMALITY_BEGIN`/`REFRESH` after the hit result, and their damage-taken effects (104) scale later hits. Assumption: like caster effects, a positive `abnormalityRate` always applies; the historical resist roll is not decoded. Desktop check: Mystic Contagion or Archer Velik's Mark show on the mob and raise party damage.
- Passivities follow the historical passive pass: 1 sets, 2 adds, 3 adds a share of the character's own stat (max HP/MP: of the value after 1-2); no multiply. Unconditional passivities (condition 0, no skill category) of learned passive skills and equipped items (format 26 `passivities` in item metadata, `ItemData@linkPassivityId`: 9,303 GF items) feed the stats before abnormalities; the HUD shows the class value plus a bonus. Maximum HP/MP follow the sheet at entry, level-up and gear changes. Passivity names were checked too: 102 incoming damage rate, 152 damage bonus, 161 skill power, 168 heal power, 113 PvP damage. Desktop check: an item with a power or HP roll raises `PowerBonus`/max HP.
- A stunned NPC (effect 211, e.g. from a skill debuff) makes no new decision until the stun ends; an attack under way finishes. Restraint (210) is not modelled: its rows mix binds, airborne holds and weakness.
- Conditional passivities (`passive_conditions.rs`, format 27 adds `ConditionValue` and `MobSize`) from passive skills, items and usable crests: like the historical passive resolver, shares (`value − 1`) add up per kind, then damage dealt (152) and skill power (161) each scale player hits and damage taken (102) scales NPC hits on players. Judged: any attack (25), side (24 attack, 14 hit; 1 front, 2 back), target HP below/at least (27/34), own HP (28/35 attack, 17/19 hit), any hit (15), skill category and target size. Reaction, enraged and aggro conditions (21, 26, 29, 9-11) never hold yet. Desktop check: a weapon with a back-attack roll deals more from behind; a Warrior crest on a skill raises its damage.
- Abnormality chains (format 28): like the historical finish, an abnormality that runs its course applies its follow-up (223, method 0) and any ending one also ends its linked abnormalities (264, method 0), on players and NPCs; a removal does not chain. Chained targets keep their authored duration. GF data: 405 follow-ups, 436 links. Desktop check: Warrior Combative Strike style buffs that turn into a second buff on expiry.
- Finishing HP changes (format 29, effect 221, 416 GF abnormalities): when an NPC's abnormality runs out, method 1 sets HP, 2 adds the value, 3 adds `value − 1` of the maximum; reaching zero kills it through the scripted kill (scripted suicides, bombs). Player holders are not changed yet (needs the death flow). Markers without effect (241, 1,423 rows) now keep their duration, so they begin and show like any abnormality.
- Cooldown abnormalities (format 30, effect 208 methods 0 and 3, e.g. TERA Time 0.85): cooldowns of skills in the abnormality's `bySkillCategory` (none or `9999`: every skill) scale by the value; several multiply (the historical combination is not decoded). Method 1 (Ninja per-hit cooldown steps) is left out.
- Decoded 28 and 210 (format 32). 28 is not a run-speed slow: the historical server keeps it as a skill movement multiplier (floor 0.0001) that scales how far skill stages move the holder; slows author it next to their run-speed cut. Player moving stages and NPC attack travel now follow it (221 GF rows). 210 forbids the skills of the abnormality's `bySkillCategory`, or every skill (silence): players get `S_CANNOT_START_SKILL`, NPCs start no attack (268 GF abnormalities). Desktop check: a Sorcerer frostbite shortens a mob's charge; a silence blocks skills.
- Abnormality and passivity code has its own modules: catalog types and lookups in `cache/abnormalities.rs` and `cache/passivities.rs`, extraction in `runtime_extraction/abnormalities.rs`; effect types are named through `AbnormalityEffectType` (45 is `AttackSpeedCut`) instead of numbers. The built catalog is byte-identical.
- Server reorganisation: NPC abnormality effects (stun, restraint, skill movement) are one `NpcEffects` value refreshed per tick; abnormality scenarios live in `tests/abnormalities.rs`; level and skill-grant handling moved to `world/progression.rs`.
- Run speed follows the historical status rule (format 33): run speed (5) plus the combat bonus (25, passive 17) in combat or the peace bonus (27, passive 18: the class speed passives) out of it, all through the stat engine; entering or leaving combat sends the stat update when the speed changes. Combat therefore drops the class passive bonus (Warrior 170 to 120) unless a combat bonus such as Skirmish Running (25/2/30, now read from data) applies. Desktop check: run speed at combat entry and exit.
- Generators split by area: `codegen/src/datasheets/` (class, world, skills, NPC, quests, coverage; `datasheets --check` unchanged) and `datacenter/src/combat/` (player skills, NPC data, loading, world-content rules; catalog data files identical).

## Skill targetings (2026-12-13)

- Brawler hit twice: its punches author two slices with the same `Targeting@id` (a retry or a sweep), and the `super_armor_reflect` targeting was applied as a normal hit (or merged into one, inflating its power). Catalog format 23 keeps `SkillImpact::targeting_id` (`-1` independent) and flags reflections; a positive ID strikes each target once per cast, reflections are skipped. Impact order is unchanged, so targeting indices still match. Rebuild `data/game_data`. Desktop check: Brawler and Warrior combos deal one hit per swing.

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

## Blocking (2026-12-11)

- `PlayerSkill::defence` (`SkillDefence { all_direction, stamina_drain }`) comes from GF `Property@defence`, `Defence@allDirection` and the repeating `Targeting` `Cost@st`: 217 rows (Lancer, Berserker, Warrior blocks and the Brawler redirects), 66 with a drain. `play_skill` sets `online::Player::block.stance`; every skill end clears it. `resolve_attack_hit` blocks covered NPC hits (front half, an emulator assumption), records `block.succeeded_at` and broadcasts `S_DEFEND_SUCCESS`.
- Catalog format 19 adds `PlayerSkill::stamina_recovery_delay_ms` (from `combat/stamina_recovery_delays.tsv`, generated by `tera-codegen datasheets`), `PlayerSkill::only_after_defence`, `NpcAttackSkill::ignore_defence` and `SkillArea::ignore_defence`. `CombatState::spend_stamina` sets `stamina_recovers_at`; the recovery tick waits for it. `ActiveSkill::stamina_drain` charges in `combat::tick` and ends the block (type 0) when the pool is short. A held block runs up to `HELD_BLOCK_LIMIT_MS` (1 h cap); other held skills keep `HELD_SKILL_LIMIT_MS` (8 s). `Block::follow_up` allows `onlyAfter` skills within 2 s of a block and is spent only when the cast starts.
- `data/game_data` is format 19 (old catalog in `data/game_data.before-format19`). Not modelled: PvP blocks (no PvP damage yet) and the forced attack after repeated blocks (two TW AI entries, absent from GF). Next: check a Lancer block, its RE bar and Riposte on the desktop, then `S_WEAK_POINT` runemarks.

## Gameplay coverage bars (2026-12-11)

- `tera-codegen progress` adds a **Gameplay systems** table to the README and combat registry: abnormality effects, passivity effects and quest tasks, each weighted by how often the TW `100.02` datasheets author it (`assets/game/progress/*.tsv`, written by `tera-codegen datasheets`). Supported quest task kinds are listed in `SUPPORTED_QUEST_TASKS` in the codegen; update it with the catalog's task mapping.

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

## Combat and quest parity pass (2026-12-06)

- GF omits the damage-immunity window from player skill actions. The catalog matches historical skill windows and exception categories by template, skill and primary category. Warrior Evasive Roll authors a 0–1,000 ms hit window and a distinct 0–850 ms movement window. Incoming NPC hits now check the former at their impact time.
- Historical second-hit targetings reuse the ID of their primary targeting. The catalog attaches their self effects to the primary impact time. Effect 248 triggers a linked effect at the authored threshold, then adjusts the retained count by method. Effect 235 supplies the category-limited attack-speed modifier. Warrior Combo Attack links 14 stacks to a 10 s, +20% speed bonus and retains 13 stacks when it triggers. The linked bonus does not refresh while active. Misses and unrelated skills do not advance it. Authored application chances and intermediate icon presentation still need parity work.
- Combative Strike rank I authors a 74 HP cost in both sources. The runtime projects and spends authored cast HP costs alongside MP and stamina. Both sources give the Argon Predator the same three rest-pose hit cylinders. Melee uses projected bodies, while NPC telegraphs use authored radial bounds, origin and sector rotation. Desktop tests still need to cover the telegraph edge and terrain height.
- Source placements keep nearby guide arrows and their signed turn-unit headings. The historical spawn writer carries a 16-bit heading immediately after XYZ. The client's visual orientation still needs a desktop check. The 16 historical placements for Argon Soldier `599:5022` are neutral, so their aggro behavior stays as authored.
- For Valorous Service (`59912`): territory crossings now drive the next task's work and movie sync immediately. The historical quest plays movie 3003, grants item 81258 on acceptance and removes it at the final talk. Active item-use tasks restore that configured starting item if missing, including characters already at task 10. Catalog format 14 requires regeneration.
- All 126 workspace tests and Clippy passed. The rebuilt local format 14 catalog verified all 28 checksums, and a disposable headless server started with it and answered the status endpoint. The previous catalog was retained as a local backup.

## Releases, self-update and repository rules (2026-12-05, notes 2026-12-11)

- `0.2.0-alpha` (DarkBlood-style tag `v0.2.0-alpha`) is published as a full release marked Latest, not a pre-release. `packaging/release-notes.ps1` writes the notes in the DarkBlood layout: quick start, the `CHANGELOG.md` section, the commits since the previous tag grouped by type with `@login` (via `gh api`), checksums and the compare link; it runs locally on Windows PowerShell. `packaging/package.ps1 [-Installer]` builds the portable zip, the Inno Setup installer (`OutputDir` now a define), `SHA256SUMS.txt` and `notes.md` from `target/release`, identically in CI and locally (Inno Setup 6 per user under `%LOCALAPPDATA%\Programs`, pass `-Iscc`). `tera-codegen progress` now ignores only inline `#[cfg(test)] mod x { }` blocks, so a `mod tests;` declaration no longer hides a file (it had dropped `S_NPC_STATUS`).
- TERA stays alpha until the playable milestone. `CHANGELOG.md` holds one section per release. A `v*` tag runs `.github/workflows/release.yml`: tests, release build of `tera-server`, `tera-launcher`, `tera-datacenter`, staging (`TeraEmulator/` with LICENSE, README, CHANGELOG), the portable zip, the Inno Setup installer (`packaging/installer.iss`, per user in `%LOCALAPPDATA%\Programs\TERA Emulator`, no admin), `SHA256SUMS.txt` and the GitHub release. A manual run only uploads the files as an artifact.
- Game data is never shipped. `tera-datacenter build-catalog --input <DataCenter> --output <dir>` does an image-only extraction (no 9 GB element dump) into a staging folder, builds the catalog and removes the staging folder: 17 s, byte-identical to the local catalog. `check-catalog --catalog <dir>` fails unless the format is current. The launcher runs both before starting the server (catalog into `data/game_data.new`, swapped in, old kept as `game_data.previous`).
- Launcher: outside a source checkout the root is the executable's folder; release builds use the Windows GUI subsystem; the dead `TERA_DATACENTER_PATH` hand-off is gone. At start it removes `*.old` leftovers and asks GitHub for a newer release (pre-releases included); the footer then shows an update button that downloads the matching package (installer when `unins000.exe` is present, else portable), checks SHA-256, then runs the installer silently or unpacks over the install folder (never `data/`) and restarts. The News tab still reads Git history only in a checkout.
- `emu-launcher` 0.3.0 (on crates.io; later tags publish through Trusted Publishing, and `tera-launcher` depends on `emu-launcher-core`/`-ui` `0.3`) adds the `update` module (unit tests for release choice, digests, portable apply and cleanup), crates.io metadata (`cargo publish --workspace --dry-run` passes) and a publish workflow that needs the `CARGO_REGISTRY_TOKEN` secret; it creates the GitHub release from the kit's `CHANGELOG.md`. Kit releases 0.1.0–0.3.0 are published as normal releases with notes.
- Repository rules on both repos: ruleset `main` (pull request with code-owner approval, required CI checks, no force push or deletion) and `release tags` (`v*` creation, update, deletion), both bypassed by repository admins, so the owner pushes directly. CODEOWNERS, issue forms, a PR template, `SECURITY.md` and branch rules in `CONTRIBUTING.md`; merged branches are deleted automatically.
- CI (2026-12-13): `Format` on Linux gates parallel `Clippy`, `Tests and GPUI launcher` (one `cargo test --workspace`, no separate build) and `Protocol progress` (Linux), each with its own cache and line-table debug info; the aggregate `CI result` is the only required check. Benchmarks run only with a `perf` PR label or manually; the release reuses the CI test cache read-only. `.githooks/pre-commit` checks formatting (`git config core.hooksPath .githooks`).
- A manual run of the release workflow produced both packages (13 MB zip, 10 MB installer) and verified unpacking and startup into an empty folder; desktop installer and self-update verification remain open.
