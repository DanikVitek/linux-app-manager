//! Small helpers shared across the backend.

use core::fmt::Write as _;
use std::path::Path;

/// Lowercase hexadecimal encoding.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Turn a display name into a desktop-file-friendly slug.
pub fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "app".to_owned()
    } else {
        out
    }
}

/// Extract something version-like such as `4.4.1` from a file name.
pub fn guess_version(text: &str) -> Option<String> {
    let mut current = String::new();
    let mut best: Option<String> = None;
    for ch in text.chars().chain([' ']) {
        if ch.is_ascii_digit() || ch == '.' {
            current.push(ch);
            continue;
        }
        if let Some(version) = normalize_version(&current)
            && best
                .as_ref()
                .is_none_or(|previous| version.len() > previous.len())
        {
            best = Some(version);
        }
        current.clear();
    }
    best
}

fn normalize_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches('.');
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty() || part.len() > 6) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Whether a file starts with the ELF magic bytes.
pub fn is_elf(path: &Path) -> bool {
    use std::io::Read as _;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == *b"\x7fELF"
}

/// Expand a leading `~` in a user-supplied path.
pub fn expand_tilde(path: &str) -> std::path::PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return std::path::PathBuf::from(home).join(rest);
    }
    std::path::PathBuf::from(path)
}

/// A human-readable name from a bundle file name.
pub fn name_from_file_name(file_name: &str) -> String {
    let mut name = file_name;
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.gz",
        ".tar.xz",
        ".tar.zst",
        ".tgz",
        ".txz",
        ".tzst",
        ".zip",
        ".appimage",
    ] {
        if lower.ends_with(suffix) {
            name = &name[..name.len() - suffix.len()];
            break;
        }
    }
    if name.to_ascii_lowercase().ends_with(".tar") {
        name = &name[..name.len() - 4];
    }
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".x86_64", ".amd64", ".aarch64", ".arm64", ".i686", ".i386", ".x86", "-x86_64", "-amd64",
        "-aarch64", "-arm64",
    ] {
        if lower.ends_with(suffix) {
            name = &name[..name.len() - suffix.len()];
            break;
        }
    }
    name.replace('_', " ").trim().to_owned()
}

/// Name of the file at `path`, or an empty string.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_names() {
        assert_eq!(slugify("Godot Engine 4.4"), "godot-engine-4-4");
        assert_eq!(slugify("  "), "app");
    }

    #[test]
    fn guesses_versions() {
        assert_eq!(
            guess_version("Godot_v4.4.1-stable_linux.x86_64").as_deref(),
            Some("4.4.1")
        );
        assert_eq!(
            guess_version("my-app-1.2.3-linux").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(guess_version("no version here"), None);
    }

    #[test]
    fn strips_bundle_suffixes() {
        assert_eq!(
            name_from_file_name("Godot_v4.4.1-stable_linux.x86_64.zip"),
            "Godot v4.4.1-stable linux"
        );
        assert_eq!(name_from_file_name("some_app.tar.gz"), "some app");
    }
}
