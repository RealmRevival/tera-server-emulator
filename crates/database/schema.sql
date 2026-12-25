-- SPDX-License-Identifier: AGPL-3.0-only
CREATE TABLE IF NOT EXISTS inventory_items (
    db_id INTEGER PRIMARY KEY AUTOINCREMENT,
    character_id INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    container INTEGER NOT NULL DEFAULT 0,
    slot INTEGER NOT NULL,
    amount INTEGER NOT NULL DEFAULT 1,
    enchant INTEGER NOT NULL DEFAULT 0,
    soulbound INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS inventory_pockets (
    owner INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    filter INTEGER NOT NULL DEFAULT 0
);
-- The extra pockets of the bag, numbered from 1, and which items each asks for (0 for none). One
-- can be `earned`; the others were bought.
CREATE TABLE IF NOT EXISTS bag_pockets (
    owner INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    pocket INTEGER NOT NULL,
    filter INTEGER NOT NULL DEFAULT 0,
    earned INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(owner,pocket)
);
-- Characters whose owner has deleted them, and when they go for good.
CREATE TABLE IF NOT EXISTS character_deletions (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    asked_at INTEGER NOT NULL,
    ends_at INTEGER NOT NULL
);
-- What characters wrote on the notice boards. The name stays when the character is deleted.
CREATE TABLE IF NOT EXISTS board_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    board INTEGER NOT NULL,
    author INTEGER NOT NULL,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    written_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_board_messages ON board_messages(board, id);
CREATE INDEX IF NOT EXISTS idx_board_authors ON board_messages(author, board);
CREATE TABLE IF NOT EXISTS pocket_names (
    owner INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    pocket INTEGER NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY(owner,pocket)
);
-- Finished trades between two players. A side is 0 once its character is deleted.
CREATE TABLE IF NOT EXISTS trades (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    requester INTEGER NOT NULL,
    requester_name TEXT NOT NULL,
    recipient INTEGER NOT NULL,
    recipient_name TEXT NOT NULL,
    requester_money INTEGER NOT NULL,
    recipient_money INTEGER NOT NULL,
    traded_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_trades_requester ON trades(requester, id);
CREATE INDEX IF NOT EXISTS idx_trades_recipient ON trades(recipient, id);
CREATE INDEX IF NOT EXISTS idx_trades_age ON trades(traded_at);
CREATE TABLE IF NOT EXISTS trade_items (
    trade INTEGER NOT NULL REFERENCES trades(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    from_requester INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    instance INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    enchant INTEGER NOT NULL,
    masterwork INTEGER NOT NULL,
    unidentified INTEGER NOT NULL,
    PRIMARY KEY(trade,place)
);
CREATE TABLE IF NOT EXISTS inventory_sizes (
    owner INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    container INTEGER NOT NULL,
    slots INTEGER NOT NULL,
    gold_expansions INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(owner,container)
);
CREATE TABLE IF NOT EXISTS equipment_presets (
    owner INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    preset INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    instance INTEGER NOT NULL,
    PRIMARY KEY(owner,preset,slot)
);
CREATE TABLE IF NOT EXISTS equipment_wear (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    wear INTEGER NOT NULL CHECK(wear BETWEEN 1 AND 100)
);
CREATE TABLE IF NOT EXISTS item_upgrades (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    failure_bonus INTEGER NOT NULL DEFAULT 0 CHECK(failure_bonus BETWEEN 0 AND 10000),
    damaged INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS item_crystals (
    instance INTEGER NOT NULL REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    socket INTEGER NOT NULL CHECK(socket BETWEEN 0 AND 4),
    item_id INTEGER NOT NULL CHECK(item_id > 0),
    bound INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(instance,socket)
);
-- Sets 0 and 1 are rolled, set 2 holds merged lines.
CREATE TABLE IF NOT EXISTS item_options (
    instance INTEGER NOT NULL REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    set_index INTEGER NOT NULL CHECK(set_index BETWEEN 0 AND 2),
    line INTEGER NOT NULL,
    passivity INTEGER NOT NULL,
    PRIMARY KEY(instance,set_index,line)
);
-- What gear was before its last draw of options, and what the draw made of it: a player may take
-- it back once, as long as nothing else has changed the gear. Options are a list for each set.
CREATE TABLE IF NOT EXISTS item_last_draws (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    old_item INTEGER NOT NULL CHECK(old_item > 0),
    old_options TEXT NOT NULL,
    new_item INTEGER NOT NULL CHECK(new_item > 0),
    new_options TEXT NOT NULL
);
-- Storing, trading or sending the gear settles the draw. In the bag, its extra pockets or worn it
-- does not. Made anew each time, so that a database with an earlier form gets this one.
DROP TRIGGER IF EXISTS moved_gear_settles_its_draw;
CREATE TRIGGER moved_gear_settles_its_draw
AFTER UPDATE OF character_id, container ON inventory_items
WHEN NEW.character_id <> OLD.character_id OR NEW.container NOT IN (0, 14, 101, 107, 108)
BEGIN
    DELETE FROM item_last_draws WHERE instance = NEW.db_id;
END;
CREATE TABLE IF NOT EXISTS item_traits (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    active_set INTEGER NOT NULL DEFAULT 0 CHECK(active_set BETWEEN 0 AND 1),
    extra_sets INTEGER NOT NULL DEFAULT 0,
    unidentified INTEGER NOT NULL DEFAULT 0,
    masterwork INTEGER,
    bound_to INTEGER NOT NULL DEFAULT 0
);
-- The etching on a piece of gear, by its item, and when it ends in Unix seconds (NULL for good).
CREATE TABLE IF NOT EXISTS item_etchings (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    item_id INTEGER NOT NULL CHECK(item_id > 0),
    ends_at INTEGER
);
-- The colour of a dyed piece as packets have it, and when it came and ends in Unix seconds (NULL for
-- good).
CREATE TABLE IF NOT EXISTS item_dyes (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    colour INTEGER NOT NULL,
    began INTEGER NOT NULL,
    ends_at INTEGER
);
-- How a costume piece was fitted to its wearer: scale, three turns and three shifts, each as the
-- bits of a 32-bit float.
CREATE TABLE IF NOT EXISTS item_fittings (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    numbers TEXT NOT NULL
);
-- When an item ends, in Unix seconds. An item without a row lasts for good.
CREATE TABLE IF NOT EXISTS item_ends (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    ends_at INTEGER NOT NULL
);
-- Items that have ended. They belong to nobody (character 0) and wait here for a while, in case
-- the clock was wrong. `ran_at` is the running time of the server at which they came.
CREATE TABLE IF NOT EXISTS ended_items (
    instance INTEGER PRIMARY KEY REFERENCES inventory_items(db_id) ON DELETE CASCADE,
    owner INTEGER NOT NULL,
    ran_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ended_items_owner ON ended_items(owner);
-- The latest time the server knows of, in Unix seconds, the seconds it has run so far, and a later
-- time that the computer's clock claimed and no second start has confirmed.
CREATE TABLE IF NOT EXISTS server_time (
    id INTEGER PRIMARY KEY CHECK(id=1),
    seen_at INTEGER NOT NULL,
    ran INTEGER NOT NULL,
    claimed INTEGER
);
CREATE INDEX IF NOT EXISTS idx_inventory_char ON inventory_items(character_id, container, slot);
CREATE TABLE IF NOT EXISTS inventory_seeded (character_id INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS equipment_seeded (character_id INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS owned_companions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    template INTEGER NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    level INTEGER NOT NULL DEFAULT 1,
    exp INTEGER NOT NULL DEFAULT 0,
    energy INTEGER NOT NULL,
    fellowship INTEGER NOT NULL DEFAULT 1,
    expires_at INTEGER NOT NULL DEFAULT 0,
    slot_order INTEGER NOT NULL DEFAULT -1,
    active INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_companions_char ON owned_companions(character_id);
-- What the companions of a character use by themselves, for a kind (0 food, 1 potions): two items
-- and the percentage below which each is used.
CREATE TABLE IF NOT EXISTS character_companion_care (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    kind INTEGER NOT NULL,
    first_item INTEGER NOT NULL,
    first_percent INTEGER NOT NULL,
    second_item INTEGER NOT NULL,
    second_percent INTEGER NOT NULL,
    PRIMARY KEY (character_id, kind)
);
-- Abilities of companions that their owner has turned on.
CREATE TABLE IF NOT EXISTS companion_switches (
    companion_id INTEGER NOT NULL REFERENCES owned_companions(id) ON DELETE CASCADE,
    ability INTEGER NOT NULL,
    PRIMARY KEY (companion_id, ability)
);
-- What a companion wears. The item stays with its owner, in a container of its own.
CREATE TABLE IF NOT EXISTS companion_clothes (
    companion_id INTEGER PRIMARY KEY REFERENCES owned_companions(id) ON DELETE CASCADE,
    instance INTEGER NOT NULL UNIQUE REFERENCES inventory_items(db_id) ON DELETE CASCADE
);
-- The kind of companion as which a companion appears, if not as its own.
CREATE TABLE IF NOT EXISTS companion_looks (
    companion_id INTEGER PRIMARY KEY REFERENCES owned_companions(id) ON DELETE CASCADE,
    look INTEGER NOT NULL
);
-- What a companion can do, as ability IDs, once that is not what its kind can do at first.
CREATE TABLE IF NOT EXISTS companion_abilities (
    companion_id INTEGER PRIMARY KEY REFERENCES owned_companions(id) ON DELETE CASCADE,
    list TEXT NOT NULL
);
-- The gifts of a partner.
CREATE TABLE IF NOT EXISTS companion_gifts (
    companion_id INTEGER PRIMARY KEY REFERENCES owned_companions(id) ON DELETE CASCADE,
    list TEXT NOT NULL
);
-- Partners that are away: where, until when in Unix seconds, and what decides their reward.
CREATE TABLE IF NOT EXISTS companion_adventures (
    companion_id INTEGER PRIMARY KEY REFERENCES owned_companions(id) ON DELETE CASCADE,
    area INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    seed INTEGER NOT NULL
);
-- How many more companions a character can keep than at first.
CREATE TABLE IF NOT EXISTS companion_places (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    more INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_dungeon_entries (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    continent_id INTEGER NOT NULL,
    day INTEGER NOT NULL,
    entries INTEGER NOT NULL,
    PRIMARY KEY (character_id, continent_id)
);
-- Counted reports of Vanguard requests in the day and week with these numbers.
CREATE TABLE IF NOT EXISTS character_requests (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    day INTEGER NOT NULL,
    dungeons INTEGER NOT NULL DEFAULT 0,
    battlegrounds INTEGER NOT NULL DEFAULT 0,
    fields INTEGER NOT NULL DEFAULT 0,
    week INTEGER NOT NULL,
    week_reports INTEGER NOT NULL DEFAULT 0,
    bonus_paid INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS character_request_reports (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    quest_id INTEGER NOT NULL,
    day INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);
CREATE TABLE IF NOT EXISTS character_tracked_requests (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    quest_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);
CREATE TABLE IF NOT EXISTS character_reputations (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    reputation_id INTEGER NOT NULL,
    points INTEGER NOT NULL CHECK(points >= 0),
    PRIMARY KEY (character_id, reputation_id)
);
CREATE TABLE IF NOT EXISTS character_dungeon_clears (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    continent_id INTEGER NOT NULL,
    clears INTEGER NOT NULL,
    PRIMARY KEY (character_id, continent_id)
);
CREATE TABLE IF NOT EXISTS character_dungeon_returns (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    continent_id INTEGER NOT NULL,
    zone_id INTEGER NOT NULL,
    x REAL NOT NULL,
    y REAL NOT NULL,
    z REAL NOT NULL,
    heading INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_teleport_positions (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    zone_id INTEGER NOT NULL,
    x REAL NOT NULL,
    y REAL NOT NULL,
    z REAL NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (character_id, slot)
);
CREATE TABLE IF NOT EXISTS character_gathering (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    node_id INTEGER NOT NULL,
    ready_at INTEGER NOT NULL,
    PRIMARY KEY (character_id, node_id)
);
-- Offers of the trade broker, running or sold (`sold_at`) but not settled by both sides. The item
-- belongs to nobody (character 0) until it is handed over; what it is stays here for the lists.
CREATE TABLE IF NOT EXISTS broker_offers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    seller INTEGER NOT NULL,
    seller_name TEXT NOT NULL,
    instance INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    enchant INTEGER NOT NULL,
    masterwork INTEGER NOT NULL DEFAULT 0,
    price INTEGER NOT NULL,
    registered_at INTEGER NOT NULL,
    buyer INTEGER,
    paid INTEGER,
    sold_at INTEGER,
    seller_settled INTEGER NOT NULL DEFAULT 0,
    buyer_settled INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_broker_offers_seller ON broker_offers(seller, sold_at);
CREATE INDEX IF NOT EXISTS idx_broker_offers_buyer ON broker_offers(buyer);
CREATE INDEX IF NOT EXISTS idx_broker_offers_running ON broker_offers(item_id) WHERE sold_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_broker_offers_age ON broker_offers(registered_at) WHERE sold_at IS NULL;
-- Sales of the trade broker, for its list of past sales and the average price.
CREATE TABLE IF NOT EXISTS broker_history (
    id INTEGER PRIMARY KEY,
    seller INTEGER NOT NULL,
    seller_name TEXT NOT NULL,
    instance INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    enchant INTEGER NOT NULL,
    masterwork INTEGER NOT NULL,
    unidentified INTEGER NOT NULL,
    price INTEGER NOT NULL,
    sold_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_broker_history_item ON broker_history(item_id, sold_at);
CREATE INDEX IF NOT EXISTS idx_broker_history_age ON broker_history(sold_at);

CREATE TABLE IF NOT EXISTS character_enhancement_lines (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    class INTEGER NOT NULL,
    line INTEGER NOT NULL,
    effect INTEGER,
    innate INTEGER NOT NULL DEFAULT 0 CHECK (innate IN (0,1)),
    CHECK (effect IS NULL OR innate=0),
    PRIMARY KEY (character_id, class, line)
);

CREATE TABLE IF NOT EXISTS character_learned_skills (
    character_id INTEGER NOT NULL,
    skill_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, skill_id)
);
-- When a skill learned for some days ends, in Unix seconds.
CREATE TABLE IF NOT EXISTS skill_ends (
    character_id INTEGER NOT NULL,
    skill_id INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    PRIMARY KEY (character_id, skill_id),
    FOREIGN KEY (character_id, skill_id)
        REFERENCES character_learned_skills(character_id, skill_id) ON DELETE CASCADE
);
-- Skills that have ended, like `ended_items`.
CREATE TABLE IF NOT EXISTS ended_skills (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL,
    ends_at INTEGER NOT NULL,
    ran_at INTEGER NOT NULL,
    PRIMARY KEY (character_id, skill_id)
);
-- Skill polishing: total experience, and the level or options of each polishing.
CREATE TABLE IF NOT EXISTS character_polishing_exp (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    exp INTEGER NOT NULL CHECK(exp >= 0)
);
CREATE TABLE IF NOT EXISTS character_skill_polishing (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    polishing_id INTEGER NOT NULL,
    effect_id INTEGER NOT NULL,
    active INTEGER NOT NULL,
    PRIMARY KEY (character_id, polishing_id, effect_id)
);
CREATE TABLE IF NOT EXISTS character_client_settings (
    character_id INTEGER PRIMARY KEY,
    settings_blob BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS account_client_settings (
    account_name TEXT PRIMARY KEY,
    settings_blob BLOB NOT NULL
);
-- Settings that the client keeps on the server one by one: 1 windows, 2 chat, 10 to 12 how buffs
-- are shown. Each is stored as the answer to the client, which may be of an older layout.
CREATE TABLE IF NOT EXISTS account_client_options (
    account_name TEXT NOT NULL,
    kind INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (account_name, kind)
);
CREATE TABLE IF NOT EXISTS character_client_options (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    kind INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (character_id, kind)
);
CREATE TABLE IF NOT EXISTS character_active_crests (
    character_id INTEGER NOT NULL,
    crest_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, crest_id)
);
-- Glyphs that items have taught a character. Those of its level are not stored.
CREATE TABLE IF NOT EXISTS character_learned_crests (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    crest_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, crest_id)
);
-- Glyph points a character has beyond those of its level.
CREATE TABLE IF NOT EXISTS character_crest_points (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    points INTEGER NOT NULL
);
-- Enhancement points: total experience, points from items, the pages of perks a character owns and
-- the one in use, what its player saw last, and the experience of the day.
CREATE TABLE IF NOT EXISTS character_ep (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    exp INTEGER NOT NULL CHECK(exp >= 0),
    extra_points INTEGER NOT NULL,
    pages INTEGER NOT NULL,
    page INTEGER NOT NULL CHECK(page >= 0 AND page < pages),
    seen_level INTEGER NOT NULL,
    seen_points INTEGER NOT NULL,
    day INTEGER NOT NULL,
    gained INTEGER NOT NULL,
    saved INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_ep_perks (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    perk_id INTEGER NOT NULL,
    level INTEGER NOT NULL CHECK(level > 0),
    PRIMARY KEY (character_id, page, perk_id)
);
-- Cards. An account shares its collection, the number of presets, the points of failed fusions, the
-- chosen sets and the rewards it took; each character fills the presets for itself.
CREATE TABLE IF NOT EXISTS account_cards (
    account_name TEXT NOT NULL,
    card_id INTEGER NOT NULL,
    copies INTEGER NOT NULL CHECK(copies >= 0),
    PRIMARY KEY (account_name, card_id)
);
CREATE TABLE IF NOT EXISTS account_card_book (
    account_name TEXT PRIMARY KEY,
    presets INTEGER NOT NULL CHECK(presets > 0),
    mileage INTEGER NOT NULL CHECK(mileage >= 0)
);
CREATE TABLE IF NOT EXISTS account_card_sets (
    account_name TEXT NOT NULL,
    set_id INTEGER NOT NULL,
    PRIMARY KEY (account_name, set_id)
);
CREATE TABLE IF NOT EXISTS account_card_rewards (
    account_name TEXT NOT NULL,
    reward_id INTEGER NOT NULL,
    PRIMARY KEY (account_name, reward_id)
);
CREATE TABLE IF NOT EXISTS character_card_book (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    preset INTEGER NOT NULL CHECK(preset >= 0)
);
CREATE TABLE IF NOT EXISTS character_card_presets (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    preset INTEGER NOT NULL,
    place INTEGER NOT NULL,
    card_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, preset, card_id)
);
-- Tutorial tips a character asked not to see again (C_SIMPLE_TIP_DONT_REPEAT).
CREATE TABLE IF NOT EXISTS character_hidden_tips (
    character_id INTEGER NOT NULL,
    tip_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, tip_id)
);

CREATE TABLE IF NOT EXISTS character_visited_sections (
    character_id INTEGER NOT NULL,
    map_id INTEGER NOT NULL,
    guard_id INTEGER NOT NULL,
    section_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, map_id, guard_id, section_id)
);

CREATE TABLE IF NOT EXISTS characters (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_name TEXT NOT NULL,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    gender INTEGER NOT NULL,
    race INTEGER NOT NULL,
    class INTEGER NOT NULL,
    appearance BLOB NOT NULL,
    details BLOB NOT NULL,
    shape BLOB NOT NULL,
    appearance2 INTEGER NOT NULL DEFAULT 100,
    level INTEGER NOT NULL DEFAULT 1,
    exp INTEGER NOT NULL DEFAULT 0,
    hp INTEGER NOT NULL DEFAULT 5000,
    mp INTEGER NOT NULL DEFAULT 2000,
    money INTEGER NOT NULL DEFAULT 100000,
    world_id INTEGER NOT NULL DEFAULT 1,
    guard_id INTEGER NOT NULL DEFAULT 2,
    section_id INTEGER NOT NULL DEFAULT 8,
    zone_id INTEGER NOT NULL DEFAULT 5,
    x REAL NOT NULL DEFAULT 16260.0,
    y REAL NOT NULL DEFAULT 1253.0,
    z REAL NOT NULL DEFAULT -4410.0,
    heading INTEGER NOT NULL DEFAULT 0,
    lobby_slot INTEGER NOT NULL DEFAULT 1,
    last_logout_time INTEGER NOT NULL DEFAULT 0,
    created_at_unix INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_characters_account ON characters(account_name);

CREATE TABLE IF NOT EXISTS character_vaults (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    money INTEGER NOT NULL DEFAULT 0 CHECK(money >= 0)
);

CREATE TABLE IF NOT EXISTS character_friends (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    character_id INTEGER NOT NULL,
    friend_name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE(character_id, friend_name)
);
CREATE INDEX IF NOT EXISTS idx_friends_char ON character_friends(character_id);
-- Kind (0 friends, 1 the owner asked, 2 the owner was asked) and the owner's note. A friend
-- without a row is an accepted one without a note.
CREATE TABLE IF NOT EXISTS character_friend_details (
    friend_id INTEGER PRIMARY KEY REFERENCES character_friends(id) ON DELETE CASCADE,
    kind INTEGER NOT NULL DEFAULT 0,
    memo TEXT NOT NULL DEFAULT ''
);
-- Friend requests to one player on the last day the character asked them.
CREATE TABLE IF NOT EXISTS character_friend_asks (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    target_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    day INTEGER NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY(character_id, target_id)
);
CREATE TABLE IF NOT EXISTS character_friend_groups (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY(character_id, id)
);
CREATE TABLE IF NOT EXISTS character_friend_group_members (
    friend_id INTEGER PRIMARY KEY REFERENCES character_friends(id) ON DELETE CASCADE,
    character_id INTEGER NOT NULL,
    group_id INTEGER NOT NULL,
    FOREIGN KEY(character_id, group_id)
        REFERENCES character_friend_groups(character_id, id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS character_descriptions (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    text TEXT NOT NULL
);
-- What friends read about a character in the friends window.
CREATE TABLE IF NOT EXISTS character_introductions (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    text TEXT NOT NULL
);
-- Seconds in the world, counted at each logout.
CREATE TABLE IF NOT EXISTS character_play_time (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    seconds INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_blocked_users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    character_id INTEGER NOT NULL,
    blocked_name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE(character_id, blocked_name)
);
CREATE INDEX IF NOT EXISTS idx_blocked_char ON character_blocked_users(character_id);
CREATE TABLE IF NOT EXISTS character_blocked_user_memos (
    block_id INTEGER PRIMARY KEY REFERENCES character_blocked_users(id) ON DELETE CASCADE,
    memo TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS character_quests (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    step INTEGER NOT NULL DEFAULT 1,
    progress INTEGER NOT NULL DEFAULT 0,
    target_count INTEGER NOT NULL DEFAULT 3,
    completed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (character_id, quest_id)
);
-- Quests the player gave up, with the level and the day of that. They must not force themselves back.
CREATE TABLE IF NOT EXISTS character_abandoned_quests (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    quest_id INTEGER NOT NULL,
    level INTEGER NOT NULL,
    day INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);
CREATE TABLE IF NOT EXISTS character_hidden_quests (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);

CREATE TABLE IF NOT EXISTS quest_objective_progress (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    task_id INTEGER NOT NULL,
    objective_index INTEGER NOT NULL,
    progress INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id, task_id, objective_index)
);
CREATE TABLE IF NOT EXISTS quest_completion_times (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    completion_time INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);
-- Tradable items a quest gave when it began and that none of its tasks needs: once per character.
CREATE TABLE IF NOT EXISTS quest_gifts (
    owner INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    quest_id INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    PRIMARY KEY (owner, quest_id, item_id)
);
CREATE TABLE IF NOT EXISTS quest_terminal_tasks (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    task_id INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id),
    FOREIGN KEY (character_id, quest_id)
        REFERENCES character_quests (character_id, quest_id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS quest_repeat_counts (
    character_id INTEGER NOT NULL,
    quest_id INTEGER NOT NULL,
    repeats INTEGER NOT NULL,
    PRIMARY KEY (character_id, quest_id)
);
CREATE TABLE IF NOT EXISTS character_parcels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    character_id INTEGER NOT NULL,
    recipient TEXT NOT NULL,
    -- 0 for mail from the system; the recipient itself when its own items come back.
    sender_id INTEGER NOT NULL DEFAULT 0,
    sender TEXT NOT NULL,
    -- The sender still has it among the sent mails.
    sender_lists INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    money INTEGER NOT NULL DEFAULT 0,
    status INTEGER NOT NULL DEFAULT 0,
    was_read INTEGER NOT NULL DEFAULT 0,
    sent_at INTEGER NOT NULL
);
-- What was attached. While the contents wait, the instances lie in the recipient's mail container.
CREATE TABLE IF NOT EXISTS parcel_items (
    parcel INTEGER NOT NULL REFERENCES character_parcels(id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    instance INTEGER NOT NULL,
    item_id INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    enchant INTEGER NOT NULL,
    PRIMARY KEY (parcel, slot)
);
CREATE INDEX IF NOT EXISTS idx_parcels_char ON character_parcels(character_id);
CREATE INDEX IF NOT EXISTS idx_parcels_sender ON character_parcels(sender_id);
CREATE INDEX IF NOT EXISTS idx_parcels_sent ON character_parcels(sent_at);
CREATE TABLE IF NOT EXISTS character_achievement_events (
    character_id INTEGER NOT NULL,
    template_id INTEGER NOT NULL,
    param INTEGER NOT NULL,
    value INTEGER NOT NULL,
    PRIMARY KEY (character_id, template_id, param)
);
CREATE TABLE IF NOT EXISTS character_achievements (
    character_id INTEGER NOT NULL,
    achievement_id INTEGER NOT NULL,
    completion_time INTEGER NOT NULL,
    PRIMARY KEY (character_id, achievement_id)
);
CREATE TABLE IF NOT EXISTS character_titles (
    character_id INTEGER PRIMARY KEY,
    title INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_abnormalities (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    abnormality_id INTEGER NOT NULL,
    remaining_ms INTEGER NOT NULL,
    stacks INTEGER NOT NULL,
    saved_at INTEGER NOT NULL,
    PRIMARY KEY (character_id, abnormality_id)
);
-- A guild keeps its leader: the leader's character cannot be deleted.
CREATE TABLE IF NOT EXISTS guilds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    -- The name in lower case of any script; SQLite folds ASCII letters only.
    name_key TEXT NOT NULL UNIQUE,
    leader_id INTEGER NOT NULL UNIQUE REFERENCES characters(id),
    level INTEGER NOT NULL DEFAULT 1,
    exp INTEGER NOT NULL DEFAULT 0,
    funds INTEGER NOT NULL DEFAULT 0,
    announcement TEXT NOT NULL DEFAULT '',
    founded INTEGER NOT NULL
);
-- Rank 1 is the leader's, rank 2 the one new members get.
CREATE TABLE IF NOT EXISTS guild_ranks (
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    name TEXT NOT NULL,
    authority INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, id)
);
CREATE TABLE IF NOT EXISTS guild_members (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    rank_id INTEGER NOT NULL,
    FOREIGN KEY (guild_id, rank_id) REFERENCES guild_ranks(guild_id, id)
);
CREATE INDEX IF NOT EXISTS idx_guild_members ON guild_members(guild_id);
CREATE TABLE IF NOT EXISTS guild_invitations (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    inviter_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    PRIMARY KEY (character_id, guild_id)
);
-- When an invitation was sent. For those from before this table, time begins with the first start.
CREATE TABLE IF NOT EXISTS guild_invitation_times (
    character_id INTEGER NOT NULL,
    guild_id INTEGER NOT NULL,
    invited INTEGER NOT NULL,
    PRIMARY KEY (character_id, guild_id),
    FOREIGN KEY (character_id, guild_id)
        REFERENCES guild_invitations(character_id, guild_id) ON DELETE CASCADE
);
INSERT OR IGNORE INTO guild_invitation_times
    SELECT character_id, guild_id, CAST(strftime('%s', 'now') AS INTEGER) FROM guild_invitations;
-- What a guild tells players who look for one. Without a row it takes applications from everybody.
CREATE TABLE IF NOT EXISTS guild_recruiting (
    guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
    introduction TEXT NOT NULL DEFAULT '',
    play_style INTEGER NOT NULL DEFAULT 0,
    min_level INTEGER NOT NULL,
    max_level INTEGER NOT NULL,
    join_method INTEGER NOT NULL,
    changed INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS guild_applications (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    message TEXT NOT NULL,
    applied INTEGER NOT NULL,
    -- When the guild turned it down; it is over then, and only keeps the next one away.
    refused INTEGER,
    PRIMARY KEY (character_id, guild_id)
);
CREATE INDEX IF NOT EXISTS idx_guild_applications ON guild_applications(guild_id);
-- Players who look for a guild.
CREATE TABLE IF NOT EXISTS guild_adverts (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    message TEXT NOT NULL,
    size INTEGER NOT NULL,
    play_style INTEGER NOT NULL,
    registered INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_guild_adverts ON guild_adverts(registered);
-- What a member did for its guild. It ends with the membership.
CREATE TABLE IF NOT EXISTS guild_contributions (
    character_id INTEGER PRIMARY KEY REFERENCES guild_members(character_id) ON DELETE CASCADE,
    total INTEGER NOT NULL,
    -- Weeks since 1970 that begin on Mondays, and what the member did in this one.
    week INTEGER NOT NULL,
    weekly INTEGER NOT NULL
);
-- When a member joined; members from before this table have been there for long.
CREATE TABLE IF NOT EXISTS guild_joined (
    character_id INTEGER PRIMARY KEY REFERENCES guild_members(character_id) ON DELETE CASCADE,
    joined INTEGER NOT NULL
);
-- The guild quests that run, and how far they are.
CREATE TABLE IF NOT EXISTS guild_quests (
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    quest_id INTEGER NOT NULL,
    value INTEGER NOT NULL,
    accepted INTEGER NOT NULL,
    PRIMARY KEY (guild_id, quest_id)
);
CREATE INDEX IF NOT EXISTS idx_guild_quests ON guild_quests(quest_id, accepted);
-- The tokens from quests in the last week that brought any.
CREATE TABLE IF NOT EXISTS guild_tokens (
    guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
    week INTEGER NOT NULL,
    tokens INTEGER NOT NULL
);
-- The week in which a character last took each weekly reward, in whatever guild.
CREATE TABLE IF NOT EXISTS guild_rewards (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    step INTEGER NOT NULL,
    week INTEGER NOT NULL,
    PRIMARY KEY (character_id, step)
);
-- The money in the bank of a guild. Its items are in inventory_items, under the negative number of
-- the guild. Both stay when the guild ends, where nobody finds them any more.
CREATE TABLE IF NOT EXISTS guild_banks (
    guild_id INTEGER PRIMARY KEY,
    money INTEGER NOT NULL CHECK(money >= 0)
);
-- What members stored in the bank (3 items, 4 money) and took out of it (1 and 2).
CREATE TABLE IF NOT EXISTS guild_bank_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    at INTEGER NOT NULL,
    action INTEGER NOT NULL,
    who TEXT NOT NULL,
    item_id INTEGER NOT NULL,
    amount INTEGER NOT NULL,
    money INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_guild_bank_log ON guild_bank_log(guild_id, id);
-- When a guild last shared out its funds, in Unix seconds.
CREATE TABLE IF NOT EXISTS guild_incentives (
    guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
    paid_at INTEGER NOT NULL
);
-- What happened in a guild: the kind of the event, who did it, and whom or what it is about.
CREATE TABLE IF NOT EXISTS guild_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    at INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    who TEXT NOT NULL,
    first TEXT NOT NULL,
    second TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_guild_log ON guild_log(guild_id, id);
-- Wars between guilds. A side that stands by its declaration (`declared`, `answered`) pays for the
-- war every hour; `over` and `target_over` tell that it declared beyond its count of the week.
CREATE TABLE IF NOT EXISTS guild_wars (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    declarer_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    target_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    started INTEGER NOT NULL,
    upkeep_at INTEGER NOT NULL,
    declared INTEGER NOT NULL DEFAULT 1,
    answered INTEGER NOT NULL DEFAULT 0,
    kills INTEGER NOT NULL DEFAULT 0,
    target_kills INTEGER NOT NULL DEFAULT 0,
    spent INTEGER NOT NULL DEFAULT 0,
    target_spent INTEGER NOT NULL DEFAULT 0,
    over INTEGER NOT NULL DEFAULT 0,
    target_over INTEGER NOT NULL DEFAULT 0,
    UNIQUE (declarer_id, target_id)
);
CREATE INDEX IF NOT EXISTS idx_guild_wars ON guild_wars(target_id);
-- Until when a guild cannot declare war on another one again.
CREATE TABLE IF NOT EXISTS guild_war_rests (
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    other_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    until INTEGER NOT NULL,
    PRIMARY KEY (guild_id, other_id)
);
-- Which guild declared a war, withdrew or surrendered, and to whom.
CREATE TABLE IF NOT EXISTS guild_war_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    other_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    kind INTEGER NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_guild_war_log ON guild_war_log(guild_id, at);
CREATE INDEX IF NOT EXISTS idx_guild_war_log_other ON guild_war_log(other_id);
-- The skills a guild learned, and the points each of them took.
CREATE TABLE IF NOT EXISTS guild_perks (
    guild_id INTEGER NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    perk_id INTEGER NOT NULL,
    points INTEGER NOT NULL,
    PRIMARY KEY (guild_id, perk_id)
);
-- The emblem of a guild. Without a picture it was taken away. Clients know a picture by a name
-- made of the guild and the time of the upload.
CREATE TABLE IF NOT EXISTS guild_emblems (
    guild_id INTEGER PRIMARY KEY REFERENCES guilds(id) ON DELETE CASCADE,
    picture BLOB,
    uploaded INTEGER NOT NULL
);
-- When a character last left a guild or was removed from one.
CREATE TABLE IF NOT EXISTS guild_departures (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    left_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS character_passivity_cooldowns (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    passivity_id INTEGER NOT NULL,
    remaining_ms INTEGER NOT NULL,
    PRIMARY KEY (character_id, passivity_id)
);
-- `charge` counts the used charges of a skill, the first to come back first.
CREATE TABLE IF NOT EXISTS character_skill_cooldowns (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    skill_id INTEGER NOT NULL,
    charge INTEGER NOT NULL,
    remaining_ms INTEGER NOT NULL,
    saved_at INTEGER NOT NULL,
    PRIMARY KEY (character_id, skill_id, charge)
);
-- Recipes a character has learned, when (Unix seconds), and whether it has marked them.
CREATE TABLE IF NOT EXISTS character_recipes (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    recipe_id INTEGER NOT NULL,
    learned_at INTEGER NOT NULL,
    marked INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (character_id, recipe_id)
);

CREATE TABLE IF NOT EXISTS character_professions (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    profession_id INTEGER NOT NULL,
    proficiency INTEGER NOT NULL,
    PRIMARY KEY (character_id, profession_id)
);

-- Professions above the first grade, and the points in each part of a running proficiency test.
CREATE TABLE IF NOT EXISTS character_profession_grades (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    profession_id INTEGER NOT NULL,
    grade INTEGER NOT NULL,
    PRIMARY KEY (character_id, profession_id)
);

CREATE TABLE IF NOT EXISTS character_profession_tests (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    profession_id INTEGER NOT NULL,
    part_id INTEGER NOT NULL,
    points INTEGER NOT NULL,
    PRIMARY KEY (character_id, profession_id, part_id)
);

-- Production points of an account and when they were last counted, in Unix seconds.
CREATE TABLE IF NOT EXISTS account_production (
    account_name TEXT PRIMARY KEY,
    points INTEGER NOT NULL,
    counted_at INTEGER NOT NULL
);

-- Points of Guardian Legion missions of an account, and the rewards it claimed on `day`.
CREATE TABLE IF NOT EXISTS account_guardian_points (
    account_name TEXT PRIMARY KEY,
    day INTEGER NOT NULL,
    points INTEGER NOT NULL,
    claimed INTEGER NOT NULL
);
-- The best time of a character in each ranked dungeon and season, in milliseconds. Both rankings,
-- of all and of a class, are read from an index.
CREATE TABLE IF NOT EXISTS dungeon_records (
    season INTEGER NOT NULL,
    continent_id INTEGER NOT NULL,
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    class INTEGER NOT NULL,
    time_ms INTEGER NOT NULL,
    set_at INTEGER NOT NULL,
    PRIMARY KEY (season, continent_id, character_id)
);
CREATE INDEX IF NOT EXISTS idx_dungeon_records_time
    ON dungeon_records(season, continent_id, time_ms, set_at, character_id);
CREATE INDEX IF NOT EXISTS idx_dungeon_records_class
    ON dungeon_records(season, continent_id, class, time_ms, set_at, character_id);
-- The running season of the leaderboards and when it began, in Unix seconds. One row.
CREATE TABLE IF NOT EXISTS leaderboard_season (
    only_row INTEGER PRIMARY KEY CHECK (only_row = 0),
    number INTEGER NOT NULL,
    began INTEGER NOT NULL
);
-- When an account was last in the world, and since when it has a gift for returning players waiting,
-- both in Unix seconds.
CREATE TABLE IF NOT EXISTS account_visits (
    account_name TEXT PRIMARY KEY,
    last_seen INTEGER NOT NULL,
    returned_at INTEGER
);
-- How many presents of the present round of accumulated logins an account has, and the day of the
-- last one.
CREATE TABLE IF NOT EXISTS account_login_rewards (
    account_name TEXT PRIMARY KEY,
    claimed INTEGER NOT NULL,
    last_day INTEGER NOT NULL
);

-- Adventure coins. Without a row a character has all its level holds. `since` is the time from
-- which on the next ones grow, `most` the maximum at that time.
CREATE TABLE IF NOT EXISTS character_coins (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    coins INTEGER NOT NULL,
    since INTEGER NOT NULL,
    most INTEGER NOT NULL
);
-- A new level fills the coins, whatever gave it. Those above the maximum stay.
CREATE TRIGGER IF NOT EXISTS level_fills_coins AFTER UPDATE OF level ON characters
WHEN NEW.level > OLD.level
BEGIN
    DELETE FROM character_coins WHERE character_id = NEW.id AND coins <= most;
END;
-- The dungeon runs a character is on or was on, by copy of the dungeon. Copies end with the
-- server; 0 stands for the next one, for a run that was paid and not cleared before a restart.
-- `paid_at` is a running time of the server, NULL before the payment. Nothing reads `left_at` any
-- more, but release 0.5.1 refuses a database without it.
CREATE TABLE IF NOT EXISTS character_dungeon_runs (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    continent_id INTEGER NOT NULL,
    copy INTEGER NOT NULL,
    paid_at INTEGER,
    cleared INTEGER NOT NULL,
    left_at INTEGER,
    PRIMARY KEY (character_id, continent_id, copy)
);
-- The rating of a character in each battleground it has fought in.
CREATE TABLE IF NOT EXISTS battleground_ratings (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    battleground INTEGER NOT NULL,
    rating INTEGER NOT NULL,
    PRIMARY KEY (character_id, battleground)
);
-- How often a character has been paid today for a small match against somebody of an account.
CREATE TABLE IF NOT EXISTS battleground_meetings (
    character_id INTEGER NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
    opponent_account TEXT NOT NULL,
    day INTEGER NOT NULL,
    paid INTEGER NOT NULL,
    PRIMARY KEY (character_id, opponent_account)
);
-- Experience that waits for a character that rested in a town, and until when its time away has
-- been counted.
CREATE TABLE IF NOT EXISTS character_rest (
    character_id INTEGER PRIMARY KEY REFERENCES characters(id) ON DELETE CASCADE,
    points INTEGER NOT NULL,
    counted_until INTEGER NOT NULL
);
-- `inventory_pockets` knew only one pocket, which wanted a single kind of item.
INSERT OR IGNORE INTO bag_pockets(owner,pocket) SELECT owner,1 FROM inventory_pockets;
DELETE FROM inventory_pockets;
