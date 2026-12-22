//! Lets the window system tell the app when displays come and go.
//!
//! winit 0.30 on X11 (also XWayland) asks for RandR "screen changed" events
//! and drops its cached display list when one arrives, but it reads events
//! through Xlib and never registers RandR's event decoder there. Xlib then
//! discards those events as unknown, so a display plugged in while the app
//! runs never shows up. Asking libXrandr about its extension on winit's own
//! connection registers the decoder; from then on the events reach winit.

/// Call with the root window's frame; does the work once per run.
pub fn listen(frame: &eframe::Frame) {
    platform::listen(frame);
}

#[cfg(target_os = "linux")]
mod platform {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use std::sync::atomic::{AtomicBool, Ordering};
    use x11_dl::xrandr::Xrandr;

    static DONE: AtomicBool = AtomicBool::new(false);

    pub fn listen(frame: &eframe::Frame) {
        if DONE.load(Ordering::Relaxed) {
            return;
        }
        let Ok(d) = frame.display_handle().map(|d| d.as_raw()) else {
            return;
        };
        DONE.store(true, Ordering::Relaxed);
        // Native Wayland: winit hears output changes itself.
        let RawDisplayHandle::Xlib(d) = d else { return };
        let Some(display) = d.display else { return };
        let Ok(xrandr) = Xrandr::open() else {
            log::warn!("libXrandr not found: displays plugged in later need a restart");
            return;
        };
        let (mut event_base, mut error_base) = (0, 0);
        // SAFETY: the display comes from winit and lives as long as the app;
        // called on the UI (event loop) thread that owns it. x11-dl never
        // unloads the library, so the decoder it registers stays valid.
        let ok =
            unsafe { (xrandr.XRRQueryExtension)(display.as_ptr() as *mut _, &mut event_base, &mut error_base) != 0 };
        if ok {
            log::info!("listening for display changes (RandR events from {event_base})");
        } else {
            log::warn!("no RandR on this X server: displays plugged in later need a restart");
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    pub fn listen(_frame: &eframe::Frame) {}
}
