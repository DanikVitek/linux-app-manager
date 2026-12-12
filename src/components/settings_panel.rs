//! Settings view.

use api_types::Settings;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;
use crate::i18n::{
    Locale,
    t,
};

/// Editable settings form.
#[component]
pub fn SettingsPanel(
    locale: RwSignal<Locale>,
    settings: RwSignal<Settings>,
    locations: ReadSignal<Vec<(String, String)>>,
    on_saved: Callback<()>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let (root, set_root) = signal(String::new());
    let (group, set_group) = signal(true);
    let (hidden, set_hidden) = signal(false);
    let (saved, set_saved) = signal(false);

    Effect::new(move |_| {
        let current = settings.get();
        set_root.set(current.install_root.clone().unwrap_or_default().to_string());
        set_group.set(current.group_by_category);
        set_hidden.set(current.show_hidden);
    });

    let save = move |_| {
        let mut next = settings.get_untracked();
        let root = root.get_untracked();
        next.install_root = if root.trim().is_empty() {
            None
        } else {
            Some(root.trim().into())
        };
        next.group_by_category = group.get_untracked();
        next.show_hidden = hidden.get_untracked();
        next.locale = Some(locale.get_untracked().tag().into());
        spawn_local(async move {
            match api::set_settings(&next).await {
                Ok(stored) => {
                    settings.set(stored);
                    set_saved.set(true);
                    on_saved.run(());
                }
                Err(error) => set_error.set(Some(error)),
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
                    prop:value=move || root.get()
                    on:input=move |event| {
                        set_saved.set(false);
                        set_root.set(event_target_value(&event));
                    }
                />
            </label>

            <label class="field">
                <span>{move || t(locale.get(), "settings.locale")}</span>
                <select
                    prop:value=move || locale.get().tag()
                    on:change=move |event| {
                        set_saved.set(false);
                        locale.set(Locale::from_tag(&event_target_value(&event)));
                    }
                >
                    <For each=Locale::all key=|option| option.tag() let:option>
                        <option value=option.tag()>{option.label()}</option>
                    </For>
                </select>
            </label>

            <label class="check">
                <input
                    type="checkbox"
                    prop:checked=move || group.get()
                    on:change=move |event| {
                        set_saved.set(false);
                        set_group.set(event_target_checked(&event));
                    }
                />
                <span>{move || t(locale.get(), "settings.groupCategories")}</span>
            </label>

            <label class="check">
                <input
                    type="checkbox"
                    prop:checked=move || hidden.get()
                    on:change=move |event| {
                        set_saved.set(false);
                        set_hidden.set(event_target_checked(&event));
                    }
                />
                <span>{move || t(locale.get(), "settings.showHidden")}</span>
            </label>

            <div class="field-row">
                <button class="primary" on:click=save>
                    {move || t(locale.get(), "settings.save")}
                </button>
                {move || {
                    saved
                        .get()
                        .then(|| {
                            view! {
                                <span class="ok">{move || t(locale.get(), "settings.saved")}</span>
                            }
                        })
                }}
            </div>

            <h3>{move || t(locale.get(), "settings.locations")}</h3>
            <dl class="meta">
                <For each=move || locations.get() key=|(key, _)| key.clone() let:location>
                    {
                        let (key, path) = location;
                        view! {
                            <dt>{move || t(locale.get(), &format!("location.{key}"))}</dt>
                            <dd class="mono">{path}</dd>
                        }
                    }
                </For>
            </dl>
        </section>
    }
}
