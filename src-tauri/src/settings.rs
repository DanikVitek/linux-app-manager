//! Loading and persisting user settings.

use api_types::Settings;

use crate::error::Error;
use crate::paths;

/// Read settings from disk, falling back to defaults when absent or invalid.
pub fn load() -> Settings {
    let path = paths::settings_path();
    match std::fs::read_to_string(&path) {
        Ok(contents) => toml::from_str(&contents).unwrap_or_default(),
        Err(_) => Settings::default(),
    }
}

/// Persist settings with an atomic rename.
pub fn save(settings: &Settings) -> Result<(), Error> {
    let path = paths::settings_path();
    if let Some(parent) = path.parent() {
        paths::ensure_dir(parent)?;
    }
    let contents = toml::to_string_pretty(settings)?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Expand a leading `~` and validate that the result is absolute.
pub fn resolve_install_root(root: Option<&str>) -> Result<std::path::PathBuf, Error> {
    let Some(root) = root else {
        return Ok(paths::default_install_root());
    };
    let root = root.trim();
    let expanded = if let Some(rest) = root.strip_prefix("~/") {
        let home = std::env::var_os("HOME").unwrap_or_default();
        std::path::PathBuf::from(home).join(rest)
    } else {
        std::path::PathBuf::from(root)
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
            install_root: Some("/home/user/.local/opt".to_owned()),
            show_hidden: true,
            group_by_category: false,
            locale: Some("uk-UA".to_owned()),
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
