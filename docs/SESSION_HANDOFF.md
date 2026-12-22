# Session Handoff

## Latest changes

- **2026-12-22 sending mail and client packet layouts (catalog format 52, run `build-catalog` again; terrain, collision and paths stay valid)**: Players send letters and one attached item (`handlers/mail.rs`: contract 8, `C_SET_SEND_PARCEL_ITEM`, `C_SEND_PARCEL`); an online recipient gets `S_PARCEL_READ_RECV_STATUS`. Untradable (`ItemData@tradable`), bound and enchanted items are refused. Money, cash on delivery and the window's own answers (`S_SET_SEND_PARCEL_ITEM`) have no known layout; the mailbox limit of 100 is an emulator choice. The client's own packet writers corrected four requests: `C_STORE_SELL_ADD_BASKET` carries a list of stacks, `C_REPLY_TELEPORT` and `C_SPAWN_BUILD_OBJECT` start with the 8-byte send counter and checksum, `C_DUNGEON_CLEAR_COUNT_LIST` has a server ID. On desktop, check selling to a merchant, accepting a summon, placing a sign, and mailing an item.
- **2026-12-22 line of sight and anger rates**: NPCs notice, weigh and receive shared aggro only for players no wall or hill hides (`Ground::sees`); blocking volumes and hidden boxes stop movement but not sight, so the collision files carry a flag (`COL2`: run `terrain` again, the path graphs stay valid). 2,775 templates gather anger at their own rate per HP third (`combat/npc/anger_rates.tsv`), 1,705 of them never. Still open for want of packet layouts: guild creation and joining, trade, duels. On desktop, check that monsters behind walls stay calm.
- **2026-12-22 fall damage and friend groups**: A fall (move types 2 and 10) hurts on landing: past 400 units, each further 30 cost 3% of the maximum HP, up to death; water, shuttles, reactions and skills break it. Friend groups (`C_ADD/EDIT/DELETE_FRIEND_GROUP`), the description (`C_UPDATE_MY_DESCRIPTION`) and the patch 101 friend list layout, with online states in `S_UPDATE_FRIEND_INFO`, replace the older list that carried the state itself. Trades and duels stay blocked: their contract types or layouts are unknown. On desktop, check a long jump, and the friend window with a group.
- **2026-12-22 collision bodies and path graphs (`terrain/collision.rs`, `terrain/ground.rs`, `terrain/paths.rs`, `game::terrain`, `npcs/obstacles.rs`; catalog format 51)**:
  - Meshes stop movement with their simplified body (`BodySetup` hulls, boxes, spheres, capsules); a mesh without one (grass, waterfalls) stops nothing, and only `UseSimpleBoxCollision=false` uses the triangles. `Orca_Temple` ships no bodies and uses triangles (`BODILESS_MAPS`). Blocking volumes (invisible walls and floors) count, except those for fliers only. Open sheets are two-sided; closed solids decide what is inside.
  - An area's packages come from the client: its `_P` package, the levels it streams in (names carry an instance number) and the tiles of its zones (`AreaList`). Super-low copies, sounds, voids and script-swapped black boxes are left out, and an area counts only inside its own zones. Any surface facing up is a floor; the climb limit keeps walks off slopes. **Geometry extracted earlier is wrong: run `terrain` (30 s) and `paths` again.**
  - Checked against 132,598 known walkable points in 200 areas: 94.2% have a standable floor within 16 units (98.0% in the median area). What is left is mostly maps that differ in this client (`Rucmia`, `FDI_Core`, `Velik_Palace_DG_P_Scene`, `Lilith_DarkTown`). The maps hold no BSP geometry; SpeedTree trunks do not block.
  - `tera-datacenter paths --catalog data/game_data [--continent ID] [--jobs N]` builds a path graph per continent into `paths/` (under a minute for the largest). A node per open 128-unit block, more near obstacles, one link per 45° octant. Chases walk straight, else search the graph (up to 8 nodes within 256 units at each end, A*, cached results), else the old grid search where no graph exists. The rules sit in the datacenter crate, shared by the server and the generator.
  - Knockbacks and dashes stop at object NPCs (`isObjectNpc` with `cannotPassThrough`); knockback landings are settled when the reaction starts. Positions reported during an action need a floor in reach. A player falling from a floating island is recalled at the predicted crossing (600 u/s, 3 to 7 s) even if reports stop.
  - `arise-geometry` (tera-arise) documents a compatible cell-volume and path-node layout; its data files carry no license and are not used.
  - On desktop, check chases around buildings and trees, that monsters no longer stop at leaves, and knockbacks into barricades.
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
