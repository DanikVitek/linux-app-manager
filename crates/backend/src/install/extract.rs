//! Safe extraction of AppImages and archive bundles.

use std::fs::{
    self,
    File,
    Permissions,
};
use std::io::{
    self,
    BufReader,
    Read,
};
use std::os::unix::fs::{
    self as unix_fs,
    PermissionsExt as _,
};
use std::path::{
    Component,
    Path,
    PathBuf,
};

use api_types::BundleKind;
use tokio::process::Command;
use tokio::{
    fs as async_fs,
    task,
};
use zip::ZipArchive;

use crate::error::Error;

/// Maximum extracted size (8 GiB).
const MAX_EXTRACTED: u64 = 8 * 1024 * 1024 * 1024;

/// Extract an AppImage into `work` using its embedded runtime.
pub async fn extract_appimage(source: &Path, staging: &Path, work: &Path) -> Result<(), Error> {
    let temporary = staging.join("source.AppImage");
    async_fs::copy(source, &temporary).await?;
    let mut permissions = async_fs::metadata(&temporary).await?.permissions();
    permissions.set_mode(0o755);
    async_fs::set_permissions(&temporary, permissions).await?;

    let output = Command::new(&temporary)
        .arg("--appimage-extract")
        .current_dir(work)
        .output()
        .await?;
    if !output.status.success() {
        return Err(Error::InvalidBundle(
            format!(
                "AppImage extraction failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into_boxed_str(),
        ));
    }
    let _ = async_fs::remove_file(&temporary).await;
    Ok(())
}

/// Extract an archive bundle into `work`.
pub async fn extract_archive(kind: BundleKind, source: &Path, work: &Path) -> Result<(), Error> {
    crate::paths::ensure_dir(work).await?;
    let source = source.to_path_buf();
    let work = work.to_path_buf();
    task::spawn_blocking(move || extract_archive_sync(kind, &source, &work)).await?
}

fn extract_archive_sync(kind: BundleKind, source: &Path, work: &Path) -> Result<(), Error> {
    let file = File::open(source)?;
    match kind {
        BundleKind::TarGz => extract_tar(flate2::read::GzDecoder::new(file), work),
        BundleKind::TarXz => extract_tar(xz2::read::XzDecoder::new(file), work),
        BundleKind::TarZst => extract_tar(zstd::stream::read::Decoder::new(file)?, work),
        BundleKind::Zip => extract_zip(source, work),
        BundleKind::AppImage => Err(Error::UnsupportedFormat),
    }
}

fn extract_tar<R: Read>(reader: R, work: &Path) -> Result<(), Error> {
    let mut archive = tar::Archive::new(reader);
    let mut total = 0u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let entry_type = entry.header().entry_type();
        let path = entry.path()?.into_owned();
        let destination = safe_join(work, &path)?;
        match entry_type {
            tar::EntryType::Directory => {
                fs::create_dir_all(&destination)?;
            }
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                total = total.saturating_add(entry.size());
                if total > MAX_EXTRACTED {
                    return Err(Error::InvalidBundle("archive is too large".into()));
                }
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut output = File::create(&destination)?;
                io::copy(&mut entry, &mut output)?;
                let mode = entry.header().mode().unwrap_or(0o644);
                fs::set_permissions(&destination, Permissions::from_mode(mode & 0o777))?;
            }
            tar::EntryType::Symlink => {
                let Some(target) = entry.link_name()? else {
                    continue;
                };
                if let Some(target) = safe_link_target(work, &destination, &target) {
                    if let Some(parent) = destination.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let _ = fs::remove_file(&destination);
                    unix_fs::symlink(target, &destination)?;
                }
            }
            tar::EntryType::Link => {
                let Some(target) = entry.link_name()? else {
                    continue;
                };
                let target = safe_join(work, &target)?;
                if target.is_file() {
                    if let Some(parent) = destination.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let _ = fs::hard_link(&target, &destination);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn extract_zip(source: &Path, work: &Path) -> Result<(), Error> {
    let file = File::open(source)?;
    let mut archive = ZipArchive::new(BufReader::new(file))?;
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let entry_name = entry
            .name()
            .map(|name| name.into_owned())
            .unwrap_or_default();
        let Some(relative) = entry.enclosed_name() else {
            return Err(Error::InvalidBundle(
                format!("archive entry has an unsafe path: {entry_name}").into_boxed_str(),
            ));
        };
        let destination = work.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&destination)?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        if entry.is_symlink() {
            let mut target = String::new();
            entry.read_to_string(&mut target)?;
            if let Some(target) = safe_link_target(work, &destination, Path::new(&target)) {
                let _ = fs::remove_file(&destination);
                unix_fs::symlink(target, &destination)?;
            }
            continue;
        }
        total = total.saturating_add(entry.size());
        if total > MAX_EXTRACTED {
            return Err(Error::InvalidBundle("archive is too large".into()));
        }
        let mut output = File::create(&destination)?;
        io::copy(&mut entry, &mut output)?;
        if let Some(mode) = entry.unix_mode() {
            fs::set_permissions(&destination, Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

/// Join an archive-relative path onto `root`, rejecting absolute paths and `..`.
fn safe_join(root: &Path, path: &Path) -> Result<PathBuf, Error> {
    let mut output = root.to_path_buf();
    for component in path.components() {
        match component {
            Component::Normal(part) => output.push(part),
            Component::CurDir => {}
            _ => {
                return Err(Error::InvalidBundle(
                    format!("archive entry escapes the destination: {}", path.display())
                        .into_boxed_str(),
                ));
            }
        }
    }
    Ok(output)
}

/// Validate a symlink target, returning it unchanged when it stays inside `root`.
fn safe_link_target(root: &Path, link: &Path, target: &Path) -> Option<PathBuf> {
    if target.is_absolute() {
        return None;
    }
    let base = link.parent()?;
    let mut stack: Vec<Component<'_>> = base.components().collect();
    for component in target.components() {
        match component {
            Component::Normal(part) => stack.push(Component::Normal(part)),
            Component::CurDir => {}
            Component::ParentDir => {
                stack.pop()?;
            }
            _ => return None,
        }
    }
    let resolved: PathBuf = stack.iter().collect();
    resolved.starts_with(root).then(|| target.to_path_buf())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn make_tar_gz(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        builder.finish().unwrap();
    }

    #[tokio::test]
    async fn extracts_tar_gz_entries() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("bundle.tar.gz");
        make_tar_gz(
            &archive,
            &[("app/bin/tool", b"hello"), ("app/share/data.txt", b"data")],
        );
        let work = temp.path().join("work");
        extract_archive(BundleKind::TarGz, &archive, &work)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(work.join("app/bin/tool")).unwrap(),
            "hello"
        );
        assert_eq!(
            fs::read_to_string(work.join("app/share/data.txt")).unwrap(),
            "data"
        );
    }

    #[tokio::test]
    async fn extracts_zip_entries() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("bundle.zip");
        {
            let file = File::create(&archive).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
            writer.start_file("app/bin/tool", options).unwrap();
            writer.write_all(b"hello").unwrap();
            writer.finish().unwrap();
        }
        let work = temp.path().join("work");
        extract_archive(BundleKind::Zip, &archive, &work)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(work.join("app/bin/tool")).unwrap(),
            "hello"
        );
    }

    #[test]
    fn rejects_escaping_paths() {
        let root = Path::new("/tmp/root");
        assert!(safe_join(root, Path::new("../escape")).is_err());
        assert!(safe_join(root, Path::new("/absolute")).is_err());
        assert_eq!(
            safe_join(root, Path::new("ok/file")).unwrap(),
            root.join("ok/file")
        );
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn segment_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z0-9._-]{1,16}".prop_filter("not dot navigation", |s| s != "." && s != "..")
        }

        proptest! {
            #[test]
            fn safe_join_accepts_normal_relative_paths_inside_root(
                segments in prop::collection::vec(segment_strategy(), 1..6)
            ) {
                let root = Path::new("/tmp/staging-root");
                let rel: PathBuf = segments.iter().collect();
                let joined = safe_join(root, &rel).unwrap();
                prop_assert!(joined.starts_with(root));
                prop_assert_eq!(joined, root.join(&rel));
            }

            #[test]
            fn safe_join_rejects_parent_traversal_anywhere(
                before in prop::collection::vec(segment_strategy(), 0..3),
                after in prop::collection::vec(segment_strategy(), 0..3),
            ) {
                let root = Path::new("/tmp/staging-root");
                let mut rel = PathBuf::new();
                for part in before {
                    rel.push(part);
                }
                rel.push("..");
                for part in after {
                    rel.push(part);
                }
                prop_assert!(safe_join(root, &rel).is_err());
            }

            #[test]
            fn safe_join_rejects_absolute_paths(
                segments in prop::collection::vec(segment_strategy(), 1..4)
            ) {
                let root = Path::new("/tmp/staging-root");
                let mut abs = PathBuf::from("/");
                for part in segments {
                    abs.push(part);
                }
                prop_assert!(safe_join(root, &abs).is_err());
            }

            #[test]
            fn safe_link_target_never_escapes_root(
                link_dirs in prop::collection::vec(segment_strategy(), 0..4),
                ups in 0usize..6,
                target_tail in prop::collection::vec(segment_strategy(), 1..4),
            ) {
                let root = Path::new("/tmp/staging-root");
                let mut link = root.to_path_buf();
                for dir in &link_dirs {
                    link.push(dir);
                }
                link.push("link-name");

                let mut target = PathBuf::new();
                for _ in 0..ups {
                    target.push("..");
                }
                for part in &target_tail {
                    target.push(part);
                }

                let accepted = safe_link_target(root, &link, &target);
                if ups > link_dirs.len() {
                    prop_assert!(accepted.is_none());
                } else {
                    prop_assert_eq!(accepted.as_deref(), Some(target.as_path()));
                }
            }
        }
    }
}
