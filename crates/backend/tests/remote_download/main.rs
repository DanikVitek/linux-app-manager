//! Integration and property-based tests for the remote package download and
//! installation pipeline (`InstallSource::Url`).
//!
//! Exercises [`lam_backend::install::inspect`] and [`lam_backend::install::install`]
//! against a local emulated HTTP/1.1 host ([`mock_server::MockRemoteServer`])
//! inside an isolated XDG sandbox ([`sandbox::Sandbox`]):
//!
//! - **Valid remote flows**: `.tar.gz`, `.tar.xz`, `.tar.zst`, and `.zip`
//!   downloads; SHA-256 cache reuse between inspect and install; HTTP `302`
//!   redirects and chunked transfer encoding; in-place remote updates;
//!   corrupted-cache recovery; uppercase/padded SHA-256 normalization.
//! - **Invalid & adversarial remote flows**: HTTP `403`/`404`/`500` errors;
//!   tampered payloads (`Error::ChecksumMismatch`); mid-stream TCP truncation;
//!   redirect loops and unreachable hosts; non-archive payloads
//!   (`Error::UnsupportedFormat`); corrupt archives across all 4 codecs;
//!   tar/zip path-traversal archives; executable-less bundles.
//! - **Property-based invariants** (`props`): pre-network checksum validation,
//!   arbitrary non-magic payload rejection, and single-byte tampering detection.

mod fixtures;
mod mock_server;
mod sandbox;

use std::fs;

use api_types::{
    BundleKind,
    Category,
    InstallOptions,
    InstallRequest,
    InstallSource,
    StandardCategory,
};
use lam_backend::error::Error;
use lam_backend::install;
use lam_backend::registry::{
    self,
    ManifestSource,
};

use self::fixtures::{
    ArchiveEntry,
    BundleSpec,
    GZIP_MAGIC,
    MODE_REGULAR_FILE,
    SHA256_HEX_LEN,
    XZ_MAGIC,
    ZIP_MAGIC,
    ZSTD_MAGIC,
    build_path_traversal_tar_gz,
    build_tar_gz,
    build_tar_xz,
    build_tar_zst,
    build_zip,
    corrupt_with_magic,
    has_file_named,
    sha256_hex,
    url_request,
};
use self::mock_server::{
    HttpStatus,
    MockRemoteServer,
    MockResponse,
    unused_loopback_addr,
};
use self::sandbox::Sandbox;

/// Chunk size used to split a valid archive across multiple HTTP/1.1 chunked
/// transfer frames
/// ([RFC 9112 §7.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1)).
const STREAMING_CHUNK_BYTES: usize = 128;

/// Prefix length transmitted before dropping the TCP connection in the
/// truncated-response test.
const TRUNCATED_PREFIX_BYTES: usize = 32;

/// Extra undeclared bytes added to `Content-Length` so the client expects far
/// more data than the server transmits before closing the socket.
const EXTRA_DECLARED_CONTENT_BYTES: usize = 4096;

/// XOR mask that flips every bit in a single byte to guarantee a checksum
/// change.
const INVERT_ALL_BITS_MASK: u8 = u8::MAX;

// =============================================================================
// Valid Remote Download & Install Pipeline
// =============================================================================

/// Verifies the full happy path for a remote `.tar.gz` bundle:
/// 1. [`install::inspect`] downloads once, verifies SHA-256, extracts metadata
///    (name, `X-AppImage-Version`, categories, MIME types, icon, executable),
///    and leaves no installed artifacts on disk.
/// 2. [`install::install`] reuses the verified file from the download cache
///    without issuing a second HTTP request, writes `manifest.json` with
///    `source_url` and `source_sha256`, creates the binary symlink and managed
///    `.desktop` entry, and uninstalls cleanly via [`registry::remove`].
#[test]
fn remote_tar_gz_inspect_caches_and_install_reuses_verified_download() {
    // Arrange
    let route = "/releases/remote-app-1.0.0.tar.gz";
    let bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let sha = sha256_hex(&bundle);
    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "application/gzip",
            body: bundle,
        },
    )]);
    let url = server.url(route);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act & Assert: inspect downloads once with no installation side effects.
        let preview = install::inspect(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), sha.as_str()),
        )
        .await
        .expect("inspect remote tar.gz");
        assert_eq!(preview.kind, BundleKind::TarGz);
        assert_eq!(preview.name.as_ref(), "Remote App");
        assert_eq!(preview.version.as_deref(), Some("1.0.0"));
        assert_eq!(preview.source_sha256.as_ref(), sha.as_str());
        assert_eq!(preview.executable.as_deref(), Some("bin/remoteapp"));
        assert!(preview.icon.is_some());
        assert!(
            preview
                .categories
                .contains(&Category::Standard(StandardCategory::Utility))
        );
        assert!(preview.mime_types.contains("x-scheme-handler/remoteapp"));
        assert_eq!(server.hits(route), 1);
        sandbox.assert_no_installed_artifacts();

        // Act & Assert: install reuses the verified cached download (still 1 hit).
        let installed = install::install(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), sha.as_str()),
        )
        .await
        .expect("install remote tar.gz");
        assert_eq!(
            server.hits(route),
            1,
            "install should reuse the verified cached download"
        );
        assert_eq!(installed.name.as_ref(), "Remote App");

        let manifest = registry::find(sandbox.install_root(), &installed.id)
            .await
            .expect("manifest persisted for installed remote app");
        assert!(manifest.executable.is_file());
        assert!(manifest.desktop_file.is_file());
        assert!(manifest.bin_link.is_symlink());
        assert!(!manifest.icon_files.is_empty());
        assert_eq!(manifest.source, ManifestSource::Archive);
        assert_eq!(manifest.source_url.as_deref(), Some(url.as_str()));
        assert_eq!(manifest.source_sha256.as_ref(), sha.as_str());

        let desktop = fs::read_to_string(&manifest.desktop_file).expect("read installed .desktop");
        assert!(desktop.contains("X-LAM-Managed=true"));
        assert!(desktop.contains(&manifest.bin_link.display().to_string()));
        assert!(desktop.contains("MimeType=x-scheme-handler/remoteapp;"));

        // Act & Assert: uninstall removes payload, desktop entry, and symlink.
        registry::remove(&manifest, sandbox.install_root())
            .await
            .expect("uninstall remote app");
        assert!(!sandbox.install_root().join(installed.id.as_ref()).exists());
        assert!(!manifest.desktop_file.exists());
        assert!(!manifest.bin_link.exists());
    });
}

/// Verifies that the remote download + detection + extraction + install
/// pipeline handles every supported archive format beyond `.tar.gz`:
/// - `.tar.xz` ([`BundleKind::TarXz`])
/// - `.tar.zst` ([`BundleKind::TarZst`])
/// - `.zip` ([`BundleKind::Zip`])
#[test]
fn remote_install_supports_tar_xz_tar_zst_and_zip_formats() {
    // Arrange
    let entries = BundleSpec::sample_v1().entries();
    let format_cases = [
        ("/pkg/app.tar.xz", build_tar_xz(&entries), BundleKind::TarXz),
        (
            "/pkg/app.tar.zst",
            build_tar_zst(&entries),
            BundleKind::TarZst,
        ),
        ("/pkg/app.zip", build_zip(&entries), BundleKind::Zip),
    ];

    let server = MockRemoteServer::start(format_cases.iter().map(|(path, bytes, _)| {
        (
            (*path).to_owned(),
            MockResponse::Ok {
                content_type: "application/octet-stream",
                body: bytes.clone(),
            },
        )
    }));

    for (path, bytes, expected_kind) in &format_cases {
        let sandbox = Sandbox::new();
        let sha = sha256_hex(bytes);
        let url = server.url(path);

        sandbox.run_async(async {
            // Act & Assert: inspect identifies the archive format from magic bytes.
            let preview = install::inspect(
                sandbox.install_root(),
                None,
                url_request(url.as_str(), sha.as_str()),
            )
            .await
            .unwrap_or_else(|err| panic!("inspect {path} failed: {err}"));
            assert_eq!(preview.kind, *expected_kind);
            assert_eq!(preview.executable.as_deref(), Some("bin/remoteapp"));

            // Act & Assert: install extracts and registers the executable.
            let installed = install::install(
                sandbox.install_root(),
                None,
                url_request(url.as_str(), sha.as_str()),
            )
            .await
            .unwrap_or_else(|err| panic!("install {path} failed: {err}"));
            let manifest = registry::find(sandbox.install_root(), &installed.id)
                .await
                .expect("manifest exists after install");
            assert_eq!(manifest.source, ManifestSource::Archive);
            assert_eq!(manifest.source_url.as_deref(), Some(url.as_str()));
            assert_eq!(manifest.source_sha256.as_ref(), sha.as_str());
            assert!(manifest.executable.is_file());
            assert!(manifest.bin_link.is_symlink());
        });
    }
}

/// Verifies that remote downloads transparently follow HTTP `302 Found`
/// redirects
/// ([RFC 9110 §15.4.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.4.3))
/// and stream `Transfer-Encoding: chunked` responses without a `Content-Length`
/// header
/// ([RFC 9112 §7.1](https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1)),
/// as commonly served by GitHub Releases and CDNs.
#[test]
fn remote_download_follows_http_redirects_and_chunked_transfer() {
    // Arrange
    let redirect_route = "/latest/remote-app.tar.gz";
    let target_route = "/cdn/v1/remote-app.tar.gz";
    let bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let sha = sha256_hex(&bundle);
    let chunks: Vec<Vec<u8>> = bundle
        .chunks(STREAMING_CHUNK_BYTES)
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        chunks.len() > 2,
        "test bundle should span multiple HTTP chunks"
    );

    let server = MockRemoteServer::start([
        (
            redirect_route.to_owned(),
            MockResponse::Redirect {
                location: target_route.to_owned(),
            },
        ),
        (target_route.to_owned(), MockResponse::Chunked { chunks }),
    ]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act
        let installed = install::install(
            sandbox.install_root(),
            None,
            url_request(server.url(redirect_route), sha.as_str()),
        )
        .await
        .expect("install through redirect and chunked transfer");

        // Assert
        assert_eq!(server.hits(redirect_route), 1);
        assert_eq!(server.hits(target_route), 1);
        assert_eq!(installed.name.as_ref(), "Remote App");
        let manifest = registry::find(sandbox.install_root(), &installed.id)
            .await
            .expect("manifest recorded after redirected install");
        assert!(manifest.executable.is_file());
    });
}

/// Verifies in-place updating (`InstallOptions::update_target`) from a new
/// remote URL and SHA-256: the existing application ID is preserved while the
/// executable payload, version, `source_url`, and `source_sha256` are replaced.
#[test]
fn remote_update_replaces_installed_app_in_place() {
    // Arrange
    let v1_bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let v1_sha = sha256_hex(&v1_bundle);

    let v2_payload_tag = b"remote-app-v2-updated-binary-payload";
    let v2_spec = BundleSpec {
        version: "2.0.0",
        payload_tag: v2_payload_tag,
        ..BundleSpec::sample_v1()
    };
    let v2_bundle = build_tar_gz(&v2_spec.entries());
    let v2_sha = sha256_hex(&v2_bundle);
    assert_ne!(v1_sha, v2_sha);

    let server = MockRemoteServer::start([
        (
            "/releases/v1.tar.gz".to_owned(),
            MockResponse::Ok {
                content_type: "application/gzip",
                body: v1_bundle,
            },
        ),
        (
            "/releases/v2.tar.gz".to_owned(),
            MockResponse::Ok {
                content_type: "application/gzip",
                body: v2_bundle,
            },
        ),
    ]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act: install v1, then update in place to v2.
        let v1_url = server.url("/releases/v1.tar.gz");
        let first = install::install(
            sandbox.install_root(),
            None,
            url_request(v1_url.as_str(), v1_sha.as_str()),
        )
        .await
        .expect("install remote v1");

        let v2_url = server.url("/releases/v2.tar.gz");
        let update_request = InstallRequest {
            source: InstallSource::Url {
                url: v2_url.as_str().into(),
                sha256: v2_sha.as_str().into(),
            },
            options: InstallOptions {
                update_target: Some(Box::from(first.id.as_ref())),
                ..Default::default()
            },
        };
        let updated = install::install(sandbox.install_root(), None, update_request)
            .await
            .expect("update remote app in place");

        // Assert: same ID, updated version/manifest/binary.
        assert_eq!(updated.id, first.id);
        let manifest = registry::find(sandbox.install_root(), &updated.id)
            .await
            .expect("manifest exists after remote update");
        assert_eq!(manifest.version.as_deref(), Some("2.0.0"));
        assert_eq!(manifest.source, ManifestSource::Archive);
        assert_eq!(manifest.source_url.as_deref(), Some(v2_url.as_str()));
        assert_eq!(manifest.source_sha256.as_ref(), v2_sha.as_str());

        let installed_bin = fs::read(&manifest.executable).expect("read updated executable");
        assert!(installed_bin.ends_with(v2_payload_tag));
    });
}

/// Verifies self-healing of the download cache: if a pre-existing file at
/// `downloads/<sha256>` fails SHA-256 verification on disk, the downloader
/// discards it, re-fetches from the remote host, and persists the valid copy.
#[test]
fn remote_download_recovers_from_corrupted_cached_file() {
    // Arrange
    let route = "/releases/valid.tar.gz";
    let bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let sha = sha256_hex(&bundle);
    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "application/gzip",
            body: bundle,
        },
    )]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        let downloads = sandbox.downloads_dir();
        fs::create_dir_all(&downloads).expect("create downloads cache dir");
        let cached_path = downloads.join(&sha);
        fs::write(&cached_path, b"corrupted-cached-bytes").expect("seed corrupt cache entry");

        // Act
        let preview = install::inspect(
            sandbox.install_root(),
            None,
            url_request(server.url(route), sha.as_str()),
        )
        .await
        .expect("inspect should discard corrupt cache and re-download");

        // Assert
        assert_eq!(preview.kind, BundleKind::TarGz);
        assert_eq!(server.hits(route), 1);
        let refreshed = fs::read(&cached_path).expect("read refreshed cache file");
        assert_eq!(sha256_hex(&refreshed), sha);
    });
}

/// Verifies that user-supplied SHA-256 digests with surrounding whitespace or
/// uppercase hex digits are trimmed and canonicalized to lowercase.
#[test]
fn remote_download_accepts_uppercase_and_whitespace_padded_sha256() {
    // Arrange
    let route = "/releases/upper.tar.gz";
    let bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let sha_lower = sha256_hex(&bundle);
    let sha_padded_upper = format!("  {}\n", sha_lower.to_ascii_uppercase());
    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "application/gzip",
            body: bundle,
        },
    )]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act
        let preview = install::inspect(
            sandbox.install_root(),
            None,
            url_request(server.url(route), sha_padded_upper),
        )
        .await
        .expect("inspect with padded uppercase sha256");

        // Assert
        assert_eq!(preview.source_sha256.as_ref(), sha_lower.as_str());
        assert!(sandbox.downloads_dir().join(&sha_lower).is_file());
    });
}

// =============================================================================
// Invalid Remote Files & Network Failure Handling
// =============================================================================

/// Verifies that non-2xx HTTP status codes (`403`, `404`, `500`) return
/// [`Error::Download`] (`code() == "download"`) with the status code in the
/// error message and leave both the download cache and install directories
/// untouched.
#[test]
fn remote_http_error_statuses_fail_without_caching_or_installing() {
    // Arrange
    let error_cases = [
        (
            "/missing.tar.gz",
            HttpStatus::NotFound,
            b"no such release".as_slice(),
        ),
        (
            "/forbidden.tar.gz",
            HttpStatus::Forbidden,
            b"access denied".as_slice(),
        ),
        (
            "/error.tar.gz",
            HttpStatus::InternalServerError,
            b"upstream error".as_slice(),
        ),
    ];

    let server = MockRemoteServer::start(error_cases.iter().map(|(path, status, body)| {
        (
            (*path).to_owned(),
            MockResponse::Status {
                status: *status,
                body: body.to_vec(),
            },
        )
    }));
    let placeholder_sha = "a".repeat(SHA256_HEX_LEN);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        for (path, status, _) in &error_cases {
            // Act
            let err = install::install(
                sandbox.install_root(),
                None,
                url_request(server.url(path), placeholder_sha.as_str()),
            )
            .await
            .expect_err("non-2xx HTTP status must fail");

            // Assert
            assert!(
                matches!(err, Error::Download(_)),
                "expected Error::Download for {path}, got {err:?}"
            );
            assert_eq!(err.code(), "download");
            assert!(
                err.to_string().contains(&status.code().to_string()),
                "error message should include HTTP status {}: {err}",
                status.code()
            );
        }

        sandbox.assert_downloads_dir_empty();
        sandbox.assert_no_installed_artifacts();
    });
}

/// Verifies that a remote response whose bytes do not match the requested
/// SHA-256 fails with [`Error::ChecksumMismatch`] reporting both expected and
/// actual digests, and never persists the temporary file into the download
/// cache.
#[test]
fn remote_checksum_mismatch_rejects_tampered_payload_without_caching() {
    // Arrange
    let route = "/releases/tampered.tar.gz";
    let original = build_tar_gz(&BundleSpec::sample_v1().entries());
    let expected_sha = sha256_hex(&original);

    let mut tampered = original;
    *tampered.last_mut().expect("bundle is non-empty") ^= INVERT_ALL_BITS_MASK;
    let tampered_sha = sha256_hex(&tampered);

    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "application/gzip",
            body: tampered,
        },
    )]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act
        let err = install::install(
            sandbox.install_root(),
            None,
            url_request(server.url(route), expected_sha.as_str()),
        )
        .await
        .expect_err("tampered download must fail checksum verification");

        // Assert
        match err {
            Error::ChecksumMismatch { expected, actual } => {
                assert_eq!(expected.as_ref(), expected_sha.as_str());
                assert_eq!(actual.as_ref(), tampered_sha.as_str());
            }
            other => panic!("expected Error::ChecksumMismatch, got {other:?}"),
        }
        sandbox.assert_downloads_dir_empty();
        sandbox.assert_no_installed_artifacts();
    });
}

/// Verifies that a TCP connection dropped mid-body (fewer bytes delivered than
/// declared in `Content-Length`) fails cleanly and leaves no partial file in
/// the download cache.
#[test]
fn remote_truncated_response_fails_cleanly_without_caching() {
    // Arrange
    let route = "/releases/truncated.tar.gz";
    let full_bundle = build_tar_gz(&BundleSpec::sample_v1().entries());
    let expected_sha = sha256_hex(&full_bundle);
    let partial = full_bundle[..TRUNCATED_PREFIX_BYTES.min(full_bundle.len())].to_vec();

    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Truncated {
            declared_len: full_bundle.len() + EXTRA_DECLARED_CONTENT_BYTES,
            partial,
        },
    )]);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act
        let err = install::install(
            sandbox.install_root(),
            None,
            url_request(server.url(route), expected_sha.as_str()),
        )
        .await
        .expect_err("truncated HTTP response must fail");

        // Assert
        assert!(
            matches!(
                err,
                Error::Io(_) | Error::Download(_) | Error::ChecksumMismatch { .. }
            ),
            "unexpected error variant for truncated transfer: {err:?}"
        );
        sandbox.assert_downloads_dir_empty();
        sandbox.assert_no_installed_artifacts();
    });
}

/// Verifies that both infinite HTTP redirect loops
/// ([RFC 9110 §15.4](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.4))
/// and unreachable hosts (TCP connection refused) map to [`Error::Download`]
/// without writing any files.
#[test]
fn remote_redirect_loop_and_unreachable_server_return_download_error() {
    // Arrange
    let server = MockRemoteServer::start([
        (
            "/loop-a".to_owned(),
            MockResponse::Redirect {
                location: "/loop-b".to_owned(),
            },
        ),
        (
            "/loop-b".to_owned(),
            MockResponse::Redirect {
                location: "/loop-a".to_owned(),
            },
        ),
    ]);
    let closed_addr = unused_loopback_addr();
    let placeholder_sha = "b".repeat(SHA256_HEX_LEN);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act & Assert: redirect loop exceeds client redirect limit.
        let loop_err = install::inspect(
            sandbox.install_root(),
            None,
            url_request(server.url("/loop-a"), placeholder_sha.as_str()),
        )
        .await
        .expect_err("redirect loop must fail");
        assert!(
            matches!(loop_err, Error::Download(_)),
            "expected Error::Download for redirect loop, got {loop_err:?}"
        );

        // Act & Assert: closed port yields connection refused.
        let refused_url = format!("http://{closed_addr}/app.tar.gz");
        let refused_err = install::inspect(
            sandbox.install_root(),
            None,
            url_request(refused_url, placeholder_sha.as_str()),
        )
        .await
        .expect_err("unreachable remote server must fail");
        assert!(
            matches!(refused_err, Error::Download(_)),
            "expected Error::Download for connection refused, got {refused_err:?}"
        );

        sandbox.assert_downloads_dir_empty();
        sandbox.assert_no_installed_artifacts();
    });
}

/// Verifies that a remote `200 OK` response serving a non-bundle payload (e.g.
/// an HTML maintenance page) is rejected as [`Error::UnsupportedFormat`] even
/// when its SHA-256 matches the request.
#[test]
fn remote_unsupported_format_file_rejected_before_extraction() {
    // Arrange
    let route = "/releases/not-an-archive.html";
    let html_page = b"<!DOCTYPE html><html><body><h1>Maintenance Page</h1></body></html>".to_vec();
    let html_sha = sha256_hex(&html_page);
    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "text/html",
            body: html_page,
        },
    )]);
    let url = server.url(route);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act & Assert
        let inspect_err = install::inspect(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), html_sha.as_str()),
        )
        .await
        .expect_err("HTML payload must be rejected as unsupported format");
        assert!(matches!(inspect_err, Error::UnsupportedFormat));
        assert_eq!(inspect_err.code(), "unsupportedFormat");

        let install_err = install::install(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), html_sha.as_str()),
        )
        .await
        .expect_err("HTML payload must not install");
        assert!(matches!(install_err, Error::UnsupportedFormat));
        sandbox.assert_no_installed_artifacts();
    });
}

/// Verifies that remote files with valid archive magic headers (`.tar.gz`,
/// `.tar.xz`, `.tar.zst`, `.zip`) and valid matching SHA-256 digests, but
/// corrupted bodies, fail during extraction without installing anything.
#[test]
fn remote_corrupt_archives_fail_extraction_without_installing() {
    // Arrange
    let fixtures = [
        (
            "/bad/corrupt.tar.gz",
            corrupt_with_magic(GZIP_MAGIC, b"\x08\x00corrupt-gzip-body"),
            "io",
        ),
        (
            "/bad/corrupt.tar.xz",
            corrupt_with_magic(XZ_MAGIC, b"corrupt-xz-body"),
            "io",
        ),
        (
            "/bad/corrupt.tar.zst",
            corrupt_with_magic(ZSTD_MAGIC, b"corrupt-zstd-body"),
            "io",
        ),
        (
            "/bad/corrupt.zip",
            corrupt_with_magic(ZIP_MAGIC, b"corrupt-zip-without-central-directory"),
            "archive",
        ),
    ];

    let server = MockRemoteServer::start(fixtures.iter().map(|(path, body, _)| {
        (
            (*path).to_owned(),
            MockResponse::Ok {
                content_type: "application/octet-stream",
                body: body.clone(),
            },
        )
    }));

    for (path, body, expected_code) in &fixtures {
        let sandbox = Sandbox::new();
        let sha = sha256_hex(body);
        let url = server.url(path);

        sandbox.run_async(async {
            // Act
            let err = install::install(
                sandbox.install_root(),
                None,
                url_request(url.as_str(), sha.as_str()),
            )
            .await
            .expect_err("corrupt archive must fail extraction");

            // Assert
            assert_eq!(
                err.code(),
                *expected_code,
                "unexpected error code for {path}: {err:?}"
            );
            sandbox.assert_no_installed_artifacts();
        });
    }
}

/// Verifies that path-traversal ("Zip Slip" / "Tar Slip") archives served over
/// HTTP with valid matching SHA-256 digests are rejected with
/// [`Error::InvalidBundle`] and never write any escaping file inside the
/// sandbox.
#[test]
fn remote_path_traversal_tar_and_zip_archives_rejected_safely() {
    // Arrange
    let evil_tar_gz = build_path_traversal_tar_gz("../escaped-tar.txt", b"escaped payload");
    let evil_zip = build_zip(&[ArchiveEntry::file(
        "../escaped-zip.txt",
        b"escaped payload",
        MODE_REGULAR_FILE,
    )]);

    let fixtures = [
        ("/evil/traversal.tar.gz", evil_tar_gz, "escaped-tar.txt"),
        ("/evil/traversal.zip", evil_zip, "escaped-zip.txt"),
    ];

    let server = MockRemoteServer::start(fixtures.iter().map(|(path, body, _)| {
        (
            (*path).to_owned(),
            MockResponse::Ok {
                content_type: "application/octet-stream",
                body: body.clone(),
            },
        )
    }));

    for (path, body, escaped_name) in &fixtures {
        let sandbox = Sandbox::new();
        let sha = sha256_hex(body);
        let url = server.url(path);

        sandbox.run_async(async {
            // Act
            let err = install::install(
                sandbox.install_root(),
                None,
                url_request(url.as_str(), sha.as_str()),
            )
            .await
            .expect_err("path-traversal archive must be rejected");

            // Assert
            assert!(
                matches!(err, Error::InvalidBundle(_)),
                "expected Error::InvalidBundle for {path}, got {err:?}"
            );
            assert_eq!(err.code(), "invalidBundle");
            assert!(
                !has_file_named(sandbox.temp_root(), escaped_name),
                "escaping file {escaped_name} must never be written anywhere in sandbox"
            );
            sandbox.assert_no_installed_artifacts();
        });
    }
}

/// Verifies that a syntactically valid remote archive containing no executable
/// binary is rejected with [`Error::InvalidBundle`] during both
/// [`install::inspect`] and [`install::install`].
#[test]
fn remote_archive_without_executable_rejected_on_inspect_and_install() {
    // Arrange
    let route = "/releases/docs-only.tar.gz";
    let docs_only = build_tar_gz(&[ArchiveEntry::file(
        "DocsOnly/README.txt",
        b"just documentation, no executable",
        MODE_REGULAR_FILE,
    )]);
    let sha = sha256_hex(&docs_only);
    let server = MockRemoteServer::start([(
        route.to_owned(),
        MockResponse::Ok {
            content_type: "application/gzip",
            body: docs_only,
        },
    )]);
    let url = server.url(route);
    let sandbox = Sandbox::new();

    sandbox.run_async(async {
        // Act & Assert: inspect fails fast with InvalidBundle.
        let inspect_err = install::inspect(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), sha.as_str()),
        )
        .await
        .expect_err("inspecting bundle with no executable must fail");
        assert!(
            matches!(inspect_err, Error::InvalidBundle(_)),
            "expected Error::InvalidBundle on inspect, got {inspect_err:?}"
        );
        assert_eq!(inspect_err.code(), "invalidBundle");

        // Act & Assert: install also fails and writes no artifacts.
        let install_err = install::install(
            sandbox.install_root(),
            None,
            url_request(url.as_str(), sha.as_str()),
        )
        .await
        .expect_err("installing bundle with no executable must fail");
        assert!(
            matches!(install_err, Error::InvalidBundle(_)),
            "expected Error::InvalidBundle on install, got {install_err:?}"
        );
        assert_eq!(install_err.code(), "invalidBundle");
        sandbox.assert_no_installed_artifacts();
    });
}

// =============================================================================
// Property-Based Invariants (one property per test)
// =============================================================================

mod props {
    use proptest::prelude::*;

    use super::*;
    use crate::fixtures::has_supported_bundle_magic;

    /// Case count for pre-network validation property tests.
    const PROPTEST_VALIDATION_CASES: u32 = 32;

    /// Case count for loopback HTTP property tests (kept compact for fast runs).
    const PROPTEST_NETWORK_CASES: u32 = 24;

    /// Upper bound for generated random payloads in format-rejection tests
    /// (matches `lam-backend`'s 512-byte magic-header read window).
    const MAX_RANDOM_PAYLOAD_BYTES: usize = 512;

    /// Generates strings that violate the 64-hex-character SHA-256 format
    /// (either wrong length or containing at least one non-hex character).
    fn invalid_sha256_strategy() -> impl Strategy<Value = String> {
        prop_oneof![
            // Shorter than 64 hex characters.
            "[0-9a-fA-F]{0,63}",
            // Longer than 64 hex characters.
            "[0-9a-fA-F]{65,96}",
            // Exactly 64 characters with a non-hex character in the middle.
            "[0-9a-f]{31}[g-zG-Z_-][0-9a-f]{32}",
        ]
    }

    /// Invariant: malformed SHA-256 inputs are always rejected before opening
    /// any network connection to the remote server (`total_hits() == 0`).
    #[test]
    fn invalid_sha256_rejected_before_any_remote_request() {
        let route = "/never-called.tar.gz";
        let server = MockRemoteServer::start([(
            route.to_owned(),
            MockResponse::Ok {
                content_type: "application/gzip",
                body: b"unused".to_vec(),
            },
        )]);
        let url = server.url(route);
        let sandbox = Sandbox::new();

        sandbox.run(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build test tokio runtime");
            proptest!(
                ProptestConfig {
                    cases: PROPTEST_VALIDATION_CASES,
                    ..ProptestConfig::default()
                },
                |(bad_sha in invalid_sha256_strategy())| {
                    let result = rt.block_on(install::inspect(
                        sandbox.install_root(),
                        None,
                        url_request(url.as_str(), bad_sha),
                    ));
                    prop_assert!(result.is_err());
                    prop_assert_eq!(server.total_hits(), 0);
                }
            );
        });
    }

    /// Invariant: any remote payload that lacks a supported bundle magic
    /// signature is always rejected with [`Error::UnsupportedFormat`], even
    /// when served with `200 OK` and a matching SHA-256 digest.
    #[test]
    fn arbitrary_non_magic_remote_payload_rejected_as_unsupported_format() {
        let route = "/arbitrary.bin";
        let server = MockRemoteServer::start([]);
        let url = server.url(route);
        let sandbox = Sandbox::new();

        sandbox.run(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build test tokio runtime");
            proptest!(
                ProptestConfig {
                    cases: PROPTEST_NETWORK_CASES,
                    ..ProptestConfig::default()
                },
                |(payload in prop::collection::vec(any::<u8>(), 0..MAX_RANDOM_PAYLOAD_BYTES)
                    .prop_filter("must not match a supported bundle magic header", |bytes| {
                        !has_supported_bundle_magic(bytes)
                    }))| {
                    let sha = sha256_hex(&payload);
                    server.set_route(
                        route,
                        MockResponse::Ok {
                            content_type: "application/octet-stream",
                            body: payload,
                        },
                    );

                    let result = rt.block_on(install::inspect(
                        sandbox.install_root(),
                        None,
                        url_request(url.as_str(), sha),
                    ));
                    prop_assert!(matches!(result, Err(Error::UnsupportedFormat)));
                }
            );
        });
    }

    /// Invariant: flipping any bit at any byte offset in a valid remote archive
    /// always triggers [`Error::ChecksumMismatch`] with the exact tampered
    /// digest and never persists the bad file to the download cache.
    #[test]
    fn single_byte_tampering_always_fails_checksum_without_caching() {
        let route = "/tampered.tar.gz";
        let original = build_tar_gz(&BundleSpec::sample_v1().entries());
        let expected_sha = sha256_hex(&original);
        let bundle_len = original.len();
        let server = MockRemoteServer::start([]);
        let url = server.url(route);
        let sandbox = Sandbox::new();

        sandbox.run(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build test tokio runtime");
            proptest!(
                ProptestConfig {
                    cases: PROPTEST_NETWORK_CASES,
                    ..ProptestConfig::default()
                },
                |(index in 0..bundle_len, mask in 1u8..=u8::MAX)| {
                    let mut tampered = original.clone();
                    tampered[index] ^= mask;
                    let tampered_sha = sha256_hex(&tampered);
                    server.set_route(
                        route,
                        MockResponse::Ok {
                            content_type: "application/gzip",
                            body: tampered,
                        },
                    );

                    let result = rt.block_on(install::install(
                        sandbox.install_root(),
                        None,
                        url_request(url.as_str(), expected_sha.as_str()),
                    ));
                    match result {
                        Err(Error::ChecksumMismatch { expected, actual }) => {
                            prop_assert_eq!(expected.as_ref(), expected_sha.as_str());
                            prop_assert_eq!(actual.as_ref(), tampered_sha.as_str());
                        }
                        other => prop_assert!(false, "expected ChecksumMismatch, got {other:?}"),
                    }
                    sandbox.assert_downloads_dir_empty();
                }
            );
        });
    }
}
