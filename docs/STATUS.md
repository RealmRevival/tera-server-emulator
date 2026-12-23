# Research & Implementation Status

## The ways of the main story (2026-12-23)

The walk below goes from place to place at once. With `TERA_STORY_GEOMETRY` it also asks whether a player gets there, over the terrain, walls and path graphs the launcher builds. Headless only.

| Quest and task | Way without a route | What is known |
|---|---|---|
| 1504/5 | up to 3002:10 | a ladder: the client's map has one from floor to floor there; players can climb |
| 3102/6 | to 233:1001 in 7012, a platform 396 units away | Unknown; ladders stand 550 units off |
| 5602/5, 4602/10 | to 474:5007 in 9074, to 412:3000 in 9012 | Unknown; the gap in 9012 is 51 units wide, like a closed door |
| 5201/9 | from the arrival in 9064 to 464:5013 | Unknown; the ground lies 277 units below the arrival |
| 5203/2 | to 51:8031 in 7022 | the geometry has no floor there |
| 5205/2 | from the arrival in 3010 to the goal area | Unknown |
| 5002/10 and 11 | down the shafts of 3011 | Unknown; the parts lie up to 3,400 units below each other |
| 17216/13, 17217/2 | to 503:1012 in 9503 | a fault of the check: the NPC strolls through walls there, since the walk itself runs without geometry |

- After these dungeons no exit was found and only "Unstuck" or a relog leads on: 3008, 3009, 9011, 9013, 9503 and 9818.
- Places a little under the floor (15 to 36 units, 9 NPCs and objects) are GF's coordinates. 191:1221, object 81807 and two plants stand inside a solid.
- Players fly out of every town a Pegasus leads to; 17 flight masters are curated (`placements.tsv`). They stand inside the fences of GF's `TerritoryData` and face as it says (Confirmed); the exact spot is Inferred, 115 to 429 units from the nearest landing.

## Gear and potions of the main story (2026-12-23)

What quests give, by item level; twelve classes get the same, apart from a few levels' difference for gloves and boots (`gf_the_main_story_keeps_every_class_in_gear_and_potions`). Headless only.

| Level | Weapon | Body, hands, feet | Best potion |
|--:|--:|---|---|
| 11 | 11 | 11 | 6550, 2,500 HP every 6 s |
| 20 | 22 | 13 | 6550 |
| 30 | 29 | 31 | 6550 |
| 40 | 37 | 42 | 6551, 7,520 HP every 10 s |
| 49 | 42 | 48 | 6551 |
| 55 | 55 | 55 | 6551 |
| 58 | 72 | 59 | 6552, 14,500 HP every 10 s |
| 60 | 74 | 80, 61, 61 | 6552 |
| 62 | 76 | 82 | 6552 |
| 64 | 84 | 82 | 6552 |

- Reapers begin with item level 59 and get 72 and 68 by 58, then the same as the others.
- Merchants sell all three potions for gold. Rings, earrings and necklaces of quests stay at item level 15; monsters of the level drop better ones.

## The main story, walked by a test (2026-12-23)

`the_main_story_can_be_played` (ignored, needs a local GF catalog) plays the 147 quests of the main story, 59901 to 5002 and the Reapers' own 8701 to 8709, through the server's own handlers and lets the dungeon scripts run on a clock of its own. `TERA_STORY_CLASS`, `TERA_STORY_QUESTS`, `TERA_STORY_STRETCH` and `TERA_STORY_REPORT` choose the class, the quests, how many one walker plays and a file for the report. It fails as long as a place is left where a player stops. It wins every fight with one blow, and in the open a monster stands up at once. Ways on foot are a check of their own, see above; a map needs a teleporter, a flight or a door. Emotes go to the quest engine without a request, and a stretch that skips quests gets their items as they are.

- Twelve classes play the same quests; Reapers begin at 8701 and join them at 17216. No quest of the chain has a condition on race, and only 8701 and 8709 one on class.
- Reapers are made at level 50 on map 7087 with the 99 earlier missions finished. GF ships the class, level and map of their quests, the movie and the story groups; the exact place and the task of 8708 that lets them leave are curated. Scrolls, atlases, saved places, teleport offers and the matching window are held back until then. The rule that a Reaper needs a character of level 40 on the account is not applied. Reapers made earlier stay as they are.
- Before, there were 70 places, and 27 on the way of a Reaper. Five of them (2503 tasks 9, 10 and 12, 17216 task 15, 17217 task 2) were most likely faults of the walk itself: nothing in the server that brings these NPCs or lets them answer changed when they went.
- No place is left: the walk ends without a stop for all 13 classes, also when it leaves every dungeon at every task and comes back at once or after three minutes (2026-12-23). GF means all 138 quests of the common story for one player (`적정수행인원` 1). That is no proof that every fight can be won alone, nor that every place can be reached on foot, and nothing was seen on a desktop.
- Leaving a dungeon at any of its tasks finds no other stop, neither on coming back at once (`TERA_STORY_LEAVE=1`) nor after three minutes (`long`). Dungeons for one player have a copy for everybody, which is new after every time outside; the shared ones start over after three minutes without players. Only with a new copy does the quest go back, to the task that starts the scene it needs, and tasks outside the dungeon stay. Encrypted scenarios play 59910 from a character stuck at the missing boss to the end of the quest and leave 2801 in its shared dungeon; others check what goes back, what stays and which items return, and that the next mission begins with a full journal. The rule for tasks outside is checked over all 375 return tasks of the real catalog: 24 stay.
- The quest triggers of 24 dungeons (`questProgress`, 122 events) and the scripts that run when a map opens ended the other stops.
- Confirmed by GF data: conditions of quests, `즉시수주`, items of hunts, recipes, festival groups, the text that names both new teleporters, and that object NPCs repeat a skill. Curated, as GF leaves the values out: which skill and how often, starting items, the places both teleporters lead to. Inferred: one as the missing amount, that abnormality tasks wait for the player to be marked (the text of 6370 asks to take damage), and that non-villagers answer.
- Unknown: whether both teleporters serve only players on their quest (they serve everybody), and the lower bound `초과레벨` of 153 quests. 6370 cannot be finished: its mark comes from a card. An abandoned quest that begins by itself stays with its giver; without one, a mission comes back at the next login, any other with a new level or on the next day.
- Encrypted scenarios cover levels, classes, races, alternatives and festivals in the menu of an NPC, a quest that begins with a new level, documents, scrolls and quest items, a delivery that has to be made, a device that marks the player, an NPC only an active visit shows, the first login of a Reaper, and scrolls that lead away only once its story allows it. Unverified on desktop.

## Dungeon events (2026-12-23)

- Event territories hold every place of their single NPCs and parties (5,814 territories, 20,718 places): count, random places, formations, respawn alone or as a party. The rules are Confirmed except where [the handoff](SESSION_HANDOFF.md) names an emulator choice or an inference.
- Events start when a dungeon opens (`initialize`), when all of several flags are set and when one or all of several territories are cleared. Steps wait for the death of what they spawned, and an event with alternatives runs one of them.
- A headless bot that enters every territory, talks to everybody, uses every object, starts the event works of the AI and kills everything reaches and kills the clear boss in 139 of 143 dungeons with one (65 before), in the shared copy and in that of a matched party. The matching window offers 20 dungeons instead of 18 (9075 and 9087 are new), and the bot clears them all. At most 280 NPCs live at once (9014), but 1,300 in 9043, 9643 and 9743 if nobody kills the waves of a timer for half an hour. The clear bosses of 129 dungeons also fell to plain damage with their AI, shields and immunities running. This shows that the events lead there, not that a player can win; nothing of it is checked on desktop.
- Cost of a tick (every 200 ms) in the fullest dungeons, five players: 9014 (280 NPCs) 0.9 ms idle and 2 ms with all of them fighting, 9089 (185) 0.2 and 5 ms, 9043 (240) 0.3 and 13 ms, 34 ms at most. The launcher does not build the path graphs of `tera-datacenter paths`. Without them a chase searches a grid, and with everything fighting at once the worst tick took 3.7 s in 9043 (0.7 s in the middle), 1.2 s in 9979, 0.9 s in 9089 and 46 ms in 9014.
- Unit tests cover clearing, waiting, waves that are taken away, flags, alternatives, respawns, going home, the party of summons, random places and their height, formations, the restart of an empty and the closing of a cleared dungeon. Encrypted scenarios enter a territory, kill the party an event brings and meet the boss after its last death, and log in inside a dungeon that started over and one that did not, also with a paid run.
- Timers run by name, up or down, and start the events of the seconds they pass; players see them (`S_CONTENTS_TIMER`, Confirmed in the client). Unit tests cover long ticks, stopping, resuming, hidden timers and latecomers; an encrypted scenario sees a countdown bring a boss.
- 115 kinds of objects cast a last skill when they break (`combat/npc/death_skills.tsv`), and 242 barrels, crystals and buff stones that nothing placed stand in 18 dungeons. A unit test covers the wave, the skill and the return, an encrypted scenario the order that the client sees. Unverified on desktop.
- 6,851 ordinary monsters stand in 71 dungeons from the start, none of them twice; a test over the client's catalog finds no copy of its map beside a territory that fills itself. A walk along the real paths to the first boss, with players of the fitting level in common gear, compares the fights with and without them; ten copies of the fullest dungeon tick in 9 ms idle.
- 224 teleporters of ordinary territories stand in 151 dungeons and lead out or to another part. An encrypted scenario takes one; a check over the client's terrain finds a floor below each and a way to all but seven.
- Unknown or missing: the other villagers, chests, traps and barricades of ordinary territories (about 2,700 places),900 places), 1,429 of 2,724 numbered event groups that no AI of their dungeon names, `startAggro`, and the scenes of four clear bosses (3030, 9066, 9078, 9080).
- **Hunts that need more kills than stand in one run** keep their authored number. The kills are saved with the character and stay between runs; only giving up the quest or a time limit clears them, and none of these has one. None belongs to the main story. Runs needed with everything killed:

  | Quest | Dungeon | Kills | In a run | Runs |
  | --- | --- | ---: | ---: | ---: |
  | 18119 Diver | 9054 | 25 | 2 | 13 |
  | 47671 (Guild) Suppression Orders: Killian's Musicians, 47681 Suppression Orders: Killian's Musicians | 9076 | 20 | 3 | 7 |
  | 47622 Killian's Hounds | 3008 | 20 | 4 | 5 |
  | 47626 Argons in the Labyrinth | 3008 | 20 | 6 | 4 |
  | 47625 Bug Hunt | 3008 | 20 | 7 | 3 |
  | 47621 Redistribution of Death | 3008 | 20 | 8 | 3 |
  | 47624 Killian's Mad Jesters | 3008 | 20 | 9 | 3 |
  | 47271 (Guild) Suppression Orders: Caimans | 9072 | 100 | 40 | 3 |
  | 47670 (Guild) Suppression Orders: Killian's Clowns, 47680 Suppression Orders: Killian's Clowns | 9076 | 20 | 9 | 3 |
  | 55130 | 9811 | 3 | 1 | 3 |
  | 48723 Impish Smiles | 3001 | 40 | 35 | 2 |
  | 47321 Blackhearts | 3009 | 30 | 29 | 2 |
  | 6372, 55034, 55049, 55064, 55079, 55091, 55125, 55150 | 9031 | 2 | 1 | 2 |
  | 6372, 55092, 55125, 55151 | 9032 | 2 | 1 | 2 |
  | 49370 (Guild) Cure for the Plague | 9093 | 5 | 3 | 2 |
  | 55154 From Start to Finish 8 | 9809 | 4 | 3 | 2 |

## Learned passive skills (2026-12-23)

- An encrypted scenario learns two ranks of a passive, forgets them, changes the level and starts a new session, with a granted passive that is learned as well. With the real catalog, an ignored test learns all 106 passives one at a time: no stat moves by more than 35% or 20 points. The end of a passive learned for some days has no test of its own. Unverified on desktop.
- 25 more of them: encrypted scenarios measure a passive that draws on the maximum MP, a cooldown shortened once for two targets, abnormalities by hits, by rage and by a held skill, and a perfect and an ordinary block in a duel. A unit test covers piercing drawn from critical power. The conditions of type 106 on gear have no tests of their own. Unverified on desktop.

## Travel (2026-12-22)

- Teleport scrolls (catalog format 75 adds the `Teleport` effect of item skills): the region question, the 10 s cast and the teleport run headless; the scroll is taken together with the arrival. Encrypted scenarios cover a broken-off cast, a forged destination, the cooldown and the Safe Haven rules. No desktop run yet.
- The Village Atlas lists the destinations of the Pegasus routes and leads to one choice per opening. "Unstuck" of the system menu runs through its own request and contract 16, with a countdown the server checks (an emulator rule). A fight closes both. Both headless only.
- NPC teleport lists (688 NPCs) and camps (58 NPCs) take their fare together with the arrival. Encrypted scenarios cover too little money, an unknown place, the list closing behind the player and both arrivals. Headless only.
- Pegasus flights (42 NPCs, 233 routes, 287 client paths) run over one or two maps. Encrypted scenarios cover the map, the fee, a watching player, the map change, the landing in another town, a rider who logs out, damage and death in flight, a take-off out of a fight or with open windows and a trade, and a duelist striking at a rider. A check with the real catalog follows every NPC journey from Stepstone Isle and Velika: 75 zones, 89 flights, 153 teleports and 158 camps, all with a known place. Headless only.
Aldrey (GF 115.02 desktop, 2026-12-18). An empty basket showed zero. Two Featherlight Potions quoted 10 silver on Sell. Removing the stack restored the original preview without changing inventory or money. Re-adding both and buying one Minor Replenishment Potable at 50 silver showed a net debit of 40 silver. SQLite confirmed 86,102 to 82,102 copper and one replacement item in the freed slot.

Aldrey multi-slot follow-up (GF 115.02). The client sent three separate sale requests for one, three and two potions. Removing the middle stack reduced the quote from 90 to 30 silver. Adding it again appended it after the other two stacks and restored 90 silver on the same contract. In a separate attempt after switching windows the client sent a second removal request for the new middle stack. The trace cannot establish why the client selected it. On retest after switching windows, left-clicking an empty inventory slot before right-clicking the three potions restored the basket. A single commit sold all six potions for 9,000 copper. The remaining inventory matched the baseline.

Pinned emu-reporting for playtest pagination and DataCenter coverage. Summary output matched all existing register pages on isolated copies. Game data and labels remain local.

RealmRevival now hosts the project and shared libraries. Keep the old GitHub namespace unused so installed launchers can follow redirects.

## Windows and buttons without an answer (2026-12-23)

The client asks for many things that the server did not answer, and mostly shows nothing then. Read in the client; nothing of it is checked on desktop.

- **Tooltips of items nobody owns.** The client shows the tooltip of an item it knows only by its kind when `S_REPLY_NONDB_ITEM_INFO` comes, and nothing before. The server answers for every kind, also for one that does not exist, as somebody would get the item now: unidentified when its options are still to be chosen, and with its whole time ahead. The attack, defence and text come from the client's own data. **Confirmed in the client:** that it waits, and that loot rolls, the broker, links and the rewards of dungeons ask this way. **Inferred:** that goods of merchants and rewards of quests do too. The lists that compare the item with worn gear stay empty, as they do for owned items. A client may ask 60 times at once and 20 times a second (emulator choice). A unit test covers the limit, an encrypted scenario the answers and a flood.
- **Links to one item in the chat.** The client asks for that very item, which belongs to somebody else. The server keeps the last 1,000 links of all chats and whispers with the players each was sent to. It describes such an item only to them, until they log out and as long as the player who linked it still has it (emulator choice: the original may keep links in another way). A guessed number opens nothing. A unit test covers the readers; an encrypted scenario a link, one to an item of somebody else, one sent elsewhere, and an item that is gone.
- **The menu over a name** opens for members of the party and for names in the chat, also of players far away or offline. The client asks by the number of the character there, which had no answer. It builds the menu itself; the answer decides only about the invitations into a party and a guild. **Confirmed in the client.** An offline player counts as having both, so that no invitation is offered that cannot arrive (emulator choice). Entries such as whisper and follow cannot be hidden by the server. An encrypted scenario covers a player far away, a member, an offline player by number and name, unknown ones and a flood.
- **Buttons of missing systems** say that the service is currently unavailable (`SMT_CANNOT_USE_SERVICE`, in the language of the client) instead of doing nothing. **Emulator choice.** `services/unavailable.tsv` names the 28 requests with the reason, among them battlegrounds, the leaderboards, petitions, reports, bargaining and guild quests; whoever answers one deletes its row, and a test fails otherwise. The menu of the client cannot be shortened: it comes from the client's own data, and `S_UPDATE_CONTENTS_ON_OFF` switches only parts of windows (**Confirmed in the client**). Only requests that a click sends are listed: Confirmed for most, Inferred for the four of companions and the right to invite into a raid. Buttons that open a window of their own first, and those that ask for an unknown contract, still do nothing. Unit tests check the table and the pause between two messages, an encrypted scenario the message.
- **Places of windows, tabs and colours of the chat, and how buffs are shown** come back at the next login. The client keeps them on the server and asks for them when it has loaded its other settings. **Confirmed in the client:** windows and chat belong to the account, it saves nothing before it has had an answer, an empty answer leaves its usual chat tabs, and one that reports a failure makes it ask or save again at once without end, so the server never reports one. **Emulator choice:** the settings for buffs belong to the character. A setting of more than 32 KiB, or one that cannot be read, is not stored; what is stored but unreadable counts as nothing. New tables `account_client_options` and `character_client_options`; databases keep working. Unit tests read the bytes as the client lays them out; an encrypted scenario saves, logs in again, and logs in with garbage in both tables.

## Party board and later systems (2026-12-18)

- The instance matching window lists its dungeons and lets ready parties in at once and matches the others by role (catalog format 120). It offers 23 of the 28 dungeons GF ships: those somebody can enter and clear. GF ships them with levels, item level and adventure coins, the party each needs (`MatchRole`) and the roles of the classes. Each member confirms on its own, has the dungeon with its party alone, pays its run once in coins and entries and returns to where it came from. Unit tests cover the compositions, the end of a run and the extraction; encrypted scenarios with up to four clients cover a ready party, one that ends while a member is loading or dead, the second look at the door, a stranger in the shared copy, a refusal, a logout during the question, a kick, too low a level, used up entries, a wrong role, the option for small parties, a pair and a healer matched while a fourth waits, the dropout label, a logout and the way back into the running dungeon, withdrawing, payment once each, also after a look into another dungeon, a member short of coins who is named, a cleared copy with a relog, a dungeon without entries and price, a wait that ends with the party, in a dungeon or at a level that no longer fits, and a fourth player who joins the running dungeon for one who left. A search among 5,000 waiting players without a tank ends at once. Unverified on desktop.
- Quest tasks with a time limit, rounds of visits to several NPCs, gathering several items and goal areas inside mission dungeons run (catalog format 95). In the real catalog every task of the main story has a kind and a placed NPC, and 191 of 269 missions can be finished with all they require. Headless only.
- Mail follows the layouts of the GF client: both mailboxes with pages and filter (`S_LIST_PARCEL_EX`), opening, taking one, several or all, deleting, the unread counters, and drafts with up to five stacks, money and a fee (catalog format 94 for `ItemData@buyPrice`). Attached items keep their inventory row with enchant, wear, damage, crystals and options, and no other window or trade can use them meanwhile. Mails expire after 180 days unless items wait in them. Blocked players cannot send, and one account can have 20 undeleted mails in a mailbox. Cash on delivery and returning are not modelled. Headless only, with byte-exact tests.
- Plants, ores and essences can be gathered (`gathering/nodes.tsv`, `kinds.tsv`, `gifts.tsv`): 7,909 nodes for everybody on 33,530 places. One player gathers a node at a time, for 15 seconds; others read that it is taken. It takes production points of the account, gives experience by level and goods that lie on the ground as loot of whoever gathered them, not of the party, and counts for quests. 5% of the picks give a richer gift. Walking away, a stop, a skill, a mount, a stagger, death or a logout ends a pick without cost, and the node is free for others at once. Nobody begins one in a fight. **Unknown:** whether a hit without a stagger ends one; it does not here. Points grow by the time online on every map, and slower while the character is away. **Inferred:** places of 17 of the 20 kinds, yields, return times and the growth of points; GF ships the places of the other three, the points of a pick and the most points. Players see nodes up to 3,000 units away (emulator choice). Unit tests drive two players through a pick, a pick cut short, too few points and a quest, and check every set and gift of the tables; an encrypted scenario takes a weed from the ground into the bag while a second player is refused. The dungeons of matched parties have no nodes. Unverified on desktop.

  What a pick is worth in experience. The points of a new account (`production_points_first` in `combat/constants.tsv`, 1,500) are 150 picks, which lead a new character from level 1 to 14; that constant is the one to change if it is too much. Later, points allow 18 picks an hour.

  | Level | One pick | Picks for the level |
  | ---: | ---: | ---: |
  | 1 | 196 | 4 |
  | 5 | 478 | 8 |
  | 10 | 1,460 | 14 |
  | 14 | 3,564 | 12 |
  | 20 | 11,008 | 13 |
  | 30 | 17,931 | 53 |
  | 40 | 29,208 | 152 |
  | 50 | 47,576 | 524 |
  | 60 | 77,497 | 966 |
  | 65 | 128,580 | 18,433 |
  | 69 | 156,290 | 169,672 |

- Crafting (catalog format 134, `crafting/results.tsv`, `professions.tsv`, `additives.tsv`): using a design teaches its recipe, `S_ARTISAN_SKILL_LIST` and `S_ARTISAN_RECIPE_LIST` fill the window, and `C_START_PRODUCE` asks for one piece of work at a time. It takes ten seconds; then materials, production points and goods change in one transaction, and proficiency grows up to 500, or 800 from grade 1 on. Unit tests cover designs, refusals, additives, a full bag, the extra pocket, materials that vanish and work that is cut short; encrypted scenarios learn a design, walk away from the work, finish it and log in again, and play 6383 to its end with the recipe learned on the way and before. Unverified on desktop.
  - **From GF:** materials, goods, exceptional goods, proficiency, points and additives. **Inferred:** the ten seconds, the chances and the experience, known for 121 recipes.
  - **Unknown for 97 recipes:** chance and experience, so they give no exceptional goods and no experience: Mahtnan's gear (4811 to 4894), its scrolls and jewel (4986 to 4990), 975, 6569, 9464, 9465, 9476, 9477, 90184 and 90185.
  - **Proficiency tests** (`crafting/tests.tsv`, `handlers/proficiency.rs`): whoever has 500 of a profession takes the test for grade 1, with 800 the one for grade 2 ("Take Test" in the crafting window). What is crafted while it runs counts, each part up to its most, and all parts have to be done. One test runs at a time; quitting loses its points. **A character has one profession of grade 1 and one of grade 2.** Item 6446 (200 gold) gives a grade up: back to grade 0 and 500, without the recipes of higher grades. Designs of a grade the character has not reached stay in the bag.

    | Production points for the test | Alchemy | Smelting | Processing | Etching | Cooking |
    | --- | ---: | ---: | ---: | ---: | ---: |
    | Grade 1 | 220 | 110 | 70 | 800 | 400 |
    | Grade 2 | 420 | 105 | 1,075 | 3,500 | 780 |

    - **Confirmed by the client data:** the tests, their recipes and points, the proficiency by grade, the one place for each grade, the item and what it takes away, and the packets. **Inferred:** that a master may have another profession of grade 1, because places count by the exact grade. **Unknown:** GF's text says that the most production points grow with the grades of an account, but the data has only one number (4,000), so they do not grow here.
    - The designs for Alchemy and jewels are sold by Gharol and Jojeren (183:2012, 183:2013) in Highwatch, who stood nowhere before. **Confirmed:** GF's `TerritoryData` lets them live there. **Inferred:** the exact spot inside its fence. An ignored test finds, for every part of every test, a design that a merchant in the world offers in its menu.
    - Unit tests cover parts, places, quitting and giving up; an encrypted scenario takes the test for Cooking, passes it, learns a design of grade 1, logs in again and gives the grade up. Unverified on desktop.
  - Experience of the first 1,500 production points of an account, for a character of level 1. The values stay as they are; `production_points_first` in `combat/constants.tsv` limits them.

    | Work | Pieces | Leads to level | Costs |
    | --- | ---: | ---: | --- |
    | Gathering | 150 picks | 14 | nothing |
    | Crafting Cream (204117), 26,452 a piece | 300 | 32 | 2,400 gold of materials |

  - **No recipe turns what merchants sell, or what is free, into more gold than it costs.** An ignored test compares all 218 recipes on a local GF catalog, of every grade, with exceptional goods and additives by their chance; found materials count with their sale price. Two things are held back for it (emulator choices):
    - **Held back: exceptional jewels** (28604 Ruby, 28605 Sapphire, 28606 Emerald, 28607 Diamond), until the economy is decided. With them GF's own prices would pay from a chance of 10%, 2.5%, 2.5% and 5% on; the inferred chance is 5%, and additives add 3 to 20%. Without them each jewel costs a tenth more than it brings. Additives are refused for them, and they still give experience.
    - The fifteen Craft Kits (204050) of "Santia's Workshop" (6383) come once per character (`quest/presents.tsv`). The quest could be abandoned and taken again after three conversations, and 110 kits make a Ruby for 100 gold.
    - **For the maintainer to decide: gold from found materials.** No merchant sells them, so only production points and the time for them limit this gold. All recipes and prices are GF's, and nothing is held back. `production_points_first`, `production_points_growth` and `production_points_most` in `combat/constants.tsv` are the levers.
      - 1466 turns one gathered ore (206817), which merchants take for nothing, into two or three 200999 for 3 gold each. The first 1,500 points of an account give about 1,300 gold and level 30 in 46 minutes, and every new account begins with them again; later points give about 158 gold an hour.
      - Fish crates bring far more than their fish. Computed with the old rod and Bait I, bait, Craft Kits and the points for ores and ingots taken off:

        | Crate | Sells for | An hour of waiting | An hour of winning every game | Selling the fish instead |
        | --- | ---: | ---: | ---: | ---: |
        | Fish Crate I (204200) | 200 | 94 | 517 | 28 and 176 |
        | Fish Crate II (204201) | 320 | 51 | 313 | 28 and 176 |
        | Exodor Fish Crate I (204251) | 220 | 275 | 783 | 93 and 521 |
        | Exodor Fish Crate II (204252) | 384 | 164 | 827 | 93 and 521 |

        Better crates of higher grades sell for up to 600 gold (204255), but take more filets: an hour of winning brings 248 to 290 gold with the others of Vexatus and 716 to 827 with those of Exodor. Better rods bring more filets; then production points are the limit.
      - 9464 and 9465 bring 10 gold for materials that sell for 1 or 2, but one of the materials has no source.
    - Mahtnan's Twin Swords (4717) take 50 of 4808, and dismantled at +5 they would give 51 back. Nobody can enchant them so far: the steps of their row (1129) are not known. Whoever adds them has to look at this again; the test then names it.
  - "Santia's Workshop" (6383) and "Let's Cook Some Fish" (61902) run with crafting. A task that asks for a recipe or a skill counts it when it is learned, and at once when it is known before. 61902 hands out 10 of the 40 Fish Filets for its dish; the others come from fish, and merchants sell the rest. Jefaln (`63:1136`), who hands out 6383, stands in Velika.
  - The client counts materials in the bag and in the extra pocket, and so does the server, the bag first.
- Boxes open (catalog format 123, `services/box_chances.tsv`, `services/box_goods.tsv`): in the client's box window (contract 53), one after another, or at once for those without a window. A box gives all fixed goods for the class, race and gender of the character and one draw, in one transaction. What finds no room goes by mail, until 100 mails of the system wait with something inside (emulator choice): they never expire, so then the series stops. A box without a window, and any box once that many mails wait, opens only if everything it may give has room, whatever is drawn, so a refusal tells nothing about the draw. A box without a window waits for its item cooldown and does not open during a skill, a reaction, gathering or on a mount. No box opens while a trade has one of its kind or its key on offer. The catalog holds 12,600 boxes with their goods; GF ships no chances, so the curated tables have them for 940 boxes with a window and the goods of 673 others. Boxes without known chances or goods, the 13 that offer a choice of goods GF does not ship, and two locked ones whose key GF does not name, refuse and stay in the bag. On the real catalog every class finds something in every quest box that opens, but Reapers in six Jumpstart boxes that no NPC leads to; the level 65 gear boxes hold gear each class can wear. The free TERA store leaves out the four boxes with Fashion Coupons (182470, 182471, 183696, 183697), as it does tokens. Encrypted scenarios cover a series, a draw, other classes, a full bag, a full mailbox, a cooldown, a box on offer in a trade, a box that is gone and old contracts. The window is unverified on desktop.
- Trade broker (contract 28, catalog format 113): characters offer items for a price, see their own offers and take them back, and search the offers by name, category, level, enchant, price and options, in pages of 9 with sorting. Registering costs 5%, buying 15%, ten offers may run. Sold goods and their money wait at the broker until each side collects them. Offers end after 7 days and go back by mail. Sales of 30 days can be searched, and the price window shows the lowest and the average price. Bargaining with a seller is missing. Headless only, with layouts read from the client.
- Timed items end (catalog format 107): their time starts when they first reach a bag and runs while the player is away. They leave bag, equipment and bank, not during a fight, and a mail once taken out, and are kept for 30 days of running time, in which a GM can give them back. Two of a kind can be combined for more time, and skill books for some days are forgotten after them. Items that had no end before keep none. Event items (759) get none either. A computer clock that is behind, or once more than three days ahead, ends nothing. Headless only.
- Using a token opens its shop (contract 20, `services/token_shops.tsv`, catalog format 87): 256 shops with 5,068 offers, including the level and glyph tokens of the story quests. Goods and tokens of events, whose end GF does not ship, are held back, and so is the Pearl (365) for 1,000 Fashion Shop Coins (202452), which would turn free costumes into gold. Tokens, goods and bag space change in one transaction. The other token items say why they open nothing. The free native store no longer offers tokens. Shops of merchants are below, under "Shops for reputation points" and "Shops of token merchants". Headless only, with layouts read from the client.
- Guilds (catalog format 82): founding through contract 10 with the party's consent, the guild and member tabs, invitations, leaving, removing members, a new leader, ranks, the announcement, guild chat, disbanding and guild names over characters. Every change is checked against the stored guild and rank in its transaction. The client's handlers and writers gave the layouts; the rules are checked on the server. Perks, levels, emblems, wars and the guild bank are not modelled. Headless only, with two and three encrypted clients.
- Guild finder (no catalog rebuild; new table `guild_recruiting`, which databases of releases get at the start): the list of guilds with all filters of the window, page by page, and the page of a guild with its text, play style, levels and way to join.
  - **Confirmed** by the client's window and texts: the layouts, 6 guilds a page, keywords of up to 30 characters, the play styles (PvE, PvP, casual), the three ways to join (application, at once, closed). **Confirmed** by the client's data: the size counts accounts, medium from 40 and large from 80.
  - **Emulator choices:** the highest level comes first, then the most characters; every keyword has to be in the name or the text, in any case; a guild has to have all play styles asked for; the own guild is left out; a guild that never said anything takes applications from everybody; one search in 250 ms, and a page asked for sooner waits.
  - The guild master changes text (200 characters), play style, levels and way to join; members who are online see it at once. **Confirmed** by the client: only the master has the button, and the length is the client's limit. The text is shown without markup of its own, but a search finds `<3` as it is read. Two changes need 10 seconds between them (emulator choice).
  - Strangers get only what the page of a guild shows: name, master, founding day, size, level, text and conditions. Announcement, ranks and their rights, funds, experience and the number of members online go to members alone.
  - A search through 2,000 guilds of 30 members holds the database for 5 ms. It takes longer (64 ms) only with a size filter while most guilds have as many characters as the size has accounts, because then their accounts have to be counted; the server remembers these numbers for a minute, for all players. Unverified on desktop.
- Players who look for a guild (new table `guild_adverts`): a player without a guild registers a message with size and play style, everybody reads the list, and whoever may invite can invite from it, also players who are offline.
  - **Confirmed** by the client's window and texts: the layouts, 50 characters, 8 adverts a page, the pause it counts down, "Already Invited" and "No Invite Authority", and that members of a guild cannot register.
  - **Emulator choices:** an advert is shown for 14 days, the newest first; 10 minutes between two adverts of a player, where the new one replaces the old; it ends when the player joins a guild; players whom the reader blocks are left out. The client has no request to take it back. Unverified on desktop.
- Applications (new table `guild_applications`): a player applies to a guild with a message, members see the applicants and their number, and whoever may invite accepts or refuses them, also while they are offline.
  - **Confirmed** by the client's code, texts and limits: the layouts; messages of up to 60 characters; the question with the guild's battles before the message box; that the leader and authorized members decide. The button "Apply" and accepting an invitation send the same packet, so whoever is invited joins and everybody else is asked. A closed guild and a level outside its range refuse the question and the application.
  - **Inferred:** the right to decide is the one to invite, which the client calls "Member applications" in the settings of a rank.
  - **Emulator choices:** an application ends after 14 days, with the guild, when it is decided, or when the player joins any guild. A character has at most 10 open ones and sends one in 10 seconds; a second one to the same guild replaces the message and raises no number. A guild that refused somebody gets no other application from them for a day. All of this is checked before the client asks for the message. Players whom a member blocks are missing in the list and the number of that member. Messages are kept on one line, without `<` and `>`. Letters that nobody sees or that turn the direction of a text around are taken out of all texts of guilds. A guild with "Join Now" asks the same question and takes the player in when the application arrives. All members see the list, 10 applicants a page.
  - The applicant reads "Application sent" each time. Neither the list nor the page of a guild can show an own open application: the button only goes away for members of a guild. The client has no request to take an application back.
  - Rights are checked at the decision: an officer who lost the right while the window was open reads so and gets the list without buttons. An applicant who joined another guild meanwhile is gone from it. What the guild asks for does not count at the decision: whoever accepts sees the level and may make an exception, also after the guild was closed (emulator choice).
  - An applicant who is offline does not hear of a refusal. The number falls for every guild the applicant waited for when they join or found a guild or are deleted; when an application ends after its 14 days, it falls with the next change or login. Unverified on desktop.
- Invitations to a guild end after 14 days, and at once when whoever sent it leaves the guild or loses the right (emulator choices; new table `guild_invitation_times`). Those in databases of older releases count from the first start.
- The quest journal hands out lost quest items again (`C_REQUEST_QUEST_BACKUP_ITEM`, `quest/recovery_items.tsv`): only for the active task, only what the character owns nowhere, with `SMT_INVEN_FULL` for a full bag. New copies of tradable items are bound (emulator rule). Gear that draws options is left out (88338, 88418). 24 of the client's 121 entries have no known amount or no matching task. Repeating a failed task (`C_ROLLBACK_QUEST`) is not modelled. Headless only.
- Granted items fill stacks up to `ItemData@maxStack` and take a free slot for each further stack (catalog format 80); a grant that needs more slots than the bag has changes nothing, and a turn-in names the full bag. No parcel holds more than five full stacks. One routine serves quests, loot, mail, merchants, crafting, achievements and GM commands. Merging stacks by hand in the bank and `ItemData@slotLimit` do not follow the client data yet. Headless only.
- An escorted NPC returns beside its player after a map change; the escort's time limit keeps running. Headless only.
- Pets and partners (catalog format 77): companion items give a companion of their own, `C_REQUEST_SERVANT_INFO_LIST`, `C_REQUEST_SPAWN_SERVANT` and `C_REQUEST_DESPAWN_SERVANT` list, summon, swap and dismiss them, other players see them, and the active one returns after a map change or login. Catalog format 132 adds abilities, food and levels: pets loot items or gold, lose one energy a minute while they are out, leave at 0, and eat. A new pet has 100 energy, so its first 100 minutes are free; after that Common Pet Food (30 gold for 30 energy at merchants, GF's price) makes **60 gold an hour**, at every level. The rate is Inferred for this version; `companion_energy_sec` in `combat/constants.tsv` changes it. Special storage, potions, gathering, partner skills and adventures are missing. Unit tests cover meals, levels and a whole life on paused time; unit tests on paused time also cover walls, heaps of loot out of reach and an owner who goes on. Encrypted scenarios cover looting within and out of reach, gold only, a full bag, switches over a relog, refused switches, a tired pet that is fed, and food that hangs on a letter. Headless only.
- Dismantling runs through contract 90 (catalog format 60): up to 20 listed items, fixed outputs from the client's `DecompositionData`, random ones from `progression/dismantle_random.tsv`, one transaction that needs unchanged items and room in the bag for whole stacks (`ItemData@maxStack`). Death ends the contract. An item with crystals in its sockets is refused until they are taken out. Headless only.
- Players trade items and money (contract 3, `S_TRADE_BOX`): invitation, up to 18 entries per side and 99,900,000,000 money, confirmations that a change voids, and one database transaction over both characters. Untradable (`ItemData@tradable`, which covers 969 of 984 quest items) and bound items are refused. Encrypted two-client scenarios cover a full trade, a refusal, a withdrawal, a changed offer, a full bag, a changed stack, a map load and a disconnect, each with the items and money of both sides. Trade history, time-limited items and locking offered items are missing. Headless only.
- Inventory size is per character: 40 slots (Reapers 48), eight more per purchase or per `extendInven` achievement, at most 120. Contract 37 with `C_EXPAND_INVEN_POCKET` buys them at the client's own prices (`InventoryExpansionCost`). Headless only.
- The party board (LFG) posts, searches and pages listings and carries applications (`C_REGISTER_PARTY_INFO`, `C_REQUEST_PARTY_MATCH_INFO(_PAGE)`, `S_SHOW_PARTY_MATCH_INFO`, `C_REQUEST_PARTY_INFO`/`S_PARTY_MEMBER_INFO`, `C_APPLY_PARTY`/`S_OTHER_USER_APPLY_PARTY`, `C_PARTY_APPLICATION_DENIED`). Layouts come from tera-data; the page size (16), goal limit (60 characters) and word search are fixed rules. An encrypted two-client scenario covers posting, search, the party window, a denied application and listing removal on joining a party. Desktop rendering is unverified.
- NPC AI reads `IsNpcInTerritory(zone, territory, template)`: whether a living NPC of the template stands inside the territory's fence in the NPC's space. 63 of 90,005 AI works remain unsupported.
- Shuttles follow `auto` and `moveWhenStepOn` flags: the 26 shuttles marked `auto="false"` rest at their first stop until a dungeon `Shuttle` step (75 steps over 24 shuttles) or, for two lifts, a boarding passenger calls them; they run their stops to the end and the next call runs them back. Boarding (`C_GET_IN/OUT_SHUTTLE`) moved to `handlers/interactions.rs`. Headless tests cover a called shuttle; the return trip reusing the forward leg time is an assumption.
- Dungeon clears: the 178 `ClearCondition` rows (`services/dungeon_clears.tsv`) name the NPCs whose kill clears a dungeon. A credited kill clears the run once per player and counts in the database; `C_DUNGEON_CLEAR_COUNT_LIST` answers `S_DUNGEON_CLEAR_COUNT_LIST` (tera-data layout). The clear notice is a chat line, since `S_DUNGEON_CLEAR` has no known layout, and clear rewards are not modelled.
- World geometry from the client, built by the launcher in the background (or by `tera-datacenter geometry`): `tera-datacenter terrain` extracts terrain heights and holes and static-mesh and blocking-volume collision (the simplified bodies) from the GF map packages, and `tera-datacenter paths` builds path graphs from them. The server walks actors over those floors (15-unit steps, climb 15, drop 50 unless knocked back or dashing, arrival within 16), paths blocked chases over the graphs (bounded grid search without one, home after three failed searches; a path to where the target was is followed until a search has found another), leads monsters home around walls and to targets on another storey, sends those without a way to their target home and puts those without a way home there, settles monsters placed off the floor on the nearest one within 300 units, stops knockbacks and dashes at object NPCs, checks Backstab spots, loads each continent's collision lazily, snaps reported heights to the floor and runs the speed check (32-sample windows, disconnect at 450 u/s or 1.1x the run speed after 10 s; `TERA_MOVEMENT_CHECKS`). Floating islands recall fallen players. SpeedTree trunks do not block. Headless only.
- Skill power (catalog format 99): 3.5% more per level above the learn level until 65, also for the follow-ups of a learned skill; the critical rates of whole skills; and critical power against monsters (abnormality effect 36). Encrypted tests cover each. Headless only.
- Warrior Edge: each listed hit of a skill gives its Edge once when it lands, for all its targets together (`combat/skills/edge_gain.tsv`, plus type 171 passivities), up to 10; it runs out after 8 s, and a Pegasus flight ends it. From 3 Edge on, Scythe and the finisher of Aerial Scythe spend it for more power and critical chance (`combat/skills/edge_explosions.tsv`, type 172 glyphs), on monsters and in duels. Encrypted tests cover several targets, a miss, too little Edge, the timer and a duel. Headless only.
- Player summons: `SummonNpc` skills (`combat/skills/player_summons.tsv`) spawn an owned NPC that follows its owner, fights the monster the owner strikes and leaves after its life time or with its owner. Command skills (`spirit*` targetings) order them; decoys draw monsters fighting their owner. Attack/defence ratios keep the authored template stats. Headless only.
- Dash and catch-back skills (catalog format 49): `dash` skills rush to their target for distance over `Dash@speed` (`S_INSTANT_DASH`) and strike with `dashRedirectSkill` on arrival; `catchBack` skills (Backstab) move the caster behind the target with `S_INSTANT_MOVE`. Stop distances are emulator choices. Headless only.
- Debuffs on monsters: attack, defence, critical stats, run speed and attack speed follow the abnormalities a monster carries, in the damage formula of both directions, in its movement and in the pace of its attacks (`S_ACTION_STAGE.Speed`). Unit tests cover each stat, stacks, expiry, least values, a rooted monster and a boss that is immune to slows; an encrypted fight covers a slowed chase, a slower attack and more damage, another the debuffs of glyphs on an ordinary monster and an immune boss. Roots end by damage and knockdowns, and a monster comes back with its own speed. Headless only.
- NPC HP is 64 bits wide from the extraction to `S_SPAWN_NPC`, `S_CREATURE_CHANGE_HP`, `S_SHOW_HP` and `S_BOSS_GAGE_INFO` (catalog format 100); 423 templates were cut at 2,147,483,647 before, 41 of them spawned. An encrypted test hits a boss with ten trillion HP. Headless only.
- Linked abnormalities (catalog format 100): Debilitate, Combative Strike, Divine Punishment and Curse take 20% of a resistance of their caster off both resistances of the target, Hammered 10% of the physical attack; 13 buffs gain a share of a stat as well, from `combat/abnormality_stat_links.tsv`. The support noted for catalog format 35 had no effect, because GF ships no `StatLink`. That GF still applied the links is Inferred. 22 links in periodic effects, shields and damage multipliers are not implemented. Encrypted tests cover a monster and a duel. Headless only.
- Abnormality stacks and on-hit MP: stacking abnormalities (`combat/abnormality_rules.tsv`) add a stack per reapplication up to their maximum, send it in `Stacks` and scale their stat effects; landed targetings give HP, MP, class resource and abnormalities (`combat/skills/on_hit_gains.tsv`) per struck target, small monsters 0.34, or once where authored as flat; MP is scaled by passivity type 213, and `combat/skills/critical_rates.tsv` and `targeting_critical_rates.tsv` multiply the critical chance of a skill or of single hits, in duels too. Built-up resources decay once per second unless a recent hit stopped it (abnormality effect 33), and a full pool holds its abnormality. "Skip this for now" (`C_JUMP_QUEST`) finishes the quest group with its rewards. NPC-side stacks are not modelled. Headless only.
- Skill movement and hit areas (catalog format 58; a `C_NOTIFY_LOCATION_IN_ACTION` report stops the movement of its stage, enemy attacks strike only their authored areas): skills move their caster by clip distance times `rootMotionXYRate` along the clip's own pace, and hits, stage changes and the action end use that position. Player and NPC hits test the authored area (offset, both radii, sector, height) against the target's hit cylinder. `second_hit` targetings strike around each struck target; those of `combat/skills/second_hit_reactions.tsv` only at a target that a stun already held. `interval`/`until` targetings strike at each interval, and an action lasts at least until its last targeting. Projectiles without flying speed (traps, Rain of Arrows, Meteor Strike) lie in the world, strike on their own clock and outlive the cast (`combat/placed.rs`); `delayed` targetings are not modelled. Chains open at `Pending@startTime` and stay open 250 ms past the action end (emulator choice). Headless only.
- Skill cancel windows (catalog format 48 adds `Cancel@moveCancelStartTime`): movement cancels a cast only from its authored `moveCancelStartTime`, and a new cast interrupts the playing skill only from its `rearCancelStartTime` unless it chains from it, is evasive, or the playing skill is held. `MoveInvincible` no longer extends the action, and targetings with an authored zero `Effect@atk` (Battle Cry, Infuriate, Charging Slash) deal no damage and apply only the skill's aggro and debuffs. Letting evasive skills cut in at any time is the emulator's choice. Headless only.
- Friend requests: `C_ADD_FRIEND`, `C_ACCEPT_FRIEND`, `C_DELETE_FRIEND` and `C_CHANGE_FRIEND_MEMO` keep a request or friendship with a note per side, changed in one transaction (`character_friend_details`). Refusals, the 100 entries, three requests per player and day follow the GF texts. Encrypted scenarios cover consent, crossing requests, refusal, blocks and notes with raw bytes. Desktop rendering is unverified.
- Ready check: `C_CHECK_TO_READY_PARTY` and its answers run one check per party with `S_CHECK_TO_READY_PARTY` and `S_CHECK_TO_READY_PARTY_FIN` for up to 60 seconds. Encrypted scenarios with three clients cover the raw bytes, late and repeated answers, a member who leaves, a leader change and a disconnect; a unit test covers the timeout. Desktop rendering is unverified.
- Whoever loses the connection keeps the place in the party and finds its looting rules, its copy of a dungeon and a paid run again. Unit tests cover the lead, the time a place is kept, a party with nobody online, logins that are broken off or never end, a ready check without anybody to ask, a party that recruits, a member who leaves in the moment of a request, and a cleared copy that waits. Encrypted scenarios cover a leader whose line breaks, a new login over an old session, chat after the return, a relog inside a running and a cleared dungeon, a party that ended meanwhile, and a deleted character. The label of a dropout who stayed away too long is covered by unit tests only, as the five minutes are too long for a scenario. Unverified on desktop.
- Party looting rules (catalog format 93 adds `ItemData@boundType="Loot"`, `requiredClass` and quest items): `C_PARTY_LOOTING_METHOD` decides who receives a drop: the picker, the next member in turn, a server roll (`SMT_ITEM_ROULETTE_VALUE`) or the dice window (`S_ASK_BIDDING_RARE_ITEM`, `C_TRY_ITEM_BIDDING`, `C_END_ITEM_BIDDING` as a pass, `S_UPDATE_BIDDING_COUNT` for drops that wait). Rolls are distinct numbers from 1 to 100, one drop rolls at a time for 60 seconds and the highest roll wins; the party cannot be dismissed meanwhile, and a kick waits for the end of the roll its target takes part in; everyone passing puts it back for the next pickup. Class, bind-on-pickup, gear and combat options work, money is divided, and rosters carry the rule. The starting values are curated; GF's own are unknown. Gold bidding is not modelled. `/roll` (`C_REQUEST_DICE_THROW`) shows `SMT_CHAT_DICE_THROW` to the party. Encrypted scenarios with three clients cover each option, a member who leaves or disconnects during a roll and a leader change. Desktop rendering is unverified.

## Source organization and table checks

- An encrypted loopback client recovers the saved village zone and coordinates after shutdown during travel.
- Release checks run independently before packaging. Manual builds default to artifacts and version tag pushes still publish.
- The release notes generator handles both published tags, including the first tag on Windows PowerShell.
- The standalone emu-telemetry library now provides NPC and dispatch timing.
- The pinned emu-assets parser checks TSV widths and keeps source line numbers. Game schemas stay local.
- Lifecycle tests use emu-testkit for loopback reservations, release checks and deadlines.
- The pinned emu-runtime crate handles listener rollback and a five-second session grace period.
- Launcher tests inspect the server command for explicit options, unset placeholders and both network ports. The option catalog remains embedded.
- The new server module layout passes workspace tests, Clippy and the generated protocol report check.
- Headless clients reconnect to the same store across runtime restarts. Fixed-count fixtures now exercise the production bootstrap and preserve the 80 ms scenario clock.
- Server lifecycle tests pass for status bind failure, ephemeral HTTP status, game handshake, shutdown and restart on the same ports.
- The code generator separates route analysis, protocol reports, command coverage and gameplay reports. The progress check, workspace build, 248 standard tests, both GF catalog tests and Clippy passed.
- Quest persistence separates event savepoints from item, progression and travel effects. All 20 database tests pass.
- The catalog inspector runs separate world, item, skill, quest and service checks with a shared index and deterministic result ordering.
- Workspace tests cover NPC launches, impacts, event tasks and GM argument parsing. Encrypted quest and skill scenarios are grouped by behavior.
- Tests regenerate the complete embedded world, check registered gameplay files and reject invalid parent links, profiles, headers and unused tables. A forced replacement failure restores both originals.
- DataCenter tests pass after isolating table I/O, shared profiles, world imports, quest objectives and combat skill extraction.
- The gameplay modules share the TSV row parser. Asset tests exercise class, resource and combat lookups through the crate root.
- Gameplay table readers share path constants. The progress check passes with the coverage and class paths.
- World tables and corrections share a nested layout. Round-trip and embedded correction tests pass.
- The build and importer resolve logical table IDs through a shared registry. Discovery rejects unregistered TSV files.

## Combat AI, dungeon events and GF 115.02 parity (2026-12-13)

Catalog format 36 extracts GF `Anger@gaugeSize`. NPC aggro uses a weighted hate list (highest entry, new-target bonus, per-second decay of other entries) and anger mode fills from damage up to the authored gauge for the configured time (`combat/npc/anger.tsv`); templates without a gauge, including the Stepstone monsters, never enrage. Aggro is weighted by sight, hate skills and reactions and spreads each second to same-clan NPCs in range (`npcAggro` world table), replacing the hunting-zone pull. Skill taunts, forced top aggro and flat aggro/anger per hit come from `combat/skills/aggro.tsv`. Scripted dungeon events also start from quest progress, territory entry and exit, NPC states and kill counters, and can kill a territory's NPCs, turn their AI off, play movies and finish quest tasks (`updateQuest`). Catalog formats 37 and 38 add the hunt-collect, dungeon-event and abnormality quest task kinds. AI direction conditions (`GetTargetDir`, `PcTargetByDirectionEx`) and `IsPrevAttack` are evaluated, and flat defence reduction precedes piercing. Dungeons check the level and count daily entries; parties share looting rules, live vitals and positions. Doors and shuttles from `assets/world/geo` spawn per space, and `dynamicGeo` steps open doors. Private chat channels work and the channel list shows the zone's single channel. Players keep a saved teleport position list, accept teleport offers (`/@summonParty`), and dungeon `setPos`/`teleport` steps move them. Enchant-attempt conditions count successful enchants. Defence tasks (`수호Task`) complete when their time runs out with the NPC alive. Escort quests (`호위Task`, catalog format 46) bring a following NPC into the goal territory within the time limit. Event steps play sounds, set dungeon camera zoom and switch territory abnormalities. `activeRotate` AI works turn NPCs with `S_CREATURE_ROTATE`. NPC AI patterns select attack weights by HP range and `changePatternList` events. Dungeon events also start on conversations, work-object use, wipes, player counts and named event gauges, which show their bar and feed `GetEventGage`. Party members share aggro within `aggroSendToPartyDistance`; a party death can start anger mode, which opens with the `onChangeAngerMode` skill. Headless only; desktop verification pending.

Catalog format 35 adds authored `ChargingStageList` held-charge limits (`max_charge_ms`). Combat AI executes authored `AngerMode` behaviors (`angerBehaviorId` / `angerBehaviorType`) while an NPC is enraged, `social` works (`S_SOCIAL`), and target-angle (`GetTargetDir`, `PcTargetByDirectionEx`), skill-range (`IsInSkillAttackRange`) and target-class (`GetTargetClass`) expressions. Dungeon events support `eliminate`, `timer`, `npcreset` and `initialize` triggers plus `timer` and `eventstate` tasks. Patch notes and differences are recorded in [GF 115.02 differences](GF_115_DIFFERENCES.md). Unit tests cover all new rules; desktop verification remains open.

## Combat, abnormality and passivity parity (2026-12-13)

Catalog format 34 extracts `Passivity@prob`, NPC `Area/Reaction` motion IDs (`reaction_skill_id`), periodic stamina ticks (type `53`), and stat effects `19`, `20`, `105`, `168` and `1001`–`1010` (physical/magical amplification, resistance, crit power, piercing, ignore defence and threat). `StatSheet`, `damage.rs` and `S_PLAYER_STAT_UPDATE` apply all of them, and healing paths scale by `HealReceived`. NPCs now track per-player threat (10% aggro hysteresis) and 36 s enrage windows at 10% HP damage (`S_NPC_STATUS.Enraged`), unlocking passive conditions `9`–`11`, `21`, `26` and `29`. Passivities `20` (threat), `21` (MP regen), `25` (attack speed), `77` (skill range), `109` (block bleed-through), `156` (target debuff on hit), `157` (self buff on hit), `164` (skill threat), `165` (skill heal), `167` (conditional crit power), `179` (airborne crit), `183` (stamina on hit), `193` (Valkyrie runemarks via `S_WEAK_POINT`), `194` (crit power scale) and `209` (on-cast self buff) now run, alongside NPC periodic HP ticks and player expiry `HpChange` (`221`). Encrypted tests cover stamina ticks, expiry death, runemark stacking/detonation, NPC enrage, linked target debuffs and physical/magical stats; desktop verification in GF `115.02` remains open.

## Alpha 0.6.0 packaging (2026-12-23)

Prepared `v0.6.0-alpha` (catalog format 141) covering the whole main story, crafting, fishing, gathering, enhancement points, glyphs, boxes, etchings, dungeon matching and events, and monsters that call for help. Databases of all seven earlier releases open with it, checked headless. Desktop verification remains open.

## Alpha 0.5.1 packaging (2026-12-23)

Prepared `v0.5.1-alpha` (catalog format 119), which brings databases of all earlier releases up to date. Desktop verification remains open.

## Alpha 0.5.0 packaging (2026-12-23)

Prepared `v0.5.0-alpha` (catalog format 119) covering the completable main story, trade broker, guilds, mail, trades, Vanguard requests, adventure coins, crystals, item options, skill polishing, healing and resurrection, class mechanics and monster fights. The tagged version cannot open databases of `v0.4.0-alpha` and earlier. `v0.5.1-alpha` brings them up to date (`database/src/upgrade.rs`), checked headless with the schema of every release. Desktop verification remains open.

## Alpha 0.4.0 packaging (2026-12-22)

Prepared `v0.4.0-alpha` (catalog format 58) covering world terrain/collision/path graphs, authored skill movement and hit areas, traps and landed-hit rules, duels, equipment evolution, parcels, player inspection, friend groups, expandable inventory slots, tutorial skipping and searchable GM ID pickers. Desktop verification remains open.

## Alpha 0.3.1 packaging (2026-12-19)

Prepared `v0.3.1-alpha` (catalog format 50) covering combat cancel windows, zero-power targetings, abnormality stacking, on-hit MP recovery, dash/catchBack skills, Warrior Edge, player summons, dungeon clears and party dice rolls. Desktop verification remains open.

## Alpha 0.3.0 packaging (2026-12-18)

Prepared `v0.3.0-alpha` (catalog format 46). Release workflow now runs Rust CI checks, protocol progress, and the Windows release build in parallel with a dedicated `release` cache before publishing. Desktop installation and upgrades still need verification.

## Alpha 0.2.0 packaging (2026-12-13)

Release notes derive the required catalog format (32) from the packaged revision. Desktop installation and upgrades still need verification.

## Personal storage (2026-12-12)

The encrypted client fixture deposited 750 coins, withdrew 250 and recovered the remaining 500 after reopening the database. It split a stack, swapped slots, sorted the page and merged a partial withdrawal. Invalid owners, stale item IDs, unsupported pages, insufficient funds and requests after cancellation left the tested state intact. Database tests cover integer overflow and rollback. GF desktop packet layouts and presentation remain unverified.

## Same-zone travel and interactions (2026-12-12)

The encrypted storefront fixture reproduced a 500-coin debit from an old basket after village travel within shop range. Replaying the old commit now leaves the balance and bag unchanged. A new contract buys one item for 250 coins. Separate regressions check that gathering deadlines disappear before acknowledgement, document IDs advance across travel and a replacement presence releases a shared NPC even if a job still holds the old sender. Desktop presentation is pending.

## Transfer disconnects and character reservations (2026-12-12)

A headless transfer test previously reloaded 2,007 HP and 1,300 MP after the online values had reached 41 and 17. Both the delayed departure and loading cases now preserve 41 and 17 alongside the committed destination. An encrypted two-player test confirms that the remaining member receives the party leave packet. An injected SQLite failure during starter setup permits a retry without releasing an existing session's reservation.

## Delayed effects and space changes (2026-12-12)

Headless tests cover cancellation and replacement before a launch, replacing an action after release, processing both deadlines on a late tick and clearing pending effects on departure. Server-spawned flights use a process-wide ID sequence. Travel and logout share the same departure path and snapshot live HP and MP while removing the character. Two-client presentation remains unverified.

## Inventory transactions (2026-12-12)

Database regressions reproduced oversized discard deleting a whole stack and automatic recovery replacing copies already stored in the vault. The fixes reject stale quantities and restore only the character-wide deficit. A three-quest test verifies that rejecting one reward undoes its grant and partial ingredient removal while the other two transitions commit. The encrypted inventory test covers invalid discards, a valid partial discard and a reconnect.

## Branch validation and quest events (2026-12-12)

Catalog 22 preserves choices until world stages load. On GF revision 387463 the embedded stages restored valid paths for missions 801, 3901, 4001, 4503, 4803, 4902, 5001, 6305, 17216, 61902 and 61904. The raw unsupported task count fell from 776 to 711 because the importer stopped erasing branch data. This count cannot establish completed gameplay. Validation checked all 28 file digests and reported 1,347 unresolved references.

An injected second-quest failure rolled back the first reward and counter. Reopening the database and retrying awarded each quest once. The inventory recovery test checks ownership, active step, missing quantity and repeat requests. Desktop verification remains open.

Encrypted combat tests verify the 1/1 hunt update before the next task, a concurrent 1/2 hunt and the surviving target. Red marker removal for Agitated Ghilliedhu requires a GF desktop check.

Encrypted tests cover manual learning, rank replacement IDs, duplicate requests and exact payment. The result, skill list, inventory and crest refresh are sent in sequence. GF shortcut placement remains unverified.

Encrypted loopback verifies separate grants for Damaged Zo-Zo, Needle and Thread and Sticky Grass. Gathering emits one loot notification and leaves both earlier stacks unchanged. An empty bag at the gathering checkpoint receives only grass. Quest starting-item recovery remains independent.

Catalog format 21 includes documents and skill-specific speed modifiers. Run `cargo test --locked -p tera-server stepstone_runtime_catalog -- --ignored` with a local GF catalog to check the letter, Lancer modifier, pose, speech, ally targets and boss triggers.

Issue #26. The effect belongs to the Lancer: eight stacks from landed combo hits load "Combo Attack", whose client text reads "Increases Shield Barrage speed on next attack". It lasts ten seconds, speeds up Shield Barrage by 20% and nothing else, and the next one uses it up. The combo restores MP on every landed hit.

Desktop checks pending for Sticky Grass markers (#7), turn-in popups (#18), Anya and Zo-Zo during departure (#21), Shadetree speech (#24), Emun and Valkyon allies (#25, #31), Emun's letter with its own closing label (#29), Bertell on departure (#30) and Deplen on approach (#32). For #33 verify the rescue sequence from a normal quest playthrough.

For #28 set `TERA_XP_TRACE_PATH=data/xp.tsv` before server startup. Each run replaces the file. Compare committed awards at Predator and Walgrey by character, source, zone, template or quest, level, cumulative XP and remaining XP. The recorded route is 4,964 XP short of level 5 at Predator and 27,672 XP short of level 7 at Walgrey. No multiplier has been assumed.

[DataCenter coverage](DATASHEETS.md) compares all 651 source inventories with extracted nodes and measures ten runtime projections. Use the documented --check command after regeneration. Unmapped fields and test names are review leads. Only manual checkboxes record client passes.

The NPC registry now separates targets, damage, loot, simulation and presentation. NPC visibility is per viewer and no longer cancels other players' attacks. The Deplen scene override suppresses ambient actions on the injured model (#32). Check the pose on approach and the #21 departure in the client. Combat, skills, dialogue and work objects now separate dispatch from lifecycle and effects. Over the encrypted transport nothing moves or animates Deplen (`599:151`) from his appearance at a distance through his last dialogue; that he lies down belongs to his client template.
The NPC registry now separates targets, damage, loot, simulation and presentation, and keeps NPCs by space. Unit tests cover a space that comes to rest, wakes for a player, a change or a respawn, and a player who goes to another space. NPC visibility is per viewer and no longer cancels other players' attacks. The Deplen scene override suppresses ambient actions on the injured model (#32). Check the pose on approach and the #21 departure in the client. Combat, skills, dialogue and work objects now separate dispatch from lifecycle and effects.

The [playtest register](manual/README.md) links each indexed name to the checklist and shows passes per name for quests, classes, skills and dungeons. The coverage report counts named and unresolved candidates separately from tester results. Summary refresh preserves the last source report.

Issue #28 remains open. Configured 10,220 base kill XP values in `progression/monster_exp.tsv`. Of 12,425 GF non-villager templates with zero XP, 9,927 match zone, template, shape and level. The recorded Stepstone route originally reached 8,149 total XP after Predator and 16,041 at Walgrey. Replaying with these values predicts 11,662 and 19,554 (levels 4 and 5). Investigate missing multipliers or reward sources before treating levels 5 and 7 as verified.

Issue #20. The client tints an item red while one of its requirements fails, and looks again only when the slot is drawn anew. Sticky Grass is the only item of its quest that requires a player at peace, so it came in red because the client believed the player in a fight at that moment. Every stat update said "at peace" whatever the player did; it carries the true state now, as `S_USER_STATUS` does. Grass picked within the seconds after a fight still arrives red. **Unknown** whether the reporter had just fought.

Issue #47. Armour belongs to the maximum of the MP bar and only a buff shows as a bonus: 1355 / 1355 with the Hauberk of Family Ties. The client draws both numbers as it gets them. An encrypted scenario covers both; the look of the official bar is unconfirmed.

Issues #20, #21 and #33. Gathering and quest turn-in send changed bag slots. Departure scripts retain the source NPCs while work markers update. The encrypted Flare Gun test crosses the shrine boundary in both directions. It checks for a single enable on entry, no repeat inside, denial on exit and one advance to step 11 after reentry. GF inventory use and turn-in passed from a seeded step 9. The rescue scene remains unconfirmed.

Issue #30. An NPC that a quest takes away stays until the named task is done, and one that a quest brings comes once it is done. 475 rows of `npc/phases.tsv` took their NPC away when the task began, one step too early: the two soldiers beside Bertell vanished on the acceptance of For Valorous Service, and in more than a hundred places an NPC who moves on with a task was in neither place while it lasted. **Inferred**, as GF does not ship the rule; its quests agree, since no NPC that a task needs is gone before it. An encrypted scenario covers acceptance and departure of all three. Bertell himself stayed visible on acceptance on GF 115.02 at `463eb80`. Deplen (#32) was prone on login nearby and through the step 9 to 10 dialogue. Check his first appearance when approaching from a distance.

People of the story in two places (2026-12-23). A walk through the missions of Stepstone Isle over the encrypted transport met six Anyas at once in the village and at the camp, Walgrey at the camp from the start, and Anya and Emun in the woods before their scene. 62 placed NPCs had no row in `npc/phases.tsv`, 126 rows named a task by a number that GF does not use (it shortened 15 quests), and an NPC that an event brings ignored its rule. All three are fixed. Ten templates belong to missions 59907 and 59908, which GF lacks, and seven more to steps that GF cut out of 200001, 50601 and 61801; they never appear. **Inferred**, as GF does not ship the rules; a scenario covers Walgrey, Emun, Anya and Deplen, and an ignored test goes through every task with the GF catalog. **Unknown:** when Anya `827:226` should stand beside the Tiaran Sapling; GF's map has her there and no rule names her.

Nobody misses whom a quest needs (2026-12-23). The rules above hid people whom a quest still needed: 2501 stopped at its choice, a reward that found no room took the NPC away for good (47 last talks), and 50533 and 250001 had givers who came only after their own quest. Whatever its rule says, an NPC is there for a player whose quest needs it at the current step, for a choice, a delivery or the turn-in, and for whoever may take a quest from it now. In a dungeon that others share, everybody sees the allies that events bring; on a map of one's own and in the open world the rule decides. An ignored test asks this for every quest and task of the GF catalog, the story walk plays through with all 13 classes, and encrypted scenarios cover the refused reward.

Level up (2026-12-23). It filled HP and MP only to the values of the class, so a bonus from gear or passives was missing from the bar: 2,007 of 2,371 in one walk. Both are filled to the maxima that the character has, and the client gets them with the new stats. Who is dead stays dead. The level command of GMs does the same.

The battle of Shadetree twice (2026-12-23). The stages of 59906 kept by hand brought allies, monsters and the Argon Predator for tasks 3 and 5, and so do the events of that map since they run. The stages of these two tasks are gone. That of task 4 stays, because after a new login the events are over; a stage only brings an actor that does not stand there already. A walk with the GF catalog meets one of each. The 17 monsters of the battle stand there from the start but are hidden until task 3, so nobody kills them too early. Whoever gives the quest up and takes it again on the spot finds the map as new: a map of one's own starts over for a quest that comes back.

Ten people in two places (2026-12-23). GF lists places in `StrSheet_NpcLoc` and, kept by hand, in `StrSheet_NpcLocManual`. Ten people are in both: Adela, Mukhem, Troius and Samael in Velika, Hailana, Gredianus, Yunari, Henan, Gaderong and Ramull elsewhere. Troius and Gaderong stood in two different places, the others twice on the same spot. The second list only adds whom the first one lacks. **Inferred:** which of the two places is right.

Packs of monsters (2026-12-23). GF's map names a pack by one point, so 2 to 21 monsters stood inside each other in about 5,160 places of the open world, the first of them behind Velika. **An emulator choice:** the first keeps the point and the others stand around it in a spiral, about 90 units apart, each at the next place to which one can walk from the point without a wall or a drop deeper than 50. Measured on 22 maps with their terrain: of 13,465 none ends 100 units lower or nearer than 60 to another; 528 find no such place and share the point. Villagers, whoever a quest brings, takes away or sends the player to, and everybody in dungeons keep their places; parties of events have offsets of their own.

Only desktop testers mark checkboxes. Source keys stay in Markdown comments. Unresolved labels are omitted from the totals. Full generation reads the GF image and runtime catalog. Summary refresh works without local client data.

## Abnormality stats and immunities (2026-12-22)

- Catalog format 65 separates effects on hits and skills (`SkillEffects`: 104, 105, 162, 167, 230, with target kind and bounds) from stats and keeps the immunity mask of type 245. Percent buffs use the character's own stat as their base. Unit tests cover the formulas; encrypted scenarios cover the stat packet with a percent buff on top of a passivity, MP costs, a locked skill, and immunities to control, damage and attacks. Desktop values are unverified. Landing chances, 338, 103 and 287 are open.

## Abnormality lifecycle (2026-12-22)

- Catalog format 62 keeps `kind`, `level`, `priority`, `infinity` and whether an abnormality survives death. Server-only rules come from `combat/abnormality_rules.tsv` (4,592 abnormalities) and `combat/abnormality_effect_rules.tsv`; both list only IDs the GF client has, and unlisted ones follow the defaults.
- Players and NPCs share the rules for refusing, replacing, refreshing and cancelling. Companions (264), follow-ups (223), stack triggers (248), final HP changes (221), one shield pool (227) and periodic effects (51 to 53) are applied.
- Abnormalities with a time limit are saved at logout with their remaining time and stacks; real-time ones also run while offline.
- While a zone loads, periodic effects pause. Abnormalities of scripted territories end with the zone, and a logout at 0 HP keeps only what survives death.
- Unit tests cover the formulas and rules. Encrypted scenarios cover slow loading with a lethal poison and with an MP drain, absorbed hits on NPCs, companions and stances, a stack trigger, leaving a zone, a relog, a used-up shield, lethal periodic damage and buffs that end with a skill. Nothing was checked on desktop. Landing rolls, resists and the remaining cancel conditions are open (see `SESSION_HANDOFF.md`).

## Landing of debuffs (2026-12-22)

- Catalog format 72 keeps the `property` of abnormalities and merges what GF strips from the skills: landing rate, force and time per target size (`combat/skills/abnormality_landing.tsv`, `combat/npc/abnormality_landing.tsv`). NPC skills keep the time of each abnormality. Strength, resistance, immune categories and forgetting time of 22,508 of 25,979 NPC templates come from `combat/npc/reaction_stats.tsv`. Of the others, 79 bosses (a `BossGage` entry, or `elite`, `showAggroTarget` and at least a billion HP) have the values its bosses share, and the rest use its first row (the most common monster). The formula covers growing resistance and a factor for several targets.
- Unit tests use worked numbers. Encrypted scenarios cover a landed, a resisted and a refused debuff on a monster and a boss, and a player who resists. The messages in the client are unverified on desktop.

## Shots (2026-12-22)

- Whom a request names is checked: once each, on the way to the crosshair, in sight, no more than the area allows. Scenarios name one target twenty times, enemies behind and beside the archer, and let the archer jump back 350 units while the arrow flies. Sight is not covered by a scenario, since tests have no terrain.
- Catalog format 111 keeps the areas without an angle of shots and lock-on shots (`SkillArea::is_aimed`) and when a shot leaves (`ShotLeavesMs`, 4,749 rows). Of 5,743 attack rows without a strike 1,057 are left; most only launch projectiles or lead to other skills.
- Tests cover the extraction, a target that is not the nearest, an arrow through two of three targets, a miss, a target out of range and an arrow that lands after its archer rolled away. Headless only: that the desktop client names its targets follows from the layout of the request.

## Projectiles and attacks of all classes (2026-12-23)

- Catalog format 122 holds the 3,995 launches of 3,034 player skill rows (`Launches`) and marks the 2,633 projectiles that strike whom they meet (`Collides`). How they fly was in a curated table before, one projectile per skill.
- The ignored test `attack_skills_reach_the_monster_in_front` needs a local catalog. It casts what each class can start at level 70, without gear, at one monster from eight distances, and fails when an attack hurts nobody that is not in its list of exceptions. It covers Fusions and Implosion, Runeburst on an enemy with runemarks, skills behind a locked category and those of polishing options. It takes about twelve minutes and has a row for each distance. The last run made 1,135 casts of 1,119 skills: 760 hurt the monster somewhere, 62 were refused because they only start from another state, and 11 with power hurt nobody for the reasons that the test lists.
- Scenarios cover volleys, shells that burst once or wait for a second press, the edge of a big body, second hits in a crowd and after a cut, blades that strike on their way and hand over to another, delayed shots, a stab that turns into another skill, a guard that strikes and a charge that goes off by itself. They also cover a shot at locked targets without a lock in three packets, a guard pressed again and again, a blade whose owner dies, and a flight cut short by its life. Walls have no scenario, since tests have no terrain. All headless.
- A hit asks the journal in the database only when some task wants its skill (`RuntimeCatalog::asks_to_hit_with`). Before, every hit on a monster did, and came late while something else was being saved; a scenario strikes with the database held. A hit that kills still waits: its loot, experience and quests are stored before it is shown.

## Pushes and pulls (2026-12-23)

- Unit tests cover the way of every kind of push, a wall, large monsters, how long a push takes, how far a slow one gets, which reports of a pulled client count and at which height, fixed objects, the leash, and a player who moved, fell or died before the end. Scenarios stop a pulled player and a pushed duelist at a gate, let a player pull a monster into its next strike and fail with a boss, a monster pull a player whose client stays silent, and a duelist push another. All headless.
- Catalog format 126 joins the client's speeds of `DynamicReaction` with curated directions and distances (`Push`): 2,565 areas of 688 player skill rows and 2,379 areas of monsters.
- Unit tests cover the way of every kind of push, a wall, large monsters, how long a push takes, and which reports of a pulled client count. Scenarios let a player pull a monster into its next strike and fail with a boss, a monster pull a player whose client stays silent, and a duelist push another. All headless.
- The ignored test of all attacks takes the size of its monster from `TERA_AUDIT_SIZE`. At a medium one 760 of 1,135 casts hurt it, as without pushes. The one row that seemed to lose its hit (Brawler, 260100 at 200 units) had continued the chain of the cast before; alone it hits every time.

## Reactions of players (2026-12-22)

- Catalog format 72 joins the client's `basicRate`, `miniRate` and `ignoreSkill` of every area with curated motions (`combat/npc/area_reactions.tsv`, `combat/skills/area_reactions.tsv`) and adds `reactions.json`: stagger and knockdown of 99 player bodies and about 590 NPC bodies with time and distance. An NPC area without a row (5,885 areas of skills the older data lacks) uses the common motions, knockdown 2 and stagger 1.
- Resistances and windows without reactions of running skills come from `combat/skills/reaction_guards.tsv`; an unlisted skill has the ordinary values. The chance, the order inside a hit and the rules for getting up are fixed.
- Monsters and duellists react to players by the same rules (`npcs/reactions.rs`, `combat/duels.rs`), with sizes, PvP rates and the wear of repeated reactions.
- A hit measures a player from where its running skill has carried it, and a reaction begins there. The first position report sets the client's own start; the rest must follow the way within 25 units, fall no faster than 600 units a second and cross no wall. A reaction takes a rider off its mount, and projectiles that have left fly on.
- Unit tests use worked numbers. Encrypted scenarios cover a lunge, a dash and a duellist's lunge cut on their way, a rider, a monster that breaks off its attack, a boss that does not, a duellist on the ground, a knocked down player who cannot act until it ends, getting up by a skill and by moving, a stun of the same hit, position reports, and a block that prevents it. Unverified on desktop.

## Passivity conditions (2026-12-22)

- Catalog format 59 keeps the target kind of a passivity (`mobSize`: any monster, players, small, medium, large) and the abnormality it needs (`needHaveAbnormalId`). Critical chance (155, 179) and critical power (167) follow the values the client's texts give. Unit tests cover the texts, sizes, directions and negated conditions; an encrypted scenario covers a player-only passivity, a large monster and a stance. Desktop damage numbers are unverified.

## Enchant and set passivities (2026-12-22)

- Catalog format 68 adds the fixed enchant effects (`EquipmentEnchantData`, categories of one passivity) and equipment sets (`EquipmentSetData`). A worn item grants its effects from their enchant level on, a set those of every piece count reached; all of them add up. Steps that draw from several passivities are left out, because the drawn one belongs to the item instance. Unit tests cover thresholds, piece counts, equal passivities and the fixed/random split; an encrypted scenario enchants, equips and unequips and checks `S_PLAYER_STAT_UPDATE`. Unverified on desktop, including how the client's tooltips mark active effects. Many PvP and proc types among these passivities have no effect yet.

## The weak side of a monster (2026-12-23)

- Find Weakness of the Archer (320300) puts a debuff on a monster that gives the Archer a buff of eight seconds (effect 352). With that buff (effect 357) one side of the monster is weak: an arc whose middle lies up to 45 degrees to either side of where the Archer stood, everywhere with the same chance (Confirmed). It stays where it is when the monster turns, and a new one takes the place of the one before.
- **Confirmed:** Radiant Arrow, Penetrating Arrow, Thunderbolt and 370120 (category 335) that strike out of the arc count as strikes from behind, with everything that asks for one, and the passive skill 16039 adds 15% (condition 40). What counts is where the Archer stands when the arrow lands. The first such strike ends the buff.
- Confirmed by GF's data: the skills, abnormalities, effects and their values, and the width of 30 degrees, the only one the client has a picture for (`DirectionalWeakPointEffectData@range`, catalog format 143).
- Buff and arc end within a quarter of a second when the monster loses the debuff, dies or goes, and are not kept over a logout. A strike that does nothing leaves them. Whoever stands right above or inside the monster is on no side of it. The server shows the arc again when the monster comes back into view or after a teleport within the zone (Inferred: the client forgets it with the monster).
- Effect 352 also gives the Reaper 10151212 for her 10151211 on a monster, but so far that is only an icon: its own effect (174) counts her hits on the chained target for a last strike, which is not built.
- Left out: duels, and Weakness Exploited (601612, 601613), whose passive skills 16090 to 16093 nobody can learn yet.
- Unit tests cover the place and the width of the arc and what counts as from behind for both sides. Encrypted scenarios strike beside it, out of it, at an immune monster and once more afterwards, walk while a bolt flies, open a second one, let the debuff run out, teleport and log in again. With the real catalog, Find Weakness gives its buff at once and the later debuff of the same skill does not replace it. Unverified on desktop: whether the picture lies where the server means it.

## Class mechanics (2026-12-22)

- Abnormalities at the start of a skill and effect 261: encrypted scenarios play a chain that goes on and one that does not, with the cooldown of its button, an abnormality after its delay, and a cooldown that another one resets. The chains of all eight skills whose cooldown waits, and those of the Reaper, the Brawler and Boomerang Shuriken, were played with the real catalog. The effects of the other start abnormalities were not checked one by one. Unverified on desktop.
- Stances and auras go off with the button that switches them on. The client asks for the second skill only after `S_SWITCH_INFO`, which the server never sent before. It goes out when the abnormality of the first skill begins, is renewed or ends for any reason, and when the second skill is used with nothing on. Confirmed: whoever has the first skill may start the second one at any time, and the first skill again renews the stance or is refused for its cooldown. Inferred: which skills are such a pair, namely those that name each other as next skill where only the first gives an abnormality; GF marks them with the skill type `switch` (`stone` for one of the Sorcerer), and the rule finds exactly these among the learned skills. An emulator choice: every pair is told again when the character enters a map, because it is unknown whether the client keeps them. A stance or an aura without a time limit still ends with a logout.
- Encrypted scenarios switch the stances of a Warrior and the aura of a Mystic on and off, swap stances, change the zone, die and log in again. Unverified on desktop: whether the button changes as it should.
- Cooldowns over a logout: an encrypted scenario leaves in the middle of a chain and logs in again. Unverified on desktop: whether the icons show the time that is left.
- Target count: unit tests cover the shares, exceptions and effect 253. Encrypted scenarios strike one and three monsters with a slash, a shot and a passive skill, and let a monster strike one and two players. With the real catalog all 402 active skills of all classes were cast at one monster before and after: every hit has the same strength. Unverified on desktop.
- Power by HP: a unit test covers the edges of the steps. Encrypted scenarios strike a target from full HP down, and as a Slayer with 100% and 35% HP. All 202 skills of `skills/power_by_hp.tsv` were found in the real catalog. A scenario covers a duel opponent. Unverified on desktop.
- Elements of the Sorcerer: unit tests cover all pairs, the third element and Mana Boost II. An encrypted scenario starts without the learned skills, and covers a miss, refused Fusions, Prime Flame, Iceberg, Elemental Fusion and Implosion with hand-calculated shares, the gauge, and a new login with an open Fusion. With the real catalog, all 33 skills of `skills/elements.tsv` exist, three Fusion skills hit with their full power and Prime Flame with two halves, and Implosion strikes four times after Elemental Fusion a target that stands still. Monsters that walk can escape its last and strongest strike, because its pull is missing. Another scenario casts Zenobia's Vortex by both of its names. Unverified on desktop.
- Catalog format 116 keeps the places of areas that deal with runemarks, and the projectiles of the `delayed` targetings behind them. Unit tests cover the counter, its end and the choice of an area. Encrypted scenarios build marks, spend them in Shining Crescent and Runeburst, and compare the damage with hand-calculated shares; strike four monsters at once and kill one; get the MP back for four marks; reset Leaping Slash with Backstab; and fight a duel with a block, up to its end. Another casts Backstab at an enemy without marks while a second one carries them. The places of `skills/runemarks.tsv` for enemies were found in the real catalog. Unverified on desktop.

## Party auras and switches (2026-12-22)

- Catalog format 108 also holds effect 226. Encrypted scenarios with two clients cover an aura alone and in a party, its range, a holder who leaves the game, leaving the party, a stronger and a weaker aura of the same kind in both directions, and the skill that switches it off. White-box tests cover a dead holder, two holders, a lost message and a teleport. All 84 targetings of `skills/cleanses.tsv` were found in the real catalog. Unverified on desktop.

## Resurrection, cleanses, Divine Charge (2026-12-22)

- Catalog format 108 holds the areas for the dead of player skills and of six common skills of scrolls, the stages of Divine Charge and effect 229. Shares and cleanses come from two tables, because GF does not ship them.
- Encrypted scenarios with two and three clients cover accepting, refusing, the safe place meanwhile, two offers, a caster who leaves, reach, instances, scrolls, Vow of Rebirth, Purifying Circle and a charge that runs out of MP. White-box tests cover the 30 minutes under an open offer and a knockdown that Arise ends. Unit tests cover the extraction and the glyph. Unverified on desktop.

## MP costs of targetings, hatred for help, blocked recovery (2026-12-22)

- Catalog format 105 also holds the MP costs of the targetings of player skills and effect 202 of abnormalities. Unit tests cover the extraction. White-box tests cover the hatred at full HP and its range, and gains and losses under a blocked recovery. An encrypted scenario pays for a heal when it works and ends one that cannot be paid. Unverified on desktop, above all how long the MP of each class lasts in a fight.

## Buffs and projectiles of healers (2026-12-22)

- Catalog format 105 adds to the areas of player skills their targeting ID and the areas whose struck enemies they follow. Buffs for allies and the party, heals after a hit, and projectiles that heal work.
- Unit tests cover the way of a boomerang, areas along a path, healing over time by its healer with its limit, and the extraction of a follow-up. White-box tests cover a heal that needs an enemy. Encrypted scenarios with two clients cover a party buff, Healing Immersion, Restorative Burst, Holy Burst and Boomerang Pulse. Unverified on desktop.

## Healing by player skills (2026-12-22)

- Catalog format 96 holds the areas of player skills for the caster, allies and the party (`Friendly`), with HP, MP and abnormalities. Normal and lock-on skills restore HP and MP; the class factors come from the client; GF does not ship the rest of the formula or the order of targets.
- Unit tests check the formula by hand, critical heals and other classes. White-box tests cover range, the dead, another zone, a duel opponent, the order by HP, the hatred of monsters and heals that add up. Encrypted scenarios with two clients cover a Priest who heals a stranger, full HP, a party heal with and without a party, a Mystic with and without a lock-on, MP, and skills that are not learned, not held or without their lock-on skill. An ignored test lets every class start all its skills with a real catalog. Unverified on desktop.

## Buffs, shields and marks of monsters (2026-12-22)
- Catalog format 115 holds what NPC skills give to their caster, its allies and its party (`Gifts`), and the dungeon events they start (`combat/npc/skill_events.tsv`). Conditions, landing, shields, periodic effects and follow-ups are those of every other abnormality. The abnormalities of the AI conditions therefore exist now: Kalligar's 1305 and the 1322 of RK-9 come only after an unbroken shield.
- Every abnormality keeps its authored duration; 595 had none, most stuns among them. Knockdowns, staggers, lost HP and hits that cost HP (Sleep) end abnormalities of players too.
- The AI tries works and triggers in the order of the current pattern. Event territories that several difficulties share spawn only the NPCs of the dungeon's own hunting zones (`hunting_zones.json`, from `ContinentData`).
- Skills of monsters take abnormalities off monsters and players (`combat/npc/skill_removals.tsv`), before they give any. Open: three skills of 950 that spare an abnormality while it has stacks, and two that take all debuffs off.
- Projectiles of monsters give to their own side where they are (208 skills, catalog format 119), and a targeting with an ID reaches each creature once per cast.
- Unit tests cover extraction, receivers by side, range, party and targeting, conditions, a shield that breaks and one that expires, a buff that raises damage, the end of a skill, the way home, dungeon events, the damage limit of players and the relay that ends the immunity of Fulminar. Encrypted scenarios cover a monster that shields itself twice, a knockdown that ends buffs of a player, hits that end Sleep of a player and a duelist, and a player who comes later and sees what a monster carries. Unverified on desktop.

## Chains, cooldowns and new targets of monsters (2026-12-23)
- 3047:1000 and 3055:1000 borrow the AI of 427:2005 (`npc/ai_relatives.tsv`), an emulator choice. Two unit tests cover what a relative keeps and that an AI of its own goes first; both were simulated against the rotation. Unverified on desktop.
- The cooldowns and the last works of a monster's AI last until it leaves the fight. Works name every work that may follow, with its chance (`npc/combat_ai/attack_nexts.tsv`), and a trigger whose work comes after the chain. All tables were made anew: an NPC has the AI its placements name, or else that of its template.
- A new target needs a lead of 50 hate and cuts attack and chain, unless the AI or the work forbids it (`S_ACTION_END` type 15, Inferred). Taunts cut too; walks to a fixed place go on.
- 616 AIs start a work at once for a new target (`newTarget`), and works with a time take the place of whatever the monster does (`cuts`). Unit tests cover both, and the simulation shows the five-minute rage of 1022:101, 102 and 106.
- An enraged monster chooses from its own works and triggers (`rage_works.tsv`, `rage_triggers.tsv`, catalog format 144). Entering or leaving rage cuts nothing and leaves the cooldowns; the skill that begins it comes before the rest of a chain, and a taunt renews only its time. Unit tests cover each; simulated calm and raging apart, also with a player who stops hitting. Unverified on desktop.
- When no work of a pattern can run, its last one plays (`last`, catalog format 145; Inferred), apart from steps. If none of the works with a chance is usable, the monster takes its attacks in turn (66 kinds, an emulator choice). Unit tests cover chance, conditions, cooldown, reach and rage; simulated with all placed monsters. Unverified on desktop.
- Monsters without an AI play skill 2xxx only enraged and the 1xxx it belongs to only calm. Inferred from the AI tables: of the 2xxx beside a 1xxx they play 32,115 in rage only, 218 in both moods and none in calm only. The mark of the client (`BalanceRef@isAngerSkill`) is the weaker sign: about 40% of the pairs have none, Hellen's and Kethro's among them, and the tables play 219 of the 227 marked `false` in rage only as well. The length of a skill says nothing, as most enraged versions are shorter. A unit test covers the choice; simulated. Unverified on desktop.
- 194 monsters that had rotated through their attacks have the AI their own data names, among them eight bosses of the main story. No other AI changed. Simulated one by one, before and after, and the bosses fought by a headless player of every class; an ignored test over a local GF catalog names the six story and last bosses without patterns. 200 others with an AI are left out (they would stop fighting, or are objects and helpers), an emulator choice. Unverified on desktop.
- 807 monster skills call members of their caster's party (`combat/npc/skill_calls.tsv`). Unit tests cover the moment, the place, the hatred and a skill that is cut; 451 callers fought for 150 seconds each. Unverified on desktop.
- 26 monsters bring the NPCs of 83 event territories with works of their AI (`npc/combat_ai/spawn_territories.tsv`). A unit test covers who comes and the three ways to leave; 26 long fights brought somebody for 20 of them. Unverified on desktop.
- A party of monsters holds 64, companions included, and companions leave with their fight, that of their summoner or its death, as their data says. Unit tests cover the limit, shared places, each switch and the hatred they take over; 365 callers fought for 150 seconds each. Unverified on desktop.
- Companions that leave clear their territory, their party comes back without waiting for them, and their leash is their own; nobody comes for a fight that is over (the last three are emulator choices). Unit tests cover each, and an encrypted scenario covers a skill that calls a monster which then strikes the player. Simulated in all dungeons with a player who dies once per caller and last boss. Unverified on desktop.
- 27 monster skills fill event territories of their dungeon (same table). A unit test covers who comes, whom it hates and how it leaves; the long fights of the 15 casters that stand somewhere show who comes. Unverified on desktop.
- Called monsters pay in full: Confirmed for experience and items, Inferred for this client. Quest credit and achievements are not checked. There is no limit for it.
- Who leaves a fight alive has all its HP back, except 2,491 monsters whose AI keeps their wounds (`combat/npc/keeps_wounds.tsv`), and cannot be hit on its way home. HP events that may repeat are armed again. Inferred. Unit tests cover both kinds, the way home and the events; an encrypted scenario sees a wolf heal after it has won. Unverified on desktop.
- Reach counts times the size of the monster and has a near end (catalog format 136, `combat/npc/nearest_reach.tsv`); aimed skills put their areas where the target stood, and leaps end where the bodies touch. Inferred. Unit tests cover all three; 4,226 monsters were simulated before and after against players who stand still, stand at their feet and run. Unverified on desktop.
- A monster at a loss comes nearer, and a helper that leaves without dying frees those its death would free. Both are emulator choices.
- Unit tests cover the roll, failed conditions, cooldowns, 30 links, linked triggers, the target of a chain, reactions, a new target, taunts, walks, the reach of a pattern, a monster at a loss, helpers that leave and the gifts of projectiles; an encrypted scenario covers the cut for both players. Simulations of 1,642 placed monsters found none that stops because of it. Unverified on desktop. Open points: ROADMAP.

## Borrowed skills of monsters (2026-12-23)

- 918 templates of monsters, 2,988 of the placed ones, use the skills of another template of their zone (`combat/npc/borrowed_skills.tsv`, `QuestNpc::skill_lender`). GF ships those skills, mostly under a template that nobody places, but not the link. **Inferred**, by three groups: 2,754 placed ones have no skills in GF and the same body as the lender; 108 have no skills and the same model in another variant; 126 have the same skill IDs as the lender, all with power 0. Left out: 201 that have skills of their own with power, 33 villagers, nine templates of another model than the lender, and 31 whose level is more than three away from that of the lender, since the power of a skill fits the level (three are placed: 4:5007, 5008 and 5009).
- **Confirmed:** packets about an action name the lender's template, since the client looks the skill up there. Attack, defence, HP and resistances stay those of the monster.
- 822 of them also got the AI that goes with the skills, with their own conditions for a flight; the others had one or have none that attacks.
- Simulated: every placed fighter against a Warrior for ten minutes, beside it and 300 units away. Those that never hurt him fell from 4,147 to 1,281 of 39,620, in Exodor (2000, 2001) from 1,047 to 3. With the new reach and the shots below 826 are left: crates, dummies and eggs without skills, monsters whose skills have no power or that only flee, and a few that strike beside their target.
- Danger: a Warrior in the armour of quests who stands still beside the ordinary ones of levels 16 to 52 is dead after 108 seconds on average, 99 beside their lenders and 111 beside the others. At Exodor it is 25 seconds in the Frost Flower armour, which quest 50549 gives at level 65. In the armour of the main story (quest 18203) it is three seconds, as beside every monster of level 70.
- A unit test checks the table, and an ignored one holds it against a local GF catalog: skills, levels and models of both. An encrypted scenario covers the template in the packets of a cast, a projectile, its hit, the end, and a kill during a cast. Unverified on desktop.

## Shots of monsters (2026-12-23)

- **Confirmed:** a monster begins an attack only when nothing stands between it and its target, and goes on to it until then. Here that holds for monsters that have shots; whether walls shelter from the others is as before. Once begun, a wall no longer stops a monster's arrow, only that of a player's summon. An archer that finds no way gives up like any other monster.
- The shot of the Thrall of Life and its like (27 skills) heals the owner of the summon, wherever that one is in sight.
- Catalog format 142 holds the 8,487 monster skills of type `instance`, 3,444 of them with power. Archers, priests and mages of 966 templates shoot with them, and others borrow them; 284 templates of the placed ones can shoot. Until then a monster that chose one let the moment pass.
- **Confirmed:** a shot is no area. It strikes the target of the cast at the time of its targeting, wherever that one is by then, and nobody else; the flight of the arrow is in that time. A block, an evasion and an immunity help as against any attack. Only the first area of the first targeting counts. `S_INSTANCE_ARROW` tells the client when the arrow leaves (`Bullet@detachTime`), and to whom.
- Left out: members of the target's party within six units of the line take a shot as well. What shots do that name projectiles too (70 skills, mostly without power) is not known; they launch none.
- The AI of 760 NPCs asks for shots; their rows in `npc/combat_ai` were made anew, and 180 got an AI.
- Simulated like the borrowed skills, with the new reach of monsters: placed fighters that never hurt anybody fell from 1,077 to 826. A quarter to a third of the damage of those that shoot comes from shots; ordinary ones of levels 31 to 64 kill a Warrior who stands still in 71, 75, 58 and 33 seconds (by level group, median) instead of 79, 85, 60 and 41.
- Unit tests cover walls, storeys and distance, the extraction, an arrow that leaves before it strikes and only to somebody who is there, a summon that heals its owner, and an archer that goes around a wall or gives up. An encrypted scenario covers two players of whom one is aimed at and runs. Unverified on desktop, above all the flight of the arrow.

## Projectiles of monsters and repeated strikes (2026-12-22)

- Catalog format 112 holds the projectiles of monster skills (`Launches` on skills, `Projectiles` per template). They fly straight, follow their target, or lie on the ground, and strike on their own clock. `combat/npc/projectiles.tsv` has what GF does not ship about them; those it calls `unknown` are not launched.
- Areas with `Targeting@interval` strike again until `until`. Areas with a shared `Targeting@id` strike a target once per cast.
- A block against a projectile faces the place it was thrown from; a hit from behind counts from where it is. What lies on the ground is shown again to a player who comes back.
- Unit tests cover a straight and a homing projectile, a miss, a wall, a dead caster, a cloud with two targetings, projectiles for everyone (not for riders, the dead and other spaces), repeats and shared IDs, beats of a fast projectile, blocks, clouds shown again, and the extraction. Encrypted scenarios cover a hit, a player who leaves the line of a straight and of a homing projectile, a cloud, the same cloud for a player who died and came back, and an area that repeats with and without a shared ID. Unverified on desktop.

## Fixed changes of HP by monster skills (2026-12-22)

- Catalog format 103 holds `Effect/HpDiff` of monster skills as points or a share of the maximum HP (`HpChange` on areas, `OwnSide` for those of the caster and its allies). GF does not ship the method; values up to 5 are shares, with the exceptions in `combat/npc/hp_changes.tsv`.
- Areas strike only targets that meet their condition (`combat/npc/target_conditions.tsv`, 13,899 areas): a named NPC, an abnormality or its absence, a stagger. Losses that kill at once and whose condition is unknown are left out. `Skill@breakInvincible` overrides immunities. A monster that ends itself advances its dungeon. Unit tests cover these with the conditions of Antaroth and Nightmare Verno, the chain of Nightmare RK-9, and an elimination event. A simulation of all 2,766 placed monsters found one that kills a player with 300,000 HP by a fixed loss, in rings one can leave. Unverified on desktop.
- Unit tests cover extraction, points, shares and split losses, the order after the attack, shields, invincibility, defence, a kill, healing, and monsters that heal their side or end themselves. Encrypted scenarios cover a share that goes through a block and kills, and a Shield Wall that stops points. The shown value and the wipe skills are unverified on desktop.

## Room-wide areas and beams of monsters (2026-12-22)

- Linked AI works check their conditions where a link asks for it (904 links), and AI conditions compare kinds of abnormalities. Shandra Manaya (427:2005, 1023:885200) therefore strikes the whole room only after a failed mechanic; her debuff 1308 is in no AI data and is never cast, and neither are the room-wide ones of 3047:1000 and 3055:1000. Monsters without AI data no longer rotate into attacks nobody can avoid. Unit tests cover a passed and a failed mechanic, kinds against IDs, the rotation, the ground of an area, and players out of view. Unverified on desktop.
- Catalog format 101 keeps areas of any size a position can have: 783 areas of monsters that strike enemies (53 of all 805 dropped ones are circles, 752 strips) and their full offsets. 15 monster debuffs still match no strike; their areas have radius or angle 0. `combat/npc/wide_areas.tsv` says which of them need sight and which follow the ground: 576 areas from the curated rows, 11 from the same skill of an older monster and 193 beams by the rule all 549 known beams share. Three circles are unknown and go through walls.
- Unit tests cover extraction with malformed sizes, a beam from a far ring, height over the ground, the limit of sight, and 206 players of whom only the living in the same space are struck. An encrypted scenario puts a debuff on a player 4,000 units away and on nobody in another zone or instance. Unverified on desktop.

## Gear values (2026-12-22)

- Catalog format 73 holds the enchant rates per stat and step (`BasicStat`), the physical and magical values of equipment and the values of the 234 items that link a `RandomEquipmentTemplate` group. Unit tests use GF items from level 22 to the last tier at several enchant levels; encrypted scenarios cover the stat window before and after an enchant, the damage of a hit, the accessory slots and the correction of swapped belts and brooches, also with a preset whose brooch was sold. The GF client's own tooltip formula agrees with the rules. Desktop stat window, tooltips and slots are unverified. Masterwork bonuses are missing.

## Physical and magical stats of monsters (2026-12-22)

- `combat/npc/type_stats.tsv` holds the physical and magical attack and defence of 521 templates; catalog format 81 adds the type factors and damage type of NPC skills. Both enter the damage formula in both directions and between NPCs, with the changes abnormalities make. Unit tests cover the numbers, the table, the extraction and a debuffed monster; an encrypted scenario takes a magical hit with and without magical defence. 3,471 GF-only templates have no source and count as having none. Unverified on desktop.

## Levels and class ratios in damage (2026-12-22)

- The level gap, the class ratios against solo, light party and elite monsters, and the balance of low-level classes end the damage formula. Catalog format 83 adds the `elite` flag of NPC templates. Unit tests cover the tables, both directions, the 80% limit, NPCs among themselves and players among themselves; an encrypted scenario fights an elite monster three levels above both ways. 515 elite templates only GF has may belong to a smaller group. Unverified on desktop.

## Item levels of the last sets (2026-12-23)

- **What was wrong:** Kaia's Soul, Mahtnan and Frost Flower had no item level, 337 items, and counted by the level of the item, 65. The full Frost Flower set that every class gets from a quest at level 65 (50549) came to 76, so nearly every dungeon and Vanguard request of level 65 and above stayed closed.
- **Now, with the jewellery, belt, brooch and underwear of that quest:** the full set has 512 at +0, 517 at +3, 522 at +6, 527 at +9 and 532 at +12. **Inferred**, as GF does not ship the levels: the first dungeon for it asks for 512, and the texts of the materials name the dungeons that give those for the next three steps, which ask for 516 and 517, 520 to 522, and 524 to 526. The other sets lie between: Kaia's Fury 461 to 496, Kaia's Soul 498 to 503 (its dungeons 498 and 501), Mahtnan rare 501, legendary 504, mythical 507 to 511 (504 and 510), Frost Flower mythical from 518. A set that beats another kind in both attack values begins above it at its best; rare Mahtnan and Kaia's Soul +9 each win in one, and overlap. Grades keep their order at each enchant.
- 219 items are twins of others with a level, same category, rank and stats, and have the same; among them are the jewellery, belt and brooch of the quest. The belts and brooches of Kaia's Fury and the Starshimmer jewellery are one step above the best before them (**Inferred**).
- **What opens** with the quest gear at +0, by an ignored test that plays the quest with a class of each kind of armour, opens the boxes, binds and wears what comes out (item level 512.1 for each):

  | Level | Dungeons whose entry rules it meets | Group matching | Vanguard requests at once |
  |---|---|---|---|
  | 65 | 0 to 1 of 1 | 0 to 1 (9809) | 1 to 5 |
  | 68 | 0 to 7 of 7 | 0 to 1 (9809) | 1 to 9 |
  | 70 | 0 to 21 of 21 | 0 to 1 (9809); 2 at +1, 3 at +3, 5 at +6, 6 at +9 | 1 to 9; 14 at +9 |

  Meeting the rules is not a way in: 3030, 3103, 3126, 3202 and 3203 have no boss in the world, and others no entrance that stands. Matching asks for a full party unless `TERA_SMALL_PARTIES=1`; the teleportals outside let anybody in who meets the rules. Those of 9809, 9794, 3027 and 3036 (191:1502, 172:1072, 38:1502, 191:1505) come with the villagers of the towns, those of 9920 and 9068 (63:1404, 183:9000) stand where the client's territories have them. The list of 183:9000 is **Inferred** from its number.

  Nothing that was open closes. The other dungeons of the matching window ask for 513 to 524, which needs enchants (below).
- **Seconds to kill** at level 70 with the quest gear, all classes but Lancer and Reaper, by the simple bot of `ROADMAP.md`: 4 to 11 for an ordinary monster of Exodor and 7 to 26 for an elite, against 5 to 16 and 13 to 32 with Kaia's Soul +9 in the same run. At +12 it would be 2 to 7 and 5 to 24.
- **Unverified on desktop.**

## Enchanting Frost Flower (2026-12-23)

- **Rows 1137 to 1140** (weapon, hands, body, feet) take the set from +0 to +12. **Confirmed**: twelve steps, and which materials each takes; the texts of the materials name their steps, and GF ships how many kinds there are (three, from +4 on four).

  | Steps | Always | Pollen | Fourth material | Dungeons by its text |
  |---|---|---|---|---|
  | 1 to 3 | Vitality Fragment, Precious Sky Lotus | Luminous | - | 9809, 9794 (fragments) |
  | 4 to 6 | the same | Luminous | Stamina Seal | 3105, 3027 |
  | 7 to 9 | the same | Luminous | Victory Glyph | 9068, 3036, 3109 |
  | 10 to 12 | the same | Magnificent | Prestige Emblem | 9920, 3209, 3047 |

- **An emulator choice**, as GF ships neither: chances and fees are those of Kaia's Fury, the set before with costs (certain to +3, then 80 to 45%), and a failure adds 1%. Amounts are ours: one fragment an attempt, and 1 to 8 of the others. No failure takes a level or damages the gear; the official notes took both away with Mahtnan, the set before (**Inferred** for Frost Flower).
- An ignored test (`story_walk/gear.rs`) enchants the quest set of three classes in the window to +12 with materials it is given: 63 to 69 attempts in one run.
- **What it takes on average for the four pieces**, with all adventure coins of an evening (1,440) in the best dungeon that is open, a report for each run and one of each material from it:

  | Steps | Attempts | Fourth material, pollen, fragments | Fees and lotus (gold) | Evenings |
  |---|---|---|---|---|
  | to +3 | 12 | -, 18, 12 | 1,900 + 12,000 | 2.5 |
  | to +6 | 15 | 56, 42, 15 | 3,600 + 18,700 | 10 |
  | to +9 | 16 | 54, 74, 16 | 6,000 + 36,800 | 13 |
  | to +12 | 22 | 63, 24, 22 | 13,800 + 57,700, and about 272,100 for design and kits | 29 |

- **+10 to +12 take mythical Frost Flower, which is crafted.** The last three steps take 24 Magnificent Pollen on average for the four pieces, and each comes from dismantling one mythical piece. Silmad in Highwatch (183:2007) sells two designs (9464, 9465) and the Luxury Craft Kits (90186); 7 Luminous Pollen and 20 kits, or a Brilliant Ice Crystal and 8 kits, make a Frozen Dream Song for 170 production points, and using the song exchanges it for a box of mythical gear: weapon, body, hands or feet, for the own class. With the first design, 24 pieces take about 170 Luminous Pollen, 4,100 production points and 272,100 gold.
  - **Confirmed** by the texts and recipes of the client and the official notes: that this gear is crafted and not dropped, both recipes, the shop of the designs, the prices and what the song is exchanged for. **An emulator choice:** one song for a box (column `price` of `services/token_shops.tsv`), as GF does not ship the price. **Unknown:** the chance of the exceptional song (9467), so none comes, though its exchange is in the table.
  - Combining with a right-click makes a crystal from 3 Magnificent Pollen, a Victory Glyph from 8 Stamina Seals and a Prestige Emblem from 6 glyphs, as their texts say. The second design saves 12 kits and 7 Luminous Pollen, but takes the Magnificent Pollen of three pieces to make one, so it brings nobody closer to +12.
  - An ignored test (`story_walk/crafting.rs`) buys both designs and the kits from Silmad, learns, crafts, exchanges, opens the boxes, dismantles the pieces, makes a crystal and a song from it, and enchants with the pollen from +9 to +10. Another follows the chain and combining for gold: even with the materials at no more than their sale price, nothing on the way sells for more than it costs. **Unverified on desktop.**
- **The lotus decides on every step.** The Development Merchant of Highwatch (183:2005) sells it at the price GF ships, 1,000 gold with the fee of merchants. Fragments, seals and glyphs come from bosses (below), and one each of pollen and of the fourth material with the Vanguard request of the dungeon.
- Rows 1125 to 1136 (Kaia's Soul, Mahtnan) and 1141 to 1144 (28 copies of Frost Flower with one material) stay without costs. The dungeons that gave the materials for Kaia's Soul and Mahtnan are closed in this version.

## Loot of the dungeons from level 65 on (2026-12-23)

- **What was wrong:** the bosses of the dungeons that ask for item level 512 and more dropped money, potions and old accessories, and nothing for the gear of today.
- **Now** (`services/dungeon_loot.tsv`, besides what they dropped before), for each kill and the whole party:

  | Dungeon | Party | Drops |
  |---|---|---|
  | 9809, 9794 | 3 | 3 Vitality Fragments, a Skill Advancement Scroll I, II and III, a Starshimmer chest by 10% |
  | 3027 | 5 | 4 Vitality Fragments, 5 Stamina Seals, 5 scrolls, a Starglimmer chest by 10% |
  | 9068, 3036 | 5 | 5 Victory Glyphs, a Starglimmer chest by 10% |
  | 9920 | 5 | 5 Prestige Emblems, a Starglimmer chest by 10% |
  | 3047, 3209 | 5 | the same, and a crate of legendary Frost Flower for the weapon, body, hands and feet by 6% each |
  | 3109 | 5 | 5 Victory Glyphs, a Starglimmer chest by 10%, and each of the four crates by 5% |

- **Confirmed:** which dungeon gives which item, by the texts of the items. They name four dungeons for Vitality Fragments (9794, 9809, 3105, 3027), so 9068, 3036 and 9920 drop none; fragments can be traded. The crates name no dungeon; the official notes give them to 3047, 3109 and 3209. **An emulator choice:** every amount and chance. The columns `drops`, `chance`, `min_amount` and `max_amount` hold them. Each drop lies on the ground by itself, so the looting rule of the party shares them.
- The emblems of 9920, 3047 and 3209 are for +10 to +12. A piece from a crate is the same gear as that of the quest and gives 2 Luminous Pollen when dismantled. Mythical gear does not drop: it is crafted.
- **Evenings for each player of a party of five**, with all adventure coins (1,440), a report for each run and an even share: about 10 to +6 and 23 to +9, of which 2.5 to +3 in 9809. After +6 pollen decides: each run gives one with its request, and unworn quest gear can be dismantled, 8 for the four pieces of a character. Pollen can be traded, so other characters shorten this.
- **Nobody repeats it without limit.** A run costs 200 to 265 adventure coins with its first fight, and a boss that counts for the clear does not return in the same run. A scenario takes a player alone through matched copies of 9809 (`TERA_SMALL_PARTIES`): each gives its loot once and costs coins, and without enough of them nobody is asked in. An ignored test does the same in the dungeon that everybody shares, in the quest gear: 1,400 coins give 7 kills and 21 fragments. Another works out what merchants pay at most for the new loot, opened, dismantled or traded in: at most 6 gold an evening, against 10,800 for the requests of 9809.
- The two chests give one of four accessories with equal chances, **an emulator choice**; their texts call it random. An ignored test makes sure that whatever these bosses drop can be opened by every class, worn, used, sold, dismantled or given away as a material.
- **Missing:** 3105, which has no way in. **Unverified on desktop.**

## The Ice Thrones (2026-12-23)

- **3109 (Ice Throne) and 3209 (Chaos) can be entered, cleared and left**, alone, with a party or through the matching window, from level 70 and item level 522 (+6 of the quest set) or 525 (+8) on. Kethro (1000) comes first, Hellen (2000) last and only after his death; both are the same in both dungeons but for their strength.
- **Confirmed** by the client's territories: where the teleportal outside (34:40200 in 7012), both bosses and the teleportals inside stand. **Inferred:** that 34:40200 leads to both, from the numbers of the destinations; the start beside the teleportal of the entrance; the exit, where the Vanguard request sends players; and where the two inner teleportals lead, from the names of their destinations.
- **An emulator choice**, as GF ships the events of these dungeons without their content: which teleportals stand where and when. One beside the entrance leads to Kethro while he lives. From his death on one in his room and one beside the entrance lead to Hellen. Every room has a way out at any time, and a second one beside Hellen comes with her death. The dead return to the entrance outside.
- **By walking alone nobody leaves Kethro's room** over the client's ground: the way from the entrance ends 210 units above it, so one drops down, and nothing leads back. Over ledges and with jumps the same calculation finds a way to the corridor and on to Hellen, past Kethro. Whether a player gets along there is **unknown**. In GF a door of ice with 25 billion HP keeps the party in his room; it is left out, as it would fight like a monster. So **his death brings Hellen** instead, into the territory the client has for her, and whoever gets past him finds nobody. That is an emulator choice: the map of the client shows her from the start. The teleportals lead past the corridor, so nobody has to see it.
- **Simpler than in GF:** both bosses take their attacks in turn, as GF ships no AI for them and no monster with one shares their attacks; enraged they use the enraged versions. Kethro then does about 1.3 times the damage, Hellen about the same. Their gauges are a tenth of their HP (**confirmed**) and a rage lasts 16.6 seconds by our rules, so with the calculated damage of a party of five at +9 Kethro rages for about 36% and Hellen for 20% of a fight in 3109, and for 25% and 13% in 3209. The ice mines and the cold of the corridor, the ice doors, the breaking floor, the passages below Hellen's hall and the opening scenes are missing. The solo dungeon 3056 has no known start.
- An ignored test plays both, room by room: refused one enchant too low, out of every room and in again, a lost fight against each boss, a relog and a death between them, a stay after the clear and a second run. It rides the teleportals and walks the rest: with `TERA_STORY_GEOMETRY` every stretch has to be open on foot. One character plays it alone and the bosses fall by one blow, so it says nothing about the difficulty. **Unverified on desktop.**

## The way into the Hall of the Argon Queen (2026-12-23)

- **3047 can be entered, cleared and left**, alone, with a party or through the matching window, from level 70 and item level 526 on (+9 of the quest set) for 265 adventure coins. Its last boss is its only one.
- **Confirmed** by the client's territories: the places of the teleportal in Val Kaeli (50:1501), of the one at the entrance (3047:1501) and of the one beside the boss (3047:1502). **Inferred:** that 50:1501 leads here, from its place and the numbers of the destinations; the start, 8 m inside the entrance; the exit, where the Vanguard request sends players.
- **An emulator choice:** the teleportal beside the boss comes with her death; two NPCs that block the way (3047:1301 and 1302) are left out, as GF does not ship what takes them away. The solo dungeon 3055, which the same teleportal offers in GF, has no known start.
- **What was wrong (review):** nobody could lose there. 3047 had no revive point, so whoever returned got up beside the boss, "Unstuck" failed and Safe Haven scrolls led nowhere. She also came back 17 seconds after her death and began another paid fight, and because she lived the cleared dungeon never closed while somebody stood in it.
- **Now** the dead return to the exit in Val Kaeli, as in comparable dungeons to their entrance (an emulator choice; the name of the region is the client's). **What clears a dungeon does not come back in the same run**, neither by itself nor by an event; that holds for every dungeon that starts over and for private copies.
- An ignored test goes in by the teleportal, is refused at +8, loses a fight and finds the boss whole again, pays once for the clear, comes back to an empty hall, is led out when it stays, and pays for a second run. With `TERA_STORY_GEOMETRY` every stretch inside has to be open on foot over the client's ground and walls. **Unverified on desktop.**

## Enchanting and repair (2026-12-22)

- Contract 88 registers, unregisters, starts and attempts an enchant; contract 95 repairs damaged gear. Catalog format 78 links items to their enchant row, its highest level and their repair row; chances and costs come from `progression/enchanting.tsv` (1,638 steps) and `progression/repair.tsv` (316). Of 9,724 items with an enchant row, 9,026 can reach their maximum, 366 stop at +10 and 332 cannot be enchanted. Unit tests cover the draws, their distribution and the transaction; encrypted scenarios cover every refusal, opening while running or dead, cancelling, success, lost levels, damage, repair and a disconnect. Packet layouts are read from the client; the windows are unverified on desktop. Additives, item experience and enchant scrolls are missing.

## Who may wear what (2026-12-22)

- Catalog format 88 holds race, class, gender and level of 72,901 wearable items. Dragging, using and swapping check them and the item's own slot, which the equipment part decides (85 items whose category says otherwise are listed); 64 unique rings and earrings are worn once. The bank cannot reach the paperdoll. Nothing applies saved presets yet; `apply_preset` takes a check that its future caller must fill. Encrypted scenarios cover each refusal, both ring slots, unique rings, a full bag, a dead and a gathering player and taking off onto a used bag slot. The messages exist in the client. Unverified on desktop.

## Reroll tokens (2026-12-23)

- Each of the 137 tokens with a known rule was used once on every item of the real catalog it names (4,503 uses): each result has as many options as its kind, none empty and none twice, and kept and locked ones stay. 616 pairs are refused because the gear has no options. Unit tests cover the chances at their limits, each kind of token, locks and every refusal; an encrypted scenario writes the requests byte for byte as the client does, sends a second use right behind the first (refused, as the item is another by then), forges item, token, contract and locks, runs out of lock items, closes the window and wears the item meanwhile. Unverified on desktop.

## Choosing options and unidentified gear (2026-12-23)

- Catalog format 109 holds the grades of 12,578 unidentified items, 2,520 of them identified when dropped, the pools nobody can choose from (234), the materials and the reroll tokens. Of the real catalog 12,292 items start unidentified, and none of them has fewer passivities to choose from than lines; a first choice was made once for each of them. Unit tests cover the numbering of the lines, costs, forged lines, sets and indexes; store tests cover that costs and change are one step and that a moved item is refused. Encrypted scenarios buy an unidentified sword, are refused wearing and enchanting it, write the choice byte for byte as the client does, send a second choice right behind the first (refused, as the window is closed), and pay for later changes; also a foreign item, a missing material, a fight, a second window, death, and an item put on, offered in a trade or attached to a mail. Stored gear is identified at the start when its kind is not unidentified any more, and by the GM command; drops are made as drops; evolution refuses unidentified gear. Unverified on desktop.

## Options of gear (2026-12-22)

- Catalog format 106 holds 854 passivity pools with their repeats, the pools of 8,942 items and those of the enchant effects, compared with the client's data without a difference. All 13,573 items were drawn once from the real catalog: no line stays empty, and 210,000 draws of a pool of 210 give 56 values between about 1,000 and 6,000 times, as authored. Unit tests cover weights, repeats, both sets, enchant levels and evolved items; store tests cover every way to receive an item, and that trade, mail, bank and wearing keep the lines. An evolved item has the fixed effects of its new form. An encrypted scenario buys two swords, reads the sets in the item list at the offsets the client reads, and checks stats, tooltip, paperdoll and three logins; a trade scenario shows the lines of an offered sword only while it is offered. Unverified on desktop.

## Binding (2026-12-22)

- Contract 32 wears and binds gear with `boundType` `Equip`; catalog format 98 lists it (65,000 items). When the client asks was read from the client's code; a scenario sends the request byte for byte as the client writes it and checks the answer at the offsets the client reads. Encrypted scenarios cover every refusal, both ring slots, a full bag, gear worn unbound before, cancelling, two answers at once, an item moved or thrown away meanwhile, death, leaving, new logins, and selling bound gear. A store test covers binding on pickup for each way to receive an item. Trade and mail refuse bound items. Unverified on desktop.

## Crystals (2026-12-22)

- Catalog format 97 holds 1,074 crystals, the sockets of 11,759 items and the kind of every passivity; compared field by field with the client's data, without a difference. Unit tests cover the sockets, the way back into the bag, a full bag, the kind rule, the draw at 36% with fixed numbers, crystalbind and a disconnect in the moment of death. Encrypted scenarios cover attaching, stats, all four item packets, every refusal, forged slots and items, requests sent at once, contract 32, battle, death by command, by a fall and by a monster, and new logins. The rules come. Nothing is verified on desktop. Which worlds spare crystals is unknown, and 9 passivity types on crystals do nothing yet (see the roadmap).

## State of single items (2026-12-22)

- The database keeps crystals, options and flags per item instance. Unit tests cover every path that moves, merges, splits, sells, uses up, evolves or deletes an item; an encrypted scenario covers the merchant, mail and evolution refusals and a trip over the paperdoll, the bank and a new login. Crystals, options, flags and etchings fill it.

## Adventure coins (2026-12-23)

- Catalog format 118 carries `ActPoint` (1,400 coins at most and 3 at a time, the same for every level) and the price of 65 dungeons (`DungeonConstraint@requiredActPoint`, 10 to 400: 40 for those of Vanguard requests up to level 64, 70 to 100 for the solo ones of level 65, 180 to 350 for the others). Free runs are abnormality effect 367.
- Works: growth in the world, in the lobby, logged out and while the server is off; the price together with the entry of the day; runs that go on after a relog, a death, a look into another dungeon or a short way outside, by copy of the dungeon; items with coins; a level that fills them; the lobby, the stat update and the client's window for too few.
- Coins and the entries of a day go by the clock of the store, which also ends items. It believes a pause of up to three days at once and a longer one when a start six hours later confirms it. A clock that ran ahead gives a full purse at most. `/@trust_clock` takes nothing, and brings growth and entries that lie ahead back to the right time. The minutes a player may stay outside a run go by the running time of the server.
- What ends a run: its clear, once the player has left; five minutes outside; three hours after the payment, also for whoever logs out inside. The monster that clears the dungeon and whatever a request that is handed out asks for count once in a run (`RuntimeCatalog::requested_kills`). These kills are stored, so neither a relog nor a way outside makes them count again. The next one pays for another run; who cannot pay leaves, and nothing else that dies in the same moment counts. The drops stay with the party, where the monster died.
- Who pays when: a run is due with a player's combat stance, so an attack at empty air pays as well; buffs and dodges do not, nor does a stance brought along from outside. A monster that hurts one member puts the living members of its party on the same continent into the stance, and they pay too. Who joins late or watches pays with its own first attack or the first kill it shares. Who dies without a fight, by a fall for example, has paid nothing. Each member enters on its own: one with too few coins stays outside alone and gets the window for too few, and the others may play; the party is not told.
- Confirmed by the client data and texts: maximum, amounts, prices, effect 367 and the packets. The client's message says that coins, waiting times and entry limits apply once a dungeon is "engaged". Inferred, because GF does not ship it: that this is the first fight and which 14 dungeons are paid on entry, the three minutes, growth while logged out, that a new level fills the coins, that gifts may go above the maximum, and that coins belong to the character. Of the 14 only six have a price in GF (3016, 3030, 9031, 9032, 9126, 9830). Unknown: when 12 newer dungeons with a price take it (3040, 3042, 3043, 3046, 3047, 3050, 3105, 3106, 3108, 3109, 3206, 3209); they do with the first fight. Emulator choices: five minutes outside, three hours for a run at most, another run for another kill of a monster that counts once, payment by members who only share a kill.
- Open: accounts with a benefit (2,400 at most, 5 at a time), and refunds, of which nothing is known.
- Unit tests cover growth, the maximum, gifts, a night and a confirmed week without the server, a clock that ran a year ahead and is corrected, one that is behind, levels, items, two payments at once, relogs, the end of a run outside, by its age and by copy, kills that count once, a maximum that grows with a level, too few coins and entries. Encrypted scenarios cover a run with its clear and the next ones, a request for a monster that clears nothing, a relog after the clear, two kills at once of which the first cannot be paid, with a party, a stance brought along, a relog and a way outside, too few coins at an NPC and by another way, an item, the lobby and a new level. Nothing is verified on desktop.

## Fishing (2026-12-23)

- Works: rods, bait as a switch, 25 waters in six fisheries, Highwatch and Exodor, casting, bites, the minigame, catches without it, experience, Angler Tokens, and the merchants that take them. The mission "Let's Go Fishing" (61901) and the Vanguard request 98351 run; the later [Fishing] quests want dishes, which players cook. Fish go bad after two days and 23 kinds can be dismantled into fish filets for cooking and bait.
- Unit tests cover the tables, the grades of a rod, lucky draws, bait and rods that raise a chance, big fish only for those who play, the fish of a quest's own bait, and the bag. Encrypted scenarios cover a quest for two fish, a catch without the player that another one watches, bait that is used up, a won, a lost and a too fast minigame, better bait turned on after the bite and before it, everything a player may lack, a full bag with room in the mailbox and without, and each end: the player, a step, a hit, death, travel, a contract, a duel, and a rod that is gone. Unverified on desktop.
- **What an hour brings**, computed from the tables with GF's prices, bait taken off, in Vexatus Swamp. Hunting brings about 10 gold an hour at level 20 and 17 at 40, so fishing pays better there. "Plays" is somebody who wins every minigame in ten seconds. A bot that wins each as fast as the client allows and never pauses makes about 110 catches an hour with the old rod, 31% more than the table. The first rod costs 10 gold once, the rods I cost 10 tokens. Rod VIII costs 94,200 tokens and materials that only crafting makes, so nobody has it yet.

  | Rod and bait | Waits: catches, gold, tokens | Plays: catches, gold, tokens |
  | --- | --- | --- |
  | Old Fishing Rod, Bait I | 17, 28, 17 | 84, 176, 107 |
  | Xermetal Rod I, Bait I | 17, 62, 18 | 85, 350, 113 |
  | Fairywing Rod I, Bait I | 17, 63, 18 | 84, 340, 111 |
  | Xermetal Rod VIII, Bait V | 17, 383, 230 | 91, 2,058, 1,236 |
  | Old Fishing Rod in Exodor | 17, 93, none | 84, 521, none |

- **Experience levels fast**: a player with the old rod and Bait I who wins 84 games an hour gains a level in half an hour at level 20, in 0.8 hours at 40, in 1.9 hours at 60 and in 37 hours at 65. Such a bot needs a quarter less, waiting five times as long. A catch at level 20 is worth six monsters of that level, without any danger. The values are Inferred for this version; `fishing_experience_rate` in `combat/constants.tsv` lowers them all (1 now).
- The shortest win is Confirmed by the client: the fish has to stay in the box for 2.5 seconds at level 0 up to 6 seconds at level 11 (`fishing/minigame.tsv`), and the server refuses earlier ones.

## Vanguard requests (2026-12-23)

- Catalog format 117 carries `EventMatching`: 171 requests with their quests, levels, item level, places and pay, the limits of a day and the weekly bonus. **87 are handed out, and all of them can be finished**: 48 field hunts (27 with full, 21 with reduced pay), ten fish (98351: once a day from level 65, for 500 gold, 20 Angler Tokens, five Red Angleworms and a box of materials), 36 in dungeons, 15 of them only through the matching window (800003, 1101, 2101, 2127, 2147, 2157, 2171, 2180 and their reduced ones), and Celestial Arena (98301, 98302).
- Held back, by the data: 33 whose monsters stand in dungeons no journey leads to, among them Echoes of Aranea (98311, 98312), which the data calls field hunts; 51 that need battlegrounds (36), festivals (8), Guardian Legion missions (4), gathering, or monsters that stand nowhere (2330, 92330). A new entrance opens the first kind by itself.
- **Dungeon requests level fast, and that is what GF ships.** The server changes nothing about it. `repeat` brings them back after each report, their dungeons have no daily limit, a run costs 40 adventure coins, and each new level fills those. So coins hold nobody up before level 65. The reduced requests (from 810001 on) pay the same experience up to 810008.

  | Request | Levels | One report, in levels, at the lowest and highest | Reports for all its levels |
  | --- | --- | --- | ---: |
  | 800001 | 20 to 25 | 1.92 to 0.65 | 6 |
  | 800002 | 26 to 31 | 1.07 to 0.49 | 9 |
  | 800003 | 32 to 36 | 0.82 to 0.40 | 9 |
  | 800004 | 35 to 42 | 0.95 to 0.30 | 16 |
  | 800005 | 41 to 47 | 0.71 to 0.22 | 20 |
  | 800006, 800007 | 48 to 53 | 0.42 to 0.25 | 19 |
  | 800008 | 53 to 57 | 0.30 to 0.20 | 21 |
  | 800009 | 56 to 58 | 0.23 to 0.18 | 15 |
  | 800010 | 58 to 64 | 0.23 to 0.11 | 46 |
  | 1103 | 60 to 64 | 0.19 to 0.11 | 35 |
  | 1102 | 64 | 0.12 | 8 |
  | 98301 | from 65 | 0.01 and less | - |

- The weekly bonus needs 16 counted reports. Levels 65 to 67 have 4 a day from item level 439 on (2331, 2332, twice Celestial Arena), 2 a day from 410 to 438, which reach 16 only when the entries of eight calendar days fall into one week, and none below 410.
- Works: the window, assignment by level and item level, progress alone and in a party, the tracker over relogs, the report, 16 counted reports a day with reduced pay afterwards, the resets, the weekly bonus, the teleport of a request, pay by mail for a full bag, reputation points and skill polishing experience. A request with progress outlasts a change of gear, the last report with full pay and the new day.
- A kill in a party counts for the quests and requests of each member that took HP from the monster itself, at any distance, dead or alive. Emulator choices: the living members in the same space share the experience whether they struck or not, and without a party the last hit decides.
- Confirmed by the client data and texts: limits, pay, levels, the reset on Wednesday, and that reports beyond the limit pay less and do not count for the week. Inferred: the hour of the reset (07:00), one report a day for requests without `repeat`, counts per character, and who shares a kill. Unknown: bonuses for a day, and the unnamed fields in `schemas/requests.prot`. Emulator choices: UTC, a look once a minute and within 30 seconds after the reset, no teleport in a fight or during a cast.
- Unit tests cover the periods, limits, assignment, ways between continents, transactions, a clock that had run ahead and the extraction. Encrypted scenarios cover a hunt alone and in a party, a member far away, a dead and an idle one, a full bag, gear taken off, forged, early and repeated reports, relogs in between, a new day and week, the tracker, the teleport and a level that is too high. Ignored tests check the requests of a local GF catalog. Nothing is verified on desktop.

## Shops for reputation points (2026-12-23)

- Merchants that take points open contract 49. Prices, the grade an item takes, the first grade and the most points come from the client data (`ReputationItem`, `ReputationSystem`; catalog format 121). Which merchant sells what is in `services/point_shops.tsv` and `services/shop_npcs.tsv`. For 22 goods the client data has a price but the tab is not known (`tab_known` is `no`): they stand in the first tab of the only shop of their reputation, or in the tab "Special" of the quartermaster. **Inferred.**
- Shops: 609 Vanguard Initiative, glyph tokens and boxes (183:2056, 183:2058); 6090 Vanguard Initiative, crystals (183:2057, 183:2059); 6160 Free Exodor (2000:60001, 2003:6000); 6170 Exodor Justicars (2000:60000).
- Left out without a price in GF: 90168, 89787, 200940 to 200943 and 139096 to 139099 (609), 98681, 89739, 98676 and 206062 (616), 98681, 89738 and 98675 (617).
- What the points of a day buy, with the 86 requests that are handed out, all with full pay. "Alone" needs item level 446, "in dungeons" a party from the matching window, item level 512 (524 at level 70) and all adventure coins of a day (1,440):

  | Level | Vanguard points alone | Vanguard points in dungeons | Free Exodor | Exodor Justicars |
  | --- | ---: | ---: | ---: | ---: |
  | 62 to 64 | 800 (16 hunts of 50) | - | - | - |
  | 65 to 67 | 110 | 305 (2101: 30 points for 200 coins) | - | - |
  | 68, 69 | 110 | 305 | 1,000 | 1,000 |
  | 70 | 50 | 815 (2157: 150 points for 265 coins) | 1,750 | 1,750 |

  | Goods for Vanguard points | Points | Days at 65 to 69, alone | in dungeons | Days at 70, alone | in dungeons |
  | --- | ---: | ---: | ---: | ---: | ---: |
  | Glyph token of a class | 300 | 2.7 | 1.0 | 6 | 0.4 |
  | Fine niveots, such as Focused or Savage | 400 | 3.6 | 1.3 | 8 | 0.5 |
  | Vyrsks, such as Powerful or Keen | 600 | 5.5 | 2.0 | 12 | 0.7 |
  | Held back: Mahtnan Option Change Scroll, weapon | 2,000 | 18 | 6.6 | 40 | 2.5 |
  | Held back: Mahtnan Option Change Scroll, armour | 1,000 | 9 | 3.3 | 20 | 1.2 |

  | Goods for Exodor points | Points | Days at 68, 69 | Days at 70 |
  | --- | ---: | ---: | ---: |
  | Improved Dark Shard Feedstock (616, 617) | 400 | 0.4 | 0.2 |
  | Skill Advancement Scroll III (616, 617) | 49, 48 | 0.05 | 0.03 |
  | Skill Advancement Scrolls I and II (616) | 14 | 0.01 | 0.01 |
  | Skill Optimization Scrolls I and II (617) | 32 | 0.03 | 0.02 |
  | Held back: Tyrant's Soul (616), Lumikan's Horn Piece (617) | 9,600 | 9.6 | 5.5 |

  A single skill scroll costs little, and one day at level 70 pays 35 of the best, but a class needs 9,625 of them for all its skills: about 82 days of both incomes. That is the price in the client data. At another reputation (611, whose shop is not here) the same scrolls cost 1,000 to 4,000 points.
- Held back are 41 of the 107 goods. The four Mahtnan scrolls work on 84 pieces of gear that only crafting and crates give, which the server does not have.
- Unit tests cover the transaction, goods that do not fit, range and the extraction. Encrypted scenarios cover a purchase with the bytes of both windows, two commits at once, the next contract, too few points, a grade that is too low, goods that are not on offer, foreign contracts and requests of the other shop type, a full bag, walking away and the button of the request window. Points above the maximum are lost, and the player is told. Ignored tests on a local GF catalog find a price for everything on offer, and a use: a crystal with an effect and gear with sockets for it, a material for gear, a scroll for a skill, a quest, a box with such things for every class. Gear counts if placed monsters drop it or tokens buy it. The windows are unverified on desktop.
- **Vanguard points turn into money through the Consumables Boon Box** (97010): it costs 190 points and gives 10 to 20 of item 200999, which merchants buy for 30,000 copper (3 gold) each. That is 30 to 60 gold, 45 on average. Price and sell price are both those of GF, and the points of a day limit it: 4 boxes or about 190 gold at level 62 to 64 (800 points) and in dungeons at level 70 (815), about 70 gold in dungeons at 65 to 69 (305), 12 to 26 gold alone from 65 on (50 to 110). So it stays as it is.

## Costumes for Vanguard points (2026-12-23)

- The dressing room (contract 77) sells the 341 weapons and costumes that `StyleShopItemList` displays and that have a price in Vanguard points (`ReputationItem`), one with each request. They last 180 days from the purchase. **Confirmed by the client:** it takes the price from the points of reputation 609 for every product with sale type 2. **Inferred:** that all 341 are for sale; the server tells the client which are, and the client data has no such list.
- **The same costumes are free in the TERA store of this server** (contract 63), which charges nothing for anything. That is a choice for this server, not how GF works. Whoever wants the prices to count has to close that store.
- A purchase always gets an answer. A costume that the class, race or gender of the character cannot wear is refused, and so is any purchase of the dead.
- Before, the dressing room offered nothing for sale.

  | Price | Goods | Days at 62 to 64 | At 65 to 69, alone | in dungeons | At 70, alone | in dungeons |
  | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
  | 1,200 | 177 | 1.5 | 11 | 3.9 | 24 | 1.5 |
  | 2,800 | 154 | 3.5 | 25 | 9.2 | 56 | 3.4 |
  | 4,200 | 10 | 5.3 | 38 | 14 | 84 | 5.2 |

- Left out: 32 costumes that the list does not display, 105 for points that are not in it (92078 and others for a week), and everything for the money of the web shop.
- An encrypted scenario covers the bytes of the list, purchases until the points run out, a full bag, a grade that is too low, costumes that are not on offer, and requests before the opening and after the end. An ignored test checks the 341 in a local GF catalog. Unverified on desktop.

## Villagers with a service (2026-12-23)

- 907 villagers whom the client data names merchant, banker, broker, trainer, guild manager or guide stand in 1,029 places on 131 maps, who stood nowhere before (`npc/placements.tsv`). 720 of them offer a service. 187 have only the title, such as a merchant without goods; 173 of those talk, 14 have no text in the client data. The client's text links, from which most villagers had their place, name only a part of them. 362 merchants sell their goods instead of 46, and 358 journeys (17 flight masters included) and 93 trainers answer.
- **Confirmed by GF's `TerritoryData`:** who lives on which map, inside which fence, and the direction. **Inferred:** the exact spot, which lies inside GF's fence for every one of them. Eight were moved there by 10 to 27 units, so that no two people stand inside each other, and the platform `172:1031` out of the sight of a monster beside it.
- Everybody stands on the floor of the built terrain; Banker `72:1166` was lifted by 30 units for that. All can be reached on foot from their surroundings, except 36 in closed rooms of dungeons, arenas, battlegrounds and guild halls.
- Whoever has skills to teach offers them (`services/skill_trainers.tsv`, 113 trainers). Before, the title decided, which 39 trainers do not have, and which `231:1026` "Skilled Explorer" and `490:1003` had without any skill to teach.
- Merchants with potions, before and after:

  | Map | Before | After | Map | Before | After | Map | Before | After |
  | --- | --- | --- | --- | --- | --- | --- | --- | --- |
  | 2 | 1 | 4 | 7004 | 0 | 12 | 7015 | 0 | 3 |
  | 3 | 1 | 6 | 7005 | 1 | 4 | 7021 | 0 | 9 |
  | 13 | 0 | 5 | 7011 | 0 | 8 | 7022 | 0 | 6 |
  | 7001 | 2 | 11 | 7012 | 0 | 8 | 7023 | 0 | 7 |
  | 7002 | 0 | 10 | 7013 | 1 | 6 | 7031 | 5 | 15 |
  | 7003 | 1 | 11 | 7014 | 0 | 7 | 8001 | 0 | 6 |

- Their portals open five more maps (9017, 9018, 9065, 9092, 9781), and 9036 to whoever is on the quests 21306 or 21307, whose scenes are all it has. They also hand out nine more quests, among them 4721.
- Entrances that lead nowhere are not offered: 9126 (Pit of Petrax), 9713 and 9714 ask for level 99, which is how the client data closes a dungeon, so the Vanguard requests 98321 and 98322 stay held back; 9028 waits for monsters that GF lacks.
- Every quest that GF marks (`즉시수주`, 208) begins by itself, whether or not its giver stands somewhere (**Inferred**). A test over all of them finds 172 that begin and a reason for each of the other 36: a festival, a task the server lacks, or a mark nobody gives. The journal holds 30 ordinary quests, counted as the client counts them (**Confirmed**). Unit tests cover the rule and the kinds; encrypted scenarios cover the first quest at every login, also after a connection that broke while the first map loaded, seven quests at one login, a full journal, quests that were given up and Reapers of old saves, on their own story or on the first maps. The client shows the offer text by itself: all 37 marked quests with a giver name it as the journal text of their first task (**Confirmed**). The main story runs to its end with all 13 classes. Played alone by a character without gear, 30 of the 41 new ones all begin; several then lead to a map that nothing leads to (50533 to 9069, 50539 to 3012, 6371 and 50541 to 3016, 6372 to 9031 or 9032, 55005 to 9808), as they did from their giver. Unverified on desktop.
- Load (`every_map_open`, an ignored benchmark: 198 maps open, somebody among the most villagers of each, who sees what a character without quests sees; measured together with the givers of side quests, 49,770 NPCs before and 50,855 now): the tick costs the same within the noise of the machine, 66 ms at best against 70 before. Who logs in at such a place gets 10 to 17 people more on most maps: 70 instead of 56 in Highwatch (12 instead of 10 KB), 51 instead of 41 in Velika, 38 instead of 21 on 7015. A run of 8,000 units through it brings at most 7 at once, and about 40 on 9017, as before. The visibility ranges stay as they were.
- Left out:
  - 716 kinds that GF lets live nowhere, among them closed towns, and 3 whose known spot lies outside GF's fence. For 41 no exact spot is known.
  - 344 that events or stages of quests bring, most of them portals of dungeons, and 97 in territories of events.
  - 84 Mystery Merchants, who take turns between places. The three of Velika (`63:1271` to `63:1273`) stood there before, on one spot, as GF has them.
  - 13 people of festivals and events, who are there only on certain days: `63:7000`, `72:7000`, `84:7000`, `183:7000`, `219:1501` to `219:1505`, `230:4501`, `230:7003`, `467:1505`, `767:1505`.
  - `63:1300`, who would have no floor; and `213:1150` and `63:1170`, whose rules belong to quests that GF lacks.
- "Tactics & Skills" at a trainer opens the client's window for learning skills (`handlers/training.rs`). Before, it only sent the list of known skills again, and nothing opened. **Confirmed** in the client: contract type 27 opens the window, which then asks for the skills itself. Walking away closes it. Learning goes on as before, also from the window that players open themselves. Unverified on desktop.
- **Unknown:** the hours or conditions under which somebody leaves, as GF does not ship them.
- Ignored tests on a local GF catalog go through every map: nobody with a service stands there twice, no villager stands inside another, every merchant sells its goods, and every journey leads somewhere. An encrypted scenario opens the window of a trainer without a title and closes it by walking away; somebody who only has the title offers none. Unverified on desktop.

## People of side quests (2026-12-23)

- 56 givers who stood nowhere have a place now, and with them 67 side quests from level 10 to 65 can be taken (`npc/placements.tsv`). Among them are Lexxia, Kenan, Lennert, Bayyan, Hailas, Ladya, Jefaln, and objects such as the Supply Crate `217:1005`. **Confirmed** by GF's `TerritoryData`: who, which fence and which direction. **Inferred:** the exact spot inside it. All stand on the floor and can be reached on foot.
- `quests_of_placed_givers_can_be_played` (ignored, local GF catalog) plays 74 quests of givers whom only this server places, each with a new character: taken and handed in where the people stand. 63 of the 67 are among them. Not played: 6383, which needs crafting, and 3010, 42521 and 42523, whose givers stand in a dungeon that asks for gear (9025). The test does not check fights, as in the walk through the story.
- `whoever_a_quest_needs_stands_somewhere` asks the same of all 2,139 quests that players can take. Twelve people are still missing:
  - `2:256`, `183:200030` and `1023:40009613` to `1023:40009618` have no place in GF's data; `445:122` and `801:1502` are not in it at all.
  - Mystel `2500:210` and Tamur `2500:20102` are left out, because nobody could finish their quests: nothing leads to map 2501 for 250011, and 250031 has a task of an unknown kind.
- **GF withdraws a quest by asking for 9999 or 99999** ("Unavailable Quest", for level 99): 208 quests do. Whoever is needed only for those is not missing, among them Haines `63:1149` ("Pony Up", 6357), Farron's 1921 and Lymei, Serra, Keta and Balter in zone 202.

## Villagers without a service (2026-12-23)

- 1,610 kinds of villagers stand in 2,288 places on 65 maps, who stood nowhere before (`npc/placements.tsv`): guards, travellers, refugees, workers, animals and things such as crates and campfires. **Confirmed** by GF's `TerritoryData`: who, which fence and which direction. **Inferred:** the exact spot inside it.
- All stand on the floor of the built terrain, and more than 2,200 places can be reached on foot. The others look on from where nobody walks, 21 of them in Allemantheia. 66 were moved by 6 to 46 units inside their fence, so that nobody stands inside another.
- Nobody stands within 30 units of a point where players arrive: revival, scroll and camp points, teleport targets, doors, and the ways into and out of dungeons. A test compares the tables. Six people moved 20 to 72 units for it: `72:1448`, `212:1700`, `237:1700`, `494:1113`, and Gummon `233:1028` and Premmi `230:1115`, who stood on the camps they belong to. Exempt are those who send players on their way, and five people of scenes whose fences have no room (`599:212`, `830:4000108`, `830:4000109`, `2003:1502`, `2003:1503`).
- Names: 292 of the places belong to somebody without a name in the client data, mostly animals and things, and 94 to somebody whom only the developers named, in Korean. The client shows the name of the packet, so the server sends an empty one for both (an emulator choice). Unverified on desktop.
- Silence: 1,041 of the places belong to somebody for whom the client has no dialogue. A click on such a villager does nothing, unless a quest or a service gives them something to offer; before, it opened a window without text and buttons.
- They stroll up to the radius of their own behaviour around their starting point and not only inside their fence. Dantis `63:1550` goes up to 851 units from his airship, within his radius of 1,000.
- Load, measured with 135 people more than there are now (`every_map_open`: 208 maps open, 51,897 NPCs without them and 54,320 with them): the tick costs the same within the noise of the machine, 68 to 71 ms at best against 71 to 72. At the places with the most villagers a character without quests sees 74 people instead of 70 in Highwatch, 72 instead of 26 in Velika, 53 instead of 33 in Allemantheia, 50 instead of 19 in Lumbertown and 46 instead of 23 in Kaiator, at most 13 KB at login. A run of 8,000 units through one of them brings at most 11 at once.
- Left out:
  - 49 kinds whose quests bring them and take them away. GF does not ship these rules, so they would stand there too early or for ever: Halrath `38:2000`, Hennika and four others of `55:7821` to `55:7825`, the people of `63:1400` to `63:1409` and of 17221 and 17222 (`172:1067` to `172:1076`, `182:1502` to `182:1505`), and others.
  - 50 kinds of a person who already stands on the same map, whom events bring, or whom GF lists more than once there, such as Fraya in 7013 (`240:1029` to `240:1032`): most likely the same one at different steps of a quest.
  - The 188 kinds of maps 2500 and 9833. No way that this server offers leads to 2500. 9833 is the dungeon of the quests 50511 to 50548, and which of its people belong to which step is **Unknown**.
  - 58 places of the scenes on maps 9506, 9509, 9010 and 9823, for the same reason; `823:3009` fought there without end. Also nine people of scenes on open maps, who would be there before or after their time: the rescued engineers `252:1103` and `252:1104`, `246:2005` to `246:2007`, `246:2010`, `246:2011`, `471:1004` and `2101:20050`. The prisoners `212:1015` to `212:1028`, the injured `248:2017` to `248:2019` and Damina `229:1020` stay, because what they say fits at any time.
  - The soldiers `51:5011` and `51:5021` (nine places). They fight the monsters of the quests 800131 and 810131. **Confirmed** by `NpcData@invincible`: they can die, as 1,837 of the 13,554 kinds of villagers can. Here no villager falls, so nine soldiers killed 9 to 17 monsters in five minutes and took them from the players. They wait for allies who can die (`ROADMAP.md`).
  - The eight nameless helpers `38:34`, who only spread the anger of a clan and fought Dracoloths without end.
  - 40 places of festivals in zones 205 and 210. Those of the same festivals who come from the client's own map, such as `210:2001`, still stand there.
  - Eleven places of things and helpers: flags that stroll (`411:5016`, `506:5017`, `509:5017`), `255:1158`, `255:1159`, `446:1501`, `714:1001` in a closed room, `757:7777`, `757:7778` and `804:5001`.
  - 24 kinds of other festivals and events, 25 invisible helpers, 32 things that block the way, 28 devices of dungeons (platforms, teleporters, springboards), and 27 without a floor to stand on.
- **Unknown:** the hours at which somebody comes or goes. Unverified on desktop.

## Shops of token merchants (2026-12-23)

- Merchants that take a token without a shop of its own open the same window as such a token (contract 20). Six shops with 24 goods are in `services/merchant_token_shops.tsv`, prices included; the client data has only the names of windows, tabs and items. On sale:

  | Merchant | Token, and where it comes from | Goods |
  | --- | --- | --- |
  | Fovarth (411:7002) | 98778 Black Core Nodule: monsters, dismantling, quest 61801 | 98681 Pure Refined Duranium Ore, 12 |
  | Leshoff (230:1016) | 45327 Downy Fur: monsters | 45323 Dampening Shroud, 5 (quest 3032) |
  | Petam (63:2951), Ezart (29:6101) | 80602, 80603: quest 2950 | 80601 and 80600 for the same quest, 1 each |

- The Angler merchants sell the nine designs for bait and fish crates (204100 to 204103, 204200 to 204204). Held back: 98777, which only upgrades Kaia's gear; 45324, which no quest uses.
- Not here, although the merchant stands in the world, because nobody can get the currency: Cupra Ensiforms (45) and victory points of battlegrounds, Frontlines Tokens (25), the tokens of holidays (73, 74, 560, 561), points of the Velika union (605).
- Missing, with a currency that exists: the mystery merchants in Velika and Essenia. Each character gets one Mystery Market Coin (204069), from quest 2950. Their stock changes with each merchant and is limited per account, which needs counters that no other reachable shop has.
- An encrypted scenario covers what the tokens and an empty merchant say, a purchase, two commits at once, too few tokens and requests of the other shop type. Unverified on desktop.

## Selling to merchants (2026-12-23)

- **Confirmed by the client data:** which items can be sold, their price, that enchanted gear and gear with crystals can be sold, and that a sale cannot be undone; there is no packet for buying back. **Read in the client, not seen on desktop:** it asks before such a sale. Until that is seen the server refuses gear with crystals, which would be lost with it. **Inferred:** the price is per piece, the same for enchanted gear and gear with options, and bound items sell like others. **Unknown:** what the list of sellable items does that some fishing waters send; it limits nothing here.
- Every merchant with the ordinary window (contract 9) buys what the client data lets players sell, at its price (`ItemData@storeSellable`, `sellPrice`; catalog format 133). Before, a merchant bought only what it sold itself, so loot, gathered goods and old gear had no buyer. 27,650 of 123,909 items can be sold; 2,273 of them bring nothing. Merchants for tokens and points, bankers and the broker have other windows and buy nothing.
- **Confirmed by the client data:** which items can be sold, their price, that enchanted gear and gear with crystals can be sold, and that a sale cannot be undone; the client asks before such a sale and has no packet for buying back. **Inferred:** the price is per piece, the same for enchanted gear and gear with crystals or options, and bound items sell like others. **Unknown:** what the list of sellable items does that some fishing waters send; it limits nothing here.
- The basket shows the sum before the sale. Items come from the bag and the extra pocket, never from what is worn, and not while another window or a trade uses them. The sale takes items and pays in one transaction. Options go with the item, and saved gear sets forget it. Refusals are in the client's words.
- **Nothing that is free becomes gold (emulator rules):**
  - The native store gives its goods away, so merchants take none of them (43 would have had a price, the dearest 6,000 copper). They refuse the kind and not the copy, because only two of them also drop or come from quests.
  - Items that a quest hands out again after it was abandoned are not taken (46 with a price, and what combining makes of such items alone; most of them teleport scrolls, recipes and quest goods; also Bait II, which has no other source). Presents that come once, and items a task gives back, can be sold. Bait I and Fish Filet are such presents of the fishing missions 61901 and 61902 (`quest/presents.tsv`, an emulator choice): whoever begins the mission anew gets them from merchants or by dismantling fish.
  - A merchant sells the goods of `services/merchant_items.tsv` and nothing else. Those who had a title but no goods sold everything of the free store for coppers, also the token, the bait and the boxes with Fashion Coupons that the store leaves out. An ignored test compares what every merchant in the world really offers in its menu with that table, from which the gold test takes its goods.
  - No merchant pays more than the least that any merchant asks. That concerns the Gold Ticket (71468) and the Diamond Ticket (71471).
  - A dismantled costume from the free store gives up to 800 Fashion Shop Coins. Their only offer, the Pearl for 1,000 coins, sells for 50 gold; it is held back.
  - What a new character begins with (`progression/starting_kit.tsv`) is bound, and bound copies of it can neither be sold for gold nor dismantled. The kit of a Reaper was worth 23 gold. Reapers from before keep their unbound copies.
  - The limits hold for storefronts of the local rules too.
- **Open:** every new character has 10 gold and can send them away. An account has a limited number of characters, but nothing limits how often they are deleted and created.
- An ignored test (`cache/sales/tests.rs`) begins with everything from the store, from repeated quests, from merchants and from the starting kits of a local GF catalog. It works out what each item costs at least through boxes (every class, race and gender), enchanting, dismantling, evolution and the shops of tokens and of merchants that take them, and finds nothing that brings more gold than it costs. All 218 recipes are part of it, with exceptional goods and additives by their chance.
- What brings gold for something other than gold, and stays because its number is limited:

  | Source | Brings | Limit |
  | --- | --- | --- |
  | Money of Vanguard requests at level 70 (gold a report) | 2157: 6,000; 2180: 3,630; 2127: 3,300; 2171: 2,475; 2147: 1,650. From level 65, 2101: 1,500 | adventure coins: about five runs of 2157 a day, 30,000 gold |
  | Weekly Vanguard bonus, whose jewels can be sold now | 100 gold at level 20 to 37, 204 at 38 to 57, 405 at 58 to 64, 2 from 65 on | once a week |
  | Potables 6553 and 6563 for points of reputation 616 | 2 gold for 10 points | about 350 gold a day at level 70 |
  | Consumables Boon Box (97010) for Vanguard points | 45 gold for 190 points | see "Shops for reputation points" |
  | Dagon's Weapon Chest (98423) for Vanguard points | 23 gold for 2,500 points | points of a day |
  | Achievements | up to 3 Diamonds, 30,000 gold | once per character |
  | Mask and amplifier coins from dismantled loot | never more than the loot itself | drops |

- Gold per hour, for 100 ordinary monsters an hour (an assumption; the averages use the drop chances of this server, which are Inferred):

  | Level | From monsters | From selling loot | Together | Skills to learn up to there |
  | --- | --- | --- | --- | --- |
  | 20 | 8 | 2 | 10 | 1.6 |
  | 40 | 11 | 6 | 17 | 55 more |
  | 65 | 18 | 41 (13 without the map) | 59 | 2,226 more |
  | 70 | 93 | 502 (36 without the map) | 595 | none |

  A potable costs 0.5, 2 or 5 gold. Gear needs a repair only after a failed enchantment, for 319 to 4,250 gold at +0. So the prices of the client fit up to level 65.
- **What makes the income at level 70:** the money of Vanguard requests, up to 30,000 gold a day, comes from the client data. Of what monsters drop, two items outweigh the rest. The **Sea of Honor Voyage Map (206884) sells for 50,000 gold** and makes most of what ordinary monsters bring, although only about one kill in 10,000 drops it. **Diamonds (369), 10,000 gold each,** make a boss such as Nightmare Desolarus worth about 12,600 gold a kill. Their prices are those of the client. Their chances are Inferred and stand in `assets/world/npc/loot/bags.tsv` (chance of a bag for each monster) and `assets/world/loot/items.tsv` (weight in the bag); that is where to change them.
- Unit tests cover the rule, the transaction and the extraction. An encrypted scenario sells loot, an enchanted and bound sword, goods of the merchant and items without a price from both bags, and covers every refusal, forged requests and two commits at once. Unverified on desktop.

## Etchings (2026-12-23)

- An etching goes onto a piece of gear, worn or in the bag, and gives it up to three more effects: power, critical chance, attack speed, cooldowns, HP, healing, speed and others (catalog format 141, `progression/etchings.tsv`). It is used up. A newer one replaces the older, and evolving the gear removes it. It stays with the gear in the bag, the bank, a mail, a trade and over a logout, and goes with it when the gear is sold or dismantled.
- Refused in the client's words: gear of another slot, gear below the level of the etching (60, or 65 for 22 of those known here), unidentified gear, and gear or etchings in another window or in a trade. Nothing is used up then.
- **Confirmed by the client data and texts:** slots, levels, effects, the three days of the ephemeral ones, that a new one replaces the old and that upgrading removes it. The reply is read in the client. **Inferred:** which effects belong to which etching. The client does not ship it, so each was compared with its text, number by number: 304 agree, and 8 do what their text says with an effect that adds nothing, with an HP bonus in two parts, or, for one (6527), with 1% attack speed that the text does not name. The tooltip never prints the time that is left. It uses it only for effects that end, to show them as ended at 0, so the 0 of a lasting etching has no effect (Confirmed in the client). **Unverified on desktop:** the whole feature.
- The time of an ephemeral etching runs in real time, also while its owner is away. It is taken off within ten seconds of its end, but not during a fight: then its effects last until the fight is over (**emulator choice**, so that no stat changes in the middle of it).
- **Etchings that cannot be traded** go onto gear that can be, and their effect goes with it to the next owner: 77 of the 312 known here, 46 of which players can get. The client says nothing against it: no etching binds (`boundType`), and its question only warns that an older etching is lost and that upgrading removes it. Whether the original binds the gear is Unknown.
- **All 261 etchings that players can get work**, and so do all 262 that shops offer for tokens; 34 of those cost tokens that nobody can get yet. An ignored test checks on a GF catalog that everything on sale is known and that every effect changes something. 87 of the 399 are not known here, and nobody can get them: those that work by chance, those for the back, choices of several, and some for 15 or 30 days. Such an item stays and says that it cannot be used.
- Critical resistance with the condition "when hit" (type 7, condition 15) counts now, and **that makes much other gear stronger**: 144 of the 147 passivities with critical resistance have it, so hardly any counted before. What players can get:

  | Gear | Points |
  | --- | ---: |
  | Chests of level 65 | 14 or 18 |
  | Chests of level 68 and 69 | 30 |
  | Boots of level 68 and 69 | 24 |
  | Circlets of level 65 | 12, Starglimmer 30 |
  | Earrings of level 65 | 26 to 38, Starglimmer 48 |
  | Necklaces of level 65 | 26 to 46, Starglimmer 48 |
  | Random option: boots of level 58 and 60 | 2 |
  | Random option: belts | 3 to 5 |
  | Random option: Blightoath gear | 4 to 7 |
  | Random option: Polished Circlet | 8 |
  | Random option: earrings, necklaces and rings of level 65 | 4 to 10 |

  No glyph, crystal, set or enchanting effect has it. No perk has it either (all 399 were read). A class has 51 to 75 points of its own, and the chance to be struck critically falls in proportion: chest and boots of level 69 take a Warrior from 74 to 128 points, which is 42% fewer critical hits from monsters and in duels.
- Unit tests cover the transaction, the end and the replacement, and that an etching goes along into the bank, a mail and a trade, ends with its gear or its owner and is gone after evolving. One that ends while a trade is open does not stop the trade. Encrypted scenarios cover worn gear and gear in the bag, the maximum HP with each etching, the tooltip, the end while playing, a logout and every refusal.

## Combining items (2026-12-23)
- An item with a recipe (`ItemMixData`, catalog format 139) combines with a right-click, or when a material is dropped on it. The materials go and the result comes in one transaction, at the end of the client's bar (1 second for 770 recipes, 5 seconds for about 260), however early the client asks for it. Missing materials, a full bag, materials in another window or in a trade, and combining during a fight or on a mount are answered in the client's words and cost nothing. Everything is checked again at the end. Breaking off and logging out change nothing. "Combine all" (Shift and right-click) combines as often as the client asks for in one bar: each time takes its own materials and draws for itself, all of it in one transaction, and the bag needs room for every number of successes that may come out, from none to all, and not for all results and all failures together.
- **Confirmed by the client data:** materials, results, times, the chance of success and what a failure leaves. The client's text for the Water Core Fragment names the right-click. The window was seen on desktop with a quest recipe; the recipes without a quest are unverified there. **Inferred:** one of the item that starts the recipe goes beside the listed materials, also where it is a material itself: the client's text says "Combine 10" and the recipe lists 9. Enchanting materials and hero fragments do not, and 33 single items differ from their kind (`progression/combining_starts.tsv`), among them the twelve cooking recipes, which stay. Unknown for the 63 hero fragments, which nobody can get. Gear that is enchanted or etched or has crystals or options is never taken as material (**emulator choice**). 34 recipes take something that is worn, none of it with options but the two swords of a test recipe. A box or token with a recipe opens as such, and combines when a material is dropped on it. Of two items the one whose recipe takes the other starts it. **Emulator choice:** an item that a quest wants used, and a recipe that a quest hands out, combine only at their step.
- **Few recipes can be started today.** Players can fill about 100 of the 1,158, but can get the start item of only 33, and 19 of those serve only a quest. Those that matter most turn 20 Dark Shard Feedstock into an improved one (98713 for weapons, 98714 for armor; 103 kinds of monsters drop the start items). The rest are dishes, fragments (Legacy Essence, Water Core), the Intelligence Report, the Core Conundrum and the Velika Banquet Souvenir. The others work as soon as their items can be had.
- 17 recipes can fail, and 13 items start one; nobody can get these items yet.
- A unit test covers the transaction, encrypted scenarios a success, a failure, early and repeated requests, breaking off, a mail that holds the material, a quest item, the wrong place, and what may happen while the bar runs: a trade, death, the bank, another map and a logout. The test that looks for free gold follows all recipes.
## Enhancement points (2026-12-23)

- **What it is:** from level 65 on a character has a second kind of level, up to 443, whose levels give up to 500 points for 399 perks. Catalog format 135 carries the client's own data (`EpData`, `EpExp`, `EpPerk`): levels, points, perks with cost, conditions and effects at each of their 17,022 levels, five pages and the price of one (500 gold). Two new tables hold what a character has.
- **Beginning:** on login or on reaching level 65 everybody gets 301 experience, which is EP level 4 with 4 points, also characters that reached 65 long ago. **Confirmed** rule; GF does not ship the 300. Below level 65 the perks rest.
- **Learning** needs the window (contract 78), which opens only standing still and out of a fight. Class, level, points, every level on the way and what a perk needs are checked against the store in one transaction; one refused perk refuses the whole request. Pages are bought and turned out of a fight. The item for it (201100, 201106) clears the page in use after a question (contract 79). A page that could not have been learned like this is emptied on login, and the player is told. The layouts of the four requests are **Inferred**, all others Confirmed in the client.
- **Experience:** a large monster gives 10 to each living member of the party that struck it or is within 120 m of where it died, undivided, others none. That no blow is asked for is **Confirmed**; the distance is **an emulator choice**, the one for a share of the loot (`loot_distribution_distance`), since no rule for it is known. Of the monsters both sources know, 2,052 large ones give none (statues, objects, helpers) and 8 have a value of their own (`progression/ep_monsters.tsv`). Vanguard requests pay what the client's data says, 48 to 2,250, and enchanting gear of rank 10 to 16 to its last levels a share of the EP level. Items give points, experience or a fresh day. GF ships the kind of an item, not the amount: 200923 has it in its text, the others are curated.
- **The limit of a day** is soft: from 89% of it on less and less is gained, a twentieth beyond 109%. What has been gained before decides, so a single large gain may go beyond the limit in full: **Confirmed**. What is left of it is added to the next days, up to ten times the experience of the level. Days begin at 07:00 UTC with those of Vanguard requests; a clock that is set back begins none, and none twice. GF does not ship the limits (`progression/ep_daily_limits.tsv`).
- **An emulator choice:** everybody learns equally fast (`ep_day_factor` 1). In GF an expected EP level rose from day to day, and gains and limits were multiplied by up to 3 for who was behind it and by down to 0.1 for who was ahead.
- **Unknown, 944 large monsters:** nothing is known of the value of those only GF has, so they follow the common rule. By hunting zone: 1: 2; 139: 12; 162: 12; 233: 1; 628: 4; 681: 2; 781: 4; 811: 1; 1000: 426; 1023: 30; 2000: 1; 2001: 2; 2002: 2; 2106: 1; 3023: 3; 3040: 4; 3041: 21; 3042: 20; 3043: 21; 3044: 38; 3046: 21; 3047: 3; 3048: 6; 3050: 4; 3051: 18; 3054: 2; 3055: 3; 3056: 43; 3102: 2; 3104: 4; 3105: 21; 3106: 20; 3107: 23; 3108: 25; 3109: 43; 3126: 7; 3204: 7; 3205: 21; 3206: 20; 3209: 43; 3301: 1. Only 34 of them stand in the world, nearly all bosses.
- **Effects: 439 of the 451 passivities of the perks work.** An ignored test puts the first and the last level of every perk on each class with a local GF catalog, asks the functions of a fight for a change, and knows the rest by ID. The abnormalities they bring run on a character there, and what it has afterwards counts. The most common one, "Strengthen" (181, 149 passivities), adds a share of an attack of the class to the power of the skill, beside that of the weapon; no passivity for damage raises it, a critical hit doubles it. The rule is **Confirmed**, its size **Inferred**: it follows from the rule and from the attack of the classes, which GF does not ship (`progression/ep_attack.tsv`), and nothing else supports it. It comes to 48% more attack with weapons of item level 75 to 99, and to 6% above 100.
- **What a perk brought ends with it:** a page turned or cleared, another level of the perk, or a character level below 65 ends the abnormalities that only the dropped passivities bring. Some have no end of their own (Mystic 882310). **An emulator choice.**
- **Monsters and players:** a perk may have a version for each (Priest 873320: 20 s of sleep for monsters, 8 s for players). A skill without a blow gives each their own, also those perks for monsters that are no buffs.
- New types, which glyphs, gear and polishing use as well: 80 (an abnormality for the party within 40 m), 115, 182, 185, 192, 195 and 196 (cooldowns, on being hit, on a hit, on a kill), 186, 206 (resurrection), 236, 240 (time and strength of what own skills bring), 262 (a kill). 236 is taken as 209, **Inferred** from the texts. Conditions of a hit now know critical hits (33), the kind of a reaction (11, 21), and abnormalities of the target (22, 23, 36), of the attacker (37, 38) and of who is struck (12, 13); without a hit 91 to 98, 101 and 102.
- New effects of abnormalities: 64, 66 and 67 give the party nearby something, 262 gives class resource at the end, 181 at the beginning, 290 takes debuffs off (181 and 290 **Inferred** from the texts), 103 changes the chance of reactions, and shields of method 9 absorb.
- **A fix for others too:** a passivity that names two categories needs a skill with both. The two were not read, so it worked for every skill.
- **Do nothing yet, 12:** more stacks of Force (Slayer 832520); a knockdown by chance (190: Lancer 820310, Priest 871610); a faster mount (102010); taking buffs off a target (Priest 873520); two of the Mystic whose skill strikes nobody here (882910, 882920); and five that change an abnormality their skill never brings here, one of several of their perk in all but 831700 and 931110. What a thrall carries for longer than a moment (882720, 883710) gives nothing after its first beat. Player kills give no experience: there is no open PvP.
- Unit tests cover levels, learning, the limit, storage and conditions. Encrypted scenarios cover the beginning, every refusal, pages, the item, experience, a kill alone and in a party, a request, the attack, a shield, a cooldown, a resurrection, the first cast of what frees from debuffs or helps the party, the end of what a perk brought, and a shout. **Unverified on desktop.**

## Glyphs (2026-12-23)

- **Confirmed by the client data** (`CrestData`, `CrestCostData`, `ItemData`; catalog format 124): 1,087 glyphs in 779 families. 636 come with a level of their class, 449 are taught by 451 items, 2 (25006, 25071) by neither. Points: 10 at level 20, one more with each level, 55 at 65, 60 at 70. 32129 gives five more for good. 19 glyphs cost 1,000 points, which nobody has: they are out of use and not shown.
- **Inferred:** a better glyph replaces all lower grades of its family and stays on if the old one was; nothing but the family keeps two glyphs of one skill apart; changes need peace, but no place, fee or pause.
- **Emulator choices:** saved glyphs that break the rules are switched off once, with a chat message. Below the level of its item a learned glyph rests, and the one it improves is back.
- What glyphs do goes by the type of their passivity. That each type is evaluated does not mean that each glyph has been tried. New are 26, 177, 178, 210, 217, 220, 221, 231 and the units of 77, and of the buffs they give 29, 236, 280, 169 and 261. **Inferred:** charge speeds add up with the attack speed and shorten every stage; 169 ends the cooldown of a skill category when the buff begins, which the server does for the buffs of glyphs only. When 261 does so is in `combat/abnormality_cooldowns.tsv`.
- **Do nothing yet, 16.** An ignored test switches on every glyph of a local GF catalog and looks for a skill or stat of its class that changes; it knows this list. Those that come with a level reach every character of the class:

  | What is missing | With a level | By item |
  | --- | --- | --- |
  | A perfect evasion, which the server does not recognise | 33032 | 33062 |
  | 222: overcharge damage | 24006 | 24049, 24095 |
  | 229: debuffs on several targets | 25060 | 25073 |
  | 232: what thralls and totems give | | 27078, 27081, 27099 |
  | 221: the HP that a held charge costs, which the server does not take | | 26063 |
  | 215: MP of a ring; 173: damage that stacks; 170: damage by lost HP; 78: moving while charging | 27014 | 21083, 24062, 25082 |
  | 31038 has data that does not fit its text | 31038 | |

  Three more (25021, 27019, 28020) are called "no longer used" by their own text.
- **Glyphs that ask for a hit also answer skills without a blow:** a skill that only helps counts for its caster and for everybody it reaches, once for a use, and a shout without power brings the debuff of its glyph (156, 157, 158). **Inferred** from their texts, which name such skills. Only glyphs do; crystals, gear and class passives still ask for a real hit, and so does a glyph whose skill can hurt somebody. Skills that lie in the world and help again and again do not count.
- **Charges slow their caster** (`combat/skills/charge_abnormalities.tsv`): from rank III on, Thunder Strike, Cyclone and Vampiric Blow of the Berserker and Radiant Arrow and Penetrating Arrow of the Archer halve the run speed as long as they are held, and so does the charge after Evasive Smash. The buff (900300, half the speed) and the glyphs that lift it are in the client data. **Inferred:** which charges and ranks give it; GF does not ship that. The glyphs Slick Thunder Strike (24005), Slick Radiant Arrow (26011, 26055) and Slick Penetrating Arrow (26012, 26054) lift it (219); the client data has none for the other three.
- 75 multiplies the damage taken from monsters and in duels while a skill of its category runs; several do not add up. It also serves options of skill polishing.
- **Some skills halve the damage their caster takes by themselves** (`combat/skills/damage_taken.tsv`), from monsters and in duels: Torrent of Blows, Rain of Blows, Rising Fury, Command: Follow and Aerial Scythe of the Warrior, Shield Counter of the Lancer, Axe Counter and Unleashed: Beast Fury of the Berserker for as long as they run, and Bull Rush of the Brawler for its first 3.5 seconds at normal speed. Inferred, since GF does not ship it. It multiplies with a glyph of type 75. A test plays a skill with neither, with one and with both, and checks the damage of the same monster. Unverified on desktop.
- 151 gives or takes HP for the strike of a follow-up skill, once for all targets together (`combat/abnormality_hp_on_hit.tsv`). Pumped Whipsaw (29065) works from 5% HP on. The buffs last their full time; that two of them should end with the skill that struck is open. The same effect on debuffs of bosses is not evaluated.
- Lancer Second Wind gives half of the resource (`combat/skills/own_resource.tsv`; GF does not ship it). Warrior skill 10 and Ninja skills 17 and 23 do the same and lack it.
- Buffs of type 280 give their class resource at once when they begin or are renewed; their tick interval is 0 in the client data. A Gunner buff of 200 that brings another one of 200 gives 400. Method 3 is a share of the maximum. **Confirmed.**
- Unit tests cover families, points, the transaction and the new types. Encrypted scenarios cover learning by level, on entry and by item, every refusal, extra points, forged requests, points, combat, sets, saved glyphs that break the rules, range, charging, the slowdown and its end, blocks, a cooldown, HP for a follow-up and the damage of a monster while a skill runs. An ignored test checks a local GF catalog. Unverified on desktop.

## Skill polishing (2026-12-22)

- Contracts 97 (unlock an option) and 98 (raise a level) open the client's windows; `C_RQ_SKILL_POLISHING_UNLOCK_OPTION`, `_UPGRADE_LEVEL` and `_CHANGE_OPTION` act. Catalog format 110 carries the 65 polishings of `SkillPolishingList` with levels, costs, scrolls and their 7,025 passivities, the skills these replace and ban, and `skillPolishingExp` of quests. GF does not ship the experience curve or the experience of items; `progression/skill_polishing_exp.tsv` and `progression/skill_polishing_items.tsv` hold them, and the GF item texts name the same amounts. Only the experience and what was bought are stored; level and points follow from them.
- Unit tests cover the curve, the transactions and the new passivity rules. Encrypted scenarios cover experience from items, a quest and a shared drop, forged levels, options, classes and materials, two requests at once, scrolls, a hit before and after, a new login, every refusal of an option change and a replaced skill. An ignored test checks all 65 polishings of a local GF catalog. The windows are unverified on desktop.
- Options without all their effects, by skill and option number, with what is missing. A passivity type: Warrior Deadly Gamble 1 (83); Lancer Stand Fast 2 (260) and 3 (252); Slayer In Cold Blood 1 (156 with condition 38: the lower Endurance); Berserker Flatten 1 (77 on hit); Reaper Shadow Reaping 1 (184), 2 (71 on hit) and 3 (156 with condition 38). An effect of the buff they give: Slayer Tenacity 2 and Priest Holy Burst 2 (103 and 287, fewer or no reactions); Sorcerer Mana Boost 1 (365, all elements). A trigger: Warrior Deadly Gamble 3 brings its aura when the skill lands (157), and that skill strikes nobody; the same holds for buffs on healed allies (156: Mystic Titanic Favor 2 and the levels of Blessing of Shakan and Thrall of Vengeance) do nothing yet either.
- Three effects of such buffs run, for every abnormality that has them: 228 absorbs damage after a shield and takes MP for it (`combat/abnormality_effect_rules.tsv` has the MP per point of damage, which GF does not ship; without a known price a barrier does nothing), 239 changes what a skill costs in the class resource, and 316 makes hits count as from behind, on everyone, on monsters or on players. Unit tests cover the three, and an encrypted scenario a hit from the front. Titansbane 2 and 3 and Modular Weapon System 3 give party auras (226); a scenario with two clients covers one for the others alone. Unverified on desktop.

## Glyph effects and PvP points (2026-12-22)

- Catalog format 71 adds the abnormality kind and category of a passivity and its per-target flags. Types 73, 82, 158, 159, 163, 211, 212, 218 and 228 (durations) run; 113 and 176 scale duel damage. Unit tests use the numbers of the client's texts and the PvP curve; an encrypted scenario covers free casts, a skipped cooldown, stamina, speed, healing per hit and a stretched debuff. PvP points have no two-client scenario. Desktop banners are unverified.

## Further passivity types (2026-12-22)

- 105 and 111 change the critical chance and power of hits a player takes, from monsters and duellists. All 12 such passivities of the catalog work. 25 more 105 and 144 more 111 (PvP only) sit on crystals and options, which are not granted yet. Unit tests use the numbers of the client's texts. Unverified on desktop.
- 201, 207, 208, 224 and 225 bring abnormalities on reactions, on entering combat and on critical hits, with chance, conditions and cooldown. Of 22 in the catalog 20 work; 92009 and 92012 ask for a reaction state that is not understood. Another 270, among them all of 201 and 225, sit on crystals, options, cards, EP and class passives that nothing grants yet. Unit tests cover the conditions; encrypted scenarios cover a critical hit that throws a monster down, a cooldown, the start of combat and a knocked down player. Unverified on desktop.
- Catalog format 102 keeps `tickInterval`. 51 and 52 give HP and MP at that interval; all 19 of the catalog work, and 286 more on crystals and options wait for those. A unit test uses the numbers of the client's texts, an encrypted scenario checks the pace. Unverified on desktop.
- 203 reflects damage to monsters and duellists. All 4 passivities of the catalog work, one of them against players only; 244 more, nearly all of those, are options. Unit tests use the client's 15%; encrypted scenarios cover a wolf that survives it, one that dies of it, two duellists who both reflect, and a duel decided by it. A unit test credits the kill to the player who reflected. Unverified on desktop.
- Passivity cooldowns outlast a logout: the time left is stored and stands still while the character is away. 156 and 157 heed `judgmentOnce`, and 156 works in duels too. A test logs in twice; encrypted scenarios cover a skill that strikes twice and a debuff of PvP gear in a duel. Unverified on desktop.
- 110 and 165 scale what the character's own skills heal over time; an encrypted scenario checks x1.286 (20% and 8.6%) and that other healing keeps its value. The 13 passivities of type 110 in the catalog work for that, 47 more are on cards and options. For heals at once and heals of others, 110 counts for whoever is healed, and the 24 of type 169 multiply the heal power; a white-box test covers both.
- 162 and 228 (method 1) scale the effects of abnormalities, 182 shortens cooldowns and 227 strengthens summons. In the catalog 17 of 18 passivities of type 162 are read and 11 of them belong to skills whose abnormality the server applies (the others need party buffs); all 21 of 228, 19 of 182 and 12 of 227 work. The abnormality on a summon (227 method 4) exists for EP only. Unit tests use the client's 10%, 25% and 2 s; encrypted scenarios cover a stronger and longer buff, weaker poison and a shortened cooldown. Unverified on desktop.

## Blocking (2026-12-11)

- Holding a GF defence skill blocks NPC attacks from up to 60° to each side of the front, or from every side when the skill authors `allDirection` or the attack is listed in `blockable_all_around.tsv`. A block that holds broadcasts `S_DEFEND_SUCCESS`.
- Catalog format 67: a blocked hit deals what exceeds the weapon's block value (passivity 109, scaled by abnormality effect 113), without push or abnormalities. Player attackers cost stamina instead (`combat/resources/block_costs.tsv`), and a hit the stamina cannot pay for comes through and takes all of it, without `S_DEFEND_SUCCESS`. It ends neither the block nor the skill (**Confirmed**); a held block ends when it cannot pay for its next interval. Without a block value the whole hit goes through and costs its damage in stamina. Allies struck by the same attack inside the block's zone take 30%; behind a Shield Wall they take nothing (`S_PROTECT`). An attack that ignores blocks ends a Shield Wall after being stopped once. The stamina rates, the ally share and the Shield Wall rule are curated; GF ships the block values, effects and zones.
- Catalog format 19: a held block spends its authored stamina each interval (Lancer Shield Defence 50 RE every 500 ms) and breaks when the pool cannot pay. Spending stamina holds regeneration for `stRecoveryDelay` (3 s on Lancer and Warrior skills, 1 s on Evasive Roll; `combat/resources/recovery_delays.tsv`), so a Lancer can block for about 15 s. A block lasts until it is released or its stamina runs out; other held skills still end after 8 s.
- NPC skills with `ignoreDefence` (5,605 attacks) and areas with `subIgnoreDefence` (841) pass through blocks. Skills with `afterDefenceSuccess="onlyAfter"` (146, Riposte and the Warrior follow-ups) need the block that stopped an attack to be still up; starting them ends it. A skill that blocks while it strikes opens them as well: Shield Counter after Onslaught, Wallop and Super Leap (**Confirmed**).
- **Skills that block while they strike or run** (`Defence@superArmor`, catalog format 146), from their start to their end, by the same rules as a block that is held up: Counter, Ground Pounder, Counterpunch, Divine Wrath, Rampage, Growing Fury and more of the Brawler, Onslaught, Wallop and Super Leap of the Lancer, Torrent of Blows and Blade Waltz of the Warrior. While Growing Fury lasts (abnormality 10153040, effect 283), all skills of the Brawler in category 9001 block. The 48 steps of Counter after Punch stop no attack of a player, under Growing Fury neither (`skills/blocks_monsters_only.tsv`; **Confirmed** as a rule, **Inferred** for GF, which does not ship the list). A weapon without a block value (75 of 765 of the Brawler) stops nothing: each hit does its full damage and costs as much Rage, and the skill goes on. The client marks one skill of the Reaper as well (150300), but only a button that plays another skill, so nothing changes for her.
- **Perfect blocks** (`skills/perfect_blocks.tsv`, curated): within half a second after the start for the Brawler, always for the striking blocks of the Warrior and the Lancer. They bring the Brawler 200 Rage. The targetings of type `super_armor_reflect` strike back at the attacker if it stands within 200 units (8 m in the text of the client); 14 large monsters may stand farther away (`npc/strike_back_allowance.tsv`). GF ships neither the times nor the allowances: **Inferred** that it keeps the known ones, also for skills only GF has. **Confirmed:** Rage and strike come for each blocked hit that would do damage, so an attack of three impacts brings them three times; a hit without damage brings neither. The strike reaches through walls, strikes nobody else and leaves the attacker to the strike of the skill itself. The second hits of One-Inch Punch follow it half a second later, around the attacker, as they follow its own strike. What strikes back is not struck back. Skill options lengthen the time (261), and Pugilism Mastery (92021) strengthens the strike by the physical amplification (**Inferred** from its text). A perfect block takes no less damage than another one.
- Unit tests cover which skills block, the two passivity types and the table. Encrypted scenarios let a Brawler block a wolf perfectly, strike it back and gain the buff, take a bite during Punch and block one under Growing Fury, and block a duelist with Ground Pounder but not with Counter. Others give a Brawler of level 65 Rage, compare the strike back with the strike of the skill and its second hits, lengthen the time and double the strike by passivities, strike a duelist back, let a skill go on without a block value, and open Shield Counter with Onslaught. Unverified on desktop, above all how a block during a strike looks. Not checked: each of the 268 skills one by one.
- Encrypted loopback covers the frontal block, hits from 75° and from behind, an attack blockable from behind, an unblockable hit, the follow-up gate, the stamina drain, leaking hits, a block without a value, one that cannot pay against a monster and in a duel, the ally share and the Shield Wall; desktop rendering is unverified. Not modelled: effects of abnormalities that a block triggers (181 to 184), the animation of a broken Shield Wall, forced monster attacks after repeated blocks.

## Party buffs, shields and changed bag slots (2026-12-11)

- Party members see each other's buffs (`S_PARTY_MEMBER_BUFF_UPDATE`). Shield abnormalities (type 227, catalog format 17) absorb NPC damage with `S_ABNORMALITY_DAMAGE_ABSORB`. Loot pickups highlight the changed bag slots (`S_INVEN_CHANGEDSLOT`). Encrypted loopback covers all three; desktop rendering is unverified.

## Native system messages and cooldown reset banner (2026-12-11)

- Server notices with a GF equivalent use `S_SYSTEM_MESSAGE` with the client's own `SMT_*` IDs, so the client localizes, styles and voices them. Passive cooldown resets also send `S_CREST_MESSAGE` type 6. Encrypted loopback covers both; the GF desktop rendering is unverified.

## Monster loot, motes and periodic abnormalities (2026-12-11)

- Monsters drop from configured loot bags (`assets/world/npc/loot`, `assets/world/loot`): each bag rolls its own chance, then one item by weight with an amount in range. `assets/world` stores 1,620 distinct item lists shared by 2,586 NPCs (about 295 KB instead of 1.15 MB). NPCs without a bag drop nothing; the formula gold and potion roll are gone.
- `IMMEDIATE` drops such as motes (`8000`–`8005`) never enter the bag. On pickup they apply their linked skill's effect from the GF DataCenter: `8001` heals 35% HP once, `8002` restores 8% MP every 2 s for 20 s, and `8004` is a resistance buff rather than a heal.
- Catalog format 16 exports periodic HP (type 51) and MP (type 52) effects as ticks with interval and flat or percent value; 1,676 GF abnormalities have one. Type 52 is MP, not HP damage as previously catalogued. Player abnormalities now apply these ticks, including a tick that falls on the end time; since format 62 they can kill (see Abnormality lifecycle).
- Encrypted loopback covers a bag drop, mote pickup, `S_ABNORMALITY_BEGIN`, the MP tick and `S_ABNORMALITY_END`. Desktop verification is open.

## Stepstone desktop retest (2026-12-08)

- The previous actor refresh cleared Sticky Grass icons in GF. The new in-place update still needs a desktop check (#7).
- Needle and Thread opened the native Combining items bar, awarded Patched Zo-Zo and advanced the quest (#8). The Tiaran Sapling arrow appeared after speaking to Glennock, and the watering interaction advanced to the next quest (#13). Both flows were observed in GF `115.02` from GM-prepared checkpoints.

## Party quest sharing (2026-12-08)

The Share action sends a chat offer to online members of the same party in the same world space. An offer is valid for 30 seconds. The acceptance flow checks the sender's active quest and the recipient's prerequisites, starts the quest at its first task, and refreshes the journal, starting items and quest markers. Three encrypted clients verified acceptance, refusal, replay rejection, party departure, and isolation from a nearby non-member. The native prompt and cancel packet layouts still need GF client evidence.

## Launcher catalog startup (2026-12-07)

- A custom Runtime catalog path starts the server with the selected directory. Automatic catalog preparation runs only for `data/game_data`.
- After the server has started, the launcher builds terrain, walls and NPC paths in the background, with progress, Stop and Continue. An interrupted build goes on with the next map. The set is installed before the next start of the server, and only a new client or format builds it again. Tested headless and with the command line tool on the real client; the launcher window is unverified on desktop.
- Launchers sharing one install serialize catalog generation. A failed replacement restores the prior catalog when possible, and a setup failure is displayed before starting the game server.

## Issue triage and reference parity fixes (2026-12-06)

- Catalog format 15 extracts skill `AutoLearn`, `Cost` and `PrevSkillId` metadata from `DefaultSkillSet` and `SkillGetConList`. Manual skills are no longer auto-granted on level-up, and `C_SKILL_LEARN_REQUEST` validates level/prerequisites and deducts authored copper costs atomically.
- `C_USE_ITEM` on mix items opens the native merge contract (type 33) directly without an env flag; quest gathering sends `S_UPDATE_QUEST`; `S_ITEMLIST` populates `BoundToPlayer` for soulbound items; `sync_quest_world` defers NPC spawning until `C_LOAD_TOPO_FIN` after quest teleports; `isObjectNpc` templates are excluded from `npcRandomMoves`; and marker `827:241` is restored for `59905` task 2.
- Desktop verification of the remaining issues includes confirming #11's equip sound against reference behavior.

## Combat and quest parity pass (2026-12-06)

- Catalog format 14 projects HP costs, hit cylinders and the geometry of authored attack areas. `assets/game/combat` supplies the action hit-immunity windows and effect 248 thresholds. The runtime applies these rules and resolves second-hit self effects from successful impacts.
- Territory transitions now synchronize scripted follow-up tasks. For Valorous Service (`59912`) restores its authored starting item and can resume the movie and item-use steps from saved progress.
- GF desktop verification remains open for ground guide facing, the Predator's telegraph edge, Evasive Roll, Combo Attack timing and the remaining `59912` interactions.

## Quest branches and revive cancellation

The regenerated GF `387463` catalog contains 84 branch tasks across 79 quests. NPC contact resolves weighted branches or displays the authored choices. SQLite remembers the terminal task, and turn-in uses that task's NPC and reward. The extractor withholds branches with missing or unsupported paths and gather-and-deliver quests without collection placements. The catalog passed checksum validation for all 28 tables, and the release server answered a headless status request.

The encrypted tests cover branch selection, counted gather delivery, item and skill conditions and the return to the death panel after declining revival. The repeat hunt limit is covered in storage tests. Desktop presentation remains open. [Protocol evidence](PROTOCOL.md#quest-branches-and-combat-follow-up)

The unpacked GF client confirms the air and periodic reaction position packet layouts and the grounded action stage built from a skill result. Accepting reaction positions still requires a server-issued reaction (see [Reactions of players](#reactions-of-players-2026-12-22) for the limits). The local catalog now includes 18,670 buff tooltip values, and the encrypted fixture verifies replies while the buff is active and silence after it expires. GF desktop rendering remains pending. [Protocol evidence](PROTOCOL.md#quest-branches-and-combat-follow-up)

## Combat AI, mana and objective updates

The world tables supply compatible normal-mode NPC attacks, including range rates, probabilities, cooldowns and supported combat-time and HP predicates, along with short-term triggers, linked works, scripted moves and zone event groups (5,529 events). The server runs these scenes per world space: the Argon Predator below 80% HP shows its warning, turns invincible, walks to the device point and summons the argon spike, and destroying the spike kills it (issue #27). Headless tests cover the scene, and with the GF catalog it ran over the encrypted transport from the warning to the end of the quest step: the spike pulls the player, stuns it for ten seconds and dies by itself. The trigger is 80% HP and waits for the end of the attack in progress, so the warning can appear at any lower value. The GF rendering of `S_DUNGEON_EVENT_MESSAGE` is unconfirmed.

Guards and quest companions placed as aggressive villagers (Emun and the Shadetree party, the Valkyon Federation Security soldiers) now attack hostile NPCs inside their view radius, and the monsters fight back; allies stop at 1 HP (issues #25, #31). A headless GF 115.02 test for #25 observed a positive `S_EACH_SKILL_RESULT` from Emun to the sentry the player hit, a further HP drop and continued aggro on the player. Confirmed quest steps and turn-ins send `S_SYSTEM_REWARD_MESSAGE` for money and XP (issue #18). Allied hits do 1 damage: the client data give their skills next to no power. An encrypted scenario covers an allied guard; desktop rendering is pending. The server runs class-specific `ManaPoint` rules and sends an incremental update for kill objectives. The native item-mix contract has encrypted server coverage. Client rendering for that contract, kill markers and the opt-in boss stack packet still needs a GF desktop session. [Protocol](PROTOCOL.md#quest-kill-updates-item-mixing-and-the-boss-counter)

## NPC encounters and compatibility

The world-content overlay now supplies new-character quest and movie rules and work-object headings. The checked-in opening rule is exercised by the encrypted onboarding test.

A two-client encrypted smoke with the real GF format 13 catalog verified that Argon Predator spawns after the configured delay for quest `59906` task 5 and stays absent from a separate task-4 instance.

The GF `115.02` runtime catalog uses format 13 and includes movement speeds, shared consumable cooldowns and item-mix timing. The server applies each authored NPC impact and instantiates configured quest stages in private spaces. The catalog passed validation against GF revision `387463` and the release server answered a headless status request. Desktop rendering and timing remain pending. [Protocol evidence](PROTOCOL.md#npc-encounters-and-damage-meter-compatibility-2026-12-04)

The generated [protocol coverage](../README.md#status) table reports implemented GF opcodes and known packet fields per system. The [opcode registry](OPCODE_REGISTRY.md) lists every opcode and unknown field.

## Stepstone skill and interaction follow-up

GF lists a 30-minute cooldown for Skirmish Running, a three-minute buff duration, and a +30 combat movement effect. The Rust cast applies that effect and leaves the target attack path unused. Warrior Evasive Roll uses 500 RE per cast with no individual cooldown. Rust now updates the resource bar and rejects a cast if RE is insufficient. The timing of RE recovery and Skirmish Running's knockdown interaction remain open.

The quest menu precedes the localized offer. The timed Needle and Thread transaction only credits the task after the progress interval and ownership checks. Tiaran's Root and Thorn Bush can remain as inactive scenery for the current visit after their objective completes. Caution and a movement path can be supplied through the local NPC overlay. The GF build still needs a desktop check for the specific icon shapes and overhead arrows.

Varkas `827:5019` is a level 2 standard enemy. GF supplies HP 1,008, attack 70 and defense 30. An encrypted native-catalog run confirmed the full HP in both spawn and target frames. A calculated critical from the reported level 3 Warrior can exceed the NPC's HP under the emulator's generic damage formula. Outgoing results report the HP actually lost. Native offensive and defensive scaling remains open. [Wire follow-up](PROTOCOL.md#stepstone-skill-and-interaction-follow-up)

## Rust combat stats, quest gates, and NPC behavior

Equipped attack and defense feed damage, while attack, defense, impact, balance, and item level feed the player stats packet. Eligible class passives supply movement speed to that packet. Numeric strings in GF passivity values are preserved. Supported glyph effects use skill categories to adjust cooldown and MP cost. Timed Power and Endurance affect damage while active. Damage conversion and unsupported effect conditions still require GF evidence.

The GF importer retains multiple completion prerequisites for 43 quests, including `340`, which requires `337` and `338`. Quest offers, direct acceptance, territory starts, and automatic follow-ups evaluate all declared requirements. The importer recognizes nine document tasks that require an owned item and leave it in the bag. An encrypted native-catalog session advanced `59909` from task 2 to task 3, rejected an invalid item instance, and ignored repeat use after the transition.

Idle ambient NPCs can follow native patrol waypoints. The same headless session observed movement from NPC `599:124`. Ordered, range-eligible attack priorities and health-based priority switches passed unit tests using configured rules. Desktop movement, native boss actions, and timed failure and reset behavior remain open. [Packet and behavior evidence](PROTOCOL.md#rust-gameplay-verification)

## Simulation research

The verified GF client inventory identifies cooked resource families and confirms a 200 ms requested timer in a locally rendered cooldown widget. The production Rust loopback baseline measures transport and movement forwarding with one and two encrypted clients. The synthetic combat fixture measures dispatch and HP updates in up to 32 private instances. It identifies the current 200 ms NPC loop as the main contributor to late NPC impacts in that workload. An NPC storage benchmark found ECS-style parallel vectors no faster than the current structs, and grouping players by space about 3× faster at 30,000 NPCs. After profiling, the NPC tick indexes players by zone and scans once per NPC: 1.1–1.2 ms per tick at 30,000 NPCs, down from 16–19 ms. Native client timing and denser workloads remain open. No scheduler has been selected, and an ECS is not planned. Level experience display, combat stance timeout, loot, HP regeneration, revival HP and the default NPC return distance follow the curated `WorldData` constants. MP rules and NPC speeds remain estimates. [Research notes and fixtures](SIMULATION_RESEARCH.md)

An opt-in NPC impact scheduler reduces overshoot in the same encrypted fixture while retaining periodic perception and chase. The 400 ms test at 32 private instances reduced p95 from 198.41–208.72 ms to 10.31–11.11 ms. [NPC impact prototype](SIMULATION_RESEARCH.md#npc-impact-deadline-prototype)

## Rust DataCenter extraction

The installed GF `115.02` DataCenter SHA-256 matched the verified target below. The full export of revision `387463` contains 651 distinct sheet names, 27,356 sheet occurrences, 15,969,023 element occurrences and 58,154,661 attributes. The aggregate totals include the root. Every unclassified attribute resolved to a string candidate in this file. The raw type codes are available for further interpretation.

Two selective exports of `EquipmentData` and `ItemData` produced identical files with the selection arguments reversed. Together they contain 22 sheet occurrences, 133,841 elements and 6,162,300 attributes, including the root. Synthetic tests verify duplicate occurrences, raw float bits, invalid UTF-16, unknown type codes and cycle rejection. [Extraction format](ARCHITECTURE.md#datacenter-extraction)

The Rust catalog generated from revision `387463` matches all 94,724 item level entries, 12,134 item cooldowns, 81,413 shared item categories and 2,575 class skill grants in the local schema 31 cache. The native category map covers 123,879 items. The level comparison includes 12,006 entries with a cooldown and no equipment template. Two generations of the three output files were byte-identical. [Runtime catalog generation](ARCHITECTURE.md#runtime-catalog-generation)

The combat projection matches all 46,660 player skill definitions, the base-rank index for 99 player templates and all 35,193 previously cached NPC attacks across 6,541 groups. The player comparison uses binary32 equality for floating-point values and treats absent and empty stage arrays equivalently, as the Rust loader does. Each prior NPC attack list matches the start of its corresponding Rust list. The Rust output retains another 34,989 eligible NPC attacks across 2,436 groups. Two runs produced byte-identical copies of all six catalog files. [Skill fields](ARCHITECTURE.md#runtime-catalog-generation)

The NPC projection of revision `387463` matches all 25,979 NPC template rows and 42,002 standard spawn rows in the local schema 31 cache, including order and serialized TSV values. All standard spawns reference exported templates. All 494 ambient entries match, including their packed headings and binary32 coordinates. The 56 ambient entries with patrol paths have matching patrol coordinates. Two runs produced byte-identical copies of all nine catalog files. [NPC projection](ARCHITECTURE.md#runtime-catalog-generation)

Before the native movement expansion, the quest projection matched the schema 31 cache for 2,591 quests, 7,094 tasks, 92 work objects, 157 quest collection templates and 1,022 teleport records. The comparison treated omitted legacy defaults and empty arrays equivalently and compared coordinates as binary32. That report listed 2,822 unsupported tasks in 1,619 quests. Two runs generated byte-identical copies of all 14 files. [Quest projection](ARCHITECTURE.md#runtime-catalog-generation)

The equipment and shop projection matches the schema 31 cache field by field and in order for 94,724 equipment rows and 1,337 products. Of those products, 536 come from VIPShop and 801 from the Dressing Room. Two runs generated byte-identical copies of all 16 files. A disposable Rust server served the 1,337 products and responded to category and item-ID filters using the generated catalog directly. [Equipment and shop data](ARCHITECTURE.md#runtime-catalog-generation)

The final 13 tables match the local schema 31 cache field by field and in order, including 81,413 item-use rows, 8,528 villager dialogues, 849 villager services, 2,743 achievements, 230 Pegasus routes and 11,045 abnormalities. Numeric comparisons use binary32 for float fields. The complete Rust export covered all 26 data tables of the retired C# exporter. Two Rust runs produced byte-identical copies of all 29 files. A disposable Rust server loaded the generated directory and served status and all 1,337 shop products. [Runtime catalog generation](ARCHITECTURE.md#runtime-catalog-generation)

The format 7 GF catalog verified all 28 table checksums and the unpacked extraction checksum. The audit listed 1,186 distinct unresolved references in the generated projection. The largest groups were 479 villager dialogue NPC references, 355 quest objective NPC references and 222 class skill grants lacking a matching player skill ID. Format 6 validation reported the same reference count. Independent hashes matched the manifest, and repeat generation and audit were byte-identical. Validation rejected a same-size edit, an incorrect source digest and a mismatched task count. [Catalog validation](ARCHITECTURE.md#catalog-validation)

The GF `387463` coverage report counted 4,272 supported quest task projections, 2,822 unsupported tasks and 222 missing player skill references. The full export compared with itself in 11.0 seconds and reported all 651 sheet names unchanged. Comparing the selective item and equipment export against the full image took 4.5 seconds and found both sheets identical. Coverage reporting took 1.1 seconds. These are single local Release run measurements. The two-revision synthetic test exercises sheet addition, removal, value changes and string address relocation. [Catalog validation](ARCHITECTURE.md#catalog-validation)

The Stepstone source audit verified the three configured work windows, teleport zones and client presentation scripts, and matched 24 configured NPC phase templates against GF revision `387463`. The raw work records omit their effect groups and the raw teleport rows omit coordinates and headings. Quest `59902` supplies the exact configured arrival coordinates in its next task. The corresponding `59910` tracker position differs from its configured arrival coordinates. The audited NPC rows omit the configured phase bounds and detection and leash values. Runtime rules stayed unchanged. [Stepstone source audit](PROTOCOL.md#stepstone-world-content-source-audit)

The field coverage report extended the GF `387463` inspection across the full extraction. The four appearance and hide fields are absent from all 25,979 NPC template rows. The 1,078 eligible teleport rows, including 56 repeated IDs, contain neither position nor heading. The 168 quest-owned work-object rows omit all work effect groups. The native work-object catalog contains 92 of those templates. An independent scan of the selective JSON extraction reproduced the raw counts. [Field coverage format](ARCHITECTURE.md#catalog-validation)

The format 2 report found 443 GF movement tasks with authored territory IDs. All 89 inspected movie bodies omit their movie ID and all 67 inspected teleport bodies omit their destination and heading. The tracker position is counted independently. An independent scan reproduced all three event counts. Among 46,660 player skills, 13,291 use fallback timings for every projected stage and 178 mix authored and fallback stage timings. All 165 projected projectiles use estimated range and radius. Among 70,182 native NPC attacks, 4,210 use the fallback first-hit delay and 420 use a fallback range. An independent catalog scan matched the projectile and first-hit fallback totals. [Field coverage format](ARCHITECTURE.md#catalog-validation)

The first native geography resolver projected 385 of the 443 GF movement tasks and preserved the existing `59904` polygon. Checking explicit channeling membership and Pegasus arrival evidence increased the count to 390. The 53 unresolved tasks consist of 41 tracker-zone conflicts, five missing territories, five absolute-height fences and two timed objectives. The combined quest inventory now lists 2,433 unsupported tasks. [Movement projection](ARCHITECTURE.md#runtime-catalog-generation)

During the port, the native Rust world-content importer and the retired C# importer produced equivalent values in all seven configuration sections using the same local XML inputs and GF revision `387463`. Both added 809 NPC phases, 6,959 perception profiles and 30 work effects, rejected 335 incompatible NPC phases and remapped one work task window. Comparison accounted for JSON casing, omitted defaults and binary32 values. Two Rust imports produced byte-identical JSON. A disposable Rust server loaded the generated overlay and advanced the Stepstone doll checkpoint over encrypted loopback. A synthetic CLI test verified atomic replacement, incompatible rule rejection, loading an imported fixed item grant and preservation of weighted outcomes. [World-content import](ARCHITECTURE.md#world-content-import)

The full GF XML export preserves the same inventory as JSON, including 651 sheet names and 15,969,023 element occurrences. A catalog compiled from the full XML extraction matches the catalog generated from the JSON extraction of the same image. The binary catalog is 88.5 MB and its JSON/TSV counterpart is 174.3 MB. Both encodings pass the same audit and all 28 file checksums. Parallel and serial catalog builds produce identical bytes, including the manifest. [Runtime catalog generation](ARCHITECTURE.md#runtime-catalog-generation)

The catalog now contains 111 work-object templates. Nineteen have a derived quest scope tied to a single supported task and preserve their authored placement and presentation fields. The audit reports 1,202 unresolved references. Of these, 1,175 targets are absent from the source sheets checked and 27 are present outside current projection rules. The 27 consist of 14 grants referring to two skill IDs under template `9999` and 13 references to three work-object templates. The attribute inventory reports all unclassified codes even when their values resolve to string candidates. [Catalog validation](ARCHITECTURE.md#catalog-validation)

NPC attack coverage now counts 69,762 authored scalar ranges, 411 derived from authored hit areas and nine fixed fallbacks. There are 4,210 derived first-hit delay fallbacks with no usable authored first-impact time. Runtime telemetry records both range and delay fallback use for catalog attacks. [Runtime fallback reporting](ARCHITECTURE.md#runtime-fallback-reporting)

## Rust port verification

Encrypted Rust tests exercised weighted work outcomes in shared and solo worlds. Repeated credits reuse living work NPCs at the same placement. The observer received the spawn and timed effect in the shared world, moved out of range and received no local refresh. Separate solo instances remained isolated. The selected no-effect probability was verified at its boundary. [Protocol evidence](PROTOCOL.md#npc-phases-and-work-object-effects)

Disposable encrypted runs used the GF `387463` catalog and an imported overlay. Work object `5` spawned NPC `16:1003` and advanced quest `1511`. Repeated isolated runs of work object `50616` observed NPC `182:6100` and abnormality `603101` as separate outcomes. Each trial persisted one credit toward the ten required by quest `51050`.

Two Release samples against GF revision `387463` produced median times of **0.434 s** to read, unpack and parse the image, **51.1 s** to write the full export, **5.43 s** to generate and hash the catalog and **0.428 s** to load it. Both samples used the same local input and scratch location. [Benchmark method](ARCHITECTURE.md#datacenter-benchmark)

Encrypted regression tests verify aggregation of player skill defaults, timing defaults for an NPC attack and a blocked quest teleport counted once per topology visit. An isolated encrypted Stepstone checkpoint with the verified GF catalog and repository world configuration advanced quest `59902` from task 9 to task 10, entered zone `9827` and retained heading `1234`. The report recorded one `retained_heading` use for work object `81813` and teleport `5990200`. The same client provoked NPC `827:5017` and observed its skill `1106` in `S_ACTION_STAGE`. The report recorded one `estimated_damage` use for that skill. [Report format](ARCHITECTURE.md#runtime-fallback-reporting)

The GF DataCenter contains presentation timelines for all three configured Stepstone departure scripts. The server schedules the topology load after the script delay. With GF catalog format 43, the Shadetree event arrow stayed visible after task 2 of quest 59905. The per-viewer phase check now removes the arrow. The same test verifies marker removal for 59902 and 59910 (#42). The encrypted doll fixture covers both the permanent object and a terminal object that despawns. Visual playback in the GF desktop client remains open. [Stepstone source audit](PROTOCOL.md#stepstone-world-content-source-audit)

The Shadetree relog log identifies Argon Predator (`828:5000`) as the source of repeated 115 HP hits. NPC visibility now reaches the combat simulation after spawn frames have been written to the session. A desktop relog is still needed to verify rendering.

The session and HTTP reorganization passed 43 Rust tests. Coverage includes fragmented encrypted input during peer delivery, ordered quest item effects and catalog-independent onboarding. A headless HTTP check exercised status, shop HTML, catalog, invalid purchase and GM announcement responses.

The modularity refactor passed all 40 Rust tests. New regression coverage checks the status JSON fields and coordinate rounding, exact and multiple level thresholds, and parcel rollback and single payout after retry. The extracted GPUI views compile on Windows. Interactive verification of those views is pending.

The Rust storefront handler verified native type 9 contracts, mixed purchase and sale baskets, server pricing, no extra charge when repeating a commit against an empty basket, and rollback for stale sale slots, insufficient funds or a full inventory. It closes the contract when the character leaves the configured range. The checks use encrypted headless clients and disposable SQLite state.

Quest progression and enchanting persistence pass transactional regression tests. Catalog-driven health/mana potions, and companion registration through item use pass encrypted-client tests.

Encrypted Rust tests now also cover glyphs/crests (`C_CREST_APPLY`, `C_CREST_APPLY_LIST`, `C_CREST_DISAPPLY_ALL`), native mail/parcel UI (`C_LIST_PARCEL`, `C_SHOW_PARCEL_MESSAGE`, `C_RECV_PARCEL`, `C_DELETE_PARCEL`, `C_SET_SEND_PARCEL_ITEM`, `C_SEND_PARCEL`), web shop link (`C_SHOW_AWESOMIUMWEB_SHOP`), and "Unstuck" (`C_MAIN_MENU_COMMAND_EXEC`). `crates/server/src/status.rs` serves `/shop`, `/api/shop/catalog`, `/api/shop/buy`, and `/api/gm/command`. `crates/launcher` compiles on Windows with 1–4 client multiboxing, online player roster, GM Console, and log viewer. `crates/datacenter` provides `find-string`, `patch-datacenter`, and `restore-datacenter`. All 34 Rust workspace tests pass with zero Clippy warnings.

Encrypted Rust tests now also verify the full quest dialog and marker reconciliation lifecycle (available/active/turn-in markers via `S_SPAWN_NPC`, `S_QUEST_VILLAGER_INFO`, and `S_WORLD_QUEST_VILLAGER_INFO`, offer/visit/turn-in, class-filtered rewards, level-up, and auto-chained follow-ups), action combat and NPC simulation (skill cooldowns, MP cost, `C_SET_TARGET_INFO` -> `S_SHOW_HP`, damage, kill-quest progression, loot drop spawning and pickup, NPC respawn, aggressive NPC retaliation, player death and `C_REVIVE_NOW`), work objects -> movies (`C_END_MOVIE`) -> atomic quest teleports (`S_LOAD_TOPO`), and skill learning, mounts with combat auto-dismount, and timed abnormalities (`S_ABNORMALITY_BEGIN`/`REFRESH`/`END`). All 32 Rust workspace tests pass with zero Clippy warnings.

Encrypted Rust tests cover opening a configured merchant from its own NPC dialog, including rejection of stale choices and interaction outside its range. Configured gathering rejects foreign actor IDs, cancels on movement out of range, settles once, and restores a per-character cooldown on reconnect. A summoned companion follows its owner and is removed from peers on dismissal or lobby return. Territory quests honor prerequisites and explicit-start flags. Reach objectives credit entry into the configured polygon and persist step changes, item effects, and optional automatic completion. Rust source now implements quest offers, NPC visit/delivery credit, turn-in, reward preview, and transactional final rewards; that new path has passed `cargo check` but still needs encrypted and desktop verification.

Encrypted clients verified item list changes, foreign-tooltip rejection, swap and sort, equipment and item level, appearance updates to a peer, warehouse persistence on reconnect and stack deletion. A second flow verified the saved quest journal, completed missions, per-objective counts, tracker toggles, quest abandonment and preserved active/passive skill flags. Rust startup succeeded using either the installed DataCenter as a source of item and skill metadata or the normalized cache. Compared with the existing cache, direct extraction matched all 624 sampled skill-grant combinations and all 82,718 equipment levels present in both sources. The desktop client remains pending.

Two encrypted headless Rust clients verified reciprocal peer spawns, movement with heading, first-movement refresh, despawn, whisper delivery while a framed request was partially read, friend and block changes, invitation ownership, the party arbiter response, rosters, party chat and disconnect cleanup. A separate encrypted test verified peer and local-chat isolation in a configured solo zone and global chat across the same sessions. Desktop visual and gameplay verification remain pending.

During the port, an encrypted smoke with the retired C# test client verified Rust character selection, topology, spawn, movement restored after return to lobby, first and repeated section visits, account and character settings restored on re-entry, and local online counts during the visit. A managed Rust process exited cleanly on closure of its stdin pipe and retained the updated position. The GPUI launcher builds with the client executable picker and managed server controls. The desktop client comparison remains pending.

The Rust schema codecs passed 392 synthetic wire fixtures from the retired C# codecs, covering default and populated versions of all 196 shared packet definitions. The Rust DataCenter reader opened GF revision 387463 and enumerated 651 unique sheet names. SQLite lobby create and list passed the same interoperability smoke. The GPUI application builds on Windows. Desktop IPC and gameplay parity still need verification.

Rust incoming routes are declared in `crates/server/src/handlers.rs` through one registration macro. Each route binds the canonical opcode to a typed packet (or a raw marker for packets without a codec) and a handler group; a const assertion checks the opcode against `Packet::OPCODE`, and startup rejects duplicate group registrations. Rust formatting now uses only stable `rustfmt`.

## Verified Target Client

| Field | Value |
| :--- | :--- |
| Region / Build | Gameforge EU `115.02` (final official PC build, x64) |
| Executable | `Client\Binaries\TERA.exe` (PE32+ x64, 24,069,176 bytes, packed on disk) |
| `TERA.exe` SHA-256 | `9fe1a5d6e53a89cca11cb9ea8eb2378e89984edd202cd4ea7e5be0fa71534b95` |
| DataCenter | `Client\S1Game\S1Data\DataCenter_Final_EUR.dat` (64,141,378 bytes) |
| `DataCenter_Final_EUR.dat` SHA-256 | `8d08c8e2a8db146fea9ef2732ab8a48646b3ac836e81359b211a888c1409174e` |
| DataCenter Revision | `387463` (651 sheet types, 86 element segments, 286 attribute segments) |
| DataCenter AES-128-CFB Key | `3347A174F9040D4768A0B05558DC866B` |
| DataCenter AES-128-CFB IV | `E490562821AF3E1176C98D3CB9EC4601` |

## Component Status

| Component | Status | Notes |
| :--- | :--- | :--- |
| `tera-crypto` | Verified | SHA-0 matches FIPS 180 vectors; the Pike cipher matches known keystream vectors; bidirectional session crypto is tested. |
| `tera-launcher` | Verified (Build) | GPUI desktop launcher with editable server settings, latency probes, server control, a server options page, a GM command catalog grouped by the categories of `assets/gm`, multiboxing and logs, built on the shared `emu-launcher` kit. Desktop IPC and the new text inputs still need desktop verification. |
| `tera-server` | Verified (Headless) | Encrypted handshake, lobby, world entry, combat with the skill damage engine, quests, inventory and social systems over encrypted loopback. |
| `tera-datacenter` | Verified (Local Artifact) | Decrypts `DataCenter_Final_EUR.dat` v387463, extracts it losslessly and builds the runtime catalog (format 8). |
| `tera-database` | Verified (Unit + Headless) | SQLite persistence for characters, inventory, quests and services; class HP and MP come from `assets/game`. |
| `tera-protocol` | Verified (Unit + Live) | 2,156 GF `115.02` opcodes and schema-generated codecs. |
| World Session Lifecycle | Verified (Headless) | Single character reservation, visibility after topology acknowledgement, same-zone reload, position validation, lobby return, the place kept in the party, and disconnect persistence. |
| Gameplay Systems (Combat, Loot, Quests, Social) | Verified (Partial Headless) | Encrypted loopback tests cover damage, NPC chase, viewer-scoped death/respawn, player death and revive, equipment persistence, contested loot, objective-specific quest progression, and quest marker coordinates. Official-client gameplay verification is pending. |
| `tera-portal` | Scaffolded | Serves `/serverlist.xml` and `/health` on `http://127.0.0.1:8080`. |

## Gameplay Fidelity Audit

The audit compares emulator commit `62d640f` with the installed GF client and DataCenter. Both hashes matched the table above. A fresh export of DataCenter revision `387463` with cache schema 14 classified **2,822 of 7,094 tasks** as unsupported across 1,619 quests. That count measures the parser's coverage. Encrypted loopback verifies the simplified quest path, and the live desktop evidence covers the tutorial through `59902`. The quest, combat and service gaps below still apply after the party, visibility and critter updates in `1af4a4f`.

| Area | GF evidence | Emulator behavior at the audit baseline |
| :--- | :--- | :--- |
| Stepstone story progression | Quest `59906` declares a territory-entry start condition `828:82800128`, a separate movement objective `828:82800127`, then dialogue, kills, a movie, and a teleport. The client data identifies the task types and later tracker destination. The movie ID and exact arrival pose for these task effects still need GF confirmation. | Accepts a no-NPC follow-up on prerequisite completion. It advances all `Unsupported` tasks, including movement, movie, and teleport steps. Its travel fallback infers a destination from a later tracker position. Login quest synchronization can advance a step without applying the inferred travel. |
| Encounter scope | The catalog contains one boss placement (`828:5000`), seven `828:5006` placements, and ten `828:5011` placements in zone `9828`. Quest goals refer to these templates at different steps. | Loads these placements with the ordinary shared zone population. Players in the same zone share NPC state. The generic quest spawn fallback only adds templates missing from the static index and has no encounter wave or cleanup state. |
| Damage and NPC simulation | GF `SkillData` provides stages and targeting rows. The projectile start/end schemas are defined locally. | Uses every authored hit time and area of a skill, measured from where its root motion has carried it; repeats (`interval`, `until`) strike at each interval. Projectile hit reports are routed without a server-side launch record. NPCs aggro on hit, chase in straight lines, pick an attack skill at random, and use a common leash and respawn timer. |
| XP, rewards, and loot | GF `QuestCompensationData` includes reward groups for every quest in `59901`–`59906`, with two groups for `59904`. The catalog already reads NPC XP from `NpcData`. | Quest previews and completion use formula XP and gold. Level thresholds remain formula-based. Monster loot uses per-template bags, with pickup based on zone and range. |
| Player services | The GF registry maps merchant basket and commit requests, companion lifecycle requests, and equipment progression requests. GF DataCenter includes companion and equipment progression sheets. | The embedded web shop grants items locally, while native shop contracts stream empty catalogs. NPC merchant transactions, pets and partners, and broker transactions have no gameplay implementation. Revive supports type 0 in place. |

The [roadmap](../ROADMAP.md#phase-6--gameplay-fidelity) gives the implementation order. [Protocol evidence](PROTOCOL.md#gameplay-fidelity-evidence) records the current wire and test boundaries.

## Tutorial and Combat Follow-up

- Shadetree zone `9828` is a private instance for quest `59906`. The arrival from `59905` and an eligible reconnect both publish the first objective. The server advances the configured movement and staged combat objectives, then waits for movie `3002` to end before returning the player for the final reward. Headless checks cover entry and key transitions. Desktop boss choreography remains open.
- NPCs with a perception profile turn toward visible players in their alert cone. Aggressive NPCs can enter combat inside their view cone. The target receives add and remove notifications for the aggro indicator. Desktop presentation of the warning remains open.
- NPC chase uses extracted skill reach for attack selection. A headless run using the schema-30 GF catalog observed Varkas close the gap and apply damage. Target selection returned the full NPC HP values. Desktop verification of damage numbers and HP bars is pending.
- `To Stop the Ghilliedhus` (`59904`) awards XP and copper at the intermediate visit and a class weapon at final turn-in. A headless turn-in at Emun persisted the Sorcerer weapon. Emun's dialogue string still promises a horse.
- `For the Federation!` (`59911`) awards the Bay Gelding and Tulpar books and a Velika scroll. An encrypted loopback started from task 6 in Velika and verified the hand-in, SQLite inventory and replay behavior. Native Pegasus travel and the task 3 movie remain open on the continuous Stepstone route. [Protocol evidence](PROTOCOL.md#gameplay-fidelity-evidence)
- Cache schema 31 keeps GF extraction independent of server world content. The configuration supplies NPC phases, fallback placements, visual contact aliases, teleport links, and work effects. A local import added 809 compatible NPC phases and 30 work definitions to the checked-in defaults. It skipped 338 NPC phase records with missing or incompatible GF references. [Protocol evidence](PROTOCOL.md#npc-phases-and-work-object-effects)

## Configurable Gameplay Runtime

- Original quest definitions can use territory triggers, acknowledgement-gated movies, durable teleport steps, and private encounters with delayed spawns and phase cleanup. Unknown steps remain active. The shipped GF data still needs confirmed effect parameters for the later Stepstone quests.
- Player and NPC skills resolve separate hit timings and areas. Configured player skills can share cooldowns, launch server-resolved projectiles, and set damage and critical behavior. NPCs can use configured perception, leash, respawn and attack rules, plus top-down obstacle navigation.
- The runtime reads GF normal and class-filtered quest compensation groups. Stage and final rewards commit with quest and inventory changes. Local rules can set XP requirements, loot tables, pickup reservations, and nearby party credit.
- The schema-15 export and reload verified 1,688 normal reward groups and multiple impact times for 15,374 player skill rows and 13,421 NPC skill rows in the local GF DataCenter.
- Configured gathering, crafting, merchant, companion, revive, vault and broker flows use the [local rules and commands](ARCHITECTURE.md#local-gameplay-rules). Native GF merchant, companion, crafting, storage and broker panels remain open for protocol and desktop verification.

## Earlier verification

Verification logs from the retired C# implementation (up to 2026-12-03) are kept in git history.
