//! Loading and persisting user settings.

use std::path::PathBuf;
use std::{
    env,
    fs,
};

use api_types::Settings;

use crate::error::Error;
use crate::{
    paths,
    util,
};

/// Default permissions for newly created settings files (`rw-r--r--`).
const SETTINGS_FILE_MODE: u32 = 0o644;

/// Read settings from disk, falling back to defaults when absent or invalid.
pub fn load() -> Settings {
    let path = paths::settings_path();
    match fs::read_to_string(&path) {
        Ok(contents) => toml::from_str(&contents).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

/// Persist settings with an atomic rename.
pub async fn save(settings: &Settings) -> Result<(), Error> {
    let path = paths::settings_path();
    let contents = toml::to_string_pretty(settings)?;
    util::write_atomic(&path, contents.as_bytes(), SETTINGS_FILE_MODE, "settings").await
}

/// Expand a leading `~` and validate that the result is absolute.
pub fn resolve_install_root(root: Option<&str>) -> Result<PathBuf, Error> {
    let Some(root) = root else {
        return Ok(paths::default_install_root());
    };
    let root = root.trim();
    let expanded = if let Some(rest) = root.strip_prefix("~/") {
        let home = env::var_os("HOME").unwrap_or_default();
        PathBuf::from(home).join(rest)
    } else {
        PathBuf::from(root)
    };
    if !expanded.is_absolute() {
        return Err(Error::msg(format!(
            "install root must be absolute: {}",
            expanded.display()
        )));
    }
    Ok(expanded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_toml() {
        let settings = Settings {
            install_root: Some("/home/user/.local/opt".into()),
            show_hidden: true,
            group_by_category: false,
            locale: Some("uk-UA".into()),
        };
        let text = toml::to_string_pretty(&settings).unwrap();
        let parsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(parsed, settings);
    }

    #[test]
    fn default_settings_omit_empty_values() {
        let text = toml::to_string_pretty(&Settings::default()).unwrap();
        assert!(!text.contains("installRoot"));
        assert!(!text.contains("locale"));
    }
}
