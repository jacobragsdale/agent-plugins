//! The tray icon and its menu. The app lives here while its window is
//! closed, so updates and removals keep reaching the computer.

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

/// What the person picked from the tray.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrayCommand {
    Open,
    /// Opens the window too: it shows the check running and what it found;
    /// with it hidden, the click would look like it did nothing.
    CheckNow,
    ToggleLaunchAtLogin,
    Quit,
}

const OPEN: &str = "Open Agent Plugins";
const CHECK_NOW: &str = "Check for Updates Now";
const LAUNCH_AT_LOGIN: &str = "Launch at Login";
const QUIT: &str = "Quit Agent Plugins";

#[cfg(any(windows, target_os = "macos"))]
mod platform {
    use super::*;
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    pub(crate) struct Tray {
        _icon: TrayIcon,
        launch_at_login: CheckMenuItem,
    }

    impl Tray {
        pub(crate) fn set_launch_at_login(&self, enabled: bool) {
            self.launch_at_login.set_checked(enabled);
        }
    }

    /// Windows draws the application's own icon, which the executable
    /// carries as resource 1. The macOS menu bar renders template images
    /// from their alpha channel alone, so the full-bleed app icon would show
    /// up as a solid rounded square; it gets the dedicated silhouette.
    fn icon() -> Result<Icon, String> {
        #[cfg(windows)]
        {
            Icon::from_resource(1, None).map_err(|error| error.to_string())
        }
        #[cfg(target_os = "macos")]
        {
            let image = image::load_from_memory(include_bytes!("../../icons/tray.png"))
                .map_err(|error| error.to_string())?
                .into_rgba8();
            let (width, height) = image.dimensions();
            Icon::from_rgba(image.into_raw(), width, height).map_err(|error| error.to_string())
        }
    }

    pub(crate) fn install(
        launch_at_login: bool,
        commands: UnboundedSender<TrayCommand>,
    ) -> Result<Tray, String> {
        let open = MenuItem::with_id("open", OPEN, true, None);
        let check_now = MenuItem::with_id("check-now", CHECK_NOW, true, None);
        let launch = CheckMenuItem::with_id(
            "launch-at-login",
            LAUNCH_AT_LOGIN,
            true,
            launch_at_login,
            None,
        );
        let quit = MenuItem::with_id("quit", QUIT, true, None);
        let menu = Menu::with_items(&[
            &open,
            &check_now,
            &launch,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|error| error.to_string())?;

        MenuEvent::set_event_handler(Some({
            let commands = commands.clone();
            move |event: MenuEvent| {
                let command = match event.id.as_ref() {
                    "open" => TrayCommand::Open,
                    "check-now" => TrayCommand::CheckNow,
                    "launch-at-login" => TrayCommand::ToggleLaunchAtLogin,
                    "quit" => TrayCommand::Quit,
                    _ => return,
                };
                let _ = commands.unbounded_send(command);
            }
        }));
        // The macOS menu bar opens the menu from either button. The Windows
        // notification area expects the left button to open the application
        // and reserves the menu for the right button.
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if cfg!(windows)
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                let _ = commands.unbounded_send(TrayCommand::Open);
            }
        }));

        let builder = TrayIconBuilder::new().with_id("agent-plugins");
        #[cfg(windows)]
        let builder = builder.with_icon(icon()?);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon()?);
        let icon = builder
            .with_tooltip("Agent Plugins")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(cfg!(not(windows)))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Tray {
            _icon: icon,
            launch_at_login: launch,
        })
    }
}

/// Linux has no one tray. Desktops that show StatusNotifierItems (KDE, and
/// GNOME with the AppIndicator extension) get the icon; elsewhere the app
/// runs without one, and closing the window minimizes it.
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{CheckmarkItem, StandardItem};

    struct Item {
        commands: UnboundedSender<TrayCommand>,
        launch_at_login: bool,
        icon: Vec<ksni::Icon>,
    }

    impl Item {
        fn send(&self, command: TrayCommand) {
            let _ = self.commands.unbounded_send(command);
        }
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "agent-plugins".to_string()
        }

        fn title(&self) -> String {
            "Agent Plugins".to_string()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.send(TrayCommand::Open);
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let item = |label: &str, command: TrayCommand| -> ksni::MenuItem<Self> {
                StandardItem {
                    label: label.to_string(),
                    activate: Box::new(move |this: &mut Self| this.send(command)),
                    ..Default::default()
                }
                .into()
            };
            vec![
                item(OPEN, TrayCommand::Open),
                item(CHECK_NOW, TrayCommand::CheckNow),
                CheckmarkItem {
                    label: LAUNCH_AT_LOGIN.to_string(),
                    checked: self.launch_at_login,
                    activate: Box::new(|this: &mut Self| {
                        this.send(TrayCommand::ToggleLaunchAtLogin)
                    }),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                item(QUIT, TrayCommand::Quit),
            ]
        }
    }

    pub(crate) struct Tray(Handle<Item>);

    impl Tray {
        pub(crate) fn set_launch_at_login(&self, enabled: bool) {
            self.0.update(|item| item.launch_at_login = enabled);
        }
    }

    /// The app icon as the tray protocol wants it: ARGB, most significant
    /// byte first.
    fn icon() -> Result<Vec<ksni::Icon>, String> {
        let image = image::load_from_memory(include_bytes!("../../icons/32x32.png"))
            .map_err(|error| error.to_string())?
            .into_rgba8();
        let (width, height) = image.dimensions();
        let mut data = image.into_raw();
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        Ok(vec![ksni::Icon {
            width: i32::try_from(width).map_err(|error| error.to_string())?,
            height: i32::try_from(height).map_err(|error| error.to_string())?,
            data,
        }])
    }

    pub(crate) fn install(
        launch_at_login: bool,
        commands: UnboundedSender<TrayCommand>,
    ) -> Result<Tray, String> {
        let item = Item {
            commands,
            launch_at_login,
            icon: icon()?,
        };
        item.spawn().map(Tray).map_err(|error| error.to_string())
    }
}

pub(crate) use platform::Tray;

/// Puts the icon in the tray. Commands from its menu arrive on the receiver.
pub(crate) fn install(
    launch_at_login: bool,
) -> Result<(Tray, UnboundedReceiver<TrayCommand>), String> {
    let (sender, receiver) = unbounded();
    platform::install(launch_at_login, sender).map(|tray| (tray, receiver))
}
