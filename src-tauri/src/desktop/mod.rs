//! Desktop entry discovery.

pub mod categories;
pub mod entry;
pub mod icons;
pub mod integration;
pub mod mimeapps;

use std::path;
use std::sync::Arc;

use hashbrown::HashSet;
use walkdir::WalkDir;

use crate::paths;

/// Scan all XDG application directories for visible desktop entries.
///
/// Entries from the user data directory take precedence over system ones
/// with the same desktop file id.
pub fn scan(locale: Option<&str>, show_hidden: bool) -> Vec<entry::DesktopEntry> {
    let mut seen: HashSet<Arc<str>> = HashSet::new();
    let mut entries: Vec<entry::DesktopEntry> = Vec::new();
    for data_dir in paths::data_dirs() {
        let applications = data_dir.join("applications");
        if !applications.is_dir() {
            continue;
        }
        for walked in WalkDir::new(&applications)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !walked.file_type().is_file() {
                continue;
            }
            let path = walked.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(relative) = path.strip_prefix(&applications) else {
                continue;
            };
            let id: Arc<str> = relative
                .with_extension("")
                .to_string_lossy()
                .replace(path::MAIN_SEPARATOR, "-")
                .into();
            if !seen.insert(Arc::clone(&id)) {
                continue;
            }
            match entry::DesktopEntry::from_file(path, id, locale) {
                Ok(desktop) => {
                    if show_hidden || (!desktop.no_display && !desktop.hidden) {
                        entries.push(desktop);
                    }
                }
                Err(error) => {
                    tracing::debug!(path = %path.display(), %error, "skipping desktop entry");
                }
            }
        }
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}
