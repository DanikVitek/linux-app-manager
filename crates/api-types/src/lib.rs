//! Types shared by the Tauri backend and the Leptos frontend.
//!
//! Everything here is plain data so it can be serialized across the IPC
//! boundary and compiled for both native and `wasm32` targets.
//!
//! Immutable strings are stored as `Box<str>` to avoid carrying around
//! unused allocation capacity. Serialization is identical to `String`.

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
    pub id: Box<str>,
    pub name: Box<str>,
    pub generic_name: Option<Box<str>>,
    pub comment: Option<Box<str>>,
    /// Icon encoded as a `data:` URL, ready for an `` element.
    pub icon: Option<Box<str>>,
    /// Freedesktop main category ids, e.g. `Development`.
    #[serde(default)]
    pub categories: Vec<Box<str>>,
    pub source: AppSource,
    pub version: Option<Box<str>>,
    pub executable: Option<Box<str>>,
    /// MIME types and URI schemes handled by the application.
    #[serde(default)]
    pub mime_types: Vec<Box<str>>,
    pub desktop_file: Option<Box<str>>,
    /// Whether this application was installed by the app manager.
    pub managed: bool,
}

/// A package known to a system package manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPackage {
    pub name: Box<str>,
    pub version: Option<Box<str>>,
    pub summary: Option<Box<str>>,
    /// Package manager name, e.g. `dnf`, `apt`, `pacman`, `flatpak`.
    pub manager: Box<str>,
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
    File(Box<str>),
    /// A remote file, verified against the expected lowercase hex SHA-256.
    Url { url: Box<str>, sha256: Box<str> },
}

/// User choices that affect how a bundle is installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOptions {
    /// Override the detected application name.
    pub name: Option<Box<str>>,
    /// Override the detected version.
    pub version: Option<Box<str>>,
    /// Override the detected generic name.
    pub generic_name: Option<Box<str>>,
    /// Override the detected comment.
    pub comment: Option<Box<str>>,
    /// Override the detected executable, relative to the bundle root.
    pub executable: Option<Box<str>>,
    /// Manual icon name used in the desktop entry.
    pub icon_name: Option<Box<str>>,
    /// Path to an icon image file to install alongside the application.
    pub icon_path: Option<Box<str>>,
    /// Override the detected desktop categories.
    #[serde(default)]
    pub categories: Vec<Box<str>>,
    /// Override the detected MIME types.
    #[serde(default)]
    pub mime_types: Vec<Box<str>>,
    /// Override whether the application runs in a terminal.
    pub terminal: Option<bool>,
    /// Override the detected startup WM class.
    pub startup_wm_class: Option<Box<str>>,
    /// Id of an existing managed application this installation should replace.
    pub update_target: Option<Box<str>>,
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
    pub app_id: Box<str>,
    pub kind: BundleKind,
    pub name: Box<str>,
    pub version: Option<Box<str>>,
    pub generic_name: Option<Box<str>>,
    pub comment: Option<Box<str>>,
    /// Icon encoded as a `data:` URL.
    pub icon: Option<Box<str>>,
    #[serde(default)]
    pub categories: Vec<Box<str>>,
    #[serde(default)]
    pub mime_types: Vec<Box<str>>,
    #[serde(default)]
    pub terminal: bool,
    pub startup_wm_class: Option<Box<str>>,
    /// Executable that will be installed, relative to the bundle root.
    pub executable: Option<Box<str>>,
    /// Other executables the user may choose instead.
    #[serde(default)]
    pub executable_candidates: Vec<Box<str>>,
    pub desktop_file: Option<Box<str>>,
    /// Id of an installed application that looks like an update of this bundle.
    pub suggested_update_target: Option<Box<str>>,
    /// Non-fatal problems detected while inspecting the bundle.
    #[serde(default)]
    pub warnings: Vec<Box<str>>,
    pub payload_size: u64,
    /// Lowercase hex SHA-256 of the source bundle.
    pub source_sha256: Box<str>,
}

/// Result of choosing an icon file from disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedIcon {
    pub path: Box<str>,
    /// Icon encoded as a `data:` URL for immediate preview.
    pub preview: Option<Box<str>>,
}

/// User preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Custom installation root; `None` means the XDG default.
    pub install_root: Option<Box<str>>,
    /// Show `.desktop` entries marked `NoDisplay` or `Hidden`.
    pub show_hidden: bool,
    /// Group the application list by category.
    pub group_by_category: bool,
    /// UI locale override, e.g. `uk-UA`; `None` follows the system locale.
    pub locale: Option<Box<str>>,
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
    pub code: Box<str>,
    pub message: Box<str>,
}
