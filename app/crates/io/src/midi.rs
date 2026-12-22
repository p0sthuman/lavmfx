//! MIDI in / out (midir: ALSA / CoreMIDI / WinMM).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lavmfx_core::midiclock::{ClockFollower, ClockNow};
use lavmfx_core::timecode::{MtcDecoder, Reading, SharedTimecode};

use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use crate::{IoError, Result};

const CLIENT: &str = "LAVMFX";

/// The parts of a MIDI message shortcuts care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum MidiKind {
    Note,
    Cc,
    /// Pitch bend (14 bit, `number` unused).
    Bend,
}

/// One channel message (channel 0..15).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiMsg {
    pub kind: MidiKind,
    pub channel: u8,
    pub number: u8,
    /// 0..1 (velocity / CC value / bend); note off = 0.
    pub value: f64,
}

impl MidiMsg {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let (&status, rest) = b.split_first()?;
        let channel = status & 0x0f;
        let d = |i: usize| rest.get(i).copied().unwrap_or(0);
        Some(match status & 0xf0 {
            0x90 => Self {
                kind: MidiKind::Note,
                channel,
                number: d(0),
                value: d(1) as f64 / 127.0,
            },
            0x80 => Self {
                kind: MidiKind::Note,
                channel,
                number: d(0),
                value: 0.0,
            },
            0xb0 => Self {
                kind: MidiKind::Cc,
                channel,
                number: d(0),
                value: d(1) as f64 / 127.0,
            },
            0xe0 => Self {
                kind: MidiKind::Bend,
                channel,
                number: 0,
                value: ((d(1) as u16) << 7 | d(0) as u16) as f64 / 16383.0,
            },
            _ => return None,
        })
    }

    /// Bytes to send `value` (0..1) as this kind of message.
    pub fn bytes(&self) -> Vec<u8> {
        let v7 = (self.value.clamp(0.0, 1.0) * 127.0).round() as u8;
        match self.kind {
            MidiKind::Note => vec![0x90 | self.channel, self.number & 0x7f, v7],
            MidiKind::Cc => vec![0xb0 | self.channel, self.number & 0x7f, v7],
            MidiKind::Bend => {
                let v = (self.value.clamp(0.0, 1.0) * 16383.0).round() as u16;
                vec![0xe0 | self.channel, (v & 0x7f) as u8, (v >> 7) as u8]
            }
        }
    }
}

/// A message and the input port it came from.
#[derive(Debug, Clone)]
pub struct MidiIn {
    pub device: String,
    pub msg: MidiMsg,
}

/// Port names (inputs, outputs); our own ports are left out.
pub fn ports() -> (Vec<String>, Vec<String>) {
    let ins: Vec<String> = MidiInput::new(CLIENT)
        .map(|m| m.ports().iter().filter_map(|p| m.port_name(p).ok()).collect())
        .unwrap_or_default();
    let outs: Vec<String> = MidiOutput::new(CLIENT)
        .map(|m| m.ports().iter().filter_map(|p| m.port_name(p).ok()).collect())
        .unwrap_or_default();
    let mine = |n: &String| !n.starts_with(CLIENT);
    (
        ins.into_iter().filter(mine).collect(),
        outs.into_iter().filter(mine).collect(),
    )
}

/// An open input and the MIDI clock heard on it.
struct Input {
    name: String,
    _conn: MidiInputConnection<()>,
    clock: Arc<Mutex<ClockFollower>>,
}

/// Open input ports, all delivering into one queue.
pub struct MidiInputs {
    open: Vec<Input>,
    tx: Sender<MidiIn>,
    rx: Receiver<MidiIn>,
    mtc: Arc<SharedTimecode>,
}

impl MidiInputs {
    /// No input open yet. MIDI Timecode from any of them goes to `mtc`.
    pub fn new(mtc: Arc<SharedTimecode>) -> Self {
        let (tx, rx) = channel();
        Self {
            open: Vec::new(),
            tx,
            rx,
            mtc,
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.open.iter().map(|i| i.name.clone()).collect()
    }

    /// Have exactly the inputs `names` open. Those that stay aren't touched,
    /// so plugging in another device doesn't interrupt a running clock.
    pub fn set_open(&mut self, names: &[String]) -> Result<()> {
        self.open.retain(|i| names.contains(&i.name));
        let probe = MidiInput::new(CLIENT).map_err(|e| IoError::Other(e.to_string()))?;
        for p in probe.ports() {
            let Ok(name) = probe.port_name(&p) else { continue };
            if !names.contains(&name) || self.open.iter().any(|i| i.name == name) {
                continue;
            }
            let mut m = MidiInput::new(CLIENT).map_err(|e| IoError::Other(e.to_string()))?;
            // Timecode (F1), sysex (full-frame MTC) and the clock are wanted.
            m.ignore(midir::Ignore::ActiveSense);
            let tx = self.tx.clone();
            let dev = name.clone();
            let mtc = self.mtc.clone();
            let mut dec = MtcDecoder::default();
            let clock: Arc<Mutex<ClockFollower>> = Arc::default();
            let ticks = clock.clone();
            match m.connect(
                &p,
                "lavmfx-in",
                move |_, bytes, _| {
                    let at = Instant::now();
                    if ticks.lock().is_ok_and(|mut c| c.message(bytes, at)) {
                        return;
                    }
                    if let Some(p) = dec.message(bytes) {
                        mtc.store(Reading {
                            secs: p.secs,
                            fps: p.fps,
                            at,
                            locate: p.full,
                        });
                        return;
                    }
                    if let Some(msg) = MidiMsg::parse(bytes) {
                        let _ = tx.send(MidiIn {
                            device: dev.clone(),
                            msg,
                        });
                    }
                },
                (),
            ) {
                Ok(c) => self.open.push(Input { name, _conn: c, clock }),
                Err(e) => log::warn!("MIDI in {name}: {e}"),
            }
        }
        Ok(())
    }

    /// The MIDI clock arriving on input `device` (None = no clock).
    pub fn clock(&self, device: &str) -> Option<ClockNow> {
        let i = self.open.iter().find(|i| i.name == device)?;
        i.clock.lock().ok()?.now(Instant::now())
    }

    pub fn poll(&self) -> Vec<MidiIn> {
        self.rx.try_iter().collect()
    }
}

/// The open output connections, shared with the sync thread (Windows opens a
/// port only once).
#[derive(Clone, Default)]
pub struct OutPorts(Arc<Mutex<Vec<(String, MidiOutputConnection)>>>);

impl OutPorts {
    /// Send bytes to the open output `to`.
    pub fn send_raw(&self, to: &str, bytes: &[u8]) {
        let Ok(mut conns) = self.0.lock() else { return };
        for (n, c) in conns.iter_mut().filter(|(n, _)| n == to) {
            if let Err(e) = c.send(bytes) {
                log::debug!("MIDI out {n}: {e}");
            }
        }
    }
}

/// Open output ports by name (feedback: LEDs, motor faders; senders; clock).
#[derive(Default)]
pub struct MidiOutputs {
    ports: OutPorts,
}

impl MidiOutputs {
    /// Have exactly the outputs `names` open; those that stay aren't touched.
    /// An output in `clocked` gets a clock Stop before it closes.
    pub fn set_open(&mut self, names: &[String], clocked: &[String]) -> Result<()> {
        let Ok(mut conns) = self.ports.0.lock() else {
            return Ok(());
        };
        conns.retain_mut(|(n, c)| {
            let keep = names.contains(n);
            if !keep && clocked.contains(n) {
                let _ = c.send(&[lavmfx_core::midiclock::STOP]);
            }
            keep
        });
        let probe = MidiOutput::new(CLIENT).map_err(|e| IoError::Other(e.to_string()))?;
        for p in probe.ports() {
            let Ok(name) = probe.port_name(&p) else { continue };
            if !names.contains(&name) || conns.iter().any(|(n, _)| *n == name) {
                continue;
            }
            let m = MidiOutput::new(CLIENT).map_err(|e| IoError::Other(e.to_string()))?;
            match m.connect(&p, "lavmfx-out") {
                Ok(c) => conns.push((name, c)),
                Err(e) => log::warn!("MIDI out {name}: {e}"),
            }
        }
        Ok(())
    }

    /// The open ports, for the sync thread.
    pub fn ports(&self) -> OutPorts {
        self.ports.clone()
    }

    pub fn names(&self) -> Vec<String> {
        self.ports
            .0
            .lock()
            .map(|c| c.iter().map(|(n, _)| n.clone()).collect())
            .unwrap_or_default()
    }

    /// Send to the output named `device`, or to all when `None`.
    pub fn send(&mut self, device: Option<&str>, msg: &MidiMsg) {
        let b = msg.bytes();
        let Ok(mut conns) = self.ports.0.lock() else { return };
        for (n, c) in conns.iter_mut() {
            if device.is_none_or(|d| d == n) {
                let _ = c.send(&b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_encode() {
        let m = MidiMsg::parse(&[0x91, 60, 127]).unwrap();
        assert_eq!((m.kind, m.channel, m.number, m.value), (MidiKind::Note, 1, 60, 1.0));
        assert_eq!(MidiMsg::parse(&[0x81, 60, 64]).unwrap().value, 0.0);
        let c = MidiMsg::parse(&[0xb0, 7, 64]).unwrap();
        assert_eq!(c.kind, MidiKind::Cc);
        assert_eq!(c.bytes(), vec![0xb0, 7, 64]);
        assert!(MidiMsg::parse(&[0xf8]).is_none(), "the clock has its own follower");
    }

    /// Needs ALSA sequencer: a virtual port feeds a real input connection.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn virtual_port_loopback() {
        use midir::os::unix::VirtualOutput;
        let out = MidiOutput::new("Loop").unwrap();
        let mut v = out.create_virtual("loop-test").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (ins, _) = ports();
        let name = ins
            .into_iter()
            .find(|n| n.contains("loop-test"))
            .expect("virtual port listed");
        let mtc = Arc::new(SharedTimecode::default());
        let mut inputs = MidiInputs::new(mtc.clone());
        inputs.set_open(std::slice::from_ref(&name)).unwrap();
        inputs.set_open(std::slice::from_ref(&name)).unwrap();
        assert_eq!(inputs.names(), std::slice::from_ref(&name), "still open once");
        v.send(&[0xb0, 1, 127]).unwrap();
        // MIDI Timecode: 8 quarter frames of 01:02:03:04 at 25 fps, then a clock tick.
        use lavmfx_core::timecode::{Fps, Timecode, mtc_quarter_frames};
        for q in mtc_quarter_frames(Timecode::new(1, 2, 3, 4), Fps::F25) {
            v.send(&q).unwrap();
        }
        assert!(inputs.clock(&name).is_none());
        for _ in 0..48 {
            v.send(&[0xf8]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let c = inputs.clock(&name).expect("MIDI clock followed");
        assert!((200.0..=251.0).contains(&c.bpm), "10 ms ticks (sleep runs late): {c:?}");
        let got = inputs.poll();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].msg.number, 1);
        let r = mtc.load().expect("MTC decoded");
        assert_eq!(r.fps, Fps::F25);
        assert_eq!(Timecode::from_seconds(r.secs, r.fps), Timecode::new(1, 2, 3, 5));
        // Full frame (locate).
        v.send(&[0xF0, 0x7F, 0x7F, 0x01, 0x01, 0x20 | 2, 0, 0, 0, 0xF7])
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let r = mtc.load().unwrap();
        assert!(r.locate);
        assert_eq!(Timecode::from_seconds(r.secs, r.fps), Timecode::new(2, 0, 0, 0));
    }
}
