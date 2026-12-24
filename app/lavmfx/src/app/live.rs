//! Live control (M7): control addresses from keyboard shortcuts (later
//! OSC / MIDI / REST), quantised clip launch (Beat Snap), composition undo.

use std::time::Instant;

use eframe::egui::{self, Key};
use lavmfx_core::Id;
use lavmfx_core::control::{self, Action, CueTarget, Outcome, Selection, Value};

use super::LavmfxApp;

/// What a shortcut does to its address.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum KeyKind {
    /// Press = trigger (commands; booleans toggle; choices step).
    Trigger,
    /// Range param: flip between `min` and `max` (normalised 0..1).
    Toggle { min: f64, max: f64 },
    /// Add units (tempo −/+).
    Step(f64),
    /// MIDI fader / knob: the control's position (0..1) is the value.
    Absolute,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct KeyShortcut {
    #[serde(with = "key_name")]
    pub key: Key,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub address: String,
    pub kind: KeyKind,
}

/// egui keys stored by name ("Q", "1", "ArrowLeft"…).
mod key_name {
    use eframe::egui::Key;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(k: &Key, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(k.name())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        let n = String::deserialize(d)?;
        Key::from_name(&n).ok_or_else(|| D::Error::custom(format!("unknown key {n}")))
    }
}

/// The default keyboard map.
pub fn default_keys() -> Vec<KeyShortcut> {
    let mut v = Vec::new();
    let mut add = |key, shift, ctrl, address: &str, kind| {
        v.push(KeyShortcut {
            key,
            shift,
            ctrl,
            alt: false,
            address: address.into(),
            kind,
        })
    };
    use KeyKind::*;
    let digits = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ];
    for (i, k) in digits.iter().enumerate() {
        add(
            *k,
            true,
            false,
            &format!("/composition/columns/{}/connect", i + 1),
            Trigger,
        );
    }
    for (i, k) in digits.iter().take(3).enumerate() {
        add(
            *k,
            false,
            false,
            &format!("/composition/layers/{}/select", i + 1),
            Trigger,
        );
    }
    let row = [Key::Q, Key::W, Key::E, Key::R, Key::T, Key::Y, Key::U, Key::I];
    for (i, k) in row.iter().enumerate() {
        add(
            *k,
            false,
            false,
            &format!("/composition/selectedlayer/clips/{}/connect", i + 1),
            Trigger,
        );
    }
    add(
        Key::ArrowLeft,
        false,
        false,
        "/composition/selectedlayer/connectprevclip",
        Trigger,
    );
    add(
        Key::ArrowRight,
        false,
        false,
        "/composition/selectedlayer/connectnextclip",
        Trigger,
    );
    add(Key::ArrowLeft, true, false, "/composition/connectprevcolumn", Trigger);
    add(Key::ArrowRight, true, false, "/composition/connectnextcolumn", Trigger);
    add(Key::ArrowLeft, true, true, "/composition/selectprevdeck", Trigger);
    add(Key::ArrowRight, true, true, "/composition/selectnextdeck", Trigger);
    add(
        Key::Space,
        false,
        false,
        "/composition/tempocontroller/tempotap",
        Trigger,
    );
    add(
        Key::Comma,
        false,
        false,
        "/composition/tempocontroller/tempo",
        Step(-1.0),
    );
    add(
        Key::Period,
        false,
        false,
        "/composition/tempocontroller/tempo",
        Step(1.0),
    );
    add(Key::Slash, false, false, "/composition/tempocontroller/resync", Trigger);
    add(Key::B, false, false, "/composition/selectedlayer/bypassed", Trigger);
    add(Key::S, false, false, "/composition/selectedlayer/solo", Trigger);
    add(Key::X, false, false, "/composition/selectedlayer/clear", Trigger);
    add(Key::X, true, false, "/composition/disconnectall", Trigger);
    add(Key::B, true, false, "/composition/bypassed", Trigger);
    let full = Toggle { min: 0.0, max: 1.0 };
    add(
        Key::A,
        false,
        false,
        "/composition/selectedlayer/audio/volume",
        Toggle { min: 0.063, max: 1.0 },
    );
    add(Key::M, false, false, "/composition/selectedlayer/master", full);
    add(Key::V, false, false, "/composition/selectedlayer/video/opacity", full);
    add(Key::M, true, false, "/composition/master", full);
    v
}

/// Debug (with `LAVMFX_SCREENSHOT`): `LAVMFX_SCREENSHOT_KEYS="1.0:X,2.0:shift+Num1,3:ctrl+Z,4:click 400 300"`
/// presses each key (or clicks there) once at that many seconds after start.
/// Pointer steps: `click X Y`, `down X Y`, `move X Y`, `up X Y` (a drag is
/// down, a few moves, up), each optionally after `ctrl+` / `shift+` / `alt+`.
pub fn probe_keys(started: Instant, raw: &mut egui::RawInput) {
    use std::sync::Mutex;
    static DONE: Mutex<usize> = Mutex::new(0);
    // Modifiers of the last step are let go a frame later (egui keeps the
    // last state it saw in a frame, and the step's frame must see them).
    static RELEASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Ok(spec) = std::env::var("LAVMFX_SCREENSHOT_KEYS") else {
        return;
    };
    if RELEASE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    }
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    let t = started.elapsed().as_secs_f64();
    for item in spec.split(',').skip(*done) {
        let Some((at, keys)) = item.split_once(':') else { break };
        if at.trim().parse::<f64>().unwrap_or(f64::MAX) > t {
            break;
        }
        *done += 1;
        // Pointer steps, with optional modifiers in front.
        let (mods, last) = keys.trim().rsplit_once('+').unwrap_or(("", keys.trim()));
        if let Some((verb, xy)) = last.split_once(' ')
            && matches!(verb, "click" | "rclick" | "down" | "move" | "up")
        {
            let mut modifiers = egui::Modifiers::NONE;
            for m in mods.split('+').map(|m| m.trim().to_ascii_lowercase()) {
                match m.as_str() {
                    "shift" => modifiers.shift = true,
                    "ctrl" => {
                        modifiers.ctrl = true;
                        modifiers.command = true;
                    }
                    "alt" => modifiers.alt = true,
                    _ => {}
                }
            }
            let mut it = xy.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
            if let (Some(x), Some(y)) = (it.next(), it.next()) {
                let pos = egui::pos2(x, y);
                raw.events.push(egui::Event::ModifiersChanged(modifiers));
                raw.events.push(egui::Event::PointerMoved(pos));
                let presses: &[bool] = match verb {
                    "click" | "rclick" => &[true, false],
                    "down" => &[true],
                    "up" => &[false],
                    _ => &[],
                };
                for &pressed in presses {
                    raw.events.push(egui::Event::PointerButton {
                        pos,
                        button: if verb == "rclick" {
                            egui::PointerButton::Secondary
                        } else {
                            egui::PointerButton::Primary
                        },
                        pressed,
                        modifiers,
                    });
                }
                // The modifiers aren't held any longer than the step.
                if verb != "down" {
                    RELEASE.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            continue;
        }
        let mut modifiers = egui::Modifiers::NONE;
        let mut key = None;
        for part in keys.split('+') {
            match part.trim().to_ascii_lowercase().as_str() {
                "shift" => modifiers.shift = true,
                "ctrl" => {
                    modifiers.ctrl = true;
                    modifiers.command = true;
                }
                "alt" => modifiers.alt = true,
                _ => key = Key::from_name(part.trim()),
            }
        }
        let Some(key) = key else { continue };
        raw.events.push(egui::Event::ModifiersChanged(modifiers));
        RELEASE.store(true, std::sync::atomic::Ordering::Relaxed);
        for pressed in [true, false] {
            raw.events.push(egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            });
        }
    }
}

/// Beats per Beat Snap option ("None" = 0).
pub(super) fn snap_beats(name: &str) -> f64 {
    match name {
        "8 Bars" => 32.0,
        "4 Bars" => 16.0,
        "2 Bars" => 8.0,
        "1 Bar" => 4.0,
        "1/2 Bar" => 2.0,
        "1/4 Bar" => 1.0,
        _ => 0.0,
    }
}

/// Says that a launch waits, how long and why, so it isn't taken for lag.
fn waiting_text(what: &str, beats: f64, snap: f64, bpm: f64) -> String {
    let secs = beats * 60.0 / bpm.max(1.0);
    let every = match snap {
        s if s > 4.0 => format!("{} bars", s / 4.0),
        4.0 => "bar".into(),
        1.0 => "beat".into(),
        s => format!("{s} beats"),
    };
    format!("{what} starts in {secs:.1} s (Beat Snap: every {every})")
}

/// First beat on the `snap` grid at or after `beats` (a press just after a
/// boundary still counts as on it).
pub fn next_snap(beats: f64, snap: f64) -> f64 {
    const LATE: f64 = 0.05;
    let k = (beats / snap).floor();
    if beats - k * snap < LATE {
        beats
    } else {
        (k + 1.0) * snap
    }
}

/// A launch waiting for its Beat Snap boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Launch {
    Clip { layer: usize, column: usize, clip: Id },
    Column(usize),
}

impl LavmfxApp {
    pub(super) fn control_selection(&self) -> Selection {
        Selection {
            layer: self
                .selected_layer
                .or(self.focus_layer())
                .or((!self.comp.layers.is_empty()).then_some(0)),
            clip: self.selected_clip,
            group: self.selected_group,
        }
    }

    /// Send `v` to a control address (keyboard, OSC, MIDI, REST all end here).
    pub(crate) fn control(&mut self, address: &str, v: Value) -> Outcome {
        let out = self.control_quiet(address, v);
        self.history_poke = Some(Instant::now());
        out
    }

    /// [`control`](Self::control) without asking for an undo step (signal
    /// links: a signal moving things isn't an edit).
    pub(crate) fn control_quiet(&mut self, address: &str, v: Value) -> Outcome {
        // The app's own lists (`/lavmfx/…`): not the composition's.
        if let Some(out) = self.app_choice(address, &v) {
            return out;
        }
        let sel = self.control_selection();
        let out = control::apply(&mut self.comp, &sel, address, &v);
        log::debug!("control {address} {v:?} → {out:?}");
        match &out {
            Outcome::Action(a) => self.run_action(a.clone()),
            Outcome::Changed => {
                let bpm = self.comp.tempo_controller.tempo.value;
                if (bpm - self.clock.bpm).abs() > 1e-9 {
                    self.clock.set_bpm(bpm);
                }
            }
            _ => {}
        }
        out
    }

    fn run_action(&mut self, a: Action) {
        let layers = self.comp.layers.len();
        let cols = self.comp.columns.len();
        match a {
            Action::ConnectClip { layer, column, on } => {
                if on && layer < layers {
                    self.trigger(layer, column);
                }
            }
            Action::ClearClip { layer, column } => {
                if layer < layers && column < cols {
                    self.eject(layer, column);
                }
            }
            Action::SelectClip { layer, column } => {
                if layer < layers && column < cols {
                    self.select_only((layer, column));
                }
            }
            Action::ConnectColumn(c) => {
                if c < cols {
                    self.launch_column(c);
                }
            }
            // A fader over the slots: each once, gaps passed over. What it
            // launched last counts, not what plays: a layer cleared (or
            // given another clip) by hand stays so until the fader is on
            // another slot.
            Action::SweepClip { layer, column } => {
                let Some(l) = self.comp.layers.get(layer) else { return };
                let Some(clip) = l.clips.get(column).filter(|c| !c.is_empty()).map(|c| c.id) else {
                    return;
                };
                if self.swept_clips.insert(l.id, clip) != Some(clip) {
                    self.trigger(layer, column);
                }
            }
            Action::SweepColumn(c) => {
                let Some(id) = self.comp.columns.get(c).map(|c| c.id) else {
                    return;
                };
                if self.swept_column.replace(id) != Some(id) {
                    self.launch_column(c);
                }
            }
            Action::ConnectPrevColumn | Action::ConnectNextColumn => {
                let deck = self.comp.active_deck();
                let cur = self.launched_column.filter(|(d, _)| *d == deck).map(|(_, c)| c);
                // The spare column on the right is never launched.
                let n = cols.saturating_sub(1).max(1);
                let next = match (cur, a == Action::ConnectNextColumn) {
                    (None, _) => 0,
                    (Some(c), true) => (c + 1) % n,
                    (Some(c), false) => (c + n - 1) % n,
                };
                self.launch_column(next);
            }
            Action::ConnectPrevClip(l) | Action::ConnectNextClip(l) => {
                let fwd = matches!(a, Action::ConnectNextClip(_));
                let Some(layer) = self.comp.layers.get(l) else { return };
                let filled: Vec<usize> = (0..layer.clips.len()).filter(|&c| !layer.clips[c].is_empty()).collect();
                if filled.is_empty() {
                    return;
                }
                let cur = self.latest_column(l);
                self.trigger(l, step_column(&filled, cur, fwd));
            }
            Action::ClearLayer(l) => {
                if l < layers {
                    self.launch_queue
                        .retain(|(_, q)| !matches!(q, Launch::Clip { layer, .. } if *layer == l));
                    self.stop_layer(l);
                }
            }
            Action::DisconnectAll => {
                self.launch_queue.clear();
                for l in 0..layers {
                    self.stop_layer(l);
                }
                self.launched_column = None;
            }
            Action::SelectLayer(l) => {
                if l < layers {
                    self.pick_layer(l);
                }
            }
            Action::SelectGroup(g) => {
                if g < self.comp.layergroups.len() {
                    self.selected_group = Some(g);
                }
            }
            Action::SweepGroup(g) => {
                let Some(id) = self.comp.layergroups.get(g).map(|g| g.id) else {
                    return;
                };
                if self.swept_group.replace(id) != Some(id) {
                    self.selected_group = Some(g);
                }
            }
            Action::SelectPrevGroup | Action::SelectNextGroup => {
                let n = self.comp.layergroups.len();
                if n == 0 {
                    return;
                }
                let next = a == Action::SelectNextGroup;
                self.selected_group = Some(match self.selected_group.filter(|&g| g < n) {
                    Some(g) if next => (g + 1) % n,
                    Some(g) => (g + n - 1) % n,
                    None if next => 0,
                    None => n - 1,
                });
            }
            Action::Group(c) => self.group_cmd(c),
            Action::SelectDeck(d) => self.select_deck(d),
            Action::SelectPrevDeck | Action::SelectNextDeck => {
                let n = self.comp.decks.len().max(1);
                let cur = self.comp.active_deck();
                let d = if a == Action::SelectNextDeck {
                    (cur + 1) % n
                } else {
                    (cur + n - 1) % n
                };
                self.select_deck(d);
            }
            Action::TempoTap => {
                self.tap_flash = Some(Instant::now());
                if let Some(b) = self.clock.tap() {
                    self.comp.tempo_controller.tempo.set(b);
                    self.clock.set_bpm(self.comp.tempo_controller.tempo.value);
                }
            }
            Action::Resync => self.resync(),
            Action::Tempo(c) => self.tempo_cmd(c),
            Action::ToggleRecord => self.toggle_recording(),
            Action::RecallCue(t) => self.step_cue(t),
            Action::ToggleCueAuto => self.set_cue_auto(!self.cue_state.auto),
            Action::Timecode(c) => self.timecode_cmd(c),
            Action::Timeline(c) => self.timeline_cmd(c),
            Action::JumpCue { layer, column, cue } => self.jump_cue(layer, column, cue),
            Action::SetCue { layer, column, cue } => self.set_cue_here(layer, column, cue),
            Action::Bin { bin, cmd } => self.bin_cmd(bin, cmd),
        }
    }

    /// The clip a cue command means: `column`, or the layer's playing clip.
    fn cue_clip(&self, layer: usize, column: Option<usize>) -> Option<usize> {
        column.or_else(|| {
            let pb = self.playing.get(layer)?.as_ref()?;
            (pb.slot.deck == self.comp.active_deck()).then_some(pb.slot.col)
        })
    }

    /// Where clip (layer, column) is in its file, when it's the one playing.
    fn playing_offset(&self, layer: usize, column: usize) -> Option<f64> {
        let pb = self.playing.get(layer)?.as_ref()?;
        let clip = self.comp.layers.get(layer)?.clips.get(column)?;
        (pb.slot.clip == clip.id && pb.slot.deck == self.comp.active_deck()).then(|| pb.offset())
    }

    /// Jump to a cue. A clip that isn't playing starts first, then jumps.
    fn jump_cue(&mut self, layer: usize, column: Option<usize>, cue: CueTarget) {
        let Some(col) = self.cue_clip(layer, column) else {
            return;
        };
        let Some(clip) = self.comp.layers.get(layer).and_then(|l| l.clips.get(col)) else {
            return;
        };
        let pos = self.playing_offset(layer, col);
        let t = match cue {
            CueTarget::Index(i) => clip.cues.get(i),
            CueTarget::Next => clip.next_cue(pos.unwrap_or(f64::NEG_INFINITY)),
            CueTarget::Prev => clip.prev_cue(pos.unwrap_or(f64::INFINITY)),
        }
        .map(|c| c.time);
        let Some(t) = t else { return };
        if pos.is_some() {
            if let Some(pb) = self.playing.get_mut(layer).and_then(Option::as_mut) {
                pb.scrub_to(t);
            }
        } else {
            let id = clip.id;
            self.trigger(layer, col);
            self.cue_seek.push((layer, id, t, Instant::now()));
        }
    }

    /// Why `a` did nothing, for callers that can't see the grid (REST, MCP).
    pub(super) fn action_refusal(&self, a: &Action) -> Option<String> {
        let (layer, column) = match *a {
            Action::ConnectClip { layer, column, .. } => (layer, Some(column)),
            Action::JumpCue { layer, column, .. } | Action::SetCue { layer, column, .. } => (layer, column),
            _ => return None,
        };
        let Some(l) = self.comp.layers.get(layer) else {
            return Some(format!("no layer {} (there are {})", layer + 1, self.comp.layers.len()));
        };
        if let Some(c) = column.filter(|&c| c >= l.clips.len()) {
            return Some(format!("no column {} (there are {})", c + 1, l.clips.len()));
        }
        if matches!(a, Action::ConnectClip { .. }) {
            return None;
        }
        let Some(col) = self.cue_clip(layer, column) else {
            return Some(format!("no clip of the grid plays on layer {}", layer + 1));
        };
        match a {
            Action::JumpCue { cue, .. } => {
                let n = l.clips.get(col).map_or(0, |c| c.cues.len());
                match cue {
                    CueTarget::Index(i) if *i >= n => Some(format!("cue {} isn't set: the clip has {n} cues", i + 1)),
                    _ if n == 0 => Some("the clip has no cues".into()),
                    _ => None,
                }
            }
            _ if self.playing_offset(layer, col).is_none() => {
                Some("the clip isn't playing: a cue is set at its playhead".into())
            }
            _ => None,
        }
    }

    /// Set a cue at the playhead of the playing clip (a new one when `cue`
    /// is None or past the last).
    fn set_cue_here(&mut self, layer: usize, column: Option<usize>, cue: Option<usize>) {
        let Some(col) = self.cue_clip(layer, column) else {
            return;
        };
        let Some(pos) = self.playing_offset(layer, col) else {
            return;
        };
        let clip = &mut self.comp.layers[layer].clips[col];
        match cue.filter(|&i| i < clip.cues.len()) {
            Some(i) => {
                clip.set_cue(i, pos);
            }
            None => {
                clip.add_cue(pos);
            }
        }
    }

    /// Jumps waiting for their clip to start (see `jump_cue`).
    pub(super) fn tick_cue_seek(&mut self) {
        if self.cue_seek.is_empty() {
            return;
        }
        let mut wait = Vec::new();
        for (li, id, t, since) in std::mem::take(&mut self.cue_seek) {
            match self.playing.get_mut(li).and_then(Option::as_mut) {
                Some(pb) if pb.slot.clip == id => pb.scrub_to(t),
                _ if since.elapsed() < CUE_SEEK_WAIT => wait.push((li, id, t, since)),
                _ => {}
            }
        }
        self.cue_seek = wait;
    }

    /// Keyboard shortcuts (not while a text field has focus or keys are being learnt).
    pub(super) fn key_shortcuts(&mut self, ctx: &egui::Context) {
        // Panel buttons held by a key let go with it (also when a text field
        // took the keyboard meanwhile, or the window lost it).
        let up = ctx.input(|i| {
            let up = |k: &Key| {
                !i.focused
                    || i.events.iter().any(|e| {
                        matches!(e, egui::Event::Key { key, physical_key, pressed: false, .. }
                            if physical_key.unwrap_or(*key) == *k)
                    })
            };
            self.held_keys.extract_if(.., |(k, _)| up(k)).collect::<Vec<_>>()
        });
        for (_, address) in up {
            self.control(&address, Value::Bool(false));
        }
        if ctx.egui_wants_keyboard_input() || self.learn.is_some() {
            return;
        }
        let mut hits = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat,
                    modifiers,
                } = e
                else {
                    return true;
                };
                let k = physical_key.unwrap_or(*key);
                let found = self.shortcuts.keys.iter().position(|s| {
                    s.key == k && s.shift == modifiers.shift && s.ctrl == modifiers.command && s.alt == modifiers.alt
                });
                match found {
                    Some(n) => {
                        if !repeat {
                            hits.push(n);
                        }
                        false
                    }
                    None => true,
                }
            })
        });
        for n in hits {
            let s = self.shortcuts.keys[n].clone();
            let mut v = self.shortcut_value(&s.address, s.kind, 1.0);
            if v == Value::Trigger && super::shortcuts::holds(&s.address) {
                v = Value::Bool(true);
                self.held_keys.push((s.key, s.address.clone()));
            }
            self.control(&s.address, v);
        }
    }

    /// Value a shortcut of `kind` sends; `pos` = MIDI position 0..1 (keys: 1).
    pub(super) fn shortcut_value(&mut self, address: &str, kind: KeyKind, pos: f64) -> Value {
        match kind {
            KeyKind::Trigger => Value::Trigger,
            KeyKind::Step(d) => Value::Step(d),
            KeyKind::Absolute => Value::Float(pos),
            KeyKind::Toggle { min, max } => {
                let sel = self.control_selection();
                match control::read(&mut self.comp, &sel, address) {
                    Some(Value::Float(f)) if f >= (min + max) * 0.5 => Value::Float(min),
                    _ => Value::Float(max),
                }
            }
        }
    }

    /// Bar 1 now (with Link: for every app in the session).
    pub(super) fn resync(&mut self) {
        match self.link.as_mut().filter(|l| l.enabled()) {
            Some(l) => {
                l.restart_bar();
                // In step with the session again.
                self.clock.unfollow();
            }
            None => {
                self.resync_midi_clock();
                self.clock.resync();
            }
        }
        // LFOs and sequencers start again on the new bar 1 (next frame,
        // once the clock has jumped).
        self.resync_signals = true;
    }

    /// Ableton Link: the session's tempo and beat drive our clock; our
    /// tempo changes (typed, tapped) go to the session.
    pub(super) fn tick_link(&mut self) {
        if !self.prefs.ableton_link {
            if let Some(l) = &mut self.link {
                l.set_enabled(false);
            }
            return;
        }
        let bpm = self.comp.tempo_controller.tempo.value;
        let l = self.link.get_or_insert_with(|| lavmfx_io::link::Link::new(bpm));
        l.set_enabled(true);
        let (tempo, beat) = l.sync(bpm);
        if !self.clock.paused() {
            self.comp.tempo_controller.tempo.set(tempo);
            self.clock.follow(self.comp.tempo_controller.tempo.value, beat);
        }
    }

    /// Peers in the Link session (toolbar).
    pub(super) fn link_peers(&self) -> Option<u64> {
        self.link.as_ref().filter(|l| l.enabled()).map(|l| l.peers())
    }

    // ------------------------------------------------------------ Beat Snap

    /// Beat Snap of slot (layer, column): the clip's, or the composition's.
    fn clip_snap(&self, li: usize, ci: usize) -> f64 {
        let comp = &self.comp.clipbeatsnap.value;
        match self.comp.layers.get(li).and_then(|l| l.clips.get(ci)) {
            Some(c) if c.beatsnap.value != "Composition Determined" => snap_beats(&c.beatsnap.value),
            _ => snap_beats(comp),
        }
    }

    /// Wait for the Beat Snap boundary, or run `l` now. True if queued.
    pub(super) fn queue_launch(&mut self, l: Launch) -> bool {
        let snap = match l {
            Launch::Clip { layer, column, .. } => self.clip_snap(layer, column),
            Launch::Column(_) => snap_beats(&self.comp.clipbeatsnap.value),
        };
        if snap <= 0.0 || self.clock.paused() {
            return false;
        }
        let now = self.clock.beats();
        let at = next_snap(now, snap);
        if at <= now {
            return false;
        }
        // A newer press replaces what waits on the same layer / column.
        self.launch_queue.retain(|(_, q)| match (q, &l) {
            (Launch::Clip { layer: a, .. }, Launch::Clip { layer: b, .. }) => a != b,
            (Launch::Column(_), Launch::Column(_)) => false,
            _ => true,
        });
        self.launch_queue.push((at, l));
        self.launch_deck = Some(self.comp.active_deck());
        let what = match l {
            Launch::Clip { layer, .. } => format!("Layer {}: the next clip", layer + 1),
            Launch::Column(c) => format!("Column {}", c + 1),
        };
        self.status = waiting_text(&what, at - now, snap, self.clock.bpm);
        true
    }

    /// Beat detection, once a frame before the drives: whether a beat came
    /// since the last frame, Follow tempo, and autopilot changes waiting for it.
    pub(super) fn tick_beat(&mut self) {
        let onsets = self.audio.beat_onsets();
        self.beat_now = onsets.is_some_and(|n| n != self.beat_seen);
        if let Some(n) = onsets {
            self.beat_seen = n;
        }
        if self.prefs.audio.follow_tempo
            && !self.follows_midi_clock()
            && let Some(t) = self.audio.detected_tempo()
        {
            let tempo = &mut self.comp.tempo_controller.tempo;
            if (t - tempo.value).abs() >= FOLLOW_TEMPO_STEP {
                tempo.set((t * 10.0).round() / 10.0);
                self.clock.set_bpm(tempo.value);
            }
        }
        if self.beat_launch.is_empty() {
            return;
        }
        // Without FFT input nothing would come: change at once.
        let beat = self.beat_now || onsets.is_none();
        let now = self.clock.beats();
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.beat_launch)
            .into_iter()
            .partition(|&(_, _, _, latest)| beat || now >= latest);
        self.beat_launch = wait;
        for (li, col, id, _) in due {
            let same = self
                .comp
                .layers
                .get(li)
                .and_then(|l| l.clips.get(col))
                .is_some_and(|c| c.id == id);
            if same {
                log::debug!("autopilot on beat: layer {} → column {}", li + 1, col + 1);
                self.trigger_now(li, col);
            }
        }
    }

    /// Autopilot: a layer whose clip has played its Loops (× its length; a
    /// still image: × 4 beats) moves to the next / previous / a random filled
    /// clip on the next bar (clip Action can override). Only the deck on
    /// view; not while a clip is opening or a launch waits on the layer.
    pub(super) fn tick_autopilot(&mut self) {
        use lavmfx_core::autopilot::{after, pick};
        let deck = self.comp.active_deck();
        let bpm = self.clock.bpm;
        for li in 0..self.playing.len() {
            let Some(pb) = &self.playing[li] else { continue };
            if pb.slot.deck != deck || self.opening.get(li).is_some_and(Option::is_some) {
                continue;
            }
            if self
                .launch_queue
                .iter()
                .any(|(_, l)| matches!(l, Launch::Clip { layer, .. } if *layer == li))
                || self.beat_launch.iter().any(|b| b.0 == li)
            {
                continue;
            }
            let Some(layer) = self.comp.layers.get(li) else {
                continue;
            };
            let on_beat = layer.autopilot_on_beat();
            let Some(clip) = layer.clips.get(pb.slot.col).filter(|c| c.id == pb.slot.clip) else {
                continue;
            };
            let Some(step) = after(layer, clip) else { continue };
            if !autopilot_done(pb, clip, bpm) {
                continue;
            }
            let filled: Vec<usize> = layer
                .clips
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.is_empty() && !c.is_missing())
                .map(|(i, _)| i)
                .collect();
            let rnd = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let from = pb.slot.col;
            // Count again from here: a clip that fails to open isn't retried every frame.
            if let Some(pb) = &mut self.playing[li] {
                pb.played = 0.0;
            }
            let Some(col) = pick(&filled, from, step, rnd) else {
                continue;
            };
            log::debug!("autopilot: layer {} column {} → {}", li + 1, from + 1, col + 1);
            // Change on the bar (at once when the clock is stopped), or on
            // the next detected beat (On beat; on the second bar at the latest).
            let now = self.clock.beats();
            let at = next_snap(now, snap_beats("1 Bar"));
            if on_beat && self.audio.beat_onsets().is_some() {
                if let Some(c) = self.comp.layers.get(li).and_then(|l| l.clips.get(col)) {
                    self.beat_launch.push((li, col, c.id, at + BEAT_WAIT_BEATS));
                }
            } else if self.clock.paused() || at <= now {
                self.trigger_now(li, col);
            } else if let Some(c) = self.comp.layers.get(li).and_then(|l| l.clips.get(col)) {
                self.launch_queue.push((
                    at,
                    Launch::Clip {
                        layer: li,
                        column: col,
                        clip: c.id,
                    },
                ));
                self.launch_deck = Some(deck);
            }
        }
        self.tick_bin_autopilot();
    }

    /// Run launches whose boundary has come.
    pub(super) fn tick_launches(&mut self) {
        if self.launch_queue.is_empty() {
            return;
        }
        let deck = self.comp.active_deck();
        // A deck switch drops what waits (its slots are gone).
        if self.launch_deck != Some(deck) {
            self.launch_queue.clear();
            return;
        }
        let now = self.clock.beats();
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.launch_queue)
            .into_iter()
            .partition(|(at, _)| *at <= now || self.clock.paused());
        self.launch_queue = wait;
        for (_, l) in due {
            match l {
                Launch::Clip { layer, column, clip } => {
                    let same = self
                        .comp
                        .layers
                        .get(layer)
                        .and_then(|x| x.clips.get(column))
                        .map(|c| c.id);
                    if same == Some(clip) {
                        self.trigger_now(layer, column);
                    }
                }
                Launch::Column(c) => {
                    if c < self.comp.columns.len() {
                        self.launch_column_now(c);
                    }
                }
            }
        }
    }

    /// Column launched last on layer `l` of the active deck: waiting for its
    /// Beat Snap, else opening, else playing. Previous / Next step from it, so
    /// quick presses move on instead of asking for the same clip again.
    fn latest_column(&self, l: usize) -> Option<usize> {
        let deck = self.comp.active_deck();
        let waiting = (self.launch_deck == Some(deck))
            .then(|| {
                self.launch_queue.iter().rev().find_map(|(_, q)| match q {
                    Launch::Clip { layer, column, .. } if *layer == l => Some(*column),
                    _ => None,
                })
            })
            .flatten();
        let opening = self.opening.get(l).and_then(Option::as_ref).map(|o| o.slot);
        let playing = self.playing.get(l).and_then(Option::as_ref).map(|p| p.slot);
        waiting.or_else(|| {
            opening
                .into_iter()
                .chain(playing)
                .find(|s| s.deck == deck)
                .map(|s| s.col)
        })
    }

    /// Slot (layer, column) waits for its Beat Snap boundary.
    pub(super) fn is_queued(&self, li: usize, ci: usize) -> bool {
        self.launch_queue.iter().any(|(_, l)| match l {
            Launch::Clip { layer, column, .. } => (*layer, *column) == (li, ci),
            Launch::Column(c) => *c == ci,
        })
    }

    // ----------------------------------------------------------------- undo

    /// Commit an undo step once the user's interaction has settled.
    pub(super) fn track_history(&mut self, ctx: &egui::Context) {
        let input = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::PointerButton { pressed: false, .. }
                        | egui::Event::Key { pressed: true, .. }
                        | egui::Event::Text(_)
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::Paste(_)
                        | egui::Event::Cut
                )
            }) || !i.raw.dropped_files.is_empty()
        });
        // Debug: `LAVMFX_UNDO_PROBE` checks every frame (playback alone must not add steps).
        if input || (std::env::var_os("LAVMFX_UNDO_PROBE").is_some() && self.history_poke.is_none()) {
            self.history_poke = Some(Instant::now());
        }
        // The step came back from the worker: record it.
        if let Some(rx) = &self.history_job {
            match rx.try_recv() {
                Ok((step, values)) => {
                    self.history_job = None;
                    if self.history.commit_step(step) {
                        log::info!("undo step");
                    }
                    if let Some(v) = values {
                        self.cue_take_values(v);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.history_job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if let Some(t) = self.history_poke
            && !busy
            && self.history_job.is_none()
            && t.elapsed().as_secs_f32() > 0.3
        {
            self.history_poke = None;
            // Snapshot now (a cheap clone); the undo step is made from it on a worker
            // thread so big compositions don't freeze the UI after every edit.
            let snap = self.comp.clone();
            let base = self.history.base();
            // An armed cue (REC) also wants the values, to find what was edited.
            let rec = self.cue_recording();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let values = rec.then(|| lavmfx_core::showcues::edit_values(&snap));
                let step = lavmfx_core::history::Step::new(snap, base.as_deref());
                let _ = tx.send((step, values));
            });
            self.history_job = Some(rx);
        }
    }

    /// Wait for a step still being made (before undo / redo).
    fn finish_history_job(&mut self) {
        if let Some(rx) = self.history_job.take()
            && let Ok((step, values)) = rx.recv()
        {
            self.history.commit_step(step);
            if let Some(v) = values {
                self.cue_take_values(v);
            }
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        self.history.can_undo() || self.history_poke.is_some() || self.history_job.is_some()
    }

    pub(super) fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Ctrl+Z / Ctrl+Shift+Z.
    pub(super) fn undo(&mut self, redo: bool) {
        self.finish_history_job();
        self.history.commit(&self.comp);
        self.history_poke = None;
        let got = if redo {
            self.history.redo(&self.comp)
        } else {
            self.history.undo(&self.comp)
        };
        let Some(mut c) = got else { return };
        let old_layers: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        // Keep what isn't undone: the deck on view and the tempo.
        c.select_deck(self.comp.active_deck());
        c.tempo_controller = self.comp.tempo_controller.clone();
        // The panels' look isn't undone either.
        c.view_state = std::mem::take(&mut self.comp.view_state);
        // Nor are the mixers' faders.
        lavmfx_core::mixer::keep_faders(&mut c, &self.comp);
        self.comp = c;
        self.reconcile_layers(old_layers);
        self.launch_queue.clear();
        self.status = if redo { "Redo".into() } else { "Undo".into() };
        log::debug!("{}", self.status);
    }

    /// After the composition was replaced by an undo step: move per-layer
    /// state (playing clips, GPU slots) to where each layer now is, drop what
    /// belongs to layers or clips that are gone.
    fn reconcile_layers(&mut self, mut cur: Vec<Id>) {
        let n = cur.len();
        self.playing.resize_with(n, || None);
        self.opening.resize_with(n, || None);
        self.outgoing.resize_with(n, || None);
        let new: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        for i in (0..cur.len()).rev() {
            if !new.contains(&cur[i]) {
                self.playing.remove(i);
                self.opening.remove(i);
                self.outgoing.remove(i);
                self.compositor.remove_layer(i);
                cur.remove(i);
            }
        }
        for (i, id) in new.iter().enumerate() {
            match cur.iter().position(|x| x == id) {
                Some(j) if j == i => {}
                Some(j) => {
                    let x = self.playing.remove(j);
                    self.playing.insert(i, x);
                    let x = self.opening.remove(j);
                    self.opening.insert(i, x);
                    let x = self.outgoing.remove(j);
                    self.outgoing.insert(i, x);
                    self.compositor.move_layer(&self.gpu.device, j, i);
                    cur.remove(j);
                    cur.insert(i, *id);
                }
                None => {
                    self.playing.insert(i, None);
                    self.opening.insert(i, None);
                    self.outgoing.insert(i, None);
                    self.compositor.insert_layer(&self.gpu.device, i);
                    cur.insert(i, *id);
                }
            }
        }
        // Clips: follow them to their column; stop those that are gone.
        for li in 0..new.len() {
            let clips: Vec<Id> = self.comp.layers[li].clips.iter().map(|c| c.id).collect();
            let find = |id: Id| clips.iter().position(|&c| c == id);
            let mut gone = false;
            let staged = |s: &crate::playback::Slot| s.deck == lavmfx_core::timeline::STAGE_DECK;
            if let Some(pb) = &mut self.playing[li] {
                pb.slot.layer = li;
                match find(pb.slot.clip) {
                    Some(c) => pb.slot.col = c,
                    None => gone = !staged(&pb.slot),
                }
            }
            if let Some(o) = &mut self.opening[li] {
                o.slot.layer = li;
                if !staged(&o.slot) {
                    match find(o.slot.clip) {
                        Some(c) => o.slot.col = c,
                        None => self.opening[li] = None,
                    }
                }
            }
            if let Some(pb) = self.outgoing[li].as_mut().and_then(|o| o.pb.as_mut()) {
                pb.slot.layer = li;
            }
            if gone {
                self.stop_layer_now(li);
            }
        }
        let (l, c) = (self.comp.layers.len(), self.comp.columns.len());
        self.selected_layer = self.selected_layer.filter(|&x| x < l);
        self.selected_group = self.selected_group.filter(|&g| g < self.comp.layergroups.len());
        self.selected_clip = self.selected_clip.filter(|&(x, y)| x < l && y < c);
        self.selection.retain(|&(x, y)| x < l && y < c);
    }
}

/// The filled column after (or before) `cur`, going round; the first one when
/// `cur` isn't filled. `filled` isn't empty.
fn step_column(filled: &[usize], cur: Option<usize>, fwd: bool) -> usize {
    let n = filled.len();
    let i = match cur.and_then(|c| filled.iter().position(|&f| f == c)) {
        None => 0,
        Some(i) if fwd => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
    };
    filled[i]
}

/// A cue jump that had to start its clip gives up after this.
const CUE_SEEK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Whether the clip playing in `pb` has played its autopilot Loops (× its
/// length; a still image: × 4 beats; a folder clip: passes through it).
pub(super) fn autopilot_done(pb: &crate::playback::Playback, clip: &lavmfx_core::Clip, bpm: f64) -> bool {
    use lavmfx_core::autopilot::{due_secs, due_with_overlap};
    let still = pb.info().is_some_and(|i| i.is_still);
    let bpm_sync = matches!(clip.transport, Some(lavmfx_core::Transport::BpmSync(_)));
    let loops = clip.autopilot_loops();
    let Some(due) = due_secs(loops, pb.pass_secs(), still && !bpm_sync, bpm) else {
        return false;
    };
    let due = due_with_overlap(due, loops, pb.overlap_secs());
    match pb.folder_passes() {
        Some(passes) => passes >= loops,
        None => pb.played >= due,
    }
}

/// Autopilot On beat: beats after the bar to wait for a detected beat before
/// changing anyway.
pub(super) const BEAT_WAIT_BEATS: f64 = 4.0;
/// Follow tempo: the detected tempo is taken when it differs by this much.
const FOLLOW_TEMPO_STEP: f64 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_grid() {
        assert_eq!(next_snap(0.0, 4.0), 0.0, "on the bar: now");
        assert_eq!(next_snap(4.02, 4.0), 4.02, "just late: now");
        assert_eq!(next_snap(4.5, 4.0), 8.0);
        assert_eq!(next_snap(7.9, 1.0), 8.0);
        assert_eq!(snap_beats("1/2 Bar"), 2.0);
        assert_eq!(snap_beats("None"), 0.0);
    }

    #[test]
    fn a_waiting_launch_says_how_long_and_why() {
        let t = |beats, snap| waiting_text("Column 2", beats, snap, 120.0);
        assert_eq!(t(5.0, 16.0), "Column 2 starts in 2.5 s (Beat Snap: every 4 bars)");
        assert_eq!(t(1.0, 4.0), "Column 2 starts in 0.5 s (Beat Snap: every bar)");
        assert_eq!(t(1.0, 2.0), "Column 2 starts in 0.5 s (Beat Snap: every 2 beats)");
        assert_eq!(t(0.5, 1.0), "Column 2 starts in 0.2 s (Beat Snap: every beat)");
    }

    #[test]
    fn next_and_previous_go_round_the_filled_columns() {
        let filled = [1, 2, 5];
        assert_eq!(step_column(&filled, None, true), 1);
        assert_eq!(step_column(&filled, Some(2), true), 5);
        assert_eq!(step_column(&filled, Some(5), true), 1);
        assert_eq!(step_column(&filled, Some(1), false), 5);
        assert_eq!(step_column(&filled, Some(3), true), 1, "cur was emptied");
    }

    #[test]
    fn default_keys_are_unique() {
        let k = default_keys();
        for (i, a) in k.iter().enumerate() {
            for b in &k[i + 1..] {
                assert!(
                    !(a.key == b.key && a.shift == b.shift && a.ctrl == b.ctrl && a.alt == b.alt),
                    "{:?} twice",
                    a.key
                );
            }
        }
    }
}
