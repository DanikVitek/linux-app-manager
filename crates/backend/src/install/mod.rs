//! Installing and inspecting application bundles.

mod extract;
mod source;
mod system;

use core::cmp::Reverse;
use core::future;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{
    self,
    Path,
    PathBuf,
};
use std::sync::Arc;

use api_types::{
    AppInfo,
    AppSource,
    BundleKind,
    Category,
    IndexSet,
    InstallOptions,
    InstallPreview,
    InstallRequest,
};
use futures::future as futures_future;
use futures::stream::{
    StreamExt as _,
    TryStreamExt as _,
};
pub use system::list_packages;
use tokio::{
    fs as async_fs,
    task,
};
use walkdir::WalkDir;

/// Maximum number of concurrent file probes or copies during bundle analysis and installation.
const BUNDLE_IO_CONCURRENCY: usize = 32;

use self::source::ResolvedSource;
use crate::desktop::entry::DesktopFile;
use crate::desktop::{
    categories,
    entry,
    icons,
};
use crate::error::Error;
use crate::registry::{
    Manifest,
    ManifestSource,
};
use crate::{
    paths,
    util,
};

/// Staging directory for an extracted bundle.
struct Staging {
    directory: PathBuf,
    root: PathBuf,
}

/// Everything learned about a bundle before installing it.
struct Analysis {
    kind: BundleKind,
    name: Arc<str>,
    generic_name: Option<Arc<str>>,
    comment: Option<Arc<str>>,
    version: Option<Arc<str>>,
    categories: IndexSet<Category>,
    mime_types: IndexSet<Arc<str>>,
    terminal: bool,
    startup_wm_class: Option<Arc<str>>,
    desktop_path: Option<PathBuf>,
    desktop: Option<DesktopFile>,
    icon_path: Option<PathBuf>,
    executable: Option<Arc<str>>,
    candidates: Vec<Arc<str>>,
    payload_size: u64,
    warnings: Vec<Arc<str>>,
}

struct Prepared {
    resolved: ResolvedSource,
    staging: Staging,
    analysis: Analysis,
}

/// Remove leftover extraction directories from previous runs.
pub async fn cleanup_staging() {
    let _ = async_fs::remove_dir_all(paths::cache_dir().join("staging")).await;
}

/// Inspect a bundle and report what would be installed.
pub async fn inspect(
    install_root: &Path,
    locale: Option<&str>,
    request: InstallRequest,
) -> Result<InstallPreview, Error> {
    let Prepared {
        resolved, analysis, ..
    } = prepare(&request, locale).await?;
    let slug = util::slugify(&analysis.name);
    let icon_future = async {
        match analysis.icon_path.as_deref() {
            Some(path) => icons::data_url(path).await.map(Arc::from),
            None => None,
        }
    };
    let (app_id, icon, suggested_update_target) = tokio::join!(
        unique_id(&slug, install_root, &resolved.sha256),
        icon_future,
        suggest_update_target(install_root, &analysis.name, &slug),
    );
    Ok(InstallPreview {
        app_id: app_id.into(),
        kind: analysis.kind,
        name: analysis.name,
        version: analysis.version,
        generic_name: analysis.generic_name,
        comment: analysis.comment,
        icon,
        categories: analysis.categories,
        mime_types: analysis.mime_types,
        terminal: analysis.terminal,
        startup_wm_class: analysis.startup_wm_class,
        executable: analysis.executable,
        executable_candidates: analysis.candidates,
        desktop_file: analysis
            .desktop_path
            .map(|path| path.display().to_string().into()),
        warnings: analysis.warnings,
        payload_size: analysis.payload_size,
        source_sha256: resolved.sha256.into(),
        suggested_update_target,
    })
}

/// Find an installed application that looks like an update of this bundle.
async fn suggest_update_target(install_root: &Path, name: &str, slug: &str) -> Option<Arc<str>> {
    let name_lower = name.to_lowercase();
    for manifest in crate::registry::list(install_root).await {
        if manifest.id.as_ref() == slug
            || util::slugify(&manifest.name) == slug
            || manifest.name.to_lowercase() == name_lower
        {
            return Some(manifest.id);
        }
    }
    None
}

/// Install a bundle and return the resulting application entry.
///
/// When `request.options.update_target` names an existing managed
/// application, that application is replaced in place: its payload
/// directory, executable symlink, desktop entry and icon are reused or
/// overwritten. Otherwise a new application is installed under a fresh id.
pub async fn install(
    install_root: &Path,
    locale: Option<&str>,
    request: InstallRequest,
) -> Result<AppInfo, Error> {
    let Prepared {
        resolved,
        staging,
        analysis,
    } = prepare(&request, locale).await?;
    let options = request.options;

    let id: Arc<str> = match options
        .update_target
        .as_deref()
        .filter(|target| !target.is_empty())
    {
        Some(target) => Arc::from(target),
        None => unique_id(
            &util::slugify(&analysis.name),
            install_root,
            &resolved.sha256,
        )
        .await
        .into(),
    };

    let old = crate::registry::find(install_root, &id).await;
    let is_update = old.is_some();
    let payload_dir = old
        .as_ref()
        .map(|manifest| manifest.payload_dir.clone())
        .unwrap_or_else(|| install_root.join(id.as_ref()));
    if !is_update && async_fs::try_exists(&payload_dir).await? {
        return Err(Error::msg(format!(
            "application is already installed: {}",
            payload_dir.display()
        )));
    }
    paths::ensure_dir(&payload_dir).await?;

    let mut created: Vec<PathBuf> = if is_update {
        Vec::new()
    } else {
        vec![payload_dir.clone()]
    };
    let result = async {
        let name_overridden = options.name.is_some();
        let generic_name_overridden = options.generic_name.is_some();
        let comment_overridden = options.comment.is_some();
        // Final properties: manual overrides > detected bundle values > old manifest.
        let name: Arc<str> = options.name.map(Arc::from).unwrap_or(analysis.name);
        let version = options
            .version
            .map(Arc::from)
            .or(analysis.version)
            .or_else(|| {
                old.as_ref()
                    .and_then(|manifest| manifest.version.as_ref().map(Arc::clone))
            });
        let generic_name = options
            .generic_name
            .map(Arc::from)
            .or(analysis.generic_name);
        let comment = options.comment.map(Arc::from).or(analysis.comment);
        let categories = match options.categories {
            Some(custom) => {
                let mut sanitized: IndexSet<Category> = IndexSet::with_capacity(custom.len());
                for raw in custom {
                    if let Some(clean) = api_types::sanitize_category(raw.as_str())
                        && !sanitized
                            .iter()
                            .any(|existing| existing.as_str().eq_ignore_ascii_case(clean.as_str()))
                    {
                        sanitized.insert(clean);
                    }
                }
                sanitized
            }
            None => analysis.categories,
        };
        let mime_types = match options.mime_types {
            Some(custom) => {
                let mut sanitized: IndexSet<Arc<str>> = IndexSet::with_capacity(custom.len());
                for raw in &custom {
                    if let Some(clean) = api_types::sanitize_mime_type(raw) {
                        sanitized.insert(clean);
                    }
                }
                sanitized
            }
            None => analysis.mime_types,
        };
        let terminal = options.terminal.unwrap_or(analysis.terminal);
        let startup_wm_class = options
            .startup_wm_class
            .map(Arc::from)
            .or(analysis.startup_wm_class);
        let selected_executable = options
            .executable
            .map(Arc::from)
            .or(analysis.executable)
            .ok_or_else(|| Error::InvalidBundle("no executable selected".into()))?;

        // Icon: manual icon file > manual icon name > bundled icon > previous version's icon.
        let (icon_files, icon_name): (Vec<PathBuf>, Option<Arc<str>>) =
            if let Some(icon_path) = &options.icon_path {
                let (files, name) = install_manual_icon(
                    Path::new(icon_path.as_ref()),
                    &id,
                    options.icon_name.as_deref(),
                )
                .await?;
                (files, name.map(Arc::from))
            } else if let Some(manual_icon_name) =
                options.icon_name.as_deref().filter(|name| !name.is_empty())
            {
                (Vec::new(), Some(Arc::from(manual_icon_name)))
            } else if let Some(bundled) = analysis.icon_path.as_deref() {
                let (files, name) = install_icon(Some(bundled), &id).await?;
                (files, name.map(Arc::from))
            } else if let Some(old_manifest) = &old {
                (
                    old_manifest.icon_files.clone(),
                    old_manifest.icon_name.as_ref().map(Arc::clone),
                )
            } else {
                (Vec::new(), None)
            };

        let existing_bin = old.as_ref().map(|manifest| manifest.bin_link.as_path());
        let (executable, bin_link) = match resolved.kind {
            BundleKind::AppImage => {
                install_appimage(&resolved, &id, &payload_dir, existing_bin).await?
            }
            _ => {
                install_archive(
                    &staging,
                    &selected_executable,
                    &id,
                    &payload_dir,
                    existing_bin,
                )
                .await?
            }
        };
        if !is_update {
            created.push(bin_link.clone());
        }

        let desktop_file = write_desktop(&DesktopSpec {
            id: &id,
            name: &name,
            name_overridden,
            generic_name: generic_name.as_deref(),
            generic_name_overridden,
            comment: comment.as_deref(),
            comment_overridden,
            bin_link: &bin_link,
            icon_name: icon_name.as_deref(),
            terminal,
            categories: &categories,
            mime_types: &mime_types,
            startup_wm_class: startup_wm_class.as_deref(),
            desktop: analysis.desktop.as_ref(),
            executable: &executable,
        })
        .await?;
        created.push(desktop_file.clone());

        let source = match resolved.kind {
            BundleKind::AppImage => ManifestSource::AppImage,
            _ => ManifestSource::Archive,
        };
        let icon = match icon_name.as_deref() {
            Some(name) => resolve_icon_data(name).await,
            None => None,
        };
        let bin_link_str: Arc<str> = bin_link.display().to_string().into();
        let manifest = Manifest {
            id: Arc::clone(&id),
            name: Arc::clone(&name),
            version: version.as_ref().map(Arc::clone),
            source,
            source_sha256: resolved.sha256,
            source_url: resolved.url,
            payload_dir,
            executable,
            bin_link,
            desktop_file: desktop_file.clone(),
            icon_files,
            icon_name: icon_name.as_ref().map(Arc::clone),
            mime_types: mime_types.clone(),
        };
        manifest.write().await?;
        crate::registry::update_desktop_database(&paths::applications_dir()).await;

        Ok::<AppInfo, Error>(AppInfo {
            id,
            name,
            generic_name,
            comment,
            icon,
            icon_name,
            categories: categories::main_categories(&categories),
            desktop_categories: categories,
            source: match resolved.kind {
                BundleKind::AppImage => AppSource::ManagedAppImage,
                _ => AppSource::ManagedArchive,
            },
            version,
            executable: Some(Arc::clone(&bin_link_str)),
            mime_types,
            default_mime_types: IndexSet::new(),
            terminal,
            startup_wm_class,
            desktop_file: Some(desktop_file.display().to_string().into()),
            bin_link: Some(bin_link_str),
            managed: true,
            can_rename: true,
        })
    }
    .await;

    if result.is_ok() {
        let _ = async_fs::remove_dir_all(&staging.directory).await;
    } else {
        for path in created.iter().rev() {
            if async_fs::metadata(path)
                .await
                .is_ok_and(|meta| meta.is_dir())
            {
                let _ = async_fs::remove_dir_all(path).await;
            } else {
                let _ = async_fs::remove_file(path).await;
            }
        }
    }
    result
}

async fn resolve_icon_data(name: &str) -> Option<Arc<str>> {
    let path = icons::resolve_icon(name).await?;
    icons::data_url(&path).await.map(Arc::from)
}

/// Copy a user-provided icon file into the hicolor theme.
///
/// Copied as-is; only the image type is sanity-checked (PNG, SVG, JPEG).
pub(crate) async fn install_manual_icon(
    path: &Path,
    id: &str,
    icon_name: Option<&str>,
) -> Result<(Vec<PathBuf>, Option<Box<str>>), Error> {
    let Some(extension) = image_extension(path).await else {
        return Ok((Vec::new(), None));
    };
    let basename = icon_name.filter(|name| !name.is_empty()).unwrap_or(id);
    let size_dir = if extension == "svg" {
        "scalable".to_owned()
    } else {
        let path = path.to_path_buf();
        match task::spawn_blocking(move || imagesize::size(&path)).await? {
            Ok(size) => nearest_icon_size(size.width.max(size.height)),
            Err(_) => "256x256".to_owned(),
        }
    };
    let directory = paths::hicolor_dir().join(size_dir).join("apps");
    paths::ensure_dir(&directory).await?;
    let destination = directory.join(format!("{basename}.{extension}"));
    async_fs::copy(path, &destination).await?;
    Ok((vec![destination], Some(basename.into())))
}

async fn prepare(request: &InstallRequest, locale: Option<&str>) -> Result<Prepared, Error> {
    let resolved = source::resolve(&request.source).await?;
    let staging = prepare_staging(&resolved).await?;
    let analysis = analyze(&resolved, &staging, &request.options, locale).await?;
    Ok(Prepared {
        resolved,
        staging,
        analysis,
    })
}

async fn prepare_staging(resolved: &ResolvedSource) -> Result<Staging, Error> {
    let directory = paths::cache_dir()
        .join("staging")
        .join(resolved.sha256.as_ref());
    let work = directory.join("work");
    if !async_fs::try_exists(directory.join(".complete")).await? {
        if async_fs::try_exists(&directory).await? {
            async_fs::remove_dir_all(&directory).await?;
        }
        paths::ensure_dir(&work).await?;
        match resolved.kind {
            BundleKind::AppImage => {
                extract::extract_appimage(&resolved.path, &directory, &work).await?
            }
            kind => extract::extract_archive(kind, &resolved.path, &work).await?,
        }
        async_fs::write(directory.join(".complete"), b"1").await?;
    }
    let root = effective_root(&work).await?;
    Ok(Staging { directory, root })
}

async fn effective_root(work: &Path) -> Result<PathBuf, Error> {
    let mut read_dir = async_fs::read_dir(work).await?;
    let mut entries = Vec::new();
    while let Some(entry) = read_dir.next_entry().await? {
        if entry.file_name() != ".complete" {
            entries.push(entry.path());
        }
    }
    if entries.len() == 1
        && async_fs::metadata(&entries[0])
            .await
            .is_ok_and(|meta| meta.is_dir())
    {
        Ok(entries.remove(0))
    } else {
        Ok(work.to_path_buf())
    }
}

async fn analyze(
    resolved: &ResolvedSource,
    staging: &Staging,
    options: &InstallOptions,
    locale: Option<&str>,
) -> Result<Analysis, Error> {
    let root = &staging.root;
    let mut warnings = Vec::new();
    let (desktop_path, desktop) = match find_desktop(root).await {
        Some(found) => (Some(found.0), Some(found.1)),
        None => {
            warnings.push("no .desktop file found in the bundle".into());
            (None, None)
        }
    };

    let desktop_name = desktop
        .as_ref()
        .and_then(|file| entry::localized(file, "Desktop Entry", "Name", locale));
    let source_name = util::name_from_file_name(&util::file_name(&resolved.path));
    let name = options.name.as_deref().or(desktop_name).unwrap_or_else(|| {
        if source_name.is_empty() {
            "Application"
        } else {
            &source_name
        }
    });

    let comment = desktop
        .as_ref()
        .and_then(|file| entry::localized(file, "Desktop Entry", "Comment", locale));
    let generic_name = desktop
        .as_ref()
        .and_then(|file| entry::localized(file, "Desktop Entry", "GenericName", locale));
    let categories = desktop
        .as_ref()
        .map(|file| entry::list_value(file.get("Desktop Entry", "Categories")))
        .unwrap_or_default();
    let mime_types = desktop
        .as_ref()
        .map(|file| entry::list_value(file.get("Desktop Entry", "MimeType")))
        .unwrap_or_default();
    let desktop_icon: Option<Box<str>> = desktop
        .as_ref()
        .and_then(|file| file.get("Desktop Entry", "Icon").map(|s| s.into()));
    let desktop_exec: Option<Box<str>> = desktop
        .as_ref()
        .and_then(|file| file.get("Desktop Entry", "Exec").map(|s| s.into()));
    let terminal = desktop
        .as_ref()
        .and_then(|file| file.get("Desktop Entry", "Terminal"))
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let startup_wm_class = desktop.as_ref().and_then(|file| {
        file.get("Desktop Entry", "StartupWMClass")
            .map(|s| s.into())
    });
    let desktop_version = desktop.as_ref().and_then(|file| {
        file.get("Desktop Entry", "X-AppImage-Version")
            .or_else(|| file.get("Desktop Entry", "X-Flatpak-Version"))
            .or_else(|| file.get("Desktop Entry", "X-Version"))
            .map(|s| s.into())
    });
    let version = desktop_version
        .or_else(|| util::guess_version(name).map(|s| s.into()))
        .or_else(|| util::guess_version(&util::file_name(&resolved.path)).map(|s| s.into()));

    let payload_size_future = async {
        match resolved.kind {
            BundleKind::AppImage => resolved.size,
            _ => directory_size(root).await,
        }
    };
    let candidates_future = async {
        match resolved.kind {
            BundleKind::AppImage => vec![util::file_name(&resolved.path).into()],
            _ => executable_candidates(root, name, desktop_exec.as_deref()).await,
        }
    };
    let (icon_path, payload_size, candidates) = tokio::join!(
        find_bundle_icon(root, desktop_icon.as_deref(), name),
        payload_size_future,
        candidates_future,
    );
    if icon_path.is_none() {
        warnings.push("no icon found in the bundle".into());
    }

    let executable = match options.executable.as_deref() {
        Some(candidate)
            if candidates.iter().any(|c| c.as_ref() == candidate)
                || async_fs::metadata(root.join(candidate))
                    .await
                    .is_ok_and(|meta| meta.is_file()) =>
        {
            Some(Arc::from(candidate))
        }
        _ => candidates.first().map(Arc::clone),
    };
    if executable.is_none() {
        return Err(Error::InvalidBundle(
            "no executable found in the bundle".into(),
        ));
    }
    if candidates.len() > 1 {
        warnings.push(
            format!(
                "{} executables found; using {}",
                candidates.len(),
                executable.as_deref().unwrap_or_default()
            )
            .into(),
        );
    }

    Ok(Analysis {
        kind: resolved.kind,
        name: name.into(),
        generic_name: generic_name.map(Into::into),
        comment: comment.map(Into::into),
        version,
        categories,
        mime_types,
        terminal,
        startup_wm_class,
        desktop_path,
        desktop,
        icon_path,
        executable,
        candidates,
        payload_size,
        warnings,
    })
}

async fn find_desktop(root: &Path) -> Option<(PathBuf, DesktopFile)> {
    let mut found: Vec<(usize, PathBuf)> =
        util::walk_dir_stream(WalkDir::new(root).max_depth(6).follow_links(true))
            .filter_map(|walked| {
                let candidate = (walked.file_type().is_file()
                    && walked.path().extension().and_then(|ext| ext.to_str()) == Some("desktop"))
                .then(|| (walked.depth(), walked.into_path()));
                future::ready(candidate)
            })
            .collect()
            .await;
    found.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    for (_, path) in found {
        let Ok(file) = DesktopFile::from_path(&path).await else {
            continue;
        };
        if file.get("Desktop Entry", "Name").is_some() {
            return Some((path, file));
        }
    }
    None
}

async fn find_bundle_icon(root: &Path, desktop_icon: Option<&str>, name: &str) -> Option<PathBuf> {
    let slug = util::slugify(name);
    let mut scored: Vec<(i32, PathBuf)> =
        util::walk_dir_stream(WalkDir::new(root).max_depth(10).follow_links(true))
            .filter_map(|walked| {
                if !walked.file_type().is_file() {
                    return future::ready(None);
                }
                let path = walked.path();
                let extension = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                let file_name = util::file_name(path);
                if !matches!(extension.as_str(), "png" | "svg" | "jpg" | "jpeg")
                    && file_name != ".DirIcon"
                {
                    return future::ready(None);
                }
                future::ready(Some((
                    walked.depth(),
                    walked.into_path(),
                    extension,
                    file_name,
                )))
            })
            .map(|(depth, path, extension, file_name)| {
                let slug = slug.as_str();
                async move {
                    let stem = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy())
                        .unwrap_or_default();
                    let mut score: i32 = 0;
                    if let Some(icon) = desktop_icon
                        && (file_name == icon || stem == icon)
                    {
                        score += 20;
                    }
                    if file_name == ".DirIcon" {
                        score += 12;
                    }
                    if stem.eq_ignore_ascii_case(slug) {
                        score += 10;
                    }
                    if stem.eq_ignore_ascii_case("icon") {
                        score += 6;
                    }
                    if path
                        .components()
                        .any(|part| part.as_os_str() == "icons" || part.as_os_str() == "pixmaps")
                    {
                        score += 4;
                    }
                    if extension == "svg" {
                        score += 3;
                    }
                    let size_path = path.clone();
                    if let Ok(Ok(size)) =
                        task::spawn_blocking(move || imagesize::size(&size_path)).await
                    {
                        score += (size.width.min(512) / 32) as i32;
                    }
                    score -= depth as i32;
                    (score, path)
                }
            })
            .buffer_unordered(BUNDLE_IO_CONCURRENCY)
            .collect()
            .await;
    scored.sort_by_key(|entry| Reverse(entry.0));
    scored.into_iter().next().map(|(_, path)| path)
}

async fn executable_candidates(
    root: &Path,
    name: &str,
    desktop_exec: Option<&str>,
) -> Vec<Arc<str>> {
    let slug = util::slugify(name);
    let exec_program = desktop_exec.and_then(entry::exec_program);
    let mut scored: Vec<(i32, Arc<str>)> =
        util::walk_dir_stream(WalkDir::new(root).max_depth(8).follow_links(false))
            .filter_map(|walked| {
                if !walked.file_type().is_file() {
                    return future::ready(None);
                }
                let path = walked.path();
                let file_name = util::file_name(path);
                let extension = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(str::to_ascii_lowercase);
                if extension.as_deref() == Some("so") || file_name.contains(".so.") {
                    return future::ready(None);
                }
                future::ready(Some((walked.into_path(), file_name, extension)))
            })
            .map(|(path, file_name, extension)| {
                let slug = slug.as_str();
                let exec_program = exec_program.as_deref();
                async move {
                    let relative = path.strip_prefix(root).unwrap_or(&path);
                    let relative = relative
                        .to_string_lossy()
                        .replace(path::MAIN_SEPARATOR, "/");
                    let stem = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let (is_elf, metadata) =
                        tokio::join!(util::is_elf(&path), async_fs::metadata(&path));
                    let mut score: i32 = 0;
                    if is_elf {
                        score += 6;
                    }
                    if let Ok(metadata) = metadata {
                        if metadata.permissions().mode() & 0o111 != 0 {
                            score += 4;
                        }
                        if metadata.len() < 512 {
                            score -= 4;
                        }
                    }
                    if relative.starts_with("bin/") || relative.contains("/bin/") {
                        score += 6;
                    }
                    if stem.eq_ignore_ascii_case(slug) {
                        score += 10;
                    } else if stem.to_ascii_lowercase().contains(slug) {
                        score += 5;
                    }
                    if let Some(program) = exec_program
                        && (program == relative
                            || program == file_name
                            || program.ends_with(&format!("/{file_name}")))
                    {
                        score += 12;
                    }
                    if extension.is_none() {
                        score += 2;
                    } else if extension.as_deref() == Some("sh") {
                        score += 1;
                    }
                    if relative.split('/').any(|part| {
                        matches!(
                            part,
                            "lib" | "lib32" | "lib64" | "share" | "doc" | "man" | "include"
                        )
                    }) {
                        score -= 10;
                    }
                    let depth = relative.matches('/').count() as i32;
                    score -= depth;
                    (score > 0).then(|| (score, Arc::from(relative)))
                }
            })
            .buffer_unordered(BUNDLE_IO_CONCURRENCY)
            .filter_map(future::ready)
            .collect()
            .await;
    scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    let mut result: Vec<Arc<str>> = Vec::new();
    for relative in scored.into_iter().map(|(_, r)| r) {
        if !result.contains(&relative) {
            result.push(relative);
        }
        if result.len() >= 20 {
            break;
        }
    }
    result
}

async fn directory_size(root: &Path) -> u64 {
    util::walk_dir_stream(WalkDir::new(root))
        .fold(0u64, |acc, walked| {
            let size = if walked.file_type().is_file() {
                walked.metadata().map_or(0, |meta| meta.len())
            } else {
                0
            };
            future::ready(acc.saturating_add(size))
        })
        .await
}

async fn unique_id(base: &str, install_root: &Path, sha256: &str) -> String {
    if !id_taken(base, install_root).await {
        return base.to_owned();
    }
    let short = &sha256[..8.min(sha256.len())];
    let candidate = format!("{base}-{short}");
    if !id_taken(&candidate, install_root).await {
        return candidate;
    }
    format!("{base}-{}", &sha256[..16.min(sha256.len())])
}

async fn id_taken(id: &str, install_root: &Path) -> bool {
    if async_fs::try_exists(install_root.join(id))
        .await
        .unwrap_or(false)
    {
        return true;
    }
    let desktop_name = format!("{id}.desktop");
    let checks = futures_future::join_all(paths::data_dirs().into_iter().map(|directory| {
        let candidate = directory.join("applications").join(&desktop_name);
        async move { async_fs::try_exists(&candidate).await.unwrap_or(false) }
    }))
    .await;
    checks.into_iter().any(|exists| exists)
}

async fn install_appimage(
    resolved: &ResolvedSource,
    id: &str,
    payload_dir: &Path,
    existing_bin: Option<&Path>,
) -> Result<(PathBuf, PathBuf), Error> {
    let executable = payload_dir.join(format!("{id}.AppImage"));
    async_fs::copy(&resolved.path, &executable).await?;
    set_executable(&executable).await?;
    let bin_link = create_bin_link(id, &executable, existing_bin).await?;
    Ok((executable, bin_link))
}

async fn install_archive(
    staging: &Staging,
    relative: &str,
    id: &str,
    payload_dir: &Path,
    existing_bin: Option<&Path>,
) -> Result<(PathBuf, PathBuf), Error> {
    copy_tree(&staging.root, payload_dir).await?;
    let executable = payload_dir.join(relative);
    let is_file = async_fs::metadata(&executable)
        .await
        .is_ok_and(|meta| meta.is_file());
    if !executable.starts_with(payload_dir) || !is_file {
        return Err(Error::InvalidBundle(
            format!("executable is missing: {relative}").into_boxed_str(),
        ));
    }
    set_executable(&executable).await?;
    let bin_link = create_bin_link(id, &executable, existing_bin).await?;
    Ok((executable, bin_link))
}

async fn create_bin_link(
    id: &str,
    executable: &Path,
    existing_bin: Option<&Path>,
) -> Result<PathBuf, Error> {
    let bin_dir = paths::bin_dir();
    paths::ensure_dir(&bin_dir).await?;
    let reuse_existing = match existing_bin {
        Some(path) if path.starts_with(&bin_dir) => match async_fs::symlink_metadata(path).await {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(_) => true,
        },
        _ => false,
    };
    let link = if reuse_existing {
        existing_bin.expect("checked above").to_path_buf()
    } else {
        bin_dir.join(id)
    };
    if let Ok(meta) = async_fs::symlink_metadata(&link).await {
        if meta.file_type().is_symlink() {
            let _ = async_fs::remove_file(&link).await;
        } else {
            return Err(Error::msg(format!(
                "binary already exists and is not a symlink: {}",
                link.display()
            )));
        }
    }
    async_fs::symlink(executable, &link).await?;
    Ok(link)
}

async fn set_executable(path: &Path) -> Result<(), Error> {
    let mut permissions = async_fs::metadata(path).await?.permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    async_fs::set_permissions(path, permissions).await?;
    Ok(())
}

async fn copy_tree(from: &Path, to: &Path) -> Result<(), Error> {
    use walkdir::os::unix::PermissionsExt as _;

    util::walk_dir_stream(WalkDir::new(from).follow_links(false))
        .map(|walked| async move {
            let relative = walked.path().strip_prefix(from).unwrap_or(walked.path());
            if relative.as_os_str().is_empty() {
                return Ok(());
            }
            let destination = to.join(relative);
            if walked.file_type().is_dir() {
                async_fs::create_dir_all(&destination).await?;
            } else if walked.file_type().is_symlink() {
                if let Some(parent) = destination.parent() {
                    async_fs::create_dir_all(parent).await?;
                }
                let target = async_fs::read_link(walked.path()).await?;
                let _ = async_fs::remove_file(&destination).await;
                async_fs::symlink(target, &destination).await?;
            } else if walked.file_type().is_file() {
                if let Some(parent) = destination.parent() {
                    async_fs::create_dir_all(parent).await?;
                }
                async_fs::copy(walked.path(), &destination).await?;
                if let Ok(metadata) = walked.metadata() {
                    let perms = Permissions::from_mode(metadata.permissions().mode());
                    let _ = async_fs::set_permissions(&destination, perms).await;
                }
            }
            Ok::<(), Error>(())
        })
        .buffer_unordered(BUNDLE_IO_CONCURRENCY)
        .try_collect::<()>()
        .await
}

async fn install_icon(
    source: Option<&Path>,
    id: &str,
) -> Result<(Vec<PathBuf>, Option<Box<str>>), Error> {
    let Some(source) = source else {
        return Ok((Vec::new(), None));
    };
    let Some(extension) = image_extension(source).await else {
        return Ok((Vec::new(), None));
    };
    let size_dir = if extension == "svg" {
        "scalable".to_owned()
    } else {
        let source = source.to_path_buf();
        match task::spawn_blocking(move || imagesize::size(&source)).await? {
            Ok(size) => nearest_icon_size(size.width.max(size.height)),
            Err(_) => "256x256".to_owned(),
        }
    };
    let directory = paths::hicolor_dir().join(size_dir).join("apps");
    paths::ensure_dir(&directory).await?;
    let destination = directory.join(format!("{id}.{extension}"));
    async_fs::copy(source, &destination).await?;
    Ok((vec![destination], Some(id.into())))
}

/// Determine an image type from its extension, falling back to magic bytes.
async fn image_extension(path: &Path) -> Option<&'static str> {
    if let Some(extension) = path.extension().and_then(|ext| ext.to_str()) {
        match extension.to_ascii_lowercase().as_str() {
            "png" => return Some("png"),
            "svg" => return Some("svg"),
            "jpg" | "jpeg" => return Some("jpg"),
            _ => {}
        }
    }
    let bytes = async_fs::read(path).await.ok()?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else {
        let head = &bytes[..bytes.len().min(512)];
        let text = String::from_utf8_lossy(head);
        text.contains("<svg").then_some("svg")
    }
}

fn nearest_icon_size(pixels: usize) -> String {
    const SIZES: [usize; 9] = [16, 22, 24, 32, 48, 64, 128, 256, 512];
    let chosen = SIZES
        .iter()
        .copied()
        .find(|size| *size >= pixels)
        .unwrap_or(512);
    format!("{chosen}x{chosen}")
}

struct DesktopSpec<'a> {
    id: &'a str,
    name: &'a str,
    name_overridden: bool,
    generic_name: Option<&'a str>,
    generic_name_overridden: bool,
    comment: Option<&'a str>,
    comment_overridden: bool,
    bin_link: &'a Path,
    icon_name: Option<&'a str>,
    terminal: bool,
    categories: &'a IndexSet<Category>,
    mime_types: &'a IndexSet<Arc<str>>,
    startup_wm_class: Option<&'a str>,
    desktop: Option<&'a DesktopFile>,
    executable: &'a Path,
}

async fn write_desktop(spec: &DesktopSpec<'_>) -> Result<PathBuf, Error> {
    let mut file = spec.desktop.cloned().unwrap_or_default();
    let binary = spec.bin_link.display().to_string();
    let mut codes = spec
        .desktop
        .and_then(|file| file.get("Desktop Entry", "Exec"))
        .map(entry::field_codes)
        .unwrap_or_default();
    if codes.is_empty() && !spec.mime_types.is_empty() {
        codes.push("%U".to_owned());
    }
    let exec = if codes.is_empty() {
        entry::quote_exec_arg(&binary)
    } else {
        format!("{} {}", entry::quote_exec_arg(&binary), codes.join(" "))
    };

    file.set("Desktop Entry", "Type", "Application");
    if spec.name_overridden {
        file.remove_localized("Desktop Entry", "Name");
    }
    file.set("Desktop Entry", "Name", spec.name);
    file.set("Desktop Entry", "Exec", &exec);
    file.set("Desktop Entry", "TryExec", &binary);
    file.set(
        "Desktop Entry",
        "Terminal",
        if spec.terminal { "true" } else { "false" },
    );
    file.set("Desktop Entry", "X-LAM-Managed", "true");
    file.remove("Desktop Entry", "NoDisplay");
    file.remove("Desktop Entry", "Hidden");
    file.remove("Desktop Entry", "OnlyShowIn");
    file.remove("Desktop Entry", "NotShowIn");
    file.remove("Desktop Entry", "DBusActivatable");
    if let Some(icon) = spec.icon_name {
        file.set("Desktop Entry", "Icon", icon);
    } else {
        file.remove("Desktop Entry", "Icon");
    }
    if spec.generic_name_overridden {
        file.remove_localized("Desktop Entry", "GenericName");
    }
    if let Some(generic_name) = spec.generic_name {
        file.set("Desktop Entry", "GenericName", generic_name);
    } else {
        file.remove("Desktop Entry", "GenericName");
    }
    if spec.comment_overridden {
        file.remove_localized("Desktop Entry", "Comment");
    }
    if let Some(comment) = spec.comment {
        file.set("Desktop Entry", "Comment", comment);
    } else {
        file.remove("Desktop Entry", "Comment");
    }
    if !spec.categories.is_empty() {
        file.set(
            "Desktop Entry",
            "Categories",
            &format!(
                "{};",
                spec.categories
                    .iter()
                    .map(|cat| cat.as_str())
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        );
    } else {
        file.remove("Desktop Entry", "Categories");
    }
    if !spec.mime_types.is_empty() {
        file.set(
            "Desktop Entry",
            "MimeType",
            &format!(
                "{};",
                spec.mime_types
                    .iter()
                    .map(|s| s.as_ref())
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        );
    } else {
        file.remove("Desktop Entry", "MimeType");
    }
    if let Some(class) = spec.startup_wm_class {
        file.set("Desktop Entry", "StartupWMClass", class);
    } else {
        file.remove("Desktop Entry", "StartupWMClass");
    }
    if file.get("Desktop Entry", "Path").is_some()
        && let Some(parent) = spec.executable.parent()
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
            file.set(&group, "Exec", &entry::rewrite_exec(&action_exec, &binary));
        }
    }

    let applications = paths::applications_dir();
    paths::ensure_dir(&applications).await?;
    let path = applications.join(format!("{}.desktop", spec.id));
    async_fs::write(&path, file.render()).await?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::fs::{
        self,
        File,
    };

    use api_types::{
        InstallOptions,
        InstallRequest,
        InstallSource,
    };

    use super::*;

    fn make_bundle(root: &Path) -> PathBuf {
        let bundle = root.join("bundle/MyApp");
        fs::create_dir_all(bundle.join("bin")).unwrap();
        let executable = bundle.join("bin/myapp");
        fs::write(&executable, b"\x7fELF\x02\x01\x01\x00fake").unwrap();
        fs::set_permissions(&executable, Permissions::from_mode(0o755)).unwrap();
        fs::write(
            bundle.join("myapp.desktop"),
            "[Desktop Entry]\nType=Application\nName=My App\nComment=A fixture\nExec=myapp %U\nIcon=myapp\nCategories=Utility;\nMimeType=x-scheme-handler/myapp;\n",
        )
        .unwrap();
        fs::write(
            bundle.join("myapp.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();

        let archive_path = root.join("MyApp.tar.gz");
        let file = File::create(&archive_path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        builder.append_dir_all("MyApp", &bundle).unwrap();
        builder.finish().unwrap();
        archive_path
    }

    #[test]
    fn installs_and_removes_archive_bundle() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();
        let archive = make_bundle(root);
        let install_root = home.join(".local/opt");

        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    };
                    let info = install(&install_root, None, request).await.unwrap();
                    assert_eq!(info.name.as_ref(), "My App");
                    assert!(info.managed);

                    let manifest = crate::registry::find(&install_root, &info.id)
                        .await
                        .unwrap();
                    assert!(manifest.executable.is_file());
                    assert!(manifest.desktop_file.is_file());
                    assert!(manifest.bin_link.is_symlink());
                    assert!(!manifest.icon_files.is_empty());

                    let desktop = fs::read_to_string(&manifest.desktop_file).unwrap();
                    assert!(desktop.contains("X-LAM-Managed=true"));
                    assert!(desktop.contains(&format!("Icon={}", info.id)));
                    assert!(desktop.contains(&manifest.bin_link.display().to_string()));
                    assert!(desktop.contains("MimeType=x-scheme-handler/myapp;"));

                    crate::registry::remove(&manifest, &install_root)
                        .await
                        .unwrap();
                    assert!(!install_root.join(info.id.as_ref()).exists());
                    assert!(!manifest.desktop_file.exists());
                    assert!(!manifest.bin_link.exists());
                });
            },
        );
    }

    #[test]
    fn update_replaces_existing_app_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();
        let archive = make_bundle(root);
        let install_root = home.join(".local/opt");

        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    };
                    let first = install(&install_root, None, request.clone()).await.unwrap();
                    let id = Arc::clone(&first.id);

                    // Update in place with a manually overridden name.
                    let options = InstallOptions {
                        name: Some("Renamed App".into()),
                        update_target: Some(Box::from(id.as_ref())),
                        ..Default::default()
                    };
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options,
                    };
                    let second = install(&install_root, None, request).await.unwrap();
                    assert_eq!(second.id, id);
                    assert_eq!(second.name.as_ref(), "Renamed App");

                    let manifest = crate::registry::find(&install_root, &id).await.unwrap();
                    assert!(manifest.executable.is_file());
                    assert!(manifest.desktop_file.is_file());
                    assert!(manifest.bin_link.is_symlink());

                    let desktop = fs::read_to_string(&manifest.desktop_file).unwrap();
                    assert!(desktop.contains("Name=Renamed App"));
                    assert!(desktop.contains("X-LAM-Managed=true"));

                    // Payload was overwritten, not duplicated.
                    let payload_entries: Vec<_> = fs::read_dir(install_root.join(id.as_ref()))
                        .unwrap()
                        .filter_map(Result::ok)
                        .collect();
                    assert!(
                        payload_entries
                            .iter()
                            .any(|entry| { entry.file_name().to_string_lossy() == "bin" })
                    );

                    crate::registry::remove(&manifest, &install_root)
                        .await
                        .unwrap();
                    assert!(!install_root.join(id.as_ref()).exists());
                });
            },
        );
    }

    #[test]
    fn icon_falls_back_to_previous_version_on_update() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();
        let archive = make_bundle(root);
        let install_root = home.join(".local/opt");

        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options: InstallOptions::default(),
                    };
                    let first = install(&install_root, None, request).await.unwrap();
                    let id = Arc::clone(&first.id);
                    let manifest = crate::registry::find(&install_root, &id).await.unwrap();
                    assert!(!manifest.icon_files.is_empty());
                    let icon_name = manifest.icon_name.clone().unwrap();

                    // Second bundle has no icon: the previous icon must be kept.
                    let plain = make_plain_bundle(root);
                    let options = InstallOptions {
                        update_target: Some(Box::from(id.as_ref())),
                        ..Default::default()
                    };
                    let request = InstallRequest {
                        source: InstallSource::File(plain.display().to_string().into()),
                        options,
                    };
                    let second = install(&install_root, None, request).await.unwrap();
                    assert_eq!(second.id, id);

                    let manifest = crate::registry::find(&install_root, &id).await.unwrap();
                    assert_eq!(manifest.icon_name.as_deref(), Some(icon_name.as_ref()));
                    for icon in &manifest.icon_files {
                        assert!(icon.is_file());
                    }

                    let desktop = fs::read_to_string(&manifest.desktop_file).unwrap();
                    assert!(desktop.contains(&format!("Icon={icon_name}")));

                    crate::registry::remove(&manifest, &install_root)
                        .await
                        .unwrap();
                    assert!(!install_root.join(id.as_ref()).exists());
                });
            },
        );
    }

    #[test]
    fn manual_icon_is_copied_as_is() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();

        let icon_path = root.join("brand.png");
        fs::write(&icon_path, b"\x89PNG\r\n\x1a\nfake").unwrap();
        let archive = make_bundle(root);
        let install_root = home.join(".local/opt");

        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let options = InstallOptions {
                        icon_path: Some(icon_path.display().to_string().into()),
                        icon_name: Some("brand-icon".into()),
                        ..Default::default()
                    };
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options,
                    };
                    let info = install(&install_root, None, request).await.unwrap();

                    let manifest = crate::registry::find(&install_root, &info.id)
                        .await
                        .unwrap();
                    assert_eq!(manifest.icon_name.as_deref(), Some("brand-icon"));
                    assert_eq!(manifest.icon_files.len(), 1);
                    assert!(
                        manifest.icon_files[0]
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .ends_with("brand-icon.png")
                    );

                    let desktop = fs::read_to_string(&manifest.desktop_file).unwrap();
                    assert!(desktop.contains("Icon=brand-icon"));

                    crate::registry::remove(&manifest, &install_root)
                        .await
                        .unwrap();
                });
            },
        );
    }

    #[test]
    fn manual_properties_override_detection() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();
        let archive = make_bundle(root);
        let install_root = home.join(".local/opt");

        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let options = InstallOptions {
                        name: Some("Custom Name".into()),
                        version: Some("9.9.9".into()),
                        generic_name: Some("Code Editor".into()),
                        comment: Some("Custom comment".into()),
                        icon_name: Some("utilities-terminal".into()),
                        categories: Some(IndexSet::from([Category::from_raw("Game")])),
                        mime_types: Some(IndexSet::from([Arc::from("x-scheme-handler/custom")])),
                        terminal: Some(true),
                        ..Default::default()
                    };
                    let request = InstallRequest {
                        source: InstallSource::File(archive.display().to_string().into()),
                        options,
                    };
                    let info = install(&install_root, None, request).await.unwrap();

                    let manifest = crate::registry::find(&install_root, &info.id)
                        .await
                        .unwrap();
                    assert_eq!(manifest.name.as_ref(), "Custom Name");
                    assert_eq!(manifest.version.as_deref(), Some("9.9.9"));
                    assert_eq!(manifest.icon_name.as_deref(), Some("utilities-terminal"));
                    assert!(manifest.icon_files.is_empty());

                    let desktop = fs::read_to_string(&manifest.desktop_file).unwrap();
                    assert!(desktop.contains("Name=Custom Name"));
                    assert!(desktop.contains("GenericName=Code Editor"));
                    assert!(desktop.contains("Comment=Custom comment"));
                    assert!(desktop.contains("Icon=utilities-terminal"));
                    assert!(desktop.contains("Categories=Game;"));
                    assert!(desktop.contains("MimeType=x-scheme-handler/custom;"));
                    assert!(desktop.contains("Terminal=true"));

                    crate::registry::remove(&manifest, &install_root)
                        .await
                        .unwrap();
                });
            },
        );
    }

    #[test]
    fn inspect_reports_detected_desktop_properties() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let home = root.join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        fs::create_dir_all(&data).unwrap();

        let bundle = root.join("bundle/Editor");
        fs::create_dir_all(bundle.join("bin")).unwrap();
        let executable = bundle.join("bin/editor");
        fs::write(&executable, b"\x7fELF\x02\x01\x01\x00fake").unwrap();
        fs::set_permissions(&executable, Permissions::from_mode(0o755)).unwrap();
        fs::write(
            bundle.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Acme Editor\nGenericName=Text Editor\nComment=Edit source code\nExec=editor %F\nCategories=Development;IDE;\nMimeType=text/plain;\nTerminal=true\nStartupWMClass=acme-editor\n",
        )
        .unwrap();

        let archive_path = root.join("AcmeEditor-2.1.0.tar.gz");
        {
            let file = File::create(&archive_path).unwrap();
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let mut builder = tar::Builder::new(encoder);
            builder.append_dir_all("Editor", &bundle).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }

        let install_root = home.join(".local/opt");
        let home = home.to_str().unwrap().to_owned();
        let data = data.to_str().unwrap().to_owned();
        let config = config.to_str().unwrap().to_owned();
        let cache = cache.to_str().unwrap().to_owned();

        temp_env::with_vars(
            [
                ("HOME", Some(home.as_str())),
                ("XDG_DATA_HOME", Some(data.as_str())),
                ("XDG_CONFIG_HOME", Some(config.as_str())),
                ("XDG_CACHE_HOME", Some(cache.as_str())),
            ],
            || {
                util::block_on(async {
                    let request = InstallRequest {
                        source: InstallSource::File(archive_path.display().to_string().into()),
                        options: InstallOptions::default(),
                    };
                    let preview = inspect(&install_root, None, request).await.unwrap();
                    assert_eq!(preview.name.as_ref(), "Acme Editor");
                    assert_eq!(preview.generic_name.as_deref(), Some("Text Editor"));
                    assert_eq!(preview.comment.as_deref(), Some("Edit source code"));
                    assert_eq!(preview.version.as_deref(), Some("2.1.0"));
                    assert!(preview.terminal);
                    assert_eq!(preview.startup_wm_class.as_deref(), Some("acme-editor"));
                    assert_eq!(
                        preview.categories,
                        IndexSet::from([
                            Category::from_raw("Development"),
                            Category::from_raw("IDE")
                        ])
                    );
                });
            },
        );
    }

    /// Bundle with a desktop entry and executable but no icon file.
    fn make_plain_bundle(root: &Path) -> PathBuf {
        let bundle = root.join("bundle/PlainApp");
        fs::create_dir_all(bundle.join("bin")).unwrap();
        let executable = bundle.join("bin/plainapp");
        fs::write(&executable, b"\x7fELF\x02\x01\x01\x00fake").unwrap();
        fs::set_permissions(&executable, Permissions::from_mode(0o755)).unwrap();
        fs::write(
            bundle.join("plainapp.desktop"),
            "[Desktop Entry]\nType=Application\nName=Plain App\nComment=No icon here\nExec=plainapp\nIcon=plainapp\nCategories=Utility;\n",
        )
        .unwrap();

        let archive_path = root.join("PlainApp.tar.gz");
        let file = File::create(&archive_path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        builder.append_dir_all("PlainApp", &bundle).unwrap();
        builder.finish().unwrap();
        archive_path
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn app_name_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z][A-Za-z0-9 ]{1,20}".prop_map(|s| s.trim().to_owned())
        }

        fn optional_text_strategy() -> impl Strategy<Value = Option<String>> {
            prop::option::of("[A-Za-z][A-Za-z0-9 .-]{1,24}".prop_map(|s| s.trim().to_owned()))
        }

        fn category_strategy() -> impl Strategy<Value = String> {
            prop_oneof![
                (0..api_types::StandardCategory::REGISTERED.len()).prop_map(|i| {
                    api_types::StandardCategory::REGISTERED[i]
                        .as_str()
                        .to_owned()
                }),
                "[A-Za-z][A-Za-z0-9_-]{1,12}",
            ]
        }

        fn make_staged_bundle(
            temp: &Path,
            exec_stem: &str,
            desktop: Option<&DesktopFile>,
            has_icon: bool,
        ) -> (ResolvedSource, Staging) {
            let root = temp.join("work/App");
            fs::create_dir_all(root.join("bin")).unwrap();

            let executable = root.join("bin").join(exec_stem);
            fs::write(&executable, b"\x7fELF\x02\x01\x01\x00fake-binary-payload").unwrap();
            fs::set_permissions(&executable, Permissions::from_mode(0o755)).unwrap();

            if let Some(file) = desktop {
                fs::write(root.join(format!("{exec_stem}.desktop")), file.render()).unwrap();
            }
            if has_icon {
                fs::write(
                    root.join(format!("{exec_stem}.svg")),
                    "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
                )
                .unwrap();
            }

            let resolved = ResolvedSource {
                kind: BundleKind::TarGz,
                path: temp.join(format!("{exec_stem}-1.0.0.tar.gz")),
                size: 1024,
                sha256: "0".repeat(64).into_boxed_str(),
                url: None,
            };
            let staging = Staging {
                directory: temp.to_path_buf(),
                root,
            };
            (resolved, staging)
        }

        proptest! {
            #![proptest_config(ProptestConfig {
                cases: 32,
                ..ProptestConfig::default()
            })]

            #[test]
            fn analyze_recovers_desktop_metadata(
                name in app_name_strategy(),
                generic_name in optional_text_strategy(),
                comment in optional_text_strategy(),
                categories in prop::collection::vec(category_strategy(), 0..4),
                terminal in any::<bool>(),
                startup_wm_class in optional_text_strategy(),
                exec_stem in "[a-z][a-z0-9_-]{1,12}",
            ) {
                let temp = tempfile::tempdir().unwrap();
                let mut desktop = DesktopFile::default();
                desktop.set("Desktop Entry", "Type", "Application");
                desktop.set("Desktop Entry", "Name", &name);
                desktop.set("Desktop Entry", "Exec", &format!("{exec_stem} %U"));
                desktop.set(
                    "Desktop Entry",
                    "Terminal",
                    if terminal { "true" } else { "false" },
                );
                if let Some(ref g) = generic_name {
                    desktop.set("Desktop Entry", "GenericName", g);
                }
                if let Some(ref c) = comment {
                    desktop.set("Desktop Entry", "Comment", c);
                }
                if !categories.is_empty() {
                    desktop.set(
                        "Desktop Entry",
                        "Categories",
                        &format!("{};", categories.join(";")),
                    );
                }
                if let Some(ref wm) = startup_wm_class {
                    desktop.set("Desktop Entry", "StartupWMClass", wm);
                }

                let (resolved, staging) =
                    make_staged_bundle(temp.path(), &exec_stem, Some(&desktop), true);
                let analysis = util::block_on(analyze(
                    &resolved,
                    &staging,
                    &InstallOptions::default(),
                    None,
                ))
                .unwrap();

                prop_assert_eq!(analysis.name.as_ref(), name.as_str());
                prop_assert_eq!(analysis.generic_name.as_deref(), generic_name.as_deref());
                prop_assert_eq!(analysis.comment.as_deref(), comment.as_deref());
                prop_assert_eq!(analysis.terminal, terminal);
                prop_assert_eq!(
                    analysis.startup_wm_class.as_deref(),
                    startup_wm_class.as_deref()
                );
                let expected_cats: IndexSet<Category> =
                    categories.iter().map(|s| Category::from_raw(s)).collect();
                prop_assert_eq!(analysis.categories, expected_cats);
            }

            #[test]
            fn analyze_selects_executable_candidate(
                exec_stem in "[a-z][a-z0-9_-]{1,12}",
                has_desktop in any::<bool>(),
            ) {
                let temp = tempfile::tempdir().unwrap();
                let desktop = has_desktop.then(|| {
                    let mut file = DesktopFile::default();
                    file.set("Desktop Entry", "Type", "Application");
                    file.set("Desktop Entry", "Name", "Sample");
                    file.set("Desktop Entry", "Exec", &format!("{exec_stem} %U"));
                    file
                });
                let (resolved, staging) =
                    make_staged_bundle(temp.path(), &exec_stem, desktop.as_ref(), false);
                let analysis = util::block_on(analyze(
                    &resolved,
                    &staging,
                    &InstallOptions::default(),
                    None,
                ))
                .unwrap();

                let expected_exec = format!("bin/{exec_stem}");
                prop_assert_eq!(analysis.executable.as_deref(), Some(expected_exec.as_str()));
                prop_assert!(analysis.candidates.iter().any(|c| c.as_ref() == expected_exec));
            }

            #[test]
            fn analyze_warns_when_desktop_missing(exec_stem in "[a-z][a-z0-9_-]{1,12}") {
                let temp = tempfile::tempdir().unwrap();
                let (resolved, staging) = make_staged_bundle(temp.path(), &exec_stem, None, true);
                let analysis = util::block_on(analyze(
                    &resolved,
                    &staging,
                    &InstallOptions::default(),
                    None,
                ))
                .unwrap();

                prop_assert!(analysis.desktop.is_none());
                prop_assert!(analysis.warnings.iter().any(|w| w.contains("no .desktop file")));
            }

            #[test]
            fn analyze_warns_when_icon_missing(exec_stem in "[a-z][a-z0-9_-]{1,12}") {
                let temp = tempfile::tempdir().unwrap();
                let (resolved, staging) = make_staged_bundle(temp.path(), &exec_stem, None, false);
                let analysis = util::block_on(analyze(
                    &resolved,
                    &staging,
                    &InstallOptions::default(),
                    None,
                ))
                .unwrap();

                prop_assert!(analysis.icon_path.is_none());
                prop_assert!(analysis.warnings.iter().any(|w| w.contains("no icon")));
            }
        }
    }
}
