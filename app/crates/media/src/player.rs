//! Threaded playback: a decode thread fills a small frame queue; the UI asks
//! for "the frame at clip time t" each render tick.
//!
//! Positions are *unwrapped* seconds: `pos = lap * duration + offset`, so
//! looping needs no special handling on the consumer side. Each frame is
//! tagged with the seek generation and lap it was decoded for; stale frames
//! (from before a scrub) are dropped.
//!
//! The first frame after a seek is shown at once, even when its time is
//! slightly past the playhead (playing backward, the playhead never gets
//! there). Soft seeks ([`Player::seek_soft`], one per frame when playing
//! backward/random) don't drop frames of earlier soft seeks: when decoding a
//! seek takes longer than a frame, the newest finished one is still shown.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{MediaInfo, OpenOptions, Result, VideoDecoder, VideoFrame};

const QUEUE: usize = 4;

/// Seconds of the clip the decoder may be behind the playhead. Further back
/// (a clip played faster than it decodes, a stall) it seeks to the playhead:
/// reading everything in between would keep the picture racing long after the
/// clip is back at a normal speed.
const MAX_BEHIND: f64 = 1.0;

enum Cmd {
    /// `one`: decode one frame, then wait for the next command.
    Seek { generation: u64, pos: f64, one: bool },
    /// After a `one` seek: read on from there.
    ReadOn,
}

struct Tagged {
    generation: u64,
    lap: i64,
    frame: VideoFrame,
}

pub struct Player {
    info: MediaInfo,
    cmd: Option<mpsc::Sender<Cmd>>,
    frames: Receiver<Tagged>,
    generation: u64,
    /// Generation of the last hard seek: older frames are dropped.
    hard_generation: u64,
    /// Generation of the frame shown last.
    shown_generation: u64,
    next: Option<Tagged>,
    /// Unwrapped time of the newest frame received since the last seek.
    received: Option<f64>,
    /// Picture (by number) the last seek went to, while scrubbing.
    scrubbed: Option<i64>,
    /// When the last seek was sent, and how long its first frame took.
    sought: Instant,
    seek_took: Duration,
    thread: Option<JoinHandle<()>>,
}

fn split(pos: f64, dur: f64) -> (i64, f64) {
    if dur <= 0.0 {
        return (0, pos.max(0.0));
    }
    let lap = (pos / dur).floor();
    (lap as i64, (pos - lap * dur).clamp(0.0, dur))
}

impl Player {
    pub fn open(path: &std::path::Path, opts: OpenOptions) -> Result<Self> {
        Ok(Self::new(crate::open(path, opts)?))
    }

    pub fn new(decoder: Box<dyn VideoDecoder>) -> Self {
        let info = decoder.info().clone();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (frame_tx, frame_rx) = mpsc::sync_channel(QUEUE);
        let name = format!("decode {}", info.path.file_name().unwrap_or_default().to_string_lossy());
        let thread = std::thread::Builder::new()
            .name(name)
            .spawn(move || decode_loop(decoder, cmd_rx, frame_tx))
            .expect("spawn decode thread");
        Self {
            info,
            cmd: Some(cmd_tx),
            frames: frame_rx,
            generation: 0,
            hard_generation: 0,
            shown_generation: 0,
            next: None,
            received: None,
            scrubbed: None,
            sought: Instant::now(),
            seek_took: Duration::ZERO,
            thread: Some(thread),
        }
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    pub fn duration(&self) -> f64 {
        self.info.duration.as_secs_f64()
    }

    /// Jump to unwrapped position `pos` (seconds). Used for scrubbing and cueing.
    pub fn seek(&mut self, pos: f64) {
        self.send_seek(pos);
        self.hard_generation = self.generation;
    }

    /// Like [`Self::seek`], but frames of earlier soft seeks still arriving
    /// may be shown (backward / random playback).
    pub fn seek_soft(&mut self, pos: f64) {
        self.send_seek(pos);
    }

    /// Follow a dragged playhead to `pos`, called for every picture of the
    /// interface. Unlike [`Self::seek`] a finished picture is shown even when
    /// the pointer has moved on since, so a file that takes longer than that
    /// to seek still moves along. The decoder stops at each picture: reading
    /// ahead it would pass the next one, and have to go back to a keyframe.
    /// Call [`Self::scrub_end`] when the drag is over.
    pub fn scrub(&mut self, pos: f64) {
        let fd = self.info.frame_duration().as_secs_f64().max(1e-3);
        let picture = (pos / fd + 1e-6).floor() as i64;
        if self.scrubbed != Some(picture) {
            self.send(pos, true);
            self.scrubbed = Some(picture);
        }
    }

    /// The drag is over: read on from its last picture. Does nothing when
    /// there was none.
    pub fn scrub_end(&mut self) {
        if self.scrubbed.take().is_some()
            && let Some(tx) = &self.cmd
        {
            let _ = tx.send(Cmd::ReadOn);
        }
    }

    /// A seek was sent whose frame hasn't been shown yet.
    pub fn seek_pending(&self) -> bool {
        self.shown_generation < self.generation
    }

    fn send_seek(&mut self, pos: f64) {
        self.send(pos, false);
    }

    fn send(&mut self, pos: f64, one: bool) {
        // A still's one frame is decoded once and stays: seeking can't change it.
        if self.info.is_still {
            return;
        }
        self.generation += 1;
        self.next = None;
        self.received = None;
        self.scrubbed = None;
        self.sought = Instant::now();
        if let Some(tx) = &self.cmd {
            let _ = tx.send(Cmd::Seek {
                generation: self.generation,
                pos,
                one,
            });
        }
    }

    /// Latest frame due at unwrapped position `pos`, if it differs from the
    /// last one returned. Never blocks. Seeks when the decoder is more than
    /// [`MAX_BEHIND`] behind.
    pub fn update(&mut self, pos: f64) -> Option<VideoFrame> {
        let (lap, offset) = split(pos, self.duration());
        let mut out = None;
        loop {
            let t = match self.next.take() {
                Some(t) => t,
                None => match self.frames.try_recv() {
                    Ok(t) => t,
                    Err(_) => break,
                },
            };
            if t.generation < self.hard_generation {
                continue;
            }
            if t.generation != self.generation {
                // An earlier soft seek's result: better than nothing.
                if t.generation > self.shown_generation {
                    self.shown_generation = t.generation;
                    out = Some(t.frame);
                }
                continue;
            }
            if self.received.is_none() {
                self.seek_took = self.sought.elapsed();
            }
            self.received = Some(t.lap as f64 * self.duration() + t.frame.pts.as_secs_f64());
            let fresh = self.shown_generation < self.generation;
            let due = fresh || (t.lap, t.frame.pts.as_secs_f64()) <= (lap, offset + 1e-4);
            if due {
                self.shown_generation = self.generation;
                out = Some(t.frame);
            } else {
                self.next = Some(t);
                break;
            }
        }
        // `received` is empty until a seek's first frame is in, so a slow
        // seek is never cut short by the next one. In between it reads on for
        // twice as long as the seek took: only seeking looks choppy.
        if self.next.is_none()
            && self.scrubbed.is_none()
            && self.received.is_some_and(|t| pos - t > MAX_BEHIND)
            && self.sought.elapsed() >= self.seek_took * 3
        {
            self.seek(pos);
        }
        out
    }
}

impl Player {
    /// Everything due at `pos` has been handed out by [`Self::update`]: the
    /// frame after it is already decoded (or this is a still that was
    /// shown). Offline rendering waits for this before taking a frame.
    pub fn caught_up(&mut self, pos: f64) -> bool {
        if self.info.is_still {
            return !self.seek_pending();
        }
        if self.seek_pending() {
            return false;
        }
        let (lap, offset) = split(pos, self.duration());
        loop {
            if self.next.is_none() {
                match self.frames.try_recv() {
                    Ok(t) if t.generation < self.generation => continue,
                    Ok(t) => self.next = Some(t),
                    Err(TryRecvError::Disconnected) => return true,
                    Err(TryRecvError::Empty) => return false,
                }
            }
            let t = self.next.as_ref().expect("filled above");
            // Not due yet: what's on screen is the right frame.
            return (t.lap, t.frame.pts.as_secs_f64()) > (lap, offset + 1e-4);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.cmd = None; // disconnects: the thread exits
        // Not joined here: closing a GPU decoder takes up to 100 ms, and this
        // runs on the UI thread at every clip change.
        if let Some(t) = self.thread.take() {
            let mut closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
            closing.retain(|t| !t.is_finished());
            closing.push(t);
        }
    }
}

/// Decode threads of dropped players, still closing their files.
static CLOSING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Wait up to `timeout` until the files of all dropped players are closed.
/// The app calls this before it exits, so no decoder is inside a GPU driver
/// while the process goes away. True: all closed.
pub fn wait_closed(timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    loop {
        {
            let mut closing = CLOSING.lock().unwrap_or_else(|e| e.into_inner());
            closing.retain(|t| !t.is_finished());
            if closing.is_empty() {
                return true;
            }
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn decode_loop(mut dec: Box<dyn VideoDecoder>, cmds: Receiver<Cmd>, frames: SyncSender<Tagged>) {
    let dur = dec.info().duration.as_secs_f64();
    let still = dec.info().is_still;
    let (mut generation, mut lap) = (0u64, 0i64);
    let mut pending: Option<Tagged> = None;
    let mut empty_laps = 0;
    // Scrubbing: stop after one frame; it has been decoded.
    let (mut one, mut parked) = (false, false);

    loop {
        // Commands: drain everything, keep the newest seek. Wait briefly only
        // when the queue is full (pending frame waiting for room).
        let mut seek = None;
        let mut wait = pending.is_some() || empty_laps >= 2 || parked;
        loop {
            let r = if wait {
                wait = false;
                cmds.recv_timeout(Duration::from_millis(2)).map_err(|e| match e {
                    RecvTimeoutError::Timeout => TryRecvError::Empty,
                    RecvTimeoutError::Disconnected => TryRecvError::Disconnected,
                })
            } else {
                cmds.try_recv()
            };
            match r {
                Ok(Cmd::Seek {
                    generation,
                    pos,
                    one: o,
                }) => {
                    seek = Some((generation, pos));
                    (one, parked) = (o, false);
                }
                Ok(Cmd::ReadOn) => (one, parked) = (false, false),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if let Some((g, pos)) = seek {
            generation = g;
            let (l, offset) = split(pos, dur);
            lap = l;
            pending = None;
            empty_laps = 0;
            if let Err(e) = dec.seek(Duration::from_secs_f64(offset)) {
                log::warn!("seek: {e}");
            }
        }

        if pending.is_none() && empty_laps < 2 && !parked {
            match dec.next_frame() {
                Ok(Some(frame)) => {
                    empty_laps = 0;
                    parked = one;
                    pending = Some(Tagged { generation, lap, frame });
                }
                Ok(None) if still => {
                    // A still image: its frame was sent; nothing more to decode.
                    empty_laps = 2;
                }
                Ok(None) => {
                    // End of file: loop.
                    empty_laps += 1;
                    lap += 1;
                    if let Err(e) = dec.seek(Duration::ZERO) {
                        log::warn!("loop seek: {e}");
                        empty_laps = 2;
                    }
                }
                Err(e) => {
                    log::warn!("decode: {e}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }

        if let Some(t) = pending.take() {
            match frames.try_send(t) {
                Ok(()) => {}
                Err(TrySendError::Full(t)) => pending = Some(t),
                Err(TrySendError::Disconnected(_)) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorInfo, FrameFormat, Plane};

    /// 10 fps, 1 s synthetic decoder.
    struct Fake {
        info: MediaInfo,
        i: u32,
    }

    impl VideoDecoder for Fake {
        fn info(&self) -> &MediaInfo {
            &self.info
        }
        fn seek(&mut self, t: Duration) -> Result<()> {
            self.i = (t.as_secs_f64() * 10.0).floor() as u32;
            Ok(())
        }
        fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
            if self.i >= 10 {
                return Ok(None);
            }
            let f = VideoFrame {
                pts: Duration::from_millis(self.i as u64 * 100),
                width: 1,
                height: 1,
                format: FrameFormat::Rgba8,
                color: ColorInfo::default(),
                planes: vec![Plane {
                    data: vec![self.i as u8; 4],
                    stride: 4,
                }],
            };
            self.i += 1;
            Ok(Some(f))
        }
    }

    fn fake() -> Player {
        Player::new(Box::new(fake_decoder()))
    }

    fn fake_decoder() -> Fake {
        Fake {
            info: MediaInfo {
                path: "fake".into(),
                width: 1,
                height: 1,
                frame_rate: (10, 1),
                duration: Duration::from_secs(1),
                codec: "fake".into(),
                has_audio: false,
                decode_path: "test".into(),
                is_still: false,
            },
            i: 0,
        }
    }

    /// Poll until frames stop arriving (the decode thread is asynchronous
    /// and only QUEUE frames ahead), return the last one.
    fn frame_at(p: &mut Player, pos: f64) -> u8 {
        let mut last = None;
        let mut idle = 0;
        for _ in 0..1000 {
            match p.update(pos) {
                Some(f) => {
                    last = Some(f.planes[0].data[0]);
                    idle = 0;
                }
                None if last.is_some() => {
                    idle += 1;
                    if idle > 20 {
                        break;
                    }
                }
                None => {}
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        last.unwrap_or_else(|| panic!("no frame at {pos}"))
    }

    #[test]
    fn plays_loops_and_scrubs() {
        let mut p = fake();
        assert_eq!(frame_at(&mut p, 0.0), 0);
        assert_eq!(frame_at(&mut p, 0.35), 3);
        assert_eq!(frame_at(&mut p, 0.99), 9);
        assert_eq!(frame_at(&mut p, 1.25), 2); // second lap
        p.seek(0.71);
        assert_eq!(frame_at(&mut p, 0.71), 7);
        p.seek(3.5); // scrub into lap 3
        assert_eq!(frame_at(&mut p, 3.5), 5);
        assert_eq!(frame_at(&mut p, 4.05), 0);
    }

    /// 10 fps and 100 s long, 4 ms to decode a frame: at most 25× speed.
    struct Slow(Fake);

    impl VideoDecoder for Slow {
        fn info(&self) -> &MediaInfo {
            &self.0.info
        }
        fn seek(&mut self, t: Duration) -> Result<()> {
            self.0.i = (t.as_secs_f64() * 10.0).floor() as u32;
            Ok(())
        }
        fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
            std::thread::sleep(Duration::from_millis(4));
            let i = self.0.i;
            self.0.i = i % 10;
            let f = self.0.next_frame()?.map(|f| VideoFrame {
                pts: Duration::from_millis(u64::from(i) * 100),
                ..f
            });
            self.0.i = i + 1;
            Ok(f)
        }
    }

    /// A clip played far faster than it decodes, then at normal speed: the
    /// picture is where the playhead is, instead of racing after it.
    #[test]
    fn a_clip_that_was_too_fast_is_back_in_time_at_once() {
        let mut info = fake_decoder().info;
        info.duration = Duration::from_secs(100);
        let mut p = Player::new(Box::new(Slow(Fake { info, i: 0 })));
        let (mut pos, mut shown) = (0.0, 0.0);
        let mut run = |speed: f64, ticks: u32| {
            for _ in 0..ticks {
                pos += 0.005 * speed;
                if let Some(f) = p.update(pos) {
                    shown = f.pts.as_secs_f64();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (pos, shown)
        };
        let (pos, _) = run(200.0, 80);
        assert!(pos > 79.0);
        let (pos, shown) = run(1.0, 60);
        assert!(
            (pos - shown).abs() <= MAX_BEHIND + 0.2,
            "playhead {pos}, picture {shown}"
        );
    }

    /// Stepping frame by frame and waiting for `caught_up` gives every frame
    /// exactly once, across the loop.
    #[test]
    fn caught_up_gives_exact_frames() {
        let mut p = fake();
        let mut shown = None;
        for i in 0..25u32 {
            let pos = f64::from(i) * 0.1;
            let mut waited = 0;
            loop {
                if let Some(f) = p.update(pos) {
                    shown = Some(f.planes[0].data[0]);
                }
                if p.caught_up(pos) {
                    break;
                }
                waited += 1;
                assert!(waited < 2000, "never caught up at {pos}");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(shown, Some((i % 10) as u8), "frame at {pos}");
        }
    }

    /// One-frame decoder that counts how often it decodes.
    struct Still {
        info: MediaInfo,
        sent: bool,
        decodes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl VideoDecoder for Still {
        fn info(&self) -> &MediaInfo {
            &self.info
        }
        fn seek(&mut self, _t: Duration) -> Result<()> {
            self.sent = false;
            Ok(())
        }
        fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
            if std::mem::replace(&mut self.sent, true) {
                return Ok(None);
            }
            self.decodes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(Some(VideoFrame {
                pts: Duration::ZERO,
                width: 1,
                height: 1,
                format: FrameFormat::Rgba8,
                color: ColorInfo::default(),
                planes: vec![Plane {
                    data: vec![42; 4],
                    stride: 4,
                }],
            }))
        }
    }

    /// A still image is decoded once and shown once, however long it plays
    /// and wherever the playhead jumps (it used to loop its 0.04 s frame,
    /// decoding the image again 25 times a second).
    #[test]
    fn still_decodes_once() {
        let decodes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut p = Player::new(Box::new(Still {
            info: MediaInfo {
                path: "still.png".into(),
                width: 1,
                height: 1,
                frame_rate: (25, 1),
                duration: Duration::from_millis(40),
                codec: "png".into(),
                has_audio: false,
                decode_path: "test".into(),
                is_still: true,
            },
            sent: false,
            decodes: decodes.clone(),
        }));
        assert_eq!(frame_at(&mut p, 0.0), 42);
        let mut shown = 0;
        for i in 0..200 {
            if i % 50 == 0 {
                p.seek(i as f64 * 0.013);
            }
            shown += usize::from(p.update(i as f64 * 0.013).is_some());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(shown, 0, "no new frames after the first");
        assert!(!p.seek_pending());
        assert_eq!(decodes.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    /// 10 fps and 100 s long; every seek takes 40 ms.
    struct SlowSeek(Slow);

    impl VideoDecoder for SlowSeek {
        fn info(&self) -> &MediaInfo {
            self.0.info()
        }
        fn seek(&mut self, t: Duration) -> Result<()> {
            std::thread::sleep(Duration::from_millis(40));
            self.0.seek(t)
        }
        fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
            self.0.next_frame()
        }
    }

    /// Dragging the playhead over a file that seeks slower than the interface
    /// draws: pictures keep coming, the last one is where the drag ended, and
    /// then the clip plays on from there.
    #[test]
    fn a_drag_shows_pictures_all_the_way() {
        let mut info = fake_decoder().info;
        info.duration = Duration::from_secs(100);
        let mut p = Player::new(Box::new(SlowSeek(Slow(Fake { info, i: 0 }))));
        let (mut pictures, mut shown) = (0, 0.0);
        let mut tick = |p: &mut Player, pos: f64| {
            if let Some(f) = p.update(pos) {
                shown = f.pts.as_secs_f64();
                pictures += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
            (pictures, shown)
        };
        // 0.6 s of dragging, 5 ms apart: at most 13 seeks fit.
        let mut moving = 0;
        for i in 0..120 {
            let pos = 50.0 - f64::from(i) * 0.3;
            p.scrub(pos);
            moving = tick(&mut p, pos).0;
        }
        assert!(moving >= 4, "{moving} pictures while dragging");
        // Held still: the picture there, and no more seeks.
        let end = 50.0 - 119.0 * 0.3;
        let sent = p.generation;
        for _ in 0..60 {
            p.scrub(end);
            tick(&mut p, end);
        }
        assert_eq!(p.generation, sent);
        assert!((shown - end).abs() <= 0.1 + 1e-6, "{shown} for {end}");
        // Let go: it plays on without another seek.
        p.scrub_end();
        let mut pos = end;
        let mut last = 0.0;
        for _ in 0..100 {
            pos += 0.01;
            if let Some(f) = p.update(pos) {
                last = f.pts.as_secs_f64();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(p.generation, sent);
        assert!((last - pos).abs() <= 0.2, "{last} for {pos}");
    }

    #[test]
    fn split_wraps() {
        assert_eq!(split(2.5, 1.0), (2, 0.5));
        assert_eq!(split(0.2, 0.0), (0, 0.2));
    }

    /// Closes its file slowly, like a GPU decoder.
    struct SlowClose(Fake);

    impl VideoDecoder for SlowClose {
        fn info(&self) -> &MediaInfo {
            self.0.info()
        }
        fn seek(&mut self, t: Duration) -> Result<()> {
            self.0.seek(t)
        }
        fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
            self.0.next_frame()
        }
    }

    impl Drop for SlowClose {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(400));
        }
    }

    #[test]
    fn dropping_a_player_does_not_wait_for_its_file() {
        let p = Player::new(Box::new(SlowClose(fake_decoder())));
        let t = Instant::now();
        drop(p);
        assert!(t.elapsed() < Duration::from_millis(300), "{:?}", t.elapsed());
        assert!(wait_closed(Duration::from_secs(10)));
        assert!(t.elapsed() >= Duration::from_millis(390), "{:?}", t.elapsed());
    }
}
