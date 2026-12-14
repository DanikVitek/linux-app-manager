//! Install dialog for local bundles and verified URL downloads.

use std::sync::Arc;

use api_types::{
    AppInfo,
    BundleKind,
    Category,
    IndexSet,
    InstallOptions,
    InstallPreview,
    InstallRequest,
    InstallSource,
};
use leptos::either::Either;
use leptos::prelude::*;
use leptos::task::spawn_local;
use reactive_stores::Store;

use crate::components::category_picker::{
    CategoryTagPicker,
    collect_known_categories,
};
use crate::components::mime_picker::MimeTypeEditor;
use crate::format;
use crate::i18n::{
    self,
    DialogError,
};
use crate::server_fns::{
    self,
    AppsResource,
    error_message,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallMode {
    File,
    Url,
}

/// Editable install properties, pre-filled from the inspected bundle preview.
#[derive(Debug, Default, Store)]
struct InstallForm {
    name: String,
    version: String,
    generic_name: String,
    comment: String,
    executable: String,
    icon_path: String,
    icon_preview: Option<Arc<str>>,
    icon_name: String,
    categories: IndexSet<Category>,
    mime_types: IndexSet<Arc<str>>,
    terminal: bool,
    startup_wm_class: String,
    update_target: String,
}

impl InstallForm {
    fn from_preview(preview: &InstallPreview) -> Self {
        Self {
            name: preview.name.to_string(),
            version: preview.version.as_deref().unwrap_or_default().to_owned(),
            generic_name: preview
                .generic_name
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
            comment: preview.comment.as_deref().unwrap_or_default().to_owned(),
            executable: preview.executable.as_deref().unwrap_or_default().to_owned(),
            icon_path: String::new(),
            icon_preview: None,
            icon_name: String::new(),
            categories: preview.categories.clone(),
            mime_types: preview.mime_types.clone(),
            terminal: preview.terminal,
            startup_wm_class: preview
                .startup_wm_class
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
            update_target: preview
                .suggested_update_target
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn to_options(&self, preview: &InstallPreview) -> InstallOptions {
        InstallOptions {
            name: override_text(&self.name, Some(&preview.name)),
            version: override_text(&self.version, preview.version.as_deref()),
            generic_name: override_text(&self.generic_name, preview.generic_name.as_deref()),
            comment: override_text(&self.comment, preview.comment.as_deref()),
            executable: non_empty(&self.executable),
            icon_name: non_empty(&self.icon_name),
            icon_path: non_empty(&self.icon_path),
            categories: (self.categories != preview.categories).then(|| self.categories.clone()),
            mime_types: (self.mime_types != preview.mime_types).then(|| self.mime_types.clone()),
            terminal: (self.terminal != preview.terminal).then_some(self.terminal),
            startup_wm_class: override_text(
                &self.startup_wm_class,
                preview.startup_wm_class.as_deref(),
            ),
            update_target: non_empty(&self.update_target),
        }
    }
}

/// Modal dialog (or dedicated standalone window view) that inspects and installs a bundle.
#[component]
pub fn InstallDialog(
    open: RwSignal<bool>,
    apps: AppsResource,
    #[prop(optional)] initial_source: Option<Box<str>>,
    #[prop(optional)] standalone: bool,
    #[prop(optional)] on_open_library: Option<Callback<()>>,
) -> impl IntoView {
    let locale = i18n::use_locale();
    let mode = RwSignal::new(InstallMode::File);
    let file_path = RwSignal::new(initial_source.as_deref().map(str::to_owned));
    let url = RwSignal::new(String::new());
    let checksum = RwSignal::new(String::new());
    let preview = RwSignal::new(Option::<Arc<InstallPreview>>::None);
    let source = RwSignal::new(Option::<InstallSource>::None);
    let installed_app = RwSignal::new(Option::<Arc<AppInfo>>::None);
    let form = Store::new(InstallForm::default());
    let cat_menu_open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let local_error = RwSignal::new(Option::<DialogError>::None);

    let clear_inspection = move || {
        preview.set(None);
        source.set(None);
        installed_app.set(None);
        form.set(InstallForm::default());
        cat_menu_open.set(false);
        local_error.set(None);
    };

    let build_source = move || -> Result<InstallSource, DialogError> {
        match mode.get_untracked() {
            InstallMode::File => file_path
                .with_untracked(|path| path.as_deref().map(|p| InstallSource::File(p.into())))
                .ok_or(DialogError::Translated(|t| t.install.source_required)),
            InstallMode::Url => {
                let target_url = url.with_untracked(|u| u.trim().to_owned());
                if target_url.is_empty() {
                    return Err(DialogError::Translated(|t| t.install.source_required));
                }
                let sha256 = checksum.with_untracked(|c| Box::from(c.trim()));
                Ok(InstallSource::Url {
                    url: target_url.into(),
                    sha256,
                })
            }
        }
    };

    let run_inspect = move |next_source: InstallSource| {
        busy.set(true);
        installed_app.set(None);
        spawn_local(async move {
            let request = InstallRequest {
                source: next_source.clone(),
                options: InstallOptions::default(),
            };
            match server_fns::inspect_install(request).await {
                Ok(found) => {
                    form.set(InstallForm::from_preview(&found));
                    preview.set(Some(found));
                    source.set(Some(next_source));
                    local_error.set(None);
                }
                Err(error) => {
                    clear_inspection();
                    local_error.set(Some(DialogError::Message(error_message(&error))));
                }
            }
            busy.set(false);
        });
    };

    if let Some(initial) = initial_source {
        let pending = StoredValue::new(Some(initial));
        Effect::new(move |_| {
            if let Some(path) = pending.write_value().take() {
                run_inspect(InstallSource::File(path));
            }
        });
    }

    let pick_file = move |_| {
        spawn_local(async move {
            match server_fns::pick_bundle_file().await {
                Ok(Some(path)) => {
                    file_path.set(Some(path));
                    clear_inspection();
                }
                Ok(None) => {}
                Err(error) => local_error.set(Some(DialogError::Message(error_message(&error)))),
            }
        });
    };

    let inspect = move |_| {
        let next_source = match build_source() {
            Ok(source) => source,
            Err(error) => {
                local_error.set(Some(error));
                return;
            }
        };
        run_inspect(next_source);
    };

    let install = move |_| {
        let Some(install_source) = source.get_untracked() else {
            return;
        };
        let Some(options) = preview.with_untracked(|current| {
            current
                .as_deref()
                .map(|p| form.with_untracked(|f| f.to_options(p)))
        }) else {
            return;
        };
        busy.set(true);
        spawn_local(async move {
            let request = InstallRequest {
                source: install_source,
                options,
            };
            match server_fns::install_app(request).await {
                Ok(installed) => {
                    apps.update(|slot| {
                        if let Some(Ok(list)) = slot {
                            if let Some(existing) = list.iter_mut().find(|a| a.id == installed.id) {
                                *existing = Arc::clone(&installed);
                            } else {
                                list.push(Arc::clone(&installed));
                            }
                            list.sort_by_key(|a| a.name.to_lowercase());
                        }
                    });
                    apps.refetch();
                    if standalone {
                        installed_app.set(Some(installed));
                        local_error.set(None);
                    } else {
                        clear_inspection();
                        open.set(false);
                    }
                }
                Err(error) => local_error.set(Some(DialogError::Message(error_message(&error)))),
            }
            busy.set(false);
        });
    };

    let close_window = move || {
        spawn_local(async move {
            if let Err(error) = server_fns::close_current_window().await {
                local_error.set(Some(DialogError::Message(error_message(&error))));
            }
        });
    };

    let dismiss = move |_| {
        cat_menu_open.set(false);
        if standalone {
            close_window();
        } else {
            open.set(false);
        }
    };

    let switch_mode = move |next: InstallMode| {
        if mode.get_untracked() != next {
            mode.set(next);
            clear_inspection();
        }
    };

    let managed_apps = Memo::new(move |_| {
        apps.with(|state| {
            let list = state
                .as_ref()
                .and_then(|res| res.as_ref().ok())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            list.iter()
                .filter(|app| app.managed)
                .map(|app| (Arc::clone(&app.id), Arc::clone(&app.name)))
                .collect::<Vec<_>>()
        })
    });

    let known_categories = Memo::new(move |_| {
        preview.with(|current| {
            let extra = current.as_deref().map(|p| &p.categories);
            apps.with(|state| {
                let list = state
                    .as_ref()
                    .and_then(|res| res.as_ref().ok())
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                collect_known_categories(list, extra)
            })
        })
    });

    let render_panel = move || {
        view! {
            <header class="modal-header">
                <h2>{move || locale.get().t().install.title}</h2>
                {(!standalone)
                    .then(|| {
                        view! {
                            <button class="icon-button" on:click=dismiss>
                                "×"
                            </button>
                        }
                    })}
            </header>

            {move || {
                if let Some(installed) = installed_app.get() {
                    Either::Left(
                        view! {
                            <div class="modal-body">
                                <InstallComplete app=installed />
                            </div>
                            <footer class="modal-actions">
                                {on_open_library
                                    .map(|callback| {
                                        view! {
                                            <button on:click=move |_| {
                                                callback.run(())
                                            }>{move || locale.get().t().install.open_library}</button>
                                        }
                                    })} <button class="primary" on:click=move |_| close_window()>
                                    {move || locale.get().t().common.close}
                                </button>
                            </footer>
                        },
                    )
                } else {
                    Either::Right(
                        view! {
                            {(!standalone)
                                .then(|| {
                                    view! {
                                        <div class="tabs">
                                            <button
                                                class="tab"
                                                class:active=move || mode.get() == InstallMode::File
                                                on:click=move |_| switch_mode(InstallMode::File)
                                            >
                                                {move || locale.get().t().install.file}
                                            </button>
                                            <button
                                                class="tab"
                                                class:active=move || mode.get() == InstallMode::Url
                                                on:click=move |_| switch_mode(InstallMode::Url)
                                            >
                                                {move || locale.get().t().install.url}
                                            </button>
                                        </div>
                                    }
                                })}

                            <div class="modal-body">
                                {move || {
                                    if mode.get() == InstallMode::File {
                                        Either::Left(
                                            view! {
                                                <div class="source-row">
                                                    <button on:click=pick_file disabled=move || busy.get()>
                                                        {move || locale.get().t().install.choose_file}
                                                    </button>
                                                    <span class="path">
                                                        {move || {
                                                            file_path
                                                                .with(|path| match path {
                                                                    Some(path) => Either::Left(path.clone()),
                                                                    None => Either::Right(locale.get().t().install.no_file),
                                                                })
                                                        }}
                                                    </span>
                                                    <button on:click=inspect disabled=move || busy.get()>
                                                        {move || locale.get().t().install.inspect}
                                                    </button>
                                                </div>
                                            },
                                        )
                                    } else {
                                        Either::Right(
                                            view! {
                                                <div class="stack">
                                                    <input
                                                        type="text"
                                                        placeholder=move || {
                                                            locale.get().t().install.url_placeholder
                                                        }
                                                        prop:value=move || url.get()
                                                        on:input=move |event| {
                                                            url.set(event_target_value(&event));
                                                            if preview.with_untracked(Option::is_some) {
                                                                clear_inspection();
                                                            }
                                                        }
                                                    />
                                                    <div class="source-row">
                                                        <input
                                                            type="text"
                                                            spellcheck="false"
                                                            placeholder=move || {
                                                                locale.get().t().install.hash_placeholder
                                                            }
                                                            prop:value=move || checksum.get()
                                                            on:input=move |event| {
                                                                checksum.set(event_target_value(&event));
                                                                if preview.with_untracked(Option::is_some) {
                                                                    clear_inspection();
                                                                }
                                                            }
                                                        />
                                                        <button on:click=inspect disabled=move || busy.get()>
                                                            {move || locale.get().t().install.inspect}
                                                        </button>
                                                    </div>
                                                </div>
                                            },
                                        )
                                    }
                                }}
                                {move || {
                                    let current_locale = locale.get();
                                    local_error
                                        .with(|err| {
                                            err.as_ref()
                                                .map(|e| {
                                                    let text = match e {
                                                        DialogError::Translated(select) => {
                                                            Either::Left(select(current_locale.t()))
                                                        }
                                                        DialogError::Message(msg) => Either::Right(msg.clone()),
                                                    };
                                                    view! { <p class="inline-error">{text}</p> }
                                                })
                                        })
                                }}
                                {move || {
                                    busy.get()
                                        .then(|| {
                                            view! {
                                                <p class="muted">{move || locale.get().t().install.busy}</p>
                                            }
                                        })
                                }}
                                {move || {
                                    preview
                                        .get()
                                        .map(|preview| {
                                            view! {
                                                <PreviewForm
                                                    preview=preview
                                                    form=form
                                                    cat_menu_open=cat_menu_open
                                                    known_categories=known_categories
                                                    managed_apps=managed_apps
                                                    set_local_error=local_error.write_only()
                                                />
                                            }
                                        })
                                }}
                            </div>

                            <footer class="modal-actions">
                                <button on:click=dismiss>
                                    {move || locale.get().t().install.cancel}
                                </button>
                                <button
                                    class="primary"
                                    on:click=install
                                    disabled=move || busy.get() || preview.with(Option::is_none)
                                >
                                    {move || locale.get().t().install.install}
                                </button>
                            </footer>
                        },
                    )
                }
            }}
        }
    };

    if standalone {
        Either::Left(view! {
            <div
                class="standalone-installer"
                on:click=move |_| {
                    cat_menu_open.set(false);
                }
            >
                {render_panel()}
            </div>
        })
    } else {
        Either::Right(view! {
            <Show when=move || open.get()>
                <div class="modal-backdrop" on:click=dismiss>
                    <div
                        class="modal"
                        on:click=move |event| {
                            event.stop_propagation();
                            cat_menu_open.set(false);
                        }
                    >
                        {render_panel()}
                    </div>
                </div>
            </Show>
        })
    }
}

/// Completion summary shown in standalone installer mode after installation succeeds.
#[component]
fn InstallComplete(app: Arc<AppInfo>) -> impl IntoView {
    let locale = i18n::use_locale();
    let icon = app.icon.clone();
    let version = app.version.clone();
    let id = Arc::clone(&app.id);
    let desktop_file = app.desktop_file.clone();

    view! {
        <section class="install-complete">
            <div class="preview-head">
                <span class="preview-icon-box">
                    {match icon {
                        Some(src) => {
                            Either::Left(view! { <img class="preview-icon" src=src alt="" /> })
                        }
                        None => {
                            Either::Right(
                                view! {
                                    <span class="icon-placeholder">
                                        {format::initials(&app.name)}
                                    </span>
                                },
                            )
                        }
                    }}
                </span>
                <div class="preview-summary">
                    <div class="preview-title-row">
                        <span class="badge ok-badge">
                            {move || locale.get().t().install.complete_title}
                        </span>
                    </div>
                    <div class="preview-title-row">
                        <strong>{Arc::clone(&app.name)}</strong>
                        {version.map(|ver| view! { <span class="badge muted">{ver}</span> })}
                    </div>
                    <p class="muted">
                        <strong>{Arc::clone(&app.name)}</strong>
                        " "
                        {move || locale.get().t().install.complete_summary}
                    </p>
                </div>
            </div>

            <dl class="meta preview-meta">
                <dt>{move || locale.get().t().install.app_id}</dt>
                <dd class="mono">{id}</dd>
                {desktop_file
                    .map(|path| {
                        view! {
                            <dt>{move || locale.get().t().details.desktop_file}</dt>
                            <dd class="mono">{path}</dd>
                        }
                    })}
            </dl>
        </section>
    }
}

/// Unified preview header, bundle diagnostics, and editable install properties.
#[component]
fn PreviewForm(
    preview: Arc<InstallPreview>,
    form: Store<InstallForm>,
    cat_menu_open: RwSignal<bool>,
    known_categories: Memo<IndexSet<Category>>,
    managed_apps: Memo<Vec<(Arc<str>, Arc<str>)>>,
    set_local_error: WriteSignal<Option<DialogError>>,
) -> impl IntoView {
    let locale = i18n::use_locale();
    let desktop_file = preview.desktop_file.clone();
    let kind = preview.kind;
    let payload_size = preview.payload_size;

    let suggested_label = preview.suggested_update_target.as_ref().map(|target| {
        managed_apps.with_untracked(|apps| {
            apps.iter()
                .find(|(id, _)| id == target)
                .map(|(_, name)| Arc::clone(name))
                .unwrap_or_else(|| Arc::clone(target))
        })
    });

    let mut executables: Vec<Arc<str>> =
        Vec::with_capacity(preview.executable_candidates.len() + 1);
    if let Some(exec) = &preview.executable
        && !preview.executable_candidates.contains(exec)
    {
        executables.push(Arc::clone(exec));
    }
    executables.extend(preview.executable_candidates.iter().map(Arc::clone));

    view! {
        <section class="preview">
            <div class="preview-head">
                <span class="preview-icon-box">
                    {{
                        let preview = Arc::clone(&preview);
                        move || {
                            let icon = form.icon_preview().get().or_else(|| preview.icon.clone());
                            match icon {
                                Some(src) => {
                                    Either::Left(
                                        view! { <img class="preview-icon" src=src alt="" /> },
                                    )
                                }
                                None => {
                                    let initials = form
                                        .name()
                                        .with(|name| {
                                            let trimmed = name.trim();
                                            if trimmed.is_empty() {
                                                format::initials(&preview.name)
                                            } else {
                                                format::initials(trimmed)
                                            }
                                        });
                                    Either::Right(
                                        view! { <span class="icon-placeholder">{initials}</span> },
                                    )
                                }
                            }
                        }
                    }}
                </span>
                <div class="preview-summary">
                    <div class="preview-title-row">
                        <strong>
                            {{
                                let preview = Arc::clone(&preview);
                                move || {
                                    form.name()
                                        .with(|name| {
                                            let trimmed = name.trim();
                                            if trimmed.is_empty() {
                                                Either::Left(Arc::clone(&preview.name))
                                            } else {
                                                Either::Right(trimmed.to_owned())
                                            }
                                        })
                                }
                            }}
                        </strong>
                        {{
                            let preview = Arc::clone(&preview);
                            move || {
                                form.version()
                                    .with(|version| {
                                        let trimmed = version.trim();
                                        if trimmed.is_empty() {
                                            preview.version.clone().map(Either::Left)
                                        } else {
                                            Some(Either::Right(trimmed.to_owned()))
                                        }
                                    })
                                    .map(|v| view! { <span class="badge muted">{v}</span> })
                            }
                        }}
                        <span class="badge muted">{kind_label(kind)}</span>
                        <span class="badge muted">{format::bytes(payload_size)}</span>
                    </div>
                    {{
                        let preview = Arc::clone(&preview);
                        move || {
                            let subtitle = form
                                .comment()
                                .with(|comment| {
                                    let trimmed = comment.trim();
                                    (!trimmed.is_empty()).then(|| Either::Right(trimmed.to_owned()))
                                })
                                .or_else(|| {
                                    form.generic_name()
                                        .with(|generic| {
                                            let trimmed = generic.trim();
                                            (!trimmed.is_empty())
                                                .then(|| Either::Right(trimmed.to_owned()))
                                        })
                                })
                                .or_else(|| {
                                    preview
                                        .comment
                                        .clone()
                                        .or_else(|| preview.generic_name.clone())
                                        .map(Either::Left)
                                });
                            subtitle.map(|text| view! { <p class="muted">{text}</p> })
                        }
                    }}
                </div>
            </div>

            {desktop_file
                .map(|path| {
                    view! {
                        <dl class="meta preview-meta">
                            <dt>{move || locale.get().t().details.desktop_file}</dt>
                            <dd class="mono">{path}</dd>
                        </dl>
                    }
                })}

            {(!preview.warnings.is_empty())
                .then(|| {
                    view! {
                        <div class="warnings">
                            <h4>{move || locale.get().t().install.warnings}</h4>
                            <ul>
                                {preview
                                    .warnings
                                    .iter()
                                    .map(|warning| view! { <li>{Arc::clone(warning)}</li> })
                                    .collect_view()}
                            </ul>
                        </div>
                    }
                })}

            {suggested_label
                .map(|target_name| {
                    view! {
                        <div class="info-banner">
                            <span>{move || locale.get().t().install.suggested_update}</span>
                            " "
                            <strong>{target_name}</strong>
                        </div>
                    }
                })}

            <p class="form-hint muted">{move || locale.get().t().install.properties_hint}</p>

            <dl class="form-grid">
                <dt>{move || locale.get().t().install.name}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=Arc::clone(&preview.name)
                        prop:value=move || form.name().get()
                        on:input=move |event| {
                            form.name().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.version}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=preview.version.clone()
                        prop:value=move || form.version().get()
                        on:input=move |event| {
                            form.version().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.generic_name}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=move || locale.get().t().install.generic_name_placeholder
                        prop:value=move || form.generic_name().get()
                        on:input=move |event| {
                            form.generic_name().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.comment}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=move || locale.get().t().install.comment_placeholder
                        prop:value=move || form.comment().get()
                        on:input=move |event| {
                            form.comment().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.executable}</dt>
                <dd>
                    <select
                        prop:value=move || form.executable().get()
                        on:change=move |event| {
                            form.executable().set(event_target_value(&event));
                        }
                    >
                        {executables
                            .into_iter()
                            .map(|candidate| {
                                view! { <option value=candidate>{Arc::clone(&candidate)}</option> }
                            })
                            .collect_view()}
                    </select>
                </dd>

                <dt>{move || locale.get().t().install.icon_file}</dt>
                <dd class="field-row">
                    <button on:click=move |_| {
                        spawn_local(async move {
                            match server_fns::pick_icon_file().await {
                                Ok(Some(picked)) => {
                                    form.icon_path().set(String::from(picked.path));
                                    form.icon_preview().set(picked.preview);
                                    set_local_error.set(None);
                                }
                                Ok(None) => {}
                                Err(error) => {
                                    set_local_error
                                        .set(Some(DialogError::Message(error_message(&error))));
                                }
                            }
                        });
                    }>{move || locale.get().t().install.choose_icon}</button>
                    <span class="path">
                        {move || {
                            form.icon_path()
                                .with(|path| {
                                    if path.is_empty() {
                                        Either::Left(locale.get().t().install.no_file)
                                    } else {
                                        Either::Right(path.clone())
                                    }
                                })
                        }}
                    </span>
                    {move || {
                        form.icon_path()
                            .with(|path| !path.is_empty())
                            .then(|| {
                                view! {
                                    <button
                                        class="icon-button"
                                        title=move || locale.get().t().install.clear_icon
                                        on:click=move |_| {
                                            form.icon_path().update(String::clear);
                                            form.icon_preview().set(None);
                                        }
                                    >
                                        "×"
                                    </button>
                                }
                            })
                    }}
                </dd>

                <dt>{move || locale.get().t().install.icon_name}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || locale.get().t().install.icon_name_placeholder
                        prop:value=move || form.icon_name().get()
                        on:input=move |event| {
                            form.icon_name().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.categories}</dt>
                <dd>
                    <CategoryTagPicker
                        categories=form.categories()
                        menu_open=cat_menu_open
                        known_categories=known_categories
                    />
                </dd>

                <dt>{move || locale.get().t().install.mime_types}</dt>
                <dd>
                    <MimeTypeEditor mime_types=form.mime_types() />
                </dd>

                <dt>{move || locale.get().t().install.startup_wm_class}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || locale.get().t().install.startup_wm_class_placeholder
                        prop:value=move || form.startup_wm_class().get()
                        on:input=move |event| {
                            form.startup_wm_class().set(event_target_value(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.terminal}</dt>
                <dd class="check">
                    <input
                        type="checkbox"
                        prop:checked=move || form.terminal().get()
                        on:change=move |event| {
                            form.terminal().set(event_target_checked(&event));
                        }
                    />
                </dd>

                <dt>{move || locale.get().t().install.replace_existing}</dt>
                <dd>
                    <select
                        prop:value=move || form.update_target().get()
                        on:change=move |event| {
                            form.update_target().set(event_target_value(&event));
                        }
                    >
                        <option value="">
                            {move || locale.get().t().install.replace_placeholder}
                        </option>
                        {move || {
                            managed_apps
                                .with(|apps| {
                                    if apps.is_empty() {
                                        Either::Left(
                                            view! {
                                                <option disabled=true>
                                                    {move || locale.get().t().install.no_managed_apps}
                                                </option>
                                            },
                                        )
                                    } else {
                                        Either::Right(
                                            apps
                                                .iter()
                                                .map(|(id, name)| {
                                                    view! {
                                                        <option value=Arc::clone(id)>{Arc::clone(name)}</option>
                                                    }
                                                })
                                                .collect_view(),
                                        )
                                    }
                                })
                        }}
                    </select>
                </dd>
            </dl>
        </section>
    }
}

fn non_empty(value: &str) -> Option<Box<str>> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| Box::from(trimmed))
}

fn override_text(value: &str, detected: Option<&str>) -> Option<Box<str>> {
    let trimmed = value.trim();
    if trimmed.is_empty() || detected == Some(trimmed) {
        None
    } else {
        Some(Box::from(trimmed))
    }
}

fn kind_label(kind: BundleKind) -> &'static str {
    match kind {
        BundleKind::AppImage => "AppImage",
        BundleKind::TarGz => ".tar.gz",
        BundleKind::TarXz => ".tar.xz",
        BundleKind::TarZst => ".tar.zst",
        BundleKind::Zip => ".zip",
    }
}
