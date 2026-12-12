//! Install dialog for local bundles and verified URL downloads.

use api_types::{
    AppInfo,
    BundleKind,
    InstallOptions,
    InstallPreview,
    InstallRequest,
    InstallSource,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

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

/// Manual overrides for bundle properties.
#[derive(Debug, Clone, Default)]
struct InstallForm {
    name: String,
    version: String,
    generic_name: String,
    comment: String,
    icon_path: String,
    icon_name: String,
    categories: String,
    mime_types: String,
    terminal: bool,
    startup_wm_class: String,
    update_target: String,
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
    let (chosen_executable, set_chosen_executable) = signal(Option::<String>::None);
    let (form, set_form) = signal(InstallForm::default());
    let (icon_path, set_icon_path) = signal(Option::<String>::None);
    let (busy, set_busy) = signal(false);
    let (local_error, set_local_error) = signal(Option::<String>::None);

    let build_source = move || -> Result<InstallSource, String> {
        match mode.get_untracked() {
            InstallMode::File => file_path
                .get_untracked()
                .map(|p| InstallSource::File(p.into()))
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
                    set_local_error.set(None);
                }
                Ok(None) => {}
                Err(error) => set_local_error.set(Some(error)),
            }
        });
    };


    let inspect = move |_| {
        let source = match build_source() {
            Ok(source) => source,
            Err(error) => {
                set_local_error.set(Some(error));
                return;
            }
        };
        set_busy.set(true);
        spawn_local(async move {
            let request = InstallRequest {
                source: source.clone(),
                options: InstallOptions::default(),
            };
            match api::inspect_install(&request).await {
                Ok(found) => {
                    set_chosen_executable
                        .set(found.executable.clone().map(|s| s.to_string()));
                    set_preview.set(Some(found));
                    set_source.set(Some(source));
                    set_local_error.set(None);
                }
                Err(error) => {
                    set_preview.set(None);
                    set_source.set(None);
                    set_local_error.set(Some(error));
                }
            }
            set_busy.set(false);
        });
    };

    let install = move |_| {
        let Some(source) = source.get_untracked() else {
            return;
        };
        let form = form.get_untracked();
        let update_target = if form.update_target.is_empty() {
            None
        } else {
            Some(form.update_target.clone())
        };
        let options = InstallOptions {
            name: if form.name.is_empty() {
                None
            } else {
                Some(form.name.into())
            },
            version: if form.version.is_empty() {
                None
            } else {
                Some(form.version.into())
            },
            generic_name: if form.generic_name.is_empty() {
                None
            } else {
                Some(form.generic_name.into())
            },
            comment: if form.comment.is_empty() {
                None
            } else {
                Some(form.comment.into())
            },
            executable: chosen_executable
                .get_untracked()
                .map(|s| s.into()),
            icon_name: if form.icon_name.is_empty() {
                None
            } else {
                Some(form.icon_name.into())
            },
            icon_path: if form.icon_path.is_empty() {
                None
            } else {
                Some(form.icon_path.into())
            },
            categories: if form.categories.is_empty() {
                Vec::new()
            } else {
                form.categories
                    .split(',')
                    .map(|s| s.trim().to_owned().into_boxed_str())
                    .collect()
            },
            mime_types: if form.mime_types.is_empty() {
                Vec::new()
            } else {
                form.mime_types
                    .split(',')
                    .map(|s| s.trim().to_owned().into_boxed_str())
                    .collect()
            },
            terminal: if form.terminal { Some(true) } else { None },
            startup_wm_class: if form.startup_wm_class.is_empty() {
                None
            } else {
                Some(form.startup_wm_class.into())
            },
            update_target: update_target.map(|s| s.into()),
            ..Default::default()
        };
        set_busy.set(true);
        spawn_local(async move {
            let request = InstallRequest { source, options };
            match api::install_app(&request).await {
                Ok(_) => {
                    match api::list_apps().await {
                        Ok(list) => set_apps.set(list),
                        Err(error) => set_error.set(Some(error)),
                    }
                    set_preview.set(None);
                    set_source.set(None);
                    set_local_error.set(None);
                    open.set(false);
                }
                Err(error) => set_local_error.set(Some(error)),
            }
            set_busy.set(false);
        });
    };

    let switch_mode = move |next: InstallMode| {
        set_mode.set(next);
        set_preview.set(None);
        set_source.set(None);
        set_local_error.set(None);
    };

    let update_target_options = Memo::new(move |_| {
        let mut targets: Vec<(String, String)> = Vec::new();
        for app in apps.get() {
            targets.push((app.id.to_string(), app.name.to_string()));
        }
        targets
    });

    let has_suggested = Memo::new(move |_| {
        preview.get().as_ref().and_then(|p| p.suggested_update_target.clone()).is_some()
    });

    view! {
        <Show when=move || open.get()>
            <div class="modal-backdrop" on:click=move |_| open.set(false)>
                <div class="modal" on:click=|event| event.stop_propagation()>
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
                                    <div class="field-row">
                                        <button on:click=pick_file>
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
                                    </div>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="stack">
                                        <input
                                            type="text"
                                            placeholder=move || t(
                                                locale.get(),
                                                "install.urlPlaceholder",
                                            )
                                            prop:value=move || url.get()
                                            on:input=move |event| {
                                                set_url.set(event_target_value(&event))
                                            }
                                        />
                                        <input
                                            type="text"
                                            spellcheck="false"
                                            placeholder=move || t(
                                                locale.get(),
                                                "install.hashPlaceholder",
                                            )
                                            prop:value=move || checksum.get()
                                            on:input=move |event| {
                                                set_checksum.set(event_target_value(&event))
                                            }
                                        />
                                    </div>
                                }
                                    .into_any()
                            }
                        }}

                        {move || {
                            match preview.get() {
                                Some(preview) => properties_form(
                                    locale,
                                    form,
                                    set_form,
                                    preview,
                                    update_target_options.get(),
                                    has_suggested.get(),
                                    icon_path,
                                    set_icon_path,
                                    set_local_error,
                                    chosen_executable,
                                    set_chosen_executable,
                                )
                                .into_any(),
                                None => view! { <p></p> }.into_any(),
                            }
                        }}
                    </div>

                    <div class="modal-actions">
                        <button on:click=inspect disabled=move || busy.get()>
                            {move || t(locale.get(), "install.inspect")}
                        </button>
                        <button
                            class="primary"
                            on:click=install
                            disabled=move || busy.get() || preview.get().is_none()
                        >
                            {move || t(locale.get(), "install.install")}
                        </button>
                        <button on:click=move |_| {
                            open.set(false)
                        }>{move || t(locale.get(), "install.cancel")}</button>
                    </div>

                    {move || {
                        local_error
                            .get()
                            .map(|message| view! { <p class="inline-error">{message}</p> })
                    }}
                    {move || {
                        busy.get()
                            .then(|| {
                                view! {
                                    <p class="muted">{move || t(locale.get(), "install.busy")}</p>
                                }
                            })
                    }}

                    {move || {
                        preview
                            .get()
                            .map(|preview| {
                                preview_view(
                                    preview,
                                    locale,
                                    chosen_executable,
                                    set_chosen_executable,
                                )
                            })
                    }}
                </div>
            </div>
        </Show>
    }
}

/// Manual property override form.
fn properties_form(
    locale: ReadSignal<Locale>,
    form: ReadSignal<InstallForm>,
    set_form: WriteSignal<InstallForm>,
    preview: InstallPreview,
    update_target_options: Vec<(String, String)>,
    has_suggested: bool,
    icon_path: ReadSignal<Option<String>>,
    set_icon_path: WriteSignal<Option<String>>,
    set_local_error: WriteSignal<Option<String>>,
    chosen_executable: ReadSignal<Option<String>>,
    set_chosen_executable: WriteSignal<Option<String>>,
) -> impl IntoView {
    let suggested = preview.suggested_update_target.clone();

    view! {
        <section class="properties">
            <h3>{move || t(locale.get(), "install.editProperties")}</h3>
            <p class="muted">{move || t(locale.get(), "install.propertiesHint")}</p>

            {if has_suggested {
                view! {
                    <div class="info">
                        {move || t(locale.get(), "install.suggestedUpdate")}
                        {view! {
                            <strong>{suggested.clone().unwrap_or_default().to_string()}</strong>
                        }}
                    </div>
                }
                    .into_any()
            } else {
                view! { <p></p> }.into_any()
            }}

            <dl class="form-grid">
                <dt>{move || t(locale.get(), "install.name")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().name.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.version")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().version.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.version = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.genericName")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().generic_name.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.generic_name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.comment")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().comment.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.comment = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.executable")}</dt>
                <dd>
                    <select
                        prop:value=move || chosen_executable.get().unwrap_or_default()
                        on:change=move |event| {
                            set_chosen_executable.set(Some(event_target_value(&event)))
                        }
                    >
                        <option value=preview.executable.clone().unwrap_or_default().to_string()>
                            {preview.executable.clone().unwrap_or_default().to_string()}
                        </option>
                        {preview
                            .executable_candidates
                            .iter()
                            .map(|c| {
                                view! {
                                    <option value=c.to_string()>{c.to_string()}</option>
                                }
                            })
                            .collect_view()}
                    </select>
                </dd>

                <dt>{move || t(locale.get(), "install.iconFile")}</dt>
                <dd class="field-row">
                    <button on:click=move |_| {
                        let set_icon_path = set_icon_path;
                        let set_local_error = set_local_error;
                        spawn_local(async move {
                            match api::pick_icon_file().await {
                                Ok(Some(path)) => {
                                    set_icon_path.set(Some(path));
                                    set_local_error.set(None);
                                }
                                Ok(None) => {}
                                Err(error) => set_local_error.set(Some(error)),
                            }
                        })
                    }>
                        {move || t(locale.get(), "install.chooseFile")}
                    </button>
                    <span class="path">
                        {move || icon_path.get().unwrap_or_default().to_string()}
                    </span>
                </dd>

                <dt>{move || t(locale.get(), "install.iconName")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().icon_name.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.icon_name = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.categories")}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        prop:value=move || form.get().categories.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.categories = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.mimeTypes")}</dt>
                <dd>
                    <input
                        type="text"
                        spellcheck="false"
                        prop:value=move || form.get().mime_types.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.mime_types = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.terminal")}</dt>
                <dd class="check">
                    <input
                        type="checkbox"
                        prop:checked=move || form.get().terminal
                        on:change=move |event| {
                            set_form.update(|f| f.terminal = event_target_checked(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.startupWmClass")}</dt>
                <dd>
                    <input
                        type="text"
                        prop:value=move || form.get().startup_wm_class.clone()
                        on:input=move |event| {
                            set_form.update(|f| f.startup_wm_class = event_target_value(&event))
                        }
                    />
                </dd>

                <dt>{move || t(locale.get(), "install.replaceExisting")}</dt>
                <dd>
                    <select
                        prop:value=move || form.get().update_target.clone()
                        on:change=move |event| {
                            set_form.update(|f| f.update_target = event_target_value(&event))
                        }
                    >
                        <option value=""> {move || t(locale.get(), "install.replacePlaceholder")} </option>
                        {if update_target_options.is_empty() {
                            view! {
                                <option disabled=true> {move || t(locale.get(), "install.noManagedApps")} </option>
                            }
                                .into_any()
                        } else {
                            update_target_options
                                .iter()
                                .map(|(id, name)| {
                                    let selected = form.get().update_target == *id;
                                    view! {
                                        <option value=id.clone() selected=selected>
                                            {name.clone()}
                                        </option>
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

fn preview_view(
    preview: InstallPreview,
    locale: ReadSignal<Locale>,
    chosen_executable: ReadSignal<Option<String>>,
    set_chosen_executable: WriteSignal<Option<String>>,
) -> impl IntoView {
    let candidates = preview.executable_candidates.clone();
    let has_choices = candidates.len() > 1;
    view! {
        <section class="preview">
            <h3>{move || t(locale.get(), "install.preview")}</h3>
            <div class="preview-head">
                {preview
                    .icon
                    .clone()
                    .map(|icon| {
                        view! { <img class="preview-icon" src=icon.to_string() alt="" /> }
                    })} <div>
                    <strong>{preview.name.clone().to_string()}</strong>
                    {preview
                        .version
                        .clone()
                        .map(|version| view! { <span class="badge muted">{version.to_string()}</span> })}
                    <p class="muted">{preview.comment.clone().unwrap_or_default().to_string()}</p>
                </div>
            </div>
            <dl class="meta">
                <dt>{move || t(locale.get(), "install.kind")}</dt>
                <dd>{kind_label(preview.kind)}</dd>
                <dt>{move || t(locale.get(), "install.size")}</dt>
                <dd>{format::bytes(preview.payload_size)}</dd>
                <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                <dd class="mono">
                    {preview
                        .desktop_file
                        .clone()
                        .unwrap_or_else(|| "–".into())
                        .to_string()}
                </dd>
            </dl>
            {has_choices
                .then(|| {
                    view! {
                        <label class="field">
                            <span>{move || t(locale.get(), "install.executable")}</span>
                            <select
                                prop:value=move || chosen_executable.get().unwrap_or_default()
                                on:change=move |event| {
                                    set_chosen_executable.set(Some(event_target_value(&event)))
                                }
                            >
                                <For
                                    each=move || candidates.clone()
                                    key=|candidate| candidate.clone()
                                    let:candidate
                                >
                                    <option value=candidate.clone().to_string()>
                                        {candidate.clone().to_string()}
                                    </option>
                                </For>
                            </select>
                        </label>
                    }
                })}
            {(!preview.warnings.is_empty())
                .then(|| {
                    view! {
                        <div class="warnings">
                            <h4>{move || t(locale.get(), "install.warnings")}</h4>
                            <ul>
                                {preview
                                    .warnings
                                    .iter()
                                    .map(|warning| view! { <li>{warning.clone().to_string()}</li> })
                                    .collect_view()}
                            </ul>
                        </div>
                    }
                })}
        </section>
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
