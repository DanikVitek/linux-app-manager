//! Application listing, editing, and desktop integration commands.

use std::path::{
    Path,
    PathBuf,
};
use std::sync::Arc;

use api_types::{
    AppInfo,
    AppSource,
    Category,
    IndexSet,
    Settings,
    UpdateAppRequest,
    sanitize_category,
    sanitize_desktop_id,
    sanitize_mime_type,
};
use hashbrown::{
    HashMap,
    HashSet,
};
use tauri::{
    AppHandle,
    Manager as _,
};

use crate::desktop::entry::{
    DesktopEntry,
    DesktopFile,
};
use crate::desktop::{
    categories,
    entry,
    icons,
};
use crate::error::Error;
use crate::state::AppState;
use crate::{
    desktop,
    install,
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
    let applications_dir = paths::applications_dir();
    let manifests = registry::list(&install_root);
    let by_id: HashMap<&str, &registry::Manifest> = manifests
        .iter()
        .map(|manifest| (&*manifest.id, manifest))
        .collect();
    let by_desktop: HashMap<&Path, &registry::Manifest> = manifests
        .iter()
        .map(|manifest| (manifest.desktop_file.as_path(), manifest))
        .collect();

    let entries = desktop::scan(locale.as_deref(), settings.show_hidden);
    let installed_ids: HashSet<Arc<str>> = entries
        .iter()
        .map(|entry| Arc::clone(&entry.id))
        .chain(manifests.iter().map(|manifest| Arc::clone(&manifest.id)))
        .collect();
    let mime_defaults = desktop::mimeapps::MimeDefaults::load();
    let mut seen: HashSet<Arc<str>> = HashSet::new();
    let mut apps: Vec<AppInfo> = Vec::with_capacity(entries.len() + manifests.len());

    for entry in entries {
        let manifest = by_id
            .get(entry.id.as_ref())
            .or_else(|| by_desktop.get(entry.path.as_path()))
            .copied();
        if let Some(m) = manifest {
            seen.insert(Arc::clone(&m.id));
        }
        seen.insert(Arc::clone(&entry.id));
        let source = match manifest.map(|manifest| manifest.source) {
            Some(registry::ManifestSource::AppImage) => AppSource::ManagedAppImage,
            Some(registry::ManifestSource::Archive) => AppSource::ManagedArchive,
            None if entry.flatpak => AppSource::Flatpak,
            None => AppSource::DesktopEntry,
        };
        let version = manifest
            .and_then(|manifest| manifest.version.as_ref().map(Arc::clone))
            .or(entry.version);
        let icon = entry
            .icon
            .as_deref()
            .and_then(|name| cached_icon(&state, name));
        let can_rename = manifest.is_some() || entry.path.starts_with(&applications_dir);
        let default_mime_types =
            mime_defaults.default_mimes_for(&entry.id, &entry.mime_types, |id| {
                installed_ids.contains(id)
            });
        apps.push(AppInfo {
            id: entry.id,
            name: entry.name,
            generic_name: entry.generic_name,
            comment: entry.comment,
            icon,
            icon_name: entry.icon,
            categories: categories::main_categories(&entry.categories),
            desktop_categories: entry.categories,
            source,
            version,
            executable: entry.exec.as_deref().and_then(entry::exec_program),
            mime_types: entry.mime_types,
            default_mime_types,
            terminal: entry.terminal,
            startup_wm_class: entry.startup_wm_class,
            desktop_file: Some(entry.path.display().to_string().into()),
            bin_link: manifest.map(|m| m.bin_link.display().to_string().into()),
            managed: manifest.is_some(),
            can_rename,
        });
    }

    drop(by_id);
    drop(by_desktop);
    for manifest in manifests {
        if seen.contains(&manifest.id) {
            continue;
        }
        let icon = manifest
            .icon_files
            .first()
            .and_then(|path| icons::data_url(path).map(Arc::from));
        let default_mime_types =
            mime_defaults.default_mimes_for(&manifest.id, &manifest.mime_types, |id| {
                installed_ids.contains(id)
            });
        apps.push(AppInfo {
            id: manifest.id,
            name: manifest.name,
            generic_name: None,
            comment: None,
            icon,
            icon_name: manifest.icon_name,
            categories: IndexSet::new(),
            desktop_categories: IndexSet::new(),
            source: match manifest.source {
                registry::ManifestSource::AppImage => AppSource::ManagedAppImage,
                registry::ManifestSource::Archive => AppSource::ManagedArchive,
            },
            version: manifest.version,
            executable: Some(manifest.executable.display().to_string().into()),
            mime_types: manifest.mime_types,
            default_mime_types,
            terminal: false,
            startup_wm_class: None,
            desktop_file: Some(manifest.desktop_file.display().to_string().into()),
            bin_link: Some(manifest.bin_link.display().to_string().into()),
            managed: true,
            can_rename: true,
        });
    }

    apps.sort_by_key(|app| app.name.to_lowercase());
    Ok(apps)
}

/// Update properties (and optionally rename the `.desktop` file) of an installed application.
pub fn update(app: &AppHandle, request: UpdateAppRequest) -> Result<AppInfo, Error> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let locale = effective_locale(&settings);
    let install_root = state.install_root()?;
    let (info, invalidated_icons) = update_in_root(&install_root, locale.as_deref(), request)?;
    for icon_key in invalidated_icons {
        state.invalidate_icon(&icon_key);
    }
    Ok(info)
}

pub(crate) fn update_in_root(
    install_root: &Path,
    locale: Option<&str>,
    request: UpdateAppRequest,
) -> Result<(AppInfo, Vec<String>), Error> {
    let applications_dir = paths::applications_dir();
    let bin_dir = paths::bin_dir();

    let mut manifest = registry::find(install_root, &request.id);
    let existing_desktop_path = manifest
        .as_ref()
        .map(|m| m.desktop_file.clone())
        .filter(|path| path.is_file())
        .or_else(|| find_desktop_file(&request.id, locale));

    if manifest.is_none() && existing_desktop_path.is_none() {
        return Err(Error::NotFound(
            format!("no application found with id {}", request.id).into_boxed_str(),
        ));
    }

    let target_id: Arc<str> = match request.desktop_id.as_deref() {
        Some(raw) => sanitize_desktop_id(raw)
            .ok_or_else(|| Error::msg("desktop file name must not be empty"))?,
        None => Arc::clone(&request.id),
    };
    let renaming = target_id != request.id;

    if renaming {
        let user_owned = manifest.is_some()
            || existing_desktop_path
                .as_deref()
                .is_some_and(|path| path.starts_with(&applications_dir));
        if !user_owned {
            return Err(Error::msg("cannot rename a system desktop entry"));
        }
    }

    if request.rename_binary && manifest.is_none() {
        return Err(Error::msg(
            "cannot rename the binary of an unmanaged application",
        ));
    }

    let target_desktop_path = applications_dir.join(format!("{target_id}.desktop"));
    let new_payload_dir = install_root.join(target_id.as_ref());
    let new_bin_link = bin_dir.join(target_id.as_ref());

    if renaming && target_desktop_path.exists() {
        return Err(Error::msg(format!(
            "desktop entry already exists: {target_id}.desktop"
        )));
    }

    let mut file = existing_desktop_path
        .as_deref()
        .and_then(|path| DesktopFile::from_path(path).ok())
        .unwrap_or_default();
    file.set("Desktop Entry", "Type", "Application");

    let mut invalidated_icons: Vec<String> = Vec::new();
    if let Some(old_icon) = file.get("Desktop Entry", "Icon") {
        invalidated_icons.push(old_icon.to_owned());
    }

    if let Some(raw_name) = request.name.as_deref() {
        let trimmed = raw_name.trim();
        if trimmed.is_empty() {
            return Err(Error::msg("application name must not be empty"));
        }
        file.remove_localized("Desktop Entry", "Name");
        file.set("Desktop Entry", "Name", trimmed);
        if let Some(m) = manifest.as_mut() {
            m.name = Arc::from(trimmed);
        }
    }

    if let Some(raw_version) = request.version.as_deref() {
        let trimmed = raw_version.trim();
        if trimmed.is_empty() {
            file.remove("Desktop Entry", "X-Version");
            file.remove("Desktop Entry", "X-AppImage-Version");
            if let Some(m) = manifest.as_mut() {
                m.version = None;
            }
        } else {
            let key = if file.get("Desktop Entry", "X-AppImage-Version").is_some() {
                "X-AppImage-Version"
            } else {
                "X-Version"
            };
            file.set("Desktop Entry", key, trimmed);
            if let Some(m) = manifest.as_mut() {
                m.version = Some(Arc::from(trimmed));
            }
        }
    }

    if let Some(raw_generic) = request.generic_name.as_deref() {
        let trimmed = raw_generic.trim();
        file.remove_localized("Desktop Entry", "GenericName");
        if trimmed.is_empty() {
            file.remove("Desktop Entry", "GenericName");
        } else {
            file.set("Desktop Entry", "GenericName", trimmed);
        }
    }

    if let Some(raw_comment) = request.comment.as_deref() {
        let trimmed = raw_comment.trim();
        file.remove_localized("Desktop Entry", "Comment");
        if trimmed.is_empty() {
            file.remove("Desktop Entry", "Comment");
        } else {
            file.set("Desktop Entry", "Comment", trimmed);
        }
    }

    if let Some(raw_categories) = request.categories.as_ref() {
        let mut clean_cats: IndexSet<Category> = IndexSet::with_capacity(raw_categories.len());
        for &raw in raw_categories {
            if let Some(clean) = sanitize_category(raw.as_str())
                && !clean_cats
                    .iter()
                    .any(|existing| existing.as_str().eq_ignore_ascii_case(clean.as_str()))
            {
                clean_cats.insert(clean);
            }
        }
        if clean_cats.is_empty() {
            file.remove("Desktop Entry", "Categories");
        } else {
            let joined = clean_cats
                .iter()
                .map(|cat| cat.as_str())
                .collect::<Vec<_>>()
                .join(";");
            file.set("Desktop Entry", "Categories", &format!("{joined};"));
        }
    }

    if let Some(raw_mimes) = request.mime_types.as_ref() {
        let mut clean_mimes: IndexSet<Arc<str>> = IndexSet::with_capacity(raw_mimes.len());
        for raw in raw_mimes {
            if let Some(clean) = sanitize_mime_type(raw) {
                clean_mimes.insert(clean);
            }
        }
        if clean_mimes.is_empty() {
            file.remove("Desktop Entry", "MimeType");
        } else {
            let joined = clean_mimes
                .iter()
                .map(Arc::as_ref)
                .collect::<Vec<_>>()
                .join(";");
            file.set("Desktop Entry", "MimeType", &format!("{joined};"));
        }
        if let Some(m) = manifest.as_mut() {
            m.mime_types = clean_mimes;
        }
    }

    if let Some(terminal) = request.terminal {
        file.set(
            "Desktop Entry",
            "Terminal",
            if terminal { "true" } else { "false" },
        );
    }

    if let Some(raw_wm_class) = request.startup_wm_class.as_deref() {
        let trimmed = raw_wm_class.trim();
        if trimmed.is_empty() {
            file.remove("Desktop Entry", "StartupWMClass");
        } else {
            file.set("Desktop Entry", "StartupWMClass", trimmed);
        }
    }

    let mut obsolete_icons: Vec<PathBuf> = Vec::new();
    if let Some(icon_path) = request
        .icon_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        let desired_name = request
            .icon_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let (new_icon_files, new_icon_name) =
            install::install_manual_icon(Path::new(icon_path), &target_id, desired_name)?;
        if let Some(icon_name) = new_icon_name {
            file.set("Desktop Entry", "Icon", &icon_name);
            invalidated_icons.push(icon_name.to_string());
            if let Some(m) = manifest.as_mut() {
                for old in &m.icon_files {
                    if !new_icon_files.contains(old) {
                        obsolete_icons.push(old.clone());
                    }
                }
                m.icon_files = new_icon_files;
                m.icon_name = Some(Arc::from(icon_name));
            }
        } else {
            return Err(Error::msg("unsupported icon image file"));
        }
    } else if let Some(raw_icon_name) = request.icon_name.as_deref() {
        let trimmed = raw_icon_name.trim();
        if trimmed.is_empty() {
            file.remove("Desktop Entry", "Icon");
            if let Some(m) = manifest.as_mut() {
                m.icon_name = None;
            }
        } else {
            file.set("Desktop Entry", "Icon", trimmed);
            invalidated_icons.push(trimmed.to_owned());
            if let Some(m) = manifest.as_mut() {
                m.icon_name = Some(Arc::from(trimmed));
            }
        }
    }

    paths::ensure_dir(&applications_dir)?;

    if let Some(mut m) = manifest {
        let old_desktop_path = m.desktop_file.clone();
        let should_migrate_paths = renaming || request.rename_binary;
        if should_migrate_paths {
            let old_payload_dir = m.payload_dir.clone();
            let old_bin_link = m.bin_link.clone();
            let old_executable = m.executable.clone();

            // Check explicit binary rename conflicts up front before mutating any files.
            if request.rename_binary && old_bin_link != new_bin_link && new_bin_link.exists() {
                return Err(Error::msg(format!(
                    "binary already exists: {}",
                    new_bin_link.display()
                )));
            }

            let can_move_payload = old_payload_dir != new_payload_dir
                && old_payload_dir.exists()
                && !new_payload_dir.exists();
            let final_payload_dir = if can_move_payload {
                new_payload_dir.clone()
            } else {
                old_payload_dir.clone()
            };
            let executable_after_payload = if can_move_payload {
                match old_executable.strip_prefix(&old_payload_dir) {
                    Ok(rel) => final_payload_dir.join(rel),
                    Err(_) => old_executable.clone(),
                }
            } else {
                old_executable.clone()
            };

            let (can_rename_appimage, final_executable) =
                if m.source == registry::ManifestSource::AppImage {
                    let desired = final_payload_dir.join(format!("{target_id}.AppImage"));
                    if executable_after_payload != desired && !desired.exists() {
                        (true, desired)
                    } else {
                        (false, executable_after_payload.clone())
                    }
                } else {
                    (false, executable_after_payload.clone())
                };

            // Allow migrating the bin symlink when the target path is free or only holds a
            // dangling symlink (target missing), while never clobbering a live binary/symlink.
            let is_dangling_bin = new_bin_link.is_symlink() && !new_bin_link.exists();
            let replaced_dangling_target = is_dangling_bin
                .then(|| std::fs::read_link(&new_bin_link).ok())
                .flatten();
            let can_move_bin = old_bin_link != new_bin_link && !new_bin_link.exists();
            let final_bin_link = if can_move_bin {
                new_bin_link.clone()
            } else {
                old_bin_link.clone()
            };

            let original_desktop_contents = (!renaming)
                .then(|| std::fs::read(&target_desktop_path).ok())
                .flatten();

            if can_move_payload {
                std::fs::rename(&old_payload_dir, &final_payload_dir)?;
            }

            let mut appimage_renamed = false;
            let migrate_result = (|| -> Result<(), Error> {
                if can_rename_appimage {
                    std::fs::rename(&executable_after_payload, &final_executable)?;
                    appimage_renamed = true;
                }

                paths::ensure_dir(&bin_dir)?;
                if can_move_bin {
                    if final_bin_link.is_symlink() {
                        std::fs::remove_file(&final_bin_link)?;
                    }
                    std::os::unix::fs::symlink(&final_executable, &final_bin_link)?;
                } else if (can_move_payload || appimage_renamed) && final_bin_link.is_symlink() {
                    let _ = std::fs::remove_file(&final_bin_link);
                    std::os::unix::fs::symlink(&final_executable, &final_bin_link)?;
                }

                let bin_str = final_bin_link.display().to_string();
                let current_exec = file
                    .get("Desktop Entry", "Exec")
                    .map(str::to_owned)
                    .unwrap_or_default();
                let rewritten_exec = if current_exec.is_empty() {
                    entry::quote_exec_arg(&bin_str)
                } else {
                    entry::rewrite_exec(&current_exec, &bin_str)
                };
                file.set("Desktop Entry", "Exec", &rewritten_exec);
                file.set("Desktop Entry", "TryExec", &bin_str);
                if file.get("Desktop Entry", "Path").is_some()
                    && let Some(parent) = final_executable.parent()
                {
                    file.set("Desktop Entry", "Path", &parent.display().to_string());
                }
                let action_groups: Vec<String> = file
                    .group_names()
                    .filter(|group| group.starts_with("Desktop Action "))
                    .map(str::to_owned)
                    .collect();
                for group in action_groups {
                    if let Some(action_exec) = file.get(&group, "Exec").map(str::to_owned) {
                        file.set(&group, "Exec", &entry::rewrite_exec(&action_exec, &bin_str));
                    }
                }

                std::fs::write(&target_desktop_path, file.render())?;

                m.id = Arc::clone(&target_id);
                m.payload_dir = final_payload_dir.clone();
                m.executable = final_executable.clone();
                m.bin_link = final_bin_link.clone();
                m.desktop_file = target_desktop_path.clone();
                m.write()?;
                Ok(())
            })();

            if let Err(err) = migrate_result {
                if renaming && target_desktop_path != old_desktop_path {
                    let _ = std::fs::remove_file(&target_desktop_path);
                } else if let Some(original) = original_desktop_contents {
                    let _ = std::fs::write(&target_desktop_path, original);
                }
                if can_move_bin {
                    let _ = std::fs::remove_file(&final_bin_link);
                    if let Some(dangling_target) = replaced_dangling_target {
                        let _ = std::os::unix::fs::symlink(dangling_target, &final_bin_link);
                    }
                } else if (can_move_payload || appimage_renamed) && old_bin_link.is_symlink() {
                    let _ = std::fs::remove_file(&old_bin_link);
                    let _ = std::os::unix::fs::symlink(&old_executable, &old_bin_link);
                }
                if appimage_renamed {
                    let _ = std::fs::rename(&final_executable, &executable_after_payload);
                }
                if can_move_payload {
                    let _ = std::fs::rename(&final_payload_dir, &old_payload_dir);
                }
                return Err(err);
            }

            if can_move_bin
                && old_bin_link != final_bin_link
                && old_bin_link.starts_with(&bin_dir)
                && (old_bin_link.is_symlink() || old_bin_link.is_file())
            {
                let _ = std::fs::remove_file(&old_bin_link);
            }
            if old_desktop_path != target_desktop_path
                && old_desktop_path.starts_with(&applications_dir)
            {
                let _ = std::fs::remove_file(&old_desktop_path);
            }
        } else {
            std::fs::write(&target_desktop_path, file.render())?;
            m.desktop_file = target_desktop_path.clone();
            m.write()?;
        }

        let hicolor_dir = paths::hicolor_dir();
        for old_icon in obsolete_icons {
            if old_icon.starts_with(&hicolor_dir) && old_icon.is_file() {
                let _ = std::fs::remove_file(old_icon);
            }
        }

        registry::update_desktop_database(&applications_dir);

        let parsed = DesktopEntry::from_file(&target_desktop_path, target_id, locale)?;
        let icon = parsed
            .icon
            .as_deref()
            .and_then(|name| icons::resolve_icon(name).and_then(|p| icons::data_url(&p)))
            .map(Into::into);
        let default_mime_types = default_mimes_for_single(&parsed.id, &parsed.mime_types);
        let info = AppInfo {
            id: parsed.id,
            name: parsed.name,
            generic_name: parsed.generic_name,
            comment: parsed.comment,
            icon,
            icon_name: parsed.icon,
            categories: categories::main_categories(&parsed.categories),
            desktop_categories: parsed.categories,
            source: match m.source {
                registry::ManifestSource::AppImage => AppSource::ManagedAppImage,
                registry::ManifestSource::Archive => AppSource::ManagedArchive,
            },
            version: m.version.or(parsed.version),
            executable: parsed.exec.as_deref().and_then(entry::exec_program),
            mime_types: parsed.mime_types,
            default_mime_types,
            terminal: parsed.terminal,
            startup_wm_class: parsed.startup_wm_class,
            desktop_file: Some(target_desktop_path.display().to_string().into()),
            bin_link: Some(m.bin_link.display().to_string().into()),
            managed: true,
            can_rename: true,
        };
        return Ok((info, invalidated_icons));
    }

    // Unmanaged desktop entry: write to user applications dir (either in-place/rename or override).
    std::fs::write(&target_desktop_path, file.render())?;
    if renaming
        && let Some(old_path) = existing_desktop_path
        && old_path != target_desktop_path
        && old_path.starts_with(&applications_dir)
    {
        let _ = std::fs::remove_file(old_path);
    }
    registry::update_desktop_database(&applications_dir);

    let parsed = DesktopEntry::from_file(&target_desktop_path, target_id, locale)?;
    let icon = parsed
        .icon
        .as_deref()
        .and_then(|name| icons::resolve_icon(name).and_then(|p| icons::data_url(&p)))
        .map(Into::into);
    let source = if parsed.flatpak {
        AppSource::Flatpak
    } else {
        AppSource::DesktopEntry
    };
    let default_mime_types = default_mimes_for_single(&parsed.id, &parsed.mime_types);
    let info = AppInfo {
        id: parsed.id,
        name: parsed.name,
        generic_name: parsed.generic_name,
        comment: parsed.comment,
        icon,
        icon_name: parsed.icon,
        categories: categories::main_categories(&parsed.categories),
        desktop_categories: parsed.categories,
        source,
        version: parsed.version,
        executable: parsed.exec.as_deref().and_then(entry::exec_program),
        mime_types: parsed.mime_types,
        default_mime_types,
        terminal: parsed.terminal,
        startup_wm_class: parsed.startup_wm_class,
        desktop_file: Some(target_desktop_path.display().to_string().into()),
        bin_link: None,
        managed: false,
        can_rename: true,
    };
    Ok((info, invalidated_icons))
}

fn find_desktop_file(id: &str, locale: Option<&str>) -> Option<PathBuf> {
    for data_dir in paths::data_dirs() {
        let direct = data_dir.join("applications").join(format!("{id}.desktop"));
        if direct.is_file() {
            return Some(direct);
        }
    }
    desktop::scan(locale, true)
        .into_iter()
        .find(|entry| entry.id.as_ref() == id)
        .map(|entry| entry.path)
}

fn cached_icon(state: &AppState, name: &str) -> Option<Arc<str>> {
    if let Some(cached) = state.cached_icon(name) {
        return cached;
    }
    let data = icons::resolve_icon(name)
        .and_then(|path| icons::data_url(&path))
        .map(Arc::<str>::from);
    state.cache_icon(name, data.as_ref().map(Arc::clone));
    data
}

/// Remove a managed application.
pub fn uninstall(app: &AppHandle, id: &str) -> Result<(), Error> {
    let state = app.state::<AppState>();
    let install_root = state.install_root()?;
    let manifest = registry::find(&install_root, id).ok_or_else(|| {
        Error::NotFound(format!("no managed application with id {id}").into_boxed_str())
    })?;
    registry::remove(&manifest, &install_root)?;
    if let Some(icon_name) = manifest.icon_name.as_deref() {
        state.invalidate_icon(icon_name);
    }
    state.invalidate_icon(&manifest.id);
    Ok(())
}

/// Register an application as the default handler for a MIME type or URI scheme.
pub fn set_default_handler(id: &str, mime: &str) -> Result<(), Error> {
    desktop::mimeapps::set_default(id, mime)
}

fn default_mimes_for_single(app_id: &str, mime_types: &IndexSet<Arc<str>>) -> IndexSet<Arc<str>> {
    if mime_types.is_empty() {
        return IndexSet::new();
    }
    let data_dirs = paths::data_dirs();
    desktop::mimeapps::MimeDefaults::load().default_mimes_for(app_id, mime_types, |id| {
        id == app_id || desktop_id_exists_in(&data_dirs, id)
    })
}

fn desktop_id_exists_in(data_dirs: &[PathBuf], id: &str) -> bool {
    let direct = format!("{id}.desktop");
    for data_dir in data_dirs {
        let apps = data_dir.join("applications");
        if apps.join(&direct).is_file() {
            return true;
        }
        // Subdirectory desktop IDs use `-` as path separator (e.g. `kde-kate` -> `kde/kate.desktop`).
        if let Some((prefix, rest)) = id.split_once('-')
            && apps.join(prefix).join(format!("{rest}.desktop")).is_file()
        {
            return true;
        }
    }
    false
}

/// The system locale, e.g. `uk-UA`.
pub fn system_locale() -> Box<str> {
    sys_locale::get_locale()
        .map(|s| s.into())
        .unwrap_or_else(|| "en-US".into())
}

/// Paths used by the UI to explain where things are installed.
pub fn locations() -> Vec<(Arc<str>, Arc<str>)> {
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

#[cfg(test)]
mod tests {
    use api_types::{
        InstallOptions,
        InstallRequest,
        InstallSource,
    };

    use super::*;

    fn make_godot_archive(root: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;

        let bundle = root.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        let exe = bundle.join("Godot_v4.4.1-stable_linux.x86_64");
        std::fs::write(&exe, b"\x7fELF\x02\x01\x01\x00godot").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();

        let archive_path = root.join("Godot_v4.4.1-stable_linux.x86_64.tar.gz");
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let mut builder = tar::Builder::new(encoder);
            builder.append_dir_all("Godot", &bundle).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        archive_path
    }

    #[test]
    fn renames_managed_desktop_file_and_updates_properties() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);
                assert_ne!(old_id.as_ref(), "godot");

                let old_desktop = data.join("applications").join(format!("{old_id}.desktop"));
                let old_bin = home.join(".local/bin").join(old_id.as_ref());
                assert!(old_desktop.is_file());
                assert!(old_bin.is_symlink());

                let (updated, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot.desktop".into()),
                        name: Some("Godot Engine".into()),
                        version: Some("4.4.1".into()),
                        generic_name: Some("Game Engine".into()),
                        comment: Some("Cross-platform game engine".into()),
                        categories: Some(IndexSet::from([
                            Category::from_raw("Development"),
                            Category::from_raw("IDE"),
                        ])),
                        mime_types: Some(IndexSet::from([Arc::from(
                            "application/x-godot-project",
                        )])),
                        terminal: Some(false),
                        startup_wm_class: Some("Godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();

                assert_eq!(updated.id.as_ref(), "godot");
                assert_eq!(updated.name.as_ref(), "Godot Engine");
                assert_eq!(updated.generic_name.as_deref(), Some("Game Engine"));
                assert_eq!(
                    updated.comment.as_deref(),
                    Some("Cross-platform game engine")
                );
                assert_eq!(updated.version.as_deref(), Some("4.4.1"));
                assert_eq!(updated.startup_wm_class.as_deref(), Some("Godot"));
                assert!(updated.managed);
                assert!(updated.can_rename);

                assert!(!old_desktop.exists());
                assert!(!old_bin.exists());
                assert!(!install_root.join(old_id.as_ref()).exists());

                let manifest = registry::find(&install_root, "godot").unwrap();
                assert!(manifest.payload_dir.is_dir());
                assert!(manifest.executable.is_file());
                assert!(manifest.bin_link.is_symlink());
                assert!(manifest.desktop_file.is_file());
                assert_eq!(
                    manifest.desktop_file,
                    data.join("applications/godot.desktop")
                );

                let desktop_text = std::fs::read_to_string(&manifest.desktop_file).unwrap();
                assert!(desktop_text.contains("Name=Godot Engine"));
                assert!(desktop_text.contains("GenericName=Game Engine"));
                assert!(desktop_text.contains("Categories=Development;IDE;"));
                assert!(desktop_text.contains(&manifest.bin_link.display().to_string()));

                registry::remove(&manifest, &install_root).unwrap();
                assert!(!manifest.payload_dir.exists());
                assert!(!manifest.desktop_file.exists());
                assert!(!manifest.bin_link.exists());
            },
        );
    }

    #[test]
    fn renames_managed_desktop_file_when_target_binary_already_exists() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let bin = home.join(".local/bin");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        // Pre-existing user binary/wrapper at ~/.local/bin/godot.
        let existing_bin = bin.join("godot");
        std::fs::write(&existing_bin, b"#!/bin/sh\necho user-godot\n").unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);

                let (updated, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot".into()),
                        name: Some("Godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();

                assert_eq!(updated.id.as_ref(), "godot");
                assert!(data.join("applications/godot.desktop").is_file());
                assert!(
                    !data
                        .join("applications")
                        .join(format!("{old_id}.desktop"))
                        .exists()
                );
                // Pre-existing user binary is preserved untouched.
                assert_eq!(
                    std::fs::read_to_string(&existing_bin).unwrap(),
                    "#!/bin/sh\necho user-godot\n"
                );

                // Manifest still points to the existing symlink and is resolvable by the new id.
                let manifest = registry::find(&install_root, "godot").unwrap();
                assert_eq!(manifest.bin_link, bin.join(old_id.as_ref()));
                assert!(manifest.bin_link.is_symlink());
                assert_eq!(
                    std::fs::read_link(&manifest.bin_link).unwrap(),
                    manifest.executable
                );
                assert!(manifest.executable.is_file());

                registry::remove(&manifest, &install_root).unwrap();
                // Uninstalling must not delete the pre-existing user binary.
                assert!(existing_bin.is_file());
            },
        );
    }

    #[test]
    fn replaces_dangling_symlink_when_renaming_managed_app() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let bin = home.join(".local/bin");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        // Pre-existing dangling symlink at ~/.local/bin/godot pointing to a removed binary.
        let dangling_bin = bin.join("godot");
        std::os::unix::fs::symlink(root.join("nonexistent-godot"), &dangling_bin).unwrap();
        assert!(dangling_bin.is_symlink());
        assert!(!dangling_bin.exists());

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);

                let (updated, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot".into()),
                        name: Some("Godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();

                assert_eq!(updated.id.as_ref(), "godot");
                let manifest = registry::find(&install_root, "godot").unwrap();
                assert_eq!(manifest.bin_link, dangling_bin);
                assert!(manifest.bin_link.is_symlink());
                assert!(manifest.bin_link.exists());
                assert_eq!(
                    std::fs::read_link(&manifest.bin_link).unwrap(),
                    manifest.executable
                );
                assert!(!bin.join(old_id.as_ref()).exists());
            },
        );
    }

    #[test]
    fn renames_unmanaged_user_desktop_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let apps_dir = data.join("applications");
        std::fs::create_dir_all(&apps_dir).unwrap();
        let install_root = home.join(".local/opt");

        let old_desktop = apps_dir.join("messy-name-123.desktop");
        std::fs::write(
            &old_desktop,
            "[Desktop Entry]\nType=Application\nName=Messy\nExec=/usr/bin/true\n",
        )
        .unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
            ],
            || {
                let (updated, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "messy-name-123".into(),
                        desktop_id: Some("clean-app".into()),
                        name: Some("Clean App".into()),
                        categories: Some(IndexSet::from([Category::from_raw("Utility")])),
                        ..Default::default()
                    },
                )
                .unwrap();

                assert_eq!(updated.id.as_ref(), "clean-app");
                assert_eq!(updated.name.as_ref(), "Clean App");
                assert!(!updated.managed);
                assert!(!old_desktop.exists());
                assert!(apps_dir.join("clean-app.desktop").is_file());
            },
        );
    }

    #[test]
    fn rejects_rename_collision_without_mutating_existing_app() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let apps_dir = data.join("applications");
        std::fs::create_dir_all(&apps_dir).unwrap();
        let install_root = home.join(".local/opt");

        let first = apps_dir.join("first.desktop");
        let second = apps_dir.join("second.desktop");
        std::fs::write(
            &first,
            "[Desktop Entry]\nType=Application\nName=First\nExec=/usr/bin/true\n",
        )
        .unwrap();
        std::fs::write(
            &second,
            "[Desktop Entry]\nType=Application\nName=Second\nExec=/usr/bin/true\n",
        )
        .unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
            ],
            || {
                let err = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "first".into(),
                        desktop_id: Some("second".into()),
                        ..Default::default()
                    },
                );
                assert!(err.is_err());
                assert!(first.is_file());
                assert!(second.is_file());
            },
        );
    }

    #[test]
    fn manually_renames_binary_to_match_existing_desktop_id() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let bin = home.join(".local/bin");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        // Block ~/.local/bin/godot initially so desktop rename keeps the old bin link.
        let blocking_bin = bin.join("godot");
        std::fs::write(&blocking_bin, b"#!/bin/sh\necho blocker\n").unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);

                let (renamed, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
                assert_eq!(renamed.id.as_ref(), "godot");
                assert_eq!(
                    renamed.bin_link.as_deref(),
                    Some(bin.join(old_id.as_ref()).display().to_string().as_str())
                );

                // User removes the old blocker, then manually requests renaming the binary.
                std::fs::remove_file(&blocking_bin).unwrap();

                let (synced, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "godot".into(),
                        rename_binary: true,
                        ..Default::default()
                    },
                )
                .unwrap();

                let expected_bin = bin.join("godot");
                assert_eq!(synced.id.as_ref(), "godot");
                assert_eq!(
                    synced.bin_link.as_deref(),
                    Some(expected_bin.display().to_string().as_str())
                );
                assert_eq!(
                    synced.executable.as_deref(),
                    Some(expected_bin.display().to_string().as_str())
                );
                assert!(expected_bin.is_symlink());
                assert!(!bin.join(old_id.as_ref()).exists());

                let manifest = registry::find(&install_root, "godot").unwrap();
                assert_eq!(manifest.bin_link, expected_bin);
                assert_eq!(
                    std::fs::read_link(&manifest.bin_link).unwrap(),
                    manifest.executable
                );
                let desktop_text = std::fs::read_to_string(&manifest.desktop_file).unwrap();
                assert!(desktop_text.contains(&expected_bin.display().to_string()));
                assert!(!desktop_text.contains(old_id.as_ref()));
            },
        );
    }

    #[test]
    fn manual_binary_rename_errors_on_live_conflict_without_touching_desktop() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let bin = home.join(".local/bin");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        let blocking_bin = bin.join("godot");
        std::fs::write(&blocking_bin, b"#!/bin/sh\necho blocker\n").unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);

                update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();

                let err = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "godot".into(),
                        rename_binary: true,
                        ..Default::default()
                    },
                )
                .unwrap_err();
                assert!(err.to_string().contains("binary already exists"));
                assert!(data.join("applications/godot.desktop").is_file());
                assert!(bin.join(old_id.as_ref()).is_symlink());
                assert_eq!(
                    std::fs::read_to_string(&blocking_bin).unwrap(),
                    "#!/bin/sh\necho blocker\n"
                );
            },
        );
    }

    #[test]
    fn manual_binary_rename_replaces_dangling_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let bin = home.join(".local/bin");
        let config = home.join(".config");
        let cache = home.join(".cache");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let archive = make_godot_archive(root);
        let install_root = home.join(".local/opt");

        let blocking_bin = bin.join("godot");
        std::fs::write(&blocking_bin, b"#!/bin/sh\necho blocker\n").unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();
        let config_s = config.to_str().unwrap().to_owned();
        let cache_s = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
                ("XDG_CONFIG_HOME", Some(config_s.as_str())),
                ("XDG_CACHE_HOME", Some(cache_s.as_str())),
            ],
            || {
                let installed = install::install(
                    &install_root,
                    None,
                    InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    },
                )
                .unwrap();
                let old_id = Arc::clone(&installed.id);

                update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: Arc::clone(&old_id),
                        desktop_id: Some("godot".into()),
                        ..Default::default()
                    },
                )
                .unwrap();

                // Replace live blocker with a dangling symlink.
                std::fs::remove_file(&blocking_bin).unwrap();
                std::os::unix::fs::symlink(root.join("gone-godot"), &blocking_bin).unwrap();
                assert!(blocking_bin.is_symlink() && !blocking_bin.exists());

                let (synced, _) = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "godot".into(),
                        rename_binary: true,
                        ..Default::default()
                    },
                )
                .unwrap();

                assert_eq!(
                    synced.bin_link.as_deref(),
                    Some(blocking_bin.display().to_string().as_str())
                );
                assert!(blocking_bin.is_symlink() && blocking_bin.exists());
                assert!(!bin.join(old_id.as_ref()).exists());
            },
        );
    }

    #[test]
    fn manual_binary_rename_rejected_for_unmanaged_app() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let apps_dir = data.join("applications");
        std::fs::create_dir_all(&apps_dir).unwrap();
        let install_root = home.join(".local/opt");

        let desktop = apps_dir.join("plain.desktop");
        std::fs::write(
            &desktop,
            "[Desktop Entry]\nType=Application\nName=Plain\nExec=/usr/bin/true\n",
        )
        .unwrap();

        let home_s = home.to_str().unwrap().to_owned();
        let data_s = data.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home_s.as_str())),
                ("XDG_DATA_HOME", Some(data_s.as_str())),
            ],
            || {
                let err = update_in_root(
                    &install_root,
                    None,
                    UpdateAppRequest {
                        id: "plain".into(),
                        rename_binary: true,
                        ..Default::default()
                    },
                )
                .unwrap_err();
                assert!(err.to_string().contains("unmanaged"));
            },
        );
    }
}
