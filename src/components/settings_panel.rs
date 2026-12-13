//! Settings view.

use std::sync::Arc;

use api_types::Settings;
use leptos::either::Either;
use leptos::prelude::*;
use leptos::task::spawn_local;
use reactive_stores::Store;

use crate::i18n::{
    Locale,
    t,
};
use crate::server_fns::{
    self,
    LocationsResource,
    error_message,
};

#[derive(Debug, Default, Store)]
struct SettingsForm {
    root: String,
    group: bool,
    hidden: bool,
    saved: bool,
}

/// Editable settings form.
#[component]
pub fn SettingsPanel(
    locale: RwSignal<Locale>,
    settings: RwSignal<Settings>,
    locations: LocationsResource,
    on_saved: Callback<()>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let form = Store::new(SettingsForm {
        group: true,
        ..Default::default()
    });
    let integration = Resource::new(|| (), |()| server_fns::get_system_integration_status());
    let integration_busy = RwSignal::new(false);

    Effect::new(move |_| {
        settings.with(|current| {
            form.root().update(|root| {
                root.clear();
                if let Some(install_root) = current.install_root.as_deref() {
                    root.push_str(install_root);
                }
            });
            form.group().set(current.group_by_category);
            form.hidden().set(current.show_hidden);
        });
    });

    Effect::new(move |_| {
        integration.with(|state| {
            if let Some(Err(err)) = state {
                set_error.set(Some(error_message(err)));
            }
        });
    });

    let toggle_kde_menu = move |enabled: bool| {
        if integration_busy.get_untracked() {
            return;
        }
        integration_busy.set(true);
        spawn_local(async move {
            match server_fns::set_kde_context_menu(enabled).await {
                Ok(updated) => integration.set(Some(Ok(updated))),
                Err(error) => set_error.set(Some(error_message(&error))),
            }
            integration_busy.set(false);
        });
    };

    let save = move |_| {
        let next = form.with_untracked(|f| {
            let trimmed = f.root.trim();
            Settings {
                install_root: (!trimmed.is_empty()).then(|| Box::from(trimmed)),
                group_by_category: f.group,
                show_hidden: f.hidden,
                locale: Some(locale.get_untracked().tag().into()),
            }
        });
        spawn_local(async move {
            match server_fns::save_settings(next).await {
                Ok(stored) => {
                    settings.set(stored);
                    form.saved().set(true);
                    on_saved.run(());
                }
                Err(error) => set_error.set(Some(error_message(&error))),
            }
        });
    };

    view! {
        <section class="panel">
            <h2>{move || t(locale.get(), "settings.title")}</h2>

            <label class="field">
                <span>{move || t(locale.get(), "settings.installRoot")}</span>
                <input
                    type="text"
                    placeholder=move || t(locale.get(), "settings.installRootHint")
                    prop:value=move || form.root().get()
                    on:input=move |event| {
                        form.saved().set(false);
                        form.root().set(event_target_value(&event));
                    }
                />
            </label>

            <label class="field">
                <span>{move || t(locale.get(), "settings.locale")}</span>
                <select
                    prop:value=move || locale.get().tag()
                    on:change=move |event| {
                        form.saved().set(false);
                        locale.set(Locale::from_tag(&event_target_value(&event)));
                    }
                >
                    <For each=Locale::all key=|option| option.tag() let(option)>
                        <option value=option.tag()>{option.label()}</option>
                    </For>
                </select>
            </label>

            <label class="check">
                <input
                    type="checkbox"
                    prop:checked=move || form.group().get()
                    on:change=move |event| {
                        form.saved().set(false);
                        form.group().set(event_target_checked(&event));
                    }
                />
                <span>{move || t(locale.get(), "settings.groupCategories")}</span>
            </label>

            <label class="check">
                <input
                    type="checkbox"
                    prop:checked=move || form.hidden().get()
                    on:change=move |event| {
                        form.saved().set(false);
                        form.hidden().set(event_target_checked(&event));
                    }
                />
                <span>{move || t(locale.get(), "settings.showHidden")}</span>
            </label>

            <div class="field-row">
                <button class="primary" on:click=save>
                    {move || t(locale.get(), "settings.save")}
                </button>
                {move || {
                    form.saved()
                        .get()
                        .then(|| {
                            view! {
                                <span class="ok">{move || t(locale.get(), "settings.saved")}</span>
                            }
                        })
                }}
            </div>

            <h3>{move || t(locale.get(), "settings.integration")}</h3>
            <div class="integration-card">
                <div class="integration-head">
                    <strong>{move || t(locale.get(), "settings.kdeContextMenu")}</strong>
                    {move || {
                        integration
                            .with(|state| {
                                state
                                    .as_ref()
                                    .and_then(|res| res.as_ref().ok())
                                    .map(|status| {
                                        match (
                                            status.kde_user_installed,
                                            status.kde_system_installed,
                                        ) {
                                            (true, true) => ("badge ok-badge", "settings.kdeStatusBoth"),
                                            (true, false) => {
                                                ("badge ok-badge", "settings.kdeStatusUser")
                                            }
                                            (false, true) => ("badge", "settings.kdeStatusSystem"),
                                            (false, false) => ("badge muted", "settings.kdeStatusOff"),
                                        }
                                    })
                            })
                            .map(|(badge_class, key)| {
                                view! {
                                    <span class=badge_class>{move || t(locale.get(), key)}</span>
                                }
                            })
                    }}
                </div>
                <p class="muted integration-desc">
                    {move || t(locale.get(), "settings.kdeContextMenuDesc")}
                </p>
                {move || {
                    integration
                        .with(|state| {
                            state
                                .as_ref()
                                .and_then(|res| res.as_ref().ok())
                                .is_some_and(|s| s.kde_system_installed && !s.kde_user_installed)
                        })
                        .then(|| {
                            view! {
                                <p class="field-note muted">
                                    {move || t(locale.get(), "settings.kdeSystemNote")}
                                </p>
                            }
                        })
                }}
                <label class="check">
                    <input
                        type="checkbox"
                        disabled=move || {
                            integration_busy.get()
                                || integration.with(|state| !matches!(state, Some(Ok(_))))
                        }
                        prop:checked=move || {
                            integration
                                .with(|state| {
                                    state
                                        .as_ref()
                                        .and_then(|res| res.as_ref().ok())
                                        .is_some_and(|s| s.kde_user_installed)
                                })
                        }
                        on:change=move |event| {
                            toggle_kde_menu(event_target_checked(&event));
                        }
                    />
                    <span>{move || t(locale.get(), "settings.kdeContextMenuToggle")}</span>
                </label>
                {move || {
                    integration
                        .with(|state| {
                            state
                                .as_ref()
                                .and_then(|res| res.as_ref().ok())
                                .map(|status| {
                                    (
                                        Arc::clone(&status.kde_user_path),
                                        Arc::clone(&status.resolved_exec),
                                    )
                                })
                        })
                        .map(|(menu_path, exec_path)| {
                            view! {
                                <dl class="meta integration-meta">
                                    <dt>{move || t(locale.get(), "settings.kdeMenuPath")}</dt>
                                    <dd class="mono">{menu_path}</dd>
                                    <dt>{move || t(locale.get(), "settings.kdeExecPath")}</dt>
                                    <dd class="mono">{exec_path}</dd>
                                </dl>
                            }
                        })
                }}
            </div>

            <h3>{move || t(locale.get(), "settings.locations")}</h3>
            <dl class="meta">
                <For
                    each=move || {
                        locations
                            .with(|state| {
                                match state {
                                    Some(Ok(list)) => list.clone(),
                                    _ => Vec::new(),
                                }
                            })
                    }
                    key=|(key, _)| Arc::clone(key)
                    let(location)
                >
                    {
                        let (key, path) = location;
                        view! {
                            <dt>
                                {move || {
                                    match key.as_ref() {
                                        "applications" => {
                                            Either::Left(t(locale.get(), "location.applications"))
                                        }
                                        "binaries" => {
                                            Either::Left(t(locale.get(), "location.binaries"))
                                        }
                                        "icons" => Either::Left(t(locale.get(), "location.icons")),
                                        _ => Either::Right(Arc::clone(&key)),
                                    }
                                }}
                            </dt>
                            <dd class="mono">{path}</dd>
                        }
                    }
                </For>
            </dl>
        </section>
    }
}
