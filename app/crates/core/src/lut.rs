//! `.cube` colour lookup tables (the Color LUT effect): 1D, 3D, or a 1D
//! table followed by a 3D one, read into the image the effect's shader samples.

/// Longest 1D table and largest 3D side the renderer gets; bigger ones are
/// resampled. The 3D strip is `side²` pixels wide, within every GPU's limit.
const MAX_1D: usize = 4096;
const MAX_3D: usize = 65;
/// Side of the 3D table a 1D + 3D file is combined into.
const COMBINED: usize = 65;

type Rgb = [f32; 3];

/// A table over inputs `lo..hi` (per channel).
#[derive(Debug, Clone, PartialEq)]
struct Table {
    size: usize,
    lo: Rgb,
    hi: Rgb,
    /// 1D: `size` entries. 3D: `size³`, red changes fastest.
    data: Vec<Rgb>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CubeLut {
    pub title: String,
    one: Option<Table>,
    three: Option<Table>,
}

/// A LUT over inputs 0..1 as an RGB image, rows top first. Height 1: a 1D
/// table. Otherwise a 3D one of side `height`: blue slices side by side,
/// red to the right and green down in each.
#[derive(Debug, Clone, PartialEq)]
pub struct LutImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<Rgb>,
}

impl Table {
    /// Entry position of `v` on axis `c`: the index below, and how far to the next.
    fn at(&self, v: f32, c: usize) -> (usize, f32) {
        let u = ((v - self.lo[c]) / (self.hi[c] - self.lo[c])).clamp(0.0, 1.0) * (self.size - 1) as f32;
        let i = (u as usize).min(self.size - 2);
        (i, u - i as f32)
    }

    fn eval_1d(&self, v: Rgb) -> Rgb {
        std::array::from_fn(|c| {
            let (i, f) = self.at(v[c], c);
            self.data[i][c] + (self.data[i + 1][c] - self.data[i][c]) * f
        })
    }

    fn eval_3d(&self, v: Rgb) -> Rgb {
        let p: [(usize, f32); 3] = std::array::from_fn(|c| self.at(v[c], c));
        let mut out = [0.0; 3];
        for corner in 0..8usize {
            let (mut w, mut i) = (1.0, 0);
            for (c, stride) in [1, self.size, self.size * self.size].into_iter().enumerate() {
                let up = corner >> c & 1;
                w *= if up == 1 { p[c].1 } else { 1.0 - p[c].1 };
                i += (p[c].0 + up) * stride;
            }
            for c in 0..3 {
                out[c] += self.data[i][c] * w;
            }
        }
        out
    }

    fn is_unit(&self) -> bool {
        self.lo == [0.0; 3] && self.hi == [1.0; 3]
    }
}

fn floats<const N: usize>(words: &[&str]) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    if words.len() != N {
        return None;
    }
    for (o, w) in out.iter_mut().zip(words) {
        *o = w.parse().ok().filter(|v: &f32| v.is_finite())?;
    }
    Some(out)
}

impl CubeLut {
    /// Read a `.cube` file's text. Errors say what is wrong, with the line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut title = String::new();
        let (mut n1, mut n3) = (None, None);
        let (mut lo, mut hi) = ([0.0; 3], [1.0; 3]);
        let (mut range1, mut range3) = (None, None);
        let mut data: Vec<Rgb> = Vec::new();
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = |what: &str| format!("line {}: {what}", i + 1);
            let words: Vec<&str> = line.split_whitespace().collect();
            let args = &words[1..];
            let size = |max: usize| {
                let n = args.first().and_then(|w| w.parse::<usize>().ok());
                n.filter(|n| (2..=max).contains(n))
                    .ok_or_else(|| bad(&format!("the size must be 2 to {max}")))
            };
            match words[0] {
                "TITLE" => title = line["TITLE".len()..].trim().trim_matches('"').to_owned(),
                "LUT_1D_SIZE" => n1 = Some(size(65536)?),
                "LUT_3D_SIZE" => n3 = Some(size(256)?),
                "DOMAIN_MIN" => lo = floats(args).ok_or_else(|| bad("three numbers expected"))?,
                "DOMAIN_MAX" => hi = floats(args).ok_or_else(|| bad("three numbers expected"))?,
                "LUT_1D_INPUT_RANGE" => range1 = Some(floats::<2>(args).ok_or_else(|| bad("two numbers expected"))?),
                "LUT_3D_INPUT_RANGE" => range3 = Some(floats::<2>(args).ok_or_else(|| bad("two numbers expected"))?),
                // Keywords of other programs.
                w if w.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
                _ => data.push(floats(&words).ok_or_else(|| bad("three numbers expected"))?),
            }
        }
        let count1 = n1.unwrap_or(0);
        let count3 = n3.map_or(0, |n: usize| n * n * n);
        if count1 + count3 == 0 {
            return Err("no LUT_1D_SIZE or LUT_3D_SIZE: not a .cube file?".into());
        }
        if data.len() != count1 + count3 {
            return Err(format!("{} colours expected, {} found", count1 + count3, data.len()));
        }
        let three = data.split_off(count1);
        let table = |size, data, range: Option<[f32; 2]>| {
            let (lo, hi) = range.map_or((lo, hi), |[a, b]| ([a; 3], [b; 3]));
            if (0..3).any(|c| hi[c] <= lo[c]) {
                return Err("the input range is empty".to_owned());
            }
            Ok(Table { size, lo, hi, data })
        };
        Ok(Self {
            title,
            one: n1.map(|n| table(n, data, range1)).transpose()?,
            three: n3.map(|n| table(n, three, range3)).transpose()?,
        })
    }

    /// The colour for `v`: the 1D table first, then the 3D one.
    pub fn eval(&self, v: Rgb) -> Rgb {
        let v = self.one.as_ref().map_or(v, |t| t.eval_1d(v));
        self.three.as_ref().map_or(v, |t| t.eval_3d(v))
    }

    /// The table as the shader reads it.
    pub fn image(&self) -> LutImage {
        let step = |i: usize, n: usize| i as f32 / (n - 1) as f32;
        let Some(t3) = &self.three else {
            // `parse` lets no file through without a table.
            let n = self.one.as_ref().map_or(2, |t| t.size.min(MAX_1D));
            return LutImage {
                width: n as u32,
                height: 1,
                data: (0..n).map(|i| self.eval([step(i, n); 3])).collect(),
            };
        };
        let n = match &self.one {
            Some(_) => COMBINED,
            None => t3.size.min(MAX_3D),
        };
        // As in the file when nothing needs resampling.
        let exact = self.one.is_none() && n == t3.size && t3.is_unit();
        let mut data = Vec::with_capacity(n * n * n);
        for g in 0..n {
            for b in 0..n {
                for r in 0..n {
                    data.push(if exact {
                        t3.data[r + n * (g + n * b)]
                    } else {
                        self.eval([step(r, n), step(g, n), step(b, n)])
                    });
                }
            }
        }
        LutImage {
            width: (n * n) as u32,
            height: n as u32,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3D table of side `n` mapping each grid colour through `f`.
    fn cube(n: usize, head: &str, f: impl Fn(Rgb) -> Rgb) -> String {
        let mut s = format!("{head}\nLUT_3D_SIZE {n}\n");
        for i in 0..n * n * n {
            let v = [i % n, i / n % n, i / n / n].map(|k| k as f32 / (n - 1) as f32);
            let [r, g, b] = f(v);
            s += &format!("{r} {g} {b}\n");
        }
        s
    }

    fn near(a: Rgb, b: Rgb) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    #[test]
    fn three_d_layout_and_title() {
        let l = CubeLut::parse(&cube(3, "# made here\r\nTITLE \"Swap it\"\r\n", |[r, g, b]| [b, r, g])).unwrap();
        assert_eq!(l.title, "Swap it");
        assert!(near(l.eval([0.2, 0.6, 0.9]), [0.9, 0.2, 0.6]));
        let img = l.image();
        assert_eq!((img.width, img.height, img.data.len()), (9, 3, 27));
        // Red 1, green 0.5, blue 0: slice 0, column 2, row 1.
        assert_eq!(img.data[9 + 2], [0.0, 1.0, 0.5]);
        // Blue 1 only: slice 2, first pixel.
        assert_eq!(img.data[6], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn one_d_and_domain() {
        let l = CubeLut::parse("LUT_1D_SIZE 3\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n0 0 1\n.5 0 1\n1e0 0 0\n").unwrap();
        assert!(near(l.eval([1.0, 1.0, 1.0]), [0.5, 0.0, 1.0]));
        let img = l.image();
        assert_eq!((img.width, img.height), (3, 1));
        assert!(near(img.data[2], [0.5, 0.0, 1.0]), "0..1 is half of the domain");
    }

    #[test]
    fn one_d_then_three_d() {
        let shaped = cube(2, "LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE 0 1", |v| v.map(|c| c * 0.5));
        // The colours of the 1D table come first: it inverts.
        let (head, rest) = shaped.split_once("LUT_3D_SIZE 2\n").unwrap();
        let l = CubeLut::parse(&format!("{head}LUT_3D_SIZE 2\n1 1 1\n0 0 0\n{rest}")).unwrap();
        assert!(near(l.eval([0.0, 0.25, 1.0]), [0.5, 0.375, 0.0]));
        assert_eq!(l.image().height, 65);
    }

    #[test]
    fn big_tables_are_resampled() {
        let l = CubeLut::parse(&cube(70, "", |v| v)).unwrap().image();
        assert_eq!((l.width, l.height), (65 * 65, 65));
        assert!(near(l.data[65 * 65 - 1], [1.0, 0.0, 1.0]));
    }

    #[test]
    fn errors_name_the_problem() {
        for (text, what) in [
            ("", "not a .cube"),
            ("LUT_3D_SIZE 1\n", "line 1: the size"),
            ("LUT_3D_SIZE 2\n0 0 0\n", "8 colours expected, 1 found"),
            ("LUT_1D_SIZE 2\n0 0 0\n1 1\n", "line 3: three numbers"),
            ("LUT_1D_SIZE 2\n0 0 0\n1 nan 1\n", "line 3: three numbers"),
            ("DOMAIN_MIN 1 1 1\nLUT_1D_SIZE 2\n0 0 0\n1 1 1\n", "range is empty"),
        ] {
            let e = CubeLut::parse(text).unwrap_err();
            assert!(e.contains(what), "{text:?}: {e}");
        }
    }
}
