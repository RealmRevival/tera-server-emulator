# Roadmap

Open work for **tera-server-emulator** targeting **TERA Online PC (Gameforge EU `115.02` x64)**. Finished milestones are removed; [Status](docs/STATUS.md), the [session handoff](docs/SESSION_HANDOFF.md) and git history record them. The project is playable once a character can be controlled on the map with persistent state in the unmodified client.

## Priorities (audit of 2026-12-23)

Measured on a catalog built from the GF client (format 141) with the server's own rules applied. "Can be finished" means that the giver and every target are placed and every task has a kind the server runs; it does not replace a playthrough.

| Area | Measured | Gap |
| --- | --- | --- |
| Missions | All 147 of the main story run to their end in a test; 226 of all 269 can be finished taken alone | 43 stop, below. 70 more wait for the placeholder quests 9999 and 99999 ("Unavailable Quest"), so GF itself has closed them |
| Side quests | 1,658 of 2,322 can be finished taken alone | 664: a target (449) or the giver (170) stands nowhere, or a task has no known kind |
| Quest tasks | 6,849 of 7,094 have a kind | 245: conditions (78), Vanguard rewards (34), teleports (29), Dark Rifts (25), movies, minigames and others |
| Monsters | On the map 1,895 templates: 1,852 with XP, 1,752 with combat AI, 1,305 with loot. With events and dungeons 7,056: 7,013, at least 5,200 and 2,217 | Loot in dungeons, and AI at level 71 and up (at least 270 of 406) |
| Client requests | 281 routed, 7 in part | 511 missing, most in guilds (67), commerce (66), PvP and matching (65), items (63), GM commands (46), and pets and mounts (46) |
| Desktop checks | 0 of 98,798 marked in the [playtest register](docs/manual/README.md) | Apart from a few confirmed flows in [Status](docs/STATUS.md), such as Aldrey's shop, the results are headless |

### 1. Play the main story through

A test walks all 147 story quests through the server's own handlers (`the_main_story_can_be_played`). It finds no stop for any class ([details](docs/STATUS.md#the-main-story-walked-by-a-test-2026-12-23)).

- [ ] Find the ways the [check of ways](docs/STATUS.md#the-ways-of-the-main-story-2026-12-23) lacks, on the desktop: 3102/6, 4602/10, 5201/9, 5205/2, 5602/5 and the shafts of 3011.
- [ ] Players who run ahead to the last room of 9012 before task 8 of 4602 send Hasmina away and have to leave and come in again. Find out whether her exit has a condition.
- [ ] Simulate the fights of the story dungeons with one player of the fitting level in common gear; the walk wins every fight.
- [ ] Object NPCs whose repeated skill does damage (48 placed ones) stand still, and 33 repeat a skill the catalog does not have.
- [ ] Work object 76 (60416) spawns nothing: its distances are negative.
- [ ] Walk the chain on the desktop, first of all the mission dungeons 9823, 9822, 9818, 9821 and 9826: their entrances, the escorts and the timed hunts (17206, 17207, 18115, 4801).
- [ ] The client shows no remaining time for a timed task; the server only says so in chat. The field that carries it is unknown. A missed limit restarts the task instead of going back to an earlier one; `quest/return_tasks.tsv` names it for the quests of dungeons, but the script there has run already.
- [ ] Markers stay above NPCs already visited in a round of visits; the quest tracker drops them.
- [ ] The 43 missions still stopped: 25 class trainings and introductions of older characters without a giver (1301 to 1384), 6367 to 6369, 50540, 302601, the fishing missions 61903, 61907 and 61914, and ten events with minigames.

### 2. Prove it on the desktop

- [ ] Play one character from creation through Stepstone to Velika and mark the register. Nothing else tells whether the headless layouts are right: mail passed its tests while the client showed an empty mailbox.
- [ ] Then one session with two clients: party, looting, ready check, friends, trade, guild, duel and mail.
- [ ] Confirm on the current build that the ten reported issues are gone (#20, #24 to #27, #29, #30, #32, #33, #47) and close them. All were traced over the encrypted transport with the GF catalog on 2026-12-23; #26 is the authored effect and no fault.

### 3. Make group fights fair

- [ ] Player damage. No wrong factor was found: attack, Power, level gap, class ratio, passives, glyphs, Edge and critical hits follow their rules. Seconds to kill for a solo player with quest gear and glyphs, all classes but Lancer and Reaper, played by a simple bot from the front:

  | Level | Ordinary | Elite | Boss |
  |---|---|---|---|
  | 20 | 3 to 11 | 14 to 42 | 47 to about 120 |
  | 40 | 5 to 17 | 60 to 98 | 3 to 7 minutes |
  | 65 | 1 to 5 | 9 to 28 | 18 to 91 minutes (made for a party) |
  | 70, gear of the story alone | half a minute to 7 minutes | 1.5 to 20 minutes | - |
  | 70, Frost Flower from a quest at level 65 | 4 to 11 | 7 to 26 | 1 to 4 hours (made for a party) |
  | 70, Kaia's Soul +9 | 4 to 13 | 10 to 36 | 2 to 10 hours (made for a party) |

  The 21 million per second expected before came from the best parties on servers of 2019 and 2020 with unknown gear; for this version no such number is known. Their high critical shares agree with our formula. The last three rows are without EP. Quest gear is enough for the level 70 zones: "The Well-meaning Barakas" (50549) gives every class a full set at level 65.
- [ ] After that set nothing better can be had. It can be enchanted to +12 with what bosses drop and what mythical gear, crafted with Silmad's designs, gives when dismantled; the Development Merchant of Highwatch (183:2005) sells the lotus for it. Then: the mechanics of the Ice Thrones (3109, 3209), whose bosses only take their attacks in turn.

### 4. Close the economy loophole

- [ ] Measure the income from loot again: the Sea of Honor Voyage Map drops as rarely as it should since 2026-12-24, and class gear is new. Then decide on the Diamonds of bosses. `STATUS.md` compares them with the money of Vanguard requests.
- [ ] Decide whether called monsters should pay without limit, as they do in the original (Inferred for this version). Khemadia (507:1204) calls a device (507:9500) every 20 seconds below half of her HP, and each is worth 16,991,345 experience; 454:1000 and 754:1000 call 3.2 million for each cast, 450:1002 1.8 million every 45 seconds.
- [ ] The 10 gold of every new character: limit how often characters are created and deleted, or what they can send away at first.

### 5. Largest missing systems

- [ ] The bank on desktop: deposit the same item twice by right-click, take part of a stack out again. How many the original lets lie in one slot is unknown.
- [ ] Texts of the client on desktop: menus and quest titles with a German or French client, the timer of a quest with a time limit, a cleared dungeon. Then the category names of the in-game store.
- [ ] The trade broker on desktop: all four tabs with two characters, the fee in the question, the mail of an offer that ended.
- [ ] Item lifetimes on desktop: the time in the tooltip, an item that ends while worn, combining two, a riding skill for some days. Then end dates for the 759 event items, and a permanent book over a timed skill.
- [ ] Masterwork gear: the state per item exists, but nothing fills, sends or grants it.
- [ ] Ways into the dungeons outside the story: 25 Vanguard requests wait for them.
- [ ] Adventure coins on desktop: lobby, profile, a run, and the window for too few. The higher maximum of accounts with a benefit.
- [ ] Vanguard requests on desktop: the window, tracker, teleport, report and weekly bonus.
- [ ] The 12 glyphs that do nothing yet (`docs/STATUS.md`): thralls and totems, a perfect evasion.
- [ ] Cards on desktop: the book, a preset, a set, a reward, all three kinds of fusion and the mileage shop. A mount with a Shadmetal Ore card and a boost with an Electric Eel card. Then fragments of about forty monsters and dungeons whose chances are unknown (`docs/STATUS.md`).
- [ ] Mythic gear on desktop: find what opens the window (contract 104), then make one piece and compare the materials it lists.
- [ ] Converted gear, second option sets and merging on desktop: an amplifier on a belt, both bars, switching on worn gear, the merging window from the bag. Then moving enchantments and options between gear (contracts 106 and 113): the packets, and which gear, price and amount GF allowed.
- [ ] Glyphs on desktop: the window, sets, a glyph item, the notice after a level.
- [ ] Enhancement points on desktop: the window, a page, a reset item, the bar after a kill. Then the 12 effects of perks that do nothing yet, and auras that thralls carry (`docs/STATUS.md`).
- [ ] Mystery merchants: a stock that changes, and limits per account.
- [ ] Reputation shops on desktop: the dressing room, both windows of Highwatch, a second purchase, the button of the request window.
- [ ] Gathering on desktop: the nodes in the world, the bar, the points, two players at one node. Then proficiency, the buff after a pick, kits, and items that restore points.
- [ ] Crafting on desktop: a design, a series, an additive, walking away. Then the proficiency tests for grades 1 and 2 (they need fishing for two professions) and extraction.
- [ ] Ways to enchantment scrolls, which work but nobody can get: into dungeon 3035 ("Velik's Call", for characters that begin at a high level) and to the quests 55120 to 55131. Then the bar and the result on desktop.
- [ ] Cubes on desktop: buy a Warlord cube, put five pieces of jewellery in, watch the result, and close the window halfway; the window of a noctenium refiner. Then the chances of the 24 cubes with several lists (`docs/STATUS.md`).
- [ ] Boxes on desktop: the window with one and with several boxes, a full bag, a box without a window. Boxes without known chances (21 of quests, two others) and boxes with a choice stay shut; rare finds are not announced yet.
- [ ] What nothing can use yet and shops hold back: recipes, scrolls for gear nobody can get (`services/point_shops.tsv`).
- [ ] Who owns a kill, with two clients: one strikes a monster first, a stranger finishes it. Experience, loot and quest credit go to the first, less by what the stranger took.
- [x] Champions' Skyring (37, 38), the frame for all battlegrounds of rounds.
- [x] The shop for Bellicarium credits, watching the team when dead, and ratings.
- [ ] Battlegrounds on desktop: prompt, doors, clock, scoreboard, result, watching when dead, and the shop.
- [x] Shore Hold (30), the frame for battlegrounds with sites.
- [x] The monsters of Shore Hold, whose kills bring points.
- [ ] Joining a match under way.
- [ ] More battlegrounds: Gridiron, Fraywind Canyon, then Corsairs' Stronghold with its vehicles. Equalized gear opens Mark V (40). Then raids.
- [ ] Fishing on desktop: the bait switch, the charge and where the bait lands, both ways to catch a fish, a second player who watches. Then the mission "Let's Go Fishing" at level 68.
- [ ] The [Fishing] quests from 61902 on: they want dishes, so they wait for crafting. Besides, 61903 has a step without a known way on.
- [x] Quests that begin at once, whether or not they have a giver.
- [ ] The tasks that keep 50540, 61903, 210601 and 320501 from beginning by themselves; 61903 comes first, since eleven fishing quests wait behind it.
- [ ] The rest of companions, and the rest of guilds.

### 6. Effects that still do nothing

Ranked by what players would notice, with who carries them ([registry](docs/COMBAT_REGISTRY.md)). Counted are abnormalities or passivities that somebody can get.

- [ ] Noctenium: its bonus for charging beyond the full charge. PvP attack and defence as abnormality effects (168 and 108; Exarch's PvP Bolster, Battle Will).
- [ ] Frightened players (232): three debuffs of bosses, Fearsome Shout in duels. Reversed movement keys (213) and freezing (340) are left to the client, the server checks neither.
- [ ] Pledge of Protection of the Lancer (233): damage over time and duels, which are not shared yet.
- [ ] More damage from whoever gave the debuff (231): Mana Burst and the Curse of Kaprima, 16 debuffs of bosses. It needs the giver of a debuff on the player.
- [ ] Skill damage (22): Bloodshed of the Berserker, Egg Tteokguk, a weapon; the stat is known, what it multiplies is **Unknown**.
- [ ] Invisibility (254) and the end of a running skill (220): potions, Shrouded Escape, eight bosses. Together with being ignored (216).
- [ ] The chance for the Joy of Gathering (370: five Speedy Gathering buffs) and a scroll for gathering skills (31).
- [ ] Item experience (339, 25 scrolls): there is no item experience yet.
- [ ] Overcharge damage of the Berserker and the Archer (passivity 222: two class passives, three glyphs).
- [ ] Enchanting blessings (291) and stamina that does not fall (207).
- [ ] Something for each hit (161): Mangle of the Warrior and two items.
- [ ] Mechanics of bosses: 271, 295, 311 and airborne players (274), 5 to 15 debuffs each.
- [ ] The equipment lock (338, 51 buffs), whose effect is **Unknown**. Shove immunity (287, 55 buffs) guards only against being shoved along by a charge (**Inferred**), which the server does not do.
- [ ] Two options of skill polishing need 83 and 260.
- [x] Nothing to do for the server: 190, 244, 330 and 331 only change what the client shows (**Inferred**: no rule for them is known). For the size and shape of characters (192, 193), inner armour (265, 266) and wings (297) that is not looked into yet.

## Release and sessions

- [ ] On desktop, start with a database of v0.4.0-alpha: characters, gear, quests and mail should be there, and `tera.db.before-upgrade` beside it.
- [ ] Verify the installer and portable upgrades on Windows with both default and custom catalogs.
- [ ] Accounts have no password: whoever reaches the server can log in under any account name and use GM commands. The log and the launcher warn when the server is open to other computers. Fine on one PC and a trusted LAN; needed before anything wider.
- [ ] Check shop, gathering and conversation windows during same-zone travel in the GF client.
- [ ] Verify ordinary and interrupted party travel on two GF desktops, including reconnect during departure.
- [ ] Verify concurrent casts and travel during flight with two desktop clients.

## Stepstone desktop verification

Use the [manual regression checklist](docs/manual/Regressions/0001.md) to record desktop passes; only desktop testers mark checkboxes. The [playtest register](docs/manual/README.md) links each indexed name to the checklist, and [datasheet coverage](docs/DATASHEETS.md) lists review leads. See [protocol notes](docs/PROTOCOL.md).

- [ ] Routes in 801, 3901 and 4001 through choice, relog and final reward. Check remaining blocked paths against the loaded graph.
- [ ] The standalone journal information, recovery and rollback flows, independently of automatic starting-item recovery.
- [ ] Red markers on surviving Agitated Ghilliedhus right after the first kill in **To Protect the Sorrow Tree**, before the next NPC.
- [ ] **To Help by Gathering**: one 19 copper popup and one 198 XP popup matching the wallet and XP ledger; item-only turn-ins separately.
- [ ] The manual Learn button with a free shortcut slot and a rank upgrade; custom bindings survive relogging.
- [ ] **To Soothe a Crying Child** from the damaged doll through repair: one item notification per contact, only Sticky Grass at harvest.
- [ ] In-place collection updates (#7), Sticky Grass in its normal colour when picked at peace (#20), reward popups (#18), departures and pose (#21, #30, #32), speech and combat (#24–27, #31), the localized letter (#29), rescue visuals on a full playthrough (#33).
- [ ] Issue #28: configured base kill values (`progression/monster_exp.tsv`) predict 11,662 XP after Predator and 19,554 at Walgrey (levels 4 and 5). Capture the XP ledger and look for missing multipliers or reward sources before treating levels 5 and 7 as verified.
- [ ] Check Niyum's patrol after dismissing and completing a quest dialog mid-walk (#39). Record movement and animation separately.
- [ ] Issue #25: Guardian Emun visibly attacks the sentry beside him in the solo Shadetree scene. Headless tests cover the damage and that the sentry stays on the player.
- [ ] Issue #30: Bertell and the two soldiers beside him stay on acceptance and leave when the player reaches the first area.
- [ ] 2026-12-18 leads: Emun's Encouragement (`98270001`) run speed (bonus 190 = class 60 + authored 130); camera jumps on the 170/110 peace/combat speed switch after short fights.
- [ ] Quest NPCs come and go exactly when their task is done (1,075 rows of `npc/phases.tsv`): an NPC who moves on with a task is not gone while it lasts, and nobody stands in two places. On Stepstone Isle look at Anya and Emun in the woods of the arrival, Walgrey in the village and at the camp, and the camp after the World Tree.
- [ ] The battle of Shadetree (59906): one Argon Predator and one of each ally, also after a new login in the middle of it, and everything once more after giving the quest up inside and taking it again.
- [ ] "Cultists' Conspiracy" (706, level 21): mix five of the goods and hand them over; the tool is gone afterwards.
- [ ] The Bay Gelding and the Tulpar of 59911: their speed, and with the Tulpar take off, boost, run out of energy, glide, land, and get off in the air; also a long flight with boosts, a slope, and a fall that ends on a roof.
- [ ] A duel between groups with four players: the window with its slots, level and class, hostile names, the HP of the other team, and the result.
- [ ] A jump gear on the floating islands: the key shows, the flight looks right for the jumper and for others, and it walks on from the landing. A campfire: its look, the icon, cooldowns that run twice as fast.
- [ ] Measure the reports of shuttles and the places that come with a cast like all other ways, and check the height of players on foot.
- [ ] Hand in 59906 with a full bag: Walgrey stays, also after a new login, and pays once there is room.
- [ ] Packs of monsters beyond Velika stand around their spot, none in a wall or in the air.

## Behavior to verify in the GF desktop client

Everything below passes headless or encrypted loopback tests but has not been confirmed in an unmodified `TERA.exe`.

### Launcher, login and sessions

- [ ] Desktop IPC and the rest of the world bootstrap, including world reload and lobby return with two clients.
- [ ] Custom catalog startup and setup error feedback in the launcher; the server options page, GM console, macros and pins.
- [ ] The installer and the self-update flow of `tera-launcher`.
- [ ] Desktop check of that build: the row "Terrain and walls", Stop and Continue, and how the game runs meanwhile.

### Combat

- [ ] **Blocking** (Lancer Shield Defence first): a frontal hit plays the block reaction (`S_DEFEND_SUCCESS`) and only what exceeds the block value of the weapon gets through, without a push or debuff; a hit from more than 60° to the side or from behind lands; the RE bar drops about 100 per second while blocking, the block breaks at 0 RE after about 15 s, and RE regenerates again 3 s after release.
- [ ] **Blocks that protect others and break**: a player beside a blocking Lancer takes about a third of the same attack, one behind a Shield Wall takes nothing; in a duel a Warrior's or Lancer's block costs RE; without RE the blow comes through, and the block ends within half a second.
- [ ] **Motes of the Mystic**: Arun's Vitae and Arun's Tears put a mote ahead, farther the longer the key is held, 18 m at most. Walking over it heals and takes debuffs off, or gives MP; party members can take it for 45 seconds before anybody else.
- [ ] **Unblockable attacks**: monster skills flagged `ignoreDefence` (and areas with `subIgnoreDefence`) hurt through a held block.
- [ ] **Block follow-ups**: Riposte and the Warrior follow-ups are refused without a block and after letting go of it, and work once while the block that stopped a hit is still held. Berserker and Warrior blocks (no stamina cost) still hold.
- [ ] **Anger mode and aggro**: Stepstone monsters never show the enrage icon; a monster with an authored gauge enrages, runs faster and plays its anger works; boss side and rear works fire; a second player takes aggro only by out-damaging the bonus; rings lie under whom a boss hates and whom it picks, for the whole party.
- [ ] Held charge limits and the 60° block arc; Valkyrie runemarks (`S_WEAK_POINT`) and their detonation.
- [ ] Shield abnormalities show the absorb text and disappear when used up; party members see each other's buffs.
- [ ] **Abnormality lifecycle**: a stance change swaps both of its icons; a potion keeps its remaining time over a teleport and a relog; death removes ordinary buffs and keeps Adoration; stack counters show their number.
- [ ] Class combo chains, starting with the Warrior Scythe and the Brawler Quick Dash follow-ups. [Skill connections](docs/PROTOCOL.md#skill-connections-and-combo-chains-2026-12-04)
- [ ] Damage and critical numbers: 46 (92 critical) for a level 3 Warrior's first combo hit on Varkas, 59 for Varkas's basic attack.
- [ ] HP bars and boss gauges of bosses above 2,147,483,647 HP (982:3000 has 19.2 billion).
- [ ] Fireball, Backstep and Anya's Doll rendering; launch and hit timing, NPC HP bars, cooldown sweeps and passive labels.
- [ ] A knockdown by Varkas and its position reports, getting up with Retaliate and by moving, the death panel, revive and applied equipment.
- [ ] Combat stance: weapons draw when hit while idle or when a party member in the zone is hit, and sheathe after 15 s without PvE damage while kiting.
- [ ] NPC teleports before telegraphs (stage motion, `S_ACTION_STAGE.Dest`) and summoner adds (`dynamicSpawn`) that appear once and attack the summoner's target.
- [ ] Item level from `EquipmentItemLevelData` (a new Brawler shows 1.9).
- [ ] The cooldown reset banner (`S_CREST_MESSAGE`) and native system messages; a mote pickup and an MP-over-time tick.
- [ ] Inventory tooltips, hotbar item use, the learned Ride tab, starter weapon effects, combat hitboxes, monster telegraphs, the guide facing and telegraph edges.
- [ ] Skill learning prerequisites, class resources and effects, item eligibility and applied stats.

### Quests and world

- [ ] The continuous route through the later Stepstone quests to Velika, including the `59911` movie and Pegasus travel.
- [ ] Argon Predator (`828:5000`) appears before dealing damage after relogging during quest `59906`, task 5.
- [ ] Stepstone NPC and work-object icons, patrols, the recipe bar, the RE display and the Varkas HP bar; Zo-Zo, critter ground height and the saved toy delivery.
- [ ] Check arrow timing on desktop at 81818 and 81812 (#42).
- [ ] The private encounter spawn, announcement and despawn; the boss stack counter, the item-mix contract and the native type-33 opening payload; kill-marker removal.
- [ ] The Shadetree objective, NPC alert and aggro indicator, and the boss scene; the optional encounter device event.
- [ ] Work-object positioning and area effects; launch and hit timing of work-object effects.
- [ ] Branch choices, repeat turn-ins, counted gathers and condition feedback; the NPC menu reopening after a turn-in; completed story journal entries.
- [ ] The Add to Quest Tracker toggle and tracker persistence after quest updates and reconnect.
- [ ] The native quest share prompt and cancel layouts (the answer, `C_ANS_QUEST_SHARE`, is wired).
- [ ] NPC movement packets and patrols; the injured Deplen model on repeated approaches, the shared phase rules with Bertell and the Zo-Zo departure.

### Players, items and services

- [ ] Peer rendering in both clients, `S_SPAWN_USER`, the party panel, native party invitations and combat-driven party updates.
- [ ] Loot drops, pickup rights, the changed-slot highlight and the equip sound (issue #11).
- [ ] The mailbox: received and sent mails, a mail with text, money and items, taking the selected and all, the draft with its fee, the unread notice, and times and expiry as the client shows them; then `C_FINDNAME`.
- [ ] Lost quest items requested in the journal, with a free slot and with a full bag; then the 24 entries without a known amount or task and the offer to repeat a failed task (`C_ROLLBACK_QUEST`).
- [ ] Token shops: use an XX token and a class glyph token, buy twice in a row, and check the titles, the token count and the refusals (too few tokens, full bag). Then the merchants that take tokens (`services/merchant_token_shops.tsv`).
- [ ] Items that do not stack take one slot each, and stacks end at the client's size; then the same for merging stacks in the bank, and `ItemData@slotLimit`.
- [ ] Dialog rendering, overhead markers, inventory capacity, calendar, achievements and the offline shop entry point. See [First Login and Client Panels](docs/CLIENT_UI.md).
- [ ] Neophyte Resuscitation: die in Bastion of Lok, decline, wait for the second offer, get up, and look at price, elixir and remaining uses.
- [ ] Ace dungeons: the solo tab, an entry with one, two and random tasks, the window with hits, combo and time, the result with its grades, the leave button, the Ace Medal Shop.
- [ ] The leaderboard window: its tabs, a time after a clear, the class and season filters, the own place, and an empty battleground.
- [ ] The window of accumulated logins at login, its present in the mailbox, another login on the same day, a day that begins at 07:00 UTC while playing, and the page for players who return after 30 days.
- [ ] Reward-choice UI, XP thresholds, per-template loot rules and party credit.
- [ ] Copies of dungeons: two parties in the same dungeon who do not meet, "Reset all instances" alone and with the vote of a party, and the way out of a dungeon after leaving the party. Then join a party after paying alone, and look for the plants in 9920 before and after a reset.
- [ ] The companion window: adopting a store pet, the list, summoning, swapping and dismissing, its return after a map change and login, and the view from a second client. Then the switch for Auto-Loot, the energy that falls, and food by a right click.
- [ ] Clothes of partners: put a piece on a partner that is out by a right click and by dragging it into the window, agree to the question, look at it from a second client, and take it off again.
- [ ] The look of companions: use a Companion Appearance Change Voucher, choose two companions, and look at the result in the list, beside the player and from a second client.
- [ ] Fitting: wear a hat, open "Restyle Accessories" from the menu, move, turn and scale it, save, and look from a second client and after a new login.
- [ ] Hair coupons: use one that draws (`/@makeitem 99025`) and keep the old hair once and the new one once, one that lets you choose (`99037`), and look from a second client. Does the window close by itself?
- [ ] A new body: use an Appearance, a Gender and a Race Change Voucher (`/@makeitem 303`, `168012`, `168011`). Does the countdown stop, does the screen show the character with its gear, and does the client come back into the world after "OK" and after "Cancel"? Then close the client on the screen and log in again.
- [ ] Dyes: use a Red Dye from the Vanguard point shop on a worn costume, choose a colour, and look at it from a second client, in the tooltip and in the character list. Then a Mystery Dye and a Veteran Apothecary Dye.
- [ ] The vouchers for name, race and gender in the TERA Store under "Consumables": icon, text and purchase.
- [ ] A new name: use a Name Change Voucher from the TERA Store, try a name that somebody has, take a free one, and look at the name over the head from a second client, in its friends and block list, in the guild window, in the mail and at the broker.
- [ ] Growth of companions: feed items to a pet in the growth window, evolve one at level 10, combine two, promote a partner, move an ability and remove it, and change a gifted skill; see whether each window shows its result and can be used again after a refusal.
- [ ] Adventures: send a partner to an area, look at the time that is left after a new login, use a ticket, take the reward, and call one back.
- [ ] Emotes of costumes: wear a costume that has one, open the page for special emotes, play it, see it from a second client, and take the costume off.
- [ ] Companions beyond that: special storage, potions, eating by themselves, gathering and big fish, names, deleting, sorting and more storage; then bond skills and the effects of gifted skills.
- [ ] Changing the bank page (`C_VIEW_WARE` has no send counter, unlike `C_PUT_WARE_ITEM` and `C_GET_WARE_ITEM`).
- [ ] Put an ephemeral and a lasting etching on worn and on other gear: does the client ask first, and what do the tooltip and its time say?
- [ ] Combine 20 Dark Shard Weapon Feedstock with a Honed Dark Shard Cohesion Arcane: does the bar run, and does the client ask first?
- [ ] Sell loot and an enchanted weapon to a merchant: does the client show the same sum as the basket, and does it ask before the weapon and before gear with a crystal? If it does, gear with crystals can be sold.
- [ ] The merchant basket, crafting, equipment upgrade and vault panels.
- [ ] The exact sort order of the bank.
- [ ] Identify the three words in a populated Class Enhancement row and map line unlocks, selections and passive activation. Check Archer and Slayer at level 65 before enabling costs. Compare before and after quest completion, switching on a two-choice line, Innate Power across lines, and reconnecting. Confirm how the last three books are obtained.
- [ ] Dungeon bonuses on desktop: enter Bastion of Lok, as a rookie, alone and as a pair; look at the icons, the message about the rookie, one death, and the way out.
- [ ] The dungeon clear counts in the profile window (`S_DUNGEON_CLEAR_COUNT_LIST`) after clearing a dungeon.
- [ ] The looting window of a new party and after a change (does GF start with other values?), server rolls, and the rare-drop dice window (`S_ASK_BIDDING_RARE_ITEM`): roll, pass, timeout, waiting count and the winner's loot; `/roll` in party chat.
- [ ] The ready check with two clients: question, answers beside the members, result and timeout.
- [ ] Friend requests with two clients: the question window, accept, refuse, the note and a block.
- [ ] Guilds: the founding window and its question to the party, both window tabs, the guild finder with its filters and pages, the text and conditions of the guild, an advert of a player and an invitation from the list, an emblem (upload, over heads, in the lists, taken away, in the character list), a level and a skill, a quest with its tracker and reward, the log on the first tab, sharing out funds and the mails with them, the three skills with a button (the call to members, and the two that strengthen them), the bank with its tabs and log, an application with its question and message, the list of applicants, an invitation, guild chat, and guild names over characters.
- [ ] The death window names the region of the revive point, and reviving loads that place, in the open world and in dungeons.
- [ ] Quest plants and work objects answer from everywhere the client offers the action (70 and 100 units), also on slopes, and the gathering bar matches the 2 s to 15 s of the node.
- [ ] Mark a monster as the leader, then let a member join, change the map and come back: the mark is still over it.
- [ ] The window for another looting rule with two clients, a yes and a no, and the line in the chat when a party member receives an item.
- [ ] Raids: form one from the raid window, drag members between groups, give and take the right to invite from the menu over a name, invite a whole party with `/partyunitinvite`, and see buffs reach one's own group only.
- [ ] Votes with three clients: a kick asked by a member who does not lead, the leader ending the party, a no, 30 seconds of silence, and what each of them reads. Both windows close by themselves.
- [ ] An unanswered party invitation closes on both clients after 20 s.
- [ ] A party member who loses the connection shows as offline, the lead passes on, and after the login everybody sees it back.
- [ ] The party board (LFG): posting with `/lfg`, search, paging (the page request is read as zero-based), the party window and applications.
- [ ] Merchant goods from `VillagerMenu` -> `BuyList` (Aldrey `827:206` offers 12 items) and their prices.
- [ ] Skill advancement: gain experience, raise a level, unlock and change an option, and use a replaced skill.
- [ ] Riding skillbooks and mounting through `C_START_SKILL`; gathering XP popups.
- [ ] Native store item details, currency and purchase across the full 1,337-item catalog; Dressing Room activation and 3D preview (contract `77`).

## Combat and NPC behavior

- [ ] Allied villagers who can die (`NpcData@invincible="false"`, 1,837 kinds) and come back, instead of a floor of one HP for every villager. The soldiers `51:5011` and `51:5021` wait for it. **Inferred:** what they kill counts for no player.
- [ ] Remaining aggro rules: shared hate lists (`aggroShareGroupId`, semantics not yet traced), and territory sharing (`aggroSendToTerritory`, about 70 templates). Walls and hills hide players from NPCs. Party sharing is in place; `aggroIgnoreClanName` is unused.
- [ ] Remaining anger rules: the template abnormalities applied on entering and leaving anger mode and anger on counter-flee. `onChangeAngerMode` and party-death anger are in place.
- [ ] The remaining AI terms (63 of 90,005 works, 26 of them disabled with a bare `0`): `GetReactionGageRatio`, NPC skill-category selectors and reaction-gauge selectors; abnormality stacks for the `...AbnormalCount` selectors; the skill's minimum range for `PcTargetByDirectionEx`. Reaction selectors accept any reaction kind, since only push and air reactions are modelled.
- [ ] Remaining AI queries: territory queries. `IsHit` is inferred as "the last attack landed".
- [ ] Player-vs-player combat. Duels deal damage, with blocks and the `ignoreDefence` flag (3,604 catalog skills). Duels between groups work without bets. Open-world PK is missing.
- [ ] The monster answer to repeated blocks (forcing an attack after repeated blocks); implement it with GF evidence.
- [ ] Distance and length of knockdowns by grade (targets of level 6 to 25), motion 7 of NPC areas, slides on staggers (`MiniReactionPush`), a roll for air reactions, and glyphs that add a knockdown (passivity 190).
- [ ] Remaining per-skill abnormality conditions.
- [ ] Skill polishing: the 18 options with a missing effect (list in `docs/STATUS.md`) and experience bonuses (`SkillPolishingExp` events and abnormality type 47).
- [ ] Links of 22 abnormalities to a stat of the caster in periodic damage and healing, shields (227, 228) and damage multipliers (162); list in `docs/GF_115_DIFFERENCES.md`. The stats of a caster still around should count at every change of the holder's stats.
- [ ] Items that raise their own holder (`C_REVIVE_NOW` type 3), skills that take buffs off enemies, and the MP of the stages of other charges.
- [ ] AI for the bosses that have none (Kelsaik, Gardan, Lumikan, Hellen, Harnovog, Tormented Desolarus): they rotate through their avoidable attacks. The last one shares 14 skills with 759:1003, but three lack their shots and others ask for helpers his dungeon does not have, so he does not borrow that AI. GF names the steps and phases of their skills in `SkillData` (Gardan, Lumikan, Hellen). 3047:1000 and 3055:1000 borrow the AI of 427:2005.
- [ ] Lethal monster skills with an unknown target condition (`unknown` in `combat/npc/hp_changes.tsv`), among them those of Lumikan, Gardan, Harnovog, Desolarus and Hellen; they need GF evidence.
- [ ] Monster areas for everybody (`all`, `allExceptMe`) that strike the monster's own side without naming NPCs.
- [ ] Projectiles of 12 placed monster skills whose behaviour is unknown (`unknown` in `combat/npc/projectiles.tsv`), the strikes of stages that play several times (GF does not ship which), and the size of projectile areas of enlarged monsters.
- [ ] Pushes of about 430 skills of newer monsters whose direction is unknown.
- [x] Skills aimed at a place on the ground (Bombardment, Divine Wrath).
- [ ] Attacks that still hurt nobody: the bounces of Arc Bomb, and projectiles that follow others (`followed`, `condition_hit`).
- [ ] Charged shots start on the client's own request after `S_GRANT_SKILL`; the server still lets them go itself, without a crosshair.
- [ ] Walls that shelter from ordinary monster areas, and heights counted from the ground (GF ships neither flag; only the areas in `combat/npc/wide_areas.tsv` have them).
- [ ] PvP landing rates and `AbnormalityOnPvp` rows, once the PvP settings are modelled; shove immunity (287) and the equipment lock (338).
- [ ] Cancel conditions of abnormalities the server does not raise yet: HP shares, damage taken and party changes.
- [ ] `canHold` buffs that wait behind a stronger one of their kind, critical periodic damage, auras whose radius is unknown (226) and what changes a radius (314).
- [ ] The buffs that unlock the remaining locked skill categories (Spinning Counter, Counterpunch, the Valkyrie combos and others); those skills stay usable without them.
- [ ] AI works that start event groups: 1,009 groups wait for works the AI tables lack, and 2,784 kinds of event NPCs have no AI profile. Skills that start events (`skill_events.tsv`) lack 54 groups.
- [x] Works of the AI that bring a territory.
- [x] Objects that cast a skill when they die.
- [x] Monster skills that bring a territory (`DynamicSpawn`).
- [ ] Other villagers, chests, traps and barricades of ordinary dungeon territories (about 2,450 places).
- [ ] Spawn steps that send their NPCs at a target (`startAggro`, `targetNpcId`; 607 steps), and flocks (`Party@flock`).
- [ ] Remaining scripted-event triggers (`npcPartBreak`, `questFail`, `phaseInitialize`, two-gauge `ggt`/`glt` comparisons) and steps (guides, work-object spawns, console events, rank and timer UI, `npcAi`).
- [ ] Aggro-rank or skill-used target expressions in `ShorttermTarget` triggers.
- [ ] Logging out while dead: the character comes back alive with full HP where it died, which avoids the revival at the safe place. The death and the time left until the automatic revival are not saved.
- [ ] NPC fights beyond allies against monsters: monsters that start fights with allies, party orders (`Cooperation`), and ally death and respawn rules (allies stop at 1 HP for now).
- [ ] Places that do not fit the geometry (`geometry_report`): 127 monsters that cannot leave their spawn, revive point on 156, scroll point on 7011, arrivals on 13, 3, 7021, 2000 and 9507.
- [ ] Action-specific hit cylinders and the projection geometry of other skill categories (walk reachability, path graphs, object-NPC body collision, height snapping, the speed check and fall recall are in place).
- [x] Blocks by skills that strike (`Defence@superArmor`), and perfect blocks that strike back.
- [ ] What effect 184 does when its holder blocks, and the animation of a broken Shield Wall.
- [ ] Debuffs that skills name for players alone (`AbnormalityOnPvp`).
- [ ] Skills that follow faster after an overcharged one, and perfect charges of the Slayer.
- [ ] A free line before every attack of a monster, not only of those that shoot: whether walls shelter from the others too.
- [x] Weak points for the Archer (Find Weakness).
- [ ] The last strike of Binding Scythes, for which the hits of the Reaper on a chained target are counted (abnormality effect 174).
- [x] Motes of the Mystic (Arun's Vitae, Arun's Tears).
- [ ] What of each class does not work yet, by how much its players miss (levels in brackets):

  | Class | What is missing | Open question |
  | --- | --- | --- |
  | Berserker | Intimidation: three times the hatred, no pushes, stacks from blocks (65) | Which pushes still count |
  | Warrior, Lancer | What a block brings (182, 184): Defensive Stance II, Cross Parry, Thorn Shield | Order against perfect blocks |
  | Berserker, Archer | The bonus of an overcharge, with 14081, 16026 and three glyphs | Time and amount |
  | Valkyrie | Reclamation takes no marks from a living enemy (34) | |
  | Valkyrie | Ragnarok and Godsfall: 20% more range (259), effects 32 and 153 (58) | What 32 and 153 do |
  | Lancer | Divine Protection: its shield (337; 65) | Whether it stops lethal skills |
  | Archer, Reaper, Sorcerer | Feign Death, Shrouded Escape and Stone Skin do not end hatred (216) | Whether it returns |
  | Priest, Mystic | Summon: Group (22, 40) | Which zones refuse it |
  | Reaper, Gunner, Brawler | The rescue from a fatal hit once an hour (passivity 242) | What counts as fatal |
  | Berserker | Unbreakable does not keep one HP (275; 65) | |
  | Slayer, Berserker | Overcharge of Unsheathe (333), 10% more range of Unleash (259) | |
  | Lancer | Shield Counter comes back sooner with perfect blocks (318) | |
  | Sorcerer and others | Skills that draw less hatred (171) | |
  | Priest, Mystic | Plague of Exhaustion and Regression take no buffs off enemies | Which buffs may go |
- [ ] Weak points in duels, and the Archer passives 16090 to 16093 (Weakness Exploited), which nobody can learn yet.
- [x] Blocks by the punches of the Brawler, with perfect blocks (Concentrate, Pugilism Mastery).
- [x] Reclamation of the Valkyrie, skills that end hatred, Unbreakable and Summon: Group.
- [ ] Item options run headless; confirm the tooltip on desktop. Unidentified gear and the window that chooses options run headless too; confirm on desktop that a right click opens it, or players need "Identify all gear" or `/@identify_items` to wear that gear. Missing: a source of the item later choices cost (94412, "[Event] Special Companion Pass", an event currency), taking back a draw of a reroll token (contract 108, the tokens work headless), the second set (86, 87), merging (96), masterwork, the lines of the 234 items of `RandomEquipmentTemplate`, and passivity types 10 to 12, 14 to 16, 169, 213, 220, 226 and 232.
- [ ] Binding of gear runs headless; confirm the question and the bar on desktop. Missing: unbinding (contract 75).
- [ ] Crystals run headless; confirm attaching, taking out, binding and the loss on death on desktop. Missing: crystal effects 106 and 169, and crystal fusion (contract 70).
- [ ] Passivities of masterwork gear, once items carry them.
- [ ] The level gap of the critical chance for attacking monsters and between players, and the level compensation of some dungeons.
- [ ] Changes of a monster's maximum HP (type 1; no boss of GF uses them), and dungeon events of monster skills that only spawn, kill or move something (57).
- [x] Patterns of their own for enraged monsters.
- [ ] Gestures of monsters at the start and the end of their rage and at a change of target; abnormalities that end with either (six, Bahaar).
- [ ] Lift `held_back` from the immunity of Kartunan (47701000) once his helper has its territory (42700019).
- [ ] Leaps of monsters that are as long as the way to the target (`adjustAnimToTarget`) and those that do not end at it (`pushtarget`).
- [x] Monsters walk into the reach of the attack they chose, step back and move by their target.
- [x] Monsters answer players who only run.
- [ ] Eleven objects that kill in seconds (the fire behind the entrance of 3010, Pylon in 3007, Rotting Dead in 3008), six objects without a usable pattern (424:1506, 425:6011, 724:1506, 725:6011, 759:75941, 825:6011), and what fills the bar of the players in 9066.
- [ ] Bahaar (444 and 3037:1000 and 2000) plays no skill in the simulation: find who should give him the marks his works ask for.
- [ ] Rest of the monster AI: the counter of monsters after a block of their own (414:8000), works of several monsters together, and the 130 kinds whose fight is bound to the fence of their territory instead of a distance (3020, 3028, 425, 467).
- [ ] Physical and magical attack and defence of the bosses only GF has (no source).
- [ ] Masterwork stat bonuses (need state per item), and the base value record the client reads for Mahtnan and Frost Flower gear.
- [ ] Value 7 of the knockdown triggers (208) and the trigger 107 (hits taken).
- [ ] Validate damage formulas, rounding, per-NPC critical stats, effect stacking and further glyph and abnormality types against GF evidence. [Hardcoded value audit](docs/GENERALIZATION.md#hardcoded-value-audit-2026-12-03)

## Quests and world content

- [ ] Remaining quest task kinds: battleground wins (`전장승리`, 76 GF condition tasks, needs battlegrounds), Dark Rift (`검은틈Task`) and minigames. The other kinds run; what is left of them misses its data (see [Priorities](#1-play-the-main-story-through)).
- [ ] Guardian Legion missions: the four small, the two medium and the first flying one run with schedule, points, rewards and quests. Next the second flying one (7021 1: spy planes and portals), the large one (two of its bosses have no AI yet), more channels and the ranking.
- [ ] Quest givers and targets without a place in the world (664 side quests cannot be finished, most for this reason). Sort out first which belong to retired content.
- [ ] Territory-triggered acceptance, timed expiry and reset.
- [ ] Remaining movement tracker conflicts, missing territories, absolute-height fences and timed objectives.
- [ ] NPC phase records with missing or incompatible GF quest references, as their quests gain support.
- [ ] Source and projection gaps: shared work-object scopes, out-of-range player skill templates and unavailable combat parameters.

## Items, services and later systems

- [ ] Enchanting and repair (contracts 88 and 95) run headless; confirm the windows on desktop. Missing: costs and chances of enchant rows 1125 to 1136 and 1141 to 1144, and of 1103, 1106, 1109 and 1112 from +10 (no source), item experience, additives and protection items, enchant scrolls, the announcement of high enchants.
- [ ] Dismantling (contract 90) runs headless; confirm it on desktop, and refuse running players.
- [ ] Presets, binding and combining through the client's own requests (no stand-in remains since the custom chat commands were removed).
- [ ] The remaining GM commands by category (118 of 513 in scope; the NPC and inventory basics run), next character and quest tools.
- [ ] Raids (extending, places, the right to invite, merging) and party votes (kick, dismiss, looting rule, dungeon reset); the leader still decides alone.
- [ ] Party gold bidding for rare drops and the longer life of bind-on-pickup drops; every other looting option runs.
- [ ] The rest of guilds, in the order of what players notice (GF ships and shows all of it unless noted):
  - rally quests: six bosses at set hours for all guilds (`S_NOTIFY_GUILD_QUEST_URGENT`), and battleground quests once there are battlegrounds;
  - the ranking of guilds by level, a new name for a guild, and members' titles;
  - the shared guild dungeon with its leader board (about 20 opcodes; needs the dungeon itself), and guild towers of the siege.
  Founding, members, ranks, the announcement, chat, the guild finder, recruiting, applications, emblems, levels, passive skills, guild quests, the guild bank, the log, the distribution of funds and the skills a guild master uses run.
- [ ] Trade broker: price offers between two players who are online (`C_TRADE_BROKER_SUGGEST_DEAL`).
- [ ] Player trade: history (`C_SHOW_TRADE_LOG`, `C_SHOW_TRADE_ITEM`), locking offered items, time-limited items, refusing outlaws (the server has no outlaw state) and a desktop check of the whole window; trading items and money runs. Known race: a confirmation sent just before the other side's change arrives confirms the changed offer, because `C_TRADE_BAG_DONE` names no version of the offer.
- [ ] Matching window: the progress of a wait, the entrances of 3105, 3109 and 3209, dungeons that need a quest, and copies for parties that come through a portal; confirm the window on desktop.
- [ ] Party dungeons: weekly limits, clear rewards (`DungeonClearCompensation`) and the native clear notice (`S_DUNGEON_CLEAR`, no known layout); daily entry limits, level and item level checks and clear counts run.
- [ ] Restore the remaining gameplay tables stripped from the client DataCenter and register their paths in `crates/assets/src/tables.rs`.

## World and movement

- [ ] Desktop check of teleport scrolls (region question, cast, arrival); teleport wards, party and guild recalls and the Travel Journal are not modelled.
- [ ] Desktop check of the Village Atlas list and of "Unstuck" (question, countdown, the message in combat); the waiting time between two uses of "Unstuck" is unknown.
- [ ] Desktop check of Pegasus flights with a watching client (camera, map change, landing, user status 3), then NPCs below the flight path.
- [ ] Desktop check of NPC teleport lists and the camp window, including closing it without a choice (request unknown). Not modelled: menu entries that depend on a quest, festival destinations, "teleport and dungeon reset" and the near-town question.
- [ ] Desktop check of the saved position list and `/@summonParty`.
- [ ] Several channels per zone (one runs now).
- [ ] On desktop: open a pocket with ticket 99207 and see 16 slots; set its filter and pick up a fish; fill the bag and pick something up; wear gear and hand over a quest item out of a pocket; finish quest 2950 and find one more pocket.
- [ ] On desktop: a gear set in the window of the character, with a full bag too; the name of the pocket; the trade log of the menu and the enchantment of an item in it.
- [ ] On desktop: delete a character of level 40 or more, see the time that is left, take it back, and delete one below level 40.
- [ ] Rest on desktop: log out in Highwatch for half an hour, look at the character list and the bar of experience, and kill something.
- [ ] NPCs that heal, on desktop: the entries and the price at the healer of Highwatch (183:2016). Then the meaning of the fields of the client's own window (`S_VILLAGER_BUFF_INFO`).
- [ ] On desktop: the notice board of Highwatch (183:1049), reading, writing and a second message on the same day.
- [ ] Haggling with two clients: the button in the list of offers, the lines "Negotiate" and "Refuse" in the seller's chat, the question to the buyer, a new price, both yes, and the item and the money at the broker.
- [ ] With two clients: `/make`, `/chat`, `/password` and `/chatkick`, a private channel through a teleport, busy and offline in the friends window, blocking and unblocking, a megaphone (item 200861), and an application to a listed party that waits longer than 20 seconds.
- [ ] World objects: statues (no layout known; doors, shuttles, signs and jump gears run), the jump gears that scripts of dungeons bring, special movement (climbing walls from `ClimbingTerritory`, flight limits, fear moves, sticking, position swap, shield push, autopilot), NPC presentation (rotation, scale, mesh, part breaks, effects, sounds, territory steps, gauges), NPC interactions and the topology load progress (no layouts known for the last two).

## Engineering

- [ ] `ItemData@requiredClass` is stored twice in the catalog (`wearers` for gear, `class_masks` for looting); keep one.
- [ ] Port the encrypted combat-deadline benchmark client to Rust.
- [ ] Measure memory and tick times with many players online; without players the server takes half of what it did ([numbers](docs/STATUS.md#memory-of-the-server-2026-12-25)).
- [ ] Replace the remaining per-ID special cases following the [generalization plan](docs/GENERALIZATION.md).
- [ ] Measure GF desktop presentation and denser production workloads, compare simulation ownership and entity storage, and record the architecture decision. [Architecture gate](docs/SIMULATION_RESEARCH.md#timing-fixtures-for-the-architecture-decision)
