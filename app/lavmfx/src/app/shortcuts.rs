//! Shortcuts (M7 slice 3, DMX in M9): keyboard, MIDI, DMX and game controller maps saved in
//! `~/.config/lavmfx/shortcuts.json`, MIDI devices, MIDI feedback, Art-Net
//! input, and the learn mode (Shortcuts › Edit Keyboard / MIDI / DMX).
//!
//! Learn mode: mappable controls register their rectangle and target each
//! frame ([`learn_target`]); the overlay marks them and shows their current
//! shortcut. A click on one is taken out of the input before the widgets see
//! it (no clip launches while mapping) and makes it the target; the next key
//! or MIDI message is mapped to it. Esc leaves, Delete removes its shortcuts.

use std::collections::HashMap;
use std::time::Instant;

use eframe::egui::{self, Key, RichText};
use lavmfx_core::Id;
use lavmfx_core::control::{self, Value};
use lavmfx_core::gamepad::{self as pad, PadEvent, PadShortcut, PadState};
use lavmfx_core::takeover::Takeover;
use lavmfx_io::dmx::DmxReceiver;
use lavmfx_io::gamepad::Gamepads;
use lavmfx_io::midi::{self, MidiIn, MidiInputs, MidiKind, MidiMsg, MidiOutputs};
use serde::{Deserialize, Serialize};

use super::live::{KeyKind, KeyShortcut, default_keys};
use super::{LavmfxApp, takeover, theme};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiShortcut {
    /// Input port name; `None` = any device.
    #[serde(default)]
    pub device: Option<String>,
    pub kind: MidiKind,
    /// 0..15.
    pub channel: u8,
    pub number: u8,
    pub address: String,
    pub action: KeyKind,
    /// Soft takeover of a fader; `None` = [`Shortcuts::takeover`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<Takeover>,
}

impl MidiShortcut {
    fn matches(&self, m: &MidiIn) -> bool {
        self.kind == m.msg.kind
            && self.channel == m.msg.channel
            && (self.kind == MidiKind::Bend || self.number == m.msg.number)
            && self.device.as_ref().is_none_or(|d| *d == m.device)
    }

    pub fn label(&self) -> String {
        let ch = self.channel + 1;
        match self.kind {
            MidiKind::Note => format!("{} ch{ch}", note_name(self.number)),
            MidiKind::Cc => format!("CC{} ch{ch}", self.number),
            MidiKind::Bend => format!("Bend ch{ch}"),
        }
    }
}

/// A DMX channel mapped to an address (DMX shortcut = input
/// lumiverse + channel; Preferences › DMX assigns Art-Net universes to input
/// lumiverses).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DmxShortcut {
    /// Input lumiverse, 1-based.
    pub lumiverse: u16,
    /// 1..=512.
    pub channel: u16,
    pub address: String,
    pub action: KeyKind,
    /// Soft takeover of a fader; `None` = [`Shortcuts::takeover`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<Takeover>,
}

impl DmxShortcut {
    pub fn label(&self) -> String {
        format!("DMX {}/{}", self.lumiverse, self.channel)
    }
}

fn note_name(n: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[n as usize % 12], n as i32 / 12 - 2)
}

pub fn key_label(s: &KeyShortcut) -> String {
    let mut t = String::new();
    if s.ctrl {
        t.push_str("Ctrl+");
    }
    if s.alt {
        t.push_str("Alt+");
    }
    if s.shift {
        t.push_str("Shift+");
    }
    t.push_str(&key_name(s.key));
    t
}

/// A key as text the UI font can show: its symbol when that's plain ASCII
/// ("/", "1"), else its name ("Left", "Backspace").
pub fn key_name(k: Key) -> String {
    let sym = k.symbol_or_name();
    if sym.is_ascii() {
        return sym.to_owned();
    }
    let name = k.name();
    name.strip_prefix("Arrow").unwrap_or(name).to_owned()
}

#[cfg(test)]
mod key_name_tests {
    use super::*;

    #[test]
    fn keys_print_in_ascii() {
        for k in Key::ALL {
            assert!(key_name(*k).is_ascii(), "{k:?} → {}", key_name(*k));
        }
        assert_eq!(key_name(Key::ArrowLeft), "Left");
        assert_eq!(key_name(Key::Slash), "/");
        assert_eq!(key_name(Key::A), "A");
    }
}

/// Everything in `shortcuts.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    pub keys: Vec<KeyShortcut>,
    pub midi: Vec<MidiShortcut>,
    pub dmx: Vec<DmxShortcut>,
    /// Game controller buttons / axes.
    pub pads: Vec<PadShortcut>,
    /// What MIDI, DMX and gamepad faders do when their parameter is
    /// elsewhere; a mapping can have its own.
    pub takeover: Takeover,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            keys: default_keys(),
            midi: Vec::new(),
            dmx: Vec::new(),
            pads: Vec::new(),
            takeover: Takeover::Off,
        }
    }
}

fn path() -> std::path::PathBuf {
    super::dock::config_dir().join("shortcuts.json")
}

impl Shortcuts {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, serde_json::to_string_pretty(self).unwrap_or_default())
    }
}

// --------------------------------------------------------------- learn mode

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearnKind {
    Keyboard,
    Midi,
    Dmx,
    Gamepad,
}

/// A mappable control.
#[derive(Debug, Clone, PartialEq)]
pub enum LearnTarget {
    Address(String),
    /// A parameter, by id (address looked up when needed).
    Param(Id),
    /// A parameter's snap mark n (from 0).
    Mark(Id, usize),
    /// One of a parameter's own settings: its address and then this
    /// (`drive/mode`).
    Sub(Id, &'static str),
}

impl LearnTarget {
    /// The address, with the parameters' addresses to look ids up in.
    pub fn address(&self, params: &HashMap<Id, String>) -> Option<String> {
        match self {
            LearnTarget::Address(a) => Some(a.clone()),
            LearnTarget::Param(id) => params.get(id).cloned(),
            LearnTarget::Mark(id, n) => params.get(id).map(|a| format!("{a}/marks/{}", n + 1)),
            LearnTarget::Sub(id, s) => params.get(id).map(|a| format!("{a}/{s}")),
        }
    }
}

impl Learn {
    /// `target` from the clicked control and the Selected layer choice.
    fn retarget(&mut self) {
        self.target = self.picked.as_ref().map(|a| {
            self.any_layer
                .then(|| control::on_selected_layer(a))
                .flatten()
                .unwrap_or_else(|| a.clone())
        });
    }

    /// Select the control at `address` (as a click on it does).
    pub fn pick(&mut self, address: &str) {
        self.picked = Some(address.to_owned());
        self.retarget();
    }
}

pub struct Learn {
    pub kind: LearnKind,
    /// Selected target: the address its shortcuts are saved under.
    pub target: Option<String>,
    /// The control clicked (`target` is its selected-layer form while
    /// `any_layer` is on).
    picked: Option<String>,
    /// Map a layer's controls for whichever layer is selected.
    any_layer: bool,
    /// Targets drawn last frame (screen rect, address).
    rects: Vec<(egui::Rect, String)>,
    /// Param id → address, refreshed while learning.
    addresses: HashMap<Id, String>,
    addresses_at: Option<Instant>,
    /// Click taken from the input this frame (hit-tested in `raw_input_hook`).
    clicked: Option<egui::Pos2>,
    /// The learn window last frame: clicks there are its own, even over a
    /// target under it (a scrolled grid puts slots there).
    window: Option<egui::Rect>,
}

/// Frame-local registry in egui's memory (widgets are free functions).
#[derive(Clone, Default)]
struct LearnFrame {
    active: bool,
    targets: Vec<Target>,
}

/// A mappable control drawn this frame.
#[derive(Clone)]
pub(super) struct Target {
    pub rect: egui::Rect,
    pub to: LearnTarget,
    pub layer: egui::LayerId,
    pub viewport: egui::ViewportId,
}

/// The mappable controls drawn this frame (only while learning, or while a
/// signal is dragged).
pub(super) fn frame_targets(ctx: &egui::Context) -> Vec<Target> {
    ctx.data(|d| d.get_temp::<LearnFrame>(frame_id()).unwrap_or_default().targets)
}

fn frame_id() -> egui::Id {
    egui::Id::unique("learn-frame")
}

/// Register a mappable control: learn mode maps shortcuts to it, and a
/// dragged signal can be dropped on it. Linked ones get their line here.
pub fn learn_target(ui: &egui::Ui, rect: egui::Rect, t: LearnTarget) {
    super::signals_ui::link_mark(ui, rect, &t);
    learn_area(ui, rect, t);
}

/// More room for a control already registered with [`learn_target`] (its
/// name beside it): learn mode and signal drops take it too, without a
/// second link mark.
pub fn learn_area(ui: &egui::Ui, rect: egui::Rect, t: LearnTarget) {
    // Ask egui before taking its memory lock (it needs the same lock).
    let ctx = ui.ctx();
    if !ctx.data(|d| d.get_temp::<LearnFrame>(frame_id()).is_some_and(|f| f.active)) || !ui.is_rect_visible(rect) {
        return;
    }
    let r = rect.intersect(ui.clip_rect());
    let target = Target {
        rect: r,
        to: t,
        layer: ui.layer_id(),
        viewport: ctx.viewport_id(),
    };
    ctx.data_mut(|d| d.get_temp_mut_or_default::<LearnFrame>(frame_id()).targets.push(target));
}

/// A control panel button or a tempo nudge: held from press to release.
pub(super) fn holds(address: &str) -> bool {
    address.ends_with("/press") || lavmfx_core::control::is_held(address)
}

/// Addresses a release is sent to as well (clips: piano style).
fn wants_release(address: &str) -> bool {
    address.ends_with("/connect") || holds(address)
}

/// A press as `address` takes it: "on" for a button that is held, a plain
/// trigger for the rest.
fn press_value(address: &str, v: Value) -> Value {
    if v == Value::Bool(true) && !holds(address) {
        Value::Trigger
    } else {
        v
    }
}

/// Message for a learnt address: commands trigger, ranges follow a
/// fader / flip on a note, the rest trigger.
fn midi_action(is_range: bool, kind: MidiKind) -> KeyKind {
    match (is_range, kind) {
        (true, MidiKind::Cc | MidiKind::Bend) => KeyKind::Absolute,
        (true, MidiKind::Note) => KeyKind::Toggle { min: 0.0, max: 1.0 },
        (false, MidiKind::Cc | MidiKind::Bend) => KeyKind::Absolute,
        (false, MidiKind::Note) => KeyKind::Trigger,
    }
}

// -------------------------------------------------------------------- DMX

/// Art-Net input (Preferences › DMX inputs → DMX shortcuts).
#[derive(Default)]
pub struct DmxInState {
    pub rx: Option<DmxReceiver>,
    /// (adapter, node name) the receiver was opened with.
    opened: Option<(Option<std::net::Ipv4Addr>, String)>,
    pub error: Option<String>,
    retry_at: Option<Instant>,
    /// Last value per (input lumiverse, channel): commands fire on the rise.
    prev: HashMap<(u16, u16), u8>,
    /// Last change, for the learn window / Preferences.
    pub last: String,
}

// --------------------------------------------------------------- Gamepad

/// Game controllers: opened while a gamepad shortcut exists or gamepad
/// learn is open (no device access for people who don't use one).
#[derive(Default)]
pub struct GamepadState {
    pads: Option<Gamepads>,
    state: PadState,
    last_tick: Option<Instant>,
    /// Last move, for the learn window.
    pub last: String,
}

fn pad_mode_label(m: pad::Mode) -> &'static str {
    match m {
        pad::Mode::Trigger => "press",
        pad::Mode::Toggle => "flip",
        pad::Mode::Absolute => "position",
        pad::Mode::Nudge { .. } => "nudge while held",
    }
}

// ------------------------------------------------------------------- MIDI

#[derive(Default)]
pub struct MidiState {
    pub inputs: Option<MidiInputs>,
    pub outputs: Option<MidiOutputs>,
    /// Ports seen at the last scan (inputs, outputs).
    pub ports: (Vec<String>, Vec<String>),
    scanned: Option<Instant>,
    /// Port scan running on a worker thread (listing ALSA ports takes
    /// 15–30 ms: done on the UI thread it was a hitch every 2 s).
    scanning: Option<std::sync::mpsc::Receiver<(Vec<String>, Vec<String>)>>,
    /// Config the connections were opened with.
    opened: Option<(Vec<String>, Vec<String>)>,
    /// Last feedback value per shortcut index.
    sent: HashMap<usize, u8>,
    last_feedback: Option<Instant>,
    /// Outputs the lamps and motor faders of mapped controls are sent to
    /// (ticked in Preferences; senders may have opened others).
    feedback: Vec<String>,
    /// Last message, for the Preferences page ("Last: CC7 ch1 = 64").
    pub last: String,
}

impl MidiState {
    /// Send to the output `device`, or to every one of `ticked` when empty.
    pub fn send(&mut self, device: &str, ticked: &[String], msg: &MidiMsg) -> Result<(), String> {
        let out = self.outputs.as_mut();
        let open = out.as_ref().map(|o| o.names()).unwrap_or_default();
        let to: Vec<&str> = if device.is_empty() {
            open.iter().filter(|n| ticked.contains(n)).map(String::as_str).collect()
        } else {
            open.iter().filter(|n| *n == device).map(String::as_str).collect()
        };
        let Some(out) = out.filter(|_| !to.is_empty()) else {
            return Err(if device.is_empty() {
                "No MIDI output is ticked in Preferences › MIDI: pick a device here".into()
            } else {
                format!("{device} isn't connected")
            });
        };
        for d in to {
            out.send(Some(d), msg);
        }
        Ok(())
    }
}

impl LavmfxApp {
    /// Once per frame: MIDI devices, input, learn mode, feedback.
    pub(super) fn tick_midi(&mut self, ctx: &egui::Context) {
        // Hot-plug: rescan every 2 s, reopen when the wanted set changes.
        if let Some(rx) = &self.midi.scanning {
            match rx.try_recv() {
                Ok(p) => {
                    self.midi.ports = p;
                    self.midi.scanning = None;
                    self.midi.scanned = Some(Instant::now());
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.midi.scanning = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        } else if self.midi.scanned.is_none_or(|t| t.elapsed().as_secs_f32() > 2.0) {
            self.midi.scanned = Some(Instant::now());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(midi::ports());
            });
            self.midi.scanning = Some(rx);
        }
        let want_in: Vec<String> = self
            .midi
            .ports
            .0
            .iter()
            .filter(|n| !self.prefs.midi_devices.disabled_inputs.contains(n))
            .cloned()
            .collect();
        let mut sent_to = super::senders::midi_devices(&self.comp.senders);
        sent_to.extend(self.prefs.midi_devices.clock_out.iter().cloned());
        sent_to.extend(self.prefs.timecode_out.mtc.iter().cloned());
        let want_out: Vec<String> = self
            .midi
            .ports
            .1
            .iter()
            .filter(|n| self.prefs.midi_devices.outputs.contains(n) || sent_to.contains(n))
            .cloned()
            .collect();
        let want = (want_in, want_out);
        if self.midi.opened.as_ref() != Some(&want) {
            let mtc = self.smpte.mtc.clone();
            let ins = self.midi.inputs.get_or_insert_with(|| MidiInputs::new(mtc));
            if let Err(e) = ins.set_open(&want.0) {
                log::warn!("MIDI: {e}");
            }
            let outs = self.midi.outputs.get_or_insert_default();
            if let Err(e) = outs.set_open(&want.1, self.midi_clock.sending_to()) {
                log::warn!("MIDI: {e}");
            }
            self.midi.sent.clear();
            self.midi.feedback.clear();
            log::info!("MIDI in: {:?}, out: {:?}", want.0, want.1);
            self.midi.opened = Some(want);
        }
        let msgs = self.midi.inputs.as_ref().map(MidiInputs::poll).unwrap_or_default();
        for m in msgs {
            self.midi.last = format!(
                "{}: {} = {}",
                m.device,
                MidiShortcut {
                    device: None,
                    kind: m.msg.kind,
                    channel: m.msg.channel,
                    number: m.msg.number,
                    address: String::new(),
                    action: KeyKind::Trigger,
                    takeover: None,
                }
                .label(),
                (m.msg.value * 127.0).round()
            );
            self.ctl_mon.note("MIDI", self.midi.last.clone());
            if self.sender_learn(&m) {
                continue;
            }
            if self
                .learn
                .as_ref()
                .is_some_and(|l| l.kind == LearnKind::Midi && l.target.is_some())
            {
                // Note offs and zero CCs don't learn (a button's release).
                if m.msg.value > 0.0 {
                    self.learn_midi(&m);
                }
                continue;
            }
            let hits: Vec<MidiShortcut> = self.shortcuts.midi.iter().filter(|s| s.matches(&m)).cloned().collect();
            for s in hits {
                // Notes: press on note-on; note-off releases commands (piano), not toggles.
                if s.kind == MidiKind::Note && m.msg.value == 0.0 && s.action != KeyKind::Trigger {
                    continue;
                }
                let v = if s.kind == MidiKind::Note && s.action == KeyKind::Trigger {
                    Value::Bool(m.msg.value > 0.0)
                } else if s.action == KeyKind::Absolute {
                    match self.take_over(&m.device, &s.label(), &s.address, s.takeover, m.msg.value) {
                        Some(v) => v,
                        None => continue,
                    }
                } else {
                    self.shortcut_value(&s.address, s.action, m.msg.value)
                };
                if v == Value::Bool(false) && !wants_release(&s.address) {
                    continue;
                }
                let v = press_value(&s.address, v);
                self.control(&s.address, v);
            }
        }
        self.midi_feedback();
        let _ = ctx;
        self.prefs_win.midi_ports = self.midi.ports.clone();
        self.prefs_win.midi_last = self.midi.last.clone();
    }

    fn learn_midi(&mut self, m: &MidiIn) {
        let Some(l) = &self.learn else { return };
        let Some(address) = l.target.clone() else { return };
        let sel = self.control_selection();
        let is_range = matches!(control::read(&mut self.comp, &sel, &address), Some(Value::Float(_)));
        let s = MidiShortcut {
            device: Some(m.device.clone()),
            kind: m.msg.kind,
            channel: m.msg.channel,
            number: m.msg.number,
            address: address.clone(),
            action: midi_action(is_range, m.msg.kind),
            takeover: None,
        };
        // One control does one thing: drop its old mapping.
        self.shortcuts
            .midi
            .retain(|x| !(x.kind == s.kind && x.channel == s.channel && x.number == s.number && x.device == s.device));
        self.status = format!("MIDI {} → {address}", s.label());
        self.shortcuts.midi.push(s);
        self.save_shortcuts();
    }

    /// Mapped controls get their value back (LEDs, motor faders): params as
    /// CC value / note velocity, clip `connect` as 127 while playing.
    fn midi_feedback(&mut self) {
        if self.midi.feedback != self.prefs.midi_devices.outputs {
            self.midi.feedback = self.prefs.midi_devices.outputs.clone();
            self.midi.sent.clear();
        }
        if self.midi.outputs.is_none()
            || self.midi.feedback.is_empty()
            || self.midi.last_feedback.is_some_and(|t| t.elapsed().as_millis() < 33)
        {
            return;
        }
        self.midi.last_feedback = Some(Instant::now());
        let sel = self.control_selection();
        let deck = self.comp.active_deck();
        let mut out = Vec::new();
        let bin_playing = self.bin_clips_playing();
        for (i, s) in self.shortcuts.midi.iter().enumerate() {
            let lamp = s
                .address
                .contains("bins")
                .then(|| control::bin_lamp(&self.comp, &s.address))
                .flatten();
            let v = if let Some(lamp) = lamp {
                // A bin slot lit while its clip plays, a page while shown.
                let on = match lamp {
                    control::BinLamp::Clip(id) => bin_playing.contains(&id),
                    control::BinLamp::Page { bin, page } => self.comp.bin(bin).is_some_and(|b| b.page == page),
                    control::BinLamp::Off => false,
                };
                if on { 1.0 } else { 0.0 }
            } else if let Some(rest) = s.address.strip_suffix("/connect") {
                // /composition/layers/L/clips/C
                let parts: Vec<&str> = rest.split('/').collect();
                match parts.as_slice() {
                    ["", "composition", "layers", l, "clips", c] => {
                        let (l, c) = (l.parse::<usize>().unwrap_or(0), c.parse::<usize>().unwrap_or(0));
                        let on = self
                            .playing
                            .get(l.wrapping_sub(1))
                            .and_then(Option::as_ref)
                            .is_some_and(|p| p.slot.deck == deck && p.slot.col + 1 == c);
                        if on { 1.0 } else { 0.0 }
                    }
                    // A column while it's the one launched last.
                    ["", "composition", "columns", c] => {
                        let on = c
                            .parse::<usize>()
                            .is_ok_and(|c| self.launched_column == Some((deck, c.wrapping_sub(1))));
                        if on { 1.0 } else { 0.0 }
                    }
                    _ => continue,
                }
            } else if let Some(rest) = s.address.strip_suffix("/select") {
                // The shown deck, the selected layer.
                let parts: Vec<&str> = rest.split('/').collect();
                let now = match parts.as_slice() {
                    ["", "composition", "decks", n] => n.parse().ok().zip(Some(deck)),
                    ["", "composition", "layers", n] => n.parse().ok().zip(self.selected_layer),
                    _ => continue,
                };
                let on = now.is_some_and(|(n, cur): (usize, usize)| n == cur + 1);
                if on { 1.0 } else { 0.0 }
            } else {
                match control::read(&mut self.comp, &sel, &s.address) {
                    Some(Value::Float(f)) => f,
                    Some(Value::Bool(b)) => b as u8 as f64,
                    _ => continue,
                }
            };
            let b = (v.clamp(0.0, 1.0) * 127.0).round() as u8;
            if self.midi.sent.get(&i) != Some(&b) {
                out.push((
                    i,
                    s.device.clone(),
                    MidiMsg {
                        kind: s.kind,
                        channel: s.channel,
                        number: s.number,
                        value: v,
                    },
                    b,
                ));
            }
        }
        let Some(o) = self.midi.outputs.as_mut() else { return };
        let mut names = o.names();
        names.retain(|n| self.midi.feedback.contains(n));
        for (i, dev, msg, b) in out {
            // Same-named output if open (most controllers), else all.
            let to = dev.filter(|d| names.contains(d));
            let label = MidiShortcut {
                device: None,
                kind: msg.kind,
                channel: msg.channel,
                number: msg.number,
                address: String::new(),
                action: KeyKind::Trigger,
                takeover: None,
            }
            .label();
            for n in names.iter().filter(|n| to.as_ref().is_none_or(|d| d == *n)) {
                o.send(Some(n), &msg);
                self.ctl_mon.note_out("MIDI", format!("{n}: {label} = {b}"));
            }
            self.midi.sent.insert(i, b);
        }
    }

    /// Once per frame: the Art-Net receiver (while an input is on or DMX
    /// learn is open), DMX shortcuts, learning.
    pub(super) fn tick_dmx_in(&mut self) {
        let learning = self.learn.as_ref().is_some_and(|l| l.kind == LearnKind::Dmx);
        let timecode = self
            .prefs
            .audio
            .smpte_inputs
            .contains(&super::prefs::SmpteInput::ArtNet);
        let want = (learning || timecode || self.prefs.dmx.inputs.iter().any(|i| i.enabled))
            .then(|| (self.prefs.dmx.adapter_ip(), self.prefs.dmx.node_name.clone()));
        let st = &mut self.dmx_in;
        let retry = st.error.is_some() && st.retry_at.is_some_and(|t| Instant::now() >= t);
        if want != st.opened || retry {
            st.rx = None;
            st.error = None;
            st.retry_at = None;
            if let Some((bind, name)) = &want {
                match DmxReceiver::start(*bind, lavmfx_io::dmx::ARTNET_PORT, name) {
                    Ok(r) => {
                        log::info!("Art-Net input on port {}", r.port);
                        st.rx = Some(r);
                    }
                    Err(e) => {
                        st.error = Some(format!("Art-Net input: {e} (port 6454 in use by another app?)"));
                        st.retry_at = Some(Instant::now() + std::time::Duration::from_secs(5));
                    }
                }
            }
            st.opened = want;
        }
        let Some(rx) = &st.rx else { return };
        let changes = rx.drain_changes();
        if changes.is_empty() {
            return;
        }
        let inputs = self.prefs.dmx.inputs.clone();
        for (u, ch, v) in changes {
            for input in inputs.iter().filter(|i| i.enabled && i.universe == u) {
                let c = i32::from(ch) + input.channel_offset;
                if !(1..=512).contains(&c) {
                    continue;
                }
                let (lum, c) = (input.lumiverse.max(1), c as u16);
                let prev = self.dmx_in.prev.insert((lum, c), v).unwrap_or(0);
                self.dmx_in.last = format!("lumiverse {lum}, channel {c} = {v}");
                self.ctl_mon.note("DMX", self.dmx_in.last.clone());
                if self
                    .learn
                    .as_ref()
                    .is_some_and(|l| l.kind == LearnKind::Dmx && l.target.is_some())
                {
                    if v > 0 {
                        self.learn_dmx(lum, c);
                    }
                    continue;
                }
                let hits: Vec<DmxShortcut> = self
                    .shortcuts
                    .dmx
                    .iter()
                    .filter(|s| s.lumiverse == lum && s.channel == c)
                    .cloned()
                    .collect();
                for s in hits {
                    let rising = prev < 128 && v >= 128;
                    let falling = prev >= 128 && v < 128;
                    let value = match s.action {
                        KeyKind::Absolute => {
                            match self.take_over("dmx", &s.label(), &s.address, s.takeover, f64::from(v) / 255.0) {
                                Some(v) => v,
                                None => continue,
                            }
                        }
                        _ if holds(&s.address) && (rising || falling) => Value::Bool(rising),
                        _ if !rising => continue,
                        a => match self.shortcut_value(&s.address, a, 1.0) {
                            Value::Bool(true) => Value::Trigger,
                            x => x,
                        },
                    };
                    self.control(&s.address, value);
                }
            }
        }
    }

    fn learn_dmx(&mut self, lumiverse: u16, channel: u16) {
        let Some(address) = self.learn.as_ref().and_then(|l| l.target.clone()) else {
            return;
        };
        let sel = self.control_selection();
        let is_range = matches!(control::read(&mut self.comp, &sel, &address), Some(Value::Float(_)));
        let s = DmxShortcut {
            lumiverse,
            channel,
            address: address.clone(),
            // Faders follow the channel; commands fire when it crosses 50 %.
            action: if is_range { KeyKind::Absolute } else { KeyKind::Trigger },
            takeover: None,
        };
        if self.shortcuts.dmx.contains(&s) {
            return;
        }
        self.shortcuts
            .dmx
            .retain(|x| !(x.lumiverse == lumiverse && x.channel == channel));
        self.status = format!("{} → {address}", s.label());
        self.shortcuts.dmx.push(s);
        self.save_shortcuts();
    }

    /// Once per frame: game controller input, learning, held sticks.
    pub(super) fn tick_gamepad(&mut self) {
        let learning = self.learn.as_ref().is_some_and(|l| l.kind == LearnKind::Gamepad);
        let want = learning || !self.shortcuts.pads.is_empty();
        let g = &mut self.gamepad;
        if !want {
            g.pads = None;
            g.last_tick = None;
            return;
        }
        let pads = g.pads.get_or_insert_with(Gamepads::open);
        let events = pads.poll();
        let now = Instant::now();
        let dt = g.last_tick.map_or(0.0, |t| (now - t).as_secs_f32().min(0.1));
        g.last_tick = Some(now);
        for e in events {
            let prev = self.gamepad.state.update(&e);
            if e.value.abs() >= pad::DEAD_ZONE {
                self.gamepad.last = format!("{}: {} = {:.2}", e.device, e.input.label(), e.value);
                self.ctl_mon.note("Pad", self.gamepad.last.clone());
            }
            if self
                .learn
                .as_ref()
                .is_some_and(|l| l.kind == LearnKind::Gamepad && l.target.is_some())
            {
                if pad::learnable(&e) {
                    self.learn_pad(&e);
                }
                continue;
            }
            let hits: Vec<PadShortcut> = self.shortcuts.pads.iter().filter(|s| s.matches(&e)).cloned().collect();
            for s in hits {
                let v = match PadState::on_event(&s, &e, prev) {
                    None => continue,
                    Some(pad::Send::Toggle) => {
                        self.shortcut_value(&s.address, KeyKind::Toggle { min: 0.0, max: 1.0 }, 1.0)
                    }
                    // A press is a trigger; a release only reaches clips (piano style)
                    // and panel buttons.
                    Some(pad::Send::Value(Value::Bool(true))) if !wants_release(&s.address) => Value::Trigger,
                    Some(pad::Send::Value(Value::Float(v))) if s.mode == pad::Mode::Absolute => {
                        match self.take_over(&e.device, &s.label(), &s.address, s.takeover, v) {
                            Some(v) => v,
                            None => continue,
                        }
                    }
                    Some(pad::Send::Value(v)) => v,
                };
                self.control(&s.address, v);
            }
        }
        if learning {
            return;
        }
        // Sticks held off-centre: move their parameters a little each frame.
        let sel = self.control_selection();
        for (address, d) in self.gamepad.state.nudges(&self.shortcuts.pads, dt) {
            if let Some(Value::Float(cur)) = control::read(&mut self.comp, &sel, &address) {
                self.control(&address, Value::Float((cur + d).clamp(0.0, 1.0)));
            }
        }
    }

    fn learn_pad(&mut self, e: &PadEvent) {
        let Some(address) = self.learn.as_ref().and_then(|l| l.target.clone()) else {
            return;
        };
        let sel = self.control_selection();
        let is_range = matches!(control::read(&mut self.comp, &sel, &address), Some(Value::Float(_)));
        let s = PadShortcut {
            device: Some(e.device.clone()),
            input: e.input,
            address: address.clone(),
            mode: pad::learn_mode(e.input, is_range),
            takeover: None,
        };
        if self.shortcuts.pads.contains(&s) {
            return;
        }
        // One control does one thing: drop its old mapping.
        self.shortcuts
            .pads
            .retain(|x| !(x.input == s.input && x.device == s.device));
        self.status = format!("Gamepad {} → {address}", s.label());
        self.shortcuts.pads.push(s);
        self.save_shortcuts();
    }

    pub(super) fn save_shortcuts(&mut self) {
        // The feedback values are kept by index: send them all again.
        self.midi.sent.clear();
        if let Err(e) = self.shortcuts.save() {
            self.status = format!("Can't save shortcuts: {e}");
        }
    }

    // ------------------------------------------------------------ learning

    pub(super) fn start_learn(&mut self, kind: LearnKind) {
        self.learn = Some(Learn {
            kind,
            target: None,
            picked: None,
            any_layer: false,
            rects: Vec::new(),
            addresses: HashMap::new(),
            addresses_at: None,
            clicked: None,
            window: None,
        });
    }

    /// `raw_input_hook`: in learn mode a click on a target is removed from the
    /// input (the control doesn't act) and selects it.
    pub(super) fn learn_raw_input(&mut self, raw: &mut egui::RawInput) {
        let Some(l) = &mut self.learn else { return };
        let mut hit = None;
        raw.events.retain(|e| match e {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } if !l.window.is_some_and(|w| w.contains(*pos)) && l.rects.iter().any(|(r, _)| r.contains(*pos)) => {
                if *pressed {
                    hit = Some(*pos);
                }
                false
            }
            _ => true,
        });
        if hit.is_some() {
            l.clicked = hit;
        }
    }

    /// Start of the frame: tell widgets to register; keys while learning.
    pub(super) fn learn_begin(&mut self, ctx: &egui::Context) {
        let active = self.learn.is_some() || super::signals_ui::dragging(ctx);
        ctx.data_mut(|d| {
            *d.get_temp_mut_or_default::<LearnFrame>(frame_id()) = LearnFrame {
                active,
                targets: Vec::new(),
            }
        });
        let Some(l) = &mut self.learn else { return };
        if let Some(p) = l.clicked.take() {
            // Smallest rect under the click (a param row inside a section…).
            l.picked = l
                .rects
                .iter()
                .filter(|(r, _)| r.contains(p))
                .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
                .map(|(_, a)| a.clone());
            l.retarget();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let mut leave = false;
        let mut remove = false;
        let mut key = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Key {
                    key: k,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                } => {
                    match k {
                        Key::Escape => leave = true,
                        Key::Delete | Key::Backspace => remove = true,
                        _ => key = Some((physical_key.unwrap_or(*k), *modifiers)),
                    }
                    false
                }
                _ => true,
            })
        });
        if leave {
            self.learn = None;
            return;
        }
        let Some(target) = l.target.clone() else { return };
        let kind = l.kind;
        if remove {
            match kind {
                LearnKind::Keyboard => self.shortcuts.keys.retain(|s| s.address != target),
                LearnKind::Midi => self.shortcuts.midi.retain(|s| s.address != target),
                LearnKind::Dmx => self.shortcuts.dmx.retain(|s| s.address != target),
                LearnKind::Gamepad => self.shortcuts.pads.retain(|s| s.address != target),
            }
            self.save_shortcuts();
            return;
        }
        if let (LearnKind::Keyboard, Some((k, m))) = (kind, key) {
            let sel = self.control_selection();
            let is_range = matches!(control::read(&mut self.comp, &sel, &target), Some(Value::Float(_)));
            let s = KeyShortcut {
                key: k,
                shift: m.shift,
                ctrl: m.command,
                alt: m.alt,
                address: target.clone(),
                kind: if is_range {
                    KeyKind::Toggle { min: 0.0, max: 1.0 }
                } else {
                    KeyKind::Trigger
                },
            };
            self.shortcuts
                .keys
                .retain(|x| !(x.key == s.key && x.shift == s.shift && x.ctrl == s.ctrl && x.alt == s.alt));
            self.status = format!("Key {} → {target}", key_label(&s));
            self.shortcuts.keys.push(s);
            self.save_shortcuts();
        }
    }

    /// End of the frame: collect targets, draw the overlay and the panel.
    pub(super) fn learn_end(&mut self, ctx: &egui::Context) {
        let Some(l) = &mut self.learn else { return };
        let targets = frame_targets(ctx);
        if l.addresses_at.is_none_or(|t| t.elapsed().as_secs_f32() > 1.0) {
            l.addresses = control::param_addresses(&self.comp);
            l.addresses_at = Some(Instant::now());
        }
        l.rects = targets
            .into_iter()
            .filter_map(|t| Some((t.rect, t.to.address(&l.addresses)?)))
            .collect();
        // Labels of existing shortcuts per address.
        let mut labels: HashMap<&str, Vec<String>> = HashMap::new();
        match l.kind {
            LearnKind::Keyboard => {
                for s in &self.shortcuts.keys {
                    labels.entry(s.address.as_str()).or_default().push(key_label(s));
                }
            }
            LearnKind::Midi => {
                for s in &self.shortcuts.midi {
                    labels.entry(s.address.as_str()).or_default().push(s.label());
                }
            }
            LearnKind::Dmx => {
                for s in &self.shortcuts.dmx {
                    labels.entry(s.address.as_str()).or_default().push(s.label());
                }
            }
            LearnKind::Gamepad => {
                for s in &self.shortcuts.pads {
                    labels.entry(s.address.as_str()).or_default().push(s.label());
                }
            }
        }
        let pal = theme::cur();
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("learn-overlay"),
        ));
        for (r, a) in &l.rects {
            // Not over the learn window (its own clicks win there too).
            if l.window.is_some_and(|w| w.contains(r.center())) {
                continue;
            }
            let sel = l.picked.as_deref() == Some(a.as_str());
            // Mapped for this layer, or (while Selected layer is on) for any.
            let any = l.any_layer.then(|| control::on_selected_layer(a)).flatten();
            let mapped = labels
                .get(a.as_str())
                .or_else(|| any.as_deref().and_then(|x| labels.get(x)));
            let fill = if sel {
                pal.pending.gamma_multiply(0.45)
            } else if mapped.is_some() {
                pal.accent.gamma_multiply(0.35)
            } else {
                pal.accent.gamma_multiply(0.12)
            };
            p.rect_filled(*r, 2.0, fill);
            if sel {
                p.rect_stroke(*r, 2.0, egui::Stroke::new(2.0, pal.pending), egui::StrokeKind::Inside);
            }
            if let Some(m) = mapped {
                let font = egui::FontId::proportional(10.0);
                let text = m.join(" · ");
                let g = p.layout_no_wrap(text, font, pal.text_strong);
                let at = r.left_top() + egui::vec2(2.0, 1.0);
                p.rect_filled(
                    egui::Rect::from_min_size(at, g.size() + egui::vec2(4.0, 0.0)),
                    2.0,
                    pal.overlay,
                );
                p.galley(at + egui::vec2(2.0, 0.0), g, pal.text_strong);
            }
        }
        self.learn_window(ctx);
    }

    fn learn_window(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.learn else { return };
        let kind = l.kind;
        let target = l.target.clone();
        let (title, what) = match kind {
            LearnKind::Keyboard => ("Edit Keyboard Shortcuts", "press a key"),
            LearnKind::Midi => ("Edit MIDI Shortcuts", "move / press a MIDI control"),
            LearnKind::Dmx => ("Edit DMX Shortcuts", "change a DMX channel on your desk"),
            LearnKind::Gamepad => (
                "Edit Gamepad Shortcuts",
                "press a button or push a stick / trigger on a game controller",
            ),
        };
        let mut open = true;
        let mut remove: Option<usize> = None;
        let mut set_own: Option<(usize, Option<Takeover>)> = None;
        let mut set_all: Option<Takeover> = None;
        let mut clear = false;
        let mut done = false;
        let shown = egui::Window::new(title)
            .open(&mut open)
            .resizable(false)
            .default_pos(ctx.content_rect().right_top() + egui::vec2(-340.0, 60.0))
            .show(ctx, |ui| {
                ui.set_width(300.0);
                let pal = theme::pal(ui);
                super::signals_ui::any_layer_checkbox(ui);
                match &target {
                    None => {
                        ui.label("Click a highlighted control.");
                    }
                    Some(a) => {
                        ui.label(RichText::new(a).monospace().color(pal.pending));
                        ui.add(egui::Label::new(format!("Now {what} to map it. Delete removes its shortcuts.")).wrap());
                    }
                }
                if kind == LearnKind::Midi && !self.midi.last.is_empty() {
                    ui.label(RichText::new(format!("Last: {}", self.midi.last)).small().weak());
                }
                if kind == LearnKind::Dmx {
                    if let Some(e) = &self.dmx_in.error {
                        ui.label(RichText::new(e).small().color(pal.danger));
                    } else if self.prefs.dmx.inputs.iter().all(|i| !i.enabled) {
                        ui.label(
                            RichText::new("No DMX input: add one in Preferences › DMX.")
                                .small()
                                .color(pal.pending),
                        );
                    } else if !self.dmx_in.last.is_empty() {
                        ui.label(RichText::new(format!("Last: {}", self.dmx_in.last)).small().weak());
                    }
                }
                if kind == LearnKind::Gamepad {
                    let pads = self.gamepad.pads.as_ref();
                    let names = pads.map(Gamepads::connected).unwrap_or_default();
                    if let Some(e) = pads.and_then(|p| p.error.as_ref()) {
                        ui.label(RichText::new(e).small().color(pal.danger));
                    } else if names.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new("No game controller found: plug one in (USB or Bluetooth).")
                                    .small()
                                    .color(pal.pending),
                            )
                            .wrap(),
                        );
                    } else {
                        let t = format!("Connected: {}", names.join(", "));
                        ui.add(egui::Label::new(RichText::new(&t).small().weak()).truncate())
                            .on_hover_text(t);
                    }
                    if !self.gamepad.last.is_empty() {
                        ui.label(RichText::new(format!("Last: {}", self.gamepad.last)).small().weak());
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Buttons press commands or flip parameters; triggers set a parameter; \
                                 sticks nudge it while held.",
                            )
                            .small()
                            .weak(),
                        )
                        .wrap(),
                    );
                }
                ui.separator();
                if let Some(a) = &target {
                    // (index, text, takeover setting of a fader)
                    let fader = |a: KeyKind, t: Option<Takeover>| (a == KeyKind::Absolute).then_some(t);
                    let rows: Vec<(usize, String, Option<Option<Takeover>>)> = match kind {
                        LearnKind::Keyboard => self
                            .shortcuts
                            .keys
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| &s.address == a)
                            .map(|(i, s)| (i, key_label(s), None))
                            .collect(),
                        LearnKind::Midi => self
                            .shortcuts
                            .midi
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| &s.address == a)
                            .map(|(i, s)| {
                                let dev = s.device.clone().unwrap_or_else(|| "any device".into());
                                (i, format!("{} · {dev}", s.label()), fader(s.action, s.takeover))
                            })
                            .collect(),
                        LearnKind::Dmx => self
                            .shortcuts
                            .dmx
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| &s.address == a)
                            .map(|(i, s)| {
                                let t = format!("Lumiverse {} · channel {}", s.lumiverse, s.channel);
                                (i, t, fader(s.action, s.takeover))
                            })
                            .collect(),
                        LearnKind::Gamepad => self
                            .shortcuts
                            .pads
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| &s.address == a)
                            .map(|(i, s)| {
                                let dev = s.device.clone().unwrap_or_else(|| "any pad".into());
                                let own = (s.mode == pad::Mode::Absolute).then_some(s.takeover);
                                (i, format!("{} · {} · {dev}", s.label(), pad_mode_label(s.mode)), own)
                            })
                            .collect(),
                    };
                    if rows.is_empty() {
                        ui.label(RichText::new("No shortcut yet.").weak());
                    }
                    for (i, t, own) in rows {
                        ui.horizontal(|ui| {
                            if super::widgets::icon_button(
                                ui,
                                super::widgets::Icon::Close,
                                false,
                                egui::vec2(18.0, 18.0),
                                true,
                            )
                            .on_hover_text("Remove")
                            .clicked()
                            {
                                remove = Some(i);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let Some(mut own) = own
                                    && takeover::picker(ui, ("takeover", i), &mut own, Some(self.shortcuts.takeover))
                                {
                                    set_own = Some((i, own));
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.add(egui::Label::new(&t).truncate()).on_hover_text(&t);
                                });
                            });
                        });
                    }
                    ui.separator();
                }
                if kind != LearnKind::Keyboard {
                    ui.horizontal(|ui| {
                        ui.label("Soft takeover").on_hover_text(
                            "What a fader does when its parameter is somewhere else, e.g. after selecting another \
                             layer. For every MIDI, DMX and gamepad mapping without its own setting.",
                        );
                        let mut t = Some(self.shortcuts.takeover);
                        if takeover::picker(ui, "takeover-all", &mut t, None) {
                            set_all = t;
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let n = match kind {
                        LearnKind::Keyboard => self.shortcuts.keys.len(),
                        LearnKind::Midi => self.shortcuts.midi.len(),
                        LearnKind::Dmx => self.shortcuts.dmx.len(),
                        LearnKind::Gamepad => self.shortcuts.pads.len(),
                    };
                    ui.label(RichText::new(format!("{n} shortcuts")).weak());
                    if ui.button("Done (Esc)").clicked() {
                        done = true;
                    }
                    if ui
                        .button(if kind == LearnKind::Keyboard {
                            "Reset to defaults"
                        } else {
                            "Clear all"
                        })
                        .clicked()
                    {
                        clear = true;
                    }
                });
            });
        if let Some(l) = &mut self.learn {
            l.window = shown.map(|r| r.response.rect);
            let any_layer = super::signals_ui::any_layer(ctx);
            if l.any_layer != any_layer {
                l.any_layer = any_layer;
                l.retarget();
            }
        }
        if let Some(t) = set_all {
            self.shortcuts.takeover = t;
            self.save_shortcuts();
        }
        if let Some((i, t)) = set_own {
            let s = &mut self.shortcuts;
            match kind {
                LearnKind::Keyboard => {}
                LearnKind::Midi => s.midi[i].takeover = t,
                LearnKind::Dmx => s.dmx[i].takeover = t,
                LearnKind::Gamepad => s.pads[i].takeover = t,
            }
            self.save_shortcuts();
        }
        if let Some(i) = remove {
            match kind {
                LearnKind::Keyboard => {
                    self.shortcuts.keys.remove(i);
                }
                LearnKind::Midi => {
                    self.shortcuts.midi.remove(i);
                }
                LearnKind::Dmx => {
                    self.shortcuts.dmx.remove(i);
                }
                LearnKind::Gamepad => {
                    self.shortcuts.pads.remove(i);
                }
            }
            self.save_shortcuts();
        }
        if clear {
            match kind {
                LearnKind::Keyboard => self.shortcuts.keys = default_keys(),
                LearnKind::Midi => self.shortcuts.midi.clear(),
                LearnKind::Dmx => self.shortcuts.dmx.clear(),
                LearnKind::Gamepad => self.shortcuts.pads.clear(),
            }
            self.save_shortcuts();
        }
        if done || !open {
            self.learn = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_matching() {
        let s = MidiShortcut {
            device: Some("APC".into()),
            kind: MidiKind::Note,
            channel: 0,
            number: 60,
            address: "/composition/columns/1/connect".into(),
            action: KeyKind::Trigger,
            takeover: None,
        };
        assert_eq!(s.label(), "C3 ch1");
        let m = |dev: &str, n| MidiIn {
            device: dev.into(),
            msg: MidiMsg {
                kind: MidiKind::Note,
                channel: 0,
                number: n,
                value: 1.0,
            },
        };
        assert!(s.matches(&m("APC", 60)));
        assert!(!s.matches(&m("Other", 60)));
        assert!(!s.matches(&m("APC", 61)));
    }

    #[test]
    fn shortcuts_round_trip() {
        let mut s = Shortcuts::default();
        s.midi.push(MidiShortcut {
            device: None,
            kind: MidiKind::Cc,
            channel: 2,
            number: 7,
            address: "/composition/master".into(),
            action: KeyKind::Absolute,
            takeover: Some(Takeover::Pickup),
        });
        let j = serde_json::to_string(&s).unwrap();
        let back: Shortcuts = serde_json::from_str(&j).unwrap();
        assert_eq!(back.keys.len(), s.keys.len());
        assert_eq!(back.keys[0].key, s.keys[0].key);
        assert_eq!(back.midi, s.midi);
    }
}
