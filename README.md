# Linux App Manager

A desktop application for managing or listing applications on Linux: manages
AppImages, archive bundles (`.tar.gz`, `.tar.xz`, `.tar.zst`, `.tar`, `.zip`),
and user `.desktop` entries, and lists installed system packages read-only.

Built with Rust, [Tauri v2](https://v2.tauri.app/), and
[Leptos](https://leptos.dev/) (in-process SSR with WebAssembly hydration over a
custom `lam://` URI scheme).

## Features

- Lists applications discovered from `.desktop` entries across XDG data
  directories, with live search and Freedesktop standard + custom category
  filters.
- Installs AppImages and archive bundles from local files or URLs (with
  optional SHA-256 checksum verification), and supports updating/replacing an
  existing managed installation in place.
- Previews and edits application properties before install or on already
  installed user entries: name, generic name, comment, categories, custom icon,
  MIME types, `.desktop` ID renaming, and managed binary symlink renaming.
- Rewrites bundled `.desktop` files so `Exec`, `TryExec`, `Icon`, and desktop
  actions point at the installed copy, installs icons into the hicolor icon
  theme, and updates the desktop database.
- Adds/removes MIME types and URI schemes individually and registers default
  handlers losslessly in `mimeapps.list` (and `<desktop>-mimeapps.list`) per
  the Freedesktop MIME Applications Associations specification.
- Integrates with file managers via CLI (`linux-app-manager --install <path>`)
  and a KDE Plasma KIO service menu ("Install with Linux App Manager") that
  opens a dedicated installer window.
- Lists system packages read-only (no install or removal).

## Installation layout

Managed applications follow the standard XDG per-user layout:

```text
~/.local/opt/<id>/                               application payload + manifest
~/.local/bin/<id>                                executable symlink
~/.local/share/applications/<id>.desktop         desktop entry
~/.local/share/icons/hicolor/<size>/apps/<icon>.{png,svg}
~/.cache/linux-app-manager/                      downloads and extraction staging
~/.config/linux-app-manager/config.toml          settings
~/.config/mimeapps.list                          MIME default associations
```

`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_DIRS`,
`XDG_CONFIG_DIRS`, and `XDG_CURRENT_DESKTOP` are honoured when set.

## Development

### Requirements

- Rust (edition 2024; nightly `rustfmt` component for formatting)
- [Trunk](https://trunkrs.dev/) and the `wasm32-unknown-unknown` target
  (release builds optimize for speed with `wasm-opt -O3`)
- [`cargo-make`](https://sagiegurari.github.io/cargo-make/),
  [`tauri-cli`](https://v2.tauri.app/) v2, and
  [`leptosfmt`](https://github.com/bram209/leptosfmt)
- Tauri v2 Linux system dependencies (`libwebkit2gtk-4.1-dev`, GTK 3,
  `librsvg2-dev`, `patchelf`, `desktop-file-utils`, etc. — see
  [`.github/actions/install-linux-deps/action.yml`](.github/actions/install-linux-deps/action.yml))

### Common commands

```bash
# Run the desktop app in development mode
cargo make dev

# Build Linux release bundles (.deb, .rpm, and .AppImage)
# Or target a single format with bundle-deb, bundle-rpm, or bundle-appimage
cargo make bundle

# Format the workspace (nightly rustfmt + leptosfmt)
cargo make fmt

# Run tests, clippy (native & wasm32), and debug frontend build
cargo make check

# Full CI verification (fmt-check, desktop validation, release WASM, tests, clippy)
cargo make ci
```

Bundles are written under `target/release/bundle/`.

## Workspace

- `src/` (`linux-app-manager-ui`) — Leptos SSR + hydrated WebAssembly frontend
- `crates/backend/` (`lam-backend`) — native Linux backend (XDG/desktop/MIME/icon
  management, bundle extraction/install, settings, CLI)
- `src-tauri/` (`linux-app-manager`) — thin Tauri v2 desktop host serving SSR
  HTML and assets over `lam://localhost/` and dispatching binary CBOR server
  functions over Tauri IPC
- `crates/api-types/` (`api-types`) — shared IPC DTOs and sanitizers for native
  and `wasm32` targets

## Development Notice

This project was developed with curated LLM use. Architecture, requirements,
code review, and testing are human-directed, and changes are verified with
automated unit/property tests and strict compiler/linter checks (`cargo make ci`).

## License

Licensed under the [GNU General Public License v3.0 or later](COPYING)
(`GPL-3.0-or-later`).
