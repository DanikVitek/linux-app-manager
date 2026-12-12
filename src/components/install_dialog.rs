//! Install dialog for local bundles and verified URL downloads.

use api_types::{
    AppInfo,
    BundleKind,
    IndexSet,
    InstallOptions,
    InstallPreview,
    InstallRequest,
    InstallSource,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::category_picker::{
    CategoryTagPicker,
    collect_known_categories,
};
use crate::components::mime_picker::MimeTypeEditor;
use crate::i18n::{
    Locale,
    t,
};
use crate::{
    api,
    format,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallMode {
    File,
    Url,
}

/// Editable install properties, pre-filled from the inspected bundle preview.
#[derive(Debug, Clone, Default)]
struct InstallForm {
    name: String,
    version: String,
    generic_name: String,
    comment: String,
    executable: String,
    icon_path: String,
    icon_preview: Option<Box<str>>,
    icon_name: String,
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

    fn into_options(
        self,
        preview: &InstallPreview,
        categories: IndexSet<Box<str>>,
        mime_types: IndexSet<Box<str>>,
    ) -> InstallOptions {
        InstallOptions {
            name: override_text(&self.name, Some(&preview.name)),
            version: override_text(&self.version, preview.version.as_deref()),
            generic_name: override_text(&self.generic_name, preview.generic_name.as_deref()),
            comment: override_text(&self.comment, preview.comment.as_deref()),
            executable: non_empty(&self.executable),
            icon_name: non_empty(&self.icon_name),
            icon_path: non_empty(&self.icon_path),
            categories: (categories != preview.categories).then_some(categories),
            mime_types: (mime_types != preview.mime_types).then_some(mime_types),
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
    locale: ReadSignal<Locale>,
    apps: RwSignal<Vec<AppInfo>>,
    reload_apps: Callback<()>,
    #[prop(optional)] initial_source: Option<Box<str>>,
    #[prop(optional)] standalone: bool,
    #[prop(optional)] on_open_library: Option<Callback<()>>,
) -> impl IntoView {
    let (mode, set_mode) = signal(InstallMode::File);
    let (file_path, set_file_path) = signal(initial_source.as_deref().map(str::to_owned));
    let (url, set_url) = signal(String::new());
    let (checksum, set_checksum) = signal(String::new());
    let (preview, set_preview) = signal(Option::<InstallPreview>::None);
    let (source, set_source) = signal(Option::<InstallSource>::None);
    let (installed_app, set_installed_app) = signal(Option::<AppInfo>::None);
    let form = RwSignal::new(InstallForm::default());
    let categories = RwSignal::new(IndexSet::<Box<str>>::new());
    let mime_types = RwSignal::new(IndexSet::<Box<str>>::new());
    let cat_menu_open = RwSignal::new(false);
    let (busy, set_busy) = signal(false);
    let (local_error, set_local_error) = signal(Option::<String>::None);

    let clear_inspection = move || {
        set_preview.set(None);
        set_source.set(None);
        set_installed_app.set(None);
        form.set(InstallForm::default());
        categories.set(IndexSet::new());
        mime_types.set(IndexSet::new());
        cat_menu_open.set(false);
        set_local_error.set(None);
    };

    let build_source = move || -> Result<InstallSource, String> {
        match mode.get_untracked() {
            InstallMode::File => file_path
                .get_untracked()
                .map(|path| InstallSource::File(path.into()))
                .ok_or_else(|| t(locale.get_untracked(), "install.sourceRequired").to_owned()),
            InstallMode::Url => {
                let url = url.get_untracked().trim().to_owned();
                let sha256 = checksum.get_untracked().trim().to_owned();
                if url.is_empty() {
                    return Err(t(locale.get_untracked(), "install.sourceRequired").to_owned());
                }
                Ok(InstallSource::Url {
                    url: url.into(),
                    sha256: sha256.into(),
                })
            }
        }
    };

    let run_inspect = move |next_source: InstallSource| {
        set_busy.set(true);
        set_installed_app.set(None);
        spawn_local(async move {
            let request = InstallRequest {
                source: next_source.clone(),
                options: InstallOptions::default(),
            };
            match api::inspect_install(&request).await {
                Ok(found) => {
                    form.set(InstallForm::from_preview(&found));
                    categories.set(found.categories.clone());
                    mime_types.set(found.mime_types.clone());
                    set_preview.set(Some(found));
                    set_source.set(Some(next_source));
                    set_local_error.set(None);
                }
                Err(error) => {
                    clear_inspection();
                    set_local_error.set(Some(error));
                }
            }
            set_busy.set(false);
        });
    };

    if let Some(initial) = initial_source {
        run_inspect(InstallSource::File(initial));
    }

    let pick_file = move |_| {
        spawn_local(async move {
            match api::pick_bundle_file().await {
                Ok(Some(path)) => {
                    set_file_path.set(Some(path));
                    clear_inspection();
                }
                Ok(None) => {}
                Err(error) => set_local_error.set(Some(error)),
            }
        });
    };

    let inspect = move |_| {
        let next_source = match build_source() {
            Ok(source) => source,
            Err(error) => {
                set_local_error.set(Some(error));
                return;
            }
        };
        run_inspect(next_source);
    };

    let install = move |_| {
        let Some(install_source) = source.get_untracked() else {
            return;
        };
        let Some(current_preview) = preview.get_untracked() else {
            return;
        };
        let options = form.get_untracked().into_options(
            &current_preview,
            categories.get_untracked(),
            mime_types.get_untracked(),
        );
        set_busy.set(true);
        spawn_local(async move {
            let request = InstallRequest {
                source: install_source,
                options,
            };
            match api::install_app(&request).await {
                Ok(installed) => {
                    apps.update(|list| {
                        if let Some(existing) = list.iter_mut().find(|a| a.id == installed.id) {
                            *existing = installed.clone();
                        } else {
                            list.push(installed.clone());
                        }
                        list.sort_by_key(|a| a.name.to_lowercase());
                    });
                    reload_apps.run(());
                    if standalone {
                        set_installed_app.set(Some(installed));
                        set_local_error.set(None);
                    } else {
                        clear_inspection();
                        open.set(false);
                    }
                }
                Err(error) => set_local_error.set(Some(error)),
            }
            set_busy.set(false);
        });
    };

    let close_window = move || {
        spawn_local(async move {
            if let Err(error) = api::close_current_window().await {
                set_local_error.set(Some(error));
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
            set_mode.set(next);
            clear_inspection();
        }
    };

    let managed_apps = Memo::new(move |_| {
        apps.get()
            .into_iter()
            .filter(|app| app.managed)
            .map(|app| (app.id, app.name))
            .collect::<Vec<_>>()
    });

    let known_categories = Memo::new(move |_| {
        let extra = preview
            .get()
            .map(|current| current.categories)
            .unwrap_or_default();
        collect_known_categories(&apps.get(), &extra)
    });

    let render_panel = move || {
        view! {
            <header class="modal-header">
                <h2>{move || t(locale.get(), "install.title")}</h2>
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
                    view! {
                        <div class="modal-body">
                            <InstallComplete app=installed locale=locale />
                        </div>
                        <footer class="modal-actions">
                            {on_open_library
                                .map(|callback| {
                                    view! {
                                        <button on:click=move |_| {
                                            callback.run(())
                                        }>{move || t(locale.get(), "install.openLibrary")}</button>
                                    }
                                })} <button class="primary" on:click=move |_| close_window()>
                                {move || t(locale.get(), "common.close")}
                            </button>
                        </footer>
                    }
                        .into_any()
                } else {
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
                                            {move || t(locale.get(), "install.file")}
                                        </button>
                                        <button
                                            class="tab"
                                            class:active=move || mode.get() == InstallMode::Url
                                            on:click=move |_| switch_mode(InstallMode::Url)
                                        >
                                            {move || t(locale.get(), "install.url")}
                                        </button>
                                    </div>
                                }
                            })}

                        <div class="modal-body">
                            {move || {
                                if mode.get() == InstallMode::File {
                                    view! {
                                        <div class="source-row">
                                            <button on:click=pick_file disabled=move || busy.get()>
                                                {move || t(locale.get(), "install.chooseFile")}
                                            </button>
                                            <span class="path">
                                                {move || {
                                                    file_path
                                                        .get()
                                                        .unwrap_or_else(|| {
                                                            t(locale.get(), "install.noFile").to_owned()
                                                        })
                                                }}
                                            </span>
                                            <button on:click=inspect disabled=move || busy.get()>
                                                {move || t(locale.get(), "install.inspect")}
                                            </button>
                                        </div>
                                    }
                                        .into_any()
                                } else {
                                    view! {
                                        <div class="stack">
                                            <input
                                                type="text"
                                                placeholder=move || {
                                                    t(locale.get(), "install.urlPlaceholder")
                                                }
                                                prop:value=move || url.get()
                                                on:input=move |event| {
                                                    set_url.set(event_target_value(&event));
                                                    if preview.get_untracked().is_some() {
                                                        clear_inspection();
                                                    }
                                                }
                                            />
                                            <div class="source-row">
                                                <input
                                                    type="text"
                                                    spellcheck="false"
                                                    placeholder=move || {
                                                        t(locale.get(), "install.hashPlaceholder")
                                                    }
                                                    prop:value=move || checksum.get()
                                                    on:input=move |event| {
                                                        set_checksum.set(event_target_value(&event));
                                                        if preview.get_untracked().is_some() {
                                                            clear_inspection();
                                                        }
                                                    }
                                                />
                                                <button on:click=inspect disabled=move || busy.get()>
                                                    {move || t(locale.get(), "install.inspect")}
                                                </button>
                                            </div>
                                        </div>
                                    }
                                        .into_any()
                                }
                            }}
                            {move || {
                                local_error
                                    .get()
                                    .map(|message| view! { <p class="inline-error">{message}</p> })
                            }}
                            {move || {
                                busy.get()
                                    .then(|| {
                                        view! {
                                            <p class="muted">
                                                {move || t(locale.get(), "install.busy")}
                                            </p>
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
                                                locale=locale
                                                form=form
                                                categories=categories
                                                mime_types=mime_types
                                                cat_menu_open=cat_menu_open
                                                known_categories=known_categories
                                                managed_apps=managed_apps.get()
                                                set_local_error=set_local_error
                                            />
                                        }
                                    })
                            }}
                        </div>

                        <footer class="modal-actions">
                            <button on:click=dismiss>
                                {move || t(locale.get(), "install.cancel")}
                            </button>
                            <button
                                class="primary"
                                on:click=install
                                disabled=move || busy.get() || preview.get().is_none()
                            >
                                {move || t(locale.get(), "install.install")}
                            </button>
                        </footer>
                    }
                        .into_any()
                }
            }}
        }
    };

    if standalone {
        view! {
            <div
                class="standalone-installer"
                on:click=move |_| {
                    cat_menu_open.set(false);
                }
            >
                {render_panel()}
            </div>
        }
        .into_any()
    } else {
        view! {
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
        }
        .into_any()
    }
}

/// Completion summary shown in standalone installer mode after installation succeeds.
#[component]
fn InstallComplete(app: AppInfo, locale: ReadSignal<Locale>) -> impl IntoView {
    let initials = format::initials(&app.name);
    let icon = app.icon;
    let name = app.name;
    let version = app.version;
    let id = app.id;
    let desktop_file = app.desktop_file;

    view! {
        <section class="install-complete">
            <div class="preview-head">
                <span class="preview-icon-box">
                    {match icon {
                        Some(src) => {
                            view! { <img class="preview-icon" src=src.to_string() alt="" /> }
                                .into_any()
                        }
                        None => {
                            view! { <span class="icon-placeholder">{initials}</span> }.into_any()
                        }
                    }}
                </span>
                <div class="preview-summary">
                    <div class="preview-title-row">
                        <span class="badge ok-badge">
                            {move || t(locale.get(), "install.completeTitle")}
                        </span>
                    </div>
                    <div class="preview-title-row">
                        <strong>{name.to_string()}</strong>
                        {version
                            .map(|ver| {
                                view! { <span class="badge muted">{ver.to_string()}</span> }
                            })}
                    </div>
                    <p class="muted">
                        <strong>{name.to_string()}</strong>
                        " "
                        {move || t(locale.get(), "install.completeSummary")}
                    </p>
                </div>
            </div>

            <dl class="meta preview-meta">
                <dt>{move || t(locale.get(), "install.appId")}</dt>
                <dd class="mono">{id.to_string()}</dd>
                {desktop_file
                    .map(|path| {
                        view! {
                            <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                            <dd class="mono">{path.to_string()}</dd>
                        }
                    })}
            </dl>
        </section>
    }
}

/// Unified preview header, bundle diagnostics, and editable install properties.
#[component]
fn PreviewForm(
    preview: InstallPreview,
    locale: ReadSignal<Locale>,
    form: RwSignal<InstallForm>,
    categories: RwSignal<IndexSet<Box<str>>>,
    mime_types: RwSignal<IndexSet<Box<str>>>,
    cat_menu_open: RwSignal<bool>,
    known_categories: Memo<IndexSet<Box<str>>>,
    managed_apps: Vec<(Box<str>, Box<str>)>,
    set_local_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let detected_name = preview.name.clone();
    let detected_version = preview.version.clone();
    let detected_comment = preview.comment.clone();
    let detected_generic_name = preview.generic_name.clone();
    let bundled_icon = preview.icon.clone();
    let desktop_file = preview.desktop_file.clone();
    let kind = preview.kind;
    let payload_size = preview.payload_size;
    let warnings = preview.warnings.clone();

    let suggested_label = preview.suggested_update_target.as_ref().map(|target| {
        managed_apps
            .iter()
            .find(|(id, _)| id == target)
            .map(|(_, name)| name.to_string())
            .unwrap_or_else(|| target.to_string())
    });

    let mut executables: Vec<Box<str>> =
        Vec::with_capacity(preview.executable_candidates.len() + 1);
    if let Some(exec) = &preview.executable
        && !preview.executable_candidates.contains(exec)
    {
        executables.push(exec.clone());
    }
    executables.extend(preview.executable_candidates.iter().cloned());

    let head_name = detected_name.clone();
    let head_version = detected_version.clone();
    let head_comment = detected_comment.clone();
    let head_generic_name = detected_generic_name.clone();
    let head_icon_name = detected_name.clone();

    let name_placeholder = detected_name.to_string();
    let version_placeholder = detected_version.as_deref().unwrap_or_default().to_owned();

    view! {
        <section class="preview">
            <div class="preview-head">
                <span class="preview-icon-box">
                    {move || {
                        let icon = form
                            .with(|f| f.icon_preview.clone())
                            .or_else(|| bundled_icon.clone());
                        match icon {
                            Some(src) => {
                                view! { <img class="preview-icon" src=src.to_string() alt="" /> }
                                    .into_any()
                            }
                            None => {
                                let effective = form
                                    .with(|f| {
                                        let trimmed = f.name.trim();
                                        if trimmed.is_empty() {
                                            head_icon_name.to_string()
                                        } else {
                                            trimmed.to_owned()
                                        }
                                    });
                                view! {
                                    <span class="icon-placeholder">
                                        {format::initials(&effective)}
                                    </span>
                                }
                                    .into_any()
                            }
                        }
                    }}
                </span>
                <div class="preview-summary">
                    <div class="preview-title-row">
                        <strong>
                            {move || {
                                form.with(|f| {
                                    let trimmed = f.name.trim();
                                    if trimmed.is_empty() {
                                        head_name.to_string()
                                    } else {
                                        trimmed.to_owned()
                                    }
                                })
                            }}
                        </strong>
                        {move || {
                            let version = form
                                .with(|f| {
                                    let trimmed = f.version.trim();
                                    if trimmed.is_empty() {
                                        head_version.as_deref().map(str::to_owned)
                                    } else {
                                        Some(trimmed.to_owned())
                                    }
                                });
                            version.map(|v| view! { <span class="badge muted">{v}</span> })
                        }}
                        <span class="badge muted">{kind_label(kind)}</span>
                        <span class="badge muted">{format::bytes(payload_size)}</span>
                    </div>
                    {move || {
                        let subtitle = form
                            .with(|f| {
                                let comment = f.comment.trim();
                                if !comment.is_empty() {
                                    return Some(comment.to_owned());
                                }
                                let generic = f.generic_name.trim();
                                if !generic.is_empty() {
                                    return Some(generic.to_owned());
                                }
                                head_comment
                                    .as_deref()
                                    .or(head_generic_name.as_deref())
                                    .map(str::to_owned)
                            });
                        subtitle.map(|text| view! { <p class="muted">{text}</p> })
                    }}
                </div>
            </div>

            {desktop_file
                .map(|path| {
                    view! {
                        <dl class="meta preview-meta">
                            <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                            <dd class="mono">{path.to_string()}</dd>
                        </dl>
                    }
                })}

            {(!warnings.is_empty())
                .then(|| {
                    view! {
                        <div class="warnings">
                            <h4>{move || t(locale.get(), "install.warnings")}</h4>
                            <ul>
                                {warnings
                                    .iter()
                                    .map(|warning| view! { <li>{warning.to_string()}</li> })
                                    .collect_view()}
                            </ul>
                        </div>
                    }
                })}

            {suggested_label
                .map(|target_name| {
                    view! {
                        <div class="info-banner">
                            <span>{move || t(locale.get(), "install.suggestedUpdate")}</span>
                            " "
                            <strong>{target_name}</strong>
                        </div>
                    }
                })}

            <p class="form-hint muted">{move || t(locale.get(), "install.propertiesHint")}</p>

            <dl class="form-grid">
                <dt>{move || t(locale.get(), "install.name")}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=name_placeholder
                        prop:value=move || form.with(|f| f.name.clone())
                        on:input=move |event| {
                            form.update(|f| f.name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.version")}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=version_placeholder
                        prop:value=move || form.with(|f| f.version.clone())
                        on:input=move |event| {
                            form.update(|f| f.version = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.genericName")}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=move || t(locale.get(), "install.genericNamePlaceholder")
                        prop:value=move || form.with(|f| f.generic_name.clone())
                        on:input=move |event| {
                            form.update(|f| f.generic_name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.comment")}</dt>
                <dd>
                    <input
                        type="text"
                        placeholder=move || t(locale.get(), "install.commentPlaceholder")
                        prop:value=move || form.with(|f| f.comment.clone())
                        on:input=move |event| {
                            form.update(|f| f.comment = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.executable")}</dt>
                <dd>
                    <select
                        prop:value=move || form.with(|f| f.executable.clone())
                        on:change=move |event| {
                            form.update(|f| f.executable = event_target_value(&event))
                        }
                    >
                        {executables
                            .iter()
                            .map(|candidate| {
                                view! {
                                    <option value=candidate
                                        .to_string()>{candidate.to_string()}</option>
                                }
                            })
                            .collect_view()}
                    </select>
                </dd>

                <dt>{move || t(locale.get(), "install.iconFile")}</dt>
                <dd class="field-row">
                    <button on:click=move |_| {
                        spawn_local(async move {
                            match api::pick_icon_file().await {
                                Ok(Some(picked)) => {
                                    form.update(|f| {
                                        f.icon_path = picked.path.to_string();
                                        f.icon_preview = picked.preview;
                                    });
                                    set_local_error.set(None);
                                }
                                Ok(None) => {}
                                Err(error) => set_local_error.set(Some(error)),
                            }
                        });
                    }>{move || t(locale.get(), "install.chooseIcon")}</button>
                    <span class="path">
                        {move || {
                            form.with(|f| {
                                if f.icon_path.is_empty() {
                                    t(locale.get(), "install.noFile").to_owned()
                                } else {
                                    f.icon_path.clone()
                                }
                            })
                        }}
                    </span>
                    {move || {
                        form.with(|f| !f.icon_path.is_empty())
                            .then(|| {
                                view! {
                                    <button
                                        class="icon-button"
                                        title=move || t(locale.get(), "install.clearIcon")
                                        on:click=move |_| {
                                            form.update(|f| {
                                                f.icon_path.clear();
                                                f.icon_preview = None;
                                            });
                                        }
                                    >
                                        "×"
                                    </button>
                                }
                            })
                    }}
                </dd>

                <dt>{move || t(locale.get(), "install.iconName")}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || t(locale.get(), "install.iconNamePlaceholder")
                        prop:value=move || form.with(|f| f.icon_name.clone())
                        on:input=move |event| {
                            form.update(|f| f.icon_name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.categories")}</dt>
                <dd>
                    <CategoryTagPicker
                        locale=locale
                        categories=categories
                        menu_open=cat_menu_open
                        known_categories=known_categories
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.mimeTypes")}</dt>
                <dd>
                    <MimeTypeEditor locale=locale mime_types=mime_types />
                </dd>

                <dt>{move || t(locale.get(), "install.startupWmClass")}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || t(locale.get(), "install.startupWmClassPlaceholder")
                        prop:value=move || form.with(|f| f.startup_wm_class.clone())
                        on:input=move |event| {
                            form.update(|f| f.startup_wm_class = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.terminal")}</dt>
                <dd class="check">
                    <input
                        type="checkbox"
                        prop:checked=move || form.with(|f| f.terminal)
                        on:change=move |event| {
                            form.update(|f| f.terminal = event_target_checked(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.replaceExisting")}</dt>
                <dd>
                    <select
                        prop:value=move || form.with(|f| f.update_target.clone())
                        on:change=move |event| {
                            form.update(|f| f.update_target = event_target_value(&event))
                        }
                    >
                        <option value="">
                            {move || t(locale.get(), "install.replacePlaceholder")}
                        </option>
                        {if managed_apps.is_empty() {
                            view! {
                                <option disabled=true>
                                    {move || t(locale.get(), "install.noManagedApps")}
                                </option>
                            }
                                .into_any()
                        } else {
                            managed_apps
                                .iter()
                                .map(|(id, name)| {
                                    view! {
                                        <option value=id.to_string()>{name.to_string()}</option>
                                    }
                                })
                                .collect_view()
                                .into_any()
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
