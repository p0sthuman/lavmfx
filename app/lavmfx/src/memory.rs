//! The C allocator's memory, for shows that run for many hours.
//!
//! glibc keeps freed memory for reuse, separately for each of up to 8 pools
//! per CPU core, and raises how much each may keep (to 64 MB) when a big
//! buffer is freed, e.g. a clip's decoded sound. [`setup`] fixes the limits,
//! and [`log_use`] writes what is in use and what is only kept, so a log
//! tells a leak from kept memory. Other systems: nothing to do.

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod os {
    /// Bigger buffers are given back as soon as they are freed (glibc's own
    /// upper limit). Video frames up to 2560×1440 stay below it: getting
    /// fresh memory for every frame costs several ms of CPU time per frame.
    const DIRECT: libc::c_int = 32 << 20;
    /// Freed memory a pool may keep at its end.
    const KEEP: libc::c_int = 16 << 20;

    pub fn setup() {
        // SAFETY: only sets two numbers; called before other threads start.
        let ok = unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, DIRECT) == 1 && libc::mallopt(libc::M_TRIM_THRESHOLD, KEEP) == 1
        };
        if !ok {
            log::warn!("memory: the allocator's limits couldn't be set");
        }
    }

    /// (in use, freed but kept) bytes.
    pub fn usage() -> Option<(u64, u64)> {
        // SAFETY: reads the allocator's own counters, under its locks.
        let m = unsafe { libc::mallinfo2() };
        Some((m.uordblks as u64 + m.hblkhd as u64, m.fordblks as u64))
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod os {
    pub fn setup() {}

    pub fn usage() -> Option<(u64, u64)> {
        None
    }
}

/// Call first in `main`, before any thread starts.
pub fn setup() {
    os::setup();
}

/// One log line: memory in use, and freed memory the allocator still keeps.
pub fn log_use() {
    if let Some((used, kept)) = os::usage() {
        log::info!("memory: {} MB in use, {} MB freed but kept", used >> 20, kept >> 20);
    }
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
    #[test]
    fn usage_follows_a_buffer() {
        let before = super::os::usage().unwrap().0;
        let v = std::hint::black_box(vec![1u8; 256 << 20]);
        let with = super::os::usage().unwrap().0;
        assert!(with > before + (200 << 20), "{before} -> {with}");
        drop(v);
    }
}
