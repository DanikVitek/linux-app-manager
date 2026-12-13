//! Modal dialog for editing properties and renaming `.desktop` files of installed apps.

use std::sync::Arc;

use api_types::{
    AppInfo,
    Category,
    IndexSet,
    MAX_DESKTOP_ID_LEN,
    StandardCategory,
    UpdateAppRequest,
    sanitize_desktop_id,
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

/// Editable properties of an already installed application.
#[derive(Debug, Default, Store)]
struct EditForm {
    desktop_id: String,
    rename_binary: bool,
    name: String,
    version: String,
    generic_name: String,
    comment: String,
    icon_path: String,
    icon_preview: Option<Arc<str>>,
    icon_name: String,
    categories: IndexSet<Category>,
    mime_types: IndexSet<Arc<str>>,
    terminal: bool,
    startup_wm_class: String,
}

impl EditForm {
    fn from_app(app: &AppInfo) -> Self {
        let categories = if app.desktop_categories.is_empty() {
            app.categories
                .iter()
                .copied()
                .filter(|&cat| cat != StandardCategory::Other)
                .map(Category::Standard)
                .collect()
        } else {
            app.desktop_categories.clone()
        };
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
            categories,
            mime_types: app.mime_types.clone(),
            terminal: app.terminal,
            startup_wm_class: app
                .startup_wm_class
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    fn to_request(&self, original: &AppInfo) -> UpdateAppRequest {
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

        let categories_changed = if original.desktop_categories.is_empty() {
            self.categories.len() != original.categories.len()
                || !self
                    .categories
                    .iter()
                    .zip(original.categories.iter())
                    .all(|(&a, &b)| a == Category::Standard(b))
        } else {
            self.categories != original.desktop_categories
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
            id: Arc::clone(&original.id),
            desktop_id,
            name,
            version: diff_optional(&self.version, original.version.as_deref()),
            generic_name: diff_optional(&self.generic_name, original.generic_name.as_deref()),
            comment: diff_optional(&self.comment, original.comment.as_deref()),
            icon_path,
            icon_name,
            categories: categories_changed.then(|| self.categories.clone()),
            mime_types: (self.mime_types != original.mime_types).then(|| self.mime_types.clone()),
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
    target: RwSignal<Option<Arc<AppInfo>>>,
    apps: AppsResource,
    selected_id: RwSignal<Option<Arc<str>>>,
) -> impl IntoView {
    let locale = i18n::use_locale();
    let form = Store::new(EditForm::default());
    let cat_menu_open = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let local_error = RwSignal::new(Option::<DialogError>::None);

    Effect::new(move |_| {
        target.with(|current| {
            if let Some(app) = current.as_deref() {
                form.set(EditForm::from_app(app));
                cat_menu_open.set(false);
                local_error.set(None);
            }
        });
    });

    let close = move || {
        cat_menu_open.set(false);
        local_error.set(None);
        target.set(None);
    };

    let known_categories = Memo::new(move |_| {
        target.with(|current| {
            let extra = current.as_deref().map(|app| &app.desktop_categories);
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

    let save = move |_| {
        let Some(original) = target.get_untracked() else {
            return;
        };
        let validation = form.with_untracked(|current| {
            if current.name.trim().is_empty() {
                return Err(DialogError::Translated(|t| t.edit.name_required));
            }
            if original.can_rename && sanitize_desktop_id(&current.desktop_id).is_none() {
                return Err(DialogError::Translated(|t| t.edit.desktop_id_invalid));
            }
            Ok(current.to_request(&original))
        });
        let request = match validation {
            Ok(request) => request,
            Err(err) => {
                local_error.set(Some(err));
                return;
            }
        };
        let original_id = Arc::clone(&original.id);
        busy.set(true);
        spawn_local(async move {
            match server_fns::update_app(request).await {
                Ok(updated) => {
                    let next_id = Arc::clone(&updated.id);
                    apps.update(|slot| {
                        if let Some(Ok(list)) = slot {
                            if let Some(existing) = list.iter_mut().find(|a| a.id == original_id) {
                                *existing = updated;
                            } else {
                                list.push(updated);
                            }
                            list.sort_by_key(|a| a.name.to_lowercase());
                        }
                    });
                    selected_id.set(Some(next_id));
                    apps.refetch();
                    close();
                }
                Err(error) => local_error.set(Some(DialogError::Message(error_message(&error)))),
            }
            busy.set(false);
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
                        .map(Arc::<str>::from);
                    let fallback_name = Arc::clone(&app.name);
                    let fallback_icon_name = Arc::clone(&app.name);
                    let original_id = Arc::clone(&app.id);
                    let original_id_for_bin = Arc::clone(&app.id);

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
                                    <h2>{move || locale.get().t().edit.title}</h2>
                                    <button class="icon-button" on:click=move |_| close()>
                                        "×"
                                    </button>
                                </header>

                                <div class="modal-body">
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
                                    }} <section class="preview">
                                        <div class="preview-head">
                                            <span class="preview-icon-box">
                                                {move || {
                                                    let icon = form
                                                        .icon_preview()
                                                        .get()
                                                        .or_else(|| existing_icon.clone());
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
                                                                        format::initials(&fallback_icon_name)
                                                                    } else {
                                                                        format::initials(trimmed)
                                                                    }
                                                                });
                                                            Either::Right(
                                                                view! { <span class="icon-placeholder">{initials}</span> },
                                                            )
                                                        }
                                                    }
                                                }}
                                            </span>
                                            <div class="preview-summary">
                                                <div class="preview-title-row">
                                                    <strong>
                                                        {move || {
                                                            form.name()
                                                                .with(|name| {
                                                                    let trimmed = name.trim();
                                                                    if trimmed.is_empty() {
                                                                        Either::Left(Arc::clone(&fallback_name))
                                                                    } else {
                                                                        Either::Right(trimmed.to_owned())
                                                                    }
                                                                })
                                                        }}
                                                    </strong>
                                                    {move || {
                                                        form.version()
                                                            .with(|version| {
                                                                let trimmed = version.trim();
                                                                (!trimmed.is_empty()).then(|| trimmed.to_owned())
                                                            })
                                                            .map(|v| {
                                                                view! { <span class="badge muted">{v}</span> }
                                                            })
                                                    }}
                                                    <span class="badge muted mono">
                                                        {move || {
                                                            form.desktop_id()
                                                                .with(|desktop_id| {
                                                                    match sanitize_desktop_id(desktop_id) {
                                                                        Some(id) => format!("{id}.desktop"),
                                                                        None => format!("{original_id}.desktop"),
                                                                    }
                                                                })
                                                        }}
                                                    </span>
                                                </div>
                                                {move || {
                                                    let subtitle = form
                                                        .comment()
                                                        .with(|comment| {
                                                            let trimmed = comment.trim();
                                                            (!trimmed.is_empty()).then(|| trimmed.to_owned())
                                                        })
                                                        .or_else(|| {
                                                            form.generic_name()
                                                                .with(|generic| {
                                                                    let trimmed = generic.trim();
                                                                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                                                                })
                                                        });
                                                    subtitle
                                                        .map(|text| {
                                                            view! { <p class="muted">{text}</p> }
                                                        })
                                                }}
                                            </div>
                                        </div>

                                        <dl class="form-grid">
                                            <dt>{move || locale.get().t().install.name}</dt>
                                            <dd>
                                                <input
                                                    type="text"
                                                    prop:value=move || form.name().get()
                                                    on:input=move |event| {
                                                        form.name().set(event_target_value(&event));
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || locale.get().t().edit.desktop_file_name}</dt>
                                            <dd>
                                                <div class="input-suffix">
                                                    <input
                                                        type="text"
                                                        spellcheck="false"
                                                        maxlength=MAX_DESKTOP_ID_LEN
                                                        disabled=!can_rename
                                                        prop:value=move || form.desktop_id().get()
                                                        on:input=move |event| {
                                                            let filtered = filter_desktop_id_typing(
                                                                &event_target_value(&event),
                                                            );
                                                            form.desktop_id().set(filtered);
                                                        }
                                                    />
                                                    <span class="mono muted">".desktop"</span>
                                                </div>
                                                {(!can_rename)
                                                    .then(|| {
                                                        view! {
                                                            <p class="field-note muted">
                                                                {move || locale.get().t().edit.system_entry_note}
                                                            </p>
                                                        }
                                                    })}
                                                {managed
                                                    .then(|| {
                                                        let current_bin_name = current_bin_name.clone();
                                                        let original_id_for_bin = Arc::clone(&original_id_for_bin);
                                                        move || {
                                                            let bin_name = current_bin_name.as_deref()?;
                                                            let target_id = form
                                                                .desktop_id()
                                                                .with(|desktop_id| {
                                                                    sanitize_desktop_id(desktop_id)
                                                                        .unwrap_or_else(|| Arc::clone(&original_id_for_bin))
                                                                });
                                                            let differs = bin_name != target_id.as_ref();
                                                            let checked = form.rename_binary().get();
                                                            (differs || checked)
                                                                .then(|| {
                                                                    let arrow = format!("({bin_name} → {target_id})");
                                                                    view! {
                                                                        <label class="field-check">
                                                                            <input
                                                                                type="checkbox"
                                                                                prop:checked=move || form.rename_binary().get()
                                                                                on:change=move |event| {
                                                                                    form.rename_binary().set(event_target_checked(&event));
                                                                                }
                                                                            />
                                                                            <span>
                                                                                {move || locale.get().t().edit.rename_binary} " "
                                                                                <span class="mono muted">{arrow}</span>
                                                                            </span>
                                                                        </label>
                                                                    }
                                                                })
                                                        }
                                                    })}
                                            </dd>

                                            <dt>{move || locale.get().t().install.version}</dt>
                                            <dd>
                                                <input
                                                    type="text"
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
                                                    placeholder=move || {
                                                        locale.get().t().install.generic_name_placeholder
                                                    }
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
                                                    placeholder=move || {
                                                        locale.get().t().install.comment_placeholder
                                                    }
                                                    prop:value=move || form.comment().get()
                                                    on:input=move |event| {
                                                        form.comment().set(event_target_value(&event));
                                                    }
                                                />
                                            </dd>

                                            <dt>{move || locale.get().t().install.icon_file}</dt>
                                            <dd class="field-row">
                                                <button
                                                    type="button"
                                                    on:click=move |_| {
                                                        spawn_local(async move {
                                                            match server_fns::pick_icon_file().await {
                                                                Ok(Some(picked)) => {
                                                                    form.icon_path().set(String::from(picked.path));
                                                                    form.icon_preview().set(picked.preview);
                                                                    local_error.set(None);
                                                                }
                                                                Ok(None) => {}
                                                                Err(error) => {
                                                                    local_error
                                                                        .set(Some(DialogError::Message(error_message(&error))));
                                                                }
                                                            }
                                                        });
                                                    }
                                                >
                                                    {move || locale.get().t().install.choose_icon}
                                                </button>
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
                                                                    type="button"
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
                                                    placeholder=move || {
                                                        locale.get().t().install.icon_name_placeholder
                                                    }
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
                                                    placeholder=move || {
                                                        locale.get().t().install.startup_wm_class_placeholder
                                                    }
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
                                        </dl>
                                    </section>
                                </div>

                                <footer class="modal-actions">
                                    <button type="button" on:click=move |_| close()>
                                        {move || locale.get().t().install.cancel}
                                    </button>
                                    <button
                                        type="button"
                                        class="primary"
                                        on:click=save
                                        disabled=move || busy.get()
                                    >
                                        {move || locale.get().t().settings.save}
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
