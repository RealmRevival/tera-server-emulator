// SPDX-License-Identifier: AGPL-3.0-only
//! Loading the runtime catalog from cache files or the compiled tables.

use super::*;

impl RuntimeCatalog {
    /// Loads a generated runtime catalog for the server. The directory must carry a manifest of
    /// the current catalog format, so an outdated cache fails at startup instead of silently
    /// dropping fields such as skill stamina costs.
    pub fn load(directory: &Path) -> io::Result<Self> {
        crate::catalog::require_current(directory)?;
        Self::from_cache(directory)
    }

    pub fn from_cache(directory: &Path) -> io::Result<Self> {
        crate::catalog::check_runtime_encoding(directory)?;
        let skill_table = match fs::read_to_string(directory.join("skills.tsv")) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let template_skills = skill_table
            .lines()
            .skip(1)
            .filter_map(|line| {
                let (template, ids) = line.split_once('\t')?;
                let template = template.parse().ok()?;
                let ids = ids.split(',').filter_map(|id| id.parse().ok()).collect();
                Some((template, ids))
            })
            .collect();
        let quests: HashMap<_, _> = read_json::<Vec<JournalQuest>>(&directory.join("quests.json"))?
            .into_iter()
            .map(|mut quest| {
                quest.validate_routes();
                (quest.quest_id, quest)
            })
            .collect();
        let work_objects: HashMap<_, _> =
            read_json::<Vec<QuestWorkObject>>(&directory.join("work_objects.json"))?
                .into_iter()
                .map(|work| (work.template_id, work))
                .collect();
        let quest_collections: HashMap<i32, Vec<QuestPosition>> =
            read_json::<Vec<QuestCollectionEntry>>(&directory.join("quest_collections.json"))?
                .into_iter()
                .map(|entry| (entry.template_id, entry.locations))
                .collect();
        let shop_items: Vec<ShopCatalogItem> = read_json(&directory.join("shop_items.json"))?;
        let abnormalities =
            read_json::<Vec<AbnormalityEntry>>(&directory.join("abnormalities.json"))?
                .into_iter()
                .filter(|entry| entry.stats.id > 0)
                .map(|entry| (entry.stats.id, entry))
                .collect();
        let mut quests_by_territory: HashMap<_, Vec<_>> = HashMap::new();
        for quest in quests.values() {
            let zones: std::collections::BTreeSet<_> = quest
                .start_area
                .iter()
                .chain(quest.tasks.iter().filter_map(JournalTask::reach_area))
                .map(|area| area.zone_id)
                .collect();
            for zone in zones {
                quests_by_territory
                    .entry(zone)
                    .or_default()
                    .push(quest.quest_id);
            }
        }
        let mut quests_by_npc = HashMap::<_, Vec<_>>::new();
        for quest in quests.values() {
            if let Some(npc) = quest.start_npc {
                quests_by_npc.entry(npc).or_default().push(quest.quest_id);
            }
        }
        let quest_contacts = quests
            .values()
            .flat_map(|quest| &quest.tasks)
            .filter(|task| task.kind().is_contact())
            .flat_map(|task| task.target_npcs())
            .collect();
        for ids in quests_by_npc.values_mut() {
            ids.sort_unstable();
        }
        for ids in quests_by_territory.values_mut() {
            ids.sort_unstable();
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Dialogue {
            hunting_zone_id: i32,
            template_id: u32,
            text_id: u32,
            #[serde(default)]
            close_button: Option<String>,
        }
        let items = ItemCatalog::from_cache(directory)?;
        let mut speakers = HashSet::new();
        let mut document_texts = HashMap::new();
        for text in read_json::<Vec<Dialogue>>(&directory.join("villager_dialogues.json"))? {
            let Ok(hunting_zone_id) = u16::try_from(text.hunting_zone_id) else {
                continue;
            };
            if hunting_zone_id != 0 {
                speakers.insert(QuestNpc {
                    hunting_zone_id,
                    template_id: text.template_id,
                });
            } else if text.text_id != 0 && items.category(text.template_id) == Some("document") {
                let page = DocumentPage {
                    text_id: text.text_id,
                    close_button: text.close_button,
                };
                document_texts.insert(text.template_id, page);
            }
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct ServiceRow {
            hunting_zone_id: u16,
            template_id: u32,
            services: u16,
        }
        let villager_services =
            read_json::<Vec<ServiceRow>>(&directory.join("villager_services.json"))?
                .into_iter()
                .filter(|row| row.services != 0 && row.hunting_zone_id > 0 && row.template_id > 0)
                .map(|row| {
                    (
                        QuestNpc {
                            hunting_zone_id: row.hunting_zone_id,
                            template_id: row.template_id,
                        },
                        row.services,
                    )
                })
                .collect();
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct ExpansionRow {
            container: i32,
            tickets: bool,
            cost: i64,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct PegasusRow {
            path_id: i32,
            pegasus_id: i32,
        }
        let mut inventory_expansion = InventoryExpansion::default();
        for row in read_json::<Vec<ExpansionRow>>(&directory.join("inventory_expansion.json"))? {
            match (row.container, row.tickets) {
                (0, false) => inventory_expansion.bag_gold.push(row.cost),
                (0, true) => inventory_expansion.bag_tickets.push(row.cost as u32),
                (1, true) => inventory_expansion.pocket_tickets.push(row.cost as u32),
                _ => {}
            }
        }
        let decompositions =
            read_json::<Vec<Decomposition>>(&directory.join("decompositions.json"))?
                .into_iter()
                .map(|row| (row.id, row))
                .collect();
        let boxes = read_json::<Vec<ItemBox>>(&directory.join("boxes.json"))?;
        let recipes = read_json::<Vec<Recipe>>(&directory.join("crafting_recipes.json"))?;
        let designs = recipes.iter().map(|made| (made.design_item_id, made.id));
        let designs = designs.filter(|&(item, _)| item > 0).collect();
        let mut passivities: HashMap<_, _> =
            read_json::<Vec<Passivity>>(&directory.join("passivities.json"))?
                .into_iter()
                .map(|effect| (effect.id, effect))
                .collect();
        let mut ep: EpSystem = read_json(&directory.join("ep.json"))?;
        ep.bind(&mut passivities);
        let mut catalog = Self {
            decompositions,
            boxes: boxes.into_iter().map(|known| (known.id, known)).collect(),
            recipes: recipes.into_iter().map(|made| (made.id, made)).collect(),
            designs,
            ep,
            inventory_expansion,
            option_changes: read_json(&directory.join("option_changes.json"))?,
            cards: read_json(&directory.join("cards.json"))?,
            conversions: read_json(&directory.join("conversions.json"))?,
            cubes: read_json(&directory.join("cubes.json"))?,
            companions: read_json(&directory.join("companions.json"))?,
            vanguard: read_json(&directory.join("vanguard.json"))?,
            adventure_coins: read_json(&directory.join("adventure_coins.json"))?,
            reputations: read_json(&directory.join("reputations.json"))?,
            npc_interactions: read_json::<Vec<super::NpcInteraction>>(
                &directory.join("npc_interactions.json"),
            )?
            .into_iter()
            .map(|rule| (rule.id, rule))
            .collect(),
            npc_flights: read_json::<Vec<super::NpcFlight>>(&directory.join("npc_flights.json"))?
                .into_iter()
                .map(|flight| (flight.id, flight))
                .collect(),
            open_requests: Default::default(),
            skills_to_hit_with: Default::default(),
            requested: Default::default(),
            offered_dungeons: Default::default(),
            dungeon_matching: read_json(&directory.join("dungeon_matching.json"))?,
            guild_rules: GuildRules {
                perks: read_json::<Vec<GuildPerk>>(&directory.join("guild_perks.json"))?
                    .into_iter()
                    .map(|perk| (perk.id, perk))
                    .collect(),
                ..guild_rules(&directory.join("guild_rules.json"))?
            },
            workshop: Default::default(),
            document_texts,
            speakers,
            villager_services,
            items,
            combat: CombatCatalog::from_cache(directory)?,
            quests,
            encounters: HashMap::new(),
            opening_quests: HashMap::new(),
            work_objects,
            work_headings: HashMap::new(),
            quest_collections,
            quests_by_territory,
            quests_by_npc,
            quest_contacts,
            class_skills: read_json(&directory.join("class_skills.json"))?,
            learn_levels: Default::default(),
            template_skills,
            storefronts: Vec::new(),
            gathering_nodes: HashMap::new(),
            quest_actors: Vec::new(),
            shop_items,
            sale_limits: Default::default(),
            broker: crate::Broker::from_cache(directory)?,
            abnormalities,
            crests: read_json::<Vec<Crest>>(&directory.join("crests.json"))?
                .into_iter()
                .map(|crest| (crest.id, crest))
                .collect(),
            passivities,
            skill_polishings: read_json::<Vec<SkillPolishing>>(
                &directory.join("skill_polishing.json"),
            )?
            .into_iter()
            .map(|polishing| (polishing.id, polishing))
            .collect(),
            replacements: HashMap::new(),
            enchant_profiles: read_json::<Vec<EnchantProfile>>(
                &directory.join("enchant_profiles.json"),
            )?
            .into_iter()
            .map(|profile| (profile.id, profile))
            .collect(),
            passivity_pools: read_json::<Vec<PassivityPool>>(
                &directory.join("passivity_pools.json"),
            )?
            .into_iter()
            .map(|pool| (pool.id, pool))
            .collect(),
            equipment_sets: read_json::<Vec<EquipmentSet>>(&directory.join("equipment_sets.json"))?
                .into_iter()
                .map(|set| (set.id, set.effects))
                .collect(),
            crest_points: read_json(&directory.join("crest_max_points.json"))?,
            achievements: read_json(&directory.join("achievements.json"))?,
            pegasi: read_json::<Vec<PegasusRow>>(&directory.join("pegasus_routes.json"))?
                .into_iter()
                .map(|row| (row.path_id, row.pegasus_id))
                .collect(),
            teleport_destinations: read_json::<Vec<TeleportDestination>>(
                &directory.join("teleport_destinations.json"),
            )?
            .into_iter()
            .map(|destination| (destination.id, destination))
            .collect(),
            flight_paths: read_json::<Vec<FlightPath>>(&directory.join("flight_paths.json"))?
                .into_iter()
                .filter(|path| path.landing().is_some())
                .map(|path| (path.id, path))
                .collect(),
        };
        catalog.index_replacements();
        Ok(catalog)
    }

    pub fn load_gameplay_rules(&mut self, path: &Path) -> io::Result<()> {
        let file = fs::File::open(path)?;
        let rules: GameplayRules = serde_json::from_reader(io::BufReader::new(file))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        for storefront in &rules.storefronts {
            storefront.validate()?;
        }
        let mut node_ids = HashSet::new();
        let mut gathering_nodes = HashMap::<_, Vec<_>>::new();
        for node in rules.gathering_nodes {
            if !node.valid() || !node_ids.insert(node.id) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid or duplicate gathering node",
                ));
            }
            gathering_nodes
                .entry(node.zone_id())
                .or_default()
                .push(node);
        }
        let mut actor_keys = HashSet::new();
        for actor in &rules.quest_actors {
            let key = (
                actor.zone_id(),
                actor.template.hunting_zone_id,
                actor.template.template_id,
            );
            if !actor.valid() || !actor_keys.insert(key) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid or duplicate quest actor",
                ));
            }
        }
        self.storefronts = rules.storefronts;
        self.gathering_nodes = gathering_nodes;
        self.quest_actors = rules.quest_actors;
        self.combat.apply_npc_rules(rules.npcs);
        Ok(())
    }
}

fn guild_rules(path: &Path) -> io::Result<GuildRules> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Row {
        rule: String,
        step: i32,
        value: i64,
    }
    let mut rules = GuildRules::default();
    let (mut level, mut money) = (None, None);
    for row in read_json::<Vec<Row>>(path)? {
        match row.rule.as_str() {
            "FounderLevel" => level = i32::try_from(row.value).ok(),
            "FounderMoney" => money = Some(row.value).filter(|&money| money >= 0),
            "LevelExp" => {
                rules.level_exp.insert(row.step, row.value);
            }
            "SizeAccounts" => {
                rules.size_accounts.insert(row.step, row.value);
            }
            _ => {}
        }
    }
    rules.founding = level.zip(money);
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every skill of a guild does something and can be reached rank by rank. All together cost a
    /// little more than the points of the highest level, so a guild has to choose.
    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn a_guild_of_the_client_catalog_can_learn_every_skill() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let rules = &catalog.guild_rules;
        let highest = *rules.level_exp.last_key_value().unwrap().0;
        assert_eq!((rules.perks.len(), highest), (70, 309));
        for perk in rules.perks.values() {
            assert!((1..=highest).contains(&perk.level) && perk.points > 0);
            assert!(perk.active || catalog.passivities.contains_key(&perk.id));
            if let Some(previous) = perk.previous {
                assert!(rules.perks[&previous].level <= perk.level);
            }
        }
        let all: Vec<i32> = rules.perks.keys().copied().collect();
        let cost: i64 = rules.perks.values().map(|perk| perk.points).sum();
        assert_eq!(cost, 317);
        // The highest rank counts alone.
        assert_eq!(catalog.guild_effect(crate::GuildEffect::BankTabs, &all), 4);
        assert_eq!(catalog.guild_effect(crate::GuildEffect::Accounts, &all), 35);
        assert_eq!(catalog.passive_mount_speed(&all), 1 + 2 + 3 + 4 + 5);
    }

    #[test]
    fn guild_rules_give_the_founding_price_and_the_steps_of_level_and_size() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("guild_rules.json");
        assert!(guild_rules(&path).unwrap().founding.is_none());
        fs::write(
            &path,
            r#"[{"Id":1,"Rule":"FounderLevel","Step":0,"Value":8},
                {"Id":2,"Rule":"FounderMoney","Step":0,"Value":1000000},
                {"Id":3,"Rule":"LevelExp","Step":1,"Value":0},
                {"Id":4,"Rule":"LevelExp","Step":2,"Value":100},
                {"Id":5,"Rule":"SizeAccounts","Step":0,"Value":1},
                {"Id":6,"Rule":"SizeAccounts","Step":1,"Value":40},
                {"Id":7,"Rule":"SizeAccounts","Step":2,"Value":80}]"#,
        )
        .unwrap();
        let rules = guild_rules(&path).unwrap();
        assert_eq!(rules.founding, Some((8, 1_000_000)));
        assert_eq!((rules.next_level_exp(1), rules.next_level_exp(2)), (100, 0));
        assert_eq!(
            [1, 39, 40, 80].map(|accounts| rules.size(accounts)),
            [0, 0, 1, 2]
        );
        assert_eq!(
            [0, 99, 100, 9_999].map(|exp| rules.level(exp)),
            [1, 1, 2, 2]
        );
        let perk = |id, previous| GuildPerk {
            id,
            active: false,
            level: 1,
            points: 1,
            previous,
        };
        let rules = GuildRules {
            perks: [perk(5, None), perk(6, Some(5)), perk(7, None)]
                .map(|perk| (perk.id, perk))
                .into(),
            ..rules
        };
        let current = |learned: &[i32]| -> Vec<i32> {
            rules.current_perks(learned).map(|perk| perk.id).collect()
        };
        assert_eq!(current(&[5, 7, 99]), [5, 7]);
        assert_eq!(current(&[5, 6]), [6]);
    }
}
