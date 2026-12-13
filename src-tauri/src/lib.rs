use std::sync::Arc;

use api_types::PickedIcon;
use bytes::Bytes;
use http::Method;
use lam_backend::{
    AppState,
    Error,
    HostActions,
    cli,
    desktop,
    install,
};
use linux_app_manager_ui::server_transport::{
    HEADER_METHOD,
    HEADER_PATH,
    HEADER_QUERY,
    TauriServerRequest,
    dispatch_server_fn,
};
use tauri::ipc::{
    InvokeBody,
    Request as IpcRequest,
    Response as IpcResponse,
};
use tauri::{
    AppHandle,
    LogicalSize,
    Manager as _,
    State,
    WebviewWindow,
};
use tauri_plugin_dialog::DialogExt as _;

/// Bridges desktop-specific GUI actions (native file pickers and window management)
/// into Leptos server functions via [`HostActions`].
struct TauriHost {
    app: AppHandle,
    window: WebviewWindow,
}

impl HostActions for TauriHost {
    fn pick_bundle_file(&self) -> Result<Option<String>, Error> {
        let path = self
            .app
            .dialog()
            .file()
            .add_filter(
                "Application bundles",
                &["AppImage", "zip", "gz", "xz", "zst", "tgz", "txz", "tzst"],
            )
            .blocking_pick_file();
        Ok(path
            .and_then(|file| file.into_path().ok())
            .map(|path| path.display().to_string()))
    }

    fn pick_icon_file(&self) -> Result<Option<PickedIcon>, Error> {
        let path = self
            .app
            .dialog()
            .file()
            .add_filter("Images", &["png", "svg", "jpg", "jpeg"])
            .blocking_pick_file();
        let Some(path) = path.and_then(|file| file.into_path().ok()) else {
            return Ok(None);
        };
        let preview = desktop::icons::data_url(&path).map(Into::into);
        Ok(Some(PickedIcon {
            path: path.display().to_string().into(),
            preview,
        }))
    }

    fn close_current_window(&self) -> Result<(), Error> {
        self.window
            .close()
            .map_err(|err| Error::msg(err.to_string()))
    }

    fn open_main_window(&self) -> Result<(), Error> {
        let map_err = |err: tauri::Error| Error::msg(err.to_string());
        self.window
            .set_min_size(Some(LogicalSize::new(720.0, 480.0)))
            .map_err(map_err)?;
        self.window
            .set_size(LogicalSize::new(1100.0, 720.0))
            .map_err(map_err)?;
        self.window.center().map_err(map_err)?;
        self.window
            .set_title("Linux App Manager")
            .map_err(map_err)?;
        Ok(())
    }
}

/// Single Tauri IPC bridge command that dispatches every Leptos `#[server]` function
/// over raw binary frames (`[status_be_u16, ...body]`).
#[tauri::command]
async fn leptos_server_fn(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    request: IpcRequest<'_>,
) -> Result<IpcResponse, String> {
    let headers = request.headers();
    let header_str = |name: &str| -> String {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };

    let path = header_str(HEADER_PATH);
    let method_str = header_str(HEADER_METHOD);
    let method = Method::from_bytes(method_str.as_bytes()).unwrap_or(Method::POST);
    let query = header_str(HEADER_QUERY);
    let content_type = header_str("content-type");
    let accepts = header_str("accept");

    let body = match request.body() {
        InvokeBody::Raw(bytes) => Bytes::copy_from_slice(bytes),
        InvokeBody::Json(value) => Bytes::from(value.to_string()),
    };

    let server_req = TauriServerRequest {
        query,
        content_type,
        accepts,
        body,
    };
    let host: Arc<dyn HostActions> = Arc::new(TauriHost { app, window });
    let response = dispatch_server_fn(Arc::clone(&*state), host, method, &path, server_req).await;
    Ok(IpcResponse::new(response.into_ipc_frame()))
}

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
    let state = Arc::new(AppState::load(launch_target));

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            if is_standalone_installer && let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("Install Application — Linux App Manager");
                let _ = window.set_min_size(Some(LogicalSize::new(540.0, 480.0)));
                let _ = window.set_size(LogicalSize::new(680.0, 740.0));
                let _ = window.center();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![leptos_server_fn])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
