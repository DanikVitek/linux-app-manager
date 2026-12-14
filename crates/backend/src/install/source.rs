//! Resolving, downloading and hashing installation sources.

use std::path::{
    Path,
    PathBuf,
};

use api_types::{
    BundleKind,
    InstallSource,
};
use sha2::{
    Digest,
    Sha256,
};
use tokio::fs::{
    self,
    File,
};
use tokio::io::{
    AsyncReadExt as _,
    AsyncWriteExt as _,
};
use tokio::task;

use crate::error::{
    self,
    Error,
};
use crate::{
    paths,
    util,
};

/// Maximum accepted download size (8 GiB).
const MAX_DOWNLOAD: u64 = 8 * 1024 * 1024 * 1024;

/// Buffer size used when streaming files into SHA-256.
const HASH_BUFFER_SIZE: usize = 64 * 1024;

/// Number of header bytes read to detect bundle format magic bytes.
const MAGIC_BUFFER_SIZE: usize = 512;

/// A local, verified bundle ready for extraction.
pub struct ResolvedSource {
    pub path: PathBuf,
    pub sha256: Box<str>,
    pub kind: BundleKind,
    pub url: Option<Box<str>>,
    pub size: u64,
}

/// Resolve a request source to a local file, downloading and verifying if needed.
pub async fn resolve(source: &InstallSource) -> Result<ResolvedSource, Error> {
    match source {
        InstallSource::File(path) => {
            let path = util::expand_tilde(path);
            let path = fs::canonicalize(&path).await.map_err(|_| {
                Error::NotFound(
                    format!("bundle does not exist: {}", path.display()).into_boxed_str(),
                )
            })?;
            let metadata = fs::metadata(&path).await.map_err(|_| {
                Error::NotFound(format!("not a file: {}", path.display()).into_boxed_str())
            })?;
            if !metadata.is_file() {
                return Err(Error::NotFound(
                    format!("not a file: {}", path.display()).into_boxed_str(),
                ));
            }
            let (sha256, size) = hash_file(&path).await?;
            let kind = detect_kind(&path).await?;
            Ok(ResolvedSource {
                path,
                sha256: sha256.into(),
                kind,
                url: None,
                size,
            })
        }
        InstallSource::Url { url, sha256 } => {
            let expected = sha256.trim().to_ascii_lowercase();
            validate_checksum(&expected)?;
            let path = download(url, &expected).await?;
            let kind = detect_kind(&path).await?;
            let size = fs::metadata(&path).await?.len();
            Ok(ResolvedSource {
                path,
                sha256: expected.into(),
                kind,
                url: Some(url.clone()),
                size,
            })
        }
    }
}

fn validate_checksum(checksum: &str) -> Result<(), Error> {
    if checksum.len() == 64 && checksum.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(Error::msg("expected a 64 character hex SHA-256 checksum"))
    }
}

/// Hash a file without loading it into memory.
pub async fn hash_file(path: &Path) -> Result<(String, u64), Error> {
    let mut file = File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_BUFFER_SIZE];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let digest = hasher.finalize();
    Ok((util::hex(digest.as_ref()), size))
}

async fn download(url: &str, expected: &str) -> Result<PathBuf, Error> {
    let directory = paths::cache_dir().join("downloads");
    paths::ensure_dir(&directory).await?;
    let target = directory.join(expected);
    if fs::metadata(&target).await.is_ok_and(|meta| meta.is_file()) {
        let (actual, _) = hash_file(&target).await?;
        if actual == expected {
            return Ok(target);
        }
        let _ = fs::remove_file(&target).await;
    }

    let mut response = reqwest::get(url).await?;
    if !response.status().is_success() {
        return Err(error::DownloadError::Other(
            format!("{url} returned {}", response.status()).into(),
        )
        .into());
    }

    let tmp_dir = directory.clone();
    let tmp = task::spawn_blocking(move || tempfile::NamedTempFile::new_in(&tmp_dir)).await??;
    let (std_file, mut temp_path) = tmp.into_parts();
    let mut file = File::from_std(std_file);
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    while let Some(chunk) = response.chunk().await? {
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_DOWNLOAD {
            return Err(Error::download("download exceeds the size limit"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    let actual = util::hex(hasher.finalize().as_ref());
    if actual != expected {
        return Err(Error::ChecksumMismatch {
            expected: expected.into(),
            actual: actual.into(),
        });
    }
    fs::rename(&temp_path, &target).await?;
    temp_path.disable_cleanup(true);
    Ok(target)
}

/// Detect the bundle format from magic bytes.
pub async fn detect_kind(path: &Path) -> Result<BundleKind, Error> {
    let mut file = File::open(path).await?;
    let mut magic = [0u8; MAGIC_BUFFER_SIZE];
    let mut filled = 0usize;
    while filled < magic.len() {
        let read = file.read(&mut magic[filled..]).await?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    let magic = &magic[..filled];
    if magic.starts_with(b"\x7fELF")
        && magic.len() >= 11
        && magic[8] == b'A'
        && magic[9] == b'I'
        && matches!(magic[10], 0x01 | 0x02)
    {
        return Ok(BundleKind::AppImage);
    }
    if magic.starts_with(b"PK\x03\x04") {
        return Ok(BundleKind::Zip);
    }
    if magic.starts_with(&[0x1f, 0x8b]) {
        return Ok(BundleKind::TarGz);
    }
    if magic.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0x00]) {
        return Ok(BundleKind::TarXz);
    }
    if magic.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Ok(BundleKind::TarZst);
    }
    Err(Error::UnsupportedFormat)
}
