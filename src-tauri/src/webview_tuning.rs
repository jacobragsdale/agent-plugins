//! WebView2 tuning for Windows: lean browser arguments that also suit a
//! software (WARP) GPU, a lower memory target while the window hides in the
//! tray, and suspending the hidden page. Everything fails soft: an older
//! WebView2 runtime keeps working, just untuned.
//!
//! Environment overrides, for A/B measurements:
//! - `AGENT_PLUGINS_WEBVIEW_ARGS`: extra arguments appended to the tuned set,
//!   or `none` for no custom arguments at all (WebView2's defaults).
//! - `AGENT_PLUGINS_WEBVIEW_SW`: `1` forces the software-GPU arguments, `0`
//!   never adds them; unset detects a software adapter.
//! - `AGENT_PLUGINS_WEBVIEW_LOW_MEM`: `1` keeps the low memory target while
//!   the window is visible too.

/// Arguments for every window. Replacing wry's defaults, they repeat its
/// `msWebOOUI,msPdfOOUI,msSmartScreenProtection`.
const TUNED_ARGS: &str = "--renderer-process-limit=1 --disable-extensions --disable-background-networking --disable-component-update --disable-sync --disable-default-apps --disable-domain-reliability --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter";
/// GPU compositing on WARP costs CPU and memory for nothing.
const SOFTWARE_GPU_ARGS: &str = "--disable-gpu-compositing";

/// `DXGI_ADAPTER_FLAG_SOFTWARE`.
const SOFTWARE_ADAPTER_FLAG: u32 = 2;
/// The Microsoft Basic Render Driver (WARP).
const WARP_VENDOR_ID: u32 = 0x1414;
const WARP_DEVICE_ID: u32 = 0x008C;

#[cfg(windows)]
const _: () = assert!(
    windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == SOFTWARE_ADAPTER_FLAG
);

/// The browser arguments for `extra` (`AGENT_PLUGINS_WEBVIEW_ARGS`) and
/// `software` (`AGENT_PLUGINS_WEBVIEW_SW`). `None` means pass none, keeping
/// WebView2's defaults. `is_software_gpu` runs only when its answer matters.
fn browser_args_for(
    extra: Option<&str>,
    software: Option<&str>,
    is_software_gpu: impl FnOnce() -> bool,
) -> Option<String> {
    let extra = extra.map(str::trim).filter(|extra| !extra.is_empty());
    if extra.is_some_and(|extra| extra.eq_ignore_ascii_case("none")) {
        return None;
    }
    let software = match software.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => is_software_gpu(),
    };
    let mut args = TUNED_ARGS.to_string();
    if software {
        args.push(' ');
        args.push_str(SOFTWARE_GPU_ARGS);
    }
    if let Some(extra) = extra {
        args.push(' ');
        args.push_str(extra);
    }
    Some(args)
}

fn is_software_adapter(flags: u32, vendor_id: u32, device_id: u32) -> bool {
    flags & SOFTWARE_ADAPTER_FLAG != 0
        || (vendor_id == WARP_VENDOR_ID && device_id == WARP_DEVICE_ID)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemoryLevel {
    Normal,
    Low,
}

/// Low while hidden; while visible, low only when `low_memory`
/// (`AGENT_PLUGINS_WEBVIEW_LOW_MEM`) is `1`.
fn memory_level(hidden: bool, low_memory: Option<&str>) -> MemoryLevel {
    if hidden || low_memory.map(str::trim) == Some("1") {
        MemoryLevel::Low
    } else {
        MemoryLevel::Normal
    }
}

#[cfg(windows)]
pub(crate) use windows_impl::{after_build, browser_args, resume, suspend};

#[cfg(windows)]
mod windows_impl {
    use super::{browser_args_for, is_software_adapter, memory_level, MemoryLevel};
    use std::sync::OnceLock;
    use tauri::{Runtime, WebviewWindow};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2Controller, ICoreWebView2_19, ICoreWebView2_3,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

    const ARGS_ENV: &str = "AGENT_PLUGINS_WEBVIEW_ARGS";
    const SOFTWARE_ENV: &str = "AGENT_PLUGINS_WEBVIEW_SW";
    const LOW_MEMORY_ENV: &str = "AGENT_PLUGINS_WEBVIEW_LOW_MEM";

    /// The `additional_browser_args` for the main window, or `None` to keep
    /// WebView2's defaults.
    pub(crate) fn browser_args() -> Option<String> {
        browser_args_for(
            std::env::var(ARGS_ENV).ok().as_deref(),
            std::env::var(SOFTWARE_ENV).ok().as_deref(),
            is_software_gpu,
        )
    }

    /// Whether the primary adapter is software (WARP), as on a VDI without a
    /// GPU. Looked up once.
    fn is_software_gpu() -> bool {
        static SOFTWARE: OnceLock<bool> = OnceLock::new();
        *SOFTWARE.get_or_init(|| {
            // SAFETY: DXGI factory and adapter calls with no raw pointers;
            // the interfaces release themselves on drop.
            let description = unsafe {
                CreateDXGIFactory1::<IDXGIFactory1>()
                    .and_then(|factory| factory.EnumAdapters1(0))
                    .and_then(|adapter| adapter.GetDesc1())
            };
            match description {
                Ok(description) => is_software_adapter(
                    description.Flags,
                    description.VendorId,
                    description.DeviceId,
                ),
                Err(error) => {
                    eprintln!("Could not look up the graphics adapter for WebView2: {error}");
                    false
                }
            }
        })
    }

    fn low_memory_setting() -> Option<String> {
        std::env::var(LOW_MEMORY_ENV).ok()
    }

    /// Applies the visible memory target once the window exists; only
    /// `AGENT_PLUGINS_WEBVIEW_LOW_MEM=1` changes it from WebView2's default.
    pub(crate) fn after_build<R: Runtime>(window: &WebviewWindow<R>) {
        let level = memory_level(false, low_memory_setting().as_deref());
        if level == MemoryLevel::Normal {
            return;
        }
        on_webview(window, move |_, webview| set_memory_level(webview, level));
    }

    /// After the window hides: marks the WebView2 controller invisible (which
    /// `TrySuspend` requires), lowers its memory target, and suspends it.
    pub(crate) fn suspend<R: Runtime>(window: &WebviewWindow<R>) {
        on_webview(window, |controller, webview| {
            // SAFETY: COM calls on the UI thread, where `with_webview` runs.
            if let Err(error) = unsafe { controller.SetIsVisible(false) } {
                eprintln!("Could not mark the hidden WebView2 invisible: {error}");
            }
            set_memory_level(webview, MemoryLevel::Low);
            let webview = match webview.cast::<ICoreWebView2_3>() {
                Ok(webview) => webview,
                Err(error) => {
                    eprintln!("This WebView2 runtime cannot suspend a hidden window: {error}");
                    return;
                }
            };
            let handler = TrySuspendCompletedHandler::create(Box::new(|result, suspended| {
                match result {
                    Ok(()) if !suspended => {
                        eprintln!("WebView2 declined to suspend the hidden window.");
                    }
                    Ok(()) => {}
                    Err(error) => eprintln!("Could not suspend the hidden WebView2: {error}"),
                }
                Ok(())
            }));
            // SAFETY: as above; the handler is a COM object WebView2 holds
            // until it calls it.
            if let Err(error) = unsafe { webview.TrySuspend(&handler) } {
                eprintln!("Could not suspend the hidden WebView2: {error}");
            }
        });
    }

    /// Before the window shows again: resumes the page, marks the controller
    /// visible, and restores the visible memory target.
    pub(crate) fn resume<R: Runtime>(window: &WebviewWindow<R>) {
        let level = memory_level(false, low_memory_setting().as_deref());
        on_webview(window, move |controller, webview| {
            // A runtime without the API suspended nothing, so has nothing to
            // resume.
            if let Ok(suspendable) = webview.cast::<ICoreWebView2_3>() {
                // SAFETY: COM call on the UI thread.
                if let Err(error) = unsafe { suspendable.Resume() } {
                    eprintln!("Could not resume WebView2: {error}");
                }
            }
            // SAFETY: COM call on the UI thread.
            if let Err(error) = unsafe { controller.SetIsVisible(true) } {
                eprintln!("Could not mark WebView2 visible: {error}");
            }
            set_memory_level(webview, level);
        });
    }

    fn set_memory_level(webview: &ICoreWebView2, level: MemoryLevel) {
        let Ok(webview) = webview.cast::<ICoreWebView2_19>() else {
            // Runtimes before 114 have no memory target; nothing to do.
            return;
        };
        let value = match level {
            MemoryLevel::Normal => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            MemoryLevel::Low => COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        };
        // SAFETY: COM call on the UI thread.
        if let Err(error) = unsafe { webview.SetMemoryUsageTargetLevel(value) } {
            eprintln!("Could not set the WebView2 memory target: {error}");
        }
    }

    /// Runs `action` on the UI thread with the window's WebView2 controller
    /// and core webview, logging instead of failing.
    fn on_webview<R, F>(window: &WebviewWindow<R>, action: F)
    where
        R: Runtime,
        F: FnOnce(&ICoreWebView2Controller, &ICoreWebView2) + Send + 'static,
    {
        let queued = window.with_webview(move |platform| {
            let controller = platform.controller();
            // SAFETY: COM call on the UI thread, where `with_webview` runs.
            match unsafe { controller.CoreWebView2() } {
                Ok(webview) => action(&controller, &webview),
                Err(error) => eprintln!("Could not reach WebView2: {error}"),
            }
        });
        if let Err(error) = queued {
            eprintln!("Could not reach WebView2: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detects(answer: bool) -> impl FnOnce() -> bool {
        move || answer
    }

    #[test]
    fn hardware_gpu_gets_the_tuned_arguments() {
        assert_eq!(
            browser_args_for(None, None, detects(false)).as_deref(),
            Some(TUNED_ARGS)
        );
    }

    #[test]
    fn detected_software_gpu_disables_gpu_compositing() {
        let args = browser_args_for(None, None, detects(true)).expect("tuned arguments");
        assert_eq!(args, format!("{TUNED_ARGS} --disable-gpu-compositing"));
    }

    #[test]
    fn software_override_beats_detection() {
        let forced = browser_args_for(None, Some("1"), || panic!("not asked")).expect("tuned");
        assert!(forced.ends_with(" --disable-gpu-compositing"));
        let off = browser_args_for(None, Some("0"), || panic!("not asked")).expect("tuned");
        assert!(!off.contains("--disable-gpu-compositing"));
    }

    #[test]
    fn none_keeps_webview2_defaults() {
        assert_eq!(
            browser_args_for(Some("none"), Some("1"), || panic!("not asked")),
            None
        );
        assert_eq!(browser_args_for(Some(" NONE "), None, detects(true)), None);
    }

    #[test]
    fn extra_arguments_are_appended_last() {
        let args =
            browser_args_for(Some(" --enable-logging "), None, detects(true)).expect("tuned");
        assert_eq!(
            args,
            format!("{TUNED_ARGS} --disable-gpu-compositing --enable-logging")
        );
        assert_eq!(
            browser_args_for(Some("  "), None, detects(false)).as_deref(),
            Some(TUNED_ARGS)
        );
    }

    #[test]
    fn tuned_arguments_keep_wry_defaults() {
        assert!(TUNED_ARGS.contains("msWebOOUI,msPdfOOUI,msSmartScreenProtection"));
        assert_eq!(TUNED_ARGS.matches("--disable-features=").count(), 1);
    }

    #[test]
    fn recognizes_software_adapters() {
        assert!(is_software_adapter(SOFTWARE_ADAPTER_FLAG, 0x10DE, 0x2204));
        assert!(is_software_adapter(0, WARP_VENDOR_ID, WARP_DEVICE_ID));
        assert!(!is_software_adapter(0, 0x10DE, 0x2204));
        assert!(!is_software_adapter(1, WARP_VENDOR_ID, 0x0001));
    }

    #[test]
    fn memory_target_is_low_while_hidden() {
        assert_eq!(memory_level(true, None), MemoryLevel::Low);
        assert_eq!(memory_level(false, None), MemoryLevel::Normal);
        assert_eq!(memory_level(false, Some("1")), MemoryLevel::Low);
        assert_eq!(memory_level(false, Some("0")), MemoryLevel::Normal);
    }
}
