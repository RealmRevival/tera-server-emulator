// SPDX-License-Identifier: AGPL-3.0-only
//! Who receives a drop of a party (`C_PARTY_LOOTING_METHOD`).
//!
//! A drop belongs to the members present when it falls and keeps the rule of that moment, so
//! a later change of the rule or the roster cannot redirect it. Any of them picks it up; the
//! rule then decides who receives it:
//! - "free for all": the member who picks it up;
//! - "round robin": the next member in turn, except for special items. Those go to the highest
//!   roll, thrown by the server or by the members in the dice window (`rolls.rs`).
//!
//! Money is divided among the members in range. Quest items and drops that act on pickup go to
//! whoever takes them. When the reservation of a drop ends, anyone may take it.

use std::io;
use tokio::time::Instant;

use tera_assets::{PolishingSource, constant};
use tera_datacenter::ItemCatalog;
use tera_protocol::packets::C_PARTY_LOOTING_METHOD;

use super::{Directory, rolls::notice};
use crate::{
    npcs::{GOLD_ITEM_ID, LootDrop, Striker, Tally},
    online::{Online, Player, WorkEvent},
};

/// `C_PARTY_LOOTING_METHOD.MethodLoot`: ordinary drops go to the members in turn.
const IN_TURN: i32 = 1;

/// The players a drop is reserved for, fixed when it falls.
#[derive(Clone)]
pub struct DropOwners {
    pub players: Vec<i32>,
    /// The party whose rule shares the drop; `None` lets every owner simply take it.
    pub party: Option<PartyLoot>,
}

impl DropOwners {
    pub fn alone(finder: i32) -> Self {
        Self {
            players: vec![finder],
            party: None,
        }
    }
}

/// A party, or a player without one, who struck an NPC.
#[derive(Debug, PartialEq)]
pub struct Claim {
    pub party: Option<u64>,
    pub members: Vec<i32>,
    /// Who of them took how much HP.
    pub dealt: Vec<(i32, i64)>,
}

/// A party and its looting rule when a drop fell.
#[derive(Clone)]
pub struct PartyLoot {
    group: u64,
    rule: C_PARTY_LOOTING_METHOD,
}

/// What a pickup leads to.
pub enum Pickup {
    /// The member who picked the drop up receives it.
    Take(LootDrop),
    /// Another member receives it, or the party rolls for it.
    Settled,
    /// The other members received all of it: it disappears.
    Gone(LootDrop),
    /// The drop stays on the ground; the message says why.
    Stays(LootDrop, Option<&'static str>),
}

/// How the rule treats an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Share {
    Picker,
    InTurn,
    /// The server rolls for the members.
    Random,
    /// The members roll or pass in the dice window.
    Window,
}

/// The rule a new party starts with. GF ships none; the values are curated.
fn default_rule() -> C_PARTY_LOOTING_METHOD {
    let value = |key| constant(key) as i32;
    C_PARTY_LOOTING_METHOD {
        MethodLoot: value("party_loot_method"),
        RareGrade: value("party_loot_rare_grade"),
        MethodRare: value("party_loot_rare_method"),
        RareEquipment: value("party_loot_gear_only") != 0,
        RareClass: value("party_loot_fitting_class") != 0,
        MethodBound: value("party_loot_bound_method"),
        NoCombat: value("party_loot_not_in_combat") != 0,
    }
}

/// Whether a rule holds only values the server knows.
pub(super) fn is_valid(rule: &C_PARTY_LOOTING_METHOD) -> bool {
    (0..=IN_TURN).contains(&rule.MethodLoot)
        && rule.RareGrade >= 0
        && rule.MethodRare >= 0
        && rule.MethodBound >= 0
}

/// How `rule` shares `item`. An item is special when it reaches the rare grade (0 is none) or,
/// with the gear option, when it is gear. Bind-on-pickup items have an option of their own,
/// which always opens the window.
fn share_of(rule: &C_PARTY_LOOTING_METHOD, items: &ItemCatalog, item: u32) -> Share {
    if rule.MethodLoot != IN_TURN {
        return Share::Picker;
    }
    let graded = rule.RareGrade > 0;
    let special = (graded && i32::from(items.rare_grade(item)) >= rule.RareGrade)
        || (rule.RareEquipment && items.is_gear(item));
    let bound = graded && rule.MethodBound > 0 && items.binds_on_pickup(item);
    if bound || (graded && special && rule.MethodRare > 0) {
        Share::Window
    } else if special {
        Share::Random
    } else {
        Share::InTurn
    }
}

/// The members who may roll for `item`: with the class option only those whose class can use
/// it, or everybody when none can.
pub(super) fn entitled<'a>(
    rule: &C_PARTY_LOOTING_METHOD,
    items: &ItemCatalog,
    item: u32,
    members: &[&'a Player],
) -> Vec<&'a Player> {
    let fitting: Vec<_> = members
        .iter()
        .copied()
        .filter(|member| !rule.RareClass || items.fits_class(item, member.class))
        .collect();
    if fitting.is_empty() {
        members.to_vec()
    } else {
        fitting
    }
}

/// A number from 1 to 100 that is not in `taken`.
pub(super) fn distinct_roll(taken: &[i32]) -> i32 {
    loop {
        let value = (getrandom::u32().unwrap_or(0) % 100) as i32 + 1;
        // More rolls than numbers cannot be told apart.
        if !taken.contains(&value) || taken.len() >= 100 {
            return value;
        }
    }
}

impl Directory {
    /// The looting rule of party `id`.
    pub(super) fn rule(&self, id: u64) -> C_PARTY_LOOTING_METHOD {
        self.looting.get(&id).cloned().unwrap_or_else(default_rule)
    }

    /// Who may own a kill, those first who struck first.
    ///
    /// A party keeps its place while it exists, and what a member took counts for it as long as
    /// that one belongs to it. The place of a party that has ended goes to its first striker with
    /// the party of now. Whom nobody struck belongs to `finder` and its party.
    pub fn claims(&self, tally: &Tally, finder: i32) -> Vec<Claim> {
        let mut claims: Vec<Claim> = Vec::new();
        let mut claim = |player: i32, party: Option<u64>, dealt: i64| {
            let members = match party {
                Some(id) => self.groups[&id].iter().map(|member| member.id).collect(),
                None => vec![player],
            };
            let known = claims
                .iter()
                .position(|claim| claim.party == party && claim.members == members);
            let place = known.unwrap_or_else(|| {
                claims.push(Claim {
                    party,
                    members,
                    dealt: Vec::new(),
                });
                claims.len() - 1
            });
            claims[place].dealt.push((player, dealt));
        };
        for strike in tally.strikes() {
            let party = match strike.by {
                Striker::Party(id) if self.groups.contains_key(&id) => Some(id),
                Striker::Alone => None,
                Striker::Party(_) | Striker::Unasked => self.group(strike.player),
            };
            claim(strike.player, party, strike.dealt);
        }
        if tally.strikes().is_empty() {
            claim(finder, self.group(finder), 0);
        }
        claims
    }

    /// Who may pick up what falls now for `finder`, with `present` the players of the space.
    pub fn drop_owners(&self, finder: i32, present: &[i32]) -> DropOwners {
        let Some(id) = self.group(finder) else {
            return DropOwners::alone(finder);
        };
        // The finder comes first: the drop carries their name.
        let mut players = vec![finder];
        players.extend(
            self.groups[&id]
                .iter()
                .map(|member| member.id)
                .filter(|member| *member != finder && present.contains(member)),
        );
        DropOwners {
            players,
            party: Some(PartyLoot {
                group: id,
                rule: self.rule(id),
            }),
        }
    }

    /// `looter` picks up `drop`, which is already out of the registry: decides who gets it.
    pub fn pick_up(
        &mut self,
        online: &Online,
        items: &ItemCatalog,
        looter: i32,
        mut drop: LootDrop,
    ) -> io::Result<Pickup> {
        let Some(PartyLoot { group, rule }) = drop.owners.party.clone() else {
            return Ok(Pickup::Take(drop));
        };
        if Instant::now() >= drop.reserved_until {
            return Ok(Pickup::Take(drop));
        }
        if self.group(looter) != Some(group) {
            // Members of a party that ended keep its drops; one who left it does not.
            return Ok(if self.heirs.get(&looter) == Some(&group) {
                Pickup::Take(drop)
            } else {
                Pickup::Stays(drop, Some("SMT_LOOT_ITEM_NO_PERMISSION"))
            });
        }
        // A mote works on whoever takes it, and in a fight too.
        if items.is_quest_item(drop.item_id) || items.pickup_effect(drop.item_id).is_some() {
            return Ok(Pickup::Take(drop));
        }
        let near: Vec<&Player> = self.groups[&group]
            .iter()
            .filter(|member| drop.owners.players.contains(&member.id))
            .filter_map(|member| online.players.get(&member.id))
            .filter(|member| drop.in_sharing_range(member))
            .collect();
        if rule.NoCombat && near.iter().any(|member| member.in_combat) {
            return Ok(Pickup::Stays(drop, Some("SMT_CANT_LOOT_ITEM_IN_BATTLE")));
        }
        if drop.item_id == GOLD_ITEM_ID {
            share_gold(&near, looter, &mut drop);
            return Ok(if drop.amount > 0 {
                Pickup::Take(drop)
            } else {
                Pickup::Gone(drop)
            });
        }
        if let Some(gives) = tera_assets::skill_polishing_item(drop.item_id)
            .filter(|gives| gives.source == PolishingSource::Party)
        {
            // Everybody in range gets all of it, not a part.
            for member in near.iter().filter(|member| member.id != looter) {
                let gained = WorkEvent::PolishingExp(gives.of(drop.amount));
                let _ = member.work_mailbox.try_send(gained);
            }
            return Ok(Pickup::Take(drop));
        }
        let receiver = match share_of(&rule, items, drop.item_id) {
            Share::Picker => looter,
            Share::InTurn => self.next_in_turn(group, &near).unwrap_or(looter),
            Share::Random => {
                let rolling = entitled(&rule, items, drop.item_id, &near);
                let winner = self.roll_for(online, &drop, &rolling)?.unwrap_or(looter);
                drop.hold_for(vec![winner]);
                winner
            }
            Share::Window => {
                let rolling: Vec<i32> = entitled(&rule, items, drop.item_id, &near)
                    .iter()
                    .map(|member| member.id)
                    .collect();
                let near = near.iter().map(|member| member.id).collect();
                self.start_roll(online, group, drop, (near, rolling))?;
                return Ok(Pickup::Settled);
            }
        };
        if receiver == looter {
            return Ok(Pickup::Take(drop));
        }
        Ok(match award(online, receiver, drop) {
            None => Pickup::Settled,
            Some(drop) => Pickup::Stays(drop, None),
        })
    }

    /// The next member of `group` in turn who is among `near`. Members out of range lose
    /// their turn.
    fn next_in_turn(&mut self, group: u64, near: &[&Player]) -> Option<i32> {
        let members = &self.groups[&group];
        let turns = self.turns.entry(group).or_default();
        turns.retain(|id| members.iter().any(|member| member.id == *id));
        for member in members {
            if !turns.contains(&member.id) {
                turns.push_back(member.id);
            }
        }
        for _ in 0..turns.len() {
            let next = turns.pop_front()?;
            turns.push_back(next);
            if near.iter().any(|member| member.id == next) {
                return Some(next);
            }
        }
        None
    }

    /// The server rolls for each of `rolling`; the drop's owners see every number. Returns the
    /// highest roller.
    fn roll_for(
        &self,
        online: &Online,
        drop: &LootDrop,
        rolling: &[&Player],
    ) -> io::Result<Option<i32>> {
        let mut values = Vec::with_capacity(rolling.len());
        for _ in rolling {
            values.push(distinct_roll(&values));
        }
        let item = format!("@item:{}", drop.item_id);
        for (member, value) in rolling.iter().zip(&values) {
            for owner in &drop.owners.players {
                if let Some(owner) = online.players.get(owner) {
                    notice(
                        owner,
                        "SMT_ITEM_ROULETTE_VALUE",
                        &[
                            ("ItemName", &item),
                            ("UserName", &member.name),
                            ("Amount", &value.to_string()),
                        ],
                    )?;
                }
            }
        }
        Ok(rolling
            .iter()
            .zip(&values)
            .max_by_key(|(_, value)| **value)
            .map(|(member, _)| member.id))
    }
}

/// Hands `drop` to the session of `receiver`; returns it when they cannot be reached.
pub(super) fn award(online: &Online, receiver: i32, drop: LootDrop) -> Option<LootDrop> {
    let Some(player) = online.players.get(&receiver) else {
        return Some(drop);
    };
    match player
        .work_mailbox
        .try_send(WorkEvent::Loot(Box::new(drop)))
    {
        Ok(()) => None,
        Err(error) => match error.into_inner() {
            WorkEvent::Loot(drop) => Some(*drop),
            _ => None,
        },
    }
}

/// Divides a pile of gold among `near`: the others receive their share in their sessions and
/// `drop` keeps the share of `looter`. Coins that do not divide go to one member each, starting
/// at a random one.
fn share_gold(near: &[&Player], looter: i32, drop: &mut LootDrop) {
    let count = near.len().max(1);
    let (share, rest) = (drop.amount / count as i32, drop.amount as usize % count);
    let first = getrandom::u32().unwrap_or(0) as usize % count;
    for (index, member) in near.iter().enumerate() {
        let part = share + i32::from((index + count - first) % count < rest);
        if member.id != looter
            && part > 0
            && member
                .work_mailbox
                .try_send(WorkEvent::GoldShare(part as u32))
                .is_ok()
        {
            drop.amount -= part;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> ItemCatalog {
        serde_json::from_str(
            r#"{"equipment":{"3":10,"4":10},"categories":{},"cooldowns":{},
                "rare_grades":{"2":2,"4":2,"5":1},"bind_on_pickup":[5],
                "class_masks":{"4":6}}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_new_party_shares_in_turn_and_rolls_for_uncommon_items() {
        let rule = default_rule();
        assert!(is_valid(&rule));
        let items = items();
        // Common, uncommon, common gear, bind on pickup.
        assert_eq!(share_of(&rule, &items, 1), Share::InTurn);
        assert_eq!(share_of(&rule, &items, 2), Share::Random);
        assert_eq!(share_of(&rule, &items, 3), Share::InTurn);
        assert_eq!(share_of(&rule, &items, 5), Share::Window);
    }

    #[test]
    fn rule_options_choose_the_share() {
        let items = items();
        let mut rule = C_PARTY_LOOTING_METHOD {
            MethodLoot: 1,
            RareGrade: 2,
            MethodRare: 1,
            ..Default::default()
        };
        assert_eq!(share_of(&rule, &items, 2), Share::Window);
        // Bind-on-pickup items below the grade wait for their own option.
        assert_eq!(share_of(&rule, &items, 5), Share::InTurn);
        rule.MethodBound = 1;
        assert_eq!(share_of(&rule, &items, 5), Share::Window);
        rule.RareEquipment = true;
        assert_eq!(share_of(&rule, &items, 3), Share::Window);
        // Without a grade only gear stays special, and the server rolls for it.
        rule.RareGrade = 0;
        assert_eq!(share_of(&rule, &items, 2), Share::InTurn);
        assert_eq!(share_of(&rule, &items, 5), Share::InTurn);
        assert_eq!(share_of(&rule, &items, 3), Share::Random);
        rule.MethodLoot = 0;
        assert_eq!(share_of(&rule, &items, 3), Share::Picker);
        rule.MethodLoot = 2;
        assert!(!is_valid(&rule));
    }

    #[test]
    fn party_experience_reaches_everybody_in_range() {
        let mut online = Online::default();
        let mut parties = Directory::default();
        let mut inboxes = Vec::new();
        for (id, x) in [(1, 0.0), (2, 2_999.0), (3, 3_001.0)] {
            let (mut player, _, work) = crate::party::testing::player(id);
            player.x = x;
            inboxes.push(work);
            online.players.insert(id, player);
        }
        let [alice, boris, clara] = [1, 2, 3].map(|id| online.players[&id].clone());
        parties.gm_make_party(alice, vec![boris, clara]).unwrap();
        let drop = LootDrop {
            game_id: 9,
            space: crate::npcs::WorldSpace::Shared(5),
            item_id: 209_721,
            amount: 3,
            xyz: [0.0; 3],
            owners: parties.drop_owners(1, &[1, 2, 3]),
            owner_name: String::new(),
            owner_game_id: 1,
            source: 0,
            reserved_until: Instant::now() + std::time::Duration::from_secs(60),
            expires_at: Instant::now(),
            binds: false,
        };
        let taken = parties.pick_up(&online, &items(), 1, drop).unwrap();
        assert!(matches!(taken, Pickup::Take(_)), "the finder gets it too");
        let gives = tera_assets::skill_polishing_item(209_721).unwrap();
        let got = inboxes.iter_mut().map(|inbox| match inbox.try_recv() {
            Ok(WorkEvent::PolishingExp(exp)) => exp,
            _ => 0,
        });
        assert_eq!(got.collect::<Vec<_>>(), [0, 3 * gives.exp, 0]);
    }

    #[test]
    fn whoever_takes_a_mote_has_it_in_a_fight_too() {
        let dir = tempfile::tempdir().unwrap();
        let mote = r#"[{"TemplateId":8008,"Name":"Mote","Category":"combat","LinkSkillId":61180100,
            "CombatItemType":"IMMEDIATE","VehicleId":0,"Abnormalities":[701500]}]"#;
        std::fs::write(dir.path().join("item_use.json"), mote).unwrap();
        let catalog = tera_datacenter::RuntimeCatalog::from_cache(dir.path()).unwrap();
        let items = &catalog.items;
        let mut online = Online::default();
        let mut parties = Directory::default();
        for id in 1..=3 {
            let (mut player, ..) = crate::party::testing::player(id);
            player.in_combat = true;
            online.players.insert(id, player);
        }
        let [alice, boris, clara] = [1, 2, 3].map(|id| online.players[&id].clone());
        parties.gm_make_party(alice, vec![boris, clara]).unwrap();
        let mut owners = parties.drop_owners(1, &[1, 2, 3]);
        owners.party.as_mut().unwrap().rule.NoCombat = true;
        let drop = |item_id| LootDrop {
            game_id: 9,
            space: crate::npcs::WorldSpace::Shared(5),
            item_id,
            amount: 1,
            xyz: [0.0; 3],
            owners: owners.clone(),
            owner_name: String::new(),
            owner_game_id: 1,
            source: 0,
            reserved_until: Instant::now() + std::time::Duration::from_secs(45),
            expires_at: Instant::now(),
            binds: false,
        };
        let mut taken = |item| parties.pick_up(&online, items, 2, drop(item)).unwrap();
        assert!(matches!(taken(8_008), Pickup::Take(_)));
        assert!(
            matches!(taken(5_000), Pickup::Stays(..)),
            "other loot waits"
        );
    }

    #[test]
    fn rolls_never_repeat() {
        let mut rolls = Vec::new();
        for _ in 0..100 {
            rolls.push(distinct_roll(&rolls));
        }
        rolls.sort_unstable();
        assert_eq!(rolls, (1..=100).collect::<Vec<_>>());
    }
}
