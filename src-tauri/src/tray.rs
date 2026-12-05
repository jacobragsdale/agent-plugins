use std::error::Error;
use std::ffi::OsStr;

#[cfg(windows)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    App, AppHandle, Manager, Runtime,
};

pub(crate) const BACKGROUND_ARG: &str = "--background";

const TRAY_ID: &str = "agent-plugins";
const OPEN_MENU_ID: &str = "open";
const CHECK_NOW_MENU_ID: &str = "check-now";
const LAUNCH_AT_LOGIN_MENU_ID: &str = "launch-at-login";
const QUIT_MENU_ID: &str = "quit";

fn has_background_arg<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter()
        .any(|argument| argument.as_ref() == OsStr::new(BACKGROUND_ARG))
}

pub(crate) fn is_background_launch() -> bool {
    has_background_arg(std::env::args_os())
}

fn show_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<bool> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(false);
    };

    window.show()?;
    window.unminimize()?;
    window.set_focus()?;
    Ok(true)
}

/// Shows the main window and logs, instead of failing, when it cannot.
pub(crate) fn open_main_window<R: Runtime>(app: &AppHandle<R>) {
    match show_main_window(app) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("Could not open Agent Plugins because its main window is unavailable.");
        }
        Err(error) => eprintln!("Could not open Agent Plugins: {error}"),
    }
}

/// The first time the window closes, says the app keeps running, since
/// updates and removals reach this PC only while it does.
pub(crate) fn explain_first_close<R: Runtime>(app: &AppHandle<R>) {
    let Ok(paths) = agent_plugins_core::paths::SystemPaths::from_system() else {
        return;
    };
    let marker = paths.app_data().join("explained-tray");
    if marker.exists() {
        return;
    }
    crate::notify::show(
        app,
        "Agent Plugins is still running in the system tray, so your skills stay up to date. Quit it from the tray icon.",
    );
    let _ = std::fs::create_dir_all(paths.app_data());
    let _ = std::fs::write(marker, b"");
}

/// Launch at Login starts on: updates and removals reach this PC only while
/// the app runs. The `LaunchAtLogin` policy decides for everyone when IT sets
/// it; otherwise the person's own choice in the tray menu stands after the
/// first run. `agent-plugins-env` owns the Run entry.
fn apply_launch_at_login_default() {
    if cfg!(debug_assertions) {
        return;
    }
    #[cfg(windows)]
    let policy =
        agent_plugins_core::locator::policy_value::<u32>("LaunchAtLogin").map(|value| value != 0);
    #[cfg(not(windows))]
    let policy: Option<bool> = None;
    let Ok(paths) = agent_plugins_core::paths::SystemPaths::from_system() else {
        return;
    };
    let wanted = policy.or_else(|| {
        (!agent_plugins_core::host_setup::launch_default_applied(&paths)).then_some(true)
    });
    let enabled = agent_plugins_env::launch_at_login::is_set();
    let result = match wanted {
        Some(wanted) if wanted != enabled => set_launch_at_login(wanted),
        _ => Ok(()),
    };
    if let Err(error) = result {
        // Not applied, so not remembered: the next start tries again.
        eprintln!("Could not set Launch at Login: {error}");
        return;
    }
    if policy.is_none() {
        agent_plugins_core::host_setup::remember_launch_default(&paths);
    }
}

fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|error| format!("Could not find this program: {error}"))?;
    agent_plugins_env::launch_at_login::set(&exe, enabled)
}

fn toggle_launch_at_login<R: Runtime>(item: &CheckMenuItem<R>) -> Result<(), String> {
    let was_enabled = agent_plugins_env::launch_at_login::is_set();
    match set_launch_at_login(!was_enabled) {
        Ok(()) => item.set_checked(!was_enabled).map_err(|error| {
            format!("Launch at login changed, but the tray menu could not be updated: {error}")
        }),
        Err(error) => {
            if let Err(menu_error) = item.set_checked(was_enabled) {
                eprintln!(
                    "Could not restore the Launch at Login menu state after an error: {menu_error}"
                );
            }
            Err(format!(
                "Could not change the launch-at-login setting: {error}"
            ))
        }
    }
}

pub(crate) fn setup<R: Runtime>(app: &mut App<R>) -> Result<(), Box<dyn Error>> {
    let open_item = MenuItem::with_id(app, OPEN_MENU_ID, "Open Agent Plugins", true, None::<&str>)?;
    let check_now_item = MenuItem::with_id(
        app,
        CHECK_NOW_MENU_ID,
        "Check for Updates Now",
        true,
        None::<&str>,
    )?;
    apply_launch_at_login_default();
    let launch_at_login_enabled = agent_plugins_env::launch_at_login::is_set();
    let launch_at_login_item = CheckMenuItem::with_id(
        app,
        LAUNCH_AT_LOGIN_MENU_ID,
        "Launch at Login",
        true,
        launch_at_login_enabled,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, QUIT_MENU_ID, "Quit Agent Plugins", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &check_now_item,
            &launch_at_login_item,
            &separator,
            &quit_item,
        ],
    )?;
    // macOS renders template images from their alpha channel alone, so the
    // full-bleed app icon would show up as a solid rounded square. Use the
    // dedicated silhouette instead. Other platforms draw the icon in colour.
    #[cfg(target_os = "macos")]
    let icon = tauri::include_image!("icons/tray.png");
    #[cfg(not(target_os = "macos"))]
    let icon = app.default_window_icon().cloned().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Agent Plugins has no application icon for the system tray.",
        )
    })?;
    let launch_item_for_handler = launch_at_login_item.clone();

    let tray = TrayIconBuilder::<R>::with_id(TRAY_ID)
        .icon(icon)
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Agent Plugins")
        .menu(&menu)
        // The macOS menu bar opens the menu from either button. The Windows
        // notification area expects the left button to open the application
        // and reserves the menu for the right button.
        .show_menu_on_left_click(cfg!(not(windows)))
        .on_menu_event(move |app, event| match event.id().as_ref() {
            OPEN_MENU_ID => open_main_window(app),
            // The window shows the check running and what it found; with it
            // hidden, the click would look like it did nothing.
            CHECK_NOW_MENU_ID => {
                open_main_window(app);
                crate::scheduler::spawn_app_sync(app.clone());
            }
            LAUNCH_AT_LOGIN_MENU_ID => {
                if let Err(error) = toggle_launch_at_login(&launch_item_for_handler) {
                    eprintln!("{error}");
                }
            }
            QUIT_MENU_ID => app.exit(0),
            _ => {}
        });

    #[cfg(windows)]
    let tray = tray.on_tray_icon_event(|tray, event| {
        let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        else {
            return;
        };
        open_main_window(tray.app_handle());
    });

    tray.build(app)?;

    // The tray icon is up, so a window that cannot be shown now can still be
    // opened from it; failing setup here would end the app.
    if !is_background_launch() {
        open_main_window(app.handle());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_background_launch_argument() {
        assert!(has_background_arg(["agent-plugins", BACKGROUND_ARG]));
        assert!(has_background_arg([
            "agent-plugins",
            "--other",
            BACKGROUND_ARG
        ]));
    }

    #[test]
    fn ignores_other_launch_arguments() {
        assert!(!has_background_arg(["agent-plugins"]));
        assert!(!has_background_arg(["agent-plugins", "--background-task"]));
    }
}
