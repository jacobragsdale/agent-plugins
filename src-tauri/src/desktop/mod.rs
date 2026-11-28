//! The desktop app around the window: one instance per session, the tray
//! icon, Launch at Login, desktop notifications, and links from the
//! marketplace portal.

mod autostart;
pub(crate) mod backend;
mod notify;
mod single_instance;
mod tray;
mod window;

use crate::deep_link;
use crate::startup;
use crate::ui::store::{AppStore, Store, StoreEvent};
use crate::ui::workspace::Workspace;
use backend::Backend;
use futures::StreamExt;
use gpui::{
    px, size, App, AppContext, Application, Bounds, Entity, Global, TitlebarOptions, WindowBounds,
    WindowHandle, WindowOptions,
};
use single_instance::{Activation, Claim};
use tray::{Tray, TrayCommand};

/// Starts the app in the tray without showing its window: how Launch at
/// Login starts it.
pub(crate) const BACKGROUND_ARG: &str = "--background";

/// The app's one window. It is hidden, never closed.
struct MainWindow(WindowHandle<Workspace>);

impl Global for MainWindow {}

struct TrayIcon(Tray);

impl Global for TrayIcon {}

/// Whether the arguments ask for a start in the tray.
fn is_background_launch<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> bool {
    args.into_iter()
        .any(|argument| argument.as_ref() == BACKGROUND_ARG)
}

/// The first argument meant as a marketplace link, valid or not: Windows
/// passes the URL as its own argument, after the executable.
fn link_argument(args: &[String]) -> Option<&str> {
    args.iter()
        .map(String::as_str)
        .find(|argument| deep_link::looks_like_link(argument))
}

pub(crate) fn run() {
    let args = std::env::args().collect::<Vec<_>>();
    // A second launch is often a portal link; the running app gets it.
    let activations = match single_instance::claim(link_argument(&args)) {
        Claim::First(activations) => activations,
        Claim::HandedOver => return,
    };
    startup::log_to_file();
    crate::WINDOW_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
    let background = is_background_launch(&args);
    let link = link_argument(&args).map(str::to_string);
    let app = Application::new().with_assets(crate::ui::assets::Assets);
    // macOS: a click on the Dock icon while the window is hidden.
    app.on_reopen(show_window);
    app.run(move |cx| {
        if let Err(error) = start(cx, background, link, activations) {
            eprintln!("Agent Plugins could not start: {error}");
            cx.quit();
        }
    });
}

fn start(
    cx: &mut App,
    background: bool,
    link: Option<String>,
    mut activations: futures::channel::mpsc::UnboundedReceiver<Activation>,
) -> Result<(), String> {
    crate::ui::bind_keys(cx);
    // Nothing here touches the network, and no sync starts until this
    // returns, so every sync sees the repaired proxy variables.
    let report = startup::prepare_process();
    report.log();
    crate::STARTUP_REPORT.set(report);

    let (store, backend) = if sample_requested() {
        (cx.new(sample_store), None)
    } else {
        let backend = Backend::new()?;
        cx.set_global(backend.clone());
        (cx.new(|_| Store::new(Some(backend.clone()))), Some(backend))
    };
    cx.set_global(AppStore(store.clone()));
    cx.subscribe(&store, |_, event: &StoreEvent, _| match event {
        StoreEvent::SyncedOutOfView(state) => notify::after_sync(state),
    })
    .detach();

    notify::register();
    let window = open_window(cx, store.clone(), backend, !background)?;
    cx.set_global(MainWindow(window));

    // The window is up, so a tray that cannot be shown costs the menu, not
    // the app.
    match tray::install(autostart::apply_default()) {
        Ok((icon, mut commands)) => {
            cx.set_global(TrayIcon(icon));
            cx.spawn(async move |cx| {
                while let Some(command) = commands.next().await {
                    if cx.update(|cx| tray_command(command, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        Err(error) => eprintln!("Could not show the Agent Plugins tray icon: {error}"),
    }

    cx.spawn(async move |cx| {
        while let Some(activation) = activations.next().await {
            if cx
                .update(|cx| activate(activation.link.as_deref(), cx))
                .is_err()
            {
                break;
            }
        }
    })
    .detach();

    store.update(cx, |store, cx| store.start(cx));
    // A link that started the app opens once the window exists.
    if let Some(link) = link {
        open_link(&link, cx);
    }
    startup::finish_in_background();
    Ok(())
}

/// A debug build shows the sample state with `AGENT_PLUGINS_SAMPLE=1`: every
/// card state at once, with no marketplace and nothing written.
fn sample_requested() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("AGENT_PLUGINS_SAMPLE").is_some_and(|value| value == "1")
}

#[cfg(debug_assertions)]
fn sample_store(cx: &mut gpui::Context<Store>) -> Store {
    let mut store = Store::new(None);
    store.apply_state(crate::app_state::sample::state(), cx);
    store
}

#[cfg(not(debug_assertions))]
fn sample_store(_cx: &mut gpui::Context<Store>) -> Store {
    Store::new(None)
}

fn open_window(
    cx: &mut App,
    store: Entity<Store>,
    backend: Option<Backend>,
    show: bool,
) -> Result<WindowHandle<Workspace>, String> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(960.), px(720.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Agent Plugins".into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(720.), px(540.))),
        app_id: Some("agent-plugins".to_string()),
        focus: show,
        show,
        ..Default::default()
    };
    let handle = cx
        .open_window(options, |window, cx| {
            // Closing the window hides it: the app keeps running in the
            // tray, since updates and removals reach this PC only while it does.
            window.on_window_should_close(cx, |window, cx| {
                window::hide(window, cx);
                explain_first_close();
                false
            });
            cx.new(|cx| Workspace::new(store, backend, window, cx))
        })
        .map_err(|error| format!("the window could not be opened: {error}"))?;
    if show {
        cx.activate(true);
    }
    Ok(handle)
}

fn show_window(cx: &mut App) {
    let Some(window) = cx.try_global::<MainWindow>().map(|window| window.0) else {
        return;
    };
    if let Err(error) = window.update(cx, |_, window, cx| window::show(window, cx)) {
        eprintln!("Could not open Agent Plugins: {error}");
    }
}

/// A later launch: come forward, and open the link it carried.
fn activate(link: Option<&str>, cx: &mut App) {
    show_window(cx);
    if let Some(link) = link {
        open_link(link, cx);
    }
}

/// Hands a marketplace link to the window, which asks before it changes
/// anything: any web page can open one. Anything that isn't one is dropped.
fn open_link(link: &str, cx: &mut App) {
    let (Some(link), Some(window)) = (
        deep_link::parse(link),
        cx.try_global::<MainWindow>().map(|window| window.0),
    ) else {
        return;
    };
    let opened = window.update(cx, |workspace, window, cx| {
        workspace.open_link(link, false, window, cx);
    });
    if let Err(error) = opened {
        eprintln!("Could not hand the link to the window: {error}");
    }
}

fn tray_command(command: TrayCommand, cx: &mut App) {
    match command {
        TrayCommand::Open => show_window(cx),
        TrayCommand::CheckNow => {
            show_window(cx);
            let store = cx.global::<AppStore>().0.clone();
            store.update(cx, |store, cx| store.synchronize(cx).detach());
        }
        TrayCommand::ToggleLaunchAtLogin => {
            let was_enabled = autostart::is_enabled().unwrap_or(false);
            if let Err(error) = autostart::set_enabled(!was_enabled) {
                eprintln!("{error}");
            }
            // The menu shows what is true now, whether or not the change took.
            let enabled = autostart::is_enabled().unwrap_or(was_enabled);
            if let Some(tray) = cx.try_global::<TrayIcon>() {
                tray.0.set_launch_at_login(enabled);
            }
        }
        TrayCommand::Quit => cx.quit(),
    }
}

/// The first time the window closes, says the app keeps running, since
/// updates and removals reach this PC only while it does.
fn explain_first_close() {
    let Ok(paths) = crate::paths::SystemPaths::from_system() else {
        return;
    };
    let marker = paths.app_data().join("explained-tray");
    if marker.exists() {
        return;
    }
    notify::show("Agent Plugins is still running in the system tray, so your skills stay up to date. Quit it from the tray icon.");
    let _ = std::fs::create_dir_all(paths.app_data());
    let _ = std::fs::write(marker, b"");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_a_background_launch() {
        assert!(is_background_launch(["agent-plugins", BACKGROUND_ARG]));
        assert!(is_background_launch([
            "agent-plugins",
            "--other",
            BACKGROUND_ARG
        ]));
        assert!(!is_background_launch(["agent-plugins"]));
        assert!(!is_background_launch([
            "agent-plugins",
            "--background-task"
        ]));
    }

    #[test]
    fn finds_the_link_a_launch_was_given() {
        let args = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            link_argument(&args(&[
                "C:\\Apps\\agent-plugins.exe",
                "agent-plugins://open/jacob/review"
            ])),
            Some("agent-plugins://open/jacob/review")
        );
        // A malformed link still goes to the window's side, which drops it.
        assert_eq!(
            link_argument(&args(&["app", "AGENT-PLUGINS://nonsense"])),
            Some("AGENT-PLUGINS://nonsense")
        );
        assert_eq!(link_argument(&args(&["app", BACKGROUND_ARG])), None);
    }
}
