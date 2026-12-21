//! MIDI messages that must go out on time, whatever the frame rate: the MIDI
//! clock and MIDI Timecode. A thread of its own sends them; the app only tells
//! it, once a frame, where the beat and the timecode are.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lavmfx_core::midiclock::{BeatState, ClockGen};
use lavmfx_core::timecode_out::{MtcGen, TcState};

use crate::midi::OutPorts;

/// Longest sleep, so new settings and tempo changes come through at once.
const MAX_SLEEP: Duration = Duration::from_millis(4);

/// What to send, and where.
#[derive(Clone, Default)]
pub struct SyncState {
    /// The open outputs (shared with the lamp feedback and the senders).
    pub ports: OutPorts,
    /// MIDI clock: our beat, None = off.
    pub clock: Option<BeatState>,
    /// Outputs the clock goes to.
    pub clock_to: Vec<String>,
    /// Send Start / Stop / Continue with it.
    pub transport: bool,
    /// MIDI Timecode, None = off.
    pub tc: Option<TcState>,
    /// Outputs the timecode goes to.
    pub tc_to: Vec<String>,
}

/// The sending thread; it ends (after a Stop) when this is dropped.
pub struct MidiSync {
    state: Arc<Mutex<SyncState>>,
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MidiSync {
    pub fn start() -> std::io::Result<Self> {
        let state: Arc<Mutex<SyncState>> = Arc::default();
        let quit = Arc::new(AtomicBool::new(false));
        let (s, q) = (state.clone(), quit.clone());
        let thread = std::thread::Builder::new()
            .name("midi-sync".into())
            .spawn(move || run(&s, &q))?;
        Ok(Self {
            state,
            quit,
            thread: Some(thread),
        })
    }

    /// Once a frame.
    pub fn set(&self, s: SyncState) {
        if let Ok(mut g) = self.state.lock() {
            *g = s;
        }
    }
}

impl Drop for MidiSync {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(state: &Mutex<SyncState>, quit: &AtomicBool) {
    // One per receiver: a new one starts on the next bar line while the
    // others run on.
    let mut clocks: HashMap<String, ClockGen> = HashMap::new();
    let mut out = Vec::new();
    let mut mtc = MtcGen::default();
    let mut frames = Vec::new();
    loop {
        let s = match state.lock() {
            Ok(g) => g.clone(),
            Err(_) => return,
        };
        let quitting = quit.load(Ordering::Acquire);
        let beat = s.clock.filter(|_| !quitting);
        clocks.retain(|to, g| {
            let keep = beat.is_some() && s.clock_to.contains(to);
            if !keep {
                g.stop(&mut out);
                out.drain(..).for_each(|m| s.ports.send_raw(to, &[m]));
            }
            keep
        });
        if quitting {
            return;
        }
        let mut sleep = MAX_SLEEP;
        if let Some(b) = beat {
            for to in &s.clock_to {
                if !clocks.contains_key(to) {
                    clocks.insert(to.clone(), ClockGen::default());
                }
                let Some(g) = clocks.get_mut(to) else { continue };
                let now = Instant::now();
                g.due(&b, now, s.transport, &mut out);
                out.drain(..).for_each(|m| s.ports.send_raw(to, &[m]));
                sleep = sleep.min(g.wait(&b, now));
            }
        }
        match s.tc.filter(|_| !s.tc_to.is_empty()) {
            Some(tc) => {
                let now = Instant::now();
                mtc.due(&tc, now, &mut frames);
                for m in frames.drain(..) {
                    s.tc_to.iter().for_each(|to| s.ports.send_raw(to, &m));
                }
                sleep = sleep.min(mtc.wait(&tc, now));
            }
            None => mtc = MtcGen::default(),
        }
        // At least a little rest, also when behind.
        std::thread::sleep(sleep.max(Duration::from_micros(200)));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::midi::MidiOutputs;
    use lavmfx_core::midiclock::ClockFollower;
    use midir::os::unix::VirtualInput;

    /// Needs the ALSA sequencer: the thread's clock through a real port.
    #[test]
    #[ignore]
    fn virtual_port_hears_the_clock() {
        let heard: Arc<Mutex<(ClockFollower, Vec<u8>)>> = Arc::default();
        let h = heard.clone();
        let mut input = midir::MidiInput::new("Sync").unwrap();
        input.ignore(midir::Ignore::None);
        let _port = input
            .create_virtual(
                "sync-test",
                move |_, b, _| {
                    let mut h = h.lock().unwrap();
                    h.0.message(b, Instant::now());
                    if b[0] != lavmfx_core::midiclock::TICK {
                        h.1.push(b[0]);
                    }
                },
                (),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let (_, outs) = crate::midi::ports();
        let name = outs.into_iter().find(|n| n.contains("sync-test")).expect("listed");
        let mut o = MidiOutputs::default();
        o.set_open(std::slice::from_ref(&name), &[]).unwrap();
        let t0 = Instant::now();
        let sync = MidiSync::start().unwrap();
        let beat = BeatState {
            beats: 0.0,
            bpm: 133.0,
            at: t0,
        };
        sync.set(SyncState {
            ports: o.ports(),
            clock: Some(beat),
            clock_to: vec![name],
            transport: true,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_secs(4));
        let now = Instant::now();
        let n = heard.lock().unwrap().0.now(now).expect("a clock");
        assert!((n.bpm - 133.0).abs() < 0.2, "{n:?}");
        assert!(
            (n.beats - beat.beats_at(now)).abs() < 0.03,
            "{n:?}, {}",
            beat.beats_at(now)
        );
        drop(sync);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(heard.lock().unwrap().1, [0xFA, 0xFC], "Start, then Stop at the end");
    }
}
