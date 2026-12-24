// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
};

use serde::Serialize;

use crate::{
    BrokerItem, Document, Element, ItemCatalog, broker,
    cache::ShopCatalogItem,
    items::{
        Crystal, CrystalPart, EquipmentCombatStats, EquipmentStats, ItemMix, ItemMixTiming, Mount,
        Recall, RecallTarget, Wearers, Wings, category_slot, part_slot,
    },
    looks::{Brightness, Coupon, DyeChoice, DyeList, FacePart, FaceParts, LookVoucher, Style},
};

use super::{
    Attributes, fields, first_child, quests::Node, read_position, rows, sheets, travel::Regions,
};

#[derive(Clone, Copy, Default)]
struct EquipmentTemplate {
    combat: EquipmentCombatStats,
    level: i32,
    slot: Option<u32>,
    sockets: u32,
}

/// Times, motions and recipes of `ItemMixData` by the number of the recipe. What a row does not
/// say stands in the row `Common`. Without materials there is nothing to combine.
fn item_mixes(doc: &Document) -> io::Result<(HashMap<u32, ItemMixTiming>, HashMap<u32, ItemMix>)> {
    let amount = |node: Node<'_>, item: &str, count: &str| -> io::Result<Option<(u32, u32)>> {
        let item = node.number::<u32>(item)?.filter(|&item| item > 0);
        Ok(item.zip(node.number::<u32>(count)?.filter(|&count| count > 0)))
    };
    let (mut timings, mut mixes) = (HashMap::new(), HashMap::new());
    for sheet in sheets(doc, "ItemMixData")? {
        let sheet = Node::new(doc, sheet);
        let common = sheet.child("Common")?;
        let common = |key: &str| -> io::Result<u32> { Ok(common.number(key)?.unwrap_or_default()) };
        let ends = [common("successSocial")?, common("failedSocial")?];
        for recipe in sheet.children()? {
            let Some(id) = recipe.number::<u32>("itemMixId")?.filter(|&id| id > 0) else {
                continue;
            };
            let own = |key: &str| -> io::Result<u32> {
                recipe.number(key)?.map_or_else(|| common(key), Ok)
            };
            let timing = ItemMixTiming {
                duration_ms: own("progressTime")?.saturating_mul(1_000),
                social: own("progressSocial")?,
            };
            timings.entry(id).or_insert(timing);
            let mut materials = Vec::new();
            for material in recipe.child("Materials")?.children()? {
                materials.extend(amount(material, "itemId", "count")?);
            }
            let result = recipe.child("Result")?;
            let made = amount(result, "successItemId", "successCount")?;
            let chance = recipe.number::<f64>("successRate")?.unwrap_or_default();
            let Some(made) = made.filter(|_| !materials.is_empty() && chance > 0.0) else {
                continue;
            };
            mixes.entry(id).or_insert(ItemMix {
                duration_ms: timing.duration_ms,
                social: timing.social,
                chance: chance.min(1.0),
                materials,
                uses_start: true,
                ends,
                result: made,
                failure: amount(result, "failedItemId", "failedCount")?,
            });
        }
    }
    Ok((timings, mixes))
}

/// Whether combining with an item of this `combatItemType` uses it up beside the materials.
fn uses_start(kind: &str) -> bool {
    !["ENCHANT_MATERIAL", "HEROPIECE"].contains(&kind)
}

/// What each row of enchantment scrolls does: by the enchant row of the gear and its level the
/// numbers of levels that may come.
type ScrollRows = BTreeMap<i32, BTreeMap<i32, BTreeMap<u32, Vec<i32>>>>;

fn enchant_scrolls(doc: &Document) -> io::Result<ScrollRows> {
    let mut found = ScrollRows::new();
    for sheet in sheets(doc, "EquipmentEnchantScroll")? {
        for scroll in doc.children(sheet)? {
            let id = fields(doc, Some(scroll))?.integer("id", 0);
            for gear in doc.children(scroll)? {
                let row = fields(doc, Some(gear))?.integer("id", 0);
                for step in doc.children(gear)? {
                    let level = fields(doc, Some(step))?.number("enchantStep");
                    let mut counts = Vec::new();
                    for count in doc.children(step)? {
                        counts.push(fields(doc, Some(count))?.integer("count", 0));
                    }
                    let steps = found.entry(id).or_default().entry(row).or_default();
                    steps.entry(level).or_insert(counts);
                }
            }
        }
    }
    Ok(found)
}

/// The colours of dyes and how long they stay.
fn read_dyes(doc: &Document, items: &mut ItemCatalog) -> io::Result<()> {
    let mut brightness = Brightness::default();
    let mut colours = HashMap::new();
    for sheet in sheets(doc, "ChangeColorData")? {
        let whole = fields(doc, Some(sheet))?;
        for (field, value) in [
            ("maxBrightnessFactor", &mut brightness.most),
            ("brightnessFactor", &mut brightness.drawn),
        ] {
            let read = whole.float_or_text(field);
            if read.is_finite() && read >= 1.0 {
                *value = read as f32;
            }
        }
        for colour in doc.children(sheet)? {
            let row = fields(doc, Some(colour))?;
            let parts: Vec<f32> = row
                .text("colorVar")
                .split(',')
                .filter_map(|part| part.trim().parse().ok())
                .collect();
            if let [red, green, blue, ..] = parts[..] {
                let packed = brightness.pack([red, green, blue]);
                colours.insert(row.number("id"), packed);
            }
        }
    }
    for sheet in sheets(doc, "ChangeColorListData")? {
        let least: u32 = fields(doc, Some(sheet))?.number("randomMinValue");
        brightness.least_part = u8::try_from(least).unwrap_or(brightness.least_part);
        for list in doc.children(sheet)? {
            let row = fields(doc, Some(list))?;
            let (id, life) = (row.number("id"), row.text("lifeItem"));
            let hours = life.trim().parse::<u32>().ok().filter(|&hours| hours > 0);
            let Some(choice) = DyeChoice::parse(row.text("selectOption")) else {
                continue;
            };
            if id == 0 || hours.is_none() && life != "unlimit" {
                continue;
            }
            let listed = row.text("colorId").split(',');
            let listed = listed.filter_map(|colour| colours.get(&colour.trim().parse().ok()?));
            let list = DyeList {
                choice,
                colours: listed.copied().collect(),
                hours,
            };
            items.looks.dye_lists.insert(id, list);
        }
    }
    items.looks.brightness = brightness;
    Ok(())
}

/// Which characters there are, and what their faces are made of.
fn read_bodies(doc: &Document, items: &mut ItemCatalog) -> io::Result<()> {
    rows(doc, "UserData", |row| {
        let race = super::race_index(row.text("race"));
        let gender = super::gender_index(row.text("gender"));
        let class = super::class_index(row.text("class"));
        if let (Some(race), Some(gender), Some(class)) = (race, gender, class) {
            items.looks.characters.insert((race, gender, class));
        }
    })?;
    for sheet in sheets(doc, "PCCustomizePreset")? {
        for race in Node::new(doc, sheet).children()? {
            let Some(whose) = super::race_index(&race.value("race")?) else {
                continue;
            };
            for body in race.children()? {
                let Some(gender) = super::gender_index(&body.value("gender")?) else {
                    continue;
                };
                let numbers = |list: &str| -> io::Result<std::collections::BTreeSet<u8>> {
                    let mut numbers = std::collections::BTreeSet::new();
                    for entry in body.child(list)?.children()? {
                        numbers.extend(entry.number::<u8>("id")?);
                    }
                    Ok(numbers)
                };
                let mut parts = FaceParts {
                    skins: numbers("SkinToneList")?,
                    hairs: numbers("HairList")?,
                    hair_tones: numbers("HairToneList")?,
                    ..Default::default()
                };
                for face in numbers("FaceList")? {
                    parts.faces.insert(face, Default::default());
                }
                for (kind, list) in ["DecalList", "DecoList"].into_iter().enumerate() {
                    for face in body.child(list)?.children()? {
                        let known = face.number::<u8>("id")?;
                        let Some(on_face) = known.and_then(|id| parts.faces.get_mut(&id)) else {
                            continue;
                        };
                        for entry in face.children()? {
                            on_face[kind].extend(entry.number::<u8>("id")?);
                        }
                    }
                }
                items.looks.faces.push(((whose, gender), parts));
            }
        }
    }
    Ok(())
}

/// The coupons for hair, faces and their colours.
fn read_coupons(doc: &Document, items: &mut ItemCatalog) -> io::Result<()> {
    for sheet in sheets(doc, "ChangeLookData")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let item = row.number("itemTemplateId");
            let Some(part) = FacePart::parse(row.text("category")).filter(|_| item > 0) else {
                continue;
            };
            let mut styles = Vec::new();
            for body in doc.children(entry)? {
                let whose = fields(doc, Some(body))?;
                let race = super::race_index(whose.text("race"));
                let gender = super::gender_index(whose.text("gender"));
                let (Some(race), Some(gender)) = (race, gender) else {
                    continue;
                };
                let mut listed = Vec::new();
                for style in doc.children(body)? {
                    let style = fields(doc, Some(style))?;
                    let number = |field| u8::try_from(style.integer(field, -1)).ok();
                    if let Some(id) = number("id") {
                        let hair_tone = number("optionalHairToneId");
                        listed.push(Style { id, hair_tone });
                    }
                }
                styles.push(((race, gender), listed));
            }
            let coupon = Coupon {
                part,
                drawn: row.number("selectCount") == 0,
                may_refuse: row.flag("resultCancel"),
                styles,
            };
            items.looks.coupons.insert(item, coupon);
        }
    }
    Ok(())
}

fn read_items(
    doc: &Document,
    items: &mut ItemCatalog,
    mut visit: impl FnMut(u32, &Attributes, Option<EquipmentStats>),
) -> io::Result<()> {
    let mut templates = HashMap::new();
    let (mixes, recipes) = item_mixes(doc)?;
    rows(doc, "EquipmentData", |row| {
        let id = row.number("equipmentId");
        if id > 0 {
            templates.insert(
                id,
                EquipmentTemplate {
                    combat: base_values(&row),
                    level: row.number("level") as i32,
                    slot: part_slot(row.text("part")),
                    sockets: row.number("countOfSlot"),
                },
            );
        }
    })?;
    let groups = equipment_groups(doc)?;
    read_dyes(doc, items)?;
    read_bodies(doc, items)?;
    read_coupons(doc, items)?;
    let mut effects = HashMap::new();
    rows(doc, "CustomizingItems", |row| {
        let id = row.number("id");
        if id > 0 {
            let chance = row.float_or_text("destroyProbOnDead");
            effects.insert(id, (passivity_list(&row, "passivityLink"), chance));
        }
    })?;
    for sheet in sheets(doc, "RestrictionPeriodItemTrade")? {
        for entry in doc.children(sheet)? {
            let default = fields(doc, Some(entry))?.number("hour");
            if default > 0 {
                items.trade_hours.insert(0, default);
            }
            for item in doc.children(entry)? {
                let item = fields(doc, Some(item))?;
                items
                    .trade_hours
                    .insert(item.number("templateId"), item.number("hour"));
            }
        }
    }
    for sheet in sheets(doc, "SocialData")? {
        let limited = super::first_child(doc, Some(sheet), "LimitedList")?;
        for entry in limited
            .map(|list| doc.children(list))
            .transpose()?
            .into_iter()
            .flatten()
        {
            let row = fields(doc, Some(entry))?;
            let race = super::race_index(row.text("limitedRace"));
            let gender = super::gender_index(row.text("limitedGender"));
            let emote = fields(doc, super::first_child(doc, Some(entry), "Social")?)?.number("id");
            if let (Some(race), Some(gender)) = (race, gender)
                && emote > 0
            {
                items.costume_emotes.push(crate::CostumeEmote {
                    emote,
                    race,
                    gender,
                    items: super::option_changes::item_ids(&row, "limitedEquipItem")
                        .into_iter()
                        .collect(),
                });
            }
        }
    }
    rows(doc, "ContinentData", |row| {
        if ["battleField", "citywar"].contains(&row.text("channelType")) {
            items.battlefields.insert(row.integer("id", 0));
        }
    })?;
    rows(doc, "MaterialEnchantData", |row| {
        let id = row.integer("materialEnchantId", 0);
        if id > 0 {
            let limit = row.number("maxEnchantCount");
            items.enchant_limits.insert(id, limit);
        }
    })?;
    items.enchant_scroll_rows = enchant_scrolls(doc)?;
    rows(doc, "ItemData", |row| {
        let id = row.number("id");
        if id == 0 {
            return;
        }
        let cooldown = row.integer("coolTime", 0).max(0);
        if cooldown > 0 {
            items.cooldowns.entry(id).or_insert(cooldown);
        }
        let group = row.number("coolTimeGroup");
        if group > 0 {
            items.cooldown_groups.entry(id).or_insert(group);
        }
        if let Some(timing) = mixes.get(&row.number("itemMixId")) {
            items.mix_timing.entry(id).or_insert(*timing);
        }
        if let Some(recipe) = recipes.get(&row.number("itemMixId")) {
            let uses_start = tera_assets::combining_uses_start(id)
                .unwrap_or_else(|| uses_start(row.text("combatItemType")));
            items.mixes.entry(id).or_insert_with(|| ItemMix {
                uses_start,
                ..recipe.clone()
            });
        }
        let category = row.text("category");
        if !category.is_empty() {
            items
                .categories
                .entry(id)
                .or_insert_with(|| category.to_owned());
        }
        let passivities = item_passivities(&row);
        if !passivities.is_empty() {
            items.passivities.entry(id).or_insert(passivities);
        }
        for (link, items) in [
            ("linkEnchantId", &mut items.enchant_profiles),
            ("linkMaterialEnchantId", &mut items.enchant_rows),
            ("linkMaterialRepairId", &mut items.repair_rows),
            ("equipmentSetId", &mut items.equipment_sets),
        ] {
            let link = row.integer(link, 0);
            if link > 0 {
                items.entry(id).or_insert(link);
            }
        }
        if let Ok(grade) = u8::try_from(row.integer("rareGrade", 0))
            && grade > 0
        {
            items.rare_grades.entry(id).or_insert(grade);
        }
        let kind = row.text("combatItemType");
        // Etchings ask for a level of the gear they go onto.
        let etching = kind.eq_ignore_ascii_case("EnchantSeal");
        if kind == "CUSTOM" || etching || kind.starts_with("EQUIP_") {
            let wearers = wearers(&row);
            if wearers != Wearers::default() {
                items.wearers.entry(id).or_insert(wearers);
            }
        }
        let scroll = row.integer("combatItemArg1", 0);
        if kind == "EquipmentEnchantScroll" && scroll > 0 {
            items.enchant_scrolls.entry(id).or_insert(scroll);
        }
        let link = row.integer("linkCrestId", 0);
        if kind == "CREST" && link > 0 {
            items.crests.insert(id, link);
        } else if kind == "CREST_POINT" && link > 0 {
            // Here the link is the number of points.
            let level = row.integer("requiredLevel", 1);
            items.crest_points.insert(id, (link, level));
        }
        if let Some(voucher) = LookVoucher::parse(kind) {
            items.looks.vouchers.insert(id, voucher);
        }
        let list = row.number("linkChangeColorListId");
        if kind == "CHANGE_COLOR_ITEM" && list > 0 {
            items.looks.dyes.insert(id, list);
        }
        if row.flag("changeColorEnable") {
            items.looks.dyeable.insert(id);
        }
        let bound = row.text("boundType");
        if bound.eq_ignore_ascii_case("Equip") {
            items.bound_when_worn.insert(id);
        }
        if kind == "CUSTOM"
            && let Some(part) = CrystalPart::parse(row.text("requiredEquipmentType"))
            && let Some((passivities, chance)) = effects.get(&row.number("linkCustomizingId"))
        {
            items.crystals.entry(id).or_insert_with(|| Crystal {
                part,
                passivities: passivities.clone(),
                death_chance: if chance.is_finite() { *chance } else { 0.0 },
                binds: bound.eq_ignore_ascii_case("EquipToItem"),
            });
        }
        if kind.starts_with("EQUIP_") {
            let rank = row.integer("rank", 0);
            if rank >= 10 {
                items.ranks.insert(id, rank);
            }
            // Enchant scrolls carry the attribute too.
            let pools = passivity_list(&row, "linkPassivityCategoryId");
            if !pools.is_empty() {
                items.option_pools.entry(id).or_insert(pools);
            }
            let grade = row.number("unidentifiedItemGrade");
            if grade > 0 {
                items.unidentified.entry(id).or_insert(grade);
                if row.flag("dropIdentify") {
                    items.identified_drops.insert(id);
                }
            }
            if row.flag("dualOptionAble") {
                items.second_sets.insert(id);
            }
            if row.flag("isMaterialEquip") {
                items.merge_materials.insert(id);
            }
            let lines = row.number("combineOptionValue");
            if lines > 0 {
                items.merge_limits.entry(id).or_insert(lines);
            }
            if row.flag("optionResetDisable") {
                items.fixed_options.insert(id);
            }
            let template = templates.get(&row.number("linkEquipmentId"));
            if let Some(sockets) = template.map(|gear| gear.sockets).filter(|&n| n > 0) {
                items.sockets.entry(id).or_insert(sockets);
            }
            if let Some(slot) = template.and_then(|gear| gear.slot)
                && category_slot(category) != Some(slot)
            {
                items.slots.entry(id).or_insert(slot);
            }
            if row.flag("uniqueEquippedItem") {
                items.unique.insert(id);
            }
        }
        if row.value("tradable").is_some() && !row.flag("tradable") {
            items.untradable.insert(id);
        }
        if row.flag("guildWarehouseStorable") {
            items.guild_storable.insert(id);
        }
        // Prices reach 25 billion, and two have a fraction.
        let price = row.decimal("buyPrice").unwrap_or_default() as i64;
        if price > 0 && !items.untradable.contains(&id) {
            items.buy_prices.entry(id).or_insert(price);
        }
        if etching && let Some(slot) = part_slot(row.text("enchantEquipPart")) {
            items.etchings.entry(id).or_insert(slot);
        }
        if row.flag("storeSellable") {
            let price = row.decimal("sellPrice").unwrap_or_default() as i64;
            items.sell_prices.entry(id).or_insert(price.max(0));
        }
        if row.value("destroyable").is_some() && !row.flag("destroyable") {
            items.indestructible.insert(id);
        }
        // -1 marks the variant of a timed item that lasts for good.
        let minutes = row.integer("periodInMinute", 0).max(0) as u32;
        if minutes > 0 && row.flag("periodByWebAdmin") {
            items.event_items.insert(id);
        } else if minutes > 0 {
            items.lifetimes.entry(id).or_insert(minutes);
            let group = row.number("periodItemCategoryId");
            if group > 0 {
                items.lifetime_groups.entry(id).or_insert(group);
            }
        }
        for (field, least, values) in [
            ("maxStack", 2, &mut items.max_stacks),
            ("slotLimit", 1, &mut items.stack_limits),
            ("decompositionId", 1, &mut items.decompositions),
            ("linkSkillPeriodDay", 1, &mut items.skill_days),
        ] {
            let value = row.number(field);
            if value >= least {
                values.entry(id).or_insert(value);
            }
        }
        if row.text("boundType").eq_ignore_ascii_case("Loot") {
            items.bind_on_pickup.insert(id);
        }
        if row.text("combatItemType").eq_ignore_ascii_case("QUEST") {
            items.quest_items.insert(id);
        }
        if let Some(mask) = class_mask(row.text("requiredClass")) {
            items.class_masks.entry(id).or_insert(mask);
        }
        let template = templates
            .get(&row.number("linkEquipmentId"))
            .or_else(|| groups.get(&row.number("linkEquipmentGroupId")))
            .or_else(|| templates.get(&id));
        let equipment = (template.is_some() || cooldown > 0).then(|| {
            let template = template.copied().unwrap_or_default();
            let item_level = if template.level > 0 {
                template.level
            } else {
                row.number("level") as i32
            };
            items.equipment.entry(id).or_insert(item_level);
            items.combat_stats.entry(id).or_insert(template.combat);
            EquipmentStats {
                item_id: id,
                combat: template.combat,
                item_level,
                cool_time_sec: cooldown,
            }
        });
        visit(id, &row, equipment);
    })
}

/// The values of an `Equipment` row before enchanting. Attributes a row leaves out are 0.
fn base_values(row: &Attributes) -> EquipmentCombatStats {
    let value = |name| row.integer(name, 0).max(0);
    EquipmentCombatStats {
        min_atk: value("minAtk"),
        max_atk: value("maxAtk"),
        defense: value("def"),
        impact: value("impact") as f32,
        balance: value("balance") as f32,
        physical_attack: value("physicalAttackMax"),
        magical_attack: value("magicalAttackMax"),
        physical_defence: value("physicalDefence"),
        magical_defence: value("magicalDefence"),
    }
}

/// `RandomEquipmentTemplate`: the newest gear names a `Group` (`ItemData@linkEquipmentGroupId`)
/// whose one `Equipment` holds its values. Those rows author no impact, balance or item level.
fn equipment_groups(doc: &Document) -> io::Result<HashMap<u32, EquipmentTemplate>> {
    let mut links = Vec::new();
    let mut values = HashMap::new();
    for sheet in sheets(doc, "RandomEquipmentTemplate")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            match doc.name(entry)?.as_str() {
                "Group" => {
                    if let Some(link) = first_child(doc, Some(entry), "Equipment")? {
                        links.push((row.number("id"), fields(doc, Some(link))?.number("id")));
                    }
                }
                "Equipment" => {
                    values.insert(row.number("id"), base_values(&row));
                }
                _ => {}
            }
        }
    }
    Ok(links
        .into_iter()
        .filter(|&(group, _)| group > 0)
        .filter_map(|(group, equipment)| {
            let combat = *values.get(&equipment)?;
            Some((
                group,
                EquipmentTemplate {
                    combat,
                    ..Default::default()
                },
            ))
        })
        .collect())
}

/// Lists are separated by `;`. A requirement of level 1 is none.
fn wearers(row: &Attributes) -> Wearers {
    let set = |field, index: fn(&str) -> Option<i32>| {
        row.text(field)
            .split(';')
            .filter_map(|name| index(name.trim()))
            .fold(0, |set, index| set | 1 << index)
    };
    Wearers {
        classes: set("requiredClass", super::class_index),
        races: set("requiredRace", super::race_index),
        genders: set("requiredGender", super::gender_index),
        level: Some(row.number("requiredLevel"))
            .filter(|&level| level > 1)
            .unwrap_or(0),
    }
}

/// `ItemData@requiredClass`: class names separated by `;`, as one bit per class index. `None`
/// when the item names no class.
fn class_mask(classes: &str) -> Option<u32> {
    classes
        .split(';')
        .filter_map(|class| super::class_index(class.trim()))
        .map(|class| 1 << class)
        .reduce(|mask, class| mask | class)
}

/// `ItemData@linkPassivityId`.
pub(super) fn item_passivities(row: &Attributes) -> Vec<i32> {
    passivity_list(row, "linkPassivityId")
}

/// Passivity IDs separated by `;`.
pub(super) fn passivity_list(row: &Attributes, field: &str) -> Vec<i32> {
    row.text(field)
        .split(';')
        .filter_map(|id| id.trim().parse().ok())
        .filter(|&id| id > 0)
        .collect()
}

#[derive(Default)]
struct ShopMetadata {
    category: String,
    rare_grade: i32,
    icon: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ShopEntry {
    #[serde(flatten)]
    item: ShopCatalogItem,
    rare_grade: i32,
    icon: String,
    tooltip: String,
}

pub(crate) struct ItemTables {
    pub(crate) equipment: Vec<EquipmentStats>,
    pub(crate) shop: Vec<ShopEntry>,
    pub(crate) item_use: Vec<ItemUse>,
    pub(crate) broker: broker::Table,
}

impl ItemTables {
    pub(crate) fn read(doc: &Document, items: &mut ItemCatalog) -> io::Result<Self> {
        let offers = shop_offers(doc)?;
        let ids: HashSet<_> = offers.iter().map(|offer| offer.id).collect();
        let (rides, link_effects) = link_skills(doc)?;
        let mut localized = HashMap::new();
        rows(doc, "StrSheet_Item", |row| {
            let id = row.number("id");
            let name = row.text("string").trim();
            if id > 0 && !name.is_empty() {
                let tooltip = if ids.contains(&id) {
                    clean_tooltip(row.text("toolTip"))
                } else {
                    String::new()
                };
                localized.insert(id, (name.to_owned(), tooltip));
            }
        })?;
        let mut metadata = HashMap::new();
        let mut equipment = BTreeMap::new();
        let mut item_use = BTreeMap::new();
        let mut broker_items = Vec::new();
        let mut days = 0;
        for sheet in sheets(doc, "WorldData")? {
            if let Some(broker) = first_child(doc, Some(sheet), "TradeBroker")? {
                days = fields(doc, Some(broker))?.number("expireDays");
            }
        }
        read_items(doc, items, |id, row, stats| {
            if let Some(stats) = stats {
                equipment.insert(id, stats);
            }
            if ids.contains(&id) {
                metadata.insert(
                    id,
                    ShopMetadata {
                        category: row.text("category").to_owned(),
                        rare_grade: row.integer("rareGrade", 0),
                        icon: row.text("icon").to_owned(),
                    },
                );
            }
            let text = localized.get(&id);
            let flag = ["tradeBrokerTradable", "tradable"]
                .into_iter()
                .find(|flag| row.value(flag).is_some());
            if flag.is_none_or(|flag| row.flag(flag))
                && let Some((name, _)) = text
            {
                broker_items.push(BrokerItem {
                    template_id: id,
                    name: name.clone(),
                    rank: row.integer("rank", 0).max(0),
                    required_level: Some(row.integer("requiredLevel", 0))
                        .filter(|&level| level > 1)
                        .unwrap_or(0),
                });
            }
            if let Some(item) = item_use_row(
                id,
                row,
                &rides,
                &link_effects,
                text.map(|(name, _)| name.as_str()),
                ids.contains(&id) && text.is_some(),
            ) {
                item_use.insert(id, item);
            }
        })?;
        let shop = offers
            .into_iter()
            .filter_map(|offer| {
                let (name, tooltip) = localized.remove(&offer.id)?;
                let meta = metadata.remove(&offer.id).unwrap_or_default();
                Some(ShopEntry {
                    item: ShopCatalogItem {
                        template_id: offer.id,
                        shop_category: shop_category(&meta.category, &name).to_owned(),
                        raw_category: meta.category,
                        source: offer.source.to_owned(),
                        price: offer.price,
                        amount: offer.amount,
                        name,
                    },
                    rare_grade: meta.rare_grade,
                    icon: meta.icon,
                    tooltip,
                })
            })
            .collect();
        Ok(Self {
            equipment: equipment.into_values().collect(),
            shop,
            item_use: item_use.into_values().collect(),
            broker: broker::Table {
                days,
                items: broker_items,
            },
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ItemUse {
    template_id: u32,
    name: String,
    category: String,
    combat_item_type: String,
    link_skill_id: i32,
    vehicle_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    mount: Option<Mount>,
    /// The level a skillbook asks for, above 1.
    #[serde(skip_serializing_if = "is_zero")]
    required_level: i32,
    /// The companion a `GET_SERVANT` item gives (`combatItemArg1`) and for how many days
    /// (`combatItemArg3`, 0 for good).
    #[serde(skip_serializing_if = "is_zero")]
    companion_id: i32,
    #[serde(skip_serializing_if = "is_zero")]
    companion_days: i32,
    /// The kind of clothes for partners an `EQUIP_STYLE_PARTNER` item is (`combatItemArg1`).
    #[serde(skip_serializing_if = "is_zero")]
    companion_style: i32,
    /// How many more companions an `INC_SERVANTINVEN_SLOT` item makes room for.
    #[serde(skip_serializing_if = "is_zero")]
    companion_places: i32,
    #[serde(flatten)]
    effect: LinkSkillEffect,
}

/// What a consumable's linked common skill (`SkillData` template 9999) does to its user:
/// the `HpDiff` and `MpDiff` of its target areas and the abnormalities it applies.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct LinkSkillEffect {
    #[serde(skip_serializing_if = "is_zero")]
    hp_diff: i32,
    #[serde(skip_serializing_if = "is_zero")]
    mp_diff: i32,
    /// Extra `MpDiff` for the classes in `mp_bonus_classes` (`MpDiff@bonusValue`).
    #[serde(skip_serializing_if = "is_zero")]
    mp_bonus: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    mp_bonus_classes: Vec<i32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    abnormalities: Vec<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recall: Option<Recall>,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

/// The mounts of `VehicleData`, without what their skills add.
fn mounts(doc: &Document) -> io::Result<HashMap<u32, Mount>> {
    let mut wings = HashMap::new();
    for sheet in sheets(doc, "FlyingData")? {
        let common = fields(doc, Some(sheet))?;
        let slope = common
            .float("descentMaxDegree", 0.0)
            .to_radians()
            .sin()
            .abs();
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let flight = Wings {
                energy: common.float("maxFlightEnergy", 0.0),
                recovery: common.float("recoveryEnergy", 0.0),
                cost: row.float("basicCost", 0.0),
                boost_cost: row.float("boostCost", 0.0),
                descent_cost: row.float("descentCost", 0.0),
                level_speed: row.float("forwardSpeed", 0.0),
                speed: row
                    .float("fastSpeed", 0.0)
                    .max(row.float("descentMaxSpeed", 0.0)),
                slope,
                sinks: row.float("descentSpeed", 0.0) * slope,
            };
            wings.insert(row.integer("id", 0), flight);
        }
    }
    let mut mounts = HashMap::new();
    rows(doc, "VehicleData", |row| {
        let mount = Mount {
            speed: row.integer("speed", 0),
            effect: 0,
            wings: wings.get(&row.integer("flyingDataId", 0)).copied(),
        };
        mounts.insert(row.number("id"), mount);
    })?;
    Ok(mounts)
}

/// Vehicle ID and mount of a riding skill, by skill ID.
type Rides = HashMap<i32, (u32, Mount)>;

/// Mounts and consumable effects of `SkillData` skills, keyed by skill ID.
fn link_skills(doc: &Document) -> io::Result<(Rides, HashMap<i32, LinkSkillEffect>)> {
    let mounts = mounts(doc)?;
    let mut rides = HashMap::new();
    let mut effects = HashMap::new();
    let regions = Regions::read(doc)?;
    for sheet in sheets(doc, "SkillData")? {
        for skill in doc.children(sheet)? {
            let attrs = fields(doc, Some(skill))?;
            let skill_id = attrs.integer("id", 0);
            if skill_id <= 0 {
                continue;
            }
            let common = attrs.integer("templateId", 0) == 9999;
            let mut effect = LinkSkillEffect::default();
            for entry in doc.children(skill)? {
                match doc.name(entry)?.as_str() {
                    "Mount" => {
                        let vehicle_id = fields(doc, Some(entry))?.integer("vehicleId", 0) as u32;
                        if vehicle_id > 0 {
                            let mut mount = mounts.get(&vehicle_id).copied().unwrap_or_default();
                            mount.effect = attrs.number("mountAbnormality");
                            rides.insert(skill_id, (vehicle_id, mount));
                        }
                    }
                    "TargetingList" if common => {
                        read_effects(doc, entry, &regions, &mut effect)?;
                    }
                    _ => {}
                }
            }
            if effect.hp_diff != 0
                || effect.mp_diff != 0
                || !effect.abnormalities.is_empty()
                || effect.recall.is_some()
            {
                effects.insert(skill_id, effect);
            }
        }
    }
    Ok((rides, effects))
}

/// Sums `TargetingList/Targeting/AreaList/Area/Effect` changes.
fn read_effects(
    doc: &Document,
    list: Element<'_>,
    regions: &Regions,
    effect: &mut LinkSkillEffect,
) -> io::Result<()> {
    for targeting in doc.children(list)? {
        let cast_ms = fields(doc, Some(targeting))?.number("time");
        for areas in doc.children(targeting)? {
            if doc.name(areas)? != "AreaList" {
                continue;
            }
            for area in doc.children(areas)? {
                for node in doc.children(area)? {
                    if doc.name(node)? != "Effect" {
                        continue;
                    }
                    for change in doc.children(node)? {
                        let attrs = fields(doc, Some(change))?;
                        match doc.name(change)?.as_str() {
                            "HpDiff" => effect.hp_diff += attrs.integer("value", 0),
                            "MpDiff" => {
                                effect.mp_diff += attrs.integer("value", 0);
                                let bonus = attrs.integer("bonusValue", 0);
                                if bonus != 0 {
                                    effect.mp_bonus += bonus;
                                    effect.mp_bonus_classes.extend(
                                        attrs
                                            .text("bonusClass")
                                            .split(',')
                                            .filter_map(|class| super::class_index(class.trim())),
                                    );
                                }
                            }
                            "AbnormalityOnCommon" => {
                                let id = attrs.integer("id", 0);
                                if id > 0 {
                                    effect.abnormalities.push(id as u32);
                                }
                            }
                            "Teleport" => {
                                if let Some(target) = recall_target(&attrs, regions) {
                                    effect.recall = Some(Recall {
                                        cast_ms,
                                        peace_only: false,
                                        target,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Where a `Teleport` effect leads. Party, guild and teleport ward recalls are not modelled.
fn recall_target(attrs: &Attributes, regions: &Regions) -> Option<RecallTarget> {
    match attrs.text("type") {
        "MYSELF_VILLAGE" => Some(RecallTarget::Haven),
        "RESERVED_POS" => Some(RecallTarget::Chosen),
        "SER_POS" => {
            let continent = attrs.integer("recallContinent", 0);
            let xyz = read_position(&mut attrs.text("recallPos").split(','))?;
            (continent > 0).then(|| RecallTarget::Place {
                continent,
                xyz,
                region: regions.name(continent, xyz),
            })
        }
        _ => None,
    }
}

fn item_use_row(
    id: u32,
    row: &Attributes,
    rides: &Rides,
    link_effects: &HashMap<i32, LinkSkillEffect>,
    name: Option<&str>,
    offered: bool,
) -> Option<ItemUse> {
    let category = row.text("category");
    let combat_item_type = row.text("combatItemType");
    let link_skill_id = row.integer("linkSkillId", 0);
    if link_skill_id <= 0
        && !offered
        && !category.to_ascii_lowercase().starts_with("style_")
        && !["underwear", "skillbook"]
            .iter()
            .any(|key| category.eq_ignore_ascii_case(key))
        && ![
            "DOCUMENT",
            "GET_SERVANT",
            "INC_SERVANTINVEN_SLOT",
            "POTION",
            "DISPEL",
            "TELEPORT",
            "SKILLBOOK",
            "BOX",
            "CAMPFIRE",
            "IMMEDIATE",
            "INC_INVEN_SLOT",
            "INC_POCKET_SLOT",
            "MEDAL_USEABLE",
        ]
        .iter()
        .any(|key| combat_item_type.eq_ignore_ascii_case(key))
    {
        return None;
    }
    let mut effect = link_effects
        .get(&link_skill_id)
        .cloned()
        .unwrap_or_default();
    if let Some(recall) = &mut effect.recall {
        // The list names the statuses that may use the item; a fight is `COMBAT`.
        let allowed = row.text("requiredUserStatus");
        recall.peace_only = !allowed.is_empty()
            && !allowed
                .split(';')
                .any(|status| status.eq_ignore_ascii_case("COMBAT"));
    }
    let companion_arg = |kind: &str, name: &str| {
        if combat_item_type.eq_ignore_ascii_case(kind) {
            row.integer(name, 0).max(0)
        } else {
            0
        }
    };
    let ride = rides.get(&link_skill_id);
    let is_book = [category, combat_item_type]
        .iter()
        .any(|kind| kind.eq_ignore_ascii_case("skillbook"));
    Some(ItemUse {
        template_id: id,
        name: name.map_or_else(|| format!("Item #{id}"), str::to_owned),
        category: category.to_owned(),
        combat_item_type: combat_item_type.to_owned(),
        link_skill_id,
        vehicle_id: ride.map_or(0, |(vehicle, _)| *vehicle),
        mount: ride.map(|(_, mount)| *mount),
        required_level: Some(row.integer("requiredLevel", 0))
            .filter(|&level| level > 1 && is_book)
            .unwrap_or(0),
        companion_id: companion_arg("GET_SERVANT", "combatItemArg1"),
        companion_days: companion_arg("GET_SERVANT", "combatItemArg3"),
        companion_style: companion_arg("EQUIP_STYLE_PARTNER", "combatItemArg1"),
        companion_places: companion_arg("INC_SERVANTINVEN_SLOT", "combatItemArg1"),
        effect,
    })
}

struct Offer {
    id: u32,
    source: &'static str,
    amount: u32,
    price: u32,
}

fn shop_offers(doc: &Document) -> io::Result<Vec<Offer>> {
    let mut offers = Vec::new();
    let mut seen = HashSet::new();
    for sheet in sheets(doc, "VIPShop")? {
        for slots in doc.children(sheet)? {
            for list in doc.children(slots)? {
                for entry in doc.children(list)? {
                    let attrs = fields(doc, Some(entry))?;
                    let id = attrs.number("templateId");
                    if id > 0 && seen.insert(id) {
                        offers.push(Offer {
                            id,
                            source: "VIPShop",
                            amount: attrs.integer("amount", 1).max(1) as u32,
                            price: attrs.integer("token", 0).max(0) as u32,
                        });
                    }
                }
            }
        }
    }
    rows(doc, "StyleShopItemList", |row| {
        let id = row.number("id");
        if id > 0 && seen.insert(id) {
            offers.push(Offer {
                id,
                source: "StyleShop",
                amount: 1,
                price: 0,
            });
        }
    })?;
    for id in tera_assets::store_additions() {
        if seen.insert(id) {
            offers.push(Offer {
                id,
                source: "Emulator",
                amount: 1,
                price: 0,
            });
        }
    }
    Ok(offers)
}

fn shop_category(category: &str, name: &str) -> &'static str {
    match category.to_ascii_lowercase().as_str() {
        "skillbook" => "Mounts",
        "servant" => "Pets",
        "style_body" | "underwear" => "Costumes",
        "style_hair" | "style_face" | "style_back" | "style_foot_print" => "Accessories",
        category if category.starts_with("style_") => "Weapon Skins",
        "combat" | "cooking" | "fishing" | "service" => "Consumables",
        "magical" => {
            let name = name.to_ascii_lowercase();
            if name.contains("weapon") {
                "Weapon Skins"
            } else if [
                "costume", "dress", "uniform", "suit", "wrap", "yukata", "hanbok",
            ]
            .iter()
            .any(|token| name.contains(token))
            {
                "Costumes"
            } else {
                "Boxes & Emotes"
            }
        }
        _ => "Other",
    }
}

pub(super) fn clean_tooltip(raw: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for character in raw.chars() {
        match character {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            '\r' | '\n' if !in_tag => text.push(' '),
            character if !in_tag => text.push(character),
            _ => {}
        }
    }
    for (token, replacement) in [
        ("$BR", " "),
        ("$H_W_GOOD", ""),
        ("$H_W_BAD", ""),
        ("$COLOR_END", ""),
    ] {
        let uppercase = text.to_ascii_uppercase();
        for (start, _) in uppercase.rmatch_indices(token) {
            text.replace_range(start..start + token.len(), replacement);
        }
    }
    let cleaned = text
        .split(' ')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned = cleaned.trim();
    let utf16: Vec<_> = cleaned.encode_utf16().collect();
    if utf16.len() <= 220 {
        cleaned.to_owned()
    } else {
        String::from_utf16_lossy(&utf16[..217]) + "..."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_keeps_its_chance_and_what_a_failure_leaves() {
        use crate::runtime_extraction::combat_skills::tests::{node, tree};
        let material = |fields: &str| node("Material", fields, Vec::new());
        let recipe = |fields: &str, result: &str, materials| {
            let result = node("Result", result, Vec::new());
            node(
                "ItemMix",
                fields,
                vec![result, node("Materials", "", materials)],
            )
        };
        let sheet = node(
            "ItemMixData",
            "",
            vec![
                node(
                    "Common",
                    "progressTime=5 progressSocial=37 successSocial=20 failedSocial=29",
                    Vec::new(),
                ),
                recipe(
                    "itemMixId=1 successRate=0.25",
                    "successItemId=11 successCount=1 failedItemId=12 failedCount=2",
                    vec![
                        material("itemId=13 count=1"),
                        material("itemId=14 count=20"),
                    ],
                ),
                recipe(
                    "itemMixId=2 successRate=1 progressTime=1",
                    "successItemId=11 successCount=1",
                    vec![],
                ),
                recipe(
                    "itemMixId=3 successRate=1",
                    "",
                    vec![material("itemId=13 count=1")],
                ),
            ],
        );
        let (timings, mixes) = item_mixes(&tree(node("__root__", "", vec![sheet]))).unwrap();
        assert_eq!((timings[&1].duration_ms, timings[&1].social), (5_000, 37));
        assert_eq!((timings[&2].duration_ms, timings[&2].social), (1_000, 37));
        let known = ItemMix {
            duration_ms: 5_000,
            social: 37,
            chance: 0.25,
            materials: vec![(13, 1), (14, 20)],
            uses_start: true,
            ends: [20, 29],
            result: (11, 1),
            failure: Some((12, 2)),
        };
        assert_eq!(known.takes(9), [(13, 1), (14, 20), (9, 1)]);
        assert_eq!(known.takes(13), [(13, 2), (14, 20)]);
        assert_eq!(mixes, HashMap::from([(1, known)]));
        assert!(uses_start("MIX_DISPOSAL") && !uses_start("ENCHANT_MATERIAL"));
    }

    #[test]
    fn etchings_keep_their_part_and_the_level_they_ask_for() {
        use crate::runtime_extraction::combat_skills::tests::{node, tree};
        let item = |fields: &str| node("Item", fields, Vec::new());
        let sheet = node(
            "ItemData",
            "",
            vec![
                item(
                    "id=20801 combatItemType=EnchantSeal requiredLevel=60 \
                     enchantEquipPart=Body",
                ),
                item("id=2 combatItemType=EQUIP_ARMOR_BODY requiredLevel=65"),
                item("id=3 combatItemType=DISPOSAL requiredLevel=60"),
            ],
        );
        let mut items = ItemCatalog::default();
        let doc = tree(node("__root__", "", vec![sheet]));
        read_items(&doc, &mut items, |_, _, _| {}).unwrap();
        assert_eq!(items.etching_slot(20801), Some(3));
        let levels = [20801, 2, 3].map(|item| items.wearers(item).level);
        assert_eq!(levels, [60, 65, 0]);
    }

    #[test]
    fn a_riding_skill_carries_the_speed_the_wings_and_the_effect_of_its_mount() {
        use crate::runtime_extraction::combat_skills::tests::{node, tree};
        let skill = |fields: &str, vehicle: &str| {
            let mount = node("Mount", vehicle, Vec::new());
            node("Skill", fields, vec![mount])
        };
        let doc = tree(node(
            "__root__",
            "",
            vec![
                node(
                    "FlyingData",
                    "maxFlightEnergy=1000.0 recoveryEnergy=100.0 descentMaxDegree=-90.0",
                    vec![node(
                        "Data",
                        "id=2 basicCost=26.0 boostCost=100.0 descentCost=13.0 forwardSpeed=270.0 \
                         fastSpeed=510.0 descentMaxSpeed=500.0 descentSpeed=250.0",
                        Vec::new(),
                    )],
                ),
                node(
                    "VehicleData",
                    "",
                    vec![
                        node("Vehicle", "id=1 speed=250", Vec::new()),
                        node("Vehicle", "id=206 speed=270 flyingDataId=2", Vec::new()),
                    ],
                ),
                node(
                    "SkillData",
                    "",
                    vec![
                        skill("id=111110 templateId=9999", "vehicleId=1"),
                        skill(
                            "id=117003 templateId=9999 mountAbnormality=3000012",
                            "vehicleId=206",
                        ),
                    ],
                ),
            ],
        ));
        let (rides, _) = link_skills(&doc).unwrap();
        let horse = Mount {
            speed: 250,
            ..Default::default()
        };
        assert_eq!(rides[&111_110], (1, horse));
        let wings = Wings {
            energy: 1000.0,
            recovery: 100.0,
            cost: 26.0,
            boost_cost: 100.0,
            descent_cost: 13.0,
            level_speed: 270.0,
            speed: 510.0,
            slope: 1.0,
            sinks: 250.0,
        };
        let tulpar = Mount {
            speed: 270,
            effect: 3_000_012,
            wings: Some(wings),
        };
        assert_eq!(rides[&117_003], (206, tulpar));
    }

    #[test]
    fn required_classes_become_a_bit_mask() {
        assert_eq!(class_mask("WARRIOR"), Some(1));
        assert_eq!(
            class_mask("LANCER;BERSERKER;glaiver"),
            Some(0b1_0000_0000_1010)
        );
        assert_eq!(class_mask(""), None);
    }

    #[test]
    fn tooltip_cleanup_preserves_unicode_and_uses_utf16_length() {
        assert_eq!(
            clean_tooltip(" <b>Șir</b>$br\r\n$h_w_good B $COLOR_END"),
            "Șir B"
        );
        let input = "😀".repeat(111);
        let output = clean_tooltip(&input);
        assert_eq!(output.encode_utf16().count(), 220);
        assert!(output.ends_with("�..."));
    }
}
