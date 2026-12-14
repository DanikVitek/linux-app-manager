//! XDG-aware filesystem locations used by the application.

use std::path::{
    Path,
    PathBuf,
};

use tokio::fs;
use xdg::BaseDirectories;

use crate::error::Error;

/// Prefix used for this application's own config, data and cache files.
const APP_DIR: &str = "linux-app-manager";

fn base() -> BaseDirectories {
    BaseDirectories::new()
}

fn app() -> BaseDirectories {
    BaseDirectories::with_prefix(APP_DIR)
}

fn data_home() -> PathBuf {
    base()
        .get_data_home()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// User XDG config home (`~/.config` or `$XDG_CONFIG_HOME`).
pub fn config_home() -> PathBuf {
    base()
        .get_config_home()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// Every XDG config directory, user directory first.
pub fn config_dirs() -> Vec<PathBuf> {
    let mut dirs = base().get_config_dirs();
    dirs.insert(0, config_home());
    dirs
}

/// Every XDG data directory, user directory first.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = base().get_data_dirs();
    dirs.insert(0, data_home());
    dirs
}

/// System XDG data directories (`$XDG_DATA_DIRS`), excluding the user data home.
pub fn system_data_dirs() -> Vec<PathBuf> {
    base().get_data_dirs()
}

/// `~/.local/share/applications` (or the XDG equivalent).
pub fn applications_dir() -> PathBuf {
    data_home().join("applications")
}

/// `~/.local/share/kio/servicemenus` (or the XDG equivalent) for KDE Dolphin service menus.
pub fn kio_service_menus_dir() -> PathBuf {
    data_home().join("kio/servicemenus")
}

/// `~/.local/bin` (or the sibling of the XDG data home).
pub fn bin_dir() -> PathBuf {
    data_home()
        .parent()
        .map_or_else(|| PathBuf::from("/tmp/bin"), |parent| parent.join("bin"))
}

/// `~/.local/opt`, the user-local equivalent of `/opt`.
pub fn default_install_root() -> PathBuf {
    data_home()
        .parent()
        .map_or_else(|| PathBuf::from("/tmp/opt"), |parent| parent.join("opt"))
}

/// `~/.local/share/icons/hicolor`.
pub fn hicolor_dir() -> PathBuf {
    data_home().join("icons/hicolor")
}

/// `~/.cache/linux-app-manager`.
pub fn cache_dir() -> PathBuf {
    app()
        .get_cache_home()
        .unwrap_or_else(|| PathBuf::from("/tmp/linux-app-manager"))
}

/// Path of the settings file.
pub fn settings_path() -> PathBuf {
    app()
        .get_config_home()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("config.toml")
}

/// Create a directory and return it, mapping errors.
pub async fn ensure_dir(path: &Path) -> Result<(), Error> {
    fs::create_dir_all(path).await?;
    Ok(())
}
