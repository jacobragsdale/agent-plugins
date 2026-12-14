//! The Windows registry helpers for the user environment.

use std::io;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ};
use winreg::{RegKey, RegValue};

pub(crate) fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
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
