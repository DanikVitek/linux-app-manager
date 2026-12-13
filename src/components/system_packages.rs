//! Read-only system package browser.

use std::sync::Arc;

use leptos::prelude::*;

use crate::i18n;
use crate::server_fns::{
    self,
    error_message,
};

/// Lists packages installed by the system package managers.
#[component]
pub fn SystemPackages(set_error: WriteSignal<Option<String>>) -> impl IntoView {
    let locale = i18n::use_locale();
    let query = RwSignal::new(String::new());
    let submitted_query = RwSignal::new(Option::<String>::None);
    let packages = Resource::new(
        move || submitted_query.get(),
        |filter| server_fns::list_system_packages(filter, Some(500)),
    );

    Effect::new(move |_| {
        packages.with(|state| {
            if let Some(Err(err)) = state {
                set_error.set(Some(error_message(err)));
            }
        });
    });

    let search = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        submitted_query.set(Some(query.get_untracked()));
    };

    view! {
        <section class="panel">
            <h2>{move || locale.get().t().system.title}</h2>
            <p class="muted">{move || locale.get().t().system.note}</p>
            <form class="field-row" on:submit=search>
                <input
                    type="search"
                    placeholder=move || locale.get().t().search.system_placeholder
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                />
                <button type="submit">{move || locale.get().t().system.search}</button>
            </form>

            <Suspense fallback=move || {
                view! { <p class="muted">{move || locale.get().t().common.loading}</p> }
            }>
                <Show
                    when=move || {
                        packages.with(|state| matches!(state, Some(Ok(found)) if !found.is_empty()))
                    }
                    fallback=move || {
                        view! { <p class="empty">{move || locale.get().t().system.empty}</p> }
                    }
                >
                    <div class="package-list">
                        <For
                            each=move || {
                                packages
                                    .with(|state| match state {
                                        Some(Ok(found)) => found.clone(),
                                        _ => Vec::new(),
                                    })
                            }
                            key=|package| (Arc::clone(&package.manager), Arc::clone(&package.name))
                            let(package)
                        >
                            <article class="package-row">
                                <div class="package-head">
                                    <strong>{package.name}</strong>
                                    <span class="badge muted">{package.manager}</span>
                                    {package
                                        .version
                                        .map(|version| {
                                            view! { <span class="muted">{version}</span> }
                                        })}
                                </div>
                                {package
                                    .summary
                                    .map(|summary| view! { <p class="muted">{summary}</p> })}
                            </article>
                        </For>
                    </div>
                </Show>
            </Suspense>
        </section>
    }
}
