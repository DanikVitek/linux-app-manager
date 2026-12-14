//! Deterministic archive and bundle fixture builders for remote download tests.
//!
//! All binary signatures and archive format constants are named and linked to
//! their respective specifications so test inputs stay self-documenting.

use std::io::{
    Cursor,
    Write as _,
};
use std::path::Path;

use api_types::{
    InstallOptions,
    InstallRequest,
    InstallSource,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use lam_backend::util;
use sha2::{
    Digest as _,
    Sha256,
};
use xz2::write::XzEncoder;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

// -----------------------------------------------------------------------------
// Named Format & Permission Constants (with Specification References)
// -----------------------------------------------------------------------------

/// Length of a lowercase hexadecimal SHA-256 digest (256 bits / 4 bits per hex
/// digit; [NIST FIPS 180-4](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.180-4.pdf) §6.2).
pub const SHA256_HEX_LEN: usize = 64;

/// POSIX mode for regular executable files (`rwxr-xr-x`).
pub const MODE_EXECUTABLE: u32 = 0o755;

/// POSIX mode for regular non-executable files (`rw-r--r--`).
pub const MODE_REGULAR_FILE: u32 = 0o644;

/// Fast compression preset used for `.tar.xz` test fixtures.
const FAST_XZ_COMPRESSION_LEVEL: u32 = 1;

/// Fast compression preset used for `.tar.zst` test fixtures.
const FAST_ZSTD_COMPRESSION_LEVEL: i32 = 1;

/// First 8 bytes of a 64-bit little-endian Linux ELF header (`e_ident[0..8]`,
/// [System V gABI — ELF Identification](https://gabi.xinuos.com/elf/02-eheader.html#elf-identification)):
/// - `\x7fELF`: ELF magic
/// - `0x02`: `ELFCLASS64`
/// - `0x01`: `ELFDATA2LSB`
/// - `0x01`: `EV_CURRENT`
/// - `0x00`: `ELFOSABI_NONE`
const ELF64_LE_IDENT_PREFIX: &[u8] = b"\x7fELF\x02\x01\x01\x00";

/// Byte offset of the 3-byte AppImage signature inside `e_ident` padding
/// ([AppImage Spec — Type 1](https://github.com/AppImage/AppImageSpec/blob/master/draft.md#type-1-image-format)
/// and [Type 2](https://github.com/AppImage/AppImageSpec/blob/master/draft.md#type-2-image-format)).
const APPIMAGE_MAGIC_OFFSET: usize = 8;

/// 3-byte magic signature for ISO 9660 AppImage Type 1 images (`0x414901`,
/// [AppImage Spec — Type 1](https://github.com/AppImage/AppImageSpec/blob/master/draft.md#type-1-image-format)).
const APPIMAGE_TYPE1_MAGIC: &[u8] = b"AI\x01";

/// 3-byte magic signature for SquashFS AppImage Type 2 images (`0x414902`,
/// [AppImage Spec — Type 2](https://github.com/AppImage/AppImageSpec/blob/master/draft.md#type-2-image-format)).
const APPIMAGE_TYPE2_MAGIC: &[u8] = b"AI\x02";

/// Local file header signature for ZIP archives
/// ([PKWARE APPNOTE.TXT](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT) §4.3.7).
pub const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// Two-byte GZIP stream identification header
/// ([RFC 1952](https://www.rfc-editor.org/rfc/rfc1952.html) §2.3.1).
pub const GZIP_MAGIC: &[u8] = &[0x1f, 0x8b];

/// Six-byte `.xz` stream header magic
/// ([The `.xz` File Format](https://tukaani.org/xz/xz-file-format.txt) §2.1.1.1).
pub const XZ_MAGIC: &[u8] = &[0xfd, b'7', b'z', b'X', b'Z', 0x00];

/// Four-byte Zstandard frame magic number, little-endian `0xFD2FB528`
/// ([RFC 8878 §3.1.1](https://www.rfc-editor.org/rfc/rfc8878.html#section-3.1.1)).
pub const ZSTD_MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

/// Fixed 512-byte record size of POSIX `ustar` tar archives
/// ([POSIX.1-2024 `pax` — `ustar` Interchange Format](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html#tag_20_94_13_06)).
const TAR_BLOCK_SIZE: usize = 512;

/// Number of consecutive all-zero 512-byte blocks terminating a POSIX `ustar`
/// archive ([POSIX.1-2024 `pax` — `ustar` Interchange Format](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html#tag_20_94_13_06)).
const TAR_EOF_BLOCK_COUNT: usize = 2;

/// Single file entry to embed inside a generated test archive.
pub struct ArchiveEntry {
    pub path: String,
    pub data: Vec<u8>,
    pub mode: u32,
}

impl ArchiveEntry {
    #[must_use]
    pub fn file(path: impl Into<String>, data: impl Into<Vec<u8>>, mode: u32) -> Self {
        Self {
            path: path.into(),
            data: data.into(),
            mode,
        }
    }
}

/// Declarative description of a valid desktop application bundle fixture.
pub struct BundleSpec<'a> {
    pub dir_name: &'a str,
    pub name: &'a str,
    pub exec_stem: &'a str,
    pub version: &'a str,
    pub mime_type: &'a str,
    pub payload_tag: &'a [u8],
}

impl BundleSpec<'_> {
    /// Default v1 application fixture used across valid-download tests.
    #[must_use]
    pub const fn sample_v1() -> Self {
        Self {
            dir_name: "RemoteApp",
            name: "Remote App",
            exec_stem: "remoteapp",
            version: "1.0.0",
            mime_type: "x-scheme-handler/remoteapp",
            payload_tag: b"remote-app-v1-binary-payload",
        }
    }

    /// Build the executable, `.desktop` entry
    /// ([Freedesktop Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry/latest/)),
    /// and SVG icon entries for this bundle.
    #[must_use]
    pub fn entries(&self) -> Vec<ArchiveEntry> {
        let mut binary = Vec::with_capacity(ELF64_LE_IDENT_PREFIX.len() + self.payload_tag.len());
        binary.extend_from_slice(ELF64_LE_IDENT_PREFIX);
        binary.extend_from_slice(self.payload_tag);

        let desktop = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name={name}\n\
             GenericName=Remote Test App\n\
             Comment=Installed from emulated remote server\n\
             X-AppImage-Version={version}\n\
             Exec={exec} %U\n\
             Icon={exec}\n\
             Categories=Utility;Development;\n\
             MimeType={mime};\n",
            name = self.name,
            version = self.version,
            exec = self.exec_stem,
            mime = self.mime_type,
        );

        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="#3584e4"/></svg>"##;

        vec![
            ArchiveEntry::file(
                format!("{}/bin/{}", self.dir_name, self.exec_stem),
                binary,
                MODE_EXECUTABLE,
            ),
            ArchiveEntry::file(
                format!("{}/{}.desktop", self.dir_name, self.exec_stem),
                desktop.into_bytes(),
                MODE_REGULAR_FILE,
            ),
            ArchiveEntry::file(
                format!("{}/{}.svg", self.dir_name, self.exec_stem),
                svg.as_bytes().to_vec(),
                MODE_REGULAR_FILE,
            ),
        ]
    }
}

/// Compute the lowercase hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    util::hex(Sha256::digest(bytes).as_ref())
}

/// Construct an [`InstallRequest`] targeting a remote URL with default options.
#[must_use]
pub fn url_request(url: impl Into<Box<str>>, sha256: impl Into<Box<str>>) -> InstallRequest {
    InstallRequest {
        source: InstallSource::Url {
            url: url.into(),
            sha256: sha256.into(),
        },
        options: InstallOptions::default(),
    }
}

/// Build a synthetic corrupt archive consisting of a valid format `magic`
/// header followed by invalid payload bytes.
#[must_use]
pub fn corrupt_with_magic(magic: &[u8], garbage_tail: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(magic.len() + garbage_tail.len());
    bytes.extend_from_slice(magic);
    bytes.extend_from_slice(garbage_tail);
    bytes
}

/// Returns `true` if `bytes` starts with any bundle magic signature recognized
/// by `lam_backend::install` (ELF AppImage Type 1/2, ZIP, GZIP, XZ, or Zstd).
#[must_use]
pub fn has_supported_bundle_magic(bytes: &[u8]) -> bool {
    let is_appimage = bytes.starts_with(b"\x7fELF")
        && bytes
            .get(APPIMAGE_MAGIC_OFFSET..APPIMAGE_MAGIC_OFFSET + APPIMAGE_TYPE1_MAGIC.len())
            .is_some_and(|sig| sig == APPIMAGE_TYPE1_MAGIC || sig == APPIMAGE_TYPE2_MAGIC);

    is_appimage
        || bytes.starts_with(ZIP_MAGIC)
        || bytes.starts_with(GZIP_MAGIC)
        || bytes.starts_with(XZ_MAGIC)
        || bytes.starts_with(ZSTD_MAGIC)
}

/// Pack `entries` into a `.tar.gz` archive in memory.
#[must_use]
pub fn build_tar_gz(entries: &[ArchiveEntry]) -> Vec<u8> {
    compress_gzip(&build_tar(entries))
}

/// Pack `entries` into a `.tar.xz` archive in memory.
#[must_use]
pub fn build_tar_xz(entries: &[ArchiveEntry]) -> Vec<u8> {
    let tar_bytes = build_tar(entries);
    let mut encoder = XzEncoder::new(Vec::new(), FAST_XZ_COMPRESSION_LEVEL);
    encoder.write_all(&tar_bytes).expect("write xz payload");
    encoder.finish().expect("finish xz stream")
}

/// Pack `entries` into a `.tar.zst` archive in memory.
#[must_use]
pub fn build_tar_zst(entries: &[ArchiveEntry]) -> Vec<u8> {
    let tar_bytes = build_tar(entries);
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), FAST_ZSTD_COMPRESSION_LEVEL)
        .expect("initialize zstd encoder");
    encoder.write_all(&tar_bytes).expect("write zstd payload");
    encoder.finish().expect("finish zstd stream")
}

/// Pack `entries` into a `.zip` archive in memory, preserving Unix file modes.
#[must_use]
pub fn build_zip(entries: &[ArchiveEntry]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for entry in entries {
            let options = SimpleFileOptions::default().unix_permissions(entry.mode);
            writer
                .start_file(&entry.path, options)
                .expect("start zip file entry");
            writer.write_all(&entry.data).expect("write zip entry data");
        }
        writer.finish().expect("finish zip archive");
    }
    cursor.into_inner()
}

/// Build a gzip-compressed POSIX `ustar` archive
/// ([POSIX.1-2024 `pax` — `ustar` Interchange Format](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html#tag_20_94_13_06))
/// containing an escaping relative entry path (e.g. `../escaped-tar.txt`).
///
/// [`tar::Builder::append_data`] rejects paths containing `..` during archive
/// creation, so this helper uses [`tar::Header::new_ustar`] and writes the
/// typed [`tar::UstarHeader::name`] field directly to exercise `lam-backend`'s
/// extraction path-traversal guard (`safe_join`).
#[must_use]
pub fn build_path_traversal_tar_gz(escaping_path: &str, data: &[u8]) -> Vec<u8> {
    let mut header = tar::Header::new_ustar();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_mode(MODE_REGULAR_FILE);
    header.set_size(data.len() as u64);

    let ustar = header
        .as_ustar_mut()
        .expect("new_ustar() always constructs a ustar header");
    let path_bytes = escaping_path.as_bytes();
    assert!(
        path_bytes.len() < ustar.name.len(),
        "escaping path must fit in the ustar name field with a NUL terminator"
    );
    ustar.name[..path_bytes.len()].copy_from_slice(path_bytes);
    header.set_cksum();

    let padding = (TAR_BLOCK_SIZE - (data.len() % TAR_BLOCK_SIZE)) % TAR_BLOCK_SIZE;
    let eof_bytes = TAR_EOF_BLOCK_COUNT * TAR_BLOCK_SIZE;
    let mut raw_tar = Vec::with_capacity(TAR_BLOCK_SIZE + data.len() + padding + eof_bytes);
    raw_tar.extend_from_slice(header.as_bytes());
    raw_tar.extend_from_slice(data);
    raw_tar.resize(raw_tar.len() + padding + eof_bytes, 0);

    compress_gzip(&raw_tar)
}

/// Returns `true` if any file anywhere under `root` has the exact basename
/// `file_name`.
#[must_use]
pub fn has_file_named(root: &Path, file_name: &str) -> bool {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_str() == Some(file_name))
}

fn build_tar(entries: &[ArchiveEntry]) -> Vec<u8> {
    let mut tar_bytes = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_bytes);
        for entry in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(entry.data.len() as u64);
            header.set_mode(entry.mode);
            header.set_cksum();
            builder
                .append_data(&mut header, &entry.path, entry.data.as_slice())
                .expect("append tar entry");
        }
        builder.finish().expect("finish tar archive");
    }
    tar_bytes
}

fn compress_gzip(raw: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(raw).expect("write gzip payload");
    encoder.finish().expect("finish gzip stream")
}
