// SPDX-License-Identifier: AGPL-3.0-only
//! In-memory `RuntimeCatalog` loaded from the prebuilt `data/game_data` directory: items,
//! quests, skills, abnormalities, passivities, NPC templates, spawns, and villager services.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::Path,
};

use serde::{Deserialize, Deserializer, Serialize};

pub(crate) fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

use crate::{
    CombatCatalog, ConfiguredNpcRule, GatheringNode, ItemCatalog, QuestActor, QuestArea, Storefront,
};

mod abnormalities;
mod dungeon_matching;
mod ep;
mod gear;
pub use gear::WornItem;
mod journal;
mod load;
mod option_changes;
mod passive_triggers;
mod passivities;
mod polishing;
mod quest_types;
use quest_types::JournalObjective;
pub use quest_types::*;
mod adventure_coins;
mod boxes;
mod cards;
mod companions;
mod conversions;
mod crests;
mod cubes;
mod flights;
mod quests;
mod reach;
mod recipes;
mod reputations;
mod sales;
mod services;
mod skills;
mod vanguard;

pub(crate) use abnormalities::AbnormalityEntry;
pub use abnormalities::{
    AbnormalityStackTrigger, AbnormalityTick, AbnormalityTooltipValue, Aura, Barrier, Companion,
    FollowUp, FollowUpTime, HpChange, Rebirth, SkillEffect, StaminaOnEnd, StatEffect, StatLink,
    TickResource,
};
pub use adventure_coins::{AdventureCoins, CoinLevel};
pub use boxes::{BoxContents, BoxDraw, BoxKind, GoodRange, ItemBox, Opener, Recipients};
pub use cards::{
    BookLevel, BookReward, Card, CardRefusal, CardSet, CardSystem, Fusion, FusionKind, Mileage,
    Season,
};
pub use companions::{
    AdventureReward, AdventureRewards, AdventureRun, AdventureTicket, CareSlot,
    CompanionAdventures, CompanionArea, CompanionGrowth, Evolution,
};
pub use conversions::Conversion;
pub use crests::{Crest, CrestOwner};
pub use cubes::{Cube, Cubes, Refiner};
pub use dungeon_matching::{
    ClassRole, Composition, DungeonMatching, MatchRole, MatchedDungeon, RoleCounts,
};
pub use ep::{EpEffect, EpLevel, EpOwner, EpPage, EpPerk, EpPerkLevel, EpSystem};
pub use flights::{FlightMove, FlightNeed, FlightPosition, NpcFlight, NpcInteraction};
pub(crate) use gear::{
    EnchantEffect, EnchantProfile, EquipmentSet, GearStat, PassivityPool, SetEffect, StatRate,
};
pub use option_changes::{OptionChanges, OptionToken, TokenGroup, TokenKind};
pub use passive_triggers::PassiveTrigger;
pub(crate) use passivities::Passivity;
pub use passivities::{
    ConditionalPassive, CooldownCut, HitCondition, HitRestore, PassiveRegeneration,
    ReceivedAbnormality, Reflection, SkillCosts, SkillReach, SummonBonus, UseRestore,
};
pub use polishing::{PolishingEffect, PolishingScroll, SkillPolishing};
pub use recipes::{Material, Recipe};
pub use reputations::{Reputation, ReputationGood};
pub use services::{
    DocumentPage, FlightPath, FlightStage, FlightStep, TeleportCondition, TeleportDestination,
    VILLAGER_SERVICE_BANKER, VILLAGER_SERVICE_BROKER, VillageArrival,
};
pub use vanguard::{
    PayKind, RequestKind, RequestLetter, RequestLimits, RequestPay, RequestPlace, VanguardRequest,
    VanguardRules, WeeklyBonus,
};
mod world_content;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Workshop {
    pub recipes: Vec<WorkshopRecipe>,
    pub pocket_cost: i64,
    pub unbind_cost: i64,
    pub repair_per_point: i64,
    pub revive_wear: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopRecipe {
    pub operation: String,
    pub input: u32,
    pub required: u32,
    pub output: u32,
    pub amount: u32,
    pub cost: i64,
}

/// The pets and partners players can own (`ServantData`) and the room for them.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Companions {
    /// Companions a character can keep at first (`ServantConfig/Storage@initSize`).
    pub storage: u32,
    pub templates: Vec<CompanionTemplate>,
    #[serde(default)]
    pub abilities: Vec<CompanionAbility>,
    #[serde(default)]
    pub foods: Vec<CompanionFood>,
    /// The experience a pet needs for the next level, from level 1 on (`PetLevel`).
    #[serde(default)]
    pub levels: Vec<i32>,
    /// The windows for what companions use by themselves: food and presents, and potions for HP
    /// and for MP.
    #[serde(default)]
    pub auto_meals: Vec<CareSlot>,
    #[serde(default)]
    pub auto_potions: Vec<CareSlot>,
    #[serde(default)]
    pub growth: CompanionGrowth,
    #[serde(default)]
    pub adventures: CompanionAdventures,
}

/// Something a companion can do for its owner (`ServantSkill/AbilityInfo`).
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CompanionAbility {
    pub id: i32,
    /// What it does (`Ability@type`).
    pub work: i32,
    /// The player turns it on and off (`Category@type`).
    pub switch: bool,
    /// Only one of a kind can be on (`Category@kind`); 0 for none.
    pub kind: i32,
    /// A companion has one ability of each category at most.
    #[serde(default)]
    pub category: i32,
    /// The player can remove it.
    #[serde(default)]
    pub deletable: bool,
    /// What becomes of it when it moves to a partner; none for one that cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<AbilityTransfer>,
    /// The potions it uses by itself, the first one that is there (`Ability@value1`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub potions: Vec<u32>,
    /// It uses one below this part of the owner's HP or MP (`Ability@value2`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub below: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AbilityTransfer {
    pub ability: i32,
    pub price: i64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// What gives a companion energy back: food for pets, presents for partners.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CompanionFood {
    pub item: u32,
    pub energy: i32,
    pub partner: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CompanionTemplate {
    pub id: i32,
    /// A partner; otherwise a pet.
    pub partner: bool,
    pub npc: QuestNpc,
    pub max_energy: i32,
    #[serde(default)]
    pub max_level: i32,
    /// 0 for pets, 1 to 3 for partners (`rareGrade`).
    #[serde(default)]
    pub grade: i32,
    /// The kinds of clothes it can wear (`wearableStyleId`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<i32>,
    /// `defaultName`, a reference the client resolves (`@servant:1`).
    pub name: String,
}

impl Companions {
    pub fn get(&self, id: i32) -> Option<&CompanionTemplate> {
        self.templates.iter().find(|template| template.id == id)
    }

    pub fn ability(&self, id: i32) -> Option<&CompanionAbility> {
        self.abilities.iter().find(|ability| ability.id == id)
    }

    /// What `item` gives back to a partner, or to a pet.
    pub fn food(&self, item: u32, partner: bool) -> Option<&CompanionFood> {
        let mut foods = self.foods.iter();
        foods.find(|food| (food.item, food.partner) == (item, partner))
    }
}

/// Prices of more bag and pocket slots, each list by expansion step.
#[derive(Clone, Default)]
pub struct InventoryExpansion {
    pub bag_gold: Vec<i64>,
    pub bag_tickets: Vec<u32>,
    pub pocket_tickets: Vec<u32>,
}

/// What dismantling an item gives (`DecompositionData`).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Decomposition {
    pub id: u32,
    pub fixed: Vec<FixedOutput>,
}

impl Decomposition {
    /// Fixed outputs of an item at `enchant`.
    pub fn fixed_at(&self, enchant: u32) -> impl Iterator<Item = &FixedOutput> {
        self.fixed
            .iter()
            .filter(move |output| output.enchant == enchant)
    }
}

/// An output every item at `enchant` gives.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FixedOutput {
    pub enchant: u32,
    pub item_id: u32,
    pub amount: u32,
}

/// What founding a guild takes, and the steps of its level and size (`GuildConfig`).
#[derive(Clone, Default)]
pub struct GuildRules {
    /// The level and money a founder needs; `None` without the data.
    pub founding: Option<(i32, i64)>,
    /// Experience that reaches each guild level.
    pub level_exp: BTreeMap<i32, i64>,
    /// Accounts that make a guild of each size.
    pub size_accounts: BTreeMap<i32, i64>,
    pub perks: BTreeMap<i32, GuildPerk>,
}

/// What some guild skills do for the guild itself, by the type of their passivity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildEffect {
    /// Tabs of the guild bank.
    BankTabs = 502,
    /// Accounts more that the guild takes in.
    Accounts = 503,
}

/// A skill a guild learns with its points.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GuildPerk {
    /// The skill, or the passivity every member has.
    pub id: i32,
    /// Somebody uses it; the others work by themselves.
    pub active: bool,
    /// The guild level it needs.
    pub level: i32,
    pub points: i64,
    /// The rank before, which it replaces.
    pub previous: Option<i32>,
}

impl GuildRules {
    /// Experience at which a guild of `level` reaches the next one; 0 at the last level.
    pub fn next_level_exp(&self, level: i32) -> i64 {
        self.level_exp.get(&(level + 1)).copied().unwrap_or(0)
    }

    /// The highest level a guild with `exp` in all has reached.
    pub fn level(&self, exp: i64) -> i32 {
        let reached = self.level_exp.iter().filter(|&(_, &needed)| exp >= needed);
        reached.map(|(&level, _)| level).max().unwrap_or(1)
    }

    /// The perks of `learned` that no other one replaces.
    pub fn current_perks<'a>(&'a self, learned: &'a [i32]) -> impl Iterator<Item = &'a GuildPerk> {
        let known = learned.iter().filter_map(|id| self.perks.get(id));
        known.filter(|perk| !self.replaced(perk.id, learned))
    }

    /// Whether one of `learned` replaces perk `id`.
    pub fn replaced(&self, id: i32, learned: &[i32]) -> bool {
        let mut known = learned.iter().filter_map(|id| self.perks.get(id));
        known.any(|perk| perk.previous == Some(id))
    }

    /// The size step of a guild with members of `accounts` accounts.
    pub fn size(&self, accounts: usize) -> i32 {
        self.size_accounts
            .iter()
            .take_while(|&(_, &over)| accounts as i64 >= over)
            .last()
            .map_or(0, |(&size, _)| size)
    }

    /// The least accounts of a guild of `size`, and those that make it larger.
    pub fn accounts_of(&self, size: i32) -> Option<(i64, i64)> {
        let least = *self.size_accounts.get(&size)?;
        let larger = self.size_accounts.range(size + 1..).next();
        Some((least, larger.map_or(i64::MAX, |(_, &accounts)| accounts)))
    }
}

#[derive(Default)]
pub struct RuntimeCatalog {
    decompositions: HashMap<u32, Decomposition>,
    boxes: HashMap<u32, ItemBox>,
    recipes: HashMap<i32, Recipe>,
    /// The recipe each design teaches.
    designs: HashMap<u32, i32>,

    ep: EpSystem,
    pub inventory_expansion: InventoryExpansion,
    pub option_changes: OptionChanges,
    pub cards: CardSystem,
    pub conversions: Vec<Conversion>,
    pub cubes: Cubes,
    pub companions: Companions,
    pub dungeon_matching: DungeonMatching,
    pub guild_rules: GuildRules,
    pub workshop: Workshop,
    pub items: ItemCatalog,
    pub combat: CombatCatalog,
    quests: HashMap<i32, JournalQuest>,
    encounters: HashMap<i32, BTreeMap<(i32, i32), Vec<EncounterSpawn>>>,
    opening_quests: HashMap<i32, OpeningQuest>,
    work_objects: HashMap<i32, QuestWorkObject>,
    work_headings: HashMap<i32, Vec<(QuestPosition, i16)>>,
    quest_collections: HashMap<i32, Vec<QuestPosition>>,
    quests_by_territory: HashMap<i32, Vec<i32>>,
    class_skills: HashMap<i32, Vec<SkillGrant>>,
    /// See [`RuntimeCatalog::learn_level`]; worked out on first use.
    learn_levels: std::sync::OnceLock<HashMap<(u32, u32), i32>>,
    template_skills: HashMap<u32, Vec<u64>>,
    storefronts: Vec<Storefront>,
    gathering_nodes: HashMap<i32, Vec<GatheringNode>>,
    quest_actors: Vec<QuestActor>,
    document_texts: HashMap<u32, DocumentPage>,
    /// Who has something to say in the client's own texts.
    speakers: HashSet<QuestNpc>,
    villager_services: HashMap<QuestNpc, u16>,
    quests_by_npc: HashMap<QuestNpc, Vec<i32>>,
    /// Whom some quest task sends the player to.
    quest_contacts: HashSet<QuestNpc>,
    shop_items: Vec<ShopCatalogItem>,
    /// See [`RuntimeCatalog::merchant_pays`]; worked out on first use.
    sale_limits: std::sync::OnceLock<sales::SaleLimits>,
    /// What the trade broker takes.
    pub broker: crate::Broker,
    abnormalities: HashMap<u32, AbnormalityEntry>,
    crests: HashMap<i32, Crest>,
    passivities: HashMap<i32, Passivity>,
    skill_polishings: BTreeMap<i32, SkillPolishing>,
    /// Passivities that turn a skill into another one, by the skill they lead to.
    replacements: HashMap<u32, Vec<i32>>,
    enchant_profiles: HashMap<i32, EnchantProfile>,
    passivity_pools: HashMap<i32, PassivityPool>,
    equipment_sets: HashMap<i32, Vec<SetEffect>>,
    crest_points: std::collections::BTreeMap<i32, i32>,
    achievements: Vec<Achievement>,
    flight_paths: HashMap<i32, FlightPath>,
    /// The Pegasus of each flight path.
    pegasi: HashMap<i32, i32>,
    teleport_destinations: HashMap<i32, TeleportDestination>,
    vanguard: VanguardRules,
    pub adventure_coins: AdventureCoins,
    reputations: Vec<Reputation>,
    npc_interactions: HashMap<u32, NpcInteraction>,
    npc_flights: HashMap<u32, NpcFlight>,
    /// See [`RuntimeCatalog::open_requests`], by place; worked out on first use.
    open_requests: std::sync::OnceLock<Vec<usize>>,
    /// The skills that tasks ask to hit somebody with.
    skills_to_hit_with: std::sync::OnceLock<std::collections::HashSet<u32>>,
    /// See [`RuntimeCatalog::is_requested`].
    requested: std::sync::OnceLock<HashSet<QuestNpc>>,
    /// See [`RuntimeCatalog::offered_dungeons`], by place; worked out on first use.
    offered_dungeons: std::sync::OnceLock<Vec<usize>>,
}

/// An achievement with its conditions and rewards (`AchievementList`).
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Achievement {
    pub id: i32,
    #[serde(default)]
    pub classes: String,
    /// The quest of a single quest-completion condition (template 4012), when that is all.
    #[serde(default)]
    pub quest_id: i32,
    #[serde(default)]
    pub reward_items: Vec<QuestRewardItem>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub points: i32,
    #[serde(default)]
    pub money: i64,
    /// The title the achievement unlocks.
    #[serde(default)]
    pub title: i32,
    /// The achievement adds bag slots.
    #[serde(default)]
    pub extra_slots: bool,
    /// Accomplished by any one condition instead of all of them.
    #[serde(default)]
    pub any_condition: bool,
    #[serde(default)]
    pub conditions: Vec<AchievementCondition>,
}

/// One achievement condition: a state `check` or an event `count` of `template` that must
/// reach `value`.
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AchievementCondition {
    pub id: i32,
    #[serde(default)]
    pub count: bool,
    pub template: i32,
    /// The authored `value1`: a level, quest, abnormality or item.
    #[serde(default)]
    pub param: i64,
    #[serde(default)]
    pub value: i64,
}

impl Achievement {
    /// Empty and `common` class lists apply to every class.
    pub fn eligible(&self, class: i32) -> bool {
        let classes = self.classes.trim();
        classes.is_empty()
            || classes.eq_ignore_ascii_case("common")
            || classes
                .split([',', '|'])
                .filter_map(|name| crate::runtime_extraction::class_index(name.trim()))
                .any(|index| index == class)
    }
}

/// A class skill the character has not reached yet.
pub struct LearnableSkill {
    pub skill_id: u64,
    pub is_active: bool,
    pub required_level: i32,
    pub cost: u32,
    pub prev_skill_id: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ShopCatalogItem {
    #[serde(alias = "templateId")]
    pub template_id: u32,
    #[serde(alias = "name", default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(alias = "shopCategory", default, deserialize_with = "null_to_default")]
    pub shop_category: String,
    #[serde(alias = "rawCategory", default, deserialize_with = "null_to_default")]
    pub raw_category: String,
    #[serde(alias = "source", default, deserialize_with = "null_to_default")]
    pub source: String,
    #[serde(alias = "price", default, deserialize_with = "null_to_default")]
    pub price: u32,
    #[serde(alias = "amount", default = "default_shop_amount")]
    pub amount: u32,
}

fn default_shop_amount() -> u32 {
    1
}

#[derive(Deserialize)]
struct GameplayRules {
    #[serde(rename = "Storefronts", alias = "storefronts", default)]
    storefronts: Vec<Storefront>,
    #[serde(rename = "GatheringNodes", alias = "gatheringNodes", default)]
    gathering_nodes: Vec<GatheringNode>,
    #[serde(rename = "QuestActors", alias = "questActors", default)]
    quest_actors: Vec<QuestActor>,
    #[serde(rename = "Npcs", alias = "npcs", default)]
    npcs: Vec<ConfiguredNpcRule>,
}

impl RuntimeCatalog {
    /// What dismantling `item` gives; `None` for items that cannot be dismantled.
    pub fn decomposition(&self, item: u32) -> Option<&Decomposition> {
        self.decompositions
            .get(self.items.decompositions.get(&item)?)
    }

    /// Counts after deserialization, filtering and key collisions.
    pub fn projection_counts(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("AchievementList", self.achievements.len()),
            ("Quest", self.quests.len()),
            ("ItemData", self.items.categories.len()),
            ("NpcData", self.combat.npc_template_count()),
            ("SkillData", self.combat.player_skill_count()),
            (
                "SkillGetConList",
                self.class_skills.values().map(Vec::len).sum(),
            ),
            ("CrestData", self.crests.len()),
            ("Passivity", self.passivities.len()),
            ("SkillPolishingList", self.skill_polishings.len()),
            ("EpPerk", self.ep.perks.len()),
            ("EventMatching", self.vanguard.requests.len()),
            ("Abnormality", self.abnormalities.len()),
            ("WorkObjectData", self.work_objects.len()),
        ])
    }
}

#[cfg(test)]
mod rank_tests {
    use super::current_ranks;

    #[test]
    fn keeps_the_highest_rank_of_each_active_skill() {
        let skills = vec![
            (10100, true),
            (10200, true),
            (11200, true),
            (10101, true),
            (9020100, true),
            (19100, false),
            (19101, false),
        ];
        assert_eq!(
            current_ranks(skills),
            [
                (11200, true),
                (10101, true),
                (9020100, true),
                (19100, false),
                (19101, false)
            ]
        );
    }
}
