//! Main application shell: navigation, application list and details panel.

use std::collections::BTreeMap;
use std::collections::btree_set::BTreeSet;

use api_types::{
    AppInfo,
    AppSource,
    Settings,
};
use leptos::either::{
    Either,
    either,
};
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

#[component]
pub fn App() -> impl IntoView {
    let apps = RwSignal::new(Vec::<AppInfo>::new());
    let settings = RwSignal::new(Settings::default());
    let locale = RwSignal::new(Locale::EnUs);
    let (query, set_query) = signal(String::new());
    let (section, set_section) = signal(Section::Installed);
    let (selected, set_selected) = signal(Option::<AppInfo>::None);
    let (category_filter, set_category_filter) = signal(Option::<String>::None);
    let (locations, set_locations) = signal(Vec::<(String, String)>::new());
    let install_open = RwSignal::new(false);
    let edit_target = RwSignal::new(Option::<AppInfo>::None);
    let error = RwSignal::new(Option::<String>::None);

    let reload_apps = move || {
        spawn_local(async move {
            match api::list_apps().await {
                Ok(list) => apps.set(list),
                Err(message) => error.set(Some(message)),
            }
        });
    };

    Effect::new(move |_| {
        spawn_local(async move {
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
            reload_apps();
            match api::get_locations().await {
                Ok(found) => set_locations.set(found),
                Err(message) => error.set(Some(message)),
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
                        .is_none_or(|wanted| app.categories.contains(wanted.as_str()))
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
            groups.insert("".into(), filtered.get());
        }
        groups
    });

    let category_options = Memo::new(move |_| {
        let mut found = BTreeSet::new();
        for app in apps.get() {
            for category in app.categories {
                found.insert(category);
            }
        }
        found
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
                                        let for_click = category.clone();
                                        let for_label = category.clone();
                                        view! {
                                            <button
                                                class="chip"
                                                class:active=move || {
                                                    category_filter
                                                        .get()
                                                        .as_deref()
                                                        .is_some_and(|it| it == category.as_ref())
                                                }
                                                on:click=move |_| {
                                                    set_category_filter.set(Some(for_click.clone().into()))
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
                                        on:input=move |event| {
                                            set_query.set(event_target_value(&event))
                                        }
                                    />
                                    <button on:click=move |_| reload_apps()>
                                        {move || t(locale.get(), "common.refresh")}
                                    </button>
                                }
                            })
                    }}
                </header>

                {move || {
                    either!(
                        section.get(),
                        Section::Settings => view! {
                            <SettingsPanel
                                locale=locale
                                settings=settings
                                locations=locations
                                set_error=error.write_only()
                            />
                        },
                        Section::System => view! {
                            <SystemPackages locale=locale.read_only() set_error=error.write_only() />
                        },
                        _ => view! {
                            <div class="app-groups">
                                {move || {
                                    let current_locale = locale.get();
                                    let groups = grouped.get();
                                    if groups.is_empty() {
                                        return Either::Left(view! {
                                            <p class="empty">{t(current_locale, "list.empty")}</p>
                                        });
                                    }
                                    let either_right = groups
                                        .into_iter()
                                        .map(|(category, items)| {
                                            let label = if category.is_empty() {
                                                ""
                                            } else {
                                                t(current_locale, &format!("category.{category}"))
                                            };
                                            let show_header = !label.is_empty();
                                            view! {
                                                <section class="app-group">
                                                    {show_header
                                                        .then(|| {
                                                            view! { <h2 class="group-title">{label}</h2> }
                                                        })} <div class="app-list">
                                                        <For
                                                            each=move || items.clone()
                                                            key=|app| app.id.clone()
                                                            let:app
                                                        >
                                                            <AppRow app=app set_selected=set_selected locale=locale.read_only() />
                                                        </For>
                                                    </div>
                                                </section>
                                            }
                                        })
                                        .collect_view();
                                    Either::Right(either_right)
                                }}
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
                                    set_selected=set_selected
                                    set_apps=apps.write_only()
                                    set_error=error.write_only()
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
                apps=apps.read_only()
                set_apps=apps.write_only()
                set_error=error.write_only()
            />

            <EditAppDialog
                target=edit_target
                locale=locale.read_only()
                apps=apps.read_only()
                set_apps=apps.write_only()
                set_selected=set_selected
                set_error=error.write_only()
            />
        </div>
    }
}

#[component]
fn AppRow(
    app: AppInfo,
    set_selected: WriteSignal<Option<AppInfo>>,
    locale: ReadSignal<Locale>,
) -> impl IntoView {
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
        <button class="app-row" on:click=move |_| set_selected.set(Some(app.clone()))>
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
    set_selected: WriteSignal<Option<AppInfo>>,
    set_apps: WriteSignal<Vec<AppInfo>>,
    set_error: WriteSignal<Option<String>>,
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
    let managed = app.managed;
    let uninstall_id = id.clone();

    view! {
        <aside class="details">
            <header class="details-header">
                <div class="details-title">
                    {icon.map(|source| view! { <img src=source.to_string() alt="" /> })}
                    <h2>{name.to_string()}</h2>
                </div>
                <button class="icon-button" on:click=move |_| set_selected.set(None)>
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
                            let handler_id = id.clone();
                            let handler_mime = mime.clone();
                            view! {
                                <div class="mime-row">
                                    <span class="mono">{mime.to_string()}</span>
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

            <div class="details-actions">
                <button on:click=move |_| {
                    edit_target.set(Some(app_for_edit.clone()))
                }>{move || t(locale.get(), "details.edit")}</button>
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
