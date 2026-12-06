//! Where the pointer is right now, in window pixels, asked from the window
//! system directly.
//!
//! File drops carry no position in winit 0.30, and while a file manager
//! drags, the window gets no pointer motion; so after a drop the app asks
//! the system where the pointer is to find the clip slot under it.

use eframe::egui;

/// Pointer position in egui points inside the frame's window, if the
/// system tells us.
pub fn pointer(frame: &eframe::Frame, pixels_per_point: f32) -> Option<egui::Pos2> {
    let [x, y] = platform::pointer_px(frame)?;
    let k = pixels_per_point.max(0.1);
    Some(egui::pos2(x / k, y / k))
}

#[cfg(target_os = "linux")]
mod platform {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use std::sync::OnceLock;
    use x11_dl::xlib::Xlib;

    fn xlib() -> Option<&'static Xlib> {
        static X: OnceLock<Option<Xlib>> = OnceLock::new();
        X.get_or_init(|| Xlib::open().ok()).as_ref()
    }

    /// X11 (also XWayland): XQueryPointer on the app's window. Native
    /// Wayland has no such query (and winit 0.30 has no drops there).
    pub fn pointer_px(frame: &eframe::Frame) -> Option<[f32; 2]> {
        let w = frame.window_handle().ok()?.as_raw();
        let d = frame.display_handle().ok()?.as_raw();
        let (RawWindowHandle::Xlib(w), RawDisplayHandle::Xlib(d)) = (w, d) else {
            return None;
        };
        let display = d.display?.as_ptr() as *mut x11_dl::xlib::Display;
        let x = xlib()?;
        let (mut root, mut child) = (0, 0);
        let (mut rx, mut ry, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0);
        // SAFETY: the display and window come from winit, alive for this
        // frame; called on the UI (event loop) thread that owns the display.
        let same_screen = unsafe {
            (x.XQueryPointer)(
                display, w.window, &mut root, &mut child, &mut rx, &mut ry, &mut wx, &mut wy, &mut mask,
            )
        };
        (same_screen != 0).then_some([wx as f32, wy as f32])
    }
}

#[cfg(windows)]
mod platform {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    pub fn pointer_px(frame: &eframe::Frame) -> Option<[f32; 2]> {
        let RawWindowHandle::Win32(w) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: plain Win32 calls on the app's own window handle.
        let ok = unsafe { GetCursorPos(&mut p) != 0 && ScreenToClient(w.hwnd.get() as _, &mut p) != 0 };
        ok.then_some([p.x as f32, p.y as f32])
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    pub fn pointer_px(_frame: &eframe::Frame) -> Option<[f32; 2]> {
        None
    }
}
