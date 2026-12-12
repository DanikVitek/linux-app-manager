//! Types shared by the Tauri backend and the Leptos frontend.
//!
//! Everything here is plain data so it can be serialized across the IPC
//! boundary and compiled for both native and `wasm32` targets.
//!
//! Immutable strings are stored as `Box<str>` to avoid carrying around
//! unused allocation capacity. Serialization is identical to `String`.

pub use indexmap::IndexSet;
use serde::{
    Deserialize,
    Serialize,
};

/// Freedesktop registered main application categories.
pub const STANDARD_CATEGORIES: &[&str] = &[
    "AudioVideo",
    "Development",
    "Education",
    "Game",
    "Graphics",
    "Network",
    "Office",
    "Science",
    "Settings",
    "System",
    "Utility",
];

/// Maximum length of a sanitized desktop category identifier.
pub const MAX_CATEGORY_LEN: usize = 64;

/// Maximum length of a sanitized `.desktop` file stem (application id).
pub const MAX_DESKTOP_ID_LEN: usize = 128;

/// Maximum length of a sanitized MIME type or URI scheme handler.
pub const MAX_MIME_TYPE_LEN: usize = 128;

/// Sanitize a user-entered MIME type or URI scheme handler (`type/subtype`).
///
/// Requires a single `/`, lowercases ASCII, keeps alphanumeric characters plus
/// `-`, `.`, `+`, and `_` inside each half, trims leading/trailing punctuation
/// on each half, and enforces [`MAX_MIME_TYPE_LEN`]. Returns `None` if invalid.
pub fn sanitize_mime_type(raw: &str) -> Option<Box<str>> {
    let trimmed = raw.trim();
    let (raw_type, raw_sub) = trimmed.split_once('/')?;
    if raw_sub.contains('/') {
        return None;
    }

    let clean_part = |part: &str| -> String {
        let mut out = String::with_capacity(part.len().min(MAX_MIME_TYPE_LEN));
        for ch in part.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else if matches!(ch, '-' | '.' | '+' | '_') && !out.is_empty() {
                out.push(ch);
            }
        }
        while out.ends_with(['-', '.', '+', '_']) {
            out.pop();
        }
        out
    };

    let major = clean_part(raw_type);
    let minor = clean_part(raw_sub);
    if major.is_empty() || minor.is_empty() || major.len() + 1 + minor.len() > MAX_MIME_TYPE_LEN {
        return None;
    }

    let mut out = String::with_capacity(major.len() + 1 + minor.len());
    out.push_str(&major);
    out.push('/');
    out.push_str(&minor);
    Some(out.into_boxed_str())
}

/// Sanitize a user-entered `.desktop` file stem (application id).
///
/// Strips an optional trailing `.desktop` suffix, keeps ASCII alphanumeric
/// characters, `-`, `_`, and single `.`, maps whitespace runs to `-`, rejects
/// path separators and `..` traversal, trims leading/trailing punctuation, and
/// caps length. Returns `None` if nothing valid remains.
pub fn sanitize_desktop_id(raw: &str) -> Option<Box<str>> {
    let mut trimmed = raw.trim();
    while trimmed.len() >= 8
        && trimmed.as_bytes()[trimmed.len() - 8..].eq_ignore_ascii_case(b".desktop")
    {
        trimmed = trimmed[..trimmed.len() - 8].trim();
    }
    if trimmed.is_empty() {
        return None;
    }

    let mut out = String::with_capacity(trimmed.len().min(MAX_DESKTOP_ID_LEN));
    let mut pending_sep: Option<char> = None;

    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            if let Some(sep) = pending_sep.take()
                && !out.is_empty()
            {
                if out.len() + 2 > MAX_DESKTOP_ID_LEN {
                    break;
                }
                out.push(sep);
            }
            if out.len() >= MAX_DESKTOP_ID_LEN {
                break;
            }
            out.push(ch);
        } else if ch == '_' && !out.is_empty() {
            if let Some(sep) = pending_sep.take() {
                if out.len() + 2 > MAX_DESKTOP_ID_LEN {
                    break;
                }
                out.push(sep);
            }
            if out.len() >= MAX_DESKTOP_ID_LEN {
                break;
            }
            out.push('_');
        } else if ch == '.' && !out.is_empty() && !out.ends_with('.') {
            pending_sep = Some('.');
        } else if (ch == '-' || ch.is_whitespace()) && !out.is_empty() && pending_sep != Some('.') {
            pending_sep = Some('-');
        }
    }

    loop {
        while out.ends_with(['.', '-', '_']) {
            out.pop();
        }
        if out.len() >= 8 && out[out.len() - 8..].eq_ignore_ascii_case(".desktop") {
            out.truncate(out.len() - 8);
            continue;
        }
        break;
    }
    if out.is_empty() {
        return None;
    }

    Some(out.into_boxed_str())
}

/// Sanitize a user-entered desktop category identifier.
///
/// Keeps ASCII alphanumeric characters, `-`, and `_`; maps whitespace runs to
/// `-`; strips desktop entry delimiters (`;`, `=`, brackets, control chars,
/// non-ASCII); trims leading/trailing `-`/`_`; caps length; and canonicalizes
/// case for [`STANDARD_CATEGORIES`]. Returns `None` if nothing valid remains.
pub fn sanitize_category(raw: &str) -> Option<Box<str>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut out = String::with_capacity(trimmed.len().min(MAX_CATEGORY_LEN));
    let mut pending_dash = false;

    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if out.is_empty() && ch == '_' {
                continue;
            }
            if pending_dash && !out.is_empty() {
                if out.len() + 2 > MAX_CATEGORY_LEN {
                    break;
                }
                out.push('-');
            } else if out.len() >= MAX_CATEGORY_LEN {
                break;
            }
            pending_dash = false;
            out.push(ch);
        } else if (ch == '-' || ch.is_whitespace()) && !out.is_empty() {
            pending_dash = true;
        }
    }

    while out.ends_with(['-', '_']) {
        out.pop();
    }
    if out.is_empty() {
        return None;
    }

    for &standard in STANDARD_CATEGORIES {
        if standard.eq_ignore_ascii_case(&out) {
            return Some(Box::from(standard));
        }
    }

    Some(out.into_boxed_str())
}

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
    /// Raw `Icon=` value from the `.desktop` entry, if any.
    pub icon_name: Option<Box<str>>,
    /// Freedesktop main category ids, e.g. `Development`.
    #[serde(default)]
    pub categories: IndexSet<Box<str>>,
    /// Raw desktop entry categories as declared in the `.desktop` file.
    #[serde(default)]
    pub desktop_categories: IndexSet<Box<str>>,
    pub source: AppSource,
    pub version: Option<Box<str>>,
    pub executable: Option<Box<str>>,
    /// MIME types and URI schemes handled by the application.
    #[serde(default)]
    pub mime_types: IndexSet<Box<str>>,
    /// Subset of `mime_types` for which this application is the current default handler.
    #[serde(default)]
    pub default_mime_types: IndexSet<Box<str>>,
    #[serde(default)]
    pub terminal: bool,
    pub startup_wm_class: Option<Box<str>>,
    pub desktop_file: Option<Box<str>>,
    /// Path to the managed binary symlink in `~/.local/bin`, if managed.
    #[serde(default)]
    pub bin_link: Option<Box<str>>,
    /// Whether this application was installed by the app manager.
    pub managed: bool,
    /// Whether this application's `.desktop` file can be renamed directly.
    #[serde(default)]
    pub can_rename: bool,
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
    /// Override the detected desktop categories (`None` keeps detected).
    #[serde(default)]
    pub categories: Option<IndexSet<Box<str>>>,
    /// Override the detected MIME types (`None` keeps detected).
    #[serde(default)]
    pub mime_types: Option<IndexSet<Box<str>>>,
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
    pub categories: IndexSet<Box<str>>,
    #[serde(default)]
    pub mime_types: IndexSet<Box<str>>,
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

/// Request to update properties of an already installed application.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAppRequest {
    /// Current application id (desktop entry id).
    pub id: Box<str>,
    /// New desktop entry id (filename stem without `.desktop`), if renaming.
    pub desktop_id: Option<Box<str>>,
    /// New application display name (`Name`).
    pub name: Option<Box<str>>,
    /// New version (`X-Version` and manifest version for managed apps).
    pub version: Option<Box<str>>,
    /// New generic name (`GenericName`); `Some("")` clears it.
    pub generic_name: Option<Box<str>>,
    /// New comment (`Comment`); `Some("")` clears it.
    pub comment: Option<Box<str>>,
    /// Path to a new icon image file to install into the user hicolor theme.
    pub icon_path: Option<Box<str>>,
    /// Manual icon name (`Icon`); `Some("")` clears it when no `icon_path` is set.
    pub icon_name: Option<Box<str>>,
    /// Replacement desktop categories (`None` keeps existing).
    #[serde(default)]
    pub categories: Option<IndexSet<Box<str>>>,
    /// Replacement MIME types (`None` keeps existing).
    #[serde(default)]
    pub mime_types: Option<IndexSet<Box<str>>>,
    /// Override whether the application runs in a terminal.
    pub terminal: Option<bool>,
    /// New `StartupWMClass`; `Some("")` clears it.
    pub startup_wm_class: Option<Box<str>>,
    /// Explicitly rename the managed binary symlink (and AppImage payload) to match the desktop id.
    #[serde(default)]
    pub rename_binary: bool,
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

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn sanitize_category_valid_characters_and_bounds(raw in ".*") {
            if let Some(clean) = sanitize_category(&raw) {
                prop_assert!(!clean.is_empty());
                prop_assert!(clean.len() <= MAX_CATEGORY_LEN);
                prop_assert!(
                    clean
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                );
                prop_assert!(!clean.starts_with(['-', '_']));
                prop_assert!(!clean.ends_with(['-', '_']));
                prop_assert!(!clean.contains("--"));
            }
        }

        #[test]
        fn sanitize_category_is_idempotent(raw in ".*") {
            if let Some(clean) = sanitize_category(&raw) {
                let twice = sanitize_category(&clean);
                prop_assert_eq!(twice.as_deref(), Some(clean.as_ref()));
            }
        }

        #[test]
        fn sanitize_category_canonicalizes_standard(
            idx in 0..STANDARD_CATEGORIES.len(),
            flip_mask in any::<u32>(),
            prefix in "[ ;,=\\[\\]]{0,4}",
            suffix in "[ ;,=\\[\\]]{0,4}",
        ) {
            let canonical = STANDARD_CATEGORIES[idx];
            let mangled: String = canonical
                .chars()
                .enumerate()
                .map(|(i, ch)| {
                    if (flip_mask >> (i % 32)) & 1 == 1 {
                        ch.to_ascii_lowercase()
                    } else {
                        ch.to_ascii_uppercase()
                    }
                })
                .collect();
            let input = format!("{prefix}{mangled}{suffix}");
            let result = sanitize_category(&input);
            prop_assert_eq!(result.as_deref(), Some(canonical));
        }

        #[test]
        fn sanitize_desktop_id_valid_characters_and_bounds(raw in ".*") {
            if let Some(clean) = sanitize_desktop_id(&raw) {
                prop_assert!(!clean.is_empty());
                prop_assert!(clean.len() <= MAX_DESKTOP_ID_LEN);
                prop_assert!(
                    clean
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                );
                prop_assert!(!clean.starts_with(['.', '-', '_']));
                prop_assert!(!clean.ends_with(['.', '-', '_']));
                prop_assert!(!clean.contains(".."));
                prop_assert!(!clean.contains("--"));
                prop_assert!(!clean.contains('/'));
                prop_assert!(!clean.contains('\\'));
            }
        }

        #[test]
        fn sanitize_desktop_id_is_idempotent(raw in ".*") {
            if let Some(clean) = sanitize_desktop_id(&raw) {
                let twice = sanitize_desktop_id(&clean);
                prop_assert_eq!(twice.as_deref(), Some(clean.as_ref()));
            }
        }

        #[test]
        fn sanitize_mime_type_valid_structure_and_bounds(raw in ".*") {
            if let Some(clean) = sanitize_mime_type(&raw) {
                prop_assert!(clean.len() <= MAX_MIME_TYPE_LEN);
                let parts: Vec<&str> = clean.split('/').collect();
                prop_assert_eq!(parts.len(), 2);
                for part in parts {
                    prop_assert!(!part.is_empty());
                    prop_assert!(
                        part.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'+' | b'_'))
                    );
                    prop_assert!(!part.starts_with(['-', '.', '+', '_']));
                    prop_assert!(!part.ends_with(['-', '.', '+', '_']));
                }
            }
        }

        #[test]
        fn sanitize_mime_type_is_idempotent(raw in ".*") {
            if let Some(clean) = sanitize_mime_type(&raw) {
                let twice = sanitize_mime_type(&clean);
                prop_assert_eq!(twice.as_deref(), Some(clean.as_ref()));
            }
        }
    }
}
