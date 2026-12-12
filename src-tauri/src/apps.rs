//! Application listing and desktop integration commands.

use api_types::{
    AppInfo,
    AppSource,
    Settings,
};
use hashbrown::{
    HashMap,
    HashSet,
};
use tauri::{
    AppHandle,
    Manager as _,
};

use crate::desktop::{
    categories,
    icons,
};
use crate::error::Error;
use crate::state::AppState;
use crate::{
    desktop,
    paths,
    registry,
};

/// Effective locale used for localized names.
pub fn effective_locale(settings: &Settings) -> Option<Box<str>> {
    settings
        .locale
        .clone()
        .or_else(|| sys_locale::get_locale().map(|s| s.into()))
}

/// All applications visible to the user: desktop entries plus managed installs.
pub fn list(app: &AppHandle) -> Result<Vec<AppInfo>, Error> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let locale = effective_locale(&settings);
    let install_root = state.install_root()?;
    let manifests = registry::list(&install_root);
    let by_id: HashMap<&str, &registry::Manifest> = manifests
        .iter()
        .map(|manifest| (&*manifest.id, manifest))
        .collect();

    let entries = desktop::scan(locale.as_deref(), settings.show_hidden);
    let mut seen: HashSet<Box<str>> = HashSet::new();
    let mut apps: Vec<AppInfo> = Vec::with_capacity(entries.len() + manifests.len());

    for entry in entries {
        seen.insert(entry.id.clone());
        let manifest = by_id.get(entry.id.as_ref()).copied();
        let source = match manifest.map(|manifest| manifest.source) {
            Some(registry::ManifestSource::AppImage) => AppSource::ManagedAppImage,
            Some(registry::ManifestSource::Archive) => AppSource::ManagedArchive,
            None if entry.flatpak => AppSource::Flatpak,
            None => AppSource::DesktopEntry,
        };
        let version = manifest
            .and_then(|manifest| manifest.version.clone())
            .or_else(|| entry.version.clone());
        let icon = entry
            .icon
            .as_deref()
            .and_then(|name| cached_icon(&state, name));
        apps.push(AppInfo {
            id: entry.id,
            name: entry.name,
            generic_name: entry.generic_name,
            comment: entry.comment,
            icon,
            categories: categories::main_categories(&entry.categories),
            desktop_categories: entry.categories,
            source,
            version,
            executable: entry
                .exec
                .as_deref()
                .and_then(crate::desktop::entry::exec_program),
            mime_types: entry.mime_types,
            desktop_file: Some(entry.path.display().to_string().into()),
            managed: manifest.is_some(),
        });
    }

    drop(by_id);
    for manifest in manifests {
        if seen.contains(&manifest.id) {
            continue;
        }
        let icon = manifest
            .icon_files
            .first()
            .and_then(|path| icons::data_url(path).map(|s| s.into()));
        apps.push(AppInfo {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            generic_name: None,
            comment: None,
            icon,
            categories: Vec::new(),
            desktop_categories: Vec::new(),
            source: match manifest.source {
                registry::ManifestSource::AppImage => AppSource::ManagedAppImage,
                registry::ManifestSource::Archive => AppSource::ManagedArchive,
            },
            version: manifest.version.clone(),
            executable: Some(manifest.executable.display().to_string().into()),
            mime_types: manifest.mime_types.clone(),
            desktop_file: Some(manifest.desktop_file.display().to_string().into()),
            managed: true,
        });
    }

    apps.sort_by_key(|app| app.name.to_lowercase());
    Ok(apps)
}

fn cached_icon(state: &AppState, name: &str) -> Option<Box<str>> {
    if let Some(cached) = state.cached_icon(name) {
        return cached;
    }
    let data = icons::resolve_icon(name).and_then(|path| icons::data_url(&path));
    state.cache_icon(name, data.as_deref());
    data.map(|s| s.into())
}

/// Remove a managed application.
pub fn uninstall(app: &AppHandle, id: &str) -> Result<(), Error> {
    let state = app.state::<AppState>();
    let install_root = state.install_root()?;
    let manifest = registry::find(&install_root, id)
        .ok_or_else(|| Error::NotFound(format!("no managed application with id {id}")))?;
    registry::remove(&manifest, &install_root)
}

/// Register an application as the default handler for a MIME type or URI scheme.
pub fn set_default_handler(id: &str, mime: &str) -> Result<(), Error> {
    if mime.trim().is_empty() {
        return Err(Error::msg("MIME type must not be empty"));
    }
    let status = std::process::Command::new("xdg-mime")
        .args(["default", &format!("{id}.desktop"), mime])
        .status()
        .map_err(|error| Error::Other(format!("failed to run xdg-mime: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Other(format!("xdg-mime exited with {status}")))
    }
}

/// The system locale, e.g. `uk-UA`.
pub fn system_locale() -> Box<str> {
    sys_locale::get_locale()
        .map(|s| s.into())
        .unwrap_or_else(|| "en-US".into())
}

/// Paths used by the UI to explain where things are installed.
pub fn locations() -> Vec<(Box<str>, Box<str>)> {
    vec![
        (
            "applications".into(),
            paths::applications_dir().display().to_string().into(),
        ),
        (
            "binaries".into(),
            paths::bin_dir().display().to_string().into(),
        ),
        (
            "icons".into(),
            paths::hicolor_dir().display().to_string().into(),
        ),
    ]
}
