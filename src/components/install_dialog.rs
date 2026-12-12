//! Install dialog for local bundles and verified URL downloads.

use api_types::{
    AppInfo,
    BundleKind,
    InstallOptions,
    InstallPreview,
    InstallRequest,
    InstallSource,
    MAX_CATEGORY_LEN,
    STANDARD_CATEGORIES,
    sanitize_category,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::i18n::{
    Locale,
    category_label,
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
    categories: Vec<Box<str>>,
    mime_types: String,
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
            mime_types: join_list(&preview.mime_types),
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

    fn into_options(self, preview: &InstallPreview) -> InstallOptions {
        let mime_types = parse_list(&self.mime_types);

        InstallOptions {
            name: override_text(&self.name, Some(&preview.name)),
            version: override_text(&self.version, preview.version.as_deref()),
            generic_name: override_text(&self.generic_name, preview.generic_name.as_deref()),
            comment: override_text(&self.comment, preview.comment.as_deref()),
            executable: non_empty(&self.executable),
            icon_name: non_empty(&self.icon_name),
            icon_path: non_empty(&self.icon_path),
            categories: (self.categories != preview.categories).then_some(self.categories),
            mime_types: if mime_types == preview.mime_types {
                Vec::new()
            } else {
                mime_types
            },
            terminal: (self.terminal != preview.terminal).then_some(self.terminal),
            startup_wm_class: override_text(
                &self.startup_wm_class,
                preview.startup_wm_class.as_deref(),
            ),
            update_target: non_empty(&self.update_target),
        }
    }
}

/// Modal dialog that inspects and installs a bundle.
#[component]
pub fn InstallDialog(
    open: RwSignal<bool>,
    locale: ReadSignal<Locale>,
    apps: ReadSignal<Vec<AppInfo>>,
    set_apps: WriteSignal<Vec<AppInfo>>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let (mode, set_mode) = signal(InstallMode::File);
    let (file_path, set_file_path) = signal(Option::<String>::None);
    let (url, set_url) = signal(String::new());
    let (checksum, set_checksum) = signal(String::new());
    let (preview, set_preview) = signal(Option::<InstallPreview>::None);
    let (source, set_source) = signal(Option::<InstallSource>::None);
    let form = RwSignal::new(InstallForm::default());
    let cat_menu_open = RwSignal::new(false);
    let (busy, set_busy) = signal(false);
    let (local_error, set_local_error) = signal(Option::<String>::None);

    let clear_inspection = move || {
        set_preview.set(None);
        set_source.set(None);
        form.set(InstallForm::default());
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
        set_busy.set(true);
        spawn_local(async move {
            let request = InstallRequest {
                source: next_source.clone(),
                options: InstallOptions::default(),
            };
            match api::inspect_install(&request).await {
                Ok(found) => {
                    form.set(InstallForm::from_preview(&found));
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

    let install = move |_| {
        let Some(install_source) = source.get_untracked() else {
            return;
        };
        let Some(current_preview) = preview.get_untracked() else {
            return;
        };
        let options = form.get_untracked().into_options(&current_preview);
        set_busy.set(true);
        spawn_local(async move {
            let request = InstallRequest {
                source: install_source,
                options,
            };
            match api::install_app(&request).await {
                Ok(_) => {
                    match api::list_apps().await {
                        Ok(list) => set_apps.set(list),
                        Err(error) => set_error.set(Some(error)),
                    }
                    clear_inspection();
                    open.set(false);
                }
                Err(error) => set_local_error.set(Some(error)),
            }
            set_busy.set(false);
        });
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
        let mut standard: Vec<Box<str>> = STANDARD_CATEGORIES
            .iter()
            .map(|&cat| Box::from(cat))
            .collect();
        let mut extras: Vec<Box<str>> = Vec::new();
        for app in apps.get() {
            let source_cats = if app.desktop_categories.is_empty() {
                &app.categories
            } else {
                &app.desktop_categories
            };
            for cat in source_cats {
                if cat.as_ref() == "Other" {
                    continue;
                }
                if !standard
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(cat))
                    && !extras
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(cat))
                {
                    extras.push(cat.clone());
                }
            }
        }
        if let Some(current) = preview.get() {
            for cat in current.categories {
                if !standard
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&cat))
                    && !extras
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(&cat))
                {
                    extras.push(cat);
                }
            }
        }
        extras.sort_by_key(|cat| cat.to_ascii_lowercase());
        standard.extend(extras);
        standard
    });

    view! {
        <Show when=move || open.get()>
            <div
                class="modal-backdrop"
                on:click=move |_| {
                    cat_menu_open.set(false);
                    open.set(false);
                }
            >
                <div
                    class="modal"
                    on:click=move |event| {
                        event.stop_propagation();
                        cat_menu_open.set(false);
                    }
                >
                    <header class="modal-header">
                        <h2>{move || t(locale.get(), "install.title")}</h2>
                        <button class="icon-button" on:click=move |_| open.set(false)>
                            "×"
                        </button>
                    </header>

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
                                    preview_form(
                                        preview,
                                        locale,
                                        form,
                                        cat_menu_open,
                                        known_categories,
                                        managed_apps.get(),
                                        set_local_error,
                                    )
                                })
                        }}
                    </div>

                    <footer class="modal-actions">
                        <button on:click=move |_| {
                            open.set(false)
                        }>{move || t(locale.get(), "install.cancel")}</button>
                        <button
                            class="primary"
                            on:click=install
                            disabled=move || busy.get() || preview.get().is_none()
                        >
                            {move || t(locale.get(), "install.install")}
                        </button>
                    </footer>
                </div>
            </div>
        </Show>
    }
}

/// Unified preview header, bundle diagnostics, and editable install properties.
fn preview_form(
    preview: InstallPreview,
    locale: ReadSignal<Locale>,
    form: RwSignal<InstallForm>,
    cat_menu_open: RwSignal<bool>,
    known_categories: Memo<Vec<Box<str>>>,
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
                        form=form
                        menu_open=cat_menu_open
                        known_categories=known_categories
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.mimeTypes")}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || t(locale.get(), "install.mimeTypesPlaceholder")
                        prop:value=move || form.with(|f| f.mime_types.clone())
                        on:input=move |event| {
                            form.update(|f| f.mime_types = event_target_value(&event))
                        }
                    />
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

/// Tag picker for desktop categories: assigned chips plus a dropdown of unassigned
/// standard/existing categories ending with a sanitized custom category input.
#[component]
fn CategoryTagPicker(
    locale: ReadSignal<Locale>,
    form: RwSignal<InstallForm>,
    menu_open: RwSignal<bool>,
    known_categories: Memo<Vec<Box<str>>>,
) -> impl IntoView {
    let (custom_input, set_custom_input) = signal(String::new());

    let add_category = move |category: Box<str>| {
        form.update(|f| {
            if !f
                .categories
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&category))
            {
                f.categories.push(category);
            }
        });
    };

    let remove_category = move |target: Box<str>| {
        form.update(|f| {
            f.categories
                .retain(|existing| !existing.eq_ignore_ascii_case(&target));
        });
    };

    let submit_custom = move || {
        let raw = custom_input.get_untracked();
        let Some(clean) = sanitize_category(&raw) else {
            return;
        };
        add_category(clean);
        set_custom_input.set(String::new());
    };

    let unassigned = Memo::new(move |_| {
        let assigned = form.with(|f| f.categories.clone());
        known_categories
            .get()
            .into_iter()
            .filter(|candidate| {
                !assigned
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(candidate))
            })
            .collect::<Vec<_>>()
    });

    view! {
        <div class="tag-picker" on:click=|event| event.stop_propagation()>
            <div class="tag-list">
                <For each=move || form.with(|f| f.categories.clone()) key=|cat| cat.clone() let:cat>
                    {
                        let title = cat.to_string();
                        let label_cat = cat.clone();
                        let remove_cat = cat.clone();
                        view! {
                            <span class="tag" title=title>
                                <span>
                                    {move || category_label(locale.get(), &label_cat).to_owned()}
                                </span>
                                <button
                                    type="button"
                                    class="tag-remove"
                                    title=move || t(locale.get(), "install.removeCategory")
                                    on:click=move |_| remove_category(remove_cat.clone())
                                >
                                    "×"
                                </button>
                            </span>
                        }
                    }
                </For>

                <div class="tag-dropdown">
                    <button
                        type="button"
                        class="tag-add-btn"
                        aria-expanded=move || menu_open.get().to_string()
                        on:click=move |_| menu_open.update(|open| *open = !*open)
                    >
                        {move || t(locale.get(), "install.addCategory")}
                    </button>

                    <Show when=move || menu_open.get()>
                        <div class="tag-menu" role="listbox">
                            <div class="tag-options">
                                <For each=move || unassigned.get() key=|cat| cat.clone() let:cat>
                                    {
                                        let id_str = cat.to_string();
                                        let label_cat = cat.clone();
                                        let click_cat = cat.clone();
                                        view! {
                                            <button
                                                type="button"
                                                class="tag-option"
                                                role="option"
                                                on:click=move |_| add_category(click_cat.clone())
                                            >
                                                <span>
                                                    {move || {
                                                        category_label(locale.get(), &label_cat).to_owned()
                                                    }}
                                                </span>
                                                {move || {
                                                    let label = category_label(locale.get(), &id_str);
                                                    (label != id_str.as_str())
                                                        .then(|| {
                                                            view! {
                                                                <span class="tag-option-id mono muted">
                                                                    {id_str.clone()}
                                                                </span>
                                                            }
                                                        })
                                                }}
                                            </button>
                                        }
                                    }
                                </For>
                            </div>

                            <div class="tag-custom-row">
                                <input
                                    type="text"
                                    spellcheck="false"
                                    maxlength=MAX_CATEGORY_LEN
                                    placeholder=move || {
                                        t(locale.get(), "install.customCategoryPlaceholder")
                                    }
                                    prop:value=move || custom_input.get()
                                    on:input=move |event| {
                                        let filtered = filter_category_typing(
                                            &event_target_value(&event),
                                        );
                                        set_custom_input.set(filtered);
                                    }
                                    on:keydown=move |event| match event.key().as_str() {
                                        "Enter" => {
                                            event.prevent_default();
                                            submit_custom();
                                        }
                                        "Escape" => {
                                            event.stop_propagation();
                                            menu_open.set(false);
                                        }
                                        _ => {}
                                    }
                                />
                                <button
                                    type="button"
                                    disabled=move || {
                                        sanitize_category(&custom_input.get()).is_none()
                                    }
                                    on:click=move |_| submit_custom()
                                >
                                    {move || t(locale.get(), "install.addCustomCategory")}
                                </button>
                            </div>
                        </div>
                    </Show>
                </div>
            </div>
        </div>
    }
}

/// Filter disallowed characters while the user types a custom category.
fn filter_category_typing(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_CATEGORY_LEN));
    for ch in raw.chars() {
        if out.len() >= MAX_CATEGORY_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
            out.push(ch);
        }
    }
    out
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

fn join_list(items: &[Box<str>]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let total_len: usize =
        items.iter().map(|item| item.len()).sum::<usize>() + items.len().saturating_sub(1) * 2;
    let mut out = String::with_capacity(total_len);
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(item);
    }
    out
}

fn parse_list(input: &str) -> Vec<Box<str>> {
    input
        .split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(Box::from)
        .collect()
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
