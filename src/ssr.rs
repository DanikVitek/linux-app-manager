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
use crate::i18n::Locale;

static INIT_EXECUTOR: Once = Once::new();

fn ensure_tokio_executor() {
    INIT_EXECUTOR.call_once(|| {
        let _ = any_spawner::Executor::init_tokio();
    });
}

/// Rendered SSR body HTML, resolved BCP-47 language tag, and inline hydration bootstrap script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedApp {
    pub lang: &'static str,
    pub body_html: String,
    pub hydration_script: String,
}

/// Render `<App/>` asynchronously in-process using the provided backend state and host actions.
pub async fn render_app(state: Arc<AppState>, host: Arc<dyn HostActions>) -> RenderedApp {
    ensure_tokio_executor();

    let lang = {
        let settings = state.settings();
        let system_locale = lam_backend::apps::system_locale();
        let tag = settings
            .locale
            .as_deref()
            .filter(|tag| !tag.is_empty())
            .unwrap_or(&system_locale);
        Locale::from_tag(tag).tag()
    };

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
        lang,
        body_html,
        hydration_script,
    }
}

fn replace_html_lang(html: &str, lang: &str) -> String {
    let Some(start) = html.find("<html") else {
        return html.to_owned();
    };
    let Some(rel_end) = html[start..].find('>') else {
        return html.to_owned();
    };
    let end = start + rel_end;
    let tag = &html[start..end];

    let mut out = String::with_capacity(html.len() + lang.len() + 8);
    out.push_str(&html[..start]);
    if let Some(attr_start) = tag.find("lang=\"") {
        let val_start = attr_start + "lang=\"".len();
        if let Some(val_rel_end) = tag[val_start..].find('"') {
            out.push_str(&tag[..val_start]);
            out.push_str(lang);
            out.push_str(&tag[val_start + val_rel_end..]);
        } else {
            out.push_str(tag);
        }
    } else {
        out.push_str(tag);
        out.push_str(" lang=\"");
        out.push_str(lang);
        out.push('"');
    }
    out.push_str(&html[end..]);
    out
}

/// Inject the SSR body HTML, `<html lang>`, and hydration data script into Trunk's built
/// `index.html` template.
///
/// The hydration script is inserted right before `</head>` so `__RESOLVED_RESOURCES` is populated
/// synchronously before Trunk's deferred `<script type="module">` initializes WASM hydration.
pub fn inject_into_shell(shell_html: &str, rendered: &RenderedApp) -> String {
    let with_lang = replace_html_lang(shell_html, rendered.lang);
    let script_tag = format!("<script>{}</script>", rendered.hydration_script);
    let with_head = if let Some(idx) = with_lang.find("</head>") {
        let mut out = String::with_capacity(with_lang.len() + script_tag.len());
        out.push_str(&with_lang[..idx]);
        out.push_str(&script_tag);
        out.push_str(&with_lang[idx..]);
        out
    } else {
        format!("{script_tag}{with_lang}")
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

    use api_types::{
        PickedIcon,
        Settings,
    };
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

    const INDEX_HTML: &str = include_str!("../index.html");

    const SAMPLE_SHELL: &str = r#"<!doctype html>
<html>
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
        assert!(
            doc.contains("<html lang=\"en-US\">") || doc.contains("<html lang=\"uk-UA\">"),
            "expected resolved BCP-47 lang on <html>"
        );
    }

    #[tokio::test]
    async fn render_document_sets_ukrainian_lang_on_real_index_html() {
        let settings = Settings {
            locale: Some(Box::from("uk-UA")),
            ..Default::default()
        };
        let state = Arc::new(AppState::from_settings(settings, None));
        let host: Arc<dyn HostActions> = Arc::new(NoopHost);

        let doc = render_document(INDEX_HTML, state, host).await;
        assert!(doc.contains("<html lang=\"uk-UA\">"));
        assert!(!doc.contains("<html>"));
    }

    #[tokio::test]
    async fn render_document_sets_english_lang_on_real_index_html() {
        let settings = Settings {
            locale: Some(Box::from("en-US")),
            ..Default::default()
        };
        let state = Arc::new(AppState::from_settings(settings, None));
        let host: Arc<dyn HostActions> = Arc::new(NoopHost);

        let doc = render_document(INDEX_HTML, state, host).await;
        assert!(doc.contains("<html lang=\"en-US\">"));
        assert!(!doc.contains("<html>"));
    }

    #[test]
    fn inject_into_shell_replaces_existing_html_lang_for_both_supported_locales() {
        let with_existing = "<!doctype html><html lang=\"en\"><head></head><body></body></html>";
        for lang in ["en-US", "uk-UA"] {
            let rendered = RenderedApp {
                lang,
                body_html: "<main></main>".to_owned(),
                hydration_script: String::new(),
            };
            let html = inject_into_shell(with_existing, &rendered);
            assert!(html.contains(&format!("<html lang=\"{lang}\">")));
            assert!(!html.contains("<html lang=\"en\">"));
        }
    }

    #[test]
    fn inject_into_shell_adds_lang_when_html_tag_has_none() {
        let rendered = RenderedApp {
            lang: "uk-UA",
            body_html: "<div></div>".to_owned(),
            hydration_script: String::new(),
        };
        let html = inject_into_shell(SAMPLE_SHELL, &rendered);
        assert!(html.contains("<html lang=\"uk-UA\">"));
        assert!(!html.contains("<html>"));
    }

    proptest! {
        #[test]
        fn inject_into_shell_places_hydration_script_in_head_and_body_exact(
            body in "[a-zA-Z0-9 <>=\"'/-]{1,80}",
            script in "[a-zA-Z0-9_=;\\[\\] ]{0,80}",
            use_uk in any::<bool>(),
        ) {
            let lang = if use_uk { "uk-UA" } else { "en-US" };
            let rendered = RenderedApp {
                lang,
                body_html: body.clone(),
                hydration_script: script.clone(),
            };
            let html = inject_into_shell(SAMPLE_SHELL, &rendered);
            let expected_lang = format!("<html lang=\"{lang}\">");
            let expected_script = format!("<script>{script}</script></head>");
            let expected_body = format!("<body>{body}</body>");
            prop_assert!(html.contains(&expected_lang));
            prop_assert!(html.contains(&expected_script));
            prop_assert!(html.contains(&expected_body));
        }
    }
}
