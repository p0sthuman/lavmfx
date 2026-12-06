//! Helios laser DAC over USB (the DAC's host protocol is open, MIT).
//!
//! The DAC takes whole frames: 12-bit x / y and 8-bit r, g, b, intensity
//! per point, then point rate, point count and flags, as one bulk transfer.
//! Small control messages (status, shutter, stop, name) go over the
//! interrupt endpoints. [`LaserOut`] runs a thread that keeps each DAC fed
//! with its latest frame; nothing touches USB until a job is set.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lavmfx_core::ilda;

pub const VID: u16 = 0x1209;
pub const PID: u16 = 0xE500;
const EP_BULK_OUT: u8 = 0x02;
const EP_INT_OUT: u8 = 0x06;
const EP_INT_IN: u8 = 0x83;

/// Most points in one frame.
pub const MAX_POINTS: usize = 0xFFF;
pub const MAX_PPS: u32 = 0xFFFF;
pub const MIN_PPS: u32 = 7;
/// Protocol version this host speaks (sent to the DAC when opening it).
const SDK_VERSION: u8 = 12;

/// Frame flags: play the frame once, then stop (otherwise it repeats until
/// the next frame arrives).
pub const FLAG_SINGLE: u8 = 1 << 1;

/// One point as the DAC takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DacPoint {
    /// 0..0xFFF.
    pub x: u16,
    /// 0..0xFFF, up.
    pub y: u16,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub i: u8,
}

impl From<ilda::Point> for DacPoint {
    fn from(p: ilda::Point) -> Self {
        let c = |v: i16| ((v as i32 + 32768) >> 4) as u16;
        let [r, g, b] = p.rgb;
        Self {
            x: c(p.x),
            y: c(p.y),
            r,
            g,
            b,
            i: if p.blank { 0 } else { 255 },
        }
    }
}

/// The bulk transfer for one frame. Too many points or too high a rate
/// keep every n-th point at 1/n the rate (same frame duration); the rate is
/// clamped to what the DAC plays.
pub fn encode_frame(points: &[DacPoint], pps: u32, flags: u8) -> Vec<u8> {
    let mut pps = pps.clamp(MIN_PPS, u32::MAX);
    let mut step = 1;
    if pps > MAX_PPS || points.len() > MAX_POINTS {
        step = ((pps / MAX_PPS + 1) as usize).max(points.len() / MAX_POINTS + 1);
        pps = (pps / step as u32).max(MIN_PPS);
    }
    let mut n = points.len().div_ceil(step).min(MAX_POINTS);
    // The DAC drops transfers of these lengths: send one point less and keep
    // the frame's duration.
    if n > 45 && (n - 45).is_multiple_of(64) {
        pps = ((pps as f64 * (n - 1) as f64 / n as f64) + 0.5) as u32;
        n -= 1;
    }
    let pps = pps.min(MAX_PPS);
    let mut out = Vec::with_capacity(n * 7 + 5);
    for p in points.iter().step_by(step).take(n) {
        let (x, y) = (p.x.min(0xFFF), p.y.min(0xFFF));
        out.extend_from_slice(&[(x >> 4) as u8, (((x & 0x0F) << 4) | (y >> 8)) as u8, (y & 0xFF) as u8]);
        out.extend_from_slice(&[p.r, p.g, p.b, p.i]);
    }
    out.extend_from_slice(&(pps as u16).to_le_bytes());
    out.extend_from_slice(&(n as u16).to_le_bytes());
    out.push(flags);
    out
}

/// Control messages (interrupt out).
pub mod ctrl {
    pub const STOP: [u8; 2] = [0x01, 0];
    pub fn shutter(open: bool) -> [u8; 2] {
        [0x02, open as u8]
    }
    pub const STATUS: [u8; 2] = [0x03, 0];
    pub const NAME: [u8; 2] = [0x05, 0];
    pub const SDK_VERSION: [u8; 2] = [0x07, super::SDK_VERSION];
}

/// Reply to [`ctrl::STATUS`]: Some(true) when the DAC takes a new frame.
pub fn parse_status(r: &[u8]) -> Option<bool> {
    (r.len() >= 2 && r[0] == 0x83).then(|| r[1] != 0)
}

/// Reply to [`ctrl::NAME`]: the DAC's name.
pub fn parse_name(r: &[u8]) -> Option<String> {
    if r.len() < 2 || r[0] != 0x85 {
        return None;
    }
    let s = &r[1..r.len().min(32)];
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    Some(String::from_utf8_lossy(&s[..end]).trim().to_string())
}

/// An open Helios DAC.
pub struct Dac {
    handle: rusb::DeviceHandle<rusb::Context>,
    pub name: String,
    /// USB bus and address.
    at: (u8, u8),
    shutter: bool,
}

const TIMEOUT: Duration = Duration::from_millis(32);

impl Dac {
    fn control(&self, msg: &[u8]) -> rusb::Result<()> {
        self.handle.write_interrupt(EP_INT_OUT, msg, TIMEOUT).map(|_| ())
    }

    fn ask(&self, msg: &[u8]) -> Option<[u8; 32]> {
        self.control(msg).ok()?;
        let mut r = [0u8; 32];
        self.handle.read_interrupt(EP_INT_IN, &mut r, TIMEOUT).ok()?;
        Some(r)
    }

    fn open(dev: &rusb::Device<rusb::Context>) -> rusb::Result<Self> {
        let handle = dev.open()?;
        handle.claim_interface(0)?;
        handle.set_alternate_setting(0, 1)?;
        let mut d = Self {
            handle,
            name: String::new(),
            at: (dev.bus_number(), dev.address()),
            shutter: false,
        };
        // Drop replies left over from an earlier program.
        let mut r = [0u8; 32];
        while d
            .handle
            .read_interrupt(EP_INT_IN, &mut r, Duration::from_millis(5))
            .is_ok()
        {}
        let _ = d.control(&ctrl::SDK_VERSION);
        d.name = (0..2)
            .find_map(|_| d.ask(&ctrl::NAME).and_then(|r| parse_name(&r)))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Helios {}-{}", dev.bus_number(), dev.address()));
        Ok(d)
    }

    /// True when the DAC takes the next frame.
    pub fn ready(&self) -> bool {
        self.ask(&ctrl::STATUS).and_then(|r| parse_status(&r)).unwrap_or(false)
    }

    /// Send one frame (repeats until the next one); opens the shutter.
    pub fn send(&mut self, frame: &[u8]) -> rusb::Result<()> {
        if !self.shutter {
            self.control(&ctrl::shutter(true))?;
            self.shutter = true;
        }
        let t = Duration::from_millis(8 + (frame.len() as u64 >> 5));
        self.handle.write_bulk(EP_BULK_OUT, frame, t).map(|_| ())
    }

    /// Stop output and close the shutter.
    pub fn stop(&mut self) {
        let _ = self.control(&ctrl::STOP);
        let _ = self.control(&ctrl::shutter(false));
        self.shutter = false;
    }
}

impl Drop for Dac {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Every Helios DAC on USB (none when USB can't be opened).
pub fn scan() -> Vec<Dac> {
    scan_except(&[])
}

/// Helios DACs on USB except those at the given (bus, address).
fn scan_except(skip: &[(u8, u8)]) -> Vec<Dac> {
    use rusb::UsbContext;
    let Ok(ctx) = rusb::Context::new() else {
        return Vec::new();
    };
    let Ok(list) = ctx.devices() else {
        return Vec::new();
    };
    list.iter()
        .filter(|d| {
            d.device_descriptor()
                .is_ok_and(|x| x.vendor_id() == VID && x.product_id() == PID)
        })
        .filter(|d| !skip.contains(&(d.bus_number(), d.address())))
        .filter_map(|d| match Dac::open(&d) {
            Ok(dac) => Some(dac),
            Err(e) => {
                log::warn!("Helios DAC at {}-{}: {e}", d.bus_number(), d.address());
                None
            }
        })
        .collect()
}

/// What one DAC should play.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// DAC name; empty = the first DAC not named by another job.
    pub dac: String,
    pub pps: u32,
    pub points: Vec<DacPoint>,
}

#[derive(Default)]
struct Shared {
    jobs: Vec<Job>,
    /// Names of the DACs found at the last scan.
    found: Vec<String>,
    rescan: bool,
}

/// The laser output thread: give it [`Job`]s, it keeps the DACs playing them.
pub struct LaserOut {
    shared: Arc<Mutex<Shared>>,
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Default for LaserOut {
    fn default() -> Self {
        Self::new()
    }
}

impl LaserOut {
    pub fn new() -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            rescan: true,
            ..Default::default()
        }));
        let quit = Arc::new(AtomicBool::new(false));
        let (s, q) = (shared.clone(), quit.clone());
        let thread = std::thread::Builder::new()
            .name("laser-out".into())
            .spawn(move || run(s, q))
            .ok();
        Self { shared, quit, thread }
    }

    /// Replace what the DACs play; DACs left without a job stop.
    pub fn set(&self, jobs: Vec<Job>) {
        if let Ok(mut s) = self.shared.lock() {
            s.jobs = jobs;
        }
    }

    /// DACs found at the last scan.
    pub fn found(&self) -> Vec<String> {
        self.shared.lock().map(|s| s.found.clone()).unwrap_or_default()
    }

    /// Look for DACs again (plugged in after the start).
    pub fn rescan(&self) {
        if let Ok(mut s) = self.shared.lock() {
            s.rescan = true;
        }
    }
}

impl Drop for LaserOut {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Which open DAC plays each job: named ones first, then the unnamed jobs
/// take the DACs left, in order.
pub fn assign(jobs: &[Job], dacs: &[String]) -> Vec<Option<usize>> {
    let mut used = vec![false; dacs.len()];
    let mut out: Vec<Option<usize>> = jobs
        .iter()
        .map(|j| {
            if j.dac.is_empty() {
                return None;
            }
            let i = dacs.iter().position(|d| *d == j.dac).filter(|&i| !used[i])?;
            used[i] = true;
            Some(i)
        })
        .collect();
    for (j, o) in jobs.iter().zip(out.iter_mut()) {
        if j.dac.is_empty()
            && let Some(i) = used.iter().position(|u| !u)
        {
            used[i] = true;
            *o = Some(i);
        }
    }
    out
}

fn run(shared: Arc<Mutex<Shared>>, quit: Arc<AtomicBool>) {
    let mut dacs: Vec<Dac> = Vec::new();
    let mut sent: Vec<Option<Job>> = Vec::new();
    let mut last_scan: Option<Instant> = None;
    while !quit.load(Ordering::Relaxed) {
        let (jobs, rescan) = match shared.lock() {
            Ok(mut s) => (s.jobs.clone(), std::mem::take(&mut s.rescan)),
            Err(_) => return,
        };
        let names: Vec<String> = dacs.iter().map(|d| d.name.clone()).collect();
        let map = assign(&jobs, &names);
        // Scan when asked, or every 2 s while a job has no DAC.
        let missing = map.iter().any(Option::is_none);
        if rescan || (missing && last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(2))) {
            // Open the DACs plugged in since; the open ones keep playing.
            let open: Vec<(u8, u8)> = dacs.iter().map(|d| d.at).collect();
            for d in scan_except(&open) {
                dacs.push(d);
                sent.push(None);
            }
            last_scan = Some(Instant::now());
            if let Ok(mut s) = shared.lock() {
                s.found = dacs.iter().map(|d| d.name.clone()).collect();
            }
            continue;
        }
        let mut busy = false;
        let mut lost = None;
        for (di, dac) in dacs.iter_mut().enumerate() {
            let job = map.iter().position(|m| *m == Some(di)).map(|j| &jobs[j]);
            match job {
                None => {
                    if sent[di].take().is_some() {
                        dac.stop();
                    }
                }
                Some(job) => {
                    if !dac.ready() {
                        continue;
                    }
                    busy = true;
                    let frame = encode_frame(&job.points, job.pps, 0);
                    if let Err(e) = dac.send(&frame) {
                        log::warn!("Helios DAC {}: {e}", dac.name);
                        if e == rusb::Error::NoDevice {
                            lost = Some(di);
                        }
                    }
                    sent[di] = Some(job.clone());
                }
            }
        }
        if let Some(di) = lost {
            // Unplugged: forget it (a later scan opens it again).
            dacs.remove(di);
            sent.remove(di);
            if let Ok(mut s) = shared.lock() {
                s.found = dacs.iter().map(|d| d.name.clone()).collect();
            }
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(if jobs.is_empty() { 50 } else { 1 }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: u16, y: u16) -> DacPoint {
        DacPoint {
            x,
            y,
            r: 1,
            g: 2,
            b: 3,
            i: 4,
        }
    }

    #[test]
    fn frame_bytes() {
        let f = encode_frame(&[pt(0xABC, 0x123), pt(0xFFF, 0)], 30_000, FLAG_SINGLE);
        assert_eq!(f.len(), 2 * 7 + 5);
        assert_eq!(&f[0..7], &[0xAB, 0xC1, 0x23, 1, 2, 3, 4]);
        assert_eq!(&f[7..10], &[0xFF, 0xF0, 0x00]);
        assert_eq!(&f[14..16], &30_000u16.to_le_bytes());
        assert_eq!(&f[16..18], &[2, 0]);
        assert_eq!(f[18], FLAG_SINGLE);
    }

    #[test]
    fn ilda_points_map_to_12_bit() {
        let p = |x, y, blank| {
            DacPoint::from(ilda::Point {
                x,
                y,
                blank,
                rgb: [9, 8, 7],
            })
        };
        assert_eq!((p(-32768, 32767, false).x, p(-32768, 32767, false).y), (0, 0xFFF));
        assert_eq!(p(0, 0, false).x, 0x800);
        assert_eq!(p(0, 0, false).i, 255);
        assert_eq!(p(0, 0, true).i, 0);
    }

    #[test]
    fn too_many_points_or_too_fast_are_thinned() {
        let pts: Vec<_> = (0..10_000).map(|i| pt((i % 4096) as u16, 0)).collect();
        let f = encode_frame(&pts, 30_000, 0);
        let n = u16::from_le_bytes([f[f.len() - 3], f[f.len() - 2]]) as usize;
        let pps = u16::from_le_bytes([f[f.len() - 5], f[f.len() - 4]]) as u32;
        assert!((3000..=MAX_POINTS).contains(&n), "{n}");
        assert_eq!(f.len(), n * 7 + 5);
        assert_eq!(pps, 10_000, "a third of the points at a third of the rate");
        let f = encode_frame(&pts[..100], 100_000, 0);
        let pps = u16::from_le_bytes([f[f.len() - 5], f[f.len() - 4]]) as u32;
        assert_eq!(pps, 50_000);
        assert_eq!(f[f.len() - 3], 50);
        // Too slow is raised to the lowest rate.
        let f = encode_frame(&pts[..10], 1, 0);
        assert_eq!(u16::from_le_bytes([f[f.len() - 5], f[f.len() - 4]]) as u32, MIN_PPS);
    }

    #[test]
    fn lengths_the_dac_drops_lose_one_point() {
        for n in [45 + 64, 45 + 128] {
            let pts = vec![pt(1, 1); n];
            let f = encode_frame(&pts, 20_000, 0);
            let sent = u16::from_le_bytes([f[f.len() - 3], f[f.len() - 2]]) as usize;
            assert_eq!(sent, n - 1);
            let pps = u16::from_le_bytes([f[f.len() - 5], f[f.len() - 4]]) as f64;
            assert!((pps - 20_000.0 * (n - 1) as f64 / n as f64).abs() < 1.0);
        }
        let f = encode_frame(&vec![pt(1, 1); 100], 20_000, 0);
        assert_eq!(f[f.len() - 3], 100);
    }

    #[test]
    fn replies() {
        assert_eq!(parse_status(&[0x83, 1]), Some(true));
        assert_eq!(parse_status(&[0x83, 0]), Some(false));
        assert_eq!(parse_status(&[0x84, 1]), None);
        let mut r = [0u8; 32];
        r[0] = 0x85;
        r[1..9].copy_from_slice(b"Helios 1");
        assert_eq!(parse_name(&r).as_deref(), Some("Helios 1"));
        assert_eq!(parse_name(&[0x83, 0]), None);
        assert_eq!(ctrl::shutter(true), [2, 1]);
    }

    #[test]
    fn jobs_get_named_dacs_then_free_ones() {
        let j = |d: &str| Job {
            dac: d.into(),
            pps: 1,
            points: vec![],
        };
        let dacs = vec!["A".to_string(), "B".to_string()];
        assert_eq!(assign(&[j(""), j("B")], &dacs), vec![Some(0), Some(1)]);
        assert_eq!(assign(&[j("B"), j("")], &dacs), vec![Some(1), Some(0)]);
        assert_eq!(assign(&[j("C"), j(""), j("")], &dacs), vec![None, Some(0), Some(1)]);
        assert_eq!(assign(&[j("A"), j("A")], &dacs), vec![Some(0), None]);
        assert_eq!(assign(&[j("")], &[]), vec![None]);
    }
}
