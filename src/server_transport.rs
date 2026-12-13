//! Custom `server_fn::Client` and `server_fn::Server` transport over Tauri v2 raw binary IPC.
//!
//! Client-side (`wasm32`) `#[server]` calls send raw binary CBOR bodies and lightweight metadata
//! headers through a single Tauri IPC command (`leptos_server_fn`), avoiding any open TCP port.
//! Server-side (`ssr`) dispatches incoming requests through `server_fn`'s `inventory` registry
//! with `AppState` and `HostActions` provided via Leptos reactive context.

use core::future::{
    Future,
    Ready,
};

use bytes::Bytes;
use futures::{
    Sink,
    Stream,
    sink,
    stream,
};
use http::Method;
use server_fn::client::Client;
use server_fn::error::{
    FromServerFnError,
    IntoAppError as _,
    ServerFnErrorErr,
};
use server_fn::request::ClientReq;
use server_fn::response::ClientRes;

/// Header name carrying the server function route path across Tauri IPC.
pub const HEADER_PATH: &str = "x-server-fn-path";
/// Header name carrying the HTTP method across Tauri IPC.
pub const HEADER_METHOD: &str = "x-server-fn-method";
/// Header name carrying the optional URL query string across Tauri IPC.
pub const HEADER_QUERY: &str = "x-server-fn-query";

/// Client-side request assembled by `server_fn` codecs and sent over Tauri IPC.
#[derive(Debug)]
#[cfg_attr(not(target_arch = "wasm32"), expect(dead_code))]
pub struct TauriClientRequest {
    path: String,
    method: Method,
    content_type: String,
    accepts: String,
    query: String,
    body: Bytes,
}

impl<E: FromServerFnError> ClientReq<E> for TauriClientRequest {
    type FormData = ();

    fn try_new_req_query(
        path: &str,
        content_type: &str,
        accepts: &str,
        query: &str,
        method: Method,
    ) -> Result<Self, E> {
        Ok(Self {
            path: path.to_owned(),
            method,
            content_type: content_type.to_owned(),
            accepts: accepts.to_owned(),
            query: query.to_owned(),
            body: Bytes::new(),
        })
    }

    fn try_new_req_text(
        path: &str,
        content_type: &str,
        accepts: &str,
        body: String,
        method: Method,
    ) -> Result<Self, E> {
        Ok(Self {
            path: path.to_owned(),
            method,
            content_type: content_type.to_owned(),
            accepts: accepts.to_owned(),
            query: String::new(),
            body: Bytes::from(body),
        })
    }

    fn try_new_req_bytes(
        path: &str,
        content_type: &str,
        accepts: &str,
        body: Bytes,
        method: Method,
    ) -> Result<Self, E> {
        Ok(Self {
            path: path.to_owned(),
            method,
            content_type: content_type.to_owned(),
            accepts: accepts.to_owned(),
            query: String::new(),
            body,
        })
    }

    fn try_new_req_form_data(
        _path: &str,
        _accepts: &str,
        _content_type: &str,
        _body: Self::FormData,
        _method: Method,
    ) -> Result<Self, E> {
        Err(
            ServerFnErrorErr::Request("form data is not supported over TauriClient".to_owned())
                .into_app_error(),
        )
    }

    fn try_new_req_multipart(
        _path: &str,
        _accepts: &str,
        _body: Self::FormData,
        _method: Method,
    ) -> Result<Self, E> {
        Err(
            ServerFnErrorErr::Request("multipart is not supported over TauriClient".to_owned())
                .into_app_error(),
        )
    }

    fn try_new_req_streaming(
        _path: &str,
        _accepts: &str,
        _content_type: &str,
        _body: impl Stream<Item = Bytes> + Send + 'static,
        _method: Method,
    ) -> Result<Self, E> {
        Err(ServerFnErrorErr::Request(
            "streaming requests are not supported over TauriClient".to_owned(),
        )
        .into_app_error())
    }
}

/// Client-side response unpacked from Tauri v2's binary IPC response frame.
#[derive(Debug)]
pub struct TauriClientResponse {
    status: u16,
    body: Bytes,
}

impl<E: FromServerFnError> ClientRes<E> for TauriClientResponse {
    async fn try_into_string(self) -> Result<String, E> {
        String::from_utf8(self.body.to_vec())
            .map_err(|err| ServerFnErrorErr::Deserialization(err.to_string()).into_app_error())
    }

    async fn try_into_bytes(self) -> Result<Bytes, E> {
        Ok(self.body)
    }

    fn try_into_stream(
        self,
    ) -> Result<impl Stream<Item = Result<Bytes, Bytes>> + Send + Sync + 'static, E> {
        Ok(stream::once(async move { Ok(self.body) }))
    }

    fn status(&self) -> u16 {
        self.status
    }

    fn status_text(&self) -> String {
        http::StatusCode::from_u16(self.status)
            .ok()
            .and_then(|code| code.canonical_reason())
            .unwrap_or("")
            .to_owned()
    }

    fn location(&self) -> String {
        String::new()
    }

    fn has_redirect(&self) -> bool {
        false
    }
}

/// Custom `server_fn::Client` backed by Tauri v2's raw binary IPC (`window.__TAURI__.core.invoke`).
pub struct TauriClient;

#[cfg(target_arch = "wasm32")]
mod wasm_ipc {
    use bytes::Bytes;
    use js_sys::{
        ArrayBuffer,
        Object,
        Reflect,
        Uint8Array,
    };
    use server_fn::error::{
        FromServerFnError,
        IntoAppError as _,
        ServerFnErrorErr,
    };
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::*;

    use super::{
        HEADER_METHOD,
        HEADER_PATH,
        HEADER_QUERY,
        TauriClientRequest,
        TauriClientResponse,
        decode_ipc_frame,
    };

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
        async fn invoke(command: &str, args: JsValue, options: JsValue)
        -> Result<JsValue, JsValue>;
    }

    pub async fn send<E: FromServerFnError>(
        req: TauriClientRequest,
    ) -> Result<TauriClientResponse, E> {
        let headers = Object::new();
        set_prop(&headers, HEADER_PATH, &req.path)?;
        set_prop(&headers, HEADER_METHOD, req.method.as_str())?;
        set_prop(&headers, "content-type", &req.content_type)?;
        set_prop(&headers, "accept", &req.accepts)?;
        if !req.query.is_empty() {
            set_prop(&headers, HEADER_QUERY, &req.query)?;
        }

        let options = Object::new();
        Reflect::set(&options, &JsValue::from_str("headers"), &headers)
            .map_err(|err| ServerFnErrorErr::Request(js_error(err)).into_app_error())?;

        let payload = Uint8Array::from(req.body.as_ref());
        let raw = invoke("leptos_server_fn", payload.into(), options.into())
            .await
            .map_err(|err| ServerFnErrorErr::Request(js_error(err)).into_app_error())?;

        let bytes = extract_response_bytes(raw)?;
        let Some((status, payload)) = decode_ipc_frame(&bytes) else {
            return Err(ServerFnErrorErr::Response(
                "truncated Tauri IPC server_fn response frame".to_owned(),
            )
            .into_app_error());
        };
        let body = Bytes::copy_from_slice(payload);
        Ok(TauriClientResponse { status, body })
    }

    fn set_prop<E: FromServerFnError>(target: &Object, key: &str, value: &str) -> Result<(), E> {
        Reflect::set(target, &JsValue::from_str(key), &JsValue::from_str(value))
            .map(|_| ())
            .map_err(|err| ServerFnErrorErr::Request(js_error(err)).into_app_error())
    }

    fn extract_response_bytes<E: FromServerFnError>(value: JsValue) -> Result<Vec<u8>, E> {
        if let Some(buf) = value.dyn_ref::<ArrayBuffer>() {
            return Ok(Uint8Array::new(buf).to_vec());
        }
        if let Some(arr) = value.dyn_ref::<Uint8Array>() {
            return Ok(arr.to_vec());
        }
        Err(
            ServerFnErrorErr::Response(format!("unexpected Tauri IPC response type: {value:?}"))
                .into_app_error(),
        )
    }

    fn js_error(value: JsValue) -> String {
        if let Some(message) = value.as_string() {
            return message;
        }
        if let Some(error) = value.dyn_ref::<js_sys::Error>() {
            return String::from(error.message());
        }
        if let Ok(message) = Reflect::get(&value, &JsValue::from_str("message"))
            && let Some(text) = message.as_string()
        {
            return text;
        }
        format!("{value:?}")
    }
}

impl<Error, InputStreamError, OutputStreamError> Client<Error, InputStreamError, OutputStreamError>
    for TauriClient
where
    Error: FromServerFnError,
    InputStreamError: FromServerFnError,
    OutputStreamError: FromServerFnError,
{
    type Request = TauriClientRequest;
    type Response = TauriClientResponse;

    fn send(req: Self::Request) -> impl Future<Output = Result<Self::Response, Error>> + Send {
        #[cfg(target_arch = "wasm32")]
        {
            send_wrapper::SendWrapper::new(wasm_ipc::send::<Error>(req))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = req;
            async {
                Err(ServerFnErrorErr::Request(
                    "TauriClient is only available in the webview".to_owned(),
                )
                .into_app_error())
            }
        }
    }

    #[allow(clippy::type_complexity)]
    async fn open_websocket(
        _path: &str,
    ) -> Result<
        (
            impl Stream<Item = Result<Bytes, Bytes>> + Send + 'static,
            impl Sink<Bytes> + Send + 'static,
        ),
        Error,
    > {
        Err::<
            (
                stream::Once<Ready<Result<Bytes, Bytes>>>,
                sink::Drain<Bytes>,
            ),
            Error,
        >(
            ServerFnErrorErr::Request("websockets are not supported over TauriClient".into())
                .into_app_error(),
        )
    }

    fn spawn(future: impl Future<Output = ()> + Send + 'static) {
        leptos::task::spawn_local(future);
    }
}

/// Encode `(status, body)` into the binary Tauri IPC frame (`[status_be_u16, ...body]`).
pub fn encode_ipc_frame(status: u16, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(2 + body.len());
    frame.extend_from_slice(&status.to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Decode a binary Tauri IPC response frame (`[status_be_u16, ...body]`).
pub fn decode_ipc_frame(frame: &[u8]) -> Option<(u16, &[u8])> {
    let (header, body) = frame.split_at_checked(2)?;
    let status = u16::from_be_bytes([header[0], header[1]]);
    Some((status, body))
}

#[cfg(feature = "ssr")]
mod ssr_server {
    use std::borrow::Cow;
    use std::sync::{
        Arc,
        LazyLock,
    };

    use hashbrown::HashMap;
    use lam_backend::{
        AppState,
        HostActions,
    };
    use leptos::prelude::{
        Owner,
        ScopedFuture,
        provide_context,
    };
    use server_fn::ServerFnTraitObj;
    use server_fn::request::Req;
    use server_fn::response::{
        Res,
        TryRes,
    };
    use server_fn::server::Server;

    use super::*;

    /// Server-side request unpacked from a Tauri IPC call.
    #[derive(Debug)]
    pub struct TauriServerRequest {
        pub query: String,
        pub content_type: String,
        pub accepts: String,
        pub body: Bytes,
    }

    impl<Error, InputStreamError, OutputStreamError> Req<Error, InputStreamError, OutputStreamError>
        for TauriServerRequest
    where
        Error: FromServerFnError + Send,
        InputStreamError: FromServerFnError + Send,
        OutputStreamError: FromServerFnError + Send,
    {
        type WebsocketResponse = TauriServerResponse;

        fn as_query(&self) -> Option<&str> {
            (!self.query.is_empty()).then_some(self.query.as_str())
        }

        fn to_content_type(&self) -> Option<Cow<'_, str>> {
            (!self.content_type.is_empty()).then_some(Cow::Borrowed(self.content_type.as_str()))
        }

        fn accepts(&self) -> Option<Cow<'_, str>> {
            (!self.accepts.is_empty()).then_some(Cow::Borrowed(self.accepts.as_str()))
        }

        fn referer(&self) -> Option<Cow<'_, str>> {
            None
        }

        async fn try_into_bytes(self) -> Result<Bytes, Error> {
            Ok(self.body)
        }

        async fn try_into_string(self) -> Result<String, Error> {
            String::from_utf8(self.body.to_vec())
                .map_err(|err| ServerFnErrorErr::Deserialization(err.to_string()).into_app_error())
        }

        fn try_into_stream(
            self,
        ) -> Result<impl Stream<Item = Result<Bytes, Bytes>> + Send + 'static, Error> {
            Ok(stream::once(async move { Ok(self.body) }))
        }

        async fn try_into_websocket(
            self,
        ) -> Result<
            (
                impl Stream<Item = Result<Bytes, Bytes>> + Send + 'static,
                impl Sink<Bytes> + Send + 'static,
                Self::WebsocketResponse,
            ),
            Error,
        > {
            Err::<
                (
                    stream::Once<Ready<Result<Bytes, Bytes>>>,
                    sink::Drain<Bytes>,
                    TauriServerResponse,
                ),
                Error,
            >(
                ServerFnErrorErr::Response("websockets are not supported over TauriServer".into())
                    .into_app_error(),
            )
        }
    }

    /// Server-side response returned by `TauriServer` and framed over Tauri binary IPC.
    #[derive(Debug)]
    pub struct TauriServerResponse {
        pub status: u16,
        pub content_type: String,
        pub body: Bytes,
    }

    impl TauriServerResponse {
        /// Pack this response into the binary Tauri IPC frame (`[status_be_u16, ...body]`).
        pub fn into_ipc_frame(self) -> Vec<u8> {
            encode_ipc_frame(self.status, &self.body)
        }
    }

    impl<E: FromServerFnError> TryRes<E> for TauriServerResponse {
        fn try_from_string(content_type: &str, data: String) -> Result<Self, E> {
            Ok(Self {
                status: 200,
                content_type: content_type.to_owned(),
                body: Bytes::from(data),
            })
        }

        fn try_from_bytes(content_type: &str, data: Bytes) -> Result<Self, E> {
            Ok(Self {
                status: 200,
                content_type: content_type.to_owned(),
                body: data,
            })
        }

        fn try_from_stream(
            _content_type: &str,
            _data: impl Stream<Item = Result<Bytes, Bytes>> + Send + 'static,
        ) -> Result<Self, E> {
            Err(ServerFnErrorErr::Response(
                "streaming responses are not supported over TauriServer".to_owned(),
            )
            .into_app_error())
        }
    }

    impl Res for TauriServerResponse {
        fn error_response(_path: &str, err: Bytes) -> Self {
            Self {
                status: 500,
                content_type: "text/plain".to_owned(),
                body: err,
            }
        }

        fn content_type(&mut self, content_type: &str) {
            self.content_type.clear();
            self.content_type.push_str(content_type);
        }

        fn redirect(&mut self, _path: &str) {}
    }

    /// Custom `server_fn::Server` backend executed in-process inside the Tauri host.
    pub struct TauriServer;

    impl<Error, InputStreamError, OutputStreamError>
        Server<Error, InputStreamError, OutputStreamError> for TauriServer
    where
        Error: FromServerFnError + Send + Sync,
        InputStreamError: FromServerFnError + Send + Sync,
        OutputStreamError: FromServerFnError + Send + Sync,
    {
        type Request = TauriServerRequest;
        type Response = TauriServerResponse;

        fn spawn(future: impl Future<Output = ()> + Send + 'static) -> Result<(), Error> {
            tokio::spawn(future);
            Ok(())
        }
    }

    type HandlerMap =
        HashMap<&'static str, Vec<ServerFnTraitObj<TauriServerRequest, TauriServerResponse>>>;

    static SERVER_FN_MAP: LazyLock<HandlerMap> = LazyLock::new(|| {
        let mut map: HandlerMap = HashMap::new();
        for obj in
            server_fn::inventory::iter::<ServerFnTraitObj<TauriServerRequest, TauriServerResponse>>
        {
            map.entry(obj.path()).or_default().push(obj.clone());
        }
        map
    });

    /// Number of registered server functions discovered via `inventory`.
    pub fn registered_server_fn_count() -> usize {
        SERVER_FN_MAP.values().map(Vec::len).sum()
    }

    /// Dispatch a single server function request inside a Leptos reactive `Owner`
    /// carrying `AppState` and `HostActions`.
    pub async fn dispatch_server_fn(
        state: Arc<AppState>,
        host: Arc<dyn HostActions>,
        method: Method,
        path: &str,
        request: TauriServerRequest,
    ) -> TauriServerResponse {
        let Some(handler) = SERVER_FN_MAP
            .get(path)
            .and_then(|entries| entries.iter().find(|entry| entry.method() == method))
        else {
            return TauriServerResponse {
                status: 404,
                content_type: "text/plain".to_owned(),
                body: Bytes::from(format!("unknown server function: {path}")),
            };
        };

        let owner = Owner::new();
        owner.with(|| {
            provide_context(state);
            provide_context(host);
        });
        owner
            .with(|| ScopedFuture::new(handler.handler(request)))
            .await
    }
}

#[cfg(feature = "ssr")]
pub use ssr_server::{
    TauriServer,
    TauriServerRequest,
    TauriServerResponse,
    dispatch_server_fn,
    registered_server_fn_count,
};

#[cfg(not(feature = "ssr"))]
/// Stub server type used only for type-level reference when compiling without `ssr`.
pub struct TauriServer;

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{
        decode_ipc_frame,
        encode_ipc_frame,
    };

    proptest! {
        #[test]
        fn ipc_frame_roundtrips_status_and_body(status in any::<u16>(), body in prop::collection::vec(any::<u8>(), 0..512)) {
            let encoded = encode_ipc_frame(status, &body);
            prop_assert_eq!(encoded.len(), 2 + body.len());
            let decoded = decode_ipc_frame(&encoded);
            prop_assert_eq!(decoded, Some((status, body.as_slice())));
        }

        #[test]
        fn ipc_frame_rejects_short_inputs(short in prop::collection::vec(any::<u8>(), 0..2)) {
            prop_assert_eq!(decode_ipc_frame(&short), None);
        }
    }

    #[cfg(feature = "ssr")]
    mod ssr_tests {
        use std::sync::Arc;

        use api_types::{
            LocationEntry,
            LocationKind,
            PickedIcon,
        };
        use bytes::Bytes;
        use http::Method;
        use lam_backend::{
            AppState,
            Error as BackendError,
            HostActions,
            Result as BackendResult,
        };
        use server_fn::ServerFn as _;

        use crate::server_fns::{
            BootData,
            CloseCurrentWindow,
            GetBootData,
            GetLocations,
        };
        use crate::server_transport::{
            TauriServerRequest,
            decode_ipc_frame,
            dispatch_server_fn,
            registered_server_fn_count,
        };

        struct StubHost {
            close_error: Option<&'static str>,
        }

        impl HostActions for StubHost {
            fn pick_bundle_file(&self) -> BackendResult<Option<String>> {
                Ok(None)
            }

            fn pick_icon_file(&self) -> BackendResult<Option<PickedIcon>> {
                Ok(None)
            }

            fn close_current_window(&self) -> BackendResult<()> {
                match self.close_error {
                    Some(msg) => Err(BackendError::Other(Box::from(msg))),
                    None => Ok(()),
                }
            }

            fn open_main_window(&self) -> BackendResult<()> {
                Ok(())
            }
        }

        fn cbor_request<T: serde::Serialize>(value: &T) -> TauriServerRequest {
            let mut buf = Vec::new();
            ciborium::into_writer(value, &mut buf).expect("serialize CBOR request");
            TauriServerRequest {
                query: String::new(),
                content_type: "application/cbor".to_owned(),
                accepts: "application/cbor".to_owned(),
                body: Bytes::from(buf),
            }
        }

        #[test]
        fn all_server_fns_registered_in_inventory() {
            assert_eq!(registered_server_fn_count(), 16);
        }

        #[tokio::test]
        async fn dispatch_unknown_path_returns_404() {
            let state = Arc::new(AppState::load(None));
            let host: Arc<dyn HostActions> = Arc::new(StubHost { close_error: None });
            let req = TauriServerRequest {
                query: String::new(),
                content_type: "application/cbor".to_owned(),
                accepts: "application/cbor".to_owned(),
                body: Bytes::new(),
            };
            let res = dispatch_server_fn(state, host, Method::POST, "/api/missing", req).await;
            assert_eq!(res.status, 404);
        }

        #[tokio::test]
        async fn dispatch_get_boot_data_cbor_roundtrip() {
            let target = Some(Box::from("/tmp/example.AppImage"));
            let state = Arc::new(AppState::load(target.clone()));
            let host: Arc<dyn HostActions> = Arc::new(StubHost { close_error: None });
            let req = cbor_request(&GetBootData {});
            let res = dispatch_server_fn(state, host, Method::POST, GetBootData::PATH, req).await;
            assert_eq!(res.status, 200);
            let decoded: BootData =
                ciborium::from_reader(res.body.as_ref()).expect("decode BootData CBOR");
            assert_eq!(decoded.launch_install_target, target);
        }

        #[tokio::test]
        async fn dispatch_get_locations_cbor_roundtrip() {
            let state = Arc::new(AppState::load(None));
            let host: Arc<dyn HostActions> = Arc::new(StubHost { close_error: None });
            let req = cbor_request(&GetLocations {});
            let res = dispatch_server_fn(state, host, Method::POST, GetLocations::PATH, req).await;
            assert_eq!(res.status, 200);
            let decoded: Vec<LocationEntry> =
                ciborium::from_reader(res.body.as_ref()).expect("decode locations CBOR");
            assert_eq!(
                decoded.iter().map(|entry| entry.kind).collect::<Vec<_>>(),
                vec![
                    LocationKind::Applications,
                    LocationKind::Binaries,
                    LocationKind::Icons,
                ]
            );
        }

        #[tokio::test]
        async fn dispatch_host_error_propagates_500() {
            let state = Arc::new(AppState::load(None));
            let host: Arc<dyn HostActions> = Arc::new(StubHost {
                close_error: Some("window handle unavailable"),
            });
            let req = cbor_request(&CloseCurrentWindow {});
            let res =
                dispatch_server_fn(state, host, Method::POST, CloseCurrentWindow::PATH, req).await;
            assert_eq!(res.status, 500);
            let frame = res.into_ipc_frame();
            let (status, body) = decode_ipc_frame(&frame).expect("valid IPC frame");
            assert_eq!(status, 500);
            assert!(
                String::from_utf8_lossy(body).contains("window handle unavailable"),
                "unexpected error body: {:?}",
                String::from_utf8_lossy(body)
            );
        }
    }
}
