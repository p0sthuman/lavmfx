//! ILDA laser file export (`.ild`, ILDA Image Data Transfer Format, format 5:
//! 2D points with true colour).
//!
//! A screen's slice outlines (and optionally its output masks) become one
//! laser frame: each closed shape is drawn lit, with blanked moves between
//! shapes. Laser scanners move mirrors, so the path gets extra points where
//! they must slow down: long lines are split into steps of at most
//! `max_step`, sharp corners and the ends of every blanked move repeat their
//! point (dwell) so the beam doesn't overshoot or smear.

use serde::{Deserialize, Serialize};

use crate::output::{Pt, Screen};

/// One point as stored in the file: ILDA coordinates (−32768…32767, y up),
/// lit or blanked, true colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i16,
    pub y: i16,
    pub blank: bool,
    pub rgb: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Colour of the lit lines.
    pub rgb: [u8; 3],
    /// Longest step between two points, in ILDA units (65536 = full width).
    pub max_step: f32,
    /// Points the beam waits (blanked) before and after each move between shapes.
    pub blank_dwell: usize,
    /// Points the beam waits at a corner sharper than `corner_angle`.
    pub corner_dwell: usize,
    /// Turn in degrees above which a vertex counts as a corner.
    pub corner_angle: f32,
    /// Also draw the screen's output masks.
    pub masks: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            rgb: [0, 255, 0],
            max_step: 1200.0,
            blank_dwell: 6,
            corner_dwell: 4,
            corner_angle: 45.0,
            masks: false,
        }
    }
}

/// A laser output: one screen's outlines drawn by a laser DAC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Laser {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    /// Id of the screen whose outlines it draws.
    pub screen: u64,
    /// Name of the DAC to use; empty = the first one found.
    pub dac: String,
    /// Points per second the DAC plays.
    pub pps: u32,
    /// Size of the picture, 0..1 of the scanner's full range.
    pub size: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub path: Options,
}

impl Default for Laser {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Laser".into(),
            // Off until the user turns it on: a laser must never light up by itself.
            enabled: false,
            screen: 0,
            dac: String::new(),
            pps: 30_000,
            size: 1.0,
            flip_x: false,
            flip_y: false,
            path: Options::default(),
        }
    }
}

impl Laser {
    /// This laser's frame from its screen (none when the screen is gone):
    /// the path scaled by `size` and flipped as set.
    pub fn frame(&self, screens: &[Screen]) -> Option<Vec<Point>> {
        let screen = screens.iter().find(|s| s.id == self.screen)?;
        let mut pts = frame(
            &screen_shapes(screen, self.path.masks),
            (screen.width, screen.height),
            &self.path,
        );
        let k = self.size.clamp(0.0, 1.0);
        let fx = if self.flip_x { -k } else { k };
        let fy = if self.flip_y { -k } else { k };
        for p in &mut pts {
            p.x = (p.x as f32 * fx).round().clamp(-32768.0, 32767.0) as i16;
            p.y = (p.y as f32 * fy).round().clamp(-32768.0, 32767.0) as i16;
        }
        Some(pts)
    }
}

/// Closed outlines (screen pixels) of the enabled slices, then the enabled
/// output masks when `masks` is set.
pub fn screen_shapes(screen: &Screen, masks: bool) -> Vec<Vec<Pt>> {
    let mut v: Vec<Vec<Pt>> = screen
        .slices
        .iter()
        .filter(|s| s.enabled)
        .map(|s| s.outline())
        .collect();
    if masks {
        v.extend(screen.masks.iter().filter(|m| m.enabled).map(|m| m.outline()));
    }
    v.retain(|s| s.len() >= 2);
    v
}

/// Screen pixels → ILDA units: the screen's longer side fills the full range,
/// centred, y flipped (ILDA y points up).
fn to_ilda(p: Pt, size: (u32, u32)) -> [f32; 2] {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let s = 65534.0 / w.max(h);
    [(p[0] - w / 2.0) * s, (h / 2.0 - p[1]) * s]
}

fn point(p: [f32; 2], blank: bool, rgb: [u8; 3]) -> Point {
    let c = |v: f32| v.round().clamp(-32768.0, 32767.0) as i16;
    Point {
        x: c(p[0]),
        y: c(p[1]),
        blank,
        rgb: if blank { [0; 3] } else { rgb },
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Turn in degrees at `b` going a → b → c (0 = straight on).
fn turn(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
    if lu < 1e-3 || lv < 1e-3 {
        return 0.0;
    }
    ((u[0] * v[0] + u[1] * v[1]) / (lu * lv))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

/// Points from `a` (excluded) to `b` (included), no step longer than `max`.
fn steps(a: [f32; 2], b: [f32; 2], max: f32, out: &mut Vec<[f32; 2]>) {
    let n = (dist(a, b) / max.max(1.0)).ceil().max(1.0) as usize;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
    }
}

/// The laser path of one frame. Shapes are drawn nearest-first from the
/// centre, each starting at its vertex nearest the beam, closed back to its
/// start; an empty frame is one blanked point at the centre.
pub fn frame(shapes: &[Vec<Pt>], size: (u32, u32), o: &Options) -> Vec<Point> {
    let mut left: Vec<Vec<[f32; 2]>> = shapes
        .iter()
        .map(|s| {
            let mut v: Vec<[f32; 2]> = s.iter().map(|&p| to_ilda(p, size)).collect();
            v.dedup_by(|a, b| dist(*a, *b) < 0.5);
            if v.len() > 1 && dist(v[0], v[v.len() - 1]) < 0.5 {
                v.pop();
            }
            v
        })
        .filter(|v| v.len() >= 2)
        .collect();
    let mut out = Vec::new();
    let mut beam = [0.0f32, 0.0];
    while !left.is_empty() {
        // Nearest shape / vertex to where the beam is.
        let (si, vi) = left
            .iter()
            .enumerate()
            .flat_map(|(si, s)| s.iter().enumerate().map(move |(vi, &p)| (si, vi, p)))
            .min_by(|a, b| dist(beam, a.2).total_cmp(&dist(beam, b.2)))
            .map(|(si, vi, _)| (si, vi))
            .unwrap_or((0, 0));
        let mut s = left.swap_remove(si);
        s.rotate_left(vi);
        let start = s[0];
        // Blanked move: dwell, travel, dwell.
        let mut travel = Vec::new();
        steps(beam, start, o.max_step * 4.0, &mut travel);
        for _ in 0..o.blank_dwell {
            out.push(point(beam, true, o.rgb));
        }
        for p in travel {
            out.push(point(p, true, o.rgb));
        }
        for _ in 0..o.blank_dwell {
            out.push(point(start, true, o.rgb));
        }
        // Lit loop, closed back to the start.
        let n = s.len();
        out.push(point(start, false, o.rgb));
        for i in 0..n {
            let (a, b, c) = (s[i], s[(i + 1) % n], s[(i + 2) % n]);
            let mut seg = Vec::new();
            steps(a, b, o.max_step, &mut seg);
            out.extend(seg.into_iter().map(|p| point(p, false, o.rgb)));
            // Corner at b (the last vertex b = start leads into the first edge).
            if turn(a, b, c) > o.corner_angle {
                for _ in 0..o.corner_dwell {
                    out.push(point(b, false, o.rgb));
                }
            }
        }
        beam = start;
    }
    if out.is_empty() {
        out.push(point([0.0, 0.0], true, o.rgb));
    } else {
        // Park blanked so the next frame (or the loop) starts dark.
        for _ in 0..o.blank_dwell {
            out.push(point(beam, true, o.rgb));
        }
    }
    out
}

fn name8(s: &str) -> [u8; 8] {
    let mut b = [b' '; 8];
    for (d, c) in b
        .iter_mut()
        .zip(s.chars().filter(|c| c.is_ascii_graphic() || *c == ' '))
    {
        *d = c as u8;
    }
    b
}

fn header(out: &mut Vec<u8>, name: &str, records: u16, number: u16, total: u16) {
    out.extend_from_slice(b"ILDA\0\0\0");
    out.push(5); // format 5: 2D, true colour
    out.extend_from_slice(&name8(name));
    out.extend_from_slice(&name8("LAVMFX"));
    out.extend_from_slice(&records.to_be_bytes());
    out.extend_from_slice(&number.to_be_bytes());
    out.extend_from_slice(&total.to_be_bytes());
    out.push(0); // projector
    out.push(0); // reserved
}

/// Most points one ILDA frame can hold.
pub const MAX_POINTS: usize = u16::MAX as usize;

/// The file: every frame (name, points) in format 5, then the end header.
/// Frames longer than [`MAX_POINTS`] are cut.
pub fn write(frames: &[(String, Vec<Point>)]) -> Vec<u8> {
    let total = frames.len().min(u16::MAX as usize) as u16;
    let mut out = Vec::new();
    for (i, (name, pts)) in frames.iter().take(total as usize).enumerate() {
        let pts = &pts[..pts.len().min(MAX_POINTS)];
        header(&mut out, name, pts.len() as u16, i as u16, total);
        for (j, p) in pts.iter().enumerate() {
            out.extend_from_slice(&p.x.to_be_bytes());
            out.extend_from_slice(&p.y.to_be_bytes());
            let mut status = 0u8;
            if j + 1 == pts.len() {
                status |= 0x80;
            }
            if p.blank {
                status |= 0x40;
            }
            out.push(status);
            out.extend_from_slice(&[p.rgb[2], p.rgb[1], p.rgb[0]]); // stored B, G, R
        }
    }
    header(&mut out, "", 0, total, total);
    out
}

/// One screen as a one-frame `.ild` file.
pub fn export_screen(screen: &Screen, o: &Options) -> Vec<u8> {
    let pts = frame(&screen_shapes(screen, o.masks), (screen.width, screen.height), o);
    write(&[(screen.name.clone(), pts)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{Mask, MaskKind, Slice};

    fn be16(b: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([b[at], b[at + 1]])
    }

    #[test]
    fn header_and_record_bytes() {
        let pts = vec![
            Point {
                x: -32768,
                y: 32767,
                blank: true,
                rgb: [0, 0, 0],
            },
            Point {
                x: 1,
                y: -2,
                blank: false,
                rgb: [10, 20, 30],
            },
        ];
        let b = write(&[("Front".into(), pts)]);
        assert_eq!(b.len(), 32 + 2 * 8 + 32);
        assert_eq!(&b[0..4], b"ILDA");
        assert_eq!(&b[4..7], &[0, 0, 0]);
        assert_eq!(b[7], 5);
        assert_eq!(&b[8..16], b"Front   ");
        assert_eq!(&b[16..24], b"LAVMFX  ");
        assert_eq!(be16(&b, 24), 2, "records");
        assert_eq!(be16(&b, 26), 0, "frame number");
        assert_eq!(be16(&b, 28), 1, "total frames");
        assert_eq!(&b[30..32], &[0, 0]);
        // Record 1: x, y, status (blank, not last), B G R.
        assert_eq!(&b[32..40], &[0x80, 0x00, 0x7f, 0xff, 0x40, 0, 0, 0]);
        // Record 2: last point, lit, colour stored B, G, R.
        assert_eq!(&b[40..48], &[0x00, 0x01, 0xff, 0xfe, 0x80, 30, 20, 10]);
        // End header: no records.
        assert_eq!(&b[48..52], b"ILDA");
        assert_eq!(be16(&b, 48 + 24), 0);
        assert_eq!(be16(&b, 48 + 26), 1);
    }

    #[test]
    fn coordinates_fill_longer_side_and_flip_y() {
        let size = (1920, 1080);
        let p = |x, y| point(to_ilda([x, y], size), false, [0; 3]);
        assert_eq!((p(960.0, 540.0).x, p(960.0, 540.0).y), (0, 0));
        assert_eq!(p(0.0, 540.0).x, -32767);
        assert_eq!(p(1920.0, 540.0).x, 32767);
        assert!(
            p(960.0, 0.0).y > 18000 && p(960.0, 0.0).y < 18500,
            "top is up, aspect kept"
        );
        assert!(p(960.0, 1080.0).y < 0);
        // Far outside the screen clamps instead of wrapping.
        assert_eq!(p(1e6, -1e6).x, 32767);
        assert_eq!(p(1e6, -1e6).y, 32767);
    }

    #[test]
    fn square_is_closed_lit_with_bounded_steps_and_dwell() {
        let sq = vec![[0.0, 0.0], [1000.0, 0.0], [1000.0, 1000.0], [0.0, 1000.0]];
        let o = Options::default();
        let f = frame(&[sq], (1000, 1000), &o);
        let lit: Vec<&Point> = f.iter().filter(|p| !p.blank).collect();
        assert!(lit.iter().all(|p| p.rgb == o.rgb));
        assert!(f.iter().filter(|p| p.blank).all(|p| p.rgb == [0; 3]));
        // Loop starts and ends at the same corner.
        assert_eq!((lit[0].x, lit[0].y), (lit[lit.len() - 1].x, lit[lit.len() - 1].y));
        // No lit step longer than max_step.
        for w in lit.windows(2) {
            let d = ((w[1].x as f32 - w[0].x as f32).hypot(w[1].y as f32 - w[0].y as f32)).round();
            assert!(d <= o.max_step + 1.0, "step {d}");
        }
        // Four corners × corner_dwell repeats.
        let repeats = lit.windows(2).filter(|w| (w[0].x, w[0].y) == (w[1].x, w[1].y)).count();
        assert_eq!(repeats, 4 * o.corner_dwell);
        // Starts and ends dark.
        assert!(f[0].blank && f[f.len() - 1].blank);
    }

    #[test]
    fn nearest_shape_first_and_blanked_between() {
        let near = vec![[490.0, 490.0], [510.0, 490.0], [510.0, 510.0]];
        let far = vec![[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]];
        let f = frame(&[far, near], (1000, 1000), &Options::default());
        let first_lit = f.iter().find(|p| !p.blank).unwrap();
        assert!(
            first_lit.x.abs() < 1500 && first_lit.y.abs() < 1500,
            "starts near the centre"
        );
        // Two lit runs separated by blanked points.
        let runs = f.windows(2).filter(|w| w[0].blank && !w[1].blank).count();
        assert_eq!(runs, 2);
    }

    #[test]
    fn empty_screen_is_one_blank_point() {
        let s = Screen::default();
        let b = export_screen(&s, &Options::default());
        assert_eq!(be16(&b, 24), 1);
        assert_eq!(b[32 + 4], 0xC0, "last + blanked");
    }

    #[test]
    fn screen_shapes_skip_disabled_and_masks_optional() {
        let mut s = Screen::default();
        s.slices.push(Slice::default());
        s.slices.push(Slice {
            enabled: false,
            ..Default::default()
        });
        s.masks.push(Mask::new(1, "M", MaskKind::Triangle, (1920.0, 1080.0)));
        assert_eq!(screen_shapes(&s, false).len(), 1);
        assert_eq!(screen_shapes(&s, true).len(), 2);
        let b = export_screen(
            &s,
            &Options {
                masks: true,
                ..Default::default()
            },
        );
        let n = be16(&b, 24) as usize;
        assert_eq!(b.len(), 32 + n * 8 + 32);
        assert_eq!(b[32 + (n - 1) * 8 + 4] & 0x80, 0x80, "last flag on the last point");
        assert!((0..n - 1).all(|i| b[32 + i * 8 + 4] & 0x80 == 0));
    }

    #[test]
    fn laser_frame_scales_flips_and_needs_its_screen() {
        let mut s = Screen {
            id: 7,
            ..Default::default()
        };
        s.slices.push(Slice::default());
        let mut l = Laser {
            screen: 7,
            ..Default::default()
        };
        assert!(!l.enabled, "lasers start off");
        let full = l.frame(std::slice::from_ref(&s)).unwrap();
        l.size = 0.5;
        l.flip_x = true;
        let half = l.frame(std::slice::from_ref(&s)).unwrap();
        assert_eq!(full.len(), half.len());
        for (a, b) in full.iter().zip(&half) {
            assert!((b.x as i32 + a.x as i32 / 2).abs() <= 1, "x halved and mirrored");
            assert!((b.y as i32 - a.y as i32 / 2).abs() <= 1);
        }
        l.screen = 8;
        assert!(l.frame(&[s]).is_none());
        // Saved and read back; old setups without lasers still load.
        let j = serde_json::to_string(&l).unwrap();
        assert_eq!(serde_json::from_str::<Laser>(&j).unwrap(), l);
        let a: crate::output::AdvancedOutput = serde_json::from_str("{\"screens\":[]}").unwrap();
        assert!(a.lasers.is_empty());
    }

    #[test]
    fn frames_too_long_are_cut() {
        let p = Point {
            x: 0,
            y: 0,
            blank: true,
            rgb: [0; 3],
        };
        let b = write(&[("Big".into(), vec![p; MAX_POINTS + 10])]);
        assert_eq!(be16(&b, 24) as usize, MAX_POINTS);
        assert_eq!(b.len(), 32 + MAX_POINTS * 8 + 32);
    }
}
