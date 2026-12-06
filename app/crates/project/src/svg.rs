//! SVG drawings as polygons for slices and masks: every closed shape (each
//! subpath of a path, so a compound path gives several) becomes a polygon,
//! curves flattened, transforms applied, fitted into a target size (the
//! composition or the screen) keeping the drawing's aspect.

use lavmfx_core::output::Pt;
use usvg::tiny_skia_path::{PathSegment, Point};

/// One polygon from the drawing, in target pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgShape {
    /// The element's id, or "Shape n".
    pub name: String,
    pub points: Vec<Pt>,
}

/// Curves are flattened to within this share of the drawing's larger side.
const TOLERANCE: f32 = 1.0 / 2000.0;
/// Most straight pieces per curve segment.
const MAX_PIECES: usize = 100;

/// Polygons of every visible path in `data` (an SVG file), fitted into
/// `target` (width, height in px) and centred.
pub fn import_svg(data: &[u8], target: [f32; 2]) -> Result<Vec<SvgShape>, String> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).map_err(|e| format!("not a usable SVG: {e}"))?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    let tol = w.max(h) * TOLERANCE;
    let mut raw = Vec::new();
    collect(tree.root(), tol, &mut raw);
    // Fit the drawing's page into the target, keeping its aspect.
    let k = (target[0] / w).min(target[1] / h);
    let off = [(target[0] - w * k) / 2.0, (target[1] - h * k) / 2.0];
    let mut n = 0;
    Ok(raw
        .into_iter()
        .map(|(id, pts)| {
            n += 1;
            SvgShape {
                name: if id.is_empty() { format!("Shape {n}") } else { id },
                points: pts.iter().map(|p| [off[0] + p.x * k, off[1] + p.y * k]).collect(),
            }
        })
        .collect())
}

/// The shape with the largest area (for a single mask).
pub fn largest(shapes: Vec<SvgShape>) -> Option<SvgShape> {
    let area = |p: &[Pt]| {
        let n = p.len();
        (0..n)
            .map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1])
            .sum::<f32>()
            .abs()
    };
    shapes
        .into_iter()
        .max_by(|a, b| area(&a.points).total_cmp(&area(&b.points)))
}

fn collect(g: &usvg::Group, tol: f32, out: &mut Vec<(String, Vec<Point>)>) {
    for node in g.children() {
        match node {
            usvg::Node::Group(g) => collect(g, tol, out),
            usvg::Node::Path(p) if p.is_visible() => {
                let rings = flatten(p.data(), tol);
                let t = p.abs_transform();
                let several = rings.len() > 1;
                for (i, mut ring) in rings.into_iter().enumerate() {
                    t.map_points(&mut ring);
                    let id = match (p.id(), several) {
                        ("", _) => String::new(),
                        (id, true) => format!("{id} {}", i + 1),
                        (id, false) => id.to_owned(),
                    };
                    out.push((id, ring));
                }
            }
            _ => {}
        }
    }
}

/// Each subpath as a ring of points (closed or not; at least 3 distinct points).
fn flatten(path: &usvg::tiny_skia_path::Path, tol: f32) -> Vec<Vec<Point>> {
    let mut rings = Vec::new();
    let mut cur: Vec<Point> = Vec::new();
    let mut last = Point::zero();
    let mut finish = |cur: &mut Vec<Point>| {
        let mut ring = std::mem::take(cur);
        ring.dedup_by(|a, b| (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
        if ring.len() > 1 && near(ring[0], ring[ring.len() - 1]) {
            ring.pop();
        }
        if ring.len() >= 3 {
            rings.push(ring);
        }
    };
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                finish(&mut cur);
                cur.push(p);
                last = p;
            }
            PathSegment::LineTo(p) => {
                cur.push(p);
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                let n = pieces(dist(sub(add(last, p), scale(c, 2.0)), Point::zero()) / 4.0, tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    cur.push(add(add(scale(last, u * u), scale(c, 2.0 * u * t)), scale(p, t * t)));
                }
                last = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let dd = dist(sub(add(last, c2), scale(c1, 2.0)), Point::zero())
                    .max(dist(sub(add(c1, p), scale(c2, 2.0)), Point::zero()));
                let n = pieces(dd * 0.75, tol);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let q = add(
                        add(scale(last, u * u * u), scale(c1, 3.0 * u * u * t)),
                        add(scale(c2, 3.0 * u * t * t), scale(p, t * t * t)),
                    );
                    cur.push(q);
                }
                last = p;
            }
            PathSegment::Close => {
                if let Some(&first) = cur.first() {
                    last = first;
                }
                finish(&mut cur);
            }
        }
    }
    finish(&mut cur);
    rings
}

/// Straight pieces for a curve whose second difference is `dd` (deviation
/// of n pieces ≈ dd / n²).
fn pieces(dd: f32, tol: f32) -> usize {
    ((dd / tol.max(1e-6)).sqrt().ceil() as usize).clamp(1, MAX_PIECES)
}

fn add(a: Point, b: Point) -> Point {
    Point::from_xy(a.x + b.x, a.y + b.y)
}
fn sub(a: Point, b: Point) -> Point {
    Point::from_xy(a.x - b.x, a.y - b.y)
}
fn scale(a: Point, k: f32) -> Point {
    Point::from_xy(a.x * k, a.y * k)
}
fn dist(a: Point, b: Point) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}
fn near(a: Point, b: Point) -> bool {
    dist(a, b) < 1e-3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> Vec<u8> {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100">{body}</svg>"#
        )
        .into_bytes()
    }

    #[test]
    fn square_becomes_four_points() {
        let s = import_svg(
            &svg(r#"<rect id="pillar" x="10" y="20" width="30" height="40"/>"#),
            [100.0, 100.0],
        )
        .unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, "pillar");
        let mut p = s[0].points.clone();
        p.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(p, [[10.0, 20.0], [10.0, 60.0], [40.0, 20.0], [40.0, 60.0]]);
    }

    #[test]
    fn circle_is_flattened_round() {
        let s = import_svg(&svg(r#"<circle cx="50" cy="50" r="40"/>"#), [1000.0, 1000.0]).unwrap();
        assert_eq!(s.len(), 1);
        let p = &s[0].points;
        assert!(p.len() >= 16, "enough points to look round: {}", p.len());
        for q in p {
            let r = ((q[0] - 500.0).powi(2) + (q[1] - 500.0).powi(2)).sqrt();
            assert!((r - 400.0).abs() < 2.0, "on the circle (scaled ×10): {r}");
        }
        assert_eq!(s[0].name, "Shape 1");
    }

    #[test]
    fn compound_path_gives_a_polygon_per_subpath() {
        let s = import_svg(
            &svg(r#"<path id="eyes" d="M10 10 H30 V30 H10 Z M60 10 L80 10 L70 30 Z"/>"#),
            [100.0, 100.0],
        )
        .unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].name.as_str(), s[0].points.len()), ("eyes 1", 4));
        assert_eq!((s[1].name.as_str(), s[1].points.len()), ("eyes 2", 3));
        assert_eq!(
            largest(s).map(|s| s.name),
            Some("eyes 1".into()),
            "400 px² beats 200 px²"
        );
        assert_eq!(largest(Vec::new()), None);
    }

    #[test]
    fn transforms_and_fit_keep_the_aspect() {
        // A 200 × 100 drawing into a 1000 × 1000 target: ×5, centred vertically.
        let data = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <g transform="translate(100 0)"><rect width="100" height="100"/></g></svg>"#;
        let s = import_svg(data, [1000.0, 1000.0]).unwrap();
        let p = &s[0].points;
        let xs: Vec<f32> = p.iter().map(|q| q[0]).collect();
        let ys: Vec<f32> = p.iter().map(|q| q[1]).collect();
        assert_eq!(xs.iter().cloned().fold(f32::MAX, f32::min), 500.0);
        assert_eq!(xs.iter().cloned().fold(f32::MIN, f32::max), 1000.0);
        assert_eq!(ys.iter().cloned().fold(f32::MAX, f32::min), 250.0);
        assert_eq!(ys.iter().cloned().fold(f32::MIN, f32::max), 750.0);
    }

    #[test]
    fn bad_input_and_open_lines() {
        assert!(import_svg(b"not svg", [10.0, 10.0]).is_err());
        let s = import_svg(
            &svg(r#"<line x1="0" y1="0" x2="50" y2="50" stroke="black"/>"#),
            [100.0, 100.0],
        )
        .unwrap();
        assert!(s.is_empty(), "a line has no area");
        let s = import_svg(
            &svg(r#"<rect width="10" height="10" visibility="hidden"/>"#),
            [100.0, 100.0],
        )
        .unwrap();
        assert!(s.is_empty(), "hidden shapes are skipped");
    }
}
