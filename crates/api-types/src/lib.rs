//! Types shared by the Tauri backend and the Leptos frontend.
//!
//! Everything here is plain data so it can be serialized across the IPC
//! boundary and compiled for both native and `wasm32` targets.
//!
//! Immutable strings are stored as `Box<str>` to avoid carrying around
//! unused allocation capacity. Serialization is identical to `String`.

use core::borrow::Borrow;
use core::cmp;
use core::fmt::{
    self,
    Display,
    Formatter,
};
use core::str::FromStr;
use std::collections::BTreeSet;
use std::sync::Arc;

pub use indexmap::IndexSet;
use serde::{
    Deserialize,
    Deserializer,
    Serialize,
    Serializer,
    de,
};
pub use ustr::Ustr;

/// Freedesktop registered main application categories plus the [`Self::Other`] fallback.
///
/// Variant order is alphabetical with [`Self::Other`] last so derived [`Ord`]
/// naturally places `"Other"` at the end of sorted collections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StandardCategory {
    Audio,
    AudioVideo,
    Development,
    Education,
    Game,
    Graphics,
    Network,
    Office,
    Science,
    Settings,
    System,
    Utility,
    Video,
    Other,
}

impl StandardCategory {
    /// Freedesktop registered main application categories (excluding [`Self::Other`]).
    pub const REGISTERED: [Self; 13] = [
        Self::Audio,
        Self::AudioVideo,
        Self::Development,
        Self::Education,
        Self::Game,
        Self::Graphics,
        Self::Network,
        Self::Office,
        Self::Science,
        Self::Settings,
        Self::System,
        Self::Utility,
        Self::Video,
    ];

    /// Canonical Freedesktop identifier string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::AudioVideo => "AudioVideo",
            Self::Development => "Development",
            Self::Education => "Education",
            Self::Game => "Game",
            Self::Graphics => "Graphics",
            Self::Network => "Network",
            Self::Office => "Office",
            Self::Science => "Science",
            Self::Settings => "Settings",
            Self::System => "System",
            Self::Utility => "Utility",
            Self::Video => "Video",
            Self::Other => "Other",
        }
    }

    /// Exact match against a standard category identifier.
    pub fn from_name(raw: &str) -> Option<Self> {
        match raw {
            "Audio" => Some(Self::Audio),
            "AudioVideo" => Some(Self::AudioVideo),
            "Development" => Some(Self::Development),
            "Education" => Some(Self::Education),
            "Game" => Some(Self::Game),
            "Graphics" => Some(Self::Graphics),
            "Network" => Some(Self::Network),
            "Office" => Some(Self::Office),
            "Science" => Some(Self::Science),
            "Settings" => Some(Self::Settings),
            "System" => Some(Self::System),
            "Utility" => Some(Self::Utility),
            "Video" => Some(Self::Video),
            "Other" => Some(Self::Other),
            _ => None,
        }
    }

    /// Case-insensitive match against a standard category identifier (including [`Self::Other`]).
    pub fn from_name_ignore_ascii_case(raw: &str) -> Option<Self> {
        for cat in Self::REGISTERED {
            if cat.as_str().eq_ignore_ascii_case(raw) {
                return Some(cat);
            }
        }
        Self::Other
            .as_str()
            .eq_ignore_ascii_case(raw)
            .then_some(Self::Other)
    }
}

impl AsRef<str> for StandardCategory {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Display for StandardCategory {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StandardCategory {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_name(s).ok_or(())
    }
}

/// A Freedesktop `.desktop` category: either a registered [`StandardCategory`] or an
/// interned non-standard/additional category identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Standard(StandardCategory),
    Extra(Ustr),
}

impl Category {
    /// Construct a category from a raw `.desktop` identifier, mapping standard names
    /// to [`Self::Standard`] and interning all others via [`Ustr`].
    pub fn from_raw(raw: &str) -> Self {
        match StandardCategory::from_name(raw) {
            Some(standard) => Self::Standard(standard),
            None => Self::Extra(Ustr::from(raw)),
        }
    }

    /// Underlying `'static` category identifier string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard(standard) => standard.as_str(),
            Self::Extra(extra) => extra.as_str(),
        }
    }
}

impl From<StandardCategory> for Category {
    fn from(standard: StandardCategory) -> Self {
        Self::Standard(standard)
    }
}

impl From<&str> for Category {
    fn from(raw: &str) -> Self {
        Self::from_raw(raw)
    }
}

impl AsRef<str> for Category {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Display for Category {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialOrd for Category {
    fn partial_cmp(&self, other: &Self) -> Option<cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Category {
    fn cmp(&self, other: &Self) -> cmp::Ordering {
        match (*self, *other) {
            (Self::Standard(a), Self::Standard(b)) => a.cmp(&b),
            (Self::Standard(_), Self::Extra(_)) => cmp::Ordering::Less,
            (Self::Extra(_), Self::Standard(_)) => cmp::Ordering::Greater,
            (Self::Extra(a), Self::Extra(b)) => a.cmp(&b),
        }
    }
}

impl Serialize for Category {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Category {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CategoryVisitor;

        impl de::Visitor<'_> for CategoryVisitor {
            type Value = Category;

            fn expecting(&self, f: &mut Formatter<'_>) -> fmt::Result {
                f.write_str("a desktop category string")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(Category::from_raw(value))
            }
        }

        deserializer.deserialize_str(CategoryVisitor)
    }
}

/// Collect deduplicated standard main categories across `apps`, sorted alphabetically
/// with [`StandardCategory::Other`] always placed last when present.
pub fn standard_categories(apps: &[impl Borrow<AppInfo>]) -> BTreeSet<StandardCategory> {
    let mut found = BTreeSet::new();
    for app in apps {
        for &category in &app.borrow().categories {
            found.insert(category);
        }
    }
    found
}

/// Collect sorted, deduplicated non-standard categories declared across `apps`.
pub fn extra_categories(apps: &[impl Borrow<AppInfo>]) -> BTreeSet<Ustr> {
    let mut found = BTreeSet::new();
    for app in apps {
        for &category in &app.borrow().desktop_categories {
            if let Category::Extra(extra) = category {
                found.insert(extra);
            }
        }
    }
    found
}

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
pub fn sanitize_mime_type(raw: &str) -> Option<Arc<str>> {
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
    Some(Arc::from(out))
}

/// Sanitize a user-entered `.desktop` file stem (application id).
///
/// Strips an optional trailing `.desktop` suffix, keeps ASCII alphanumeric
/// characters, `-`, `_`, and single `.`, maps whitespace runs to `-`, rejects
/// path separators and `..` traversal, trims leading/trailing punctuation, and
/// caps length. Returns `None` if nothing valid remains.
pub fn sanitize_desktop_id(raw: &str) -> Option<Arc<str>> {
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

    Some(Arc::from(out))
}

/// Sanitize a user-entered desktop category identifier.
///
/// Keeps ASCII alphanumeric characters, `-`, and `_`; maps whitespace runs to
/// `-`; strips desktop entry delimiters (`;`, `=`, brackets, control chars,
/// non-ASCII); trims leading/trailing `-`/`_`; caps length; and canonicalizes
/// case for [`StandardCategory`]. Returns `None` if nothing valid remains.
pub fn sanitize_category(raw: &str) -> Option<Category> {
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

    if let Some(standard) = StandardCategory::from_name_ignore_ascii_case(&out) {
        return Some(Category::Standard(standard));
    }

    Some(Category::Extra(Ustr::from(&out)))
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
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub generic_name: Option<Arc<str>>,
    pub comment: Option<Arc<str>>,
    /// Icon encoded as a `data:` URL, ready for an `<img>` element.
    pub icon: Option<Arc<str>>,
    /// Raw `Icon=` value from the `.desktop` entry, if any.
    pub icon_name: Option<Arc<str>>,
    /// Freedesktop main category ids, e.g. `Development`.
    #[serde(default)]
    pub categories: IndexSet<StandardCategory>,
    /// Raw desktop entry categories as declared in the `.desktop` file.
    #[serde(default)]
    pub desktop_categories: IndexSet<Category>,
    pub source: AppSource,
    pub version: Option<Arc<str>>,
    pub executable: Option<Arc<str>>,
    /// MIME types and URI schemes handled by the application.
    #[serde(default)]
    pub mime_types: IndexSet<Arc<str>>,
    /// Subset of `mime_types` for which this application is the current default handler.
    #[serde(default)]
    pub default_mime_types: IndexSet<Arc<str>>,
    #[serde(default)]
    pub terminal: bool,
    pub startup_wm_class: Option<Arc<str>>,
    pub desktop_file: Option<Arc<str>>,
    /// Path to the managed binary symlink in `~/.local/bin`, if managed.
    #[serde(default)]
    pub bin_link: Option<Arc<str>>,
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
    pub name: Arc<str>,
    pub version: Option<Arc<str>>,
    pub summary: Option<Arc<str>>,
    /// Package manager name, e.g. `dnf`, `apt`, `pacman`, `flatpak`.
    pub manager: Arc<str>,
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
    pub categories: Option<IndexSet<Category>>,
    /// Override the detected MIME types (`None` keeps detected).
    #[serde(default)]
    pub mime_types: Option<IndexSet<Arc<str>>>,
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
    pub app_id: Arc<str>,
    pub kind: BundleKind,
    pub name: Arc<str>,
    pub version: Option<Arc<str>>,
    pub generic_name: Option<Arc<str>>,
    pub comment: Option<Arc<str>>,
    /// Icon encoded as a `data:` URL.
    pub icon: Option<Arc<str>>,
    #[serde(default)]
    pub categories: IndexSet<Category>,
    #[serde(default)]
    pub mime_types: IndexSet<Arc<str>>,
    #[serde(default)]
    pub terminal: bool,
    pub startup_wm_class: Option<Arc<str>>,
    /// Executable that will be installed, relative to the bundle root.
    pub executable: Option<Arc<str>>,
    /// Other executables the user may choose instead.
    #[serde(default)]
    pub executable_candidates: Vec<Arc<str>>,
    pub desktop_file: Option<Arc<str>>,
    /// Id of an installed application that looks like an update of this bundle.
    pub suggested_update_target: Option<Arc<str>>,
    /// Non-fatal problems detected while inspecting the bundle.
    #[serde(default)]
    pub warnings: Vec<Arc<str>>,
    pub payload_size: u64,
    /// Lowercase hex SHA-256 of the source bundle.
    pub source_sha256: Arc<str>,
}

/// Result of choosing an icon file from disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedIcon {
    pub path: Box<str>,
    /// Icon encoded as a `data:` URL for immediate preview.
    pub preview: Option<Arc<str>>,
}

/// Request to update properties of an already installed application.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAppRequest {
    /// Current application id (desktop entry id).
    pub id: Arc<str>,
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
    pub categories: Option<IndexSet<Category>>,
    /// Replacement MIME types (`None` keeps existing).
    #[serde(default)]
    pub mime_types: Option<IndexSet<Arc<str>>>,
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

/// Status of desktop environment integrations managed by Linux App Manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemIntegrationStatus {
    /// Whether the KDE Dolphin context menu is installed for the current user
    /// under `$XDG_DATA_HOME/kio/servicemenus/`.
    pub kde_user_installed: bool,
    /// Whether a system-wide KDE Dolphin context menu is installed under
    /// `/usr/share/kio/servicemenus/` (or another system XDG data directory).
    pub kde_system_installed: bool,
    /// Path where the per-user KDE service menu file is (or would be) installed.
    pub kde_user_path: Arc<str>,
    /// Resolved executable path used by the per-user service menu.
    pub resolved_exec: Arc<str>,
}

/// Well-known per-user XDG integration directory displayed in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LocationKind {
    Applications,
    Binaries,
    Icons,
}

/// Resolved path for a well-known XDG integration location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocationEntry {
    pub kind: LocationKind,
    pub path: Arc<str>,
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
                let s = clean.as_str();
                prop_assert!(!s.is_empty());
                prop_assert!(s.len() <= MAX_CATEGORY_LEN);
                prop_assert!(
                    s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                );
                prop_assert!(!s.starts_with(['-', '_']));
                prop_assert!(!s.ends_with(['-', '_']));
                prop_assert!(!s.contains("--"));
            }
        }

        #[test]
        fn sanitize_category_is_idempotent(raw in ".*") {
            if let Some(clean) = sanitize_category(&raw) {
                let twice = sanitize_category(clean.as_str());
                prop_assert_eq!(twice, Some(clean));
            }
        }

        #[test]
        fn sanitize_category_canonicalizes_standard(
            idx in 0..StandardCategory::REGISTERED.len(),
            flip_mask in any::<u32>(),
            prefix in "[ ;,=\\[\\]]{0,4}",
            suffix in "[ ;,=\\[\\]]{0,4}",
        ) {
            let canonical = StandardCategory::REGISTERED[idx];
            let mangled: String = canonical
                .as_str()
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
            prop_assert_eq!(result, Some(Category::Standard(canonical)));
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

        #[test]
        fn extra_categories_never_contains_standard_or_other(
            app_cats in prop::collection::vec(
                prop::collection::vec(arb_category(), 0..=6),
                0..=8,
            )
        ) {
            let apps = apps_with_desktop_categories(app_cats);
            for cat in extra_categories(&apps) {
                prop_assert!(StandardCategory::from_name(cat.as_str()).is_none());
            }
        }

        #[test]
        fn extra_categories_contains_every_non_standard_desktop_category(
            app_cats in prop::collection::vec(
                prop::collection::vec(arb_category(), 0..=6),
                0..=8,
            )
        ) {
            let apps = apps_with_desktop_categories(app_cats);
            let extras = extra_categories(&apps);
            for app in &apps {
                for &cat in &app.desktop_categories {
                    if let Category::Extra(extra) = cat {
                        prop_assert!(extras.contains(&extra));
                    }
                }
            }
        }

        #[test]
        fn standard_categories_places_other_last(
            app_cats in prop::collection::vec(
                prop::collection::vec(arb_standard_or_other(), 0..=6),
                0..=8,
            )
        ) {
            let apps = apps_with_main_categories(app_cats);
            let stds: Vec<StandardCategory> = standard_categories(&apps).into_iter().collect();
            if let Some(pos) = stds.iter().position(|&cat| cat == StandardCategory::Other) {
                prop_assert_eq!(pos, stds.len() - 1);
            }
        }

        #[test]
        fn standard_categories_non_other_elements_are_sorted_and_unique(
            app_cats in prop::collection::vec(
                prop::collection::vec(arb_standard_or_other(), 0..=6),
                0..=8,
            )
        ) {
            let apps = apps_with_main_categories(app_cats);
            let non_other: Vec<&str> = standard_categories(&apps)
                .into_iter()
                .filter(|&cat| cat != StandardCategory::Other)
                .map(StandardCategory::as_str)
                .collect();
            for pair in non_other.windows(2) {
                prop_assert!(pair[0] < pair[1]);
            }
        }

        #[test]
        fn standard_categories_contains_every_app_main_category(
            app_cats in prop::collection::vec(
                prop::collection::vec(arb_standard_or_other(), 0..=6),
                0..=8,
            )
        ) {
            let apps = apps_with_main_categories(app_cats);
            let stds = standard_categories(&apps);
            for app in &apps {
                for cat in &app.categories {
                    prop_assert!(stds.contains(cat));
                }
            }
        }

        #[test]
        fn category_from_raw_roundtrips_as_str(raw in "[A-Za-z0-9_-]{1,24}") {
            let cat = Category::from_raw(&raw);
            prop_assert_eq!(cat.as_str(), raw.as_str());
        }
    }

    fn arb_standard_or_other() -> impl Strategy<Value = StandardCategory> {
        prop_oneof![
            prop::sample::select(&StandardCategory::REGISTERED[..]),
            Just(StandardCategory::Other),
        ]
    }

    fn apps_with_main_categories(app_cats: Vec<Vec<StandardCategory>>) -> Vec<AppInfo> {
        app_cats
            .into_iter()
            .enumerate()
            .map(|(idx, cats)| AppInfo {
                id: format!("app-{idx}").into(),
                name: format!("App {idx}").into(),
                generic_name: None,
                comment: None,
                icon: None,
                icon_name: None,
                categories: cats.into_iter().collect(),
                desktop_categories: IndexSet::new(),
                source: AppSource::DesktopEntry,
                version: None,
                executable: None,
                mime_types: IndexSet::new(),
                default_mime_types: IndexSet::new(),
                terminal: false,
                startup_wm_class: None,
                desktop_file: None,
                bin_link: None,
                managed: false,
                can_rename: false,
            })
            .collect()
    }

    fn arb_category() -> impl Strategy<Value = Category> {
        prop_oneof![
            prop::sample::select(&StandardCategory::REGISTERED[..]).prop_map(Category::Standard),
            Just(Category::Standard(StandardCategory::Other)),
            "[A-Za-z0-9_-]{1,20}".prop_map(|raw| Category::from_raw(&raw)),
        ]
    }

    fn apps_with_desktop_categories(app_cats: Vec<Vec<Category>>) -> Vec<AppInfo> {
        app_cats
            .into_iter()
            .enumerate()
            .map(|(idx, cats)| AppInfo {
                id: format!("app-{idx}").into(),
                name: format!("App {idx}").into(),
                generic_name: None,
                comment: None,
                icon: None,
                icon_name: None,
                categories: IndexSet::new(),
                desktop_categories: cats.into_iter().collect(),
                source: AppSource::DesktopEntry,
                version: None,
                executable: None,
                mime_types: IndexSet::new(),
                default_mime_types: IndexSet::new(),
                terminal: false,
                startup_wm_class: None,
                desktop_file: None,
                bin_link: None,
                managed: false,
                can_rename: false,
            })
            .collect()
    }
}
