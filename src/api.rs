//! Typed wrappers around the Tauri IPC commands.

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
use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
    async fn invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Serialize)]
struct Empty {}

#[derive(Serialize)]
struct RequestArgs<'a> {
    request: &'a InstallRequest,
}

#[derive(Serialize)]
struct UpdateAppArgs<'a> {
    request: &'a UpdateAppRequest,
}

#[derive(Serialize)]
struct IdArgs<'a> {
    id: &'a str,
}

#[derive(Serialize)]
struct HandlerArgs<'a> {
    id: &'a str,
    mime: &'a str,
}

#[derive(Serialize)]
struct SettingsArgs<'a> {
    settings: &'a Settings,
}

#[derive(Serialize)]
struct PackagesArgs<'a> {
    query: Option<&'a str>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct EnabledArgs {
    enabled: bool,
}

async fn call<T: DeserializeOwned>(command: &str, args: JsValue) -> Result<T, String> {
    let value = invoke(command, args).await.map_err(js_error)?;
    serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
}

fn to_args<T: Serialize>(value: &T) -> Result<JsValue, String> {
    serde_wasm_bindgen::to_value(value).map_err(|error| error.to_string())
}

fn js_error(value: JsValue) -> String {
    if let Some(message) = value.as_string() {
        return message;
    }
    if let Some(error) = value.dyn_ref::<js_sys::Error>() {
        return String::from(error.message());
    }
    if let Ok(error) = serde_wasm_bindgen::from_value::<CommandError>(value.clone()) {
        return error.message.into();
    }
    if let Ok(message) = js_sys::Reflect::get(&value, &JsValue::from_str("message"))
        && let Some(text) = message.as_string()
    {
        return text;
    }
    format!("{value:?}")
}

/// List installed applications.
pub async fn list_apps() -> Result<Vec<Arc<AppInfo>>, String> {
    call("list_apps", to_args(&Empty {})?).await
}

/// Inspect a bundle before installing it.
pub async fn inspect_install(request: &InstallRequest) -> Result<Arc<InstallPreview>, String> {
    call("inspect_install", to_args(&RequestArgs { request })?).await
}

/// Install a bundle.
pub async fn install_app(request: &InstallRequest) -> Result<Arc<AppInfo>, String> {
    call("install_app", to_args(&RequestArgs { request })?).await
}

/// Update properties (and optionally rename the `.desktop` file) of an installed application.
pub async fn update_app(request: &UpdateAppRequest) -> Result<Arc<AppInfo>, String> {
    call("update_app", to_args(&UpdateAppArgs { request })?).await
}

/// Uninstall a managed application.
pub async fn uninstall_app(id: &str) -> Result<(), String> {
    call("uninstall_app", to_args(&IdArgs { id })?).await
}

/// List system packages (read-only).
pub async fn list_system_packages(
    query: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<SystemPackage>, String> {
    call(
        "list_system_packages",
        to_args(&PackagesArgs { query, limit })?,
    )
    .await
}

/// Read settings.
pub async fn get_settings() -> Result<Settings, String> {
    call("get_settings", to_args(&Empty {})?).await
}

/// Persist settings.
pub async fn set_settings(settings: &Settings) -> Result<Settings, String> {
    call("set_settings", to_args(&SettingsArgs { settings })?).await
}

/// System locale tag.
pub async fn get_system_locale() -> Result<String, String> {
    call("get_system_locale", to_args(&Empty {})?).await
}

/// Register a default MIME handler.
pub async fn set_default_handler(id: &str, mime: &str) -> Result<(), String> {
    call("set_default_handler", to_args(&HandlerArgs { id, mime })?).await
}

/// Open the native file picker.
pub async fn pick_bundle_file() -> Result<Option<String>, String> {
    call("pick_bundle_file", to_args(&Empty {})?).await
}

/// Open the native file picker for an icon image.
pub async fn pick_icon_file() -> Result<Option<PickedIcon>, String> {
    call("pick_icon_file", to_args(&Empty {})?).await
}

/// Well-known integration paths.
pub async fn get_locations() -> Result<Vec<(Arc<str>, Arc<str>)>, String> {
    call("get_locations", to_args(&Empty {})?).await
}

/// Bundle path passed on CLI for standalone installation, if any.
pub async fn get_launch_install_target() -> Result<Option<Box<str>>, String> {
    call("get_launch_install_target", to_args(&Empty {})?).await
}

/// Close the current window (standalone installer).
pub async fn close_current_window() -> Result<(), String> {
    call("close_current_window", to_args(&Empty {})?).await
}

/// Resize and transition from standalone installer to the full library window.
pub async fn open_main_window() -> Result<(), String> {
    call("open_main_window", to_args(&Empty {})?).await
}

/// Current desktop integration status.
pub async fn get_system_integration_status() -> Result<SystemIntegrationStatus, String> {
    call("get_system_integration_status", to_args(&Empty {})?).await
}

/// Enable or disable the per-user KDE Dolphin context menu.
pub async fn set_kde_context_menu(enabled: bool) -> Result<SystemIntegrationStatus, String> {
    call("set_kde_context_menu", to_args(&EnabledArgs { enabled })?).await
}
