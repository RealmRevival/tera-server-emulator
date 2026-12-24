// SPDX-License-Identifier: AGPL-3.0-only
//! Named event gauges (`eventGage`): scripted counters a dungeon shows as a bar, that start
//! event groups when they reach a value and that NPC AI reads (`GetEventGage`).

use tera_datacenter::{EventGaugeChange, GaugeAction, gauge_key};

use super::*;

/// The maximum of a gauge whose start task names none.
const DEFAULT_MAX: i32 = 100;
/// `S_DUNGEON_EVENT_GAGE` types: the first bar, an update and its removal.
const GAUGE_SHOW: i32 = 1;
pub(super) const GAUGE_UPDATE: i32 = 3;
pub(super) const GAUGE_HIDE: i32 = 5;

#[derive(Clone, Copy, Debug)]
pub(super) struct Gauge {
    value: i32,
    max: i32,
    pub(super) shown: bool,
}

impl Default for Gauge {
    fn default() -> Self {
        Self {
            value: 0,
            max: DEFAULT_MAX,
            shown: false,
        }
    }
}

impl Gauge {
    /// Applies a task: plus stops at the maximum and minus at zero.
    fn apply(&mut self, change: &EventGaugeChange) {
        match change.action {
            GaugeAction::Start => {
                self.value = 0;
                self.max = change.max.unwrap_or(DEFAULT_MAX).max(1);
            }
            GaugeAction::Change => self.value = change.value,
            GaugeAction::Plus => self.value = self.value.saturating_add(change.value).min(self.max),
            GaugeAction::Minus => self.value = self.value.saturating_sub(change.value).max(0),
        }
    }

    pub(super) fn percent(self) -> i32 {
        (i64::from(self.value) * 100 / i64::from(self.max.max(1))) as i32
    }
}

impl NpcRegistry {
    /// Runs an `eventGage` task: updates the gauge, shows or hides its bar, starts the groups
    /// whose comparison it newly satisfies and tells the space's NPCs.
    pub(super) fn change_gauge(
        &mut self,
        online: &Online,
        space: WorldSpace,
        change: &EventGaugeChange,
    ) {
        let key = gauge_key(&change.name);
        let layer = self.events.layer(space);
        self.note_gauge(layer, &key, &change.name, &change.text);
        let gauge = self.events.gauges.entry((layer, key.clone())).or_default();
        let before = gauge.value;
        gauge.apply(change);
        let after = *gauge;
        let kind = match (change.ui, gauge.shown) {
            (true, false) => Some(GAUGE_SHOW),
            (true, true) => Some(GAUGE_UPDATE),
            (false, true) => Some(GAUGE_HIDE),
            (false, false) => None,
        };
        gauge.shown = change.ui;
        if let Some(kind) = kind
            && let Ok(frame) = (S_DUNGEON_EVENT_GAGE {
                Type: kind,
                Value: after.percent(),
                Name: change.name.clone(),
                Message: change.text.clone(),
            })
            .encode()
        {
            broadcast_space(online, space, &frame);
        }
        self.queue_matching(space, |trigger| {
            matches!(trigger, DungeonEventTrigger::EventGauge { name, compare, value }
                if gauge_key(name) == key
                    && compare.holds(after.value, *value)
                    && (after.value == before || !compare.holds(before, *value)))
        });
        self.sync_gauges(space);
    }

    /// Gives every NPC of the space the current gauges of its layer, for `GetEventGage`.
    pub(super) fn sync_gauges(&mut self, space: WorldSpace) {
        let mut values: HashMap<Layer, HashMap<String, i32>> = HashMap::new();
        for ((layer, name), gauge) in &self.events.gauges {
            if layer.space == space {
                let its = values.entry(*layer).or_default();
                its.insert(name.clone(), gauge.value);
            }
        }
        for npc in self.npcs.within_mut(space) {
            match values.get(&npc.layer()) {
                Some(values) => npc.combat_ai.gauges.clone_from(values),
                None => npc.combat_ai.gauges.clear(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(action: GaugeAction, value: i32) -> EventGaugeChange {
        EventGaugeChange {
            name: "Mode 1".into(),
            action,
            value,
            max: Some(50),
            ui: false,
            text: String::new(),
        }
    }

    #[test]
    fn plus_and_minus_stop_at_the_bounds() {
        let mut gauge = Gauge::default();
        gauge.apply(&change(GaugeAction::Start, 0));
        gauge.apply(&change(GaugeAction::Plus, 40));
        gauge.apply(&change(GaugeAction::Plus, 40));
        assert_eq!(gauge.value, 50);
        assert_eq!(gauge.percent(), 100);
        gauge.apply(&change(GaugeAction::Minus, 80));
        assert_eq!(gauge.value, 0);
        gauge.apply(&change(GaugeAction::Change, 25));
        assert_eq!(gauge.percent(), 50);
    }
}
