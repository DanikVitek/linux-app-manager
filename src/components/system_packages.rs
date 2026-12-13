//! Read-only system package browser.

use std::sync::Arc;

use api_types::SystemPackage;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;
use crate::i18n::{
    Locale,
    t,
};

/// Lists packages installed by the system package managers.
#[component]
pub fn SystemPackages(
    locale: ReadSignal<Locale>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let packages = RwSignal::new(Vec::<SystemPackage>::new());
    let query = RwSignal::new(String::new());
    let busy = RwSignal::new(true);

    let load = move |filter: Option<String>| {
        busy.set(true);
        spawn_local(async move {
            match api::list_system_packages(filter.as_deref(), Some(500)).await {
                Ok(found) => packages.set(found),
                Err(error) => set_error.set(Some(error)),
            }
            busy.set(false);
        });
    };

    Effect::new(move |_| load(None));

    let search = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        load(Some(query.get_untracked()));
    };

    view! {
        <section class="panel">
            <h2>{move || t(locale.get(), "system.title")}</h2>
            <p class="muted">{move || t(locale.get(), "system.note")}</p>
            <form class="field-row" on:submit=search>
                <input
                    type="search"
                    placeholder=move || t(locale.get(), "search.systemPlaceholder")
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                />
                <button type="submit">{move || t(locale.get(), "system.search")}</button>
            </form>

            {move || {
                busy.get()
                    .then(|| {
                        view! { <p class="muted">{move || t(locale.get(), "common.loading")}</p> }
                    })
            }}

            <div class="package-list">
                <For
                    each=move || packages.get()
                    key=|package| (Arc::clone(&package.manager), Arc::clone(&package.name))
                    let(package)
                >
                    <article class="package-row">
                        <div class="package-head">
                            <strong>{package.name}</strong>
                            <span class="badge muted">{package.manager}</span>
                            {package
                                .version
                                .map(|version| view! { <span class="muted">{version}</span> })}
                        </div>
                        {package.summary.map(|summary| view! { <p class="muted">{summary}</p> })}
                    </article>
                </For>
            </div>
        </section>
    }
}
