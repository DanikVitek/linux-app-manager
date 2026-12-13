//! Reusable MIME type / URI scheme list editor.

use std::sync::Arc;

use api_types::{
    IndexSet,
    MAX_MIME_TYPE_LEN,
    sanitize_mime_type,
};
use leptos::prelude::*;
use reactive_stores::Field;

use crate::i18n::{
    Locale,
    t,
};

/// Tag-based editor for MIME types and URI scheme handlers (`type/subtype`).
#[component]
pub fn MimeTypeEditor(
    locale: ReadSignal<Locale>,
    #[prop(into)] mime_types: Field<IndexSet<Arc<str>>>,
) -> impl IntoView {
    let draft = RwSignal::new(String::new());

    let add_mime = move || {
        let Some(clean) = draft.with_untracked(|raw| sanitize_mime_type(raw)) else {
            return;
        };
        mime_types.update(|set| {
            set.insert(clean);
        });
        draft.update(String::clear);
    };

    let remove_mime = move |target: &str| {
        mime_types.update(|set| {
            set.shift_remove(target);
        });
    };

    view! {
        <div class="mime-editor">
            <Show when=move || !mime_types.with(IndexSet::is_empty)>
                <div class="tag-list">
                    <For each=move || mime_types.get() key=Arc::clone let(mime)>
                        {
                            let to_remove = Arc::clone(&mime);
                            view! {
                                <span class="tag mono">
                                    <span>{mime}</span>
                                    <button
                                        type="button"
                                        class="tag-remove"
                                        title=move || t(locale.get(), "install.removeMimeType")
                                        on:click=move |_| remove_mime(&to_remove)
                                    >
                                        "×"
                                    </button>
                                </span>
                            }
                        }
                    </For>
                </div>
            </Show>

            <div class="mime-add-row">
                <input
                    type="text"
                    spellcheck="false"
                    maxlength=MAX_MIME_TYPE_LEN
                    placeholder=move || t(locale.get(), "install.mimeTypesPlaceholder")
                    prop:value=move || draft.get()
                    on:input=move |event| {
                        let filtered = filter_mime_typing(&event_target_value(&event));
                        draft.set(filtered);
                    }
                    on:keydown=move |event| {
                        if event.key() == "Enter" {
                            event.prevent_default();
                            add_mime();
                        }
                    }
                />
                <button
                    type="button"
                    disabled=move || draft.with(|raw| sanitize_mime_type(raw).is_none())
                    on:click=move |_| add_mime()
                >
                    {move || t(locale.get(), "install.addCustomCategory")}
                </button>
            </div>
        </div>
    }
}

fn filter_mime_typing(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_MIME_TYPE_LEN));
    let mut saw_slash = false;
    for ch in raw.chars() {
        if out.len() >= MAX_MIME_TYPE_LEN {
            break;
        }
        if ch == '/' {
            if !saw_slash && !out.is_empty() {
                saw_slash = true;
                out.push('/');
            }
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '+' | '_') {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}
