// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize, Serializer};

use crate::cache::read_json;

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
    #[serde(flatten)]
    effect: ItemUseEffect,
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

pub(crate) const ITEM_METADATA_FILE: &str = "item_metadata.json";

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct ItemMixTiming {
    pub duration_ms: u32,
    pub social: u32,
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
    /// Items players cannot pass on (`ItemData@tradable="false"`).
    #[serde(default)]
    pub(crate) untradable: BTreeSet<u32>,
    #[serde(skip)]
    use_effects: HashMap<u32, ItemUseEffect>,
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
    /// Riding skill ID -> `VehicleId` from `item_use.json`.
    #[serde(skip)]
    vehicle_skills: HashMap<u32, u32>,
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
        let vehicle_skills: HashMap<u32, u32> = uses
            .iter()
            .filter(|row| row.link_skill_id > 0 && row.vehicle_id > 0)
            .map(|row| (row.link_skill_id as u32, row.vehicle_id))
            .collect();
        if let Some(mut items) = read_json::<Option<Self>>(&directory.join(ITEM_METADATA_FILE))? {
            items.combat_stats = combat_stats;
            items.use_effects = use_effects;
            items.pickup_effects = pickup_effects;
            items.link_skills = link_skills;
            items.skillbooks = skillbooks;
            items.vehicle_skills = vehicle_skills;
            items.bag_slot_tickets = bag_slot_tickets;
            items.pocket_slot_tickets = pocket_slot_tickets;
            return Ok(items);
        }
        Ok(Self {
            use_effects,
            pickup_effects,
            link_skills,
            skillbooks,
            vehicle_skills,
            bag_slot_tickets,
            pocket_slot_tickets,
            combat_stats,
            cooldowns: equipment
                .iter()
                .filter(|row| row.cool_time_sec > 0)
                .map(|row| (row.item_id, row.cool_time_sec))
                .collect(),
            cooldown_groups: HashMap::new(),
            mix_timing: HashMap::new(),
            passivities: HashMap::new(),
            enchant_profiles: HashMap::new(),
            enchant_rows: HashMap::new(),
            enchant_limits: BTreeMap::new(),
            repair_rows: HashMap::new(),
            equipment_sets: HashMap::new(),
            rare_grades: HashMap::new(),
            wearers: HashMap::new(),
            untradable: BTreeSet::new(),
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

    /// The repair row of `template`.
    pub fn repair_row(&self, template: u32) -> Option<i32> {
        self.repair_rows.get(&template).copied()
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

    /// `ItemData@rareGrade` of `template`: 0 for common items, higher for rarer ones.
    pub fn rare_grade(&self, template: u32) -> u8 {
        self.rare_grades.get(&template).copied().unwrap_or_default()
    }

    /// Whether players may pass `template` on to each other (`ItemData@tradable`).
    pub fn is_tradable(&self, template: u32) -> bool {
        !self.untradable.contains(&template)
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

    pub fn mix_timing(&self, template: u32) -> Option<ItemMixTiming> {
        self.mix_timing.get(&template).copied()
    }

    /// HP, MP and abnormality effect of using `template`, from its linked skill.
    pub fn use_effect(&self, template: u32) -> Option<&ItemUseEffect> {
        self.use_effects.get(&template)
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

    /// Vehicle ID mounted by casting `skill_id` (riding skill).
    pub fn vehicle_for_skill(&self, skill_id: u32) -> Option<u32> {
        self.vehicle_skills.get(&skill_id).copied()
    }
}
