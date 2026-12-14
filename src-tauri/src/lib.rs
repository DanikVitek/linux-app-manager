#[cfg(debug_assertions)]
use std::fs;
use std::path::Path;
use std::sync::Arc;

use api_types::PickedIcon;
use bytes::Bytes;
use http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN,
    CACHE_CONTROL,
    CONTENT_TYPE,
};
use http::{
    Method,
    Response as HttpResponse,
    StatusCode,
};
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
use linux_app_manager_ui::ssr;
use tauri::ipc::{
    InvokeBody,
    Request as IpcRequest,
    Response as IpcResponse,
};
use tauri::webview::PageLoadEvent;
use tauri::window::Color;
use tauri::{
    AppHandle,
    LogicalSize,
    Manager as _,
    State,
    Theme,
    WebviewWindow,
    WindowEvent,
};
use tauri_plugin_dialog::DialogExt as _;

const PROTOCOL_SCHEME: &str = "lam";
const LIGHT_BG: Color = Color(0xf4, 0xf5, 0xf7, 0xff);
const DARK_BG: Color = Color(0x14, 0x16, 0x1a, 0xff);

fn background_for_theme(theme: Theme) -> Color {
    match theme {
        Theme::Dark => DARK_BG,
        _ => LIGHT_BG,
    }
}

/// Bridges desktop-specific GUI actions (native file pickers and window management)
/// into Leptos server functions via [`HostActions`].
struct TauriHost {
    app: AppHandle,
    window_label: String,
}

impl TauriHost {
    fn window(&self) -> Result<WebviewWindow, Error> {
        self.app
            .get_webview_window(&self.window_label)
            .ok_or_else(|| Error::msg(format!("window '{}' not found", self.window_label)))
    }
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
        let preview = desktop::icons::data_url_sync(&path).map(Into::into);
        Ok(Some(PickedIcon {
            path: path.display().to_string().into(),
            preview,
        }))
    }

    fn close_current_window(&self) -> Result<(), Error> {
        self.window()?
            .close()
            .map_err(|err| Error::msg(err.to_string()))
    }

    fn open_main_window(&self) -> Result<(), Error> {
        let window = self.window()?;
        let map_err = |err: tauri::Error| Error::msg(err.to_string());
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
    let host: Arc<dyn HostActions> = Arc::new(TauriHost {
        app,
        window_label: window.label().to_owned(),
    });
    let response = dispatch_server_fn(Arc::clone(&*state), host, method, &path, server_req).await;
    Ok(IpcResponse::new(response.into_ipc_frame()))
}

fn mime_for_path(path: &str, fallback: &str) -> String {
    match Path::new(path).extension().and_then(|ext| ext.to_str()) {
        Some("wasm") => "application/wasm".to_owned(),
        Some("js" | "mjs") => "text/javascript; charset=utf-8".to_owned(),
        Some("css") => "text/css; charset=utf-8".to_owned(),
        Some("svg") => "image/svg+xml".to_owned(),
        Some("png") => "image/png".to_owned(),
        Some("html") => "text/html; charset=utf-8".to_owned(),
        _ if !fallback.is_empty() => fallback.to_owned(),
        _ => "application/octet-stream".to_owned(),
    }
}

fn sanitize_asset_path(raw: &str) -> Option<&str> {
    let trimmed = raw.trim_start_matches('/');
    if trimmed.contains("..") || trimmed.contains('\\') {
        return None;
    }
    Some(trimmed)
}

fn plain_response(status: StatusCode, message: impl Into<Vec<u8>>) -> HttpResponse<Vec<u8>> {
    HttpResponse::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(message.into())
        .unwrap_or_else(|_| HttpResponse::new(Vec::new()))
}

fn load_asset(app: &AppHandle, rel_path: &str) -> Option<(Vec<u8>, String)> {
    #[cfg(debug_assertions)]
    {
        let disk_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dist")
            .join(rel_path);
        if let Ok(bytes) = fs::read(&disk_path) {
            return Some((bytes, mime_for_path(rel_path, "")));
        }
    }
    let asset = app.asset_resolver().get(rel_path.to_owned())?;
    let mime = mime_for_path(rel_path, &asset.mime_type);
    Some((asset.bytes, mime))
}

async fn handle_protocol_request(
    app: AppHandle,
    webview_label: String,
    uri_path: String,
) -> HttpResponse<Vec<u8>> {
    let Some(rel_path) = sanitize_asset_path(&uri_path) else {
        return plain_response(StatusCode::BAD_REQUEST, b"invalid asset path");
    };

    if rel_path.is_empty() || rel_path == "index.html" {
        let Some((shell_bytes, _)) = load_asset(&app, "index.html") else {
            return plain_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                b"missing built index.html shell; run `trunk build` first",
            );
        };
        let shell_html = String::from_utf8_lossy(&shell_bytes);
        let state = Arc::clone(&*app.state::<Arc<AppState>>());
        let host: Arc<dyn HostActions> = Arc::new(TauriHost {
            app: app.clone(),
            window_label: webview_label,
        });
        let html = ssr::render_document(&shell_html, state, host).await;
        return HttpResponse::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/html; charset=utf-8")
            .header(CACHE_CONTROL, "no-store")
            .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(html.into_bytes())
            .unwrap_or_else(|err| {
                plain_response(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
            });
    }

    let Some((bytes, mime)) = load_asset(&app, rel_path) else {
        return plain_response(
            StatusCode::NOT_FOUND,
            format!("asset not found: {rel_path}"),
        );
    };
    HttpResponse::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(bytes)
        .unwrap_or_else(|err| plain_response(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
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

    let launch_target = cli::launch_install_target_from_env();
    let is_standalone_installer = launch_target.is_some();
    let state = Arc::new(AppState::load(launch_target));

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .register_asynchronous_uri_scheme_protocol(PROTOCOL_SCHEME, |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let webview_label = ctx.webview_label().to_owned();
            let uri_path = request.uri().path().to_owned();
            tauri::async_runtime::spawn(async move {
                let response = handle_protocol_request(app, webview_label, uri_path).await;
                responder.respond(response);
            });
        })
        .setup(move |app| {
            tauri::async_runtime::spawn(install::cleanup_staging());
            if let Some(window) = app.get_webview_window("main") {
                let theme = window.theme().unwrap_or(Theme::Light);
                let _ = window.set_background_color(Some(background_for_theme(theme)));
                if is_standalone_installer {
                    let _ = window.set_title("Install Application — Linux App Manager");
                    let _ = window.set_min_size(Some(LogicalSize::new(540.0, 480.0)));
                    let _ = window.set_size(LogicalSize::new(680.0, 740.0));
                    let _ = window.center();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::ThemeChanged(theme) = event {
                let color = background_for_theme(*theme);
                let _ = window.set_background_color(Some(color));
                if let Some(webview) = window.app_handle().get_webview_window(window.label()) {
                    let _ = webview.set_background_color(Some(color));
                }
            }
        })
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let window = webview.window();
                if !window.is_visible().unwrap_or(true) {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![leptos_server_fn])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::{
        mime_for_path,
        sanitize_asset_path,
    };

    #[test]
    fn sanitize_asset_path_strips_leading_slashes_and_rejects_traversal() {
        assert_eq!(sanitize_asset_path("/"), Some(""));
        assert_eq!(sanitize_asset_path("/index.html"), Some("index.html"));
        assert_eq!(sanitize_asset_path("/app_bg.wasm"), Some("app_bg.wasm"));
        assert_eq!(sanitize_asset_path("/../etc/passwd"), None);
        assert_eq!(sanitize_asset_path("..\\secret"), None);
    }

    #[test]
    fn mime_for_path_assigns_strict_web_asset_types() {
        assert_eq!(
            mime_for_path("app_bg.wasm", "application/octet-stream"),
            "application/wasm"
        );
        assert_eq!(
            mime_for_path("app.js", ""),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_for_path("styles.css", ""), "text/css; charset=utf-8");
        assert_eq!(mime_for_path("icon.svg", ""), "image/svg+xml");
        assert_eq!(mime_for_path("unknown.bin", "text/plain"), "text/plain");
    }
}
