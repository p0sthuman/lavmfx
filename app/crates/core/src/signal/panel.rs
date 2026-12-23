//! Control panel node: sliders, buttons, toggles (single or in a group), XY
//! pads, colours and multi-sliders laid out on a grid of cells.
//!
//! Every value of a control is its own signal, whose id is the id of the
//! parameter behind it: a slider, button, toggle or colour gives one signal
//! under the control's name, an XY pad two (`<name> x`, `<name> y`), a
//! multi-slider one per fader (`<name> s1`, `<name> s2`…), a group of toggles
//! one per toggle (`<name> t1`…). The panel itself
//! has a name on the bus but no output.
//!
//! The parameters are reached at `/composition/signals/<panel>/<control>`
//! (`…/x`, `…/y`, `…/sliders/<n>`, `…/toggles/<n>` for the ones with several), so OSC, MIDI,
//! keys and cues move them. A button is an event parameter that holds: its
//! signal is 1 from press to release ([`crate::trigger::hold`]), and at
//! least one frame, so a fast tap is never lost and no press is an edit.
//!
//! In a multi select one toggle at most is on: the one that turns on, from
//! wherever, turns the others off. It can stand for the layers or the layer
//! groups: then the lit toggle is the selected one and the toggles carry
//! their names ([`super::Signals::sync_layers`], [`super::Signals::sync_groups`]).
//!
//! A control can carry a formula ([`super::expr`]): `$VAL` is its hand-set
//! value (0..1) and other signals are read by name; the signal is then the
//! formula's result. A formula that can't run leaves the hand-set value.

use serde::{Deserialize, Serialize};

use super::{NodeRuntime, SignalCtx, seq};
use crate::control::skip_runtime;
use crate::effects::parse_color;
use crate::id::{Id, IdGen};
use crate::param::{BoolParam, ColorParam, EventParam, RangeParam};

/// Largest grid (cells per side).
pub const MAX_CELLS: u32 = 32;
/// Most faders of a multi-slider, or toggles of a group.
pub const MAX_SLIDERS: u32 = 32;

/// The kinds of control, for menus and the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Slider,
    Button,
    Toggle,
    Pad,
    Colour,
    Multi,
    /// Toggles that are each on or off.
    Toggles,
    /// Toggles of which one at most is on.
    Select,
}

impl Kind {
    pub const ALL: [(Kind, &'static str); 8] = [
        (Kind::Slider, "Slider"),
        (Kind::Button, "Button"),
        (Kind::Toggle, "Toggle"),
        (Kind::Pad, "XY Pad"),
        (Kind::Colour, "Colour"),
        (Kind::Multi, "Multi Slider"),
        (Kind::Toggles, "Multi Toggle"),
        (Kind::Select, "Multi Select"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("?", |(_, n)| n)
    }

    /// Name stem of a new control ("Slider 1", "Pad 1"…).
    pub fn stem(self) -> &'static str {
        match self {
            Kind::Pad => "Pad",
            Kind::Multi => "Multi",
            Kind::Toggles => "Toggles",
            Kind::Select => "Select",
            k => k.name(),
        }
    }

    /// Cells a new one takes (width, height).
    fn size(self) -> (u32, u32) {
        match self {
            Kind::Slider | Kind::Toggles | Kind::Select => (4, 1),
            Kind::Button | Kind::Toggle => (2, 1),
            Kind::Colour => (2, 2),
            Kind::Pad => (3, 3),
            Kind::Multi => (4, 3),
        }
    }
}

/// A control's parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "control")]
pub enum Body {
    Slider {
        value: RangeParam,
        /// Standing or lying; Auto: by the shape of its cells.
        #[serde(default, skip_serializing_if = "Orientation::is_auto")]
        orientation: Orientation,
        /// Positions it snaps to, evenly from 0 to 1 (2 or more; 0: smooth),
        /// e.g. one per option of a list it picks from.
        #[serde(default, skip_serializing_if = "is_smooth")]
        steps: u32,
    },
    Button {
        press: EventParam,
    },
    Toggle {
        value: BoolParam,
    },
    /// `y` is 0 at the bottom.
    Pad {
        x: RangeParam,
        y: RangeParam,
    },
    Colour {
        colour: ColorParam,
    },
    Multi {
        sliders: Vec<RangeParam>,
        /// The faders lie on their side, one below the other (else they stand
        /// side by side).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        horizontal: bool,
    },
    Toggles {
        toggles: Vec<BoolParam>,
        /// One at most is on (a multi select).
        #[serde(default)]
        exclusive: bool,
        /// What is written on them; missing or empty: their number.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
        /// Toggle n is layer n: the lit one is the selected layer. Always
        /// `exclusive`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        layers: bool,
        /// Toggle n is layer group n, as `layers` (never both).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        groups: bool,
    },
}

/// What a multi select's toggles can stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Layers,
    Groups,
}

/// Which way a slider moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    /// Up when its cells are taller than wide, else sideways.
    #[default]
    Auto,
    Vertical,
    Horizontal,
}

impl Orientation {
    pub const ALL: [(Orientation, &'static str); 3] = [
        (Orientation::Auto, "Auto"),
        (Orientation::Vertical, "Vertical"),
        (Orientation::Horizontal, "Horizontal"),
    ];

    pub fn is_auto(&self) -> bool {
        *self == Orientation::Auto
    }

    /// Stands up in a `w` × `h` area.
    pub fn vertical(self, w: f32, h: f32) -> bool {
        match self {
            Orientation::Auto => h > w,
            Orientation::Vertical => true,
            Orientation::Horizontal => false,
        }
    }

    /// The name the API and the web page use (`auto`, `vertical`, `horizontal`).
    pub fn name(self) -> &'static str {
        match self {
            Orientation::Auto => "auto",
            Orientation::Vertical => "vertical",
            Orientation::Horizontal => "horizontal",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .map(|(o, _)| *o)
            .find(|o| o.name() == s.to_ascii_lowercase())
    }
}

fn unit(ids: &mut IdGen, v: f64) -> RangeParam {
    RangeParam::new(ids.alloc(), 0.0, 1.0, v)
}

impl Body {
    pub fn new(ids: &mut IdGen, kind: Kind) -> Self {
        match kind {
            Kind::Slider => Body::Slider {
                value: unit(ids, 0.0),
                orientation: Orientation::Auto,
                steps: 0,
            },
            Kind::Button => Body::Button {
                press: EventParam::holding(ids.alloc()),
            },
            Kind::Toggle => Body::Toggle {
                value: BoolParam::new(ids.alloc(), false),
            },
            Kind::Pad => Body::Pad {
                x: unit(ids, 0.5),
                y: unit(ids, 0.5),
            },
            Kind::Colour => Body::Colour {
                colour: ColorParam::new(ids.alloc(), "#ff0000ff"),
            },
            Kind::Multi => Body::Multi {
                sliders: (0..8).map(|_| unit(ids, 0.0)).collect(),
                horizontal: false,
            },
            Kind::Toggles | Kind::Select => Body::Toggles {
                toggles: (0..4).map(|_| BoolParam::new(ids.alloc(), false)).collect(),
                exclusive: kind == Kind::Select,
                labels: Vec::new(),
                layers: false,
                groups: false,
            },
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Body::Slider { .. } => Kind::Slider,
            Body::Button { .. } => Kind::Button,
            Body::Toggle { .. } => Kind::Toggle,
            Body::Pad { .. } => Kind::Pad,
            Body::Colour { .. } => Kind::Colour,
            Body::Multi { .. } => Kind::Multi,
            Body::Toggles { exclusive: true, .. } => Kind::Select,
            Body::Toggles { .. } => Kind::Toggles,
        }
    }

    /// How many signals it gives.
    pub fn parts(&self) -> usize {
        match self {
            Body::Pad { .. } => 2,
            Body::Multi { sliders, .. } => sliders.len(),
            Body::Toggles { toggles, .. } => toggles.len(),
            _ => 1,
        }
    }

    /// Signal (and parameter) id of part `k`.
    pub fn part_id(&self, k: usize) -> Option<Id> {
        Some(match (self, k) {
            (Body::Slider { value, .. }, 0) => value.id,
            (Body::Button { press }, 0) => press.id,
            (Body::Toggle { value }, 0) => value.id,
            (Body::Pad { x, .. }, 0) => x.id,
            (Body::Pad { y, .. }, 1) => y.id,
            (Body::Colour { colour }, 0) => colour.id,
            (Body::Multi { sliders, .. }, k) => sliders.get(k)?.id,
            (Body::Toggles { toggles, .. }, k) => toggles.get(k)?.id,
            _ => return None,
        })
    }

    /// The range parameters, for the drive (they can follow signals).
    pub fn ranges_mut(&mut self) -> Vec<&mut RangeParam> {
        match self {
            Body::Slider { value, .. } => vec![value],
            Body::Pad { x, y } => vec![x, y],
            Body::Multi { sliders, .. } => sliders.iter_mut().collect(),
            Body::Button { .. } | Body::Toggle { .. } | Body::Toggles { .. } | Body::Colour { .. } => vec![],
        }
    }

    /// Fresh ids for every parameter (a copy, an import); what they
    /// followed belongs to the original and is dropped.
    fn renew(&mut self, ids: &mut IdGen) {
        for p in self.ranges_mut() {
            p.id = ids.alloc();
            p.drive = None;
            p.inputs = None;
        }
        match self {
            Body::Button { press } => press.id = ids.alloc(),
            Body::Toggle { value } => value.id = ids.alloc(),
            Body::Toggles { toggles, .. } => toggles.iter_mut().for_each(|t| t.id = ids.alloc()),
            Body::Colour { colour } => {
                colour.id = ids.alloc();
                colour.inputs = None;
            }
            _ => {}
        }
    }

    /// Hand-set value of part `k` (0..1; a colour's hue).
    fn raw(&self, k: usize, ctx: &SignalCtx<'_>) -> f64 {
        match self {
            Body::Slider { value, steps, .. } => snap(value.value, *steps),
            Body::Button { press } => {
                f64::from(u8::from(ctx.fired.contains(&press.id) || ctx.held.contains(&press.id)))
            }
            Body::Toggle { value } => f64::from(u8::from(value.value)),
            Body::Pad { x, y } => {
                if k == 0 {
                    x.value
                } else {
                    y.value
                }
            }
            Body::Colour { colour } => seq::hue(parse_color(&colour.value)),
            Body::Multi { sliders, .. } => sliders.get(k).map_or(0.0, |p| p.value),
            Body::Toggles { toggles, .. } => f64::from(u8::from(toggles.get(k).is_some_and(|t| t.value))),
        }
    }
}

/// Most snap positions of a slider.
pub const MAX_STEPS: u32 = 128;

fn is_smooth(steps: &u32) -> bool {
    *steps < 2
}

/// `v` (0..1) on the nearest of `steps` even positions from 0 to 1 (fewer
/// than 2: `v` as it is).
pub fn snap(v: f64, steps: u32) -> f64 {
    if steps < 2 || !v.is_finite() {
        return v;
    }
    let n = f64::from(steps.min(MAX_STEPS) - 1);
    (v.clamp(0.0, 1.0) * n).round() / n
}

/// Where a control sits, in grid cells from the top left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cells {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Cells {
    pub fn overlaps(&self, o: &Cells) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// One control of a panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub id: Id,
    /// Its signal's name (unique on the bus).
    pub name: String,
    pub cells: Cells,
    /// `$VAL` = the hand-set value (not for colours).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(flatten)]
    pub body: Body,
    /// Output per part this frame (runtime).
    #[serde(default, rename = "rt_out", skip_serializing_if = "skip_runtime")]
    pub outs: Vec<f64>,
    /// Which toggles of a group were on last frame, to tell which one turned
    /// on since (runtime; empty: not looked yet).
    #[serde(default, rename = "rt_seen", skip_serializing_if = "skip_runtime")]
    pub(super) seen: Vec<bool>,
    /// The layers' or groups' names, for toggles that stand for them
    /// (runtime).
    #[serde(skip)]
    pub(super) layer_names: Vec<String>,
    #[serde(skip)]
    pub(super) rt: NodeRuntime,
}

/// Name of part `k` of a control called `name`.
fn part_name(name: &str, body: &Body, k: usize) -> String {
    match body {
        Body::Pad { .. } => format!("{name} {}", if k == 0 { "x" } else { "y" }),
        Body::Multi { .. } => format!("{name} s{}", k + 1),
        Body::Toggles { .. } => format!("{name} t{}", k + 1),
        _ => name.to_owned(),
    }
}

impl Control {
    /// Its signals: (id, name).
    pub fn signals(&self) -> impl Iterator<Item = (Id, String)> + '_ {
        (0..self.body.parts()).filter_map(|k| Some((self.body.part_id(k)?, part_name(&self.name, &self.body, k))))
    }

    /// The names a control called `name` with this body puts on the bus.
    pub(super) fn names_as(&self, name: &str) -> Vec<String> {
        let mut v: Vec<String> = (0..self.body.parts()).map(|k| part_name(name, &self.body, k)).collect();
        if self.body.parts() != 1 || v.first().is_none_or(|n| n != name) {
            v.push(name.to_owned());
        }
        v
    }

    /// Output of part `k` this frame.
    pub fn out(&self, k: usize) -> f64 {
        self.outs.get(k).copied().unwrap_or(0.0)
    }

    /// The colour this frame (colour controls).
    pub fn rgba(&self) -> Option<[f32; 4]> {
        match &self.body {
            Body::Colour { colour } => Some(parse_color(&colour.value)),
            _ => None,
        }
    }

    /// Why the formula isn't used (last frame), if so.
    pub fn error(&self) -> Option<&str> {
        self.rt.error.as_deref()
    }

    /// The hand-set values into the outputs (before the formula).
    pub(super) fn read(&mut self, ctx: &SignalCtx<'_>) {
        self.settle();
        let n = self.body.parts();
        self.outs.clear();
        self.outs.extend((0..n).map(|k| self.body.raw(k, ctx)));
    }

    /// Give a multi-slider `n` faders, a group `n` toggles; false for other
    /// kinds.
    pub fn set_count(&mut self, ids: &mut IdGen, n: u32) -> bool {
        let n = n.clamp(2, MAX_SLIDERS) as usize;
        match &mut self.body {
            Body::Multi { sliders, .. } => {
                sliders.truncate(n);
                while sliders.len() < n {
                    sliders.push(unit(ids, 0.0));
                }
            }
            Body::Toggles { toggles, labels, .. } => {
                toggles.truncate(n);
                labels.truncate(n);
                while toggles.len() < n {
                    toggles.push(BoolParam::new(ids.alloc(), false));
                }
            }
            _ => return false,
        }
        true
    }

    /// Turn toggle `k` of a group on or off; on turns the others of a multi
    /// select off.
    pub fn put(&mut self, k: usize, on: bool) {
        let Body::Toggles { toggles, exclusive, .. } = &mut self.body else {
            return;
        };
        if on && *exclusive && k < toggles.len() {
            toggles.iter_mut().for_each(|t| t.value = false);
        }
        if let Some(t) = toggles.get_mut(k) {
            t.value = on;
        }
    }

    /// Toggle `k` of a group is pressed: it flips, but the selected layer
    /// stays selected.
    pub fn press(&mut self, k: usize) {
        let Body::Toggles { toggles, .. } = &self.body else {
            return;
        };
        if let Some(on) = toggles.get(k).map(|t| t.value) {
            self.put(k, !on || self.stands().is_some());
        }
    }

    /// The toggle that turned on since the last look.
    fn turned_on(&self) -> Option<usize> {
        let Body::Toggles { toggles, .. } = &self.body else {
            return None;
        };
        (0..toggles.len()).find(|&k| toggles[k].value && self.seen.get(k) == Some(&false))
    }

    /// A multi select with several on (turned on over OSC, MIDI, a cue…):
    /// the newest stays on. Layer and group toggles are
    /// [`super::Signals::sync_layers`]' business.
    fn settle(&mut self) {
        let new = self.turned_on();
        if self.stands().is_some() {
            return;
        }
        let Body::Toggles { toggles, exclusive, .. } = &self.body else {
            return;
        };
        if *exclusive
            && toggles.iter().filter(|t| t.value).count() > 1
            && let Some(k) = new.or_else(|| toggles.iter().position(|t| t.value))
        {
            self.put(k, true);
        }
        self.note();
    }

    /// Remember which toggles are on.
    fn note(&mut self) {
        if let Body::Toggles { toggles, .. } = &self.body {
            self.seen.clear();
            self.seen.extend(toggles.iter().map(|t| t.value));
        }
    }

    /// Its toggles stand for the layers.
    pub fn is_layers(&self) -> bool {
        self.stands() == Some(Stands::Layers)
    }

    /// Its toggles stand for the layer groups.
    pub fn is_groups(&self) -> bool {
        self.stands() == Some(Stands::Groups)
    }

    /// What its toggles stand for, if anything.
    pub fn stands(&self) -> Option<Stands> {
        match &self.body {
            Body::Toggles { layers: true, .. } => Some(Stands::Layers),
            Body::Toggles { groups: true, .. } => Some(Stands::Groups),
            _ => None,
        }
    }

    /// The layer (or group) a toggle standing for `what` picked since the
    /// last frame.
    pub(super) fn picked(&self, what: Stands) -> Option<usize> {
        (self.stands() == Some(what)).then(|| self.turned_on()).flatten()
    }

    /// Light the toggle of `selected`, and take the names (of what the
    /// toggles stand for, when that is `what`).
    pub(super) fn show(&mut self, what: Stands, selected: Option<usize>, names: &[&str]) {
        if self.stands() != Some(what) {
            return;
        }
        if let Body::Toggles { toggles, .. } = &mut self.body {
            for (k, t) in toggles.iter_mut().enumerate() {
                t.value = selected == Some(k);
            }
        }
        self.note();
        if self.layer_names != names {
            self.layer_names = names.iter().map(|n| (*n).to_owned()).collect();
        }
    }

    /// What is written on toggle `k` of a group. `None`: it stands for a
    /// layer there isn't.
    pub fn label(&self, k: usize) -> Option<String> {
        let Body::Toggles { labels, .. } = &self.body else {
            return None;
        };
        if self.stands().is_some() {
            return self.layer_names.get(k).cloned();
        }
        let own = labels.get(k).filter(|l| !l.trim().is_empty());
        Some(own.cloned().unwrap_or_else(|| (k + 1).to_string()))
    }

    /// Write `text` on toggle `k` of a group (empty: its number).
    pub fn set_label(&mut self, k: usize, text: &str) {
        let Body::Toggles { toggles, labels, .. } = &mut self.body else {
            return;
        };
        if k >= toggles.len() {
            return;
        }
        if labels.len() <= k {
            labels.resize(k + 1, String::new());
        }
        text.trim().clone_into(&mut labels[k]);
        while labels.last().is_some_and(String::is_empty) {
            labels.pop();
        }
    }

    /// Have the toggles stand for the layers, or not any more.
    pub fn set_layers(&mut self, on: bool) {
        self.set_stands(
            on.then_some(Stands::Layers)
                .or(self.stands().filter(|s| *s != Stands::Layers)),
        );
    }

    /// Have the toggles stand for the layer groups, or not any more.
    pub fn set_groups(&mut self, on: bool) {
        self.set_stands(
            on.then_some(Stands::Groups)
                .or(self.stands().filter(|s| *s != Stands::Groups)),
        );
    }

    /// What the toggles stand for (`None`: just themselves).
    pub fn set_stands(&mut self, what: Option<Stands>) {
        if let Body::Toggles {
            layers,
            groups,
            exclusive,
            ..
        } = &mut self.body
        {
            *layers = what == Some(Stands::Layers);
            *groups = what == Some(Stands::Groups);
            *exclusive |= what.is_some();
            // What is lit now was no pick of a layer or group.
            self.seen.clear();
            self.layer_names.clear();
        }
    }

    /// One toggle at most on, or each on its own (layers and groups are
    /// always the first).
    pub fn set_exclusive(&mut self, on: bool) {
        if let Body::Toggles {
            layers,
            groups,
            exclusive,
            ..
        } = &mut self.body
        {
            *exclusive = on;
            *layers &= on;
            *groups &= on;
            self.settle();
        }
    }
}

/// Columns and rows for `n` buttons in `w` × `h`: the split whose buttons are
/// closest to twice as wide as high, with few empty places.
pub fn arrange(n: usize, w: f64, h: f64) -> (usize, usize) {
    let n = n.max(1);
    let (w, h) = (w.max(1.0), h.max(1.0));
    let cost = |cols: usize| {
        let rows = n.div_ceil(cols);
        let shape = (w / cols as f64) / (h / rows as f64) / 2.0;
        shape.ln().abs() + (cols * rows - n) as f64 / n as f64
    };
    let cols = (1..=n).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(1);
    (cols, n.div_ceil(cols))
}

/// A panel: its grid and its controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    pub cols: u32,
    pub rows: u32,
    #[serde(default)]
    pub controls: Vec<Control>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            cols: 8,
            rows: 6,
            controls: Vec::new(),
        }
    }
}

impl Panel {
    /// Control `id` (its own id, or a part's).
    pub fn control(&self, id: Id) -> Option<&Control> {
        self.controls
            .iter()
            .find(|c| c.id == id || (0..c.body.parts()).any(|k| c.body.part_id(k) == Some(id)))
    }

    /// Like [`control`](Self::control).
    pub fn control_mut(&mut self, id: Id) -> Option<&mut Control> {
        let id = self.control(id)?.id;
        self.controls.iter_mut().find(|c| c.id == id)
    }

    /// `cells` is inside the grid and free (control `me` may be there).
    pub fn fits(&self, me: Option<Id>, cells: &Cells) -> bool {
        cells.w >= 1
            && cells.h >= 1
            && cells.x.checked_add(cells.w).is_some_and(|r| r <= self.cols)
            && cells.y.checked_add(cells.h).is_some_and(|b| b <= self.rows)
            && !self
                .controls
                .iter()
                .any(|c| Some(c.id) != me && c.cells.overlaps(cells))
    }

    /// Move / resize control `id`; false (and unchanged) when it doesn't fit.
    pub fn place(&mut self, id: Id, cells: Cells) -> bool {
        if !self.fits(Some(id), &cells) {
            return false;
        }
        match self.controls.iter_mut().find(|c| c.id == id) {
            Some(c) => {
                c.cells = cells;
                true
            }
            None => false,
        }
    }

    /// The first free place for `w` × `h` cells, by rows.
    fn free_in_grid(&self, w: u32, h: u32) -> Option<Cells> {
        let at = |x, y| Cells { x, y, w, h };
        (0..self.rows)
            .flat_map(|y| (0..self.cols).map(move |x| (x, y)))
            .map(|(x, y)| at(x, y))
            .find(|c| self.fits(None, c))
    }

    /// Room for a new `w` × `h` control: a free place, else new rows at the
    /// bottom, else smaller. `None` when the grid is full and at its limit.
    pub fn make_room(&mut self, w: u32, h: u32) -> Option<Cells> {
        let w = w.clamp(1, self.cols);
        if let Some(c) = self.free_in_grid(w, h) {
            return Some(c);
        }
        let used = self.controls.iter().map(|c| c.cells.y + c.cells.h).max().unwrap_or(0);
        if used + h <= MAX_CELLS {
            self.rows = self.rows.max(used + h);
            return self.free_in_grid(w, h);
        }
        self.free_in_grid(1, 1)
    }

    /// Resize the grid, never smaller than the controls need.
    pub fn set_grid(&mut self, cols: u32, rows: u32) {
        let need = |f: fn(&Cells) -> u32| self.controls.iter().map(|c| f(&c.cells)).max().unwrap_or(1).max(1);
        let (nc, nr) = (need(|c| c.x + c.w), need(|c| c.y + c.h));
        self.cols = cols.clamp(nc, MAX_CELLS.max(nc));
        self.rows = rows.clamp(nr, MAX_CELLS.max(nr));
    }

    pub(super) fn default_size(kind: Kind) -> (u32, u32) {
        kind.size()
    }
}

/// A panel as a file of its own ([`super::Signals::export_panel`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelFile {
    /// Format version.
    pub lavmfx_panel: u32,
    pub name: String,
    #[serde(flatten)]
    pub panel: Panel,
}

impl PanelFile {
    pub const VERSION: u32 = 1;

    /// Read a panel file, refusing what this version can't use.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: PanelFile = serde_json::from_str(text).map_err(|e| format!("not a control panel file ({e})"))?;
        if f.lavmfx_panel > Self::VERSION {
            return Err("made by a newer version of LAVMFX".into());
        }
        let p = &f.panel;
        if !(1..=MAX_CELLS).contains(&p.cols) || !(1..=MAX_CELLS).contains(&p.rows) {
            return Err(format!("its grid must be 1 to {MAX_CELLS} cells a side"));
        }
        for (i, c) in p.controls.iter().enumerate() {
            let alone = Panel {
                controls: p.controls[..i].to_vec(),
                ..p.clone()
            };
            if !alone.fits(None, &c.cells) {
                return Err(format!("'{}' overlaps another control or leaves the grid", c.name));
            }
            if !super::valid_name(&c.name) {
                return Err(format!("'{}': {}", c.name, super::NameError::Invalid));
            }
            if matches!(&c.body, Body::Multi { sliders, .. } if sliders.is_empty() || sliders.len() > MAX_SLIDERS as usize)
            {
                return Err(format!("'{}' must have 1 to {MAX_SLIDERS} sliders", c.name));
            }
            if matches!(&c.body, Body::Toggles { toggles, .. } if toggles.is_empty() || toggles.len() > MAX_SLIDERS as usize)
            {
                return Err(format!("'{}' must have 1 to {MAX_SLIDERS} toggles", c.name));
            }
        }
        Ok(f)
    }
}

impl Control {
    /// Fresh ids (a copy, an import).
    pub(super) fn renew(&mut self, ids: &mut IdGen) {
        self.id = ids.alloc();
        self.body.renew(ids);
        self.outs.clear();
        self.seen.clear();
        self.rt = NodeRuntime::default();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{NameError, SignalFrame, Signals, Taps};
    use super::*;
    use crate::control::{self, Outcome, Selection, Value};
    use crate::drive::DriveFrame;
    use crate::model::Composition;

    fn comp() -> (Composition, Id) {
        let mut c = Composition::new("T", 1, 1);
        let p = c.signals.add(&mut c.ids, super::super::NodeKind::Panel(Box::default()));
        (c, p)
    }

    fn add(c: &mut Composition, p: Id, k: Kind) -> Id {
        c.signals.add_control(&mut c.ids, p, k).unwrap()
    }

    fn step(c: &mut Composition) -> SignalFrame {
        c.signals.step(&SignalCtx::default())
    }

    fn send(c: &mut Composition, a: &str, v: Value) -> Outcome {
        control::apply(c, &Selection::default(), &format!("/composition/signals/{a}"), &v)
    }

    fn out(c: &Composition, name: &str) -> f64 {
        let id = c.signals.id_by_name(name).unwrap_or_else(|| panic!("no {name}"));
        c.signals.output(id).unwrap_or_else(|| panic!("{name} has no output"))
    }

    #[test]
    fn every_value_is_a_signal_with_an_address() {
        let (mut c, p) = comp();
        for (k, _) in Kind::ALL {
            add(&mut c, p, k);
        }
        for (a, v) in [
            ("panel1/slider1", Value::Float(0.3)),
            ("panel1/toggle1", Value::Trigger),
            ("panel1/pad1/x", Value::Float(0.1)),
            ("panel1/pad1/y", Value::Float(0.9)),
            ("panel1/colour1", Value::Str("#00ff00".into())),
            ("panel1/multi1/sliders/3", Value::Float(0.6)),
        ] {
            assert_eq!(send(&mut c, a, v), Outcome::Changed, "{a}");
        }
        assert_eq!(send(&mut c, "panel1/pad1", Value::Float(0.1)), Outcome::Unknown);
        assert_eq!(send(&mut c, "panel1", Value::Float(0.1)), Outcome::Unknown);
        let f = step(&mut c);
        assert_eq!(out(&c, "slider 1"), 0.3);
        assert_eq!(out(&c, "toggle 1"), 1.0);
        assert_eq!((out(&c, "pad 1 x"), out(&c, "pad 1 y")), (0.1, 0.9));
        assert_eq!(out(&c, "multi 1 s3"), 0.6);
        let col = c.signals.id_by_name("colour 1").unwrap();
        assert_eq!(f.colour(col), Some([0.0, 1.0, 0.0, 1.0]));
        assert_eq!(c.signals.colour_track(col), Some(col));
        // Panels aren't signals; 8 controls give 1+1+1+2+1+8+4+4, and there
        // are the 3 FFT tracks.
        assert_eq!(f.len(), 25);
        assert_eq!(c.signals.outputs().len(), 25);
        assert_eq!(c.signals.output(p), None);
        // The listed addresses are the ones that work.
        let all = control::param_addresses(&c);
        let slider = c.signals.id_by_name("slider 1").unwrap();
        assert_eq!(all[&slider], "/composition/signals/panel1/slider1/value");
        assert!(control::is_param(&mut c, &Selection::default(), &all[&slider]));
        let s5 = c.signals.id_by_name("multi 1 s5").unwrap();
        assert_eq!(all[&s5], "/composition/signals/panel1/multi1/sliders/5");
        assert!(control::is_param(&mut c, &Selection::default(), &all[&s5]));
    }

    /// A slider with steps gives only its snap positions, however it's set
    /// (OSC here), and keeps the setting in the file; without, it's smooth.
    #[test]
    fn sliders_snap_to_their_steps() {
        assert_eq!(snap(0.34, 0), 0.34);
        assert_eq!(snap(0.34, 1), 0.34);
        assert_eq!(snap(0.34, 3), 0.5);
        assert_eq!(snap(0.2, 9), 0.25);
        assert_eq!((snap(-1.0, 5), snap(2.0, 5)), (0.0, 1.0));
        let (mut c, p) = comp();
        let id = add(&mut c, p, Kind::Slider);
        if let Some(Body::Slider { steps, .. }) = c.signals.control_mut(id).map(|c| &mut c.body) {
            *steps = 5;
        }
        send(&mut c, "panel1/slider1", Value::Float(0.3));
        step(&mut c);
        assert_eq!(out(&c, "slider 1"), 0.25);
        let json = serde_json::to_string(&c).unwrap();
        let back: Composition = serde_json::from_str(&json).unwrap();
        assert!(matches!(
            back.signals.control(id).unwrap().1.body,
            Body::Slider { steps: 5, .. }
        ));
        // Saved before steps existed: smooth.
        let old = json.replace(",\"steps\":5", "");
        assert_ne!(old, json);
        let back: Composition = serde_json::from_str(&old).unwrap();
        assert!(matches!(
            back.signals.control(id).unwrap().1.body,
            Body::Slider { steps: 0, .. }
        ));
    }

    #[test]
    fn buttons_hold_and_make_no_undo_step() {
        let (mut c, p) = comp();
        let b = add(&mut c, p, Kind::Button);
        let id = c.signals.id_by_name("button 1").unwrap();
        let mut h = crate::history::History::default();
        h.reset(&c);
        // A tap within one frame still shows for that frame.
        let mut go = |fired: &[Id], held: &[Id]| {
            c.signals.step(&SignalCtx {
                fired,
                held,
                ..Default::default()
            });
            c.signals.output(id)
        };
        assert_eq!(go(&[id], &[]), Some(1.0));
        assert_eq!(go(&[], &[]), Some(0.0));
        assert_eq!(go(&[id], &[id]), Some(1.0));
        assert_eq!(go(&[], &[id]), Some(1.0), "still held");
        assert_eq!(go(&[], &[]), Some(0.0));
        assert!(!h.commit(&c));
        // Over an address: 1 holds, 0 lets go. (A param id no other test uses:
        // held presses are shared by the process.)
        let unique = 987_654_321;
        if let Body::Button { press } = &mut c.signals.control_mut(b).unwrap().body {
            press.id = unique;
        }
        send(&mut c, "panel1/button1", Value::Float(1.0));
        assert!(crate::trigger::held().contains(&unique));
        send(&mut c, "panel1/button1", Value::Float(0.0));
        assert!(!crate::trigger::held().contains(&unique));
    }

    #[test]
    fn formulas_read_the_hand_value_and_other_controls() {
        let (mut c, p) = comp();
        let a = add(&mut c, p, Kind::Slider);
        let b = add(&mut c, p, Kind::Slider);
        send(&mut c, "panel1/slider1", Value::Float(0.5));
        send(&mut c, "panel1/slider2", Value::Float(0.5));
        // The first reads the second, which comes later in the panel.
        let f = |c: &mut Composition, id: Id, f: &str| {
            c.signals.check_control_formula(id, f).unwrap();
            c.signals.control_mut(id).unwrap().formula = Some(f.into());
        };
        f(&mut c, a, "$VAL * slider_2");
        f(&mut c, b, "$VAL + 0.3");
        step(&mut c);
        assert_eq!(out(&c, "slider 2"), 0.8);
        assert_eq!(out(&c, "slider 1"), 0.4, "after the control it reads");
        // A formula signal reads controls too.
        let e = super::super::NodeKind::Expr {
            formula: "slider_1 * 2".into(),
        };
        c.signals.add(&mut c.ids, e);
        step(&mut c);
        assert_eq!(out(&c, "formula 1"), 0.8);
        // Cycles and unknown names: refused, or the hand value when saved so.
        assert!(
            c.signals
                .check_control_formula(b, "slider_1")
                .unwrap_err()
                .contains("itself")
        );
        assert!(c.signals.check_control_formula(b, "panel_1").is_err());
        c.signals.control_mut(b).unwrap().formula = Some("nope".into());
        step(&mut c);
        assert_eq!(out(&c, "slider 2"), 0.5);
        assert!(c.signals.control(b).unwrap().1.error().is_some());
        // A pad's formula runs per axis.
        let pad = add(&mut c, p, Kind::Pad);
        send(&mut c, "panel1/pad1/x", Value::Float(0.2));
        f(&mut c, pad, "1 - $VAL");
        step(&mut c);
        assert_eq!((out(&c, "pad 1 x"), out(&c, "pad 1 y")), (0.8, 0.5));
    }

    #[test]
    fn names_are_unique_across_the_bus() {
        let (mut c, p) = comp();
        let pad = add(&mut c, p, Kind::Pad);
        let v = c.signals.add_value(&mut c.ids, 0.0);
        assert_eq!(c.signals.rename(v, "Pad 1 x"), Err(NameError::Taken));
        assert_eq!(c.signals.rename(v, "pad_1"), Err(NameError::Taken), "the pad itself");
        c.signals.rename(v, "Fader y").unwrap();
        assert_eq!(c.signals.rename(pad, "Fader"), Err(NameError::Taken), "its y axis");
        c.signals.rename(pad, "Pad 1").unwrap();
        // An axis' id renames its control.
        let x = c.signals.id_by_name("pad 1 x").unwrap();
        c.signals.rename(x, "Move").unwrap();
        assert_eq!(c.signals.name_of(x).as_deref(), Some("Move x"));
        assert_eq!(c.signals.id_by_name("move"), Some(pad));
        assert!(c.signals.remove(x));
        assert!(c.signals.panel(p).unwrap().controls.is_empty());
    }

    #[test]
    fn layout() {
        let mut p = Panel::default();
        let at = |x, y, w, h| Cells { x, y, w, h };
        assert_eq!(p.make_room(4, 1), Some(at(0, 0, 4, 1)));
        let (mut c, id) = comp();
        for _ in 0..12 {
            add(&mut c, id, Kind::Slider);
        }
        p = c.signals.panel(id).unwrap().clone();
        assert_eq!((p.cols, p.rows), (8, 6), "two a row fill it");
        assert_eq!(p.controls[1].cells, at(4, 0, 4, 1));
        // Full: new rows appear.
        add(&mut c, id, Kind::Pad);
        p = c.signals.panel(id).unwrap().clone();
        assert_eq!(p.rows, 9);
        let (a, b) = (p.controls[0].id, p.controls[1].id);
        assert!(!p.place(a, at(4, 0, 4, 1)), "taken");
        assert!(!p.place(b, at(5, 0, 4, 1)), "past the edge");
        assert!(!p.place(b, at(u32::MAX, 0, 4, 1)));
        assert!(p.place(b, at(5, 0, 3, 1)));
        // The grid never cuts a control off.
        p.set_grid(1, 1);
        assert_eq!((p.cols, p.rows), (8, 9));
        // At the limit there's no more room.
        let mut full = Panel {
            cols: 1,
            rows: 1,
            controls: Vec::new(),
        };
        full.controls.push(Control {
            cells: at(0, 0, 1, MAX_CELLS),
            ..p.controls[0].clone()
        });
        full.set_grid(1, MAX_CELLS);
        assert_eq!(full.make_room(2, 2), None);
    }

    #[test]
    fn controls_drive_parameters_and_follow_signals() {
        let (mut c, p) = comp();
        add(&mut c, p, Kind::Pad);
        let y = c.signals.id_by_name("pad 1 y").unwrap();
        c.layers[0].master.inputs.get_or_insert_with(Default::default).bind(y);
        // The pad's x follows a value.
        let v = c.signals.add_value(&mut c.ids, 0.7);
        if let Body::Pad { x, .. } = &mut c.signals.control_mut(y).unwrap().body {
            x.inputs.get_or_insert_with(Default::default).bind(v);
        }
        send(&mut c, "panel1/pad1/y", Value::Float(0.25));
        for _ in 0..2 {
            let f = step(&mut c);
            let taps = Taps::new(vec![y]);
            c.drive(&DriveFrame {
                signals: Some(&f),
                taps: Some(&taps),
                ..Default::default()
            });
            assert_eq!(taps.into_values(), vec![(y, 0.25)], "loopers can record it");
        }
        assert_eq!(c.layers[0].master.value, 0.25);
        step(&mut c);
        assert_eq!(out(&c, "pad 1 x"), 0.7);
    }

    #[test]
    fn saved_loaded_copied_and_imported() {
        let (mut c, p) = comp();
        for (k, _) in Kind::ALL {
            add(&mut c, p, k);
        }
        let s = c.signals.id_by_name("slider 1").unwrap();
        c.signals.control_mut(s).unwrap().formula = Some("$VAL * max(toggle_1, pad_1_x)".into());
        let text = serde_json::to_string(&c).unwrap();
        assert!(!text.contains("rt_out"));
        let back: Composition = serde_json::from_str(&text).unwrap();
        assert_eq!(back.signals, c.signals);
        // A second copy of the panel: new names, and its formulas use them.
        let file = serde_json::to_string(&c.signals.export_panel(p).unwrap()).unwrap();
        let f = PanelFile::parse(&file).unwrap();
        let q = c.signals.import_panel(&mut c.ids, f.clone());
        assert_eq!(c.signals.name_of(q).as_deref(), Some("Panel 2"));
        let copy = &c.signals.panel(q).unwrap().controls[0];
        assert_eq!(copy.name, "Slider 2");
        assert_eq!(copy.formula.as_deref(), Some("$VAL * max(Toggle_2, Pad_2_x)"));
        c.signals
            .check_control_formula(copy.id, copy.formula.as_deref().unwrap())
            .unwrap();
        // Into an empty bus the names stay.
        let (mut ids, mut fresh) = (IdGen::new(), Signals::default());
        let q = fresh.import_panel(&mut ids, f.clone());
        assert_eq!(fresh.name_of(q).as_deref(), Some("Panel 1"));
        assert!(fresh.id_by_name("pad 1 y").is_some());
        let mut seen: Vec<Id> = fresh.outputs().iter().map(|o| o.id).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 25, "every id its own");
        // Bad files.
        for edit in [
            |f: &mut PanelFile| f.lavmfx_panel = 2,
            |f: &mut PanelFile| f.panel.cols = 0,
            |f: &mut PanelFile| f.panel.controls[0].cells.w = 99,
            |f: &mut PanelFile| f.panel.controls[1].cells = f.panel.controls[0].cells,
            |f: &mut PanelFile| f.panel.controls[0].name = "a/b".into(),
        ] {
            let mut bad = f.clone();
            edit(&mut bad);
            assert!(PanelFile::parse(&serde_json::to_string(&bad).unwrap()).is_err());
        }
        assert!(PanelFile::parse("{}").is_err());
        // Duplicate one control.
        let d = c.signals.duplicate_control(&mut c.ids, s).unwrap();
        let d = c.signals.control(d).unwrap().1;
        assert_eq!(d.name, "Slider 3");
        assert_ne!(d.body.part_id(0), Some(s));
    }

    #[test]
    fn multi_slider_count() {
        let (mut c, p) = comp();
        let m = add(&mut c, p, Kind::Multi);
        let v = c.signals.add_value(&mut c.ids, 0.0);
        c.signals.rename(v, "Multi 1 s9").unwrap();
        let first = c.signals.id_by_name("multi 1 s1");
        assert_eq!(c.signals.set_control_count(&mut c.ids, m, 9), Err(NameError::Taken));
        c.signals.remove(v);
        c.signals.set_control_count(&mut c.ids, m, 9).unwrap();
        assert!(c.signals.id_by_name("multi 1 s9").is_some());
        c.signals.set_control_count(&mut c.ids, m, 1).unwrap();
        assert_eq!(c.signals.control(m).unwrap().1.body.parts(), 2, "at least two");
        assert_eq!(c.signals.id_by_name("multi 1 s1"), first, "bindings survive");
    }

    fn on(c: &Composition, id: Id) -> Vec<usize> {
        let c = c.signals.control(id).unwrap().1;
        (0..c.body.parts()).filter(|&k| c.out(k) > 0.5).collect()
    }

    fn turn(c: &mut Composition, address: &str, v: bool) {
        let out = control::apply(c, &Selection::default(), address, &Value::Bool(v));
        assert!(matches!(out, Outcome::Changed), "{address}: {out:?}");
    }

    #[test]
    fn multi_select_keeps_the_newest() {
        let (mut c, p) = comp();
        let s = add(&mut c, p, Kind::Select);
        let at = |k: usize| format!("/composition/signals/panel1/select1/toggles/{k}");
        c.signals.step(&SignalCtx::default());
        for k in [3, 1, 4] {
            turn(&mut c, &at(k), true);
            c.signals.step(&SignalCtx::default());
            assert_eq!(on(&c, s), [k - 1]);
        }
        // It's a toggle: off again leaves none.
        c.signals.control_mut(s).unwrap().press(3);
        c.signals.step(&SignalCtx::default());
        assert!(on(&c, s).is_empty());
        // A multi toggle keeps them all.
        let t = add(&mut c, p, Kind::Toggles);
        turn(&mut c, "/composition/signals/panel1/toggles1/toggles/1", true);
        turn(&mut c, "/composition/signals/panel1/toggles1/toggles/3", true);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, t), [0, 2]);
        // Turned into a multi select one stays.
        c.signals.control_mut(t).unwrap().set_exclusive(true);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, t), [0]);
        assert!(c.signals.id_by_name("toggles 1 t4").is_some());
        // What's lit is saved, the memory of it isn't.
        let text = serde_json::to_string(&c).unwrap();
        assert!(!text.contains("rt_seen"));
        let mut back: Composition = serde_json::from_str(&text).unwrap();
        back.signals.step(&SignalCtx::default());
        assert_eq!(on(&back, t), [0]);
    }

    #[test]
    fn toggles_show_and_pick_the_group() {
        let (mut c, p) = comp();
        let s = add(&mut c, p, Kind::Select);
        let ctl = c.signals.control_mut(s).unwrap();
        ctl.set_groups(true);
        assert!(ctl.is_groups() && !ctl.is_layers());
        let names = ["BG", "FG"];
        // Layer toggles don't follow the groups, nor group toggles the layers.
        assert_eq!(c.signals.sync_layers(Some(0), &["L1", "L2", "L3"]), None);
        assert_eq!(c.signals.sync_groups(Some(1), &names), None);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, s), [1]);
        let ctl = c.signals.control_mut(s).unwrap();
        assert_eq!(
            (ctl.label(0).as_deref(), ctl.label(2)),
            (Some("BG"), None),
            "the groups' names"
        );
        // Pressed: that group.
        turn(&mut c, "/composition/signals/panel1/select1/toggles/1", true);
        assert_eq!(c.signals.sync_groups(Some(1), &names), Some(0));
        // A third group with a new name: its toggle takes it.
        assert_eq!(c.signals.sync_groups(Some(0), &["BG", "FG", "FX"]), None);
        assert_eq!(c.signals.control(s).unwrap().1.label(2).as_deref(), Some("FX"));
        // Layers and groups are one or the other.
        let ctl = c.signals.control_mut(s).unwrap();
        ctl.set_layers(true);
        assert!(ctl.is_layers() && !ctl.is_groups());
        ctl.set_groups(false);
        assert!(ctl.is_layers(), "switching groups off leaves layers alone");
        ctl.set_exclusive(false);
        assert_eq!(ctl.stands(), None, "several on: stands for nothing");
    }

    #[test]
    fn toggles_show_and_pick_the_layer() {
        let (mut c, p) = comp();
        let s = add(&mut c, p, Kind::Select);
        c.signals.control_mut(s).unwrap().set_layers(true);
        let names = ["Back", "Middle", "Front"];
        assert_eq!(c.signals.sync_layers(Some(1), &names), None);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, s), [1]);
        let key = crate::history::undo_key(&c);
        // Selected elsewhere: shown, no edit.
        assert_eq!(c.signals.sync_layers(Some(0), &names), None);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, s), [0]);
        assert_eq!(crate::history::undo_key(&c), key, "selecting isn't an edit");
        let look = crate::showcues::base_look_addresses(&c);
        assert!(!look.iter().any(|a| a.contains("select1")), "nor part of a look");
        // Pressed, or turned on over OSC: that layer.
        turn(&mut c, "/composition/signals/panel1/select1/toggles/3", true);
        assert_eq!(c.signals.sync_layers(Some(0), &names), Some(2));
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, s), [2]);
        // Pressed again, or turned off: it stays selected.
        c.signals.control_mut(s).unwrap().press(2);
        assert_eq!(c.signals.sync_layers(Some(2), &names), None);
        turn(&mut c, "/composition/signals/panel1/select1/toggles/3", false);
        assert_eq!(c.signals.sync_layers(Some(2), &names), None);
        c.signals.step(&SignalCtx::default());
        assert_eq!(on(&c, s), [2]);
        // The fourth toggle has no layer.
        let ctl = c.signals.control_mut(s).unwrap();
        assert_eq!((ctl.label(0).as_deref(), ctl.label(3)), (Some("Back"), None));
        ctl.press(3);
        assert_eq!(c.signals.sync_layers(Some(2), &names), None);
        // Loading a file doesn't pick the layer that was lit when it was saved.
        let mut back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.signals.sync_layers(Some(0), &names), None);
    }

    #[test]
    fn toggle_labels_and_places() {
        let (mut c, p) = comp();
        let t = add(&mut c, p, Kind::Toggles);
        let k = c.signals.control_mut(t).unwrap();
        k.set_label(1, " Strobe ");
        assert_eq!(
            (k.label(0).unwrap(), k.label(1).unwrap()),
            ("1".into(), "Strobe".into())
        );
        k.set_label(1, "");
        assert!(matches!(&k.body, Body::Toggles { labels, .. } if labels.is_empty()));
        assert_eq!(arrange(4, 400.0, 40.0), (4, 1));
        assert_eq!(arrange(4, 60.0, 400.0), (1, 4));
        assert_eq!(arrange(8, 300.0, 300.0), (2, 4));
    }
}
