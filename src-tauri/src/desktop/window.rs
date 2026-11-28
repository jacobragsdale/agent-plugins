//! Hiding the window to the tray and bringing it back. gpui ends the app
//! when its last window closes on Windows and Linux, so the window is never
//! closed: it is hidden, and keeps its place in the list when it returns.

use gpui::{App, Window};

/// Takes the window off the screen and the taskbar; the tray icon remains.
pub(crate) fn hide(window: &mut Window, cx: &mut App) {
    #[cfg(windows)]
    {
        let _ = cx;
        show_command(window, windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        cx.hide();
    }
    // Neither X11 nor Wayland lets gpui unmap a window it keeps, and not
    // every Linux desktop has a tray to bring it back from: it minimizes.
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = cx;
        window.minimize_window();
    }
}

/// Puts the window in front of everything, restored if it was minimized.
pub(crate) fn show(window: &mut Window, cx: &mut App) {
    #[cfg(windows)]
    show_command(window, windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW);
    cx.activate(true);
    window.activate_window();
}

#[cfg(windows)]
fn show_command(window: &Window, command: i32) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow;
    // gpui's own `window_handle` names the window; this is the system's handle.
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        // SAFETY: the handle is this process's own live window.
        unsafe { ShowWindow(handle.hwnd.get() as _, command) };
    }
}
