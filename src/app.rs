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
    AppSource,
    Settings,
    UpdateAppRequest,
    extra_categories,
    standard_categories,
};
use leptos::either::{
    Either,
    EitherOf3,
    either,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_use_signal_debounce_throttle::signal_debounced;

use crate::components::edit_dialog::EditAppDialog;
use crate::components::install_dialog::InstallDialog;
use crate::components::settings_panel::SettingsPanel;
use crate::components::system_packages::SystemPackages;
use crate::i18n::{
    Locale,
    t,
};
use crate::{
    api,
    format,
};

const SEARCH_DEBOUNCE_MS: f64 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Installed,
    Managed,
    System,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    List,
    System,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CategoryFilter {
    Standard(Box<str>),
    Extra(Box<str>),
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

#[component]
fn MainApp(
    apps: RwSignal<Vec<Arc<AppInfo>>>,
    settings: RwSignal<Settings>,
    locale: RwSignal<Locale>,
    locations: ReadSignal<Vec<(Arc<str>, Arc<str>)>>,
    reload_apps: Callback<()>,
    reload_locations: Callback<()>,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let debounced_query: Signal<String> = signal_debounced(query, SEARCH_DEBOUNCE_MS);
    let section = RwSignal::new(Section::Installed);
    let selected_id = RwSignal::new(Option::<Arc<str>>::None);
    let category_filter = RwSignal::new(Option::<CategoryFilter>::None);
    let extra_categories_open = RwSignal::new(false);
    let extra_category_query = RwSignal::new(String::new());
    let debounced_extra_query: Signal<String> =
        signal_debounced(extra_category_query, SEARCH_DEBOUNCE_MS);
    let install_open = RwSignal::new(false);
    let edit_target = RwSignal::new(Option::<Arc<AppInfo>>::None);
    let busy_app = RwSignal::new(Option::<Arc<str>>::None);
    let setting_mime = RwSignal::new(Option::<(Arc<str>, Arc<str>)>::None);

    let on_settings_saved = Callback::new(move |()| {
        reload_apps.run(());
        reload_locations.run(());
    });

    let on_uninstall = Callback::new(move |id: Arc<str>| {
        if busy_app.with_untracked(Option::is_some) {
            return;
        }
        busy_app.set(Some(Arc::clone(&id)));
        spawn_local(async move {
            match api::uninstall_app(&id).await {
                Ok(()) => {
                    apps.update(|list| list.retain(|app| app.id != id));
                    if selected_id.with_untracked(|cur| cur.as_deref() == Some(&*id)) {
                        selected_id.set(None);
                    }
                    reload_apps.run(());
                }
                Err(message) => error.set(Some(message)),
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
            match api::update_app(&request).await {
                Ok(updated) => {
                    apps.update(|list| {
                        if let Some(existing) = list.iter_mut().find(|app| app.id == id) {
                            *existing = updated;
                        }
                    });
                    reload_apps.run(());
                }
                Err(message) => error.set(Some(message)),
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
            match api::set_default_handler(&id, &mime).await {
                Ok(()) => {
                    apps.update(|list| {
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
                    });
                    reload_apps.run(());
                }
                Err(message) => error.set(Some(message)),
            }
            setting_mime.set(None);
        });
    });

    let selected = Memo::new(move |_| {
        selected_id.with(|id| {
            let id = id.as_deref()?;
            apps.with(|apps| {
                apps.iter()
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
        category_filter.with(|category| {
            apps.with(|apps| {
                apps.iter()
                    .filter(|app| {
                        let matches_category = match category {
                            None => true,
                            Some(CategoryFilter::Standard(wanted)) => {
                                app.categories.contains(wanted.as_ref())
                            }
                            Some(CategoryFilter::Extra(wanted)) => {
                                app.desktop_categories.contains(wanted.as_ref())
                            }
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
        })
    });

    let grouped = Memo::new(move |_| {
        let mut groups: BTreeMap<Box<str>, Vec<Arc<AppInfo>>> = BTreeMap::new();
        if settings.with(|s| s.group_by_category) {
            filtered.with(|filtered| {
                for app in filtered {
                    let category = app.categories.first().map(Box::as_ref).unwrap_or("Other");
                    if let Some(bucket) = groups.get_mut(category) {
                        bucket.push(Arc::clone(app));
                    } else {
                        groups.insert(Box::from(category), vec![Arc::clone(app)]);
                    }
                }
            });
        } else {
            let items = filtered.get();
            if !items.is_empty() {
                groups.insert(Box::from(""), items);
            }
        }
        groups
    });

    let category_options = Memo::new(move |_| apps.with(|apps| standard_categories(apps)));

    let extra_category_options = Memo::new(move |_| apps.with(|apps| extra_categories(apps)));

    let filtered_extra_categories = Memo::new(move |_| {
        let filter = debounced_extra_query.with(|q| q.trim().to_lowercase());
        if filter.is_empty() {
            extra_category_options.get()
        } else {
            extra_category_options.with(|all| {
                all.iter()
                    .filter(|cat| cat.to_lowercase().contains(&filter))
                    .cloned()
                    .collect()
            })
        }
    });

    Effect::new(move |_| {
        category_options.track();
        extra_category_options.track();
        let should_clear = category_filter.with_untracked(|filter| match filter {
            Some(CategoryFilter::Standard(current)) => {
                category_options.with_untracked(|standard| !standard.contains(current))
            }
            Some(CategoryFilter::Extra(current)) => {
                extra_category_options.with_untracked(|extras| !extras.contains(current))
            }
            None => false,
        });
        if should_clear {
            category_filter.set(None);
        }
    });

    let nav_button = move |target: Section, key: &'static str| {
        view! {
            <button
                class="nav-item"
                class:active=move || section.get() == target
                on:click=move |_| {
                    section.set(target);
                    if matches!(target, Section::Installed | Section::Managed) {
                        reload_apps.run(());
                    }
                }
            >
                {move || t(locale.get(), key)}
            </button>
        }
    };

    let show_list = move || active_view.get() == ActiveView::List;

    view! {
        <div class="shell">
            <aside class="sidebar">
                <div class="brand">
                    <img class="brand-logo" src="icon.svg" alt="" width="40" height="40" />
                    <div>
                        <h1>{move || t(locale.get(), "app.title")}</h1>
                        <p>{move || t(locale.get(), "app.subtitle")}</p>
                    </div>
                </div>

                <nav class="nav">
                    {nav_button(Section::Installed, "nav.installed")}
                    {nav_button(Section::Managed, "nav.managed")}
                    {nav_button(Section::System, "nav.system")}
                    {nav_button(Section::Settings, "nav.settings")}
                </nav>

                <div class="categories">
                    <h2>{move || t(locale.get(), "nav.categories")}</h2>
                    <Show when=show_list>
                        <button
                            class="chip"
                            class:active=move || category_filter.with(Option::is_none)
                            on:click=move |_| category_filter.set(None)
                        >
                            {move || t(locale.get(), "category.all")}
                        </button>
                        <For
                            each=move || category_options.get()
                            key=|category| category.clone()
                            let(category)
                        >
                            {
                                let for_active = category.clone();
                                let for_click = category.clone();
                                view! {
                                    <button
                                        class="chip"
                                        class:active=move || {
                                            category_filter
                                                .with(|filter| {
                                                    matches!(
                                                        filter,
                                                        Some(CategoryFilter::Standard(it))
                                                        if *it == for_active
                                                    )
                                                })
                                        }
                                        on:click=move |_| {
                                            category_filter
                                                .set(Some(CategoryFilter::Standard(for_click.clone())));
                                        }
                                    >
                                        {move || {
                                            t(locale.get(), &format!("category.{category}"))
                                        }}
                                    </button>
                                }
                            }
                        </For>
                        <Show when=move || extra_category_options.with(|it| !it.is_empty())>
                            <button
                                class="chip chip-toggle"
                                class:active=move || {
                                    category_filter
                                        .with(|filter| {
                                            matches!(filter, Some(CategoryFilter::Extra(_)))
                                        })
                                }
                                aria-expanded=move || {
                                    if extra_categories_open.get() { "true" } else { "false" }
                                }
                                on:click=move |_| {
                                    extra_categories_open.update(|open| *open = !*open);
                                }
                            >
                                <span>{move || t(locale.get(), "category.more")}</span>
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
                                    .then(|| {
                                        category_filter
                                            .with(|filter| match filter {
                                                Some(CategoryFilter::Extra(active)) => {
                                                    let label = active.to_string();
                                                    Some(
                                                        view! {
                                                            <button
                                                                class="chip active"
                                                                on:click=move |_| extra_categories_open.set(true)
                                                            >
                                                                {label}
                                                            </button>
                                                        },
                                                    )
                                                }
                                                _ => None,
                                            })
                                    })
                                    .flatten()
                            }}
                            <Show when=move || extra_categories_open.get()>
                                <div class="extra-categories">
                                    <input
                                        type="search"
                                        class="extra-categories-search"
                                        placeholder=move || {
                                            t(locale.get(), "category.filterPlaceholder")
                                        }
                                        prop:value=move || extra_category_query.get()
                                        on:input=move |event| {
                                            extra_category_query.set(event_target_value(&event));
                                        }
                                    />
                                    <div class="extra-categories-list">
                                        <For
                                            each=move || filtered_extra_categories.get()
                                            key=|category| category.clone()
                                            let(category)
                                        >
                                            {
                                                let for_active = category.clone();
                                                let for_click = category.clone();
                                                let label = String::from(category);
                                                view! {
                                                    <button
                                                        class="chip"
                                                        class:active=move || {
                                                            category_filter
                                                                .with(|it| {
                                                                    matches!(
                                                                        it,
                                                                        Some(CategoryFilter::Extra(it))
                                                                        if *it == for_active
                                                                    )
                                                                })
                                                        }
                                                        on:click=move |_| {
                                                            category_filter
                                                                .set(Some(CategoryFilter::Extra(for_click.clone())));
                                                        }
                                                    >
                                                        {label}
                                                    </button>
                                                }
                                            }
                                        </For>
                                    </div>
                                </div>
                            </Show>
                        </Show>
                    </Show>
                </div>

                <button class="install-button" on:click=move |_| install_open.set(true)>
                    {move || t(locale.get(), "install.title")}
                </button>
            </aside>

            <main class="content">
                <header class="toolbar">
                    {move || {
                        show_list()
                            .then(|| {
                                view! {
                                    <input
                                        type="search"
                                        placeholder=move || t(locale.get(), "search.placeholder")
                                        prop:value=move || query.get()
                                        on:input=move |event| {
                                            query.set(event_target_value(&event));
                                        }
                                    />
                                    <button on:click=move |_| {
                                        reload_apps.run(())
                                    }>{move || t(locale.get(), "common.refresh")}</button>
                                }
                            })
                    }}
                </header>

                {move || {
                    either!(
                        active_view.get(),
                        ActiveView::Settings => view! {
                            <SettingsPanel
                                locale=locale
                                settings=settings
                                locations=locations
                                on_saved=on_settings_saved
                                set_error=error.write_only()
                            />
                        },
                        ActiveView::System => view! {
                            <SystemPackages locale=locale.read_only() set_error=error.write_only() />
                        },
                        ActiveView::List => view! {
                            <div class="app-groups">
                                <Show
                                    when=move || !grouped.with(BTreeMap::is_empty)
                                    fallback=move || {
                                        view! {
                                            <p class="empty">{move || t(locale.get(), "list.empty")}</p>
                                        }
                                    }
                                >
                                    <For
                                        each=move || {
                                            grouped.with(|map| map.keys().cloned().collect::<Vec<_>>())
                                        }
                                        key=|category| category.clone()
                                        let(category)
                                    >
                                        {
                                            let cat_for_items = category.clone();
                                            let show_header = !category.is_empty();
                                            view! {
                                                <section class="app-group">
                                                    {show_header
                                                        .then(|| {
                                                            view! {
                                                                <h2 class="group-title">
                                                                    {move || {
                                                                        t(locale.get(), &format!("category.{category}"))
                                                                    }}
                                                                </h2>
                                                            }
                                                        })}
                                                    <div class="app-list">
                                                        <For
                                                            each=move || {
                                                                grouped.with(|map| {
                                                                    map.get(&cat_for_items).cloned().unwrap_or_default()
                                                                })
                                                            }
                                                            key=|app| (Arc::clone(&app.id), row_fingerprint(app))
                                                            let(app)
                                                        >
                                                            <AppRow
                                                                app=app
                                                                selected_id=selected_id
                                                                locale=locale.read_only()
                                                            />
                                                        </For>
                                                    </div>
                                                </section>
                                            }
                                        }
                                    </For>
                                </Show>
                            </div>
                        },
                    )
                }}

                {move || {
                    selected
                        .get()
                        .map(|app| {
                            view! {
                                <DetailsPanel
                                    app=app
                                    locale=locale.read_only()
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

            <InstallDialog
                open=install_open
                locale=locale.read_only()
                apps=apps
                reload_apps=reload_apps
            />

            <EditAppDialog
                target=edit_target
                locale=locale.read_only()
                apps=apps
                selected_id=selected_id
                reload_apps=reload_apps
            />
        </div>
    }
}

#[component]
pub fn App() -> impl IntoView {
    let apps = RwSignal::new(Vec::<Arc<AppInfo>>::new());
    let settings = RwSignal::new(Settings::default());
    let locale = RwSignal::new(Locale::EnUs);
    let locations = RwSignal::new(Vec::<(Arc<str>, Arc<str>)>::new());
    let error = RwSignal::new(Option::<String>::None);
    let boot_ready = RwSignal::new(false);
    let standalone_install_target = RwSignal::new(Option::<Box<str>>::None);
    let standalone_open = RwSignal::new(true);

    let reload_apps = Callback::new(move |()| {
        spawn_local(async move {
            match api::list_apps().await {
                Ok(list) => {
                    if apps.with_untracked(|current| current != &list) {
                        apps.set(list);
                    }
                }
                Err(message) => error.set(Some(message)),
            }
        });
    });

    let reload_locations = Callback::new(move |()| {
        spawn_local(async move {
            match api::get_locations().await {
                Ok(found) => locations.set(found),
                Err(message) => error.set(Some(message)),
            }
        });
    });

    let on_open_library = Callback::new(move |()| {
        spawn_local(async move {
            if let Err(message) = api::open_main_window().await {
                error.set(Some(message));
            }
            standalone_install_target.set(None);
            reload_apps.run(());
            reload_locations.run(());
        });
    });

    Effect::new(move |_| {
        spawn_local(async move {
            let launch_target = api::get_launch_install_target().await.ok().flatten();
            let system_locale = api::get_system_locale().await.ok();
            match api::get_settings().await {
                Ok(stored) => {
                    let tag = stored
                        .locale
                        .as_deref()
                        .or(system_locale.as_deref())
                        .unwrap_or_default();
                    locale.set(Locale::from_tag(tag));
                    settings.set(stored);
                }
                Err(message) => error.set(Some(message)),
            }
            if let Some(target) = launch_target {
                standalone_install_target.set(Some(target));
                boot_ready.set(true);
                reload_apps.run(());
            } else {
                boot_ready.set(true);
                reload_apps.run(());
                reload_locations.run(());
            }
        });
    });

    move || {
        if !boot_ready.get() {
            EitherOf3::A(view! { <div class="boot-screen"></div> })
        } else if let Some(target) = standalone_install_target.get() {
            EitherOf3::B(view! {
                <div class="standalone-shell">
                    <InstallDialog
                        open=standalone_open
                        locale=locale.read_only()
                        apps=apps
                        reload_apps=reload_apps
                        initial_source=target
                        standalone=true
                        on_open_library=on_open_library
                    />
                </div>
            })
        } else {
            EitherOf3::C(view! {
                <MainApp
                    apps=apps
                    settings=settings
                    locale=locale
                    locations=locations.read_only()
                    reload_apps=reload_apps
                    reload_locations=reload_locations
                    error=error
                />
            })
        }
    }
}

#[component]
fn AppRow(
    app: Arc<AppInfo>,
    selected_id: RwSignal<Option<Arc<str>>>,
    locale: ReadSignal<Locale>,
) -> impl IntoView {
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
        <button class="app-row" on:click=move |_| selected_id.set(Some(Arc::clone(&id)))>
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
                        view! {
                            <span class="badge">{move || t(locale.get(), "details.managed")}</span>
                        }
                    })}
                {version.map(|version| view! { <span class="badge muted">{version}</span> })}
            </span>
        </button>
    }
}

#[component]
fn DetailsPanel(
    app: Arc<AppInfo>,
    locale: ReadSignal<Locale>,
    selected_id: RwSignal<Option<Arc<str>>>,
    busy_app: ReadSignal<Option<Arc<str>>>,
    setting_mime: ReadSignal<Option<(Arc<str>, Arc<str>)>>,
    on_uninstall: Callback<Arc<str>>,
    on_rename_binary: Callback<Arc<str>>,
    on_set_default: Callback<(Arc<str>, Arc<str>)>,
    edit_target: RwSignal<Option<Arc<AppInfo>>>,
) -> impl IntoView {
    let app_for_edit = Arc::clone(&app);
    let id = Arc::clone(&app.id);
    let name = Arc::clone(&app.name);
    let comment = app.comment.clone();
    let icon = app.icon.clone();
    let source = app.source;
    let version = app.version.clone();
    let executable = app.executable.clone();
    let desktop_file = app.desktop_file.clone();
    let categories = {
        let source = if app.desktop_categories.is_empty() {
            &app.categories
        } else {
            &app.desktop_categories
        };
        source
            .iter()
            .map(Box::as_ref)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let managed = app.managed;
    let mismatched_bin = managed
        .then(|| {
            app.bin_link
                .as_deref()
                .and_then(|path| path.rsplit('/').next())
                .filter(|bin_name| !bin_name.is_empty() && *bin_name != id.as_ref())
                .map(|bin_name| format!("{bin_name} → {id}"))
        })
        .flatten();
    let busy_id = Arc::clone(&id);
    let is_busy =
        Memo::new(move |_| busy_app.with(|active| active.as_deref() == Some(busy_id.as_ref())));
    let uninstall_id = Arc::clone(&id);
    let rename_bin_id = Arc::clone(&id);

    let mime_view = if app.mime_types.is_empty() {
        Either::Left(view! { <p class="muted">{move || t(locale.get(), "details.noMime")}</p> })
    } else {
        Either::Right(
            app.mime_types
                .iter()
                .map(|mime| {
                    let is_default = app.default_mime_types.contains(mime.as_ref());
                    let label = Arc::clone(mime);
                    view! {
                        <div class="mime-row">
                            <span class="mono">{label}</span>
                            {if is_default {
                                Either::Left(
                                    view! {
                                        <span class="badge">
                                            {move || t(locale.get(), "details.isDefault")}
                                        </span>
                                    },
                                )
                            } else {
                                let handler_id = Arc::clone(&id);
                                let handler_mime = Arc::clone(mime);
                                let busy_id = Arc::clone(&id);
                                let busy_mime = Arc::clone(mime);
                                Either::Right(
                                    view! {
                                        <button
                                            disabled=move || {
                                                setting_mime
                                                    .with(|active| {
                                                        active
                                                            .as_ref()
                                                            .is_some_and(|(active_id, active_mime)| {
                                                                active_id.as_ref() == busy_id.as_ref()
                                                                    && active_mime.as_ref() == busy_mime.as_ref()
                                                            })
                                                    })
                                            }
                                            on:click=move |_| {
                                                on_set_default
                                                    .run((Arc::clone(&handler_id), Arc::clone(&handler_mime)));
                                            }
                                        >
                                            {move || t(locale.get(), "details.setDefault")}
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
                <dt>{move || t(locale.get(), "details.source")}</dt>
                <dd>{move || t(locale.get(), source_key(source))}</dd>
                <dt>{move || t(locale.get(), "details.version")}</dt>
                <dd>
                    {match version {
                        Some(v) => Either::Left(v),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t(locale.get(), "details.executable")}</dt>
                <dd class="mono">
                    {match executable {
                        Some(e) => Either::Left(e),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                <dd class="mono">
                    {match desktop_file {
                        Some(p) => Either::Left(p),
                        None => Either::Right("–"),
                    }}
                </dd>
                <dt>{move || t(locale.get(), "details.categories")}</dt>
                <dd>{categories}</dd>
            </dl>

            <div class="mime-list">
                <h3>{move || t(locale.get(), "details.mime")}</h3>
                {mime_view}
            </div>

            <div class="details-actions">
                <button
                    disabled=move || is_busy.get()
                    on:click=move |_| edit_target.set(Some(Arc::clone(&app_for_edit)))
                >
                    {move || t(locale.get(), "details.edit")}
                </button>
                {mismatched_bin
                    .map(|arrow| {
                        view! {
                            <button
                                title=arrow
                                disabled=move || is_busy.get()
                                on:click=move |_| on_rename_binary.run(Arc::clone(&rename_bin_id))
                            >
                                {move || t(locale.get(), "details.renameBinary")}
                            </button>
                        }
                    })}
                {managed
                    .then(|| {
                        view! {
                            <button
                                class="danger"
                                disabled=move || is_busy.get()
                                on:click=move |_| on_uninstall.run(Arc::clone(&uninstall_id))
                            >
                                {move || t(locale.get(), "details.uninstall")}
                            </button>
                        }
                    })}
            </div>
        </aside>
    }
}

fn source_key(source: AppSource) -> &'static str {
    match source {
        AppSource::DesktopEntry => "source.desktopEntry",
        AppSource::ManagedAppImage => "source.managedAppImage",
        AppSource::ManagedArchive => "source.managedArchive",
        AppSource::SystemPackage => "source.systemPackage",
        AppSource::Flatpak => "source.flatpak",
    }
}
