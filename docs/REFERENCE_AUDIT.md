# Coverage audit: inventory, questing and combat

This audit reviews the Rust server against the GF `115.02` client data and protocol opcodes for inventory, questing and combat. Machine-specific notes stay in the gitignored `docs/LOCAL_NOTES.md`.

## Method

- The GF opcode table defines 408 client packet types that the Rust handler registry does not yet route. Most belong to systems outside this audit (servants, vendor trade, cards, battlegrounds, guilds).
- The Rust handler registry in `crates/server/src/handlers.rs` was compared against that list for the three areas.
- Quest coverage comes from `unsupported_quests.json` in the generated catalog. That file lists every quest task the extractor cannot map to a supported kind.
- Player skill coverage comes from the `type` of every `SkillData` row in the GF DataCenter.

## Fixed in this pass (2026-12-04)

| Area | Change |
| --- | --- |
| Combat | `C_CAN_LOCKON_TARGET` returns `S_CAN_LOCKON_TARGET`. It accepts a visible living enemy, or a player in the same space, once per target. `C_CANCEL_LOCKON_TARGET` drops the target. `C_START_TARGETED_SKILL` hits every accepted target, including those outside the area radius. Before this, lock-on skills (`movingSkill` such as Arrow Shower) received no answer and hit only their first target. |
| Inventory | `C_STORE_BUY_DEL_BASKET` and `C_STORE_SELL_DEL_BASKET` take the amount from the newest basket lines of that item. Before this, items could not be removed from a merchant basket. |
| Questing | Kill objectives capped their progress at 1, so 701 kill tasks needing more than one kill could not complete. Each objective now counts up to its required number. |
| Questing | Hunt-and-deliver tasks (`사냥전달Task`, 526 tasks) are supported. Kills of the listed monsters grant the quest item. Once the count is complete, the task waits for the delivery NPC. `assets/game/quest/hunt_credit.tsv` configures per-monster chances below 100 % (571 rows). Quests with an unsupported task dropped from 1,501 to 1,101 of 2,591. |

## Remaining gaps

### Questing

The regenerated catalog supports repeat hunts (313 tasks), gather-and-deliver (164), item-use conditions (71), skill-learning conditions (11), granted-item visits (193) and branches (84 tasks in 79 quests). The branch table stores numeric links, weights and GF localization keys. The extractor checks the quest and task IDs, contact NPC, option count and forward paths. It withholds 44 branch quests with incomplete paths and ten gather-and-deliver quests with missing placements.

Remaining task families include timed or multi-node gathering, unsupported conditions, movies and travel outside the world-content overlay and hunts with extra progress conditions or multiple items.

- `C_SHOW_QUEST_INFO_DIALOG` is not routed (opens the quest dialog for quests started from items or the guide).
- `C_ROLLBACK_QUEST` is not routed. It accepts the server's offer (contract 48, on entering a dungeon) to repeat a failed task; the client data does not name the step to return to.

### Combat

- `C_CANCEL_REVIVE` returns to the ordinary death panel in the encrypted fixture. The GF desktop panel still needs verification.
- The GF writers for `C_NOTIFY_LOCATION_IN_REACTION` and `C_UPDATE_REACTION_POS` are mapped. The server needs authoritative reaction state and movement bounds before routing them.
- `C_REQUEST_ABNORMALITY_TOOLTIP_VALUE` returns the catalogued values of active visible player effects. Dynamic values and GF desktop rendering remain open.
- Lock-on accepts any visible player for supportive skills; it should also check the skill's target relation so an enemy lock-on refuses a player.
- `Precondition` abnormality redirects (`AddAbnormalityConnectSkill`, such as the Brawler's `20111`) are not implemented.
- Player skill types without dedicated handling include `catchBack`, `capture`, `shortTel`, `drain`, `stone`, `bulldozer`, `transform`, `positionswap` and `inversecapture`. They run through the generic action path.

### Inventory

- Warehouse sorting and moves (`C_WAREHOUSE_AUTO_SORT`, `C_MOVE_WARE_POS`) were verified on the first 72-slot GF personal page. Exact ordering and other pages remain unverified.
- `C_EXPAND_INVEN_POCKET` and `C_SET_INVEN_POCKET_GET_FILTER` are not routed.
- Equipment presets, binding and unbinding, and item combining are not routed.
- Dismantling (`C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT` and its update, delete, start and commit requests) runs in encrypted tests. Crystals in sockets and running players are not refused.

## Next steps

1. Verify the newly supported quest tasks and revive cancellation on the GF desktop.
2. Implement server-issued reactions and bounded position updates. Verify abnormality tooltip rendering and dynamic values.
3. Verify GF warehouse requests and sort order. Implement dismantling, pocket expansion, presets, binding and combining.
3. Verify the warehouse sort order. Check dismantling on the GF desktop. Implement pocket expansion, presets, binding, combining and repair.
