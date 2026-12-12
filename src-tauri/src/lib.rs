mod apps;
mod commands;
mod desktop;
mod error;
mod install;
mod paths;
mod registry;
mod settings;
mod state;
mod util;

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

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::load())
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
