# Changelog

All notable changes to the TERA emulator. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/). Releases stay alpha (`0.x.y-alpha`) until the roadmap's playable milestone; alpha releases are published as full GitHub releases, not pre-releases.

## [0.2.0-alpha] - 2026-12-13

The second alpha for Gameforge EU `115.02` x64 adds blocking, scripted boss phases, fighting allies and personal storage. The launcher rebuilds the default game catalog on first start after the update.

### Added
- Personal warehouse deposits, withdrawals, stack splitting and sorting. The storage panel still needs desktop testing.
- Gear presets, repair and crafting operations through the experimental `!gear` chat commands.
- Passive skills and equipment bonuses affect combat stats. Debuffs can change skill movement, cooldowns and available skills.
- Blocking with held defence skills: frontal NPC hits are stopped, blocks drain stamina while held and unlock their follow-up skills (Lancer, Warrior, Berserker, Brawler).
- Scripted boss phases from the historical AI and dungeon events: HP thresholds, warnings, summons, immunity buffs and linked attacks (for example the Argon Predator).
- Guards and quest companions fight nearby monsters.
- Historical monster loot tables, loot motes, periodic abnormality ticks, shield absorption and party buff updates.
- Monster XP restored from historical base values for templates the GF data leaves at zero.
- Quest sharing with party members, quest reward popups (money and XP) and the NPC menu reopening after a turn-in.
- Native system messages, ambient NPC speech balloons and server-driven projectiles for projectile skills.
- A project banner in chat on the first world entry (required attribution, see `NOTICE.md`).
- The launcher uses the client's own icon.

### Fixed
- Quest events commit rewards together and update individual journal entries. Branch choices persist across world stage changes.
- Interrupted travel preserves the saved destination and character vitals. Changing maps clears stale interactions and pending attacks.
- Repeated targeting slices no longer cause duplicate hits in Brawler combos.
- Skills learned at level-up or ranked up land on the hotbar; starting racial and class passives unlock automatically.
- Quest talk objectives count only when the conversation is confirmed; departure scenes keep their NPCs; gathering and turn-ins refresh changed bag slots.
- Combo chains, redirect buttons, class run speeds, NPC walk and run speeds, patrols and knock-ups follow the client data.
- The launcher recovers from a failed game data build and honours a custom game data path.
- A client closing mid-write no longer logs a server error.

### Known limitations
- Many quest task kinds the client data strips (escort, conditions, timers) are not modelled; some quests outside Stepstone Isle stall.
- Monster XP on the Stepstone route still falls short of the historical levels (issue #28).
- PvP damage and blocks against players are not implemented.

## [0.1.0-alpha.1] - 2026-12-05

First packaged alpha for the Gameforge EU `115.02` x64 client. It needs your own client installation; no game files are included.

### Added
- Installer (per user, no administrator rights) and portable package, with self-update from GitHub Releases in the launcher.
- First start builds the server's game data from your client's `DataCenter_Final_EUR.dat` (about 20 seconds) and rebuilds it when an update changes the catalog format.
- Login, lobby and character creation, world entry, movement, chat and multiple clients on one PC or a LAN.
- Combat with class skills, skill chains, projectiles, NPC AI, loot, death and revive.
- Quests with NPC menus, conversations, offers, turn-ins, branches, gathering, work objects, movies and teleports; the Stepstone Isle opening chain.
- Inventory, equipment, potions, merchants, bank, parcels, crests, enchanting, achievements and titles.
- GM commands (`!command` or `/@command`) and a GM console in the launcher.

### Known limitations
- Many quest task kinds the client data strips (escort, dungeon events, conditions) are not modelled; some quests outside Stepstone Isle stall.
- Adventure coins do not regenerate; nothing spends them yet.
- The launcher's News tab shows the Git history only in a source checkout.

[0.2.0-alpha]: https://github.com/RealmRevival/tera-server-emulator/releases/tag/v0.2.0-alpha
[0.1.0-alpha.1]: https://github.com/RealmRevival/tera-server-emulator/releases/tag/v0.1.0-alpha.1
