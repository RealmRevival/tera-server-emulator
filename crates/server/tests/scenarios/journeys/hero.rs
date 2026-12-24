// SPDX-License-Identifier: AGPL-3.0-only

//! A player of a journey: it goes by what the server tells it alone, as the client does.
use super::*;
use std::collections::HashMap;
use tera_datacenter::PlayerSkill;

/// What the player knows of an NPC in sight.
#[derive(Clone)]
pub struct Seen {
    pub npc: QuestNpc,
    pub at: [f32; 3],
    pub villager: bool,
    pub level: i32,
}

impl std::fmt::Debug for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let npc = self.npc;
        write!(
            f,
            "{}:{} (level {})",
            npc.hunting_zone_id, npc.template_id, self.level
        )
    }
}

pub struct Hero {
    pub client: TestClient,
    pub catalog: Arc<RuntimeCatalog>,
    pub id: i32,
    pub class: i32,
    pub template: u32,
    pub zone: i32,
    pub at: [f32; 3],
    pub hp: i64,
    pub max_hp: i64,
    mp: i32,
    pub level: i32,
    pub exp: i64,
    pub npcs: HashMap<u64, Seen>,
    /// The monsters that died in its sight.
    pub slain: Vec<QuestNpc>,
    /// What lies on the ground: item and place.
    pub drops: HashMap<u64, (u32, [f32; 3])>,
    /// Hits given and taken, and the monsters that fell.
    pub struck: usize,
    pub suffered: usize,
    pub deaths: usize,
    /// Heals after which a friend had more life.
    pub healed: usize,
    /// The life of the others in the party, by player.
    friends: HashMap<u32, (i64, i64)>,
    pub messages: Vec<String>,
    pub movies: Vec<u32>,
    acting: bool,
    /// When each skill may be used again.
    ready: HashMap<u32, tokio::time::Instant>,
    /// How often a skill was tried that has never hit.
    misses: HashMap<u32, i32>,
}

impl std::fmt::Debug for Hero {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            class,
            level,
            hp,
            max_hp,
            ..
        } = self;
        write!(f, "class {class} level {level} hp {hp}/{max_hp}, ")?;
        let Self {
            struck,
            suffered,
            deaths,
            ..
        } = self;
        write!(f, "{struck} hits given, {suffered} taken, {deaths} deaths")
    }
}

/// Race and gender that a class can have, and a face for them that was made with the client.
fn look(class: i32) -> ((i32, i32), [u8; 8]) {
    match class {
        8 | 11 => ((4, 1), [0x65, 5, 0x0A, 0, 0x0A, 0x1A, 4, 0]),
        9 | 12 => ((3, 1), [0x65, 0x0D, 0, 0x0F, 0x10, 0x0C, 1, 0]),
        _ => ((0, 1), [0x65, 0x16, 0, 0x10, 0x0F, 0x1B, 3, 0]),
    }
}

impl Hero {
    /// Creates a character of `class` in the lobby of `account` and enters the world with it.
    pub async fn create(
        address: std::net::SocketAddr,
        catalog: &Arc<RuntimeCatalog>,
        (account, name): (&str, &str),
        class: i32,
    ) -> Self {
        let mut client = TestClient::login(address, account).await;
        let ((race, gender), face) = look(class);
        let new = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            Race: race,
            Gender: gender,
            Appearance: face,
            ..Default::default()
        };
        client.send(new).await;
        let created = client.read().await;
        assert_eq!(
            created[2..],
            frame(opcode::S_CREATE_USER, &[1]).unwrap()[2..]
        );
        send_empty(&mut client, opcode::C_GET_USER_LIST).await;
        let list = client.receive_next::<S_GET_USER_LIST>().await;
        let character = list.Characters.iter().find(|it| it.Name == name).unwrap();
        assert_eq!(character.Class, class);
        let id = character.Id;
        client.choose(id).await;
        Self::enter(client, catalog, id, class).await
    }

    /// Logs in with a character that was here before.
    pub async fn back(
        address: std::net::SocketAddr,
        catalog: &Arc<RuntimeCatalog>,
        account: &str,
        (id, class): (i32, i32),
    ) -> Self {
        let client = TestClient::select(address, account, id).await;
        Self::enter(client, catalog, id, class).await
    }

    async fn enter(
        mut client: TestClient,
        catalog: &Arc<RuntimeCatalog>,
        id: i32,
        class: i32,
    ) -> Self {
        arrive(&mut client).await;
        let ((race, gender), _) = look(class);
        let place = &client.entry;
        let mut hero = Self {
            zone: place.Zone,
            at: [place.X, place.Y, place.Z],
            hp: client.stats.Hp,
            max_hp: client.stats.MaxHp,
            mp: client.stats.Mp,
            level: client.stats.Level as i32,
            exp: 0,
            client,
            catalog: catalog.clone(),
            id,
            class,
            template: (10_000 + (race * 2 + gender + 1) * 100 + class + 1) as u32,
            npcs: HashMap::new(),
            slain: Vec::new(),
            drops: HashMap::new(),
            struck: 0,
            suffered: 0,
            deaths: 0,
            healed: 0,
            friends: HashMap::new(),
            messages: Vec::new(),
            movies: Vec::new(),
            acting: false,
            ready: HashMap::new(),
            misses: HashMap::new(),
        };
        // The greeting of the server comes last.
        hero.until(opcode::S_CHAT).await;
        hero.look().await;
        hero
    }

    fn me(&self) -> u64 {
        player_game_id(self.id)
    }

    fn take(&mut self, frame: &[u8]) {
        let me = self.me();
        match field_u16(frame, 2).unwrap() {
            opcode::S_SPAWN_NPC => {
                let it = S_SPAWN_NPC::decode(frame).unwrap();
                let seen = Seen {
                    npc: QuestNpc {
                        hunting_zone_id: it.HuntingZoneId,
                        template_id: it.TemplateId,
                    },
                    at: [it.X, it.Y, it.Z],
                    villager: it.Villager,
                    level: it.Level,
                };
                self.npcs.insert(it.GameId, seen);
            }
            opcode::S_DESPAWN_NPC => {
                let it = S_DESPAWN_NPC::decode(frame).unwrap();
                if let Some(gone) = self.npcs.remove(&it.GameId)
                    && it.Type == 5
                {
                    self.slain.push(gone.npc);
                }
            }
            opcode::S_NPC_LOCATION => {
                let it = S_NPC_LOCATION::decode(frame).unwrap();
                if let Some(seen) = self.npcs.get_mut(&it.GameId) {
                    seen.at = [it.DestX, it.DestY, it.DestZ];
                }
            }
            opcode::S_SPAWN_DROPITEM => {
                let it = S_SPAWN_DROPITEM::decode(frame).unwrap();
                if it
                    .Owners
                    .iter()
                    .any(|owner| owner.PlayerId == self.id as u32)
                {
                    self.drops.insert(it.GameId, (it.Item, [it.X, it.Y, it.Z]));
                }
            }
            opcode::S_DESPAWN_DROPITEM => {
                let id = S_DESPAWN_DROPITEM::decode(frame).unwrap().GameId;
                self.drops.remove(&id);
            }
            opcode::S_CREATURE_CHANGE_HP => {
                let it = S_CREATURE_CHANGE_HP::decode(frame).unwrap();
                if it.Target == me {
                    (self.hp, self.max_hp) = (it.CurHp, it.MaxHp);
                }
            }
            opcode::S_EACH_SKILL_RESULT => {
                let it = S_EACH_SKILL_RESULT::decode(frame).unwrap();
                let hurt = it.Type == 1 && it.Value > 0;
                self.struck += usize::from(hurt && (it.Source == me || it.Owner == me));
                self.suffered += usize::from(hurt && it.Target == me);
            }
            opcode::S_CREATURE_LIFE => {
                let it = S_CREATURE_LIFE::decode(frame).unwrap();
                if it.GameId == me {
                    self.at = [it.X, it.Y, it.Z];
                    if !it.Alive {
                        self.hp = 0;
                        self.deaths += 1;
                    }
                }
            }
            opcode::S_PLAYER_CHANGE_MP => {
                let it = S_PLAYER_CHANGE_MP::decode(frame).unwrap();
                if it.Target == me {
                    self.mp = it.Current;
                }
            }
            opcode::S_PARTY_MEMBER_CHANGE_HP => {
                let it = S_PARTY_MEMBER_CHANGE_HP::decode(frame).unwrap();
                if it.PlayerId != self.id as u32 {
                    self.friends.insert(it.PlayerId, (it.CurrentHp, it.MaxHp));
                }
            }
            opcode::S_PLAYER_CHANGE_EXP => {
                self.exp = S_PLAYER_CHANGE_EXP::decode(frame).unwrap().TotalExp;
            }
            opcode::S_USER_LEVELUP => {
                let it = S_USER_LEVELUP::decode(frame).unwrap();
                if it.GameId == me {
                    self.level = it.Level;
                }
            }
            opcode::S_ACTION_STAGE => {
                let it = S_ACTION_STAGE::decode(frame).unwrap();
                self.acting |= it.GameId == me;
            }
            opcode::S_ACTION_END => {
                let it = S_ACTION_END::decode(frame).unwrap();
                if it.GameId == me {
                    self.acting = false;
                    self.at = [it.X, it.Y, it.Z];
                }
            }
            opcode::S_PLAYER_STAT_UPDATE => {
                let it = S_PLAYER_STAT_UPDATE::decode(frame).unwrap();
                (self.hp, self.max_hp, self.level) = (it.Hp, it.MaxHp, it.Level as i32);
                self.mp = it.Mp;
                self.client.stats = it;
            }
            opcode::S_SKILL_LIST => self.client.skills = S_SKILL_LIST::decode(frame).unwrap(),
            opcode::S_PLAY_MOVIE => self.movies.push(S_PLAY_MOVIE::decode(frame).unwrap().Movie),
            opcode::S_SYSTEM_MESSAGE => {
                let it = S_SYSTEM_MESSAGE::decode(frame).unwrap();
                self.messages.push(it.Message);
            }
            opcode::S_LOAD_TOPO => {
                let it = S_LOAD_TOPO::decode(frame).unwrap();
                (self.zone, self.at) = (it.Zone, [it.X, it.Y, it.Z]);
                self.npcs.clear();
                self.drops.clear();
            }
            _ => {}
        }
    }

    /// Takes in frames up to the next of kind `code`.
    pub async fn until(&mut self, code: u16) -> Vec<u8> {
        let patience = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let late = tokio::time::Instant::now() > patience;
            assert!(!late, "{self:?} waits for {code}, told {:?}", self.messages);
            let frame = self.client.read().await;
            self.take(&frame);
            if field_u16(&frame, 2).unwrap() == code {
                return frame;
            }
        }
    }

    /// Waits for the next map and loads it.
    pub async fn arrive(&mut self) {
        self.until(opcode::S_LOAD_TOPO).await;
        arrive(&mut self.client).await;
        self.until(opcode::S_SPAWN_ME).await;
        self.look().await;
    }

    /// Uses a console command.
    pub async fn order(&mut self, line: &str) {
        console(&mut self.client, &format!("/@{line}")).await;
        self.look().await;
    }

    /// Goes to another map by command.
    pub async fn travel(&mut self, zone: i32, [x, y, z]: [f32; 3]) {
        console(&mut self.client, &format!("/@teleport {zone} {x} {y} {z}")).await;
        self.arrive().await;
        assert_eq!(self.zone, zone);
    }

    /// Goes to a place on the same map by command.
    pub async fn skip_way(&mut self, [x, y, z]: [f32; 3]) {
        console(&mut self.client, &format!("/@gopos {x} {y} {z}")).await;
        self.arrive().await;
    }

    /// Takes in everything that has come.
    pub async fn look(&mut self) -> Vec<Vec<u8>> {
        let frames = self.client.frames_so_far().await;
        for frame in &frames {
            self.take(frame);
        }
        frames
    }

    pub async fn wait(&mut self, ms: u64) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        self.look().await;
    }

    /// Walks to `to` at the pace of a runner, in steps.
    pub async fn walk(&mut self, to: [f32; 3]) {
        loop {
            let way: [f32; 3] = std::array::from_fn(|i| to[i] - self.at[i]);
            let far = way.iter().map(|it| it * it).sum::<f32>().sqrt();
            let part = (STEP / far.max(1.0)).min(1.0);
            let next: [f32; 3] = std::array::from_fn(|i| self.at[i] + way[i] * part);
            let [x, y, z] = self.at;
            let running = C_PLAYER_LOCATION {
                X: x,
                Y: y,
                Z: z,
                Heading: heading(self.at, to),
                DestX: next[0],
                DestY: next[1],
                DestZ: next[2],
                ..Default::default()
            };
            self.client.send(running.clone()).await;
            self.at = next;
            if part >= 1.0 {
                let stop = C_PLAYER_LOCATION {
                    X: next[0],
                    Y: next[1],
                    Z: next[2],
                    MoveType: 7,
                    ..running
                };
                self.client.send(stop).await;
                self.look().await;
                return;
            }
            self.wait(300).await;
        }
    }

    /// The power of an attack, or of what it sends out.
    fn power(&self, skill: &PlayerSkill) -> f64 {
        let combat = &self.catalog.combat;
        let sent = skill.launches.iter();
        let sent = sent.filter_map(|it| combat.player_skill(self.template, it.skill_id));
        let sent = sent.map(|it| it.total_atk);
        sent.fold(skill.total_atk, f64::max)
    }

    /// The attack to use now: the strongest that is ready and has not failed thrice.
    fn attack(&self) -> Option<PlayerSkill> {
        let now = tokio::time::Instant::now();
        let combat = &self.catalog.combat;
        let learned = self.client.skills.Skills.iter().filter(|it| it.Active);
        let known = learned.filter_map(|it| combat.player_skill(self.template, it.Id as u32));
        known
            .filter(|it| {
                let pressed = it.is_held || it.locks_on || it.hit_on_release;
                let ready = self.ready.get(&it.skill_id).is_none_or(|at| *at <= now);
                let hits = self
                    .misses
                    .get(&it.skill_id)
                    .is_none_or(|misses| *misses < 3);
                !pressed && ready && hits && it.mp_cost <= self.mp && self.power(it) > 0.0
            })
            .max_by(|a, b| self.power(a).total_cmp(&self.power(b)))
            .cloned()
    }

    /// Uses `skill` on `target` and waits for its end.
    async fn strike(&mut self, skill: PlayerSkill, target: u64) {
        let Some(goal) = self.npcs.get(&target).map(|seen| seen.at) else {
            return;
        };
        let [x, y, z] = self.at;
        let id = action(skill.skill_id);
        let facing = heading(self.at, goal);
        if skill.shot_leaves_ms.is_some() {
            let shot = C_START_INSTANCE_SKILL {
                SkillId: id,
                Heading: facing,
                X: x,
                Y: y,
                Z: z,
                Targets: vec![InstanceSkillTarget {
                    ArrowId: 0,
                    GameId: target,
                    HitCylinderId: 0,
                }],
                Endpoints: vec![SkillEndpoint {
                    X: goal[0],
                    Y: goal[1],
                    Z: goal[2] + 30.0,
                }],
                ..Default::default()
            };
            self.client.send(shot).await;
        } else {
            let start = C_START_SKILL {
                SkillId: id,
                Heading: facing,
                X: x,
                Y: y,
                Z: z,
                DestX: goal[0],
                DestY: goal[1],
                DestZ: goal[2],
                Target: target,
                ..Default::default()
            };
            self.client.send(start).await;
        }
        let pause = Duration::from_millis(skill.cooldown_ms.max(0) as u64 + 100);
        let again = tokio::time::Instant::now() + pause;
        self.ready.insert(skill.skill_id, again);
        let struck = self.struck;
        self.look().await;
        self.rest().await;
        if !skill.launches.is_empty() && self.struck == struck {
            self.wait(500).await;
        }
        let misses = self.misses.entry(skill.skill_id).or_default();
        if self.struck > struck {
            // It works, and will after a miss, too.
            *misses = i32::MIN;
        } else {
            *misses += 1;
        }
    }

    /// Fights `target` until it falls. Whoever dies gives up.
    pub async fn fight(&mut self, target: u64) -> Result<(), String> {
        let before = self.struck;
        for _ in 0..400 {
            let Some(seen) = self.npcs.get(&target).cloned() else {
                return Ok(());
            };
            if self.hp == 0 {
                return Err(format!(
                    "died against {seen:?} after {} hits",
                    self.struck - before
                ));
            }
            if self.hp * 2 < self.max_hp {
                self.drink().await;
            }
            if self.heal().await {
                continue;
            }
            if distance(self.at, seen.at) > REACH {
                let near: [f32; 3] = std::array::from_fn(|i| {
                    seen.at[i]
                        + (self.at[i] - seen.at[i]) * (REACH - 10.0) / distance(self.at, seen.at)
                });
                self.walk(near).await;
            }
            match self.attack() {
                Some(skill) => self.strike(skill, target).await,
                None => {
                    // What has only missed so far deserves another try.
                    self.misses.retain(|_, misses| *misses < 0);
                    self.wait(100).await;
                }
            }
        }
        Err(format!("{} hits did not suffice", self.struck - before))
    }

    /// Heals the friend who needs it most, if the class can lock on to friends.
    async fn heal(&mut self) -> bool {
        let hurt = self
            .friends
            .iter()
            .filter(|(_, (hp, max))| *hp > 0 && hp * 4 < max * 3);
        let Some((&friend, _)) = hurt.min_by_key(|(_, (hp, max))| hp * 100 / max) else {
            return false;
        };
        let combat = &self.catalog.combat;
        let learned = self.client.skills.Skills.iter().filter(|it| it.Active);
        let known = learned.filter_map(|it| combat.player_skill(self.template, it.Id as u32));
        let heals = known.filter(|it| {
            it.locks_on && it.spares_enemies && it.cooldown_ms == 0 && it.mp_cost <= self.mp
        });
        let Some(skill) = heals.max_by_key(|it| it.skill_id) else {
            return false;
        };
        let (lock, shot) = (action(skill.skill_id), action(skill.next_skill_id));
        let before = self.friends[&friend].0;
        let player = friend;
        let friend = player_game_id(friend as i32);
        let [x, y, z] = self.at;
        let start = C_START_SKILL {
            SkillId: lock,
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        };
        self.client.send(start).await;
        self.wait(300).await;
        let aim = C_CAN_LOCKON_TARGET {
            Target: friend,
            Unk: 0,
            SkillId: lock,
        };
        self.client.send(aim).await;
        self.wait(200).await;
        let fire = C_START_TARGETED_SKILL {
            SkillId: shot,
            Targets: vec![TargetedSkillTarget {
                GameId: friend,
                ..Default::default()
            }],
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        };
        self.client.send(fire).await;
        self.wait(100).await;
        self.rest().await;
        self.healed += usize::from(self.friends[&player].0 > before);
        true
    }

    /// Waits for the end of the skill it is using.
    async fn rest(&mut self) {
        for _ in 0..50 {
            if !self.acting || self.hp == 0 {
                break;
            }
            self.wait(100).await;
        }
    }

    /// Drinks one of the potions every new character has, if it may already have another.
    async fn drink(&mut self) {
        let now = tokio::time::Instant::now();
        if self.ready.get(&POTION).is_none_or(|at| *at <= now) {
            let [x, y, z] = self.at;
            let potion = C_USE_ITEM {
                OwnerId: self.me(),
                ItemId: POTION,
                X: x,
                Y: y,
                Z: z,
                ..Default::default()
            };
            self.client.send(potion).await;
            self.ready.insert(POTION, now + Duration::from_secs(10));
            self.look().await;
        }
    }

    /// Picks up everything of its own that lies around.
    pub async fn loot(&mut self) -> Vec<u32> {
        let mut got = Vec::new();
        for (drop, (item, at)) in self.drops.clone() {
            self.walk(at).await;
            self.client.send(C_TRY_LOOT_DROPITEM { GameId: drop }).await;
            self.wait(200).await;
            if !self.drops.contains_key(&drop) {
                got.push(item);
            }
        }
        got
    }

    /// Rests, goes to `place`, fights who stands nearest there and picks up what falls. Whoever
    /// dies gets up again and returns false.
    pub async fn hunt(&mut self, place: [f32; 3]) -> bool {
        for _ in 0..60 {
            if self.hp * 10 >= self.max_hp * 9 {
                break;
            }
            self.wait(2_000).await;
        }
        self.walk(place).await;
        self.wait(500).await;
        let enemies = self.npcs.iter().filter(|(_, it)| !it.villager);
        let near = enemies.min_by(|a, b| {
            let far = |it: &Seen| distance(it.at, self.at);
            far(a.1).total_cmp(&far(b.1))
        });
        let Some((&target, _)) = near else {
            self.wait(5_000).await;
            return false;
        };
        let end = self.fight(target).await;
        if self.hp == 0 {
            // It wakes up in the village, or at the entrance of its dungeon.
            self.client.send(C_REVIVE_NOW { Type: 0, Id: 0 }).await;
            self.arrive().await;
        } else {
            self.loot().await;
        }
        end.is_ok()
    }

    /// The enemy nearby that falls first: bosses come after all who help them.
    pub fn weakest(&self) -> Option<u64> {
        let life = |npc: QuestNpc| self.catalog.combat.npc(npc).map(|it| it.max_hp);
        let near = |it: &Seen| !it.villager && distance(it.at, self.at) < 1_500.0;
        let enemies = self.npcs.iter().filter(|(_, it)| near(it));
        enemies
            .map(|(&id, it)| (life(it.npc), id))
            .min()
            .map(|(_, id)| id)
    }

    /// Fights `target` together with others. Whoever dies comes back to `place`.
    pub async fn join(&mut self, target: u64, place: [f32; 3]) {
        let zone = self.zone;
        self.look().await;
        // Who does not see it yet looks for it where the others are.
        if !self.npcs.contains_key(&target) {
            self.skip_way(place).await;
        }
        let _ = self.fight(target).await;
        if self.hp == 0 {
            self.client.send(C_REVIVE_NOW { Type: 0, Id: 0 }).await;
            self.arrive().await;
            self.travel(zone, place).await;
        }
    }

    /// Opens the shop of `merchant` through its menu and buys `amount` of `item`.
    pub async fn trade(&mut self, merchant: QuestNpc, item: u32, amount: u32) {
        let known = self.npcs.iter().find(|(_, it)| it.npc == merchant);
        let id = *known.expect("the merchant").0;
        self.client.send(C_NPC_CONTACT { GameId: id }).await;
        let menu = self.client.receive_next::<S_DIALOG>().await;
        let shop = menu.Buttons.iter().find(|it| it.Text == "@npc:3");
        let choice = C_DIALOG {
            Id: menu.Id,
            Index: shop.expect("a shop").Index,
            ..Default::default()
        };
        self.client.send(choice).await;
        let contract = self
            .client
            .receive_next::<S_STORE_SELL_LIST>()
            .await
            .ContractId;
        let me = self.me();
        let basket = C_STORE_BUY_ADD_BASKET {
            GameId: me,
            ContractId: contract,
            ItemId: item,
            Amount: amount,
        };
        self.client.send(basket).await;
        self.look().await;
        let commit = C_STORE_COMMIT {
            GameId: me,
            ContractId: contract,
        };
        self.client.send(commit).await;
        self.look().await;
    }

    /// Learns the simplest recipe from its design and makes its goods once.
    pub async fn craft(&mut self) {
        let recipes = self.catalog.recipes();
        let simple = recipes.filter(|it| it.proficiency == 0 && it.grade == 0);
        let recipe = simple
            .min_by_key(|it| (it.production_points, it.id))
            .unwrap();
        let (id, design) = (recipe.id, recipe.design_item_id);
        let materials = recipe.materials.iter().map(|it| (it.item_id, it.amount));
        for (item, amount) in materials.collect::<Vec<_>>() {
            self.order(&format!("item_add {item} {amount}")).await;
        }
        self.order(&format!("item_add {design} 1")).await;
        let using = C_USE_ITEM {
            OwnerId: self.me(),
            ItemId: design,
            ..Default::default()
        };
        self.client.send(using).await;
        let list = self.client.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
        assert!(list.Recipes.iter().any(|it| it.Id == id));
        // Whoever has just moved cannot begin.
        self.wait(1_500).await;
        let work = C_START_PRODUCE {
            Recipe: id,
            Additive: 0,
        };
        self.client.send(work).await;
        assert!(self.client.receive_next::<S_END_PRODUCE>().await.Success);
    }

    /// Puts on the best weapon, body, hands and feet that quests give a class up to its level.
    pub async fn arm(&mut self, db: &Database) {
        let items = &self.catalog.items;
        let given: std::collections::BTreeSet<u32> = (1..100_000)
            .filter_map(|id| self.catalog.quest(id))
            .flat_map(|quest| quest.rewards.iter().flatten())
            .flat_map(|reward| &reward.items)
            .map(|item| item.item_id)
            .collect();
        for slot in [1, 3, 4, 5] {
            let fits = given.iter().copied().filter(|&item| {
                items.slot(item) == Some(slot)
                    && items.fits_class(item, self.class)
                    && items.wearers(item).level as i32 <= self.level
            });
            let Some(best) = fits.max_by_key(|&item| items.item_level(item)) else {
                continue;
            };
            console(&mut self.client, &format!("/@item_add {best} 1")).await;
            self.client.frames_so_far().await;
            let held = db
                .lock()
                .items(self.id, tera_database::Container::Inventory);
            let held = held.unwrap();
            let from = held
                .iter()
                .find(|it| it.template == best)
                .unwrap()
                .position
                .slot;
            let on = C_MOVE_ITEM {
                GameId: self.me(),
                ..wear(from, slot)
            };
            self.client.send(on).await;
        }
        self.look().await;
    }
}

/// How far a runner gets in 300 ms.
const STEP: f32 = 45.0;
/// How close the hero goes to whom it fights.
const REACH: f32 = 60.0;

pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn heading(from: [f32; 3], to: [f32; 3]) -> i16 {
    let turn = (to[1] - from[1]).atan2(to[0] - from[0]) / std::f32::consts::TAU;
    (turn * 65_536.0) as i32 as i16
}
