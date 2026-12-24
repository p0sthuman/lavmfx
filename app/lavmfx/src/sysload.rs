//! System load for the status bar: CPU, RAM and the usage of the GPU the app
//! renders with. A background thread samples once a second, so the UI
//! thread only copies the latest values.
//!
//! GPU usage comes from the vendor's own interface: NVML (shipped with the
//! NVIDIA driver, loaded at run time) or amdgpu's sysfs files on Linux.
//! Other GPUs (Intel, AMD on Windows) have no simple usage counter, so the
//! GPU meter is left out for them.

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The latest sample; `None` = not available on this system.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// All cores, whole system, 0..100.
    pub cpu: Option<f32>,
    /// Physical memory in use and total, bytes.
    pub ram: Option<(u64, u64)>,
    /// Render GPU busy, 0..100.
    pub gpu: Option<f32>,
    /// Render GPU memory in use and total, bytes.
    pub vram: Option<(u64, u64)>,
}

pub struct SysLoad {
    cur: Arc<Mutex<Load>>,
}

impl SysLoad {
    /// Starts sampling. `vendor` / `name`: the render adapter's PCI vendor id
    /// and name (from wgpu), to read the right GPU.
    pub fn start(vendor: u32, name: String) -> Self {
        let cur = Arc::new(Mutex::new(Load::default()));
        let out = cur.clone();
        let _ = std::thread::Builder::new().name("sysload".into()).spawn(move || {
            let gpu = GpuSource::open(vendor, &name);
            let mut prev = os::cpu_times();
            for second in 1..=u64::MAX {
                std::thread::sleep(Duration::from_secs(1));
                // After a minute, then every 10: enough to see growth over a show.
                if second % 600 == 60 {
                    crate::memory::log_use();
                }
                let now = os::cpu_times();
                let (gpu, vram) = gpu.read();
                let load = Load {
                    cpu: prev.zip(now).and_then(|(a, b)| cpu_percent(a, b)),
                    ram: os::memory(),
                    gpu,
                    vram,
                };
                prev = now;
                if let Ok(mut c) = out.lock() {
                    *c = load;
                }
            }
        });
        Self { cur }
    }

    pub fn get(&self) -> Load {
        self.cur.lock().map(|c| *c).unwrap_or_default()
    }
}

/// CPU busy share between two (idle, total) time samples, 0..100.
fn cpu_percent(a: (u64, u64), b: (u64, u64)) -> Option<f32> {
    let total = b.1.checked_sub(a.1)?;
    let idle = b.0.checked_sub(a.0)?;
    (total > 0).then(|| (100.0 * (1.0 - idle as f64 / total as f64)).clamp(0.0, 100.0) as f32)
}

/// (idle, total) jiffies from the first line of `/proc/stat`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_stat(s: &str) -> Option<(u64, u64)> {
    let line = s.lines().next()?;
    let mut f = line.split_whitespace();
    if f.next()? != "cpu" {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is inside user).
    let v: Vec<u64> = f.take(8).map(|x| x.parse().ok()).collect::<Option<_>>()?;
    if v.len() < 5 {
        return None;
    }
    Some((v[3] + v[4], v.iter().sum()))
}

/// (used, total) bytes from `/proc/meminfo` (used = total − available).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_meminfo(s: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| -> Option<u64> {
        let l = s.lines().find(|l| l.starts_with(key))?;
        l[key.len()..].trim().trim_end_matches("kB").trim().parse().ok()
    };
    let total = kb("MemTotal:")?;
    let avail = kb("MemAvailable:")?;
    Some((total.saturating_sub(avail) * 1024, total * 1024))
}

enum GpuSource {
    Nvml(Nvml),
    /// amdgpu device folder in sysfs.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Sysfs(std::path::PathBuf),
    None,
}

impl GpuSource {
    fn open(vendor: u32, name: &str) -> Self {
        match vendor {
            0x10de => Nvml::open(name).map_or(Self::None, Self::Nvml),
            #[cfg(target_os = "linux")]
            0x1002 => amdgpu_dir().map_or(Self::None, Self::Sysfs),
            _ => Self::None,
        }
    }

    fn read(&self) -> (Option<f32>, Option<(u64, u64)>) {
        match self {
            Self::Nvml(n) => n.read(),
            Self::Sysfs(dir) => {
                let num = |f: &str| -> Option<u64> { std::fs::read_to_string(dir.join(f)).ok()?.trim().parse().ok() };
                let busy = num("gpu_busy_percent").map(|v| v as f32);
                let vram = num("mem_info_vram_used").zip(num("mem_info_vram_total"));
                (busy, vram)
            }
            Self::None => (None, None),
        }
    }
}

/// The first AMD GPU that reports its busy share.
#[cfg(target_os = "linux")]
fn amdgpu_dir() -> Option<std::path::PathBuf> {
    std::fs::read_dir("/sys/class/drm").ok()?.flatten().find_map(|e| {
        let dev = e.path().join("device");
        let amd = std::fs::read_to_string(dev.join("vendor")).is_ok_and(|v| v.trim() == "0x1002");
        (amd && dev.join("gpu_busy_percent").exists()).then_some(dev)
    })
}

/// NVIDIA Management Library, loaded from the driver at run time. Lives on
/// the sampler thread only (its device handle is a raw pointer).
struct Nvml {
    _lib: libloading::Library,
    dev: *mut c_void,
    util: unsafe extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32,
    mem: Option<unsafe extern "C" fn(*mut c_void, *mut [u64; 3]) -> i32>,
}

impl Nvml {
    #[cfg(windows)]
    const LIB: &'static str = "nvml.dll";
    #[cfg(not(windows))]
    const LIB: &'static str = "libnvidia-ml.so.1";

    fn open(adapter: &str) -> Option<Self> {
        // SAFETY: NVML's documented C entry points, with their C signatures;
        // the library stays loaded as long as the function pointers (in `_lib`).
        unsafe {
            let lib = libloading::Library::new(Self::LIB).ok()?;
            let init: libloading::Symbol<unsafe extern "C" fn() -> i32> = lib.get(b"nvmlInit_v2").ok()?;
            if init() != 0 {
                return None;
            }
            let count: libloading::Symbol<unsafe extern "C" fn(*mut u32) -> i32> =
                lib.get(b"nvmlDeviceGetCount_v2").ok()?;
            let handle: libloading::Symbol<unsafe extern "C" fn(u32, *mut *mut c_void) -> i32> =
                lib.get(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let dev_name: libloading::Symbol<unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32> =
                lib.get(b"nvmlDeviceGetName").ok()?;
            let mut n = 0u32;
            if count(&mut n) != 0 || n == 0 {
                return None;
            }
            // The device wgpu renders with, by name; else the first.
            let mut first = None;
            let mut matched = None;
            for i in 0..n {
                let mut d = std::ptr::null_mut();
                if handle(i, &mut d) != 0 {
                    continue;
                }
                first.get_or_insert(d);
                let mut buf = [0 as c_char; 96];
                if dev_name(d, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                    let s = CStr::from_ptr(buf.as_ptr()).to_string_lossy();
                    if !s.is_empty() && (adapter.contains(s.as_ref()) || s.contains(adapter)) {
                        matched = Some(d);
                        break;
                    }
                }
            }
            let dev = matched.or(first)?;
            let util = *lib.get(b"nvmlDeviceGetUtilizationRates").ok()?;
            let mem = lib.get(b"nvmlDeviceGetMemoryInfo").ok().map(|s| *s);
            Some(Self {
                _lib: lib,
                dev,
                util,
                mem,
            })
        }
    }

    fn read(&self) -> (Option<f32>, Option<(u64, u64)>) {
        // SAFETY: `dev` came from this library, which is still loaded.
        unsafe {
            let mut u = [0u32; 2]; // gpu, memory-controller %
            let busy = ((self.util)(self.dev, &mut u) == 0).then_some(u[0] as f32);
            let mut m = [0u64; 3]; // total, free, used
            let vram = self
                .mem
                .and_then(|f| (f(self.dev, &mut m) == 0 && m[0] > 0).then_some((m[2], m[0])));
            (busy, vram)
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    pub fn cpu_times() -> Option<(u64, u64)> {
        super::parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?)
    }

    pub fn memory() -> Option<(u64, u64)> {
        super::parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
    }
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    fn ticks(f: FILETIME) -> u64 {
        (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
    }

    pub fn cpu_times() -> Option<(u64, u64)> {
        let z = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut idle, mut kernel, mut user) = (z, z, z);
        // SAFETY: three valid out-pointers.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // Kernel time includes idle time.
        Some((ticks(idle), ticks(kernel) + ticks(user)))
    }

    pub fn memory() -> Option<(u64, u64)> {
        // SAFETY: plain C struct; dwLength set as the API requires.
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
            return None;
        }
        Some((m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    // Not read yet on this system: the CPU and RAM meters are left out.
    pub fn cpu_times() -> Option<(u64, u64)> {
        None
    }

    pub fn memory() -> Option<(u64, u64)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_counts_iowait_as_idle() {
        let s = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4 5 6 7 8\n";
        assert_eq!(parse_proc_stat(s), Some((850, 1000)));
        assert_eq!(parse_proc_stat("intr 1 2 3"), None);
    }

    #[test]
    fn meminfo_used_is_total_minus_available() {
        let s = "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:   12000000 kB\n";
        assert_eq!(parse_meminfo(s), Some((4_000_000 * 1024, 16_000_000 * 1024)));
        assert_eq!(parse_meminfo("MemTotal: 5 kB\n"), None);
    }

    #[test]
    fn cpu_percent_from_two_samples() {
        assert_eq!(cpu_percent((800, 1000), (850, 1100)), Some(50.0));
        assert_eq!(cpu_percent((800, 1000), (800, 1000)), None); // no time passed
        assert_eq!(cpu_percent((800, 1000), (700, 900)), None); // counter reset
    }
}
