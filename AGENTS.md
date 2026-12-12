# Linux App Manager — Project Agent Guidelines

## Overview & Workspace Layout

Desktop application for managing Linux applications (AppImages, archive bundles, `.desktop` entries, and read-only system packages).

- **Workspace members** (Rust edition 2024):
  - `src/` (`linux-app-manager-ui`) — Leptos 0.8 CSR WebAssembly frontend bundled by Trunk.
  - `src-tauri/` (`linux-app-manager`) — Tauri v2 native backend.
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
  - `clippy::correctness = "deny"`, `suspicious`, `std_instead_of_core`, `alloc_instead_of_core`, `disallowed_types`
  - Never use `std::collections::{HashMap, HashSet}` or `std::sync::{Mutex, RwLock}`; use `hashbrown::{HashMap, HashSet}` and `parking_lot::{Mutex, RwLock}`.
- **Types & allocations**:
  - Prefer `Box<str>` for immutable IPC strings in `api-types` and `&str` over allocating.
  - Store categories and MIME types in `IndexSet<Box<str>>` (re-exported from `api-types`) so equality is order-independent and duplicates are impossible while preserving UI insertion order (`insert` + `shift_remove`).
  - Preallocate `String`/`Vec` capacity when size is known or bounded.
- **Dependencies**:
  - Prefer the latest stable versions.
  - Declare crates in root `[workspace.dependencies]` without uncommon crate-specific features; enable crate-specific features per member `Cargo.toml`.
- **Release profiles & WASM**:
  - Define Cargo profiles only in root `Cargo.toml` (`[profile.release]` native `opt-level = 3`, `[profile.wasm-release]` inheriting release with `opt-level = "z"`).
  - Keep `data-wasm-opt-params` in `index.html` aligned with `rustc --print cfg --target wasm32-unknown-unknown` target features.

## Backend Safety & Reliability

- **Sanitization**: Sanitize user-entered categories, desktop IDs, and MIME types in `api-types` (UTF-8 boundary safe, bounded length, no INI/path injection).
- **Atomic & rollback-safe filesystem mutations**:
  - Shared user config files (such as `mimeapps.list`) must be edited losslessly (preserving comments, blank lines, unrelated sections/keys, and permissions), resolved through live symlinks (never replacing a symlink with a regular file; reject dangling symlinks), and written atomically (`NamedTempFile::new_in` + `sync_all` + `persist`).
  - Multi-step file/directory/symlink moves must roll back cleanly on error (never delete an existing `.desktop` file when not renaming it).
  - Decouple `.desktop` rename from pre-existing live `~/.local/bin/<id>` / `~/.local/opt/<id>` unless the user explicitly requests `rename_binary`; replace dangling bin symlinks (`is_symlink() && !exists()`) with rollback restoration.
  - Propagate actual removal errors during uninstall and invalidate `AppState::icon_cache` on install, update, and uninstall.
- **Structured IPC errors**: Backend commands return `CommandError { code, message }`; frontend `js_error` decodes it so the UI shows clean messages rather than raw debug/JS object representations.

## Frontend / UI Requirements

- **Immediate reactivity after every system change**:
  - Any operation that mutates system state (install, replace, edit, rename `.desktop`/binary, uninstall, save settings, set default MIME handler) must immediately reflect in the UI without manual refresh.
  - Derive `DetailsPanel` state from `selected_id` + `apps` rather than holding a stale `AppInfo` snapshot.
  - Key `<For>` rows so in-place edits (without ID changes), additions, removals, and empty states all re-render cleanly; clear stale category filters when a category disappears.
- **Forms & controls**:
  - Keep install/edit preview and editable properties unified.
  - Categories use a tag picker dropdown (standard + known categories, with a sanitized custom category input at the bottom).
  - MIME types are added and removed as individual items, not a single comma-separated string.
  - Support manual binary-link renaming to match the `.desktop` ID for managed apps.
- **Localization**: Keep both `en-US` and `uk-UA` catalogs in `src/i18n.rs` complete and in sync for every user-facing string.

## Testing Requirements

- Prefer **property-based testing (`proptest`)** wherever behavior can be expressed as invariants or round-trip/algebraic properties (not limited to parsers, sanitizers, analyzers, and config editors).
- **One property per test**: put each distinct property in its own separate `#[test]` function.
- **Never delete `proptest-regressions/` directories** unless the test's input shape has genuinely changed.
- Config writers touching shared user files must have thorough unit + property tests covering round-trip preservation, idempotency, deduplication, symlinks, permissions, read-only targets, and invalid input rejection.

## Icons & Linux Bundling

- **App icon workflow** (via **VectorCraft** MCP):
  - Keep the canonical editable vector source in `assets/icon.vectorcraft` (512×512 artboard with transparent background; verify at 512px, 64px, and 32px via `render_preview`).
  - Export scalable `src-tauri/icons/icon.svg` and a 1024×1024 RGBA PNG with `background: "transparent"`, then run `cargo tauri icon src-tauri/icons/icon.png` to regenerate the Linux raster icon set (`32x32.png`, `64x64.png`, `128x128.png`, `128x128@2x.png`, `icon.png`).
  - Remove non-Linux generated outputs (`icon.icns`, `icon.ico`, `Square*Logo.png`, `StoreLogo.png`, `ios/`, `android/`) so `src-tauri/icons/` contains only Linux hicolor assets.
- **Linux Tauri bundles** (`src-tauri/tauri.conf.json`):
  - Configured targets: `["deb", "rpm", "appimage"]`.
  - All three bundles install the hicolor PNG sizes plus `icon.svg` under `/usr/share/icons/hicolor/scalable/apps/linux-app-manager.svg` and use the bilingual (`en-US`/`uk-UA`) Freedesktop template `src-tauri/linux/linux-app-manager.desktop` (`StartupWMClass=linux-app-manager`).
  - When modifying icons, desktop metadata, or bundling config, verify with `cargo tauri build` and `desktop-file-validate`.

## Formatting, Verification & VCS Workflow

- **Formatting** (`.rustfmt.toml` requires nightly):
  ```bash
  rustfmt +nightly <touched-rs-files>
  leptosfmt <touched-leptos-rs-files>
  ```
- **Verification before committing**:
  ```bash
  cargo test --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  cargo clippy --target wasm32-unknown-unknown --package linux-app-manager-ui -- -D warnings
  trunk build
  ```
  Run `trunk build --release --cargo-profile wasm-release` as well when changing release profiles, `index.html`, or WASM dependencies.
- **Jujutsu (`.jj/`)**:
  - Use scope-prefixed commit messages (`<scope>: <imperative description>`), not Conventional Commits (`feat:`, `fix:`).
  - Always pass `-m` (never run interactive `jj` commands).
  - Keep each commit atomic and compiling; use `jj split -m "..." <files>` when unrelated local changes exist in `@`.
