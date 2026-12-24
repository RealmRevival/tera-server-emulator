// SPDX-License-Identifier: AGPL-3.0-only
//! The plants, ores and essences that everybody can gather. All players see the same ones, and
//! one of them gathers a node at a time.
//!
//! Every copy of a dungeon has nodes of its own from the start. So that nobody gathers the same one
//! again and again by letting a dungeon begin anew, a character finds a place there empty until
//! the time is over in which a node grows again, whatever copy it comes into (an emulator choice).

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::atomic::{AtomicU64, Ordering},
};

use tera_assets::{NodePlace, NodeSet, node_sets};
use tokio::time::{Duration, Instant};

use crate::{damage::Roll, npcs::WorldSpace, party::CopyId};

static NEXT_ID: AtomicU64 = AtomicU64::new(0x0000_D100_0000_0000);

/// Edge of the squares that nodes are looked up by.
const SQUARE: f32 = 1_000.0;

fn square(xyz: [f32; 3]) -> (i32, i32) {
    let index = |value: f32| (value / SQUARE).floor() as i32;
    (index(xyz[0]), index(xyz[1]))
}

/// A node that stands somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Node {
    pub id: u64,
    pub collection: i32,
    pub place: NodePlace,
    set: usize,
    index: usize,
    /// Who gathers it, and when that ends at the latest, whatever becomes of the player.
    picker: Option<(i32, Instant)>,
}

struct Set {
    rule: &'static NodeSet,
    /// Places without a node.
    free: Vec<usize>,
}

/// The nodes of one continent.
struct Field {
    sets: Vec<Set>,
    nodes: HashMap<u64, Node>,
    squares: HashMap<(i32, i32), Vec<u64>>,
    /// When a set gets a node back.
    due: BinaryHeap<Reverse<(Instant, usize)>>,
}

impl Field {
    fn new(rules: &'static [NodeSet], rng: &mut impl Roll) -> Self {
        let mut field = Self {
            sets: Vec::with_capacity(rules.len()),
            nodes: HashMap::new(),
            squares: HashMap::new(),
            due: BinaryHeap::new(),
        };
        for (set, rule) in rules.iter().enumerate() {
            let free = (0..rule.places.len()).collect();
            field.sets.push(Set { rule, free });
            for _ in 0..rule.alive {
                field.grow(set, rng);
            }
        }
        field
    }

    /// Puts a node on a free place of `set`.
    fn grow(&mut self, set: usize, rng: &mut impl Roll) {
        let Set { rule, free } = &mut self.sets[set];
        if free.is_empty() {
            return;
        }
        let index = free.swap_remove(rng.between(0, free.len() as i32 - 1) as usize);
        let place = rule.places[index];
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let node = Node {
            id,
            collection: rule.collection,
            place,
            set,
            index,
            picker: None,
        };
        self.nodes.insert(id, node);
        self.squares.entry(square(place.xyz)).or_default().push(id);
    }

    fn grow_due(&mut self, now: Instant, rng: &mut impl Roll) {
        while let Some(&Reverse((at, set))) = self.due.peek()
            && at <= now
        {
            self.due.pop();
            self.grow(set, rng);
        }
    }
}

#[derive(Default)]
pub(crate) struct Nodes {
    fields: HashMap<WorldSpace, Field>,
    /// Until when a character finds a place in copies of a continent empty: the character, the
    /// continent, and the set with the place.
    emptied: HashMap<(i32, i32, usize, usize), Instant>,
}

impl Nodes {
    /// The nodes that `player` finds within `radius` across the ground. Those of a space appear
    /// when somebody first looks.
    pub(crate) fn near(
        &mut self,
        (space, player): (WorldSpace, i32),
        xyz: [f32; 3],
        radius: f32,
        now: Instant,
        rng: &mut impl Roll,
    ) -> Vec<Node> {
        let continent = space.zone_id();
        let rules = node_sets(continent);
        if rules.is_empty() {
            return Vec::new();
        }
        let field = self
            .fields
            .entry(space)
            .or_insert_with(|| Field::new(rules, rng));
        field.grow_due(now, rng);
        let corner = |sign: f32| square([xyz[0] + sign * radius, xyz[1] + sign * radius, 0.0]);
        let ((left, low), (right, high)) = (corner(-1.0), corner(1.0));
        let squares = (left..=right).flat_map(|x| (low..=high).map(move |y| (x, y)));
        squares
            .filter_map(|at| field.squares.get(&at))
            .flatten()
            .map(|id| field.nodes[id])
            .filter(|node| {
                let [x, y, _] = node.place.xyz;
                (x - xyz[0]).hypot(y - xyz[1]) <= radius
            })
            .filter(|node| {
                let place = (player, continent, node.set, node.index);
                let until = self.emptied.get(&place).filter(|_| space.copy().is_some());
                until.is_none_or(|until| *until <= now)
            })
            .collect()
    }

    /// Whether the node still stands.
    pub(crate) fn stands(&self, space: WorldSpace, id: u64) -> bool {
        let field = self.fields.get(&space);
        field.is_some_and(|field| field.nodes.contains_key(&id))
    }

    /// Lets `player` gather a node until `end` at the latest. `None` when it is gone, `false`
    /// when somebody else gathers it.
    pub(crate) fn begin(
        &mut self,
        space: WorldSpace,
        id: u64,
        player: i32,
        now: Instant,
        end: Instant,
    ) -> Option<bool> {
        let node = self.fields.get_mut(&space)?.nodes.get_mut(&id)?;
        let taken = node
            .picker
            .is_some_and(|(picker, until)| picker != player && until > now);
        if !taken {
            node.picker = Some((player, end));
        }
        Some(!taken)
    }

    pub(crate) fn release(&mut self, space: WorldSpace, id: u64, player: i32) {
        let field = self.fields.get_mut(&space);
        if let Some(node) = field.and_then(|field| field.nodes.get_mut(&id))
            && node.picker.is_some_and(|(picker, _)| picker == player)
        {
            node.picker = None;
        }
    }

    /// Takes the node `player` has gathered away and returns its gift. Another one of its set
    /// grows later.
    pub(crate) fn collect(
        &mut self,
        space: WorldSpace,
        id: u64,
        player: i32,
        now: Instant,
        rng: &mut impl Roll,
    ) -> Option<u32> {
        let field = self.fields.get_mut(&space)?;
        let node = *field.nodes.get(&id)?;
        node.picker.filter(|&(picker, _)| picker == player)?;
        field.nodes.remove(&id);
        if let Some(square) = field.squares.get_mut(&square(node.place.xyz)) {
            square.retain(|&other| other != id);
        }
        let set = &mut field.sets[node.set];
        set.free.push(node.index);
        let (base, spread) = (set.rule.respawn_s as i32, set.rule.spread_s as i32);
        let seconds = rng.between(base - spread, base + spread).max(1);
        let at = now + Duration::from_secs(seconds as u64);
        field.due.push(Reverse((at, node.set)));
        let gift = set.rule.gift;
        if space.copy().is_some() {
            self.emptied.retain(|_, until| *until > now);
            let place = (player, space.zone_id(), node.set, node.index);
            self.emptied.insert(place, at);
        }
        Some(gift)
    }

    /// The copies `over` have ended.
    pub(crate) fn forget(&mut self, over: &[CopyId]) {
        let ended = |space: &WorldSpace| space.copy().is_some_and(|copy| over.contains(&copy));
        self.fields.retain(|space, _| !ended(space));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::damage::SplitMix;

    const ANCIENTS: WorldSpace = WorldSpace::Shared(7001);

    fn all(nodes: &mut Nodes, now: Instant) -> Vec<Node> {
        nodes.near((ANCIENTS, 1), [0.0; 3], 1.0e6, now, &mut SplitMix(3))
    }

    #[test]
    fn every_set_has_its_nodes_on_its_places() {
        let (mut nodes, now) = (Nodes::default(), Instant::now());
        let standing = all(&mut nodes, now);
        let rules = node_sets(7001);
        let alive: usize = rules.iter().map(|set| set.alive).sum();
        assert_eq!(standing.len(), alive);
        for node in &standing {
            let set = &rules[node.set];
            assert_eq!(set.collection, node.collection);
            assert_eq!(set.places[node.index], node.place);
        }
        // Around a place there are only those within reach.
        let at = standing[0].place.xyz;
        let near = nodes.near((ANCIENTS, 1), at, 3_000.0, now, &mut SplitMix(3));
        let within =
            |node: &&Node| (node.place.xyz[0] - at[0]).hypot(node.place.xyz[1] - at[1]) <= 3_000.0;
        assert!(near.contains(&standing[0]) && near.len() < standing.len());
        assert_eq!(near.len(), standing.iter().filter(within).count());
        assert!(
            nodes
                .near((WorldSpace::Shared(1), 1), at, 1.0e6, now, &mut SplitMix(3))
                .is_empty()
        );
    }

    #[test]
    fn one_player_gathers_a_node_and_another_one_grows() {
        let (mut nodes, now, mut rng) = (Nodes::default(), Instant::now(), SplitMix(5));
        let before = all(&mut nodes, now);
        let (node, end) = (before[0], now + Duration::from_secs(15));
        let mut begin = |player, at| nodes.begin(ANCIENTS, node.id, player, at, end);
        assert_eq!(begin(1, now), Some(true));
        assert_eq!(begin(2, now), Some(false));
        // Whoever vanishes in the middle does not keep it.
        assert_eq!(begin(2, end), Some(true));
        assert_eq!(nodes.collect(ANCIENTS, node.id, 1, now, &mut rng), None);
        nodes.release(ANCIENTS, node.id, 1);
        let gift = nodes.collect(ANCIENTS, node.id, 2, now, &mut rng);
        assert_eq!(gift, Some(node_sets(7001)[node.set].gift));
        assert_eq!(nodes.collect(ANCIENTS, node.id, 2, now, &mut rng), None);
        assert_eq!(nodes.begin(ANCIENTS, node.id, 2, now, end), None);
        assert!(!nodes.stands(ANCIENTS, node.id));

        let rule = &node_sets(7001)[node.set];
        let after = |seconds: u32| now + Duration::from_secs(u64::from(seconds));
        let soon = all(&mut nodes, after(rule.respawn_s - rule.spread_s - 1));
        assert_eq!(soon.len(), before.len() - 1);
        let later = all(&mut nodes, after(rule.respawn_s + rule.spread_s + 1));
        assert_eq!(later.len(), before.len());
        assert!(later.iter().all(|other| other.id != node.id));
    }

    /// Two nodes stand in the dungeon, each on its only place.
    #[test]
    fn every_copy_has_its_nodes_and_nobody_gathers_one_twice_by_a_new_copy() {
        const DUNGEON: i32 = 9920;
        let (mut nodes, now, mut rng) = (Nodes::default(), Instant::now(), SplitMix(3));
        let [first, second] = [1, 2].map(|copy| WorldSpace::Copy(DUNGEON, CopyId::matched(copy)));
        let finds = |nodes: &mut Nodes, space, player, now| {
            nodes.near((space, player), [0.0; 3], 1.0e6, now, &mut SplitMix(3))
        };
        let node = finds(&mut nodes, first, 1, now)[0];
        let end = now + Duration::from_secs(15);
        assert_eq!(nodes.begin(first, node.id, 1, now, end), Some(true));
        assert!(nodes.collect(first, node.id, 1, now, &mut rng).is_some());
        assert_eq!(finds(&mut nodes, first, 2, now).len(), 1);
        // It still stands in the other copy, but not for whoever has had it.
        let left = finds(&mut nodes, second, 1, now);
        assert!(left.len() == 1 && left[0].place != node.place);
        assert_eq!(finds(&mut nodes, second, 2, now).len(), 2);
        let after = |seconds: u32| now + Duration::from_secs(u64::from(seconds));
        let time = node_sets(DUNGEON)[node.set].respawn_s;
        assert_eq!(finds(&mut nodes, second, 1, after(time - 1)).len(), 1);
        assert_eq!(finds(&mut nodes, second, 1, after(time + 1)).len(), 2);

        nodes.forget(&[CopyId::matched(1)]);
        let known: Vec<&WorldSpace> = nodes.fields.keys().collect();
        assert_eq!(known, [&second]);
    }
}
