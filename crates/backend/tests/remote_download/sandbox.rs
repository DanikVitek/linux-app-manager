//! Isolated XDG Base Directory test sandbox.
//!
//! Redirects `HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, and `XDG_CACHE_HOME`
//! (Freedesktop [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir/latest/))
//! into a temporary directory via [`temp_env::with_vars`], and clears ambient
//! HTTP proxy variables so requests to the local mock server never route
//! through an external proxy.

use core::future::Future;
use std::fs;
use std::path::{
    Path,
    PathBuf,
};

use lam_backend::paths;
use tempfile::TempDir;

/// Temporary per-test home/XDG directory hierarchy cleaned up on [`Drop`].
pub struct Sandbox {
    temp: TempDir,
    home: PathBuf,
    data: PathBuf,
    config: PathBuf,
    cache: PathBuf,
    install_root: PathBuf,
}

impl Sandbox {
    /// Create a fresh isolated XDG directory layout under a temporary directory.
    #[must_use]
    pub fn new() -> Self {
        let temp = tempfile::tempdir().expect("create sandbox tempdir");
        let home = temp.path().join("home");
        let data = home.join(".local/share");
        let config = home.join(".config");
        let cache = home.join(".cache");
        let install_root = home.join(".local/opt");

        fs::create_dir_all(&data).expect("create XDG_DATA_HOME");
        fs::create_dir_all(&config).expect("create XDG_CONFIG_HOME");
        fs::create_dir_all(&cache).expect("create XDG_CACHE_HOME");

        Self {
            temp,
            home,
            data,
            config,
            cache,
            install_root,
        }
    }

    /// Root directory of the temporary sandbox (used to verify no escaping
    /// files were written anywhere outside staging).
    #[must_use]
    pub fn temp_root(&self) -> &Path {
        self.temp.path()
    }

    /// Managed payload installation root (`$HOME/.local/opt`).
    #[must_use]
    pub fn install_root(&self) -> &Path {
        &self.install_root
    }

    /// Download cache directory (`$XDG_CACHE_HOME/linux-app-manager/downloads`).
    #[must_use]
    pub fn downloads_dir(&self) -> PathBuf {
        self.cache.join("linux-app-manager/downloads")
    }

    /// Execute `operation` with XDG directories pointed at this sandbox and
    /// proxy environment variables cleared for loopback HTTP traffic.
    pub fn run<R>(&self, operation: impl FnOnce() -> R) -> R {
        let home = self.home.to_str().expect("UTF-8 sandbox HOME");
        let data = self.data.to_str().expect("UTF-8 sandbox XDG_DATA_HOME");
        let config = self.config.to_str().expect("UTF-8 sandbox XDG_CONFIG_HOME");
        let cache = self.cache.to_str().expect("UTF-8 sandbox XDG_CACHE_HOME");

        temp_env::with_vars(
            [
                ("HOME", Some(home)),
                ("XDG_DATA_HOME", Some(data)),
                ("XDG_CONFIG_HOME", Some(config)),
                ("XDG_CACHE_HOME", Some(cache)),
                ("HTTP_PROXY", None),
                ("HTTPS_PROXY", None),
                ("ALL_PROXY", None),
                ("http_proxy", None),
                ("https_proxy", None),
                ("all_proxy", None),
                ("NO_PROXY", Some("127.0.0.1,localhost")),
            ],
            operation,
        )
    }

    /// Execute an async `operation` inside a single-threaded Tokio runtime
    /// while XDG directories point at this sandbox and proxy environment
    /// variables are cleared for loopback HTTP traffic.
    pub fn run_async<F: Future>(&self, operation: F) -> F::Output {
        self.run(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build test tokio runtime")
                .block_on(operation)
        })
    }

    /// Assert that no application payloads, `.desktop` files, or binary
    /// symlinks were created.
    pub fn assert_no_installed_artifacts(&self) {
        assert_dir_absent_or_empty(
            &self.install_root,
            "install_root must remain empty when installation does not succeed",
        );
        assert_dir_absent_or_empty(
            &paths::applications_dir(),
            "applications directory must remain empty when installation does not succeed",
        );
        assert_dir_absent_or_empty(
            &paths::bin_dir(),
            "bin directory must remain empty when installation does not succeed",
        );
    }

    /// Assert that no verified or temporary files were left behind in the
    /// download cache directory.
    pub fn assert_downloads_dir_empty(&self) {
        assert_dir_absent_or_empty(
            &self.downloads_dir(),
            "downloads cache must remain empty after a rejected download",
        );
    }
}

fn assert_dir_absent_or_empty(dir: &Path, message: &str) {
    let is_empty = !dir.exists()
        || fs::read_dir(dir)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()))
            .next()
            .is_none();
    assert!(is_empty, "{message} (path: {})", dir.display());
}
