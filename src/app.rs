//! Main application shell: navigation, application list and details panel.

use std::collections::BTreeMap;

use api_types::{
    AppInfo,
    AppSource,
    Settings,
    UpdateAppRequest,
    extra_categories,
    standard_categories,
};
use leptos::either::either;
use leptos::prelude::*;
use leptos::task::spawn_local;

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

#[component]
fn MainApp(
    apps: RwSignal<Vec<AppInfo>>,
    settings: RwSignal<Settings>,
    locale: RwSignal<Locale>,
    locations: ReadSignal<Vec<(String, String)>>,
    reload_apps: Callback<()>,
    reload_locations: Callback<()>,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let (query, set_query) = signal(String::new());
    let (section, set_section) = signal(Section::Installed);
    let selected_id = RwSignal::new(Option::<Box<str>>::None);
    let (category_filter, set_category_filter) = signal(Option::<CategoryFilter>::None);
    let extra_categories_open = RwSignal::new(false);
    let extra_category_query = RwSignal::new(String::new());
    let install_open = RwSignal::new(false);
    let edit_target = RwSignal::new(Option::<AppInfo>::None);
    let busy_app = RwSignal::new(Option::<Box<str>>::None);
    let setting_mime = RwSignal::new(Option::<(Box<str>, Box<str>)>::None);

    let on_settings_saved = Callback::new(move |()| {
        reload_apps.run(());
        reload_locations.run(());
    });

    let on_uninstall = Callback::new(move |id: Box<str>| {
        if busy_app.get_untracked().is_some() {
            return;
        }
        busy_app.set(Some(id.clone()));
        spawn_local(async move {
            match api::uninstall_app(&id).await {
                Ok(()) => {
                    apps.update(|list| list.retain(|app| app.id != id));
                    if selected_id
                        .get_untracked()
                        .as_deref()
                        .is_some_and(|cur| cur == id.as_ref())
                    {
                        selected_id.set(None);
                    }
                    reload_apps.run(());
                }
                Err(message) => error.set(Some(message)),
            }
            busy_app.set(None);
        });
    });

    let on_rename_binary = Callback::new(move |id: Box<str>| {
        if busy_app.get_untracked().is_some() {
            return;
        }
        busy_app.set(Some(id.clone()));
        spawn_local(async move {
            let request = UpdateAppRequest {
                id: id.clone(),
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

    let on_set_default = Callback::new(move |(id, mime): (Box<str>, Box<str>)| {
        if setting_mime.get_untracked().is_some() {
            return;
        }
        setting_mime.set(Some((id.clone(), mime.clone())));
        spawn_local(async move {
            match api::set_default_handler(&id, &mime).await {
                Ok(()) => {
                    apps.update(|list| {
                        for app in list.iter_mut() {
                            if app.id == id {
                                app.default_mime_types.insert(mime.clone());
                            } else {
                                app.default_mime_types.shift_remove(mime.as_ref());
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
        let id = selected_id.get()?;
        apps.get().into_iter().find(|app| app.id == id)
    });

    let active_view = Memo::new(move |_| match section.get() {
        Section::Settings => ActiveView::Settings,
        Section::System => ActiveView::System,
        Section::Installed | Section::Managed => ActiveView::List,
    });

    let filtered = Memo::new(move |_| {
        let query = query.get().to_lowercase();
        let managed_only = section.get() == Section::Managed;
        let category = category_filter.get();
        apps.get()
            .into_iter()
            .filter(|app| {
                let matches_category = match category.as_ref() {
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
            .collect::<Vec<_>>()
    });

    let grouped = Memo::new(move |_| {
        let mut groups: BTreeMap<Box<str>, Vec<AppInfo>> = BTreeMap::new();
        if settings.get().group_by_category {
            for app in filtered.get() {
                let category = app
                    .categories
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Other".into());
                groups.entry(category).or_default().push(app);
            }
        } else {
            let items = filtered.get();
            if !items.is_empty() {
                groups.insert("".into(), items);
            }
        }
        groups
    });

    let category_options = Memo::new(move |_| standard_categories(&apps.get()));

    let extra_category_options = Memo::new(move |_| extra_categories(&apps.get()));

    let filtered_extra_categories = Memo::new(move |_| {
        let filter = extra_category_query.get().trim().to_lowercase();
        let all = extra_category_options.get();
        if filter.is_empty() {
            all
        } else {
            all.into_iter()
                .filter(|cat| cat.to_lowercase().contains(&filter))
                .collect()
        }
    });

    Effect::new(move |_| {
        let standard = category_options.get();
        let extras = extra_category_options.get();
        match category_filter.get_untracked() {
            Some(CategoryFilter::Standard(current)) if !standard.contains(&current) => {
                set_category_filter.set(None);
            }
            Some(CategoryFilter::Extra(current)) if !extras.contains(&current) => {
                set_category_filter.set(None);
            }
            _ => {}
        }
    });

    let nav_button = move |target: Section, key: &'static str| {
        view! {
            <button
                class="nav-item"
                class:active=move || section.get() == target
                on:click=move |_| {
                    set_section.set(target);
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
                            class:active=move || category_filter.get().is_none()
                            on:click=move |_| set_category_filter.set(None)
                        >
                            {move || t(locale.get(), "category.all")}
                        </button>
                        <For
                            each=move || category_options.get()
                            key=|category| category.clone()
                            let:category
                        >
                            {
                                let for_active = category.clone();
                                let for_click = category.clone();
                                let for_label = category.clone();
                                view! {
                                    <button
                                        class="chip"
                                        class:active=move || {
                                            matches!(
                                                category_filter.get(),
                                                Some(CategoryFilter::Standard(ref it))
                                                if it.as_ref() == for_active.as_ref()
                                            )
                                        }
                                        on:click=move |_| {
                                            set_category_filter
                                                .set(Some(CategoryFilter::Standard(for_click.clone())))
                                        }
                                    >
                                        {move || {
                                            t(locale.get(), &format!("category.{for_label}"))
                                        }}
                                    </button>
                                }
                            }
                        </For>
                        <Show when=move || !extra_category_options.with(Vec::is_empty)>
                            <button
                                class="chip chip-toggle"
                                class:active=move || {
                                    matches!(category_filter.get(), Some(CategoryFilter::Extra(_)))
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
                                    <span>{move || extra_category_options.with(Vec::len)}</span>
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
                                        Some(CategoryFilter::Extra(active)) => {
                                            Some(
                                                view! {
                                                    <button
                                                        class="chip active"
                                                        on:click=move |_| extra_categories_open.set(true)
                                                    >
                                                        {active.to_string()}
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
                                        placeholder=move || {
                                            t(locale.get(), "category.filterPlaceholder")
                                        }
                                        prop:value=move || extra_category_query.get()
                                        on:input=move |event| {
                                            extra_category_query.set(event_target_value(&event))
                                        }
                                    />
                                    <div class="extra-categories-list">
                                        <For
                                            each=move || filtered_extra_categories.get()
                                            key=|category| category.clone()
                                            let:category
                                        >
                                            {
                                                let for_active = category.clone();
                                                let for_click = category.clone();
                                                view! {
                                                    <button
                                                        class="chip"
                                                        class:active=move || {
                                                            matches!(
                                                                category_filter.get(),
                                                                Some(CategoryFilter::Extra(ref it))
                                                                if it.as_ref() == for_active.as_ref()
                                                            )
                                                        }
                                                        on:click=move |_| {
                                                            set_category_filter
                                                                .set(Some(CategoryFilter::Extra(for_click.clone())))
                                                        }
                                                    >
                                                        {category.to_string()}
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
                                            set_query.set(event_target_value(&event))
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
                                        let:category
                                    >
                                        {
                                            let cat_for_items = category.clone();
                                            let cat_for_label = category.clone();
                                            let show_header = !category.is_empty();
                                            view! {
                                                <section class="app-group">
                                                    {show_header
                                                        .then(|| {
                                                            view! {
                                                                <h2 class="group-title">
                                                                    {move || {
                                                                        t(locale.get(), &format!("category.{cat_for_label}"))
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
                                                            key=|app| {
                                                                (
                                                                    app.id.clone(),
                                                                    app.name.clone(),
                                                                    app.comment.clone(),
                                                                    app.generic_name.clone(),
                                                                    app.version.clone(),
                                                                    app.icon.clone(),
                                                                    app.managed,
                                                                )
                                                            }
                                                            let:app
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
    let apps = RwSignal::new(Vec::<AppInfo>::new());
    let settings = RwSignal::new(Settings::default());
    let locale = RwSignal::new(Locale::EnUs);
    let (locations, set_locations) = signal(Vec::<(String, String)>::new());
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
                Ok(found) => set_locations.set(found),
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
                        .clone()
                        .or(system_locale.map(|s| s.into()))
                        .unwrap_or_default();
                    locale.set(Locale::from_tag(&tag));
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

    view! {
        {move || {
            if !boot_ready.get() {
                view! { <div class="boot-screen"></div> }.into_any()
            } else if let Some(target) = standalone_install_target.get() {
                view! {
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
                }
                    .into_any()
            } else {
                view! {
                    <MainApp
                        apps=apps
                        settings=settings
                        locale=locale
                        locations=locations
                        reload_apps=reload_apps
                        reload_locations=reload_locations
                        error=error
                    />
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn AppRow(
    app: AppInfo,
    selected_id: RwSignal<Option<Box<str>>>,
    locale: ReadSignal<Locale>,
) -> impl IntoView {
    let id = app.id.clone();
    let name = app.name.clone();
    let subtitle = app
        .comment
        .clone()
        .or_else(|| app.generic_name.clone())
        .unwrap_or_else(|| app.id.clone());
    let icon = app.icon.clone();
    let version = app.version.clone();
    let managed = app.managed;
    let initials = format::initials(&name);

    view! {
        <button class="app-row" on:click=move |_| selected_id.set(Some(id.clone()))>
            <span class="app-icon">
                {match icon {
                    Some(source) => view! { <img src=source.to_string() alt="" /> }.into_any(),
                    None => view! { <span class="icon-placeholder">{initials}</span> }.into_any(),
                }}
            </span>
            <span class="app-text">
                <span class="app-name">{name.to_string()}</span>
                <span class="app-sub">{subtitle.to_string()}</span>
            </span>
            <span class="app-badges">
                {managed
                    .then(|| {
                        view! {
                            <span class="badge">{move || t(locale.get(), "details.managed")}</span>
                        }
                    })}
                {version
                    .map(|version| {
                        view! { <span class="badge muted">{version.to_string()}</span> }
                    })}
            </span>
        </button>
    }
}

#[component]
fn DetailsPanel(
    app: AppInfo,
    locale: ReadSignal<Locale>,
    selected_id: RwSignal<Option<Box<str>>>,
    busy_app: ReadSignal<Option<Box<str>>>,
    setting_mime: ReadSignal<Option<(Box<str>, Box<str>)>>,
    on_uninstall: Callback<Box<str>>,
    on_rename_binary: Callback<Box<str>>,
    on_set_default: Callback<(Box<str>, Box<str>)>,
    edit_target: RwSignal<Option<AppInfo>>,
) -> impl IntoView {
    let app_for_edit = app.clone();
    let id = app.id.clone();
    let name = app.name.clone();
    let comment = app.comment.clone();
    let icon = app.icon.clone();
    let source = app.source;
    let version = app.version.clone().unwrap_or_else(|| "–".into());
    let executable = app.executable.clone().unwrap_or_else(|| "–".into());
    let desktop_file = app.desktop_file.clone().unwrap_or_else(|| "–".into());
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
    let mime_types = app.mime_types.clone();
    let default_mime_types = app.default_mime_types.clone();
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
    let busy_id = id.clone();
    let is_busy = Memo::new(move |_| {
        busy_app
            .get()
            .as_deref()
            .is_some_and(|active| active == busy_id.as_ref())
    });
    let uninstall_id = id.clone();
    let rename_bin_id = id.clone();

    view! {
        <aside class="details">
            <header class="details-header">
                <div class="details-title">
                    {icon.map(|source| view! { <img src=source.to_string() alt="" /> })}
                    <h2>{name.to_string()}</h2>
                </div>
                <button class="icon-button" on:click=move |_| selected_id.set(None)>
                    "×"
                </button>
            </header>

            {comment.map(|comment| view! { <p class="muted">{comment.to_string()}</p> })}

            <dl class="meta">
                <dt>{move || t(locale.get(), "details.source")}</dt>
                <dd>{move || t(locale.get(), source_key(source))}</dd>
                <dt>{move || t(locale.get(), "details.version")}</dt>
                <dd>{version.to_string()}</dd>
                <dt>{move || t(locale.get(), "details.executable")}</dt>
                <dd class="mono">{executable.to_string()}</dd>
                <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                <dd class="mono">{desktop_file.to_string()}</dd>
                <dt>{move || t(locale.get(), "details.categories")}</dt>
                <dd>{categories}</dd>
            </dl>

            <div class="mime-list">
                <h3>{move || t(locale.get(), "details.mime")}</h3>
                {if mime_types.is_empty() {
                    view! { <p class="muted">{move || t(locale.get(), "details.noMime")}</p> }
                        .into_any()
                } else {
                    mime_types
                        .into_iter()
                        .map(|mime| {
                            let is_default = default_mime_types.contains(mime.as_ref());
                            let handler_id = id.clone();
                            let handler_mime = mime.clone();
                            let busy_id = id.clone();
                            let busy_mime = mime.clone();
                            view! {
                                <div class="mime-row">
                                    <span class="mono">{mime.to_string()}</span>
                                    {if is_default {
                                        view! {
                                            <span class="badge">
                                                {move || t(locale.get(), "details.isDefault")}
                                            </span>
                                        }
                                            .into_any()
                                    } else {
                                        view! {
                                            <button
                                                disabled=move || {
                                                    setting_mime
                                                        .get()
                                                        .as_ref()
                                                        .is_some_and(|(active_id, active_mime)| {
                                                            active_id.as_ref() == busy_id.as_ref()
                                                                && active_mime.as_ref() == busy_mime.as_ref()
                                                        })
                                                }
                                                on:click=move |_| {
                                                    on_set_default
                                                        .run((handler_id.clone(), handler_mime.clone()));
                                                }
                                            >
                                                {move || t(locale.get(), "details.setDefault")}
                                            </button>
                                        }
                                            .into_any()
                                    }}
                                </div>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>

            <div class="details-actions">
                <button
                    disabled=move || is_busy.get()
                    on:click=move |_| edit_target.set(Some(app_for_edit.clone()))
                >
                    {move || t(locale.get(), "details.edit")}
                </button>
                {mismatched_bin
                    .map(|arrow| {
                        view! {
                            <button
                                title=arrow
                                disabled=move || is_busy.get()
                                on:click=move |_| on_rename_binary.run(rename_bin_id.clone())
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
                                on:click=move |_| on_uninstall.run(uninstall_id.clone())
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
