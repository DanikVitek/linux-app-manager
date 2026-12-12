//! Reusable desktop category tag picker with unassigned dropdown and sanitized custom input.

use api_types::{
    AppInfo,
    IndexSet,
    MAX_CATEGORY_LEN,
    STANDARD_CATEGORIES,
    sanitize_category,
};
use leptos::prelude::*;

use crate::i18n::{
    Locale,
    category_label,
    t,
};

/// Collect standard Freedesktop categories followed by sorted extra categories already
/// present on installed applications or supplied in `extra`.
pub fn collect_known_categories(
    apps: &[AppInfo],
    extra: &IndexSet<Box<str>>,
) -> IndexSet<Box<str>> {
    let mut standard: IndexSet<Box<str>> = STANDARD_CATEGORIES
        .iter()
        .map(|&cat| Box::from(cat))
        .collect();
    let mut extras: Vec<Box<str>> = Vec::new();

    for app in apps {
        let source_cats = if app.desktop_categories.is_empty() {
            &app.categories
        } else {
            &app.desktop_categories
        };
        for cat in source_cats {
            if cat.as_ref() == "Other" {
                continue;
            }
            if !contains_ignore_ascii_case(&standard, cat)
                && !extras
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(cat))
            {
                extras.push(cat.clone());
            }
        }
    }

    for cat in extra {
        if cat.as_ref() == "Other" {
            continue;
        }
        if !contains_ignore_ascii_case(&standard, cat)
            && !extras
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(cat))
        {
            extras.push(cat.clone());
        }
    }

    extras.sort_by_key(|cat| cat.to_ascii_lowercase());
    standard.extend(extras);
    standard
}

fn contains_ignore_ascii_case(set: &IndexSet<Box<str>>, needle: &str) -> bool {
    set.contains(needle)
        || set
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(needle))
}

/// Tag picker for desktop categories: assigned chips plus a dropdown of unassigned
/// standard/existing categories ending with a sanitized custom category input.
#[component]
pub fn CategoryTagPicker(
    locale: ReadSignal<Locale>,
    categories: RwSignal<IndexSet<Box<str>>>,
    menu_open: RwSignal<bool>,
    known_categories: Memo<IndexSet<Box<str>>>,
) -> impl IntoView {
    let (custom_input, set_custom_input) = signal(String::new());

    let add_category = move |category: Box<str>| {
        categories.update(|set| {
            if !contains_ignore_ascii_case(set, &category) {
                set.insert(category);
            }
        });
    };

    let remove_category = move |target: Box<str>| {
        categories.update(|set| {
            if set.shift_remove(&target) {
                return;
            }
            if let Some(index) = set
                .iter()
                .position(|existing| existing.eq_ignore_ascii_case(&target))
            {
                set.shift_remove_index(index);
            }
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
        let assigned = categories.get();
        known_categories
            .get()
            .into_iter()
            .filter(|candidate| !contains_ignore_ascii_case(&assigned, candidate))
            .collect::<Vec<_>>()
    });

    view! {
        <div class="tag-picker" on:click=|event| event.stop_propagation()>
            <div class="tag-list">
                <For each=move || categories.get() key=|cat| cat.clone() let:cat>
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
