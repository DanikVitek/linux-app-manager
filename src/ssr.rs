//! Server-side rendering (SSR) entry point for the desktop webview.
//!
//! Renders `<App/>` in-process inside a Leptos [`Owner`] backed by [`SsrSharedContext`],
//! resolving initial resources directly against [`AppState`] and [`HostActions`], and injects
//! both the rendered markup and the serialized hydration payload into Trunk's built `index.html`
//! shell so the webview hydrates synchronously with zero initial IPC roundtrips.

use std::sync::{
    Arc,
    Once,
};

use futures::StreamExt as _;
use hydration_context::{
    SharedContext,
    SsrSharedContext,
};
use lam_backend::{
    AppState,
    HostActions,
};
use leptos::prelude::*;

use crate::app::App;

static INIT_EXECUTOR: Once = Once::new();

fn ensure_tokio_executor() {
    INIT_EXECUTOR.call_once(|| {
        let _ = any_spawner::Executor::init_tokio();
    });
}

/// Rendered SSR body HTML and the inline JS hydration bootstrap script for `<head>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedApp {
    pub body_html: String,
    pub hydration_script: String,
}

/// Render `<App/>` asynchronously in-process using the provided backend state and host actions.
pub async fn render_app(state: Arc<AppState>, host: Arc<dyn HostActions>) -> RenderedApp {
    ensure_tokio_executor();

    let shared_context = Arc::new(SsrSharedContext::new());
    let owner = Owner::new_root(Some(
        Arc::clone(&shared_context) as Arc<dyn SharedContext + Send + Sync>
    ));

    let body_html = owner
        .with(|| {
            provide_context(state);
            provide_context(host);
            let stream = App().into_view().to_html_stream_in_order();
            ScopedFuture::new(async move { stream.collect::<String>().await })
        })
        .await;

    let hydration_script = match shared_context.pending_data() {
        Some(stream) => {
            owner
                .with(|| ScopedFuture::new(async move { stream.collect::<String>().await }))
                .await
        }
        None => String::new(),
    };

    owner.cleanup();

    RenderedApp {
        body_html,
        hydration_script,
    }
}

/// Inject the SSR body HTML and hydration data script into Trunk's built `index.html` template.
///
/// The hydration script is inserted right before `</head>` so `__RESOLVED_RESOURCES` is populated
/// synchronously before Trunk's deferred `<script type="module">` initializes WASM hydration.
pub fn inject_into_shell(shell_html: &str, rendered: &RenderedApp) -> String {
    let script_tag = format!("<script>{}</script>", rendered.hydration_script);
    let with_head = if let Some(idx) = shell_html.find("</head>") {
        let mut out = String::with_capacity(shell_html.len() + script_tag.len());
        out.push_str(&shell_html[..idx]);
        out.push_str(&script_tag);
        out.push_str(&shell_html[idx..]);
        out
    } else {
        format!("{script_tag}{shell_html}")
    };

    if let Some(idx) = with_head.find("<body></body>") {
        let mut out = String::with_capacity(with_head.len() + rendered.body_html.len());
        out.push_str(&with_head[..idx]);
        out.push_str("<body>");
        out.push_str(&rendered.body_html);
        out.push_str("</body>");
        out.push_str(&with_head[idx + "<body></body>".len()..]);
        out
    } else if let Some(idx) = with_head.find("<body>") {
        let insert_at = idx + "<body>".len();
        let mut out = String::with_capacity(with_head.len() + rendered.body_html.len());
        out.push_str(&with_head[..insert_at]);
        out.push_str(&rendered.body_html);
        out.push_str(&with_head[insert_at..]);
        out
    } else {
        format!("{with_head}{}", rendered.body_html)
    }
}

/// Render `<App/>` and assemble a complete SSR + hydration HTML document from `shell_html`.
pub async fn render_document(
    shell_html: &str,
    state: Arc<AppState>,
    host: Arc<dyn HostActions>,
) -> String {
    let rendered = render_app(state, host).await;
    inject_into_shell(shell_html, &rendered)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use api_types::PickedIcon;
    use lam_backend::{
        AppState,
        HostActions,
        Result as BackendResult,
    };
    use proptest::prelude::*;

    use super::{
        RenderedApp,
        inject_into_shell,
        render_app,
        render_document,
    };

    struct NoopHost;

    impl HostActions for NoopHost {
        fn pick_bundle_file(&self) -> BackendResult<Option<String>> {
            Ok(None)
        }

        fn pick_icon_file(&self) -> BackendResult<Option<PickedIcon>> {
            Ok(None)
        }

        fn close_current_window(&self) -> BackendResult<()> {
            Ok(())
        }

        fn open_main_window(&self) -> BackendResult<()> {
            Ok(())
        }
    }

    const SAMPLE_SHELL: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Linux App Manager</title>
    <script type="module">import init from '/app.js'; await init();</script>
  </head>
  <body></body>
</html>"#;

    #[tokio::test]
    async fn render_app_resolves_main_shell_and_hydration_data() {
        let state = Arc::new(AppState::load(None));
        let host: Arc<dyn HostActions> = Arc::new(NoopHost);

        let rendered = render_app(state, host).await;
        assert!(
            rendered.body_html.contains("class=\"shell\""),
            "expected resolved main shell markup, got: {}",
            &rendered.body_html[..rendered.body_html.len().min(300)]
        );
        assert!(
            !rendered.body_html.contains("boot-screen"),
            "SSR should resolve past the boot-screen fallback"
        );
        assert!(
            rendered.hydration_script.contains("__RESOLVED_RESOURCES"),
            "expected serialized hydration resources in script"
        );
    }

    #[tokio::test]
    async fn render_app_with_launch_target_renders_standalone_installer() {
        let state = Arc::new(AppState::load(Some(Box::from("/tmp/sample.AppImage"))));
        let host: Arc<dyn HostActions> = Arc::new(NoopHost);

        let rendered = render_app(state, host).await;
        assert!(
            rendered.body_html.contains("class=\"standalone-shell\""),
            "expected standalone installer shell markup, got: {}",
            &rendered.body_html[..rendered.body_html.len().min(300)]
        );
    }

    #[tokio::test]
    async fn render_document_injects_script_before_head_close_and_body_without_padding() {
        let state = Arc::new(AppState::load(None));
        let host: Arc<dyn HostActions> = Arc::new(NoopHost);

        let doc = render_document(SAMPLE_SHELL, state, host).await;
        let script_pos = doc
            .find("<script>__RESOLVED_RESOURCES")
            .expect("hydration script tag present");
        let head_close = doc.find("</head>").expect("closing head tag present");
        assert!(script_pos < head_close);
        assert!(doc.contains("<body><"));
        assert!(!doc.contains("<body></body>"));
    }

    proptest! {
        #[test]
        fn inject_into_shell_places_hydration_script_in_head_and_body_exact(
            body in "[a-zA-Z0-9 <>=\"'/-]{1,80}",
            script in "[a-zA-Z0-9_=;\\[\\] ]{0,80}",
        ) {
            let rendered = RenderedApp {
                body_html: body.clone(),
                hydration_script: script.clone(),
            };
            let html = inject_into_shell(SAMPLE_SHELL, &rendered);
            let expected_script = format!("<script>{script}</script></head>");
            let expected_body = format!("<body>{body}</body>");
            prop_assert!(html.contains(&expected_script));
            prop_assert!(html.contains(&expected_body));
        }
    }
}
