//! Modal dialog for editing properties and renaming `.desktop` files of installed apps.

use api_types::{
    AppInfo,
    IndexSet,
    MAX_DESKTOP_ID_LEN,
    UpdateAppRequest,
    sanitize_desktop_id,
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

/// Editable properties of an already installed application.
#[derive(Debug, Clone, Default)]
struct EditForm {
    desktop_id: String,
    rename_binary: bool,
    name: String,
    version: String,
    generic_name: String,
    comment: String,
    icon_path: String,
    icon_preview: Option<Box<str>>,
    icon_name: String,
    terminal: bool,
    startup_wm_class: String,
}

impl EditForm {
    fn from_app(app: &AppInfo) -> Self {
        Self {
            desktop_id: app.id.to_string(),
            rename_binary: false,
            name: app.name.to_string(),
            version: app.version.as_deref().unwrap_or_default().to_owned(),
            generic_name: app.generic_name.as_deref().unwrap_or_default().to_owned(),
            comment: app.comment.as_deref().unwrap_or_default().to_owned(),
            icon_path: String::new(),
            icon_preview: None,
            icon_name: app.icon_name.as_deref().unwrap_or_default().to_owned(),
            terminal: app.terminal,
            startup_wm_class: app
                .startup_wm_class
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn into_request(
        self,
        original: &AppInfo,
        categories: IndexSet<Box<str>>,
        mime_types: IndexSet<Box<str>>,
    ) -> UpdateAppRequest {
        let desktop_id = if original.can_rename {
            let trimmed = self.desktop_id.trim();
            if trimmed == original.id.as_ref() {
                None
            } else {
                Some(Box::from(trimmed))
            }
        } else {
            None
        };

        let name = {
            let trimmed = self.name.trim();
            (trimmed != original.name.as_ref()).then(|| Box::from(trimmed))
        };

        let original_cats = if original.desktop_categories.is_empty() {
            &original.categories
        } else {
            &original.desktop_categories
        };

        let icon_path = {
            let trimmed = self.icon_path.trim();
            (!trimmed.is_empty()).then(|| Box::from(trimmed))
        };

        let icon_name = if icon_path.is_some() {
            let trimmed = self.icon_name.trim();
            (!trimmed.is_empty() && original.icon_name.as_deref() != Some(trimmed))
                .then(|| Box::from(trimmed))
        } else {
            diff_optional(&self.icon_name, original.icon_name.as_deref())
        };

        UpdateAppRequest {
            id: original.id.clone(),
            desktop_id,
            name,
            version: diff_optional(&self.version, original.version.as_deref()),
            generic_name: diff_optional(&self.generic_name, original.generic_name.as_deref()),
            comment: diff_optional(&self.comment, original.comment.as_deref()),
            icon_path,
            icon_name,
            categories: (categories != *original_cats).then_some(categories),
            mime_types: (mime_types != original.mime_types).then_some(mime_types),
            terminal: (self.terminal != original.terminal).then_some(self.terminal),
            startup_wm_class: diff_optional(
                &self.startup_wm_class,
                original.startup_wm_class.as_deref(),
            ),
            rename_binary: original.managed && self.rename_binary,
        }
    }
}

/// Modal dialog for editing an installed application's desktop entry and metadata.
#[component]
pub fn EditAppDialog(
    target: RwSignal<Option<AppInfo>>,
    locale: ReadSignal<Locale>,
    apps: RwSignal<Vec<AppInfo>>,
    selected_id: RwSignal<Option<Box<str>>>,
    reload_apps: Callback<()>,
) -> impl IntoView {
    let form = RwSignal::new(EditForm::default());
    let categories = RwSignal::new(IndexSet::<Box<str>>::new());
    let mime_types = RwSignal::new(IndexSet::<Box<str>>::new());
    let cat_menu_open = RwSignal::new(false);
    let (busy, set_busy) = signal(false);
    let (local_error, set_local_error) = signal(Option::<String>::None);

    Effect::new(move |_| {
        if let Some(app) = target.get() {
            form.set(EditForm::from_app(&app));
            let initial_cats = if app.desktop_categories.is_empty() {
                app.categories
                    .into_iter()
                    .filter(|cat| cat.as_ref() != "Other")
                    .collect()
            } else {
                app.desktop_categories
            };
            categories.set(initial_cats);
            mime_types.set(app.mime_types);
            cat_menu_open.set(false);
            set_local_error.set(None);
        }
    });

    let close = move || {
        cat_menu_open.set(false);
        set_local_error.set(None);
        target.set(None);
    };

    let known_categories = Memo::new(move |_| {
        let extra = target
            .get()
            .map(|app| app.desktop_categories)
            .unwrap_or_default();
        collect_known_categories(&apps.get(), &extra)
    });

    let save = move |_| {
        let Some(original) = target.get_untracked() else {
            return;
        };
        let current = form.get_untracked();
        if current.name.trim().is_empty() {
            set_local_error.set(Some(
                t(locale.get_untracked(), "edit.nameRequired").to_owned(),
            ));
            return;
        }
        if original.can_rename && sanitize_desktop_id(&current.desktop_id).is_none() {
            set_local_error.set(Some(
                t(locale.get_untracked(), "edit.desktopIdInvalid").to_owned(),
            ));
            return;
        }
        let request = current.into_request(
            &original,
            categories.get_untracked(),
            mime_types.get_untracked(),
        );
        let original_id = original.id.clone();
        set_busy.set(true);
        spawn_local(async move {
            match api::update_app(&request).await {
                Ok(updated) => {
                    let next_id = updated.id.clone();
                    apps.update(|list| {
                        if let Some(existing) = list.iter_mut().find(|a| a.id == original_id) {
                            *existing = updated;
                        } else {
                            list.push(updated);
                        }
                        list.sort_by_key(|a| a.name.to_lowercase());
                    });
                    selected_id.set(Some(next_id));
                    reload_apps.run(());
                    close();
                }
                Err(error) => set_local_error.set(Some(error)),
            }
            set_busy.set(false);
        });
    };

    view! {
        {move || {
            target
                .get()
                .map(|app| {
                    let existing_icon = app.icon.clone();
                    let can_rename = app.can_rename;
                    let managed = app.managed;
                    let current_bin_name = app
                        .bin_link
                        .as_deref()
                        .and_then(|path| path.rsplit('/').next())
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned);
                    let fallback_name = app.name.clone();
                    let fallback_icon_name = app.name.clone();
                    let original_id = app.id.to_string();
                    let original_id_for_bin = original_id.clone();

                    view! {
                        <div class="modal-backdrop" on:click=move |_| close()>
                            <div
                                class="modal"
                                on:click=move |event| {
                                    event.stop_propagation();
                                    cat_menu_open.set(false);
                                }
                            >
                                <header class="modal-header">
                                    <h2>{move || t(locale.get(), "edit.title")}</h2>
                                    <button class="icon-button" on:click=move |_| close()>
                                        "×"
                                    </button>
                                </header>

                                <div class="modal-body">
                                    {move || {
                                        local_error
                                            .get()
                                            .map(|msg| view! { <p class="inline-error">{msg}</p> })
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
                                    }} <section class="preview">
                                        <div class="preview-head">
                                            <span class="preview-icon-box">
                                                {move || {
                                                    let icon = form
                                                        .with(|f| f.icon_preview.clone())
                                                        .or_else(|| existing_icon.clone());
                                                    match icon {
                                                        Some(src) => {
                                                            view! {
                                                                <img class="preview-icon" src=src.to_string() alt="" />
                                                            }
                                                                .into_any()
                                                        }
                                                        None => {
                                                            let effective = form
                                                                .with(|f| {
                                                                    let trimmed = f.name.trim();
                                                                    if trimmed.is_empty() {
                                                                        fallback_icon_name.to_string()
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
                                                                    fallback_name.to_string()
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
                                                                (!trimmed.is_empty()).then(|| trimmed.to_owned())
                                                            });
                                                        version
                                                            .map(|v| {
                                                                view! { <span class="badge muted">{v}</span> }
                                                            })
                                                    }}
                                                    <span class="badge muted mono">
                                                        {move || {
                                                            let id = form
                                                                .with(|f| {
                                                                    sanitize_desktop_id(&f.desktop_id)
                                                                        .map(|s| s.to_string())
                                                                        .unwrap_or_else(|| { original_id.clone() })
                                                                });
                                                            format!("{id}.desktop")
                                                        }}
                                                    </span>
                                                </div>
                                                {move || {
                                                    let subtitle = form
                                                        .with(|f| {
                                                            let comment = f.comment.trim();
                                                            if !comment.is_empty() {
                                                                return Some(comment.to_owned());
                                                            }
                                                            let generic = f.generic_name.trim();
                                                            (!generic.is_empty()).then(|| generic.to_owned())
                                                        });
                                                    subtitle
                                                        .map(|text| {
                                                            view! { <p class="muted">{text}</p> }
                                                        })
                                                }}
                                            </div>
                                        </div>

                                        <dl class="form-grid">
                                            <dt>{move || t(locale.get(), "install.name")}</dt>
                                            <dd>
                                                <input
                                                    type="text"
                                                    prop:value=move || form.with(|f| f.name.clone())
                                                    on:input=move |event| {
                                                        form.update(|f| { f.name = event_target_value(&event) })
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || t(locale.get(), "edit.desktopFileName")}</dt>
                                            <dd>
                                                <div class="input-suffix">
                                                    <input
                                                        type="text"
                                                        spellcheck="false"
                                                        maxlength=MAX_DESKTOP_ID_LEN
                                                        disabled=!can_rename
                                                        prop:value=move || { form.with(|f| f.desktop_id.clone()) }
                                                        on:input=move |event| {
                                                            let filtered = filter_desktop_id_typing(
                                                                &event_target_value(&event),
                                                            );
                                                            form.update(|f| f.desktop_id = filtered);
                                                        }
                                                    />
                                                    <span class="mono muted">".desktop"</span>
                                                </div>
                                                {(!can_rename)
                                                    .then(|| {
                                                        view! {
                                                            <p class="field-note muted">
                                                                {move || { t(locale.get(), "edit.systemEntryNote") }}
                                                            </p>
                                                        }
                                                    })}
                                                {managed
                                                    .then(|| {
                                                        let current_bin_name = current_bin_name.clone();
                                                        let original_id_for_bin = original_id_for_bin.clone();
                                                        move || {
                                                            let bin_name = current_bin_name.as_deref()?;
                                                            let target_id = form
                                                                .with(|f| {
                                                                    sanitize_desktop_id(&f.desktop_id)
                                                                        .map(|s| s.to_string())
                                                                        .unwrap_or_else(|| { original_id_for_bin.clone() })
                                                                });
                                                            let differs = bin_name != target_id;
                                                            let checked = form.with(|f| f.rename_binary);
                                                            (differs || checked)
                                                                .then(|| {
                                                                    let arrow = format!("({bin_name} → {target_id})");
                                                                    view! {
                                                                        <label class="field-check">
                                                                            <input
                                                                                type="checkbox"
                                                                                prop:checked=move || { form.with(|f| f.rename_binary) }
                                                                                on:change=move |event| {
                                                                                    form.update(|f| {
                                                                                        f.rename_binary = event_target_checked(&event)
                                                                                    })
                                                                                }
                                                                            />
                                                                            <span>
                                                                                {move || t(locale.get(), "edit.renameBinary")} " "
                                                                                <span class="mono muted">{arrow}</span>
                                                                            </span>
                                                                        </label>
                                                                    }
                                                                })
                                                        }
                                                    })}
                                            </dd>

                                            <dt>{move || t(locale.get(), "install.version")}</dt>
                                            <dd>
                                                <input
                                                    type="text"
                                                    prop:value=move || { form.with(|f| f.version.clone()) }
                                                    on:input=move |event| {
                                                        form.update(|f| { f.version = event_target_value(&event) })
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || t(locale.get(), "install.genericName")}</dt>
                                            <dd>
                                                <input
                                                    type="text"
                                                    placeholder=move || {
                                                        t(locale.get(), "install.genericNamePlaceholder")
                                                    }
                                                    prop:value=move || { form.with(|f| f.generic_name.clone()) }
                                                    on:input=move |event| {
                                                        form.update(|f| {
                                                            f.generic_name = event_target_value(&event)
                                                        })
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || t(locale.get(), "install.comment")}</dt>
                                            <dd>
                                                <input
                                                    type="text"
                                                    placeholder=move || {
                                                        t(locale.get(), "install.commentPlaceholder")
                                                    }
                                                    prop:value=move || { form.with(|f| f.comment.clone()) }
                                                    on:input=move |event| {
                                                        form.update(|f| { f.comment = event_target_value(&event) })
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || t(locale.get(), "install.iconFile")}</dt>
                                            <dd class="field-row">
                                                <button
                                                    type="button"
                                                    on:click=move |_| {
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
                                                    }
                                                >
                                                    {move || t(locale.get(), "install.chooseIcon")}
                                                </button>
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
                                                                    type="button"
                                                                    class="icon-button"
                                                                    title=move || { t(locale.get(), "install.clearIcon") }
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
                                                    placeholder=move || {
                                                        t(locale.get(), "install.iconNamePlaceholder")
                                                    }
                                                    prop:value=move || { form.with(|f| f.icon_name.clone()) }
                                                    on:input=move |event| {
                                                        form.update(|f| {
                                                            f.icon_name = event_target_value(&event)
                                                        })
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
                                                    placeholder=move || {
                                                        t(locale.get(), "install.startupWmClassPlaceholder")
                                                    }
                                                    prop:value=move || {
                                                        form.with(|f| f.startup_wm_class.clone())
                                                    }
                                                    on:input=move |event| {
                                                        form.update(|f| {
                                                            f.startup_wm_class = event_target_value(&event)
                                                        })
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || t(locale.get(), "install.terminal")}</dt>
                                            <dd class="check">
                                                <input
                                                    type="checkbox"
                                                    prop:checked=move || form.with(|f| f.terminal)
                                                    on:change=move |event| {
                                                        form.update(|f| {
                                                            f.terminal = event_target_checked(&event)
                                                        })
                                                    }
                                                />
                                            </dd>
                                        </dl>
                                    </section>
                                </div>

                                <footer class="modal-actions">
                                    <button type="button" on:click=move |_| close()>
                                        {move || t(locale.get(), "install.cancel")}
                                    </button>
                                    <button
                                        type="button"
                                        class="primary"
                                        on:click=save
                                        disabled=move || busy.get()
                                    >
                                        {move || t(locale.get(), "settings.save")}
                                    </button>
                                </footer>
                            </div>
                        </div>
                    }
                })
        }}
    }
}

fn diff_optional(value: &str, original: Option<&str>) -> Option<Box<str>> {
    let trimmed = value.trim();
    let original = original.unwrap_or_default();
    (trimmed != original).then(|| Box::from(trimmed))
}

fn filter_desktop_id_typing(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_DESKTOP_ID_LEN));
    for ch in raw.chars() {
        if out.len() >= MAX_DESKTOP_ID_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ' ') {
            out.push(ch);
        }
    }
    out
}
