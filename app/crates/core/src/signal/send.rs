//! Senders: a signal or a parameter sent out as OSC, MIDI or DMX, to drive
//! lights, other apps or a controller's lamps.
//!
//! Senders are saved in the composition ([`crate::Composition::senders`]).
//! The app reads each source once a frame, [`SendRun::step`] says which OSC
//! and MIDI values changed, and [`dmx_levels`] builds the DMX universes.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::Id;
use crate::dmx::{Protocol, UNIVERSE};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from")]
pub enum From {
    Signal {
        #[serde(rename = "source")]
        id: Id,
    },
    /// A range parameter as it is after its animation and signal inputs.
    Param {
        #[serde(rename = "source")]
        id: Id,
        /// Its control address when the sender was made, to show.
        #[serde(default)]
        label: String,
    },
}

impl From {
    pub fn id(&self) -> Id {
        match self {
            From::Signal { id } | From::Param { id, .. } => *id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MidiMessage {
    Note,
    #[default]
    Cc,
    /// Pitch bend (14 bit, no number).
    Bend,
}

impl MidiMessage {
    pub const ALL: [(MidiMessage, &'static str); 3] = [
        (MidiMessage::Cc, "CC"),
        (MidiMessage::Note, "Note"),
        (MidiMessage::Bend, "Pitch bend"),
    ];
}

/// The argument an OSC sender's messages carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OscArg {
    #[default]
    Float,
    Int,
    /// True from the middle of the source up.
    Bool,
    /// Nothing but the message, when the source rises through its middle.
    Impulse,
    /// A colour signal, as an OSC colour.
    Colour,
    /// A colour signal, as the text `#rrggbbaa`.
    ColourText,
}

impl OscArg {
    pub const ALL: [(OscArg, &'static str); 6] = [
        (OscArg::Float, "Float"),
        (OscArg::Int, "Int"),
        (OscArg::Bool, "True / False"),
        (OscArg::Impulse, "Impulse"),
        (OscArg::Colour, "Colour"),
        (OscArg::ColourText, "Colour text"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(a, _)| *a == self).map_or("", |(_, n)| n)
    }

    pub fn is_colour(self) -> bool {
        matches!(self, OscArg::Colour | OscArg::ColourText)
    }

    fn is_float(&self) -> bool {
        *self == OscArg::Float
    }
}

/// A colour as the one number senders compare and pass on.
pub fn pack_colour(c: [f32; 4]) -> f64 {
    let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    f64::from(u32::from_be_bytes(b))
}

/// Red, green, blue, alpha of a [`pack_colour`] number.
pub fn unpack_colour(v: f64) -> [u8; 4] {
    (v as u32).to_be_bytes()
}

fn one() -> u16 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "to")]
pub enum To {
    Osc {
        address: String,
        /// `ip:port`; empty = where Preferences › OSC sends.
        #[serde(default)]
        host: String,
        #[serde(default, skip_serializing_if = "OscArg::is_float")]
        arg: OscArg,
    },
    Midi {
        /// Output port name; empty = every output switched on in Preferences.
        #[serde(default)]
        device: String,
        #[serde(default)]
        message: MidiMessage,
        /// 0..15.
        #[serde(default)]
        channel: u8,
        #[serde(default)]
        number: u8,
    },
    Dmx {
        #[serde(default)]
        protocol: Protocol,
        /// Node IP; sACN: empty = multicast.
        #[serde(default)]
        ip: String,
        /// As in [`crate::dmx::Lumiverse::universe`].
        #[serde(default)]
        universe: u16,
        /// 1..=512.
        #[serde(default = "one")]
        channel: u16,
        /// 16 bit: the next channel carries the fine part.
        #[serde(default)]
        fine: bool,
    },
}

impl To {
    /// A fresh one of each kind.
    pub fn osc(address: String) -> Self {
        To::Osc {
            address,
            host: String::new(),
            arg: OscArg::Float,
        }
    }

    pub fn midi() -> Self {
        To::Midi {
            device: String::new(),
            message: MidiMessage::Cc,
            channel: 0,
            number: 1,
        }
    }

    /// Never a real network by default: the user picks the node.
    pub fn dmx() -> Self {
        To::Dmx {
            protocol: Protocol::ArtNet,
            ip: "127.0.0.1".into(),
            universe: 0,
            channel: 1,
            fine: false,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            To::Osc { .. } => "OSC",
            To::Midi { .. } => "MIDI",
            To::Dmx { .. } => "DMX",
        }
    }

    /// The argument of an OSC destination.
    pub fn osc_arg(&self) -> Option<OscArg> {
        match self {
            To::Osc { arg, .. } => Some(*arg),
            _ => None,
        }
    }

    /// The largest number it can carry (`None`: any).
    pub fn max(&self) -> Option<f64> {
        match self {
            To::Osc { .. } => None,
            To::Midi {
                message: MidiMessage::Bend,
                ..
            } => Some(16383.0),
            To::Midi { .. } => Some(127.0),
            To::Dmx { fine: true, .. } => Some(65535.0),
            To::Dmx { .. } => Some(255.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sender {
    pub id: Id,
    pub enabled: bool,
    #[serde(flatten)]
    pub from: From,
    #[serde(flatten)]
    pub to: To,
    /// What the source's 0 and 1 are sent as (`lo` > `hi`: upside down).
    pub lo: f64,
    pub hi: f64,
}

impl Sender {
    pub fn new(id: Id, from: From, to: To) -> Self {
        let hi = to.max().unwrap_or(1.0);
        Self {
            id,
            enabled: true,
            from,
            to,
            lo: 0.0,
            hi,
        }
    }

    /// Change the destination; the range keeps its place in what the new
    /// one can carry.
    pub fn set_to(&mut self, to: To) {
        let (a, b) = (self.to.max().unwrap_or(1.0), to.max().unwrap_or(1.0));
        self.to = to;
        if a != b {
            self.lo = self.lo / a * b;
            self.hi = self.hi / a * b;
        }
    }

    /// It reads its source's colour ([`pack_colour`]), not a level.
    pub fn is_colour(&self) -> bool {
        self.to.osc_arg().is_some_and(OscArg::is_colour)
    }

    /// It only knows on and off.
    pub fn is_switch(&self) -> bool {
        match self.to.osc_arg() {
            Some(OscArg::Bool | OscArg::Impulse) => true,
            Some(OscArg::Int) => (self.hi - self.lo).abs() == 1.0,
            _ => false,
        }
    }

    /// What's sent for a source at `u` (0..1, or its packed colour).
    pub fn value(&self, u: f64) -> f64 {
        if self.is_colour() {
            return u;
        }
        let v = self.lo + u * (self.hi - self.lo);
        let v = if v.is_finite() { v } else { 0.0 };
        match (self.to.max(), self.to.osc_arg()) {
            (Some(max), _) => v.round().clamp(0.0, max),
            (_, Some(OscArg::Int)) => v.round(),
            (_, Some(OscArg::Bool | OscArg::Impulse)) => f64::from(u8::from(v >= 0.5)),
            _ => v,
        }
    }
}

/// `ip:port` (or `localhost:port`). Host names aren't looked up: that could
/// hold up the show for seconds.
pub fn parse_host(host: &str) -> Option<(String, u16)> {
    let (ip, port) = host.trim().rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p > 0)?;
    let ip = if ip.eq_ignore_ascii_case("localhost") {
        "127.0.0.1"
    } else {
        ip
    };
    ip.parse::<std::net::Ipv4Addr>().ok()?;
    Some((ip.to_owned(), port))
}

/// What each OSC / MIDI sender sent last (runtime, kept by the app).
#[derive(Debug, Default)]
pub struct SendRun {
    last: HashMap<Id, (To, f64)>,
}

impl SendRun {
    /// The OSC and MIDI senders whose value changed: (index, value). A new
    /// or changed sender sends its first value; one whose source is gone,
    /// or that's off, sends nothing. While not `due` only switches are
    /// looked at: a press can be shorter than the time between two sends.
    pub fn step(
        &mut self,
        senders: &[Sender],
        due: bool,
        source: impl Fn(&Sender) -> Option<f64>,
    ) -> Vec<(usize, f64)> {
        let mut out = Vec::new();
        for (i, s) in senders.iter().enumerate() {
            if !s.enabled || matches!(s.to, To::Dmx { .. }) || !(due || s.is_switch()) {
                continue;
            }
            let Some(v) = source(s).map(|u| s.value(u)) else {
                continue;
            };
            let eps = (s.hi - s.lo).abs() * 1e-6;
            let same = self
                .last
                .get(&s.id)
                .is_some_and(|(to, l)| *to == s.to && (l - v).abs() <= eps);
            if !same {
                // An impulse is the press alone.
                if v >= 0.5 || s.to.osc_arg() != Some(OscArg::Impulse) {
                    out.push((i, v));
                }
                self.last.insert(s.id, (s.to.clone(), v));
            }
        }
        self.last
            .retain(|id, _| senders.iter().any(|s| s.id == *id && s.enabled));
        out
    }

    /// The receiver has what `s` sends for a source at `u` already.
    pub fn known(&mut self, s: &Sender, u: f64) {
        self.last.insert(s.id, (s.to.clone(), s.value(u)));
    }

    /// Send `id`'s value again next time (it couldn't be sent).
    pub fn retry(&mut self, id: Id) {
        self.last.remove(&id);
    }
}

/// One DMX universe of one node.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DmxNode {
    pub sacn: bool,
    pub ip: String,
    pub universe: u16,
}

impl DmxNode {
    pub fn protocol(&self) -> Protocol {
        if self.sacn { Protocol::Sacn } else { Protocol::ArtNet }
    }
}

/// The channels the DMX senders set, per universe: (channel from 0, level).
/// Senders on the same channel: the highest wins, as on a lighting desk.
pub fn dmx_levels(senders: &[Sender], source: impl Fn(&From) -> Option<f64>) -> BTreeMap<DmxNode, BTreeMap<usize, u8>> {
    let mut out: BTreeMap<DmxNode, BTreeMap<usize, u8>> = BTreeMap::new();
    for s in senders.iter().filter(|s| s.enabled) {
        let To::Dmx {
            protocol,
            ip,
            universe,
            channel,
            fine,
        } = &s.to
        else {
            continue;
        };
        let Some(v) = source(&s.from).map(|u| s.value(u)) else {
            continue;
        };
        let sacn = *protocol == Protocol::Sacn;
        let levels = out
            .entry(DmxNode {
                sacn,
                ip: ip.trim().to_owned(),
                universe: if sacn { (*universe).max(1) } else { *universe },
            })
            .or_default();
        let at = usize::from((*channel).max(1)) - 1;
        let n = v as u16;
        let bytes: &[u8] = if *fine { &n.to_be_bytes() } else { &[n.min(255) as u8] };
        for (k, b) in bytes.iter().enumerate().filter(|(k, _)| at + k < UNIVERSE) {
            let l = levels.entry(at + k).or_insert(0);
            *l = (*l).max(*b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sender(id: Id, to: To) -> Sender {
        Sender::new(id, From::Signal { id: 1 }, to)
    }

    #[test]
    fn values_in_the_destinations_units() {
        let mut s = sender(9, To::midi());
        assert_eq!((s.value(0.0), s.value(0.5), s.value(1.0)), (0.0, 64.0, 127.0));
        assert_eq!(s.value(f64::NAN), 0.0);
        assert_eq!(s.value(3.0), 127.0);
        (s.lo, s.hi) = (127.0, 0.0);
        assert_eq!(s.value(0.25), 95.0);
        s.set_to(To::dmx());
        assert_eq!((s.lo, s.hi), (255.0, 0.0), "still upside down over the full range");
        s.set_to(To::osc("/x".into()));
        assert_eq!((s.lo, s.hi), (1.0, 0.0));
        (s.lo, s.hi) = (-10.0, 10.0);
        assert_eq!(s.value(0.5), 0.0);
        assert_eq!(s.value(0.0), -10.0, "OSC takes any number");
    }

    #[test]
    fn only_changes_are_sent() {
        let mut run = SendRun::default();
        let mut l = vec![sender(9, To::midi()), sender(10, To::osc("/a".into()))];
        assert_eq!(run.step(&l, true, |_| Some(0.5)), [(0, 64.0), (1, 0.5)]);
        assert_eq!(run.step(&l, true, |_| Some(0.5)), []);
        // Less than a MIDI step.
        assert_eq!(run.step(&l, true, |_| Some(0.501)), [(1, 0.501)]);
        assert_eq!(run.step(&l, true, |_| None), []);
        l[0].to = To::Midi {
            device: "X".into(),
            message: MidiMessage::Cc,
            channel: 0,
            number: 2,
        };
        assert_eq!(run.step(&l, true, |_| Some(0.501)), [(0, 64.0)], "a new destination");
        l[0].enabled = false;
        assert_eq!(run.step(&l, true, |_| Some(1.0)), [(1, 1.0)]);
        l[0].enabled = true;
        assert_eq!(run.step(&l, true, |_| Some(1.0)), [(0, 127.0)], "back on");
        run.retry(9);
        assert_eq!(run.step(&l, true, |_| Some(1.0)), [(0, 127.0)]);
    }

    #[test]
    fn osc_arguments() {
        let with = |arg| {
            let to = To::Osc {
                address: "/a".into(),
                host: String::new(),
                arg,
            };
            sender(3, to)
        };
        let mut int = with(OscArg::Int);
        assert!(int.is_switch());
        (int.lo, int.hi) = (-4.0, 4.0);
        assert_eq!((int.value(0.0), int.value(0.6), int.is_switch()), (-4.0, 1.0, false));
        let red = pack_colour([1.0, 0.0, 0.5, 1.0]);
        assert_eq!(with(OscArg::Colour).value(red), red);
        assert_eq!(unpack_colour(red), [255, 0, 128, 255]);
        let mut run = SendRun::default();
        // An impulse: once per press, nothing on release or at first sight.
        let l = [with(OscArg::Impulse)];
        let mut go = |u: f64| run.step(&l, false, |_| Some(u)).len();
        assert_eq!([0.0, 1.0, 1.0, 0.0, 1.0].map(&mut go), [0, 1, 0, 0, 1]);
        // Numbers wait until they're due, switches don't.
        let l = [with(OscArg::Float), with(OscArg::Bool)];
        assert_eq!(SendRun::default().step(&l[..1], false, |_| Some(1.0)), []);
        assert_eq!(SendRun::default().step(&l[1..], false, |_| Some(0.7)), [(0, 1.0)]);
        // What the receiver has isn't sent.
        let mut run = SendRun::default();
        run.known(&int, 0.6);
        assert_eq!(run.step(std::slice::from_ref(&int), true, |_| Some(0.6)), []);
        assert_eq!(run.step(&[int], true, |_| Some(1.0)), [(0, 4.0)]);
        // Older files have no argument kind.
        let j = serde_json::to_string(&with(OscArg::Float)).unwrap();
        assert!(!j.contains("arg"), "{j}");
        let s = with(OscArg::ColourText);
        assert_eq!(
            serde_json::from_str::<Sender>(&serde_json::to_string(&s).unwrap()).unwrap(),
            s
        );
    }

    #[test]
    fn dmx_universes_highest_wins_and_16_bit() {
        let dmx = |channel, fine, universe| To::Dmx {
            protocol: Protocol::ArtNet,
            ip: "10.0.0.2".into(),
            universe,
            channel,
            fine,
        };
        let mut low = sender(1, dmx(3, false, 0));
        low.hi = 100.0;
        let l = [
            low,
            sender(2, dmx(3, false, 0)),
            sender(3, dmx(10, true, 0)),
            sender(4, dmx(512, true, 1)),
        ];
        let u = dmx_levels(&l, |_| Some(1.0));
        assert_eq!(u.len(), 2);
        let levels: Vec<_> = u.values().collect();
        assert_eq!(
            levels[0].clone().into_iter().collect::<Vec<_>>(),
            [(2, 255), (9, 255), (10, 255)]
        );
        assert_eq!(
            levels[1].clone().into_iter().collect::<Vec<_>>(),
            [(511, 255)],
            "no channel 513"
        );
        let u = dmx_levels(&l[2..3], |_| Some(0.5));
        let v: Vec<u8> = u.values().next().unwrap().values().copied().collect();
        assert_eq!(v, 32768u16.to_be_bytes());
    }

    #[test]
    fn hosts() {
        assert_eq!(parse_host("192.168.1.5:9000"), Some(("192.168.1.5".into(), 9000)));
        assert_eq!(parse_host(" localhost:7001 "), Some(("127.0.0.1".into(), 7001)));
        for bad in ["", "9000", "example.com:9000", "1.2.3.4:0", "1.2.3.4:x"] {
            assert_eq!(parse_host(bad), None, "{bad}");
        }
    }

    #[test]
    fn json_round_trip_and_defaults() {
        for to in [To::osc("/a".into()), To::midi(), To::dmx()] {
            let s = Sender::new(
                4,
                From::Param {
                    id: 7,
                    label: "/composition/master".into(),
                },
                to,
            );
            let j = serde_json::to_string(&s).unwrap();
            assert_eq!(serde_json::from_str::<Sender>(&j).unwrap(), s, "{j}");
        }
    }
}
