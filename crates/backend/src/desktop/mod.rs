//! Desktop entry discovery.

pub mod categories;
pub mod entry;
pub mod icons;
pub mod integration;
pub mod mimeapps;

use core::future;
use std::path::{
    self,
    Path,
    PathBuf,
};
use std::sync::Arc;

use futures::stream::{
    self,
    StreamExt as _,
};
use hashbrown::HashSet;
use tokio::fs;
use walkdir::WalkDir;

use crate::{
    paths,
    util,
};

/// Maximum number of `.desktop` files read concurrently while scanning XDG directories.
const DESKTOP_SCAN_CONCURRENCY: usize = 32;

/// Scan all XDG application directories for visible desktop entries.
///
/// Entries from the user data directory take precedence over system ones
/// with the same desktop file id.
pub async fn scan(locale: Option<&str>, show_hidden: bool) -> Vec<entry::DesktopEntry> {
    let mut existing_dirs = Vec::new();
    for data_dir in paths::data_dirs() {
        let applications = data_dir.join("applications");
        if fs::metadata(&applications)
            .await
            .is_ok_and(|meta| meta.is_dir())
        {
            existing_dirs.push(applications);
        }
    }

    let mut seen: HashSet<Arc<str>> = HashSet::new();
    let mut entries: Vec<entry::DesktopEntry> = stream::iter(existing_dirs)
        .flat_map(|applications| {
            let walker = WalkDir::new(&applications).follow_links(false);
            util::walk_dir_stream(walker).filter_map(move |walked| {
                let candidate = extract_candidate(&applications, &walked);
                future::ready(candidate)
            })
        })
        .filter_map(|(path, id)| future::ready(seen.insert(Arc::clone(&id)).then_some((path, id))))
        .map(|(path, id)| async move {
            match entry::DesktopEntry::from_file(&path, id, locale).await {
                Ok(desktop) => {
                    (show_hidden || (!desktop.no_display && !desktop.hidden)).then_some(desktop)
                }
                Err(error) => {
                    tracing::debug!(path = %path.display(), %error, "skipping desktop entry");
                    None
                }
            }
        })
        .buffer_unordered(DESKTOP_SCAN_CONCURRENCY)
        .filter_map(future::ready)
        .collect()
        .await;
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

fn extract_candidate(
    applications: &Path,
    walked: &walkdir::DirEntry,
) -> Option<(PathBuf, Arc<str>)> {
    if !walked.file_type().is_file() {
        return None;
    }
    let path = walked.path();
    if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
        return None;
    }
    let relative = path.strip_prefix(applications).ok()?;
    let id: Arc<str> = relative
        .with_extension("")
        .to_string_lossy()
        .replace(path::MAIN_SEPARATOR, "-")
        .into();
    Some((path.to_path_buf(), id))
}
