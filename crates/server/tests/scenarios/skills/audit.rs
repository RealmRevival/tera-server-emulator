// SPDX-License-Identifier: AGPL-3.0-only

//! Casts every skill a level 70 character of each class can start at a monster in front of it,
//! with the real catalog, and writes down what arrives. It also tries the skills behind a locked
//! category with the buffs that open it (Fusion), Runeburst on an enemy with runemarks, and the
//! skills that polishing options bring. Skills that only start from a block or from the ground are
//! refused; the table says so. It has a row for each distance: a skill may gain close by and lose
//! farther away.
//!
//! `cargo test -p tera-server --test scenarios attack_skills_reach -- --ignored --nocapture`
//!
//! `TERA_TEST_CATALOG` names the catalog (default: `data/game_data`),
//! `TERA_AUDIT_OUTPUT` the table to write, `TERA_AUDIT_SIZE` the size of the monster (0 small, 1
//! medium, 2 large, which nothing pushes), and `TERA_AUDIT_SKILLS` single skills as
//! `class:skill,...`.

use super::*;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

/// Race and gender with skills of the class: only some have those of the later classes.
const LOOKS: [(i32, i32); 13] = [
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (4, 1),
    (3, 1),
    (0, 0),
    (4, 1),
    (3, 1),
];
const LEVEL: i32 = 70;
/// How far ahead the monster stands, one try after the other.
const DISTANCES: [f32; 8] = [75.0, 130.0, 200.0, 260.0, 330.0, 400.0, 480.0, 40.0];
/// How close the bodies of the monster and the player can come.
const BODIES: f32 = 55.0;
const MONSTER_AT: [f32; 3] = [16_600.0, 1_253.0, -4_410.0];
/// Characters that work side by side, each on a thread with a simulated time of its own, shared out by the number of casts of their class.
const WORKERS: usize = 64;
/// The buffs that open a locked skill category.
const OPENED_BY: [(i32, &[u32]); 4] = [
    (143, &[600_200]),
    (2_023, &[201_000]),
    (5_036, &[502_020, 502_030, 502_040, 502_050]),
    (5_039, &[502_052]),
];
const OPTIONS: usize = 3;

/// What one cast did.
#[derive(Clone, Default)]
struct Outcome {
    distance: f32,
    stopped: bool,
    /// The skill moves its caster.
    moves: bool,
    stages: Vec<u32>,
    refused: bool,
    /// Hits by the skill that they name.
    hits: BTreeMap<u32, Hits>,
}

/// How many hits, how many of them critical, and the damage of both kinds.
#[derive(Clone, Copy, Default)]
struct Hits {
    count: usize,
    critical: usize,
    plain_damage: i64,
    critical_damage: i64,
}

impl Outcome {
    fn damage(&self) -> i64 {
        let damage = |hits: &Hits| hits.plain_damage + hits.critical_damage;
        self.hits.values().map(damage).sum()
    }

    /// For the choice among several casts, critical hits count like others.
    fn worth(&self) -> i64 {
        let worth = |hits: &Hits| hits.plain_damage + hits.critical_damage / 2;
        self.hits.values().map(worth).sum()
    }
}

/// Skills with power that hurt nobody here, and why.
const SILENT: [(i32, &[u32], &str); 5] = [
    (
        1,
        &[20_200, 20_230, 20_240],
        "strikes back at whoever hits its block",
    ),
    (
        8,
        &[150_300, 150_330, 150_381],
        "answers the first hit it takes with other skills",
    ),
    (
        9,
        &[20_600, 20_601],
        "falls on a place the client picks, which this test does not",
    ),
    (
        9,
        &[51_000, 51_010, 51_020],
        "leads to the shots of its chain",
    ),
    (
        10,
        &[30_200],
        "picks a place for the next skill, which strikes",
    ),
];
/// Runeburst of the Valkyrie sends its runes after a marked enemy.
const RUNES: [u32; 5] = [161_200, 161_230, 161_299, 166_200, 166_230];
/// Each hit of this skill leaves two runemarks.
const MARKING: u32 = 30_900;

/// What has to happen before a skill can work.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
enum With {
    #[default]
    Nothing,
    Buff(u32),
    Runemarks,
    /// The polishing options of this number are on.
    Option(usize),
}

impl std::fmt::Display for With {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nothing => write!(f, "-"),
            Self::Buff(id) => write!(f, "{id}"),
            Self::Runemarks => write!(f, "runemarks"),
            Self::Option(number) => write!(f, "option {number}"),
        }
    }
}

#[derive(Clone, Copy)]
struct Job {
    skill: u32,
    with: With,
    distance: f32,
    stopped: bool,
}

/// The casts of one class, and what came of them.
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    refused: HashSet<(u32, With)>,
    /// The better of the tries at each distance.
    best: BTreeMap<(u32, With, i32), Outcome>,
}

impl Queue {
    fn next(&mut self) -> Option<Job> {
        loop {
            let job = self.jobs.pop_front()?;
            if !self.refused.contains(&(job.skill, job.with)) {
                return Some(job);
            }
        }
    }

    fn done(&mut self, job: Job, outcome: Outcome) {
        let key = (job.skill, job.with);
        if outcome.stages.is_empty() {
            self.refused.insert(key);
        }
        // Leaps go over the monster or are stopped by it, so both are tried.
        if outcome.moves && job.stopped {
            self.jobs.push_back(Job {
                stopped: false,
                ..job
            });
        }
        let place = (job.skill, job.with, job.distance as i32);
        let best = self.best.entry(place).or_default();
        if best.stages.is_empty() || outcome.worth() > best.worth() {
            *best = outcome;
        }
    }
}

struct Caster {
    catalog: Arc<RuntimeCatalog>,
    client: TestClient,
    monster: u64,
    projectiles: HashSet<u64>,
    seen: Outcome,
    ended: bool,
    /// The skill of the running action.
    running: Option<u64>,
    quiet: usize,
    /// Whether the monster's body stops the character.
    stopped: bool,
}

const TICK: Duration = Duration::from_millis(100);

impl Caster {
    async fn enter(address: std::net::SocketAddr, catalog: Arc<RuntimeCatalog>) -> Self {
        let mut client = TestClient::select(address, "first", 1).await;
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        let mut monster = 0;
        // The greeting comes last, the monster before or after it.
        let mut greeted = false;
        while monster == 0 || !greeted {
            let frame = client.read().await;
            match field_u16(&frame, 2).unwrap() {
                S_SPAWN_NPC::OPCODE => monster = S_SPAWN_NPC::decode(&frame).unwrap().GameId,
                opcode::S_CHAT => greeted = true,
                _ => {}
            }
        }
        let mut caster = Self {
            catalog,
            client,
            monster,
            projectiles: HashSet::new(),
            seen: Outcome::default(),
            ended: false,
            running: None,
            quiet: 0,
            stopped: false,
        };
        for command in [
            &format!("perfect_level {LEVEL}"),
            "nocool on",
            "stfull on",
            "invincible on",
        ] {
            caster.order(command).await;
        }
        caster
    }

    async fn order(&mut self, command: &str) {
        self.client
            .send(C_CHAT {
                Message: format!("/@{command}"),
                Channel: 0,
            })
            .await;
        self.sync().await;
    }

    /// Reads whatever the server has sent so far.
    async fn sync(&mut self) {
        self.client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        self.quiet += 1;
        let mut blocked = None;
        loop {
            let frame = self.client.read().await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_RESPONSE_GAMESTAT_PONG => break,
                S_ACTION_STAGE::OPCODE => {
                    let stage = S_ACTION_STAGE::decode(&frame).unwrap();
                    if stage.GameId == player_game_id(1) {
                        let skill = template(stage.SkillId);
                        if self.seen.stages.last() != Some(&skill) {
                            self.seen.stages.push(skill);
                        }
                        self.seen.moves |= (stage.DestX - stage.X).abs() > 10.0;
                        blocked = blocked.or(self.bumps(&stage));
                        (self.ended, self.quiet) = (false, 0);
                        self.running = Some(stage.SkillId);
                    }
                }
                S_ACTION_END::OPCODE => {
                    let end = S_ACTION_END::decode(&frame).unwrap();
                    if end.GameId == player_game_id(1) {
                        (self.ended, self.quiet) = (true, 0);
                        self.running = None;
                    }
                }
                S_SPAWN_NPC::OPCODE => {
                    self.monster = S_SPAWN_NPC::decode(&frame).unwrap().GameId;
                }
                S_CANNOT_START_SKILL::OPCODE => self.seen.refused = true,
                S_EACH_SKILL_RESULT::OPCODE => {
                    let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                    if hit.Target == self.monster && hit.Type == 1 && hit.Value > 0 {
                        let sum = self.seen.hits.entry(template(hit.SkillId)).or_default();
                        sum.count += 1;
                        if hit.Crit {
                            sum.critical += 1;
                            sum.critical_damage += hit.Value;
                        } else {
                            sum.plain_damage += hit.Value;
                        }
                        self.quiet = 0;
                    }
                }
                S_START_USER_PROJECTILE::OPCODE => {
                    let id = S_START_USER_PROJECTILE::decode(&frame).unwrap().Id;
                    self.projectiles.insert(id);
                }
                S_SPAWN_PROJECTILE::OPCODE => {
                    let id = S_SPAWN_PROJECTILE::decode(&frame).unwrap().Id;
                    self.projectiles.insert(id);
                }
                S_END_USER_PROJECTILE::OPCODE => {
                    let id = S_END_USER_PROJECTILE::decode(&frame).unwrap().Id;
                    self.projectiles.remove(&id);
                    self.quiet = 0;
                }
                S_DESPAWN_PROJECTILE::OPCODE => {
                    let id = S_DESPAWN_PROJECTILE::decode(&frame).unwrap().Id;
                    self.projectiles.remove(&id);
                    self.quiet = 0;
                }
                _ => {}
            }
        }
        if let Some(report) = blocked {
            self.client.send(report).await;
        }
    }

    /// Where the monster's body stops a stage that would carry its caster through: the client
    /// reports that place.
    fn bumps(&self, stage: &S_ACTION_STAGE) -> Option<C_NOTIFY_LOCATION_IN_ACTION> {
        let edge = MONSTER_AT[0] - BODIES;
        (self.stopped && stage.X <= edge && stage.DestX > edge).then_some(
            C_NOTIFY_LOCATION_IN_ACTION {
                SkillId: stage.SkillId,
                Stage: stage.Stage,
                X: edge,
                Y: stage.Y,
                Z: stage.Z,
                Heading: stage.Heading,
            },
        )
    }

    async fn wait(&mut self, time: Duration) {
        let until = tokio::time::Instant::now() + time;
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(TICK).await;
            self.sync().await;
        }
    }

    /// Lets the action and all it sent out end.
    async fn settle(&mut self) {
        let start = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(TICK).await;
            self.sync().await;
            let idle = self.seen.stages.is_empty() || self.ended;
            let done = idle && self.projectiles.is_empty() && self.quiet > 8;
            if done || start.elapsed() > Duration::from_secs(15) {
                self.projectiles.clear();
                return;
            }
        }
    }

    /// Whether the client holds the button of a skill that turns into a held one.
    fn turns_into_held(&self, skill: &tera_datacenter::PlayerSkill) -> bool {
        self.catalog
            .combat
            .player_skill(skill.template_id, skill.redirect_skill_id)
            .is_some_and(|to| to.is_held)
    }

    /// The speed of what `skill` sends out, if it waits for the button to be pressed again.
    fn waits(&self, skill: &tera_datacenter::PlayerSkill) -> Option<f32> {
        let of = |id| self.catalog.combat.player_skill(skill.template_id, id);
        let sent = |skill: &tera_datacenter::PlayerSkill| {
            let mut launches = skill.launches.iter();
            let waiting = launches.find(|it| of(it.skill_id).is_some_and(|it| it.waits_for_shot));
            waiting.map(|launch| launch.speed)
        };
        sent(skill).or_else(|| of(skill.redirect_skill_id).and_then(sent))
    }

    /// Casts the skill of `job` at a fresh monster.
    async fn attempt(&mut self, template: u32, job: Job) -> Outcome {
        if let Some(skill) = self.running.take() {
            self.client
                .send(C_CANCEL_SKILL {
                    SkillId: skill,
                    Type: 1,
                })
                .await;
        }
        // A follow-up may still begin a while after the attack that leads to it. No try may
        // profit from the one before it.
        tokio::time::sleep(Duration::from_secs(3)).await;
        self.sync().await;
        for command in [
            "clearbuff",
            "add_hp 9999999",
            "mpfull",
            // The monster comes back unharmed to where it belongs.
            "despawnallnpc",
            "spawnallnpc",
            "pausenpc 5000",
        ] {
            self.order(command).await;
        }
        self.stopped = job.stopped;
        let catalog = self.catalog.clone();
        let skill = |id: u32| catalog.combat.player_skill(template, id).unwrap();
        match job.with {
            With::Buff(id) => self.order(&format!("abnormality {id} 60000")).await,
            With::Runemarks => {
                for _ in 0..4 {
                    self.cast(skill(MARKING), DISTANCES[0]).await;
                }
            }
            With::Nothing | With::Option(_) => {}
        }
        self.cast(skill(job.skill), job.distance).await
    }

    /// Casts `skill` the way the client does, `distance` in front of the monster.
    async fn cast(&mut self, skill: &tera_datacenter::PlayerSkill, distance: f32) -> Outcome {
        let [x, y, z] = [MONSTER_AT[0] - distance, MONSTER_AT[1], MONSTER_AT[2]];
        self.client
            .send(C_PLAYER_LOCATION {
                X: x,
                Y: y,
                Z: z,
                DestX: x,
                DestY: y,
                DestZ: z,
                ..Default::default()
            })
            .await;
        self.sync().await;
        self.seen = Outcome {
            distance,
            stopped: self.stopped,
            ..Default::default()
        };
        (self.ended, self.quiet) = (false, 0);
        let id = (1u64 << 28) | u64::from(skill.skill_id);
        let monster = self.monster;
        let press = |press| C_PRESS_SKILL {
            SkillId: id,
            Press: press,
            X: x,
            Y: y,
            Z: z,
            Heading: 0,
        };
        if skill.shot_leaves_ms.is_some() {
            self.client
                .send(C_START_INSTANCE_SKILL {
                    SkillId: id,
                    X: x,
                    Y: y,
                    Z: z,
                    Targets: vec![InstanceSkillTarget {
                        ArrowId: 0,
                        GameId: monster,
                        HitCylinderId: 0,
                    }],
                    Endpoints: vec![SkillEndpoint {
                        X: MONSTER_AT[0],
                        Y: y,
                        Z: z + 30.0,
                    }],
                    ..Default::default()
                })
                .await;
        } else if skill.is_held || skill.hit_on_release || self.turns_into_held(skill) {
            self.client.send(press(true)).await;
            // Well into the last stage of a charge.
            let charge = u64::from(skill.max_charge_ms).clamp(6_000, 9_000) - 4_000;
            self.wait(Duration::from_millis(charge)).await;
            self.client.send(press(false)).await;
        } else {
            let start = C_START_SKILL {
                SkillId: id,
                X: x,
                Y: y,
                Z: z,
                DestX: MONSTER_AT[0],
                DestY: y,
                DestZ: z,
                Target: monster,
                ..Default::default()
            };
            self.client.send(start.clone()).await;
            if let Some(speed) = self.waits(skill) {
                // When it is at the monster.
                self.wait(Duration::from_secs_f32(distance / speed)).await;
                self.client.send(start).await;
            }
            if skill.locks_on {
                self.wait(Duration::from_millis(300)).await;
                self.client
                    .send(C_CAN_LOCKON_TARGET {
                        Target: monster,
                        Unk: 0,
                        SkillId: id,
                    })
                    .await;
                self.wait(Duration::from_millis(200)).await;
                self.client
                    .send(C_START_TARGETED_SKILL {
                        SkillId: (1u64 << 28) | u64::from(skill.next_skill_id),
                        Targets: vec![TargetedSkillTarget {
                            GameId: monster,
                            ..Default::default()
                        }],
                        X: x,
                        Y: y,
                        Z: z,
                        DestX: MONSTER_AT[0],
                        DestY: y,
                        DestZ: z,
                        ..Default::default()
                    })
                    .await;
            }
        }
        self.settle().await;
        std::mem::take(&mut self.seen)
    }
}

fn template(packed: u64) -> u32 {
    (packed & 0x0FFF_FFFF) as u32
}

/// The skills of a class at its level: which it learned, and which these lead to.
fn startable(catalog: &RuntimeCatalog, class: i32) -> (u32, HashSet<u32>, BTreeSet<u32>) {
    let (race, gender) = LOOKS[class as usize];
    let template = (10_000 + (race * 2 + gender + 1) * 100 + class + 1) as u32;
    let learnable = catalog.learnable_skills(class, race, gender);
    let learned = learnable
        .iter()
        .filter(|skill| skill.required_level <= LEVEL)
        .map(|skill| (skill.skill_id, skill.is_active));
    let granted = catalog.granted_skills(class, LEVEL, template, race, gender);
    let known: BTreeSet<_> = learned.chain(granted).collect();
    let learned: HashSet<u32> = tera_datacenter::current_ranks(known.into_iter().collect())
        .into_iter()
        .filter(|&(_, active)| active)
        .map(|(id, _)| id as u32)
        .collect();
    let all = catalog
        .combat
        .startable_skills(template, learned.iter().copied());
    let known = |id: &u32| catalog.combat.player_skill(template, *id).is_some();
    (
        template,
        learned,
        all.into_iter().filter(known).collect::<BTreeSet<_>>(),
    )
}

fn audit_catalog(directory: &Path) -> Arc<RuntimeCatalog> {
    let real = std::env::var_os("TERA_TEST_CATALOG").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"),
        PathBuf::from,
    );
    for name in [
        "abnormalities.json",
        "class_skills.json",
        "equipment_stats.json",
        "passivities.json",
        "player_skills.json",
        "reactions.json",
        "skill_polishing.json",
        "skills.tsv",
    ] {
        std::fs::copy(real.join(name), directory.join(name)).unwrap();
    }
    // A monster that hardly walks (`combat/npc/speeds.tsv`).
    let size = std::env::var("TERA_AUDIT_SIZE").unwrap_or_else(|_| "2".into());
    put(
        directory,
        "npcs.tsv",
        format!(
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\t\
             appear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\texp\t\
             hide_at_task_start\tattack\tdefence\tsize\twide_broadcaster\twalk_speed\t\
             run_speed\thit_cylinders\tanger_gauge\tspawn_script_id\tdespawn_script_id\t\
             obstacle\tbody\n\
             38\t34\t300930\t70\t900000000000000\t1.0\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t160\t{size}\t0\t\
             0\t0\t[{{\"radius\":35.0,\"angle\":0.0,\"distance\":0.0,\"z\":0.0,\"height\":120.0}}]\t0\t\
             0\t0\t0\t3009300\n"
        ),
    );
    let [x, y, z] = MONSTER_AT;
    put(
        directory,
        "spawns.tsv",
        format!("continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n5\t38\t34\t{x}\t{y}\t{z}\n"),
    );
    Arc::new(RuntimeCatalog::from_cache(directory).unwrap())
}

/// The options of `number` of all polishings of a class.
fn options(catalog: &RuntimeCatalog, class: i32, number: usize) -> Vec<(i32, i32, Vec<i32>)> {
    catalog
        .class_polishings(class)
        .filter(|polishing| polishing.option)
        .filter_map(|polishing| {
            let effect = polishing.effects.get(number - 1)?;
            Some((polishing.id, effect.id, effect.passivities.clone()))
        })
        .collect()
}

/// The casts to try, by class and polishing options (0 for none).
fn plan(
    catalog: &RuntimeCatalog,
    class: i32,
    number: usize,
    (template, learned, all): &(u32, HashSet<u32>, BTreeSet<u32>),
    wanted: &dyn Fn(u32) -> bool,
) -> Queue {
    let combat = &catalog.combat;
    let mut tried = Vec::new();
    if number == 0 {
        for &id in all.iter().filter(|&&id| wanted(id)) {
            let categories = &combat.player_skill(*template, id).unwrap().categories;
            let opened = OPENED_BY
                .iter()
                .find(|(locked, _)| categories.contains(locked));
            if class == 12 && RUNES.contains(&id) {
                tried.push((id, With::Runemarks));
            } else if let Some((_, buffs)) = opened {
                tried.extend(buffs.iter().map(|&buff| (id, With::Buff(buff))));
            } else {
                tried.push((id, With::Nothing));
            }
        }
    } else {
        let brought = options(catalog, class, number)
            .into_iter()
            .flat_map(|(.., passivities)| passivities)
            .filter_map(|id| catalog.replacement_skill(id));
        let more = combat.startable_skills(*template, learned.iter().copied().chain(brought));
        let more: BTreeSet<_> = more
            .into_iter()
            .filter(|id| !all.contains(id) && combat.player_skill(*template, *id).is_some())
            .collect();
        tried.extend(
            more.into_iter()
                .filter(|&id| wanted(id))
                .map(|id| (id, With::Option(number))),
        );
    }
    // A refused skill shows at the first distance.
    let jobs = DISTANCES.iter().flat_map(|&distance| {
        tried.iter().map(move |&(skill, with)| Job {
            skill,
            with,
            distance,
            stopped: true,
        })
    });
    Queue {
        jobs: jobs.collect(),
        ..Default::default()
    }
}

/// A new character of the class with these options on, saved in `path`.
fn character(catalog: &RuntimeCatalog, class: i32, number: usize, path: &Path) -> Database {
    let (race, gender) = LOOKS[class as usize];
    let mut store = Store::open(path).unwrap();
    let new = C_CREATE_USER {
        Name: "Alice".into(),
        Class: class,
        Race: race,
        Gender: gender,
        ..Default::default()
    };
    store.create("first", &new).unwrap();
    // Reapers begin on an island of their own.
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "UPDATE characters SET zone_id=5, x=16260.0, y=1253.0, z=-4410.0, heading=0",
            [],
        )
        .unwrap();
    if number > 0 {
        rusqlite::Connection::open(path)
            .unwrap()
            .execute("UPDATE characters SET level=?1", [LEVEL])
            .unwrap();
        for (polishing, effect, _) in options(catalog, class, number) {
            let purchase = tera_database::PolishingPurchase {
                polishing,
                effect,
                option: true,
                price: 0,
                materials: &[],
            };
            store.buy_polishing(1, &purchase, |_| true).unwrap();
        }
    }
    Arc::new(Mutex::new(store))
}

#[test]
#[ignore = "requires a local GF catalog"]
fn attack_skills_reach_the_monster_in_front() {
    let temp = tempfile::tempdir().unwrap();
    let catalog = audit_catalog(temp.path());
    let only: Option<HashSet<(i32, u32)>> = std::env::var("TERA_AUDIT_SKILLS").ok().map(|list| {
        list.split(',')
            .filter_map(|entry| entry.split_once(':'))
            .map(|(class, skill)| (class.parse().unwrap(), skill.parse().unwrap()))
            .collect()
    });
    let classes: Vec<_> = (0..13).map(|class| startable(&catalog, class)).collect();
    let mut queues = Vec::new();
    for (class, known) in (0..).zip(&classes) {
        let wanted = |id| only.as_ref().is_none_or(|only| only.contains(&(class, id)));
        for number in 0..=OPTIONS {
            let queue = plan(&catalog, class, number, known, &wanted);
            if !queue.jobs.is_empty() {
                queues.push((class, number, Arc::new(Mutex::new(queue))));
            }
        }
    }
    let total: usize = queues
        .iter()
        .map(|(.., queue)| queue.lock().jobs.len())
        .sum();
    let mut workers = Vec::new();
    for (class, number, queue) in &queues {
        let (class, number, jobs) = (*class, *number, queue.lock().jobs.len());
        for worker in 0..(WORKERS * jobs).div_ceil(total).min(jobs) {
            let path = temp.path().join(format!("{class}-{number}-{worker}.db"));
            let db = character(&catalog, class, number, &path);
            let (catalog, queue) = (catalog.clone(), queue.clone());
            let template = classes[class as usize].0;
            let work = async move {
                let (address, server) = host_test_world(db, catalog.clone(), None, 1).await;
                let mut caster = Caster::enter(address, catalog).await;
                loop {
                    let Some(job) = queue.lock().next() else {
                        break;
                    };
                    let outcome = caster.attempt(template, job).await;
                    queue.lock().done(job, outcome);
                }
                drop(caster);
                server.await.unwrap();
            };
            workers.push(std::thread::spawn(|| {
                let mut runtime = tokio::runtime::Builder::new_current_thread();
                runtime.enable_all().build().unwrap().block_on(work);
            }));
        }
    }
    for worker in workers {
        worker.join().unwrap();
    }
    let mut table = "class\tskill\twith\tlearned\ttotal_atk\tdistance\tstopped\trefused\tstages\t\
                     hits\tdamage\n"
        .to_string();
    let mut silent = Vec::new();
    for (class, _, queue) in &queues {
        let (template, learned, _) = &classes[*class as usize];
        let power = |id: u32| {
            let skill = catalog.combat.player_skill(*template, id);
            skill.map_or(0.0, |skill| skill.total_atk)
        };
        let best = &queue.lock().best;
        let hurts = |id, with| {
            let mut tries = best.range((id, with, i32::MIN)..=(id, with, i32::MAX));
            tries.any(|(_, outcome)| outcome.damage() > 0)
        };
        for (&(id, with, _), outcome) in best {
            let hits = outcome.hits.iter().map(|(id, hits)| {
                let Hits {
                    count,
                    critical,
                    plain_damage,
                    critical_damage,
                } = hits;
                format!("{id}*{count}:{plain_damage}+{critical}:{critical_damage}")
            });
            let hits: Vec<_> = hits.collect();
            let stages: Vec<_> = outcome.stages.iter().map(u32::to_string).collect();
            table += &format!(
                "{class}\t{id}\t{with}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                u8::from(learned.contains(&id)),
                power(id),
                outcome.distance,
                u8::from(outcome.stopped),
                u8::from(outcome.refused),
                stages.join(","),
                hits.join(","),
                outcome.damage()
            );
            let known = |&(of, ids, _): &(i32, &[u32], &str)| of == *class && ids.contains(&id);
            if !hurts(id, with)
                && !silent.contains(&(class, id, with))
                && outcome.stages.iter().any(|&id| power(id) > 0.0)
                && !SILENT.iter().any(known)
            {
                silent.push((class, id, with));
            }
        }
    }
    match std::env::var_os("TERA_AUDIT_OUTPUT") {
        Some(path) => std::fs::write(path, table).unwrap(),
        None => println!("{table}"),
    }
    assert!(silent.is_empty(), "these attacks hurt nobody: {silent:?}");
}
