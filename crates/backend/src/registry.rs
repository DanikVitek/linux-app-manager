//! Manifests describing applications installed by this app manager.

use core::future;
use std::io;
use std::path::{
    Path,
    PathBuf,
};
use std::sync::Arc;

use api_types::IndexSet;
use futures::stream::{
    self,
    StreamExt as _,
};
use serde::{
    Deserialize,
    Serialize,
};
use tokio::fs;
use tokio::process::Command;

use crate::error::Error;
use crate::paths;

/// Maximum number of manifest files read concurrently during registry listing.
const MANIFEST_READ_CONCURRENCY: usize = 16;

/// How a managed application was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManifestSource {
    AppImage,
    Archive,
}

/// Persisted record of a managed installation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub version: Option<Arc<str>>,
    pub source: ManifestSource,
    pub source_sha256: Box<str>,
    pub source_url: Option<Box<str>>,
    pub payload_dir: PathBuf,
    pub executable: PathBuf,
    pub bin_link: PathBuf,
    pub desktop_file: PathBuf,
    pub icon_files: Vec<PathBuf>,
    /// Icon basename used in the desktop entry, if any.
    #[serde(default)]
    pub icon_name: Option<Arc<str>>,
    #[serde(default)]
    pub mime_types: IndexSet<Arc<str>>,
}

impl Manifest {
    fn path_in(payload_dir: &Path) -> PathBuf {
        payload_dir.join("manifest.json")
    }

    /// Write the manifest into its payload directory.
    pub async fn write(&self) -> Result<(), Error> {
        let path = Self::path_in(&self.payload_dir);
        let contents = serde_json::to_string_pretty(self)?;
        fs::write(path, contents).await?;
        Ok(())
    }

    /// Read a manifest from a payload directory.
    pub async fn read(payload_dir: &Path) -> Result<Self, Error> {
        let contents = fs::read_to_string(Self::path_in(payload_dir)).await?;
        Ok(serde_json::from_str(&contents)?)
    }
}

/// All managed installations under `install_root`.
pub async fn list(install_root: &Path) -> Vec<Manifest> {
    let Ok(mut entries) = fs::read_dir(install_root).await else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if fs::metadata(&path).await.is_ok_and(|meta| meta.is_dir()) {
            dirs.push(path);
        }
    }
    let mut manifests: Vec<Manifest> = stream::iter(dirs)
        .map(|dir| async move { Manifest::read(&dir).await.ok() })
        .buffer_unordered(MANIFEST_READ_CONCURRENCY)
        .filter_map(future::ready)
        .collect()
        .await;
    manifests.sort_by_key(|manifest| manifest.name.to_lowercase());
    manifests
}

/// Find a managed installation by id.
pub async fn find(install_root: &Path, id: &str) -> Option<Manifest> {
    if let Ok(manifest) = Manifest::read(&install_root.join(id)).await
        && manifest.id.as_ref() == id
    {
        return Some(manifest);
    }
    list(install_root)
        .await
        .into_iter()
        .find(|manifest| manifest.id.as_ref() == id)
}

/// Remove every artifact recorded in a manifest.
pub async fn remove(manifest: &Manifest, install_root: &Path) -> Result<(), Error> {
    remove_under(&manifest.bin_link, &paths::bin_dir()).await?;
    remove_under(&manifest.desktop_file, &paths::applications_dir()).await?;
    for icon in &manifest.icon_files {
        remove_under(icon, &paths::hicolor_dir()).await?;
    }
    if let Some(parent) = manifest.desktop_file.parent() {
        update_desktop_database(parent).await;
    }
    if manifest.payload_dir.starts_with(install_root)
        && fs::try_exists(&manifest.payload_dir).await?
    {
        fs::remove_dir_all(&manifest.payload_dir).await?;
    }
    Ok(())
}

async fn remove_under(path: &Path, root: &Path) -> Result<(), Error> {
    if !path.starts_with(root) {
        return Ok(());
    }
    let is_removable = match fs::symlink_metadata(path).await {
        Ok(meta) => meta.is_file() || meta.file_type().is_symlink(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    if is_removable {
        match fs::remove_file(path).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    } else {
        Ok(())
    }
}

/// Best-effort refresh of the desktop entry database.
pub async fn update_desktop_database(applications_dir: &Path) {
    let _ = Command::new("update-desktop-database")
        .arg(applications_dir)
        .output()
        .await;
}
