//! Warns when the app renders on an integrated GPU while the machine has a
//! faster one. That happens silently: a driver update without a restart, a
//! missing driver package, or a laptop's GPU switch can leave only the
//! integrated GPU visible, and a show then runs at a few frames per second.

use eframe::wgpu;

/// What the warning is built from (kept apart from wgpu so it can be tested).
pub struct GpuFacts<'a> {
    /// The adapter the app renders with: (name, type).
    pub chosen: (&'a str, wgpu::DeviceType),
    /// Every adapter wgpu offered: (name, type).
    pub offered: Vec<(&'a str, wgpu::DeviceType)>,
    /// Display controllers the operating system lists (0 = unknown).
    pub os_gpus: usize,
    /// The user asked for the low-power GPU (`WGPU_POWER_PREF=low`).
    pub low_power: bool,
}

/// The warning to show, if any: (short text for the status bar, details).
pub fn warning(f: &GpuFacts) -> Option<(String, String)> {
    if f.chosen.1 != wgpu::DeviceType::IntegratedGpu || f.low_power {
        return None;
    }
    let short = "Integrated GPU".to_string();
    if let Some((name, _)) = f.offered.iter().find(|(_, t)| *t == wgpu::DeviceType::DiscreteGpu) {
        return Some((
            short,
            format!(
                "LAVMFX is rendering on the integrated GPU ({}), but {name} is available. \
                 Effects and playback will be much slower. Check your system's GPU setting \
                 for LAVMFX, or unset WGPU_ADAPTER_NAME if you set it.",
                f.chosen.0
            ),
        ));
    }
    // A machine has at most one integrated GPU (the graphics API may list it
    // twice, under Vulkan and GL), so a second display controller is a card
    // the graphics API can't see.
    if f.os_gpus > 1 {
        return Some((
            short,
            format!(
                "LAVMFX is rendering on the integrated GPU ({}). The system has another graphics card, \
                 but its driver isn't answering. Effects and playback will be much slower. \
                 After a driver update, restart the computer; otherwise check that the driver is installed.",
                f.chosen.0
            ),
        ));
    }
    None
}

/// The warning for this machine, from the adapters egui-wgpu found.
pub fn check(state: &eframe::egui_wgpu::RenderState) -> Option<(String, String)> {
    let chosen = state.adapter.get_info();
    let offered: Vec<wgpu::AdapterInfo> = state.available_adapters.iter().map(|a| a.get_info()).collect();
    let low_power = std::env::var("WGPU_POWER_PREF").is_ok_and(|v| v.eq_ignore_ascii_case("low"));
    warning(&GpuFacts {
        chosen: (&chosen.name, chosen.device_type),
        offered: offered.iter().map(|i| (i.name.as_str(), i.device_type)).collect(),
        os_gpus: os::display_controllers(),
        low_power,
    })
}

#[cfg(target_os = "linux")]
mod os {
    /// PCI display controllers (class 0x03xxxx), whether or not a driver works.
    pub fn display_controllers() -> usize {
        let Ok(dir) = std::fs::read_dir("/sys/bus/pci/devices") else {
            return 0;
        };
        dir.flatten()
            .filter(|d| std::fs::read_to_string(d.path().join("class")).is_ok_and(|c| c.trim().starts_with("0x03")))
            .count()
    }
}

#[cfg(not(target_os = "linux"))]
mod os {
    /// Not looked up here: on Windows and macOS the graphics API lists every
    /// GPU with a working driver, which covers the usual case.
    pub fn display_controllers() -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu};

    fn facts<'a>(
        chosen: (&'a str, wgpu::DeviceType),
        offered: Vec<(&'a str, wgpu::DeviceType)>,
        os_gpus: usize,
    ) -> GpuFacts<'a> {
        GpuFacts {
            chosen,
            offered,
            os_gpus,
            low_power: false,
        }
    }

    #[test]
    fn discrete_chosen_is_fine() {
        let f = facts(
            ("RTX", DiscreteGpu),
            vec![("Intel", IntegratedGpu), ("RTX", DiscreteGpu)],
            2,
        );
        assert!(warning(&f).is_none());
    }

    #[test]
    fn integrated_only_machine_is_fine() {
        let f = facts(
            ("Intel", IntegratedGpu),
            vec![("Intel", IntegratedGpu), ("llvmpipe", Cpu)],
            1,
        );
        assert!(warning(&f).is_none());
    }

    #[test]
    fn integrated_while_discrete_offered_warns_with_its_name() {
        let f = facts(
            ("Intel", IntegratedGpu),
            vec![("Intel", IntegratedGpu), ("RTX", DiscreteGpu)],
            2,
        );
        let (short, long) = warning(&f).unwrap();
        assert_eq!(short, "Integrated GPU");
        assert!(long.contains("RTX"));
    }

    #[test]
    fn hidden_card_with_broken_driver_warns() {
        // Driver/library mismatch: the OS lists two GPUs, the graphics API one.
        let f = facts(
            ("Intel", IntegratedGpu),
            vec![("Intel", IntegratedGpu), ("llvmpipe", Cpu)],
            2,
        );
        let (_, long) = warning(&f).unwrap();
        assert!(long.contains("restart"));
    }

    #[test]
    fn same_gpu_on_two_backends_counts_once() {
        // Vulkan and GL both list the integrated GPU; the OS lists one card.
        let f = facts(
            ("Intel", IntegratedGpu),
            vec![("Intel", IntegratedGpu), ("Intel GL", IntegratedGpu)],
            1,
        );
        assert!(warning(&f).is_none());
    }

    #[test]
    fn low_power_choice_is_respected() {
        let mut f = facts(
            ("Intel", IntegratedGpu),
            vec![("Intel", IntegratedGpu), ("RTX", DiscreteGpu)],
            2,
        );
        f.low_power = true;
        assert!(warning(&f).is_none());
    }
}
