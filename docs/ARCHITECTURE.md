# Architecture

The server organizes transport and HTTP under frontend, packet entry points under handlers, simulation and rules under game, and live actors, players, parties and visits under state. The canonical request registry stays in handlers.rs. Encrypted scenarios live in `crates/server/tests/scenarios` and host worlds only through the public `ServerConfig`/`spawn_server` API (`scenario_connections` selects the accelerated scenario host); they share `tests/common` with the lifecycle tests, so no test client ships in the library. White-box checks of private state stay as unit tests beside their module.

The server binary owns logging, launcher stdin and Ctrl+C. The tera-server library binds the game and loopback HTTP listeners before spawning the runtime. ServerConfig::new accepts an injected database and runtime catalog with ephemeral ports. ServerConfig::from_env loads production settings. RunningServer reports both bound addresses and supports awaited shutdown.

**tera-server-emulator** is a modular **Rust** workspace organized by responsibility so networking, cryptography, protocol serialization, launcher IPC, and game logic stay cleanly decoupled.

## Rust workspace

### Server module layout

| Module | Responsibility |
| --- | --- |
| `quests/` | `engine.rs` is the single path from a gameplay event to a committed quest step. Each source (kill, gather, item use, skill learn, talk, delivery, branch, movie, work object, teleport, territory) only reports what its event credits on a task (`Finish`). The engine applies one transition rule (forward `next_id`, task items, step reward, `auto_complete`), commits the event in one transaction with a savepoint per step and publishes in a fixed order: closing goal, XP and payouts, item popups, journal, markers, collections, bag and changed slots, work objects. `journal.rs` builds tracker entries once for the full and incremental journal. |
| `http/` | Router and application state, with separate status, shop and GM handlers. HTTP database operations use the blocking-task helper in `persistence.rs`. |
| `session/` | TCP handshake and encrypted framing in `transport.rs`; session dispatch, mailbox delivery and optional deadlines in `dispatch.rs`. A pending frame read remains pinned across timer and mailbox events. |
| `persistence.rs` | Shared database handle and blocking SQLite access used by async handlers. |
| `npcs/` | Spawn visibility and quest phases, perception, movement, timed attacks, and passive debugging overrides. The registry owns actors and loot by world space, and spaces without players rest once their NPCs are at peace. NPC replication checks each session's tracked actors. |

Starter equipment and potions use the built-in loadout and per-character SQLite seed markers. The catalog's NPC population is independent of onboarding. In the launcher, `server.rs` owns the TERA server command line and the status and GM endpoints, `geometry.rs` owns the background build of terrain and walls, and `ipc.rs` owns the client `WM_COPYDATA` broker.

### Implemented workspace

The Cargo workspace under `crates/` has separate crates for transport crypto, generated protocol types, SQLite persistence, the DataCenter image, the game server, the HTTP portal and the GPUI launcher. The launcher owns the hidden Win32 message window on the GPUI thread and associates IPC replies with the client PID. Cargo generates protocol code into its build directory using the tracked opcode TSV and schemas.

### Shared launcher kit

`tera-launcher` is built on the [`emu-launcher`](https://github.com/RealmRevival/emu-launcher) crates (`emu-launcher-core` and `emu-launcher-ui` from crates.io). The kit contains no TERA code and is shared with the DarkBlood launcher.

- `emu-launcher-core` has no GUI. It provides the JSON configuration store, Conventional Commit changelog parsing, TCP latency probes, the managed server process, option specs, the GM command catalog with `;` macros and pins, self-update from GitHub Releases, and the `Brand` and `ClientLauncher` contracts.
- `emu-launcher-ui` provides the `Theme` color tokens, styled components, `TextInput`, the window shell, `OptionsPanel` and `GmConsole`.

`tera-launcher` supplies the TERA theme, brand and emblem, implements `ClientLauncher` with the `WM_COPYDATA` broker, and lists the `TERA_*` switches and GM commands in `catalog.rs`. When the launcher starts the local server it sets each active switch and removes inactive ones from the child environment, so the options page is authoritative. GM commands go to `/api/gm/command` for the selected character. Pins are stored in `data/gm_pins.json`.

A visit reserves a character through selection, world presence and transfer. A seat (`state/seat.rs`) keeps other sessions from it until it is saved; a new login of the same account asks the old session to leave and waits for that. Failed setup releases the reservation. Closing before first entry leaves saved state untouched. Acknowledging topology publishes the character. On ordinary exit the server saves position and live HP and MP. After a travel commit, both the departure script and the destination load retain the committed position, so disconnect saves only HP and MP. A party survives the transfer and is cleaned up on disconnect. The launcher closes its child process's stdin pipe to request shutdown and polls the status endpoint independently of the visible window.

The combat scheduler keeps deferred impacts with the launch until release. A released flight keeps its own end deadline. Departure discards pending actions and target references, preserves cooldowns and class resources, and sends outstanding end notifications before removing the actor.

Rust session mailboxes deliver peer and social frames through the owning session's outbound cipher. The world registry tracks which peers each client has been sent and filters local visibility and chat by zone scope. Party invitations and membership use a separate synchronized directory. SQLite retains the existing friend and block table layout.

Inventory movement, sort, stack removal and quest abandonment use scoped transactions. `inventory/changes.rs` owns the shared wallet and stack operations. Every grant goes through its `add_item`, which knows the stack sizes of the catalog through the SQL function that `Store::limit_stacks` sets at server start. The caller rolls back a rejected batch. Quest savepoints allow one rejected transition to leave other accepted transitions intact. Recovery counts owned copies across the bag, vault and equipment. Consumption draws from the bag only. The runtime catalog reads normalized metadata and uses the binary DataCenter reader as a fallback for equipment classifications and class skill grants.

Map transfer clears interaction state before the client acknowledges the new topology. Gathering attempts, temporary contracts, document and NPC windows, actor references and follower movement deadlines belong to one map load. Dialog IDs continue across loads. Shared NPC conversations use a weak reference to the work channel created for that presence, so reentry between simulation ticks releases the old conversation.

The Rust storefront keeps quoted lines until the player closes the store, settles the basket or changes maps. The runtime catalog defines range and price rules. SQLite applies gold, exact-stack sales and purchases atomically, and the session clears the basket after settlement.

Configured storefront NPCs and gathering nodes use visit-scoped actor IDs. Dialog choices retain the selected storefront and revalidate the player's range. Gathering attempts and respawn deadlines run in the session loop alongside peer messages and its in-progress frame read. SQLite commits the reward and owner-scoped cooldown together. Companion actors follow the owner and are replicated through the same shared-zone registry as their owner.

Rust indexes quest start and reach areas by zone. Entering a polygon with the required elevation can accept a quest or credit its active reach step. The quest transaction applies configured item effects with the step change and can record completion for an automatic final step. Repeated movement inside the polygon carries no additional credit.

### DataCenter extraction

`tera-datacenter extract` walks the reachable tree in source order without a depth or row limit. `elements.json` is a streamed JSON array in preorder. Each entry contains its depth, byte offset in the unpacked image, decoded name, six original little-endian 32-bit words, and an ordered array of attribute records. A shared record appears at every tree occurrence. Each attribute includes its original type code and all three record words. Float values use their exact binary32 bits. Text with invalid UTF-16 carries its original code units alongside the readable rendering. Unclassified types retain their raw record and include a possible string interpretation when the payload resolves in the string table.

A full export also writes `image.dat`, the byte-exact unpacked image. This retains headers, tables and records outside the reachable tree. A selective export includes the root and every top-level occurrence matching a requested `--sheet`. The output directory must be new. A successful export ends by writing `extraction_summary.json`, which records the format version, revision, selection and aggregate counts. `sheet_coverage.json` counts top-level occurrences, elements and attributes by name and raw type code. These are counts of source structure. Typed catalog coverage and gameplay validation have separate milestones.

`extract --format xml` streams the same preorder rows and raw record words into `elements.xml`. Fixed XML tag names carry DataCenter names as text. Hexadecimal code units preserve invalid UTF-16 and characters outside XML 1.0. Full XML exports retain `image.dat` for catalog generation. Selective XML comparisons stream one record at a time.

### DataCenter tool commands

Omit `--input` to use `TERA_DATACENTER_PATH` or the default relative client path. Every output goes to a new directory; use one under the ignored `data/` directory. A full export includes the unpacked image and needs several gigabytes.

```powershell
# Runtime catalog in one step (what the launcher runs; image-only extraction, about 20 s)
cargo run -p tera-datacenter --release --locked -- build-catalog --input "<client-DataCenter-path>" --output data/game_data
cargo run -p tera-datacenter --release --locked -- check-catalog --catalog data/game_data

# Terrain, collision and NPC paths of all maps in one step (what the launcher runs; --jobs N limits the threads)
cargo run -p tera-datacenter --release --locked -- geometry --input "<client-DataCenter-path>" --output data/game_data
# The same for single maps, written straight into the catalog
cargo run -p tera-datacenter --release --locked -- terrain --input "<client-DataCenter-path>" --output data/game_data --continent 13
cargo run -p tera-datacenter --release --locked -- paths --catalog data/game_data --continent 13
# Which spawns, arrivals and ways home do not fit the geometry
cargo run -p tera-datacenter --release --locked --example geometry_report -- data/game_data

# Inspection and raw extraction (add --format xml for XML; --sheet selects sheets)
cargo run -p tera-datacenter --locked -- inspect --input "<client-DataCenter-path>"
cargo run -p tera-datacenter --release --locked -- extract --input "<client-DataCenter-path>" --output data/extracted-115
cargo run -p tera-datacenter --release --locked -- extract --input "<client-DataCenter-path>" --output data/extracted-115-skills --sheet SkillData

# Catalog from a full export (--jobs 1 for a serial build, --reuse to copy a verified build)
cargo run -p tera-datacenter --release --locked -- catalog --input data/extracted-115 --output data/catalog-115
cargo run -p tera-datacenter --release --locked -- pack --input data/catalog-115 --output data/catalog-115-binary

# Checks and comparisons
cargo run -p tera-datacenter --release --locked -- validate --catalog data/catalog-115
cargo run -p tera-datacenter --release --locked -- audit --input data/extracted-115 --catalog data/catalog-115 --output data/unresolved_references.json
cargo run -p tera-datacenter --release --locked -- coverage --input data/extracted-115 --catalog data/catalog-115 --output data/coverage-115
cargo run -p tera-datacenter --release --locked -- diff --old data/extracted-100 --new data/extracted-115 --sheet SkillData

# Benchmark: extraction, catalog generation and loading, three runs (about 10 GB scratch)
cargo run -p tera-datacenter --release --locked --example benchmark -- --input "<client-DataCenter-path>" --scratch data --runs 3

# Memory that the loaded catalog takes, part by part
cargo run -p tera-datacenter --release --locked --example memory -- data/game_data
```

Point the server at another catalog with `TERA_GAME_DATA_PATH` (for example `data/catalog-115-binary`). `catalog --format binary` produces the packed format directly; `pack --reuse PREVIOUS_BINARY_DIRECTORY` reuses unchanged binary tables.

### Geometry: terrain, collision and NPC paths

`terrain::geometry` builds the set for every continent: `terrain/`, `collision/` and `paths/` with one file each, and `geometry.json` with the format, a fingerprint of the client's map packages (names and sizes), and size and SHA-256 of every file. It works in a folder beside the catalog (`data/game_data.geometry`). A continent counts once its files are whole and listed, so an interrupted run goes on with the next one, and a file that changed since is built again. A package that cannot be read ends the run, since it would leave holes in the maps; one whose contents make no sense is left out and named. The set is finished only if the client's packages are the same at the end.

`install` renames the old set aside, moves the finished one in and then deletes the old one; if a step fails, the old one comes back. Lock files beside the catalog keep a second build out (`game_data.geometry.lock`) and an installation away from a server that runs (`game_data.server.lock`). Folders with files of others are never deleted.

The set does not depend on the catalog format. It is built again when a file format or `REVISION` in `geometry.rs` changes (raise `REVISION` when the same packages give other files) or when the client's packages do. A catalog rebuild moves it along.

In the launcher `geometry.rs` runs the build after the local server has started, on half of the processor's threads at low priority. It needs 3 GB of free space. A finished set is installed before the next start of the local server, never while one runs. Stopping the build turns off `BuildGeometry` in `data/launcher_config.json` until the player continues it, and Remove deletes what an unfinished build keeps. A custom runtime catalog is left alone.

The server runs with any part missing and says in its log what is missing, damaged, of an older format or not made as one set. Without geometry every move passes unchanged. A file that cannot be read counts as missing; a continent with broken collision counts as unknown altogether, since its terrain alone lies below towns and bridges.

### Runtime catalog generation

`tera-datacenter catalog` reads `image.dat` from a full extraction after checking its size and revision against `extraction_summary.json`. It writes deterministic `item_metadata.json`, `class_skills.json`, `player_skills.json`, `npc_skills.json` and `skills.tsv` into a new directory, then writes `catalog_manifest.json` with the format version, source revision and record counts. The item file includes category, level and cooldown maps. It includes the authored item level for entries with a cooldown and no equipment template.

The Rust server reads its gameplay tables directly from the generated directory through `TERA_GAME_DATA_PATH`. Existing caches can supply item metadata through `equipment_stats.json` and `item_use.json`. The current Rust exporter covers the 26 data tables written by the C# exporter and adds a versioned manifest, native item metadata and an unsupported-quest report.

`catalog --jobs N` bounds parallel projection of item tables, combat skills, NPCs and quests. Work-object projection still follows quest projection. Output order and contents are independent of worker count. `catalog --reuse DIRECTORY` copies a verified complete catalog when the extraction image, format and generator fingerprint match. A changed extraction reprojects the JSON tables. For a packed output, unchanged tables can keep their previous binary encoding.

`catalog --format binary` and `pack` produce versioned MessagePack tables and a binary manifest. The three TSV indexes keep their existing representation. The Rust loader, validator, audit and coverage commands accept the resulting directory. Checksums cover the actual stored bytes. `pack --reuse DIRECTORY` verifies the previous binary catalog and copies a table when its JSON source checksum and packer fingerprint match.

`equipment_stats.json` joins `EquipmentData` with `ItemData` and exports minimum and maximum attack, defense, impact, balance, item level and cooldown. The Rust session refreshes equipped stats after equipment changes and uses the same inputs for the stat packet and damage. Supported timed Power and Endurance modifiers are checked at the hit. Class passives can affect displayed run speed. Active, eligible glyphs can adjust cooldown or MP cost when their condition category matches the skill's categories.

`shop_items.json` joins `VIPShop` and `StyleShopItemList` offers with `ItemData` and `StrSheet_Item`. The catalog keeps source order, prefers the first offer for each item ID and retains normalized names, categories, rarity, icons, tooltips, prices and quantities. The Rust `/api/shop/catalog` endpoint serves the fields used by the local shop.

| SkillData source | Projected fields |
|---|---|
| Sheet and skill identifiers | Hunting zone, template, skill ID and type. Player rows include all ranks for the supported player templates. The legacy `skills.tsv` index lists base ranks. |
| `Precondition`, `Cost`, `ConnectSkill` and skill attributes | Cooldown, stacks, MP cost, default redirects, next skill, release and dodge flags, and physical and magical factors. |
| `Action/StageList/Stage/AnimSeq` and `MoveInvincible` | Animation durations, root motion rates and distance, and invulnerability beginning at cast start. |
| `TargetingList/Targeting/AreaList` | Ordered delays, radius, angle, offset and maximum targets. The projection retains the existing scalar reach and hit delay used by the Rust runtime. |
| `Bullet` | Flight time, launch delay and visual skill for the Fireball category. The collision geometry remains the existing emulator estimate. |

NPC attack groups retain unique eligible attacks in source order without the former eight-entry limit. NPC behavior overlays can provide an ordered `AttackPriority` and an `AttackPhases` list. Each phase has a `HealthPercentAtMost` threshold and an ordered `AttackPriority`. The lowest satisfied threshold takes precedence and attacks must be in range. An unusable phase list falls back to the general priority and then the catalog selector. The catalog retains additional impact geometry, projectile metadata, animation and chain fields for future runtime work.

An NPC attack without a usable authored range can derive its scalar reach from its authored impact radius and offset. When both are unavailable, the catalog records the fixed range fallback. The catalog also records first-hit delay fallbacks for runtime reporting.

The catalog also writes `npcs.tsv`, `spawns.tsv` and `ambient_npcs.json`. The NPC table combines `NpcData` stats, shapes and quest phase fields with localized names from `StrSheet_Npc`. Standard spawn coordinates come from `StrSheet_NpcLoc` and `StrSheet_NpcLocManual`. The manifest counts standard spawns whose NPC template is missing.

Ambient placement follows the existing territory projection. A compact, terrain-relative triangular fence supplies the spawn center, a nearby standard spawn identifies the continent and the NPC's authored direction supplies the packed heading. Patrol points use binary32 fused interpolation to match the former .NET baseline. Idle noncombat NPCs follow same-zone waypoints in catalog order. Patrol speed and pause are emulator defaults. [Reference interpolation](https://github.com/dotnet/runtime/blob/v9.0.10/src/libraries/System.Private.CoreLib/src/System/Runtime/Intrinsics/VectorMath.cs#L704-L709)

The world-content overlay can supply an `npcPatrols` entry with `npc`, `zoneId` and ordered XYZ `points` when coordinates are missing from the catalog. Moving villagers use their current position for dialog range. An `npcPerceptions` entry can enable `passiveCaution` for a non-aggressive creature with an authored alert radius.

The quest projection combines `Quest`, `StrSheet_Quest`, `QuestDialog` and `QuestCompensationData` into `quests.json`. It retains task links, objective groups, localized titles, dialogue references and class-filtered rewards. The projection preserves the existing tutorial rule for the Sticky Grass recipe. `unsupported_quests.json` lists each unsupported quest and task ID with its source task name.

Quest start checks require all projected completion prerequisites. A supported untimed document task has one authored item, no linked skill, and no extra reward or territory condition. The item instance is checked when recording progress in SQLite. Quest documents remain in inventory.

An untimed item delivery with supported conditions must have a recipient and a positive item ID and quantity for each required item. Mid-quest deliveries apply item consumption on NPC contact with the task transition. Final deliveries consume the required items when the player confirms completion at the recipient. The same SQLite transaction applies the payout and marks the quest complete. Missing items or a payout that cannot fit leave the inventory and quest state intact.

A movement task's `목표지역` pair selects its hunting zone and territory in `TerritoryData`. `ContinentData` supplies valid world zones for that hunting zone. The task's header zone selects a valid match when present. Without a header zone, the importer requires a single world zone. It uses the authored fence vertices with a nonzero horizontal area and the existing vertical allowance of 230 units below the lowest vertex and 200 above the highest. The vertical allowance is an emulator approximation. A timed task, unsupported condition, missing or ambiguous location, invalid polygon, or absolute fence height remains unsupported.

An explicit `inChannelingContinent` relation can resolve a tracker continent to a single compatible world zone. For a cross-continent Pegasus arrival, the hunting zone must have a unique world zone, the fence must contain a Pegasus marker in that zone, and the next authored delivery must target the same hunting zone and a compatible tracker continent. The quest keeps its original tracker position for display. The field coverage report records how the resolver selected the objective world zone.

`work_objects.json` and `quest_collections.json` join templates with their localized placement sheets. The work-object projection retains scripts and deterministic grants. It resolves a declared teleport from `TeleportData` or from a linked task position in the declared destination zone. `teleports.json` also retains standalone teleport records. Server world-content configuration supplies the tutorial's missing effect bindings.

A placed work object without an authored owner or task window can use a unique supported work-task reference as its scope when the template has no effect group. Authored quest scopes take precedence. Shared templates and conflicting authored task windows remain visible in the reference audit.

The export also includes villager dialogue keys and service classifications, achievements and their item rewards, Pegasus routes, and item-use records linked to mount vehicles. Progression and service tables cover abnormalities, glyph costs and passivities, crafting and extraction recipes, enchanting profiles with their fixed effects, equipment sets, inventory expansion and skill polishing. The manifest reports their record counts. Runtime interpretation and behavioral verification are separate milestones for these tables.

### Catalog validation

`validate --catalog` checks the catalog and extraction format versions, requires all 43 data files, and checks their counts, selected record keys and relationships. The server requires the current catalog format (`FORMAT_VERSION` in `crates/datacenter/src/catalog.rs`). It retains branch choices and validates reachable endings on load and after world stage updates. Manifests include sizes and SHA-256 digests for every data file and a SHA-256 digest for the unpacked source image.

`audit --input --catalog` additionally checks the full extraction against the manifest and reports unresolved references by source table, record and field. The checked relationships cover NPC placements, quest prerequisites and objectives, work-object destinations, skill redirects and grants, item references, villager records, achievements, recipes and the passivities of crests, enchant effects and sets. Unresolved references remain visible for investigation, including references to targets outside the current projection. File corruption, missing files, incompatible formats and structural inconsistencies fail validation. Audits write JSON to standard output or to a new file selected by `--output`.

`coverage --input --catalog --output` validates the source and catalog before generating reports in a new directory. `gameplay_coverage.md` records raw extraction counts, quest task types and player and NPC skill projection counts. `unknown_attributes.json` counts all unclassified type codes by sheet and identifies the subset without a string candidate. `unresolved_references.json` records whether each missing catalog target is present in its source sheet, including known work-object and player-template projection gaps. `unsupported_skills.json` records missing references in the player skill projection. Runtime coverage remains tied to encrypted tests and desktop observations.

`world_field_coverage.json` covers the NPC appearance and hide fields, teleport position and heading, and work-object item, teleport and weighted NPC or area effects. It reports source availability across eligible raw rows, including duplicates and rows omitted from the catalog. Catalog field counts use the same first- or last-record selection as the extraction logic when IDs repeat. Work-object and teleport IDs also have individual field statuses. A source field can be absent, present, or unusable for the projection. Unusable includes an explicit empty or default value and a value the parser cannot interpret. A heading of zero is a valid authored orientation. A derived work destination uses the already-supported linked quest position when its declared teleport lacks usable coordinates. The report describes the native catalog before local overlays and gameplay defaults.

Format 2 adds quest movement, movie and teleport tasks and aggregate player skill and NPC attack fields. Quest events use the selected quest sheet for each ID and report records by quest and task ID. The report counts a tracker position independently of a teleport destination, and counts a task as projected only when the catalog carries its event kind. `quest_events.movement_resolution` reports the zone and territory selected by the current resolver or the reason a task remains unresolved.

Combat coverage follows the native skill filters. It records player MP costs, cooldowns, charges, stage durations, targeting times, range and projectile definitions. It covers NPC attack duration, first-hit delay, targeting times and range. `fallback` marks a populated field that uses an extractor default. `partial` marks fields that combine authored values with defaults across stages or targeting rows. `estimated` marks projectile range and radius in the current Fireball profile. A projectile field is `not_applicable` for skills without a projected projectile. These counts describe the extraction path. Use the runtime fallback report to measure branches that sessions actually exercise.

`diff --old --new` reports added, removed and changed sheet names with before and after counts and ordered content digests. It compares records within each name, including duplicate occurrences, attribute values and opaque words. Record addresses and resolved string addresses are excluded so relocation alone does not count as a change. The optional `--sheet` can be repeated to compare common selections. A full export uses its unpacked image and a selective export streams its JSON or XML. The report identifies changed sheets and does not assign record-level change identities.

The Windows CI job runs the CLI pipeline on two generated synthetic DataCenter revisions. It checks full and selective extraction, catalog generation, validation, audit, coverage, and sheet changes.

### DataCenter benchmark

The `tera-datacenter` benchmark example measures wall-clock time for reading, decrypting, decompressing and parsing the DataCenter, writing a full export, generating the catalog with manifest hashes, and loading the runtime catalog. It runs each sample in its own temporary directory under `--scratch`, removes the directory after the sample, checks that the revision stays consistent and prints sample and median times in milliseconds. Subsequent samples can benefit from the operating system's file cache.

### Runtime fallback reporting

The Rust server aggregates fallback usage by DataCenter IDs and reason across sessions. It records player skill definition, timing, range and evade defaults, NPC attack definition, hit timing, range and damage defaults, and quest and work-object travel with missing destinations or retained headings. A blocked automatic quest destination is counted once per task per topology visit.

The server replaces the JSON report at startup, every 30 seconds and at graceful shutdown. Format 1 contains `entries` with numeric IDs and use counts. The server keeps up to 4,096 distinct entries per process and includes additional uses of untracked keys in `events_without_entry`. The report contains no player or account identifiers. The catalog audit describes unresolved references across the full projection. The runtime report measures fallback branches reached during the observed sessions.

Set `TERA_TRACE_WORK_TRAVEL=1` before starting the Rust server to emit a `[WorkTravel]` log line for a player departure script followed by a topology load in the same work-object response. The line contains the script ID, destination zone and monotonic interval in microseconds between the completed socket writes. With the GPUI launcher, the server log is `data/rust_server.log`. The client presentation requires desktop observation.

## Workspace Layout

```text
tera-server-emulator/
├── assets/game/              # Curated gameplay tables (TSV) embedded by tera-assets
├── assets/protocol/          # GF 115.02 opcode map
├── crates/                   # assets, codegen, crypto, database, datacenter, launcher, portal, protocol, server
├── schemas/                  # Packet schemas compiled into tera-protocol
├── docs/                     # SESSION_HANDOFF, STATUS, PROTOCOL, ARCHITECTURE
├── AGENTS.md                 # Agent collaboration, evidence discipline, and semantic commit rules
├── CONTRIBUTING.md           # AGPL-3.0 contribution and data guide
└── ROADMAP.md                # Phased implementation milestones
```

## Design Rules

1. **No hardcoded integer opcodes in handlers:** Register requests by canonical name in `crates/server/src/handlers.rs`; the registry checks each opcode against its packet type at compile time.
2. **Schema-generated packets:** Every packet layout lives in `schemas/*.prot` and compiles into typed Rust codecs with round-trip fixtures.
3. **Data over code:** Gameplay values come from the DataCenter catalog or `assets/game` tables, not literals in handlers.
4. **Headless-first testing:** Every crypto primitive, wire encoder/decoder, and handler flow must be covered by `cargo test` before live client verification.

## World and Persistence Ownership

The Rust scheduling and ownership baseline, GF evidence boundaries and candidate workloads are recorded in the [simulation research notes](SIMULATION_RESEARCH.md).

- `GameServer` composes the same packet handlers and SQLite stores for the server executable and encrypted TCP tests. The dispatcher gates handlers by session phase.
- `ClientSession` serializes gameplay packets, targeted GM commands, and delayed skill completions. A skill completion belongs to the action and zone visit that started it. Failed encrypted writes close the connection so subsequent packets cannot use an advanced cipher stream.
- `WorldManager` holds the reservation for a selected character through topology loads, and separately publishes zone presence after the loading acknowledgement. Returning to the lobby or disconnecting removes zone presence, saves the character snapshot, and releases the reservation. Party membership changes are serialized with their notifications.
- SQLite transactions cover slot allocation and inventory changes, starter item grants, logout snapshots, and quest reward claims. A loot pickup checks the current zone and 3D distance, then claims a drop after the reward write succeeds.
- The NPC simulation indexes catalog spawn points when a zone first loads. One 200 ms loop updates active NPCs and respawn deadlines. A shared visibility lock orders entity updates with initial zone publication and per-player spawn/despawn changes. Player damage is applied through the target session's serialized execution.
- Quest definitions come from the local DataCenter cache. Kill and NPC-contact events match the active task and its NPC targets. SQLite stores counts by character, quest, task, and objective index, and advances a task in the same transaction as its final credit.
- Active quest state controls collection visibility, work objects, and checks for the tutorial village territory. The quest transaction applies the supported ingredient consumption and item grants with the final objective credit. Inventory moves and sort operations refresh the bag from persisted slots.
- DarkBlood's composition and World ownership notes and MHServerEmu's game-loop organization informed the state ownership review. [DarkBlood architecture](https://github.com/RealmRevival/darkblood-server-emulator/blob/61476456632f50c6f15c16210945c256d086cc13/docs/ARCHITECTURE.md) · [MHServerEmu game loop](https://github.com/Crypto137/MHServerEmu/blob/1a309e526a74b2066ea6705e7ca4e17c4ba32489/src/MHServerEmu.Games/Game.cs#L207)

### Personal storage

The warehouse route owns type 26 contracts for one map visit. Cancellation and travel clear the active ID. The local model uses one 72-slot page per character. Money transfers update the character and vault balances in one immediate SQLite transaction. Item moves share inventory ownership and slot checks. Splitting creates a new instance and preserves its attributes. Explicit quantities can merge plain matching items when at least one stack holds multiple units. Sorting compacts by template, descending enchantment, binding and instance ID. This is a deterministic local rule.

## Local Gameplay Rules

The server keys world presence, NPCs, drops, and broadcasts by world space. A solo zone receives a fresh space on each visit. The player retains persisted quest progress and location. The space restores its current encounter phase from the active quest step and retires its NPCs when a player leaves or changes phase.

The explicit catalog in `TERA_GAME_DATA_PATH` loads the same normalized tables as the cache. Use `quests.json` for original definitions. A quest can carry a `StartArea` with a polygon fence and vertical bounds. Set task `Kind` to 9 for a movie with `MovieId` or 10 for teleport with `Destination`. A `Teleport` commits the step and location together. `EncounterSpawns` entries carry an NPC pair, a position, an optional delay in milliseconds, and an optional boss flag. Mark a kill task with `ShareKills` to accept party credit within the configured range. Tasks with unknown types remain at their current step.

Use `player_skills.json` for explicit `CooldownGroup`, `SharedCooldownMs`, `DamageMultiplier`, and `Projectile` settings. A projectile specifies `Speed`, `Range`, and `Radius` in world units, with optional `LaunchDelayMs` and `VisualSkillId`. The server sends its launch, evaluates the path against visible monsters in the same world space, and sends the matching end. Impact areas support `MaxTargets`. Individual `Impacts` have their own damage multipliers.

The GF server uses the world rules compiled from [assets/world](../assets/world/README.md). For experiments, set `TERA_WORLD_CONTENT_PATH` or create `data/world_content.local.json`. The explicit path takes precedence. Either file replaces the entire embedded world on restart. Rebuild after regenerating embedded tables.

| World content field | Contents |
| :--- | :--- |
| `NpcPhases` | NPC pair, optional shape guard, and independent `Appear` and `Hide` quest/task points. Task zero means quest completion. `HideAfterTask` keeps the actor visible through the named task. The server evaluates the phase for each character. |
| `NpcPlacements` | Fallback positions per NPC and world zone. The catalog retains an available GF placement. |
| `WorkVisuals` | Optional NPC contact alias for a work-object template. The same range and preparation checks apply to both interaction paths. |
| `WorkEffects` | Exact work template, owning quest, and task window. Supports a teleport ID, departure script, fixed item grants, and weighted outcomes with NPC spawns or area abnormalities. |
| `Teleports` | Teleport ID, zone, position, and optional packed heading. GF coordinates take precedence when present. A quest position can fill missing coordinates for a declared teleport when its zone matches. |
| `InstanceQuests` | A quest, its prerequisite, solo entrance and start territory, plus task-specific movement areas, encounter spawns, movies and exit destinations. The server restores eligible quests and phases at world entry. |
| `NpcPerceptions` | An optional shape guard and the alert and view radii and angles, aggression flag, and leash. Imports apply a template profile when its matching placements agree. |

### Server environment variables

| Variable | Purpose |
| :--- | :--- |
| `TERA_PORT`, `TERA_STATUS_PORT` | Game port (default 7801) and status/GM bridge port (default 7802). The portal also reads `TERA_PORT` unless `TERA_GAME_PORT` is set. |
| `TERA_LOG` | Log filter, default `info` (for example `info,combat=debug,npc=debug`). Managed server output goes to `data/rust_server.log`. |
| `TERA_GAME_DATA_PATH` | Runtime catalog directory, default `data/game_data`. The launcher only generates its default catalog. Point the Runtime catalog option at an existing catalog in the current format to use a custom path. |
| `TERA_DB_PATH` | SQLite database, default `data/tera.db`. |
| `TERA_IDENTIFY_GEAR` | `1` lets all gear draw its options at once and identifies stored gear at the start, for clients in which the option window does not work. |
| `TERA_SMALL_PARTIES` | `1` lets parties that are not full, and lone players, enter the dungeons of the matching window at once and with any roles. In the launcher: "Small parties in dungeons". |
| `TERA_FULL_BATTLEGROUNDS` | `1` begins battleground matches with full teams only. Without it teams of the same size but smaller, down to one against one, fight after a minute of waiting. In the launcher: "Full teams in battlegrounds". |
| `TERA_NO_GUILD_EMBLEMS` | `1` stops guild masters from uploading emblems; those that are there stay. In the launcher: "No guild emblems". |
| `TERA_SOLO_ZONES` | Comma-separated zone IDs that get a private world instance per visit. |
| `TERA_WORLD_CONTENT_PATH` | JSON file with NPC phases, fallback placements, work effects, visual bindings and teleport destinations; replaces the tables and corrections. |
| `TERA_GAMEPLAY_RULES_PATH` | JSON file with storefronts, gathering nodes, quest actors and other local rules (below). |
| `TERA_FALLBACK_USAGE_PATH` | Runtime fallback report, default `data/fallback_usage.json`, refreshed every 30 seconds and at shutdown. |
| `TERA_PACKET_TRACE_PATH` | Writes a TSV trace of every packet for desktop investigations. |
| `TERA_TRACE_WORK_TRAVEL` | `1` logs the interval between a work-object departure script and the topology load. |
| `TERA_PROFILE_PATH` | Enables the named-scope profiler ([Profiling](PROFILING.md)). |
| `TERA_SERVER_EXE`, `TERA_CLIENT_EXE` | Launcher overrides for the server executable and the client path. |

### Gameplay rules file

`TERA_GAMEPLAY_RULES_PATH` names a JSON file like this one; the values only illustrate the format, so configure positions, templates and items from your local catalog.

```json
{
  "Storefronts": [{
    "Name": "Local Supplies",
    "ZoneId": 5,
    "Position": [100.0, 200.0, 300.0],
    "Radius": 250.0,
    "Npc": {"HuntingZoneId": 9, "TemplateId": 90},
    "Offers": [{"ItemId": 900001, "BuyPrice": 600, "SellPrice": 40}]
  }],
  "GatheringNodes": [{
    "Id": 1,
    "TemplateId": 91,
    "Position": {"ZoneId": 5, "X": 150.0, "Y": 200.0, "Z": 300.0},
    "Reward": {"ItemId": 900002, "Amount": 2},
    "PrepareMs": 3000,
    "RespawnMs": 30000
  }],
  "QuestActors": [{
    "Name": "Stepstone Guide",
    "Template": {"HuntingZoneId": 9, "TemplateId": 93},
    "Position": {"ZoneId": 5, "X": 170.0, "Y": 200.0, "Z": 300.0},
    "Radius": 300.0,
    "DialogueTextId": 0,
    "Services": ["Banker", "SkillTrainer"]
  }]
}
```

An omitted or zero storefront price disables that direction; an `Npc` lets players open the storefront by talking to that actor. A gathering node's stable `Id` keys each character's cooldown.

### World-content tables

`openingQuests` binds a zone to its fresh-character quest and optional intro movie. `workHeadings` binds a work-object template and exact catalog position to its wire heading.

[`assets/world`](../assets/world/README.md) stores the world-content rules as compact TSV tables compiled into `tera-datacenter`: one table per section and a child table per list of objects, with the per-NPC perception, wandering and combat AI sections split into shared profiles and an NPC-to-profile map (645 KB instead of 10.9 MB of JSON). `tera-datacenter world-tables --check` proves the tables rebuild the same document. A local `data/world_content.local.json` file, when present, overrides the embedded tables at startup for experiments.

After an interaction credits its work objective, Rust selects at most one outcome in the declared order. Any remaining probability produces no effect. NPCs use the catalog template and appear at a sampled offset from the work object in its world instance. Living NPCs already created by the same object placement count toward the requested total. Defeated work NPCs are removed and can appear on a later successful interaction. Placement currently uses the work object's height, pending terrain and collision validation.

An area abnormality applies to living characters within its horizontal radius in the same world instance. Recipients recheck their position before applying it, and topology changes discard queued effects from the previous visit. The Rust abnormality lifecycle sends begin, refresh and end packets using the catalog duration, applies stat modifiers through the stat sheet and runs periodic HP, MP and stamina effects.

In an original normalized catalog, `work_objects.json` can still declare `StartScriptId`, `EndScriptId`, and an explicit `Destination`. Authors can provide the visual actor's position in `spawns.tsv` and its phase independently in `npcs.tsv` or the server configuration.

`TERA_GAMEPLAY_RULES_PATH` accepts a JSON object with optional fields. Prices use integer game currency and times use milliseconds.

| Field | Contents |
| :--- | :--- |
| `RequiredExperience` | Object keyed by current level with XP required for the next level. |
| `Npcs` | Entries with a `Npc` pair of `HuntingZoneId` and `TemplateId`. `Behavior` supports aggression, attack and leash ranges, respawn time, and ordered attack choices with health, range and cooldown conditions. `Loot` accepts item IDs, amount ranges, and chance in basis points. |
| `PrivateLoot`, `LootReservationMs` | Drops are visible and claimable by the killer during that zone visit by default. Set `PrivateLoot` to `false` for zone-visible drops. `LootReservationMs` controls the killer's exclusive pickup window for those public drops. |
| `PartyCreditRange` | Distance within which party members earn shared kill credit. |
| `NavigationBlockers` | Top-down rectangular obstacles with `ZoneId`, `MinX`, `MinY`, `MaxX`, and `MaxY`. NPC movement can route around these rectangles. |
| `GatheringNodes` | Unique node `Id`, collection `TemplateId`, `Position`, material `Reward` (`ItemId` and `Amount`), and `RespawnMs`. The cooldown is per character. |
| `QuestActors` | NPC `Name`, `Template`, `Position`, interaction `Radius`, optional `DialogueTextId`, and optional `Services` (`Banker`, `SkillTrainer`). Quest offers, task contacts and reward groups come from normalized `quests.json`. |
| `Recipes`, `Vendors` | Recipe inputs, outputs and level requirements. Vendors pair nearby NPCs with buy and sell prices. |
| `ReviveLocations` | Maps a zone to a configured revive destination. |

Configured quest actors open native quest dialogs, the banker opens the warehouse contract, and the skill trainer opens the learning window (contract 27). Balances, inventory, gathering cooldowns, quest state, rewards and seller proceeds persist in SQLite.

Ambient critters have no default drops. A per-template `Loot` rule can give them an explicit drop table.

## Quest event persistence

The first matching transition opens an immediate transaction. Each transition uses a savepoint so a rejected credit can be skipped. Errors during the event roll back prior credits. The server records step awards in the XP ledger after commit. Delivery to the client is separate from the database commit.
