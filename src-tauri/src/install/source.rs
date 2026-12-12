//! Resolving, downloading and hashing installation sources.

use std::io::Read as _;
use std::path::{
    Path,
    PathBuf,
};
use std::{
    fs,
    io,
};

use api_types::{
    BundleKind,
    InstallSource,
};
use sha2::{
    Digest,
    Sha256,
};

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

/// A local, verified bundle ready for extraction.
pub struct ResolvedSource {
    pub path: PathBuf,
    pub sha256: Box<str>,
    pub kind: BundleKind,
    pub url: Option<Box<str>>,
    pub size: u64,
}

/// Resolve a request source to a local file, downloading and verifying if needed.
pub fn resolve(source: &InstallSource) -> Result<ResolvedSource, Error> {
    match source {
        InstallSource::File(path) => {
            let path = util::expand_tilde(path);
            let path = path.canonicalize().map_err(|_| {
                Error::NotFound(
                    format!("bundle does not exist: {}", path.display()).into_boxed_str(),
                )
            })?;
            if !path.is_file() {
                return Err(Error::NotFound(
                    format!("not a file: {}", path.display()).into_boxed_str(),
                ));
            }
            let (sha256, size) = hash_file(&path)?;
            let kind = detect_kind(&path)?;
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
            let path = download(url, &expected)?;
            let kind = detect_kind(&path)?;
            let size = fs::metadata(&path)?.len();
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
pub fn hash_file(path: &Path) -> Result<(String, u64), Error> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let digest = hasher.finalize();
    Ok((util::hex(digest.as_ref()), size))
}

fn download(url: &str, expected: &str) -> Result<PathBuf, Error> {
    let directory = paths::cache_dir().join("downloads");
    paths::ensure_dir(&directory)?;
    let target = directory.join(expected);
    if target.is_file() {
        let (actual, _) = hash_file(&target)?;
        if actual == expected {
            return Ok(target);
        }
        let _ = fs::remove_file(&target);
    }

    let mut response = reqwest::blocking::get(url)?;
    if !response.status().is_success() {
        return Err(error::DownloadError::Other(
            format!("{url} returned {}", response.status()).into(),
        )
        .into());
    }

    let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > MAX_DOWNLOAD {
            return Err(Error::download("download exceeds the size limit"));
        }
        hasher.update(&buffer[..read]);
        std::io::Write::write_all(&mut temporary, &buffer[..read])?;
    }
    let actual = util::hex(hasher.finalize().as_ref());
    if actual != expected {
        return Err(Error::ChecksumMismatch {
            expected: expected.into(),
            actual: actual.into(),
        });
    }
    temporary
        .persist(&target)
        .map_err(|error| Error::Download(error.into()))?;
    Ok(target)
}

/// Detect the bundle format from magic bytes.
pub fn detect_kind(path: &Path) -> Result<BundleKind, Error> {
    use io::Read as _;
    let mut file = fs::File::open(path)?;
    let mut magic = [0u8; 512];
    let read = file.read(&mut magic)?;
    let magic = &magic[..read];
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
