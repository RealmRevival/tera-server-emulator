// SPDX-License-Identifier: AGPL-3.0-only
//! The timers of dungeon events. Each has a name, counts whole seconds up or down, and starts the
//! groups waiting for a second it passes. One that counts down stops at zero, one that counts up
//! goes on until a step stops it. A start without a value goes on from where the timer stood.
//! Players see the timer that started last unless it is hidden, those who come later as well.

use tera_datacenter::{EventTimer, EventTimerAction};

use super::*;

/// What the client shows as the end of a timer that counts up.
const ENDLESS_SECONDS: i32 = 300_000;

/// One timer of a space.
#[derive(Clone, Copy, Debug)]
pub(super) struct Timer {
    pub(super) forward: bool,
    pub(super) running: bool,
    pub(super) seconds: u32,
    /// The second it was last set to.
    total: u32,
    hidden: bool,
    /// Up to when its seconds are counted.
    counted: Instant,
}

impl Timer {
    /// Counts what has passed until `now`; returns the second it stood at, if it moved.
    fn advance(&mut self, now: Instant) -> Option<u32> {
        let passed = now.saturating_duration_since(self.counted).as_secs();
        if !self.running || passed == 0 {
            return None;
        }
        let before = self.seconds;
        self.counted += Duration::from_secs(passed);
        let passed = u32::try_from(passed).unwrap_or(u32::MAX);
        if self.forward {
            self.seconds = before.saturating_add(passed);
        } else {
            self.seconds = before.saturating_sub(passed);
            self.running = self.seconds > 0;
        }
        (self.seconds != before).then_some(before)
    }

    /// What the players see of it.
    fn frame(&self) -> Option<Vec<u8>> {
        let shown = |total, direction| S_CONTENTS_TIMER {
            Shown: true,
            Total: total,
            Seconds: self.seconds as i32,
            Direction: direction,
        };
        let frame = match (self.running, self.forward) {
            (true, true) => shown(ENDLESS_SECONDS, 1),
            (true, false) => shown(self.total as i32, 2),
            (false, _) if self.seconds > 0 && !self.hidden => shown(self.total as i32, 3),
            _ => S_CONTENTS_TIMER::default(),
        };
        frame.encode().ok()
    }

    /// Whether it passed or reached `second` on its way from `before`.
    fn passed(&self, before: u32, second: u32) -> bool {
        if self.forward {
            before < second && second <= self.seconds
        } else {
            self.seconds <= second && second < before
        }
    }
}

impl NpcRegistry {
    /// The second a timer of `space` stands at, once it has started.
    pub(crate) fn timer_seconds(&self, space: WorldSpace, name: &str) -> Option<u32> {
        let timer = self.events.timers.get(&(space.into(), name.to_owned()))?;
        Some(timer.seconds)
    }

    pub(super) fn set_timer(
        &mut self,
        online: &Online,
        space: WorldSpace,
        step: &EventTimer,
        now: Instant,
    ) {
        let layer = self.events.layer(space);
        let key = (layer, step.name.clone());
        let timer = self.events.timers.entry(key).or_insert(Timer {
            forward: true,
            running: false,
            seconds: 0,
            total: 0,
            hidden: false,
            counted: now,
        });
        match step.action {
            EventTimerAction::Start => timer.running = true,
            EventTimerAction::Stop => timer.running = false,
            EventTimerAction::Change | EventTimerAction::Add => {}
        }
        if let Some(forward) = step.forward {
            timer.forward = forward;
        }
        let set = step.value.and_then(|value| match step.action {
            EventTimerAction::Add => Some(timer.seconds.saturating_add_signed(value)),
            // Below zero it keeps its second, as without a value.
            _ => u32::try_from(value).ok(),
        });
        if let Some(seconds) = set {
            (timer.seconds, timer.total) = (seconds, seconds);
        }
        timer.counted = now;
        if timer.running {
            timer.hidden = step.hidden;
        }
        let timer = *timer;
        // A step that stops a timer also takes the display away, whichever timer it shows.
        if (!timer.running || !timer.hidden)
            && let Some(frame) = timer.frame()
        {
            broadcast_space(online, space, &frame);
            let there = online.players.within(space);
            let told = there.map(|player| player.id).collect();
            let shown = &mut self.events.shown_timers;
            shown.insert(layer, (step.name.clone(), told));
        }
        if timer.running && !timer.forward && timer.seconds == 0 {
            self.timer_moved(space, &step.name, 1, timer);
        }
    }

    /// Shows the running timer to players who came after it had started.
    fn show_timers(&mut self, online: &Online) {
        for (layer, (name, told)) in &mut self.events.shown_timers {
            let space = &layer.space;
            let timer = self.events.timers.get(&(*layer, name.clone()));
            let Some(timer) = timer.filter(|timer| timer.running && !timer.hidden) else {
                continue;
            };
            let here = |id: &i32| {
                let player = online.players.get(id);
                player.is_some_and(|player| space.contains_player(player))
            };
            told.retain(here);
            for player in online.players.within(*space) {
                if told.insert(player.id)
                    && let Some(frame) = timer.frame()
                {
                    let _ = player.mailbox.try_send(frame);
                }
            }
        }
    }

    /// Queues the groups of the seconds a timer passed since it stood at `before`.
    fn timer_moved(&mut self, space: WorldSpace, name: &str, before: u32, timer: Timer) {
        self.queue_matching(space, |trigger| match trigger {
            DungeonEventTrigger::Timer(point) => {
                point.name == name && timer.passed(before, point.value)
            }
            _ => false,
        });
    }

    /// Runs the timers and queues the groups of every second they passed.
    pub(super) fn run_timers(&mut self, online: &Online, now: Instant) {
        let mut moved = Vec::new();
        for ((layer, name), timer) in &mut self.events.timers {
            if let Some(before) = timer.advance(now) {
                moved.push((*layer, name.clone(), before, *timer));
            }
        }
        for (layer, name, before, timer) in moved {
            self.events.enter(layer);
            self.timer_moved(layer.space, &name, before, timer);
        }
        self.events.leave();
        self.show_timers(online);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer(forward: bool, seconds: u32, counted: Instant) -> Timer {
        Timer {
            forward,
            running: true,
            seconds,
            total: seconds,
            hidden: false,
            counted,
        }
    }

    /// Lets some ticks pass; returns the second of the timer.
    async fn pass(
        registry: &mut NpcRegistry,
        players: &crate::online::Players,
        space: WorldSpace,
        ticks: usize,
    ) -> Option<u32> {
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..ticks {
            tokio::time::advance(Duration::from_millis(200)).await;
            registry.tick(players, &usage, None);
        }
        registry.timer_seconds(space, "dwTimer")
    }

    /// The scripts of these dungeons start their timer behind the door, but only for a player whose
    /// task counts the time.
    #[tokio::test(start_paused = true)]
    async fn the_task_of_an_ace_dungeon_starts_its_timer() {
        let mut catalog = tera_datacenter::RuntimeCatalog::default();
        catalog.load_embedded_world_content().unwrap();
        let catalog = Arc::new(catalog);
        let places = [
            (9031, [66_729.0, 125_720.0, 776.0]),
            (9032, [17_130.0, 175_921.0, -1_664.0]),
        ];
        for (zone, behind) in places {
            for timed in [false, true] {
                let space = WorldSpace::Copy(zone, crate::party::CopyId::private(1));
                let mut registry = NpcRegistry::default();
                registry.attach_catalog(catalog.clone());
                registry.ensure_space(space, &catalog);
                let (mailbox, _inbox) = tokio::sync::mpsc::channel(256);
                let (work, _work) = tokio::sync::mpsc::channel(256);
                let mut alice = super::super::tests::player(&registry, mailbox, work);
                let door = tera_assets::dungeon_place(zone).unwrap().start.unwrap().0;
                (alice.zone, alice.instance) = (zone, space.copy());
                [alice.x, alice.y, alice.z] = door;
                let id = alice.id;
                let players = crate::online::Players::default();
                players.lock().players.insert(id, alice);
                assert_eq!(pass(&mut registry, &players, space, 5).await, None);
                if timed {
                    registry.set_event_flag(space, "dwTimer", 1);
                }
                assert_eq!(
                    pass(&mut registry, &players, space, 5).await,
                    None,
                    "{zone} at the door"
                );
                if let Some(alice) = players.lock().players.get_mut(&id) {
                    [alice.x, alice.y, alice.z] = behind;
                }
                registry.player_moved(space, id, behind, true);
                let seconds = pass(&mut registry, &players, space, 15).await;
                assert_eq!(seconds.is_some(), timed, "{zone}");
                assert!(seconds.is_none_or(|seconds| (1..=3).contains(&seconds)));
            }
        }
    }

    /// Lilith's Trial times nothing but the fight with her. Its script brings her, starts the timer
    /// when she fights and stops it when she dies.
    #[tokio::test(start_paused = true)]
    async fn the_timer_of_liliths_trial_is_that_of_the_fight() {
        const TRIAL: i32 = 3016;
        const LILITH: QuestNpc = QuestNpc {
            hunting_zone_id: 3016,
            template_id: 76_903,
        };
        let files = tempfile::tempdir().unwrap();
        let row = "header\n3016\t76903\t303230\t68\t5000\t1\t0\tLilith\n";
        std::fs::write(files.path().join("npcs.tsv"), row).unwrap();
        // Three dungeons share the place where she stands, each with a Lilith of its own.
        let zones = r#"{"3016":[3016]}"#;
        std::fs::write(files.path().join("hunting_zones.json"), zones).unwrap();
        let mut catalog = tera_datacenter::RuntimeCatalog::from_cache(files.path()).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let catalog = Arc::new(catalog);
        let space = WorldSpace::Copy(TRIAL, crate::party::CopyId::private(1));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let (mailbox, _inbox) = tokio::sync::mpsc::channel(256);
        let (work, _work) = tokio::sync::mpsc::channel(256);
        let mut alice = super::super::tests::player(&registry, mailbox, work);
        let door = tera_assets::dungeon_place(TRIAL).unwrap().start.unwrap().0;
        (alice.zone, alice.instance) = (TRIAL, space.copy());
        [alice.x, alice.y, alice.z] = door;
        let players = crate::online::Players::default();
        players.lock().players.insert(alice.id, alice);
        assert_eq!(pass(&mut registry, &players, space, 20).await, None);
        let there = registry.npcs.within(space);
        let there = there.filter(|npc| npc.alive && npc.template.key == LILITH);
        let ids: Vec<u64> = there.map(|npc| npc.game_id).collect();
        let [lilith] = ids[..] else {
            panic!("the script brings one Lilith, not {}", ids.len());
        };
        registry.npcs.get_mut(&lilith).unwrap().state = NpcStatus::Combat;
        registry.check_npc_states();
        let fought = pass(&mut registry, &players, space, 10).await.unwrap();
        assert!((1..=2).contains(&fought), "{fought}");
        {
            let online = players.lock();
            registry.kill_npc(&online, lilith, None, Instant::now());
        }
        let ended = pass(&mut registry, &players, space, 5).await.unwrap();
        assert!(ended <= fought + 1);
        assert_eq!(pass(&mut registry, &players, space, 50).await, Some(ended));
    }

    #[test]
    fn a_timer_reaches_each_second_once_even_after_a_long_tick() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut down = timer(false, 10, start);
        assert_eq!(down.advance(at(900)), None);
        assert_eq!(down.advance(at(1_100)), Some(10));
        assert!(down.passed(10, 9) && !down.passed(10, 10) && !down.passed(10, 8));
        // Fractions of a second are not lost between ticks.
        assert_eq!(down.advance(at(2_000)), Some(9));
        let before = down.advance(at(60_000)).unwrap();
        assert!([7, 3, 0].iter().all(|&second| down.passed(before, second)));
        assert_eq!((down.seconds, down.running), (0, false));
        assert_eq!(down.advance(at(90_000)), None);

        let mut up = timer(true, 0, start);
        assert_eq!(up.advance(at(15_000)), Some(0));
        assert!(up.passed(0, 15) && !up.passed(0, 16) && !up.passed(0, 0));
        assert!(up.running);
    }
}
