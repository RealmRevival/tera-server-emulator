# Session Handoff

## Latest changes

- **Aldrey sale basket (GF 115.02)**. Three separate selections quoted 90 silver. Removing the middle stack and adding it again on the same contract restored the quote. After switching windows, left-click an empty inventory slot before the next right-click and distinguish an unexpected removal request from a rejected addition.

- **2026-12-21 asset pipeline cleanup**: Removed offline import modules and consolidated world/gameplay tables in `assets/game` and `assets/world`. Standardized comments and documentation across crates, schemas, and docs.
- **2026-12-19 world geometry & movement (#63, `tera-datacenter terrain`, `game::terrain`, `state/world/speed_check.rs`, `area/fall_teleport.tsv`)**: Client map packages (`S1Game/CookedPC/Art_Data/Maps/**.gmp`, UE3 897/17, LZO chunks) are extracted into `terrain/` (28 continents) and `collision/` (266 continents, 910,502 static-mesh placements) with lazy per-continent loading. Walks advance in 15-unit steps (climb 15, drop 50 unless knockback/dash, headroom 50, arrival within 16); blocked chases fall back to bounded A* and return home after 3 failed searches. Player reports keep client authority with position-gap logging, floor height snapping, floating-island fall recall (continents 2000 and 2050), and sustained speed checks (`TERA_MOVEMENT_CHECKS=0` disables).
- **2026-12-19 combat & skills (#52–#62, catalog formats 48–50)**:
  - Warrior Edge (`combat/skills/edge_gain.tsv`, cap 10, spent by Scythe category 161, cleared on leaving combat).
  - Player summons (`combat/skills/player_summons.tsv`, `npcs/player_summons.rs`, `SummonCommand` attack/follow/standby, decoy aggro, owner abnormality).
  - Dash (`S_INSTANT_DASH`, `dashRedirectSkill`) and catch-back (`S_INSTANT_MOVE` behind target) skills.
  - Abnormality stacks (`combat/abnormality_max_stacks.tsv`) and on-hit MP restoration (`combat/skills/mp_on_hit.tsv`).
  - Skill cancel fixes (`moveCancelStartTime`, `rearCancelStartTime`, `MoveInvincible` stage cap, zero-power targeting handling).
- **2026-12-18–19 social, dungeons & world systems (catalog formats 46–47)**:
  - Party dice rolls (`state/party/rolls.rs`, `S_ASK_BIDDING_RARE_ITEM`, `/roll`) and party board / LFG (`state/party/board.rs`).
  - Dungeon entries (`services/dungeons.tsv`), daily limits, item-level checks (`progression/item_levels.tsv`), and dungeon clears (`services/dungeon_clears.tsv`).
  - Dynamic geometry (`assets/world/geo`, `npcs/geo.rs`: doors, auto/called shuttles, climbing, player signs).
  - Escort (`호위Task`), defence (`수호Task`), and enchant-attempt (`조건Task`) quest tasks.
  - 118 GM commands (`/@command` / `@command`, `assets/gm/commands.tsv`) across character, world, items, NPC, dungeon, achievement, and quest categories.
  - World merchant menus (`services/merchant_items.tsv`), private chat channels, saved teleport positions, and teleport offers (`/@summonParty`, `/@goto`).
  - NPC aggro weights, clan/party aggro sharing, anger mode (`combat/npc/anger.tsv`), multi-pattern AI phases, `activeRotate`, `dynamicSpawn` summons, and expanded dungeon event triggers/gauges.

## Pending desktop checks

- World geometry & movement: NPCs on stairs/slopes, chases around buildings, knockbacks off ledges, and normal running under the speed check.
- Combat: Warrior Edge gauge + Scythe, player summons (spawn, attack, 20 s despawn), Charging Slash dash + redirect, Backstab catch-back, Leaping Strike / Rising Fury / Blade Draw cancels, and enrage / AngerMode AI.
- Social & services: party dice rolls, `/lfg` party board, bank deposits/withdrawals/gold transfer, Aldrey merchant menu (`827:206`), private chat channels, and dungeon doors/shuttles.
- Quests & Stepstone Isle: escort follower visibility, Flare Gun in World Tree Shrine (`S_ENABLE_DISABLE_SELLABLE_ITEM_LIST`, #33), turn-in popups (#18), Anya/Zo-Zo departure (#21), Shadetree speech (#24), Emun's letter (#29), Bertell (#30), Deplen pose (#32), and Stepstone XP totals (#28, `TERA_XP_TRACE_PATH=data/xp.tsv`).

## Runtime & workspace notes

- `tera-server` listens on `127.0.0.1:7801` (status port `7802`); `tera-portal` serves the HTTP portal.
- Gameplay and world tables are compiled in from `assets/game` and `assets/world`. A local `data/world_content.local.json` file, when present, overrides the embedded world tables at startup.
- [DataCenter coverage](DATASHEETS.md) tracks client DataCenter extraction and runtime projections.
- [Playtest register](manual/README.md) links indexed names to the manual checklist; only desktop testers mark checkboxes.
- Keep this file at or under 200 lines. Older sessions live in git history (and locally in gitignored `docs/SESSION_HISTORY.local.md`).
