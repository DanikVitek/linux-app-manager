//! Shared runtime state managed by Tauri.

use std::path::PathBuf;
use std::sync::Arc;

use api_types::Settings;
use hashbrown::HashMap;
use parking_lot::{
    Mutex,
    RwLock,
};

use crate::error::Error;
use crate::settings;

/// State shared by all commands.
pub struct AppState {
    settings: RwLock<Settings>,
    icon_cache: Mutex<HashMap<Box<str>, Option<Arc<str>>>>,
    launch_install_target: Mutex<Option<Box<str>>>,
}

impl AppState {
    /// Load state from disk, recording an optional CLI install target.
    pub fn load(launch_install_target: Option<Box<str>>) -> Self {
        Self::from_settings(settings::load(), launch_install_target)
    }

    /// Construct state from in-memory settings (without reading from disk).
    pub fn from_settings(settings: Settings, launch_install_target: Option<Box<str>>) -> Self {
        Self {
            settings: RwLock::new(settings),
            icon_cache: Mutex::new(HashMap::new()),
            launch_install_target: Mutex::new(launch_install_target),
        }
    }

    /// Pending bundle path supplied on the command line for standalone installation.
    pub fn launch_install_target(&self) -> Option<Box<str>> {
        self.launch_install_target.lock().clone()
    }

    /// Clear any pending standalone launch install target.
    pub fn clear_launch_install_target(&self) {
        *self.launch_install_target.lock() = None;
    }

    /// Current settings snapshot.
    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    /// Replace and persist settings.
    pub async fn update_settings(&self, new: Settings) -> Result<Settings, Error> {
        settings::save(&new).await?;
        *self.settings.write() = new.clone();
        Ok(new)
    }

    /// Resolved installation root.
    pub fn install_root(&self) -> Result<PathBuf, Error> {
        let settings = self.settings.read();
        settings::resolve_install_root(settings.install_root.as_deref())
    }

    /// Look up a cached icon data URL.
    pub fn cached_icon(&self, key: &str) -> Option<Option<Arc<str>>> {
        self.icon_cache.lock().get(key).cloned()
    }

    /// Cache an icon data URL.
    pub fn cache_icon(&self, key: &str, value: Option<Arc<str>>) {
        self.icon_cache.lock().insert(Box::from(key), value);
    }

    /// Remove a cached icon entry so it is reloaded from disk next time.
    pub fn invalidate_icon(&self, key: &str) {
        self.icon_cache.lock().remove(key);
    }
}
