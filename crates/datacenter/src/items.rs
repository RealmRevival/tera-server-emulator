// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize, Serializer};

use crate::{cache::read_json, looks::Looks};

/// What one item, or all worn gear together, is worth (`EquipmentData`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
#[serde(default)]
pub struct EquipmentCombatStats {
    pub min_atk: i32,
    pub max_atk: i32,
    pub defense: i32,
    pub impact: f32,
    pub balance: f32,
    /// GF authors equal minimum and maximum physical and magical attack on every item.
    #[serde(skip_serializing_if = "is_zero")]
    pub physical_attack: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub magical_attack: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub physical_defence: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub magical_defence: i32,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EquipmentStats {
    pub(crate) item_id: u32,
    #[serde(flatten)]
    pub(crate) combat: EquipmentCombatStats,
    pub(crate) item_level: i32,
    #[serde(default)]
    pub(crate) cool_time_sec: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ItemUse {
    template_id: u32,
    category: String,
    #[serde(default)]
    combat_item_type: String,
    #[serde(default)]
    link_skill_id: i32,
    #[serde(default)]
    vehicle_id: u32,
    #[serde(default)]
    mount: Option<Mount>,
    #[serde(default)]
    required_level: i32,
    #[serde(default)]
    companion_id: i32,
    #[serde(default)]
    companion_days: i32,
    #[serde(default)]
    companion_style: i32,
    #[serde(default)]
    companion_places: u32,
    #[serde(flatten)]
    effect: ItemUseEffect,
}

/// An emote that needs a costume (`SocialData/LimitedList`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CostumeEmote {
    pub emote: u32,
    pub race: i32,
    pub gender: i32,
    /// Any of these costumes gives it.
    pub items: BTreeSet<u32>,
}

/// What riding a mount is like (`VehicleData`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Mount {
    /// The run speed of its rider, whoever that is.
    pub speed: i32,
    /// What its rider has as long as it rides (`Skill@mountAbnormality`), or 0.
    #[serde(default, skip_serializing_if = "is_no_effect")]
    pub effect: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wings: Option<Wings>,
}

/// How a mount flies (`FlyingData`): the energy a rider can have, what a second on the ground
/// gives back, and what a second in the air costs.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Wings {
    pub energy: f32,
    pub recovery: f32,
    pub cost: f32,
    /// On top of `cost`.
    pub boost_cost: f32,
    /// Instead of `cost`, on the way down.
    pub descent_cost: f32,
    /// In level flight without a boost.
    pub level_speed: f32,
    /// The highest speed.
    pub speed: f32,
    /// How steep it goes down at least, as height by way.
    pub slope: f32,
    /// The height it loses at least in a second on the way down.
    pub sinks: f32,
}

fn is_no_effect(effect: &u32) -> bool {
    *effect == 0
}

/// The companion an item gives (`combatItemType="GET_SERVANT"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompanionItem {
    pub companion: i32,
    /// Days until the companion leaves; 0 for good.
    pub days: i32,
}

/// Effect of a consumable's linked common skill on its user.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ItemUseEffect {
    pub hp_diff: i32,
    pub mp_diff: i32,
    /// Extra MP for the classes in `mp_bonus_classes`.
    pub mp_bonus: i32,
    pub mp_bonus_classes: Vec<i32>,
    pub abnormalities: Vec<u32>,
    pub recall: Option<Recall>,
}

/// The teleport of a scroll: how long it is read, and where it leads.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Recall {
    pub cast_ms: u32,
    /// Cannot be read in a fight (`ItemData@requiredUserStatus`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub peace_only: bool,
    pub target: RecallTarget,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum RecallTarget {
    /// The town of the section the reader stands in.
    Haven,
    /// A place the player chose before (Village Atlas).
    Chosen,
    /// A fixed place and the name of its region (`StrSheet_Region`).
    #[serde(rename_all = "PascalCase")]
    Place {
        continent: i32,
        xyz: [f32; 3],
        region: i32,
    },
}

impl ItemUseEffect {
    pub fn is_empty(&self) -> bool {
        self.hp_diff == 0 && self.mp_diff == 0 && self.abnormalities.is_empty()
    }

    /// MP restored for a character of `class`.
    pub fn mp_for(&self, class: i32) -> i32 {
        self.mp_diff
            + if self.mp_bonus_classes.contains(&class) {
                self.mp_bonus
            } else {
                0
            }
    }
}

/// Who may wear an item (`ItemData@requiredClass`, `requiredRace`, `requiredGender` and
/// `requiredLevel`). The first three are bit sets; an empty one lets everyone wear it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(from = "[u32; 4]", into = "[u32; 4]")]
pub struct Wearers {
    pub classes: u32,
    pub races: u32,
    pub genders: u32,
    pub level: u32,
}

impl Wearers {
    fn has(set: u32, index: i32) -> bool {
        set == 0 || u32::try_from(index).is_ok_and(|bit| set.checked_shr(bit).unwrap_or(0) & 1 != 0)
    }

    pub fn fits_race(self, race: i32) -> bool {
        Self::has(self.races, race)
    }

    pub fn fits_gender(self, gender: i32) -> bool {
        Self::has(self.genders, gender)
    }
}

impl From<[u32; 4]> for Wearers {
    fn from([classes, races, genders, level]: [u32; 4]) -> Self {
        Self {
            classes,
            races,
            genders,
            level,
        }
    }
}

impl From<Wearers> for [u32; 4] {
    fn from(item: Wearers) -> Self {
        [item.classes, item.races, item.genders, item.level]
    }
}

/// A crystal (`ItemData@linkCustomizingId`). Each takes one socket.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Crystal {
    pub part: CrystalPart,
    /// `CustomizingItems@passivityLink`: what the gear it sits in grants.
    pub passivities: Vec<i32>,
    /// `destroyProbOnDead`, from 0 to 1.
    #[serde(default, skip_serializing_if = "crate::combat::is_zero_f32")]
    pub death_chance: f32,
    /// `boundType="EquipToItem"`: belongs to the template of the first gear it is put into.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binds: bool,
}

/// The gear a crystal fits into (`ItemData@requiredEquipmentType`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum CrystalPart {
    Weapon,
    Body,
    /// Earrings and rings.
    Accessory,
}

impl CrystalPart {
    pub(crate) fn parse(equipment: &str) -> Option<Self> {
        Some(match equipment {
            "EQUIP_WEAPON" => Self::Weapon,
            "EQUIP_ARMOR_BODY" => Self::Body,
            "EQUIP_ACCESSORY" => Self::Accessory,
            _ => return None,
        })
    }

    /// Profile slots of that gear.
    pub fn slots(self) -> std::ops::RangeInclusive<u32> {
        match self {
            Self::Weapon => 1..=1,
            Self::Body => 3..=3,
            Self::Accessory => 6..=9,
        }
    }
}

/// Profile slot of an equipment part (`EquipmentData@part`). Companions wear `STYLE_PARTNER`.
pub(crate) fn part_slot(part: &str) -> Option<u32> {
    Some(match part.to_ascii_uppercase().as_str() {
        "WEAPON" => 1,
        "BODY" => 3,
        "HAND" => 4,
        "FEET" => 5,
        "EAR" => 6,
        "FINGER" => 8,
        "NECK" => 10,
        "UNDERWEAR" => 11,
        "ACCESSORYHAIR" => 12,
        "ACCESSORYFACE" => 13,
        "STYLE_HAIR" => 14,
        "STYLE_FACE" => 15,
        "STYLE_WEAPON" => 16,
        "STYLE_BODY" => 17,
        "STYLE_BACK" => 18,
        "BELT" => 19,
        "BROOCH" => 20,
        "STYLE_EFFECT" => 21,
        "HOLYTHING" => 22,
        "RELIC" => 23,
        _ => return None,
    })
}

/// Profile slot of an item category, for items without an equipment part.
pub(crate) fn category_slot(category: &str) -> Option<u32> {
    let category = category.to_ascii_lowercase();
    Some(match category.as_str() {
        "dual" | "lance" | "twohand" | "axe" | "circle" | "bow" | "staff" | "rod" | "chain"
        | "blaster" | "gauntlet" | "shuriken" | "glaive" => 1,
        "bodycloth" | "bodyleather" | "bodymail" | "bodyrobe" => 3,
        "handcloth" | "handleather" | "handmail" | "handrobe" => 4,
        "feetcloth" | "feetleather" | "feetmail" | "feetrobe" => 5,
        "earring" => 6,
        "ring" => 8,
        "necklace" => 10,
        "underwear" => 11,
        "accessoryhair" => 12,
        "accessoryface" => 13,
        "style_hair" => 14,
        "style_face" => 15,
        "style_body" => 17,
        "style_back" => 18,
        "belt" => 19,
        "brooch" => 20,
        "style_foot_print" => 21,
        "holything" => 22,
        "relic" => 23,
        // Worn by a companion.
        "style_partner" => return None,
        _ if category.starts_with("style_") => 16,
        _ => return None,
    })
}

pub(crate) const ITEM_METADATA_FILE: &str = "item_metadata.json";

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct ItemMixTiming {
    pub duration_ms: u32,
    pub social: u32,
}

/// The recipe that an item starts (`ItemData@itemMixId`, `ItemMixData`). Items with amounts.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ItemMix {
    pub duration_ms: u32,
    pub social: u32,
    /// Chance of success from 0 to 1.
    pub chance: f64,
    pub materials: Vec<(u32, u32)>,
    /// One of the start item goes beside the materials, also where it is a material itself.
    /// GF does not ship this: its `combatItemType` decides, but for the items of
    /// [`tera_assets::combining_uses_start`].
    #[serde(default = "yes")]
    pub uses_start: bool,
    /// Motions after a success and after a failure.
    #[serde(default)]
    pub ends: [u32; 2],
    pub result: (u32, u32),
    /// What a failure leaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<(u32, u32)>,
}

fn yes() -> bool {
    true
}

impl ItemMix {
    /// All that combining with `start` takes, by kind.
    pub fn takes(&self, start: u32) -> Vec<(u32, u32)> {
        let mut takes = self.materials.clone();
        if self.uses_start {
            match takes.iter_mut().find(|(kind, _)| *kind == start) {
                Some((_, amount)) => *amount += 1,
                None => takes.push((start, 1)),
            }
        }
        takes
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct ItemCatalog {
    #[serde(skip)]
    pub(crate) combat_stats: HashMap<u32, EquipmentCombatStats>,
    #[serde(serialize_with = "serialize_ordered")]
    pub(crate) equipment: HashMap<u32, i32>,
    #[serde(serialize_with = "serialize_ordered")]
    pub(crate) categories: HashMap<u32, String>,
    #[serde(serialize_with = "serialize_ordered")]
    pub(crate) cooldowns: HashMap<u32, i32>,
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) cooldown_groups: HashMap<u32, u32>,
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) mix_timing: HashMap<u32, ItemMixTiming>,
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) mixes: HashMap<u32, ItemMix>,
    /// Passivities an equipped item grants (`ItemData@linkPassivityId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) passivities: HashMap<u32, Vec<i32>>,
    /// Enchant data of an item (`ItemData@linkEnchantId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) enchant_profiles: HashMap<u32, i32>,
    /// Enchant row of an item (`ItemData@linkMaterialEnchantId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) enchant_rows: HashMap<u32, i32>,
    /// Highest level of each enchant row (`ItemEnchant@maxEnchantCount`).
    #[serde(default)]
    pub(crate) enchant_limits: BTreeMap<i32, u32>,
    /// Repair row of an item (`ItemData@linkMaterialRepairId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) repair_rows: HashMap<u32, i32>,
    /// The set an item is a piece of (`ItemData@equipmentSetId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) equipment_sets: HashMap<u32, i32>,
    /// `ItemData@rareGrade` above zero (common items are left out), for party dice rolls.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) rare_grades: HashMap<u32, u8>,
    /// Who may wear an item; everyone may wear one that is left out.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) wearers: HashMap<u32, Wearers>,
    /// Slot of the items whose equipment part (`EquipmentData@part`) names another one than
    /// their category, or whose category names none.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) slots: HashMap<u32, u32>,
    /// The glyph an item teaches (`combatItemType="CREST"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) crests: BTreeMap<u32, i32>,
    /// Glyph points an item gives for good (`combatItemType="CREST_POINT"`), and the level it
    /// asks for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) crest_points: BTreeMap<u32, (i32, i32)>,
    /// `ItemData@rank` of gear from 10 on, which enchanting gives EP experience for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) ranks: BTreeMap<u32, i32>,
    /// Items a character wears only once (`ItemData@uniqueEquippedItem`).
    #[serde(default)]
    pub(crate) unique: BTreeSet<u32>,
    /// Gear bound to whoever wears it, which the player has to agree to
    /// (`ItemData@boundType="Equip"`).
    #[serde(default)]
    pub(crate) bound_when_worn: BTreeSet<u32>,
    /// Emotes that come with a costume.
    #[serde(default)]
    pub(crate) costume_emotes: Vec<CostumeEmote>,
    /// The pool of each option an item draws when it is made, in their order
    /// (`ItemData@linkPassivityCategoryId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) option_pools: HashMap<u32, Vec<i32>>,
    /// Grade of gear that is unidentified when it is made (`unidentifiedItemGrade`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) unidentified: HashMap<u32, u32>,
    /// Of those, the gear that monsters drop identified (`dropIdentify`).
    #[serde(default)]
    pub(crate) identified_drops: BTreeSet<u32>,
    /// Gear whose options nobody can choose (`optionResetDisable`).
    #[serde(default)]
    pub(crate) fixed_options: BTreeSet<u32>,
    /// Enchantment scrolls with their row (`ItemData@combatItemArg1`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) enchant_scrolls: BTreeMap<u32, i32>,
    /// How many levels a scroll gives: by its row, the enchant row of the gear and its level
    /// (`EquipmentEnchantScroll`). Several counts at one level come by chances that the client
    /// does not ship.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) enchant_scroll_rows: BTreeMap<i32, BTreeMap<i32, BTreeMap<u32, Vec<i32>>>>,
    /// Gear that can have a second set of options (`ItemData@dualOptionAble`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) second_sets: BTreeSet<u32>,
    /// How many lines of other gear an item can take (`ItemData@combineOptionValue`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) merge_limits: BTreeMap<u32, u32>,
    /// Gear made to give its lines away (`ItemData@isMaterialEquip`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) merge_materials: BTreeSet<u32>,
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) crystals: HashMap<u32, Crystal>,
    /// Sockets of gear that has any (`EquipmentData@countOfSlot`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) sockets: HashMap<u32, u32>,
    /// Worlds made for fighting other players (`ContinentData@channelType` `battleField` and
    /// `citywar`).
    #[serde(default)]
    pub(crate) battlefields: BTreeSet<i32>,
    /// Items players cannot pass on (`ItemData@tradable="false"`).
    #[serde(default)]
    pub(crate) untradable: BTreeSet<u32>,
    /// Items a guild bank takes (`ItemData@guildWarehouseStorable`).
    #[serde(default)]
    pub(crate) guild_storable: BTreeSet<u32>,
    /// Items players cannot destroy or dismantle (`ItemData@destroyable="false"`).
    #[serde(default)]
    pub(crate) indestructible: BTreeSet<u32>,
    /// `ItemData@maxStack` of items that stack (above 1).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) max_stacks: HashMap<u32, u32>,
    /// `ItemData@slotLimit` above zero: how many full stacks a character may own.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) stack_limits: HashMap<u32, u32>,
    /// `DecompositionData` row each item names (`ItemData@decompositionId`). Some rows do not
    /// exist.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) decompositions: HashMap<u32, u32>,
    /// Minutes an item lasts (`ItemData@periodInMinute`), from when it first reaches a bag.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) lifetimes: HashMap<u32, u32>,
    /// Items that end at a time the operator of a server set for an event
    /// (`ItemData@periodByWebAdmin`). GF does not ship these times.
    #[serde(default)]
    pub(crate) event_items: BTreeSet<u32>,
    /// Items with the same number here add their time to each other
    /// (`ItemData@periodItemCategoryId`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) lifetime_groups: HashMap<u32, u32>,
    /// Days an item teaches its skill for (`ItemData@linkSkillPeriodDay`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) skill_days: HashMap<u32, u32>,
    /// Hours an item must last to be traded (`RestrictionPeriodItemTrade`): 0 names the value of
    /// all items without their own.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) trade_hours: HashMap<u32, u32>,
    /// Items that bind to whoever receives them (`ItemData@boundType="Loot"`).
    #[serde(default)]
    pub(crate) bind_on_pickup: BTreeSet<u32>,
    /// Items that only serve quests (`ItemData@combatItemType="QUEST"`).
    #[serde(default)]
    pub(crate) quest_items: BTreeSet<u32>,
    /// The classes that can use an item (`ItemData@requiredClass`), one bit per class index;
    /// items for everybody are left out.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) class_masks: HashMap<u32, u32>,
    /// `ItemData@buyPrice` of items players can pass on, without fractions.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) buy_prices: HashMap<u32, i64>,
    /// What merchants pay (`ItemData@sellPrice`) for the items they take
    /// (`ItemData@storeSellable`); zero for those they take for nothing.
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) sell_prices: HashMap<u32, i64>,
    /// The profile slot whose gear an etching is made for (`ItemData@enchantEquipPart` of
    /// `combatItemType="EnchantSeal"`).
    #[serde(default, serialize_with = "serialize_ordered")]
    pub(crate) etchings: HashMap<u32, u32>,
    #[serde(default)]
    pub(crate) looks: Looks,
    #[serde(skip)]
    use_effects: HashMap<u32, ItemUseEffect>,
    /// Items that open the village list (`combatItemType="TELEPORT_TO_VILLAGE"`).
    #[serde(skip)]
    village_atlases: Vec<u32>,
    /// Scrolls that teleport their reader.
    #[serde(skip)]
    recalls: HashMap<u32, Recall>,
    /// Drops that take effect when picked up (`combatItemType="IMMEDIATE"`, such as motes).
    #[serde(skip)]
    pickup_effects: HashMap<u32, ItemUseEffect>,
    /// Linked common skill (`ItemData@linkSkillId`) played when using the item.
    #[serde(skip)]
    link_skills: HashMap<u32, i32>,
    /// Skillbook items (`combatItemType="SKILLBOOK"` / `category="skillbook"`) -> learned skill ID.
    #[serde(skip)]
    skillbooks: HashMap<u32, u32>,
    /// Items that pay for more bag slots, and for more slots of an extra pocket.
    #[serde(skip)]
    pub bag_slot_tickets: Vec<u32>,
    #[serde(skip)]
    pub pocket_slot_tickets: Vec<u32>,
    /// Tokens that open a shop when used (`combatItemType="MEDAL_USEABLE"`).
    #[serde(skip)]
    tokens: HashSet<u32>,
    /// Riding skill ID -> `VehicleId` from `item_use.json`.
    #[serde(skip)]
    vehicle_skills: HashMap<u32, u32>,
    /// Riding skill ID -> what the mount is like.
    #[serde(skip)]
    mounts: HashMap<u32, Mount>,
    /// Skillbook -> the level it asks for.
    #[serde(skip)]
    book_levels: HashMap<u32, i32>,
    #[serde(skip)]
    companions: HashMap<u32, CompanionItem>,
    #[serde(skip)]
    companion_styles: HashMap<u32, i32>,
    #[serde(skip)]
    companion_places: HashMap<u32, u32>,
}

/// `ItemData@combatItemType` of drops applied on pickup instead of entering the inventory.
const PICKUP_ITEM_TYPE: &str = "IMMEDIATE";

fn serialize_ordered<T: Serialize, S: Serializer>(
    map: &HashMap<u32, T>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    map.iter().collect::<BTreeMap<_, _>>().serialize(serializer)
}

impl ItemCatalog {
    pub fn from_cache(directory: &Path) -> io::Result<Self> {
        let equipment = read_json::<Vec<EquipmentStats>>(&directory.join("equipment_stats.json"))?;
        let combat_stats = equipment
            .iter()
            .map(|row| (row.item_id, row.combat))
            .collect();
        let uses = read_json::<Vec<ItemUse>>(&directory.join("item_use.json"))?;
        let (pickup, used): (Vec<&ItemUse>, Vec<&ItemUse>) = uses
            .iter()
            .filter(|row| !row.effect.is_empty())
            .partition(|row| row.combat_item_type.eq_ignore_ascii_case(PICKUP_ITEM_TYPE));
        let effects = |rows: Vec<&ItemUse>| {
            rows.into_iter()
                .map(|row| (row.template_id, row.effect.clone()))
                .collect::<HashMap<_, _>>()
        };
        let (use_effects, pickup_effects) = (effects(used), effects(pickup));
        let link_skills: HashMap<u32, i32> = uses
            .iter()
            .filter(|row| row.link_skill_id > 0)
            .map(|row| (row.template_id, row.link_skill_id))
            .collect();
        let recalls: HashMap<u32, Recall> = uses
            .iter()
            .filter_map(|row| Some((row.template_id, row.effect.recall?)))
            .collect();
        let skillbooks: HashMap<u32, u32> = uses
            .iter()
            .filter(|row| {
                row.link_skill_id > 0
                    && (row.combat_item_type.eq_ignore_ascii_case("SKILLBOOK")
                        || row.category.eq_ignore_ascii_case("skillbook"))
            })
            .map(|row| (row.template_id, row.link_skill_id as u32))
            .collect();
        let of_type = |kind: &str| -> Vec<u32> {
            uses.iter()
                .filter(|row| row.combat_item_type.eq_ignore_ascii_case(kind))
                .map(|row| row.template_id)
                .collect()
        };
        let bag_slot_tickets = of_type("INC_INVEN_SLOT");
        let pocket_slot_tickets = of_type("INC_POCKET_SLOT");
        let village_atlases = of_type("TELEPORT_TO_VILLAGE");
        let tokens: HashSet<u32> = of_type("MEDAL_USEABLE").into_iter().collect();
        let vehicle_skills: HashMap<u32, u32> = uses
            .iter()
            .filter(|row| row.link_skill_id > 0 && row.vehicle_id > 0)
            .map(|row| (row.link_skill_id as u32, row.vehicle_id))
            .collect();
        let mounts: HashMap<u32, Mount> = uses
            .iter()
            .filter_map(|row| Some((u32::try_from(row.link_skill_id).ok()?, row.mount?)))
            .collect();
        let book_levels: HashMap<u32, i32> = uses
            .iter()
            .filter(|row| row.required_level > 1)
            .map(|row| (row.template_id, row.required_level))
            .collect();
        let companions: HashMap<u32, CompanionItem> = uses
            .iter()
            .filter(|row| row.companion_id > 0)
            .map(|row| {
                let companion = CompanionItem {
                    companion: row.companion_id,
                    days: row.companion_days,
                };
                (row.template_id, companion)
            })
            .collect();
        let companion_styles: HashMap<u32, i32> = uses
            .iter()
            .filter(|row| row.companion_style > 0)
            .map(|row| (row.template_id, row.companion_style))
            .collect();
        let companion_places: HashMap<u32, u32> = uses
            .iter()
            .filter(|row| row.companion_places > 0)
            .map(|row| (row.template_id, row.companion_places))
            .collect();
        if let Some(mut items) = read_json::<Option<Self>>(&directory.join(ITEM_METADATA_FILE))? {
            items.combat_stats = combat_stats;
            items.use_effects = use_effects;
            items.pickup_effects = pickup_effects;
            items.recalls = recalls;
            items.village_atlases = village_atlases;
            items.link_skills = link_skills;
            items.skillbooks = skillbooks;
            items.vehicle_skills = vehicle_skills;
            items.mounts = mounts;
            items.book_levels = book_levels;
            items.companions = companions;
            items.companion_styles = companion_styles;
            items.companion_places = companion_places;
            items.bag_slot_tickets = bag_slot_tickets;
            items.pocket_slot_tickets = pocket_slot_tickets;
            items.tokens = tokens;
            return Ok(items);
        }
        Ok(Self {
            use_effects,
            pickup_effects,
            recalls,
            village_atlases,
            link_skills,
            skillbooks,
            vehicle_skills,
            mounts,
            book_levels,
            companions,
            companion_styles,
            companion_places,
            bag_slot_tickets,
            pocket_slot_tickets,
            tokens,
            combat_stats,
            cooldowns: equipment
                .iter()
                .filter(|row| row.cool_time_sec > 0)
                .map(|row| (row.item_id, row.cool_time_sec))
                .collect(),
            cooldown_groups: HashMap::new(),
            mix_timing: HashMap::new(),
            mixes: HashMap::new(),
            passivities: HashMap::new(),
            enchant_profiles: HashMap::new(),
            enchant_rows: HashMap::new(),
            enchant_limits: BTreeMap::new(),
            repair_rows: HashMap::new(),
            equipment_sets: HashMap::new(),
            rare_grades: HashMap::new(),
            wearers: HashMap::new(),
            slots: HashMap::new(),
            crests: BTreeMap::new(),
            crest_points: BTreeMap::new(),
            ranks: BTreeMap::new(),
            unique: BTreeSet::new(),
            bound_when_worn: BTreeSet::new(),
            costume_emotes: Vec::new(),
            option_pools: HashMap::new(),
            unidentified: HashMap::new(),
            identified_drops: BTreeSet::new(),
            fixed_options: BTreeSet::new(),
            enchant_scrolls: BTreeMap::new(),
            enchant_scroll_rows: BTreeMap::new(),
            second_sets: BTreeSet::new(),
            merge_limits: BTreeMap::new(),
            merge_materials: BTreeSet::new(),
            crystals: HashMap::new(),
            sockets: HashMap::new(),
            battlefields: BTreeSet::new(),
            untradable: BTreeSet::new(),
            guild_storable: BTreeSet::new(),
            indestructible: BTreeSet::new(),
            lifetimes: HashMap::new(),
            event_items: BTreeSet::new(),
            lifetime_groups: HashMap::new(),
            skill_days: HashMap::new(),
            trade_hours: HashMap::new(),
            max_stacks: HashMap::new(),
            stack_limits: HashMap::new(),
            decompositions: HashMap::new(),
            bind_on_pickup: BTreeSet::new(),
            quest_items: BTreeSet::new(),
            class_masks: HashMap::new(),
            buy_prices: HashMap::new(),
            sell_prices: HashMap::new(),
            etchings: HashMap::new(),
            looks: Looks::default(),
            equipment: equipment
                .into_iter()
                .map(|row| (row.item_id, row.item_level))
                .collect(),
            categories: uses
                .into_iter()
                .map(|row| (row.template_id, row.category))
                .collect(),
        })
    }

    /// The authored values of an item, before enchanting.
    pub fn combat_stats(&self, item_id: u32) -> EquipmentCombatStats {
        self.combat_stats.get(&item_id).copied().unwrap_or_default()
    }

    /// Who may wear item `template`.
    pub fn wearers(&self, template: u32) -> Wearers {
        self.wearers.get(&template).copied().unwrap_or_default()
    }

    /// Profile slot item `template` is worn in, if it can be worn. Earrings and rings have a
    /// second slot, 7 and 9.
    pub fn slot(&self, template: u32) -> Option<u32> {
        self.slots
            .get(&template)
            .copied()
            .or_else(|| category_slot(self.category(template)?))
    }

    /// Whether item `template` worn in `slot` is where it belongs. Nothing is known against
    /// items the catalog lacks.
    pub fn belongs_in(&self, template: u32, slot: u32) -> bool {
        self.category(template).is_none()
            || self
                .slot(template)
                .is_some_and(|own| slot == own || (matches!(own, 6 | 8) && slot == own + 1))
    }

    /// Whether a character wears item `template` only once.
    pub fn is_unique(&self, template: u32) -> bool {
        self.unique.contains(&template)
    }

    /// Whether item `template` is bound to whoever wears it, after a question.
    pub fn binds_when_worn(&self, template: u32) -> bool {
        self.bound_when_worn.contains(&template)
    }

    pub fn crystal(&self, template: u32) -> Option<&Crystal> {
        self.crystals.get(&template)
    }

    /// Whether crystal `template` stays bound to the kind of gear it was in.
    pub fn crystal_binds(&self, template: u32) -> bool {
        self.crystal(template).is_some_and(|crystal| crystal.binds)
    }

    /// Crystals item `template` can hold.
    pub fn sockets(&self, template: u32) -> u32 {
        self.sockets.get(&template).copied().unwrap_or_default()
    }

    /// Whether world `id` is made for fighting other players.
    pub fn is_battlefield(&self, id: i32) -> bool {
        self.battlefields.contains(&id)
    }

    /// Passivities item `template` itself grants while equipped, at any enchant level.
    pub fn passivities(&self, template: u32) -> &[i32] {
        self.passivities.get(&template).map_or(&[], Vec::as_slice)
    }

    /// The enchant row of `template` and the highest level it allows, if the item can be
    /// enchanted.
    pub fn enchant_row(&self, template: u32) -> Option<(i32, u32)> {
        let row = *self.enchant_rows.get(&template)?;
        Some((row, *self.enchant_limits.get(&row)?))
    }

    pub fn is_enchant_scroll(&self, item: u32) -> bool {
        self.enchant_scrolls.contains_key(&item)
    }

    /// The level that the scroll `item` gives a piece of gear of the kind `template` at `level`,
    /// at most the highest it can have. `None` when it does nothing for it, or nobody knows how
    /// often it does what.
    pub fn scrolled_level(&self, item: u32, template: u32, level: u32) -> Option<u32> {
        let (row, most) = self.enchant_row(template)?;
        let steps = self
            .enchant_scroll_rows
            .get(self.enchant_scrolls.get(&item)?)?;
        let [count] = steps.get(&row)?.get(&level)?[..] else {
            return None;
        };
        let raised = level.checked_add_signed(count)?.min(most);
        (raised > level).then_some(raised)
    }

    /// The repair row of `template`.
    pub fn repair_row(&self, template: u32) -> Option<i32> {
        self.repair_rows.get(&template).copied()
    }

    /// The pools of the options of `template`.
    pub(crate) fn option_pools(&self, template: u32) -> &[i32] {
        self.option_pools.get(&template).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn enchant_profile(&self, template: u32) -> Option<i32> {
        self.enchant_profiles.get(&template).copied()
    }

    pub(crate) fn equipment_set(&self, template: u32) -> Option<i32> {
        self.equipment_sets.get(&template).copied()
    }

    pub fn item_level(&self, template: u32) -> Option<i32> {
        self.equipment
            .get(&template)
            .copied()
            .filter(|&level| level > 0)
    }

    /// The highest level of any gear, without enchanting.
    pub fn highest_item_level(&self) -> i32 {
        self.equipment.values().copied().max().unwrap_or_default()
    }

    /// `ItemData@rareGrade` of `template`: 0 for common items, higher for rarer ones.
    pub fn rare_grade(&self, template: u32) -> u8 {
        self.rare_grades.get(&template).copied().unwrap_or_default()
    }

    /// Whether a guild bank takes `template`.
    pub fn is_guild_storable(&self, template: u32) -> bool {
        self.guild_storable.contains(&template)
    }

    /// Whether players may pass `template` on to each other (`ItemData@tradable`).
    pub fn is_tradable(&self, template: u32) -> bool {
        !self.untradable.contains(&template)
    }

    /// Whether players may destroy or dismantle `template` (`ItemData@destroyable`).
    pub fn is_destroyable(&self, template: u32) -> bool {
        !self.indestructible.contains(&template)
    }

    /// Seconds a new `template` lasts. `None` for good.
    pub fn lifetime(&self, template: u32) -> Option<i64> {
        self.lifetimes.get(&template).map(|&m| i64::from(m) * 60)
    }

    /// Whether `template` should end at a time that is not known. The server hands such items
    /// out for good.
    pub fn is_event_item(&self, template: u32) -> bool {
        self.event_items.contains(&template)
    }

    /// Items of the same group can add their time to each other. Stacks have no part in it.
    pub fn lifetime_group(&self, template: u32) -> Option<u32> {
        let group = self.lifetime_groups.get(&template).copied();
        group.filter(|_| self.max_stack(template) == 1)
    }

    /// Seconds a character keeps the skill that `template` teaches. `None` for good.
    pub fn skill_time(&self, template: u32) -> Option<i64> {
        let days = self.skill_days.get(&template)?;
        Some(i64::from(*days) * 86_400)
    }

    /// Hours an item with an end must have left to be traded.
    pub fn hours_to_trade(&self, template: u32) -> i64 {
        let hours = self.trade_hours.get(&template);
        let hours = hours.or_else(|| self.trade_hours.get(&0));
        hours.copied().map_or(0, i64::from)
    }

    /// The glyph `template` teaches.
    pub fn crest(&self, template: u32) -> Option<i32> {
        self.crests.get(&template).copied()
    }

    /// The glyph points `template` gives for good, and the level it asks for.
    pub fn crest_points(&self, template: u32) -> Option<(i32, i32)> {
        self.crest_points.get(&template).copied()
    }

    /// The rank of gear from 10 on.
    pub fn rank(&self, template: u32) -> Option<i32> {
        self.ranks.get(&template).copied()
    }

    /// The most one stack of `template` holds (`ItemData@maxStack`): 1 for items that do not
    /// stack.
    pub fn max_stack(&self, template: u32) -> u32 {
        self.max_stacks.get(&template).copied().unwrap_or(1)
    }

    /// The most a character may own of `template` (`ItemData@slotLimit` full stacks), if
    /// limited.
    pub fn own_limit(&self, template: u32) -> Option<u64> {
        let stacks = u64::from(*self.stack_limits.get(&template)?);
        Some(stacks * u64::from(self.max_stack(template)))
    }

    /// What one copy of a tradable `template` is worth (`ItemData@buyPrice`): the mail fee
    /// depends on it.
    pub fn buy_price(&self, template: u32) -> i64 {
        self.buy_prices.get(&template).copied().unwrap_or_default()
    }

    /// What the client shows as the sale price of one `template`, `None` when merchants do not
    /// take it. [`RuntimeCatalog::merchant_pays`](crate::RuntimeCatalog::merchant_pays) is what
    /// they pay here.
    pub(crate) fn sell_price(&self, template: u32) -> Option<i64> {
        self.sell_prices.get(&template).copied()
    }

    /// Whether the catalog knows stack sizes at all. Every catalog built from the client does.
    pub fn has_stack_sizes(&self) -> bool {
        !self.max_stacks.is_empty()
    }

    /// Whether `template` binds to the player who picks it up.
    pub fn binds_on_pickup(&self, template: u32) -> bool {
        self.bind_on_pickup.contains(&template)
    }

    pub fn is_quest_item(&self, template: u32) -> bool {
        self.quest_items.contains(&template)
    }

    /// Whether a character of `class` can use `template`.
    pub fn fits_class(&self, template: u32, class: i32) -> bool {
        self.class_masks
            .get(&template)
            .is_none_or(|mask| (0..32).contains(&class) && mask >> class & 1 != 0)
    }

    /// Gear: an item with an equipment level and no use cooldown (consumables have one).
    pub fn is_gear(&self, template: u32) -> bool {
        self.item_level(template).is_some() && self.cooldown_sec(template) == 0
    }

    pub fn cooldown_sec(&self, template: u32) -> i32 {
        self.cooldowns.get(&template).copied().unwrap_or_default()
    }

    pub fn cooldown_group(&self, template: u32) -> Option<u32> {
        self.cooldown_groups.get(&template).copied()
    }

    /// The profile slot whose gear the etching `template` is made for; earrings and rings by
    /// their first slot. `None` when it is no etching.
    pub fn etching_slot(&self, template: u32) -> Option<u32> {
        self.etchings.get(&template).copied()
    }

    /// The recipe that using `template` starts.
    pub fn mix(&self, template: u32) -> Option<&ItemMix> {
        self.mixes.get(&template)
    }

    pub fn mix_timing(&self, template: u32) -> Option<ItemMixTiming> {
        self.mix_timing.get(&template).copied()
    }

    /// HP, MP and abnormality effect of using `template`, from its linked skill.
    pub fn use_effect(&self, template: u32) -> Option<&ItemUseEffect> {
        self.use_effects.get(&template)
    }

    /// Whether `template` opens the list of villages (Village Atlas).
    pub fn is_village_atlas(&self, template: u32) -> bool {
        self.village_atlases.contains(&template)
    }

    /// The teleport of `template`, if it is a scroll.
    pub fn recall(&self, template: u32) -> Option<Recall> {
        self.recalls.get(&template).copied()
    }

    /// Effect of a drop that applies on pickup (`combatItemType="IMMEDIATE"`).
    pub fn pickup_effect(&self, template: u32) -> Option<&ItemUseEffect> {
        self.pickup_effects.get(&template)
    }

    pub fn category(&self, template: u32) -> Option<&str> {
        self.categories.get(&template).map(String::as_str)
    }

    /// Linked common skill (`ItemData@linkSkillId`) played when using `template`.
    pub fn link_skill(&self, template: u32) -> Option<i32> {
        self.link_skills.get(&template).copied()
    }

    /// Skill ID learned by using a skillbook item (`combatItemType="SKILLBOOK"`).
    pub fn skillbook_skill(&self, template: u32) -> Option<u32> {
        self.skillbooks.get(&template).copied()
    }

    /// The items that change how a character or its clothes look.
    pub fn looks(&self) -> &Looks {
        &self.looks
    }

    /// The companion using `template` gives.
    pub fn companion(&self, template: u32) -> Option<CompanionItem> {
        self.companions.get(&template).copied()
    }

    /// The emotes the costumes `worn` give a character of this race and gender.
    pub fn costume_emotes(&self, worn: &[u32], race: i32, gender: i32) -> Vec<u32> {
        let all = self.costume_emotes.iter();
        let own = all.filter(|one| (one.race, one.gender) == (race, gender));
        let own = own.filter(|one| worn.iter().any(|item| one.items.contains(item)));
        own.map(|one| one.emote).collect()
    }

    /// Whether this emote needs a costume.
    pub fn is_costume_emote(&self, emote: u32) -> bool {
        self.costume_emotes.iter().any(|one| one.emote == emote)
    }

    /// How many more companions using `template` makes room for.
    pub fn companion_places(&self, template: u32) -> Option<u32> {
        self.companion_places.get(&template).copied()
    }

    /// The kind of clothes for partners `template` is, which decides who can wear it.
    pub fn companion_style(&self, template: u32) -> Option<i32> {
        self.companion_styles.get(&template).copied()
    }

    /// Whether using `template` is meant to open a shop that takes it as payment.
    pub fn is_token(&self, template: u32) -> bool {
        self.tokens.contains(&template)
    }

    /// Vehicle ID mounted by casting `skill_id` (riding skill).
    pub fn vehicle_for_skill(&self, skill_id: u32) -> Option<u32> {
        self.vehicle_skills.get(&skill_id).copied()
    }

    /// What the mount of riding skill `skill_id` is like.
    pub fn mount(&self, skill_id: u32) -> Option<&Mount> {
        self.mounts.get(&skill_id)
    }

    /// The level at which a skillbook can be read.
    pub fn book_level(&self, template: u32) -> i32 {
        self.book_levels.get(&template).copied().unwrap_or(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_equipment_part_decides_the_slot_before_the_category() {
        // A mask sold as `magical`, a mask among the hair styles, a ring and a potion.
        let items: ItemCatalog = serde_json::from_str(
            r#"{"equipment":{},"cooldowns":{},"slots":{"1":15,"2":15},
                "categories":{"1":"magical","2":"style_hair","3":"ring","4":"combat"}}"#,
        )
        .unwrap();
        assert_eq!(
            [1, 2, 3, 4, 5].map(|item| items.slot(item)),
            [Some(15), Some(15), Some(8), None, None]
        );
        assert!(items.belongs_in(2, 15) && !items.belongs_in(2, 14));
        assert!(items.belongs_in(3, 8) && items.belongs_in(3, 9) && !items.belongs_in(3, 7));
        assert!(!items.belongs_in(4, 1));
        assert!(items.belongs_in(5, 1), "an item the catalog lacks");
        assert_eq!(part_slot("Weapon"), Some(1));
        assert_eq!(part_slot("STYLE_PARTNER"), None);
    }
    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the extraction.
    #[test]
    fn a_scroll_gives_what_its_row_names_up_to_the_highest_level() {
        let items: ItemCatalog = serde_json::from_str(
            r#"{"equipment":{},"categories":{},"cooldowns":{},
                "enchant_rows":{"7":1103},"enchant_limits":{"1103":15},
                "enchant_scrolls":{"1":10,"2":11},
                "enchant_scroll_rows":{"10":{"1103":{"0":[1],"13":[3],"14":[0],"15":[1]}},
                    "11":{"1103":{"0":[0,1]},"1104":{"1":[1]}}}}"#,
        )
        .unwrap();
        let levels = [0, 1, 13, 14, 15].map(|level| items.scrolled_level(1, 7, level));
        assert_eq!(levels, [Some(1), None, Some(15), None, None]);
        // Two counts by unknown chances, another row, other gear and no scroll.
        let nothing = [(2, 7, 0), (2, 7, 1), (1, 8, 0), (3, 7, 0)];
        for (scroll, gear, level) in nothing {
            assert_eq!(items.scrolled_level(scroll, gear, level), None);
        }
    }

    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn every_scroll_of_the_client_has_a_row() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let items = crate::RuntimeCatalog::load(&path).unwrap().items;
        let rows = &items.enchant_scroll_rows;
        assert_eq!((items.enchant_scrolls.len(), rows.len()), (231, 214));
        assert!(
            items
                .enchant_scrolls
                .values()
                .all(|row| rows.contains_key(row))
        );
        let certain = |row: &&BTreeMap<i32, BTreeMap<u32, Vec<i32>>>| {
            let mut steps = row.values().flat_map(|steps| steps.values());
            steps.all(|counts| counts.len() == 1)
        };
        assert_eq!(rows.values().filter(certain).count(), 137);
        // The scrolls of Frost Flower gear: weapon, body, hands and feet, from +0 to +1.
        for (scroll, row) in [(5405, 1137), (5406, 1139), (5407, 1138), (5408, 1140)] {
            let mut gear = items.enchant_rows.iter().filter(|gear| *gear.1 == row);
            let gear = *gear.next().unwrap().0;
            let levels = [0, 1].map(|level| items.scrolled_level(scroll, gear, level));
            assert_eq!(levels, [Some(1), None], "{scroll}");
        }
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn every_emote_of_a_costume_has_its_wearers() {
        let dir = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
        let catalog = crate::RuntimeCatalog::from_cache(Path::new(&dir)).unwrap();
        let items = &catalog.items;
        assert_eq!(items.costume_emotes.len(), 42);
        for one in &items.costume_emotes {
            let mut costumes = one.items.iter();
            assert!(
                costumes.any(|&item| items.slot(item) == Some(17)),
                "{}",
                one.emote
            );
            let any = *one.items.first().unwrap();
            let given = items.costume_emotes(&[any], one.race, one.gender);
            assert!(given.contains(&one.emote) && items.is_costume_emote(one.emote));
        }
        // The general emotes need none.
        assert!((1..=42).all(|emote| !items.is_costume_emote(emote)));
    }
}
