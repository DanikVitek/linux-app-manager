//! Main application shell: navigation, application list and details panel.

use core::hash::{
    Hash as _,
    Hasher as _,
};
use std::collections::BTreeMap;
use std::hash::DefaultHasher;
use std::sync::Arc;

use api_types::{
    AppInfo,
    Category,
    Settings,
    StandardCategory,
    UpdateAppRequest,
    extra_categories,
    standard_categories,
};
use leptos::either::{
    Either,
    either,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_use_signal_debounce_throttle::signal_debounced;

use crate::components::edit_dialog::EditAppDialog;
use crate::components::install_dialog::InstallDialog;
use crate::components::settings_panel::SettingsPanel;
use crate::components::system_packages::SystemPackages;
use crate::format;
use crate::i18n::{
    self,
    Catalog,
    Locale,
};
use crate::server_fns::{
    self,
    AppsResource,
    BootData,
    LocationsResource,
    error_message,
};

const SEARCH_DEBOUNCE_MS: f64 = 150.0;

fn sync_document_lang(lang: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(root) = document().document_element() {
            let _ = root.set_attribute("lang", lang);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = lang;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Installed,
    Managed,
    System,
    Settings,
}

impl Section {
    const fn label(self, t: &'static Catalog) -> &'static str {
        match self {
            Self::Installed => t.nav.installed,
            Self::Managed => t.nav.managed,
            Self::System => t.nav.system,
            Self::Settings => t.nav.settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    List,
    System,
    Settings,
}

/// Lightweight fingerprint of the fields rendered by [`AppRow`] so `<For>` re-renders
/// in-place edits without cloning multi-KB base64 icons or strings into the key.
fn row_fingerprint(app: &AppInfo) -> u64 {
    let mut hasher = DefaultHasher::new();
    app.name.hash(&mut hasher);
    app.comment.hash(&mut hasher);
    app.generic_name.hash(&mut hasher);
    app.version.hash(&mut hasher);
    app.icon.hash(&mut hasher);
    app.managed.hash(&mut hasher);
    hasher.finish()
}

fn with_apps<R>(apps: AppsResource, f: impl FnOnce(&[Arc<AppInfo>]) -> R) -> R {
    apps.with(|state| match state {
        Some(Ok(list)) => f(list),
        _ => f(&[]),
    })
}

#[component]
fn MainApp(
    apps: AppsResource,
    settings: RwSignal<Settings>,
    locations: LocationsResource,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let t = i18n::use_translation();
    let query = RwSignal::new(String::new());
    let debounced_query: Signal<String> = signal_debounced(query, SEARCH_DEBOUNCE_MS);
    let section = RwSignal::new(Section::Installed);
    let selected_id = RwSignal::new(Option::<Arc<str>>::None);
    let category_filter = RwSignal::new(Option::<Category>::None);
    let extra_categories_open = RwSignal::new(false);
    let extra_category_query = RwSignal::new(String::new());
    let debounced_extra_query: Signal<String> =
        signal_debounced(extra_category_query, SEARCH_DEBOUNCE_MS);
    let install_open = RwSignal::new(false);
    let sidebar_open = RwSignal::new(false);
    let edit_target = RwSignal::new(Option::<Arc<AppInfo>>::None);
    let busy_app = RwSignal::new(Option::<Arc<str>>::None);
    let setting_mime = RwSignal::new(Option::<(Arc<str>, Arc<str>)>::None);

    let on_settings_saved = Callback::new(move |()| {
        apps.refetch();
        locations.refetch();
    });

    let on_uninstall = Callback::new(move |id: Arc<str>| {
        if busy_app.with_untracked(Option::is_some) {
            return;
        }
        busy_app.set(Some(Arc::clone(&id)));
        spawn_local(async move {
            match server_fns::uninstall_app(Arc::clone(&id)).await {
                Ok(()) => {
                    apps.update(|slot| {
                        if let Some(Ok(list)) = slot {
                            list.retain(|app| app.id != id);
                        }
                    });
                    if selected_id.with_untracked(|cur| cur.as_deref() == Some(&*id)) {
                        selected_id.set(None);
                    }
                    apps.refetch();
                }
                Err(err) => error.set(Some(error_message(&err))),
            }
            busy_app.set(None);
        });
    });

    let on_rename_binary = Callback::new(move |id: Arc<str>| {
        if busy_app.with_untracked(Option::is_some) {
            return;
        }
        busy_app.set(Some(Arc::clone(&id)));
        spawn_local(async move {
            let request = UpdateAppRequest {
                id: Arc::clone(&id),
                rename_binary: true,
                ..Default::default()
            };
            match server_fns::update_app(request).await {
                Ok(updated) => {
                    apps.update(|slot| {
                        if let Some(Ok(list)) = slot
                            && let Some(existing) = list.iter_mut().find(|app| app.id == id)
                        {
                            *existing = updated;
                        }
                    });
                    apps.refetch();
                }
                Err(err) => error.set(Some(error_message(&err))),
            }
            busy_app.set(None);
        });
    });

    let on_set_default = Callback::new(move |(id, mime): (Arc<str>, Arc<str>)| {
        if setting_mime.with_untracked(Option::is_some) {
            return;
        }
        setting_mime.set(Some((Arc::clone(&id), Arc::clone(&mime))));
        spawn_local(async move {
            match server_fns::set_default_handler(Arc::clone(&id), Arc::clone(&mime)).await {
                Ok(()) => {
                    apps.update(|slot| {
                        if let Some(Ok(list)) = slot {
                            for app in list.iter_mut() {
                                if app.id == id {
                                    if !app.default_mime_types.contains(mime.as_ref()) {
                                        Arc::make_mut(app)
                                            .default_mime_types
                                            .insert(Arc::clone(&mime));
                                    }
                                } else if app.default_mime_types.contains(mime.as_ref()) {
                                    Arc::make_mut(app)
                                        .default_mime_types
                                        .shift_remove(mime.as_ref());
                                }
                            }
                        }
                    });
                    apps.refetch();
                }
                Err(err) => error.set(Some(error_message(&err))),
            }
            setting_mime.set(None);
        });
    });

    let selected = Memo::new(move |_| {
        selected_id.with(|id| {
            let id = id.as_deref()?;
            with_apps(apps, |list| {
                list.iter()
                    .find(|app| app.id.as_ref() == id)
                    .map(Arc::clone)
            })
        })
    });

    let active_view = Memo::new(move |_| match section.get() {
        Section::Settings => ActiveView::Settings,
        Section::System => ActiveView::System,
        Section::Installed | Section::Managed => ActiveView::List,
    });

    let filtered = Memo::new(move |_| {
        let query = debounced_query.with(|q| q.to_lowercase());
        let managed_only = section.get() == Section::Managed;
        let category = category_filter.get();
        with_apps(apps, |list| {
            list.iter()
                .filter(|app| {
                    let matches_category = match category {
                        None => true,
                        Some(Category::Standard(wanted)) => app.categories.contains(&wanted),
                        Some(extra @ Category::Extra(_)) => app.desktop_categories.contains(&extra),
                    };
                    (!managed_only || app.managed)
                        && matches_category
                        && (query.is_empty()
                            || app.name.to_lowercase().contains(&query)
                            || app.id.to_lowercase().contains(&query)
                            || app
                                .comment
                                .as_deref()
                                .is_some_and(|comment| comment.to_lowercase().contains(&query))
                            || app
                                .generic_name
                                .as_deref()
                                .is_some_and(|name| name.to_lowercase().contains(&query)))
                })
                .map(Arc::clone)
                .collect::<Vec<_>>()
        })
    });

    let grouped = Memo::new(move |_| {
        let mut groups: BTreeMap<Option<StandardCategory>, Vec<Arc<AppInfo>>> = BTreeMap::new();
        if settings.with(|s| s.group_by_category) {
            filtered.with(|filtered| {
                for app in filtered {
                    let category = app
                        .categories
                        .first()
                        .copied()
                        .unwrap_or(StandardCategory::Other);
                    groups
                        .entry(Some(category))
                        .or_default()
                        .push(Arc::clone(app));
                }
            });
        } else {
            let items = filtered.get();
            if !items.is_empty() {
                groups.insert(None, items);
            }
        }
        groups
    });

    let category_options = Memo::new(move |_| with_apps(apps, standard_categories));

    let extra_category_options = Memo::new(move |_| with_apps(apps, extra_categories));

    let filtered_extra_categories = Memo::new(move |_| {
        let filter = debounced_extra_query.with(|q| q.trim().to_lowercase());
        if filter.is_empty() {
            extra_category_options.get()
        } else {
            extra_category_options.with(|all| {
                all.iter()
                    .copied()
                    .filter(|cat| cat.as_str().to_lowercase().contains(&filter))
                    .collect()
            })
        }
    });

    Effect::new(move |_| {
        category_options.track();
        extra_category_options.track();
        let should_clear = match category_filter.get_untracked() {
            Some(Category::Standard(current)) => {
                category_options.with_untracked(|standard| !standard.contains(&current))
            }
            Some(Category::Extra(current)) => {
                extra_category_options.with_untracked(|extras| !extras.contains(&current))
            }
            None => false,
        };
        if should_clear {
            category_filter.set(None);
        }
    });

    let nav_button = move |target: Section| {
        view! {
            <button
                class="nav-item"
                class:active=move || section.get() == target
                on:click=move |_| {
                    section.set(target);
                    sidebar_open.set(false);
                    if matches!(target, Section::Installed | Section::Managed) {
                        apps.refetch();
                    }
                }
            >
                {move || target.label(t())}
            </button>
        }
    };

    let show_list = move || active_view.get() == ActiveView::List;

    view! {
        <div class="shell">
            <Show when=move || sidebar_open.get()>
                <div class="sidebar-backdrop" on:click=move |_| sidebar_open.set(false) />
            </Show>

            <aside class="sidebar" class:open=move || sidebar_open.get()>
                <div class="brand">
                    <img class="brand-logo" src="icon.svg" alt="" width="40" height="40" />
                    <div>
                        <h1>{move || t().app.title}</h1>
                        <p>{move || t().app.subtitle}</p>
                    </div>
                    <button
                        type="button"
                        class="icon-button sidebar-close"
                        title=move || t().common.close
                        aria-label=move || t().common.close
                        on:click=move |_| sidebar_open.set(false)
                    >
                        "×"
                    </button>
                </div>

                <nav class="nav">
                    {nav_button(Section::Installed)} {nav_button(Section::Managed)}
                    {nav_button(Section::System)} {nav_button(Section::Settings)}
                </nav>

                <div class="categories">
                    <h2>{move || t().nav.categories}</h2>
                    <Show when=show_list>
                        <button
                            class="chip"
                            class:active=move || category_filter.get().is_none()
                            on:click=move |_| {
                                category_filter.set(None);
                                sidebar_open.set(false);
                            }
                        >
                            {move || t().category.all}
                        </button>
                        <For
                            each=move || category_options.get()
                            key=|&category| category
                            let(category)
                        >
                            <button
                                class="chip"
                                class:active=move || {
                                    category_filter.get() == Some(Category::Standard(category))
                                }
                                on:click=move |_| {
                                    category_filter.set(Some(Category::Standard(category)));
                                    sidebar_open.set(false);
                                }
                            >
                                {move || t().standard_category(category)}
                            </button>
                        </For>
                        <Show when=move || extra_category_options.with(|it| !it.is_empty())>
                            <button
                                class="chip chip-toggle"
                                class:active=move || {
                                    matches!(category_filter.get(), Some(Category::Extra(_)))
                                }
                                aria-expanded=move || {
                                    if extra_categories_open.get() { "true" } else { "false" }
                                }
                                on:click=move |_| {
                                    extra_categories_open.update(|open| *open = !*open);
                                }
                            >
                                <span>{move || t().category.more}</span>
                                <span class="chip-toggle-meta">
                                    <span>
                                        {move || extra_category_options.with(|it| it.len())}
                                    </span>
                                    <span>
                                        {move || {
                                            if extra_categories_open.get() { "▾" } else { "▸" }
                                        }}
                                    </span>
                                </span>
                            </button>
                            {move || {
                                (!extra_categories_open.get())
                                    .then(|| match category_filter.get() {
                                        Some(Category::Extra(active)) => {
                                            Some(
                                                view! {
                                                    <button
                                                        class="chip active"
                                                        on:click=move |_| extra_categories_open.set(true)
                                                    >
                                                        {active.as_str()}
                                                    </button>
                                                },
                                            )
                                        }
                                        _ => None,
                                    })
                                    .flatten()
                            }}
                            <Show when=move || extra_categories_open.get()>
                                <div class="extra-categories">
                                    <input
                                        type="search"
                                        class="extra-categories-search"
                                        placeholder=move || { t().category.filter_placeholder }
                                        prop:value=move || extra_category_query.get()
                                        on:input=move |event| {
                                            extra_category_query.set(event_target_value(&event));
                                        }
                                    />
                                    <div class="extra-categories-list">
                                        <For
                                            each=move || filtered_extra_categories.get()
                                            key=|&category| category
                                            let(category)
                                        >
                                            <button
                                                class="chip"
                                                class:active=move || {
                                                    category_filter.get() == Some(Category::Extra(category))
                                                }
                                                on:click=move |_| {
                                                    category_filter.set(Some(Category::Extra(category)));
                                                    sidebar_open.set(false);
                                                }
                                            >
                                                {category.as_str()}
                                            </button>
                                        </For>
                                    </div>
                                </div>
                            </Show>
                        </Show>
                    </Show>
                </div>

                <button
                    class="install-button"
                    on:click=move |_| {
                        sidebar_open.set(false);
                        install_open.set(true);
                    }
                >
                    {move || t().install.title}
                </button>
            </aside>

            <main class="content">
                <div class="content-main">
                    <header class="toolbar" class:toolbar-mobile-only=move || !show_list()>
                        <button
                            type="button"
                            class="sidebar-toggle"
                            title=move || t().nav.menu
                            aria-label=move || t().nav.menu
                            aria-expanded=move || if sidebar_open.get() { "true" } else { "false" }
                            on:click=move |_| sidebar_open.update(|open| *open = !*open)
                        >
                            "☰"
                        </button>
                        {move || {
                            if show_list() {
                                Either::Left(
                                    view! {
                                        <input
                                            type="search"
                                            placeholder=move || t().search.placeholder
                                            prop:value=move || query.get()
                                            on:input=move |event| {
                                                query.set(event_target_value(&event));
                                            }
                                        />
                                        <button on:click=move |_| {
                                            apps.refetch();
                                        }>{move || t().common.refresh}</button>
                                    },
                                )
                            } else {
                                Either::Right(
                                    view! {
                                        <span class="toolbar-section-title">
                                            {move || section.get().label(t())}
                                        </span>
                                    },
                                )
                            }
                        }}
                    </header>
                    {move || {
                        either!(
                            active_view.get(),
                            ActiveView::Settings => view! {
                                <SettingsPanel
                                    settings=settings
                                    locations=locations
                                    on_saved=on_settings_saved
                                    set_error=error.write_only()
                                />
                            },
                            ActiveView::System => view! {
                                <SystemPackages set_error=error.write_only() />
                            },
                            ActiveView::List => view! {
                                <div class="app-groups">
                                    <Show
                                        when=move || !grouped.with(BTreeMap::is_empty)
                                        fallback=move || {
                                            view! {
                                                <p class="empty">{move || t().list.empty}</p>
                                            }
                                        }
                                    >
                                        <For
                                            each=move || {
                                                grouped.with(|map| map.keys().copied().collect::<Vec<_>>())
                                            }
                                            key=|&category| category
                                            let(category)
                                        >
                                            <section class="app-group">
                                                {category
                                                    .map(|cat| {
                                                        view! {
                                                            <h2 class="group-title">
                                                                {move || t().standard_category(cat)}
                                                            </h2>
                                                        }
                                                    })}
                                                <div class="app-list">
                                                    <For
                                                        each=move || {
                                                            grouped.with(|map| {
                                                                map.get(&category).cloned().unwrap_or_default()
                                                            })
                                                        }
                                                        key=|app| (Arc::clone(&app.id), row_fingerprint(app))
                                                        let(app)
                                                    >
                                                        <AppRow app=app selected_id=selected_id />
                                                    </For>
                                                </div>
                                            </section>
                                        </For>
                                    </Show>
                                </div>
                            },
                        )
                    }}
                </div>

                {move || {
                    show_list()
                        .then(|| selected.get())
                        .flatten()
                        .map(|app| {
                            view! {
                                <DetailsPanel
                                    app=app
                                    selected_id=selected_id
                                    busy_app=busy_app.read_only()
                                    setting_mime=setting_mime.read_only()
                                    on_uninstall=on_uninstall
                                    on_rename_binary=on_rename_binary
                                    on_set_default=on_set_default
                                    edit_target=edit_target
                                />
                            }
                        })
                }}
            </main>

            {move || {
                error
                    .get()
                    .map(|message| {
                        view! {
                            <div class="toast error">
                                <span>{message}</span>
                                <button on:click=move |_| error.set(None)>"×"</button>
                            </div>
                        }
                    })
            }}

            <InstallDialog open=install_open apps=apps />

            <EditAppDialog target=edit_target apps=apps selected_id=selected_id />
        </div>
    }
}

#[component]
pub fn App() -> impl IntoView {
    let boot = OnceResource::new(server_fns::get_boot_data());
    let apps = Resource::new(|| (), |()| server_fns::list_apps());
    let locations = Resource::new(|| (), |()| server_fns::get_locations());
    let error = RwSignal::new(Option::<String>::None);
    let standalone_dismissed = RwSignal::new(false);
    let standalone_open = RwSignal::new(true);

    Effect::new(move |_| {
        apps.with(|state| {
            if let Some(Err(err)) = state {
                error.set(Some(error_message(err)));
            }
        });
    });

    Effect::new(move |_| {
        locations.with(|state| {
            if let Some(Err(err)) = state {
                error.set(Some(error_message(err)));
            }
        });
    });

    let on_open_library = Callback::new(move |()| {
        spawn_local(async move {
            if let Err(err) = server_fns::open_main_window().await {
                error.set(Some(error_message(&err)));
            }
            standalone_dismissed.set(true);
            apps.refetch();
            locations.refetch();
        });
    });

    view! {
        <Transition fallback=|| {
            view! { <div class="boot-screen"></div> }
        }>
            {Suspend::new(async move {
                let boot_data = match boot.await {
                    Ok(data) => data,
                    Err(err) => {
                        error.set(Some(error_message(&err)));
                        BootData {
                            settings: Settings::default(),
                            system_locale: Box::from("en-US"),
                            launch_install_target: None,
                        }
                    }
                };
                let initial_locale = {
                    let tag = boot_data
                        .settings
                        .locale
                        .as_deref()
                        .filter(|tag| !tag.is_empty())
                        .unwrap_or(&boot_data.system_locale);
                    Locale::from_tag(tag)
                };
                let settings = RwSignal::new(boot_data.settings);
                let locale = i18n::provide_locale(initial_locale);
                Effect::new(move |_| sync_document_lang(locale.get().tag()));
                let launch_target = boot_data.launch_install_target;
                let _ = apps.by_ref().await;
                move || {
                    if let Some(target) = launch_target
                        .as_ref()
                        .filter(|_| !standalone_dismissed.get())
                    {
                        Either::Left(
                            view! {
                                <div class="standalone-shell">
                                    <InstallDialog
                                        open=standalone_open
                                        apps=apps
                                        initial_source=target.clone()
                                        standalone=true
                                        on_open_library=on_open_library
                                    />
                                </div>
                            },
                        )
                    } else {
                        Either::Right(
                            view! {
                                <MainApp
                                    apps=apps
                                    settings=settings
                                    locations=locations
                                    error=error
                                />
                            },
                        )
                    }
                }
            })}
        </Transition>
    }
}

#[component]
fn AppRow(app: Arc<AppInfo>, selected_id: RwSignal<Option<Arc<str>>>) -> impl IntoView {
    let t = i18n::use_translation();
    let id = Arc::clone(&app.id);
    let name = Arc::clone(&app.name);
    let subtitle = app
        .comment
        .clone()
        .or_else(|| app.generic_name.clone())
        .unwrap_or_else(|| Arc::clone(&app.id));
    let icon = app.icon.clone();
    let version = app.version.clone();
    let managed = app.managed;

    view! {
        <button
            class="app-row"
            class:active={
                let id = Arc::clone(&id);
                move || selected_id.with(|cur| cur.as_deref() == Some(id.as_ref()))
            }
            on:click=move |_| selected_id.set(Some(Arc::clone(&id)))
        >
            <span class="app-icon">
                {match icon {
                    Some(source) => Either::Left(view! { <img src=source alt="" /> }),
                    None => {
                        Either::Right(
                            view! {
                                <span class="icon-placeholder">{format::initials(&name)}</span>
                            },
                        )
                    }
                }}
            </span>
            <span class="app-text">
                <span class="app-name">{name}</span>
                <span class="app-sub">{subtitle}</span>
            </span>
            <span class="app-badges">
                {managed
                    .then(|| {
                        view! { <span class="badge">{move || t().details.managed}</span> }
                    })}
                {version.map(|version| view! { <span class="badge muted">{version}</span> })}
            </span>
        </button>
    }
}

#[component]
fn DetailsPanel(
    app: Arc<AppInfo>,
    selected_id: RwSignal<Option<Arc<str>>>,
    busy_app: ReadSignal<Option<Arc<str>>>,
    setting_mime: ReadSignal<Option<(Arc<str>, Arc<str>)>>,
    on_uninstall: Callback<Arc<str>>,
    on_rename_binary: Callback<Arc<str>>,
    on_set_default: Callback<(Arc<str>, Arc<str>)>,
    edit_target: RwSignal<Option<Arc<AppInfo>>>,
) -> impl IntoView {
    let t = i18n::use_translation();
    let name = Arc::clone(&app.name);
    let comment = app.comment.clone();
    let icon = app.icon.clone();
    let source = app.source;
    let version = app.version.clone();
    let executable = app.executable.clone();
    let desktop_file = app.desktop_file.clone();
    let categories = if app.desktop_categories.is_empty() {
        app.categories
            .iter()
            .map(|cat| cat.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        app.desktop_categories
            .iter()
            .map(|cat| cat.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let managed = app.managed;
    let mismatched_bin = managed
        .then(|| {
            app.bin_link
                .as_deref()
                .and_then(|path| path.rsplit('/').next())
                .filter(|&bin_name| !bin_name.is_empty() && bin_name != app.id.as_ref())
                .map(|bin_name| format!("{bin_name} → {}", app.id))
        })
        .flatten();
    let is_busy = Memo::new({
        let id = Arc::clone(&app.id);
        move |_| busy_app.with(|active| active.as_deref() == Some(id.as_ref()))
    });

    let mime_view = if app.mime_types.is_empty() {
        Either::Left(view! { <p class="muted">{move || t().details.no_mime}</p> })
    } else {
        Either::Right(
            app.mime_types
                .iter()
                .map(|mime| {
                    let is_default = app.default_mime_types.contains(mime.as_ref());
                    view! {
                        <div class="mime-row">
                            <span class="mono">{Arc::clone(mime)}</span>
                            {if is_default {
                                Either::Left(
                                    view! {
                                        <span class="badge">{move || t().details.is_default}</span>
                                    },
                                )
                            } else {
                                Either::Right(
                                    view! {
                                        <button
                                            disabled={
                                                let id = Arc::clone(&app.id);
                                                let mime = Arc::clone(mime);
                                                move || {
                                                    setting_mime
                                                        .with(|active| {
                                                            active
                                                                .as_ref()
                                                                .is_some_and(|(active_id, active_mime)| {
                                                                    active_id.as_ref() == id.as_ref()
                                                                        && active_mime.as_ref() == mime.as_ref()
                                                                })
                                                        })
                                                }
                                            }
                                            on:click={
                                                let id = Arc::clone(&app.id);
                                                let mime = Arc::clone(mime);
                                                move |_| {
                                                    on_set_default.run((Arc::clone(&id), Arc::clone(&mime)));
                                                }
                                            }
                                        >
                                            {move || t().details.set_default}
                                        </button>
                                    },
                                )
                            }}
                        </div>
                    }
                })
                .collect_view(),
        )
    };

    view! {
        <aside class="details">
            <header class="details-header">
                <div class="details-title">
                    {icon.map(|source| view! { <img src=source alt="" /> })} <h2>{name}</h2>
                </div>
                <button class="icon-button" on:click=move |_| selected_id.set(None)>
                    "×"
                </button>
            </header>

            {comment.map(|comment| view! { <p class="muted">{comment}</p> })}

            <dl class="meta">
                <dt>{move || t().details.source}</dt>
                <dd>{move || t().app_source(source)}</dd>
                <dt>{move || t().details.version}</dt>
                <dd>
                    {match version {
                        Some(v) => Either::Left(v),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t().details.executable}</dt>
                <dd class="mono">
                    {match executable {
                        Some(e) => Either::Left(e),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t().details.desktop_file}</dt>
                <dd class="mono">
                    {match desktop_file {
                        Some(p) => Either::Left(p),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t().details.categories}</dt>
                <dd>{categories}</dd>
            </dl>

            <div class="mime-list">
                <h3>{move || t().details.mime}</h3>
                {mime_view}
            </div>

            <div class="details-actions">
                <button
                    disabled=move || is_busy.get()
                    on:click={
                        let app = Arc::clone(&app);
                        move |_| edit_target.set(Some(Arc::clone(&app)))
                    }
                >
                    {move || t().details.edit}
                </button>
                {mismatched_bin
                    .map(|arrow| {
                        view! {
                            <button
                                title=arrow
                                disabled=move || is_busy.get()
                                on:click={
                                    let id = Arc::clone(&app.id);
                                    move |_| on_rename_binary.run(Arc::clone(&id))
                                }
                            >
                                {move || t().details.rename_binary}
                            </button>
                        }
                    })}
                {managed
                    .then(move || {
                        view! {
                            <button
                                class="danger"
                                disabled=move || is_busy.get()
                                on:click=move |_| on_uninstall.run(Arc::clone(&app.id))
                            >
                                {move || t().details.uninstall}
                            </button>
                        }
                    })}
            </div>
        </aside>
    }
}
