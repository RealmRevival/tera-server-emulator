// SPDX-License-Identifier: AGPL-3.0-only
//! Static-mesh collision of the client's map packages: each `StaticMeshActor` places a
//! `StaticMesh` whose compact kDOP tree lists its collision triangles over the LOD0 vertex
//! positions. A continent stores each mesh once and its placements; queries walk a grid of
//! placements and a bounding-volume tree per mesh.

use std::{collections::HashMap, fs, io, path::Path};

use super::package::{Package, Property, Reader};

const MAGIC: &[u8; 4] = b"COL1";
/// Placement grid cell (world units).
const CELL: f32 = 1_024.0;
/// Triangles per tree leaf.
const LEAF: usize = 8;

/// One mesh's collision triangles in its own space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollisionMesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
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
    /// Inverse matrices and world bounds of the placements.
    inverses: Vec<[[f32; 3]; 3]>,
    bounds: Vec<([f32; 3], [f32; 3])>,
    grid: HashMap<(i32, i32), Vec<u32>>,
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

    /// The nearest crossing of the segment with the mesh: fraction and local normal.
    fn cast(
        &self,
        mesh: &CollisionMesh,
        origin: [f32; 3],
        direction: [f32; 3],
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
                    best = Some((t, cross(sub(b, a), sub(c, a))));
                }
            }
        }
        best
    }
}

impl ContinentCollision {
    pub fn new(meshes: Vec<CollisionMesh>, placements: Vec<Placement>) -> Self {
        let trees = meshes.iter().map(MeshTree::build).collect();
        let mut collision = Self {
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
        self.grid.clear();
        for (index, placement) in self.placements.iter().enumerate() {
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
            if mesh.vertices.is_empty() {
                continue;
            }
            let cell = |value: f32| (value / CELL).floor() as i32;
            for cx in cell(min[0])..=cell(max[0]) {
                for cy in cell(min[1])..=cell(max[1]) {
                    self.grid.entry((cx, cy)).or_default().push(index as u32);
                }
            }
        }
    }

    /// Whether a placed mesh's bounds cover `(x, y)`.
    pub fn covers(&self, x: f32, y: f32) -> bool {
        let cell = |value: f32| (value / CELL).floor() as i32;
        self.grid
            .get(&(cell(x), cell(y)))
            .into_iter()
            .flatten()
            .any(|&index| {
                let (min, max) = self.bounds[index as usize];
                (min[0]..=max[0]).contains(&x) && (min[1]..=max[1]).contains(&y)
            })
    }

    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    pub fn meshes(&self) -> &[CollisionMesh] {
        &self.meshes
    }

    /// The first surface the segment `from → to` crosses.
    pub fn cast(&self, from: [f32; 3], to: [f32; 3]) -> Option<Hit> {
        let direction = sub(to, from);
        let cell = |value: f32| (value / CELL).floor() as i32;
        let (x0, x1) = (cell(from[0].min(to[0])), cell(from[0].max(to[0])));
        let (y0, y1) = (cell(from[1].min(to[1])), cell(from[1].max(to[1])));
        let mut seen = std::collections::HashSet::new();
        let mut best: Option<Hit> = None;
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                for &index in self.grid.get(&(cx, cy)).into_iter().flatten() {
                    if !seen.insert(index) {
                        continue;
                    }
                    let (min, max) = self.bounds[index as usize];
                    if !segment_box(from, direction, min, max) {
                        continue;
                    }
                    let placement = &self.placements[index as usize];
                    let inverse = &self.inverses[index as usize];
                    let origin = apply(inverse, sub(from, placement.translation));
                    let local = apply(inverse, direction);
                    let mesh = &self.meshes[placement.mesh as usize];
                    if let Some((fraction, normal)) =
                        self.trees[placement.mesh as usize].cast(mesh, origin, local)
                        && best.is_none_or(|known| fraction < known.fraction)
                    {
                        // Normals transform with the inverse transpose.
                        let world = [
                            dot([inverse[0][0], inverse[1][0], inverse[2][0]], normal),
                            dot([inverse[0][1], inverse[1][1], inverse[2][1]], normal),
                            dot([inverse[0][2], inverse[1][2], inverse[2][2]], normal),
                        ];
                        let length = dot(world, world).sqrt().max(1e-9);
                        best = Some(Hit {
                            fraction,
                            normal: world.map(|value| value / length),
                        });
                    }
                }
            }
        }
        best
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.meshes.len() as u32).to_le_bytes());
        for mesh in &self.meshes {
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
        fs::write(path, out)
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

/// A mesh's collision: the kDOP triangles over the LOD0 vertex positions.
fn read_mesh(package: &Package, index: usize) -> io::Result<Option<CollisionMesh>> {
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
                }));
            }
        }
        at += 1;
    }
    Ok(None)
}

/// The collision placements of one map package, with each mesh keyed by its name and size.
pub fn read_package(file: &[u8]) -> io::Result<Vec<(String, CollisionMesh, Placement)>> {
    let package = Package::parse(file)?;
    let mut meshes: HashMap<usize, Option<CollisionMesh>> = HashMap::new();
    let mut out = Vec::new();
    for export in package
        .exports
        .iter()
        .filter(|export| export.class == "StaticMeshActor")
    {
        let Ok((actor, _)) = package.properties(export) else {
            continue;
        };
        let Some(component) = actor
            .iter()
            .find(|property| property.name == "StaticMeshComponent")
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
                let mesh = read_mesh(&package, mesh_index).ok().flatten();
                meshes.insert(mesh_index, mesh.clone());
                mesh
            }
        };
        let Some(mesh) = mesh else {
            continue;
        };
        let actor_frame = frame(&actor, "Location", "Rotation", "DrawScale3D", "DrawScale");
        let component_frame = frame(&properties, "Translation", "Rotation", "Scale3D", "Scale");
        let outer = scale(rotation(actor_frame.rotation), actor_frame.scale);
        let inner = scale(rotation(component_frame.rotation), component_frame.scale);
        let matrix = multiply(&outer, &inner);
        let shifted = apply(&outer, component_frame.translation);
        let translation = std::array::from_fn(|axis| actor_frame.translation[axis] + shifted[axis]);
        let key = format!(
            "{}:{}:{}",
            package.exports[mesh_index].name,
            mesh.vertices.len(),
            mesh.triangles.len()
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
        }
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
