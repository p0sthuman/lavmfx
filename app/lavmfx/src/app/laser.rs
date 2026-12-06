//! Laser outputs: each enabled laser's frame (its screen's outlines) goes to
//! the Helios output thread. The thread, and with it USB, starts only when a
//! laser is enabled or the editor looks for DACs.

use std::time::{Duration, Instant};

use lavmfx_core::output::AdvancedOutput;
use lavmfx_io::helios::{DacPoint, Job, LaserOut};

#[derive(Default)]
pub struct Lasers {
    out: Option<LaserOut>,
    last: Vec<Job>,
    at: Option<Instant>,
}

/// What the DACs should play for this setup (enabled lasers whose screen exists).
pub fn jobs(setup: &AdvancedOutput) -> Vec<Job> {
    setup
        .lasers
        .iter()
        .filter(|l| l.enabled)
        .filter_map(|l| {
            let pts = l.frame(&setup.screens)?;
            Some(Job {
                dac: l.dac.clone(),
                pps: l.pps,
                points: pts.into_iter().map(DacPoint::from).collect(),
            })
        })
        .collect()
}

impl Lasers {
    /// Hand changed frames to the thread (at most 20 times a second).
    /// `blackout` (composition bypassed) stops every laser.
    pub fn tick(&mut self, setup: &AdvancedOutput, blackout: bool) {
        if self.at.is_some_and(|t| t.elapsed() < Duration::from_millis(50)) {
            return;
        }
        self.at = Some(Instant::now());
        let jobs = if blackout { Vec::new() } else { jobs(setup) };
        if jobs.is_empty() && self.out.is_none() {
            return;
        }
        if jobs != self.last {
            self.out.get_or_insert_with(LaserOut::new).set(jobs.clone());
            self.last = jobs;
        }
    }

    /// DACs found so far; starts looking the first time it's asked.
    pub fn found(&mut self) -> Vec<String> {
        self.out.get_or_insert_with(LaserOut::new).found()
    }

    pub fn rescan(&mut self) {
        self.out.get_or_insert_with(LaserOut::new).rescan();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lavmfx_core::ilda::Laser;

    #[test]
    fn only_enabled_lasers_with_a_screen_play() {
        let mut a = AdvancedOutput::with_default_screen((1920, 1080));
        let screen = a.screens[0].id;
        a.lasers.push(Laser {
            screen,
            ..Default::default()
        });
        assert!(jobs(&a).is_empty(), "off by default");
        a.lasers[0].enabled = true;
        let j = jobs(&a);
        assert_eq!(j.len(), 1);
        assert!(j[0].points.iter().any(|p| p.i == 255), "lit outline");
        a.lasers[0].screen = screen + 100;
        assert!(jobs(&a).is_empty(), "screen gone");
    }
}
