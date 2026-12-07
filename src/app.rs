//! Main application shell: navigation, application list and details panel.

use std::collections::BTreeMap;

use api_types::{
    AppInfo,
    AppSource,
    Settings,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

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

#[component]
pub fn App() -> impl IntoView {
    let (apps, set_apps) = signal(Vec::<AppInfo>::new());
    let (settings, set_settings) = signal(Settings::default());
    let (locale, set_locale) = signal(Locale::EnUs);
    let (query, set_query) = signal(String::new());
    let (section, set_section) = signal(Section::Installed);
    let (selected, set_selected) = signal(Option::<AppInfo>::None);
    let (category_filter, set_category_filter) = signal(Option::<String>::None);
    let (locations, set_locations) = signal(Vec::<(String, String)>::new());
    let install_open = RwSignal::new(false);
    let (error, set_error) = signal(Option::<String>::None);

    let reload_apps = move || {
        spawn_local(async move {
            match api::list_apps().await {
                Ok(list) => set_apps.set(list),
                Err(message) => set_error.set(Some(message)),
            }
        });
    };

    Effect::new(move |_| {
        spawn_local(async move {
            let system_locale = api::get_system_locale().await.ok();
            match api::get_settings().await {
                Ok(stored) => {
                    let tag = stored.locale.clone().or(system_locale).unwrap_or_default();
                    set_locale.set(Locale::from_tag(&tag));
                    set_settings.set(stored);
                }
                Err(message) => set_error.set(Some(message)),
            }
            reload_apps();
            match api::get_locations().await {
                Ok(found) => set_locations.set(found),
                Err(message) => set_error.set(Some(message)),
            }
        });
    });

    let filtered = Memo::new(move |_| {
        let query = query.get().to_lowercase();
        let managed_only = section.get() == Section::Managed;
        let category = category_filter.get();
        apps.get()
            .into_iter()
            .filter(|app| {
                (!managed_only || app.managed)
                    && category
                        .as_ref()
                        .is_none_or(|wanted| app.categories.iter().any(|found| found == wanted))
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
        let mut groups: BTreeMap<String, Vec<AppInfo>> = BTreeMap::new();
        if settings.get().group_by_category {
            for app in filtered.get() {
                let category = app
                    .categories
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Other".to_owned());
                groups.entry(category).or_default().push(app);
            }
        } else {
            groups.insert(String::new(), filtered.get());
        }
        groups
    });

    let category_options = Memo::new(move |_| {
        let mut found: BTreeMap<String, ()> = BTreeMap::new();
        for app in apps.get() {
            for category in app.categories {
                found.insert(category, ());
            }
        }
        found.into_keys().collect::<Vec<_>>()
    });

    let nav_button = move |target: Section, key: &'static str| {
        view! {
            <button
                class="nav-item"
                class:active=move || section.get() == target
                on:click=move |_| set_section.set(target)
            >
                {move || t(locale.get(), key)}
            </button>
        }
    };

    let show_list = move || matches!(section.get(), Section::Installed | Section::Managed);

    view! {
        <div class="shell">
            <aside class="sidebar">
                <div class="brand">
                    <span class="brand-mark">"LAM"</span>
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
                    {move || {
                        show_list()
                            .then(|| {
                                let all = view! {
                                    <button
                                        class="chip"
                                        class:active=move || category_filter.get().is_none()
                                        on:click=move |_| set_category_filter.set(None)
                                    >
                                        {move || t(locale.get(), "category.all")}
                                    </button>
                                };
                                let items = category_options
                                    .get()
                                    .into_iter()
                                    .map(|category| {
                                        let for_class = category.clone();
                                        let for_click = category.clone();
                                        let for_label = category.clone();
                                        view! {
                                            <button
                                                class="chip"
                                                class:active=move || {
                                                    category_filter.get().as_deref()
                                                        == Some(for_class.as_str())
                                                }
                                                on:click=move |_| {
                                                    set_category_filter.set(Some(for_click.clone()))
                                                }
                                            >
                                                {move || {
                                                    t(locale.get(), &format!("category.{for_label}"))
                                                }}
                                            </button>
                                        }
                                    })
                                    .collect_view();
                                view! { <>{all}{items}</> }
                            })
                    }}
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
                                        on:input=move |event| set_query.set(event_target_value(&event))
                                    />
                                    <button on:click=move |_| reload_apps()>
                                        {move || t(locale.get(), "common.refresh")}
                                    </button>
                                }
                            })
                    }}
                </header>

                {move || match section.get() {
                    Section::Settings => {
                        view! {
                            <SettingsPanel
                                locale=locale
                                set_locale=set_locale
                                settings=settings
                                set_settings=set_settings
                                locations=locations
                                set_error=set_error
                            />
                        }
                            .into_any()
                    }
                    Section::System => {
                        view! { <SystemPackages locale=locale set_error=set_error /> }.into_any()
                    }
                    _ => {
                        view! {
                            <div class="app-groups">
                                {move || {
                                    let current_locale = locale.get();
                                    let groups = grouped.get();
                                    if groups.is_empty() {
                                        return view! {
                                            <p class="empty">{t(current_locale, "list.empty")}</p>
                                        }
                                            .into_any();
                                    }
                                    groups
                                        .into_iter()
                                        .map(|(category, items)| {
                                            let label = if category.is_empty() {
                                                String::new()
                                            } else {
                                                t(current_locale, &format!("category.{category}"))
                                                    .to_owned()
                                            };
                                            let show_header = !label.is_empty();
                                            view! {
                                                <section class="app-group">
                                                    {show_header
                                                        .then(|| {
                                                            view! { <h2 class="group-title">{label}</h2> }
                                                        })}
                                                    <div class="app-list">
                                                        <For
                                                            each=move || items.clone()
                                                            key=|app| app.id.clone()
                                                            let:app
                                                        >
                                                            {app_row(app, set_selected, locale)}
                                                        </For>
                                                    </div>
                                                </section>
                                            }
                                                .into_any()
                                        })
                                        .collect_view()
                                        .into_any()
                                }}
                            </div>
                        }
                            .into_any()
                    }
                }}

                {move || {
                    selected
                        .get()
                        .map(|app| {
                            details_panel(app, locale, set_selected, set_apps, set_error)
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
                                <button on:click=move |_| set_error.set(None)>"×"</button>
                            </div>
                        }
                    })
            }}

            <InstallDialog
                open=install_open
                locale=locale
                set_apps=set_apps
                set_error=set_error
            />
        </div>
    }
}

fn app_row(
    app: AppInfo,
    set_selected: WriteSignal<Option<AppInfo>>,
    locale: ReadSignal<Locale>,
) -> impl IntoView {
    let click_app = app.clone();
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
        <button class="app-row" on:click=move |_| set_selected.set(Some(click_app.clone()))>
            <span class="app-icon">
                {match icon {
                    Some(source) => view! { <img src=source alt="" /> }.into_any(),
                    None => {
                        view! { <span class="icon-placeholder">{initials}</span> }.into_any()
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

fn details_panel(
    app: AppInfo,
    locale: ReadSignal<Locale>,
    set_selected: WriteSignal<Option<AppInfo>>,
    set_apps: WriteSignal<Vec<AppInfo>>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let id = app.id.clone();
    let name = app.name.clone();
    let comment = app.comment.clone();
    let icon = app.icon.clone();
    let source = app.source;
    let version = app.version.clone().unwrap_or_else(|| "–".to_owned());
    let executable = app.executable.clone().unwrap_or_else(|| "–".to_owned());
    let desktop_file = app.desktop_file.clone().unwrap_or_else(|| "–".to_owned());
    let categories = app.categories.join(", ");
    let mime_types = app.mime_types.clone();
    let managed = app.managed;
    let uninstall_id = id.clone();

    view! {
        <aside class="details">
            <header class="details-header">
                <div class="details-title">
                    {icon.map(|source| view! { <img src=source alt="" /> })}
                    <h2>{name}</h2>
                </div>
                <button class="icon-button" on:click=move |_| set_selected.set(None)>
                    "×"
                </button>
            </header>

            {comment.map(|comment| view! { <p class="muted">{comment}</p> })}

            <dl class="meta">
                <dt>{move || t(locale.get(), "details.source")}</dt>
                <dd>{move || t(locale.get(), source_key(source))}</dd>
                <dt>{move || t(locale.get(), "details.version")}</dt>
                <dd>{version}</dd>
                <dt>{move || t(locale.get(), "details.executable")}</dt>
                <dd class="mono">{executable}</dd>
                <dt>{move || t(locale.get(), "details.desktopFile")}</dt>
                <dd class="mono">{desktop_file}</dd>
                <dt>{move || t(locale.get(), "details.categories")}</dt>
                <dd>{categories}</dd>
            </dl>

            <div class="mime-list">
                <h3>{move || t(locale.get(), "details.mime")}</h3>
                {if mime_types.is_empty() {
                    view! {
                        <p class="muted">{move || t(locale.get(), "details.noMime")}</p>
                    }
                        .into_any()
                } else {
                    mime_types
                        .into_iter()
                        .map(|mime| {
                            let handler_id = id.clone();
                            let handler_mime = mime.clone();
                            view! {
                                <div class="mime-row">
                                    <span class="mono">{mime}</span>
                                    <button on:click=move |_| {
                                        let id = handler_id.clone();
                                        let mime = handler_mime.clone();
                                        spawn_local(async move {
                                            if let Err(message) = api::set_default_handler(&id, &mime)
                                                .await
                                            {
                                                set_error.set(Some(message));
                                            }
                                        });
                                    }>{move || t(locale.get(), "details.setDefault")}</button>
                                </div>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>

            {managed
                .then(|| {
                    view! {
                        <button
                            class="danger"
                            on:click=move |_| {
                                let id = uninstall_id.clone();
                                spawn_local(async move {
                                    match api::uninstall_app(&id).await {
                                        Ok(()) => {
                                            set_selected.set(None);
                                            match api::list_apps().await {
                                                Ok(list) => set_apps.set(list),
                                                Err(message) => set_error.set(Some(message)),
                                            }
                                        }
                                        Err(message) => set_error.set(Some(message)),
                                    }
                                });
                            }
                        >
                            {move || t(locale.get(), "details.uninstall")}
                        </button>
                    }
                })}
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
