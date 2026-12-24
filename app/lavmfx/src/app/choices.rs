//! Dropdowns that aren't composition parameters, as control addresses, so
//! MIDI, keys, OSC and signals reach them like any other control.
//!
//! The app's view, outside `/composition` (not part of the show):
//! - `/lavmfx/previews/<m>/source`: what a Preview Monitor shows
//! - `/lavmfx/layerpanels/<m>/layer`, `/lavmfx/grouppanels/<m>/group`: what a
//!   Layer / Group panel shows (option 1 = the selected one)
//! - `/lavmfx/timeline/snap`: the timeline's beat snap
//! - `/lavmfx/screens/<s>/slices/<n>/source`: what slice n of screen s
//!   shows (the output setup is the machine's, not the show's)
//!
//! The show's own lists, saved in the composition:
//! - `/composition/cuelist/autoorder`: In order, Reverse, Random
//! - `/composition/cuelist/<n>/curve`: cue n's fade curve
//! - `/composition/timeline/source`: where show time comes from
//! - `/composition/timecode/source`, `…/fps`: what Timecode out sends (a
//!   setting of this machine, next to the Start / Reset buttons' addresses)
//! - `/composition/signals/<name>/<list>`: a signal's own lists: an LFO's
//!   `wave`, `unit`, `mode`; a sequencer's `advance`, `direction`; a
//!   sequencer track's `glide`; a looper's `source`, `bars`, `quantise`
//! - `/composition/timeline/tracks/<n>/layer`: the layer track n plays on
//!   (option 1 = no layer)
//! - `<parameter>/drive/source`, `…/drive/direction`, `…/drive/mode`,
//!   `…/drive/link`, `…/drive/fftchannel`: a parameter's animation (its P
//!   menu): the source, a timeline's direction and play mode, a dashboard
//!   link, the External FFT input channel (option 1 = All);
//!   `…/drive/backward`, `…/pause`, `…/forward`: the direction buttons
//!
//! A value picks an option the way every list does
//! ([`control::pick_option`]): 0..1 sweeps over the options in menu order,
//! a press steps to the next, a number from 1 or a name picks one. Each
//! list comes from one function or table that its dropdown draws from too,
//! so the menu, the sweep and the names can't drift apart.

use lavmfx_core::control::{self, Outcome, Value, norm};

use super::LavmfxApp;
use super::dock::PreviewSource;

/// Address of Preview Monitor `m`'s source (0: the Preview Monitor).
pub fn preview_address(m: usize) -> String {
    format!("/lavmfx/previews/{}/source", m + 1)
}

/// Address of what Layer panel `m` (or Group panel, `group`) shows.
pub fn panel_address(m: usize, group: bool) -> String {
    match group {
        true => format!("/lavmfx/grouppanels/{}/group", m + 1),
        false => format!("/lavmfx/layerpanels/{}/layer", m + 1),
    }
}

/// An address as [`norm`]ed segments (`/lavmfx/previews/2/source` →
/// `["lavmfx", "previews", "2", "source"]`).
fn segments(address: &str) -> Vec<String> {
    address.split('/').filter(|s| !s.is_empty()).map(norm).collect()
}

/// A list index from a 1-based address segment.
fn index(seg: &str) -> Option<usize> {
    seg.parse::<usize>().ok()?.checked_sub(1)
}

/// One of a fixed table's options picked by `v`, from `cur`.
fn pick_from<T: Copy + PartialEq>(all: &[(T, &str)], cur: T, v: &Value) -> Option<T> {
    let at = all.iter().position(|(x, _)| *x == cur).unwrap_or(0);
    let by_name = |s: &str| all.iter().position(|(_, n)| norm(n) == norm(s));
    // A name first: some are numbers ("30" fps is not the 30th option).
    if let Value::Str(s) = v
        && let Some(i) = by_name(s)
    {
        return Some(all[i].0);
    }
    control::pick_option(all.len(), at, v, by_name).map(|i| all[i].0)
}

/// The cue list's Auto order, as its dropdown lists it: (random, reverse).
pub(super) const AUTO_ORDER: [((bool, bool), &str); 3] = [
    ((false, false), "In order"),
    ((false, true), "Reverse"),
    ((true, false), "Random"),
];

/// The Auto order `a` is set to (Random ignores reverse).
pub(super) fn auto_order(a: &lavmfx_core::showcues::AutoPlay) -> (bool, bool) {
    (a.random, a.reverse && !a.random)
}

/// `Changed` when a pick was made and set, else `Ignored`.
fn changed(set: bool) -> Outcome {
    if set { Outcome::Changed } else { Outcome::Ignored }
}

impl LavmfxApp {
    /// What a Preview Monitor can show, in menu order.
    pub(super) fn preview_options(&self) -> Vec<PreviewSource> {
        let mut o = vec![PreviewSource::Clip, PreviewSource::Composition];
        if !self.comp.layers.is_empty() {
            o.push(PreviewSource::SelectedLayer);
        }
        // Top layer first, as in the grid.
        o.extend((0..self.comp.layers.len()).rev().map(PreviewSource::Layer));
        o.extend((0..self.comp.layergroups.len()).map(PreviewSource::Group));
        o
    }

    /// The names a Preview Monitor's option answers to (as [`norm`] makes
    /// them): what the menu shows, and for a layer or group its own name
    /// and "Layer n" / "Group n"; "Selected layer" for the selected one.
    fn preview_names(&self, o: PreviewSource) -> Vec<String> {
        let mut n = vec![norm(&self.preview_source_name(o))];
        match o {
            PreviewSource::SelectedLayer => n.extend([norm("Selected layer"), norm("selected")]),
            PreviewSource::Layer(l) => {
                n.push(norm(&format!("Layer {}", l + 1)));
                n.extend(self.comp.layers.get(l).map(|x| norm(&x.name.value)));
            }
            PreviewSource::Group(g) => {
                n.push(norm(&format!("Group {}", g + 1)));
                n.extend(self.comp.layergroups.get(g).map(|x| norm(&x.name.value)));
            }
            _ => {}
        }
        n
    }

    /// The options of timeline track `t`'s layer list: no layer, then each
    /// layer from layer 1, with the names it answers to.
    pub(super) fn track_layer_options(&self) -> Vec<(Option<lavmfx_core::Id>, String)> {
        let mut o = vec![(None, "No layer".to_owned())];
        o.extend(self.comp.layers.iter().enumerate().map(|(i, l)| {
            let n = if l.name.value.is_empty() {
                format!("Layer {}", i + 1)
            } else {
                l.name.value.clone()
            };
            (Some(l.id), n)
        }));
        o
    }

    /// A value sent to one of the lists above; `None` for other addresses.
    pub(super) fn app_choice(&mut self, address: &str, v: &Value) -> Option<Outcome> {
        let segs = segments(address);
        let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
        Some(match refs.as_slice() {
            ["lavmfx", "previews", m, "source"] => {
                let m = index(m).filter(|&m| m < self.view.preview_sources.len())?;
                let opts = self.preview_options();
                let cur = opts
                    .iter()
                    .position(|o| *o == self.view.preview_sources[m])
                    .unwrap_or(0);
                let names: Vec<Vec<String>> = opts.iter().map(|o| self.preview_names(*o)).collect();
                let by_name = |s: &str| names.iter().position(|n| n.contains(&norm(s)));
                let pick = control::pick_option(opts.len(), cur, v, by_name);
                if let Some(i) = pick {
                    self.view.preview_sources[m] = opts[i];
                }
                changed(pick.is_some())
            }
            [
                "lavmfx",
                kind @ ("layerpanels" | "grouppanels"),
                m,
                what @ ("layer" | "group"),
            ] if (*kind == "grouppanels") == (*what == "group") => {
                let m = index(m).filter(|&m| m < self.layer_pins.len())?;
                let group = *kind == "grouppanels";
                // Option 1: the selected one; then each layer / group.
                let (count, cur) = if group {
                    (self.comp.layergroups.len(), self.group_pin(m))
                } else {
                    (self.comp.layers.len(), self.layer_pin(m))
                };
                let name_of = |i: usize| {
                    let n = if group {
                        self.comp.layergroups.get(i).map(|g| &g.name.value)
                    } else {
                        self.comp.layers.get(i).map(|l| &l.name.value)
                    };
                    n.map(|n| norm(n))
                };
                let by_name = |s: &str| match norm(s).as_str() {
                    "selected" | "selectedlayer" | "selectedgroup" => Some(0),
                    s => (0..count).find(|&i| name_of(i).as_deref() == Some(s)).map(|i| i + 1),
                };
                let cur = cur.map_or(0, |i| i + 1);
                let pick = control::pick_option(count + 1, cur, v, by_name);
                if let Some(k) = pick {
                    self.set_panel_pin(m, group, k.checked_sub(1));
                }
                changed(pick.is_some())
            }
            ["lavmfx", "screens", sc, "slices", n, "source"] => {
                use lavmfx_core::sources::{RouteTarget, router_options};
                let opts = router_options(self.comp.layers.len(), self.comp.layergroups.len());
                let screen = self.outputs.setup.screens.get_mut(index(sc)?)?;
                let slice = screen.slices.get_mut(index(n)?)?;
                let cur = opts
                    .iter()
                    .position(|o| RouteTarget::parse(o) == slice.input_source)
                    .unwrap_or(0);
                let by_name = |t: &str| opts.iter().position(|o| norm(o) == norm(t));
                let pick = control::pick_option(opts.len(), cur, v, by_name);
                let to = pick.map(|i| RouteTarget::parse(&opts[i]));
                let new = to.is_some_and(|t| t != slice.input_source);
                if let Some(t) = to {
                    slice.input_source = t;
                }
                if new {
                    self.outputs.touch();
                }
                changed(pick.is_some())
            }
            ["lavmfx", "timeline", "snap"] => {
                let pick = pick_from(&super::timeline_ui::Snap::ALL, self.tl_view.snap, v);
                if let Some(s) = pick {
                    self.tl_view.snap = s;
                }
                changed(pick.is_some())
            }
            ["composition", "cuelist", "autoorder"] => {
                let a = &mut self.comp.cuelist.auto;
                let pick = pick_from(&AUTO_ORDER, auto_order(a), v);
                if let Some((random, reverse)) = pick {
                    (a.random, a.reverse) = (random, reverse);
                }
                changed(pick.is_some())
            }
            ["composition", "cuelist", n, "curve"] => {
                let cue = self.comp.cuelist.cues.get_mut(index(n)?)?;
                let pick = pick_from(&lavmfx_core::showcues::Curve::ALL, cue.curve, v);
                if let Some(c) = pick {
                    cue.curve = c;
                }
                changed(pick.is_some())
            }
            ["composition", "timeline", "source"] => {
                use lavmfx_core::timeline::TimeSource;
                let pick = pick_from(&TimeSource::ALL, self.comp.timeline.source, v);
                if let Some(s) = pick {
                    self.comp.timeline.source = s;
                }
                changed(pick.is_some())
            }
            ["composition", "timeline", "tracks", t, "layer"] => {
                let t = index(t).filter(|&t| t < self.comp.timeline.tracks.len())?;
                let opts = self.track_layer_options();
                let cur = opts
                    .iter()
                    .position(|(id, _)| *id == self.comp.timeline.tracks[t].layer)
                    .unwrap_or(0);
                let by_name = |s: &str| {
                    let s = norm(s);
                    (s == "none" || s == "nolayer").then_some(0).or_else(|| {
                        (opts.iter().enumerate().skip(1))
                            .find(|(i, (_, n))| norm(n) == s || norm(&format!("Layer {i}")) == s)
                            .map(|(i, _)| i)
                    })
                };
                let pick = control::pick_option(opts.len(), cur, v, by_name);
                if let Some(i) = pick {
                    self.comp.timeline.tracks[t].layer = opts[i].0;
                }
                changed(pick.is_some())
            }
            ["composition", "timecode", key @ ("source" | "fps")] => changed(self.timecode_choice(key, v)?),
            ["composition", "signals", name, key] => {
                let r = signal_choice(&mut self.comp.signals, name, key, v)?;
                changed(r)
            }
            [
                "composition",
                path @ ..,
                "drive",
                what @ ("source" | "direction" | "backward" | "pause" | "forward" | "mode" | "link" | "fftchannel"),
            ] => {
                let address = format!("/composition/{}", path.join("/"));
                let sel = self.control_selection();
                let channels = super::widgets::fft_channels();
                let what = *what;
                let r = control::with_range(&mut self.comp, &sel, &address, |p| {
                    let set = drive_choice(p, what, channels, v);
                    (set, set == Some(true))
                })?;
                match r {
                    Some(set) => changed(set),
                    None => Outcome::Ignored,
                }
            }
            _ => return None,
        })
    }
}

/// A value sent to a list of signal `name`'s: an LFO's `wave`, `unit`,
/// `mode`; a sequencer's `advance`, `direction`; a sequencer track's
/// `glide`; a looper's `source` (its Input fader, then each other signal),
/// `bars`, `quantise`. `None` when the signal has no such list.
fn signal_choice(s: &mut lavmfx_core::signal::Signals, name: &str, key: &str, v: &Value) -> Option<bool> {
    use lavmfx_core::signal::NodeKind;
    use lavmfx_core::signal::lfo::{LoopMode, Unit, Wave};
    use lavmfx_core::signal::looper::{Quantise, Source};
    use lavmfx_core::signal::seq::Advance;
    /// Set `x` to what `v` picks from `all`: whether it changed.
    fn set<T: Copy + PartialEq>(x: &mut T, all: &[(T, &str)], v: &Value) -> Option<bool> {
        let to = pick_from(all, *x, v)?;
        let new = to != *x;
        *x = to;
        Some(new)
    }
    let id = s.id_by_name(name)?;
    // What a looper can record, in its menu's order.
    let sources: Vec<(Source, String)> = std::iter::once((Source::Input, "Its Input fader".to_owned()))
        .chain(
            s.outputs()
                .into_iter()
                .filter(|o| o.id != id)
                .map(|o| (Source::Signal(o.id), o.name)),
        )
        .collect();
    if let Some(n) = s.node_mut(id) {
        return match (&mut n.kind, key) {
            (NodeKind::Lfo(l), "wave") => set(&mut l.wave, &Wave::ALL, v),
            (NodeKind::Lfo(l), "unit") => set(&mut l.unit, &Unit::ALL, v),
            (NodeKind::Lfo(l), "mode") => {
                let new = set(&mut l.mode, &LoopMode::ALL, v)?;
                // As the dropdown does: Once plays from the start.
                if new && l.mode == LoopMode::Once {
                    lavmfx_core::trigger::fire(l.restart.id);
                }
                Some(new)
            }
            (NodeKind::Sequencer(q), "advance") => set(&mut q.advance, &Advance::ALL, v),
            (NodeKind::Sequencer(q), "direction") => set(&mut q.direction, &lavmfx_core::chase::Direction::ALL, v),
            (NodeKind::Looper(l), "quantise") => set(&mut l.quantise, &Quantise::ALL, v),
            (NodeKind::Looper(l), "bars") => {
                let names: Vec<String> = super::signals_ui::BAR_CHOICES
                    .iter()
                    .map(|&b| super::signals_ui::bars_text(b))
                    .collect();
                let all: Vec<(u32, &str)> = super::signals_ui::BAR_CHOICES
                    .iter()
                    .zip(&names)
                    .map(|(&b, n)| (b, n.as_str()))
                    .collect();
                // "4" means four bars, not the fourth option.
                let v = match v {
                    Value::Str(t) => match t.trim().parse::<u32>() {
                        Ok(b) => Value::Str(super::signals_ui::bars_text(b)),
                        Err(_) => v.clone(),
                    },
                    _ => v.clone(),
                };
                set(&mut l.bars, &all, &v)
            }
            (NodeKind::Looper(l), "source") => {
                let cur = sources.iter().position(|(x, _)| *x == l.source).unwrap_or(0);
                let by_name = |t: &str| match norm(t).as_str() {
                    "input" => Some(0),
                    t => sources.iter().position(|(_, n)| norm(n) == t),
                };
                let to = sources
                    .get(control::pick_option(sources.len(), cur, v, by_name)?)?
                    .0
                    .clone();
                let new = to != l.source;
                l.source = to;
                Some(new)
            }
            _ => None,
        };
    }
    // A sequencer's track.
    let track = s.nodes.iter_mut().find_map(|n| match &mut n.kind {
        NodeKind::Sequencer(q) => q.tracks.iter_mut().find(|t| t.id == id),
        _ => None,
    })?;
    match key {
        "glide" => set(&mut track.glide, &lavmfx_core::drive::Curve::ALL, v),
        _ => None,
    }
}

/// The names of a dashboard link's options ("A", "B", …).
fn link_names() -> Vec<String> {
    (0..lavmfx_core::drive::LINKS)
        .map(lavmfx_core::drive::link_key)
        .collect()
}

/// A value sent to one of a parameter's animation lists (its P menu):
/// `source`, and the source's own `direction` and `mode` (a timeline's
/// play direction and mode), `link`
/// (a dashboard link) or `fftchannel` (External FFT; option 1 = All).
/// `Some(true)` when it changed, `Some(false)` when it picked what was
/// already set, `None` when nothing was picked or the list doesn't apply.
fn drive_choice(p: &mut lavmfx_core::RangeParam, what: &str, channels: usize, v: &Value) -> Option<bool> {
    use lavmfx_core::drive::{PlayMode, Source};
    if what == "source" {
        let cur = p.drive.as_ref().map_or(Source::Basic, |d| d.source);
        let to = pick_from(&Source::ALL, cur, v)?;
        if to != cur {
            p.set_source(to);
        }
        return Some(to != cur);
    }
    let d = p.drive.as_mut().filter(|d| d.source != Source::Basic)?;
    match what {
        "mode" if matches!(d.source, Source::Timeline | Source::BpmSync) => {
            let to = pick_from(&PlayMode::ALL, d.mode, v)?;
            let new = to != d.mode;
            if new {
                d.mode = to;
                d.restart();
            }
            Some(new)
        }
        "link" if d.source == Source::Dashboard => {
            let names = link_names();
            let by_name = |s: &str| names.iter().position(|n| norm(n) == norm(s));
            let to = control::pick_option(names.len(), d.link, v, by_name)?;
            let new = to != d.link;
            d.link = to;
            Some(new)
        }
        "fftchannel" if d.source == Source::ExternalFft => {
            let n = channels.max(d.fft.channel as usize) + 1;
            let by_name = |s: &str| {
                let s = norm(s);
                (s == "all")
                    .then_some(0)
                    .or_else(|| s.strip_prefix("ch")?.parse::<usize>().ok().filter(|&c| c < n))
            };
            let to = control::pick_option(n, d.fft.channel as usize, v, by_name)? as u8;
            let new = to != d.fft.channel;
            d.fft.channel = to;
            Some(new)
        }
        "direction" | "backward" | "pause" | "forward" if matches!(d.source, Source::Timeline | Source::BpmSync) => {
            // The list, or one of its buttons (on a press).
            let to = match DIRECTIONS.iter().find(|(_, n)| norm(n) == what) {
                Some((dir, _)) => v.pressed().then_some(*dir)?,
                None => pick_from(&DIRECTIONS, d.direction, v)?,
            };
            let new = to != d.direction;
            d.direction = to;
            Some(new)
        }
        _ => None,
    }
}

/// A timeline's play direction, in the order of its buttons.
pub(super) const DIRECTIONS: [(lavmfx_core::drive::Direction, &str); 3] = [
    (lavmfx_core::drive::Direction::Backward, "Backward"),
    (lavmfx_core::drive::Direction::Pause, "Pause"),
    (lavmfx_core::drive::Direction::Forward, "Forward"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_tables() {
        assert_eq!(segments(&preview_address(1)), ["lavmfx", "previews", "2", "source"]);
        assert_eq!(
            segments(&panel_address(0, true)),
            ["lavmfx", "grouppanels", "1", "group"]
        );
        assert_eq!(index("1"), Some(0));
        assert_eq!(index("0"), None, "numbers start at 1");
        use lavmfx_core::showcues::Curve;
        let c = Curve::ALL[0].0;
        assert_eq!(
            pick_from(&Curve::ALL, c, &Value::Trigger),
            Some(Curve::ALL[1].0),
            "a press: the next"
        );
        assert_eq!(
            pick_from(&Curve::ALL, c, &Value::Float(1.0)),
            Some(Curve::ALL[3].0),
            "a sweep's end: the last"
        );
        assert_eq!(
            pick_from(&Curve::ALL, c, &Value::Str("smooth".into())),
            Some(Curve::Smooth)
        );
        assert_eq!(pick_from(&Curve::ALL, c, &Value::Str("nope".into())), None);
        // Auto order: Random wins over reverse, as the dropdown shows it.
        let mut a = lavmfx_core::showcues::AutoPlay::default();
        (a.random, a.reverse) = (true, true);
        assert_eq!(auto_order(&a), (true, false));
        assert_eq!(
            pick_from(&AUTO_ORDER, auto_order(&a), &Value::Trigger),
            Some((false, false)),
            "wraps round"
        );
    }

    #[test]
    fn drive_lists() {
        use lavmfx_core::drive::{Direction, PlayMode, Source};
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.5);
        assert_eq!(
            drive_choice(&mut p, "mode", 2, &Value::Trigger),
            None,
            "no animation: nothing to set"
        );
        assert_eq!(
            drive_choice(&mut p, "source", 2, &Value::Str("timeline".into())),
            Some(true)
        );
        assert_eq!(p.drive.as_ref().map(|d| d.source), Some(Source::Timeline));
        assert_eq!(
            drive_choice(&mut p, "source", 2, &Value::Str("timeline".into())),
            Some(false),
            "already set"
        );
        assert_eq!(drive_choice(&mut p, "mode", 2, &Value::Float(1.0)), Some(true));
        assert_eq!(p.drive.as_ref().map(|d| d.mode), Some(PlayMode::Random));
        assert_eq!(
            drive_choice(&mut p, "link", 2, &Value::Trigger),
            None,
            "a link is a dashboard's"
        );
        assert_eq!(
            drive_choice(&mut p, "pause", 2, &Value::Bool(false)),
            None,
            "a release does nothing"
        );
        assert_eq!(drive_choice(&mut p, "pause", 2, &Value::Trigger), Some(true));
        assert_eq!(p.drive.as_ref().map(|d| d.direction), Some(Direction::Pause));
        drive_choice(&mut p, "source", 2, &Value::Str("External FFT".into()));
        assert_eq!(
            drive_choice(&mut p, "fftchannel", 2, &Value::Str("Ch 2".into())),
            Some(true)
        );
        assert_eq!(p.drive.as_ref().map(|d| d.fft.channel), Some(2));
        assert_eq!(
            drive_choice(&mut p, "fftchannel", 2, &Value::Trigger),
            Some(true),
            "wraps to All"
        );
        assert_eq!(p.drive.as_ref().map(|d| d.fft.channel), Some(0));
        drive_choice(&mut p, "source", 2, &Value::Str("Dashboard".into()));
        assert_eq!(
            drive_choice(&mut p, "link", 2, &Value::Str("Link 3".into())),
            Some(true)
        );
        assert_eq!(p.drive.as_ref().map(|d| d.link), Some(2));
    }
}
