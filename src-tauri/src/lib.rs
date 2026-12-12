mod apps;
mod cli;
mod commands;
mod desktop;
mod error;
mod install;
mod paths;
mod registry;
mod settings;
mod state;
mod util;

pub use error::{
    Error,
    Result,
};
use tauri::{
    LogicalSize,
    Manager as _,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
#[expect(
    clippy::disallowed_types,
    reason = "Tauri's generated context uses std collections internally"
)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .try_init();

    install::cleanup_staging();

    let launch_target = cli::launch_install_target_from_env();
    let is_standalone_installer = launch_target.is_some();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::load(launch_target))
        .setup(move |app| {
            if is_standalone_installer && let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("Install Application — Linux App Manager");
                let _ = window.set_min_size(Some(LogicalSize::new(540.0, 480.0)));
                let _ = window.set_size(LogicalSize::new(680.0, 740.0));
                let _ = window.center();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_apps,
            commands::inspect_install,
            commands::install_app,
            commands::update_app,
            commands::uninstall_app,
            commands::list_system_packages,
            commands::get_settings,
            commands::set_settings,
            commands::get_system_locale,
            commands::set_default_handler,
            commands::pick_bundle_file,
            commands::pick_icon_file,
            commands::get_locations,
            commands::get_launch_install_target,
            commands::close_current_window,
            commands::open_main_window,
            commands::get_system_integration_status,
            commands::set_kde_context_menu,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
