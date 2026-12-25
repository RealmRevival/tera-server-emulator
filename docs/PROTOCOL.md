# TERA GF 115.02 Network & Launcher Protocol

## Class Enhancement

The GF tables link 16 class choices to 16 effects. Ten change skill IDs and six change icons. Each effect lists 1,000,000 copper and one material. A line index, an effect ID and a sort order in the data do not establish the order or meaning of the three integers in `ClassEnhanceSkillEntry`. The server still returns an empty list. The local store models an open line with no choice, one selected effect or Innate Power. These are storage states only. The client text suggests that enabling Innate Power can affect several selections. Do not serialize these states as packet fields without independent evidence. The open, update and line passive exchanges need separate evidence before any charge or skill change.

### GF 115.02 list framing and UI evidence

- Observed in 12 distinct desktop trace files after deduplication: 14 requests for `C_CLASS_ENHANCE_SKILL_LIST`, each four bytes including the header. There is no payload or stamp. No open, update or passive request was found in that sample.
- The GF reader described in commit `b68ca380` and the Rust linked-list writer agree on the shape of `S_CLASS_ENHANCE_SKILL_LIST`. Offsets below are from the start of the frame. The emulator writes a 16-bit count at 4 and first-row offset at 6. Both are zero for an empty list. Each contiguous row occupies 16 bytes: two 16-bit offsets (self and next), then three 32-bit words. The last next offset is zero. A synthetic two-row test uses offsets 8 and 24. No populated retail response was observed.
- Static SkillWindow UI metadata: the list model exposes an ID, an image path and learned and activated states. Selection passes an ID to the game. The skill action and passive button callbacks have no explicit parameters. The passive display receives a name, image path, activation state and availability. These are UI arguments. They do not determine the wire field order, types, or whether the native game sends a counter.
- Unmapped: both directions of `OPEN_CLASS_ENHANCE_LINE`, `UPDATE_CLASS_ENHANCE_SKILL`, and `ENABLE_CLASS_ENHANCE_LINE_PASSIVE`, plus `S_UPDATE_CLASS_ENHANCE_STATE`. Compare one selection, one unlock, one change on the same line and one passive toggle separately. An emulator trace can establish request bytes only when the client sends them. Server replies from this emulator cannot establish retail semantics.

## Instance matching (2026-12-23)

Read from the client's writers and handlers; no desktop run has confirmed it. Layouts are in `schemas/matching.prot`.

- The window opens with `C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST` (4 bytes). An entry of `S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST` has 52 bytes: arrays of queued roles, of the members who may not enter and of something unknown, the dungeon at 16, status at 21 (-1 open, 3 closed at this hour, 4 a member may not), seconds until it closes, adventure coins at 30, whether it is matched without roles at 35, and entries and entries left of the day and the week from 36 on. The bytes at 20, 29 and 34 are unknown. The byte at 10 of the packet shows the tab for solo dungeons.
- `C_MATCH_ADD`: contents (21 bytes: dungeon, type 0, difficulty, whether the player wants to lead, free of roles) and members with their roles (0 tank, 1 damage, 2 healer). The byte at 12 asks for more members for a matched party.
- A matched party is a roster with `InstanceMatching`. The client compares its members with `MemberLimit`: a full party is "matched", another one may recruit. `S_SYS_PARTY_INFO` gives the roles.
- `S_FIN_INTER_PARTY_MATCH` asks "Enter now" or "Enter later" for five minutes. Only "Enter now" is sent (`C_ENTER_DUNGEON`, 9 bytes). Afterwards the client does not ask again until `S_ENTER_DUNGEON_POP_UP_REOPEN`. The question needs a matched party and does not show while its request is still queued.
- `S_ADD_INTER_PARTY_MATCH_POOL` tells the members what they wait for (24 bytes: members, dungeon, type, difficulty, free of roles; a member has 17: server, player, wants to lead, role). `C_MATCH_DEL` and `S_DEL_INTER_PARTY_MATCH_POOL` take entries of 20 bytes off again.
- `S_ASK_INTER_PARTY_MAKE` of type 0 (dungeon, question, type and a number the client does not read) asks somebody who waits, and is not matched yet, to join a dungeon in progress; type 1 is for battlegrounds. `C_REPLY_INTER_PARTY_MAKE` has 9 bytes: question and yes or no.
- `S_SHOW_DUNGEON_RETRY_UI` (20 bytes): kind of retry, price in copper (64-bit at 8), uses so far. The client takes the limit and the items it shows from its own data. `C_REVIVE_NOW` of type 6 accepts, `C_CANCEL_DUNGEON_RETRY` (4 bytes) declines.
- Ace dungeons: `C_REQUEST_DUNGEON_WORK_LIST` (4 bytes) asks for `S_DUNGEON_WORK_LIST`, whose number at 8 is the medals. `C_DUNGEON_WORK_ENTER` has the tasks, the dungeon at 8 and a byte for random tasks, which come without a list. `S_DUNGEON_WORK_ENTER` opens the window inside, `S_DUNGEON_WORK_UPDATE` (16 bytes) sets the value of a task, and `S_DUNGEON_WORK_RESULT` closes with task, grade, value and medals; a sum of 0 at 12 shows a failure. `C_DUNGEON_WORK_LEAVE` has 4 bytes. `C_VIEW_DUNGEONWORK_STORE` (4 bytes) opens the shop for the medals with contract 80; its requests are those of the shops for points, and its goods have 16 bytes (item, price, grade) without limits.
- **Unknown:** the number behind the array of `S_ADD_INTER_PARTY_MATCH_POOL`, which the client skips; `S_MATCH_PROGRESS` (32 bytes per dungeon, three numbers at 20) and `S_MATCH_POOL_INFO`, which are not sent.

## Battlegrounds (2026-12-24)

Read from the client's writers and handlers; no desktop run has confirmed it. Layouts are in `schemas/battlegrounds.prot`.

- The window opens with `C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST` (4 bytes) and shows nothing without the answer: 36 bytes for each battleground and 12 for each rating. Status -1 is open, 2 closed at this hour, 3 no entries left, 4 a member may not. Type is the kind of battleground: 0 pyres, 3 rounds, 4 anchorstone, 5 free fight, 6 sites.
- Requests and the queue use the packets of instance matching with type 1.
- `S_BATTLE_FIELD_ENTRANCE_INFO` (8 bytes) asks "Enter now" at once, and leaves an icon that asks again. Both send `C_ENTER_BATTLE_FIELD` (4 bytes).
- On arrival: `S_BATTLE_FIELD_STATE` (0 preparing, 1 fighting, 2 over), `S_INIT_ROUND_PVP_BATTLE_FIELD` (leader of the other team, rounds so far, battleground, own team, seconds of a round). Then `S_ROUND_START`, `S_ROUND_RESULT` (a team, or 3 for a draw, and the round), `S_FIN_ROUND_PVP_BATTLE_FIELD` and `S_BATTLE_FIELD_RESULT`.
- `S_BATTLE_FIELD_SCORE` drives the clock; matches of rounds send no points in it. `S_ROUND_PVP_BATTLE_FIELD_BOARD` has 51 bytes for each player besides its names.
- "Give up" on the scoreboard sends `C_LEAVE_PARTY`, "Leave" in the result window `C_BATTLE_FIELD_REWARD`.
- Players of the other team have relation 8 (inferred).
- `S_SHOW_DEAD_UI` with 1 at offset 13 belongs to battlegrounds. The first number then counts seconds until the revival, and 0 shows no window. While the match is in state 1 the client lets the dead watch their team where its data allows it (`useObserverMode`).
- Ratings: a list of battleground and rating in the window, the rating of each player on the scoreboard, and the change in `S_BATTLE_FIELD_RESULT`.
- Matches for sites use `S_INIT_BASE_POINT_BATTLE_FIELD` and `S_BASE_POINT_BATTLE_FIELD_NODEPOINT_INFO` on arrival, `S_BATTLE_FIELD_NODEPOINT_GAUGE_INFO` each second for sites that something happens at, `S_BATTLE_FIELD_USER_OCCUPIABLE_ENTER` and `_LEAVE` to the player alone, `S_BATTLE_FIELD_STRONGHOLD_NONE_STATE` and `S_BATTLE_FIELD_END_OCCUPATION` when a site is lost and taken, `S_BATTLE_FIELD_SCORE` with the points of both teams and the target, `S_STRONGHOLD_OCCUPATION_BATTLE_FIELD_BOARD` (49 bytes for each player besides the name: team, class, race, gender, kills, assists, deaths, captures, points, rating) and `S_FIN_BASE_POINT_BATTLE_FIELD`.
- The shop for credits: `C_VIEW_BATTLEFIELD_STORE` (8 bytes: reputation) opens contract 50. `C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET`, `_BUY_DEL_BASKET` (32 bytes) and `_COMMIT` (24 bytes) are laid out as those of contract 49. `S_BATTLE_FIELD_POINT_STORE_SELL_LIST` (36 bytes and tabs) has no byte for limits, and its goods (16 bytes) hold item, price and grade. `S_BATTLE_FIELD_POINT_STORE_BASKET` is the basket of contract 49.

## Arrows of monsters (2026-12-23)

Read from the client's handler of the packet; no desktop run has confirmed it, and only the server's own encoder and decoder have been run against each other. The layout is in `schemas/combat.prot`.

- `S_INSTANCE_ARROW` (24142): two arrays (count and offset at 4 and 8), the game ID of the shooter at 12, its template at 20, the packed skill at 24 and the action at 32. An entry of the first array has its own offset and that of the next one, the number of the arrow at 4 and the target at 8; one of the second has a point at 4, 8 and 12. The client walks both together.
- The client makes the arrow when the action starts and lets it fly when this packet comes, from the `startBone` of the skill to the point, for the first arrow with number 0. It looks the skill up by the template in the packet and the hunting zone of the shooter, and keeps the arrow with the results of the action.
- The server sends it at `Bullet@detachTime`, and the hit at the time of the targeting, which is that plus the flight.

## Fishing (2026-12-23)

Read from the client's writers and handlers; no desktop run has confirmed it. Layouts are in `schemas/fishing.prot`.

- Using a rod (`C_USE_ITEM`) is answered with `S_START_FISHING_CHARGE`. The client then sends `C_CAST_FISHING_ROD` with the skill 99004, the rod and the steps it was charged. `S_CAST_FISHING_ROD` says where the bait lies, or that nothing was cast.
- `S_FISHING_BITE` carries the milliseconds until the fish is caught without the player. `C_START_FISHING_MINIGAME` asks for the game, `S_START_FISHING_MINIGAME` gives its level, and `C_END_FISHING_MINIGAME` tells whether it was won.
- `S_FISHING_CATCH`, `S_FISHING_CATCH_FAIL` and `S_FISHING_STOP` end it; `C_STOP_FISHING` is the player's own end, with a reason the server does not use.
- Inferred: which of the last two numbers of `S_START_FISHING_MINIGAME` is the script and which the shape of the fish.

## Option sets of an item (2026-12-22)

Read from the client's reader of an item entry; no desktop run has confirmed it. The item list, the tooltip and the paperdoll share it.

- Number and offset of the sets are at 8 and 10 of an item entry. A set has 28 bytes: its own offset and that of the next, number and offset of its lines (4, 6), index (8), index of the masterwork bonus (12), and the item level now, at +0 and at the highest enchant (16, 20, 24). A line has 8 bytes with the passivity at 4.
- The client skips lines of 0, so the order counts only among those sent: the options, then the enchant effects, also those above the enchant level. The meaning of the three levels is inferred.
- The working set is at 62 of the item entry, the number of opened extra sets at 66. Both sets are always sent.
- **Unknown:** the entry of `EquipmentStats` has 76 bytes in the client, not the 8 of the schema. The emulator sends none.

## Choosing options (contract 52) (2026-12-23)

Read from the client's writers, its window and its handlers; no desktop run has confirmed it.

- The unidentified grade is at 99 of an item entry; above 0 the client neither wears the item nor lets a material or token be used on it. A right click on such gear requests contract 52 with the 8 bytes of its instance, as does a material used on identified gear.
- `C_CHANGE_ITEM_PASSIVE_LIST` (opcode 46690, with a stamp) has number and offset of the lines at 12 and 14 and the set at 16; a line has 12 bytes with its number at 4 and the passivity at 8. It names no contract. The numbers count the lines whose pool has more than one entry and is not `unchangeable`: first the options, then the enchant effects.
- The answer is the item list, `S_CHANGE_ITEM_PASSIVE_LIST` (number and offset at 4 and 6, success at 8) and `S_CANCEL_CONTRACT`. The client reads nothing of the second and closes its window with it. A refusal is a system message (`SMT_OPTIONRESET_FAIL`, `SMT_OPTIONRESET_FAIL_BECAUSE_MATERIAL`) and `S_CANCEL_CONTRACT`; gear without a choice answers `SMT_OPTIONRESET_CANT`, a fight `SMT_OPTIONRESET_CANT_BECAUSE_COMBAT` (inferred).
- **Inferred:** the item is identified by its first choice.

## Drawing options with a token (contract 108) (2026-12-23)

Read from the client's writers and handlers; no desktop run has confirmed it.

- The contract data has 12 bytes: the instance and the item ID of the token at 8. The client itself refuses unidentified gear, gear in no group of the token and, for tokens with `conditionEquip`, unbound gear.
- `C_RANDOM_OPTION_CHANGE_USE_TOKEN` (opcode 30238, no stamp): number and offset of the locks at 4 and 6, contract at 8, instance at 12, token at 20; a lock has 8 bytes with the number of the option, 0 to 4, at 4. `C_RANDOM_OPTION_CHANGE_CANCEL` (49528, no stamp) has the contract at 4.
- The answer is the item list, then `S_RANDOM_OPTION_CHANGE_USE_TOKEN`: options at 4 and 6, success at 8, item ID at 9, instance at 13. The client reads success and the lower half of the instance, takes the item from the bag, shows its own message and keeps the window open. A refusal is a system message (`SMT_ITEM_RESET_CANT`, `SMT_ITEM_RESET_BIND`, `SMT_NOT_ENOUGH_MATERIAL`) and `S_CANCEL_CONTRACT`.
- `S_RANDOM_OPTION_CHANGE_VIEW_REVERT_INFO` (options at 4 and 6, instance at 8, flag at 16) offers to take the last draw back: the client shows these options. It goes out when the window opens and after each draw. `C_RANDOM_OPTION_CHANGE_RESET` names the contract; the client reads the first byte of the answer, success, and takes the item from the bag. That 8 holds the instance is inferred.

## Crystals and binding (contract 32) (2026-12-22)

Read from the client's own packet writers and readers; no desktop run has confirmed it. There is no crystal packet: the answer to every change is the item list and the stats.

| Packet | Use |
| --- | --- |
| `C_MOVE_ITEM` | attaches a crystal: from the bag to container 14; the target slot is that of the gear, or 0 by right-click |
| `C_UNEQUIP_ITEM` | takes a crystal out when its last field is the crystal's template instead of the gear's |
| `C_REQUEST_CONTRACT` type 32 | asks to bind, instead of `C_MOVE_ITEM`, for an item whose `SoulboundStatus` in the item list is 0 and whose `boundType` is `Equip` or `EquipToItem`, by drag (with the profile slot) and by right click (slot 0). Items the paperdoll already holds are exempt. The client also asks this way before `C_EQUIP_SERVANT_ITEM`, for companion gear of type `Loot` and `Equip`, with equipment slot 0. Data of 24 bytes: instance (64-bit), pocket, slot, equipment slot, and 4 bytes the client leaves unset |
| `S_REQUEST_CONTRACT` type 32 | must carry the same 24 bytes; the client then shows its question |
| `C_BIND_ITEM_BEGIN_PROGRESS`, `C_BIND_ITEM_EXECUTE` | prefix, contract. The first comes with the player's yes, the second after a bar of five seconds |
| `S_CANCEL_CONTRACT` | closes the contract after binding too (inferred) |
| `S_ITEMLIST`, `S_SHOW_ITEM_TOOLTIP`, `S_VIEW_WARE_EX` | list of crystal templates per item; `S_USER_PAPERDOLL_INFO` has five fixed fields, one per socket |

## Ready check (2026-12-22)

- Static reading of the GF `115.02` client: `S_CHECK_TO_READY_PARTY` is an array of 13-byte entries (server, player, ready), the number of the check and a byte that opens the question. The client first clears every member's state, so members without an answer are left out of the array. `S_CHECK_TO_READY_PARTY_FIN` is a number the client does not read and the result.
- `C_CHECK_TO_READY_PARTY` is empty. `C_CHECK_TO_READY_PARTY_ANSWER` echoes the number of the check before the answer. Neither carries a stamp.

## Friend requests (2026-12-22)

- Static reading of the GF `115.02` client: `S_FRIEND_LIST` entries hold the kind at byte 0x3b (0 friend, 1 asked, 2 was asked), and the client opens the request question for kind 2. `S_ADD_FRIEND` has 40 bytes before the name (the schema had 26). It is not sent for requests.
- `C_ACCEPT_FRIEND` is a name. `C_CHANGE_FRIEND_MEMO` and `S_RESULT_CHANGE_FRIEND_MEMO` are a text and the 32-bit friend ID. None carries a stamp.
- A row of `S_USER_BLOCK_LIST` holds four numbers: the ID, the server, level and class. The server was missing, so the client took the level for the server and the class for the level, and read past the last row. `S_ADD_BLOCKED_USER` has the same fields; `S_REMOVE_BLOCKED_USER` names a row by ID and server. `S_CHANGE_FRIEND_STATE` is the friend ID and the state. `S_REQUEST_JOINED_CHANNEL_LIST` lists name, place (from 0), password and members of each channel. `C_REQUEST_MEGAPHONE` is the text and the 64-bit ID of the item.
- Haggling: `C_TRADE_BROKER_SUGGEST_DEAL` is the offer and the 64-bit price of all of it. The seller's link in the chat asks for contract 35, whose data begin with buyer and offer. `S_TRADE_BROKER_REQUEST_DEAL_RESULT` opens the seller's waiting window and `S_BEGIN_THROUGH_ARBITER_CONTRACT` the buyer's question, with 26 bytes of data: seller, offer, item, amount, enchantment, grade of an unidentified item, and a byte each for masterwork and awakened. The window of the talk is contract 36 with 200 bytes: the item as before without the seller, asking price, named price and fee (64 bits each), a byte that is 1 for the seller, two names of 37 letters, and the last three fields again. `C_TRADE_BROKER_DEAL_CONFIRM` is 2 for a yes; 1 only means that the seller is being asked whether it is sure.
- `C_CHANGE_EQUIP_PRESET`: an array of slot, 64-bit item and option set, an array of slot and crystal, and the 64-bit ID of the player; the slots are those of worn items. `S_CHANGE_POCKET_NAME` is an array of name and pocket. `S_SHOW_TRADE_LOG` is an array of requester, recipient, number and time, then pages and page (from 1). `S_SHOW_TRADE_ITEM` has two arrays of 46 bytes per item (what requester and recipient gave), an array of tooltips, which can stay empty, the number of the trade and both amounts of money. The meaning of the four crystals, the enchantment and the last two fields of an item is **Inferred**.
- Notice boards: `S_OPEN_BOARD` opens the window and the client asks with `C_BOARD_ITEM_LIST`. A message in `S_BOARD_ITEM_LIST` is name, text and Unix time. `C_REQUEST_WRITE_BOARD` is answered with whether the player may write today, then comes `C_WRITE_BOARD`.

## Party looting rule and rolls (2026-12-22)

- Static reading of the GF `115.02` client: `S_PARTY_MEMBER_LIST` holds the looting rule at bytes 0x1e (method), 0x22 (rare grade), 0x26 (gear), 0x27 (fitting class), 0x28 (rare method), 0x2c (bind on pickup) and 0x30 (not in combat). They are the seven fields of `S_PARTY_LOOTING_METHOD`.
- `S_UPDATE_BIDDING_COUNT` is one 32-bit number, the drops that still wait for a roll.
- `S_ASK_BIDDING_RARE_ITEM` with `CanBid` 0 goes to members who may only watch. Encrypted loopback checks these bytes; no desktop run has confirmed them yet.

## Adventure coins (2026-12-23)

Read from the client's own readers; no desktop run has confirmed it. All numbers have 32 bits.

| Packet | Layout |
| --- | --- |
| `S_PLAYER_CHANGE_ACTPOINT` (12 bytes) | coins, maximum |
| `S_PLAYER_LACK_OF_ACTPOINT` (4 bytes) | nothing: the client offers to use an item for more |
| `C_LOBBY_REFRESH_ACTPOINT` (4 bytes) | nothing; the lobby sends it again and again |
| `S_LOBBY_REFRESH_ACTPOINT` | entries of character, coins, maximum |

`S_GET_USER_LIST` and `S_PLAYER_STAT_UPDATE` carry coins and maximum as well.

## Vanguard requests and reputation (2026-12-23)

Read from the client's own packet writers and handlers; no desktop run has confirmed it. "Prefix" is the 8-byte send counter and checksum. All numbers have 32 bits unless noted.

| Packet | Layout |
| --- | --- |
| `C_AVAILABLE_EVENT_MATCHING_LIST` (5 bytes) | a byte the answer returns: 1 shows the window |
| `S_AVAILABLE_EVENT_MATCHING_LIST` (94 bytes and entries) | requests, daily and weekly bonus items, counts and goals, resets, points, limits; see `schemas/requests.prot`. The client reads nothing after the returned byte, so the limits behind it are inferred |
| `C_COMPLETE_DAILY_EVENT` (16 bytes) | prefix, request: report it |
| `C_COMPLETE_EXTRA_EVENT` (13 bytes) | prefix, a byte: 1 for the bonus of the day, 0 for the week |
| `C_SELECT_EVENT_MATCHING`, `C_CHECK_EVENT_MATCHING_LIST_CHECKBOX` (8 bytes) | request: show it in the tracker (and look for a group), or turn its tracker entry on or off |
| `C_REQUEST_EVENT_MATCHING_TELEPORT` (24 bytes) | unknown, request, place (`Target@id`), two unknown |
| `S_ADD_NEW_EVENT_MATCHING_QUEST` | array of requests |
| `S_REMOVE_EVENT_MATCHING_QUEST` | quest, not request |
| `S_COMPLETE_EVENT_MATCHING_QUEST` | request: it is ready to be reported, not yet paid |
| `S_EVENT_QUEST_SUMMARY` (22 bytes and counts) | counts, request, task, a byte for full pay, a byte for ready, kind: 0 state, 1 turns the tracker entry on or off, 2 progress |
| `S_UPDATE_EVENT_MATCHING_BONUS_INFO` (23 bytes and items) | items, bytes for daily, open and limit reached, reports, goal, index |
| `C_NPCGUILD_LIST` | character name, unknown |
| `S_NPCGUILD_LIST` | entries of group, reputation, grade, experience, points; player (64-bit) |
| `S_UPDATE_NPCGUILD` (36 bytes) | player (64-bit), kind (2 for a change), group, reputation, grade, experience, points |
| `S_SEND_CHANGE_REPUTATION_POINT` | reputation, points gained |

Pay entries hold an item and a 64-bit amount; money, experience and points use the icon items of `Compensation@templateId`. Requests are never in `S_QUEST_INFO` or `S_UPDATE_QUEST`.

## Shops for reputation points, contract type 49 (2026-12-23)

Read from the client's own packet writers and handlers; no desktop run has confirmed it.

| Packet | Layout |
| --- | --- |
| `C_POINT_STORE_BUY_ADD_BASKET`, `C_POINT_STORE_BUY_DEL_BASKET` (32 bytes), `C_POINT_STORE_COMMIT` (24 bytes) | as the requests of token shops (contract 20) |
| `S_POINT_STORE_SELL_LIST` | tabs, player (64-bit), contract, menu, points, grade, a byte for limits, reputation |
| its tabs | goods, name (`StrSheet_Npc`) |
| its goods (30 bytes) | item, price, grade it takes, and the 14 bytes for limits that token shops have |
| `S_POINT_STORE_BASKET` (32 bytes and items) | whole stacks, player, contract, points, grade, cost |
| `C_REQUEST_REPUTATION_STORE_TELEPORT` (12 bytes) | prefix only: the button of the request window |
| `S_REQUEST_STYLE_SHOP_MARK_PRODUCTLIST` | products of the dressing room (contract 77), after `S_REQUEST_CONTRACT`; 36 bytes and a text each: text for the time before the sale, badge, item, begin of the sale (64-bit), price, a byte for "in preparation", discount in percent, sale type, an unknown byte |
| `C_STYLE_SHOP_BUY_REPUTATION_ITEM` (16 bytes) | prefix, item |
| `S_SUCCESS_STYLE_SHOP_BUY_REPUTATION_ITEM` | empty; the answer to a purchase. A refusal is only a system message. The client frees the window itself when it sends the purchase, so it waits for no answer (Confirmed); it locks the window only while its own question is open |

Sale type 0 is the web shop with price and discount, 2 is for points: then the client ignores the price in the packet and reads `ReputationItem` for reputation 609.

The point shops of merchants work as token shops do: `S_ACCEPT_CONTRACT` ends the contract after a purchase, and the client asks for the next one with the menu in the data. The points left come with `S_UPDATE_NPCGUILD`.

## Gear: contracts 85, 86, 87, 96 and 104 (2026-12-24)

Layouts are at the end of `schemas/inventory.prot`, read in the client.

- 85 is asked for without data. After the client's bar, `C_REQUEST_EQUIPMENT_INHERITANCE` names contract, token and gear by their instances. `S_RESULT_EQUIPMENT_INHERITANCE` has the kind of the new piece as 64 bits, then the instance; the client shows both in a popup and takes the item from its bag, so the item list goes first.
- 86 and 87 carry 24 bytes, of which the first eight name the item. The client asks for the price of a second set by the kind of gear and needs no contract for that.
- 96 is a window with two places; a byte tells the piece that stays (1) from the one that is used up (0). `S_RESULT_COMBINE_ITEM` lists the lines in entries of eight bytes.
- 104 is the window for mythic gear. The piece goes in first, then the core; another piece empties both places, each with its own packet. `S_MYTHICCRAFT_REGISTER_MATERIAL_ITEM` has the materials and the money twice, for the core as it is and for one of level 0, and the client shows the difference as a discount. Its header has a third list that the client never reads. `C_START_MYTHICCRAFT` only starts the bar; `C_REQUEST_MYTHICCRAFT` asks for the work.

## Cards, contract type 103 (2026-12-24)

Layouts are in `schemas/cards.prot`, read in the client.

- `C_USE_ITEM` of a fragment registers it; the amount is what the player typed, at most what the card lacks. `S_REGISTER_CARD` has the new total and the points of the book.
- The client asks for its sets after every `S_CARD_DATA` of its own (`C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA`), and for those of another player after the book of that one. The server sends the own book once, when a character enters the world.
- `C_RECEIVE_COLLECTION_BOOK_REWARD` names the book by a number of the client; the answer has to repeat it.
- Fusion: modes 1 (random), 2 (many of one card) and 3 (season). A slot holds the fragment and the amount for one fusion. For a series the client sends `C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT` once for each, after the motion of the one before. `S_RP_EXECUTE_CARD_COMPOSE_CONTRACT` empties the window with anything but 0 at 16. `S_CARD_COMPOSE_REWARDS` has success at 8, item at 9, amount at 13 and jackpot at 21.
- `S_CARD_COMPOSE_SEASON_INFO`: number of the season and the Unix time of its end.

## Skill polishing, contract types 97 and 98 (2026-12-22)

Read from the client's own packet writers and handlers; no desktop run has confirmed it. "Prefix" is the 8-byte send counter and checksum. A polishing is a row of `SkillPolishingList`, an effect one of `SkillPolishingEffectList`.

| Packet | Layout |
| --- | --- |
| `C_RQ_SKILL_POLISHING_LIST`, `C_RQ_SKILL_POLISHING_EXP_INFO` | empty |
| `C_RQ_SKILL_POLISHING_UNLOCK_OPTION` (16 bytes) | polishing, effect, material; no prefix |
| `C_RQ_SKILL_POLISHING_UPGRADE_LEVEL` (24 bytes) | prefix, polishing, effect, material |
| `C_RQ_SKILL_POLISHING_CHANGE_OPTION` (21 bytes) | prefix, polishing, effect, a byte that is 0 to turn the option off |
| `S_RP_SKILL_POLISHING_LIST` | array of options (polishing, effect, active) and array of levels (polishing, effect of the level reached) |
| `S_RP_SKILL_POLISHING_EXP_INFO` | points left, points earned, level, then as 64-bit numbers the total experience and the totals where the level begins and ends |
| `S_RP_SKILL_POLISHING_UNLOCK_OPTION`, `_UPGRADE_LEVEL`, `_CHANGE_OPTION` | polishing, effect |
| `S_NOTIFY_USER_SKILL_POLISHING_LEVEL_UP` | player |

Material 1 pays money and materials, 2 a scroll and the materials, 3 a scroll alone. The client writes the messages about gained experience and points itself, from two `S_RP_SKILL_POLISHING_EXP_INFO` in a row. It sends the replaced skill's new ID (`passiveTransSkillIdTo`) once `S_SKILL_LIST` holds the passivity as an inactive skill, and closes the contract itself after a success.

## Enchanting (contract 88) and repair (contract 95) (2026-12-22)

| `C_REGISTER_ENCHANT_ITEM`, `C_REGISTER_REPAIR_ITEM`, `C_REQUEST_REPAIR_ITEM` | prefix, contract, instance (64-bit), template |
| `C_UNREGISTER_ENCHANT_ITEM`, `C_REQUEST_ENCHANT`, `C_UNREGISTER_REPAIR_ITEM` | contract, instance, template; no prefix |
| `C_START_ENCHANT`, `C_START_REPAIR_ITEM` | prefix, contract. They start the progress bar; the request follows when it ends. |
| `S_REGISTER_ENCHANT_ITEM` | arrays of materials, chances, additives and base values; contract at 20, instance, template, whether the item can evolve at its present level (36, meaning unconfirmed), damaged, masterwork, masterwork index, enchant at 43, experience and its maximum, highest enchant, item level and its maximum, price at 75, hidden chance, chances of a lost level (84) and of damage (88). The client groups materials by the last field of an entry and sorts a group by the one before, so each material gets its own group. **Unknown:** what GF sent in both, and four fields of a base value entry; the emulator sends no additives and no base values. |
| `S_RESULT_ENCHANT` | contract, result, instance, template, enchant. The client names the results in this order: 0 none, 1 success, 2 failed, 3 level lost, 4 damaged, 5 both; with additives 6 lost level prevented, 7 damage prevented, and of both 8 the lost level, 9 the damage, 10 both prevented. |
| `S_UNREGISTER_ENCHANT_ITEM` | contract, instance, template |
| `S_REGISTER_REPAIR_ITEM` | arrays of materials and chances, contract at 12, instance, template, a byte that is 1, enchant at 29, item level and its maximum, price at 41 |
| `S_RESULT_REPAIR_ITEM` | contract, success, instance, template |
| `S_UNREGISTER_REPAIR_ITEM` | contract, instance, template, whether the item can evolve and be enchanted next |
Chance kinds: 0 base, 1 experience, 2 failure bonus, 6 total. After a result the server registers the item again for the next attempt.
Both contracts are refused with `SMT_CANNOT_CONTINUE_CONTRACT` while the player moves, acts, gathers, rides, flies on a Pegasus or is dead. Moving counts as a `C_PLAYER_LOCATION` within the last second whose `MoveType` is not 7 (stop): in a recorded client session every gap of more than a second after such a report contains a skill, and skills cut a run short without a stop. Once open, a window survives moving and hits; death and travel close it. A refused enchant closes its contract. A refused repair does not: the server ignores the outcome there and leaves the window as it is.

## Travel (2026-12-22)

Static reading of the GF `115.02` client's writers and handlers; no desktop run has confirmed it yet.
- `C_REQUEST_RET_VILLAGE_INFO` (36 bytes, no stamp): item template, item instance, kind, continent and position. Kind 1 is the nearest town, 2 a fixed place, 3 a teleport ward, 0 anything else. The client sends it when a teleport scroll is used and waits for `S_REPLY_RET_VILLAGE_INFO` (29 bytes): item, instance, kind, allowed, region name (`StrSheet_Region`), reason. Allowed opens a question with the region's name, and a yes uses the item. A refusal shows `SMT_TOWN_TELEPORT_CANT_USE`; for a ward, reason 0 shows its own message.
- `S_VILLAGE_LIST_TO_TELEPORT`: an array of 24-byte entries with region name, continent and position. The client's only writer of `C_TELEPORT_TO_VILLAGE` (16 bytes, stamped: region) belongs to this list. The list goes with contract 54.
- NPC menus: `S_NPC_MENU_SELECT` (8 bytes: menu type) follows every chosen travel entry, 12 for a Pegasus, 19 for a teleport list and 23 for camps. A teleport list is an `S_DIALOG` of type 5 whose buttons carry the destination's `TeleportData@uniqueId`, with icon 2 for dungeons and 1 otherwise.
- `S_TELEPORT_TO_CAMP`: an array of 29-byte entries (camp, position, 64-bit fee, usable), the player's position, an unread number and a byte that must be zero for the camp window. `C_TELEPORT_TO_CAMP` (16 bytes, stamped) names the camp, and `S_DONE_TEL_CAMP` (4 bytes) closes the window. `C_TEL_CAMP` (16 bytes, stamped) reports walking into a camp and needs no answer.
- "Unstuck" of the system menu: `C_MAIN_MENU_COMMAND_EXEC` (12 bytes, no stamp: menu, action) with menu 1. Action 0 asks; `S_MAIN_MENU_COMMAND` (20 bytes: menu, action, waiting time in seconds, region) with action 0 opens the question, or tells the waiting time when it is above zero. A yes requests contract 16. Action 1 from the server starts the countdown (`WorldData/NearTown@countDownSec`), and the client sends action 2 at its end.
- `PegasusPaths` has 500 entries for 287 paths: 213 paths have a second entry with the same index and the stage type `high_after`, which lies on the continent of the destination.
- `S_SHOW_PEGASUS_MAP`: an array of 24-byte entries (route, fee, start region, destination region, least level). The client requests contract 14 by itself when it arrives. `C_RIDE_PEGASUS` (16 bytes, stamped) names the route.
- `S_START_PEGASUS` (16 bytes: rider, `PegasusData` ID) mounts the rider; a second one is ignored. `S_SYNC_PEGASUS_TIME` (24 bytes: rider, path, stage, elapsed milliseconds) places it on the path, and `S_END_PEGASUS` (12 bytes) ends the flight. Stages 0 and 1 are the two parts of a path; 2 announces the map change between them. A rider has `S_USER_STATUS` 3 and gets 0 back at the end; the client's handler stores any status and treats only 1, the fight, specially.

## Dismantling, contract type 90 (2026-12-22)

Read from the client's own packet writers and handlers; no desktop run has confirmed it. Offsets count from the start of the frame. "Prefix" is the 8-byte send counter and checksum.

| Packet | Layout |
| --- | --- |
| `C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT` | stamp, item array, contract at 16; an item is instance (64-bit), template and amount. Earlier builds sent one item without an array. |
| `C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT` | stamp, contract, instance, template, amount to add |
| `C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT` | contract, instance, template; no stamp |
| `C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION`, `C_RQ_COMMIT_DECOMPOSITION_CONTRACT` | contract; no stamp |
| `S_RP_ADD_ITEM_TO_DECOMPOSITION_CONTRACT` | item array. The client adds every entry and reads no result, so refused items are left out. **Unknown:** the bytes between the array header and the first item. The client finds the first item by its offset and never reads them; the emulator sends none. |
| `S_RP_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT` | success, contract, instance, template, amount. The client adds the amount to the one it shows. |
| `S_RP_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT` | success, contract, instance, template |
| `S_RP_START_SOCIAL_ON_PROGRESS_DECOMPOSITION` | success, contract. A success starts the client's progress bar (`DecompositionData@progressTime`), and the client commits when it ends. |
| `S_RP_COMMIT_DECOMPOSITION_CONTRACT` | array of instances, success, contract. A success takes the listed instances out of the window. |

The client does not read the contract in the replies, nor the template in the removal reply; their places are assumed.

## Send counter and checksum of client requests (2026-12-22)

- Static reading of the GF `115.02` client: many request writers store a 32-bit counter, raised once per request, right after the header, and a 32-bit checksum of the finished packet behind it. The schemas call the pair `stamp`. The server skips both values and does not verify the checksum.
- All 40 requests that had an unknown 8-byte gap and keep it were matched to a writer that fills it this way, as were `C_DIALOG`, `C_CANCEL_CONTRACT` and `C_CANCEL_SKILL`.
- `C_VIEW_WARE` (20 bytes: actor, container, offset) and `C_UNREGISTER_EVOLUTION_ITEM` (20 bytes: contract, item instance, template) are written without a stamp.
- `C_REQUEST_DICE_THROW` (24 bytes), `C_TELEPORT_TO_POS` (16), `C_DESPAWN_BUILD_OBJECT` (20), `C_START_CLIMBING` (12), `C_BROADCAST_CLIMBING` (24), `C_END_CLIMBING` (26) and `C_UNMOUNT_VEHICLE` (12) are written with one.
- Byte fixtures and encrypted loopback cover the layouts. No desktop run has confirmed them yet.

## Player trade (2026-12-22)

Read statically from the GF `115.02` client's writers and handlers; no desktop run has confirmed it yet.
- `C_REQUEST_CONTRACT` type 3 names the target. `S_REQUEST_CONTRACT` goes to both players; the trade window takes the contract ID, both game IDs and both names from it. `C_ACCEPT_CONTRACT`, `C_REJECT_CONTRACT` and `C_CANCEL_CONTRACT` answer it, and `S_TIMEOVER_CONTRACT` (laid out like `S_CANCEL_CONTRACT`) ends an invitation nobody answered. The limit of 30 seconds (also the time in `S_REQUEST_CONTRACT`) and the use of `S_TIMEOVER_CONTRACT` for it are fixed; the GF client only shows how it reads the packet.
- `C_ADD_TRADE_BAG` (52 bytes with its stamp: requester, target, contract, pocket, slot, amount, 64-bit money) offers an item. Pocket 0, slot -1 and amount 0 set the offered money instead. The client has no request to take an item back.
- `C_TRADE_BAG_DONE` (40 bytes, ends with the sender's game ID) confirms and `C_TRADE_BAG_CLOSE` (32 bytes) closes the window. The confirmation carries no version of the offer.
- `S_TRADE_BOX` draws the whole window: two blocks of packed 30-byte item records, both game IDs, the contract, and for each side a 32-bit confirmation flag and 64-bit money. The client ignores a block whose length is not a multiple of 30. Bytes 20 and 21 of a record (probably masterwork and awakened) are sent as 0; 22 is the unidentified grade and 26 the enchant level, as the client reads them.
- `S_TRADE_MESSAGE` prints a line in the window, in system message format. The client reads only the result of `S_TRADE_ACCEPT`; 1 closes the window.
- The client ignores `S_ADD_TRADE_BAG`, `S_DEL_TRADE_BAG` and `S_TRADE_BAG_DONE`. The meaning of the fields in `S_SHOW_TRADE_LOG` and `S_SHOW_TRADE_ITEM` is unknown.

## Etchings

The client asks the player and sends an ordinary `C_USE_ITEM`: `ItemId` and `DbId` name the etching, `Target` the instance of the gear. `S_ENCHANT_SCROLL_RESULT` answers with a flag, the instance and the kind of the gear; the client reads only successes, so refusals come as system messages. `S_ITEMLIST` marks such gear with `HasEtching`. `S_SHOW_ITEM_TOOLTIP` has eight places for passivities and as many for the seconds left. The client reads the seconds only for a passivity with a `passivityChangeTime`: at 0 or less it shows the one of `passivityChangeId` instead. It never prints them, and for all others the value does not matter. The client treats the first four and the last four as two groups, of which the server fills the first. The `IMPRINT` packets do not belong here: their texts speak of gear resonance.

## Tooltips of kinds

`C_REQUEST_NONDB_ITEM_INFO` names an item and the contract of an open shop, 0 without one; the number between them was 0 in every place that sends it. `S_REPLY_NONDB_ITEM_INFO` has three lists that compare the item with worn gear, then the kind, masterwork, the enchant level, the grade of an unidentified item, the gear a crystal is bound to and the seconds left (only read for items with a time). The fields were named by the places of the same model that `S_SHOW_ITEM_TOOLTIP` fills. Four fields keep `Unk` names; the client does not use the first two.

## How much one packet may hold

Texts, bytes and lists stand behind the fields that name their places, so a packet could name one text in thousands of rows. All that is read of a packet may be at most four times its size; more counts as malformed. The client was seen to write every text once.

## The menu over a name

`C_ASK_INTERACTIVE_BY_DBID` carries where the menu opens (1 chat, 2 party window), the number of the character and its server; `C_ASK_INTERACTIVE` names the player instead. Both are answered by `S_ANSWER_INTERACTIVE`, and the client opens no menu before. It shows the invitation into a party when `HasParty` is false and the one into a guild when `HasGuild` is false; everything else follows from its own lists.

## Settings kept on the server

`C_REQUEST_CLIENT_UI_SETTING` and `C_REQUEST_CLIENT_CHAT_OPTION_SETTING` carry the account of `S_LOGIN_ACCOUNT_INFO`. A save holds every window that is not at its usual place, so it replaces the last one. The entries of the save and of the answer differ for windows (a byte against 32 bits) and agree for the chat. The names of `Padding` and of the three colour bytes are Inferred. The settings for buffs are one block of data in three parts that only the client reads; `S_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION` has no reader in the client and is not sent.

## Merchant basket

GF 115.02 sends an eight-byte prefix and a linked list descriptor before the player and contract in `C_STORE_SELL_ADD_BASKET`. Each selection names a template, amount, pocket and slot. The 40-byte `C_STORE_SELL_DEL_BASKET` also names a pocket and slot. The server validates the batch against one inventory snapshot and rejects over-allocation across repeated slots. A partial removal reduces both the quoted amount and the quantity passed to settlement. The fixed section of `S_STORE_BASKET` is 48 bytes including the header. Buy rows start with template and quantity right after the links; sale rows also carry the inventory position. Pocket 0 is the bag and 1 the extra pocket.

Read in the client, not seen on desktop: it takes from its own data what can be sold and for how much, and asks by itself before it sells gear that is enchanted or holds crystals. Until the question is seen, the server refuses gear with crystals (`SMT_YOU_MUST_DETACH_CRYSTAL`). Other refusals are `SMT_MERCHANT_CANT_SELL_ITEM` (parameter `ItemName`), `SMT_CANNOT_USE_ITEM_WHILE_CONTRACT` or `SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL`. There is no packet for buying back.

## Objective arrow contact

On GF, F at Zo-Zo can send `C_NPC_CONTACT` for arrow `599:197` instead of doll `599:202`. The server resolves the arrow's hide quest and task against the player's visible, ready work objects and requires one matching objective in range of both player and arrow. Ambiguous, unavailable and repeated contacts are ignored without opening a dialog. The selected object uses the normal preparation and completion flow.

## Patrol after dialog closure (2026-12-16)

The encrypted scenario for #39 opens a quest menu during a walk and sends `C_DIALOG_EVENT` type 0. The villager stops with `S_NPC_LOCATION` type 7. Selecting the close button sends `C_DIALOG` and receives `S_DIALOG_CLOSE`. Without a type 2 event from the client, the next idle tick drops the closed conversation. Once the last partner leaves, the server sends `S_SOCIAL_CANCEL` and resumes the interrupted walk with movement type 0. Pages in one conversation share its lifetime. A delayed page event cannot reopen a closed dialog.

## Merchant contracts across map loads (2026-12-12)

A basket expires when travel begins, including transfers within the same zone. After the new topology loads, `C_STORE_COMMIT` with the previous contract ID cannot settle the basket. Opening the replacement actor gives a fresh dialog ID, contract ID and empty basket. The regression checks the persisted balance and inventory after both the stale and fresh requests.

## Interrupted topology load (2026-12-12)

The encrypted party regression disconnects the leader after the village teleport sends `S_LOAD_TOPO` and before `C_LOAD_TOPO_FIN`. The remaining player receives `S_LOGOUT_PARTY_MEMBER` (12 bytes: server and player), which leaves the member in the party window as offline. A second encrypted test acknowledges the transfer, receives the spawn and verifies that the other member still receives party markers from the leader.

## Scheduled projectile notifications (2026-12-12)

For a delayed server-spawned projectile, the pending action owns both `S_START_USER_PROJECTILE` and the matching `S_END_USER_PROJECTILE` until release. Cancellation before release discards both frames and queued impacts. Departure sends end frames for visible flights to the old space before removing the player. Client hit reports remain ignored.

## Inventory quantities (2026-12-12)

The server accepts a positive `C_DEL_ITEM.Amount` up to the current stack quantity. The encrypted test expects no refresh for zero or excess amounts, then a refresh after a valid discard. These are server safeguards. Desktop packet values still need confirmation.

## Mail (2026-12-22)

Offsets come from the GF client's own readers and writers. The client opens the window on `S_REQUEST_CONTRACT` type 8 and asks for lists itself.

- `S_LIST_PARCEL` has an empty handler. `S_LIST_PARCEL_EX` carries the mails, `int32 Box` (0 received, 1 sent), `Page`, `Pages` and `Total`. An entry has its items, the other person, the title, ID, type (0 letter, 1 with contents), status (0 unread, 1 opened with contents, 2 finished, 4 deleted), `int64` sent time, money, asked money and expiry time, and whether it was read. Times are Unix seconds: the client divides the time left by 86,400 to show days.
- An item entry is `int64` instance, `int32` item, `int32` amount, `bool` masterwork, `int32` unidentified grade, `int32` enchant, `bool` awakened. The last four are named after the fields of the item link.
- `S_SHOW_PARCEL_MESSAGE` is only the text and the ID. `S_RECV_PARCEL` and `S_DELETE_PARCEL` start with their flags. After `S_DELETE_PARCEL` the client asks for the list again, whatever the result.
- `S_RECV_PARCEL_EX` has a flag per selected mail; `S_RECV_PARCEL_ALL`, `S_RETURN_PARCEL` and `S_SEND_PARCEL` make the client ask for the list again as well, whatever the result. `S_SEND_PARCEL` carries an error: 1 no such character, 2 mailbox full, 3 not enough money.
- A draft: `C_SET_SEND_PARCEL_TYPE` (0 letter, 1 with contents) empties it. `C_SET_SEND_PARCEL_ITEM` has a signed amount, negative to take copies out. `S_SET_SEND_PARCEL_ITEM` adds to or removes from a slot; item, instance and amount zero empty all. Stackable items are answered with instance 0. `S_SEND_PARCEL_TAX` follows every change.
- `S_PARCEL_READ_RECV_STATUS`: unread mails, opened ones with contents, and a silent flag. The client announces new mail itself when the first number rises.

## Quest recovery and route reporting (2026-12-12)

On recovery of a missing starting item the encrypted movie test receives the inventory refresh, item level and one `S_INVEN_CHANGEDSLOT` for the recovered slot. Repeating the movie end leaves one item. This covers automatic recovery.

The player can also ask: `C_REQUEST_QUEST_BACKUP_ITEM` (`59034`, 12 bytes, no stamp) carries `int32 QuestId` and `int32 TaskId`. The task must be the active one. The answer is the same bag refresh, `SMT_INVEN_FULL` for a full bag, or nothing. The GF client ignores `S_SEND_QUEST_ITEM_INFO`.

The registry counts 112 distinct routed requests including the partial tip check. Eight ignored requests and four explicit empty responses are excluded. Outgoing packet construction is counted independently.

`Status` of `S_USER_STATUS` and of `S_PLAYER_STAT_UPDATE` is the same state for the client: 0 at peace, 1 in a fight, 2 at a campfire, 3 on a Pegasus. Each stat update sets it, so the server puts the current one into all of them. `S_USER_STATUS` ends with a fourth field that the stat update calls `AffectedByCampfire`; the client reads it whether it was sent or not: the `Relax` ID of the campfire, by which it speeds up cooldowns and stops effects. Both are read in the client.

Issues #20, #21 and #33. Gathering and quest turn-in send changed bag slots. Departure scripts retain the source NPCs while work markers update. The encrypted Flare Gun test crosses the shrine boundary in both directions. It checks for a single enable on entry, no repeat inside, denial on exit and one advance to step 11 after reentry. On GF 115.02 at `76f261f` with a character seeded at step 9, right-clicking Flare near Deplen sent `C_USE_ITEM` and advanced the tracker to Talk to Deplen. Turn-in granted rewards, removed the item and persisted completion. No new NPC spawn was recorded between item use and the next dialogue. The rescue scene remains unconfirmed.

## Quest completion and NPC fights (2026-12-12)

The GF reward handler expects a linked array in `S_SYSTEM_REWARD_MESSAGE`. Each 20-byte row contains the link pair, a 32-bit type, a 32-bit template and a signed 64-bit amount. Send one message per positive payment after commit. Money uses type 4 and template 20000000 in copper, with `SMT_LOOTED_MONEY` for chat. XP uses type 5 and template 20000001. Items retain `S_SYSTEM_MESSAGE_LOOT_ITEM`. Its fields after the amount match the item link fields: show flag, masterpiece, unidentified grade and awakened. The client prefixes the name with "Awakened" when the last flag is set (#41). Encrypted tests cover intermediate and final payments. Visual confirmation is pending.

Of 2,093 shared quest IDs, 517 had no normal reward on either side. Ordered normal money and XP pairs matched for 1,553 of the other 1,576, including ten Stepstone quests. The catalog retains GF amounts for the 23 differences. Missing compensation gives no synthetic level-based payment. This comparison excludes bonus events, item lists and XP thresholds.

The steps for **To Soothe a Crying Child** grant the damaged doll and sewing kit on separate contacts before the harvest. Only Sticky Grass is granted at harvest. Recovery entries for prior items are excluded from normal harvest grants.

- `S_DELETE_QUEST` (`60336`): `uint32 Id`, `uint32 DbId`, `bool Cancelled`, `bool` (false), `float GoldBoost`, `float ReputationBoost`, `uint32 CompensationType` (the quest compensation's type: normal 1, completion 2, support 4), `bool EventItems`. Sent on completion with the boosts (1.0 without a bonus event) and on abandon cancelled with no boost. A GF trace showed deletion and XP updates on three turn-ins where the player reported missing popups. `S_COMPLETE_QUEST` (`41296`) carries a single byte and stays unimplemented.
- NPC-on-NPC hits reuse `S_EACH_SKILL_RESULT` (NPC source and target) and `S_CREATURE_CHANGE_HP`; `S_ACTION_STAGE` names the target NPC.

## Scripted encounter phases (2026-12-11)

- `S_DUNGEON_EVENT_MESSAGE` (`53331`) carries `string Message`, `uint32 Type`, `bool Chat` and `uint32 Channel`; the layout follows the community notes. Event message styles map to `Type`: default 31, alert 32, countdown 41, combat 42, speech bubble 43. A message aimed at an NPC is that NPC's `S_QUEST_BALLOON`. The GF decoder is not yet confirmed; the Argon Predator warning (`@dungeon:9828008`, "The Argon Predator is up to something...") is the desktop check.
- Event abnormalities on NPCs use `S_ABNORMALITY_BEGIN` and `S_ABNORMALITY_END` with the NPC as target and source. Effect type 245 is an immunity whose method is a bit mask (the Predator's `99000085`: 15 s, method 10 = no damage and no debuffs).
- `S_SKILL_CATEGORY` with `Enabled` false follows `S_SKILL_LIST` for every locked skill category. An abnormality of effect type 209 unlocks the categories it names: the packet reports them enabled when it begins and locked again when it ends. The client's reaction is unverified on desktop.
- An event `killNpc` sends `S_NPC_STATUS` dead and `S_DESPAWN_NPC` type 5 like a player kill, after `S_ACTION_END` type 23 for a cancelled attack.
- [Dungeon event message definition](https://github.com/tera-toolbox/tera-data/blob/HEAD/definitions/S_DUNGEON_EVENT_MESSAGE.2.def)

## Blocking (2026-12-11)

- `S_DEFEND_SUCCESS` carries the defender's game ID, the attacker's skill, the stamina the hit cost (0 for monster attacks) and a perfect-block flag (always false for now). The server sends it before the damage to everyone who sees the fight, for every block that holds, also when damage leaks through, but not when the guard breaks. `S_EACH_SKILL_RESULT` and the HP change follow only when damage is left. The GF client's handler reads the defender, the stamina and the flag, not the skill: it allows the `onlyAfter` follow-ups and shows the player's own message, with the stamina cost for classes other than Warrior, Lancer and Brawler. GF skill data marks defence skills with `Property@defence` and optional `Defence@allDirection`; it carries no block angle (the server uses 60° to each side) and no longer marks the attacks that can be blocked from every side. The stamina cost sits on a repeating `Targeting` (`interval` 500, `until` -1, `Cost@st`). NPC skills mark unblockable attacks with `Skill@ignoreDefence` and unblockable areas with `Area@subIgnoreDefence`. Follow-ups carry `Property@afterDefenceSuccess` (`onlyAfter`, `canAfter`, `none`) without a time window: an `onlyAfter` skill starts while the block that stopped an attack is still held, and the GF client checks the state `S_DEFEND_SUCCESS` set before it. The block ends with `S_ACTION_END` type 0 when the stamina runs out or the guard breaks, and a Shield Wall with type 55 when an attack that ignores blocks ends it ( the GF client treats only types 1 and 2 specially in the part that was read).
- `S_PROTECT` carries one game ID, the ally a Shield Wall kept a hit from. The GF client shows a message when that is its own player; the server sends it only to that player.
- `S_DEFEND_SUCCESS` carries the defender's game ID, the defence skill as the client cast it, a u32 (0) and a perfect-block flag (false). The server sends it to the attacking NPC's viewers, with no `S_EACH_SKILL_RESULT` or HP change for the blocked hit. GF skill data marks defence skills with `Property@defence` and optional `Defence@allDirection`; it carries no block angle (the server uses 60° to each side) and no longer marks the attacks that can be blocked from every side. The stamina cost sits on a repeating `Targeting` (`interval` 500, `until` -1, `Cost@st`). NPC skills mark unblockable attacks with `Skill@ignoreDefence` and unblockable areas with `Area@subIgnoreDefence`. Follow-ups carry `Property@afterDefenceSuccess` (`onlyAfter`, `canAfter`, `none`) without a time window: an `onlyAfter` skill starts while the block that stopped an attack is still held, and the GF client checks such a state before it. The block ends with `S_ACTION_END` type 0 when the stamina runs out.
- [Defend success definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_DEFEND_SUCCESS.3.def)

## Abnormality lifecycle (2026-12-22)

- `Stacks` is 1 for an abnormality that does not stack. A stack counter sends `S_ABNORMALITY_BEGIN` and `S_ABNORMALITY_REFRESH` as it grows. At its threshold the triggered abnormality begins first; the counter then sends its end or a refresh with the stacks that are left, never the threshold itself when it loses stacks.
- An abnormality without a time limit is sent with a duration of 2,147,483,647 ms.
- After `S_SPAWN_ME` the server sends `S_ABNORMALITY_BEGIN` for every running abnormality with its remaining time and stacks, on login and after each teleport. `S_ABNORMALITY_END` for those that ran out while the client was loading comes just before; between `S_LOAD_TOPO` and `C_LOAD_TOPO_FIN` no abnormality frames are sent.

## Stances and auras with one button (2026-12-23)

`S_SWITCH_INFO` (`53392`, 21 bytes) carries the skill that switches something on (`u64` at +4), the one that switches it off (`u64` at +12), both as action skill IDs, and at +20 a byte that is 1 while it is on. The client keeps the pair while that byte is 1. A press on the first skill then sends `C_START_SKILL` for the second one; without the packet it always sends the first. Read from the client's handler and its key handling; no desktop run has confirmed it.

## The weak side of a monster (2026-12-23)

Read from the client's own handlers; no desktop run has confirmed it.

| Packet | Layout |
| --- | --- |
| `S_DIRECTION_WEAKNESS_BEGIN` (`33400`) | `u64` target at +4, `i32` abnormality at +12, `i16` middle of the arc at +16 as a heading seen from the target, `i16` half its width at +18, `i32` picture at +20, a byte at +24 that is 1 when the arc does not turn with the target, `i32` hit cylinder at +25 (0 for the whole body) |
| `S_DIRECTION_WEAKNESS_END` (`38385`) | `u64` target at +4, `i32` abnormality at +12 |

The first one follows `S_ABNORMALITY_BEGIN` or `S_ABNORMALITY_REFRESH` of the buff, the second one its `S_ABNORMALITY_END`. Only the Archer gets them. When a new weak side takes the place of one that is open, the second one for the old monster comes first. The first one is sent again after an `S_SPAWN_NPC` of its monster.

## Resisted abnormalities (2026-12-22)

- `S_ABNORMALITY_FAIL` (`39621`) tells an attacker that its abnormality did not land: `uint64 Target`, `uint32 Id`, `uint16 Reason` (1 a stronger one runs, 2 resisted, 3 immune), `bool WithoutTarget`. The GF client shows one message for 3 and another for every other reason; the flag selects one that names only the abnormality. The server always sends it false.
- `S_ABNORMALITY_RESIST` (`54567`) tells a player what it resisted: `uint64 Attacker`, `uint32 Id`.
- Both layouts were read from the GF client's handlers.

## Healing by skills (2026-12-22)

- `S_EACH_SKILL_RESULT` with `Type` 2 shows the whole heal to healer, healed and viewers, with `Crit`; `Type` 3 shows MP. `S_CREATURE_CHANGE_HP` with `Type` 8 follows when the target gained HP, and only the target gets `S_PLAYER_CHANGE_MP`. The GF client draws a floating number from `S_CREATURE_CHANGE_HP` only for types 1 to 4, so the number of a heal comes from `S_EACH_SKILL_RESULT` alone. GF does not name type 8, which stands for heals by skills.
- `S_ACTION_END` with `Type` 13 ends a skill whose next targeting its caster cannot pay.

## Fixed changes of HP (2026-12-22)

- `S_EACH_SKILL_RESULT.Value` with `Type` 1 is a loss and with `Type` 2 a gain. A hit that causes both ordinary damage and a fixed loss shows the fixed one, before the target's HP limits it. `S_CREATURE_CHANGE_HP` follows with what the target really lost or gained.

## Reactions (2026-12-22)

- `S_EACH_SKILL_RESULT` starts a reaction: `ReactionEnable`, the target's position and new facing, `ReactionSkillId` (type 2, flag `1 << 32`, the reaction ID of the struck body) and `ReactionId`, its action ID. The client builds a local `S_ACTION_STAGE` from them. `ReactionPush` makes it slide the creature to the position, with the speeds of `DynamicReaction` in its own data; the position is then the end of a push or pull and not the place of the target. An ordinary knockdown carries itself with its animation and leaves it false.
- The skill the target was playing ends just before with `S_ACTION_END` type 9. The reaction ends with an `S_ACTION_END` of its own IDs: 0 when it is over, 5 for a skill that gets up, 6 for another skill, 7 when the player moves to get up, which the client asks for with `C_CANCEL_SKILL`.
- An attack that a monster breaks off for a new target, also a taunting one, or for a work that takes the place of everything, ends with `S_ACTION_END` type 15. Inferred; unverified on desktop.

## Party buffs, shields and changed bag slots (2026-12-11)

- `S_PARTY_MEMBER_BUFF_UPDATE` (server ID, player ID, linked abnormality entries with ID, remaining milliseconds, unknown 0 and stacks 1, and an empty condition array) goes to the other party members whenever a player's abnormality begins, refreshes or ends. A member who joins later sees the list after the next change.
- `AbnormalityEffect` type 227 is the shield: a flat absorb pool (method 0 or 2; 244 GF abnormalities). Type 162, previously catalogued as the shield, multiplies dealt damage. NPC hits drain the pools before HP and send `S_ABNORMALITY_DAMAGE_ABSORB` (target, absorbed damage) to the target; a fully absorbed hit still sends `S_EACH_SKILL_RESULT` with value 0. A creature has one pool; the abnormality of a used-up pool ends at once (`S_ABNORMALITY_END` after the hit frames). For NPCs the absorbed amount goes to the viewers with the next tick, an inference from the packet's target field.
- After a loot pickup, `S_INVEN_CHANGEDSLOT` (pocket 0 and linked slot entries, using the `S_ITEMLIST` slot numbers) follows the refreshed item list and lists the slots whose item or amount changed. Quest rewards and gathering do not send it yet.
- [Party buff definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_PARTY_MEMBER_BUFF_UPDATE.2.def) · [Absorb definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_ABNORMALITY_DAMAGE_ABSORB.1.def) · [Changed slot definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_INVEN_CHANGEDSLOT.1.def)

## Native system messages and the cooldown reset banner (2026-12-11)

- `S_SYSTEM_MESSAGE` carries one string: `@<id>` followed by `<name><value>` parameter pairs. The GF client maps the ID through its `SMT_*` enum; `assets/protocol/sysmsg.115.02.tsv` records that order (4,903 names) as recovered from the running GF `115.02` client. `SMT_LOOTED_ITEM` is `379`, the ID the loot popup already uses in the GF desktop. The DataCenter `StrSheet_SystemMessage` sheet is sorted by name and supplies only text, style and sound.
- Inventory full, gold pickup, offline targets, blocked whispers and invitations, and party chat outside a party now use the native messages (`SMT_INVEN_FULL`, `SMT_LOOTED_MONEY`, `SMT_GENERAL_NOT_IN_THE_WORLD`, `SMT_FRIEND_BLOCKED_USER`, `SMT_CHAT_CANT_INPUT_PARTY`) instead of English system chat.
- A passive cooldown reset sends `S_START_COOLTIME_SKILL` with zero duration followed by `S_CREST_MESSAGE` (glyph 0, type 6, base skill ID). Type 6 follows community captures of live servers; the GF client handler was not traced. [Crest message definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_CREST_MESSAGE.2.def) · [System message definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SYSTEM_MESSAGE.1.def)

## Glyphs (2026-12-23)

| Packet | Content |
| --- | --- |
| `S_CREST_INFO` | all glyphs the character knows, each with whether it is on; the points it has, and what the active ones cost together. A glyph that is not in the list is not learned |
| `S_CREST_MESSAGE` | glyph, type, skill. Type 1 and 2: too little money or points, 3: known already, 4: a skill is missing, 5: learned, 6: off its cooldown, 7: free of MP |
| `S_SHOW_CREST_LEARN` | empty; the client points to new glyphs after a level |
| `S_CREST_UPGRADE_INFO` | the old and the new glyph |
| `C_CREST_DISAPPLY_ALL` | one byte: the player has said yes |
| `C_CREST_APPLY_LIST` | a whole set; the client keeps the sets itself |

After a refusal the server sends the state again, because the client has switched the glyph already.

## Monster loot and periodic abnormalities (2026-12-11)

- A kill spawns one `S_SPAWN_DROPITEM` per bag that rolls, using the configured loot bag chance, item weight and amount range. An `IMMEDIATE` drop answers `C_TRY_LOOT_DROPITEM` with `S_LOOT_DROPITEM` and `S_DESPAWN_DROPITEM`, then `S_ABNORMALITY_BEGIN` for its linked skill's abnormality; it sends no loot popup and no inventory update. `Expiry` is the time in ms that the drop is still kept for its owners, and `Explode` lets it fall. Whoever loads the map later gets the drops lying there without `Explode` and with the time that is left.
- A periodic abnormality effect sends `S_CREATURE_CHANGE_HP` or `S_PLAYER_CHANGE_MP` (`Type` 1) on each tick, starting one interval after `S_ABNORMALITY_BEGIN` and including a tick at the end time, before `S_ABNORMALITY_END`. There is no shared one-second beat between abnormalities. `AbnormalityEffect@method` 3 is a fraction of the maximum, others a flat amount, and `tickInterval` is in seconds; 0 ticks every second (mote abnormalities `1610`, `1630`, `2000`, `2010` and `2020`).

## Party quest sharing (2026-12-08)

The journal Share action sends `C_REQUEST_SHARE_QUEST` with the quest ID. The server delivers an offer ID through `S_CHAT` to other party members in the same world space. A recipient's `C_CHAT` reply must match its outstanding offer ID and the original party. Wrong IDs leave the pending offer intact. A matching reply consumes it once. The existing `C_ANS_QUEST_SHARE` schema carries a single boolean and the chat flow ignores it. The payloads for `S_ASK_QUEST_SHARE` and `S_CANCEL_QUEST_SHARE` remain unverified for GF `115.02`.

## Quest guide placement and combat follow-up (2026-12-06)

- The NPC spawn packet serializes a 16-bit heading immediately after XYZ. Quest-guide territory rows carry separate positions and headings even when the same template repeats within 200 units. The server keeps those authored placements and sends their headings in `S_SPAWN_NPC`. The client mesh orientation has not been checked on the desktop.
- `S_PLAYER_STAT_UPDATE` carries attack and defence of gear at the class's own Power and Endurance, and in the bonus fields what changes of those two add. Its physical and magical fields hold the gear's values, their bonuses the passivities and abnormalities. The impact and balance factors are class values without gear. The server fills them this way; `TotalAttack` and `TotalDefense`, which it does not know, repeat the maximum attack and the defence.
- Profile slots: 1 weapon, 3 to 5 body, hands and feet, 6/7 earrings, 8/9 rings, 10 necklace, 11 underwear, 12 hair and 13 face accessory, 14 to 18 styles, 19 belt, 20 brooch, 21 footprint, 22 holy thing, 23 relic. The GF client maps part names to all of them except the brooch, whose number is the only one the client leaves free.
- Attack-speed effects update `S_PLAYER_STAT_UPDATE.AttackSpeedBonus`. A cast snapshots its effective speed and sends it in `S_ACTION_STAGE.Speed`. Server stage and impact deadlines use that speed. The client-side presentation still needs a desktop check.
- A reach objective can immediately activate a movie task. The movement handler sends `S_PLAY_MOVIE` on entry, and `C_END_MOVIE` advances the saved task. For Valorous Service uses movie 3003.

## Quest branches and combat follow-up

A manual branch uses the NPC dialog and its current dialog ID and button index. The server verifies the active quest step and the authored destination before crediting contact. Automatic branches select from the same destination list by weight. An encrypted fixture selected a separate ending, then verified the saved terminal task, the displayed reward and the awarded item.

The revive-cancel handler resets the death context and reopens the ordinary death panel (`S_SHOW_DEAD_UI`: two 32-bit values, a boolean and two more 32-bit values). The emulator sends the default panel only while dead. Encrypted loopback verifies the cancel reply followed by a normal revive. The GF desktop still needs to confirm the panel and field values.

The GF air-reaction controller sends a 24-byte `C_NOTIFY_LOCATION_IN_REACTION` with the behavior ID and three coordinates. The periodic movement controller sends a 32-byte `C_UPDATE_REACTION_POS` with a 32-bit sequence and checksum before the same behavior and position fields. The checksum calculation skips its own field. The behavior ID is the reaction as a skill (`ReactionSkillId`), not its action ID. The server checks the current behavior and limits movement to the active reaction's path, which begins at the client's first report and may lead down over an edge. The Rust schemas reproduce the GF wire layouts in byte fixtures.

The GF `S_EACH_SKILL_RESULT` decoder reads all four reaction flags, the position and heading, reaction skill, stage and ID, and the linked animation entries. The grounded path constructs a local `S_ACTION_STAGE` from these fields. The air path also consults the original skill's targeting and authored air-reaction data. The GF `ReactionData` table has grounded knockdown animations for player templates. [Skill result definition](https://raw.githubusercontent.com/tera-toolbox/tera-data/master/definitions/S_EACH_SKILL_RESULT.15.def)

The GF client sends a 16-byte `C_REQUEST_ABNORMALITY_TOOLTIP_VALUE` with target and abnormality ID. Its local writer and linked-list reader agree on a 20-byte fixed `S_ABNORMALITY_TOOLTIP_VALUE` area and entries containing a 32-bit effect type and a float. The server replies for an active abnormality on the local player or a visible peer. It uses each effect's first authored numeric value from GF DataCenter, following the client's local tooltip writer. Values that require runtime calculations remain open. [Tooltip request](https://raw.githubusercontent.com/tera-toolbox/tera-data/master/definitions/C_REQUEST_ABNORMALITY_TOOLTIP_VALUE.1.def) · [Tooltip response](https://raw.githubusercontent.com/tera-toolbox/tera-data/master/definitions/S_ABNORMALITY_TOOLTIP_VALUE.1.def)

## Quest kill updates, item mixing and the boss counter

`S_UPDATE_QUEST` uses linked dialog and goal arrays, quest ID, database ID, a collection count and a task flag. The task ID travels in `S_QUEST_INFO`. A GF trace for **To Protect the Sorrow Tree** showed the new talk objective at zero without a final 1/1 update for Agitated Ghilliedhu. The player reported red markers on surviving monsters. When a hunt advances to another task, the server now sends the committed counts with `StepCompleted` set and no old targets before replacing the journal. Terminal hunts retain their counts in the turn-in update. The effect on GF markers needs a desktop check.

`C_MERGE_ITEM` carries two places in the bag, each a pocket and a slot (four `int32`): the dragged item and the one it was dropped on. For two timed items of the same `periodItemCategoryId` it adds the time of the first to the second, without a contract. Timed items carry their end as Unix seconds in `AvailableUntil` (`S_ITEMLIST`, `S_VIEW_WARE_EX`; 0 for none), while `SecRemaining` in `S_SHOW_ITEM_TOOLTIP` holds the seconds left (-2 for none). `S_SKILL_PERIOD` lists the skills that end; the client forgets its earlier list each time.

The type-33 candidate flow accepts two item references in `C_MERGE_ITEM` and the contract ID in `C_MERGE_ITEM_EXECUTE`. Start and completion use `S_REQUEST_CONTRACT`, `S_MERGE_ITEM_EXECUTE_RESULT` and `S_CANCEL_CONTRACT`. The client can cancel before execution. The server waits for the authored prepare time and checks the current quest and selected inventory stack again at commit. `C_USE_ITEM` on an item with a recipe opens the same contract. An execute request that comes early counts at the end of the time. `Amount` in `C_USE_ITEM` is how often to combine; quests do it once. The recipes of quests and all others share this flow.

The GF boss gauge shows the boss's HP bar count (`X10` on the Argon Predator) through its stack marker. The GF client reads no `BossGage@layer`, and its UI shows the marker only from `S_BOSS_GAGE_STACK_INFO`, which sets the marker frame to the stack plus one. `assets/game/combat/boss_gauge_layers.tsv` configures the bar counts (`828:5000` has 10). Rust sends the number of bars left, `ceil(hp × layers / maxHp)`, after every boss gauge update and 0 on death. The HP packet keeps the whole pool, so the bar fill still covers total HP. A desktop run disproved the display: the GF client forwards the stack to the gauge only when `WeakPointEffectData[@class].WeakPointData@useStackUIOnGage` is true for the player's class, and GF `387463` defines it only for the Glaiver, set to false. The marker therefore never appears in this client.

## NPC encounters and damage meter compatibility (2026-12-04)

The bundled GF damage meter reads four flags after the coordinates in `S_CREATURE_LIFE`. Local revives send an absolute position and clear the automatic item and passive flags. `S_ABNORMALITY_BEGIN` carries a linked effect-value list followed by the target, source, effect ID, 64-bit duration, stack count, hit cylinder and reason. `S_ABNORMALITY_REFRESH` carries the target, effect ID, 64-bit duration and stack count. Static inspection identified these layouts. The Rust golden vectors and encrypted revive and abnormality tests exercise them. [Creature life definition](https://github.com/tera-toolbox/tera-data/blob/master/definitions/S_CREATURE_LIFE.3.def) · [Abnormality begin definition](https://github.com/tera-toolbox/tera-data/blob/master/definitions/S_ABNORMALITY_BEGIN.5.def) · [Abnormality refresh definition](https://github.com/tera-toolbox/tera-data/blob/master/definitions/S_ABNORMALITY_REFRESH.2.def)

A trainer opens the learning window with contract 27, which has to carry an ID above 0. The client then sends `C_SKILL_LEARN_LIST` with that ID; closing the window sends `C_CANCEL_CONTRACT`, and `S_CANCEL_CONTRACT` closes it from the server. `S_NPC_MENU_SELECT` opens a window only for the types 5, 28, 63 and 97.

The trade broker opens with contract 28 and closes with `C_TRADE_BROKER_CLOSE`. The client asks for each list itself. Before an item is registered it sends `C_TRADE_BROKER_INPUT_PRICE`; `S_TRADE_BROKER_INPUT_PRICE` opens the window for the price and ends with the fee rate as a double, by which the client works out the fee it shows. `C_TRADE_BROKER_REGISTER_ITEM` carries the price of one copy, `S_TRADE_BROKER_REGISTERED_ITEM_LIST` that of the whole offer and when it was made in Unix seconds. `C_TRADE_BROKER_WAITING_ITEM_LIST_NEW` starts with the offsets of four texts: words of the name, categories and item IDs separated by `;`, and the words as typed. `S_TRADE_BROKER_WAITING_ITEM_LIST` answers it, a page and a sort request alike; its entries are 0x64 bytes and the seller's name. After `Masterwork` all entries carry the grade of an unidentified item (0 for others), by which the client seals the picture; found offers and past sales also carry the item's rank after the item level. `C_TRADE_BROKER_BUY_IT_NOW` names an offer only. The client reads nothing of `S_TRADE_BROKER_BUY_IT_NOW` and asks for its list again. `C_TRADE_BROKER_CALC_SOLD_ITEM` and `C_TRADE_BROKER_CALC_BOUGHT_ITEM` collect what the lists of sold and bought offers show (entries of 0x6A and 0x62 bytes and the name).

The session utility and login replies use generated packets. The encrypted world fixture decodes the account reply and playtime response. The server accepts `C_CLIENT_LOG`, `C_HARDWARE_INFO` and `C_UPDATE_CONTENTS_PLAYTIME` as reports without a local response. The observed matchmaking, Apex, battle pass, guild perk and servant requests still need version-specific reply evidence.

An NPC action schedules each authored hit separately. Its result and HP changes go to sessions that track the NPC. The optional deadline queue revalidates the action before each hit. In Stepstone zone `9828`, the server reads encounter placements from the active task in `instanceQuests` and rebuilds the scene from saved progress.


## 1. Launcher IPC (`WM_COPYDATA`)

Unmodified `TERA.exe` (GF `115.02`) locates a launcher window with class `LAUNCHER_CLASS` and title `LAUNCHER_WINDOW`, and exchanges synchronous `WM_COPYDATA` (`0x004A`) messages. The launcher **must** return `TRUE (1)` for all `WM_COPYDATA` events.

| Client → Launcher (`dwData`) | Purpose | Launcher → Client Reply (`dwData`) | Payload Format |
| :--- | :--- | :--- | :--- |
| `1` | Request account name | `2` | Raw UTF-16LE bytes (no null terminator) |
| `3` | Request session ticket | `4` | Raw UTF-8 bytes (no null terminator) |
| `5` | Request server list | `6` | Protobuf `ServerList` (`proto2`, UTF-16LE string fields; omit `host` when IPv4 `address` is non-zero) |
| `7` | Enter lobby / world | `8` | Echo request payload back |
| `1000` | Game process started | *(none)* | Client path (520 bytes) |
| `1001` / `1003` | Engine / lobby ready | *(none)* | Empty |
| `1002` | Game exiting | *(none)* | Empty |

Launch command line: `TERA.exe -LANGUAGEEXT=EUR`.

## 2. TCP Handshake & Pike Stream Cipher

1. Server immediately sends 4 unencrypted bytes: `01 00 00 00`.
2. Client sends `clientKey1` (128 bytes); server sends `serverKey1` (128 bytes).
3. Client sends `clientKey2` (128 bytes); server sends `serverKey2` (128 bytes).
4. Session key derivation (`ShiftRight` / `ShiftLeft` are cyclic 128-byte rotations):
   - `c2sKey = ShiftRight(serverKey1, 67) ^ clientKey1 ^ ShiftLeft(clientKey2, 29)`
   - Initialize `clientToServer = Pike(c2sKey)`.
   - `s2cKey = clientToServer.Apply(ShiftRight(serverKey2, 41))` (advances `clientToServer` by 128 bytes).
   - Initialize `serverToClient = Pike(s2cKey)`.
5. `Pike` key expansion:
   - 680-byte buffer: `buf[0] = 128`, `buf[1..679] = key[i % 128]`.
   - 34 rounds (`offset = 0, 20, ..., 660`): compute SHA-0 (no 1-bit rotation in message schedule) over all 680 bytes and write the 5 state words as little-endian `uint32` into `buf[offset..offset+20]`.
   - Load 3 registers of sizes `55` (tap `31`), `57` (tap `50`), `58` (tap `39`).
   - Majority clocking on carry bits; each stepped register computes `(sum, carry) = overflowing_add(buf[pos1], buf[pos2])` without mutating `buf`; output word is `r0.sum ^ r1.sum ^ r2.sum`.

## 3. Packet Framing

Every encrypted packet starts with a 4-byte little-endian header:
- `uint16 length` — total packet size in bytes (including the 4-byte header)
- `uint16 opcode` — packet opcode ID

Variable-length fields use absolute `uint16` offsets from byte 0 of the packet:
- **Strings:** null-terminated UTF-16LE.
- **Linked arrays:** header `(uint16 count, uint16 firstOffset)`; each element begins with `(uint16 hereOffset, uint16 nextOffset)`.

## 4. Core GF `115.02` Opcodes

| Opcode Name | ID | Direction | Status |
| :--- | ---: | :--- | :--- |
| `C_CHECK_VERSION` | `19900` | C→S | Implemented |
| `S_CHECK_VERSION` | `19901` | S→C | Implemented |
| `C_LOGIN_ARBITER` | `40075` | C→S | Observed with the official client in the local login flow |
| `S_LOADING_SCREEN_CONTROL_INFO` | `44204` | S→C | Implemented |
| `S_REMAIN_PLAY_TIME` | `50996` | S→C | Implemented |
| `S_LOGIN_ARBITER` | `43140` | S→C | Implemented |
| `S_LOGIN_ACCOUNT_INFO` | `56026` | S→C | Implemented |
| `C_GET_USER_LIST` | `49866` | C→S | Implemented |
| `S_GET_USER_LIST` | `39197` | S→C | SQLite-backed character list, observed in the lobby |
| `C_SET_VISIBLE_RANGE` | `38644` | C→S | Mapped |
| `C_HARDWARE_INFO` | `43849` | C→S | Mapped |
| `C_CAN_CREATE_USER` / `S_CAN_CREATE_USER` | `41834` / `51407` | C↔S | Implemented |
| `C_CREATE_USER` / `S_CREATE_USER` | `61692` / `21098` | C↔S | Observed creating a character |
| `C_SELECT_USER` / `S_SELECT_USER` | `42040` / `58624` | C↔S | Observed selecting a character |
| `S_LOGIN` / `S_LOAD_TOPO` / `S_SPAWN_ME` | `37454` / `47256` / `64411` | S→C | Observed on world entry |

## 5. Client Evidence and Headless Coverage

- The target identity is the executable SHA-256 in [Status](STATUS.md). On the packed file, REA with Ghidra 12.1.4 decompiled the PE entry point. The decoded function is 391 bytes and contains bit-stream decoding and back-reference copying consistent with a decompression stub. Evidence `ev_874b6a83a5bd2b47d943c2e1dd758cca486ba74be53b87fa79e07790d7b4feb2`.
- A search for `C_RETURN_TO_LOBBY`, `S_RETURN_TO_LOBBY`, `S_EACH_SKILL_RESULT`, and `S_SPAWN_USER` returned zero matches in Ghidra's defined-string inventory. The search covers defined strings in the packed file, and the corresponding gameplay handlers remain unresolved. Evidence `ev_ba888a0a441797286face83aed4fd5306489a71150a18c10c14c01ae34dc7199`.
- The tera-arise serializer independently describes header-relative offsets and per-element links for arrays. It was consulted as protocol documentation. [tera-arise packet serialization](https://github.com/tera-arise/arise/blob/d7dce4ea3286b5415aa2ec5d25e893f3825e0237/src/shared/game/Net/Serialization/TeraGamePacketSerializer.cs)
- The current server accepts `C_LOAD_TOPO_FIN` while awaiting a zone load and handles `C_RETURN_TO_LOBBY` with the existing header-only `S_RETURN_TO_LOBBY` schema. The loopback tests exercise these paths with a synthetic client. Live verification remains open for return-to-lobby, `S_EACH_SKILL_RESULT`, `S_SPAWN_USER`, `S_SPAWN_DROPITEM`, and `S_QUEST_INFO`.
- `TERA_OPCODE_MAP` overlays the built-in GF `115.02` numbers by canonical name. Incoming dispatch and outgoing headers use the resulting map. Collisions fail at startup. Packet body layouts use the GF `115.02` schemas.

## 6. NPC, Revive, and Equipment Evidence

- `S_NPC_LOCATION.3` carries the previous position, heading, speed, destination, and movement type for one NPC. The server sends moves to players already tracking the NPC and tests respawn at the original position with the same ID. [Movement definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_NPC_LOCATION.3.def)
- The server sends `S_SHOW_DEAD_UI` after the dead `S_CREATURE_LIFE` state, with the minutes until the automatic revival (30) and the region name of the revive point. `S_SHOW_REVIVE_UI` is another player's resurrection offer: the name of its caster, a kind (`0`; `1` and `2` belong to battlefields) and the caster's server, which the client shows behind the name when it is another than the player's own. Without a name the window says that one may get up at once. Its buttons answer `C_REVIVE_NOW` type `1` and `C_CANCEL_REVIVE`; the latter brings `S_SHOW_DEAD_UI` back. Whoever gets up gets `SMT_BATTLE_RESURRECT`, the rest of its party `SMT_BATTLE_PARTY_RESURRECT`. `C_REVIVE_NOW` type `0` restores 30% HP and loads the revive point of the section (`area/revive_points.tsv`); a section without one takes that of the section or area around it, and where none of them has one, the player revives in place. [Revive request](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_REVIVE_NOW.2.def) · [Revive UI](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SHOW_REVIVE_UI.1.def)
- `C_USE_ITEM.3` includes destination and origin vectors before the angle. The equip and unequip acknowledgements each carry two 64-bit fields. The server sends the selected character's game ID and the persisted item ID, then refreshes both inventory containers. Headless tests verify that mapping. The client's interpretation of the item ID and appearance updates still need live confirmation. [Use item](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_USE_ITEM.3.def) · [Equip](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_EQUIP_ITEM.1.def) · [Unequip](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_UNEQUIP_ITEM.2.def)
- REA/Ghidra's defined-string search in the packed GF `115.02` image returned zero matches for the NPC movement, revive, equip, and unequip packet labels. The layouts above come from community packet definitions. Headless tests exercise the emulator's implementation. Evidence `ev_42ce641044ce93afc8f4b3b9fdbce8cb4aa722cb4dc9f40762afd3e01a8e534d`.

## 7. Progression, Item, and Social Evidence

| Flow | Current evidence and unresolved scope |
| :--- | :--- |
| Quest progression | DataCenter `387463` has task IDs and links under `Quest/Tasks`. It provides per-target counts for `사냥Task`, shared counts for `그룹사냥Task`, and NPC pairs for simple `방문Task`. Quest `59901` links work-object collection to a flag item delivery. The task array in `S_QUEST_INFO.2` carries current counts in objective order. [Quest packet](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_QUEST_INFO.2.def) |
| Skill progression | `C_SKILL_LEARN_LIST` returns future class skills with level and availability. The response includes the two prerequisite array headers. The padded `C_SKILL_LEARN_REQUEST` acknowledges a granted class skill without charging. Prerequisite items and manual learning rules still need catalog evidence. [Skill list definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SKILL_LEARN_LIST.2.def) |
| Items and equipment | Local `ItemData` exposes item category, requirements, stack limits, and `linkEquipmentId`. The existing local equipment route uses slot 1. Category-to-slot rules, linked stats, persistent shop transactions, and peer appearance updates require additional data and client evidence. |
| Social contracts | `C_REQUEST_CONTRACT.1` includes a type, target name, and opaque data, and `S_REQUEST_CONTRACT.2` adds participants, a contract ID, and timing fields. Party membership currently has a local GM entry point. Native invitations still need confirmation of the party type, acceptance/cancellation packets, and expiry rules. [Request](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_REQUEST_CONTRACT.1.def) · [Server contract](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_REQUEST_CONTRACT.2.def) |

## Rust interoperability

### Rust gameplay verification

An encrypted Rust fixture verifies that equipping gear updates `S_PLAYER_STAT_UPDATE` and damage, and that eligible category-matched glyphs change MP deducted and the duration in `S_START_COOLTIME_SKILL`. GF revision `387463` supplies the class passive with +60 run speed observed in the stat packet in a separate native-catalog session.

In the native-catalog session, `C_USE_ITEM` advanced quest `59909` from task 2 to task 3 for document `81257`. A request for an invalid inventory instance left the quest unchanged. Repeat use left the new task unchanged. Reading completes task 2 and removes the note; task 3 lists it again, and task cleanup removes only what the player still holds, so the Dougal visit never waits for it (#46). The page is sent as an item dialog: `S_DIALOG` without a speaker (`GameId` 0), type 4 and the item in `Key1`, which the client titles with the name of the item (#29). The last page of a letter names its closing button (`<CLOSEPAGEBUTTON>`). The client draws that one only when the server sends no buttons, and whether it closes the window is unknown, so the server sends a button of its own with that label. All of this is read in the client; only the text of the letter has been seen on desktop. The session also received `S_NPC_LOCATION` for ambient NPC `599:124` moving to a waypoint. These observations are from encrypted loopback.

Every `C_REQUEST_CONTRACT` is answered with `S_REPLY_REQUEST_CONTRACT` first, whatever its type and outcome: the client sets a pending flag when it asks, drops every later contract request while the flag is set, and only this reply clears it. The Rust merchant flow then answers type 9 with `S_REQUEST_CONTRACT` and an initial `S_STORE_BASKET`. Basket add and commit requests are scoped to the current character and contract. The headless fixture checks that the committed result matches the quoted prices, and that stale items, insufficient gold, or departure cannot partially settle the basket. `C_USE_ITEM` registers configured companions from the character's selected stack, and the server refreshes the inventory only after a successful transaction.

Token shops use contract type 20. `C_USE_ITEM` on a token answers with `S_REQUEST_CONTRACT` and `S_MEDAL_STORE_SELL_LIST` (menu ID for the title, tokens owned, token item, tabs named by `StrSheet_Npc`, and 26-byte offers with limit fields). `C_MEDAL_STORE_BUY_ADD_BASKET` and `_BUY_DEL_BASKET` answer with `S_MEDAL_STORE_BASKET`, which lists whole stacks. After `C_MEDAL_STORE_COMMIT` the server ends the contract with `S_ACCEPT_CONTRACT`. The client's store window answers that packet, for every contract type it handles, with `C_REQUEST_CONTRACT` of the same type, the accepted `RecipientId` as target and the menu ID both as `Param` and as four bytes of data. The server must open a new contract then, or the window keeps the old one. All of this comes from reading the client, not from a desktop session.

Rust spawns configured storefront actors with `S_SPAWN_NPC`. `C_NPC_CONTACT` opens `S_DIALOG`, and the matching `C_DIALOG` choice opens the contract for that actor. The contract frames precede `S_DIALOG_CLOSE`, whose target is the player's game ID, matching the C# sequence. Encrypted tests cover dialog choice IDs, range, and two overlapping storefronts with different prices.

Rust also spawns configured `QuestActors` and builds choices from the normalized quest journal and catalog. NPC contact can offer eligible quests, show story dialogue, credit visit or delivery objectives, and complete ready quests through a single SQLite transaction with progression, inventory rewards, completion state, and automatic follow-ups. `C_COMPLETE_QUEST` asks whether a quest is completed and `S_COMPLETE_QUEST` answers it; `C_DIALOG_EVENT` is accepted as a no-response event. The current implementation passes `cargo check`; encrypted quest-dialog behavior and official-client rendering have not been verified yet.

The Rust gathering flow uses `S_SPAWN_COLLECTION`, `C_COLLECTION_PICKSTART` and `S_COLLECTION_PICKSTART` for a visible in-range node. An accepted `C_COLLECTION_PICKEND` cancels the attempt. The timed result uses `S_COLLECTION_PICKEND` with type 3 on success, followed by `S_DESPAWN_COLLECTION` and the inventory refresh. Respawns allocate a fresh game ID. Escorted quest NPCs use `S_SPAWN_NPC`, `S_NPC_LOCATION` and `S_DESPAWN_NPC`. These fixtures verify packet sequences headlessly.

Personal bank requests under contract 26 and the `S_VIEW_WARE_EX` response use container 1. SQLite stores the vault as container 100. The client offset is echoed without paging. A positive money transfer excludes item identity and quantity. Zero item quantity means a whole stack. Successful deposits and withdrawals refresh `S_ITEMLIST` then `S_VIEW_WARE_EX`. A move or sort refreshes only the warehouse.

GF sends a 44-byte `C_MOVE_WARE_POS` with the source instance ID and a 16-byte `C_WAREHOUSE_AUTO_SORT` with container 1, offset 0 and page size 72. The server validates the source ID before moving or swapping. Both transfer requests are 64 bytes; in `C_GET_WARE_ITEM` the item template follows the instance ID and precedes the quantity, and it must match the stored stack. A right-click withdrawal sends -1 for pocket and slot and asks for automatic placement; without a free slot the server answers `SMT_INVEN_FULL`. A right-click deposit names slot 0 even when it is occupied, so an incompatible deposit to slot 0 is placed automatically (`SMT_WAREHOUSE_FULL` when nothing is free).

Money transfers set both slots to -1. A deposit has -1 for source pocket and template with zero instance ID and quantity; a withdrawal has all bits set for instance ID and quantity with zero template and pocket. The server checks each combination before it changes a balance.

Rust sends `S_INVEN_USERDATA`, batched `S_ITEMLIST` frames, and `S_USER_ITEMLEVEL_INFO` on world entry. Equipment changes send `S_USER_EXTERNAL_CHANGE` to the owner and visible peers. The encrypted integration fixture exercised the warehouse contract, sorting, item ownership, whole-stack transfers, and reconnect persistence. The saved journal uses `S_QUEST_INFO`, `S_COMPLETED_MISSION_INFO` and `S_TOGGLE_TASK_INFO_WINDOW`. Catalog and persisted skill entries are merged into `S_SKILL_LIST` with their active or passive flags. The GF client fills the hotbar itself, but only from a successful `S_SKILL_LEARN_RESULT` (bools `Success`, `Forced`, then u32 `OldSkill`, `NewSkill`): it replaces `OldSkill` in its slots with `NewSkill`, or places `NewSkill` in the class's `DefaultShortcutData` column or a free slot; `Forced = 0` also plays the learn notification. `S_SKILL_LIST` never changes the hotbar. A level-up sends one result per newly granted active rank (with the previous rank as `OldSkill`) before the skill list, and a manual learn carries the learned rank's `PrevSkillId`. The GF trace for Shield Barrage I showed a successful manual result before the new skill list, with no visible shortcut reported. That trace lacked the crest refresh. The manual learn path sends the successful result first, followed by the skill list, inventory refresh even for a free skill, and `S_CREST_INFO`. Its effect on visible placement needs a desktop check. The client owns slot selection and saved shortcuts.

The Rust encrypted session tests exercise `S_SPAWN_USER`, `S_USER_LOCATION` and `S_DESPAWN_USER` across two sessions. They also cover whisper and block behavior, the party contract with `C_REPLY_THROUGH_ARBITER_CONTRACT`, `S_PARTY_MEMBER_LIST` for both clients and membership cleanup. Sender and recipient use separate outbound cipher state. Peer packets can arrive between TCP fragments of an incoming packet.

A C# headless client exercised the Rust server on isolated ports and a disposable SQLite database. The test matched the encoded responses for version negotiation, arbiter login, populated lobby, character selection, login identity, topology, spawn and channel. It also checked the restored coordinates and heading, both scoped settings blobs, the visited-section list, and first-visit flags. Runtime opcode overlays translate the header at the transport boundary while typed codecs use the built-in opcode values.

## 8. Live First-Login Findings

The original GF `115.02` client completed version check, login, topology loading, movement, and NPC contact. The trace shows `C_DIALOG_EVENT` immediately after the dialog response and the server's corresponding `S_DIALOG_CLOSE`. It also confirms 21-byte `C_SHOW_ITEMLIST` requests and separate requests for coupon and claimable-item lists. The updated schemas, local behavior, and retest checklist are in [First Login and Client Panels](CLIENT_UI.md).

### Dialog, quest updates, and contract wire layouts

| Flow | Wire layout and emulator behavior |
| :--- | :--- |
| `C_DIALOG` | Minimum size of 28 bytes (observed live on GF `115.02`). Dialog ID at full-packet byte 12, button index at byte 16, and two 32-bit fields at bytes 20 and 24. The leading 64-bit field is treated as opaque by the emulator. |
| `S_QUEST_INFO` | Serializes an ordered array of 32-bit objective counts; each element includes the standard four-byte linked-array header. |
| `C_REPLY_THROUGH_ARBITER_CONTRACT` | Send counter and checksum, then at byte 12 the offset of the sender's name and five 32-bit values: type, ID, arbiter ID, answer (1 yes, 2 no) and -1. Name, type and both IDs come from `S_BEGIN_THROUGH_ARBITER_CONTRACT`. |
| Direct native store stream | Begins and ends category and product streams with boundary flag byte `1`. |
| Contract types | Type `63` routes to the native store, `77` to style shop (Dressing Room), and `91` to accessory transformation. The type field is at GF full-packet byte 18, as observed for the type-`91` request. |
| Solo contract responses | Sends `S_REQUEST_CONTRACT`. The native store supplies request data and streams its catalog. Style Shop supplies a four-byte promotion state and sends a linked list of marked products. The emulator uses the standard preview state and empty catalogs. GF Dressing Room menu activation still needs a desktop trace. |

Work-object template `81809` is linked to quest `59901`, task 2, by the client DataCenter's `WorkObjectData`. Achievement `5991` has a single active check condition pointing to that quest. An isolated TCP test using the real catalog completed the visit, work-object interaction, delivery, and turn-in. The server reported the corresponding achievement and timestamp. The work-object interaction and updated panel rendering remain to be observed in the desktop client.

### Guild flows

| Flow | Packets |
| :--- | :--- |
| Founding | The NPC menu sends `S_NPC_MENU_SELECT` 5. The client asks with contract 10, whose 138 data bytes hold the guild name (37 UTF-16 units) and the names of the leader's and the members' rank (16 each). Every other party member outside a guild gets `S_BEGIN_THROUGH_ARBITER_CONTRACT` with the same data and answers with `C_REPLY_THROUGH_ARBITER_CONTRACT`. `S_CREATE_GUILD_RESULT` closes the founder's window; `S_ACCEPT_CONTRACT`, `S_REJECT_CONTRACT` or `S_TIMEOVER_CONTRACT` (20 s) end the contract. |
| Window | `C_REQUEST_GUILD_INFO` kind 1 without a guild: `S_EMPTY_GUILD_WINDOW`; kind 2 (own guild) and 3 (another): `S_GUILD_INFO` with that kind; kind 5: `S_GUILD_MEMBER_LIST` in pages of 31. Status 0 is online, 2 offline, and the last-online field counts seconds. |
| Bank | The packets of the personal bank with container 3: `C_VIEW_WARE`, `C_PUT_WARE_ITEM`, `C_GET_WARE_ITEM`, `C_MOVE_WARE_POS`, `C_WAREHOUSE_AUTO_SORT`, each answered by `S_VIEW_WARE_EX`, where `Offset` is the first slot of the tab and `Slots` counts all tabs. Action 1 closes the window. `C_GET_GUILD_WARE_HISTORY` asks for a page of the log, `S_GUILD_WARE_HISTORY` brings it: 1 item taken, 2 money taken, 3 item stored, 4 money stored. |
| Quests | `C_REQUEST_GUILD_INFO` kind 6 gets `S_GUILD_QUEST_LIST`: every quest with goal, pay, state (0 free, 1 running, 2 at its goal) and seconds left, the rewards of the week, and whether the reader joined this week. Every member gets it again after a change. Accepting: `C_REQUEST_START_GUILD_QUEST`, `S_START_GUILD_QUEST`; progress: `S_UPDATE_GUILD_QUEST_STATUS`, where goal and value come the other way round than in the list; handing in: `C_REQUEST_FINISH_GUILD_QUEST`, `S_FINISH_GUILD_QUEST` and `S_GUILD_MONEY_INFO_CHANGED`; giving up: `C_REQUEST_CANCEL_GUILD_QUEST`, `S_FAIL_GUILD_QUEST`, which also tells that the time is over. `C_GET_GUILD_QUEST_WEEKLY_REWARD` takes reward 0 to 2. |
| Level and skills | `S_GUILD_LEVEL_INFO_CHANGED` (guild, level, experience since the founding), `S_GUILD_POINT_INFO_CHANGED` and `S_GUILD_ACCOUNT_LIMIT_INFO_CHANGED` (guild, new number) go to every member. `C_REQUEST_GUILD_PERK_LIST` gets `S_GUILD_PERK_LIST` with every rank the guild learned; the second flag marks those a higher rank replaces. `C_REQUEST_LEARN_GUILD_PERK` carries any number of skills, each with the rank before it. Every member gets the new list, and the master `S_RESULT_LEARN_GUILD_PERK`, after which the window marks what is new. |
| Finder | `C_REQUEST_GUILD_LIST` carries the filters (level 0, size -1 and way to join 0 stand for any; play styles are bits: 1 PvE, 2 PvP, 4 casual), `C_REQUEST_GUILD_LIST_PAGE` only a page of the same search. Both get `S_REPLY_GUILD_LIST` with up to 6 guilds, the page and the number of pages. The number under "Size" counts accounts. |
| Wars | `C_OPEN_GUILD_WAR_WINDOW` gets `S_OPEN_GUILD_WAR_WINDOW`: the wars with both sides (kills, funds spent, upkeep, whether each stands by a declaration and whether it was beyond its count), and the declarations of the week. `C_CHECK_TO_DECLARE_GUILD_WAR` (name) and `C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR` (guild) ask for the price, `C_DECLARE_GUILD_WAR` and `C_OPPOSITE_DECLARE_GUILD_WAR` pay it; refusals are system messages. `C_REQUEST_GUILD_WAR_PENALTY_INFO` asks what `C_GIVE_UP_GUILD_WAR` would cost. Both guilds get `S_START_GUILD_WAR`, `S_TOTAL_GUILD_WAR_DATA` (the number of wars) and `S_NOTIFY_GUILD_WAR_STATUS_CHANGE`, `S_NOTIFY_GUILD_WAR_INFO` comes at login. `C_VIEW_GUILD_WAR` pages through the history |
| Emblem | `C_UPDATE_GUILD_LOGO` carries the picture, empty to take it away. `S_GUILD_INFO`, `S_GUILD_NAME`, `S_SPAWN_USER` and `S_REPLY_GUILD_LIST` carry its name. A client that does not know the name sends `C_REQUEST_IMAGE_DATA` and gets `S_IMAGE_DATA`. In the character list the number after `Slot` in `S_GET_USER_LIST` stands for the picture: the client sends each number it does not know with the character in `C_GET_USER_GUILD_LOGO`, and `S_GET_USER_GUILD_LOGO` brings both back with the picture. The picture, little endian: `TERA`, version 1, width, flags (1 transparency, 2 greys); without greys the number of colours and three bytes each; the number of pixels and a byte each; with transparency the number of bits (three a pixel) and the bits in words of 32. |
| Recruiting | `C_SET_GUILD_JOIN_CONDITION` (text, lowest and highest level, way to join, play styles) gets `S_SET_GUILD_JOIN_CONDITION`, whose flag picks the client's message; members get `S_GUILD_INFO` kind 0. `C_REQUEST_SET_GUILD_WANTED_WRITING` registers the advert of a player and gets `S_REPLY_SET_GUILD_WANTED_WRITING`; after a yes the client asks for the list again. `S_REPLY_GUILD_WANTED_WRITING_LIST` has up to 8 adverts, whether the reader may register or invite, and the seconds until the next advert. An invitation from the list is `C_INVITE_USER_TO_GUILD` with ID and name. |
| Joining | An invitation raises `S_REQUEST_INVITE_GUILD_TAG`; the list has 8 guilds per page. Accepting sends `C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD` with the guild's ID, not `C_APPLY_GUILD`. The new member gets `S_GUILD_INFO` kind 0, the others `S_ADD_GUILD_MEMBER`. |
| Applying | The button "Apply" sends the same `C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD`. Without an invitation the answer is `S_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD` (guild, number of battles, at war), which opens a question and then the message box; `C_APPLY_GUILD` follows with the guild's name and the message, and the applicant reads `SMT_REQUEST_JOIN_GUILD`. Members get `S_GUILD_APPLY_COUNT`; `C_GUILD_APPLY_LIST` and its page request get `S_GUILD_APPLY_LIST`, whose flag enables both buttons. `C_ACCEPT_GUILD_APPLY` carries 1 to accept or 0 to refuse, and the player ID. |
| Changes | `S_GUILD_INFO` kind 0 at login and to everyone after somebody left; `S_UPDATE_GUILD_MEMBER` for ranks, login and logout; `S_GUILD_NAME` for the name over a character, empty to take it away. |

`S_GUILD_INFO` fields without a known meaning are named `Unk` in `schemas/guild.prot`; three of them are -1 when there is nothing.

### Native store wire layouts

Each packet uses the standard 4-byte framing header (`uint16 length`, `uint16 opcode`), two-byte string offsets, and null-terminated UTF-16LE strings. The offsets below are decimal and relative to each packet's header.

| Packet | UTF-16LE string offset slots | 32-bit field positions | Minimum fixed bytes |
| :--- | :--- | :--- | ---: |
| `S_INGAMESHOP_CATEGORY_DATA` | 4, 6, 8 | 10, 14 | 18 |
| `S_INGAMESHOP_PRODUCT_DATA` | 4, 6, 8, 10, 12, 14, 16, 18 | 20, 24, 28, 32, 36, 40 | 44 |
| `S_INGAMESHOP_PRODUCT_TAG` | 4, 6 | | 8 |
| `S_INGAMESHOP_PRODUCT_ITEMID` | 4, 6 | | 8 |
| `S_INGAMESHOP_PRODUCT_SUBPROD` | 4, 6, 8 | 10 | 14 |

- Both direct and contract-driven native store flows emit the category stream before the product stream. Each product can be followed by tag, item-ID, and subproduct records before the next product.
- Categories and products are keyed by their first string; the first strings in the tag, item-ID, and subproduct packets identify the owning product. The detail request reads a string offset at byte 4 to look up that product key.
- The remaining string meanings, numeric values, and item-ID string syntax require evidence before streaming the local catalog. The installed GF client SHA-256 matched [Status](STATUS.md). GF acceptance of populated layouts requires a desktop test.
- A GF desktop trace sent a 36-byte `C_REQUEST_CONTRACT` with type 63 and later a 20-byte `C_CANCEL_CONTRACT` with contract type and ID at bytes 12 and 16.

### Style purchases and companion requests

| Request | Wire layout |
| :--- | :--- |
| `C_STYLE_SHOP_BUY_REPUTATION_ITEM` and `C_STYLE_SHOP_BUY_TCAT_ITEM` | Minimum 16 bytes; 32-bit item selection at byte 12; requires an active type-77 contract. The TCAT acknowledgement carries a single byte; the reputation success packet is header-only. |
| `C_BUY_INGAMESTORE_TCATPRODUCT` | Minimum 24 bytes; type-63 contract ID at byte 12 followed by two 32-bit values at bytes 16 and 20. |
| `C_REQUEST_SERVANT_INFO_LIST` | 13 bytes, no send counter: own game ID at byte 4, a mode at byte 12 (1 at login, where it arrives after `S_LOAD_TOPO` and before `C_LOAD_TOPO_FIN`). `S_REQUEST_SERVANT_INFO_LIST` repeats the mode and adds the storage size. |
| `C_REQUEST_SPAWN_SERVANT` | 24 bytes with send counter: servant ID at byte 12, the companion's own ID at byte 16. Answered with `S_REQUEST_SPAWN_SERVANT`, or `S_REQUEST_DESPAWN_SERVANT` when that companion is out. |
| `C_SERVANT_ABILITY` | 16 bytes, no send counter: the actor of the companion that is out at byte 4, the ability at byte 12. `S_SERVANT_ABILITY` answers with all abilities and whether they are on; it names the actor, too, and the client drops it for any other. |
| `C_USE_SERVANT_FEED_ITEM` | 32 bytes with send counter: the companion's own ID at byte 12, the item as a 64-bit number at byte 20, how many at byte 28. A right click on food in the bag asks `C_REQUEST_ACTIVE_SERVANT_ENERGY` (4 bytes) first and takes the energy and the most from `S_RESPONSE_ACTIVE_SERVANT_ENERGY`. |
| `S_CHANGE_SERVANT_ENERGY` | 28 bytes. The client reads the companion's own ID at byte 12 and the energy at byte 24; the meaning of byte 20 is unknown. |
| `C_CHANGE_SERVANT_NAME` | At least 22 bytes with send counter: the place of the name at byte 12, the companion's own ID at byte 14. |
| `C_DELETE_SERVANT` | 20 bytes with send counter: the companion's own ID at byte 12, sent after the player has confirmed. `S_DELETE_SERVANT` repeats the ID; the client ignores it when the flag at byte 12 is 0. |
| `C_EQUIP_SERVANT_ITEM` | 32 bytes with send counter: the player's own game ID at byte 12, the pocket at byte 20, the slot of the item at byte 24, then 0. Sent for a bound piece only; one that is not bound yet comes as `C_REQUEST_CONTRACT` type 32 with the instance. `S_EQUIP_SERVANT_ITEM` carries a flag at byte 4, the actor at byte 5, the item at byte 13 and its instance at byte 17; the client changes the list entry of the companion that is out by itself. |
| `C_UNEQUIP_SERVANT_ITEM` | 24 bytes with send counter: the companion's own ID at byte 12, the item at byte 20. `S_UNEQUIP_SERVANT_ITEM` carries the actor at byte 4 and the companion's own ID at byte 12. |
| `C_REQUEST_CHANGE_LOOKS_SERVANT` and `C_CHANGE_LOOKS_SERVANT` | The first has no content. `S_REQUEST_CHANGE_LOOKS_SERVANT` answers with the companions, 55 bytes each and the name, as in the list but without gifts and abilities; the flag at byte 50 marks one that stays for some days only. The second has 40 bytes with send counter: the companion at byte 12, the one that is used up at byte 20, the instance of the voucher at byte 28 and its kind at byte 36. `S_CHANGE_LOOKS_SERVANT` carries one flag; the client shows its result at 1. |
| `C_REQUEST_SERVANT_LEVEL_UP` | 28 bytes with send counter: the partner that is **used up** at byte 12, the one that grows at byte 20. `S_REQUEST_SERVANT_LEVEL_UP` carries an error at byte 4, both IDs, the level at byte 24 and the fellowship before and after at bytes 28 and 32; the client reads the rest only at error 0. |
| `C_REQUEST_SERVANT_EVOLUTION` and `C_REQUEST_SERVANT_COMPOSE` | 20 and 28 bytes with send counter: one or two companions from byte 12 on. The new companion comes with `S_REGISTER_SERVANT_RESULT`. |
| `C_REQUEST_ABILITY_TRANSFER` | At least 32 bytes with send counter: number and place of the abilities at bytes 12 and 14, the partner that learns at byte 16, the companion that loses them at byte 24, then 8 bytes for each ability. |
| `C_DELETE_SERVANT_ABILITY` and `C_CHANGE_SERVANT_CONDITIONAL_SKILL` | 24 bytes with send counter: the companion at byte 12, the ability or gifted skill at byte 20. |
| `C_REQUEST_CONTRACT` type 99 | opens the window that gives a pet experience; its data is the ID of the pet, 8 bytes. `C_PET_LEVEL_UP_ITEM_ADD_TO_LIST` and `C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST` change the list (eight places in the client), and `S_CONTRACT_PET_LEVEL_UP_ITEM_LIST_UPDATE` answers with the whole list and what would come of it. `C_REQUEST_PET_CONSUME_EXP_ITEM` agrees; the contract ends with that. |
| Requests of adventures | No send counter. `C_REQUEST_SERVANT_ADVENTURE_LIST` has 5 bytes, 1 at login and 0 from the window; the answer carries it back at byte 8, then the limits per character (-1 for none) and per account and how many of the account are away, and 24 bytes for each partner with the seconds that are left. `C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID` names area, kind of partner and companion, and gets them back with the seconds. The others name the companion at byte 4; `C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE` adds the area, `C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME` the ticket and how many. Their answers begin with an error, 0 for success; at any other the client shows its own message. |
| `S_OPEN_CHANGE_CHARACTER_NAME_POPUP`, `C_REQUEST_USABLE_CHARACTER_NAME` and `C_REQUEST_CHANGE_CHARACTER_NAME` | The first has no content and opens the window for a new name, which the client does not when the character is in a party or a duel. The requests carry the name at byte 6, its offset at byte 4. `S_RESULT_USABLE_CHARACTER_NAME` answers the first of them with a number at byte 4: 0 lets the player confirm, 1 says the name is taken, 2 that nobody may have it. `S_RESULT_CHANGE_CHARACTER_NAME` has one flag, at which the client writes the name it asked for over its own character. Closing the window sends nothing. `S_USER_CHANGE_NAME` (offset of the name at byte 4, the player at byte 6) changes the name of another player. |
| `S_ITEM_COLORING_BAG` | What lies in the dye window (contract 43): offset of a text at byte 4, piece 6, its kind 14, its colour now 18, the dye 22, a changed look 26, enchant 30, masterwork 34, the seconds the colour stays 35 (-1 for good) and awakening 39. The client asks with `C_ITEM_COLORING_ADD_ITEM` (piece at byte 12), `C_ITEM_COLORING_REMOVE_ITEM` (4), `C_CHANGE_ITEM_COLORING_POTION` (kind at 12) and `C_REMOVE_COLORING_POTION`. `C_ITEM_COLORING_SET_COLOR` (colour at 12) and `C_REQUEST_ITEM_COLORING_VALUE` follow each other and dye; `S_RESULT_ITEM_COLORING` has one flag. A colour has a byte each for blue, green and red, scaled to the brightest of them or 1, and one for that brightness as a share of the most there is. |
| `S_PREPARE_CHANGE_USER_APPEARANCE` | Kind at byte 4 (1 race, 2 gender, 3 appearance) and seconds at byte 8. `C_CANCEL_PREPARE_CHANGE_USER_APPEARANCE` stops the countdown and `S_CANCEL_PREPARE_CHANGE_USER_APPEARANCE` confirms it. `S_START_CHANGE_USER_APPEARANCE` opens the screen: offset and length of face and body data at bytes 4 and 8, kind 12, player 16, gender 20, race 24, class 28, gear 32, appearance 72, models 80, dyes 120, appearance version 176. `C_COMMIT_CHANGE_USER_APPEARANCE` has the fields of `C_CREATE_USER` without name and second flag; `C_CANCEL_CHANGE_USER_APPEARANCE` has the kind. `S_END_CHANGE_USER_APPEARANCE` has two flags, of which the client reads the second: 1 restarts it, 0 fades out to the world. The eight bytes of an appearance are 101, skin, face, decal, hair, hair colour, voice and decoration. |
| `S_CHANGE_LOOKS_PREMIUM_START` | Opens the hair shop (contract 92): contract at byte 4, coupon at byte 8. `C_CHANGE_LOOKS_PREMIUM_TRY` has a list of chosen styles (count at byte 4, offset at byte 6, one number each) and the contract at byte 8; `S_CHANGE_LOOKS_PREMIUM_RESULT` the contract and the style. `C_COMMIT_FACE_BONE_DATA` keeps what was tried on: offset and length of the face data at bytes 4 and 6, contract 8. `S_USER_CHANGE_FACE_CUSTOM` shows a new face: offset and length of its data, player 8, appearance 16. |
| `C_REQUEST_ACCESSORY_COST_INFO` | Contract (91) at byte 4 and piece at byte 8. `S_RESPONSE_ACCESSORY_COST_INFO` names the price: whether it is paid now at byte 4, item 8, amount 16; without an item the client asks for nothing. `C_COMMIT_ACCESSORY_TRANSFORM` has the contract at byte 12, the piece at 16 and ten floats from byte 24: scale, three turns, three shifts and three that have no slider. `S_COMMIT_ACCESSORY_TRANSFORM_RESULT` has one flag. `S_ITEM_TRANSFORM_DATA` shows a fitting: player 4, kind of the piece 12, the floats from 16, and a flag at 56. |
| `C_CONFIRM_SERVANT_AUTO_FEED_INFO` and `C_CONFIRM_SERVANT_AUTO_POTION_INFO` | 28 bytes with send counter: two items, each followed by its percentage, from byte 12 on. The answers to `C_REQUEST_SERVANT_AUTO_FEED_INFO` and `C_REQUEST_SERVANT_AUTO_POTION_INFO` carry the same four numbers from byte 4 on. The confirmation has no content; the client closes the window at it. |
| `C_REQUEST_DESPAWN_SERVANT` and `C_SHOW_PETMANAGER` | `C_REQUEST_DESPAWN_SERVANT` is 12 bytes, only the send counter and checksum; `C_SHOW_PETMANAGER` queries pet-manager state without payload fields. |

What the names of the companion requests rest on:

- **Confirmed**, by the button or dialog of the client that sends them: `C_REQUEST_SPAWN_SERVANT`, `C_REQUEST_DESPAWN_SERVANT`, `C_DELETE_SERVANT`, `C_CHANGE_SERVANT_NAME` (50342), `C_DELETE_SERVANT_ABILITY` (48768, the dialog that removes a skill), `C_CHANGE_SERVANT_CONDITIONAL_SKILL` (51638, the dialog that changes a gifted skill), `C_SERVANT_ABILITY`, `C_REQUEST_SERVANT_AUTO_FEED_INFO`, `C_REQUEST_SERVANT_AUTO_POTION_INFO`, `C_UNEQUIP_SERVANT_ITEM`, `C_REQUEST_CHANGE_LOOKS_SERVANT` and `C_CHANGE_LOOKS_SERVANT`. The three with a number had each other's names before.
- **Inferred**, from what the client checks or sends with them: `C_CONFIRM_SERVANT_AUTO_FEED_INFO` and `C_CONFIRM_SERVANT_AUTO_POTION_INFO` (one button sends both), `C_EQUIP_SERVANT_ITEM`, `C_USE_SERVANT_FEED_ITEM` and `C_REQUEST_ACTIVE_SERVANT_ENERGY`.
- **Confirmed**, by the task of the client that sends them and the companions it names: `C_REQUEST_SERVANT_LEVEL_UP`, `C_REQUEST_ABILITY_TRANSFER` and contract 99. **Inferred** from their contents: `C_REQUEST_SERVANT_EVOLUTION`, `C_REQUEST_SERVANT_COMPOSE` and the three requests of that contract.
- **Unknown**, only named by the opcode table: `C_REQUEST_SERVANT_INFO_LIST` and `C_START_SERVANT_ACTIVE_SKILL`. The six requests of adventures are **Inferred** from what their answers change in the client.

The client reads `S_REQUEST_SERVANT_INFO_LIST`, `S_REQUEST_SPAWN_SERVANT`, `S_REQUEST_DESPAWN_SERVANT` and `S_REGISTER_SERVANT_RESULT` at the offsets of `schemas/companions.prot`. In the spawn packet it ignores the gift list, and the server fills bytes 52 and 56 with the NPC template and hunting zone (1023 for every companion). A despawn with reason 1 removes the actor at once. The last field of `S_REGISTER_SERVANT_RESULT` is 1 after a fusion and 2 after an evolution; the client ignores other values, and items send 0. Companions walk with `S_NPC_LOCATION`. Using a companion item answers with `S_REGISTER_SERVANT_RESULT`, the inventory and the list with mode 0; a full storage answers `SMT_CANNOT_GET_SERVANT_FULL_STORAGE` and keeps the item.

### Skill cooldowns and NPC quest markers

- GF DataCenter `387463` supplies individual skill timers in `SkillData/Skill/Precondition.coolTime` in milliseconds and charge limits in `maxStack`. The catalog indexes positive timers by character template and skill ID. For template `10813`, skills `60199`, `140199`, and `160199` have 12,000, 4,000, and 8,000 ms timers. The emulator spends available charges, recharges them in order, and sends `S_CANNOT_START_SKILL` if no charge is ready. The GF cooldown packet carries the 64-bit player skill ID, the duration, used charge count, and next-charge timer. [Cooldown packet definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_START_COOLTIME_SKILL.4.def) · [Cast rejection definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_CANNOT_START_SKILL.4.def)
- The GF Glaiver desktop trace sent `140100` for the dodge. Its actual cast row has no individual cooldown and costs 100 MP. The learned `140199` row redirects to `140100` through `ConnectSkill.redirectSkill` and carries the 4,000 ms timer. The server applies the bar skill's timer to a uniquely linked default redirect and deducts `Precondition/Cost.mp` from the actual cast. It rejects insufficient-MP casts before consuming a charge. The dodge declares `Action/MoveInvincible` from 0 to 1,000 ms and has zero attack. The server models the immediate invulnerability window and excludes this zero-attack counter from generic damage. GF also sent a 24-byte `C_CANCEL_SKILL` with the skill ID at byte 12 and cancellation reason at byte 20.
- `S_QUEST_VILLAGER_INFO` writes a 64-bit NPC game ID at byte 4, a 32-bit marker at byte 12, and a flag at byte 16. Ordinary quests use marker values 21, 19, and 4 for available, active, and ready to turn in; missions (type 1) use 13, 11, and 2. Turn-in takes priority over active for an NPC task's target whenever the current task pays a reward group, and repeatable quests add one to available and active values. Per-type tables also cover guild (25/23/5), daily (29/27/6) and three further quest types. GF defines quest `59902` as a mission and points its first task to Anya at hunting zone `599`, template `122`. The updated route sends the mission value and clears it with 0. Rendered markers need a desktop retest.
- Individual cooldowns and default redirects cover the registered cast requests. The server now plays multiple animation stages, uses one extracted impact time per skill, and regenerates MP. Shared categories, conditional redirects, per-impact targeting and skill-specific effects remain open.

### Stepstone skill and interaction follow-up

- Castanic Skirmish Running `9020100` uses normal cooldown packet fields with no stack counters and applies self-abnormality `90300` after the 300 ms targeting delay. GF declares 180,000 ms and +30 combat movement speed for that abnormality. Rust sends the movement bonus in the stat update when in combat. The reported `1000/1000` display has no matching desktop packet capture yet.
- Warrior Evasive Roll `20100` declares a zero individual cooldown and a 500-point `Precondition/Cost.st`. Rust sends `S_PLAYER_CHANGE_STAMINA` for spending and recovery and rejects insufficient RE. The packet carries the current value, the base maximum and a maximum bonus, followed by two zero fields. The client displays the maximum as base plus bonus. An earlier layout sent the change in the bonus field, so the client showed `1000/1000` after a roll and a maximum of about 1,600 after recovery.
- The NPC menu uses dialog type 1: the GF client opens its menu window, the only one that lists quest entries, for type 1 alone; type 0 and every other type open the conversation window. Selecting a localized quest offer opens type 2 with a new dialog ID and one `Accept` bar (button type 5), followed by a separate accept or close response. After a turn-in the NPC menu reopens in the same conversation when the NPC still has quests or services, so the next quest is picked from the list rather than opened as an offer. A quest conversation (a talk, report or branch task at this NPC) is a menu button too; selecting it opens type 3 without progress, and only that conversation's closing button (the task's completion label `완료버튼Text`, button type 5) credits the talk objective; closing the window leaves it pending. A final talk shows its rewards and turns the quest in on that button, and a next step that talks to the same NPC continues the conversation. Menu quest entries use types 27/14 (available), 37/16 (in progress) and 20/13 (rewarded task here) for ordinary quests and missions; branch options use type 1. Quest NPCs use distinct available, active and turn-in values for ordinary quests and missions. The current mapping does not identify the client icon that resembles a snowflake.
- ItemMix recipe `801` defines `progressTime=5` and `progressSocial=37`. Rust sends `S_START_PRODUCE` with duration in milliseconds, then `S_END_PRODUCE` with the result. The inventory and quest transition share a transaction at completion. The desktop client opens an empty crafting panel for this flow. Item mixing is a merge-item contract (type 33) in the server data model, and `S_START_PRODUCE` belongs to artisan crafting, so the item should start a type 33 contract instead. The contract payload layout is still unknown.
- Tiaran's Root `81809` and Thorn Bush `81814` declare `despawnAfterWork=false`. Work object states are 2 for ready, 1 for preparing and 0 for used. A placement can be prepared only in state 2, a failed start returns it to 2, and a completed work leaves it in 0. The current visit keeps the root and bush visible in state 0 after their quest task advances. An earlier revision swapped 0 and 2, so the desktop client showed no interaction arrow and could not use the root. Desktop testing confirmed the interaction with the corrected states, but the root still has no arrow and no collision. Work objects marked `type="always"` (such as the root and Tiaran Sapling `81818`) stay present in the world regardless of quest, while other quest objects are `onoff`. The emulator spawns quest objects during their task window.
- `S_NPC_STATUS` carries the NPC state: 0 peace, 1 caution, 2 combat, 3 return and 4 dead. Every aggressive acquisition now sends state 2 with the target before `S_NPC_TARGET_USER`; previously only NPCs with an alert radius did. Passive caution uses `S_NPC_STATUS` status 1. The local Stepstone goat profile enables that signal without retaliation. Varkas selection uses `S_SHOW_HP` with its authored HP and enemy flag. The Varkas row has no elite or encounter-boss flag.

### NPC dialogue, collection, and inventory movement

| Flow | Wire layout and evidence |
|---|---|
| Villager and quest dialogue | The NPC menu uses type 1, template ID, hunting zone, and text ID. Quest offer and task variants use types 2 and 3, carrying the quest ID and text ID (plus the active task ID for type 3). The GF client selects local text from `VillagerDialog` and `QuestDialog`. The catalog matches task text by speaker and dialogue sequence. |
| Collection (`C_COLLECTION_PICKSTART` / `PICKEND`) | Collection start carries an eight-byte entity ID; the client end type is at byte 12. The spawn, start, and end serializers agree with the documented collection packets. The GF desktop trace confirmed 12-byte start and 16-byte end requests, a subsequent successful collection, and an 83-byte `C_USE_ITEM` request (`ItemId` at `+20`, `DbId` at `+24`). [Spawn collection](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SPAWN_COLLECTION.4.def) · [Collection result](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_COLLECTION_PICKEND.3.def) |
| Inventory move (`C_MOVE_ITEM`) | The 44-byte move request contains the 64-bit player ID at byte 12. Three 32-bit source fields start at byte 20 and the destination fields start at byte 32. Each triple contains container, pocket, and slot. The GF desktop trace showed 44-byte drag requests and the updated server sent a bag snapshot in response. |
| Pocket sort | Pocket sort reads a pocket at byte 12 and a linked array of 16-byte elements. Each includes the link header, a 32-bit target slot, and a 64-bit item database ID. The GF desktop sent a 153-byte request with five item rows and seven settings rows. The server applies the valid item order in pocket 0. Encrypted loopback verifies valid and stale sequences. |

GF DataCenter `387463` supplies 14 placements for Sticky Grass collection `402`. Quest `59902` requires item `81251`, recipe `801` uses that grass and Damaged Zo-Zo `81255`, and the delivery consumes Patched Zo-Zo `81253`. Work object `81813` teleports the player to the task 10 destination in zone `9827`. Task 4 gives Damaged Zo-Zo and task 5 gives Needle and Thread. Each contact announces its own grant after the inventory transaction succeeds. The two-second gathering action at task 6 adds and announces one Sticky Grass, even when either earlier item is missing. The GF desktop completed `59902` and entered zone `9827`.

For a single collection goal the server sends the final `S_UPDATE_QUEST` with the completed count and `StepCompleted` before the next step's `S_QUEST_INFO` and update. This sequence is experimental. The previous actor replacement cleared red icons on desktop. Loopback now checks that only harvested nodes despawn, that the remaining node rejects more gathers and that the granted item has a matching changed-slot notification. Verify icon removal and first bag appearance on GF.

For a document in the bag, the server sends `S_DIALOG` using the item template, zone zero and the localized villager dialogue text key. The GF data supplies the page. The panel layout still needs a desktop check.

`S_ENABLE_DISABLE_SELLABLE_ITEM_LIST` carries an area section's enabled, disabled and sellable item lists (three `int32` arrays) and one apply flag per list. The server sends it with the flags set when the player enters a section with item rules and cleared when it leaves (`item_sections.rs`, sections from `assets/game/area/item_sections.tsv`), so a territory-only item such as the Flare Gun (#33) becomes usable inside its section. The server also refuses such an item outside its sections (`SMT_CANT_USE_ITEM_MISS_AREA`). The GF client still needs a desktop check.

Peace balloons use `S_QUEST_BALLOON` with a `@monsterBehavior` reference. A zero placement AI falls back to the template for speech. The four Shadetree speakers have independent 15-second rolls with a 50% chance.

A Rust encrypted loopback checkpoint from saved task 9 verified `S_LOAD_TOPO` for zone `9827`, task 10 in SQLite and the retained heading in `S_SPAWN_ME`. The runtime report ties that heading to work-object teleport `5990200`. [Verification details](STATUS.md#rust-port-verification)

The GF definitions for `59903` and `59904` specify untimed solo kill credit against templates `827:5017` and `827:5019`. The emulator gives this credit to the player who killed the target. For `59904`, GF defines the fence of territory `82700501`; the server checks world position inside that fence and vertical bounds and applies the next task. GF task `59903:3` has an X coordinate outside the gameplay range, so the tracker uses the catalog NPC spawn.

### Gameplay fidelity evidence

- **Deadline-driven NPC impact trial.** With the experimental NPC impact scheduler, the encrypted benchmark verified that an observed stationary NPC hit arrived once between its action start and end. Late or invalid attacks are revalidated against current server state before damage is applied. The production default still uses periodic NPC impact checks. [NPC impact prototype](SIMULATION_RESEARCH.md#npc-impact-deadline-prototype)

- **Combat deadline baseline.** The encrypted synthetic fixture verified one target per private instance and waited for each player hit and action end. The Release server traced the scheduled impact, dispatch start and authoritative HP update separately. At 32 instances with 350 ms NPC attack delays, NPC deadline overshoot had a p95 of 58.28–60.39 ms across three trials. Those measurements happened inside the server before client presentation. [Combat timing](SIMULATION_RESEARCH.md#combat-deadlines-and-private-instances)

- **Movement timing baseline.** On the Release Rust server with the GF catalog, three encrypted loopback trials each forwarded 120 movement updates between two loaded characters in the same shared zone. Each received `S_USER_LOCATION` matched the expected X coordinate. The client-to-client p95 ranged from 188 to 218 µs. Timing began before the sender wrote and ended after the observer decoded the frame. GF desktop presentation and the internal NPC update cadence were outside this measurement. [Timing baseline](SIMULATION_RESEARCH.md#encrypted-loopback-baseline)

- **Movement objectives.** The server checks the current zone, the authored territory polygon and the projected height range before crediting movement. Encrypted runs with the GF catalog and a disposable save advanced `59906` from task 1 to 2 in zone `9828` and `59910` from task 3 to 4 in zone `9829`. Moving outside or over the target footprint above its accepted height preserved the active step. Entering the accepted area persisted the new step and refreshed the quest journal. Both runs loaded the native catalog without a world-content overlay. [Movement projection](ARCHITECTURE.md#runtime-catalog-generation)

- **Arrival in Velika.** GF quest `59911` task 5 repeats task 4's Stepstone tracker position in zone `5`. Its target territory `63:6309667` contains Velika's Pegasus marker in zone `7005`. Task 6 names delivery NPC `63:1107`, which has a native placement in `7005`. Its tracker header uses parent continent `1`, which lists `7005` in `inChannelingContinent`. An encrypted client advanced to task 6 by entering the fence in zone `7005`. The same position in zone `5` left task 5 active. [Movement projection](ARCHITECTURE.md#runtime-catalog-generation)

- **Delivery in Velika.** An encrypted loopback with the GF catalog and a disposable save at `59911:6` used `C_NPC_CONTACT` on native NPC `63:1107` in zone `7005` and selected Complete from `S_DIALOG` using `C_DIALOG`. With only item `81256` present, the first attempt preserved it and left task 6 active. After adding item `81261`, a fresh dialog consumed one of each item, published `S_QUEST_INFO`, and persisted quest completion, both riding books (`71002` and `70`) and scroll `143`. Replaying either closed dialog had no effect. GF reward group 1 also specifies 2,780 XP and 278 money.

- **Packed catalog and work-object scope.** An encrypted client entered zone `7023` with `60102:1` active using the GF MessagePack catalog. `S_SPAWN_WORKOBJECT` included template `61`. Preparing that object produced `S_PREPARE_DONE_WORKOBJECT` and `S_QUEST_INFO`, and SQLite persisted task 2. DataCenter provides the template and placement. The authored quest objective provides the unique scope for the interaction. The Velika delivery probe also passed with this catalog encoding.

- **Rust-generated quest catalog.** An encrypted loopback run used the generated GF revision `387463` catalog with a disposable database. World entry advertised quest `59901` at task 1. Contact with NPC `599:121` activated work object `81809`. Finishing its interaction moved the journal to task 3 and persisted the step. [Catalog comparison](STATUS.md#rust-datacenter-extraction)

- **Quest `59906`.** `Tera.Codegen probe-quest 59906` on GF DataCenter revision `387463` reports a territory-entry start, a movement task, a movie task, and a teleport task. The movie and teleport bodies carry no effect parameters in that projection. Task 8 has a tracker position in zone `5`. The server can gate a configured movie step on a matching `C_END_MOVIE` and commit a configured teleport. GF effect parameters still need a desktop trace.
- **Projectiles.** Configured projectile skills send `S_START_USER_PROJECTILE` and `S_END_USER_PROJECTILE` with the same ID. The server verifies one collision, either on an eligible hit report or through its flight timer. The exact GF wire behavior for desktop projectile skills still needs a capture. [Native mapping follow-up](#native-mapping-follow-up)
- **Native services.** The merchant basket and commit requests are mapped. The companion adventure request has no route. Local service commands exercise merchant settlement and the broker through encrypted chat. Native panel verification remains open. [Local gameplay rules](ARCHITECTURE.md#local-gameplay-rules)
- **Verification scope.** Encrypted tests use original synthetic definitions for the event chain, private instances, gathering, projectiles, and service transactions. The actual GF catalog establishes task definitions and placements. The desktop trace through quest `59902` establishes a separate live milestone. [Gameplay fidelity audit](STATUS.md#gameplay-fidelity-audit)

### Desktop regression evidence

- **Peer visibility.** Loading still publishes both directions. `C_SET_VISIBLE_RANGE`, `C_END_MOVIE` and the first valid world movement rebuild the receiver's tracked peers with ordered `S_DESPAWN_USER` and `S_SPAWN_USER` packets. The other client's established view stays published. Encrypted tests verify the pair and receiver-specific packet order. [Peer spawn definition](https://raw.githubusercontent.com/tera-toolbox/tera-data/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SPAWN_USER.17.def)
- **Cooldown IDs.** `S_START_COOLTIME_SKILL` and `S_CANNOT_START_SKILL` identify player actions with type 1 packed into bits 28–31 of the 64-bit skill ID. The cooldown uses the catalog's learned skill ID when an active skill is redirected. A press release requires its matching accepted action, and only release-triggered skills resolve damage on release. [Cooldown definition](https://raw.githubusercontent.com/tera-toolbox/tera-data/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_START_COOLTIME_SKILL.4.def) · [Packed skill encoding](https://raw.githubusercontent.com/tera-toolbox/tera-toolbox/master/node_modules/tera-data-parser/lib/protocol/types/skillid.js)
- **Story journal.** `S_COMPLETED_MISSION_INFO` uses a 16-bit count and absolute first-entry offset after the packet header. Each entry has two 16-bit link offsets and a 32-bit quest ID. The server sends persisted completed mission IDs after `S_CLEAR_QUEST_INFO`. Active quests follow in `S_QUEST_INFO`. The schema is a static reconstruction with encrypted loopback verification.
- **Ambient critters and delivery.** GF DataCenter `387463` supplies short terrain-relative fences and headings for the opening-area critters. The server places 31 moles and 10 goats in zone 5 from those records and sets them as passive combat targets. Quest `59902` task 8 names `599:116`. The server now makes that target visible during the delivery step and consumes the repaired toy on contact.

### Desktop follow-up evidence

- **Peer spawn.** Each accessory transform contains a 12-byte float rotation and two 12-byte vectors. The three transforms occupy 108 bytes excluding scale. The wire test reads the resulting party ID at byte 361 and appearance at byte 379. [Spawn definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SPAWN_USER.17.def) · [Rotation serializer](https://github.com/tera-toolbox/tera-toolbox/blob/master/node_modules/tera-data-parser/lib/protocol/compiler.js)
- **Party roster.** `S_PARTY_MEMBER_LIST.9` includes the member limit, party ID, loot settings, race, gender and awakening level. The server uses the world-list server ID and keeps the party ID through leadership transfer. It sends `S_PARTY_INFO` for joins and departures and uses the same ID in peer spawns. [Party list definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_PARTY_MEMBER_LIST.9.def) · [Party info definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_PARTY_INFO.2.def)
- **Abandon and tracker.** `C_CANCEL_QUEST` uses count and first-offset fields followed by eight-byte linked entries containing the two offsets and the quest ID. The server validates the entire chain before deleting active quests, then refreshes their world targets. The GF Quest Journal movie dispatches a native tracker toggle with the ID, state, scope, and quest type. Its implementation beyond the client callback still needs a click trace.
- **Zo-Zo.** GF `WorkObjectData` ties template `81814` to task 3 of quest `59902`. The marker points to the nearest applicable object placement. Task 4 targets Torn Zo-Zo `599:201`; the server phases it to that task. The isolated GF catalog test advanced from 3 to 4 through the object and observed the NPC spawn.
- **Skill decoding.** The GF `387463` packet metadata declares eight-byte prefixes for the targeted, combo instant, instance, extended instance, and skill-learning requests. The targeted cast has one array header and the combo and instance casts have two. The GF catalog lists active and passive grants separately. The test read the level 1 Sorcerer passive from `S_SKILL_LIST` and acknowledged a padded learn request. Basic attack `10100` has zero cooldown on the tested Sorcerer and Brawler templates. The encrypted smoke verified Sorcerer `70100` with 5,000 ms and a rejected immediate recast. [Targeted cast definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_START_TARGETED_SKILL.7.def) · [Instance cast definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_START_INSTANCE_SKILL.8.def) · [Learn request definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_SKILL_LEARN_REQUEST.2.def)

### Projectile, dash, and work-object evidence

- Fireball's GF `SkillData` lists a `Bullet` with matching start and shot skill IDs, a 150 ms detach time, and a 550 ms flight time before scaling by the action rate. The GF tooltip specifies an 18 m single-target shot. The reusable projectile path sends a type-0 visual skill ID and resolves a single collision. The 45-unit collision radius is an emulator approximation. Other bullet categories still need geometry evidence. [Projectile start definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_START_USER_PROJECTILE.9.def)
- `C_NOTIFY_LOCATION_IN_DASH` and `C_NOTIFY_LOCATION_IN_ACTION` use the skill ID, stage, coordinates, and heading. The server matches the active skill and stage, checks displacement, sends the position to peers, and retains it in `S_ACTION_END`. In a synthetic test a different stage and an out-of-range report were rejected. An encrypted GF catalog smoke verified the valid Backstep report. [Dash report](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_NOTIFY_LOCATION_IN_DASH.4.def) · [Peer update definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_USER_LOCATION_IN_ACTION.2.def)
- Anya's Doll at task 9 uses transparent work object `81813` and separate visible NPC `599:202`. Both appear for the owning task. The server accepts NPC contact through the same range and preparation checks as `C_PREPARE_WORKOBJECT`. The current catalog pairs them through an explicit visual binding. [Work-object spawn definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SPAWN_WORKOBJECT.3.def)
- Territory group `59900028` places ten goats near the Sticky Grass area. Their GF NPC template is a noncombat villager. Ambient patrol and combat eligibility follow separate metadata.
- A Ghidra search of the packed GF executable found no defined strings for the selected projectile, dash, and work-object packet names. The GF catalog and wire layouts above support the changes. Desktop observation remains open. REA evidence `ev_d6400f92606652ec192cecfa81d1b93cd9b6ba60ad09f69f2a85b4497dde6765`.

### Native mapping follow-up

- `C_START_INSTANCE_SKILL.8` and `C_START_COMBO_INSTANT_SKILL.6` carry separate linked arrays of targets and endpoint vectors. The handler validates both chains and sends the selected endpoint and target to the resolver. The wire tests write endpoints before targets to exercise independent absolute links. [Instance cast layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_START_INSTANCE_SKILL.8.def) · [Combo cast layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_START_COMBO_INSTANT_SKILL.6.def)
- The launch registry scopes `C_HIT_USER_PROJECTILE` to the caster and zone visit. The server verifies that the report contains the first collision selected by its own geometry and that the projectile could already have reached it. Terminal processing consumes the launch once. The existing timer provides a fallback. The GF build applies an eight-byte prefix to this report. Desktop report timing and exact collision geometry remain open. [Hit report layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_HIT_USER_PROJECTILE.4.def)
- Work objects dispatch their catalog scripts through `S_START_ACTION_SCRIPT`. `TeleportData` lists teleport `5990200` and its zone. The WorkGroup effect and teleport position are omitted from the GF client export. The catalog pairs work object `81813` with that teleport and resolves the matching next-task coordinates. [Action script layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_START_ACTION_SCRIPT.3.def)
- Encrypted loopback verifies the final hunt update precedes `S_CLEAR_QUEST_INFO`. The next talk task omits the defeated target type. A concurrent hunt keeps the same target at 1/2 and the surviving monster remains targetable.

### NPC phases and work-object effects

- NPC visibility is evaluated against each character's quest state. The catalog reads `appearQuestId`, `appearQuestTaskId`, `hideQuestId`, and `hideQuestTaskId` when present. [Server world content](../assets/world/README.md) supplies missing phase bounds independently of placement and work interaction.
- The GF quest task selects the work-object template. `WorkObjectData` supplies the task window, preparation time, and action scripts. A declared effect links the work template to a separate teleport record. The server resolves coordinates in that teleport's zone and persists the new location and arrival heading with the quest step. A later quest location alone does not establish a teleport effect.
- The repaired doll `599:202` has a distinct NPC identity and phase from work object `81813`. That object runs at task 9 of quest `59902` and uses teleport `5990200` to zone `9827`. The Tiaran Sapling work object `81818` uses `8270100` to zone `9828`. Work object `81812` uses `5990100` to zone `9829`. Departure scripts run on the player before the topology load. Desktop presentation of those scripts remains open.
- Runtime work effects support fixed items written with objective completion and weighted outcomes that activate NPC spawns or apply a nearby abnormality. Scope, shape, objective references, and work windows are checked during local import. GF catalog smokes verified the NPC dispatched by work object `5` and the inventory item granted by work object `133`. [Configuration fields](ARCHITECTURE.md#local-gameplay-rules)

Rust encrypted tests verified work-created `S_SPAWN_NPC` for nearby players in a shared world and abnormality begin, refresh and expiry for eligible targets. Repeating the interaction leaves the existing work NPC in place. A peer who moves out of range receives no refresh for their own effect, and a peer in a separate solo instance receives neither the work spawn nor its abnormality.

### Stepstone world-content source audit

The selective extraction of the verified GF `115.02` DataCenter, revision `387463`, was compared with the checked-in world configuration and the generated catalog before loading the configuration. The three configured work-object records have matching quest and task windows in `WorkObjectData`. All three omit `WorkGroup` effects. Their corresponding `TeleportData` records have matching destination zones and omit both `pos` and `dir`.

| Work object and teleport | Client evidence for the configured behavior |
| :--- | :--- |
| `81813` to `5990200` | Quest `59902` task 9 names the object and links to task 10. Task 10 supplies the configured coordinates in zone `9827`. The client names work-start script `5990046`. Departure script `5990001` exists in `S1ActionScripts` and has a 5,000 ms presentation timeline. |
| `81818` to `8270100` | Quest `59905` task 2 names the object and has no next task. The teleport record names zone `9828`. The client names work-end script `5990043`. Departure script `5990009` has a 3,000 ms presentation timeline. The configured arrival coordinates and heading still require separate evidence. |
| `81812` to `5990100` | Quest `59910` task 2 names the object and links to a movement objective in zone `9829`. Its tracker coordinates differ from the configured arrival coordinates. Departure script `40000` has a 4,200 ms presentation timeline. |

These script definitions establish client presentation and duration. The inspected work records leave the server's departure-script assignments, teleport links and scheduling unverified. For quest `59906`, `MovieData` maps group `3002` to the Shadetree cutscene. The task 6 movie body and task 7 teleport body are empty, and task 8 supplies the configured exit coordinates in zone 5. The assignment of movie group `3002` to task 6 and the arrival heading for task 7 remain separate configuration values.

For #42 the encrypted doll fixture advances 59902 from task 9 to 10. The server sends `S_SET_WORKOBJECT` state 0 for permanent object 81813 and `S_DESPAWN_NPC` for arrow 599:197 before `S_START_ACTION_SCRIPT` 5990001. Anya and the repaired doll remain present. Production schedules `S_LOAD_TOPO` after 5 seconds for this script. Tests shorten the delay to 100 ms. Desktop rendering remains unverified.

The format 43 catalog test also covers 81812 and 81818. In 59905 the task 2 event spawns arrow 827:241 at task start. The marker follows the viewer's quest phase even though the event owns its placement. Ending the task hides the arrow for that viewer without removing the actor from the shared registry.

Before the scheduled delay, three encrypted loopback trials with the GF catalog and a disposable task-9 save measured 8–10 µs between the server writes and 10–14 µs between receives for script `5990001` and the load of zone `9827`. The server persisted task 10 and the client acknowledged the topology. These measurements describe the emulator's socket handling and the probe's packet reads.

All 24 configured NPC phases refer to existing templates, and every explicit shape guard matches. The four appearance and hide fields are absent from those template rows. Quest `59902` task 8 identifies NPC `599:116` as its delivery target. That use establishes its relevance to the task. The phase boundaries still require separate evidence. The repaired doll `599:202` has a template and no entry in either standard NPC placement sheet. The five configured perception templates each contain an empty `Aggro` child, and the inspected records give no radii or leash values.

To reproduce the raw inspection, run `tera-datacenter extract` against the verified client DataCenter with `--sheet` for `WorkObjectData`, `TeleportData`, `NpcData`, `StrSheet_NpcLoc`, `StrSheet_NpcLocManual`, `Quest`, `S1ActionScripts` and `MovieData`. Compare the exported `elements.json` with `work_objects.json`, `teleports.json`, `quests.json` and `npcs.tsv` from the generated catalog and the [checked-in world configuration](../assets/world/README.md).

### Health and damage feedback

- `S_CREATURE_CHANGE_HP.6` is 53 bytes with a trailing `AbnormalityId`. `S_SHOW_HP.3` supplies current and maximum HP for the struck NPC, and its bar stays until `S_HIDE_HP`; a selected NPC gets `S_TARGET_INFO`. `S_EACH_SKILL_RESULT.15` uses a zero owner for a direct attack and sets the owner when the source is a projectile. Encrypted tests cover the target response and direct-hit attribution. [HP delta layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_CREATURE_CHANGE_HP.6.def) · [HP display layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SHOW_HP.3.def) · [Skill result layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_EACH_SKILL_RESULT.15.def)

### Inventory expansion (2026-12-22)

- "Add slot" sends `C_REQUEST_CONTRACT` type 37 (desktop trace); the server answers `S_REQUEST_CONTRACT`. The client's writer builds `C_EXPAND_INVEN_POCKET` as the 8-byte prefix, contract ID, pocket index (0 is the bag) and cost type (0 tickets, 1 money). The answer is `SMT_INVEN_EXTENSION_SUCCESS` with the new `SlotCount`, `S_INVEN_USERDATA` (`BoughtInventoryExpansions` counts the money purchases), the item lists with the new `Size`, and `S_CANCEL_CONTRACT`. That the confirmation window opens on `S_REQUEST_CONTRACT` is not checked on desktop yet.

### Shadetree entry and NPC perception

- GF encodes separate territory references `828:82800128` for starting `59906` and `828:82800127` for its movement objective. Work object `81818` transitions to the first territory. The quest is accepted only with its prerequisite complete. The topology acknowledgement sends the tracker and later movement triggers the objective. GF catalog smokes also verified the guard contact, phase restoration, and movie acknowledgement followed by the return and armor payout. [Movie acknowledgement layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/C_END_MOVIE.1.def)
- Alert rotates the NPC in place with `S_NPC_LOCATION` and uses `S_NPC_STATUS` status 1. Combat uses status 2. `S_NPC_TARGET_USER` sends the NPC game ID to its combat target with a byte set to 1 on acquisition and 0 on removal. Encrypted loopback verifies the status and marker transitions, including passive alert without an attack. [NPC status layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_NPC_STATUS.2.def) · [Target indicator layout](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_NPC_TARGET_USER.1.def)

### Change skills, chain cooldowns, lobby item level, caution and marker windows (2026-12-04)

- The Brawler's Counter `20100` has `type=change`, no `StageList` and `ConnectSkill@redirectSkill=20110`, the `pressHit` block stance. Rust sent `S_ACTION_STAGE` for `20100` itself, an action without stages, and the desktop client crashed. A `change` skill without stages now plays its redirect skill. The requested skill keeps its own cooldown, and release or cancel requests match either ID. The abnormality-dependent `AddAbnormalityConnectSkill` redirects (`20111`, `20112`) are not implemented.
- The redirect did not stop the crash. A trace showed that the GF client performs the redirect itself: it sends `C_PRESS_SKILL` for `20110`, and the client exited after `S_ACTION_STAGE` for `20110`. That stage has two `AnimSeq` (`FriendlyGuardStart`, then the looping `FriendlyGuardLoop` with `duration=-1`). The extractor dropped sequences without a duration or distance, so the packet carried one sequence while the client's stage has two. Rust sends an empty list when no sequence moves, which is why the Lancer's block, with the same shape and no distance, never crashed. The catalog now keeps one entry per authored sequence. 412 player and 73 NPC skill rows gained zero-distance entries, with no change to any distance or duration. The checked templates now match the DataCenter sequence counts.
- `Precondition@showCoolTime` is the cooldown the client displays. The Brawler's Quick Dash `400100` has `coolTime=0`, `showCoolTime=8000` and `connectNextSkill=400130`, whose `coolTime` is 8,000. Rust sent no cooldown for `400100`, so the dash could be repeated. The catalog now keeps `ShowCooldownMs` only for a chain opener whose `connectNextSkill` has that `coolTime` (14 player rows: the Brawler, Reaper and Gunner dashes and three Reaper skills). Elsewhere the value is display state, for example 100 s on the Gunner's skill `20100`. Rust starts and enforces the displayed cooldown for those openers. Whether the client still chains into `400130` during that cooldown needs a desktop check.
- `S_GET_USER_LIST` entries now carry `ItemLevel`, using the same equipment average as `S_USER_ITEMLEVEL_INFO`. The field was left at zero.
- Peace state never enters combat directly. When an NPC notices a user, it stores the user and moves to caution (state 1). Caution moves to combat only once the NPC has hate. NPCs with an alert radius send caution on the first tick that sees the player and acquire the target on a later tick. NPCs without an alert radius still engage directly.
- Objective markers (race `marker`) have an appear task and a hide task one apart, and the target they mark belongs to the second task. Marker `599:205` (59901 tasks 1–2) floats over Tiaran's Root, the objective of task 2. Marker `599:196` (59902 tasks 2–3) and marker `599:197` (59902 tasks 8–9) mark the work objects of tasks 3 and 9. Rust showed them from the start of the appear task, one task early. The importer now writes `appearAfterTask` for markers, and the runtime shows such an NPC only after its appear task is complete. The same holds for leaving: a hide task takes its NPC away once it is done (`hideAfterTask`), for every NPC and not only for markers. Rows without the two flags are NPCs that the named task itself is about, or curated ones.

### Skill connections and combo chains (2026-12-04)

- `UserSkillData` rows carry `ConnectSkill` with ordered `AddConnectSkill@categoryCondition` and `AddAbnormalityConnectSkill@abnormalityId`/`notConnectCategory` rules, plus `connectNextSkill` and `Action/Cancel@rearCancelStartTime`. `assets/game/combat/skills/connections.tsv` supplies the category conditions by rule position and redirect, so an index mismatch drops the rule instead of guessing.
- The connect path walks the skill's connect entries, compares each entry's condition ID against the caster's state, starts the first matching redirect and otherwise starts the requested skill normally. The client sends the button skill in `C_START_SKILL`. Rust answers with `S_ACTION_STAGE` for the resolved skill, cancels the previous action with `S_ACTION_END` type 4, and replies `S_CANNOT_START_SKILL` when a `connect` button is repeated before its rear-cancel time. When the client sends a follow-up ID directly, Rust plays it unchanged.
- A skill whose guaranteed on-shot abnormality, or an abnormality linked by effect type 264, is consumed by another rule now applies it when the action starts, so the follow-up becomes available during the opener. Abnormality rules check the abnormality itself. Category rules and `connectNextSkill` need the previous action to still be playing, so a combo button pressed after that action ends starts from its first hit again (2026-12-05: the Brawler Punch chain no longer continues for the 3 s of its `10153060` connection abnormality). Desktop confirmation of each class's chain rendering is pending.

### Skill movement, hit areas and second hits (2026-12-22)

- A stage's distance is `moveDistance7` times `rootMotionXYRate`, along `moveDir`; the seven distances of the clip give its pace. A clip that does not loop lasts its own length over `animRate`. This replaces the notes below on authored distances.
- `S_ACTION_STAGE` lists a player's animation sequences only when the stage is cut short (wall, slow, or `pushtarget="stop"` in front of a target); an empty list lets the client play the clip's own distance. Leaping Strike has `pushtarget="pass"` and always leaps its 250 units. `C_NOTIFY_LOCATION_IN_ACTION` corrects the server's position from then on.
- An area lies around a point `offsetDistance` from the caster along the heading plus `offsetAngle`. A target counts when its hit cylinder overlaps the height range and the ring, with 25 units of tolerance unless `ignoreAdjustment` is set, and its center is inside the sector, whose apex moves back by the target's radius over half the angle. `rotateAngle` turns the sector. The sign of `rangeAngle` only names the direction of a sweep.
- A skill whose first step picks a place on the ground (`rangelockon`) sends its second one as `C_START_INSTANCE_SKILL` with no target and exactly one endpoint, that place. Read in the GF client.
- An area whose `rangeAngle` is zero reaches nobody by standing somewhere. The client's crosshair picks the targets of a shot (`instance`, `combo_instance`) and names them in `C_START_INSTANCE_SKILL` or `C_START_COMBO_INSTANT_SKILL`, which the server checks against the way to the crosshair; `useCollected` targetings strike those a lock-on collected with `C_CAN_LOCKON_TARGET`; a shot that only has these is refused without any. `maxRadius` is the range and `pierceDepth` how many targets one arrow goes through.
- A `second_hit` targeting runs for each creature the targeting with the same `id` struck, from that creature's position and heading. It looks for its targets anew, so it strikes that creature too, whatever the `id`, and in a crowd everybody once for each creature struck first (Confirmed); between other targetings of a cast a positive `id` spares targets already struck under it. `secondHitByReactionType` limits it to targets in that hit reaction; the GF client omits the attribute.
- A `ProjectileSkill` with a flying speed is sent out at the time of its targeting: from `detachDistance` at `detachAngle` around the caster and `detachHeight` up, to the crosshair or, with `shootForward`, ahead, turned by `shootAngle`. A `userslug` strikes whom it meets with the first targeting of its `Projectile`, and its `second_hit`s burst around that target; it uses `S_START_USER_PROJECTILE`. A `projectile` strikes at the times of its own targetings and uses `S_SPAWN_PROJECTILE` with `Moving`. `ignoreGeo` lets it pass walls. `Projectile@instanceShotHit` marks one whose follow-up waits until a skill with `Bullet@projectileHit` sets it off; that the client need not name it is Inferred.
- `S_SPAWN_PROJECTILE` creates a projectile that is an object of its own (a trap, a rain of arrows): ID, hunting zone, skill, place, destination, a moving flag with speed, owner and its template, velocity type, acceleration, heading, projectile speed, flying distance and effect scale. The GF client reader matches this layout. One that lies still names its own place as the destination. `S_DESPAWN_PROJECTILE` removes it with two flags: it struck something, and another projectile takes its place.
- `S_POSITION_SWAP` puts one of two creatures that switch places where the other stood; each gets its own.
- `S_START_INVERSE_CAPTURE` takes a caster to whom its hook has caught: caster, target, body part, skill, place and success. Without success the client does nothing.
- `S_ABNORMALITY_SCALE_UP` changes the size of a creature: who, how many times its own size, and how many milliseconds the change takes.
- `S_READY_PULL` lays the chain of a projectile around a creature: projectile, target, whether the target can be moved, and whether the chain comes with the strike (without it a hook flies there first). `S_INSTANT_PULL` pulls it: projectile, target, eight bytes that the GF client reads only for a pulled player (meaning unknown), place, heading, whether it moved, and the same last flag. Both orders match the GF client reader. Without a `S_READY_PULL` before it the client ignores the pull.
- For a projectile of a monster `S_SPAWN_PROJECTILE` names the monster's hunting zone, template and packed skill ID (the projectile's own skill), and its size as effect scale: the GF client looks the skill up with all three. `S_CHANGE_DESTPOS_PROJECTILE` (25245) turns a flying one towards a new place: ID, place and speed. The GF client reads the ID and the place and ignores the packet for a projectile it does not know.
- A chain's next skill may start from `Action/Pending@startTime`, scaled by speed. `rearCancelStartTime` is for unrelated skills.

### Boss gauge, root motion and NPC hit areas (2026-12-04)

- The desktop client sends `C_REQUEST_BOSS_GAGE_INFO` with the NPC game ID and `C_MEET_BOSS_INFO` with the hunting zone and template when a boss appears. It decides which NPCs are bosses from its own data. Rust answers the request with `S_BOSS_GAGE_INFO` and keeps sending it on damage: NPC ID, hunting zone, template, target, an int32, a byte, current HP, maximum HP and a byte, with no HP difference field.
- `AnimationData/AnimSet/Animation` stores `rootMotion` and cumulative `moveDistance1`–`moveDistance7`. The catalog (format 9) gives every animation sequence without an authored distance the `moveDistance7` of its clip, for player and NPC skills. The Argon Predator jump attack `1102` (`moveatk01`) travels 350 units over 5,700 ms.
- NPC attacks send the root-motion sequence in `S_ACTION_STAGE`, move the NPC by that distance along its heading, and send `S_ACTION_END` at the new position. Before this, the client moved the boss with the animation and the end packet snapped it back to the start. Stage durations are no longer cut at 4,000 ms.
- NPC hits use the authored areas of the first impact (radius, angle and forward offset) at the NPC position along its root motion at impact time, with a 40-unit body radius. Previously any target within the skill range plus 90 units was hit, so leaving the telegraph did not avoid damage.
- Without authored priorities, NPCs rotate through the skills that reach the target. The previous rule always took the first catalog entry, so the Argon Predator used `1102` 19 times in a row.
- Catalog format 10 completes the `AnimationData` use. A sequence with zero `duration` plays its whole clip (`animDuration / animRate`), so the Sorcerer Back Dash `70100` lasts 757 ms instead of zero. A clip whose `moveDir` points backwards (`32767`) has a negative distance, so Back Dash moves −100 × `rootMotionXYRate` 2.0 = −200 units. Root-motion totals include the XY rate. `readOnlyDuration` can be the length of the whole skill (Argon Predator `1109`: 4,033 ms on the first sequence while its clip lasts 1,033 ms), so the clip length takes precedence.
- NPC skills keep every stage. Rust sends a `S_ACTION_STAGE` for each stage when the previous stage's duration has elapsed. The Argon Predator long jumps `1109` and `1110` take off in stage 0 (1,033 ms) and land 700 units away in stage 1 (3,033 ms). Rust used to send only stage 0, so the client kept the boss in its take-off pose until the next action, which looked like the boss vanishing.
- The third trace showed the long jump `1109` carrying the boss 700 units past a player who stood 44 units away. The boss then walked back for about four seconds, often behind the camera. Forward root motion is now shortened so the NPC lands where its body touches that of its target (40 units short until catalog format 134). Each sequence's `Distance` carries the shortened value, so the client animation matches. Each later stage starts from the position reached at the end of the previous stage instead of a position interpolated over the whole skill.
- `S_BOSS_GAGE_INFO`: the target field holds the attacker, the int32 after it holds the HP change, and the final byte is always 1. GF `BossGage` lists `828:5000` with `range=1500` without a `layer` attribute.
- A passive-boss desktop run (`TERA_DEBUG_PASSIVE_NPCS=828:5000`) kept the Argon Predator visible while idle and after the player attacked it. In normal runs the boss received movement, combat state and target packets 150 ms after `S_SPAWN_NPC`, and the client never showed it. Its model is `resourceType=large`, so the client probably drops an NPC that moves before its model has loaded. A newly visible NPC now ignores perception for 1.5 s.
- The same run showed the leash teleporting the boss 2,600 units back to its spawn in one `S_NPC_LOCATION`. The boss was then more than 1,500 units from the player and was despawned. It never respawned, because the player stayed more than 1,200 units from the spawn point. NPCs that lose their target now enter state 3 (return) and run home 72 units per tick, then send state 0 (peace) at the spawn heading.

## Boxes

- `C_USE_ITEM` on a box is answered with `S_REQUEST_CONTRACT` of type 53 and the empty `S_GACHA_START`, which opens the window. `C_GACHA_TRY` (contract, count) always asks for one box; the window sends it again with the same contract until the chosen number is open, at most 1,000 (`WorldData/Gachabox`). `C_GACHA_CANCEL` (contract) closes it.
- `S_GACHA_END` holds one entry: the fixed goods, then the drawn item and its amount, 0 without a draw. A flag on each makes the client say that it went to the mailbox. The client counts the boxes left when it arrives, so the bag is sent first. Unknown: the first eight bytes of each good, which the client keeps and does not show.
- Enchantment scrolls use contract 94, asked for without data. The client shows the bar of the contract and sends `C_EQUIPMENT_ENCHANT_SCROLL_USE` (scroll, gear) at its end; the answer is `S_ENCHANT_SCROLL_RESULT`, as for etchings.
- Cubes use contract 66, after `C_USE_ITEM` with `S_REQUEST_CONTRACT` and `S_PREMIUM_COMPOSE_START` (contract, cube). `C_PREMIUM_COMPOSE_ADD_ITEM` and `_DEL_ITEM` name item and instance but no contract, `_RESET` empties the slots, and each has an answer with a flag. After `C_PREMIUM_COMPOSE_TRY` the server sends the coming item in `S_PREMIUM_COMPOSE_UI_INFO`, which starts the show of five seconds, and then `S_PREMIUM_COMPOSE_RESULT`; without success the window closes. The client reads the bag with the result, so the bag comes first. After a success it asks for no cancel.
- Refiners use contract 64. `C_ITEMSYNTHESIZER_REQUEST_MATERIAL` chooses the kind and `S_ITEMSYNTHESIZER_MATERIAL` confirms it; `C_ITEMSYNTHESIZER_REQUEST_START` refines once, answered with `S_ITEMSYNTHESIZER_RESULT` (item, amount, and a flag for the large effect). The client adds up equal results by itself.
- Boxes with a choice use contract 114 and `S_OPTIONAL_REWARD_GACHA_START`/`_END`, `C_OPTIONAL_REWARD_GACHA_SELECT_REWARDS` and `_USE_AGAIN`. GF does not ship what they offer, so nothing answers them.
