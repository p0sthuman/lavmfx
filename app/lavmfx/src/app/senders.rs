//! Senders ([`lavmfx_core::signal::send`]): signals and parameters sent out
//! as OSC, MIDI or DMX, and the Senders panel that sets them up.

use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, vec2};
use lavmfx_core::Id;
use lavmfx_core::dmx::{Protocol, UNIVERSE, artnet_join, artnet_split};
use lavmfx_core::signal::send::{
    DmxNode, From, MidiMessage, OscArg, SendRun, Sender, To, dmx_levels, pack_colour, parse_host, unpack_colour,
};
use lavmfx_io::DmxOutput;
use lavmfx_io::dmx::{DmxSender, DmxTarget};
use lavmfx_io::midi::{MidiIn, MidiKind, MidiMsg};
use lavmfx_io::osc::OscOutput;

use super::signals_ui::SignalDrag;
use super::{LavmfxApp, theme, widgets};

/// OSC, MIDI and DMX changes go out at most this often.
const TICK: Duration = Duration::from_millis(20);
/// Unchanged DMX universes are sent again after this long (receivers time
/// out after a few seconds of silence).
const DMX_KEEPALIVE: Duration = Duration::from_millis(800);
/// A destination that failed is tried again after this long.
const RETRY: Duration = Duration::from_secs(3);

type Levels = BTreeMap<usize, u8>;

/// Runtime state; the senders themselves are in the composition.
#[derive(Default)]
pub struct SendersState {
    run: SendRun,
    last_tick: Option<Instant>,
    /// Sockets for senders with their own host.
    osc: HashMap<String, OscOutput>,
    osc_failed: HashMap<String, Instant>,
    dmx: Option<(DmxSender, Option<Ipv4Addr>, String)>,
    dmx_failed: Option<Instant>,
    /// Universes sent here: what went out last, and when.
    universes: BTreeMap<DmxNode, (Levels, Instant)>,
    /// Channels for universes a lumiverse sends, by lumiverse id.
    pub merged: Vec<(u64, Vec<(usize, u8)>)>,
    /// Value sent last per sender, for the panel.
    values: HashMap<Id, f64>,
    /// Why a sender doesn't get through.
    errors: HashMap<Id, String>,
    /// The MIDI sender waiting to learn its control.
    learn: Option<Id>,
}

/// A parameter's "Send out…" menu entry.
#[derive(Clone, Copy, Default)]
struct SendRequest(Id);

fn request_id() -> egui::Id {
    egui::Id::unique("lavmfx-send-request")
}

/// Ask for a sender of parameter `id` (made after the panels).
pub fn request(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(request_id(), SendRequest(id)));
}

fn midi_kind(m: MidiMessage) -> MidiKind {
    match m {
        MidiMessage::Note => MidiKind::Note,
        MidiMessage::Cc => MidiKind::Cc,
        MidiMessage::Bend => MidiKind::Bend,
    }
}

/// The MIDI output ports `senders` name.
pub fn midi_devices(senders: &[Sender]) -> Vec<String> {
    let mut v: Vec<String> = senders
        .iter()
        .filter(|s| s.enabled)
        .filter_map(|s| match &s.to {
            To::Midi { device, .. } if !device.is_empty() => Some(device.clone()),
            _ => None,
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

impl LavmfxApp {
    /// The parameters senders read (noted by the drive).
    pub(super) fn sent_params(&self) -> Vec<Id> {
        let on = self.comp.senders.iter().filter(|s| s.enabled);
        on.filter_map(|s| match s.from {
            From::Param { id, .. } => Some(id),
            From::Signal { .. } => None,
        })
        .collect()
    }

    /// Once a frame, after the drive: send what changed.
    pub(super) fn tick_senders(&mut self) {
        self.senders.merged.clear();
        if self.comp.senders.is_empty() && self.senders.universes.is_empty() {
            self.senders.errors.clear();
            return;
        }
        // A show render runs on its own time: the lights would get a mess.
        if self.show_rendering() {
            return;
        }
        let (frame, params) = (&self.signal_frame, &self.tapped);
        let source = |f: &From| match f {
            From::Signal { id } => frame.get(*id),
            From::Param { id, .. } => params.binary_search_by_key(id, |(i, _)| *i).ok().map(|k| params[k].1),
        };
        let levels = dmx_levels(&self.comp.senders, source);
        let due = self.senders.last_tick.is_none_or(|t| t.elapsed() >= TICK);
        let read = |s: &Sender| {
            if s.is_colour() {
                return frame.colour(s.from.id()).map(pack_colour);
            }
            source(&s.from)
        };
        let senders = &self.comp.senders;
        let sends = self.senders.run.step(senders, due, read);
        if due {
            self.senders.last_tick = Some(Instant::now());
            self.senders.values = senders
                .iter()
                .filter(|s| s.enabled)
                .filter_map(|s| Some((s.id, s.value(read(s)?))))
                .collect();
            let errors = &mut self.senders.errors;
            errors.retain(|id, _| senders.iter().any(|s| s.id == *id && s.enabled));
        }
        for (i, v) in sends {
            let s = self.comp.senders[i].clone();
            match self.send_one(&s, v) {
                Ok(text) => {
                    self.senders.errors.remove(&s.id);
                    self.ctl_mon.note_out(s.to.name(), text);
                }
                Err(e) => {
                    self.senders.run.retry(s.id);
                    self.senders.errors.insert(s.id, e);
                }
            }
        }
        self.send_dmx(levels, due);
    }

    /// Send one OSC / MIDI value; what was sent, as text.
    fn send_one(&mut self, s: &Sender, v: f64) -> Result<String, String> {
        match &s.to {
            To::Osc { address, host, arg } => {
                if !address.starts_with('/') {
                    return Err("The OSC address must start with /".into());
                }
                let shown = osc_text(*arg, v);
                if host.trim().is_empty() {
                    let o = self
                        .remote
                        .osc_output()
                        .ok_or("OSC output is off: Preferences › OSC, or type a host here")?;
                    o.send_arg(address, *arg, v);
                    o.flush();
                    return Ok(format!("{address} {shown}"));
                }
                let st = &mut self.senders;
                if st.osc_failed.get(host).is_some_and(|t| t.elapsed() < RETRY) {
                    return Err(format!("Can't send to {host}"));
                }
                let (ip, port) = parse_host(host).ok_or("The host must be ip:port, like 192.168.1.20:9000")?;
                if !st.osc.contains_key(host) {
                    match OscOutput::new(&ip, port, false) {
                        Ok(o) => {
                            // Hosts typed letter by letter leave old ones behind.
                            st.osc.retain(|h, _| {
                                self.comp
                                    .senders
                                    .iter()
                                    .any(|s| matches!(&s.to, To::Osc { host, .. } if host == h))
                            });
                            st.osc.insert(host.clone(), o);
                        }
                        Err(e) => {
                            st.osc_failed.insert(host.clone(), Instant::now());
                            return Err(e.to_string());
                        }
                    }
                }
                if let Some(o) = st.osc.get_mut(host) {
                    o.send_arg(address, *arg, v);
                }
                Ok(format!("{address} {shown} → {host}"))
            }
            To::Midi {
                device,
                message,
                channel,
                number,
            } => {
                let msg = MidiMsg {
                    kind: midi_kind(*message),
                    channel: *channel & 0x0f,
                    number: *number & 0x7f,
                    value: v / s.to.max().unwrap_or(127.0),
                };
                self.midi.send(device, &self.prefs.midi_devices.outputs, &msg)?;
                Ok(format!("{} = {v:.0}", midi_text(*message, *channel, *number)))
            }
            To::Dmx { .. } => Ok(String::new()),
        }
    }

    /// The receiver has what `sender` sends for `source` already (its value
    /// was read from there): send from the next change on.
    pub(super) fn sender_known(&mut self, sender: Id, source: f64) {
        if let Some(s) = self.comp.senders.iter().find(|s| s.id == sender) {
            self.senders.run.known(s, source);
        }
    }

    /// DMX universes: those a lumiverse already sends are merged into it (two
    /// senders on one universe would make the lights flicker), the others go
    /// out from here.
    fn send_dmx(&mut self, levels: BTreeMap<DmxNode, Levels>, due: bool) {
        let mut own = BTreeMap::new();
        for (node, l) in levels {
            let lumi = self.outputs.setup.lumiverses.iter().find(|u| {
                let first = if node.sacn { u.universe.max(1) } else { u.universe };
                u.protocol == node.protocol()
                    && u.target_ip.trim() == node.ip
                    && (usize::from(first)..usize::from(first) + u.universes()).contains(&usize::from(node.universe))
            });
            match lumi {
                Some(u) => {
                    let first = if node.sacn { u.universe.max(1) } else { u.universe };
                    let base = usize::from(node.universe - first) * UNIVERSE;
                    let list = l.into_iter().map(|(c, v)| (base + c, v)).collect();
                    self.senders.merged.push((u.id, list));
                }
                None => {
                    own.insert(node, l);
                }
            }
        }
        if !due {
            return;
        }
        // Universes without senders any more go dark once, except those a
        // lumiverse took over.
        let st = &mut self.senders;
        let lumis = &self.outputs.setup.lumiverses;
        for node in st
            .universes
            .keys()
            .filter(|n| !own.contains_key(n))
            .cloned()
            .collect::<Vec<_>>()
        {
            let taken = lumis
                .iter()
                .any(|u| u.protocol == node.protocol() && u.target_ip.trim() == node.ip);
            if taken {
                st.universes.remove(&node);
            } else {
                own.insert(node, Levels::new());
            }
        }
        if own.is_empty() {
            return;
        }
        let (bind, name) = (self.prefs.dmx.adapter_ip(), self.prefs.dmx.node_name.clone());
        if st.dmx.as_ref().is_none_or(|(_, b, n)| *b != bind || *n != name) {
            if st.dmx_failed.is_some_and(|t| t.elapsed() < RETRY) {
                return;
            }
            match DmxSender::new(bind, &name) {
                Ok(s) => st.dmx = Some((s, bind, name)),
                Err(e) => {
                    st.dmx = None;
                    st.dmx_failed = Some(Instant::now());
                    dmx_error(&self.comp.senders, &mut st.errors, None, Some(&format!("network: {e}")));
                    return;
                }
            }
        }
        let Some((tx, ..)) = st.dmx.as_mut() else { return };
        for (node, l) in own {
            let same = st
                .universes
                .get(&node)
                .is_some_and(|(old, at)| *old == l && at.elapsed() < DMX_KEEPALIVE);
            if same {
                continue;
            }
            let mut data = [0u8; UNIVERSE];
            for (&c, &v) in &l {
                data[c] = v;
            }
            let to = DmxTarget {
                protocol: node.protocol(),
                ip: node.ip.clone(),
            };
            let error = tx.send_universe(&to, node.universe, &data).err().map(|e| e.to_string());
            dmx_error(&self.comp.senders, &mut st.errors, Some(&node), error.as_deref());
            let changed = st.universes.get(&node).is_none_or(|(old, _)| *old != l);
            if changed && error.is_none() {
                let set: Vec<String> = l.iter().take(8).map(|(c, v)| format!("{}={v}", c + 1)).collect();
                let text = format!("{} universe {}: {}", node.ip, node.universe, set.join(" "));
                self.ctl_mon.note_out("DMX", text);
            }
            if l.is_empty() {
                st.universes.remove(&node);
            } else {
                st.universes.insert(node, (l, Instant::now()));
            }
        }
    }

    /// While a MIDI sender learns: `m` picks its device, channel and
    /// control. True when the message was used for that.
    pub(super) fn sender_learn(&mut self, m: &MidiIn) -> bool {
        let Some(id) = self.senders.learn else { return false };
        let Some(s) = self.comp.senders.iter_mut().find(|s| s.id == id) else {
            self.senders.learn = None;
            return false;
        };
        if m.msg.value <= 0.0 {
            return true;
        }
        self.senders.learn = None;
        // A controller's input and output usually have the same name.
        let device = if self.midi.ports.1.contains(&m.device) {
            m.device.clone()
        } else {
            String::new()
        };
        s.set_to(To::Midi {
            device,
            message: match m.msg.kind {
                MidiKind::Note => MidiMessage::Note,
                MidiKind::Cc => MidiMessage::Cc,
                MidiKind::Bend => MidiMessage::Bend,
            },
            channel: m.msg.channel,
            number: m.msg.number,
        });
        true
    }

    /// After the panels: a parameter's "Send out…" adds a sender and shows
    /// the panel.
    pub(super) fn send_request(&mut self, ctx: &egui::Context) {
        let Some(SendRequest(id)) = ctx.data_mut(|d| d.remove_temp::<SendRequest>(request_id())) else {
            return;
        };
        let label = lavmfx_core::control::param_addresses(&self.comp)
            .remove(&id)
            .unwrap_or_default();
        self.add_sender(From::Param { id, label });
    }

    /// Add an OSC sender of `from` and show the Senders panel.
    pub(super) fn add_sender(&mut self, from: From) {
        let address = match &from {
            From::Param { label, .. } if !label.is_empty() => label.clone(),
            From::Signal { id } => {
                let name = self.comp.signals.name_of(*id).unwrap_or_default();
                format!("/signals/{}", lavmfx_core::control::norm(&name))
            }
            From::Param { .. } => "/lavmfx/value".into(),
        };
        let id = self.comp.ids.alloc();
        self.comp.senders.push(Sender::new(id, from, To::osc(address)));
        super::dock::open_senders(&mut self.dock);
    }

    /// Debug hook: one sender of each kind on layer 1's master and a value.
    pub(super) fn debug_senders(&mut self) {
        let v = self.comp.signals.add_value(&mut self.comp.ids, 0.4);
        let master = self.comp.layers[0].master.id;
        self.add_sender(From::Param {
            id: master,
            label: "/composition/layers/1/master".into(),
        });
        self.add_sender(From::Signal { id: v });
        self.add_sender(From::Signal { id: v });
        self.comp.senders[1].set_to(To::midi());
        // Another loopback address, so a running LAVMFX doesn't hear it.
        let mut dmx = To::dmx();
        if let To::Dmx { ip, .. } = &mut dmx {
            *ip = "127.0.0.2".into();
        }
        self.comp.senders[2].set_to(dmx);
    }

    pub(super) fn senders_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        let panel = ui.max_rect();
        let mut add = None;
        ui.horizontal(|ui| {
            ui.menu_button("+ Add ▾", |ui| {
                ui.set_min_width(140.0);
                let list = self.comp.signals.outputs();
                if list.is_empty() {
                    ui.label(RichText::new("No signals yet").weak());
                }
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for o in list {
                        if ui.button(&o.name).clicked() {
                            add = Some(From::Signal { id: o.id });
                            ui.close();
                        }
                    }
                });
            })
            .response
            .on_hover_text("Send a signal. For a parameter: its cogwheel › Send out…");
            let n = self.comp.senders.len();
            ui.label(RichText::new(format!("{n} sender{}", if n == 1 { "" } else { "s" })).weak());
        });
        ui.separator();
        // A signal dropped anywhere on the panel.
        if let Some(d) = egui::DragAndDrop::payload::<SignalDrag>(ui.ctx())
            && ui.ctx().pointer_hover_pos().is_some_and(|p| panel.contains(p))
        {
            ui.painter().rect_stroke(
                panel.shrink(1.0),
                2.0,
                egui::Stroke::new(1.5, pal.drop),
                egui::StrokeKind::Inside,
            );
            if ui.input(|i| i.pointer.any_released()) && super::effects_ui::take::<SignalDrag>(ui.ctx()).is_some() {
                if self.comp.signals.output(d.0).is_some() {
                    add = Some(From::Signal { id: d.0 });
                } else {
                    self.status = "This gives no signal by itself: drag one of its parts".into();
                }
            }
        }
        if self.comp.senders.is_empty() {
            let t = "Send signals and parameters to other apps, controllers and lights. Drag a signal here, use \
                     + Add, or a parameter's cogwheel › Send out…";
            ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
        }
        let mut remove = None;
        let mut list = std::mem::take(&mut self.comp.senders);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (i, s) in list.iter_mut().enumerate() {
                ui.push_id(("sender", s.id), |ui| {
                    if self.sender_row(ui, s) {
                        remove = Some(i);
                    }
                });
                ui.separator();
            }
        });
        if let Some(i) = remove {
            list.remove(i);
        }
        self.comp.senders = list;
        if let Some(f) = add {
            self.add_sender(f);
        }
    }

    /// One sender; true = remove it.
    fn sender_row(&mut self, ui: &mut egui::Ui, s: &mut Sender) -> bool {
        let pal = theme::pal(ui);
        let mut remove = false;
        let name = match &s.from {
            From::Signal { id } => self
                .comp
                .signals
                .name_of(*id)
                .unwrap_or_else(|| "(deleted signal)".into()),
            From::Param { label, .. } if label.is_empty() => "Parameter".into(),
            From::Param { label, .. } => label.trim_start_matches("/composition/").to_owned(),
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.checkbox(&mut s.enabled, "").on_hover_text("Send on / off");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = egui::vec2(18.0, 18.0);
                let x = widgets::icon_button(ui, widgets::Icon::Close, false, size, true);
                remove = x.on_hover_text("Remove this sender").clicked();
                let shown = match self.senders.values.get(&s.id) {
                    Some(v) => match s.to.osc_arg() {
                        Some(arg) => osc_text(arg, *v),
                        None => format!("{v:.0}"),
                    },
                    None => "–".into(),
                };
                ui.add_sized(
                    vec2(46.0, theme::ROW_H),
                    egui::Label::new(RichText::new(shown).small().monospace()).truncate(),
                )
                .on_hover_text("What it sends now");
                let kinds = [("OSC", 0), ("MIDI", 1), ("DMX", 2)];
                let mut k = kinds.iter().find(|(n, _)| *n == s.to.name()).map_or(0, |(_, k)| *k);
                let before = k;
                egui::ComboBox::from_id_salt("kind")
                    .width(60.0)
                    .selected_text(s.to.name())
                    .show_ui(ui, |ui| {
                        for (n, i) in kinds {
                            ui.selectable_value(&mut k, i, n);
                        }
                    });
                if k != before {
                    s.set_to(match k {
                        1 => To::midi(),
                        2 => To::dmx(),
                        _ => To::osc(format!("/lavmfx/{}", lavmfx_core::control::norm(&name))),
                    });
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
                });
            });
        });
        let mut to = s.to.clone();
        let (mut learn, mut cancel) = (false, false);
        let learning = self.senders.learn == Some(s.id);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            match &mut to {
                To::Osc { address, host, arg } => {
                    typed_field(ui, "address", address, "/address", 180.0).on_hover_text("OSC address it's sent to");
                    typed_field(ui, "host", host, "Preferences › OSC", 130.0)
                        .on_hover_text("ip:port of the receiver; empty = the OSC output set in Preferences › OSC");
                    egui::ComboBox::from_id_salt("argument")
                        .width(80.0)
                        .selected_text(arg.name())
                        .show_ui(ui, |ui| {
                            for (a, n) in OscArg::ALL {
                                ui.selectable_value(arg, a, n);
                            }
                        })
                        .response
                        .on_hover_text(
                            "What the message carries. Impulse: no value, once each time the source rises; \
                             the colours need a colour signal",
                        );
                }
                To::Midi {
                    device,
                    message,
                    channel,
                    number,
                } => {
                    let shown = if device.is_empty() {
                        "All feedback outputs"
                    } else {
                        device.as_str()
                    }
                    .to_owned();
                    egui::ComboBox::from_id_salt("device")
                        .width(130.0)
                        .truncate()
                        .selected_text(&shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(device, String::new(), "All feedback outputs")
                                .on_hover_text("Every device with Output ticked in Preferences › MIDI");
                            for p in &self.midi.ports.1 {
                                ui.selectable_value(device, p.clone(), p);
                            }
                        })
                        .response
                        .on_hover_text(shown);
                    let text = MidiMessage::ALL
                        .iter()
                        .find(|(m, _)| m == message)
                        .map_or("", |(_, n)| n);
                    egui::ComboBox::from_id_salt("message")
                        .width(70.0)
                        .selected_text(text)
                        .show_ui(ui, |ui| {
                            for (m, n) in MidiMessage::ALL {
                                ui.selectable_value(message, m, n);
                            }
                        });
                    if *message != MidiMessage::Bend {
                        ui.add(egui::DragValue::new(number).range(0..=127))
                            .on_hover_text("CC or note number");
                    }
                    let mut ch = *channel + 1;
                    ui.add(egui::DragValue::new(&mut ch).range(1..=16).prefix("ch "))
                        .on_hover_text("MIDI channel");
                    *channel = ch - 1;
                    let r = ui
                        .selectable_label(learning, if learning { "Move it…" } else { "Learn" })
                        .on_hover_text("Then move or press the control on the device: this sends to the same one");
                    if r.clicked() {
                        (learn, cancel) = (!learning, learning);
                    }
                }
                To::Dmx {
                    protocol,
                    ip,
                    universe,
                    channel,
                    fine,
                } => {
                    egui::ComboBox::from_id_salt("protocol")
                        .width(90.0)
                        .selected_text(protocol.name())
                        .show_ui(ui, |ui| {
                            for p in [Protocol::ArtNet, Protocol::Sacn] {
                                ui.selectable_value(protocol, p, p.name());
                            }
                        });
                    let (hint, hover) = match protocol {
                        Protocol::ArtNet => ("Node IP", "IP of the Art-Net node (x.x.x.255: every node)"),
                        Protocol::Sacn => ("Multicast", "IP of the receiver; empty = multicast"),
                    };
                    typed_field(ui, "ip", ip, hint, 100.0).on_hover_text(hover);
                    match protocol {
                        Protocol::ArtNet => {
                            let (mut n, mut sub, mut u) = artnet_split(*universe);
                            ui.add(egui::DragValue::new(&mut n).range(0..=127).prefix("net "))
                                .on_hover_text("Art-Net net");
                            ui.add(egui::DragValue::new(&mut sub).range(0..=15).prefix("sub "))
                                .on_hover_text("Art-Net subnet");
                            ui.add(egui::DragValue::new(&mut u).range(0..=15).prefix("uni "))
                                .on_hover_text("Art-Net universe");
                            *universe = artnet_join(n, sub, u);
                        }
                        Protocol::Sacn => {
                            *universe = (*universe).max(1);
                            ui.add(egui::DragValue::new(universe).range(1..=63999).prefix("uni "))
                                .on_hover_text("sACN universe");
                        }
                    }
                    ui.add(egui::DragValue::new(channel).range(1..=UNIVERSE as u16).prefix("ch "))
                        .on_hover_text("DMX channel");
                    ui.checkbox(fine, "16 bit")
                        .on_hover_text("The next channel carries the fine part");
                }
            }
        });
        if to != s.to {
            s.set_to(to);
        }
        if learn {
            self.senders.learn = Some(s.id);
        } else if cancel {
            self.senders.learn = None;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new("Range").small().color(pal.text_weak));
            let range = 0.0..=s.to.max().unwrap_or(1.0);
            let any = s.to.max().is_none();
            for (v, hover) in [
                (&mut s.lo, "Sent for the source's 0"),
                (&mut s.hi, "Sent for the source's 1"),
            ] {
                let mut d = egui::DragValue::new(v);
                d = if any {
                    d.speed(0.01).max_decimals(3)
                } else {
                    d.range(range.clone()).max_decimals(0)
                };
                ui.add(d).on_hover_text(hover);
            }
            if ui
                .small_button("Flip")
                .on_hover_text("Upside down: the source's 0 is sent as the high value")
                .clicked()
            {
                std::mem::swap(&mut s.lo, &mut s.hi);
            }
        });
        if let Some(e) = self.senders.errors.get(&s.id).filter(|_| s.enabled) {
            ui.add(egui::Label::new(RichText::new(e).small().color(pal.danger)).wrap());
        }
        remove
    }
}

/// An OSC sender's value as it's sent.
fn osc_text(arg: OscArg, v: f64) -> String {
    match arg {
        OscArg::Float => format!("{v:.3}"),
        OscArg::Int => format!("{v:.0}"),
        OscArg::Bool => if v >= 0.5 { "true" } else { "false" }.into(),
        OscArg::Impulse => if v >= 0.5 { "press" } else { "–" }.into(),
        OscArg::Colour | OscArg::ColourText => {
            let [r, g, b, a] = unpack_colour(v);
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

/// A text field that applies on Enter or when it's left, so nothing is sent
/// to the half-typed addresses on the way.
pub(super) fn typed_field(ui: &mut egui::Ui, salt: &str, value: &mut String, hint: &str, width: f32) -> egui::Response {
    let id = ui.make_persistent_id(salt);
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.clone());
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .hint_text(hint)
            .desired_width(width),
    );
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *value = text.trim().to_owned();
        }
    }
    r
}

/// Set (or clear) the error of the DMX senders on `node` (`None`: all).
fn dmx_error(senders: &[Sender], errors: &mut HashMap<Id, String>, node: Option<&DmxNode>, error: Option<&str>) {
    for s in senders.iter().filter(|s| s.enabled) {
        let on = match (&s.to, node) {
            (To::Dmx { .. }, None) => true,
            (
                To::Dmx {
                    protocol, ip, universe, ..
                },
                Some(n),
            ) => {
                *protocol == n.protocol() && ip.trim() == n.ip && (*universe == n.universe || n.sacn && n.universe == 1)
            }
            _ => false,
        };
        match error {
            Some(e) if on => {
                errors.insert(s.id, e.to_owned());
            }
            None if on => {
                errors.remove(&s.id);
            }
            _ => {}
        }
    }
}

fn midi_text(m: MidiMessage, channel: u8, number: u8) -> String {
    let ch = channel + 1;
    match m {
        MidiMessage::Note => format!("Note {number} ch{ch}"),
        MidiMessage::Cc => format!("CC{number} ch{ch}"),
        MidiMessage::Bend => format!("Bend ch{ch}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_of_enabled_senders_once() {
        let midi = |id, device: &str| {
            Sender::new(
                id,
                From::Signal { id: 1 },
                To::Midi {
                    device: device.into(),
                    message: MidiMessage::Cc,
                    channel: 0,
                    number: 1,
                },
            )
        };
        let mut l = vec![midi(1, "B"), midi(2, "A"), midi(3, "B"), midi(4, ""), midi(5, "C")];
        l[4].enabled = false;
        assert_eq!(midi_devices(&l), ["A", "B"]);
    }

    #[test]
    fn typed_fields_apply_when_left() {
        let ctx = egui::Context::default();
        let mut value = "10.0.0.2:9000".to_owned();
        let frame = |events: Vec<egui::Event>, value: &mut String, focus: bool| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let r = typed_field(ui, "host", value, "", 100.0);
                if focus {
                    r.request_focus();
                }
            });
            out.textures_delta.clear();
        };
        frame(vec![], &mut value, true);
        frame(vec![egui::Event::Text("1".into())], &mut value, false);
        assert_eq!(value, "10.0.0.2:9000", "still typing");
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(vec![enter], &mut value, false);
        assert_eq!(value.len(), "10.0.0.2:90001".len(), "{value}");
    }

    #[test]
    fn dmx_errors_reach_the_senders_of_that_node() {
        let mut l = vec![
            Sender::new(1, From::Signal { id: 1 }, To::dmx()),
            Sender::new(2, From::Signal { id: 1 }, To::midi()),
            Sender::new(3, From::Signal { id: 1 }, To::dmx()),
        ];
        if let To::Dmx { universe, .. } = &mut l[2].to {
            *universe = 4;
        }
        let node = DmxNode {
            sacn: false,
            ip: "127.0.0.1".into(),
            universe: 0,
        };
        let mut e = HashMap::new();
        dmx_error(&l, &mut e, Some(&node), Some("down"));
        assert_eq!(e.keys().copied().collect::<Vec<_>>(), [1]);
        dmx_error(&l, &mut e, Some(&node), None);
        assert!(e.is_empty());
    }
}
