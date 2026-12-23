// SPDX-License-Identifier: AGPL-3.0-only
//! Static-mesh collision of the client's map packages: each `StaticMeshActor` places a
//! `StaticMesh` whose compact kDOP tree lists its collision triangles over the LOD0 vertex
//! positions. A continent stores each mesh once and its placements; queries walk a grid of
//! placements and a bounding-volume tree per mesh.

use std::{borrow::Cow, collections::HashMap, fs, io, path::Path};

use super::package::{Package, Property, Reader};

pub(super) const MAGIC: &[u8; 4] = b"COL2";
/// Smallest cell of the placement grid (world units), doubled while the grid would have more
/// than [`MAX_CELLS`].
const CELL: f32 = 256.0;
const MAX_CELLS: usize = 1 << 22;
/// Triangles per tree leaf.
const LEAF: usize = 8;

/// One mesh's collision triangles in its own space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionMesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
    /// Stops movement without being drawn (blocking volumes, hidden boxes): sight passes.
    pub invisible: bool,
}

/// A mesh placed in the world: `world = matrix · local + translation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub mesh: u32,
    pub matrix: [[f32; 3]; 3],
    pub translation: [f32; 3],
}

/// What a segment struck: how far along it (0..1) and the surface normal in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub fraction: f32,
    pub normal: [f32; 3],
}

#[derive(Clone, Debug)]
struct Node {
    min: [f32; 3],
    max: [f32; 3],
    /// Leaf: triangle range; inner: children at `first` and `first + 1`.
    first: u32,
    count: u32,
}

#[derive(Clone, Debug, Default)]
struct MeshTree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

/// The collision of one continent with its query structures.
#[derive(Clone, Debug, Default)]
pub struct ContinentCollision {
    meshes: Vec<CollisionMesh>,
    placements: Vec<Placement>,
    trees: Vec<MeshTree>,
    /// Which meshes are closed solids, by [`closed`].
    solid: Vec<bool>,
    /// Inverse matrices and world bounds of the placements.
    inverses: Vec<[[f32; 3]; 3]>,
    bounds: Vec<([f32; 3], [f32; 3])>,
    grid: Grid,
}

/// The placements by the squares their bounds touch.
#[derive(Clone, Debug, Default)]
struct Grid {
    cell: f32,
    /// Lowest square and squares per axis.
    first: [i32; 2],
    size: [i32; 2],
    /// Where the items of each square start, row by row, and where the last ones end.
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    /// `boxes` are the bounds of each placement, `None` for an empty mesh.
    fn build(boxes: &[Option<([f32; 3], [f32; 3])>]) -> Self {
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (low, high) in boxes.iter().flatten() {
            for axis in 0..2 {
                min[axis] = min[axis].min(low[axis]);
                max[axis] = max[axis].max(high[axis]);
            }
        }
        if min[0] > max[0] {
            return Self::default();
        }
        let mut grid = Self {
            cell: CELL,
            ..Default::default()
        };
        loop {
            grid.first = min.map(|value| grid.square(value));
            let last = max.map(|value| grid.square(value));
            let sides = [0, 1].map(|axis| last[axis].abs_diff(grid.first[axis]) as usize + 1);
            if sides[0].saturating_mul(sides[1]) <= MAX_CELLS {
                grid.size = sides.map(|side| side as i32);
                break;
            }
            grid.cell *= 2.0;
        }
        let mut squares = Vec::new();
        let mut counts = vec![0u32; (grid.size[0] * grid.size[1]) as usize + 1];
        for (index, bounds) in boxes.iter().enumerate() {
            let Some((low, high)) = bounds else { continue };
            for square in grid.squares([low[0], low[1]], [high[0], high[1]]) {
                counts[square + 1] += 1;
                squares.push((square as u32, index as u32));
            }
        }
        for square in 1..counts.len() {
            counts[square] += counts[square - 1];
        }
        let mut next = counts.clone();
        grid.items = vec![0; squares.len()];
        for (square, index) in squares {
            let at = &mut next[square as usize];
            grid.items[*at as usize] = index;
            *at += 1;
        }
        grid.starts = counts;
        grid
    }

    fn square(&self, value: f32) -> i32 {
        (value / self.cell).floor() as i32
    }

    /// The squares between two corners, as far as the grid reaches.
    fn squares(&self, low: [f32; 2], high: [f32; 2]) -> impl Iterator<Item = usize> + use<> {
        let range = |axis: usize| {
            let from = self.square(low[axis]).saturating_sub(self.first[axis]);
            let to = self.square(high[axis]).saturating_sub(self.first[axis]);
            from.max(0)..to.saturating_add(1).min(self.size[axis])
        };
        let (columns, width) = (range(0), self.size[0]);
        range(1).flat_map(move |row| {
            columns
                .clone()
                .map(move |column| (row * width + column) as usize)
        })
    }

    fn items(&self, square: usize) -> &[u32] {
        &self.items[self.starts[square] as usize..self.starts[square + 1] as usize]
    }

    /// The placements whose bounds touch the square of `(x, y)`.
    fn at(&self, x: f32, y: f32) -> &[u32] {
        let square = self.squares([x, y], [x, y]).next();
        square.map_or(&[], |square| self.items(square))
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn apply(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

fn multiply(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn inverse(m: &[[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let c0 = cross(m[1], m[2]);
    let det = dot(m[0], c0);
    if det.abs() < 1e-12 {
        return None;
    }
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    // The rows of the inverse are the columns of the cofactor matrix over the determinant.
    Some(std::array::from_fn(|i| {
        std::array::from_fn(|j| [c0, c1, c2][j][i] / det)
    }))
}

/// UE3's rotation matrix for a rotator (pitch, yaw, roll in 65536ths of a turn), as a
/// column-vector matrix.
pub fn rotation([pitch, yaw, roll]: [i32; 3]) -> [[f32; 3]; 3] {
    let angle = |value: i32| value as f32 * (std::f32::consts::TAU / 65_536.0);
    let (sp, cp) = angle(pitch).sin_cos();
    let (sy, cy) = angle(yaw).sin_cos();
    let (sr, cr) = angle(roll).sin_cos();
    // Rows of the Unreal (row-vector) matrix: the X, Y and Z axes in world space.
    let x = [cp * cy, cp * sy, sp];
    let y = [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp];
    let z = [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp];
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
}

fn scale(m: [[f32; 3]; 3], s: [f32; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[i][j] * s[j]))
}

/// Möller–Trumbore: the fraction along `origin + t·direction` where it crosses the triangle.
fn ray_triangle(
    origin: [f32; 3],
    direction: [f32; 3],
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(direction, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(origin, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(direction, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (0.0..=1.0).contains(&t).then_some(t)
}

/// Slab test of a segment against a box.
fn segment_box(origin: [f32; 3], direction: [f32; 3], min: [f32; 3], max: [f32; 3]) -> bool {
    let (mut near, mut far) = (0.0f32, 1.0f32);
    for axis in 0..3 {
        if direction[axis].abs() < 1e-9 {
            if origin[axis] < min[axis] || origin[axis] > max[axis] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / direction[axis];
        let (mut t0, mut t1) = (
            (min[axis] - origin[axis]) * inv,
            (max[axis] - origin[axis]) * inv,
        );
        if t0 > t1 {
            std::mem::swap(&mut t0, &mut t1);
        }
        near = near.max(t0);
        far = far.min(t1);
        if near > far {
            return false;
        }
    }
    true
}

/// A surface a vertical line crosses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    pub z: f32,
    /// The outward normal's z: positive for tops (and for open sheets, which have two),
    /// negative for undersides.
    pub facing: f32,
    /// Whether it bounds a closed solid rather than an open sheet.
    pub solid: bool,
}

/// Whether every edge of a mesh joins two triangles that run it in opposite directions.
fn closed(mesh: &CollisionMesh) -> bool {
    let mut edges: HashMap<(u16, u16), i32> = HashMap::new();
    for &[a, b, c] in &mesh.triangles {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let (edge, way) = if from < to {
                ((from, to), 1)
            } else {
                ((to, from), -1)
            };
            *edges.entry(edge).or_default() += way;
        }
    }
    edges.values().all(|&balance| balance == 0)
}

impl MeshTree {
    fn build(mesh: &CollisionMesh) -> Self {
        let mut tree = Self {
            nodes: Vec::new(),
            order: (0..mesh.triangles.len() as u32).collect(),
        };
        if !mesh.triangles.is_empty() {
            tree.nodes.push(Node {
                min: [0.0; 3],
                max: [0.0; 3],
                first: 0,
                count: 0,
            });
            tree.split(mesh, 0, 0, mesh.triangles.len());
        }
        tree
    }

    fn corners(mesh: &CollisionMesh, triangle: u32) -> [[f32; 3]; 3] {
        mesh.triangles[triangle as usize].map(|index| mesh.vertices[usize::from(index)])
    }

    fn split(&mut self, mesh: &CollisionMesh, node: usize, start: usize, end: usize) {
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &triangle in &self.order[start..end] {
            for corner in Self::corners(mesh, triangle) {
                for axis in 0..3 {
                    min[axis] = min[axis].min(corner[axis]);
                    max[axis] = max[axis].max(corner[axis]);
                }
            }
        }
        self.nodes[node].min = min;
        self.nodes[node].max = max;
        if end - start <= LEAF {
            self.nodes[node].first = start as u32;
            self.nodes[node].count = (end - start) as u32;
            return;
        }
        let axis = (0..3)
            .max_by(|&a, &b| (max[a] - min[a]).total_cmp(&(max[b] - min[b])))
            .unwrap_or(0);
        let centre = |triangle: u32| {
            Self::corners(mesh, triangle)
                .iter()
                .map(|c| c[axis])
                .sum::<f32>()
        };
        self.order[start..end].sort_by(|&a, &b| centre(a).total_cmp(&centre(b)));
        let middle = (start + end) / 2;
        let first = self.nodes.len();
        for _ in 0..2 {
            self.nodes.push(Node {
                min: [0.0; 3],
                max: [0.0; 3],
                first: 0,
                count: 0,
            });
        }
        self.nodes[node].first = first as u32;
        self.nodes[node].count = 0;
        self.split(mesh, first, start, middle);
        self.split(mesh, first + 1, middle, end);
    }

    /// Every crossing of the segment with the mesh: fraction and local outward normal.
    fn each(
        &self,
        mesh: &CollisionMesh,
        origin: [f32; 3],
        direction: [f32; 3],
        mut found: impl FnMut(f32, [f32; 3]),
    ) {
        let mut pending = vec![0usize];
        while let Some(node) = pending.pop().and_then(|index| self.nodes.get(index)) {
            if !segment_box(origin, direction, node.min, node.max) {
                continue;
            }
            if node.count == 0 {
                pending.push(node.first as usize);
                pending.push(node.first as usize + 1);
                continue;
            }
            for &triangle in &self.order[node.first as usize..(node.first + node.count) as usize] {
                let [a, b, c] = Self::corners(mesh, triangle);
                if let Some(t) = ray_triangle(origin, direction, a, b, c) {
                    found(t, cross(sub(c, a), sub(b, a)));
                }
            }
        }
    }

    /// The nearest crossing of the segment with the mesh whose local outward normal `keep`
    /// accepts: fraction and that normal.
    fn cast(
        &self,
        mesh: &CollisionMesh,
        origin: [f32; 3],
        direction: [f32; 3],
        keep: &dyn Fn([f32; 3]) -> bool,
    ) -> Option<(f32, [f32; 3])> {
        let mut best: Option<(f32, [f32; 3])> = None;
        let mut pending = vec![0usize];
        while let Some(index) = pending.pop() {
            let Some(node) = self.nodes.get(index) else {
                continue;
            };
            if !segment_box(origin, direction, node.min, node.max) {
                continue;
            }
            if node.count == 0 {
                pending.push(node.first as usize);
                pending.push(node.first as usize + 1);
                continue;
            }
            for &triangle in &self.order[node.first as usize..(node.first + node.count) as usize] {
                let [a, b, c] = Self::corners(mesh, triangle);
                if let Some(t) = ray_triangle(origin, direction, a, b, c)
                    && best.is_none_or(|(known, _)| t < known)
                {
                    // UE3 winds front faces clockwise: this order points the normal outward.
                    let normal = cross(sub(c, a), sub(b, a));
                    if keep(normal) {
                        best = Some((t, normal));
                    }
                }
            }
        }
        best
    }
}

impl ContinentCollision {
    pub fn new(meshes: Vec<CollisionMesh>, placements: Vec<Placement>) -> Self {
        let trees = meshes.iter().map(MeshTree::build).collect();
        let solid = meshes.iter().map(closed).collect();
        let mut collision = Self {
            solid,
            meshes,
            placements,
            trees,
            ..Default::default()
        };
        collision.index();
        collision
    }

    fn index(&mut self) {
        self.inverses.clear();
        self.bounds.clear();
        let mut boxes = Vec::with_capacity(self.placements.len());
        for placement in &self.placements {
            let mesh = &self.meshes[placement.mesh as usize];
            self.inverses
                .push(inverse(&placement.matrix).unwrap_or([[0.0; 3]; 3]));
            let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
            for &vertex in &mesh.vertices {
                let world = apply(&placement.matrix, vertex);
                for axis in 0..3 {
                    let value = world[axis] + placement.translation[axis];
                    min[axis] = min[axis].min(value);
                    max[axis] = max[axis].max(value);
                }
            }
            self.bounds.push((min, max));
            boxes.push((!mesh.vertices.is_empty()).then_some((min, max)));
        }
        self.grid = Grid::build(&boxes);
    }

    /// Whether a placed mesh's bounds cover `(x, y)`.
    pub fn covers(&self, x: f32, y: f32) -> bool {
        self.grid.at(x, y).iter().any(|&index| {
            let (min, max) = self.bounds[index as usize];
            (min[0]..=max[0]).contains(&x) && (min[1]..=max[1]).contains(&y)
        })
    }

    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    /// Each placement's world bounds (lowest and highest corner).
    pub fn bounds(&self) -> &[([f32; 3], [f32; 3])] {
        &self.bounds
    }

    pub fn meshes(&self) -> &[CollisionMesh] {
        &self.meshes
    }

    /// Every surface the vertical line through `(x, y)` crosses, in no particular order.
    pub fn column(&self, x: f32, y: f32) -> Vec<Crossing> {
        let mut out = Vec::new();
        for &index in self.grid.at(x, y) {
            let (min, max) = self.bounds[index as usize];
            if !(min[0]..=max[0]).contains(&x) || !(min[1]..=max[1]).contains(&y) {
                continue;
            }
            let placement = &self.placements[index as usize];
            let inverse = &self.inverses[index as usize];
            let (from, length) = ([x, y, max[2] + 1.0], max[2] - min[2] + 2.0);
            let origin = apply(inverse, sub(from, placement.translation));
            let local = apply(inverse, [0.0, 0.0, -length]);
            let mesh = &self.meshes[placement.mesh as usize];
            self.trees[placement.mesh as usize].each(mesh, origin, local, |t, normal| {
                let world: [f32; 3] = std::array::from_fn(|axis| {
                    dot(
                        [inverse[0][axis], inverse[1][axis], inverse[2][axis]],
                        normal,
                    )
                });
                let size = dot(world, world).sqrt().max(1e-9);
                let solid = self.solid[placement.mesh as usize];
                let facing = world[2] / size;
                out.push(Crossing {
                    z: from[2] - length * t,
                    facing: if solid { facing } else { facing.abs() },
                    solid,
                });
            });
        }
        out
    }

    /// The first surface the segment `from → to` crosses.
    pub fn cast(&self, from: [f32; 3], to: [f32; 3]) -> Option<Hit> {
        self.cast_where(from, to, |_| true)
    }

    /// Whether something drawn stands between two points.
    pub fn hides(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        self.cast_among(from, to, |_| true, |mesh| !mesh.invisible)
            .is_some()
    }

    /// The first surface the segment `from → to` crosses whose outward world normal (unit
    /// length) `keep` accepts.
    pub fn cast_where(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        keep: impl Fn([f32; 3]) -> bool,
    ) -> Option<Hit> {
        self.cast_among(from, to, keep, |_| true)
    }

    fn cast_among(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        keep: impl Fn([f32; 3]) -> bool,
        among: impl Fn(&CollisionMesh) -> bool,
    ) -> Option<Hit> {
        let direction = sub(to, from);
        let low = [from[0].min(to[0]), from[1].min(to[1])];
        let high = [from[0].max(to[0]), from[1].max(to[1])];
        // Only a segment over several squares can meet a placement twice.
        let single = self.grid.squares(low, high).nth(1).is_none();
        let mut seen = std::collections::HashSet::new();
        let mut best: Option<Hit> = None;
        for square in self.grid.squares(low, high) {
            for &index in self.grid.items(square) {
                if !single && !seen.insert(index) {
                    continue;
                }
                let (min, max) = self.bounds[index as usize];
                if !segment_box(from, direction, min, max) {
                    continue;
                }
                let placement = &self.placements[index as usize];
                if !among(&self.meshes[placement.mesh as usize]) {
                    continue;
                }
                let inverse = &self.inverses[index as usize];
                let origin = apply(inverse, sub(from, placement.translation));
                let local = apply(inverse, direction);
                let mesh = &self.meshes[placement.mesh as usize];
                // Normals transform with the inverse transpose, which keeps them outward
                // for mirrored placements too.
                let world = |normal: [f32; 3]| {
                    let world = [
                        dot([inverse[0][0], inverse[1][0], inverse[2][0]], normal),
                        dot([inverse[0][1], inverse[1][1], inverse[2][1]], normal),
                        dot([inverse[0][2], inverse[1][2], inverse[2][2]], normal),
                    ];
                    let length = dot(world, world).sqrt().max(1e-9);
                    // An open sheet has no inside: it faces whoever looks at it.
                    let behind =
                        !self.solid[placement.mesh as usize] && dot(world, direction) > 0.0;
                    let length = if behind { -length } else { length };
                    world.map(|value| value / length)
                };
                let accept = |normal: [f32; 3]| keep(world(normal));
                if let Some((fraction, normal)) =
                    self.trees[placement.mesh as usize].cast(mesh, origin, local, &accept)
                    && best.is_none_or(|known| fraction < known.fraction)
                {
                    best = Some(Hit {
                        fraction,
                        normal: world(normal),
                    });
                }
            }
        }
        best
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        super::write_whole(path, &self.encode())
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.meshes.len() as u32).to_le_bytes());
        for mesh in &self.meshes {
            out.push(u8::from(mesh.invisible));
            out.extend_from_slice(&(mesh.vertices.len() as u32).to_le_bytes());
            for vertex in &mesh.vertices {
                for value in vertex {
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
            out.extend_from_slice(&(mesh.triangles.len() as u32).to_le_bytes());
            for triangle in &mesh.triangles {
                for index in triangle {
                    out.extend_from_slice(&index.to_le_bytes());
                }
            }
        }
        out.extend_from_slice(&(self.placements.len() as u32).to_le_bytes());
        for placement in &self.placements {
            out.extend_from_slice(&placement.mesh.to_le_bytes());
            for row in placement.matrix {
                for value in row {
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
            for value in placement.translation {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
        out
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let data = fs::read(path)?;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "corrupt collision file");
        if data.get(..4) != Some(MAGIC) {
            return Err(bad());
        }
        let mut r = Reader::new(&data, 4);
        let limit = data.len() / 4;
        let mesh_count = r.u32()? as usize;
        if mesh_count > limit {
            return Err(bad());
        }
        let mut meshes = Vec::with_capacity(mesh_count);
        for _ in 0..mesh_count {
            let invisible = r.u8()? != 0;
            let vertex_count = r.u32()? as usize;
            if vertex_count > limit {
                return Err(bad());
            }
            let mut vertices = Vec::with_capacity(vertex_count);
            for _ in 0..vertex_count {
                vertices.push([r.f32()?, r.f32()?, r.f32()?]);
            }
            let triangle_count = r.u32()? as usize;
            if triangle_count > limit {
                return Err(bad());
            }
            let mut triangles = Vec::with_capacity(triangle_count);
            for _ in 0..triangle_count {
                let triangle = [r.u16()?, r.u16()?, r.u16()?];
                if triangle
                    .iter()
                    .any(|&index| usize::from(index) >= vertex_count)
                {
                    return Err(bad());
                }
                triangles.push(triangle);
            }
            meshes.push(CollisionMesh {
                vertices,
                triangles,
                invisible,
            });
        }
        let placement_count = r.u32()? as usize;
        if placement_count > limit {
            return Err(bad());
        }
        let mut placements = Vec::with_capacity(placement_count);
        for _ in 0..placement_count {
            let mesh = r.u32()?;
            if mesh as usize >= meshes.len() {
                return Err(bad());
            }
            let mut matrix = [[0.0; 3]; 3];
            for row in &mut matrix {
                for value in row.iter_mut() {
                    *value = r.f32()?;
                }
            }
            let translation = [r.f32()?, r.f32()?, r.f32()?];
            placements.push(Placement {
                mesh,
                matrix,
                translation,
            });
        }
        Ok(Self::new(meshes, placements))
    }
}

/// A triangle wider than this counts wherever it reaches, not only at its centre.
const WIDE: f32 = 2_048.0;

/// The part of a placed mesh whose triangles stand where `keep` holds (given the lowest and
/// highest corner: the centre for ordinary triangles, the reach of wide ones), with a key of
/// its own when some fall away; `None` when all do.
pub fn clip<'a>(
    key: &'a str,
    mesh: &'a CollisionMesh,
    placement: &Placement,
    keep: impl Fn([f32; 2], [f32; 2]) -> bool,
) -> Option<(Cow<'a, str>, Cow<'a, CollisionMesh>)> {
    let kept: Vec<[u16; 3]> = mesh
        .triangles
        .iter()
        .copied()
        .filter(|triangle| {
            let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
            for &index in triangle {
                let world = apply(&placement.matrix, mesh.vertices[usize::from(index)]);
                for axis in 0..2 {
                    let value = world[axis] + placement.translation[axis];
                    min[axis] = min[axis].min(value);
                    max[axis] = max[axis].max(value);
                }
            }
            if max[0] - min[0] > WIDE || max[1] - min[1] > WIDE {
                return keep(min, max);
            }
            let middle = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
            keep(middle, middle)
        })
        .collect();
    if kept.is_empty() {
        return None;
    }
    if kept.len() == mesh.triangles.len() {
        return Some((Cow::Borrowed(key), Cow::Borrowed(mesh)));
    }
    let key = format!("{key}@{:?}{:?}", placement.translation, placement.matrix);
    let mesh = CollisionMesh {
        vertices: mesh.vertices.clone(),
        triangles: kept,
        invisible: mesh.invisible,
    };
    Some((Cow::Owned(key), Cow::Owned(mesh)))
}

/// The largest side of a placed mesh's world bounds.
pub fn placed_extent(mesh: &CollisionMesh, placement: &Placement) -> f32 {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for &vertex in &mesh.vertices {
        let world = apply(&placement.matrix, vertex);
        for axis in 0..3 {
            min[axis] = min[axis].min(world[axis]);
            max[axis] = max[axis].max(world[axis]);
        }
    }
    (0..3).map(|axis| max[axis] - min[axis]).fold(0.0, f32::max)
}

fn vector(property: &Property<'_>) -> Option<[f32; 3]> {
    let value = property.value;
    (value.len() >= 12).then(|| {
        std::array::from_fn(|axis| {
            f32::from_le_bytes(value[axis * 4..axis * 4 + 4].try_into().unwrap())
        })
    })
}

fn rotator(property: &Property<'_>) -> Option<[i32; 3]> {
    let value = property.value;
    (value.len() >= 12).then(|| {
        std::array::from_fn(|axis| {
            i32::from_le_bytes(value[axis * 4..axis * 4 + 4].try_into().unwrap())
        })
    })
}

fn object(property: &Property<'_>) -> i32 {
    property
        .value
        .get(..4)
        .map_or(0, |bytes| i32::from_le_bytes(bytes.try_into().unwrap()))
}

fn float(property: &Property<'_>) -> Option<f32> {
    property
        .value
        .get(..4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
}

/// Location, rotation and scale properties of an actor or component.
struct Frame {
    translation: [f32; 3],
    rotation: [i32; 3],
    scale: [f32; 3],
}

fn frame(
    properties: &[Property<'_>],
    location: &str,
    rotation_name: &str,
    scale_3d: &str,
    scale_name: &str,
) -> Frame {
    let mut frame = Frame {
        translation: [0.0; 3],
        rotation: [0; 3],
        scale: [1.0; 3],
    };
    let mut uniform = 1.0;
    for property in properties {
        if property.name == location {
            frame.translation = vector(property).unwrap_or(frame.translation);
        } else if property.name == rotation_name {
            frame.rotation = rotator(property).unwrap_or(frame.rotation);
        } else if property.name == scale_3d {
            frame.scale = vector(property).unwrap_or(frame.scale);
        } else if property.name == scale_name {
            uniform = float(property).unwrap_or(1.0);
        }
    }
    frame.scale = frame.scale.map(|value| value * uniform);
    frame
}

/// Adds a convex solid, its faces turned to wind like UE3 front faces (outward normals).
fn add_convex(mesh: &mut CollisionMesh, vertices: &[[f32; 3]], triangles: &[[usize; 3]]) {
    if vertices.is_empty() || mesh.vertices.len() + vertices.len() > usize::from(u16::MAX) {
        return;
    }
    let base = mesh.vertices.len();
    let middle: [f32; 3] = std::array::from_fn(|axis| {
        vertices.iter().map(|v| v[axis]).sum::<f32>() / vertices.len() as f32
    });
    mesh.vertices.extend_from_slice(vertices);
    for &[a, b, c] in triangles {
        let (Some(&va), Some(&vb), Some(&vc)) = (vertices.get(a), vertices.get(b), vertices.get(c))
        else {
            continue;
        };
        let outward = dot(cross(sub(vc, va), sub(vb, va)), sub(va, middle)) >= 0.0;
        let (b, c) = if outward { (b, c) } else { (c, b) };
        mesh.triangles
            .push([a, b, c].map(|index| (base + index) as u16));
    }
}

/// A solid of stacked rings of `sides` points between two tips.
fn add_rings(
    mesh: &mut CollisionMesh,
    sides: usize,
    tips: [f32; 2],
    rings: &[(f32, f32)],
    place: impl Fn([f32; 3]) -> [f32; 3],
) {
    let mut vertices = vec![place([0.0, 0.0, tips[0]]), place([0.0, 0.0, tips[1]])];
    for &(radius, z) in rings {
        for side in 0..sides {
            let (sin, cos) = (std::f32::consts::TAU * side as f32 / sides as f32).sin_cos();
            vertices.push(place([radius * cos, radius * sin, z]));
        }
    }
    let at = |ring: usize, side: usize| 2 + ring * sides + side % sides;
    let mut triangles = Vec::new();
    for side in 0..sides {
        triangles.push([0, at(0, side), at(0, side + 1)]);
        triangles.push([1, at(rings.len() - 1, side), at(rings.len() - 1, side + 1)]);
        for ring in 1..rings.len() {
            let (a, b) = (at(ring - 1, side), at(ring - 1, side + 1));
            let (c, d) = (at(ring, side), at(ring, side + 1));
            triangles.extend([[a, b, c], [b, d, c]]);
        }
    }
    add_convex(mesh, &vertices, &triangles);
}

/// The simplified collision body of a mesh (`BodySetup`), which is what moving bodies collide
/// with. A palm's body is its trunk.
fn read_body(package: &Package, index: usize) -> io::Result<Option<CollisionMesh>> {
    let Some(export) = package.exports.get(index) else {
        return Ok(None);
    };
    let (properties, _) = package.properties(export)?;
    properties
        .iter()
        .find(|property| property.name == "AggGeom")
        .map_or(Ok(None), |property| read_geometry(package, property.value))
}

/// The convex hulls, boxes, spheres and capsules of an aggregate geometry struct.
fn read_geometry(package: &Package, geometry: &[u8]) -> io::Result<Option<CollisionMesh>> {
    let nested = |value: &[u8]| {
        let start = value.as_ptr() as usize - package.data.as_ptr() as usize;
        (start, start + value.len())
    };
    let floats = |value: &[u8]| -> Vec<f32> {
        value
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    };
    let mut mesh = CollisionMesh {
        vertices: Vec::new(),
        triangles: Vec::new(),
        ..Default::default()
    };
    let (start, end) = nested(geometry);
    let (groups, _) = package.read_properties(start, end)?;
    for group in &groups {
        let Some(count) = group.value.get(..4) else {
            continue;
        };
        let count = u32::from_le_bytes(count.try_into().unwrap()) as usize;
        let (mut at, end) = nested(group.value);
        at += 4;
        for _ in 0..count.min(4_096) {
            let (element, next) = package.read_properties(at, end)?;
            at = next;
            let value = |name: &str| {
                element
                    .iter()
                    .find(|property| property.name == name)
                    .map(|property| property.value)
            };
            let number = |name: &str| {
                value(name)
                    .and_then(|v| floats(v).first().copied())
                    .unwrap_or(0.0)
            };
            if group.name == "ConvexElems" {
                let (Some(points), Some(faces)) = (value("VertexData"), value("FaceTriData"))
                else {
                    continue;
                };
                let (points, faces) = (
                    points.get(4..).unwrap_or(&[]),
                    faces.get(4..).unwrap_or(&[]),
                );
                let vertices: Vec<[f32; 3]> = floats(points).as_chunks::<3>().0.to_vec();
                let faces: Vec<usize> = faces
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| u32::from_le_bytes(*bytes) as usize)
                    .collect();
                add_convex(&mut mesh, &vertices, faces.as_chunks::<3>().0);
                continue;
            }
            // The other elements are placed by a row-vector matrix.
            let matrix = value("TM").map(floats).filter(|m| m.len() == 16);
            let place = |v: [f32; 3]| match &matrix {
                Some(m) => std::array::from_fn(|axis| {
                    v[0] * m[axis] + v[1] * m[4 + axis] + v[2] * m[8 + axis] + m[12 + axis]
                }),
                None => v,
            };
            match group.name {
                "BoxElems" => {
                    let half = [number("X") / 2.0, number("Y") / 2.0, number("Z") / 2.0];
                    let corners: Vec<[f32; 3]> = (0..8)
                        .map(|corner| {
                            place(std::array::from_fn(|axis| {
                                if corner >> axis & 1 == 1 {
                                    half[axis]
                                } else {
                                    -half[axis]
                                }
                            }))
                        })
                        .collect();
                    let faces = [
                        [0, 1, 3],
                        [0, 3, 2],
                        [4, 5, 7],
                        [4, 7, 6],
                        [0, 1, 5],
                        [0, 5, 4],
                        [2, 3, 7],
                        [2, 7, 6],
                        [0, 2, 6],
                        [0, 6, 4],
                        [1, 3, 7],
                        [1, 7, 5],
                    ];
                    add_convex(&mut mesh, &corners, &faces);
                }
                "SphereElems" | "SphylElems" => {
                    let radius = number("Radius");
                    let half = number("Length") / 2.0;
                    let (belt, lift) = (
                        radius * std::f32::consts::FRAC_1_SQRT_2,
                        radius * std::f32::consts::FRAC_1_SQRT_2,
                    );
                    let mut rings = vec![(belt, -half - lift), (radius, -half)];
                    if half > 0.0 {
                        rings.push((radius, half));
                    }
                    rings.push((belt, half + lift));
                    add_rings(&mut mesh, 8, [-half - radius, half + radius], &rings, place);
                }
                _ => {}
            }
        }
    }
    Ok((!mesh.triangles.is_empty()).then_some(mesh))
}

/// What a mesh stops moving bodies with. Like UE3, that is its simplified body (a mesh without
/// one, such as grass or a waterfall, stops nothing) unless the mesh turns
/// `UseSimpleBoxCollision` off, then its own triangles (see [`read_triangles`]).
/// `triangles` makes them stand in for missing bodies.
fn read_mesh(
    package: &Package,
    index: usize,
    triangles: bool,
) -> io::Result<Option<CollisionMesh>> {
    let (properties, _) = package.properties(&package.exports[index])?;
    let simple = !properties.iter().any(|property| {
        property.name == "UseSimpleBoxCollision" && property.value.first() == Some(&0)
    });
    let body = properties
        .iter()
        .find(|property| property.name == "BodySetup")
        .and_then(|property| usize::try_from(object(property) - 1).ok());
    if !simple {
        return read_triangles(package, index);
    }
    let solid = body.map_or(Ok(None), |body| read_body(package, body))?;
    if solid.is_none() && triangles {
        return read_triangles(package, index);
    }
    Ok(solid)
}

/// A mesh's own triangles: the kDOP triangles over the LOD0 vertex positions.
fn read_triangles(package: &Package, index: usize) -> io::Result<Option<CollisionMesh>> {
    let export = &package.exports[index];
    let (_, native) = package.properties(export)?;
    let end = export.offset + export.size;
    let mut r = Reader::new(&package.data[..end.min(package.data.len())], native);
    r.u32()?; // leading word before the bounds
    for _ in 0..7 {
        r.f32()?; // bounds: origin, box extent, sphere radius
    }
    r.i32()?; // body setup
    for _ in 0..6 {
        r.f32()?; // kDOP root bounds
    }
    let (node_size, nodes) = (r.u32()? as usize, r.u32()? as usize);
    if node_size > 64 || node_size.saturating_mul(nodes) > end.saturating_sub(r.pos) {
        return Ok(None);
    }
    r.pos += node_size * nodes;
    let (triangle_size, count) = (r.u32()? as usize, r.u32()? as usize);
    if !(6..=16).contains(&triangle_size)
        || count == 0
        || count.saturating_mul(triangle_size) > end.saturating_sub(r.pos)
    {
        return Ok(None);
    }
    let mut triangles = Vec::with_capacity(count);
    for _ in 0..count {
        let start = r.pos;
        triangles.push([r.u16()?, r.u16()?, r.u16()?]);
        r.pos = start + triangle_size;
    }
    let needed = triangles
        .iter()
        .flatten()
        .map(|&i| usize::from(i))
        .max()
        .unwrap_or(0)
        + 1;
    // The LOD0 position buffer: stride 12, vertex count, then a bulk array of 12-byte elements
    // with the same count.
    let data = &package.data[..end.min(package.data.len())];
    let word = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let mut at = r.pos;
    while at + 16 <= data.len() {
        if word(at) == Some(12)
            && word(at + 8) == Some(12)
            && let (Some(vertices), Some(repeat)) = (word(at + 4), word(at + 12))
            && vertices == repeat
            && vertices as usize >= needed
            && at + 16 + vertices as usize * 12 <= data.len()
        {
            let mut r = Reader::new(data, at + 16);
            let mut positions = Vec::with_capacity(vertices as usize);
            for _ in 0..vertices {
                positions.push([r.f32()?, r.f32()?, r.f32()?]);
            }
            if positions.iter().flatten().all(|value| value.is_finite()) {
                return Ok(Some(CollisionMesh {
                    vertices: positions,
                    triangles,
                    invisible: false,
                }));
            }
        }
        at += 1;
    }
    Ok(None)
}

/// The matrix and translation an actor and its component place their mesh with. Brushes are
/// shifted by their pivot first.
fn place(actor: &[Property<'_>], component: &[Property<'_>]) -> ([[f32; 3]; 3], [f32; 3]) {
    let actor_frame = frame(actor, "Location", "Rotation", "DrawScale3D", "DrawScale");
    let component_frame = frame(component, "Translation", "Rotation", "Scale3D", "Scale");
    let pivot = actor
        .iter()
        .find(|property| property.name == "PrePivot")
        .and_then(vector)
        .unwrap_or_default();
    let outer = scale(rotation(actor_frame.rotation), actor_frame.scale);
    let inner = scale(rotation(component_frame.rotation), component_frame.scale);
    let shifted = apply(&outer, sub(component_frame.translation, pivot));
    (
        multiply(&outer, &inner),
        std::array::from_fn(|axis| actor_frame.translation[axis] + shifted[axis]),
    )
}

/// The collision placements of one map package, with each mesh keyed by its name and size.
/// `triangles` is for maps whose meshes come without simplified bodies.
pub fn read_package(
    file: &[u8],
    triangles: bool,
) -> io::Result<Vec<(String, CollisionMesh, Placement)>> {
    let package = Package::parse(file)?;
    let mut meshes: HashMap<usize, Option<CollisionMesh>> = HashMap::new();
    let mut out = Vec::new();
    for export in package
        .exports
        .iter()
        .filter(|export| matches!(export.class.as_str(), "StaticMeshActor" | "BlockingVolume"))
    {
        let Ok((actor, _)) = package.properties(export) else {
            continue;
        };
        // Actors without collision, volumes that stop only fliers, and the coarse far-view
        // doubles of the real meshes.
        let flag = |name: &str, set: bool| {
            actor.iter().any(|property| {
                property.name == name
                    && property.kind == "BoolProperty"
                    && property
                        .value
                        .first()
                        .is_some_and(|&value| (value != 0) == set)
            })
        };
        if flag("bCollideActors", false)
            || flag("bBlockActors", false)
            || flag("bIsSuperLowStaticMesh", true)
            || flag("bBlockOnlyFly", true)
        {
            continue;
        }
        // Blocking volumes are invisible walls, floors and ceilings: brushes with hulls.
        let volume = export.class == "BlockingVolume";
        let component_name = if volume {
            "BrushComponent"
        } else {
            "StaticMeshComponent"
        };
        let Some(component) = actor
            .iter()
            .find(|property| property.name == component_name)
            .map(object)
            .and_then(|index| usize::try_from(index - 1).ok())
            .filter(|&index| index < package.exports.len())
        else {
            continue;
        };
        let Ok((properties, _)) = package.properties(&package.exports[component]) else {
            continue;
        };
        let blocks = properties.iter().all(|property| {
            !(matches!(property.name, "CollideActors" | "BlockActors")
                && property.kind == "BoolProperty"
                && property.value.first() == Some(&0))
        });
        if volume {
            let hulls = properties
                .iter()
                .find(|property| property.name == "BrushAggGeom")
                .and_then(|property| read_geometry(&package, property.value).ok().flatten());
            if blocks && let Some(mut mesh) = hulls {
                mesh.invisible = true;
                let (matrix, translation) = place(&actor, &properties);
                let key = format!("{}@{translation:?}{matrix:?}", export.name);
                out.push((
                    key,
                    mesh,
                    Placement {
                        mesh: 0,
                        matrix,
                        translation,
                    },
                ));
            }
            continue;
        }
        let Some(mesh_index) = properties
            .iter()
            .find(|property| property.name == "StaticMesh")
            .map(object)
            .and_then(|index| usize::try_from(index - 1).ok())
            .filter(|&index| index < package.exports.len())
        else {
            continue;
        };
        if !blocks {
            continue;
        }
        let mesh = match meshes.get(&mesh_index) {
            Some(mesh) => mesh.clone(),
            None => {
                let mesh = read_mesh(&package, mesh_index, triangles).ok().flatten();
                meshes.insert(mesh_index, mesh.clone());
                mesh
            }
        };
        let Some(mut mesh) = mesh else {
            continue;
        };
        mesh.invisible = flag("bHidden", true)
            || properties.iter().any(|property| {
                property.name == "HiddenGame" && property.value.first() == Some(&1)
            });
        let (matrix, translation) = place(&actor, &properties);
        let key = format!(
            "{}:{}:{}{}",
            package.exports[mesh_index].name,
            mesh.vertices.len(),
            mesh.triangles.len(),
            if mesh.invisible { ":invisible" } else { "" }
        );
        out.push((
            key,
            mesh,
            Placement {
                mesh: 0,
                matrix,
                translation,
            },
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall() -> CollisionMesh {
        // A 200×200 wall in the local YZ plane at x = 0.
        CollisionMesh {
            vertices: vec![
                [0.0, -100.0, 0.0],
                [0.0, 100.0, 0.0],
                [0.0, 100.0, 200.0],
                [0.0, -100.0, 200.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            invisible: false,
        }
    }

    #[test]
    fn clipping_keeps_owned_triangles_and_wide_ones_that_reach_in() {
        let mut mesh = wall();
        mesh.vertices.extend([
            [-5_000.0, 0.0, 0.0],
            [5_000.0, 10.0, 0.0],
            [5_000.0, -10.0, 0.0],
        ]);
        mesh.triangles.push([4, 5, 6]);
        let place = Placement {
            mesh: 0,
            matrix: rotation([0, 0, 0]),
            translation: [1_000.0, 0.0, 0.0],
        };
        // All of it stands where everything is kept, so the shared mesh stays shared.
        let (key, _) = clip("wall", &mesh, &place, |_, _| true).unwrap();
        assert!(matches!(key, Cow::Borrowed("wall")));
        // Beyond x = 5000 only the wide triangle reaches in.
        let (key, kept) = clip("wall", &mesh, &place, |_, max| max[0] > 5_000.0).unwrap();
        assert_eq!(kept.triangles, vec![[4, 5, 6]]);
        assert_ne!(key, "wall");
        assert!(clip("wall", &mesh, &place, |_, _| false).is_none());
    }

    #[test]
    fn solids_face_outward_and_leave_no_room_inside() {
        // A capsule 40 across and 200 tall standing on the origin.
        let mut capsule = CollisionMesh {
            vertices: Vec::new(),
            triangles: Vec::new(),
            ..Default::default()
        };
        add_rings(
            &mut capsule,
            8,
            [0.0, 200.0],
            &[(14.0, 6.0), (20.0, 20.0), (20.0, 180.0), (14.0, 194.0)],
            |v| v,
        );
        // A floor well under it.
        let floor = CollisionMesh {
            vertices: vec![
                [-500.0, 500.0, -100.0],
                [500.0, 500.0, -100.0],
                [500.0, -500.0, -100.0],
                [-500.0, -500.0, -100.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            invisible: false,
        };
        let place = |mesh| Placement {
            mesh,
            matrix: rotation([0, 0, 0]),
            translation: [0.0; 3],
        };
        let collision = ContinentCollision::new(vec![capsule, floor], vec![place(0), place(1)]);
        let side = collision
            .cast([100.0, 3.0, 100.0], [0.0, 3.0, 100.0])
            .unwrap();
        assert!(side.normal[0] > 0.8, "{side:?}");
        let mut column = collision.column(3.0, 1.0);
        column.sort_by(|a, b| b.z.total_cmp(&a.z));
        assert_eq!(column.len(), 3, "{column:?}");
        assert!(column[0].facing > 0.0 && column[1].facing < 0.0 && column[2].facing > 0.0);
        assert!(column[0].solid && column[1].solid && !column[2].solid);
        // The top stands under open sky, the floor below under the capsule's underside.
        let ground = super::super::ground::Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let layers = ground.layers(3.0, 1.0);
        assert_eq!(layers.len(), 2, "{layers:?}");
        assert!(layers[0].0 > 190.0 && layers[0].1 == f32::INFINITY);
        assert!(layers[1].0 == -100.0 && layers[1].1 < 10.0);
    }

    #[test]
    fn placed_meshes_block_segments_and_report_normals() {
        // The wall turned a quarter (yaw 16384) and moved to (1000, 500, 0): it now spans x.
        let placement = Placement {
            mesh: 0,
            matrix: rotation([0, 16_384, 0]),
            translation: [1_000.0, 500.0, 0.0],
        };
        let collision = ContinentCollision::new(vec![wall()], vec![placement]);
        let hit = collision
            .cast([1_000.0, 400.0, 50.0], [1_000.0, 600.0, 50.0])
            .expect("the wall blocks the segment");
        assert!((hit.fraction - 0.5).abs() < 1e-3);
        assert!(hit.normal[1].abs() > 0.99);
        assert!(
            collision
                .cast([1_200.0, 400.0, 50.0], [1_200.0, 600.0, 50.0])
                .is_none()
        );
        let path = tempfile::tempdir().unwrap().keep().join("5.bin");
        collision.write(&path).unwrap();
        let read = ContinentCollision::read(&path).unwrap();
        assert_eq!(
            (read.meshes(), read.placements()),
            (collision.meshes(), collision.placements())
        );
    }
}
