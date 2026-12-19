//! What kind of machine this is, for telemetry and support.

/// What [`classify`] looks at, read from the machine by [`Inputs::live`].
#[derive(Default)]
pub(crate) struct Inputs {
    pub(crate) windows: bool,
    /// `SESSIONNAME`: `Console` locally, `RDP-Tcp#…` or `ICA-…` remotely.
    pub(crate) session_name: Option<String>,
    /// Windows says this is a remote session, or a Horizon client is attached.
    pub(crate) remote_session: bool,
    pub(crate) wsl_distro: bool,
    pub(crate) proc_version: Option<String>,
    /// `/.dockerenv`, `/run/.containerenv`, `KUBERNETES_SERVICE_HOST`, or `container=`.
    pub(crate) container_marker: bool,
}

impl Inputs {
    fn live() -> Self {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        let windows = cfg!(windows);
        if windows {
            return Self {
                windows,
                session_name: std::env::var("SESSIONNAME").ok(),
                remote_session: remote_session()
                    || set("ViewClient_Machine_Name")
                    || set("ViewClient_Broker_URL"),
                ..Self::default()
            };
        }
        Self {
            windows,
            wsl_distro: set("WSL_DISTRO_NAME") || set("WSL_INTEROP"),
            proc_version: std::fs::read_to_string("/proc/version").ok(),
            container_marker: std::path::Path::new("/.dockerenv").exists()
                || std::path::Path::new("/run/.containerenv").exists()
                || set("KUBERNETES_SERVICE_HOST")
                || set("container"),
            ..Self::default()
        }
    }
}

#[cfg(windows)]
fn remote_session() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    // SAFETY: GetSystemMetrics takes an index and reads no memory of ours.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

#[cfg(not(windows))]
fn remote_session() -> bool {
    false
}

pub(crate) fn classify(inputs: &Inputs) -> &'static str {
    if inputs.windows {
        let session = inputs
            .session_name
            .as_deref()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let remote = session.starts_with("RDP-") || session.starts_with("ICA");
        return if remote || inputs.remote_session {
            "windows-vdi"
        } else {
            "windows"
        };
    }
    // A container on WSL 2 shares its kernel, and so its /proc/version, so
    // the container markers are checked before the kernel string.
    if inputs.wsl_distro {
        "wsl"
    } else if inputs.container_marker {
        "linux-container"
    } else if inputs
        .proc_version
        .as_deref()
        .is_some_and(|version| version.to_ascii_lowercase().contains("microsoft"))
    {
        "wsl"
    } else {
        "linux"
    }
}

/// `windows-vdi`, `windows`, `wsl`, `linux-container`, or `linux`.
pub fn environment_kind() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else {
        classify(&Inputs::live())
    }
}
