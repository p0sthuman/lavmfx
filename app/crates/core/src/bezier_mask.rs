//! Bezier masks of a slice: curved shapes on its input (composition
//! pixels), several per slice, each adding to or cutting from what shows,
//! with a soft edge (feather) in screen pixels.
//!
//! On the screen a mask becomes a mesh with a coverage value per vertex:
//! the shape itself at 1, and a ring around it fading to 0 over the feather
//! width (the feather grows outward from the drawn outline).

use serde::{Deserialize, Serialize};

use crate::output::{Pt, triangulate};

/// How a mask combines with the ones before it. When the first mask
/// subtracts, the slice starts fully shown (one Subtract mask = an inverted mask).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MaskMode {
    #[default]
    Add,
    Subtract,
}

/// An anchor with its two handles (offsets from the anchor; zero = a corner).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BezierPoint {
    pub at: Pt,
    /// Handle towards the previous anchor.
    pub hin: Pt,
    /// Handle towards the next anchor.
    pub hout: Pt,
}

impl BezierPoint {
    pub fn corner(at: Pt) -> Self {
        Self {
            at,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BezierMask {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub mode: MaskMode,
    /// Soft edge width in screen pixels (0 = hard).
    pub feather: f32,
    /// Closed shape, composition pixels.
    pub points: Vec<BezierPoint>,
}

impl Default for BezierMask {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Mask".into(),
            enabled: true,
            mode: MaskMode::Add,
            feather: 0.0,
            points: Vec::new(),
        }
    }
}

/// Handle length for a quarter circle from 4 cubic segments.
const KAPPA: f32 = 0.552_284_8;
/// Straight pieces per curved segment.
const CURVE_PIECES: usize = 16;
pub const MAX_FEATHER: f32 = 500.0;

impl BezierMask {
    /// A rectangle (corners, no handles) from `lo` to `hi`.
    pub fn rectangle(id: u64, name: impl Into<String>, lo: Pt, hi: Pt) -> Self {
        Self {
            id,
            name: name.into(),
            points: [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]]
                .map(BezierPoint::corner)
                .to_vec(),
            ..Default::default()
        }
    }

    /// An ellipse inside `lo`..`hi` (4 anchors with handles).
    pub fn ellipse(id: u64, name: impl Into<String>, lo: Pt, hi: Pt) -> Self {
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let (rx, ry) = ((hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let p = |at: Pt, hin: Pt, hout: Pt| BezierPoint { at, hin, hout };
        Self {
            id,
            name: name.into(),
            points: vec![
                p([c[0], c[1] - ry], [-kx, 0.0], [kx, 0.0]),
                p([c[0] + rx, c[1]], [0.0, -ky], [0.0, ky]),
                p([c[0], c[1] + ry], [kx, 0.0], [-kx, 0.0]),
                p([c[0] - rx, c[1]], [0.0, ky], [0.0, -ky]),
            ],
            ..Default::default()
        }
    }

    /// The closed outline as a polygon (composition pixels): straight edges
    /// stay one piece, curved ones are cut into [`CURVE_PIECES`].
    pub fn outline(&self) -> Vec<Pt> {
        let n = self.points.len();
        let mut out = Vec::new();
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            out.push(a.at);
            if a.hout == [0.0, 0.0] && b.hin == [0.0, 0.0] {
                continue;
            }
            let c1 = [a.at[0] + a.hout[0], a.at[1] + a.hout[1]];
            let c2 = [b.at[0] + b.hin[0], b.at[1] + b.hin[1]];
            for k in 1..CURVE_PIECES {
                out.push(cubic(a.at, c1, c2, b.at, k as f32 / CURVE_PIECES as f32));
            }
        }
        out
    }

    pub fn translate(&mut self, d: Pt) {
        for p in &mut self.points {
            p.at = [p.at[0] + d[0], p.at[1] + d[1]];
        }
    }
}

fn cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, t: f32) -> Pt {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [
        a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
        a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
    ]
}

/// Mesh of a mask outline on the screen: (position, coverage) vertices and
/// triangle indices. The outline's inside has coverage 1; with `feather` > 0
/// a ring around it falls to 0 at `feather` px outside the outline.
pub fn feather_mesh(outline: &[Pt], feather: f32) -> (Vec<(Pt, f32)>, Vec<u32>) {
    let n = outline.len();
    if n < 3 {
        return (Vec::new(), Vec::new());
    }
    let mut verts: Vec<(Pt, f32)> = outline.iter().map(|p| (*p, 1.0)).collect();
    let mut idx = triangulate(outline);
    let f = feather.clamp(0.0, MAX_FEATHER);
    if f <= 0.0 {
        return (verts, idx);
    }
    // Outward normals: the outline's winding decides which side is out.
    let area: f32 = (0..n)
        .map(|i| outline[i][0] * outline[(i + 1) % n][1] - outline[(i + 1) % n][0] * outline[i][1])
        .sum();
    let out_sign = if area > 0.0 { 1.0 } else { -1.0 };
    let normal = |a: Pt, b: Pt| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        [out_sign * dy / l, -out_sign * dx / l]
    };
    for i in 0..n {
        let (prev, cur, next) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
        let (n1, n2) = (normal(prev, cur), normal(cur, next));
        let m = [n1[0] + n2[0], n1[1] + n2[1]];
        let ml = (m[0] * m[0] + m[1] * m[1]).sqrt();
        // Miter: keep the ring `f` wide along both edges (limited at sharp corners).
        let d = if ml < 1e-6 {
            n1
        } else {
            let cos_half = (ml / 2.0).max(0.25);
            [m[0] / ml / cos_half, m[1] / ml / cos_half]
        };
        verts.push(([cur[0] + d[0] * f, cur[1] + d[1] * f], 0.0));
    }
    let o = n as u32;
    for i in 0..n as u32 {
        let j = (i + 1) % o;
        idx.extend([i, j, o + j, i, o + j, o + i]);
    }
    (verts, idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_and_ellipse_outlines() {
        let r = BezierMask::rectangle(1, "r", [0.0, 0.0], [10.0, 20.0]);
        assert_eq!(r.outline(), vec![[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]]);
        let e = BezierMask::ellipse(2, "e", [0.0, 0.0], [100.0, 100.0]);
        let o = e.outline();
        assert_eq!(o.len(), 4 * CURVE_PIECES);
        for p in &o {
            let r = ((p[0] - 50.0).powi(2) + (p[1] - 50.0).powi(2)).sqrt();
            assert!((r - 50.0).abs() < 0.2, "close to the circle: {r}");
        }
    }

    #[test]
    fn feather_ring_is_outside_and_fades() {
        let sq = [[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
        let (v, idx) = feather_mesh(&sq, 0.0);
        assert_eq!((v.len(), idx.len()), (4, 6), "hard edge: the shape only");
        for winding in [sq.to_vec(), sq.iter().rev().copied().collect()] {
            let (v, idx) = feather_mesh(&winding, 5.0);
            assert_eq!(v.len(), 8);
            assert_eq!(idx.len(), 6 + 4 * 6);
            for (p, c) in &v[4..] {
                assert_eq!(*c, 0.0);
                // Corners move out diagonally by 5 px on each axis.
                assert!(p[0] < 10.0 || p[0] > 20.0, "{p:?} outside");
                assert!(((p[0] - 15.0).abs() - 10.0).abs() < 1e-4, "{p:?}");
                assert!(((p[1] - 15.0).abs() - 10.0).abs() < 1e-4, "{p:?}");
            }
        }
        assert!(feather_mesh(&sq[..2], 3.0).0.is_empty());
    }

    #[test]
    fn masks_load_and_save() {
        let m = BezierMask {
            mode: MaskMode::Subtract,
            feather: 12.0,
            ..BezierMask::ellipse(3, "hole", [0.0, 0.0], [4.0, 4.0])
        };
        let back: BezierMask = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
        let old: BezierMask = serde_json::from_str("{}").unwrap();
        assert_eq!(old, BezierMask::default());
    }
}
