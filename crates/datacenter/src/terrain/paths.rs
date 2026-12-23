// SPDX-License-Identifier: AGPL-3.0-only
//! Path graphs precomputed from the extracted geometry, and the search over them.
//!
//! Nodes stand on the centres of 16-unit cells: one per 128-unit block where the ground is
//! open, more near obstacles. Each node links to at most one neighbour per 45° octant (slot `j`
//! covers directions `45·j` to `45·j + 45` degrees); a link exists only where the walk rule
//! holds from cell to cell (climb at most 15, drop at most 50, 50 of headroom) and costs its
//! integer 3D length.
//!
//! A cell's floor layers are the surfaces facing up in its column with open space above them.
//! In each block the centre cell's layers become nodes first; a node covers the cells that walk
//! straight to it and back. The cells still uncovered then get nodes of their own, the most
//! central first, until every cell with standing room is covered. A cell that shares its ground
//! with no other (a steep face) gets none. A node links, per octant, to the nearest
//! node of the blocks around that it walks straight to.
//!
//! The search first tries the straight walk; otherwise it takes up to eight nodes within 256
//! units the start walks to and the goal is walked to from, and runs A* over the links.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    fs, io,
    path::Path,
    sync::Mutex,
};

use super::{
    Control,
    ground::{CLIMB, DROP, Ground, HEADROOM},
};

/// Topography cell side.
pub const CELL: f32 = 16.0;
/// Cells per block side (128 units).
const BLOCK: i32 = 8;
/// Blocks per chunk side handed to one worker; each chunk also reads a ring of one block.
const CHUNK: i32 = 16;
/// Most floor layers kept per cell.
const MAX_LAYERS: usize = 8;
/// A node covers at least this many cells.
const MIN_COVER: usize = 2;
/// A cell and one of its floor layers.
type Spot = ((i32, i32), usize);
/// No link.
pub const NONE: u32 = u32::MAX;
/// The search's nearby-node radius and how many nodes it keeps at each end and how many it tries before giving up on finding them.
const NEARBY: f32 = 256.0;
const NEARBY_NODES: usize = 8;
const NEARBY_TRIES: usize = 32;
/// Node expansions after which a search fails (emulator choice).
const SEARCH_NODES: usize = 30_000;
pub(super) const MAGIC: &[u8; 4] = b"PTH1";
/// Neighbour offsets, indexed like the link slots (octants counter-clockwise from +x).
const DIRS: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

/// One node: where it stands and its links (indices, [`NONE`] for an empty slot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathNode {
    pub xyz: [f32; 3],
    pub links: [u32; 8],
}

/// A continent's path graph: its nodes, grouped by 128-unit block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathGraph {
    nodes: Vec<PathNode>,
    /// Block → (first node, node count).
    blocks: HashMap<(i32, i32), (u32, u32)>,
}

#[derive(Clone, Copy, Debug)]
struct Layer {
    z: f32,
    /// Where the open space above it ends (the floor's own height inside a solid).
    top: f32,
}

impl Layer {
    fn standing(&self) -> bool {
        self.top - self.z > HEADROOM
    }
}

/// A draft node: its block and its index in that block.
type DraftId = ((i32, i32), u32);
/// Where a draft node stands: its cell, layer and position.
type DraftSpot = ((i32, i32), usize, [f32; 3]);

/// A node of one block while building: its cell, layer and links to other drafts.
#[derive(Clone, Debug)]
struct Draft {
    cell: (i32, i32),
    layer: usize,
    z: f32,
    links: [Option<DraftId>; 8],
}

fn center(cell: (i32, i32)) -> [f32; 2] {
    [
        cell.0 as f32 * CELL + CELL / 2.0,
        cell.1 as f32 * CELL + CELL / 2.0,
    ]
}

fn octant(dx: f32, dy: f32) -> usize {
    let degrees = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    ((degrees / 45.0) as usize).min(7)
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The cells of one chunk and its ring: floor layers and memoized cell steps.
struct Window<'g> {
    ground: Ground<'g>,
    /// Lowest cell and side, in cells.
    origin: (i32, i32),
    side: i32,
    layers: Vec<Vec<Layer>>,
    /// Per cell and layer, per direction: 0 unknown, 1 blocked, 2 + k onto layer k.
    steps: Vec<Vec<[u8; 8]>>,
}

impl<'g> Window<'g> {
    fn new(ground: Ground<'g>, origin: (i32, i32), side: i32) -> Self {
        let mut layers = Vec::with_capacity((side * side) as usize);
        for y in 0..side {
            for x in 0..side {
                let [cx, cy] = center((origin.0 + x, origin.1 + y));
                let column: Vec<Layer> = ground
                    .layers(cx, cy)
                    .into_iter()
                    .take(MAX_LAYERS)
                    .map(|(z, top)| Layer { z, top })
                    .collect();
                layers.push(column);
            }
        }
        let steps = layers
            .iter()
            .map(|column| vec![[0; 8]; column.len()])
            .collect();
        Self {
            ground,
            origin,
            side,
            layers,
            steps,
        }
    }

    fn index(&self, (x, y): (i32, i32)) -> Option<usize> {
        let (lx, ly) = (x - self.origin.0, y - self.origin.1);
        ((0..self.side).contains(&lx) && (0..self.side).contains(&ly))
            .then(|| (ly * self.side + lx) as usize)
    }

    fn layer(&self, cell: (i32, i32), layer: usize) -> Option<Layer> {
        self.layers.get(self.index(cell)?)?.get(layer).copied()
    }

    /// One cell step: the next cell's highest layer at most
    /// 15 above, no more than 50 below, with its headroom 50 above the current height, and no
    /// mesh crossing the way.
    fn step(&mut self, cell: (i32, i32), layer: usize, dir: usize) -> Option<usize> {
        let from = self.index(cell)?;
        match self.steps[from][layer][dir] {
            1 => return None,
            0 => {}
            known => return Some(usize::from(known - 2)),
        }
        let (dx, dy) = DIRS[dir];
        let next = (cell.0 + dx, cell.1 + dy);
        let z = self.layers[from][layer].z;
        let result = self.index(next).and_then(|to| {
            let (k, target) = self.layers[to]
                .iter()
                .enumerate()
                .find(|(_, candidate)| candidate.z <= z + CLIMB)?;
            let fits = target.top > z + HEADROOM && z <= target.z + DROP;
            let [ax, ay] = center(cell);
            let [bx, by] = center(next);
            (fits && !self.ground.wall([ax, ay, z], [bx, by, target.z])).then_some(k)
        });
        self.steps[from][layer][dir] = result.map_or(1, |k| k as u8 + 2);
        result
    }

    /// Walks cell by cell along the straight line from one cell to another (8-connected),
    /// returning the layer it arrives on.
    fn walk(&mut self, from: (i32, i32), layer: usize, to: (i32, i32)) -> Option<usize> {
        let (mut x, mut y, mut layer) = (from.0, from.1, layer);
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut error = dx + dy;
        while (x, y) != to {
            let doubled = 2 * error;
            let (mut mx, mut my) = (0, 0);
            if doubled >= dy {
                error += dy;
                mx = sx;
            }
            if doubled <= dx {
                error += dx;
                my = sy;
            }
            let dir = DIRS.iter().position(|&d| d == (mx, my))?;
            layer = self.step((x, y), layer, dir)?;
            x += mx;
            y += my;
        }
        Some(layer)
    }

    fn free(&self, claimed: &HashSet<Spot>, (cell, layer): Spot) -> bool {
        self.layer(cell, layer).is_some_and(|l| l.standing()) && !claimed.contains(&(cell, layer))
    }

    /// The nodes of one block, in a fixed order.
    fn place_block(&mut self, block: (i32, i32)) -> Vec<Draft> {
        let corner = (block.0 * BLOCK, block.1 * BLOCK);
        let middle = (corner.0 + BLOCK / 2, corner.1 + BLOCK / 2);
        let mut cells: Vec<(i32, i32)> = (0..BLOCK * BLOCK)
            .map(|index| (corner.0 + index % BLOCK, corner.1 + index / BLOCK))
            .collect();
        cells.sort_by_key(|cell| (cell.0 - middle.0).pow(2) + (cell.1 - middle.1).pow(2));
        let mut drafts = Vec::new();
        let mut claimed = HashSet::new();
        for &seed in &cells {
            let count = self.index(seed).map_or(0, |i| self.layers[i].len());
            for layer in 0..count {
                if !self.free(&claimed, (seed, layer)) {
                    continue;
                }
                let mut covers = vec![(seed, layer)];
                for &cell in &cells {
                    if cell != seed
                        && let Some(there) = self.walk(seed, layer, cell)
                        && self.free(&claimed, (cell, there))
                        && self.walk(cell, there, seed) == Some(layer)
                    {
                        covers.push((cell, there));
                    }
                }
                claimed.extend(covers.iter().copied());
                if covers.len() < MIN_COVER {
                    continue;
                }
                drafts.push(Draft {
                    cell: seed,
                    layer,
                    z: self.layer(seed, layer).map_or(0.0, |l| l.z),
                    links: [None; 8],
                });
            }
        }
        drafts
    }
}

/// Builds the nodes and links of one chunk; returns its blocks with their drafts.
fn build_chunk(
    ground: Ground<'_>,
    chunk: (i32, i32),
    covered: &HashSet<(i32, i32)>,
) -> Vec<((i32, i32), Vec<Draft>)> {
    let first = (chunk.0 * CHUNK - 1, chunk.1 * CHUNK - 1);
    let span = CHUNK + 2;
    let mut window = Window::new(ground, (first.0 * BLOCK, first.1 * BLOCK), span * BLOCK);
    let mut blocks: HashMap<(i32, i32), Vec<Draft>> = HashMap::new();
    for by in first.1..first.1 + span {
        for bx in first.0..first.0 + span {
            if covered.contains(&(bx, by)) {
                blocks.insert((bx, by), window.place_block((bx, by)));
            }
        }
    }
    let positions: HashMap<DraftId, DraftSpot> = blocks
        .iter()
        .flat_map(|(&block, drafts)| {
            drafts.iter().enumerate().map(move |(index, draft)| {
                let [x, y] = center(draft.cell);
                (
                    (block, index as u32),
                    (draft.cell, draft.layer, [x, y, draft.z]),
                )
            })
        })
        .collect();
    let mut out = Vec::new();
    for by in chunk.1 * CHUNK..(chunk.1 + 1) * CHUNK {
        for bx in chunk.0 * CHUNK..(chunk.0 + 1) * CHUNK {
            let Some(mut drafts) = blocks.get(&(bx, by)).cloned() else {
                continue;
            };
            for (index, draft) in drafts.iter_mut().enumerate() {
                let me = ((bx, by), index as u32);
                let [x, y] = center(draft.cell);
                let here = [x, y, draft.z];
                // Every node of the blocks around, nearest first.
                let mut around = Vec::new();
                for y in by - 1..=by + 1 {
                    for x in bx - 1..=bx + 1 {
                        let count = blocks.get(&(x, y)).map_or(0, Vec::len);
                        for other in (0..count as u32).map(|index| ((x, y), index)) {
                            if other != me {
                                around.push((distance(here, positions[&other].2), other));
                            }
                        }
                    }
                }
                around.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let mut best: [Option<((i32, i32), u32)>; 8] = [None; 8];
                for (_, other) in around {
                    let (cell, layer, there) = positions[&other];
                    if cell == draft.cell {
                        continue;
                    }
                    let slot = octant(there[0] - here[0], there[1] - here[1]);
                    if best[slot].is_none()
                        && window.walk(draft.cell, draft.layer, cell) == Some(layer)
                    {
                        best[slot] = Some(other);
                    }
                }
                draft.links = best;
            }
            out.push(((bx, by), drafts));
        }
    }
    out
}

impl PathGraph {
    /// Builds the graph of one continent's ground. `on_chunk` hears how many of its chunks are
    /// done, and of how many.
    pub fn build(
        ground: Ground<'_>,
        control: &Control<'_>,
        on_chunk: &(dyn Fn(usize, usize) + Sync),
    ) -> io::Result<Self> {
        let mut covered = HashSet::new();
        let block_of_xy = |x: f32, y: f32| {
            (
                (x / (CELL * BLOCK as f32)).floor() as i32,
                (y / (CELL * BLOCK as f32)).floor() as i32,
            )
        };
        let mut cover = |min: [f32; 2], max: [f32; 2]| {
            let (a, b) = (block_of_xy(min[0], min[1]), block_of_xy(max[0], max[1]));
            for by in a.1..=b.1 {
                for bx in a.0..=b.0 {
                    covered.insert((bx, by));
                }
            }
        };
        if let Some(terrain) = ground.terrain {
            for (min, max) in terrain.tile_bounds() {
                cover(min, max);
            }
        }
        if let Some(collision) = ground.collision {
            for &(min, max) in collision.bounds() {
                cover([min[0], min[1]], [max[0], max[1]]);
            }
        }
        if covered.is_empty() {
            return Ok(Self::default());
        }
        let mut chunks: Vec<(i32, i32)> = covered
            .iter()
            .map(|&(bx, by)| (bx.div_euclid(CHUNK), by.div_euclid(CHUNK)))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        chunks.sort_unstable();
        let results = Mutex::new(Vec::new());
        control.each(
            chunks.len(),
            |index| {
                let built = build_chunk(ground, chunks[index], &covered);
                results.lock().unwrap().extend(built);
            },
            &|done| on_chunk(done, chunks.len()),
        )?;
        let mut blocks = results.into_inner().unwrap();
        blocks.retain(|(_, drafts)| !drafts.is_empty());
        blocks.sort_unstable_by_key(|(block, _)| *block);
        let mut first = HashMap::new();
        let mut total = 0u32;
        for (block, drafts) in &blocks {
            first.insert(*block, (total, drafts.len() as u32));
            total += drafts.len() as u32;
        }
        let nodes = blocks
            .iter()
            .flat_map(|(_, drafts)| drafts.iter())
            .map(|draft| {
                let [x, y] = center(draft.cell);
                PathNode {
                    xyz: [x, y, draft.z],
                    links: draft.links.map(|link| {
                        link.and_then(|(block, index)| {
                            first
                                .get(&block)
                                .filter(|&&(_, count)| index < count)
                                .map(|&(base, _)| base + index)
                        })
                        .unwrap_or(NONE)
                    }),
                }
            })
            .collect();
        Ok(Self {
            nodes,
            blocks: first,
        })
    }

    pub fn nodes(&self) -> &[PathNode] {
        &self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// A link's cost: its integer 3D length.
    pub fn cost(&self, from: u32, to: u32) -> f32 {
        distance(self.nodes[from as usize].xyz, self.nodes[to as usize].xyz).trunc()
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        super::write_whole(path, &self.encode())
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut blocks: Vec<_> = self.blocks.iter().collect();
        blocks.sort_unstable();
        let mut out = Vec::with_capacity(12 + blocks.len() * 16 + self.nodes.len() * 44);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
        for (&(bx, by), &(first, count)) in blocks {
            for value in [bx.to_le_bytes(), by.to_le_bytes()] {
                out.extend_from_slice(&value);
            }
            out.extend_from_slice(&first.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
        }
        for node in &self.nodes {
            for value in node.xyz {
                out.extend_from_slice(&value.to_le_bytes());
            }
            for link in node.links {
                out.extend_from_slice(&link.to_le_bytes());
            }
        }
        out
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let data = fs::read(path)?;
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "bad path graph");
        if data.len() < 12 || &data[..4] != MAGIC {
            return Err(invalid());
        }
        let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let (count, block_count) = (word(4) as usize, word(8) as usize);
        if data.len() != 12 + block_count * 16 + count * 44 {
            return Err(invalid());
        }
        let mut blocks = HashMap::with_capacity(block_count);
        for index in 0..block_count {
            let at = 12 + index * 16;
            let (first, size) = (word(at + 8), word(at + 12));
            if first as usize + size as usize > count {
                return Err(invalid());
            }
            blocks.insert((word(at) as i32, word(at + 4) as i32), (first, size));
        }
        let base = 12 + block_count * 16;
        let mut nodes = Vec::with_capacity(count);
        for index in 0..count {
            let at = base + index * 44;
            let float = |offset: usize| f32::from_bits(word(at + offset));
            let links: [u32; 8] = std::array::from_fn(|slot| word(at + 12 + slot * 4));
            if links
                .iter()
                .any(|&link| link != NONE && link as usize >= count)
            {
                return Err(invalid());
            }
            nodes.push(PathNode {
                xyz: [float(0), float(4), float(8)],
                links,
            });
        }
        Ok(Self { nodes, blocks })
    }

    /// Up to eight nodes within 256 units of `xyz`, nearest first, that `xyz` walks to (the
    /// start) or that walk to it (the goal).
    pub fn nearby(&self, ground: &Ground<'_>, xyz: [f32; 3], start: bool) -> Vec<u32> {
        let side = CELL * BLOCK as f32;
        let (x0, x1) = (
            ((xyz[0] - NEARBY) / side).floor() as i32,
            ((xyz[0] + NEARBY) / side).floor() as i32,
        );
        let (y0, y1) = (
            ((xyz[1] - NEARBY) / side).floor() as i32,
            ((xyz[1] + NEARBY) / side).floor() as i32,
        );
        let mut candidates = Vec::new();
        for by in y0..=y1 {
            for bx in x0..=x1 {
                let Some(&(first, count)) = self.blocks.get(&(bx, by)) else {
                    continue;
                };
                for index in first..first + count {
                    let node = self.nodes[index as usize].xyz;
                    if (node[0] - xyz[0]).abs() <= NEARBY && (node[1] - xyz[1]).abs() <= NEARBY {
                        candidates.push((distance(node, xyz), index));
                    }
                }
            }
        }
        candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        candidates
            .into_iter()
            .take(NEARBY_TRIES)
            .filter(|&(_, index)| {
                let node = self.nodes[index as usize].xyz;
                if start {
                    ground.walk(xyz, node, true).reached
                } else {
                    ground.walk(node, xyz, true).reached
                }
            })
            .take(NEARBY_NODES)
            .map(|(_, index)| index)
            .collect()
    }

    /// Waypoints from `from` to `to` (excluding `from`): the straight walk when it reaches,
    /// else the nodes of the cheapest way through the graph and `to`. `None` without a way.
    pub fn find(&self, ground: &Ground<'_>, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        if ground.walk(from, to, true).reached {
            return Some(vec![to]);
        }
        let starts = self.nearby(ground, from, true);
        let goals: HashSet<u32> = self.nearby(ground, to, false).into_iter().collect();
        if starts.is_empty() || goals.is_empty() {
            return None;
        }
        let scale = |cost: f32| (cost * 16.0) as u64;
        let estimate = |node: u32| distance(self.nodes[node as usize].xyz, to);
        let mut cost: HashMap<u32, f32> = HashMap::new();
        let mut parent: HashMap<u32, u32> = HashMap::new();
        let mut open = BinaryHeap::new();
        for &node in &starts {
            let initial = distance(from, self.nodes[node as usize].xyz);
            if cost.get(&node).is_none_or(|&known| initial < known) {
                cost.insert(node, initial);
                open.push(Reverse((scale(initial + estimate(node)), node)));
            }
        }
        let mut expanded = 0;
        while let Some(Reverse((_, node))) = open.pop() {
            if goals.contains(&node) {
                let mut way = vec![to, self.nodes[node as usize].xyz];
                let mut at = node;
                while let Some(&previous) = parent.get(&at) {
                    way.push(self.nodes[previous as usize].xyz);
                    at = previous;
                }
                way.reverse();
                return Some(way);
            }
            expanded += 1;
            if expanded > SEARCH_NODES {
                return None;
            }
            let here = cost[&node];
            for link in self.nodes[node as usize].links {
                if link == NONE {
                    continue;
                }
                let total = here + self.cost(node, link);
                if cost.get(&link).is_some_and(|&known| known <= total) {
                    continue;
                }
                cost.insert(link, total);
                parent.insert(link, node);
                open.push(Reverse((scale(total + estimate(link)), link)));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::ground::tests::fixture;

    #[test]
    fn graphs_cover_open_ground_sparsely_and_lead_around_walls() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let build = |cancel: bool| {
            let control = Control {
                jobs: 4,
                cancel: &std::sync::atomic::AtomicBool::new(cancel),
                on_thread: &|| {},
            };
            PathGraph::build(ground, &control, &|_, _| {})
        };
        let stopped = build(true).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        let graph = build(false).unwrap();
        assert!(!graph.is_empty());
        // Open floor gets one node per 128-unit block, at the block's (72, 72) cell.
        let open: Vec<_> = graph
            .nodes()
            .iter()
            .filter(|node| {
                (-1_500.0..-500.0).contains(&node.xyz[0])
                    && (-1_500.0..-500.0).contains(&node.xyz[1])
            })
            .collect();
        assert!(!open.is_empty());
        assert!(open.iter().all(|node| {
            node.xyz[0].rem_euclid(128.0) == 72.0 && node.xyz[1].rem_euclid(128.0) == 72.0
        }));
        // Links keep the octant order and the walk rule: no link climbs onto the 200 block.
        for (index, node) in graph.nodes().iter().enumerate() {
            for (slot, &link) in node.links.iter().enumerate() {
                if link == NONE {
                    continue;
                }
                let other = graph.nodes()[link as usize].xyz;
                assert_eq!(octant(other[0] - node.xyz[0], other[1] - node.xyz[1]), slot);
                assert!(other[2] - node.xyz[2] <= CLIMB * 16.0, "{index} -> {link}");
                assert!(
                    !(node.xyz[2] < 100.0 && other[2] > 150.0),
                    "{node:?} climbs onto the block at {other:?}"
                );
            }
        }
        // Nodes stand finer near the wall: some stand off the block centres.
        assert!(graph.nodes().iter().any(|node| {
            (node.xyz[0] - 1_000.0).abs() < 40.0 && node.xyz[0].rem_euclid(128.0) != 72.0
        }));
        // The search leads around the wall, each leg walkable.
        let (from, to) = ([800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0]);
        let way = graph
            .find(&ground, from, to)
            .expect("a way around the wall");
        assert_eq!(*way.last().unwrap(), to);
        assert!(way.iter().any(|point| point[1].abs() >= 200.0), "{way:?}");
        let mut at = from;
        for &point in &way {
            assert!(ground.walk(at, point, true).reached, "{at:?} -> {point:?}");
            at = point;
        }
        // Onto the 200 block there is no way.
        assert_eq!(graph.find(&ground, from, [2_500.0, 700.0, 200.0]), None);
        // The file keeps the graph.
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("5.bin");
        graph.write(&file).unwrap();
        assert_eq!(PathGraph::read(&file).unwrap(), graph);
    }
}
