//! Only the local confirmation page can initiate a desktop replacement.
//! Never execute a command line supplied by an uninstall registry value.
use std::path::{Component, PathBuf, Prefix};
use std::time::{Duration, Instant};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use winreg::RegKey;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const NAME: &str = "Agent Plugins";

#[derive(Debug, PartialEq)]
pub(super) enum Desktop {
    User { app: PathBuf, uninstaller: PathBuf },
    Msi(uuid::Uuid),
    Manual,
}

fn user_install(key: &RegKey) -> Option<Desktop> {
    let read = |field: &str| {
        key.get_value::<String, _>(field)
            .ok()
            .map(|s| s.trim_matches('"').to_owned())
    };
    let dir = PathBuf::from(read("InstallLocation")?);
    let app = PathBuf::from(read("DisplayIcon")?);
    let uninstaller = dir.join("uninstall.exe");
    if !dir.is_absolute()
        || !matches!(dir.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        || app.parent() != Some(&dir)
        || !matches!(
            app.file_name()?.to_str()?,
            "agent-plugins-app.exe" | "agent-plugins.exe"
        )
        || std::path::Path::new(&read("UninstallString")?) != uninstaller
        || !app.is_file()
        || !uninstaller.is_file()
    {
        return None;
    }
    Some(Desktop::User { app, uninstaller })
}

pub(super) fn find() -> Option<Desktop> {
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Ok(root) = RegKey::predef(hive).open_subkey(UNINSTALL) else {
            continue;
        };
        if let Ok(key) = root.open_subkey(NAME) {
            if key.get_value::<String, _>("DisplayName").as_deref().ok() == Some(NAME) {
                if hive == HKEY_CURRENT_USER {
                    return Some(user_install(&key).unwrap_or(Desktop::Manual));
                }
                return Some(Desktop::Manual);
            }
        }
        for name in root.enum_keys().flatten() {
            let Ok(product) = uuid::Uuid::parse_str(&name) else {
                continue;
            };
            let Ok(key) = root.open_subkey(&name) else {
                continue;
            };
            if key.get_value::<String, _>("DisplayName").as_deref().ok() == Some(NAME)
                && key.get_value::<u32, _>("WindowsInstaller").ok() == Some(1)
            {
                return Some(Desktop::Msi(product));
            }
        }
    }
    None
}

const RETRY: &str = "Quit Agent Plugins from its tray icon, then try again. If it’s still installed, remove Agent Plugins in Windows Settings under Installed apps, keeping your data, and retry.";

impl Desktop {
    pub(super) fn ready(&self) -> Result<(), String> {
        match self {
            Self::User { app, .. } => {
                // Windows denies write access while the old image is running.
                // Check before reading its library or launching a silent uninstall.
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(app)
                    .map_err(|_| "Choose Quit Agent Plugins from its tray icon, then try again.")?;
            }
            Self::Manual => return Err(RETRY.into()),
            Self::Msi(_) => (),
        }
        Ok(())
    }

    pub(super) fn uninstall(&self) -> Result<(), String> {
        use agent_plugins_core::process::command;
        if find().as_ref() != Some(self) {
            return Err("The desktop installation changed. Reopen setup to check it again.".into());
        }
        let result = match self {
            Self::User { uninstaller, .. } => command(uninstaller).arg("/S").status(),
            Self::Msi(product) => {
                let system = std::env::var_os("SystemRoot").ok_or(RETRY)?;
                command(&PathBuf::from(system).join(r"System32\msiexec.exe"))
                    .arg("/x")
                    .arg(product.braced().to_string())
                    .arg("/norestart")
                    .status()
            }
            Self::Manual => return Err(RETRY.into()),
        };
        if !result.is_ok_and(|status| status.success()) {
            return Err(RETRY.into());
        }
        // NSIS hands off to a temporary copy, so the first process exiting
        // doesn't mean Windows has finished removing the desktop app.
        let deadline = Instant::now() + Duration::from_secs(30);
        while matches!(self, Self::User{app,..} if app.exists()) || find().is_some() {
            if Instant::now() >= deadline {
                return Err(RETRY.into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(())
    }
}
