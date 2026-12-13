//! Desktop environment integration helpers (KDE Dolphin KIO service menu).

use std::io::Write as _;
use std::path::{
    Path,
    PathBuf,
};

use api_types::SystemIntegrationStatus;

use crate::desktop::entry::{
    escape_value,
    quote_exec_arg,
};
use crate::error::Error;
use crate::paths;

/// File name of the KDE KIO service menu installed for Dolphin.
pub const KDE_SERVICE_MENU_FILENAME: &str = "linux-app-manager-install.desktop";

/// Default system-wide KDE KIO service menu location installed by `.deb`/`.rpm` packages.
pub const KDE_SYSTEM_SERVICE_MENU_PATH: &str =
    "/usr/share/kio/servicemenus/linux-app-manager-install.desktop";

/// Bundle MIME types advertised by the KDE Dolphin service menu.
pub const KDE_SERVICE_MENU_MIME_TYPES: &[&str] = &[
    "application/vnd.appimage",
    "application/x-iso9660-appimage",
    "application/x-compressed-tar",
    "application/x-xz-compressed-tar",
    "application/x-zstd-compressed-tar",
    "application/x-tar",
    "application/zip",
];

/// Path to the current user's KDE KIO service menu file.
pub fn kde_user_service_menu_path() -> PathBuf {
    paths::kio_service_menus_dir().join(KDE_SERVICE_MENU_FILENAME)
}

/// Resolve the executable path that desktop integrations should invoke.
///
/// Prefers `$APPIMAGE` when running from an AppImage so the service menu does not
/// point at a temporary `/tmp/.mount_*` path, then falls back to `current_exe()`,
/// and finally to `"linux-app-manager"` on `$PATH`.
pub fn resolve_executable() -> Box<str> {
    let appimage = std::env::var("APPIMAGE").ok();
    let current_exe = std::env::current_exe().ok();
    resolve_executable_with(appimage.as_deref(), current_exe.as_deref())
}

pub(crate) fn resolve_executable_with(
    appimage_env: Option<&str>,
    current_exe: Option<&Path>,
) -> Box<str> {
    if let Some(path) = appimage_env.map(str::trim).filter(|s| !s.is_empty()) {
        return path.into();
    }
    if let Some(path) = current_exe.and_then(Path::to_str).filter(|s| !s.is_empty()) {
        return path.into();
    }
    "linux-app-manager".into()
}

/// Render the KDE Plasma 5/6 KIO service menu `.desktop` file for `exec_program`.
///
/// # Errors
/// Returns [`Error::Desktop`] if `exec_program` is empty or contains control characters.
pub fn render_kde_service_menu(exec_program: &str) -> Result<String, Error> {
    if exec_program.trim().is_empty()
        || exec_program.chars().any(|ch| ch.is_control() || ch == '\0')
    {
        return Err(Error::Desktop(
            "invalid executable path for KDE service menu".into(),
        ));
    }

    let quoted = quote_exec_arg(exec_program);
    let mut exec_raw = String::with_capacity(quoted.len() + " --install %f".len());
    exec_raw.push_str(&quoted);
    exec_raw.push_str(" --install %f");
    let escaped_exec = escape_value(&exec_raw);

    let mime_list = KDE_SERVICE_MENU_MIME_TYPES.join(";");
    let mut out = String::with_capacity(384 + escaped_exec.len());
    out.push_str("[Desktop Entry]\n");
    out.push_str("Type=Service\n");
    out.push_str("MimeType=");
    out.push_str(&mime_list);
    out.push_str(";\n");
    out.push_str("Actions=installWithLam;\n");
    out.push_str("X-KDE-Priority=TopLevel\n");
    out.push('\n');
    out.push_str("[Desktop Action installWithLam]\n");
    out.push_str("Name=Install with Linux App Manager\n");
    out.push_str("Name[uk]=Встановити за допомогою Linux App Manager\n");
    out.push_str("Icon=linux-app-manager\n");
    out.push_str("Exec=");
    out.push_str(&escaped_exec);
    out.push('\n');
    Ok(out)
}

/// Inspect current KDE context menu integration status.
pub fn status() -> SystemIntegrationStatus {
    let user_path = kde_user_service_menu_path();
    let system_dirs = paths::system_data_dirs();
    let exec = resolve_executable();
    status_in(&user_path, &system_dirs, &exec, true)
}

pub(crate) fn status_in(
    user_menu_path: &Path,
    system_data_dirs: &[PathBuf],
    exec_program: &str,
    check_default_system_path: bool,
) -> SystemIntegrationStatus {
    let kde_user_installed = user_menu_path.is_file();
    let kde_system_installed = (check_default_system_path
        && Path::new(KDE_SYSTEM_SERVICE_MENU_PATH).is_file())
        || system_data_dirs.iter().any(|dir| {
            dir.join("kio/servicemenus")
                .join(KDE_SERVICE_MENU_FILENAME)
                .is_file()
        });
    SystemIntegrationStatus {
        kde_user_installed,
        kde_system_installed,
        kde_user_path: user_menu_path.display().to_string().into(),
        resolved_exec: exec_program.into(),
    }
}

/// Enable or disable the per-user KDE Dolphin context menu, returning updated status.
///
/// # Errors
/// Returns an error if the service menu file cannot be written or removed.
pub fn set_kde_context_menu(enabled: bool) -> Result<SystemIntegrationStatus, Error> {
    let user_path = kde_user_service_menu_path();
    let exec = resolve_executable();
    if enabled {
        install_kde_service_menu_at(&user_path, &exec)?;
    } else {
        remove_kde_service_menu_at(&user_path)?;
    }
    let system_dirs = paths::system_data_dirs();
    Ok(status_in(&user_path, &system_dirs, &exec, true))
}

/// Atomically install (or update) the KDE service menu at `path`.
pub(crate) fn install_kde_service_menu_at(path: &Path, exec_program: &str) -> Result<(), Error> {
    let content = render_kde_service_menu(exec_program)?;
    let target = resolve_writable_target(path)?;
    write_atomic(&target, &content)
}

/// Remove the per-user KDE service menu at `path`, succeeding if it is already absent.
pub(crate) fn remove_kde_service_menu_at(path: &Path) -> Result<(), Error> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Err(Error::msg(format!(
            "service menu path is a directory: {}",
            path.display()
        ))),
        Ok(_) => {
            std::fs::remove_file(path)?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn resolve_writable_target(path: &Path) -> Result<PathBuf, Error> {
    let target = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if !path.exists() {
                return Err(Error::msg(format!(
                    "refusing to overwrite dangling symlink: {}",
                    path.display()
                )));
            }
            std::fs::canonicalize(path)?
        }
        Ok(meta) if meta.is_dir() => {
            return Err(Error::msg(format!(
                "service menu path is a directory: {}",
                path.display()
            )));
        }
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(err.into()),
    };

    if let Ok(meta) = std::fs::metadata(&target) {
        if meta.is_dir() {
            return Err(Error::msg(format!(
                "service menu target is a directory: {}",
                target.display()
            )));
        }
        if meta.permissions().readonly() {
            return Err(Error::msg(format!(
                "service menu file is read-only: {}",
                target.display()
            )));
        }
    }

    Ok(target)
}

fn write_atomic(target: &Path, contents: &str) -> Result<(), Error> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            Error::msg(format!(
                "invalid service menu target path: {}",
                target.display()
            ))
        })?;
    std::fs::create_dir_all(parent)?;

    let existing_perms = std::fs::metadata(target)
        .ok()
        .map(|meta| meta.permissions());

    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(contents.as_bytes())?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;

    if let Some(perms) = existing_perms {
        tmp.as_file().set_permissions(perms)?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            // Executable bit ensures Dolphin trusts user-local service menus on Plasma 5 & 6.
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o755))?;
        }
    }

    tmp.persist(target).map_err(|err| Error::Io(err.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::desktop::entry::{
        DesktopFile,
        exec_tokens,
        list_value,
    };

    #[test]
    fn renders_standard_exec_without_extra_quotes() {
        let rendered = render_kde_service_menu("/usr/bin/linux-app-manager").unwrap();
        let file = DesktopFile::parse(&rendered);
        assert_eq!(file.get("Desktop Entry", "Type"), Some("Service"));
        assert_eq!(
            file.get("Desktop Entry", "Actions"),
            Some("installWithLam;")
        );
        assert_eq!(
            file.get("Desktop Entry", "X-KDE-Priority"),
            Some("TopLevel")
        );
        assert_eq!(
            file.get("Desktop Action installWithLam", "Exec"),
            Some("/usr/bin/linux-app-manager --install %f")
        );
        assert_eq!(
            file.get("Desktop Action installWithLam", "Icon"),
            Some("linux-app-manager")
        );
    }

    #[test]
    fn quotes_executable_path_with_spaces() {
        let rendered =
            render_kde_service_menu("/home/user/My Apps/Linux App Manager.AppImage").unwrap();
        let file = DesktopFile::parse(&rendered);
        let exec = file
            .get("Desktop Action installWithLam", "Exec")
            .expect("Exec must exist");
        assert_eq!(
            exec,
            "\"/home/user/My Apps/Linux App Manager.AppImage\" --install %f"
        );
        let tokens: Vec<String> = exec_tokens(exec).into_iter().map(|(_, t)| t).collect();
        assert_eq!(
            tokens,
            vec![
                "/home/user/My Apps/Linux App Manager.AppImage",
                "--install",
                "%f"
            ]
        );
    }

    #[test]
    fn rejects_empty_or_control_char_exec() {
        assert!(render_kde_service_menu("").is_err());
        assert!(render_kde_service_menu("   ").is_err());
        assert!(render_kde_service_menu("/usr/bin/lam\nExec=evil").is_err());
        assert!(render_kde_service_menu("/usr/bin/lam\0arg").is_err());
    }

    #[test]
    fn resolve_executable_prefers_appimage_env() {
        let resolved = resolve_executable_with(
            Some("/home/user/Apps/LAM.AppImage"),
            Some(Path::new("/tmp/.mount_LAM/usr/bin/linux-app-manager")),
        );
        assert_eq!(resolved.as_ref(), "/home/user/Apps/LAM.AppImage");
    }

    #[test]
    fn resolve_executable_falls_back_to_current_exe_and_default() {
        let from_exe =
            resolve_executable_with(Some("  "), Some(Path::new("/usr/bin/linux-app-manager")));
        assert_eq!(from_exe.as_ref(), "/usr/bin/linux-app-manager");

        let fallback = resolve_executable_with(None, None);
        assert_eq!(fallback.as_ref(), "linux-app-manager");
    }

    #[test]
    fn install_and_remove_kde_service_menu_atomically() {
        let dir = TempDir::new().unwrap();
        let menu_path = dir
            .path()
            .join("kio/servicemenus")
            .join(KDE_SERVICE_MENU_FILENAME);

        install_kde_service_menu_at(&menu_path, "/opt/lam/linux-app-manager").unwrap();
        assert!(menu_path.is_file());

        let contents = std::fs::read_to_string(&menu_path).unwrap();
        let parsed = DesktopFile::parse(&contents);
        assert_eq!(
            parsed.get("Desktop Action installWithLam", "Exec"),
            Some("/opt/lam/linux-app-manager --install %f")
        );

        remove_kde_service_menu_at(&menu_path).unwrap();
        assert!(!menu_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_sets_executable_permissions_on_unix() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TempDir::new().unwrap();
        let menu_path = dir
            .path()
            .join("kio/servicemenus")
            .join(KDE_SERVICE_MENU_FILENAME);

        install_kde_service_menu_at(&menu_path, "/usr/bin/linux-app-manager").unwrap();
        let mode = std::fs::metadata(&menu_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn install_and_remove_are_idempotent() {
        let dir = TempDir::new().unwrap();
        let menu_path = dir.path().join(KDE_SERVICE_MENU_FILENAME);

        remove_kde_service_menu_at(&menu_path).unwrap();
        install_kde_service_menu_at(&menu_path, "/usr/bin/linux-app-manager").unwrap();
        let first = std::fs::read_to_string(&menu_path).unwrap();
        install_kde_service_menu_at(&menu_path, "/usr/bin/linux-app-manager").unwrap();
        let second = std::fs::read_to_string(&menu_path).unwrap();
        assert_eq!(first, second);

        remove_kde_service_menu_at(&menu_path).unwrap();
        remove_kde_service_menu_at(&menu_path).unwrap();
        assert!(!menu_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn install_rejects_dangling_symlink_and_directory() {
        let dir = TempDir::new().unwrap();
        let dangling = dir.path().join("dangling.desktop");
        std::os::unix::fs::symlink(dir.path().join("missing.desktop"), &dangling).unwrap();
        assert!(install_kde_service_menu_at(&dangling, "/usr/bin/lam").is_err());

        let subdir = dir.path().join("dir.desktop");
        std::fs::create_dir_all(&subdir).unwrap();
        assert!(install_kde_service_menu_at(&subdir, "/usr/bin/lam").is_err());
        assert!(remove_kde_service_menu_at(&subdir).is_err());
    }

    #[test]
    fn status_detects_user_and_system_installations() {
        let dir = TempDir::new().unwrap();
        let user_path = dir
            .path()
            .join("user/kio/servicemenus")
            .join(KDE_SERVICE_MENU_FILENAME);
        let sys_data = dir.path().join("sys");
        let sys_menu = sys_data
            .join("kio/servicemenus")
            .join(KDE_SERVICE_MENU_FILENAME);

        let initial = status_in(
            &user_path,
            core::slice::from_ref(&sys_data),
            "/bin/lam",
            false,
        );
        assert!(!initial.kde_user_installed);
        assert!(!initial.kde_system_installed);

        install_kde_service_menu_at(&sys_menu, "/usr/bin/linux-app-manager").unwrap();
        let sys_only = status_in(
            &user_path,
            core::slice::from_ref(&sys_data),
            "/bin/lam",
            false,
        );
        assert!(!sys_only.kde_user_installed);
        assert!(sys_only.kde_system_installed);

        install_kde_service_menu_at(&user_path, "/bin/lam").unwrap();
        let both = status_in(
            &user_path,
            core::slice::from_ref(&sys_data),
            "/bin/lam",
            false,
        );
        assert!(both.kde_user_installed);
        assert!(both.kde_system_installed);
    }

    #[test]
    fn xdg_data_home_override_controls_user_service_menu_path() {
        let dir = TempDir::new().unwrap();
        let data_home = dir.path().join("xdg-data");
        temp_env::with_vars([("XDG_DATA_HOME", Some(data_home.as_os_str()))], || {
            let expected = data_home
                .join("kio/servicemenus")
                .join(KDE_SERVICE_MENU_FILENAME);
            assert_eq!(kde_user_service_menu_path(), expected);
        });
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn exec_path_strategy() -> impl Strategy<Value = String> {
            "/[A-Za-z0-9 _./\"$'\\\\-]{1,48}"
                .prop_filter("must be non-empty when trimmed", |s| !s.trim().is_empty())
        }

        proptest! {
            #[test]
            fn render_kde_service_menu_roundtrips_exec_program(exec in exec_path_strategy()) {
                let rendered = render_kde_service_menu(&exec).unwrap();
                let parsed = DesktopFile::parse(&rendered);
                let exec_line = parsed
                    .get("Desktop Action installWithLam", "Exec")
                    .expect("Exec line missing");
                let tokens: Vec<String> = exec_tokens(exec_line).into_iter().map(|(_, t)| t).collect();
                prop_assert_eq!(tokens.first().map(String::as_str), Some(exec.as_str()));
            }

            #[test]
            fn render_kde_service_menu_always_passes_install_flag_and_file_code(
                exec in exec_path_strategy()
            ) {
                let rendered = render_kde_service_menu(&exec).unwrap();
                let parsed = DesktopFile::parse(&rendered);
                let exec_line = parsed
                    .get("Desktop Action installWithLam", "Exec")
                    .expect("Exec line missing");
                let tokens: Vec<String> = exec_tokens(exec_line).into_iter().map(|(_, t)| t).collect();
                prop_assert_eq!(tokens.len(), 3);
                prop_assert_eq!(tokens[1].as_str(), "--install");
                prop_assert_eq!(tokens[2].as_str(), "%f");
            }

            #[test]
            fn render_kde_service_menu_declares_all_supported_mime_types(
                exec in exec_path_strategy()
            ) {
                let rendered = render_kde_service_menu(&exec).unwrap();
                let parsed = DesktopFile::parse(&rendered);
                let mimes = list_value::<Box<str>>(parsed.get("Desktop Entry", "MimeType"));
                for expected in KDE_SERVICE_MENU_MIME_TYPES {
                    prop_assert!(mimes.contains(*expected));
                }
            }

            #[test]
            fn render_kde_service_menu_has_localized_action_names(exec in exec_path_strategy()) {
                let rendered = render_kde_service_menu(&exec).unwrap();
                let parsed = DesktopFile::parse(&rendered);
                prop_assert_eq!(
                    parsed.get("Desktop Action installWithLam", "Name"),
                    Some("Install with Linux App Manager")
                );
                prop_assert_eq!(
                    parsed.get("Desktop Action installWithLam", "Name[uk]"),
                    Some("Встановити за допомогою Linux App Manager")
                );
            }

            #[test]
            fn install_kde_service_menu_is_idempotent(exec in exec_path_strategy()) {
                let dir = TempDir::new().unwrap();
                let path = dir.path().join(KDE_SERVICE_MENU_FILENAME);
                install_kde_service_menu_at(&path, &exec).unwrap();
                let first = std::fs::read_to_string(&path).unwrap();
                install_kde_service_menu_at(&path, &exec).unwrap();
                let second = std::fs::read_to_string(&path).unwrap();
                prop_assert_eq!(first, second);
            }
        }
    }
}
