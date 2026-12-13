//! Settings view.

use std::sync::Arc;

use api_types::Settings;
use leptos::prelude::*;
use leptos::task::spawn_local;
use reactive_stores::Store;

use crate::i18n::{
    self,
    Locale,
    TextSelector,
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
    settings: RwSignal<Settings>,
    locations: LocationsResource,
    on_saved: Callback<()>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let locale = i18n::use_locale();
    let set_locale = i18n::use_set_locale();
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
            <h2>{move || locale.get().t().settings.title}</h2>

            <label class="field">
                <span>{move || locale.get().t().settings.install_root}</span>
                <input
                    type="text"
                    placeholder=move || locale.get().t().settings.install_root_hint
                    prop:value=move || form.root().get()
                    on:input=move |event| {
                        form.saved().set(false);
                        form.root().set(event_target_value(&event));
                    }
                />
            </label>

            <label class="field">
                <span>{move || locale.get().t().settings.locale}</span>
                <select
                    prop:value=move || locale.get().tag()
                    on:change=move |event| {
                        form.saved().set(false);
                        set_locale.set(Locale::from_tag(&event_target_value(&event)));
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
                <span>{move || locale.get().t().settings.group_categories}</span>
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
                <span>{move || locale.get().t().settings.show_hidden}</span>
            </label>

            <div class="field-row">
                <button class="primary" on:click=save>
                    {move || locale.get().t().settings.save}
                </button>
                {move || {
                    form.saved()
                        .get()
                        .then(|| {
                            view! {
                                <span class="ok">{move || locale.get().t().settings.saved}</span>
                            }
                        })
                }}
            </div>

            <h3>{move || locale.get().t().settings.integration}</h3>
            <div class="integration-card">
                <div class="integration-head">
                    <strong>{move || locale.get().t().settings.kde_context_menu}</strong>
                    {move || {
                        integration
                            .with(|state| {
                                state
                                    .as_ref()
                                    .and_then(|res| res.as_ref().ok())
                                    .map(|status| -> (&'static str, TextSelector) {
                                        match (
                                            status.kde_user_installed,
                                            status.kde_system_installed,
                                        ) {
                                            (true, true) => {
                                                ("badge ok-badge", |t| t.settings.kde_status_both)
                                            }
                                            (true, false) => {
                                                ("badge ok-badge", |t| t.settings.kde_status_user)
                                            }
                                            (false, true) => ("badge", |t| t.settings.kde_status_system),
                                            (false, false) => {
                                                ("badge muted", |t| t.settings.kde_status_off)
                                            }
                                        }
                                    })
                            })
                            .map(|(badge_class, label)| {
                                view! {
                                    <span class=badge_class>{move || label(locale.get().t())}</span>
                                }
                            })
                    }}
                </div>
                <p class="muted integration-desc">
                    {move || locale.get().t().settings.kde_context_menu_desc}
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
                                    {move || locale.get().t().settings.kde_system_note}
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
                    <span>{move || locale.get().t().settings.kde_context_menu_toggle}</span>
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
                                    <dt>{move || locale.get().t().settings.kde_menu_path}</dt>
                                    <dd class="mono">{menu_path}</dd>
                                    <dt>{move || locale.get().t().settings.kde_exec_path}</dt>
                                    <dd class="mono">{exec_path}</dd>
                                </dl>
                            }
                        })
                }}
            </div>

            <h3>{move || locale.get().t().settings.locations}</h3>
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
                    key=|location| location.kind
                    let(location)
                >
                    <dt>{move || locale.get().t().location(location.kind)}</dt>
                    <dd class="mono">{location.path}</dd>
                </For>
            </dl>
        </section>
    }
}
