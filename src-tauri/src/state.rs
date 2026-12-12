//! Shared runtime state managed by Tauri.

use api_types::Settings;
use hashbrown::HashMap;
use parking_lot::{
    Mutex,
    RwLock,
};

use crate::settings;

/// State shared by all commands.
pub struct AppState {
    settings: RwLock<Settings>,
    icon_cache: Mutex<HashMap<String, Option<Box<str>>>>,
}

impl AppState {
    /// Load state from disk.
    pub fn load() -> Self {
        Self {
            settings: RwLock::new(settings::load()),
            icon_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Current settings snapshot.
    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    /// Replace and persist settings.
    pub fn update_settings(&self, new: Settings) -> Result<Settings, crate::error::Error> {
        settings::save(&new)?;
        *self.settings.write() = new.clone();
        Ok(new)
    }

    /// Resolved installation root.
    pub fn install_root(&self) -> Result<std::path::PathBuf, crate::error::Error> {
        let root = self.settings.read().install_root.clone();
        settings::resolve_install_root(root.as_deref())
    }

    /// Look up a cached icon data URL.
    pub fn cached_icon(&self, key: &str) -> Option<Option<Box<str>>> {
        self.icon_cache.lock().get(key).cloned()
    }

    /// Cache an icon data URL.
    pub fn cache_icon(&self, key: &str, value: Option<&str>) {
        self.icon_cache
            .lock()
            .insert(key.to_owned(), value.map(|v| v.into()));
    }

    /// Remove a cached icon entry so it is reloaded from disk next time.
    pub fn invalidate_icon(&self, key: &str) {
        self.icon_cache.lock().remove(key);
    }
}
