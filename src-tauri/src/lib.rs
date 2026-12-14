//! The Agent Plugins desktop app: a slim Tauri shell over `agent-plugins-core`
//! for browsing, installing, local MCP and skill settings, and background
//! sync. Team, sharing, bundle, and authoring management live in the web
//! portal and the `agent-plugins` CLI.

mod ipc;
#[cfg(desktop)]
mod main_window;
mod notify;
mod scheduler;
mod startup;
#[cfg(desktop)]
mod tray;
#[cfg(any(windows, test))]
mod webview_tuning;

use agent_plugins_core::{application, deep_link, host_setup, WINDOW_RUNNING};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    host_setup::log_to_file();
    WINDOW_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
    let runtime_state = application::RuntimeState::new();
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
        // A second launch is often a portal link; the running window gets it.
        // Open (or resume) the window before handing it the link. One being
        // built takes the pending link when it starts.
        let link = deep_link::from_args(&args);
        if let Some(link) = &link {
            deep_link::set_pending(link.clone());
        }
        crate::main_window::open(app);
        if let Some(link) = link {
            if let Err(error) = tauri::Emitter::emit(app, deep_link::EVENT, link) {
                eprintln!("Could not hand the link to the window: {error}");
            }
        }
    }));
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init());

    builder
        .manage(runtime_state)
        .manage(startup::Startup::new())
        .manage(scheduler::StateWake::default())
        .setup(|app| {
            // Plugins set up first, so a second launch has already handed
            // over to the running app. Nothing here waits on the disk, the
            // registry, or WebView2: the window opens at once, and commands
            // that start programs or sync wait for host preparation.
            // A link that started the app waits until the window asks for it.
            if let Some(link) = deep_link::from_args(std::env::args()) {
                deep_link::set_pending(link);
            }
            // A start at login builds no window, and so runs no WebView2 and
            // reads no catalog for one, until someone opens it.
            #[cfg(desktop)]
            let foreground = !crate::tray::is_background_launch();
            #[cfg(not(desktop))]
            let foreground = true;
            // The cached catalog loads while WebView2 starts.
            if foreground {
                startup::preload_cached_state(app.handle());
            }
            #[cfg(desktop)]
            let launch_at_login_item = crate::tray::setup(app)?;
            // The tray icon is up, so a window that cannot be shown now can
            // still be opened from it.
            #[cfg(desktop)]
            if foreground {
                crate::main_window::open(app.handle());
            }
            startup::prepare_host(app.handle(), move || {
                register_link_handler();
                #[cfg(desktop)]
                crate::tray::settle_launch_at_login(&launch_at_login_item);
            });
            let _scheduler =
                tauri::async_runtime::spawn(scheduler::run_scheduled_sync(app.handle().clone()));
            let _watcher =
                tauri::async_runtime::spawn(scheduler::watch_state_revision(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            {
                if window.label() != crate::main_window::LABEL {
                    return;
                }
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        crate::main_window::hide_to_tray(window);
                    }
                    tauri::WindowEvent::Focused(true) => {
                        let app = tauri::Manager::app_handle(window);
                        scheduler::sync_on_focus(app);
                        scheduler::wake_state_watch(app);
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            ipc::load_cached_manifest_state,
            ipc::run_preflight,
            ipc::sync_manifest_state,
            ipc::install_item,
            ipc::replace_item,
            ipc::set_pin,
            ipc::set_manual_invocation,
            ipc::uninstall_item,
            ipc::set_excluded_apps,
            ipc::save_connector_settings,
            ipc::export_cowork,
            ipc::test_mcp_connection,
            ipc::reset_app,
            ipc::take_pending_link,
            ipc::plan_items,
            ipc::run_items
        ])
        .build(tauri::generate_context!())
        .expect("error while building Tauri application")
        .run(|_app, _event| {
            // Destroying the idle hidden window, the last one, asks to exit;
            // the app lives on in the tray. Quit passes an exit code.
            #[cfg(desktop)]
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = _event
            {
                if crate::main_window::take_idle_destroy() {
                    api.prevent_exit();
                }
            }
        });
}

/// Points `agent-plugins://` links, which the portal's Install buttons open,
/// at this copy of the app. Development builds leave the installed app's
/// registration alone.
fn register_link_handler() {
    if cfg!(debug_assertions) {
        return;
    }
    match std::env::current_exe() {
        Ok(exe) => {
            if let Err(error) = agent_plugins_core::env::link_handler::register(&exe) {
                eprintln!("{error}");
            }
        }
        Err(error) => eprintln!("Could not find this program to register its links: {error}"),
    }
}
