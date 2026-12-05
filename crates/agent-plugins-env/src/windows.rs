//! The Windows registry: the user environment, the system proxy, and policy.

use std::io;

use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ,
};
use winreg::{RegKey, RegValue};

use crate::proxy::{parse_windows_override, parse_windows_server, SystemProxy};

const POLICY_KEY: &str = r"Software\Policies\AgentPlugins";

pub(crate) fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

/// A machine policy value, when an administrator set one.
pub(crate) fn policy_value(name: &str) -> Option<String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(POLICY_KEY)
        .and_then(|key| key.get_value::<String, _>(name))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `HKCU\Environment\name`: `Ok(None)` when absent, `Err` when unreadable.
pub(crate) fn user_env(name: &str) -> Result<Option<String>, String> {
    let key = match hkcu().open_subkey("Environment") {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not open the user environment: {error}")),
    };
    match key.get_value::<String, _>(name) {
        Ok(value) => Ok(Some(value).filter(|value| !value.trim().is_empty())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Could not read user environment {name}: {error}")),
    }
}

/// Writes `HKCU\Environment\name`; `Path` stays `REG_EXPAND_SZ` so its
/// `%VARS%` keep expanding. Running programs are told separately.
pub(crate) fn set_user_env(name: &str, value: &str) -> Result<(), String> {
    let root = hkcu();
    let key = root
        .open_subkey_with_flags("Environment", KEY_READ | KEY_SET_VALUE)
        .or_else(|_| root.create_subkey("Environment").map(|(key, _)| key))
        .map_err(|error| format!("Could not open the user environment: {error}"))?;
    let written = if name.eq_ignore_ascii_case("PATH") {
        let bytes = value
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        key.set_raw_value(
            "Path",
            &RegValue {
                bytes,
                vtype: REG_EXPAND_SZ,
            },
        )
    } else {
        key.set_value(name, &value)
    };
    written.map_err(|error| format!("Could not write user environment {name}: {error}"))
}

/// Tells Explorer and other running programs that the user environment
/// changed, so programs they start see it. A hung window is skipped after 2 s.
pub(crate) fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let name: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
    let mut result = 0usize;
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call,
    // which returns within the timeout.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            name.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            2_000,
            &mut result,
        );
    }
}

/// The proxy in the Internet settings, when one is enabled or a PAC script is set.
pub(crate) fn system_proxy() -> Option<SystemProxy> {
    let settings = hkcu()
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    let text = |name: &str| {
        settings
            .get_value::<String, _>(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    };
    let mut proxy = SystemProxy {
        pac_url: text("AutoConfigURL"),
        no_proxy: text("ProxyOverride").and_then(|list| parse_windows_override(&list)),
        ..SystemProxy::default()
    };
    if settings.get_value::<u32, _>("ProxyEnable").unwrap_or(0) == 1 {
        (proxy.http, proxy.https) = parse_windows_server(&text("ProxyServer").unwrap_or_default());
    }
    (proxy.http.is_some() || proxy.https.is_some() || proxy.pac_url.is_some()).then_some(proxy)
}
