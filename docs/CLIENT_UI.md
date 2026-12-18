# First Login and Client Panels

These notes cover the Gameforge EU PC client `115.02`, paired with DataCenter revision `387463`. Community references explain what players should see. Packet logs, local DataCenter records, and loopback tests establish what this server sends and persists.

## Stepstone Isle and Tiaran's Bark

The opening quest, **To Help by Gathering**, asks the player to talk to Glennock, interact with Tiaran's Root, and return to Glennock with the sample. The first objective can advance during NPC contact. Once the root is available, move close to it and use the client interaction prompt. [TERA Wiki quest walkthrough](https://tera.fandom.com/wiki/Quest%3ATo_Help_by_Gathering)

The local DataCenter associates quest `59901`, task 2, with work-object template `81809`, three locations in zone 5, and a 1,000 ms preparation time. Its social motion `78` is the looping collection motion `Craft_energy`. The emulator starts and stops that motion during nearby interactions and persists task 3 when collection succeeds. The task names the sample through a quest flag string and supplies an icon. The emulator holds the sample in quest state, publishes a quantity of one in the quest tracker, and reports collection in system chat. Contact with Glennock makes the quest ready for turn-in. The current step and sample quantity are restored on re-entry without a database reset.

The GF client opened Glennock's dialog and sent a 28-byte `C_DIALOG`. The local `S1UI_VillagerDialog.gpk` movie treats text after `#` as a keyboard shortcut and attempts to localize it. The server now uses titles from the client DataCenter in its buttons and checks the single prerequisite linking `59902` to `59901`. After the update, the GF desktop client used the corrected button flow to turn in `59901` and accept the next quest. The server recorded completion in SQLite and sent a level update and achievement `5991`. Encrypted loopback verifies the tracker count, motion, and per-NPC marker updates. The user reported missing overhead markers before the per-NPC route was deployed. The new rendering remains to be checked on the desktop. [Dialog definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_DIALOG.5.def) · [Marker evidence](PROTOCOL.md#skill-cooldowns-and-npc-quest-markers)

## Inventory and Starting Equipment

The wiki describes 40 bag slots for a fresh character. The emulator currently exposes its existing 72-slot bag, including any items already persisted in that range. A real client reported `0/0` while the old build was already sending three consumable stacks. The updated route sends `S_INVEN_USERDATA` and separate inventory and equipment snapshots. An explicit request echoes the request flag and returns the requested container. [TERA Wiki inventory](https://tera.fandom.com/wiki/Inventory) · [Inventory metadata](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_INVEN_USERDATA.2.def) · [Item list](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_ITEMLIST.7.def)

Fresh emulator characters receive consumables. Equipment already in SQLite is sent in the character's login appearance and equipment container. The original GF `115.02` class-specific starting kit remains unverified.

The single bag supports dragging to a free slot, swapping occupied slots, and applying the client's sort order. The GF desktop sent drag requests and received bag refreshes. Encrypted loopback confirmed the persisted order after reconnect. Item tooltip requests and secondary pockets remain open.

## Sticky Grass and the Sorrow Tree

NPC contacts use the installed client's localized quest and villager dialogue entries. Mission `59902` places Sticky Grass near Jerdan during the gathering task. Collecting it gives Sticky Grass and restores missing recipe ingredients from earlier saves. Use **Needle and Thread** to patch Zo-Zo, deliver the toy to Anya, then interact with the destination object. The GF desktop gathered the grass, used the item, turned in the mission, and arrived in zone `9827`. [Protocol evidence](PROTOCOL.md#npc-dialogue-collection-and-inventory-movement)

The later desktop report left both characters on saved task 8 with Patched Zo-Zo. The delivery now exposes the task's Anya variant on entry. Completed story missions are sent separately from the active tracker so saved completions can populate the journal. [Regression evidence](PROTOCOL.md#desktop-regression-evidence)

The next offer comes from NPC `827:105` near the arrival point. An encrypted run with the real catalog completed the next two missions, including their solo kills and the village territory. The desktop checks cover the dialog pages, inventory sort control, and the village tracker transition.

## Achievements, Calendar, and Shop

| Panel | Local server behavior |
| :--- | :--- |
| Achievements | Sends the catalog count for the character's class at world entry and on request. Supported single-quest completion conditions are reported with persisted completion times. The local DataCenter links achievement `5991` to quest `59901`. Other achievement conditions and reward claims are open work. [Achievement list definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_LOAD_ACHIEVEMENT_LIST.3.def) |
| Calendar | Returns the current UTC month's calendar weeks in `S_EVENT_GUIDE`. The local schedule has zero active events and zero attendance rewards. [Calendar definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_EVENT_GUIDE.4.def) |
| Web shop and account items | A verified GF click on **TERA Shop** sent `C_SHOW_AWESOMIUMWEB_SHOP` followed by web-counting telemetry. The local response points to `http://127.0.0.1:7802/shop?player=<CharacterName>`, serving an ES5/Awesomium-compatible shop UI backed by 1,337 curated GF `115.02` DataCenter items (`VIPShop` + `StyleShopItemList`). Claiming an item via `POST /api/shop/buy` delivers it directly to the online character's SQLite inventory and refreshes `S_ITEMLIST`. Coupon and claimable-item requests return empty lists. [Web-shop response](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_SHOW_AWESOMIUMWEB_SHOP.1.def) |
| Tikat Shop | Gameforge's native currency shop. The emulator supports the type-`63` contract and direct `C_REQUEST_INGAMESTORE_PRODUCT_LIST` requests. The catalog stream is empty. The GF `S1UI_InGameStore.gpk` movie has callbacks for category tabs, combo boxes, pages, item slots, and detail requests. [Native store wire layouts](PROTOCOL.md#native-store-wire-layouts) · [Tikat Shop behavior](https://tera.fandom.com/wiki/Tikat_Shop) |
| Dressing Room | The installed `S1UI_StyleShop.gpk` movie receives its show event from the native client and sends local preview actions. DataCenter has 1,248 entries in `StyleShopItemList`. The emulator responds to the type-`77` style contract with the default promotion state and an empty list of marked products. The GF menu and rendered previews still require a desktop check. [Dressing Room behavior](https://tera.fandom.com/wiki/Dressing_Room) · [Marked products definition](https://github.com/tera-toolbox/tera-data/blob/51fa2a45b57156c4a6d88d4215f9babe6b3e95c4/definitions/S_REQUEST_STYLE_SHOP_MARK_PRODUCTLIST.1.def) |

## Retesting

Re-enter an existing character on the bark quest and check the sample counter before turning it in to Glennock. Quest `59902` gives a follow-up check at Anya, hunting zone `599`, template `122`. The first Tikat Shop trace confirmed the type-63 request and a 20-byte cancellation. Check panel rendering and record the Dressing Room activation separately.
