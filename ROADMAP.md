# Roadmap

- [ ] Verify v0.2.0-alpha installer and portable upgrades on Windows with existing characters and both default and custom catalogs.

- [x] Expire interactions on map reload and verify that only a new merchant contract can settle.
- [ ] Check shop, gathering and conversation windows during same-zone travel in the GF client.

- [x] Separate initial selection and transfer cleanup. Preserve the committed destination and live vitals on interrupted travel.
- [ ] Verify ordinary and interrupted party travel on two GF desktops, including reconnect during departure.

- [x] Group pending launches, impacts and end notifications. Clear old-space actions on travel and disconnect.
- [ ] Verify concurrent casts and travel during flight with two desktop clients.

- [x] Share inventory mutation rules across transactions and quest savepoints. Cover invalid discards and recovery with stored copies.

- [x] Preserve branch edges, validate after world stages and roll back failed multi-quest events.
- [ ] Verify routes in 801, 3901 and 4001 through choice, relog and final reward. Check remaining blocked paths against the loaded graph.
- [ ] Verify the standalone journal information, recovery and rollback flows independently of automatic starting-item recovery.

Check red markers on surviving Agitated Ghilliedhus immediately after the first kill in **To Protect the Sorrow Tree**, before talking to the next NPC.

Check **To Help by Gathering** for one 19 copper popup and one 198 XP popup with the same amounts in the wallet and XP ledger. Verify item-only turn-ins separately.

Check the manual Learn button with a free shortcut slot and a rank upgrade. Verify that custom bindings survive relogging.

Retest **To Soothe a Crying Child** from the damaged doll through repair. Check each contact for its own item notification and confirm only Sticky Grass appears at harvest.

## Stepstone desktop verification

Use the [manual regression checklist](docs/manual/Regressions/0001.md) to record desktop passes. Compare in-place collection updates and first bag appearance (#7, #20), reward popups (#18), departures and pose (#21, #30, #32), speech and combat (#24-27, #31) and the localized letter (#29). Capture the XP ledger for #28. Resolve the missing inventory request and verify rescue visuals for #33. Deplen offers a fallback while investigating. See [protocol notes](docs/PROTOCOL.md).

[Datasheet coverage](docs/DATASHEETS.md) compares all 651 source inventories with extracted nodes and measures ten runtime projections. Use the documented --check command after regeneration. Unmapped fields and test names are review leads. Only manual checkboxes record client passes.

The [playtest register](docs/manual/README.md) links each indexed name to the checklist and shows passes per name for quests, classes, skills and dungeons. The coverage report counts named and unresolved candidates separately from tester results. Summary refresh preserves the last source report.

Issue #28 remains open. Imported 10,220 historical base kill values. Of 12,425 GF non-villager templates with zero XP, 9,927 match zone, template, shape and level. The recorded Stepstone route originally reached 8,149 total XP after Predator and 16,041 at Walgrey. Replaying with these values predicts 11,662 and 19,554 (levels 4 and 5). Investigate missing multipliers or reward sources before treating levels 5 and 7 as verified.

Issues #20, #21 and #33. Gathering and quest turn-in send changed bag slots. Departure scripts retain the source NPCs while work markers update. An encrypted fixture verifies Flare advances task 10 once if a request arrives. Confirm client item state, departure visuals and the rescue sequence on desktop.

Issue #30. Bertell remains visible through the first objective of For Valorous Service. An embedded-world regression covers acceptance and departure. Confirm the transition in the GF client. For #33 the local trace reaches step 10 with Flare in the bag but contains no subsequent item-use request. The client-side cause is still open.

Only desktop testers mark checkboxes. Source keys stay in Markdown comments. Unresolved labels are omitted from the totals. Full generation reads the GF image and runtime catalog. Summary refresh works without local client data.

Open work for **tera-server-emulator** targeting **TERA Online PC (Gameforge EU `115.02` x64)**. Finished milestones are removed; [Status](docs/STATUS.md), the [session handoff](docs/SESSION_HANDOFF.md) and git history record them. The project is playable once a character can be controlled on the map with persistent state in the unmodified client.

## Behavior to verify in the GF desktop client

Everything below passes headless or encrypted loopback tests but has not been confirmed in an unmodified `TERA.exe`.

### Launcher, login and sessions

- [ ] Desktop IPC and the rest of the world bootstrap, including world reload and lobby return with two clients.
- [ ] Custom catalog startup and setup error feedback in the launcher; the server options page, GM console, macros and pins.
- [ ] The installer and the self-update flow of `tera-launcher`.

### Combat

- [ ] **Blocking** (Lancer Shield Defence first): a frontal hit plays the block reaction (`S_DEFEND_SUCCESS`) and deals no damage; a hit from behind lands; the RE bar drops about 100 per second while blocking, the block breaks at 0 RE after about 15 s, and RE regenerates again 3 s after release.
- [ ] **Unblockable attacks**: monster skills flagged `ignoreDefence` (and areas with `subIgnoreDefence`) hurt through a held block.
- [ ] **Block follow-ups**: Riposte and the Warrior follow-ups are refused without a block, work once right after a block, and the 2 s window feels right. Berserker and Warrior blocks (no stamina cost) still hold.
- [ ] Shield abnormalities show the absorb text; party members see each other's buffs.
- [ ] Class combo chains, starting with the Warrior Scythe and the Brawler Quick Dash follow-ups. [Skill connections](docs/PROTOCOL.md#skill-connections-and-combo-chains-2026-12-04)
- [ ] Damage and critical numbers: 26 (52 critical) for a level 3 Warrior's first combo hit on Varkas, 49 for Varkas's basic attack.
- [ ] Fireball, Backstep and Anya's Doll rendering; launch and hit timing, NPC HP bars, cooldown sweeps and passive labels.
- [ ] Reaction movement and its position reports, the death panel, revive and applied equipment.
- [ ] The cooldown reset banner (`S_CREST_MESSAGE`) and native system messages; a mote pickup and an MP-over-time tick.
- [ ] Inventory tooltips, hotbar item use, the learned Ride tab, starter weapon effects, combat hitboxes, monster telegraphs, the guide facing and telegraph edges.
- [ ] Skill learning prerequisites, class resources and effects, item eligibility and applied stats.

### Quests and world

- [ ] The continuous route through the later Stepstone quests to Velika, including the `59911` movie and Pegasus travel.
- [ ] Argon Predator (`828:5000`) appears before dealing damage after relogging during quest `59906`, task 5.
- [ ] Stepstone NPC and work-object icons, patrols, the recipe bar, the RE display and the Varkas HP bar; Zo-Zo, critter ground height and the saved toy delivery.
- [ ] Stepstone departure-script playback and the interval to topology load.
- [ ] The private encounter spawn, announcement and despawn; the boss stack counter, the item-mix contract and the native type-33 opening payload; kill-marker removal.
- [ ] The Shadetree objective, NPC alert and aggro indicator, and the boss scene; the optional encounter device event.
- [ ] Work-object positioning and area effects; launch and hit timing of work-object effects.
- [ ] Branch choices, repeat turn-ins, counted gathers and condition feedback; the NPC menu reopening after a turn-in; completed story journal entries.
- [ ] The Add to Quest Tracker toggle and tracker persistence after quest updates and reconnect.
- [ ] The native quest share prompt and cancel layouts, then wire the desktop dialog.
- [ ] NPC movement packets and patrols.

### Players, items and services

- [ ] Peer rendering in both clients, `S_SPAWN_USER`, the party panel, native party invitations and combat-driven party updates.
- [ ] Loot drops, pickup rights, the changed-slot highlight and the equip sound (issue #11).
- [ ] Dialog rendering, overhead markers, inventory capacity, calendar, achievements and the offline shop entry point. See [First Login and Client Panels](docs/CLIENT_UI.md).
- [ ] Reward-choice UI, XP thresholds, per-template loot rules and party credit.
- [ ] The merchant basket, companion manager, crafting, equipment upgrades, vault and broker panels.
- [ ] Native store item details, currency and purchase; Dressing Room activation and preview.

## Combat and NPC behavior

- [ ] Check the injured Deplen model on repeated approaches after disabling idle socials. Verify the shared phase rules with Bertell and the Zo-Zo departure.

- [ ] Player-vs-player combat. The server has no PvP damage path; when it does, apply blocks between players and the `ignoreDefence` flag GF authors on 14,993 player skills.
- [ ] The monster answer to repeated blocks. The historical server forces an authored attack after a number of blocks, but only two TW `100.02` AI entries use it and GF ships no AI data; implement it only with GF evidence.
- [ ] Authored limits for held charge and press skills, which still end after 8 s. Confirm the block arc (front half is an assumption) and the follow-up window.
- [x] Valkyrie runemarks (`S_WEAK_POINT`): runemark stacks on monsters and their detonation (desktop verification open).
- [ ] Authoritative grounded and air reactions with validated position reports (NPC `reaction_skill_id` extracted; desktop verification open).
- [x] NPC abnormality HP ticks, stamina ticks (type 53), player expiry HP changes (type 221) and physical/magical/crit/heal stat effects (`19`, `105`, `168`, `1001`–`1010`); remaining per-skill conditions stay open.
- [ ] Scripted encounters beyond the AI and health-threshold events: quest-progress, timer, territory and kill-count event triggers, and the event steps not modelled yet (pattern changes, AI toggles, timers, guides, movies, work-object spawns). The import report lists them by count.
- [x] NPC threat table, 36 s enrage state (`S_NPC_STATUS.Enraged`) and enraged/aggro/reaction passive conditions (`9`–`11`, `21`, `26`, `29`); AI coverage for anger patterns, social and rotate works, dynamic spawns and unsupported target selectors (aggro rank, skill used, class) stays open.
- [ ] NPC fights beyond allies against monsters: monsters that start fights with allies, party orders (`Cooperation`), aggro sharing, and ally death and respawn rules (allies stop at 1 HP for now).
- [ ] Navigation, map collision, vertical boundaries, action-specific hit cylinders and the projection geometry of other skill categories.
- [ ] Validate damage formulas, direction quadrants, rounding, per-NPC critical stats, effect stacking, conditional passivities and further glyph and abnormality types against GF evidence.
- [ ] Reconstruct the class `ManaPoint` rules (MP gain, decay and regeneration) and add a curated NPC walk and run speed table. [Hardcoded value audit](docs/GENERALIZATION.md#hardcoded-value-audit-2026-12-03)

## Quests and world content

- [ ] Task kinds for the stripped historical tasks: condition, branch, PC move, escort, dungeon event and Dark Rift (278 quests).
- [ ] Dispatch every supported quest task by type, keep unknown objectives for investigation, and persist quest transitions with their effects.
- [ ] Missing quest data, territory-triggered acceptance, timed expiry and reset.
- [ ] Remaining movement tracker conflicts, missing territories, absolute-height fences and timed objectives.
- [ ] NPC phase records with missing or incompatible GF quest references, as their quests gain support.
- [ ] Source and projection gaps: shared work-object scopes, out-of-range player skill templates and unavailable combat parameters.
- [x] Use `inventory::changed_slots` for quest rewards and gathering.

## Items, services and later systems

- [x] Personal warehouse money, partial stacks, swaps and sorting on one page in headless tests.
- [ ] Verify warehouse packet layouts and sort order on GF. Resolve paging.
- [ ] Dismantling, pocket expansion, presets, binding, combining and repair.
- [ ] Validate the Tikat category and product fields with a small local catalog before streaming all 1,337 items.
- [ ] The remaining GM commands by category (47 of 513 in scope), starting with NPC spawning, items and inventory, and the tutorial quest skip (`C_JUMP_QUEST`).
- [ ] Persistent equipment progression, storage, trade, broker and guild flows.
- [ ] Party dungeons with eligibility, completion and reset rules.
- [ ] The remaining curated gameplay tables the client DataCenter strips (`assets/game`).

## Engineering

- [ ] Port the encrypted combat-deadline benchmark client to Rust.
- [ ] Replace the remaining per-ID special cases following the [generalization plan](docs/GENERALIZATION.md).
- [ ] Measure GF desktop presentation and denser production workloads, compare simulation ownership and entity storage, and record the architecture decision. [Architecture gate](docs/SIMULATION_RESEARCH.md#timing-fixtures-for-the-architecture-decision)
