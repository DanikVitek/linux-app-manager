//! Manifests describing applications installed by this app manager.

use std::path::{
    Path,
    PathBuf,
};
use std::process::Command;
use std::sync::Arc;
use std::{
    fs,
    io,
};

use api_types::IndexSet;
use serde::{
    Deserialize,
    Serialize,
};

use crate::error::Error;
use crate::paths;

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
    pub fn write(&self) -> Result<(), Error> {
        let path = Self::path_in(&self.payload_dir);
        let contents = serde_json::to_string_pretty(self)?;
        fs::write(path, contents)?;
        Ok(())
    }

    /// Read a manifest from a payload directory.
    pub fn read(payload_dir: &Path) -> Result<Self, Error> {
        let contents = fs::read_to_string(Self::path_in(payload_dir))?;
        Ok(serde_json::from_str(&contents)?)
    }
}

/// All managed installations under `install_root`.
pub fn list(install_root: &Path) -> Vec<Manifest> {
    let Ok(entries) = fs::read_dir(install_root) else {
        return Vec::new();
    };
    let mut manifests: Vec<Manifest> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| Manifest::read(&entry.path()).ok())
        .collect();
    manifests.sort_by_key(|manifest| manifest.name.to_lowercase());
    manifests
}

/// Find a managed installation by id.
pub fn find(install_root: &Path, id: &str) -> Option<Manifest> {
    if let Ok(manifest) = Manifest::read(&install_root.join(id))
        && manifest.id.as_ref() == id
    {
        return Some(manifest);
    }
    list(install_root)
        .into_iter()
        .find(|manifest| manifest.id.as_ref() == id)
}

/// Remove every artifact recorded in a manifest.
pub fn remove(manifest: &Manifest, install_root: &Path) -> Result<(), Error> {
    remove_under(&manifest.bin_link, &paths::bin_dir())?;
    remove_under(&manifest.desktop_file, &paths::applications_dir())?;
    for icon in &manifest.icon_files {
        remove_under(icon, &paths::hicolor_dir())?;
    }
    if let Some(parent) = manifest.desktop_file.parent() {
        update_desktop_database(parent);
    }
    if manifest.payload_dir.starts_with(install_root) && manifest.payload_dir.exists() {
        fs::remove_dir_all(&manifest.payload_dir)?;
    }
    Ok(())
}

fn remove_under(path: &Path, root: &Path) -> Result<(), Error> {
    if path.starts_with(root) && (path.is_file() || path.is_symlink()) {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    } else {
        Ok(())
    }
}

/// Best-effort refresh of the desktop entry database.
pub fn update_desktop_database(applications_dir: &Path) {
    if which::which("update-desktop-database").is_ok() {
        let _ = Command::new("update-desktop-database")
            .arg(applications_dir)
            .output();
    }
}
