// SPDX-License-Identifier: AGPL-3.0-only
//! Vanguard requests (`EventMatching`): what they ask for, for whom, and what they pay.

use super::*;

/// The client data about Vanguard requests.
#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct VanguardRules {
    /// The first character level with requests (`beginLevel`).
    pub from_level: i32,
    /// The reputation whose points the window shows (`npcGuildId`).
    pub reputation: i32,
    /// Days from Monday to the one on which the weekly bonus starts over (`resetDay`).
    pub reset_weekday: i64,
    pub limits: Vec<RequestLimits>,
    pub weekly_bonuses: Vec<WeeklyBonus>,
    /// The mail for pay that finds no room in the bag.
    pub pay_letter: RequestLetter,
    /// The same for a weekly bonus.
    pub bonus_letter: RequestLetter,
    pub requests: Vec<VanguardRequest>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct RequestLetter {
    pub sender: String,
    pub title: String,
    pub body: String,
}

/// How many requests a day count and pay in full, for a band of character levels
/// (`CompleteLimitPerDay`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct RequestLimits {
    pub min_level: i32,
    pub max_level: i32,
    pub total: i32,
    pub dungeons: i32,
    pub battlegrounds: i32,
    pub fields: i32,
}

impl RequestLimits {
    pub fn of(&self, kind: RequestKind) -> i32 {
        match kind {
            RequestKind::Dungeon | RequestKind::SoloDungeon => self.dungeons,
            RequestKind::Battleground => self.battlegrounds,
            RequestKind::Field => self.fields,
        }
    }
}

/// The items for `goal` requests in a week (`AdditionalReward`).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WeeklyBonus {
    pub min_level: i32,
    pub max_level: i32,
    pub goal: i32,
    pub items: Vec<QuestItemAmount>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum RequestKind {
    #[default]
    Field,
    Dungeon,
    SoloDungeon,
    Battleground,
}

/// One request. Its objective is the quest `quest_id`, whose last task is the report.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct VanguardRequest {
    pub id: i32,
    pub kind: RequestKind,
    pub quest_id: i32,
    /// A character has one request of a category at a time.
    pub category: i32,
    /// Pays in full. The others take their place once the day's limit is reached.
    pub full_pay: bool,
    /// Comes back after the report; otherwise it is done once a day.
    pub repeats: bool,
    pub item_level: f32,
    /// Character levels of the quest; 0 for no upper end.
    pub min_level: i32,
    pub max_level: i32,
    /// The highest level at which a request in progress may be kept; 0 for none.
    pub keep_level: i32,
    pub places: Vec<RequestPlace>,
    /// In the order of the window.
    pub pay: Vec<RequestPay>,
}

impl VanguardRequest {
    /// Whether a character of `level` may get the request.
    pub fn suits(&self, level: i32) -> bool {
        self.min_level <= level && (self.max_level <= 0 || level <= self.max_level)
    }
}

/// Where a request takes place, and where its teleport leads.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct RequestPlace {
    pub id: i32,
    pub zone_id: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum PayKind {
    #[default]
    Item,
    Money,
    Exp,
    Reputation,
    SkillPolishingExp,
    /// Experience for enhancement points.
    ElitePointExp,
}

/// One entry of the pay. For all but items `item_id` only names the icon.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct RequestPay {
    pub kind: PayKind,
    pub item_id: u32,
    pub amount: i64,
    #[serde(default)]
    pub reputation: i32,
}

impl VanguardRules {
    pub fn limits(&self, level: i32) -> RequestLimits {
        let band = |limits: &&RequestLimits| (limits.min_level..=limits.max_level).contains(&level);
        self.limits.iter().find(band).copied().unwrap_or_default()
    }

    pub fn weekly_bonus(&self, level: i32) -> Option<&WeeklyBonus> {
        self.weekly_bonuses
            .iter()
            .find(|bonus| (bonus.min_level..=bonus.max_level).contains(&level))
    }

    pub fn request(&self, id: i32) -> Option<&VanguardRequest> {
        self.requests.iter().find(|request| request.id == id)
    }
}

impl RuntimeCatalog {
    pub fn vanguard(&self) -> &VanguardRules {
        &self.vanguard
    }

    /// The request whose objective is `quest`.
    pub fn quest_request(&self, quest: i32) -> Option<&VanguardRequest> {
        self.vanguard
            .requests
            .iter()
            .find(|request| request.quest_id == quest)
    }

    /// The requests a player can finish here. Held back are, whatever their kind,
    /// - those with a task the server does not have (battlegrounds it does not run, missions of
    ///   the Guardian Legion that are still missing),
    /// - those for plants that grow nowhere a player gets to,
    /// - those of festivals, which nobody ends (`services/festival_requests.tsv`),
    /// - hunts for monsters that nobody can meet, standing there or brought by an event, or only
    ///   where no journey leads
    ///   ([`RuntimeCatalog::reachable_continents`]); an entrance opens them.
    ///
    /// Many come back after each report. What limits those in dungeons is the price of a run in
    /// adventure coins (`AdventureCoins::prices`).
    pub fn open_requests(&self) -> impl Iterator<Item = &VanguardRequest> {
        let open = self.open_requests.get_or_init(|| {
            let reachable = self.reachable_continents();
            let mut spawned = HashMap::<QuestNpc, HashSet<i32>>::new();
            let maps = self.combat.all_spawns().map(|(continent, _)| continent);
            let maps: HashSet<i32> = maps.chain(self.combat.dungeon_events().zones()).collect();
            for continent in maps {
                for npc in self.combat.npcs_met(continent) {
                    spawned.entry(npc).or_default().insert(continent);
                }
            }
            let festivals = tera_assets::festival_requests();
            let requests = self.vanguard.requests.iter().enumerate();
            requests
                .filter(|(_, request)| !festivals.contains_key(&request.id))
                .filter(|(_, request)| {
                    // The request itself brings its holder to its places.
                    let leads = |to| request.places.iter().any(|place| place.zone_id == to);
                    let open = |at: i32| reachable.contains(&at) || leads(at);
                    self.can_be_done(request, &spawned, &open)
                })
                .map(|(place, _)| place)
                .collect()
        });
        open.iter().map(|&place| &self.vanguard.requests[place])
    }

    /// How many kills of `npc` a request that is handed out asks for, if one does. In a dungeon no
    /// more of them count in one run, or a single payment would pay such a request many times:
    /// what clears a dungeon is not always what its requests ask for.
    pub fn requested_kills(&self, npc: QuestNpc) -> Option<u32> {
        let wanted = self.requested_kills.get_or_init(|| {
            let mut wanted = HashMap::new();
            let quests = self.open_requests().map(|request| request.quest_id);
            for task in quests
                .filter_map(|id| self.quest(id))
                .flat_map(|quest| quest.tasks())
            {
                if task.kind() == TaskKind::Kill {
                    let count = task.target_count().unwrap_or(1).max(1) as u32;
                    for npc in task.target_npcs() {
                        let most = wanted.entry(npc).or_insert(count);
                        *most = count.max(*most);
                    }
                }
            }
            wanted
        });
        wanted.get(&npc).copied()
    }

    /// Whether every objective is a hunt for a monster that players can meet for the request, or
    /// asks for plants that grow on an `open` map, for fish, or for points of Guardian Legion missions.
    fn can_be_done(
        &self,
        request: &VanguardRequest,
        spawned: &HashMap<QuestNpc, HashSet<i32>>,
        open: &impl Fn(i32) -> bool,
    ) -> bool {
        let Some(quest) = self.quest(request.quest_id) else {
            return false;
        };
        let Some((report, work)) = quest.tasks().split_last() else {
            return false;
        };
        let met = |npc| spawned.get(&npc).into_iter().flatten().any(|&at| open(at));
        let grows = |id| {
            let mut places = self.quest_collection(id).iter();
            places.any(|place| open(place.zone_id))
        };
        // Every request ends with a report in the window: a visit to an NPC that is nowhere, or
        // a delivery to it of what was gathered.
        !work.is_empty()
            && matches!(report.kind(), TaskKind::VisitNpc | TaskKind::DeliverItem)
            && work.iter().all(|task| match task.kind() {
                TaskKind::Kill => task.target_npcs().any(met),
                TaskKind::Gather => {
                    let mut plants = task.collection_ids().peekable();
                    plants.peek().is_some() && plants.all(grows)
                }
                TaskKind::Fish | TaskKind::WinBattleground => true,
                TaskKind::GuardianPoints => {
                    let mut missions = self.combat.dungeon_events().missions().iter();
                    missions.any(|it| {
                        tera_assets::mission_counts(request.quest_id, (it.zone_id, it.id))
                    })
                }
                _ => false,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn the_client_catalog_names_its_requests() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let rules = catalog.vanguard();
        assert_eq!(rules.requests.len(), 171);
        assert_eq!((rules.from_level, rules.reputation), (20, 609));
        assert_eq!(rules.reset_weekday, 2);
        assert_eq!(rules.limits(20).total, 16);
        assert_eq!(rules.weekly_bonus(65).unwrap().items.len(), 5);
        let basilisks = rules.request(800030).unwrap();
        assert_eq!(
            (
                basilisks.min_level,
                basilisks.max_level,
                basilisks.keep_level
            ),
            (20, 22, 23)
        );
        let closed: Vec<i32> = rules
            .requests
            .iter()
            .filter(|request| !catalog.open_requests().any(|open| open.id == request.id))
            .map(|request| request.id)
            .collect();
        println!("{} held back: {closed:?}", closed.len());
        assert!(closed.contains(&800050), "a battleground nobody runs");
        for request in [2204, 2205, 92204, 92205] {
            assert!(!closed.contains(&request), "{request}: Champions' Skyring");
        }
        assert!(closed.contains(&2330), "its monsters stand nowhere");
        assert!(!closed.contains(&98351), "fish");
        assert!(!closed.contains(&98359), "shells of Exodor");
        // Kezzel's Gorge, by its teleportal only.
        assert!(!closed.contains(&2175) && !closed.contains(&92_175));
        // A wrong number in the table would hold back nothing, or something else.
        for (request, festival) in tera_assets::festival_requests() {
            let known = rules.request(*request).expect("a request of a festival");
            let quest = catalog.quest(known.quest_id).unwrap();
            assert_eq!(quest.tasks()[0].kind(), TaskKind::Gather, "{festival}");
            assert!(closed.contains(request), "{request}: {festival}");
        }
        assert!(
            catalog.quest_collection(52).is_empty(),
            "taproots grow nowhere"
        );
        // What the open one collects is worth nothing to anybody else.
        assert_eq!(catalog.merchant_pays(46_734, None).unwrap_or(0), 0);
        assert!(!catalog.items.is_tradable(46_734));
        // Points of the Guardian Legion: each asks for two missions of its own, and only the
        // training of 98334 is there.
        for (request, open) in [
            (98332, false),
            (98333, false),
            (98334, true),
            (98342, false),
        ] {
            assert_eq!(!closed.contains(&request), open, "{request}");
        }
        // Pit of Petrax has an entrance, but asks for level 99.
        assert!(closed.contains(&98321) && closed.contains(&98322));
        // Hunts of the kind `Field` in the dungeon Echoes of Aranea, and a training camp.
        let continents = catalog.reachable_continents();
        for (request, continent) in [(98311, 9069), (98312, 9069), (7005, 3048)] {
            let open = continents.contains(&continent);
            assert_eq!(!closed.contains(&request), open, "{request}");
        }
        // Bastion of Lok and its like have an entrance and a price.
        let coins = &catalog.adventure_coins;
        assert_eq!((coins.price(9087), coins.price(9069)), (40, 0));
        assert_eq!((coins.level(20).most, coins.level(70).growth), (1_400, 3));
        let free = tera_assets::effects::AbnormalityEffectType::FreeDungeonEntry;
        assert!(catalog.abnormality_has_effect(5510, free), "Infinity Coin");
        // 800003 through the matching window only.
        for request in [800001, 800002, 800003, 800004, 800005, 810001, 1102] {
            assert!(!closed.contains(&request), "{request}");
        }
        // Not the monster that clears Bastion of Lok.
        let npc = |hunting_zone_id, template_id| QuestNpc {
            hunting_zone_id,
            template_id,
        };
        // What a request asks for stands somewhere, or an event that can start brings it.
        let combat = &catalog.combat;
        let maps = combat.all_spawns().map(|(continent, _)| continent);
        let maps: HashSet<i32> = maps.chain(combat.dungeon_events().zones()).collect();
        let met = maps
            .iter()
            .flat_map(|&continent| combat.npcs_met(continent));
        let met: HashSet<QuestNpc> = met.collect();
        for request in catalog.open_requests() {
            let quest = catalog.quest(request.quest_id).unwrap();
            let (_, hunts) = quest.tasks().split_last().unwrap();
            // Fish are asked for without anybody to meet.
            for hunt in hunts.iter().filter(|hunt| hunt.target_npcs().count() > 0) {
                let there = hunt.target_npcs().any(|npc| met.contains(&npc));
                assert!(there, "{}", request.id);
            }
        }
        // The first comes once Bloodbound Vulcan is down to 10%.
        for (continent, zone, asked) in [(9087, 487, 101), (9087, 487, 3006), (9025, 425, 8005)] {
            assert!(combat.npcs_met(continent).contains(&npc(zone, asked)));
        }
        assert_eq!(catalog.requested_kills(npc(487, 101)), Some(1));
        assert!(tera_assets::dungeon_clear(9087, 487, 101).is_none());
        // Every kill that a request in a dungeon pays for counts only so often in a run.
        for request in catalog.open_requests() {
            let quest = catalog.quest(request.quest_id).unwrap();
            for npc in quest.tasks()[0].target_npcs() {
                assert!(catalog.requested_kills(npc).is_some(), "{}", request.id);
            }
        }
        // Celestial Arena lets a character in twice a day.
        for request in [98301, 98302, 800030, 2331] {
            assert!(!closed.contains(&request), "{request}");
        }
    }
}
