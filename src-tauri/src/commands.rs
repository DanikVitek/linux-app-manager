//! Tauri command surface exposed to the frontend.

use std::path::PathBuf;
use std::sync::Arc;

use api_types::{
    AppInfo,
    CommandError,
    InstallPreview,
    InstallRequest,
    PickedIcon,
    Settings,
    SystemIntegrationStatus,
    SystemPackage,
    UpdateAppRequest,
};
use tauri::{
    AppHandle,
    LogicalSize,
    Manager as _,
    State,
    WebviewWindow,
};
use tauri_plugin_dialog::DialogExt as _;

use crate::error::Error as AppError;
use crate::state::AppState;
use crate::{
    apps,
    desktop,
    install,
    settings,
};

async fn run_blocking<T, F>(task: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| CommandError {
            code: "runtime".into(),
            message: error.to_string().into(),
        })?
        .map_err(Into::into)
}

fn context(app: &AppHandle) -> Result<(PathBuf, Option<Box<str>>), CommandError> {
    let state = app.state::<AppState>();
    let install_root = state.install_root().map_err(CommandError::from)?;
    let locale = apps::effective_locale(&state.settings());
    Ok((install_root, locale))
}

/// List every application known to the system or installed by this app.
#[tauri::command]
pub async fn list_apps(app: AppHandle) -> Result<Vec<AppInfo>, CommandError> {
    run_blocking(move || apps::list(&app)).await
}

/// Inspect a bundle without installing it.
#[tauri::command]
pub async fn inspect_install(
    app: AppHandle,
    request: InstallRequest,
) -> Result<InstallPreview, CommandError> {
    let (install_root, locale) = context(&app)?;
    run_blocking(move || install::inspect(&install_root, locale.as_deref(), request)).await
}

/// Install a bundle.
#[tauri::command]
pub async fn install_app(app: AppHandle, request: InstallRequest) -> Result<AppInfo, CommandError> {
    let (install_root, locale) = context(&app)?;
    let previous_icon = request
        .options
        .update_target
        .as_deref()
        .and_then(|target| crate::registry::find(&install_root, target))
        .and_then(|manifest| manifest.icon_name);
    let info =
        run_blocking(move || install::install(&install_root, locale.as_deref(), request)).await?;
    let state = app.state::<AppState>();
    if let Some(icon_name) = previous_icon.as_deref() {
        state.invalidate_icon(icon_name);
    }
    if let Some(icon_name) = info.icon_name.as_deref() {
        state.invalidate_icon(icon_name);
    }
    state.invalidate_icon(&info.id);
    Ok(info)
}

/// Update properties (and optionally rename the `.desktop` file) of an installed application.
#[tauri::command]
pub async fn update_app(
    app: AppHandle,
    request: UpdateAppRequest,
) -> Result<AppInfo, CommandError> {
    run_blocking(move || apps::update(&app, request)).await
}

/// Uninstall an application managed by this app.
#[tauri::command]
pub async fn uninstall_app(app: AppHandle, id: String) -> Result<(), CommandError> {
    run_blocking(move || apps::uninstall(&app, &id)).await
}

/// List installed system packages (read-only).
#[tauri::command]
pub async fn list_system_packages(
    query: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<SystemPackage>, CommandError> {
    run_blocking(move || install::list_packages(query.as_deref(), limit)).await
}

/// Current settings.
#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

/// Persist settings.
#[tauri::command]
pub fn set_settings(
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, CommandError> {
    if let Some(root) = &settings.install_root {
        settings::resolve_install_root(Some(root)).map_err(CommandError::from)?;
    }
    state.update_settings(settings).map_err(Into::into)
}

/// The system locale, used when no override is configured.
#[tauri::command]
pub fn get_system_locale() -> Box<str> {
    apps::system_locale()
}

/// Register an application as the default handler for a MIME type.
#[tauri::command]
pub async fn set_default_handler(id: String, mime: String) -> Result<(), CommandError> {
    run_blocking(move || apps::set_default_handler(&id, &mime)).await
}

/// Open a native file picker for an application bundle.
#[tauri::command]
pub async fn pick_bundle_file(app: AppHandle) -> Result<Option<String>, CommandError> {
    let path = app
        .dialog()
        .file()
        .add_filter(
            "Application bundles",
            &["AppImage", "zip", "gz", "xz", "zst", "tgz", "txz", "tzst"],
        )
        .blocking_pick_file();
    Ok(path
        .and_then(|path| path.into_path().ok())
        .map(|path| path.display().to_string()))
}

/// Open a native file picker for an application icon image.
#[tauri::command]
pub async fn pick_icon_file(app: AppHandle) -> Result<Option<PickedIcon>, CommandError> {
    let path = app
        .dialog()
        .file()
        .add_filter("Images", &["png", "svg", "jpg", "jpeg"])
        .blocking_pick_file();
    let Some(path) = path.and_then(|file| file.into_path().ok()) else {
        return Ok(None);
    };
    let preview = crate::desktop::icons::data_url(&path).map(Into::into);
    Ok(Some(PickedIcon {
        path: path.display().to_string().into(),
        preview,
    }))
}

/// Well-known installation locations, for display in settings.
#[tauri::command]
pub fn get_locations() -> Vec<(Arc<str>, Arc<str>)> {
    apps::locations()
}

/// Bundle path passed via CLI for standalone installation, if any.
#[tauri::command]
pub fn get_launch_install_target(state: State<'_, AppState>) -> Option<Box<str>> {
    state.launch_install_target()
}

/// Close the calling window (used by the standalone installer view).
#[tauri::command]
pub fn close_current_window(window: WebviewWindow) -> Result<(), CommandError> {
    window.close().map_err(|error| CommandError {
        code: "window".into(),
        message: error.to_string().into(),
    })
}

/// Transition from standalone installer mode into the full main application window.
#[tauri::command]
pub fn open_main_window(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    state.clear_launch_install_target();
    let map_err = |error: tauri::Error| CommandError {
        code: "window".into(),
        message: error.to_string().into(),
    };
    window
        .set_min_size(Some(LogicalSize::new(720.0, 480.0)))
        .map_err(map_err)?;
    window
        .set_size(LogicalSize::new(1100.0, 720.0))
        .map_err(map_err)?;
    window.center().map_err(map_err)?;
    window.set_title("Linux App Manager").map_err(map_err)?;
    Ok(())
}

/// Current desktop integration status (e.g. KDE Dolphin context menu).
#[tauri::command]
pub async fn get_system_integration_status() -> Result<SystemIntegrationStatus, CommandError> {
    run_blocking(|| Ok(desktop::integration::status())).await
}

/// Install or remove the per-user KDE Dolphin context menu entry.
#[tauri::command]
pub async fn set_kde_context_menu(enabled: bool) -> Result<SystemIntegrationStatus, CommandError> {
    run_blocking(move || desktop::integration::set_kde_context_menu(enabled)).await
}
