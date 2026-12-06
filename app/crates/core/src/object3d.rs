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
    /// Calibration points: mesh points and where they show on the screen.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<CalPoint>,
    /// Solved projection (object space → output-quad picture 0..1, as a
    /// row-major 3 × 4 matrix). While set it replaces the placement and
    /// camera above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<[f64; 12]>,
}

/// One calibration pair: a point on the mesh (object space) and the screen
/// pixel where the real object's point is lit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CalPoint {
    pub object: V3,
    pub screen: Pt,
}

/// Fewest calibration points for [`ObjectMap::calibrate`].
pub const MIN_POINTS: usize = 6;

impl Default for ObjectMap {
    fn default() -> Self {
        Self {
            path: String::new(),
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: 1.0,
            camera: Camera::default(),
            points: Vec::new(),
            projection: None,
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

/// A solved projection applied to an object point: (picture point, depth).
/// The depth's scale is arbitrary; it is positive in front of the projector.
pub fn apply_projection(m: &[f64; 12], p: V3) -> Option<(Pt, f32)> {
    let x = [p[0] as f64, p[1] as f64, p[2] as f64, 1.0];
    let row = |r: usize| (0..4).map(|k| m[r * 4 + k] * x[k]).sum::<f64>();
    let w = row(2);
    let ww = if w.abs() < 1e-12 { 1e-12 } else { w };
    Some(([(row(0) / ww) as f32, (row(1) / ww) as f32], w as f32))
}

/// Eigen decomposition of a symmetric n × n matrix (row-major) by Jacobi
/// rotations: (eigenvalues, eigenvectors as columns of a row-major matrix).
fn sym_eigen(a: &[f64], n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut a = a.to_vec();
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    for _sweep in 0..100 {
        let off: f64 = (0..n)
            .flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j)))
            .map(|(i, j)| a[i * n + j] * a[i * n + j])
            .sum();
        let scale: f64 = (0..n).map(|i| a[i * n + i] * a[i * n + i]).sum::<f64>().max(1e-300);
        if off <= 1e-30 * scale {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = a[p * n + q];
                if apq.abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k * n + p], a[k * n + q]);
                    a[k * n + p] = c * akp - s * akq;
                    a[k * n + q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p * n + k], a[q * n + k]);
                    a[p * n + k] = c * apk - s * aqk;
                    a[q * n + k] = s * apk + c * aqk;
                }
                for k in 0..n {
                    let (vkp, vkq) = (v[k * n + p], v[k * n + q]);
                    v[k * n + p] = c * vkp - s * vkq;
                    v[k * n + q] = s * vkp + c * vkq;
                }
            }
        }
    }
    ((0..n).map(|i| a[i * n + i]).collect(), v)
}

/// Solve the 3 × 4 projection taking `object` points to `image` points
/// (normalised direct linear transform; at least [`MIN_POINTS`] pairs, not
/// all on one plane). The result puts the points in front (positive depth).
pub fn solve_projection(object: &[V3], image: &[Pt]) -> Result<[f64; 12], String> {
    let n = object.len().min(image.len());
    if n < MIN_POINTS {
        return Err(format!("needs {MIN_POINTS} points or more ({n} so far)"));
    }
    let mut distinct: Vec<V3> = object[..n].to_vec();
    distinct.sort_by(|a, b| {
        a.iter()
            .zip(b)
            .map(|(x, y)| x.total_cmp(y))
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    distinct.dedup();
    if distinct.len() < MIN_POINTS {
        return Err(format!(
            "needs {MIN_POINTS} different mesh points or more ({} so far)",
            distinct.len()
        ));
    }
    let obj: Vec<[f64; 3]> = object[..n].iter().map(|p| p.map(f64::from)).collect();
    let img: Vec<[f64; 2]> = image[..n].iter().map(|p| p.map(f64::from)).collect();
    // Normalise: centroid to 0, mean distance √3 (object) / √2 (image).
    let c3 = (0..3)
        .map(|k| obj.iter().map(|p| p[k]).sum::<f64>() / n as f64)
        .collect::<Vec<_>>();
    let c2 = (0..2)
        .map(|k| img.iter().map(|p| p[k]).sum::<f64>() / n as f64)
        .collect::<Vec<_>>();
    let d3 = obj
        .iter()
        .map(|p| ((p[0] - c3[0]).powi(2) + (p[1] - c3[1]).powi(2) + (p[2] - c3[2]).powi(2)).sqrt())
        .sum::<f64>()
        / n as f64;
    let d2 = img
        .iter()
        .map(|p| ((p[0] - c2[0]).powi(2) + (p[1] - c2[1]).powi(2)).sqrt())
        .sum::<f64>()
        / n as f64;
    if d3 < 1e-12 || d2 < 1e-12 {
        return Err("the points are all in one place".into());
    }
    let (s3, s2) = (3f64.sqrt() / d3, 2f64.sqrt() / d2);
    let on = |p: &[f64; 3]| [(p[0] - c3[0]) * s3, (p[1] - c3[1]) * s3, (p[2] - c3[2]) * s3];
    let im = |p: &[f64; 2]| [(p[0] - c2[0]) * s2, (p[1] - c2[1]) * s2];
    // Points on one plane can't fix a projector: check the spread.
    let mut cov = [0.0; 9];
    for p in &obj {
        let q = on(p);
        for i in 0..3 {
            for j in 0..3 {
                cov[i * 3 + j] += q[i] * q[j];
            }
        }
    }
    let (ev, _) = sym_eigen(&cov, 3);
    let (lo, hi) = ev.iter().fold((f64::MAX, 0.0f64), |(l, h), e| (l.min(*e), h.max(*e)));
    if lo < 1e-6 * hi {
        return Err("the points are all on one plane: add points off it".into());
    }
    // AᵀA of the DLT system, then its eigenvector of the smallest eigenvalue.
    let mut ata = [0.0; 144];
    for (p, q) in obj.iter().zip(&img) {
        let x = on(p);
        let u = im(q);
        let xh = [x[0], x[1], x[2], 1.0];
        let mut r1 = [0.0; 12];
        let mut r2 = [0.0; 12];
        for k in 0..4 {
            r1[k] = xh[k];
            r1[8 + k] = -u[0] * xh[k];
            r2[4 + k] = xh[k];
            r2[8 + k] = -u[1] * xh[k];
        }
        for r in [r1, r2] {
            for i in 0..12 {
                for j in 0..12 {
                    ata[i * 12 + j] += r[i] * r[j];
                }
            }
        }
    }
    let (ev, vecs) = sym_eigen(&ata, 12);
    let mut order: Vec<usize> = (0..12).collect();
    order.sort_by(|&a, &b| ev[a].total_cmp(&ev[b]));
    let k = order[0];
    // A second (near) zero: more than one projector fits the points.
    let top = ev[order[11]].max(1e-300);
    if ev[order[1]] < 1e-10 * top {
        return Err("the points don't pin the projector down: add points in other places on the object".into());
    }
    let pn: Vec<f64> = (0..12).map(|i| vecs[i * 12 + k]).collect();
    // Undo the normalisation: P = T⁻¹ · Pn · U.
    let u = [
        [s3, 0.0, 0.0, -s3 * c3[0]],
        [0.0, s3, 0.0, -s3 * c3[1]],
        [0.0, 0.0, s3, -s3 * c3[2]],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let tinv = [[1.0 / s2, 0.0, c2[0]], [0.0, 1.0 / s2, c2[1]], [0.0, 0.0, 1.0]];
    let mut pu = [[0.0; 4]; 3];
    for (r, row) in pu.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| pn[r * 4 + k] * u[k][c]).sum();
        }
    }
    let mut m = [0.0; 12];
    for r in 0..3 {
        for c in 0..4 {
            m[r * 4 + c] = (0..3).map(|k| tinv[r][k] * pu[k][c]).sum();
        }
    }
    // Depth positive in front; scale so the depth row has unit direction.
    let front = obj
        .iter()
        .filter(|p| m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11] > 0.0)
        .count();
    let sign = if front * 2 >= n { 1.0 } else { -1.0 };
    let norm = (m[8] * m[8] + m[9] * m[9] + m[10] * m[10]).sqrt().max(1e-300);
    Ok(m.map(|v| v * sign / norm))
}

impl ObjectMap {
    /// Solve the projection from the calibration points (screen pixels go
    /// through this slice's output quad). Gives the RMS reprojection error in
    /// screen pixels; on failure the projection is left as it was.
    pub fn calibrate(&mut self, output: &[Pt; 4]) -> Result<f32, String> {
        let h = Homography::square_to_quad(output);
        let inv = h.inverse().ok_or("the output quad is flat")?;
        let object: Vec<V3> = self.points.iter().map(|p| p.object).collect();
        let image: Vec<Pt> = self.points.iter().map(|p| inv.apply(p.screen)).collect();
        let m = solve_projection(&object, &image)?;
        let mut sum = 0.0;
        for p in &self.points {
            let (s, _) = apply_projection(&m, p.object).unwrap_or(([0.0; 2], 0.0));
            let q = h.apply(s);
            sum += (q[0] - p.screen[0]).powi(2) + (q[1] - p.screen[1]).powi(2);
        }
        self.projection = Some(m);
        Ok((sum / self.points.len().max(1) as f32).sqrt())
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
            .map(|p| match &map.projection {
                Some(m) => apply_projection(m, *p),
                None => map.camera.project(map.to_world(*p), aspect),
            })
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

    /// A projector with lens shift and a non-square picture, as a matrix.
    fn synthetic(cam: &Camera, aspect: f32, shift: Pt) -> impl Fn(V3) -> Pt {
        let cam = *cam;
        move |p| {
            let (s, _) = cam.project(p, aspect).unwrap();
            [s[0] + shift[0], s[1] + shift[1]]
        }
    }

    fn cloud() -> Vec<V3> {
        // Corners of two boxes plus a few odd points: not on one plane.
        let mut v = Vec::new();
        for k in 0..8 {
            v.push([
                if k & 1 == 0 { -1.0 } else { 1.0 },
                if k & 2 == 0 { -1.0 } else { 1.0 },
                if k & 4 == 0 { -1.0 } else { 1.0 },
            ]);
        }
        v.extend([[0.3, 1.5, 0.2], [-0.7, 0.2, 0.9], [0.5, -0.4, -0.6]]);
        v
    }

    #[test]
    fn solves_a_synthetic_projector() {
        let cam = Camera {
            position: [3.0, 2.0, 8.0],
            target: [0.2, -0.3, 0.0],
            fov: 32.0,
            roll: 4.0,
        };
        let f = synthetic(&cam, 16.0 / 9.0, [0.0, -0.25]);
        let pts = cloud();
        let img: Vec<Pt> = pts.iter().map(|p| f(*p)).collect();
        let m = solve_projection(&pts[..7], &img[..7]).unwrap();
        // Every point, also those not used, lands where the camera puts it.
        for (p, q) in pts.iter().zip(&img) {
            let (s, d) = apply_projection(&m, *p).unwrap();
            assert!(d > 0.0, "in front");
            assert!(
                (s[0] - q[0]).abs() < 1e-4 && (s[1] - q[1]).abs() < 1e-4,
                "{s:?} vs {q:?}"
            );
        }
        // Depth follows distance from the projector.
        let near = apply_projection(&m, [1.0, 1.0, 1.0]).unwrap().1;
        let far = apply_projection(&m, [-1.0, -1.0, -1.0]).unwrap().1;
        assert!(near < far);
    }

    #[test]
    fn noisy_points_still_solve() {
        let cam = Camera {
            position: [-4.0, 1.0, 6.0],
            target: [0.0; 3],
            fov: 45.0,
            roll: 0.0,
        };
        let f = synthetic(&cam, 1.6, [0.0; 2]);
        let pts = cloud();
        // ±1 px of a 1920 px picture.
        let img: Vec<Pt> = pts
            .iter()
            .enumerate()
            .map(|(k, p)| {
                let q = f(*p);
                let e = if k % 2 == 0 { 0.5 / 1920.0 } else { -0.5 / 1920.0 };
                [q[0] + e, q[1] - e]
            })
            .collect();
        let m = solve_projection(&pts, &img).unwrap();
        let s = apply_projection(&m, [0.0, 0.0, 0.0]).unwrap().0;
        let q = f([0.0, 0.0, 0.0]);
        assert!((s[0] - q[0]).abs() * 1920.0 < 2.0 && (s[1] - q[1]).abs() * 1080.0 < 2.0);
    }

    #[test]
    fn refuses_too_few_or_flat_points() {
        let pts = cloud();
        let img: Vec<Pt> = pts.iter().map(|p| [p[0], p[1]]).collect();
        assert!(solve_projection(&pts[..5], &img[..5]).unwrap_err().contains("6 points"));
        let flat: Vec<V3> = (0..8).map(|k| [k as f32, (k * k % 5) as f32, 0.0]).collect();
        let fi: Vec<Pt> = flat.iter().map(|p| [p[0], p[1]]).collect();
        assert!(solve_projection(&flat, &fi).unwrap_err().contains("one plane"));
        assert!(solve_projection(&[[1.0; 3]; 6], &[[0.0; 2]; 6]).is_err());
        // Five different points (one picked twice) aren't enough.
        let mut dup = pts[..6].to_vec();
        dup[5] = dup[0];
        let di: Vec<Pt> = dup.iter().map(|p| [p[0] * 0.1 + 0.5, p[1] * 0.1 + 0.5]).collect();
        assert!(solve_projection(&dup, &di).unwrap_err().contains("different"));
        // Four on a plane + two on a line through the projector: no unique fit.
        let line = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 2.0],
        ];
        let cam = Camera::default();
        let li: Vec<Pt> = line.iter().map(|p| cam.project(*p, 1.0).unwrap().0).collect();
        assert!(solve_projection(&line, &li).is_err());
    }

    #[test]
    fn calibrate_uses_the_output_quad_and_drives_the_mesh() {
        let mesh = parse_obj(CUBE).unwrap();
        let cam = Camera {
            position: [2.0, 3.0, 7.0],
            target: [0.0; 3],
            fov: 35.0,
            roll: 0.0,
        };
        let sl = Slice::new(1, "Object", (1920, 1080), (1920, 1080));
        let truth = ObjectMap {
            camera: cam,
            ..Default::default()
        };
        let (want, _) = sl.object_mesh(&truth, &mesh, (1920, 1080));
        // Pick the screen positions of the cloud as a user would.
        let f = synthetic(&cam, 16.0 / 9.0, [0.0; 2]);
        let mut map = ObjectMap {
            // A wrong camera: the calibration takes over.
            camera: Camera::default(),
            points: cloud()
                .iter()
                .map(|p| {
                    let s = f(*p);
                    CalPoint {
                        object: *p,
                        screen: [s[0] * 1920.0, s[1] * 1080.0],
                    }
                })
                .collect(),
            ..Default::default()
        };
        let rms = map.calibrate(&sl.output).unwrap();
        assert!(rms < 0.01, "rms {rms}");
        let (got, idx) = sl.object_mesh(&map, &mesh, (1920, 1080));
        assert_eq!(idx.len(), 36);
        for (a, b) in got.iter().zip(&want) {
            assert!((a.pos[0] - b.pos[0]).abs() < 0.05 && (a.pos[1] - b.pos[1]).abs() < 0.05);
            assert!((a.depth[0] - b.depth[0]).abs() < 1e-3, "{:?} {:?}", a.depth, b.depth);
        }
        // Too few points: an error, the projection stays.
        map.points.truncate(3);
        assert!(map.calibrate(&sl.output).is_err());
        assert!(map.projection.is_some());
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
