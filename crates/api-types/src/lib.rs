//! Types shared by the Tauri backend and the Leptos frontend.
//!
//! Everything here is plain data so it can be serialized across the IPC
//! boundary and compiled for both native and `wasm32` targets.

use serde::{
    Deserialize,
    Serialize,
};

/// Where an application entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppSource {
    /// A `.desktop` entry found in the XDG data directories.
    DesktopEntry,
    /// An AppImage installed by this application.
    ManagedAppImage,
    /// An archive bundle installed by this application.
    ManagedArchive,
    /// A package provided by the system package manager.
    SystemPackage,
    /// A Flatpak application.
    Flatpak,
}

/// A single application shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    /// Stable identifier, also used as the desktop entry id.
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    /// Icon encoded as a `data:` URL, ready for an `<img>` element.
    pub icon: Option<String>,
    /// Freedesktop main category ids, e.g. `Development`.
    pub categories: Vec<String>,
    pub source: AppSource,
    pub version: Option<String>,
    pub executable: Option<String>,
    /// MIME types and URI schemes handled by the application.
    pub mime_types: Vec<String>,
    pub desktop_file: Option<String>,
    /// Whether this application was installed by the app manager.
    pub managed: bool,
}

/// A package known to a system package manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPackage {
    pub name: String,
    pub version: Option<String>,
    pub summary: Option<String>,
    /// Package manager name, e.g. `dnf`, `apt`, `pacman`, `flatpak`.
    pub manager: String,
    pub installed: bool,
}

/// Kind of bundle being installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BundleKind {
    AppImage,
    TarGz,
    TarXz,
    TarZst,
    Zip,
}

/// Where an installation payload comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum InstallSource {
    /// A local file path.
    File(String),
    /// A remote file, verified against the expected lowercase hex SHA-256.
    Url { url: String, sha256: String },
}

/// User choices that affect how a bundle is installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOptions {
    /// Override the detected application name.
    pub name: Option<String>,
    /// Override the detected executable, relative to the bundle root.
    pub executable: Option<String>,
}

/// A request to inspect or install a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub source: InstallSource,
    #[serde(default)]
    pub options: InstallOptions,
}

/// Result of inspecting a bundle before installing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreview {
    /// Identifier that will be used for the installed application.
    pub app_id: String,
    pub kind: BundleKind,
    pub name: String,
    pub version: Option<String>,
    pub comment: Option<String>,
    /// Icon encoded as a `data:` URL.
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub mime_types: Vec<String>,
    /// Executable that will be installed, relative to the bundle root.
    pub executable: Option<String>,
    /// Other executables the user may choose instead.
    pub executable_candidates: Vec<String>,
    pub desktop_file: Option<String>,
    /// Non-fatal problems detected while inspecting the bundle.
    pub warnings: Vec<String>,
    pub payload_size: u64,
    /// Lowercase hex SHA-256 of the source bundle.
    pub source_sha256: String,
}

/// User preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Custom installation root; `None` means the XDG default.
    pub install_root: Option<String>,
    /// Show `.desktop` entries marked `NoDisplay` or `Hidden`.
    pub show_hidden: bool,
    /// Group the application list by category.
    pub group_by_category: bool,
    /// UI locale override, e.g. `uk-UA`; `None` follows the system locale.
    pub locale: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            install_root: None,
            show_hidden: false,
            group_by_category: true,
            locale: None,
        }
    }
}

/// Error returned across the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}
