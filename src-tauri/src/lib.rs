//! The Agent Plugins desktop app: a slim Tauri shell over `agent-plugins-core`
//! for browsing, installing, local MCP and skill settings, and background
//! sync. Team, sharing, bundle, and authoring management live in the web
//! portal and the `agent-plugins` CLI.

mod ipc;
mod notify;
mod scheduler;
#[cfg(desktop)]
mod tray;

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
        if let Some(link) = deep_link::from_args(&args) {
            deep_link::set_pending(link.clone());
            if let Err(error) = tauri::Emitter::emit(app, deep_link::EVENT, link) {
                eprintln!("Could not hand the link to the window: {error}");
            }
        }
        crate::tray::open_main_window(app);
    }));
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init());

    builder
        .manage(runtime_state)
        .setup(|app| {
            // Plugins set up first, so a second launch has already handed
            // over to the running app. Nothing here touches the network, and
            // the event loop runs no command until setup returns, so every
            // sync sees the prepared environment.
            // A link that started the app waits until the window asks for it.
            if let Some(link) = deep_link::from_args(std::env::args()) {
                deep_link::set_pending(link);
            }
            host_setup::prepare_host();
            register_link_handler();
            #[cfg(desktop)]
            crate::tray::setup(app)?;
            let _scheduler =
                tauri::async_runtime::spawn(scheduler::run_scheduled_sync(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(desktop)]
            {
                if window.label() != "main" {
                    return;
                }
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        if let Err(error) = window.hide() {
                            eprintln!("Could not hide Agent Plugins in the system tray: {error}");
                        }
                        crate::tray::explain_first_close(tauri::Manager::app_handle(window));
                    }
                    tauri::WindowEvent::Focused(true) => {
                        scheduler::sync_on_focus(tauri::Manager::app_handle(window));
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            ipc::load_cached_manifest_state,
            ipc::run_preflight,
            ipc::sync_manifest_state,
            ipc::prepare_source,
            ipc::confirm_source,
            ipc::cancel_prepared_source,
            ipc::install_item,
            ipc::replace_item,
            ipc::set_manual_invocation,
            ipc::uninstall_item,
            ipc::keep_my_version,
            ipc::set_held,
            ipc::set_excluded_apps,
            ipc::save_connector_settings,
            ipc::plan_bulk_items,
            ipc::run_bulk_items,
            ipc::plan_source_removal,
            ipc::remove_manifest_source,
            ipc::reset_app,
            ipc::take_pending_link,
            ipc::plan_items,
            ipc::run_items
        ])
        .run(tauri::generate_context!())
        .expect("error while running Tauri application");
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
            if let Err(error) = agent_plugins_env::link_handler::register(&exe) {
                eprintln!("{error}");
            }
        }
        Err(error) => eprintln!("Could not find this program to register its links: {error}"),
    }
}
