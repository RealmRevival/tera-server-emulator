// SPDX-License-Identifier: AGPL-3.0-only
//! Skills that switch a stance or an aura on, each with the skill that switches it off again.
//!
//! The client shows one button for both. It asks for the second skill only while the last
//! `S_SWITCH_INFO` says that the first one is on, so every change of that is reported.

use super::*;

/// What a pair of skills switches.
#[derive(Clone, Copy)]
struct Switch {
    on: u32,
    off: u32,
    abnormality: u32,
}

impl Switch {
    fn notice(self, active: bool) -> io::Result<Vec<u8>> {
        S_SWITCH_INFO {
            On: crate::combat::encode_action_skill_id(self.on),
            Off: crate::combat::encode_action_skill_id(self.off),
            Active: active,
        }
        .encode()
    }
}

impl Visit {
    /// The switches among the character's buttons.
    fn switches(&self) -> impl Iterator<Item = Switch> + '_ {
        let known = |id| self.catalog.combat.player_skill(self.template_id(), id);
        let learned = self.learned_skills().iter().copied();
        let mut buttons: Vec<u32> = learned.chain(self.unlocked_skills()).collect();
        buttons.sort_unstable();
        buttons.dedup();
        buttons.into_iter().filter_map(known).filter_map(move |on| {
            let off = known(on.next_skill_id)?;
            Some(Switch {
                on: on.skill_id,
                off: off.skill_id,
                abnormality: on.switched_off_by(off)?,
            })
        })
    }

    /// Reports the switches that abnormality `id` belongs to, which has just begun, been renewed
    /// or ended.
    pub(super) fn switch_changed(&self, id: u32, active: bool) -> io::Result<Vec<Vec<u8>>> {
        self.switches()
            .filter(|switch| switch.abnormality == id)
            .map(|switch| switch.notice(active))
            .collect()
    }

    /// Reports every switch of the character. The client may have forgotten them after a loading
    /// screen, or still know those of an earlier session.
    pub(crate) fn switch_notices(&self) -> io::Result<Vec<Vec<u8>>> {
        self.switches()
            .map(|switch| switch.notice(self.has_abnormality(switch.abnormality)))
            .collect()
    }

    /// Reports the switch that `skill` turns off when nothing is on any more: no abnormality
    /// ends then that would report it.
    pub(crate) fn nothing_to_switch_off(&self, skill: u32) -> io::Result<Option<Vec<u8>>> {
        self.switches()
            .find(|switch| switch.off == skill && !self.has_abnormality(switch.abnormality))
            .map(|switch| switch.notice(false))
            .transpose()
    }
}
