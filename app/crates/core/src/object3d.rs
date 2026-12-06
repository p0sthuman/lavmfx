//! 3D object mapping: a slice can show a 3D mesh (an OBJ file) textured with
//! its input selection, as a projector placed at a camera would light it.
//!
//! The mesh's texture coordinates (0..1) pick from the slice's input quad
//! (so Input Source, the input quad and Flip work as for any slice). The
//! camera is the projector: it looks at the object, and its picture fills
//! the slice's output quad (the whole screen by default; moving the quad
//! corners keystones the picture afterwards).
//!
//! Projection happens on the CPU per frame; each vertex carries its depth so
//! the renderer can hide the parts of the object behind other parts and
//! interpolate the texture in perspective.

use serde::{Deserialize, Serialize};

use crate::output::{Homography, Pt, Slice, bounds};

pub type V3 = [f32; 3];

/// The projector looking at the object (world units = the OBJ's units).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub position: V3,
    pub target: V3,
    /// Vertical field of view, degrees.
    pub fov: f32,
    /// Roll around the viewing direction, degrees.
    pub roll: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 5.0],
            target: [0.0; 3],
            fov: 40.0,
            roll: 0.0,
        }
    }
}

/// A slice's 3D object: file, placement and projector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ObjectMap {
    /// OBJ file (absolute, or as picked).
    pub path: String,
    /// Object placement: position, rotation (degrees about X, Y, Z, applied
    /// in that order) and uniform scale.
    pub position: V3,
    pub rotation: V3,
    pub scale: f32,
    pub camera: Camera,
}

impl Default for ObjectMap {
    fn default() -> Self {
        Self {
            path: String::new(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: 1.0,
            camera: Camera::default(),
        }
    }
}

/// A triangle mesh ready to draw: one entry per (position, uv) pair.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh3 {
    pub positions: Vec<V3>,
    /// 0..1, v down (texture space; OBJ's v is flipped on load).
    pub uvs: Vec<Pt>,
    pub indices: Vec<u32>,
}

/// Parse a Wavefront OBJ: `v`, `vt` and `f` lines (polygons become fans;
/// negative indices count from the end; normals, groups and materials are
/// ignored). Without texture coordinates every triangle gets box-mapped
/// ones from its main axis.
pub fn parse_obj(text: &str) -> Result<Mesh3, String> {
    let mut pos: Vec<V3> = Vec::new();
    let mut tex: Vec<Pt> = Vec::new();
    // Corners: (position index, uv index or none), three per triangle.
    let mut corners: Vec<(usize, Option<usize>)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        let bad = |what: &str| format!("line {}: bad {what}", n + 1);
        match it.next() {
            Some("v") => {
                let v: Vec<f32> = it
                    .take(3)
                    .map(|s| s.parse().map_err(|_| bad("vertex")))
                    .collect::<Result<_, _>>()?;
                if v.len() < 3 {
                    return Err(bad("vertex"));
                }
                pos.push([v[0], v[1], v[2]]);
            }
            Some("vt") => {
                let v: Vec<f32> = it
                    .take(2)
                    .map(|s| s.parse().map_err(|_| bad("texture coordinate")))
                    .collect::<Result<_, _>>()?;
                let u = v.first().copied().ok_or_else(|| bad("texture coordinate"))?;
                tex.push([u, 1.0 - v.get(1).copied().unwrap_or(0.0)]);
            }
            Some("f") => {
                let resolve = |s: &str, len: usize| -> Result<usize, String> {
                    let i: i64 = s.parse().map_err(|_| bad("face"))?;
                    let k = if i < 0 { len as i64 + i } else { i - 1 };
                    if k < 0 || k as usize >= len {
                        return Err(format!("line {}: index {i} out of range", n + 1));
                    }
                    Ok(k as usize)
                };
                let mut poly = Vec::new();
                for c in it {
                    let mut p = c.split('/');
                    let v = resolve(p.next().unwrap_or(""), pos.len())?;
                    let t = match p.next() {
                        Some(s) if !s.is_empty() => Some(resolve(s, tex.len())?),
                        _ => None,
                    };
                    poly.push((v, t));
                }
                if poly.len() < 3 {
                    return Err(bad("face"));
                }
                for k in 1..poly.len() - 1 {
                    corners.extend([poly[0], poly[k], poly[k + 1]]);
                }
            }
            _ => {}
        }
    }
    if corners.is_empty() {
        return Err("no faces".into());
    }
    let (lo, hi) = bounds3(&pos);
    let mut m = Mesh3::default();
    let mut seen = std::collections::HashMap::new();
    for tri in corners.chunks(3) {
        let all_uv = tri.iter().all(|c| c.1.is_some());
        let boxed = if all_uv {
            None
        } else {
            Some(box_axes(tri.iter().map(|c| pos[c.0])))
        };
        for &(v, t) in tri {
            match (t, boxed) {
                (Some(t), None) => {
                    let id = *seen.entry((v, t)).or_insert_with(|| {
                        m.positions.push(pos[v]);
                        m.uvs.push(tex[t]);
                        m.positions.len() as u32 - 1
                    });
                    m.indices.push(id);
                }
                (_, ax) => {
                    let (a, b, flip) = ax.unwrap_or((0, 1, false));
                    let p = pos[v];
                    let f = |k: usize| (p[k] - lo[k]) / (hi[k] - lo[k]).max(1e-6);
                    let u = if flip { 1.0 - f(a) } else { f(a) };
                    m.positions.push(p);
                    m.uvs.push([u, 1.0 - f(b)]);
                    m.indices.push(m.positions.len() as u32 - 1);
                }
            }
        }
    }
    Ok(m)
}

/// Box mapping for a triangle: the two axes across its main normal
/// direction (u axis, v axis, mirror u so the face doesn't read backwards).
fn box_axes(p: impl Iterator<Item = V3>) -> (usize, usize, bool) {
    let p: Vec<V3> = p.collect();
    let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
    let a = n.map(f32::abs);
    if a[1] >= a[0] && a[1] >= a[2] {
        (0, 2, n[1] < 0.0)
    } else if a[0] >= a[2] {
        (2, 1, n[0] > 0.0)
    } else {
        (0, 1, n[2] < 0.0)
    }
}

pub fn bounds3(p: &[V3]) -> (V3, V3) {
    p.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| {
        (
            [lo[0].min(v[0]), lo[1].min(v[1]), lo[2].min(v[2])],
            [hi[0].max(v[0]), hi[1].max(v[1]), hi[2].max(v[2])],
        )
    })
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l < 1e-12 { [0.0, 0.0, 0.0] } else { a.map(|v| v / l) }
}

impl ObjectMap {
    /// Object space → world: scale, rotate X then Y then Z, move.
    pub fn to_world(&self, p: V3) -> V3 {
        let p = p.map(|v| v * self.scale);
        let [rx, ry, rz] = self.rotation.map(f32::to_radians);
        let (s, c) = rx.sin_cos();
        let p = [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c];
        let (s, c) = ry.sin_cos();
        let p = [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
        let (s, c) = rz.sin_cos();
        let p = [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
        [
            p[0] + self.position[0],
            p[1] + self.position[1],
            p[2] + self.position[2],
        ]
    }

    /// Place the camera in front of the object (looking down −Z) so all of it
    /// fits a picture of this aspect (width / height).
    pub fn frame(&mut self, mesh: &Mesh3, aspect: f32) {
        let world: Vec<V3> = mesh.positions.iter().map(|p| self.to_world(*p)).collect();
        if world.is_empty() {
            return;
        }
        let (lo, hi) = bounds3(&world);
        let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
        let r = world
            .iter()
            .map(|p| dot(sub(*p, c), sub(*p, c)))
            .fold(0.0, f32::max)
            .sqrt()
            .max(1e-3);
        let half = (self.camera.fov.clamp(1.0, 170.0) * 0.5).to_radians();
        let half = half.min((half.tan() * aspect.max(0.05)).atan());
        let d = r / half.sin() * 1.02;
        self.camera.target = c;
        self.camera.position = [c[0], c[1], c[2] + d];
        self.camera.roll = 0.0;
    }
}

impl Camera {
    /// World point → (picture point 0..1, y down; depth along the view).
    /// `None` when the camera has no direction.
    pub fn project(&self, p: V3, aspect: f32) -> Option<(Pt, f32)> {
        let f = norm(sub(self.target, self.position));
        if f == [0.0; 3] {
            return None;
        }
        let world_up = if f[1].abs() > 0.999 {
            [0.0, 0.0, -1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let r0 = norm(cross(f, world_up));
        let u0 = cross(r0, f);
        let (s, c) = self.roll.to_radians().sin_cos();
        let r = [r0[0] * c + u0[0] * s, r0[1] * c + u0[1] * s, r0[2] * c + u0[2] * s];
        let u = cross(r, f);
        let q = sub(p, self.position);
        let (x, y, d) = (dot(q, r), dot(q, u), dot(q, f));
        let t = (self.fov.clamp(1.0, 170.0) * 0.5).to_radians().tan();
        let dd = if d.abs() < 1e-9 { 1e-9 } else { d };
        Some((
            [0.5 + x / (dd * t * aspect.max(1e-3)) * 0.5, 0.5 - y / (dd * t) * 0.5],
            d,
        ))
    }
}

/// One projected vertex of an object slice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectVertex {
    /// Screen pixels.
    pub pos: Pt,
    /// Composition texture 0..1.
    pub uv: Pt,
    /// The mesh's own texture coordinate (slice space).
    pub local: Pt,
    /// Depth 0..1 (near..far, perspective) and the perspective divisor
    /// (camera depth × the output quad's own perspective).
    pub depth: [f32; 2],
}

impl Slice {
    /// The object projected onto the screen: vertices and triangles.
    /// Triangles reaching behind the camera are left out.
    pub fn object_mesh(&self, map: &ObjectMap, mesh: &Mesh3, comp: (u32, u32)) -> (Vec<ObjectVertex>, Vec<u32>) {
        let (lo, hi) = bounds(&self.output);
        let aspect = (hi[0] - lo[0]).max(1.0) / (hi[1] - lo[1]).max(1.0);
        let h = Homography::square_to_quad(&self.output);
        let proj: Vec<Option<(Pt, f32)>> = mesh
            .positions
            .iter()
            .map(|p| map.camera.project(map.to_world(*p), aspect))
            .collect();
        // Depth range from what is in front of the camera.
        let (mut near, mut far) = (f32::MAX, 0.0f32);
        for (_, d) in proj.iter().flatten() {
            if *d > 0.0 {
                near = near.min(*d);
                far = far.max(*d);
            }
        }
        if far <= 0.0 {
            return (Vec::new(), Vec::new());
        }
        let near = near * 0.5;
        let far = (far * 1.5).max(near * 1.001);
        let min_d = near.max(far * 1e-5);
        let mut v = Vec::with_capacity(mesh.positions.len());
        for (k, pr) in proj.iter().enumerate() {
            let (s, d) = pr.unwrap_or(([0.0; 2], 0.0));
            let m = &h.0;
            let hw = (m[6] * s[0] + m[7] * s[1] + m[8]).abs().max(1e-6);
            let uvm = mesh.uvs.get(k).copied().unwrap_or([0.0; 2]);
            let dd = d.max(min_d);
            v.push(ObjectVertex {
                pos: h.apply(s),
                uv: self.map_in(uvm[0], uvm[1], comp),
                local: uvm,
                depth: [(far * (dd - near) / (dd * (far - near))).clamp(0.0, 1.0), d * hw],
            });
        }
        let idx = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| {
                t.iter()
                    .all(|&i| proj.get(i as usize).copied().flatten().is_some_and(|p| p.1 > min_d))
            })
            .flatten()
            .copied()
            .collect();
        (v, idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "\
# unit cube, no uvs
v -1 -1 -1
v 1 -1 -1
v 1 1 -1
v -1 1 -1
v -1 -1 1
v 1 -1 1
v 1 1 1
v -1 1 1
f 5 6 7 8
f 2 1 4 3
f 1 5 8 4
f 6 2 3 7
f 8 7 3 4
f 1 2 6 5
";

    fn close(a: Pt, b: Pt) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn parses_quads_with_uvs_and_negative_indices() {
        let m = parse_obj(
            "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nf -4/-4/1 -3/-3/1 -2/-2/1 -1/-1/1\n",
        )
        .unwrap();
        assert_eq!(m.indices.len(), 6, "quad → two triangles");
        assert_eq!(m.positions.len(), 4, "shared corners stay shared");
        // OBJ v is up; texture v is down.
        assert!(close(m.uvs[0], [0.0, 1.0]));
        assert!(close(m.uvs[2], [1.0, 0.0]));
    }

    #[test]
    fn rejects_bad_files() {
        assert!(parse_obj("v 0 0 0\n").is_err(), "no faces");
        assert!(
            parse_obj("v 0 0 0\nv 1 0 0\nf 1 2 3\n")
                .unwrap_err()
                .contains("out of range")
        );
        assert!(parse_obj("v 0 x 0\n").is_err());
    }

    #[test]
    fn box_maps_without_uvs() {
        let m = parse_obj(CUBE).unwrap();
        assert_eq!(m.indices.len(), 36);
        // The front face (z = +1) spans the whole texture, upright.
        let front: Vec<Pt> = (0..6).map(|k| m.uvs[m.indices[k] as usize]).collect();
        assert!(front.iter().any(|p| close(*p, [0.0, 1.0])), "bottom left: {front:?}");
        assert!(front.iter().any(|p| close(*p, [1.0, 0.0])), "top right: {front:?}");
        assert!(
            m.uvs
                .iter()
                .all(|p| (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]))
        );
    }

    #[test]
    fn camera_projects_centre_and_edges() {
        let cam = Camera {
            position: [0.0, 0.0, 10.0],
            target: [0.0; 3],
            fov: 90.0,
            roll: 0.0,
        };
        let (c, d) = cam.project([0.0, 0.0, 0.0], 1.0).unwrap();
        assert!(close(c, [0.5, 0.5]) && (d - 10.0).abs() < 1e-4);
        // fov 90 at distance 10: y = 10 is the top edge, x = 10 the right edge.
        assert!(close(cam.project([0.0, 10.0, 0.0], 1.0).unwrap().0, [0.5, 0.0]));
        assert!(close(cam.project([10.0, 0.0, 0.0], 1.0).unwrap().0, [1.0, 0.5]));
        // A wide picture: x = 20 is the edge at aspect 2.
        assert!(close(cam.project([20.0, 0.0, 0.0], 2.0).unwrap().0, [1.0, 0.5]));
        // Roll 90°: up in the world goes to the right of the picture.
        let rolled = Camera { roll: 90.0, ..cam };
        assert!(close(rolled.project([0.0, 10.0, 0.0], 1.0).unwrap().0, [1.0, 0.5]));
        assert!(
            Camera {
                target: cam.position,
                ..cam
            }
            .project([0.0; 3], 1.0)
            .is_none()
        );
    }

    #[test]
    fn transform_order() {
        let m = ObjectMap {
            position: [1.0, 0.0, 0.0],
            rotation: [0.0, 90.0, 0.0],
            scale: 2.0,
            ..Default::default()
        };
        // (1,0,0) ×2 → (2,0,0), Y 90° → (0,0,−2), + (1,0,0).
        let w = m.to_world([1.0, 0.0, 0.0]);
        assert!(
            (w[0] - 1.0).abs() < 1e-5 && w[1].abs() < 1e-5 && (w[2] + 2.0).abs() < 1e-5,
            "{w:?}"
        );
    }

    #[test]
    fn frame_fits_the_object() {
        let mesh = parse_obj(CUBE).unwrap();
        let mut map = ObjectMap {
            position: [5.0, 2.0, 0.0],
            ..Default::default()
        };
        map.frame(&mesh, 16.0 / 9.0);
        assert_eq!(map.camera.target, [5.0, 2.0, 0.0]);
        for p in &mesh.positions {
            let (s, d) = map.camera.project(map.to_world(*p), 16.0 / 9.0).unwrap();
            assert!(d > 0.0);
            assert!((0.0..=1.0).contains(&s[0]) && (0.0..=1.0).contains(&s[1]), "{s:?}");
        }
    }

    #[test]
    fn object_mesh_lands_in_the_output_quad() {
        let mesh = parse_obj(CUBE).unwrap();
        let mut map = ObjectMap::default();
        map.frame(&mesh, 2.0);
        let sl = Slice::new(1, "Object", (1920, 1080), (200, 100));
        let (v, idx) = sl.object_mesh(&map, &mesh, (1920, 1080));
        assert_eq!(v.len(), mesh.positions.len());
        assert_eq!(idx.len(), 36);
        for p in &v {
            assert!(
                (0.0..=200.0).contains(&p.pos[0]) && (0.0..=100.0).contains(&p.pos[1]),
                "{:?}",
                p.pos
            );
            assert!((0.0..=1.0).contains(&p.depth[0]) && p.depth[1] > 0.0);
        }
        // Front corners are nearer than back corners.
        let z = |x: V3| {
            let k = mesh.positions.iter().position(|p| *p == x).unwrap();
            v[k].depth[0]
        };
        assert!(z([1.0, 1.0, 1.0]) < z([1.0, 1.0, -1.0]));
        // Texture coordinates go through the input quad: the right half of
        // the composition.
        let mut sl2 = sl.clone();
        sl2.input = crate::output::rect(960.0, 0.0, 960.0, 1080.0);
        let (v2, _) = sl2.object_mesh(&map, &mesh, (1920, 1080));
        assert!(v2.iter().all(|p| p.uv[0] >= 0.5 - 1e-4));
        // Behind the camera: nothing drawn.
        map.camera.position = [0.0, 0.0, -20.0];
        map.camera.target = [0.0, 0.0, -40.0];
        assert!(sl.object_mesh(&map, &mesh, (1920, 1080)).1.is_empty());
    }
}
