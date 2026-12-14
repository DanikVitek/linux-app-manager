//! Small helpers shared across the backend.

use core::fmt::Write as _;
use std::fs::Permissions;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{
    Path,
    PathBuf,
};
use std::{
    env,
    io,
};

use futures::stream::{
    self,
    FusedStream,
};
use tokio::io::{
    AsyncReadExt as _,
    AsyncWriteExt as _,
};
use tokio::sync::mpsc;
use tokio::{
    fs as async_fs,
    task,
};
use walkdir::{
    DirEntry,
    WalkDir,
};

use crate::error::Error;

/// Bounded channel capacity for streaming `WalkDir` entries from a blocking worker thread.
const WALKDIR_CHANNEL_CAPACITY: usize = 64;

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
pub async fn is_elf(path: &Path) -> bool {
    let Ok(mut file) = async_fs::File::open(path).await else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).await.is_ok() && magic == *b"\x7fELF"
}

/// Stream entries produced by `walker` asynchronously using `spawn_blocking` + `tokio::sync::mpsc`.
///
/// The blocking traversal stops early if the returned stream is dropped before completion.
pub(crate) fn walk_dir_stream(walker: WalkDir) -> impl FusedStream<Item = DirEntry> {
    let (tx, rx) = mpsc::channel(WALKDIR_CHANNEL_CAPACITY);
    task::spawn_blocking(move || {
        for entry in walker.into_iter().filter_map(Result::ok) {
            if tx.blocking_send(entry).is_err() {
                break;
            }
        }
    });
    stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|entry| (entry, rx))
    })
}

/// Expand a leading `~` in a user-supplied path.
pub fn expand_tilde(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = env::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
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

/// Resolve `path` through live symlinks (so atomic writes never replace a symlink),
/// rejecting dangling symlinks, directories, and read-only targets.
pub(crate) async fn resolve_writable_target(path: &Path, label: &str) -> Result<PathBuf, Error> {
    let target = match async_fs::symlink_metadata(path).await {
        Ok(meta) if meta.file_type().is_symlink() => {
            if !async_fs::try_exists(path).await? {
                return Err(Error::msg(format!(
                    "refusing to overwrite dangling symlink: {}",
                    path.display()
                )));
            }
            async_fs::canonicalize(path).await?
        }
        Ok(meta) if meta.is_dir() => {
            return Err(Error::msg(format!(
                "{label} path is a directory: {}",
                path.display()
            )));
        }
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(err.into()),
    };

    if let Ok(meta) = async_fs::metadata(&target).await {
        if meta.is_dir() {
            return Err(Error::msg(format!(
                "{label} target is a directory: {}",
                target.display()
            )));
        }
        if meta.permissions().readonly() {
            return Err(Error::msg(format!(
                "{label} file is read-only: {}",
                target.display()
            )));
        }
    }

    Ok(target)
}

/// Atomically write `contents` to `target` via a unique sibling temporary file,
/// preserving existing permissions or applying `default_mode` for new files.
pub(crate) async fn write_atomic(
    target: &Path,
    contents: &[u8],
    #[cfg_attr(not(unix), allow(unused_variables))] default_mode: u32,
    label: &str,
) -> Result<(), Error> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| Error::msg(format!("invalid {label} target path: {}", target.display())))?
        .to_path_buf();
    async_fs::create_dir_all(&parent).await?;

    let existing_perms = async_fs::metadata(target)
        .await
        .ok()
        .map(|meta| meta.permissions());

    let tmp = task::spawn_blocking(move || tempfile::NamedTempFile::new_in(&parent)).await??;
    let (std_file, mut temp_path) = tmp.into_parts();
    let mut file = async_fs::File::from_std(std_file);
    file.write_all(contents).await?;
    file.flush().await?;
    file.sync_all().await?;

    if let Some(perms) = existing_perms {
        file.set_permissions(perms).await?;
    } else {
        #[cfg(unix)]
        {
            file.set_permissions(Permissions::from_mode(default_mode))
                .await?;
        }
    }
    drop(file);

    async_fs::rename(&temp_path, target).await?;
    temp_path.disable_cleanup(true);
    Ok(())
}

#[cfg(test)]
pub(crate) fn block_on<F: core::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build test tokio runtime")
        .block_on(future)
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
