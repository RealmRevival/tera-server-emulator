// SPDX-License-Identifier: AGPL-3.0-only
//! The HP display of NPCs on the player's screen. The selected target gets `S_TARGET_INFO`,
//! again whenever its HP or level changes. `S_SHOW_HP` puts a bar over an NPC until
//! `S_HIDE_HP`, so only NPCs fighting the player carry one.

use super::*;

/// How often the displays are compared with the NPCs.
const PERIOD: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct TargetBars {
    /// The selected NPC with the HP and level the client last received.
    target: Option<(u64, i64, i32)>,
    /// NPCs with an HP bar over them.
    shown: HashSet<u64>,
    due: Option<tokio::time::Instant>,
}

impl TargetBars {
    pub(super) fn deadline(&self) -> Option<tokio::time::Instant> {
        self.due
    }

    /// Remembers that `npc` got an `S_SHOW_HP`.
    pub(super) fn show(&mut self, npc: u64) {
        self.shown.insert(npc);
        self.watch();
    }

    fn watch(&mut self) {
        self.due
            .get_or_insert_with(|| tokio::time::Instant::now() + PERIOD);
    }
}

/// `C_SET_TARGET_INFO`: the client selected `target`.
pub(super) fn select(npcs: &WorldNpcs, visit: &mut Visit, target: u64) -> io::Result<Vec<Vec<u8>>> {
    let info = npcs.lock().npc_target_info(visit.world_space(), target);
    let bars = &mut visit.combat.target_bars;
    let Some(info) = info else {
        bars.target = None;
        return Ok(Vec::new());
    };
    bars.target = Some((target, info.hp, info.level));
    bars.watch();
    Ok(vec![frame(target, info)?])
}

/// Updates the selected target and removes the bars of NPCs that died or lost interest.
pub(super) fn tick(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.target_bars.due.is_none_or(|due| due > now) {
        return Ok(Vec::new());
    }
    let (space, player) = (visit.world_space(), visit.character().Id);
    let bars = &mut visit.combat.target_bars;
    let mut frames = Vec::new();
    let npcs = npcs.lock();
    if let Some((target, hp, level)) = bars.target {
        match npcs.npc_target_info(space, target) {
            Some(info) if (info.hp, info.level) != (hp, level) => {
                bars.target = Some((target, info.hp, info.level));
                frames.push(frame(target, info)?);
            }
            Some(_) => {}
            None => bars.target = None,
        }
    }
    let over: Vec<u64> = bars
        .shown
        .iter()
        .copied()
        .filter(|&npc| !npcs.is_fighting(space, npc, player))
        .collect();
    for npc in over {
        bars.shown.remove(&npc);
        frames.push(S_HIDE_HP { GameId: npc }.encode()?);
    }
    bars.due = (bars.target.is_some() || !bars.shown.is_empty()).then(|| now + PERIOD);
    Ok(frames)
}

fn frame(target: u64, info: crate::npcs::NpcTargetInfo) -> io::Result<Vec<u8>> {
    let hp_ratio = if info.max_hp > 0 {
        (info.hp as f64 / info.max_hp as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    S_TARGET_INFO {
        Abnormalities: info
            .abnormalities
            .into_iter()
            .map(|(id, duration, stacks)| TargetAbnormalityEntry {
                Id: id,
                Duration: duration,
                Stacks: stacks as _,
            })
            .collect(),
        GameId: target,
        HpRatio: hp_ratio,
        Level: info.level,
        ..Default::default()
    }
    .encode()
}
