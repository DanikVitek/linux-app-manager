# Linux App Manager — Project Agent Guidelines

## Overview & Workspace Layout

Desktop application for managing Linux applications (AppImages, archive bundles, `.desktop` entries, and read-only system packages).

- **Workspace members** (Rust edition 2024):
  - `src/` (`linux-app-manager-ui`) — Leptos 0.8 SSR + Hydrated frontend (lib + bin; `ssr` feature on native, `hydrate` feature bundled to WebAssembly by Trunk).
  - `crates/backend/` (`lam-backend`) — Pure native Linux backend (no Tauri dependency): desktop/XDG/MIME/icon management, bundle extraction/install, settings, CLI parsing, `AppState`, and the `HostActions` trait for desktop GUI callbacks.
  - `src-tauri/` (`linux-app-manager`) — Thin Tauri v2 desktop host: implements `HostActions`, exposes the single binary IPC dispatcher `leptos_server_fn`, and serves SSR HTML + static Trunk assets over the `lam://localhost/` custom URI scheme (`register_asynchronous_uri_scheme_protocol`) with no open TCP port.
  - `crates/api-types/` (`api-types`) — Plain-data IPC DTOs and sanitizers shared by native and `wasm32` targets.
- **Standard XDG per-user layout** (honour `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_DIRS`, `XDG_CONFIG_DIRS`, `XDG_CURRENT_DESKTOP`):
  - `~/.local/opt/<id>/` — managed payload + `manifest.json`
  - `~/.local/bin/<id>` — managed executable symlink
  - `~/.local/share/applications/<id>.desktop` — desktop entry
  - `~/.local/share/icons/hicolor/<size>/apps/<icon>.{png,svg}` — installed icons
  - `~/.cache/linux-app-manager/` — downloads & extraction staging
  - `~/.config/linux-app-manager/config.toml` — settings
  - `~/.config/mimeapps.list` (and existing `<desktop>-mimeapps.list`) — MIME default associations
- **Standards adherence**: Follow Freedesktop specifications directly (XDG Base Directory, Desktop Entry, Icon Theme, MIME Applications Associations) rather than brittle desktop-specific shell wrappers.

## Required Skills & MCP Servers

- **Skills**:
  - Use **`rust-skills`** when writing, reviewing, or refactoring Rust code.
  - Use **`jj-commit`** for Jujutsu (`.jj/`) repository operations.
- **MCP servers**:
  - Use **`rust-analyzer`** (`rust-analyzer-mcp`) for Rust navigation and static analysis: hover types, definitions, references, document symbols, safe renames, and diagnostics.
  - Use **`VectorCraft`** for creating, editing, previewing (`render_preview`), and exporting vector graphics and app icons.

## Rust Coding Standards & Lints

- Workspace lints enforced in `Cargo.toml` and `.clippy.toml`:
  - `unsafe_code = "forbid"`
  - `clippy::correctness = "deny"`, `suspicious`, `std_instead_of_core`, `alloc_instead_of_core`, `disallowed_types`, `clone_on_ref_ptr`
  - Never use `std::collections::{HashMap, HashSet}` or `std::sync::{Mutex, RwLock}`; use `hashbrown::{HashMap, HashSet}` and `parking_lot::{Mutex, RwLock}`.
  - Use explicit `Arc::clone(&x)` instead of `x.clone()` on ref-counted pointers (`clippy::clone_on_ref_ptr`).
- **Path qualification style (`std`/`core`)**:
  - Avoid long fully-qualified inline `std::...` / `core::...` paths; import items/modules at the top of the file or module.
  - Call `std`/`core` module-level functions (and module-scoped constants) with a 1-segment path (e.g. `fs::read_to_string`, `env::var_os`, `slice::from_ref`, `unix_fs::symlink`, `path::MAIN_SEPARATOR`).
  - Import unambiguous `std`/`core` types directly (`Path`, `PathBuf`, `File`, `Permissions`, `Command`, `BTreeMap`, `BTreeSet`, `Arc`, `Display`, `Formatter`, `Reverse`, `Range`, etc.).
  - Keep ambiguous or generic `std`/`core` types qualified with a 1-segment path (e.g. `cmp::Ordering`, `atomic::Ordering`, `io::Error`, `io::ErrorKind`, `io::Result`, `fmt::Result`).
- **Types, categories & reducing cloning**:
  - Minimize cloning across backend and frontend: move owned values, borrow `&str`/`&[T]`, and use `String::from(box_str)` (zero-copy) instead of `.to_string()` when converting an owned `Box<str>` to `String`.
  - When a clone is genuinely needed to move into a closure, use name-shadowing scoped clones (`{ let x = Arc::clone(&x); move || ... }`) rather than inventing renamed bindings (`x_for_...`, `x_clone`), and never clone when moving or borrowing suffices.
  - Prefer `Arc<str>` for shared or UI-rendered immutable IPC strings in `api-types` (native zero-copy `Render`/`AttributeValue`/`IntoProperty` in Leptos and O(1) cloning in caches/closures), and `Box<str>` for owned unshared strings.
  - Represent standard Freedesktop main categories with the `StandardCategory` enum (variants ordered alphabetically with `Other` last so `Ord` matches UI order) and arbitrary `.desktop` categories with `Category` (`Standard(StandardCategory) | Extra(Ustr)` backed by `ustr` string interning, making `Category` `Copy` with `'static` `&str` access).
  - Store categories in `IndexSet<StandardCategory>` / `IndexSet<Category>` and MIME types in `IndexSet<Arc<str>>` (`IndexSet` re-exported from `api-types`) so equality is order-independent and duplicates are impossible while preserving UI insertion order (`insert` + `shift_remove`).
  - Preallocate `String`/`Vec` capacity when size is known or bounded.
- **Dependencies**:
  - Prefer the latest stable versions.
  - Declare crates in root `[workspace.dependencies]` without uncommon crate-specific features; enable crate-specific features per member `Cargo.toml`.
- **Release profiles & WASM**:
  - Define Cargo profiles only in root `Cargo.toml`: `[profile.release]` (`opt-level = 3`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`) and `[profile.wasm-release]` inheriting `release` with `strip = false`.
  - Optimize the release WASM frontend for **speed** (`opt-level = 3` and `data-wasm-opt="3"` in `index.html`) rather than size, because the bundle is served locally by Tauri; keep `strip = false` in `[profile.wasm-release]` so `wasm-bindgen` can read the `target_features` custom section before `wasm-opt` optimizes and strips the output.
  - Keep `data-wasm-opt-params` in `index.html` aligned with `rustc --print cfg --target wasm32-unknown-unknown` target features.

## Backend Safety & Reliability

- **Sanitization**: Sanitize user-entered categories, desktop IDs, and MIME types in `api-types` (UTF-8 boundary safe, bounded length, no INI/path injection).
- **Atomic & rollback-safe filesystem mutations**:
  - Shared user config files (such as `mimeapps.list`) must be edited losslessly (preserving comments, blank lines, unrelated sections/keys, and permissions), resolved through live symlinks (never replacing a symlink with a regular file; reject dangling symlinks), and written atomically (`NamedTempFile::new_in` + `sync_all` + `persist`).
  - Multi-step file/directory/symlink moves must roll back cleanly on error (never delete an existing `.desktop` file when not renaming it).
  - Decouple `.desktop` rename from pre-existing live `~/.local/bin/<id>` / `~/.local/opt/<id>` unless the user explicitly requests `rename_binary`; replace dangling bin symlinks (`is_symlink() && !exists()`) with rollback restoration.
  - Propagate actual removal errors during uninstall and invalidate `AppState::icon_cache` on install, update, and uninstall.
- **Server functions & binary IPC (`src/server_fns.rs`, `src/server_transport.rs`)**:
  - All frontend-to-backend calls are typed Leptos `#[server(input = Cbor, output = Cbor, client = TauriClient, server = TauriServer)]` functions (binary CBOR codec; self-describing so adjacently tagged enums like `InstallSource` serialize cleanly).
  - `TauriClient` sends raw binary `Uint8Array` payloads + metadata headers (`x-server-fn-path`, `x-server-fn-method`, `x-server-fn-query`) over `window.__TAURI__.core.invoke("leptos_server_fn", ...)` and unpacks `[status_be_u16, ...body]` frames; `TauriServer` dispatches through `server_fn`'s `inventory` registry inside a Leptos `Owner` with `AppState` and `HostActions` in context.
  - Backend errors propagate through `ServerFnError`; extract clean user-facing messages with `server_fns::error_message`.

## Frontend / UI Requirements

- **SSR, hydration & resources (`src/ssr.rs`)**:
  - `ssr::render_document` renders `<App/>` asynchronously in-process inside `SsrSharedContext`, resolving initial `OnceResource`/`Resource` loads (`boot`, `apps`, `locations`) and injecting both the rendered `<body>` markup and serialized `__RESOLVED_RESOURCES` script into Trunk's built `index.html` shell so `hydrate_body(App)` hydrates synchronously with zero initial IPC roundtrips.
  - Never call `spawn_local` synchronously during component setup (it panics on SSR without a Tokio `LocalSet`); run client-only startup side effects inside `Effect::new`.
  - Wrap initial resource loading in `<Transition>` (rather than `<Suspense>`) so subsequent `apps.refetch()` / `locations.refetch()` calls keep the live UI mounted while updating in place.
- **Immediate reactivity after every system change**:
  - Any operation that mutates system state (install, replace, edit, rename `.desktop`/binary, uninstall, save settings, set default MIME handler) must immediately reflect in the UI without manual refresh (optimistically mutate `apps: AppsResource` via `.update(...)` and call `.refetch()`).
  - Derive `DetailsPanel` state from `selected_id` + `apps` rather than holding a stale `AppInfo` snapshot.
  - Key `<For>` rows so in-place edits (without ID changes), additions, removals, and empty states all re-render cleanly without cloning large payloads (e.g. hash displayed row fields into a fingerprint paired with `Arc::clone(&app.id)` rather than cloning base64 icons); clear stale category filters when a category disappears.
- **Reactivity, cloning & view construction**:
  - Prefer `.with()` / `.with_untracked()` over `.get()` / `.get_untracked()` whenever inspecting or borrowing non-`Copy` signals, and prefer `.update()` over `.set()` when mutating a signal's value in place (e.g. `String::clear`, collection mutations, boolean toggles).
  - Share `Arc<AppInfo>` / `Arc<InstallPreview>` across lists, memos, rows, and dialogs; use `Arc::make_mut` only on entries that actually change.
  - Use `reactive_stores::Store` (`#[derive(Store)]`) and `Field<T>` for multi-field reactive forms (`EditForm`, `InstallForm`, `SettingsForm`) so updates to one field only notify subscribers of that field.
  - Use `signal_debounced` (`leptos-use-signal-debounce-throttle`) for live search/filter inputs (`query`, `extra_category_query`) to avoid rebuilding filtered/grouped lists on every keystroke.
  - Replace `.into_any()` with `leptos::either::{Either, EitherOf3, ..., either}` for conditional and multi-branch views.
  - Avoid `format!` allocations when constructing Leptos `view!` children; render static string literals alongside interpolated values directly.
- **Forms & controls**:
  - Keep install/edit preview and editable properties unified.
  - Categories use a tag picker dropdown (standard + known categories, with a sanitized custom category input at the bottom).
  - MIME types are added and removed as individual items, not a single comma-separated string.
  - Support manual binary-link renaming to match the `.desktop` ID for managed apps.
- **Localization**: Keep both `en-US` and `uk-UA` compile-time `Catalog` definitions in `src/i18n/` (`en_us.rs` and `uk_ua.rs`) complete and in sync; access translations in O(1) via `let t = i18n::use_translation();` → `t().*` (built on decoupled `i18n::use_locale()` / `i18n::use_set_locale()` context signals, with zero-allocation `DialogError::Translated` for static validation messages).

## Testing Requirements

- Prefer **property-based testing (`proptest`)** wherever behavior can be expressed as invariants or round-trip/algebraic properties (not limited to parsers, sanitizers, analyzers, and config editors).
- **One property per test**: put each distinct property in its own separate `#[test]` function.
- **Never delete `proptest-regressions/` directories** unless the test's input shape has genuinely changed.
- Config writers touching shared user files must have thorough unit + property tests covering round-trip preservation, idempotency, deduplication, symlinks, permissions, read-only targets, and invalid input rejection.

## Icons & Linux Bundling

- **App icon workflow** (via **VectorCraft** MCP):
  - Keep the canonical editable vector sources in `assets/icon.vectorcraft` (detailed 4-book design for 128px+ and `icon.svg`) and `assets/icon-small.vectorcraft` (simplified 2-book optical-size design for `32x32.png`, `64x64.png`, and `icon-small.svg`), both on 512×512 transparent artboards; verify via `render_preview`.
  - Export scalable `src-tauri/icons/icon.svg` and a 1024×1024 RGBA PNG with `background: "transparent"`, run `cargo make icons` (wraps `cargo tauri icon` and strips non-Linux outputs `icon.icns`, `icon.ico`, `Square*Logo.png`, `StoreLogo.png`, `ios/`, `android/`), and re-export `32x32.png` / `64x64.png` from `assets/icon-small.vectorcraft`.
- **Linux Tauri bundles** (`src-tauri/tauri.conf.json`):
  - Configured targets: `["deb", "rpm", "appimage"]`; app version is inherited from root `Cargo.toml` (`[workspace.package] version`) rather than duplicated in `tauri.conf.json`.
  - All three bundles install the hicolor PNG sizes plus `icon.svg` under `/usr/share/icons/hicolor/scalable/apps/linux-app-manager.svg`, install the KDE KIO Service Menu `src-tauri/linux/linux-app-manager-install.desktop` under `/usr/share/kio/servicemenus/linux-app-manager-install.desktop`, and use the bilingual (`en-US`/`uk-UA`) Freedesktop template `src-tauri/linux/linux-app-manager.desktop` (`StartupWMClass=linux-app-manager`).
  - When modifying icons, desktop metadata, or bundling config, verify with `cargo make validate-desktop` and `cargo make bundle` (or `bundle-deb` / `bundle-rpm` / `bundle-appimage`).
- **GitHub Actions CI/CD** (`.github/workflows/`):
  - `ci.yml` runs `cargo make ci` on `ubuntu-24.04` for PRs and pushes to `main` using the shared `.github/actions/install-linux-deps` composite action.
  - `release.yml` triggers on `v*` tag pushes (and `workflow_dispatch`), validates the tag against `Cargo.toml`'s version, builds `dist/` once during `cargo make ci`, compiles native `x86_64` (`ubuntu-24.04`) and `aarch64` (`ubuntu-24.04-arm`) `.deb`/`.rpm`/`.AppImage` bundles with `beforeBuildCommand: null` and normalized `linux-app-manager*` filenames, generates `SHA256SUMS.txt`, and creates a draft GitHub Release (or updates assets on an existing release).

## Formatting, Verification & VCS Workflow

Workflow tasks are orchestrated via **`cargo-make`** in `Makefile.toml`:

- **Formatting** (`.rustfmt.toml` requires nightly):
  ```bash
  cargo make fmt            # workspace-wide: nightly rustfmt + leptosfmt
  cargo make fmt-check      # check-only (CI)
  ```
  For individual files: `rustfmt +nightly <files>` and `leptosfmt <files>`.
- **Development & Bundling**:
  ```bash
  cargo make dev            # run Tauri dev app
  cargo make ui-watch       # watch and rebuild Trunk frontend into dist/
  cargo make bundle         # build deb, rpm, and appimage (or bundle-deb / bundle-rpm / bundle-appimage)
  ```
- **Verification before committing**:
  ```bash
  cargo make check          # debug trunk build + test + clippy (native & wasm32)
  cargo make ci             # fmt-check + validate-desktop + release wasm build + test + clippy
  ```
  Individual targets: `cargo make test` (or `test-backend`, `test-api`, `test-ui`), `cargo make clippy` (`clippy-native`, `clippy-wasm`), `cargo make ui-build`, `cargo make ui-build-release`, `cargo make validate-desktop`.
  Run `cargo make ui-build-release` (or `cargo make ci`) whenever changing release profiles, `index.html`, or WASM dependencies.
- **Jujutsu (`.jj/`)**:
  - Use scope-prefixed commit messages (`<scope>: <imperative description>`), not Conventional Commits (`feat:`, `fix:`).
  - Always pass `-m` (never run interactive `jj` commands).
  - Keep each commit atomic and compiling; use `jj split -m "..." <files>` when unrelated local changes exist in `@`.
