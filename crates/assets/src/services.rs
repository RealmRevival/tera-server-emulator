// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Entry rules of a dungeon continent (`services/dungeons.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DungeonRule {
    pub continent_id: i32,
    /// Entries a character gets per day; zero is unlimited.
    pub daily_limit: u32,
    pub min_level: i32,
    pub min_item_level: i32,
}

impl DungeonRule {
    /// Whether it asks for a level nobody reaches, which is how the client data closes a dungeon.
    pub fn is_closed(&self) -> bool {
        self.min_level > crate::max_level()
    }
}

/// Every dungeon with entry rules, by continent.
pub fn dungeon_rules() -> &'static [DungeonRule] {
    static TABLE: OnceLock<Vec<DungeonRule>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEONS)
            .map(|row| DungeonRule {
                continent_id: row.get(0),
                daily_limit: row.get(1),
                min_level: row.get(2),
                min_item_level: row.get(3),
            })
            .collect()
    })
}

/// From where players reach an NPC to talk to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TalkReach {
    /// Over the ground.
    pub distance: f32,
    /// Up or down.
    pub height: f32,
    /// The middle of it, seen from the place of the NPC.
    pub offset: [f32; 3],
}

/// How many seconds `item` lies on the ground, and how long only those who may have it can take
/// it. What binds to its finder lies longer and stays theirs (`services/drop_times.tsv`).
pub fn drop_times(item: u32, binds: bool) -> (f64, f64) {
    static TABLE: OnceLock<HashMap<u32, f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::DROP_TIMES);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    let (usual, reserved) = if binds {
        ("loot_despawn_bound_sec", "loot_ownership_bound_sec")
    } else {
        ("loot_despawn_sec", "loot_ownership_sec")
    };
    let lies = table.get(&item).copied();
    let lies = lies.unwrap_or_else(|| crate::constant(usual));
    (lies, crate::constant(reserved))
}

/// The reach of an NPC (`services/talk_reach.tsv`), which few have of their own.
pub fn talk_reach(hunting_zone: u16, template: u32) -> TalkReach {
    static TABLE: OnceLock<HashMap<(u16, u32), TalkReach>> = OnceLock::new();
    let usual = TalkReach {
        distance: crate::constant("interact_npc_distance") as f32,
        height: crate::constant("interact_height") as f32,
        offset: [0.0; 3],
    };
    let table = TABLE.get_or_init(|| {
        let or = |own: f32, usual: f32| if own > 0.0 { own } else { usual };
        rows(crate::tables::TALK_REACH)
            .map(|row| {
                let reach = TalkReach {
                    distance: or(row.get(2), usual.distance),
                    height: or(row.get(3), usual.height),
                    offset: [row.get(4), row.get(5), row.get(6)],
                };
                ((row.get(0), row.get(1)), reach)
            })
            .collect()
    });
    let own = table.get(&(hunting_zone, template));
    own.copied().unwrap_or(usual)
}

/// The entry rules of `continent_id`, if it is a dungeon with any.
pub fn dungeon_rule(continent_id: i32) -> Option<DungeonRule> {
    dungeon_rules()
        .iter()
        .find(|rule| rule.continent_id == continent_id)
        .copied()
}

/// What a boss drops besides its ordinary loot (`services/dungeon_loot.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DungeonLoot {
    pub hunting_zone_id: u16,
    pub template_id: u32,
    pub item_id: u32,
    /// How many times it is drawn. Each draw that wins lies on the ground by itself, so a party
    /// can share them.
    pub drops: u32,
    /// Chance of each draw, up to 1.
    pub chance: f64,
    pub min_amount: i32,
    pub max_amount: i32,
}

pub fn dungeon_loot() -> &'static [DungeonLoot] {
    static TABLE: OnceLock<Vec<DungeonLoot>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEON_LOOT)
            .map(|row| DungeonLoot {
                hunting_zone_id: row.get(0),
                template_id: row.get(1),
                item_id: row.get(2),
                drops: row.get(3),
                chance: row.get(4),
                min_amount: row.get(5),
                max_amount: row.get(6),
            })
            .collect()
    })
}

/// Whether a run in the dungeon `continent_id` is paid on entry instead of when its first fight
/// begins (`services/dungeons_paid_on_entry.tsv`).
pub fn pays_on_entry(continent_id: i32) -> bool {
    static TABLE: OnceLock<HashSet<i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::DUNGEONS_PAID_ON_ENTRY)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&continent_id)
}

/// The Vanguard requests of festivals, which are not handed out, with the festival their text
/// names (`services/festival_requests.tsv`).
pub fn festival_requests() -> &'static HashMap<i32, &'static str> {
    static TABLE: OnceLock<HashMap<i32, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::FESTIVAL_REQUESTS)
            .map(|row| (row.get(0), row.text(1)))
            .collect()
    })
}

/// Items the free store offers although the client's lists for it do not have them
/// (`services/store_additions.tsv`).
pub fn store_additions() -> impl Iterator<Item = u32> {
    rows(crate::tables::STORE_ADDITIONS).map(|row| row.get(0))
}

/// The adventure coins an item gives whose use plays the skill `skill`
/// (`services/adventure_coin_items.tsv`).
pub fn adventure_coin_skill(skill: i32) -> Option<i32> {
    static TABLE: OnceLock<HashMap<i32, i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ADVENTURE_COIN_ITEMS)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .get(&skill)
        .copied()
}

/// The chances of the goods one of which comes out of the box `item`, in the order in which the
/// client data lists them for these classes, races and genders (one bit each, 0 for all;
/// `services/box_chances.tsv`).
pub fn box_chances(item: u32, whom: [u32; 3]) -> Option<&'static [f64]> {
    type Chances = HashMap<(u32, [u32; 3]), Vec<f64>>;
    static TABLE: OnceLock<Chances> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::BOX_CHANCES)
            .map(|row| {
                let set = |column| match row.text(column) {
                    "-" => 0,
                    _ => 1 << row.get::<u32>(column),
                };
                let chances = row.text(4).split(',').map(|chance| {
                    let chance = chance.parse().ok();
                    chance.unwrap_or_else(|| panic!("box {}: invalid chance", row.text(0)))
                });
                ((row.get(0), [set(1), set(2), set(3)]), chances.collect())
            })
            .collect()
    });
    table.get(&(item, whom)).map(Vec::as_slice)
}

/// The abilities a companion has from the start (`services/companion_abilities.tsv`).
pub fn companion_abilities(companion: i32) -> &'static [i32] {
    static TABLE: OnceLock<HashMap<i32, Vec<i32>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::COMPANION_ABILITIES)
            .map(|row| {
                let abilities = row.text(1).split(',').map(|id| {
                    let id = id.parse().ok();
                    id.unwrap_or_else(|| panic!("companion {}: invalid ability", row.text(0)))
                });
                (row.get(0), abilities.collect())
            })
            .collect()
    });
    table.get(&companion).map_or(&[], Vec::as_slice)
}

/// The experience the food `item` gives a pet (`services/companion_foods.tsv`).
pub fn companion_food_experience(item: u32) -> i32 {
    static TABLE: OnceLock<HashMap<u32, i32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::COMPANION_FOODS);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&item).copied().unwrap_or_default()
}

/// What a partner comes with (`services/companion_gifts.tsv`).
struct PartnerKind {
    gifts: Vec<i32>,
    level: i32,
    learns: bool,
}

fn partner_kind(companion: i32) -> Option<&'static PartnerKind> {
    static TABLE: OnceLock<HashMap<i32, PartnerKind>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::COMPANION_GIFTS)
            .map(|row| {
                let gifts = row.text(1).split(',').map(|id| {
                    let id = id.parse().ok();
                    id.unwrap_or_else(|| panic!("companion {}: invalid gift", row.text(0)))
                });
                let kind = PartnerKind {
                    gifts: gifts.collect(),
                    level: row.get(2),
                    learns: row.text(3) == "1",
                };
                (row.get(0), kind)
            })
            .collect()
    });
    table.get(&companion)
}

/// The gifts a partner of this kind can have; none for a pet.
pub fn companion_gifts(companion: i32) -> &'static [i32] {
    partner_kind(companion).map_or(&[], |kind| kind.gifts.as_slice())
}

/// The level a companion of this kind comes with.
pub fn companion_level(companion: i32) -> i32 {
    partner_kind(companion).map_or(1, |kind| kind.level)
}

/// Whether abilities can be moved to a companion of this kind.
pub fn companion_learns(companion: i32) -> bool {
    partner_kind(companion).is_some_and(|kind| kind.learns)
}

/// How much fellowship a promotion gives, each with its chance, by the level of the partner that
/// is used up (`services/companion_fellowship.tsv`).
pub fn companion_fellowship(level: i32) -> &'static [(i32, f64)] {
    static TABLE: OnceLock<HashMap<i32, Vec<(i32, f64)>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::COMPANION_FELLOWSHIP)
            .map(|row| {
                let gains = row.text(1).split(',').map(|gain| {
                    let gain = gain.split_once(':');
                    gain.and_then(|(gain, chance)| Some((gain.parse().ok()?, chance.parse().ok()?)))
                        .unwrap_or_else(|| panic!("fellowship {}: invalid gain", row.text(0)))
                });
                (row.get(0), gains.collect())
            })
            .collect()
    });
    table.get(&level).map_or(&[], Vec::as_slice)
}

/// The rows of `services/companion_adventure_luck.tsv` of this kind: from which value on, and what
/// it gives.
fn adventure_luck(kind: &str) -> impl Iterator<Item = (i32, f64)> {
    static TABLE: OnceLock<Vec<(&'static str, i32, f64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::COMPANION_ADVENTURE_LUCK);
        rows.map(|row| (row.text(0), row.get(1), row.get(2)))
            .collect()
    });
    let rows = table.iter().filter(move |row| row.0 == kind);
    rows.map(|row| (row.1, row.2))
        .collect::<Vec<_>>()
        .into_iter()
}

/// How many times as likely this gift of a partner makes a great success of an adventure.
pub fn companion_adventure_luck(gift: i32) -> f64 {
    let mut gifts = adventure_luck("gift");
    gifts.find(|row| row.0 == gift).map_or(1.0, |row| row.1)
}

/// What fellowship adds to the chance of a great success of an adventure.
pub fn companion_adventure_bonus(fellowship: i32) -> f64 {
    let steps = adventure_luck("fellowship").filter(|row| row.0 <= fellowship);
    steps.map(|row| row.1).fold(0.0, f64::max)
}

/// The companions of a draw (`partner` or `pet`) with their weights
/// (`services/companion_draws.tsv`).
pub fn companion_draws(draw: &str) -> &'static [(i32, f64)] {
    static TABLE: OnceLock<HashMap<&'static str, Vec<(i32, f64)>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<&'static str, Vec<(i32, f64)>> = HashMap::new();
        for row in rows(crate::tables::COMPANION_DRAWS) {
            let draw = table.entry(row.text(0)).or_default();
            draw.push((row.get(1), row.get(2)));
        }
        table
    });
    table.get(draw).map_or(&[], Vec::as_slice)
}

/// Goods of a box that the client data does not ship (`services/box_goods.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxGood {
    /// One draw comes, with all of its goods. Draw 0 only tells the amount of fixed goods.
    pub draw: u32,
    pub chance: f64,
    pub item: u32,
    pub min: u32,
    pub max: u32,
}

pub fn box_goods(item: u32) -> &'static [BoxGood] {
    static TABLE: OnceLock<HashMap<u32, Vec<BoxGood>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<u32, Vec<BoxGood>> = HashMap::new();
        for row in rows(crate::tables::BOX_GOODS) {
            table.entry(row.get(0)).or_default().push(BoxGood {
                draw: row.get(1),
                chance: row.get(2),
                item: row.get(3),
                min: row.get(4),
                max: row.get(5),
            });
        }
        table
    });
    table.get(&item).map_or(&[], Vec::as_slice)
}

/// A kill that clears a dungeon (`services/dungeon_clears.tsv`): any of a dungeon's rows clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DungeonClear {
    pub continent_id: i32,
    pub hunting_zone_id: u16,
    pub template_id: u32,
    pub kill_count: u32,
}

/// Every dungeon clear condition.
pub fn dungeon_clears() -> &'static [DungeonClear] {
    static TABLE: OnceLock<Vec<DungeonClear>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEON_CLEARS)
            .map(|row| DungeonClear {
                continent_id: row.get(0),
                hunting_zone_id: row.get(1),
                template_id: row.get(2),
                kill_count: row.get(3),
            })
            .collect()
    })
}

/// A part of the reward for points of Guardian Legion missions
/// (`services/guardian_rewards.tsv`): an item or points of a reputation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardianRewardPart {
    pub min_level: i32,
    pub max_level: i32,
    /// The item and its amount.
    pub item: Option<(u32, u32)>,
    /// The reputation and its points.
    pub reputation: Option<(i32, i32)>,
}

/// How much the damage of a class counts for points of Guardian Legion missions
/// (`services/guardian_class_rates.tsv`); 1 for classes without a row.
pub fn guardian_class_rate(class: i32) -> f64 {
    static TABLE: OnceLock<HashMap<i32, f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::GUARDIAN_CLASS_RATES);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&class).copied().unwrap_or(1.0)
}

pub fn guardian_rewards() -> &'static [GuardianRewardPart] {
    static TABLE: OnceLock<Vec<GuardianRewardPart>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::GUARDIAN_REWARDS)
            .map(|row| GuardianRewardPart {
                min_level: row.get(0),
                max_level: row.get(1),
                item: (row.text(2) != "-").then(|| (row.get(2), row.get(3))),
                reputation: (row.text(4) != "-").then(|| (row.get(4), row.get(5))),
            })
            .collect()
    })
}

/// The clear condition of `continent_id` that kills of the NPC meet, if any.
pub fn dungeon_clear(
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> Option<DungeonClear> {
    dungeon_clears()
        .iter()
        .find(|clear| {
            clear.continent_id == continent_id
                && clear.hunting_zone_id == hunting_zone_id
                && clear.template_id == template_id
        })
        .copied()
}

/// Where a dungeon begins and where it lets players out (`services/dungeon_places.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DungeonPlace {
    pub continent_id: i32,
    /// Position and heading; `None` where they are not known.
    pub start: Option<([f32; 3], i16)>,
    /// Continent, position and heading outside.
    pub exit: Option<(i32, [f32; 3], i16)>,
    /// Made for one player: everybody has a copy of its own.
    pub private: bool,
    /// Minutes that a copy of it is kept while nobody is in it; `None` for a dungeon without
    /// copies, in which everybody meets.
    pub keep_min: Option<u64>,
}

/// The places of the dungeon `continent_id`, if it is known.
pub fn dungeon_place(continent_id: i32) -> Option<&'static DungeonPlace> {
    dungeon_places().get(&continent_id)
}

/// How many members of a raid the dungeon lets in (`services/raid_dungeons.tsv`); `None` for one
/// that lets no raid in.
pub fn raid_dungeon(continent_id: i32) -> Option<usize> {
    static TABLE: OnceLock<HashMap<i32, usize>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::RAID_DUNGEONS);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&continent_id).copied()
}

/// The dungeons made for one player.
pub fn private_dungeons() -> impl Iterator<Item = i32> {
    let private = dungeon_places().values().filter(|place| place.private);
    private.map(|place| place.continent_id)
}

pub(crate) fn dungeon_places() -> &'static HashMap<i32, DungeonPlace> {
    static TABLE: OnceLock<HashMap<i32, DungeonPlace>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEON_PLACES)
            .map(|row| {
                let known = |column| row.text(column) != "-";
                let heading = |column| {
                    let degrees: f32 = if known(column) { row.get(column) } else { 0.0 };
                    (degrees * 65_536.0 / 360.0) as i32 as i16
                };
                let continent_id = row.get(0);
                let place = DungeonPlace {
                    continent_id,
                    start: known(1).then(|| ([row.get(1), row.get(2), row.get(3)], heading(4))),
                    exit: known(6).then(|| {
                        let xyz = [row.get(6), row.get(7), row.get(8)];
                        (row.get(5), xyz, heading(9))
                    }),
                    private: row.get::<u8>(10) != 0,
                    keep_min: known(11).then(|| row.get(11)),
                };
                (continent_id, place)
            })
            .collect()
    })
}

/// A journey in an NPC's menu (`services/travel_menus.tsv`), with the list it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TravelMenu {
    /// A list of [`teleport_list`].
    Teleport(i32),
    /// A list of [`camp_menu`].
    Camp(i32),
    /// A menu of [`pegasus_routes`].
    Pegasus(i32),
}

/// The journey the NPC `hunting_zone_id:template_id` offers; no NPC offers two.
pub fn travel_menu(hunting_zone_id: u16, template_id: u32) -> Option<TravelMenu> {
    static TABLE: OnceLock<HashMap<(u16, u32), TravelMenu>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::TRAVEL_MENUS)
                .map(|row| {
                    let menu = row.get(3);
                    let menu = match row.text(2) {
                        "teleport" => TravelMenu::Teleport(menu),
                        "camp" => TravelMenu::Camp(menu),
                        "pegasus" => TravelMenu::Pegasus(menu),
                        kind => panic!("{}:{}: unknown kind {kind}", row.name, row.line),
                    };
                    ((row.get(0), row.get(1)), menu)
                })
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
}

/// The quests of which a player must be on one for the NPC to offer its journey; none when it
/// always does (`services/quest_journeys.tsv`).
pub fn journey_quests(hunting_zone_id: u16, template_id: u32) -> &'static [i32] {
    static TABLE: OnceLock<HashMap<(u16, u32), Vec<i32>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::<_, Vec<_>>::new();
        for row in rows(crate::tables::QUEST_JOURNEYS) {
            let quests = table.entry((row.get(0), row.get(1))).or_default();
            quests.push(row.get(2));
        }
        table
    });
    table
        .get(&(hunting_zone_id, template_id))
        .map_or(&[], Vec::as_slice)
}

/// A work object that is a door: using it teleports the player and serves no task
/// (`services/doors.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub template_id: i32,
    pub prepare_ms: u64,
    pub social: i32,
    pub zone: i32,
    pub xyz: [f32; 3],
    pub heading: i16,
    /// It opens for players on this quest or past it; zero opens for everyone.
    pub quest: i32,
    pub to_zone: i32,
    pub to_xyz: [f32; 3],
    pub script: u32,
    pub script_ms: u64,
}

pub fn doors() -> &'static [Door] {
    static TABLE: OnceLock<Vec<Door>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DOORS)
            .map(|row| {
                let degrees: f32 = row.get(7);
                Door {
                    template_id: row.get(0),
                    prepare_ms: row.get(1),
                    social: row.get(2),
                    zone: row.get(3),
                    xyz: [row.get(4), row.get(5), row.get(6)],
                    heading: (degrees * 65_536.0 / 360.0) as i32 as i16,
                    quest: row.get(8),
                    to_zone: row.get(9),
                    to_xyz: [row.get(10), row.get(11), row.get(12)],
                    script: row.get(13),
                    script_ms: row.get(14),
                }
            })
            .collect()
    })
}

/// An entry of an NPC's teleport list (`services/teleport_lists.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeleportEntry {
    /// `TeleportData@uniqueId` of the client, which has the name and the conditions.
    pub destination: i32,
    /// Position and heading; `None` where no source names them.
    pub place: Option<([f32; 3], i16)>,
}

/// The destinations of the teleport list `list`, in menu order.
pub fn teleport_list(list: i32) -> &'static [TeleportEntry] {
    static TABLE: OnceLock<HashMap<i32, Vec<TeleportEntry>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<TeleportEntry>> = HashMap::new();
            for row in rows(crate::tables::TELEPORT_LISTS) {
                let place = (row.text(2) != "-").then(|| {
                    let degrees: f32 = row.get(5);
                    // A full turn is 65,536 units; the cast wraps into the client's range.
                    let heading = (degrees * 65_536.0 / 360.0) as i32 as i16;
                    ([row.get(2), row.get(3), row.get(4)], heading)
                });
                table.entry(row.get(0)).or_default().push(TeleportEntry {
                    destination: row.get(1),
                    place,
                });
            }
            table
        })
        .get(&list)
        .map_or(&[], Vec::as_slice)
}

/// A camp an NPC sends players to (`services/camp_menus.tsv`, `area/camps.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camp {
    pub id: i32,
    pub continent: i32,
    pub xyz: [f32; 3],
    pub fee: i64,
}

/// The camps of the menu `menu`, in order.
pub fn camp_menu(menu: i32) -> &'static [Camp] {
    static TABLE: OnceLock<HashMap<i32, Vec<Camp>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let places: HashMap<i32, (i32, [f32; 3])> = rows(crate::tables::CAMPS)
                .map(|row| {
                    let xyz = [row.get(2), row.get(3), row.get(4)];
                    (row.get(0), (row.get(1), xyz))
                })
                .collect();
            let mut table: HashMap<i32, Vec<Camp>> = HashMap::new();
            for row in rows(crate::tables::CAMP_MENUS) {
                let id = row.get(1);
                let Some(&(continent, xyz)) = places.get(&id) else {
                    panic!("{}:{}: camp {id} has no place", row.name, row.line);
                };
                table.entry(row.get(0)).or_default().push(Camp {
                    id,
                    continent,
                    xyz,
                    fee: row.get(2),
                });
            }
            table
        })
        .get(&menu)
        .map_or(&[], Vec::as_slice)
}

/// A flight a Pegasus NPC offers (`services/pegasus_routes.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PegasusRoute {
    /// The list of routes this one belongs to; an NPC offers one list.
    pub menu: i32,
    pub route: i32,
    /// `PegasusPaths` path of the client.
    pub path: i32,
    pub fee: i64,
    pub min_level: i32,
    /// `StrSheet_Region` names of both ends.
    pub start_region: i32,
    pub destination_region: i32,
    /// The flight starts without the client's map.
    pub direct: bool,
}

/// Every Pegasus route, menu by menu.
pub fn pegasus_routes() -> &'static [PegasusRoute] {
    static TABLE: OnceLock<Vec<PegasusRoute>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::PEGASUS_ROUTES)
            .map(|row| PegasusRoute {
                menu: row.get(0),
                route: row.get(1),
                path: row.get(2),
                fee: row.get(3),
                min_level: row.get(4),
                start_region: row.get(5),
                destination_region: row.get(6),
                direct: row.get::<u8>(7) != 0,
            })
            .collect()
    })
}

/// Whether a travel item stays in the bag when it is used
/// (`services/reusable_travel_items.tsv`), like the timed Village Atlas.
pub fn is_reusable_travel_item(item: u32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::REUSABLE_TRAVEL_ITEMS)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&item)
}

/// The notice board that a world NPC is, and its name (`services/boards.tsv`).
pub fn board(hunting_zone_id: u16, template_id: u32) -> Option<(i32, &'static str)> {
    type Boards = HashMap<(u16, u32), (i32, &'static str)>;
    static TABLE: OnceLock<Boards> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::BOARDS);
        rows.map(|row| ((row.get(0), row.get(1)), (row.get(2), row.text(3))))
            .collect()
    });
    table.get(&(hunting_zone_id, template_id)).copied()
}

/// Who else hears that gear of `rank` has reached the level `enchant`: everybody (`true`), those
/// on the same map (`false`) or nobody (`progression/enchant_news.tsv`).
pub fn enchant_news(rank: i32, enchant: i32) -> Option<bool> {
    static TABLE: OnceLock<Vec<(i32, i32, bool)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::ENCHANT_NEWS)
            .map(|row| (row.get(0), row.get(1), row.get::<u8>(2) != 0))
            .collect()
    });
    let known = table.iter().rev().find(|(from, _, _)| *from <= rank);
    known.and_then(|&(_, level, everywhere)| (enchant >= level).then_some(everywhere))
}

/// The abnormalities a dungeon puts on its players (`services/dungeon_bonuses.tsv`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DungeonBonus {
    /// On those who have seldom cleared it.
    pub rookie: Vec<u32>,
    /// On everybody while such a player is there.
    pub party: Vec<u32>,
    /// On everybody by how many are there: the fewest, the most, and what they get.
    pub by_players: Vec<(usize, usize, Vec<u32>)>,
}

fn dungeon_bonuses() -> &'static HashMap<i32, DungeonBonus> {
    static TABLE: OnceLock<HashMap<i32, DungeonBonus>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let ids = |text: &str| -> Vec<u32> {
            let named = text.split(',').filter(|id| *id != "-");
            named
                .map(|id| id.parse().expect("an abnormality"))
                .collect()
        };
        let by_players = |text: &str| {
            let steps = text.split(';').filter(|step| *step != "-");
            let step = |step: &str| {
                let (players, given) = step.split_once(':').expect("players:abnormalities");
                let (least, most) = players.split_once('-').expect("fewest-most");
                let count = |text: &str| text.parse().expect("a number of players");
                (count(least), count(most), ids(given))
            };
            steps.map(step).collect()
        };
        rows(crate::tables::DUNGEON_BONUSES)
            .map(|row| {
                let bonus = DungeonBonus {
                    rookie: ids(row.text(1)),
                    party: ids(row.text(2)),
                    by_players: by_players(row.text(3)),
                };
                (row.get(0), bonus)
            })
            .collect()
    })
}

pub fn dungeon_bonus(continent: i32) -> Option<&'static DungeonBonus> {
    dungeon_bonuses().get(&continent)
}

/// Whether `id` is one of the abnormalities that only dungeons give, and take back.
pub fn is_dungeon_bonus(id: u32) -> bool {
    static ALL: OnceLock<HashSet<u32>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let bonuses = dungeon_bonuses().values();
        let each = bonuses.flat_map(|bonus| {
            let by_players = bonus.by_players.iter().flat_map(|(_, _, ids)| ids);
            bonus.rookie.iter().chain(&bonus.party).chain(by_players)
        });
        each.copied().collect()
    });
    all.contains(&id)
}

/// What an NPC gives back to a player for money.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restored {
    Hp,
    Mp,
    Both,
}

/// What a world NPC restores, and whether it does so for nothing (`services/healers.tsv`).
pub fn healer(hunting_zone_id: u16, template_id: u32) -> Option<(&'static [Restored], bool)> {
    type Healers = HashMap<(u16, u32), (Vec<Restored>, bool)>;
    static TABLE: OnceLock<Healers> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::HEALERS);
        rows.map(|row| {
            let restores = row.text(2).split(',').map(|word| match word {
                "hp" => Restored::Hp,
                "mp" => Restored::Mp,
                "both" => Restored::Both,
                _ => panic!("services/healers.tsv: unknown word {word:?}"),
            });
            let free = row.get::<u8>(3) != 0;
            ((row.get(0), row.get(1)), (restores.collect(), free))
        })
        .collect()
    });
    let (restores, free) = table.get(&(hunting_zone_id, template_id))?;
    Some((restores, *free))
}

/// What healers take from a player of `level`, in copper (`services/healer_fees.tsv`).
pub fn healer_fee(level: i32, restored: Restored) -> i64 {
    static TABLE: OnceLock<Vec<(i32, [i64; 3])>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::HEALER_FEES);
        rows.map(|row| (row.get(0), [row.get(1), row.get(2), row.get(3)]))
            .collect()
    });
    let known = table.iter().rev().find(|(from, _)| *from <= level);
    known.map_or(0, |(_, fees)| fees[restored as usize])
}

/// The seconds between two lines with the megaphone `item` (`services/megaphones.tsv`); `None` for
/// any other item.
pub fn megaphone(item: u32) -> Option<u64> {
    static TABLE: OnceLock<HashMap<u32, u64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::MEGAPHONES);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&item).copied()
}

/// The filters of the extra pockets by the item category each of them wants.
fn pocket_filters() -> &'static HashMap<&'static str, u32> {
    static TABLE: OnceLock<HashMap<&str, u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = rows(crate::tables::POCKET_FILTERS);
        rows.map(|row| (row.text(1), row.get(0))).collect()
    })
}

/// The filter that wants items of `category` (`services/pocket_filters.tsv`), 0 for none.
pub fn pocket_filter(category: &str) -> u32 {
    let category = category.to_ascii_lowercase();
    let filter = pocket_filters().get(category.as_str());
    filter.copied().unwrap_or(0)
}

/// Whether an extra pocket can be set to `filter`; 0 takes the setting back.
pub fn is_pocket_filter(filter: u32) -> bool {
    filter == 0 || pocket_filters().values().any(|&known| known == filter)
}

/// The items that open an extra pocket (`services/pocket_tickets.tsv`).
pub fn pocket_tickets() -> &'static [u32] {
    static TABLE: OnceLock<Vec<u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = rows(crate::tables::POCKET_TICKETS);
        rows.map(|row| row.get(0)).collect()
    })
}

/// An item that evolves into another (`progression/equipment_evolution.tsv`), always with success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evolution {
    pub result_id: u32,
    pub result_enchant: u32,
    /// Only items bound to their owner evolve.
    pub bound_only: bool,
    pub price: i64,
    /// Items consumed, with their amounts.
    pub materials: Vec<(u32, u32)>,
}

/// What `item_id` at `enchant` evolves into, if anything.
pub fn evolution(item_id: u32, enchant: u32) -> Option<&'static Evolution> {
    static TABLE: OnceLock<HashMap<(u32, u32), Evolution>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::EQUIPMENT_EVOLUTION)
                .map(|row| {
                    let evolution = Evolution {
                        result_id: row.get(2),
                        result_enchant: row.get(3),
                        bound_only: row.get::<u8>(4) != 0,
                        price: row.get(5),
                        materials: row.items(6),
                    };
                    ((row.get(0), row.get(1)), evolution)
                })
                .collect()
        })
        .get(&(item_id, enchant))
}

/// An item dismantling may give at random (`progression/dismantle_random.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RandomOutput {
    pub item_id: u32,
    /// Share of the draws that give this item; the outputs of a group add up to 1.
    pub probability: f64,
    pub min: u32,
    pub max: u32,
}

/// Random outputs of the dismantling row `decomposition_id` for an item at `enchant`. Each
/// dismantled item gives exactly one of them. Empty for groups with fixed outputs only.
pub fn dismantle_random_outputs(decomposition_id: u32, enchant: u32) -> &'static [RandomOutput] {
    static TABLE: OnceLock<HashMap<(u32, u32), Vec<RandomOutput>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<(u32, u32), Vec<RandomOutput>> = HashMap::new();
            for row in rows(crate::tables::DISMANTLE_RANDOM) {
                table
                    .entry((row.get(0), row.get(1)))
                    .or_default()
                    .push(RandomOutput {
                        item_id: row.get(2),
                        probability: row.get(3),
                        min: row.get(4),
                        max: row.get(5),
                    });
            }
            table
        })
        .get(&(decomposition_id, enchant))
        .map_or(&[], Vec::as_slice)
}

/// One item a world merchant sells (`services/merchant_items.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MerchantItem {
    pub item_id: u32,
    /// Some designs cost more than 32 bits hold.
    pub buy_price: i64,
}

type MerchantGoods = HashMap<(u16, u32), Vec<MerchantItem>>;

fn merchant_goods() -> &'static MerchantGoods {
    static TABLE: OnceLock<MerchantGoods> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = MerchantGoods::new();
        for row in rows(crate::tables::MERCHANT_ITEMS) {
            table
                .entry((row.get(0), row.get(1)))
                .or_default()
                .push(MerchantItem {
                    item_id: row.get(2),
                    buy_price: row.get(3),
                });
        }
        table
    })
}

/// The goods of every world merchant, in no particular order.
pub fn all_merchant_items() -> impl Iterator<Item = &'static MerchantItem> {
    merchant_goods().values().flatten()
}

/// Goods of the world merchant `hunting_zone_id:template_id`, in shop order. Empty for NPCs
/// without a configured merchant menu.
pub fn merchant_items(hunting_zone_id: u16, template_id: u32) -> &'static [MerchantItem] {
    merchant_goods()
        .get(&(hunting_zone_id, template_id))
        .map_or(&[], Vec::as_slice)
}

/// Who may join a guild (`services/guild_joining.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildJoining {
    /// The most accounts and characters a guild takes in.
    pub accounts: u32,
    pub characters: u32,
    /// How long a character waits after leaving a guild.
    pub rejoin_hours: u32,
}

pub fn guild_joining() -> GuildJoining {
    static TABLE: OnceLock<GuildJoining> = OnceLock::new();
    *TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_JOINING)
            .map(|row| GuildJoining {
                accounts: row.get(0),
                characters: row.get(1),
                rejoin_hours: row.get(2),
            })
            .next()
            .expect("services/guild_joining.tsv has one row")
    })
}

/// The request behind a button for a system that is missing (`services/unavailable.tsv`).
#[derive(Debug)]
pub struct Unavailable {
    /// The name of the packet.
    pub request: String,
    /// The contract it asks for, if the packet is `C_REQUEST_CONTRACT`.
    pub contract: Option<i32>,
    pub reason: String,
}

pub fn unavailable() -> &'static [Unavailable] {
    static TABLE: OnceLock<Vec<Unavailable>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::UNAVAILABLE)
            .map(|row| Unavailable {
                request: row.get(0),
                contract: (row.text(1) != "-").then(|| row.get(1)),
                reason: row.get(2),
            })
            .collect()
    })
}

/// What a guild gets when a member reaches a level (`services/guild_member_levels.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildMemberLevel {
    pub level: i32,
    pub guild_exp: i64,
    pub contribution: i64,
    /// Reapers count too. They start at a higher level.
    pub reapers: bool,
}

pub fn guild_member_levels() -> &'static [GuildMemberLevel] {
    static TABLE: OnceLock<Vec<GuildMemberLevel>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_MEMBER_LEVELS)
            .map(|row| GuildMemberLevel {
                level: row.get(0),
                guild_exp: row.get(1),
                contribution: row.get(2),
                reapers: row.get::<u8>(3) != 0,
            })
            .collect()
    })
}

/// What members do for a guild quest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildDeed {
    /// Any monster but bosses.
    Monster,
    Boss,
    /// One gathering, however much it brings.
    Gathering,
    Fish,
}

impl GuildDeed {
    /// The number the client knows the kind of quest by.
    pub fn client_kind(self) -> i32 {
        match self {
            Self::Monster | Self::Boss => 0,
            Self::Gathering => 2,
            Self::Fish => 5,
        }
    }
}

/// A guild quest (`quest/guild_quests.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildQuest {
    pub id: i32,
    pub deed: GuildDeed,
    pub goal: i32,
    /// The time to reach the goal.
    pub minutes: i32,
    pub tokens: i64,
    /// What each deed counts for whoever did it.
    pub contribution: i64,
    pub funds: i64,
    pub exp: i64,
    pub sort_type: i32,
    pub sort_number: i32,
}

impl GuildQuest {
    pub fn seconds(&self) -> i64 {
        i64::from(self.minutes) * 60
    }
}

pub fn guild_quests() -> &'static [GuildQuest] {
    static TABLE: OnceLock<Vec<GuildQuest>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_QUESTS)
            .map(|row| GuildQuest {
                id: row.get(0),
                deed: match row.get::<String>(1).as_str() {
                    "monster" => GuildDeed::Monster,
                    "boss" => GuildDeed::Boss,
                    "gathering" => GuildDeed::Gathering,
                    "fish" => GuildDeed::Fish,
                    other => panic!("quest/guild_quests.tsv: unknown deed {other}"),
                },
                goal: row.get(2),
                minutes: row.get(3),
                tokens: row.get(4),
                contribution: row.get(5),
                funds: row.get(6),
                exp: row.get(7),
                sort_type: row.get(8),
                sort_number: row.get(9),
            })
            .collect()
    })
}

pub fn guild_quest(id: i32) -> Option<&'static GuildQuest> {
    guild_quests().iter().find(|quest| quest.id == id)
}

/// What a member gets once a week when its guild has so many tokens (`quest/guild_rewards.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildReward {
    pub size: i32,
    pub step: i32,
    pub tokens: i64,
    pub item: u32,
    pub amount: u32,
}

/// Reward `step`, from 0 on, for a guild of `size`; the largest guilds get those of large ones.
pub fn guild_weekly_reward(size: i32, step: i32) -> Option<GuildReward> {
    static TABLE: OnceLock<Vec<GuildReward>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_REWARDS)
            .map(|row| GuildReward {
                size: row.get(0),
                step: row.get(1),
                tokens: row.get(2),
                item: row.get(3),
                amount: row.get(4),
            })
            .collect()
    });
    let size = size.clamp(0, 2);
    let mut known = table.iter();
    known
        .find(|reward| reward.size == size && reward.step == step)
        .copied()
}

/// What wars cost a guild of one size, in guild funds (`quest/guild_wars.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuildWarTerms {
    pub size: i32,
    pub declare: i64,
    /// What each side that declared pays every hour.
    pub upkeep: i64,
    /// The declarations of a week at these prices; the prices after them.
    pub a_week: i32,
    pub declare_over: i64,
    pub upkeep_over: i64,
    /// The share of its expenses that a guild of each size pays it for surrendering.
    pub compensation: [f64; 4],
}

/// The terms for a guild of `size`.
pub fn guild_war_terms(size: i32) -> &'static GuildWarTerms {
    static TABLE: OnceLock<Vec<GuildWarTerms>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_WARS)
            .map(|row| GuildWarTerms {
                size: row.get(0),
                declare: row.get(1),
                upkeep: row.get(2),
                a_week: row.get(3),
                declare_over: row.get(4),
                upkeep_over: row.get(5),
                compensation: std::array::from_fn(|size| row.get(6 + size)),
            })
            .collect()
    });
    &table[size.clamp(0, table.len() as i32 - 1) as usize]
}

/// A ranking of the leaderboard window (`services/leaderboards.tsv`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaderboard {
    /// `dungeon` or `battlefield`.
    pub kind: &'static str,
    /// The continent of the dungeon, or the battleground.
    pub content: i32,
    /// The bosses whose fights make up the time, as hunting zone and template. Without any the
    /// ranking stays empty.
    pub bosses: Vec<(u16, u32)>,
}

/// Every ranking, in the order of the window.
pub fn leaderboards() -> &'static [Leaderboard] {
    static TABLE: OnceLock<Vec<Leaderboard>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let boss = |text: &str| {
            let (zone, template) = text.split_once(':').expect("zone:template");
            (
                zone.parse().expect("zone"),
                template.parse().expect("template"),
            )
        };
        let boards = rows(crate::tables::LEADERBOARDS);
        boards
            .map(|row| Leaderboard {
                kind: row.text(0),
                content: row.get(1),
                bosses: match row.text(2) {
                    "-" => Vec::new(),
                    list => list.split(',').map(boss).collect(),
                },
            })
            .collect()
    })
}

/// What the places of a class ranking get when a season ends
/// (`services/leaderboard_prizes.tsv`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaderboardPrize {
    /// The continent of the dungeon.
    pub content: i32,
    /// The title of the letter in the client's `Leaderboards` texts.
    pub title: u32,
    pub from: u32,
    pub to: u32,
    pub items: Vec<(u32, u32)>,
}

pub fn leaderboard_prizes() -> &'static [LeaderboardPrize] {
    static TABLE: OnceLock<Vec<LeaderboardPrize>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let prize = |row: crate::table::Row| LeaderboardPrize {
            content: row.get(0),
            title: row.get(1),
            from: row.get(2),
            to: row.get(3),
            items: row.items(4),
        };
        rows(crate::tables::LEADERBOARD_PRIZES).map(prize).collect()
    })
}

/// The bosses that make up the time of the dungeon `continent_id`; none for one without times.
pub fn ranked_bosses(continent_id: i32) -> &'static [(u16, u32)] {
    let mut boards = leaderboards().iter();
    boards
        .find(|board| board.kind == "dungeon" && board.content == continent_id)
        .map_or(&[], |board| &board.bosses)
}

/// A dungeon that players enter alone with tasks (`services/ace_dungeons.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AceDungeon {
    pub continent_id: i32,
    pub min_level: i32,
    /// How many tasks a player takes along.
    pub min_tasks: usize,
    pub max_tasks: usize,
    /// How many percent more medals random tasks pay.
    pub random_bonus: i32,
}

pub fn ace_dungeons() -> &'static [AceDungeon] {
    static TABLE: OnceLock<Vec<AceDungeon>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let dungeons = rows(crate::tables::ACE_DUNGEONS);
        dungeons
            .map(|row| AceDungeon {
                continent_id: row.get(0),
                min_level: row.get(1),
                min_tasks: row.get(2),
                max_tasks: row.get(3),
                random_bonus: row.get(4),
            })
            .collect()
    })
}

pub fn ace_dungeon(continent_id: i32) -> Option<&'static AceDungeon> {
    let mut dungeons = ace_dungeons().iter();
    dungeons.find(|dungeon| dungeon.continent_id == continent_id)
}

/// What a task in an Ace dungeon counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AceTaskKind {
    /// Hits that large monsters land on the player.
    Hits,
    /// Seconds until the clear.
    Time,
    /// The longest combo.
    Combo,
}

/// A grade of a task: it is reached from `value` on, unless a row before it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AceGrade {
    pub task: i32,
    pub kind: AceTaskKind,
    pub value: i32,
    pub grade: i32,
    pub medals: i32,
}

fn ace_grades() -> &'static [AceGrade] {
    static TABLE: OnceLock<Vec<AceGrade>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let grades = rows(crate::tables::ACE_TASKS);
        grades
            .map(|row| AceGrade {
                task: row.get(0),
                kind: match row.text(1) {
                    "hits" => AceTaskKind::Hits,
                    "time" => AceTaskKind::Time,
                    "combo" => AceTaskKind::Combo,
                    other => panic!("ace_tasks.tsv: unknown kind {other}"),
                },
                value: row.get(2),
                grade: row.get(3),
                medals: row.get(4),
            })
            .collect()
    })
}

/// The tasks of the Ace dungeons (`services/ace_tasks.tsv`); all dungeons have the same.
pub fn ace_tasks() -> impl Iterator<Item = i32> {
    ace_grades()
        .chunk_by(|one, next| one.task == next.task)
        .map(|grades| grades[0].task)
}

pub fn ace_task_kind(task: i32) -> Option<AceTaskKind> {
    let mut grades = ace_grades().iter();
    Some(grades.find(|grade| grade.task == task)?.kind)
}

/// The grade that `value` brings in a task.
pub fn ace_grade(task: i32, value: i32) -> Option<&'static AceGrade> {
    let mut grades = ace_grades().iter();
    grades.find(|grade| grade.task == task && value >= grade.value)
}

/// How the dead get up where they lie in a dungeon, for gold (`services/dungeon_retries.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct DungeonRetry {
    pub id: i32,
    /// Offered to characters with fewer clears of the dungeon.
    pub clears_below: u32,
    /// How often in one copy.
    pub uses: u32,
    gold: f64,
    /// What each use multiplies the price by.
    growth: f64,
    /// The abnormalities for fighters, casters and healers.
    gifts: [Vec<u32>; 3],
}

impl DungeonRetry {
    /// The price in copper after `used` times, in whole gold.
    pub fn price(&self, used: u32) -> i64 {
        (self.gold * self.growth.powi(used as i32)) as i64 * 10_000
    }

    /// What a character of `class` gets along with its life.
    pub fn gifts(&self, class: i32) -> &[u32] {
        &self.gifts[match class {
            4 | 11 => 1,
            6 | 7 => 2,
            _ => 0,
        }]
    }
}

/// The retry of the dungeon `continent_id` (`services/dungeon_retry_places.tsv`).
pub fn dungeon_retry(continent_id: i32) -> Option<&'static DungeonRetry> {
    static TABLE: OnceLock<HashMap<i32, DungeonRetry>> = OnceLock::new();
    static PLACES: OnceLock<HashMap<i32, i32>> = OnceLock::new();
    let retries = TABLE.get_or_init(|| {
        let ids = |text: &str| text.split(',').map(|id| id.parse().expect("id")).collect();
        rows(crate::tables::DUNGEON_RETRIES)
            .map(|row| {
                let retry = DungeonRetry {
                    id: row.get(0),
                    clears_below: row.get(1),
                    uses: row.get(2),
                    gold: row.get(3),
                    growth: row.get(4),
                    gifts: [5, 6, 7].map(|column| ids(row.text(column))),
                };
                (retry.id, retry)
            })
            .collect()
    });
    let places = PLACES.get_or_init(|| {
        let places = rows(crate::tables::DUNGEON_RETRY_PLACES);
        places.map(|row| (row.get(0), row.get(1))).collect()
    });
    retries.get(places.get(&continent_id)?)
}

/// The present of one day of accumulated logins (`services/login_rewards.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginReward {
    pub item: u32,
    pub amount: u32,
    pub highlight: bool,
}

/// The presents of accumulated logins, one for each day from the first on. They begin again after
/// the last one; without any there are none.
pub fn login_rewards() -> &'static [LoginReward] {
    static TABLE: OnceLock<Vec<LoginReward>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let days = rows(crate::tables::LOGIN_REWARDS).enumerate();
        days.map(|(index, row)| {
            let day: usize = row.get(0);
            assert_eq!(day, index + 1, "login_rewards.tsv: a day is missing");
            LoginReward {
                item: row.get(1),
                amount: row.get(2),
                highlight: row.text(3) == "yes",
            }
        })
        .collect()
    })
}

/// What a returning player of `level` gets, as item and amount (`services/return_gifts.tsv`).
pub fn return_gift(level: i32) -> Option<(u32, u32)> {
    static TABLE: OnceLock<Vec<(i32, i32, u32, u32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::RETURN_GIFTS)
            .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
            .collect()
    });
    let fits = |row: &&(i32, i32, u32, u32)| (row.0..=row.1).contains(&level);
    table.iter().find(fits).map(|row| (row.2, row.3))
}

/// A skill a guild master uses for the whole guild (`quest/guild_skills.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildSkill {
    pub id: u32,
    /// The guild funds it costs.
    pub funds: i64,
    pub cooldown: std::time::Duration,
    /// What every member gets; none for the skill that summons them.
    pub abnormality: Option<u32>,
}

/// The guild skill `id`, if somebody uses it.
pub fn guild_skill(id: u32) -> Option<GuildSkill> {
    static TABLE: OnceLock<Vec<GuildSkill>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_SKILLS)
            .map(|row| GuildSkill {
                id: row.get(0),
                funds: row.get(1),
                cooldown: std::time::Duration::from_secs(row.get(2)),
                abnormality: Some(row.get(3)).filter(|&abnormality| abnormality != 0),
            })
            .collect()
    });
    table.iter().find(|skill| skill.id == id).copied()
}

/// The percentages of its funds a guild of `size` may share out at once
/// (`quest/guild_incentives.tsv`); the largest guilds take those of the last row.
pub fn guild_incentive_percent(size: i32) -> std::ops::RangeInclusive<i64> {
    static TABLE: OnceLock<Vec<(i32, i64, i64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GUILD_INCENTIVES)
            .map(|row| (row.get(0), row.get(1), row.get(2)))
            .collect()
    });
    let row = table.iter().rfind(|row| row.0 <= size.max(0));
    let &(_, least, most) = row.expect("a row for the smallest guilds");
    least..=most
}

/// Whether the world NPC offers to found a guild (`services/guild_managers.tsv`).
pub fn founds_guilds(hunting_zone_id: u16, template_id: u32) -> bool {
    static TABLE: OnceLock<Vec<(u16, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::GUILD_MANAGERS)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .contains(&(hunting_zone_id, template_id))
}

/// Whether the world NPC has skills to teach (`services/skill_trainers.tsv`).
pub fn teaches_skills(hunting_zone_id: u16, template_id: u32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<(u16, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let rows = rows(crate::tables::SKILL_TRAINERS);
            rows.map(|row| (row.get(0), row.get(1))).collect()
        })
        .contains(&(hunting_zone_id, template_id))
}

/// Fees and limits of the trade broker (`services/trade_broker.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TradeBroker {
    /// What registering costs, in percent of the whole price. It is never given back.
    pub register_fee_percent: i64,
    /// What a buyer pays besides the price, in percent of it.
    pub buy_fee_percent: i64,
    /// Offers of one character that run.
    pub running_offers: u32,
    /// Sales whose money, and purchases whose item, one character has not collected.
    pub waiting_sales: u32,
    /// The highest price of a whole offer.
    pub highest_price: i64,
    /// The days the average price is taken from.
    pub average_days: i64,
    /// The days past sales are listed.
    pub history_days: i64,
}

pub fn trade_broker() -> TradeBroker {
    static TABLE: OnceLock<TradeBroker> = OnceLock::new();
    *TABLE.get_or_init(|| {
        let rule = |name: &str| -> i64 {
            rows(crate::tables::TRADE_BROKER)
                .find(|row| row.text(0) == name)
                .unwrap_or_else(|| panic!("services/trade_broker.tsv lacks {name}"))
                .get(1)
        };
        TradeBroker {
            register_fee_percent: rule("register_fee_percent"),
            buy_fee_percent: rule("buy_fee_percent"),
            running_offers: rule("running_offers") as u32,
            waiting_sales: rule("waiting_sales") as u32,
            highest_price: rule("highest_price"),
            average_days: rule("average_days"),
            history_days: rule("history_days"),
        }
    })
}

/// What a shop takes instead of gold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    /// Copies of an item.
    Token(u32),
    /// Points of a reputation.
    Reputation(i32),
}

/// A shop that takes something else than gold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrencyShop {
    pub currency: Currency,
    /// Client menu that titles the window (`MenuList`).
    pub menu_id: i32,
    pub tabs: Vec<ShopTab>,
}

/// One tab of such a shop, with its goods in shop order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopTab {
    /// `StrSheet_Npc` string that names the tab.
    pub name_id: i32,
    /// Items with their price; 0 when the client data has it, as for all that points buy.
    pub goods: Vec<(u32, i32)>,
}

impl CurrencyShop {
    /// What one `item` costs here, if the shop sells it.
    pub fn price(&self, item: u32) -> Option<i32> {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.goods)
            .find(|&&(id, _)| id == item)
            .map(|&(_, price)| price)
    }

    fn add(&mut self, name_id: i32, offer: (u32, i32)) {
        match self.tabs.last_mut().filter(|tab| tab.name_id == name_id) {
            Some(tab) => tab.goods.push(offer),
            None => self.tabs.push(ShopTab {
                name_id,
                goods: vec![offer],
            }),
        }
    }
}

fn token_shops() -> &'static HashMap<u32, CurrencyShop> {
    static TABLE: OnceLock<HashMap<u32, CurrencyShop>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::TOKEN_SHOPS) {
            let token_id = row.get(0);
            let shop = table.entry(token_id).or_insert_with(|| CurrencyShop {
                currency: Currency::Token(token_id),
                menu_id: row.get(1),
                tabs: Vec::new(),
            });
            shop.add(row.get(2), (row.get(3), row.get(4)));
        }
        table
    })
}

/// The shop that using token `token_id` opens, if it has one (`services/token_shops.tsv`).
pub fn token_shop(token_id: u32) -> Option<&'static CurrencyShop> {
    token_shops().get(&token_id)
}

/// What `token_id` buys anywhere, in its own shop or from merchants, with the prices.
pub fn token_offers(token_id: u32) -> impl Iterator<Item = (u32, i32)> {
    let at_merchants = merchant_shops().values();
    let at_merchants = at_merchants
        .filter(move |shop| matches!(shop.currency, Currency::Token(id) if id == token_id));
    let shops = token_shop(token_id).into_iter().chain(at_merchants);
    shops
        .flat_map(|shop| &shop.tabs)
        .flat_map(|tab| tab.goods.iter().copied())
}

/// The shops of merchants and of the battleground window by menu (`services/point_shops.tsv`,
/// `services/merchant_token_shops.tsv`). Goods that nothing on the server can use yet are held
/// back; a shop whose goods all are stays without tabs.
fn merchant_shops() -> &'static HashMap<i32, CurrencyShop> {
    static TABLE: OnceLock<HashMap<i32, CurrencyShop>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let points = rows(crate::tables::POINT_SHOPS).map(|row| {
            let offer = (row.get(3), 0);
            (Currency::Reputation(row.get(0)), offer, row)
        });
        let tokens = rows(crate::tables::MERCHANT_TOKEN_SHOPS).map(|row| {
            let offer = (row.get(3), row.get(4));
            (Currency::Token(row.get(0)), offer, row)
        });
        let mut table: HashMap<i32, CurrencyShop> = HashMap::new();
        for (currency, offer, row) in points.chain(tokens) {
            let menu_id = row.get(1);
            let shop = table.entry(menu_id).or_insert_with(|| CurrencyShop {
                currency,
                menu_id,
                tabs: Vec::new(),
            });
            if row.text(5).is_empty() {
                shop.add(row.get(2), offer);
            }
        }
        table
    })
}

/// The shop of the battleground window that takes the points of `reputation`, if battlegrounds
/// pay in them.
pub fn battleground_shop(reputation: i32) -> Option<&'static CurrencyShop> {
    let pays = |field: &crate::Battleground| field.reputation == reputation;
    if !crate::battlegrounds().iter().any(pays) {
        return None;
    }
    let mut shops = merchant_shops().values();
    shops.find(|shop| shop.currency == Currency::Reputation(reputation))
}

/// The shop of the matching window that takes the medals of Ace dungeons.
pub fn ace_shop() -> Option<&'static CurrencyShop> {
    let medals = Currency::Reputation(crate::constant("ace_medal_reputation") as i32);
    let mut shops = merchant_shops().values();
    shops.find(|shop| shop.currency == medals)
}

/// Merchants that take something else than gold, with the menu of their shop.
fn shop_npcs() -> impl Iterator<Item = ((u16, u32), &'static CurrencyShop)> {
    rows(crate::tables::SHOP_NPCS).map(|row| {
        let menu: i32 = row.get(2);
        ((row.get(0), row.get(1)), &merchant_shops()[&menu])
    })
}

/// The shop of the NPC `hunting_zone_id:template_id` that takes something else than gold.
pub fn merchant_shop(hunting_zone_id: u16, template_id: u32) -> Option<&'static CurrencyShop> {
    static TABLE: OnceLock<HashMap<(u16, u32), &'static CurrencyShop>> = OnceLock::new();
    let table = TABLE.get_or_init(|| shop_npcs().collect());
    table.get(&(hunting_zone_id, template_id)).copied()
}

/// The merchant that trades for `token_id` and does have goods, as hunting zone and template.
pub fn token_merchant(token_id: u32) -> Option<(u16, u32)> {
    static TABLE: OnceLock<HashMap<u32, (u16, u32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for (npc, shop) in shop_npcs().filter(|(_, shop)| !shop.tabs.is_empty()) {
            if let Currency::Token(token) = shop.currency {
                table.entry(token).or_insert(npc);
            }
        }
        table
    });
    table.get(&token_id).copied()
}

/// Where the button of the request window leads that takes a player to the merchants for points,
/// and from which level on (`services/reputation_merchants_place.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MerchantsPlace {
    pub min_level: i32,
    pub zone_id: i32,
    pub xyz: [f32; 3],
}

pub fn reputation_merchants_place() -> MerchantsPlace {
    let mut rows = rows(crate::tables::REPUTATION_MERCHANTS_PLACE);
    let row = rows.next().expect("one place");
    MerchantsPlace {
        min_level: row.get(0),
        zone_id: row.get(1),
        xyz: [row.get(2), row.get(3), row.get(4)],
    }
}

/// Whether an NPC should take `token_id` as payment, but does not trade yet: it stands nowhere, or
/// nothing can use its goods (`services/token_merchants.tsv`, [`merchant_shop`]).
pub fn merchant_takes_token(token_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let shops = rows(crate::tables::MERCHANT_TOKEN_SHOPS);
            let mut taken: HashSet<u32> = shops.map(|row| row.get(0)).collect();
            taken.extend(rows(crate::tables::TOKEN_MERCHANTS).map(|row| row.get::<u32>(0)));
            taken
        })
        .contains(&token_id)
}
