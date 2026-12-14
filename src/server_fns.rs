//! Typed Leptos server functions bridging the UI and the native Linux backend.
//!
//! Every server function uses the binary CBOR codec over [`TauriClient`] / [`TauriServer`],
//! executing directly in-process during SSR and over Tauri v2 raw binary IPC from the webview.

use std::sync::Arc;

use api_types::{
    AppInfo,
    InstallPreview,
    InstallRequest,
    LocationEntry,
    PickedIcon,
    Settings,
    SystemIntegrationStatus,
    SystemPackage,
    UpdateAppRequest,
};
use leptos::prelude::*;
use serde::{
    Deserialize,
    Serialize,
};
use server_fn::codec::Cbor;

use crate::server_transport::TauriClient;
#[cfg(feature = "ssr")]
use crate::server_transport::TauriServer;

/// Reactive resource holding the discovered application list.
pub type AppsResource = Resource<Result<Vec<Arc<AppInfo>>, ServerFnError>>;

/// Reactive resource holding the well-known XDG locations displayed in settings.
pub type LocationsResource = Resource<Result<Vec<LocationEntry>, ServerFnError>>;

/// Initial application state fetched in one shot at startup (and during SSR).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootData {
    pub settings: Settings,
    pub system_locale: Box<str>,
    pub launch_install_target: Option<Box<str>>,
}

/// Extract a clean user-facing error message from a [`ServerFnError`].
pub fn error_message(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError(message) => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(feature = "ssr")]
mod backend {
    use std::path::PathBuf;
    use std::sync::Arc;

    use lam_backend::{
        AppState,
        Error as AppError,
        HostActions,
        apps,
    };
    use leptos::prelude::*;

    pub fn state() -> Result<Arc<AppState>, ServerFnError> {
        use_context::<Arc<AppState>>()
            .ok_or_else(|| ServerFnError::new("missing AppState in server context"))
    }

    pub fn host() -> Result<Arc<dyn HostActions>, ServerFnError> {
        use_context::<Arc<dyn HostActions>>()
            .ok_or_else(|| ServerFnError::new("missing HostActions in server context"))
    }

    pub async fn run_blocking<T, F>(task: F) -> Result<T, ServerFnError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, AppError> + Send + 'static,
    {
        tokio::task::spawn_blocking(task)
            .await
            .map_err(|err| ServerFnError::new(err.to_string()))?
            .map_err(|err| ServerFnError::new(err.to_string()))
    }

    pub fn map_error(error: AppError) -> ServerFnError {
        ServerFnError::new(error.to_string())
    }

    pub fn install_context(state: &AppState) -> Result<(PathBuf, Option<Box<str>>), ServerFnError> {
        let install_root = state.install_root().map_err(map_error)?;
        let locale = apps::effective_locale(&state.settings());
        Ok((install_root, locale))
    }
}

/// Load initial settings, system locale, and optional CLI standalone install target.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn get_boot_data() -> Result<BootData, ServerFnError> {
    let state = backend::state()?;
    Ok(BootData {
        settings: state.settings(),
        system_locale: lam_backend::apps::system_locale(),
        launch_install_target: state.launch_install_target(),
    })
}

/// List every application known to the system or installed by this app.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn list_apps() -> Result<Vec<Arc<AppInfo>>, ServerFnError> {
    let state = backend::state()?;
    let apps = lam_backend::apps::list(&state)
        .await
        .map_err(backend::map_error)?;
    Ok(apps.into_iter().map(Arc::new).collect())
}

/// Inspect a bundle without installing it.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn inspect_install(
    request: InstallRequest,
) -> Result<Arc<InstallPreview>, ServerFnError> {
    let state = backend::state()?;
    let (install_root, locale) = backend::install_context(&state)?;
    let preview = lam_backend::install::inspect(&install_root, locale.as_deref(), request)
        .await
        .map_err(backend::map_error)?;
    Ok(Arc::new(preview))
}

/// Install a bundle.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn install_app(request: InstallRequest) -> Result<Arc<AppInfo>, ServerFnError> {
    let state = backend::state()?;
    let (install_root, locale) = backend::install_context(&state)?;
    let previous_icon = match request.options.update_target.as_deref() {
        Some(target) => lam_backend::registry::find(&install_root, target)
            .await
            .and_then(|manifest| manifest.icon_name),
        None => None,
    };
    let info = lam_backend::install::install(&install_root, locale.as_deref(), request)
        .await
        .map_err(backend::map_error)?;
    if let Some(icon_name) = previous_icon.as_deref() {
        state.invalidate_icon(icon_name);
    }
    if let Some(icon_name) = info.icon_name.as_deref() {
        state.invalidate_icon(icon_name);
    }
    state.invalidate_icon(&info.id);
    Ok(Arc::new(info))
}

/// Update properties (and optionally rename the `.desktop` file) of an installed application.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn update_app(request: UpdateAppRequest) -> Result<Arc<AppInfo>, ServerFnError> {
    let state = backend::state()?;
    let info = lam_backend::apps::update(&state, request)
        .await
        .map_err(backend::map_error)?;
    Ok(Arc::new(info))
}

/// Uninstall an application managed by this app.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn uninstall_app(id: Arc<str>) -> Result<(), ServerFnError> {
    let state = backend::state()?;
    lam_backend::apps::uninstall(&state, &id)
        .await
        .map_err(backend::map_error)
}

/// List installed system packages (read-only).
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn list_system_packages(
    query: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<SystemPackage>, ServerFnError> {
    lam_backend::install::list_packages(query.as_deref(), limit)
        .await
        .map_err(backend::map_error)
}

/// Persist user settings.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn save_settings(settings: Settings) -> Result<Settings, ServerFnError> {
    let state = backend::state()?;
    if let Some(root) = &settings.install_root {
        lam_backend::settings::resolve_install_root(Some(root)).map_err(backend::map_error)?;
    }
    state
        .update_settings(settings)
        .await
        .map_err(backend::map_error)
}

/// Register an application as the default handler for a MIME type.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn set_default_handler(id: Arc<str>, mime: Arc<str>) -> Result<(), ServerFnError> {
    lam_backend::apps::set_default_handler(&id, &mime)
        .await
        .map_err(backend::map_error)
}

/// Open a native file picker for an application bundle.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn pick_bundle_file() -> Result<Option<String>, ServerFnError> {
    let host = backend::host()?;
    backend::run_blocking(move || host.pick_bundle_file()).await
}

/// Open a native file picker for an application icon image.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn pick_icon_file() -> Result<Option<PickedIcon>, ServerFnError> {
    let host = backend::host()?;
    backend::run_blocking(move || host.pick_icon_file()).await
}

/// Well-known installation locations, for display in settings.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn get_locations() -> Result<Vec<LocationEntry>, ServerFnError> {
    Ok(lam_backend::apps::locations())
}

/// Close the calling window (used by the standalone installer view).
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn close_current_window() -> Result<(), ServerFnError> {
    let host = backend::host()?;
    host.close_current_window()
        .map_err(|err| ServerFnError::new(err.to_string()))
}

/// Transition from standalone installer mode into the full main application window.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn open_main_window() -> Result<(), ServerFnError> {
    let state = backend::state()?;
    let host = backend::host()?;
    state.clear_launch_install_target();
    host.open_main_window()
        .map_err(|err| ServerFnError::new(err.to_string()))
}

/// Current desktop integration status (e.g. KDE Dolphin context menu).
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn get_system_integration_status() -> Result<SystemIntegrationStatus, ServerFnError> {
    Ok(lam_backend::desktop::integration::status().await)
}

/// Enable or disable the per-user KDE Dolphin context menu entry.
#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]
pub async fn set_kde_context_menu(enabled: bool) -> Result<SystemIntegrationStatus, ServerFnError> {
    lam_backend::desktop::integration::set_kde_context_menu(enabled)
        .await
        .map_err(backend::map_error)
}
