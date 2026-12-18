# Project audit (2026-12-05)

A review of code structure, data layout, tooling and documentation, with proposed refactors in priority order. Figures were measured on commit `dbf7bc0`.

## Snapshot

| Crate | Lines | Files | Largest file |
| --- | ---: | ---: | --- |
| `server` | 22,221 | 58 | `combat.rs` (2,017) |
| `datacenter` | 15,557 | 37 | `cache.rs` (1,892) |
| `database` | 2,686 | 9 | `services.rs` (701) |
| `codegen` | 2,135 | 4 | `datasheets.rs` (984) |
| `launcher` | 1,724 | 8 | `main.rs` (527) |
| `assets` | 803 | 2 | `lib.rs` |
| `protocol` | 660 | 5 | |
| `profile`, `crypto`, `portal` | 626 | 3 | |

112 workspace tests pass, Clippy is clean with `-D warnings`, and CI checks formatting, then runs tests (which link every binary), Clippy and the generated progress block in parallel.

## 1. World content as compact tracked tables (high value) — done 2026-12-05

Implemented as [`assets/world`](../assets/world/README.md): 645 KB of normalized tables compiled into the server, regenerated with `import-world-content --tables`.


`data/world_content.local.json` is 10.9 MB of generated JSON that only exists on the machine that ran `import-world-content` with the historical datasheets. A fresh clone runs without NPC skills, aggro, wandering, quest phases or the restored quest tasks, so the public repository cannot reproduce the world the README describes.

The bulk is heavily duplicated per NPC:

| Section | Rows | Unique profiles | Compact JSON |
| --- | ---: | ---: | ---: |
| `npcRandomMoves` | 14,231 | 603 | 2.8 MB |
| `npcCombatAi` | 4,675 | 1,007 | 1.6 MB |
| `npcPerceptions` | 6,964 | 629 | 1.3 MB |
| `npcPhases` | 1,014 | | 0.13 MB |
| `npcPlacements` | 764 | | 0.10 MB |
| others | 404 | | 0.05 MB |

Implemented in [assets/world](../assets/world/README.md). The importer merges curated TSV inputs during regeneration. The server also accepts a complete local JSON replacement.

Repository policy allows curated, compact gameplay tables taken from publicly available datasheets and forbids raw dumps. Normalized per-NPC tables fit the first; the 10.9 MB JSON is closer to the second. This is the owner's call before anything is committed.

## 2. Server structure (high value)

- **Done 2026-12-05:** `combat/` (`skills`, `hits`, `loot`, `revive`), `dialog/` (`world_npcs`, `quest_flow`), `world/` (`Visit` methods in `stats`, `abnormalities`, `presence`, `movement`, `settings`) and `datacenter` `cache/` (`load`, `world_content`, `journal`, `quests`, `skills`, `services`). No file in these modules exceeds 820 lines. `Visit` keeps its fields; its subsystems were already separate types.
- **`Visit` is a god object** (28 fields in `world.rs`): vitals, abnormalities, combat, dialogs, gathering, merchant, work objects, companions and online-state mirroring. Split it into components owned by `Visit` (`Vitals`, `Abnormalities`, `CompanionState`) with their own methods, so `world.rs` keeps session identity and topology only.
- **`combat.rs` (2,017 lines)** mixes skill resolution, cooldowns, connections, hit scheduling, loot and revive. Split into `combat/skills.rs` (cast and connections), `combat/hits.rs` (impacts and targets), `combat/cooldowns.rs`, `combat/loot.rs` and `combat/revive.rs`.
- **`dialog.rs` (1,436 lines)** holds NPC dialogs, quest acceptance, completion, rewards and marker reconciliation. Move acceptance, completion and rewards to `quests/` next to `journal.rs` and `effects.rs`; keep `dialog.rs` for the dialog protocol.
- **Done 2026-12-05:** the session loop helper (`after_world_change`) and the shared journal read (`quests::load_journal`, `quests::sync_world`) below.
- **The session loop** (`session/dispatch.rs`) repeats "refresh markers, sync collections, sync world NPCs, mirror visible NPCs" after five different timers. A single `after_world_change(active)` helper removes the copies and the risk of one branch forgetting a step.
- **Repeated journal reads**: 21 places load `quest_journal(owner)` through the blocking pool, often several times per request. A per-request snapshot passed down, or a journal cache on `Visit` invalidated by writes, would cut database round trips.
- **Database access**: one `Mutex<Store>` behind `spawn_blocking` serializes all players. Fine for LAN; for more players move to a small connection pool (`r2d2_sqlite` or one connection per session) with WAL already enabled.

## 3. Catalog structure (medium value)

- **`RuntimeCatalog` (`cache.rs`, 1,892 lines, 77 public functions)** loads every table, applies world content and answers queries. Split loading (`cache/load.rs`), world-content application (`cache/world_content.rs`, today about 300 lines inside `load_world_content`) and per-domain query impls (`quests`, `items`, `npcs`).
- `runtime_extraction/quests.rs` (1,333 lines) and `world_content_import.rs` (1,066 lines) are next in line for the same treatment.

## 4. Robustness and observability (medium value)

- **Done 2026-12-05:** `tracing` with `TERA_LOG` and `parking_lot` mutexes in the server. `tempfile` stays a normal dependency: the fallback and timing reports write through it.
- **Logging**: the server prints with 17 `eprintln!` calls and has no levels or targets. Adopting `tracing` with an env filter (`TERA_LOG=combat=debug`) keeps the combat and NPC diagnostics but lets them be turned off.
- **Panics**: 172 `unwrap()` calls outside tests in the server, 53 of them `lock().unwrap()` on `std::sync::Mutex`. A poisoned lock takes the whole server down. Switch the shared state to `parking_lot::Mutex` (no poisoning) and review the remaining unwraps on network input paths.
- **Hard-coded content IDs** remain in server code (`HEALTH_POTION_ID`, `MANA_POTION_ID`, the safe village position, `GOLD_ITEM_ID`). `docs/GENERALIZATION.md` already plans to move them to catalog data or `assets/game/combat/constants.tsv`.
- `tempfile` is a normal dependency of `tera-server` but only tests, the tick benchmark and diagnostics use it; move it to `[dev-dependencies]` or gate the diagnostic writer.

## 5. Tests (medium value)

- Done 2026-12-05: combat tests split into `skills`, `npc_ai`, `world_content`, `services` and `combat`; quest tests moved from `world_interactions` to `quest_world`; one `TestClient::receive_next` replaces the two copies. The catalog fixture builder is still open.
- `tests/combat.rs` (1,862 lines) and `tests/world_interactions.rs` (1,196) are long; split by feature (skills, connections, NPC AI, loot).
- `receive_next` is duplicated in two test modules; move it to `TestClient` next to the new `read`.
- Several tests build catalog fixtures from inline JSON strings. A small builder (`CatalogFixture::new().quest(...).skill(...)`) would shorten them and keep field names checked by the compiler.

## 6. Documentation (medium value)

- Done 2026-12-05: `docs/SESSION_HANDOFF.md` (was 932 lines) is capped at 200 lines; older sessions stay in git history and the gitignored `docs/SESSION_HISTORY.local.md`.
- Done 2026-12-05: the C#-era verification logs left `STATUS.md`; remaining mentions are marked as historical.
- `ARCHITECTURE.md` and `STATUS.md` still describe the retired C# baseline in several paragraphs (20 references). Rewrite them as Rust-only and move the parity history to `docs/history/`.
- `docs/OPCODE_REGISTRY.md` (2,446 lines) is generated and fine.

## 7. Local workspace (low effort, local only)

`data/` holds 62 GB in 194 entries, 112 of them backups, probes and smoke runs. The largest are `client-dump` (15.4 GB, keep), `p0-final-*` (10.1 GB), two full DataCenter extractions of 9.2 GB each (`extracted-115` and `extract-v3-release-*`), `skilldata-sheet` (5.6 GB) and twelve `game_data.*` catalog backups (0.2 GB each). Keeping one extraction, the current catalog plus one backup, and deleting the probe directories would free about 35 GB. Nothing in `data/` is tracked.

Done 2026-12-05: 177 probe, smoke, repeat, backup and duplicate-extraction entries were deleted (62 GB to 26 GB), keeping `client-dump`, `extracted-115`, `game_data` plus one backup, the database, configs and research folders. The empty `crates/style` was removed.

## 8. Protocol and features (tracked elsewhere)

- `C_ADMIN` has no schema or handler; the historical console's `/@` lines may arrive through it.
- 278 quests need new task kinds (condition, branch, PC move, escort, dungeon event, Dark Rift).
- GM commands: 112 of 513 implemented (historical console keywords only).

## Suggested order

1. World content as compact tracked tables (after the policy decision).
2. Session loop helper and journal snapshot (small, removes duplication in the hottest path).
3. `tracing` and `parking_lot` (mechanical, low risk).
4. Split `combat.rs`, `dialog.rs` and `Visit`.
5. Split `RuntimeCatalog` loading and world-content application.
6. Documentation rotation and C# cleanup.
7. Local `data/` cleanup (manual, by the owner).
